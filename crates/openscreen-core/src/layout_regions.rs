//! Source-anchored layout region partition & authoring helpers.
//!
//! 1:1 port of Legacy v2.5.0 `src/lib/ai-edition/document/layout.ts` and `src/lib/layoutTypes.ts`.
//! Kept 100% OS-independent in `openscreen-core` so Windows, macOS, Linux, and MCP share one SSOT.

use serde_json::{Map, Value};

use crate::document::{
    AxcutClip, AxcutDocument, LayoutPreset, LayoutRegion, LegacyCameraMetadata, SourceEnvelope,
};
use crate::store::next_unique_id;
use crate::timeline::{
    anchored_to_raw_span_sec, coalesce_regions_for_ruler, ventilate_span_across_clips,
    ClipAnchorSpan, RegionPill, RegionPillOptions, RulerRegion, DEFAULT_COALESCE_EPSILON_SEC,
};

/// Shared smoothstep transition duration (seconds) between adjacent layout regions.
pub const LAYOUT_TRANSITION_SECONDS: f64 = 0.2;

const EPSILON_SEC: f64 = 0.001;

/// Canonical ordering of the 5 layout presets in both the toolbar popover and Inspector.
pub const LAYOUT_PRESETS: [LayoutPreset; 5] = [
    LayoutPreset::PictureInPicture,
    LayoutPreset::DualFrame,
    LayoutPreset::VerticalStack,
    LayoutPreset::CameraOnly,
    LayoutPreset::NoWebcam,
];

pub fn parse_layout_preset(raw: &str) -> Option<LayoutPreset> {
    match raw {
        "picture-in-picture" => Some(LayoutPreset::PictureInPicture),
        "dual-frame" => Some(LayoutPreset::DualFrame),
        "vertical-stack" => Some(LayoutPreset::VerticalStack),
        "camera-only" => Some(LayoutPreset::CameraOnly),
        "no-webcam" => Some(LayoutPreset::NoWebcam),
        _ => None,
    }
}

pub fn is_webcam_block_layout(preset: LayoutPreset) -> bool {
    matches!(preset, LayoutPreset::DualFrame | LayoutPreset::VerticalStack)
}

pub fn resolve_webcam_layout_preset(preset: LayoutPreset, has_camera: bool) -> LayoutPreset {
    if has_camera {
        preset
    } else {
        LayoutPreset::NoWebcam
    }
}

pub fn resolve_webcam_reactive_zoom(preset: LayoutPreset, enabled: bool) -> bool {
    enabled && preset == LayoutPreset::PictureInPicture
}

pub fn default_layout_preset(doc: &AxcutDocument) -> LayoutPreset {
    doc.legacy_editor
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|m| m.get("webcamLayoutPreset"))
        .and_then(Value::as_str)
        .and_then(parse_layout_preset)
        .unwrap_or(LayoutPreset::PictureInPicture)
}

pub fn clip_has_camera(doc: &AxcutDocument, clip: &AxcutClip) -> bool {
    doc.assets
        .iter()
        .find(|a| a.id == clip.asset_id)
        .and_then(|a| a.camera_track.as_ref())
        .is_some_and(|c| c.visible && !c.source_path.trim().is_empty())
}

pub fn clip_has_camera_at(doc: &AxcutDocument, time_sec: f64) -> bool {
    if let Some(clip) = doc
        .timeline
        .clips
        .iter()
        .find(|c| time_sec >= c.timeline_start_sec && time_sec < c.timeline_end_sec)
        .or_else(|| {
            doc.timeline
                .clips
                .last()
                .filter(|c| (time_sec - c.timeline_end_sec).abs() <= 0.05)
        })
    {
        clip_has_camera(doc, clip)
    } else {
        false
    }
}

pub fn span_has_camera(doc: &AxcutDocument, start_sec: f64, end_sec: f64) -> bool {
    doc.timeline
        .clips
        .iter()
        .any(|c| c.timeline_end_sec > start_sec && c.timeline_start_sec < end_sec && clip_has_camera(doc, c))
}

impl RulerRegion for LayoutRegion {
    fn region_id(&self) -> &str {
        &self.id
    }
    fn start_ms(&self) -> f64 {
        self.start_ms
    }
    fn end_ms(&self) -> f64 {
        self.end_ms
    }
    fn clip_id(&self) -> Option<&str> {
        self.clip_id.as_deref()
    }
    fn source_start_sec(&self) -> Option<f64> {
        self.source_start_sec
    }
    fn source_end_sec(&self) -> Option<f64> {
        self.source_end_sec
    }
    fn identity_key(&self) -> String {
        let mut map = Map::new();
        map.insert("preset".to_owned(), Value::String(self.preset.as_str().to_owned()));
        if let Some(ref lc) = self.legacy_camera {
            map.insert(
                "legacyCamera".to_owned(),
                serde_json::to_value(lc).unwrap_or(Value::Null),
            );
        }
        crate::timeline::region_identity_key(&map)
    }
}

fn has_complete_clip_anchor(region: &LayoutRegion) -> bool {
    region.clip_id.as_deref().is_some_and(|s| !s.is_empty())
        && region.source_start_sec.is_some_and(f64::is_finite)
        && region.source_end_sec.is_some_and(f64::is_finite)
}

fn raw_region(region: &LayoutRegion, clips: &[AxcutClip]) -> Option<LayoutRegion> {
    if !has_complete_clip_anchor(region) {
        return Some(region.clone());
    }
    let span = anchored_to_raw_span_sec(
        region.clip_id.as_deref()?,
        region.source_start_sec?,
        region.source_end_sec?,
        clips,
    )?;
    let mut next = region.clone();
    next.start_ms = span.start_sec * 1000.0;
    next.end_ms = span.end_sec * 1000.0;
    Some(next)
}

fn parse_legacy_camera_regions(doc: &AxcutDocument) -> Vec<LayoutRegion> {
    let Some(arr) = doc
        .legacy_editor
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|m| m.get("cameraFullscreenRegions"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| {
            let obj = v.as_object()?;
            let start_ms = obj.get("startMs").and_then(Value::as_f64)?;
            let end_ms = obj.get("endMs").and_then(Value::as_f64)?;
            if !start_ms.is_finite() || !end_ms.is_finite() || end_ms <= start_ms {
                return None;
            }
            Some(LayoutRegion {
                id: obj
                    .get("id")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| next_unique_id("layout")),
                start_ms,
                end_ms,
                clip_id: obj.get("clipId").and_then(Value::as_str).map(ToOwned::to_owned),
                source_start_sec: obj.get("sourceStartSec").and_then(Value::as_f64),
                source_end_sec: obj.get("sourceEndSec").and_then(Value::as_f64),
                preset: LayoutPreset::CameraOnly,
                legacy_camera: None,
                follows_default: false,
            })
        })
        .collect()
}

/// Complete, non-overlapping source-anchored layout partition across all clips.
/// Missing/new clip windows inherit the document default; existing fragments stay clip-anchored.
pub fn materialize_layouts(doc: &AxcutDocument) -> Vec<LayoutRegion> {
    let clips = &doc.timeline.clips;
    let fallback = default_layout_preset(doc);
    let stored = doc.layout_regions.as_deref().unwrap_or(&[]);
    let old_camera = if stored.is_empty() {
        parse_legacy_camera_regions(doc)
    } else {
        Vec::new()
    };

    let mut result: Vec<LayoutRegion> = Vec::new();
    for clip in clips {
        let prev_clip_preset = result.last().map(|r| r.preset);
        let clip_end_src = clip.resolved_source_end_sec();
        let start = clip.timeline_start_sec * 1000.0;
        let end = (clip.timeline_start_sec + clip_end_src - clip.source_start_sec) * 1000.0;
        if end <= start {
            continue;
        }
        let regions: Vec<LayoutRegion> = stored
            .iter()
            .filter_map(|region| {
                if region.clip_id.as_deref().is_some_and(|cid| cid != clip.id) {
                    return None;
                }
                let raw = raw_region(region, clips)?;
                (raw.end_ms > start && raw.start_ms < end).then_some(raw)
            })
            .collect();
        // Inserted-speech clips are layout-agnostic SSOT clips: when no explicit layout region is
        // anchored to the inserted clip itself, seamlessly carry the active layout overlay from
        // the immediately preceding clip boundary (e.g. fullscreen `camera-only` across a split).
        let clip_fallback = if clip.is_synth_speech() && regions.is_empty() && !stored.is_empty() {
            prev_clip_preset.unwrap_or(fallback)
        } else {
            fallback
        };

        let envelopes: Vec<SourceEnvelope> = if stored.is_empty() {
            old_camera
                .iter()
                .filter_map(|region| {
                    if region.clip_id.as_deref().is_some_and(|cid| cid != clip.id) {
                        return None;
                    }
                    let (s_sec, e_sec) = if has_complete_clip_anchor(region) {
                        let span = anchored_to_raw_span_sec(
                            region.clip_id.as_deref()?,
                            region.source_start_sec?,
                            region.source_end_sec?,
                            clips,
                        )?;
                        (span.start_sec, span.end_sec)
                    } else {
                        (region.start_ms / 1000.0, region.end_ms / 1000.0)
                    };
                    if !s_sec.is_finite() || !e_sec.is_finite() {
                        return None;
                    }
                    let a = start.max(s_sec * 1000.0);
                    let b = end.min(e_sec * 1000.0);
                    (b > a).then_some(SourceEnvelope {
                        source_start_sec: clip.source_start_sec + (a - start) / 1000.0,
                        source_end_sec: clip.source_start_sec + (b - start) / 1000.0,
                    })
                })
                .collect()
        } else {
            Vec::new()
        };

        let mut boundaries = vec![start, end];
        for r in &regions {
            boundaries.push(start.max(r.start_ms));
            boundaries.push(end.min(r.end_ms));
        }
        for env in &envelopes {
            boundaries.push(start + (env.source_start_sec - clip.source_start_sec) * 1000.0);
            boundaries.push(start + (env.source_end_sec - clip.source_start_sec) * 1000.0);
        }
        boundaries.sort_by(f64::total_cmp);
        boundaries.dedup_by(|a, b| (*a - *b).abs() < 1e-6);

        for pair in boundaries.windows(2) {
            let a = pair[0];
            let b = pair[1];
            if b - a < EPSILON_SEC * 1000.0 {
                continue;
            }
            let existing = regions
                .iter()
                .find(|r| r.start_ms <= a + 1e-4 && r.end_ms >= b - 1e-4);
            let inherited = regions
                .iter()
                .filter(|r| r.end_ms <= a + 1e-4)
                .max_by(|x, y| x.end_ms.total_cmp(&y.end_ms));
            let source_start_sec = clip.source_start_sec + (a - start) / 1000.0;
            let source_end_sec = clip.source_start_sec + (b - start) / 1000.0;
            let camera = envelopes.iter().any(|env| {
                env.source_start_sec <= source_start_sec + 1e-6
                    && env.source_end_sec >= source_end_sec - 1e-6
            });
            let (preset, follows_default) = match existing {
                Some(r) => {
                    if r.follows_default {
                        (fallback, true)
                    } else {
                        (r.preset, false)
                    }
                }
                None => {
                    if camera {
                        (LayoutPreset::CameraOnly, false)
                    } else if let Some(inh) = inherited {
                        if inh.follows_default {
                            (fallback, true)
                        } else {
                            (inh.preset, false)
                        }
                    } else {
                        (clip_fallback, true)
                    }
                }
            };
            let legacy_camera = if let Some(ex) = existing.and_then(|r| r.legacy_camera.clone()) {
                Some(ex)
            } else if camera {
                Some(LegacyCameraMetadata {
                    base_preset: fallback,
                    envelopes: envelopes.clone(),
                })
            } else {
                None
            };
            result.push(LayoutRegion {
                id: existing
                    .map(|r| r.id.clone())
                    .unwrap_or_else(|| format!("layout_{}_{}", clip.id, a.round() as i64)),
                start_ms: a,
                end_ms: b,
                clip_id: Some(clip.id.clone()),
                source_start_sec: Some(source_start_sec),
                source_end_sec: Some(source_end_sec),
                preset,
                legacy_camera,
                follows_default,
            });
        }
    }

    if result.is_empty() && clips.iter().any(|c| c.resolved_source_end_sec() <= c.source_start_sec)
    {
        if !stored.is_empty() {
            return stored.to_vec();
        }
        return old_camera
            .into_iter()
            .map(|r| LayoutRegion {
                id: r.id,
                start_ms: r.start_ms,
                end_ms: r.end_ms,
                clip_id: None,
                source_start_sec: None,
                source_end_sec: None,
                preset: LayoutPreset::CameraOnly,
                legacy_camera: Some(LegacyCameraMetadata {
                    base_preset: fallback,
                    envelopes: vec![SourceEnvelope {
                        source_start_sec: r.start_ms / 1000.0,
                        source_end_sec: r.end_ms / 1000.0,
                    }],
                }),
                follows_default: false,
            })
            .collect();
    }

    result
}

/// Where the camera of this clip was removed, in its source time.
pub fn silences<'a>(doc: &'a AxcutDocument, clip: &AxcutClip) -> &'a [std::ops::Range<f64>] {
    doc.assets
        .iter()
        .find(|a| a.id == clip.asset_id)
        .and_then(|a| a.camera_track.as_ref())
        .map_or(&[], |t| &t.excluded_camera)
}

/// The layouts as they are drawn. A silence without a camera is a stretch of the layout that
/// has none, so it comes and goes like any other. The layout lane keeps the user's own choices.
pub fn shown_layouts(doc: &AxcutDocument) -> Vec<LayoutRegion> {
    let mut shown = Vec::new();
    for region in materialize_layouts(doc) {
        let clip = doc.timeline.clips.iter().find(|c| Some(&c.id) == region.clip_id.as_ref());
        let (Some(clip), Some(start), Some(end)) = (clip, region.source_start_sec, region.source_end_sec) else {
            shown.push(region);
            continue;
        };
        let part = |from: f64, to: f64| LayoutRegion {
            id: format!("{}@{from}", region.id),
            start_ms: region.start_ms + (from - start) * 1000.0,
            end_ms: region.start_ms + (to - start) * 1000.0,
            source_start_sec: Some(from),
            source_end_sec: Some(to),
            ..region.clone()
        };
        // `exclude_camera` keeps the spans sorted and apart.
        let mut at = start;
        for span in silences(doc, clip) {
            let (from, to) = (span.start.max(at), span.end.min(end));
            if to - from < EPSILON_SEC {
                continue;
            }
            if from - at >= EPSILON_SEC {
                shown.push(part(at, from));
            }
            shown.push(LayoutRegion { preset: LayoutPreset::NoWebcam, legacy_camera: None, follows_default: false, ..part(from, to) });
            at = to;
        }
        if at == start {
            shown.push(region);
        } else if end - at >= EPSILON_SEC {
            shown.push(part(at, end));
        }
    }
    shown
}

/// Coalesced ruler runs (`LayoutLane` pills), merging touching fragments with identical preset.
pub fn layout_runs(doc: &AxcutDocument) -> Vec<RegionPill<LayoutRegion>> {
    let regions = materialize_layouts(doc);
    coalesce_regions_for_ruler(
        &regions,
        DEFAULT_COALESCE_EPSILON_SEC,
        RegionPillOptions::default(),
    )
}

/// Whether `LayoutLane` should be visible below the Zoom lane (`LayoutLane.tsx:26`).
pub fn has_layout_lane(doc: &AxcutDocument) -> bool {
    let runs = layout_runs(doc);
    runs.len() > 1 || runs.first().is_some_and(|r| r.member.legacy_camera.is_some())
}

/// Active layout preset at `time_sec` in RAW timeline time.
pub fn layout_at(doc: &AxcutDocument, time_sec: f64) -> LayoutPreset {
    let runs = layout_runs(doc);
    runs.iter()
        .find(|r| time_sec >= r.start && time_sec < r.end)
        .or_else(|| runs.last().filter(|r| (time_sec - r.end).abs() <= 0.05))
        .map(|r| r.member.preset)
        .unwrap_or_else(|| default_layout_preset(doc))
}

fn as_region(run: &RegionPill<LayoutRegion>) -> LayoutRegion {
    LayoutRegion {
        id: run
            .ids
            .first()
            .cloned()
            .unwrap_or_else(|| next_unique_id("layout")),
        start_ms: run.start * 1000.0,
        end_ms: run.end * 1000.0,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        preset: run.member.preset,
        legacy_camera: run.member.legacy_camera.clone(),
        follows_default: run.member.follows_default,
    }
}

fn anchor_layout_regions(runs: &[LayoutRegion], clips: &[AxcutClip]) -> Vec<LayoutRegion> {
    let spans: Vec<ClipAnchorSpan> = clips.iter().map(ClipAnchorSpan::from).collect();
    let mut out = Vec::new();
    for region in runs {
        let frags = ventilate_span_across_clips(
            region.start_ms / 1000.0,
            region.end_ms / 1000.0,
            &spans,
        );
        if frags.is_empty() {
            out.push(region.clone());
            continue;
        }
        for (i, frag) in frags.into_iter().enumerate() {
            let Some(clip) = spans.iter().find(|c| c.id == frag.clip_id) else {
                continue;
            };
            let source_start_sec = clip.source_start_sec + frag.local_start_sec;
            let source_end_sec = clip.source_start_sec + frag.local_end_sec;
            let raw_start_ms =
                ((clip.timeline_start_sec + frag.local_start_sec) * 1000.0).round();
            let raw_end_ms = ((clip.timeline_start_sec + frag.local_end_sec) * 1000.0).round();
            if raw_end_ms <= raw_start_ms {
                continue;
            }
            out.push(LayoutRegion {
                id: if i == 0 {
                    region.id.clone()
                } else {
                    next_unique_id("layout")
                },
                start_ms: raw_start_ms,
                end_ms: raw_end_ms,
                clip_id: Some(clip.id.clone()),
                source_start_sec: Some(source_start_sec),
                source_end_sec: Some(source_end_sec),
                preset: region.preset,
                legacy_camera: region.legacy_camera.clone(),
                follows_default: region.follows_default,
            });
        }
    }
    out
}

fn write_runs(doc: &AxcutDocument, runs: Vec<LayoutRegion>) -> AxcutDocument {
    let mut next = doc.clone();
    if let Some(obj) = next.legacy_editor.as_mut().and_then(Value::as_object_mut) {
        obj.remove("cameraFullscreenRegions");
    }
    let anchored = anchor_layout_regions(&runs, &next.timeline.clips);
    next.layout_regions = Some(anchored);
    let merged = layout_runs(&next);
    if merged.len() == 1 && merged[0].member.legacy_camera.is_none() {
        next.layout_regions = None;
        let obj = next
            .legacy_editor
            .get_or_insert_with(|| Value::Object(Map::new()));
        if let Some(m) = obj.as_object_mut() {
            m.insert(
                "webcamLayoutPreset".to_owned(),
                Value::String(merged[0].member.preset.as_str().to_owned()),
            );
        }
    }
    next
}

/// Apply `preset` from `time_sec` until the end of the active layout run (`addLayoutChange`).
pub fn add_layout_change(
    doc: &AxcutDocument,
    time_sec: f64,
    preset: LayoutPreset,
) -> AxcutDocument {
    if !time_sec.is_finite() {
        return doc.clone();
    }
    let runs = layout_runs(doc);
    let active = runs
        .iter()
        .position(|r| time_sec >= r.start && time_sec < r.end)
        .or_else(|| {
            runs.len()
                .checked_sub(1)
                .filter(|&last| (time_sec - runs[last].end).abs() <= 0.05)
        });
    let Some(active_idx) = active else {
        return doc.clone();
    };
    if runs[active_idx].member.preset == preset && runs[active_idx].member.legacy_camera.is_none() {
        return doc.clone();
    }
    let mut regions: Vec<LayoutRegion> = runs.iter().map(as_region).collect();
    let mut old = regions[active_idx].clone();
    old.legacy_camera = None;
    let start_ms = old.start_ms.max((time_sec * 1000.0).round());
    // Clamp so a click near the very end still creates a non-zero segment or updates the segment cleanly.
    let start_ms = if start_ms >= old.end_ms - 1.0 {
        old.start_ms
    } else {
        start_ms
    };
    let replacement = LayoutRegion {
        id: next_unique_id("layout"),
        start_ms,
        end_ms: old.end_ms,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        preset,
        legacy_camera: None,
        follows_default: false,
    };
    let mut spliced = Vec::new();
    if start_ms > old.start_ms + 0.5 {
        let mut head = old;
        head.end_ms = start_ms;
        spliced.push(head);
    }
    spliced.push(replacement);
    regions.splice(active_idx..=active_idx, spliced);
    write_runs(doc, regions)
}

/// Change the preset of the layout segment containing `id` (`setLayoutPreset`).
pub fn set_layout_preset(doc: &AxcutDocument, id: &str, preset: LayoutPreset) -> AxcutDocument {
    let runs = layout_runs(doc);
    let Some(existing) = runs.iter().find(|r| r.ids.iter().any(|x| x == id)) else {
        return doc.clone();
    };
    if existing.member.preset == preset && existing.member.legacy_camera.is_none() {
        return doc.clone();
    }
    let regions: Vec<LayoutRegion> = runs
        .iter()
        .map(|r| {
            let mut reg = as_region(r);
            if r.ids.iter().any(|x| x == id) {
                reg.preset = preset;
                reg.legacy_camera = None;
                reg.follows_default = false;
            }
            reg
        })
        .collect();
    write_runs(doc, regions)
}

/// Update the document's default layout preset, live-updating every segment that still follows
/// the default while keeping explicit timeline overrides intact. If all runs now match, the lane
/// collapses back to a single default layout (`layout_regions = None`).
pub fn set_default_layout_preset(doc: &AxcutDocument, preset: LayoutPreset) -> AxcutDocument {
    let mut next = doc.clone();
    let obj = next
        .legacy_editor
        .get_or_insert_with(|| Value::Object(Map::new()));
    if let Some(m) = obj.as_object_mut() {
        m.insert(
            "webcamLayoutPreset".to_owned(),
            Value::String(preset.as_str().to_owned()),
        );
        m.insert(
            "showWebcam".to_owned(),
            Value::Bool(preset != LayoutPreset::NoWebcam),
        );
    }
    if next.layout_regions.as_ref().is_some_and(|v| !v.is_empty()) {
        let regions: Vec<LayoutRegion> = layout_runs(&next).iter().map(as_region).collect();
        return write_runs(&next, regions);
    }
    next
}

/// Move the start boundary of layout segment `id` (`index > 0`) to `time_sec` (`moveLayoutBoundary`).
pub fn move_layout_boundary(doc: &AxcutDocument, id: &str, time_sec: f64) -> AxcutDocument {
    if !time_sec.is_finite() {
        return doc.clone();
    }
    let runs = layout_runs(doc);
    let Some(index) = runs.iter().position(|r| r.ids.iter().any(|x| x == id)) else {
        return doc.clone();
    };
    if index == 0 {
        return doc.clone();
    }
    let min_sec = runs[index - 1].start + EPSILON_SEC;
    let max_sec = runs[index].end - EPSILON_SEC;
    if max_sec <= min_sec {
        return doc.clone();
    }
    let boundary_ms = (time_sec.clamp(min_sec, max_sec) * 1000.0).round();
    if (boundary_ms - (runs[index].start * 1000.0).round()).abs() < 0.5 {
        return doc.clone();
    }
    let mut regions: Vec<LayoutRegion> = runs.iter().map(as_region).collect();
    regions[index - 1].end_ms = boundary_ms;
    regions[index - 1].legacy_camera = None;
    regions[index].start_ms = boundary_ms;
    regions[index].legacy_camera = None;
    write_runs(doc, regions)
}

/// Remove the layout change starting segment `id` (`index > 0`), merging it back into `index - 1`.
pub fn remove_layout_change(doc: &AxcutDocument, id: &str) -> AxcutDocument {
    let runs = layout_runs(doc);
    let Some(index) = runs.iter().position(|r| r.ids.iter().any(|x| x == id)) else {
        return doc.clone();
    };
    if index == 0 {
        return doc.clone();
    }
    let mut regions: Vec<LayoutRegion> = runs.iter().map(as_region).collect();
    regions[index - 1].end_ms = regions[index].end_ms;
    regions[index - 1].legacy_camera = None;
    regions.remove(index);
    write_runs(doc, regions)
}

/// Legacy camera-fullscreen envelope extraction for backward compatibility with older projects.
pub fn legacy_camera_envelopes(doc: &AxcutDocument) -> Vec<LayoutRegion> {
    if doc.layout_regions.as_ref().is_none_or(Vec::is_empty) {
        return parse_legacy_camera_regions(doc);
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for r in materialize_layouts(doc) {
        let Some(lc) = r.legacy_camera.as_ref() else {
            continue;
        };
        for (i, env) in lc.envelopes.iter().enumerate() {
            if let (Some(rs), Some(re)) = (r.source_start_sec, r.source_end_sec) {
                if env.source_end_sec <= rs || env.source_start_sec >= re {
                    continue;
                }
            }
            let Some(cid) = r.clip_id.as_deref() else {
                continue;
            };
            let key = format!("{cid}:{:.6}:{:.6}", env.source_start_sec, env.source_end_sec);
            if !seen.insert(key) {
                continue;
            }
            let Some(clip) = doc.timeline.clips.iter().find(|c| c.id == cid) else {
                continue;
            };
            out.push(LayoutRegion {
                id: format!("{}_legacy_{i}", r.id),
                start_ms: (clip.timeline_start_sec + env.source_start_sec - clip.source_start_sec)
                    * 1000.0,
                end_ms: (clip.timeline_start_sec + env.source_end_sec - clip.source_start_sec)
                    * 1000.0,
                clip_id: Some(clip.id.clone()),
                source_start_sec: Some(env.source_start_sec),
                source_end_sec: Some(env.source_end_sec),
                preset: LayoutPreset::CameraOnly,
                legacy_camera: None,
                follows_default: false,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{create_empty_document, AssetKind, AxcutAsset, RegionOrigin};

    fn single_clip_doc(duration_sec: f64, default_preset: &str) -> AxcutDocument {
        let mut doc = create_empty_document("lay", "Layout", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(duration_sec),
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
            source_end_sec: Some(duration_sec),
            timeline_start_sec: 0.0,
            timeline_end_sec: duration_sec,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.legacy_editor = Some(serde_json::json!({
            "webcamLayoutPreset": default_preset
        }));
        doc
    }

    #[test]
    fn partial_middle_layout_region_never_leaks_backwards_into_prefix() {
        let mut doc = single_clip_doc(10.0, "picture-in-picture");
        // Corrupted/legacy partial entry covering only [3s..7s] without covering [0..3s].
        doc.layout_regions = Some(vec![LayoutRegion {
            id: "lr_mid".into(),
            start_ms: 3000.0,
            end_ms: 7000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(3.0),
            source_end_sec: Some(7.0),
            preset: LayoutPreset::CameraOnly,
            legacy_camera: None,
            follows_default: false,
        }]);
        let mat = materialize_layouts(&doc);
        assert!(mat.len() >= 2);
        assert!((mat[0].start_ms - 0.0).abs() < 1e-3);
        assert!((mat[0].end_ms - 3000.0).abs() < 1e-3);
        assert_eq!(
            mat[0].preset,
            LayoutPreset::PictureInPicture,
            "prefix [0..t1] must inherit clip_fallback, never leak backwards from a future pill"
        );
        assert_eq!(layout_at(&doc, 1.5), LayoutPreset::PictureInPicture);
        assert_eq!(layout_at(&doc, 5.0), LayoutPreset::CameraOnly);
    }

    #[test]
    fn default_layout_change_updates_following_segments_and_preserves_explicit_pills() {
        let doc = single_clip_doc(10.0, "vertical-stack");
        // User adds an explicit PiP override at 5s..10s; 0s..5s still follows default.
        let doc = add_layout_change(&doc, 5.0, LayoutPreset::PictureInPicture);
        let runs = layout_runs(&doc);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].member.preset, LayoutPreset::VerticalStack);
        assert!(runs[0].member.follows_default);
        assert_eq!(runs[1].member.preset, LayoutPreset::PictureInPicture);
        assert!(!runs[1].member.follows_default);

        // Changing default to DualFrame moves 0s..5s to DualFrame while keeping 5s..10s as PiP.
        let doc = set_default_layout_preset(&doc, LayoutPreset::DualFrame);
        let runs = layout_runs(&doc);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].member.preset, LayoutPreset::DualFrame);
        assert!(runs[0].member.follows_default);
        assert_eq!(runs[1].member.preset, LayoutPreset::PictureInPicture);
        assert!(!runs[1].member.follows_default);

        // Changing default to PiP merges both segments and collapses layout_regions to None.
        let collapsed = set_default_layout_preset(&doc, LayoutPreset::PictureInPicture);
        assert!(collapsed.layout_regions.is_none());
        assert_eq!(
            default_layout_preset(&collapsed),
            LayoutPreset::PictureInPicture
        );

        // Explicitly setting the first pill to CameraOnly detaches it from default updates.
        let first_id = runs[0].ids[0].clone();
        let detached = set_layout_preset(&doc, &first_id, LayoutPreset::CameraOnly);
        let after = set_default_layout_preset(&detached, LayoutPreset::NoWebcam);
        let after_runs = layout_runs(&after);
        assert_eq!(after_runs[0].member.preset, LayoutPreset::CameraOnly);
        assert!(!after_runs[0].member.follows_default);
        assert_eq!(after_runs[1].member.preset, LayoutPreset::PictureInPicture);
        assert!(!after_runs[1].member.follows_default);
    }
}
