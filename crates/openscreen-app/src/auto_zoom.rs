//! Deterministic click-clustered auto-zoom planner matching legacy v2.5.0
//! `src/lib/ai-edition/timeline/zoom-suggestions.ts`.

use std::path::Path;

use serde::Deserialize;

use openscreen_core::document::{AxcutZoomRegion, ZoomFocus, ZoomFocusMode, ZoomSource};
use openscreen_core::store::next_unique_id;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CursorTelemetrySample {
    time_ms: f64,
    cx: f64,
    cy: f64,
    #[serde(default)]
    visible: Option<bool>,
    #[serde(default)]
    interaction_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct CursorSidecarEnvelope {
    samples: Vec<CursorTelemetrySample>,
}

/// Parse a cursor sidecar JSON file (`.cursor.json`) and plan deterministic auto-zoom regions.
pub fn plan_auto_zooms_from_cursor_json(
    cursor_path: &Path,
    clip_duration_ms: f64,
    clip_id: &str,
    clip_timeline_start_sec: f64,
    clip_source_start_sec: f64,
) -> Vec<AxcutZoomRegion> {
    let Ok(raw) = std::fs::read_to_string(cursor_path) else {
        return Vec::new();
    };
    plan_auto_zooms_from_cursor_str(
        &raw,
        clip_duration_ms,
        clip_id,
        clip_timeline_start_sec,
        clip_source_start_sec,
    )
}

/// Plan deterministic click-clustered auto-zoom regions from a raw `.cursor.json` string payload.
pub fn plan_auto_zooms_from_cursor_str(
    raw: &str,
    clip_duration_ms: f64,
    clip_id: &str,
    clip_timeline_start_sec: f64,
    clip_source_start_sec: f64,
) -> Vec<AxcutZoomRegion> {
    let samples = serde_json::from_str::<CursorSidecarEnvelope>(raw)
        .map(|e| e.samples)
        .or_else(|_| serde_json::from_str::<Vec<CursorTelemetrySample>>(raw))
        .unwrap_or_default();
    plan_auto_zooms_from_samples(
        &samples,
        clip_duration_ms,
        clip_id,
        clip_timeline_start_sec,
        clip_source_start_sec,
    )
}

fn plan_auto_zooms_from_samples(
    raw_samples: &[CursorTelemetrySample],
    clip_duration_ms: f64,
    clip_id: &str,
    clip_timeline_start_sec: f64,
    clip_source_start_sec: f64,
) -> Vec<AxcutZoomRegion> {
    const OPENING_WIDE_MS: f64 = 2500.0;
    const CLOSING_WIDE_MS: f64 = 1000.0;
    const STOP_CLICK_GUARD_MS: f64 = 1000.0;
    const SHOT_MERGE_GAP_MS: f64 = 3000.0;
    const SHOT_LEAD_MS: f64 = 500.0;
    const SHOT_TAIL_MS: f64 = 1500.0;
    const MIN_SHOT_HOLD_MS: f64 = 1800.0;
    const MIN_WIDE_BETWEEN_MS: f64 = 1500.0;
    const SHOT_FIT_MARGIN: f64 = 0.12;
    const UNRELEASED_PRESS_GRACE_MS: f64 = 150.0;

    fn depth_scale(depth: u8) -> f64 {
        match depth {
            1 => 1.25,
            2 => 1.5,
            3 => 1.8,
            _ => 1.5,
        }
    }
    fn ramp_ms(depth: u8) -> f64 {
        (360.0 + (depth_scale(depth) - 1.0) * 240.0).round()
    }
    fn fit_depth(min_x: f64, max_x: f64, min_y: f64, max_y: f64) -> Option<u8> {
        let size = (max_x - min_x).max(max_y - min_y) + 2.0 * SHOT_FIT_MARGIN;
        let mut best: Option<u8> = None;
        for d in [1_u8, 2, 3] {
            if depth_scale(d) * size <= 1.0 {
                best = Some(d);
            }
        }
        best
    }

    if clip_duration_ms < OPENING_WIDE_MS + MIN_SHOT_HOLD_MS + CLOSING_WIDE_MS {
        return Vec::new();
    }

    let mut samples: Vec<CursorTelemetrySample> = raw_samples
        .iter()
        .filter(|s| s.time_ms.is_finite() && s.cx.is_finite() && s.cy.is_finite())
        .cloned()
        .map(|mut s| {
            s.time_ms = s.time_ms.clamp(0.0, clip_duration_ms);
            s.cx = s.cx.clamp(0.0, 1.0);
            s.cy = s.cy.clamp(0.0, 1.0);
            s
        })
        .collect();
    samples.sort_by(|a, b| a.time_ms.total_cmp(&b.time_ms));
    if samples.is_empty() {
        return Vec::new();
    }

    let ignore_from_ms = (clip_duration_ms - STOP_CLICK_GUARD_MS).max(0.0);
    let mut clicks: Vec<(f64, f64, f64)> = Vec::new();
    let mut pending: Option<CursorTelemetrySample> = None;
    let mut hidden_at: Option<f64> = None;

    let mut finish_press = |released: bool,
                            pending: &mut Option<CursorTelemetrySample>,
                            hidden_at: &mut Option<f64>| {
        if let Some(p) = pending.take() {
            let hidden_during = hidden_at
                .is_some_and(|ht| released || (ht - p.time_ms) <= UNRELEASED_PRESS_GRACE_MS);
            if !hidden_during && p.time_ms < ignore_from_ms {
                clicks.push((p.time_ms, p.cx, p.cy));
            }
        }
        *hidden_at = None;
    };

    for s in &samples {
        let itype = s.interaction_type.as_deref().unwrap_or("");
        if matches!(
            itype,
            "click" | "double-click" | "right-click" | "middle-click"
        ) {
            finish_press(false, &mut pending, &mut hidden_at);
            pending = if s.visible == Some(false) {
                None
            } else {
                Some(s.clone())
            };
        } else if itype == "mouseup" {
            finish_press(true, &mut pending, &mut hidden_at);
        } else if pending.is_some() && s.visible == Some(false) && hidden_at.is_none() {
            hidden_at = Some(s.time_ms);
        }
    }
    finish_press(false, &mut pending, &mut hidden_at);
    if clicks.is_empty() {
        return Vec::new();
    }

    struct Group {
        times: Vec<f64>,
        min_x: f64,
        max_x: f64,
        min_y: f64,
        max_y: f64,
    }
    let mut groups: Vec<Group> = Vec::new();
    for &(t, cx, cy) in &clicks {
        if let Some(last) = groups.last_mut() {
            if t - *last.times.last().unwrap_or(&t) <= SHOT_MERGE_GAP_MS {
                let nmin_x = last.min_x.min(cx);
                let nmax_x = last.max_x.max(cx);
                let nmin_y = last.min_y.min(cy);
                let nmax_y = last.max_y.max(cy);
                if fit_depth(nmin_x, nmax_x, nmin_y, nmax_y).is_some() {
                    last.times.push(t);
                    last.min_x = nmin_x;
                    last.max_x = nmax_x;
                    last.min_y = nmin_y;
                    last.max_y = nmax_y;
                    continue;
                }
            }
        }
        groups.push(Group {
            times: vec![t],
            min_x: cx,
            max_x: cx,
            min_y: cy,
            max_y: cy,
        });
    }

    #[derive(Clone)]
    struct Shot {
        start: f64,
        end: f64,
        depth: u8,
        min_x: f64,
        max_x: f64,
        min_y: f64,
        max_y: f64,
        clicks: usize,
    }
    let mut shots: Vec<Shot> = Vec::new();
    let wide_from_ms = (clip_duration_ms - CLOSING_WIDE_MS).max(OPENING_WIDE_MS);
    for g in groups {
        let depth = fit_depth(g.min_x, g.max_x, g.min_y, g.max_y).unwrap_or(1);
        let ramp = ramp_ms(depth);
        let earliest = (OPENING_WIDE_MS + ramp).ceil().max(0.0);
        let latest = (wide_from_ms - ramp).floor().min(clip_duration_ms);
        let first = g.times[0];
        let last = *g.times.last().unwrap_or(&first);
        let start = (first - SHOT_LEAD_MS)
            .round()
            .min(latest - MIN_SHOT_HOLD_MS)
            .max(earliest);
        let end = (last + SHOT_TAIL_MS)
            .round()
            .max(start + MIN_SHOT_HOLD_MS)
            .min(latest);
        if end - start < MIN_SHOT_HOLD_MS {
            continue;
        }
        if !g.times.iter().any(|&t| t >= start && t <= end) {
            continue;
        }
        shots.push(Shot {
            start,
            end,
            depth,
            min_x: g.min_x,
            max_x: g.max_x,
            min_y: g.min_y,
            max_y: g.max_y,
            clicks: g.times.len(),
        });
    }

    let mut i = 0;
    while i + 1 < shots.len() {
        let gap = shots[i + 1].start
            - shots[i].end
            - ramp_ms(shots[i].depth)
            - ramp_ms(shots[i + 1].depth);
        if gap < MIN_WIDE_BETWEEN_MS {
            let nmin_x = shots[i].min_x.min(shots[i + 1].min_x);
            let nmax_x = shots[i].max_x.max(shots[i + 1].max_x);
            let nmin_y = shots[i].min_y.min(shots[i + 1].min_y);
            let nmax_y = shots[i].max_y.max(shots[i + 1].max_y);
            if let Some(merged_depth) = fit_depth(nmin_x, nmax_x, nmin_y, nmax_y) {
                shots[i].end = shots[i + 1].end;
                shots[i].depth = merged_depth;
                shots[i].min_x = nmin_x;
                shots[i].max_x = nmax_x;
                shots[i].min_y = nmin_y;
                shots[i].max_y = nmax_y;
                shots[i].clicks += shots[i + 1].clicks;
                shots.remove(i + 1);
            } else if shots[i + 1].clicks > shots[i].clicks {
                shots.remove(i);
            } else {
                shots.remove(i + 1);
            }
        } else {
            i += 1;
        }
    }

    shots
        .into_iter()
        .map(|s| {
            let cx = ((s.min_x + s.max_x) * 0.5).clamp(0.05, 0.95);
            let cy = ((s.min_y + s.max_y) * 0.5).clamp(0.05, 0.95);
            let tl_start_ms = clip_timeline_start_sec * 1000.0 + s.start;
            let tl_end_ms = clip_timeline_start_sec * 1000.0 + s.end;
            AxcutZoomRegion {
                id: next_unique_id("zoom"),
                start_ms: tl_start_ms,
                end_ms: tl_end_ms,
                depth: s.depth,
                custom_scale: None,
                focus: ZoomFocus { cx, cy },
                focus_mode: Some(ZoomFocusMode::Auto),
                rotation_preset: None,
                clip_id: Some(clip_id.to_string()),
                source_start_sec: Some(clip_source_start_sec + s.start / 1000.0),
                source_end_sec: Some(clip_source_start_sec + s.end / 1000.0),
                source: Some(ZoomSource::Auto),
                hide_cursor: None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_zoom_clusters_clicks_and_ignores_stop_click_guard() {
        let json = r#"{
            "samples": [
                {"timeMs": 4000, "cx": 0.30, "cy": 0.40, "visible": true, "interactionType": "click"},
                {"timeMs": 4100, "cx": 0.30, "cy": 0.40, "visible": true, "interactionType": "mouseup"},
                {"timeMs": 4800, "cx": 0.34, "cy": 0.44, "visible": true, "interactionType": "click"},
                {"timeMs": 4900, "cx": 0.34, "cy": 0.44, "visible": true, "interactionType": "mouseup"},
                {"timeMs": 11500, "cx": 0.90, "cy": 0.90, "visible": true, "interactionType": "click"},
                {"timeMs": 11600, "cx": 0.90, "cy": 0.90, "visible": true, "interactionType": "mouseup"}
            ]
        }"#;
        let zooms = plan_auto_zooms_from_cursor_str(json, 12_000.0, "clip_1", 0.0, 0.0);
        assert_eq!(zooms.len(), 1);
        assert_eq!(zooms[0].clip_id.as_deref(), Some("clip_1"));
        assert!((zooms[0].focus.cx - 0.32).abs() < 1e-6);
        assert!((zooms[0].focus.cy - 0.42).abs() < 1e-6);
        assert!(zooms[0].end_ms - zooms[0].start_ms >= 1800.0);
    }
}
