//! Mid-recording timeline markers (Screen Studio Recording Flags, PR #1575).
//!
//! Single source of truth for:
//! - `<video>.markers.json` sidecar I/O (losslessly accepts both v2.5 `{ "markers": [ms, ...] }`
//!   and structured `{ "version": 1, "markers": [{ "id", "tMs", "label", "color" }] }`)
//! - Document storage (`AxcutDocument.markers` + backward-compatible fallback to
//!   `legacyEditor.timelineMarkers`)
//! - Projection of source-clock markers onto active timeline clips (omitting trimmed-out ranges)
//! - Fractional-second safe timestamp formatting (`0:00`, `0:59`, `1:00:00`)

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::{AxcutClip, AxcutDocument, AxcutTrimRange};
use crate::store::{next_unique_id, write_file_atomic};
use crate::timeline::{resolve_playback_segments, segment_raw_span_sec};

pub const MARKERS_SIDECAR_VERSION: u32 = 1;

/// One timeline marker anchored to a recording asset's source clock (`t_ms`, pause-excluded).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutTimelineMarker {
    pub id: String,
    pub asset_id: String,
    pub t_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// One entry serialized inside `<video>.markers.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarMarkerEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub t_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum RawSidecarMarkerItem {
    PlainMs(f64),
    Structured(SidecarMarkerEntry),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSidecarMarkersFile {
    #[serde(default)]
    markers: Vec<RawSidecarMarkerItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CanonicalSidecarMarkersFile<'a> {
    version: u32,
    markers: &'a [SidecarMarkerEntry],
}

/// A marker projected onto the editor's raw timeline ruler.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectedTimelineMarker {
    pub id: String,
    pub asset_id: String,
    pub clip_id: String,
    pub t_ms: f64,
    pub raw_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub formatted_time: String,
}

/// Canonical sidecar path next to a recorded screen video (`<video>.markers.json`).
pub fn markers_sidecar_path(video_path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.markers.json", video_path.display()))
}

/// Normalize a raw millisecond timestamp: reject NaN/Inf/negative, round to nearest whole ms.
pub fn normalize_marker_ms(t_ms: f64) -> Option<f64> {
    if !t_ms.is_finite() || t_ms < 0.0 {
        return None;
    }
    Some(t_ms.round())
}

/// Format a recording-time marker timestamp (in ms) cleanly for ruler tooltips (`M:SS` or `H:MM:SS`).
///
/// Rounds fractional milliseconds BEFORE splitting into hours/minutes/seconds so values like
/// `59_700 ms` format as `1:00` rather than `0:60`, and clamps non-finite/negative inputs to `0:00`.
pub fn format_marker_time(t_ms: f64) -> String {
    if !t_ms.is_finite() || t_ms <= 0.0 {
        return "0:00".to_string();
    }
    let total_sec = (t_ms / 1000.0).round().max(0.0) as u64;
    let h = total_sec / 3600;
    let m = (total_sec % 3600) / 60;
    let s = total_sec % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Write recording markers atomically to `<video>.markers.json`, sorted ascending by `t_ms`.
/// Drops invalid (non-finite or negative) entries. Does nothing if no valid markers remain.
pub fn write_markers_sidecar(video_path: &Path, markers: &[SidecarMarkerEntry]) -> Result<bool> {
    let mut clean: Vec<SidecarMarkerEntry> = markers
        .iter()
        .filter_map(|m| {
            let t_ms = normalize_marker_ms(m.t_ms)?;
            let label = m
                .label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let color = m
                .color
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            Some(SidecarMarkerEntry {
                id: m.id.clone(),
                t_ms,
                label,
                color,
            })
        })
        .collect();
    if clean.is_empty() {
        return Ok(false);
    }
    clean.sort_by(|a, b| a.t_ms.total_cmp(&b.t_ms));
    let sidecar = markers_sidecar_path(video_path);
    if let Some(parent) = sidecar.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create markers dir {}", parent.display()))?;
        }
    }
    let payload = CanonicalSidecarMarkersFile {
        version: MARKERS_SIDECAR_VERSION,
        markers: &clean,
    };
    let json = serde_json::to_string_pretty(&payload)?;
    write_file_atomic(&sidecar, json.as_bytes())?;
    Ok(true)
}

/// Read `<video>.markers.json` beside `video_path`.
///
/// Accepts both v2.5 flat arrays (`{"markers": [1200, 4500]}`) and v3 structured entries
/// (`{"version": 1, "markers": [{"id": "...", "tMs": 1200, "label": "Mistake"}]}`).
/// Missing or malformed files return an empty list (best-effort sidecar convention).
pub fn read_markers_sidecar(video_path: &Path) -> Vec<SidecarMarkerEntry> {
    let candidates = [
        markers_sidecar_path(video_path),
        video_path.with_extension("markers.json"),
    ];
    for path in candidates {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<RawSidecarMarkersFile>(&raw) else {
            continue;
        };
        let mut out: Vec<SidecarMarkerEntry> = parsed
            .markers
            .into_iter()
            .filter_map(|item| match item {
                RawSidecarMarkerItem::PlainMs(ms) => normalize_marker_ms(ms).map(|t_ms| {
                    SidecarMarkerEntry {
                        id: None,
                        t_ms,
                        label: None,
                        color: None,
                    }
                }),
                RawSidecarMarkerItem::Structured(entry) => {
                    let t_ms = normalize_marker_ms(entry.t_ms)?;
                    let label = entry
                        .label
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    let color = entry
                        .color
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    Some(SidecarMarkerEntry {
                        id: entry.id,
                        t_ms,
                        label,
                        color,
                    })
                }
            })
            .collect();
        out.sort_by(|a, b| a.t_ms.total_cmp(&b.t_ms));
        return out;
    }
    Vec::new()
}

/// Convert sidecar entries into document markers bound to `asset_id`.
pub fn sidecar_entries_to_doc_markers(
    asset_id: &str,
    entries: &[SidecarMarkerEntry],
) -> Vec<AxcutTimelineMarker> {
    entries
        .iter()
        .filter_map(|e| {
            let t_ms = normalize_marker_ms(e.t_ms)?;
            Some(AxcutTimelineMarker {
                id: e
                    .id
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| next_unique_id("mkr")),
                asset_id: asset_id.to_owned(),
                t_ms,
                label: e.label.clone(),
                color: e.color.clone(),
            })
        })
        .collect()
}

/// Import any `<video>.markers.json` sidecar for `asset_id` directly onto `doc.markers`
/// (idempotent by `(asset_id, rounded t_ms)`). Returns the number of newly added markers.
pub fn import_markers_sidecar_into_document(
    doc: &mut AxcutDocument,
    asset_id: &str,
    video_path: &Path,
) -> usize {
    let entries = read_markers_sidecar(video_path);
    if entries.is_empty() {
        return 0;
    }
    let existing: HashSet<(String, i64)> = doc
        .markers
        .iter()
        .map(|m| (m.asset_id.clone(), m.t_ms.round() as i64))
        .collect();
    let incoming = sidecar_entries_to_doc_markers(asset_id, &entries);
    let mut added = 0;
    for marker in incoming {
        let key = (marker.asset_id.clone(), marker.t_ms.round() as i64);
        if !existing.contains(&key) {
            doc.markers.push(marker);
            added += 1;
        }
    }
    doc.markers.sort_by(|a, b| a.t_ms.total_cmp(&b.t_ms));
    added
}

/// Read all markers carried by a document: canonical `doc.markers` plus any v2.5 legacy
/// `legacyEditor.timelineMarkers` entries not already present in `doc.markers`.
pub fn collect_document_markers(doc: &AxcutDocument) -> Vec<AxcutTimelineMarker> {
    let mut out = Vec::with_capacity(doc.markers.len());
    let mut seen_ids = HashSet::new();
    let mut seen_asset_ms = HashSet::new();

    for m in &doc.markers {
        let Some(t_ms) = normalize_marker_ms(m.t_ms) else {
            continue;
        };
        if m.asset_id.trim().is_empty() {
            continue;
        }
        seen_ids.insert(m.id.clone());
        seen_asset_ms.insert((m.asset_id.clone(), t_ms as i64));
        let mut normalized = m.clone();
        normalized.t_ms = t_ms;
        out.push(normalized);
    }

    if let Some(arr) = doc
        .legacy_editor
        .as_ref()
        .and_then(|v| v.get("timelineMarkers"))
        .and_then(Value::as_array)
    {
        for (idx, item) in arr.iter().enumerate() {
            let Some(t_ms) = item.get("tMs").and_then(Value::as_f64).and_then(normalize_marker_ms)
            else {
                continue;
            };
            let asset_id = item
                .get("assetId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| doc.project.primary_asset_id.clone())
                .or_else(|| doc.assets.first().map(|a| a.id.clone()));
            let Some(asset_id) = asset_id else {
                continue;
            };
            if seen_asset_ms.contains(&(asset_id.clone(), t_ms as i64)) {
                continue;
            }
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("legacy_mkr_{idx}_{}", t_ms as i64));
            if !seen_ids.insert(id.clone()) {
                continue;
            }
            seen_asset_ms.insert((asset_id.clone(), t_ms as i64));
            out.push(AxcutTimelineMarker {
                id,
                asset_id,
                t_ms,
                label: item
                    .get("label")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                color: item
                    .get("color")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            });
        }
    }

    out.sort_by(|a, b| a.t_ms.total_cmp(&b.t_ms));
    out
}

/// Project markers stored in recording (source) time onto the active raw timeline ruler.
///
/// Matches PR #1575 `projectTimelineMarkers`: a marker inside a trimmed-out range (or outside
/// any clip's source window) lands nowhere and is omitted; a marker inside a duplicated clip
/// appears at each kept occurrence.
pub fn project_timeline_markers_for_layout(
    markers: &[AxcutTimelineMarker],
    clips: &[AxcutClip],
    trim_ranges: &[AxcutTrimRange],
) -> Vec<ProjectedTimelineMarker> {
    if markers.is_empty() || clips.is_empty() {
        return Vec::new();
    }
    let kept = resolve_playback_segments(clips, trim_ranges);
    let mut projected = Vec::new();
    const EPS: f64 = 1e-4;

    for marker in markers {
        let Some(t_ms) = normalize_marker_ms(marker.t_ms) else {
            continue;
        };
        let src_sec = t_ms / 1000.0;
        let formatted_time = format_marker_time(t_ms);

        for seg in &kept {
            if seg.asset_id != marker.asset_id {
                continue;
            }
            let seg_end = seg
                .source_end_sec
                .unwrap_or(seg.source_start_sec + (seg.timeline_end_sec - seg.timeline_start_sec));
            if src_sec + EPS < seg.source_start_sec || src_sec > seg_end + EPS {
                continue;
            }
            let raw_span = segment_raw_span_sec(seg, clips);
            let offset = (src_sec - seg.source_start_sec).clamp(0.0, (seg_end - seg.source_start_sec).max(0.0));
            let raw_sec = raw_span.start_sec + offset;
            projected.push(ProjectedTimelineMarker {
                id: marker.id.clone(),
                asset_id: marker.asset_id.clone(),
                clip_id: seg.id.clone(),
                t_ms,
                raw_sec,
                label: marker.label.clone(),
                color: marker.color.clone(),
                formatted_time: formatted_time.clone(),
            });
        }
    }

    projected.sort_by(|a, b| a.raw_sec.total_cmp(&b.raw_sec));
    projected
}

/// Convenience wrapper projecting all markers of `doc` onto the raw timeline ruler.
pub fn project_timeline_markers(doc: &AxcutDocument) -> Vec<ProjectedTimelineMarker> {
    let all = collect_document_markers(doc);
    project_timeline_markers_for_layout(&all, &doc.timeline.clips, &doc.timeline.trim_ranges)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{create_empty_document, AssetKind, AxcutAsset, RegionOrigin};

    #[test]
    fn format_marker_time_rounds_fractional_seconds_and_clamps_invalid() {
        assert_eq!(format_marker_time(0.0), "0:00");
        assert_eq!(format_marker_time(59_499.0), "0:59");
        assert_eq!(format_marker_time(59_700.0), "1:00");
        assert_eq!(format_marker_time(3_599_499.0), "59:59");
        assert_eq!(format_marker_time(3_599_700.0), "1:00:00");
        assert_eq!(format_marker_time(3_600_700.0), "1:00:01");
        assert_eq!(format_marker_time(f64::NAN), "0:00");
        assert_eq!(format_marker_time(f64::INFINITY), "0:00");
        assert_eq!(format_marker_time(-500.0), "0:00");
    }

    #[test]
    fn sidecar_roundtrip_and_v25_flat_array_compatibility() {
        let dir = std::env::temp_dir().join(format!("os_mkr_test_{}", next_unique_id("m")));
        fs::create_dir_all(&dir).unwrap();
        let video = dir.join("take.mp4");
        fs::write(&video, b"mp4").unwrap();

        // 1. Canonical structured write & read (sorted ascending, drops invalid entries)
        let written = write_markers_sidecar(
            &video,
            &[
                SidecarMarkerEntry {
                    id: Some("m2".into()),
                    t_ms: 4500.4,
                    label: Some("  Mistake  ".into()),
                    color: None,
                },
                SidecarMarkerEntry {
                    id: Some("bad".into()),
                    t_ms: -10.0,
                    label: None,
                    color: None,
                },
                SidecarMarkerEntry {
                    id: Some("m1".into()),
                    t_ms: 1200.6,
                    label: None,
                    color: Some("#f59e0b".into()),
                },
            ],
        )
        .unwrap();
        assert!(written);
        let read = read_markers_sidecar(&video);
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].t_ms, 1201.0);
        assert_eq!(read[0].color.as_deref(), Some("#f59e0b"));
        assert_eq!(read[1].t_ms, 4500.0);
        assert_eq!(read[1].label.as_deref(), Some("Mistake"));

        // 2. v2.5 flat numeric array `{ "markers": [3000, 1000, -5] }`
        let sidecar = markers_sidecar_path(&video);
        fs::write(&sidecar, r#"{"markers":[3000, 1000, -5]}"#).unwrap();
        let legacy_read = read_markers_sidecar(&video);
        assert_eq!(legacy_read.len(), 2);
        assert_eq!(legacy_read[0].t_ms, 1000.0);
        assert_eq!(legacy_read[1].t_ms, 3000.0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn projection_maps_kept_footage_and_hides_trimmed_markers() {
        let mut doc = create_empty_document("mkr_proj", "Markers", "2026-12-28T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "take.mp4".into(),
            original_path: "/tmp/take.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(20.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(20.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 20.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "take".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: "tr1".into(),
            asset_id: "a1".into(),
            clip_id: Some("c1".into()),
            start_sec: 4.0,
            end_sec: 8.0,
            reason: "cut".into(),
            origin: RegionOrigin::User,
        });
        doc.markers = vec![
            AxcutTimelineMarker {
                id: "m1".into(),
                asset_id: "a1".into(),
                t_ms: 2_000.0,
                label: Some("Intro".into()),
                color: None,
            },
            AxcutTimelineMarker {
                id: "m_cut".into(),
                asset_id: "a1".into(),
                t_ms: 6_000.0,
                label: Some("Trimmed".into()),
                color: None,
            },
            AxcutTimelineMarker {
                id: "m2".into(),
                asset_id: "a1".into(),
                t_ms: 12_000.0,
                label: None,
                color: None,
            },
        ];

        let projected = project_timeline_markers(&doc);
        assert_eq!(projected.len(), 2);
        assert_eq!(projected[0].id, "m1");
        assert!((projected[0].raw_sec - 2.0).abs() < 1e-4);
        assert_eq!(projected[0].formatted_time, "0:02");
        assert_eq!(projected[1].id, "m2");
        assert!((projected[1].raw_sec - 12.0).abs() < 1e-4);
        assert_eq!(projected[1].formatted_time, "0:12");
    }
}
