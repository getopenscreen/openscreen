//! Honest cursor telemetry sidecar reader + per-axis Douglas-Peucker reduction
//! matching v2.5 `src/lib/ai-edition/timeline/cursor-track.ts` and
//! `electron/ai-edition/agent-tools.ts#getCursorTrack`.
//!
//! Strictly distinguishes:
//! - [`CursorReadStatus::Ok`]: sidecar found, parsed, and reduced
//! - [`CursorReadStatus::NoSidecar`]: disk was inspected and no sidecar file exists
//! - [`CursorReadStatus::Unavailable`]: missing video path, inaccessible directory, IO error, or parse error
//!
//! And exposes three-valued [`probe_asset_cursor_telemetry`] for `getCurrentDocument`:
//! - `Some(true)`: sidecar exists and is readable/valid JSON
//! - `Some(false)`: checked on disk and absent
//! - `None`: could not check (missing path, IO/permission/parse error)

use std::collections::{BTreeSet, HashMap};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use openscreen_core::document::{AxcutClip, AxcutDocument, AxcutTrimRange};
use openscreen_core::timeline::locate_source_position;
use serde::{Deserialize, Deserializer, Serialize};

use crate::settings_store;

/// 5 Hz default rate ceiling.
pub const DEFAULT_TRACK_HZ: f64 = 5.0;
/// Default point budget ceiling before coarsening rate / widening gap floor.
pub const DEFAULT_MAX_TRACK_POINTS: usize = 400;
/// Movement tolerance in normalized frame fractions (2% of frame).
pub const DEFAULT_TRACK_EPSILON: f64 = 0.02;
/// Maximum gap in seconds before emitting a mandatory anchor for a parked pointer.
pub const DEFAULT_TRACK_MAX_GAP_SEC: f64 = 3.0;

const LOCATE_SOURCE_EPSILON_SEC: f64 = 0.05;

const TIME_BASE_DESCRIPTION: &str = "\
atSec is SOURCE time of the asset (the recording's own clock). virtualSec is the same \
instant on the edited timeline — that is the coordinate addZoom takes; when \
virtualEqualsSource is true the two are identical everywhere and virtualSec is left off \
the points. A null virtualSec means no clip carries that moment; trimmed:true means a \
trim cuts it out of playback, so a zoom there would never be seen. `shape` is an index \
into the pointer bitmaps this recording used: equal values are the same pointer, a change \
is a change. visible:false marks a hidden pointer; absent means visible, including older \
recordings.";

/// Raw cursor sample parsed from `.cursor.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorSample {
    pub time_ms: f64,
    pub cx: f64,
    pub cy: f64,
    /// Absent in older sidecars, where the pointer is treated as visible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// Pointer bitmap id in v2 sidecars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<String>,
    /// Fallback cursor shape kind when `asset_id` is absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_type: Option<String>,
    /// Legacy shape key alias.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction_type: Option<String>,
}

impl CursorSample {
    fn effective_shape(&self) -> Option<&str> {
        self.asset_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| self.cursor_type.as_deref().filter(|s| !s.is_empty()))
            .or_else(|| self.shape.as_deref().filter(|s| !s.is_empty()))
    }
}

#[derive(Debug, Clone, Deserialize)]
struct CursorSidecarEnvelope {
    samples: Vec<CursorSample>,
}

fn deserialize_double_option<'de, T, D>(deserializer: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Some(Option::<T>::deserialize(deserializer)?))
}

/// One reduced sample emitted in [`CursorTrackReport::points`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorTrackPoint {
    /// SOURCE seconds of the asset.
    pub at_sec: f64,
    /// Edited-timeline seconds (`addZoom` coordinate).
    /// - `None`: omitted from JSON because `virtualEqualsSource` is `true`
    /// - `Some(Some(sec))`: serialized as `"virtualSec": <sec>`
    /// - `Some(None)`: serialized as `"virtualSec": null` (no clip carries this instant)
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub virtual_sec: Option<Option<f64>>,
    pub cx: f64,
    pub cy: f64,
    /// Present only while hidden (`Some(false)`). Absent means visible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// Stable 0-based index per distinct pointer shape; omitted when `shape_count <= 1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<usize>,
    /// Present only when the sample is not a plain `"move"` (e.g. `"click"`, `"mouseup"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Present only when a trim range cuts this instant out of playback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trimmed: Option<bool>,
}

/// Reduced cursor track report matching v2.5 `CursorTrack`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorTrackReport {
    pub asset_id: String,
    pub sample_count: usize,
    pub point_count: usize,
    pub hz: f64,
    pub covered_sec: f64,
    pub shape_count: usize,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over_budget: Option<String>,
    pub virtual_equals_source: bool,
    pub time_base: String,
    pub points: Vec<CursorTrackPoint>,
}

/// Honest three-state result of reading an asset's cursor telemetry sidecar.
#[derive(Debug, Clone, PartialEq)]
pub enum CursorReadStatus {
    Ok(CursorTrackReport),
    /// Disk was checked and no sidecar file exists beside this asset.
    NoSidecar,
    /// Could not inspect or parse the sidecar (missing path, IO error, corrupt JSON).
    Unavailable(String),
}

impl CursorReadStatus {
    /// Format as the exact v2.5 `getCursorTrack` JSON payload (`available`, `reason`, `note`, ...).
    pub fn to_tool_json(&self, asset_id: &str) -> serde_json::Value {
        match self {
            Self::Ok(report) => {
                let mut map = match serde_json::to_value(report) {
                    Ok(serde_json::Value::Object(m)) => m,
                    _ => serde_json::Map::new(),
                };
                map.insert("available".into(), serde_json::Value::Bool(true));
                serde_json::Value::Object(map)
            }
            Self::NoSidecar => serde_json::json!({
                "available": false,
                "reason": "no-sidecar",
                "assetId": asset_id,
                "note": "Checked: this asset has no cursor-telemetry sidecar. That normally means it was imported rather than recorded with OpenScreen's cursor recorder. This is a fact about the asset, not a limit of yours.",
            }),
            Self::Unavailable(note) => serde_json::json!({
                "available": false,
                "reason": "unavailable",
                "assetId": asset_id,
                "note": note,
            }),
        }
    }
}

/// Options controlling Douglas-Peucker cursor track reduction.
#[derive(Debug, Clone)]
pub struct CursorTrackOptions {
    pub asset_id: String,
    pub duration_sec: f64,
    pub hz: f64,
    pub max_points: usize,
    pub epsilon: f64,
    pub max_gap_sec: f64,
}

impl CursorTrackOptions {
    pub fn new(asset_id: impl Into<String>, duration_sec: f64) -> Self {
        Self {
            asset_id: asset_id.into(),
            duration_sec,
            hz: DEFAULT_TRACK_HZ,
            max_points: DEFAULT_MAX_TRACK_POINTS,
            epsilon: DEFAULT_TRACK_EPSILON,
            max_gap_sec: DEFAULT_TRACK_MAX_GAP_SEC,
        }
    }
}

/// Iterative per-axis Douglas-Peucker simplification against time (`x(t)` or `y(t)`).
fn simplify_axis<F>(
    pts: &[CursorSample],
    value: F,
    from: usize,
    to: usize,
    eps: f64,
    kept: &mut BTreeSet<usize>,
) where
    F: Fn(&CursorSample) -> f64,
{
    let mut stack = vec![(from, to)];
    while let Some((lo, hi)) = stack.pop() {
        if hi <= lo + 1 {
            continue;
        }
        let t0 = pts[lo].time_ms;
        let span = pts[hi].time_ms - t0;
        let v0 = value(&pts[lo]);
        let dv = value(&pts[hi]) - v0;
        let mut worst = 0.0_f64;
        let mut worst_at: Option<usize> = None;
        for (idx, pt) in pts.iter().enumerate().take(hi).skip(lo + 1) {
            let k = if span == 0.0 {
                0.0
            } else {
                (pt.time_ms - t0) / span
            };
            let d = (value(pt) - (v0 + k * dv)).abs();
            if d > worst {
                worst = d;
                worst_at = Some(idx);
            }
        }
        if worst > eps {
            if let Some(split) = worst_at {
                kept.insert(split);
                stack.push((lo, split));
                stack.push((split, hi));
            }
        }
    }
}

/// Reduce raw cursor telemetry samples using per-axis Douglas-Peucker against time,
/// preserving visibility transitions, shape changes, clicks/non-move events, and parked anchors.
pub fn build_cursor_track(
    samples: &[CursorSample],
    clips: &[AxcutClip],
    trim_ranges: &[AxcutTrimRange],
    options: &CursorTrackOptions,
) -> CursorTrackReport {
    let ceiling_ms = if options.duration_sec.is_finite() && options.duration_sec > 0.0 {
        options.duration_sec * 1000.0
    } else {
        f64::INFINITY
    };

    let mut ordered: Vec<CursorSample> = samples
        .iter()
        .filter(|s| s.time_ms.is_finite() && s.cx.is_finite() && s.cy.is_finite())
        .cloned()
        .map(|mut s| {
            s.time_ms = s.time_ms.clamp(0.0, ceiling_ms);
            s
        })
        .collect();
    ordered.sort_by(|a, b| a.time_ms.total_cmp(&b.time_ms));

    let mut shape_index: HashMap<String, usize> = HashMap::new();
    for s in &ordered {
        if let Some(key) = s.effective_shape() {
            if !shape_index.contains_key(key) {
                let next_idx = shape_index.len();
                shape_index.insert(key.to_owned(), next_idx);
            }
        }
    }

    let covered_sec = ordered
        .last()
        .map(|s| round2(s.time_ms / 1000.0))
        .unwrap_or(0.0);

    let max_points = options.max_points;
    let wanted_hz = options.hz;
    let span_sec = if covered_sec > 0.0 { covered_sec } else { 1.0 };
    let mut max_gap_ms = options.max_gap_sec * 1000.0;
    let mut floor_points = (span_sec / (max_gap_ms / 1000.0)).ceil() as usize;
    let mut widened = false;
    if floor_points > max_points {
        max_gap_ms = if max_points > 0 {
            (span_sec / (max_points as f64)) * 1000.0
        } else {
            f64::INFINITY
        };
        floor_points = max_points;
        widened = true;
    }
    let hz = wanted_hz.min((max_points.saturating_sub(floor_points) as f64) / span_sec);
    let truncated = widened || hz < wanted_hz;
    let min_interval_ms = if hz > 0.0 {
        1000.0 / hz
    } else {
        f64::INFINITY
    };

    let mut mandatory = BTreeSet::new();
    if !ordered.is_empty() {
        mandatory.insert(0);
        mandatory.insert(ordered.len() - 1);
    }
    let mut last_shape = ordered.first().and_then(|s| s.effective_shape()).map(str::to_owned);
    let mut last_visible = ordered.first().is_none_or(|s| s.visible != Some(false));
    let mut last_mandatory_ms = ordered.first().map_or(0.0, |s| s.time_ms);

    for (i, s) in ordered.iter().enumerate() {
        let cur_shape = s.effective_shape();
        let shape_changed = cur_shape != last_shape.as_deref() && shape_index.len() > 1;
        let cur_visible = s.visible != Some(false);
        let visibility_changed = cur_visible != last_visible;
        let not_a_move = s
            .interaction_type
            .as_deref()
            .is_some_and(|k| !k.is_empty() && k != "move");
        let stale = s.time_ms - last_mandatory_ms >= max_gap_ms;
        if shape_changed || visibility_changed || not_a_move || stale {
            mandatory.insert(i);
            last_mandatory_ms = s.time_ms;
            last_shape = cur_shape.map(str::to_owned);
            last_visible = cur_visible;
        }
    }

    let mut kept = mandatory.clone();
    let anchors: Vec<usize> = mandatory.iter().copied().collect();
    for pair in anchors.windows(2) {
        simplify_axis(&ordered, |s| s.cx, pair[0], pair[1], options.epsilon, &mut kept);
        simplify_axis(&ordered, |s| s.cy, pair[0], pair[1], options.epsilon, &mut kept);
    }

    let mut keep: Vec<&CursorSample> = Vec::new();
    let mut last_emitted_ms = f64::NEG_INFINITY;
    for idx in kept {
        let s = &ordered[idx];
        if mandatory.contains(&idx) || s.time_ms - last_emitted_ms >= min_interval_ms {
            keep.push(s);
            last_emitted_ms = s.time_ms;
        }
    }

    let shifted = keep.iter().any(|s| {
        let at_sec = s.time_ms / 1000.0;
        let pos = locate_source_position(
            clips,
            at_sec,
            Some(options.asset_id.as_str()),
            LOCATE_SOURCE_EPSILON_SEC,
            None,
        );
        pos.is_none_or(|p| (p.virtual_time_sec - at_sec).abs() > 0.005)
    });

    let points: Vec<CursorTrackPoint> = keep
        .into_iter()
        .map(|s| {
            let at_sec = s.time_ms / 1000.0;
            let pos = locate_source_position(
                clips,
                at_sec,
                Some(options.asset_id.as_str()),
                LOCATE_SOURCE_EPSILON_SEC,
                None,
            );
            let virtual_sec = if shifted {
                Some(pos.map(|p| round2(p.virtual_time_sec)))
            } else {
                None
            };
            let visible = (s.visible == Some(false)).then_some(false);
            let shape = if shape_index.len() > 1 {
                s.effective_shape()
                    .and_then(|k| shape_index.get(k).copied())
            } else {
                None
            };
            let kind = s
                .interaction_type
                .as_deref()
                .filter(|k| !k.is_empty() && *k != "move")
                .map(ToOwned::to_owned);
            let trimmed = trim_ranges
                .iter()
                .any(|t| t.asset_id == options.asset_id && at_sec >= t.start_sec && at_sec <= t.end_sec)
                .then_some(true);
            CursorTrackPoint {
                at_sec: round2(at_sec),
                virtual_sec,
                cx: round3(s.cx),
                cy: round3(s.cy),
                visible,
                shape,
                kind,
                trimmed,
            }
        })
        .collect();

    let over_budget = (points.len() > max_points).then(|| {
        format!(
            "{} points for a ceiling of {}: the mandatory points are never dropped — the first \
             and last sample, pointer-shape and visibility changes, non-move events and the ends \
             of a parked run — and this recording has enough of them to land above the budget.",
            points.len(),
            max_points
        )
    });

    CursorTrackReport {
        asset_id: options.asset_id.clone(),
        sample_count: samples.len(),
        point_count: points.len(),
        hz: round2(hz),
        covered_sec,
        shape_count: shape_index.len(),
        truncated,
        over_budget,
        virtual_equals_source: !shifted,
        time_base: TIME_BASE_DESCRIPTION.to_owned(),
        points,
    }
}

/// Return deduplicated candidate sidecar file paths for `video_path`, following
/// `<video_path>.cursor.json` first, sibling `<stem>.cursor.json` conventions used across
/// `auto_zoom.rs` and `scene_assets.rs`, and `<video_path>.pointer.json` (painted-in system
/// cursor telemetry on Hyprland, used for auto-zoom/agent activity without drawing a second cursor).
pub fn sidecar_candidates_for(video_path: &Path) -> Vec<PathBuf> {
    let resolved = if video_path.is_absolute() {
        video_path.to_path_buf()
    } else {
        PathBuf::from(settings_store::resolve_bundled_asset_path(
            &video_path.to_string_lossy(),
        ))
    };
    let mut candidates = Vec::with_capacity(4);
    let direct = PathBuf::from(format!("{}.cursor.json", resolved.display()));
    candidates.push(direct);

    let with_ext = resolved.with_extension("cursor.json");
    if !candidates.contains(&with_ext) {
        candidates.push(with_ext);
    }
    if let (Some(parent), Some(stem)) = (
        resolved.parent(),
        resolved.file_stem().and_then(|s| s.to_str()),
    ) {
        let sibling = parent.join(format!("{stem}.cursor.json"));
        if !candidates.contains(&sibling) {
            candidates.push(sibling);
        }
    }
    let pointer = PathBuf::from(format!("{}.pointer.json", resolved.display()));
    if !candidates.contains(&pointer) {
        candidates.push(pointer);
    }
    candidates
}

fn parse_cursor_sidecar_str(raw: &str) -> Result<Vec<CursorSample>> {
    if let Ok(env) = serde_json::from_str::<CursorSidecarEnvelope>(raw) {
        return Ok(env.samples);
    }
    if let Ok(samples) = serde_json::from_str::<Vec<CursorSample>>(raw) {
        return Ok(samples);
    }
    bail!("Cursor sidecar JSON does not match expected envelope or sample array schema");
}

enum SidecarDiskProbe {
    Found(Vec<CursorSample>),
    Missing,
    Error(String),
}

fn inspect_sidecar_on_disk(video_path: Option<&Path>) -> SidecarDiskProbe {
    let Some(vp) = video_path.filter(|p| !p.as_os_str().is_empty()) else {
        return SidecarDiskProbe::Error("Asset has no video path to inspect.".into());
    };

    let candidates = sidecar_candidates_for(vp);
    let mut first_io_error: Option<String> = None;

    for cand in &candidates {
        match std::fs::metadata(cand) {
            Ok(meta) if meta.is_file() => {
                let raw = match std::fs::read_to_string(cand) {
                    Ok(text) => text,
                    Err(err) => {
                        return SidecarDiskProbe::Error(format!(
                            "Failed to read cursor sidecar {}: {err}",
                            cand.display()
                        ));
                    }
                };
                match parse_cursor_sidecar_str(&raw) {
                    Ok(samples) => {
                        return SidecarDiskProbe::Found(samples);
                    }
                    Err(err) => {
                        return SidecarDiskProbe::Error(format!(
                            "Failed to parse cursor sidecar {}: {err}",
                            cand.display()
                        ));
                    }
                }
            }
            Ok(_) => {
                first_io_error.get_or_insert_with(|| {
                    format!(
                        "Cursor sidecar path {} exists but is not a regular file",
                        cand.display()
                    )
                });
            }
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => {
                first_io_error.get_or_insert_with(|| {
                    format!(
                        "Could not inspect cursor sidecar {}: {err}",
                        cand.display()
                    )
                });
            }
        }
    }

    if let Some(err) = first_io_error {
        return SidecarDiskProbe::Error(err);
    }

    // Confirm the directory containing the video is actually accessible before claiming NoSidecar.
    let parent_dir = match vp.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    if !parent_dir.is_dir() {
        return SidecarDiskProbe::Error(format!(
            "Cannot inspect cursor sidecar: directory {} does not exist or is not accessible",
            parent_dir.display()
        ));
    }

    SidecarDiskProbe::Missing
}

/// Three-valued probe for `getCurrentDocument` (`assets[].hasCursorTelemetry`):
/// - `Some(true)`: sidecar exists on disk and parses cleanly
/// - `Some(false)`: disk directory was inspected and no sidecar exists
/// - `None`: not checkable (missing video path, inaccessible directory, IO/parse error)
pub fn probe_asset_cursor_telemetry(video_path: Option<&Path>) -> Option<bool> {
    match inspect_sidecar_on_disk(video_path) {
        SidecarDiskProbe::Found(_) => Some(true),
        SidecarDiskProbe::Missing => Some(false),
        SidecarDiskProbe::Error(_) => None,
    }
}

/// Read and reduce cursor telemetry for a video path into an honest [`CursorReadStatus`].
pub fn read_cursor_track_from_video_path(
    video_path: Option<&Path>,
    clips: &[AxcutClip],
    trim_ranges: &[AxcutTrimRange],
    options: &CursorTrackOptions,
) -> CursorReadStatus {
    match inspect_sidecar_on_disk(video_path) {
        SidecarDiskProbe::Found(samples) => {
            CursorReadStatus::Ok(build_cursor_track(&samples, clips, trim_ranges, options))
        }
        SidecarDiskProbe::Missing => CursorReadStatus::NoSidecar,
        SidecarDiskProbe::Error(reason) => CursorReadStatus::Unavailable(reason),
    }
}

/// Read and reduce cursor telemetry for a document asset (defaulting to primary / first asset).
pub fn read_document_cursor_track(
    doc: &AxcutDocument,
    asset_id: Option<&str>,
) -> Result<CursorReadStatus> {
    read_document_cursor_track_with_max_points(doc, asset_id, None)
}

/// Read and reduce cursor telemetry for a document asset with an optional `max_points` ceiling.
pub fn read_document_cursor_track_with_max_points(
    doc: &AxcutDocument,
    asset_id: Option<&str>,
    max_points: Option<usize>,
) -> Result<CursorReadStatus> {
    let resolved_id = asset_id
        .or(doc.project.primary_asset_id.as_deref())
        .or_else(|| doc.assets.first().map(|a| a.id.as_str()))
        .ok_or_else(|| {
            anyhow::anyhow!("Project has no assets — there is nothing to read telemetry for.")
        })?;
    let asset = doc
        .assets
        .iter()
        .find(|a| a.id == resolved_id)
        .ok_or_else(|| anyhow::anyhow!("Unknown asset: {resolved_id}"))?;
    let video_path = (!asset.original_path.is_empty()).then(|| Path::new(asset.original_path.as_str()));
    let mut opts = CursorTrackOptions::new(asset.id.clone(), asset.duration_sec.unwrap_or(0.0));
    if let Some(limit) = max_points {
        opts.max_points = limit.clamp(1, 2000);
    }
    Ok(read_cursor_track_from_video_path(
        video_path,
        &doc.timeline.clips,
        &doc.timeline.trim_ranges,
        &opts,
    ))
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn single_clip(timeline_start: f64, duration: f64) -> Vec<AxcutClip> {
        vec![serde_json::from_value(serde_json::json!({
            "id": "clip_1",
            "assetId": "asset_1",
            "sourceStartSec": 0.0,
            "sourceEndSec": duration,
            "timelineStartSec": timeline_start,
            "timelineEndSec": timeline_start + duration,
            "origin": "user"
        }))
        .unwrap()]
    }

    fn sweep(count: usize) -> Vec<CursorSample> {
        (0..count)
            .map(|i| CursorSample {
                time_ms: (i as f64) * 50.0,
                cx: 0.2 + (i as f64) * 0.001,
                cy: 0.5,
                visible: None,
                asset_id: Some("arrow".into()),
                cursor_type: None,
                shape: None,
                interaction_type: Some("move".into()),
            })
            .collect()
    }

    #[test]
    fn douglas_peucker_keeps_out_and_back_apex_clicks_and_visibility_flips() {
        // Out-and-back along constant y: path-space DP collapses this, per-axis time DP keeps apex!
        let mut samples: Vec<CursorSample> = (0..200)
            .map(|i| {
                let cx = if i <= 100 {
                    0.1 + (i as f64) * 0.008
                } else {
                    0.9 - ((i - 100) as f64) * 0.008
                };
                CursorSample {
                    time_ms: (i as f64) * 50.0,
                    cx,
                    cy: 0.5,
                    visible: Some(true),
                    asset_id: Some("arrow".into()),
                    cursor_type: None,
                    shape: None,
                    interaction_type: Some("move".into()),
                }
            })
            .collect();
        // Inject a click and a single-sample visibility hide + restore.
        samples[23].interaction_type = Some("click".into());
        samples[60].visible = Some(false);
        samples[61].visible = Some(true);

        let clips = single_clip(0.0, 60.0);
        let opts = CursorTrackOptions::new("asset_1", 60.0);
        let report = build_cursor_track(&samples, &clips, &[], &opts);

        assert!(report.virtual_equals_source);
        // Apex survives.
        let max_cx = report.points.iter().map(|p| p.cx).fold(0.0_f64, f64::max);
        assert!(max_cx > 0.85, "apex dropped: max_cx={max_cx}");
        // Click preserved.
        let click = report
            .points
            .iter()
            .find(|p| p.kind.as_deref() == Some("click"))
            .expect("click must survive DP");
        assert!((click.at_sec - 23.0 * 0.05).abs() < 1e-6);
        // Visibility transition (both hide and restore) preserved.
        let hidden = report
            .points
            .iter()
            .find(|p| (p.at_sec - 60.0 * 0.05).abs() < 1e-6)
            .expect("hide sample must survive");
        assert_eq!(hidden.visible, Some(false));
        let restored = report
            .points
            .iter()
            .find(|p| (p.at_sec - 61.0 * 0.05).abs() < 1e-6)
            .expect("restore sample must survive");
        assert_eq!(restored.visible, None);
        // virtualSec omitted when virtualEqualsSource is true.
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["virtualEqualsSource"], true);
        assert!(json["points"][0].get("virtualSec").is_none());
    }

    #[test]
    fn emits_virtual_sec_when_shifted_or_unplaced_and_marks_trimmed_points() {
        let samples = sweep(100);
        let shifted_clips = single_clip(12.0, 60.0);
        let trims = vec![openscreen_core::document::AxcutTrimRange {
            id: "t1".into(),
            asset_id: "asset_1".into(),
            clip_id: Some("clip_1".into()),
            start_sec: 1.0,
            end_sec: 3.0,
            reason: "cut".into(),
            origin: openscreen_core::document::RegionOrigin::User,
        }];
        let opts = CursorTrackOptions::new("asset_1", 60.0);
        let report = build_cursor_track(&samples, &shifted_clips, &trims, &opts);

        assert!(!report.virtual_equals_source);
        assert_eq!(report.points[0].virtual_sec, Some(Some(12.0)));
        let trimmed_pts: Vec<_> = report
            .points
            .iter()
            .filter(|p| p.at_sec >= 1.0 && p.at_sec <= 3.0)
            .collect();
        assert!(!trimmed_pts.is_empty());
        assert!(trimmed_pts.iter().all(|p| p.trimmed == Some(true)));

        // Unplaced clips -> virtualSec serializes explicitly as JSON null.
        let unplaced = build_cursor_track(&samples, &[], &[], &opts);
        assert!(!unplaced.virtual_equals_source);
        let json = serde_json::to_value(&unplaced).unwrap();
        assert!(json["points"][0].get("virtualSec").unwrap().is_null());
    }

    #[test]
    fn honest_no_sidecar_vs_unavailable_and_three_valued_probe() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen-cursor-probe-{}-{}",
            std::process::id(),
            openscreen_core::store::next_unique_id("t")
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let clips = single_clip(0.0, 10.0);
        let opts = CursorTrackOptions::new("asset_1", 10.0);

        // 1. Missing video path -> Unavailable & probe None.
        assert_eq!(probe_asset_cursor_telemetry(None), None);
        assert!(matches!(
            read_cursor_track_from_video_path(None, &clips, &[], &opts),
            CursorReadStatus::Unavailable(_)
        ));

        // 2. Nonexistent directory -> Unavailable & probe None (never false!).
        let offline = dir.join("unmounted_subdir").join("clip.mp4");
        assert_eq!(probe_asset_cursor_telemetry(Some(&offline)), None);
        assert!(matches!(
            read_cursor_track_from_video_path(Some(&offline), &clips, &[], &opts),
            CursorReadStatus::Unavailable(_)
        ));

        // 3. Existing directory, video present, sidecar genuinely absent -> NoSidecar & probe Some(false).
        let imported = dir.join("imported.mp4");
        std::fs::write(&imported, b"stub").unwrap();
        assert_eq!(probe_asset_cursor_telemetry(Some(&imported)), Some(false));
        assert_eq!(
            read_cursor_track_from_video_path(Some(&imported), &clips, &[], &opts),
            CursorReadStatus::NoSidecar
        );

        // 4. Corrupt/unparseable sidecar -> Unavailable & probe None (never NoSidecar!).
        let broken_vid = dir.join("broken.mp4");
        std::fs::write(&broken_vid, b"stub").unwrap();
        std::fs::write(format!("{}.cursor.json", broken_vid.display()), b"{not valid json")
            .unwrap();
        assert_eq!(probe_asset_cursor_telemetry(Some(&broken_vid)), None);
        let broken_status =
            read_cursor_track_from_video_path(Some(&broken_vid), &clips, &[], &opts);
        assert!(matches!(broken_status, CursorReadStatus::Unavailable(_)));
        assert_eq!(broken_status.to_tool_json("asset_1")["reason"], "unavailable");

        // 5. Valid sidecar (<video>.cursor.json) -> Ok & probe Some(true).
        let good_vid = dir.join("take.mp4");
        std::fs::write(&good_vid, b"stub").unwrap();
        std::fs::write(
            format!("{}.cursor.json", good_vid.display()),
            serde_json::json!({
                "version": 2,
                "samples": [
                    { "timeMs": 0, "cx": 0.2, "cy": 0.3, "visible": true, "assetId": "arrow", "interactionType": "move" },
                    { "timeMs": 500, "cx": 0.6, "cy": 0.7, "visible": true, "assetId": "hand", "interactionType": "click" },
                    { "timeMs": 1000, "cx": 0.6, "cy": 0.7, "visible": false, "assetId": "hand", "interactionType": "move" }
                ]
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(probe_asset_cursor_telemetry(Some(&good_vid)), Some(true));
        let ok_status = read_cursor_track_from_video_path(Some(&good_vid), &clips, &[], &opts);
        match &ok_status {
            CursorReadStatus::Ok(rep) => {
                assert_eq!(rep.sample_count, 3);
                assert_eq!(rep.shape_count, 2);
                assert_eq!(rep.point_count, 3);
            }
            other => panic!("expected Ok, got {other:?}"),
        }
        assert_eq!(ok_status.to_tool_json("asset_1")["available"], true);

        // 6. Sibling `<stem>.cursor.json` naming convention also discovered.
        let sibling_vid = dir.join("sibling.mp4");
        std::fs::write(&sibling_vid, b"stub").unwrap();
        std::fs::write(
            dir.join("sibling.cursor.json"),
            r#"[{"timeMs": 100, "cx": 0.5, "cy": 0.5}]"#,
        )
        .unwrap();
        assert_eq!(probe_asset_cursor_telemetry(Some(&sibling_vid)), Some(true));

        // 7. Painted-in `<video>.pointer.json` fallback (Hyprland system-cursor takes).
        let pointer_vid = dir.join("painted.mp4");
        std::fs::write(&pointer_vid, b"stub").unwrap();
        std::fs::write(
            format!("{}.pointer.json", pointer_vid.display()),
            r#"{"version":2,"samples":[{"timeMs":10,"cx":0.25,"cy":0.75,"interactionType":"click"}]}"#,
        )
        .unwrap();
        assert_eq!(probe_asset_cursor_telemetry(Some(&pointer_vid)), Some(true));
        let ptr_status = read_cursor_track_from_video_path(Some(&pointer_vid), &clips, &[], &opts);
        match ptr_status {
            CursorReadStatus::Ok(rep) => {
                assert_eq!(rep.sample_count, 1);
                assert_eq!(rep.points[0].kind.as_deref(), Some("click"));
            }
            other => panic!("expected Ok from .pointer.json, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn budget_truncation_over_budget_and_shape_preservation() {
        let clips = single_clip(0.0, 2400.0);
        // 40 minutes at 20 Hz = 48,000 samples -> truncated rate stays near maxPoints=400.
        let long_samples = sweep(48_000);
        let long_opts = CursorTrackOptions::new("asset_1", 2400.0);
        let long_track = build_cursor_track(&long_samples, &clips, &[], &long_opts);
        assert!(long_track.truncated);
        assert!(long_track.hz < DEFAULT_TRACK_HZ);
        assert!(long_track.point_count <= 420);

        // Normal sweep stays within budget -> overBudget is None.
        let normal_track = build_cursor_track(
            &sweep(400),
            &clips,
            &[],
            &CursorTrackOptions::new("asset_1", 60.0),
        );
        assert!(normal_track.over_budget.is_none());

        // Single shape omits `shape` field on points.
        assert_eq!(long_track.shape_count, 1);
        assert!(long_track.points.iter().all(|p| p.shape.is_none()));

        // Alternating shapes force every sample mandatory -> overBudget triggers honestly.
        let flipping: Vec<CursorSample> = (0..200)
            .map(|i| CursorSample {
                time_ms: (i as f64) * 50.0,
                cx: 0.2 + (i as f64) * 0.001,
                cy: 0.5,
                visible: None,
                asset_id: Some(if i % 2 == 0 { "arrow" } else { "text" }.into()),
                cursor_type: None,
                shape: None,
                interaction_type: Some("move".into()),
            })
            .collect();
        let mut tight_opts = CursorTrackOptions::new("asset_1", 60.0);
        tight_opts.max_points = 20;
        let over = build_cursor_track(&flipping, &clips, &[], &tight_opts);
        assert!(over.point_count > 20);
        assert!(over.truncated);
        assert!(over
            .over_budget
            .as_deref()
            .is_some_and(|m| m.contains("ceiling of 20")));
    }

    #[test]
    fn read_document_cursor_track_resolves_primary_asset() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen-doc-cursor-{}-{}",
            std::process::id(),
            openscreen_core::store::next_unique_id("t")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let vid = dir.join("rec.mp4");
        std::fs::write(&vid, b"stub").unwrap();
        std::fs::write(
            format!("{}.cursor.json", vid.display()),
            r#"{"version":2,"samples":[{"timeMs":0,"cx":0.1,"cy":0.2},{"timeMs":1000,"cx":0.9,"cy":0.8,"interactionType":"click"}]}"#,
        )
        .unwrap();

        let mut doc = openscreen_core::document::create_empty_document(
            "ct_doc",
            "Cursor Doc",
            "2026-12-26T00:00:00Z",
        );
        doc.project.primary_asset_id = Some("a1".into());
        doc.assets.push(
            serde_json::from_value(serde_json::json!({
                "id": "a1",
                "kind": "video",
                "label": "rec.mp4",
                "originalPath": vid.to_string_lossy().into_owned(),
                "durationSec": 2.0
            }))
            .unwrap(),
        );
        doc.timeline.clips.push(
            serde_json::from_value(serde_json::json!({
                "id": "c1",
                "assetId": "a1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 2.0,
                "timelineStartSec": 0.0,
                "timelineEndSec": 2.0,
                "origin": "user"
            }))
            .unwrap(),
        );

        let status = read_document_cursor_track(&doc, None).unwrap();
        assert!(matches!(status, CursorReadStatus::Ok(ref r) if r.point_count == 2));
        assert!(read_document_cursor_track(&doc, Some("unknown_id")).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
