//! v2.5 `getCurrentDocument` projection and shared read-side domain helpers
//! (zoom transition/pan math, cursor sidecar probing, annotation & audio pill
//! views, and effective editor settings + inactive-knob reporting).
//!
//! Mirrors `electron/ai-edition/agent-tools.ts`,
//! `electron/ai-edition/editor-settings-tool.ts`, and
//! `src/lib/ai-edition/timeline/zoom-transitions.ts`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use openscreen_core::audio_live::{doc_speed_spans, parse_speed_multiplier, raw_timeline_duration_sec};
use openscreen_core::document::{
    AnnotationType, AssetKind, AxcutAnnotationRegion, AxcutAsset, AxcutAudioTrack, AxcutDocument,
    BlurData, FigureData, FontWeightKind, LayoutPreset, ZoomFocusMode, ZoomSource,
};
use openscreen_core::layout_regions::{effective_pip_anchor, layout_runs};
use openscreen_core::scene::{effective_zoom_scale, zoom_scale_for_depth, DEFAULT_WALLPAPER};
use openscreen_core::style_math::{
    collect_native_formats, format_fill_availability, is_auto_format_available,
    FormatFillAvailability, DEFAULT_WEBCAM_ROUNDNESS_RECTANGLE, DEFAULT_WEBCAM_ROUNDNESS_SQUARE,
};
use openscreen_core::timeline::{
    pills, total_programme_duration_sec, trim_to_timeline_span, SpeedSpan,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{
    project_id_property, resolve_project_id, McpCallToolResult, McpCoreContext, McpToolAnnotations,
    McpToolDefinition,
};

pub(super) const ZOOM_TRANSITION_BASE_MS: f64 = 600.0;
pub(super) const ZOOM_TRANSITION_PER_LN_MS: f64 = 550.0;
pub(super) const CHAINED_ZOOM_PAN_GAP_MS: f64 = 1500.0;
pub(super) const CONNECTED_ZOOM_PAN_DURATION_MS: f64 = 1000.0;

pub(super) const ASPECT_RATIO_PRESETS: &[&str] = &[
    "16:9", "9:16", "1:1", "4:3", "4:5", "16:10", "10:16",
];

pub(super) const TEXT_FONT_FAMILIES: &[&str] = &[
    "Inter",
    "Lora",
    "Oswald",
    "Caveat",
    "IBM Plex Mono",
];

pub(super) const BUNDLED_WALLPAPERS: &[&str] = &[
    "/wallpapers/wallpaper11.jpg",
    "/wallpapers/wallpaper1.jpg",
    "/wallpapers/wallpaper3.jpg",
    "/wallpapers/wallpaper4.jpg",
    "/wallpapers/wallpaper5.jpg",
    "/wallpapers/wallpaper6.jpg",
    "/wallpapers/wallpaper7.jpg",
    "/wallpapers/wallpaper8.jpg",
    "/wallpapers/wallpaper9.jpg",
    "/wallpapers/wallpaper10.jpg",
    "/wallpapers/wallpaper2.jpg",
    "/wallpapers/wallpaper12.jpg",
    "/wallpapers/wallpaper13.jpg",
    "/wallpapers/wallpaper14.jpg",
    "/wallpapers/wallpaper15.jpg",
    "/wallpapers/wallpaper16.jpg",
    "/wallpapers/wallpaper17.jpg",
    "/wallpapers/wallpaper18.jpg",
];

pub(super) const CURSOR_THEME_ENTRIES: &[(&str, &str)] = &[
    ("default", "Default"),
    ("studio-ink", "Studio Ink"),
    ("prism-glow", "Prism Glow"),
    ("pop-coral", "Pop Coral"),
    ("pixel-candy", "Pixel Candy"),
    ("star-sprout", "Star Sprout"),
    ("glass-lens", "Glass Lens"),
    ("touch", "Touch"),
];

pub(super) const CURSOR_KIND_IDS: &[&str] = &[
    "pointer",
    "text",
    "grab",
    "resize",
    "busy",
    "crosshair",
    "not-allowed",
    "help",
    "up-arrow",
];

pub(super) const DEFAULT_CURSOR_AS_ARROW: &[&str] = &[
    "text",
    "grab",
    "resize",
    "busy",
    "crosshair",
    "not-allowed",
    "help",
    "up-arrow",
];

pub(super) const WEBCAM_ANCHORS: &[&str] = &[
    "top-left",
    "top",
    "top-right",
    "left",
    "right",
    "bottom-left",
    "bottom",
    "bottom-right",
];

pub(super) const RECORDING_FRAMES: &[&str] = &["none", "window", "laptop", "phone", "monitor"];
pub(super) const FRAME_THEMES: &[&str] = &["light", "dark"];
pub(super) const WALLPAPER_MOTIONS: &[&str] = &["none", "drift", "aurora", "waves"];
pub(super) const WEBCAM_BACKGROUND_MODES: &[&str] = &["none", "transparent", "blur", "custom"];
pub(super) const WEBCAM_KEYING_METHODS: &[&str] = &["ai", "chromakey"];

pub(super) fn definitions() -> [McpToolDefinition; 1] {
    [McpToolDefinition {
        name: "getCurrentDocument",
        description: "Read a complete v2.5 snapshot of the project: assets (with durations, camera tracks, cursor telemetry status, and transcript status), clips and trim ranges (source-time), zoom / speed / annotation / layout / audio / shader effect regions (virtual timeline time) with transition metadata and rendered scales, plus effective editor look settings and inactive-knob explanations.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "projectId": project_id_property()
            }
        }),
        annotations: McpToolAnnotations {
            read_only_hint: true,
            destructive_hint: false,
            open_world_hint: false,
        },
    }]
}

pub(super) fn call(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    match name {
        "getCurrentDocument" => {
            let project_id = resolve_project_id(ctx, args)?;
            let doc = ctx.read_project(&project_id)?;
            McpCallToolResult::ok_json(&build_current_document_json(&doc))
        }
        _ => bail!("Unknown document_view MCP tool `{name}`"),
    }
}

pub(super) fn round2(n: f64) -> f64 {
    (n * 100.0).round() / 100.0
}

pub(super) fn round3(n: f64) -> f64 {
    (n * 1000.0).round() / 1000.0
}

pub(super) fn round_sec_from_ms(ms: f64) -> f64 {
    ms.round() / 1000.0
}

// ---------------------------------------------------------------------------
// Cursor telemetry sidecar probing (honest 3-valued true / false / null)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CursorSidecarSample {
    pub time_ms: f64,
    pub cx: f64,
    pub cy: f64,
    #[serde(default)]
    pub visible: Option<bool>,
    #[serde(default)]
    pub interaction_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct CursorSidecarEnvelope {
    samples: Vec<CursorSidecarSample>,
}

#[derive(Debug, Clone)]
pub(super) enum CursorProbeResult {
    Ok {
        samples: Vec<CursorSidecarSample>,
    },
    NoSidecar,
    Unavailable,
}

fn candidate_sidecar_paths(original_path: &str) -> Vec<PathBuf> {
    let p = Path::new(original_path);
    let mut out = vec![PathBuf::from(format!("{original_path}.cursor.json"))];
    if let (Some(parent), Some(stem)) = (p.parent(), p.file_stem().and_then(|s| s.to_str())) {
        let alt = parent.join(format!("{stem}.cursor.json"));
        if !out.contains(&alt) {
            out.push(alt);
        }
    }
    out
}

pub(super) fn parse_cursor_samples_str(raw: &str) -> Option<Vec<CursorSidecarSample>> {
    serde_json::from_str::<CursorSidecarEnvelope>(raw)
        .map(|e| e.samples)
        .or_else(|_| serde_json::from_str::<Vec<CursorSidecarSample>>(raw))
        .ok()
}

/// Three-valued sidecar probe that never collapses "could not check" into "none exists".
pub(super) fn probe_cursor_sidecar(asset: &AxcutAsset) -> CursorProbeResult {
    if asset.kind == AssetKind::Audio {
        return CursorProbeResult::NoSidecar;
    }
    let path_str = asset.original_path.trim();
    if path_str.is_empty() {
        return CursorProbeResult::Unavailable;
    }
    for cand in candidate_sidecar_paths(path_str) {
        if cand.exists() {
            return match std::fs::read_to_string(&cand)
                .ok()
                .and_then(|raw| parse_cursor_samples_str(&raw))
            {
                Some(samples) => CursorProbeResult::Ok { samples },
                None => CursorProbeResult::Unavailable,
            };
        }
    }
    if Path::new(path_str).is_file() {
        CursorProbeResult::NoSidecar
    } else {
        CursorProbeResult::Unavailable
    }
}

pub(super) fn has_cursor_telemetry_tri_state(asset: &AxcutAsset) -> Option<bool> {
    match probe_cursor_sidecar(asset) {
        CursorProbeResult::Ok { .. } => Some(true),
        CursorProbeResult::NoSidecar => Some(false),
        CursorProbeResult::Unavailable => None,
    }
}

// ---------------------------------------------------------------------------
// Speed regions & ScreenClock (exact mirror of zoom-transitions.ts & speed.ts)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub(super) struct SpeedPill {
    pub id: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub speed: f64,
}

pub(super) fn read_speed_pills(doc: &AxcutDocument) -> Vec<SpeedPill> {
    if !doc.timeline.speed_ranges.is_empty() {
        return pills::speed_pills(&doc.timeline.speed_ranges)
            .into_iter()
            .filter_map(|p| {
                let first_id = p.ids.first()?.clone();
                let idx = first_id.strip_prefix("speed_")?.parse::<usize>().ok()?;
                let r = doc.timeline.speed_ranges.get(idx)?;
                Some(SpeedPill {
                    id: first_id,
                    start_sec: round3(p.start),
                    end_sec: round3(p.end),
                    speed: parse_speed_multiplier(&r.reason),
                })
            })
            .collect();
    }
    // Fallback to `legacyEditor.speedRegions` when `timeline.speed_ranges` is empty.
    doc_speed_spans(doc)
        .into_iter()
        .enumerate()
        .map(|(i, sp)| SpeedPill {
            id: format!("speed_{i}"),
            start_sec: round3(sp.start_sec),
            end_sec: round3(sp.end_sec),
            speed: sp.speed,
        })
        .collect()
}

pub(super) fn zoom_transition_ms(scale: f64) -> f64 {
    ZOOM_TRANSITION_BASE_MS + ZOOM_TRANSITION_PER_LN_MS * scale.max(1.0).ln()
}

fn screen_time_ms(speeds: &[SpeedSpan], time_ms: f64) -> f64 {
    let mut sorted: Vec<SpeedSpan> = speeds.to_vec();
    sorted.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let mut screen = time_ms;
    let mut covered_to = f64::NEG_INFINITY;
    for r in sorted {
        let r_start = r.start_sec * 1000.0;
        let r_end = r.end_sec * 1000.0;
        let start = r_start.max(covered_to);
        if r_end <= start {
            continue;
        }
        if time_ms <= start {
            break;
        }
        covered_to = r_end;
        let speed = if r.speed.is_finite() && r.speed > 0.0 {
            r.speed
        } else {
            1.0
        };
        screen -= (time_ms.min(r_end) - start) * (1.0 - 1.0 / speed);
    }
    screen
}

fn timeline_time_ms(speeds: &[SpeedSpan], screen_ms: f64) -> f64 {
    let mut sorted: Vec<SpeedSpan> = speeds.to_vec();
    sorted.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let mut lead = 0.0;
    let mut covered_to = f64::NEG_INFINITY;
    for r in sorted {
        let r_start = r.start_sec * 1000.0;
        let r_end = r.end_sec * 1000.0;
        let start = r_start.max(covered_to);
        if r_end <= start {
            continue;
        }
        let screen_start = start - lead;
        if screen_ms <= screen_start {
            break;
        }
        covered_to = r_end;
        let speed = if r.speed.is_finite() && r.speed > 0.0 {
            r.speed
        } else {
            1.0
        };
        let screen_end = screen_start + (r_end - start) / speed;
        if screen_ms < screen_end {
            return start + (screen_ms - screen_start) * speed;
        }
        lead += (r_end - start) * (1.0 - 1.0 / speed);
    }
    screen_ms + lead
}

#[derive(Debug, Clone)]
pub(super) struct ZoomTransitionView {
    pub id: String,
    pub start_ms: f64,
    pub end_ms: f64,
    pub depth: u8,
    pub rendered_scale: f64,
    pub custom_scale: Option<f64>,
    pub focus: openscreen_core::document::ZoomFocus,
    pub focus_mode: ZoomFocusMode,
    pub rotation_preset: Option<openscreen_core::document::Rotation3DPreset>,
    pub hide_cursor: bool,
    pub source: ZoomSource,
    pub in_from_ms: f64,
    pub out_until_ms: f64,
    pub duration_ms: f64,
    pub cut_in_ms: f64,
    pub cut_out_ms: f64,
    pub cut_in_by_junction: bool,
    pub cut_out_by_junction: bool,
    pub pan_to_zoom_id: Option<String>,
    pub pan_until_ms: Option<f64>,
    pub pan_from_zoom_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ChainedPanView {
    pub from_zoom_id: String,
    pub to_zoom_id: String,
    pub until_sec: f64,
}

pub(super) fn zoom_transitions_for_doc(
    doc: &AxcutDocument,
) -> (Vec<ZoomTransitionView>, Vec<ChainedPanView>) {
    let speeds = doc_speed_spans(doc);
    let auto_focus_all = doc.auto_focus_all();

    let mut trim_spans_ms: Vec<(f64, f64)> = Vec::new();
    for trim in &doc.timeline.trim_ranges {
        if trim.clip_id.is_some() {
            if let Some(span) = trim_to_timeline_span(trim, &doc.timeline.clips) {
                trim_spans_ms.push((span.start_sec * 1000.0, span.end_sec * 1000.0));
            }
        } else {
            for clip in doc
                .timeline
                .clips
                .iter()
                .filter(|c| c.asset_id == trim.asset_id)
            {
                let mut anchored = trim.clone();
                anchored.clip_id = Some(clip.id.clone());
                if let Some(span) = trim_to_timeline_span(&anchored, &doc.timeline.clips) {
                    trim_spans_ms.push((span.start_sec * 1000.0, span.end_sec * 1000.0));
                }
            }
        }
    }

    let junction_spans_ms: Vec<(f64, f64)> = doc
        .timeline
        .clips
        .iter()
        .filter(|c| c.timeline_start_sec > 0.0)
        .map(|c| (c.timeline_start_sec * 1000.0, c.timeline_start_sec * 1000.0))
        .collect();

    let mut all_cuts = trim_spans_ms.clone();
    all_cuts.extend(junction_spans_ms.iter().copied());

    let zoom_pills = pills::region_pills(&doc.zoom_ranges);
    let mut zooms: Vec<(String, f64, f64, &openscreen_core::document::AxcutZoomRegion)> =
        zoom_pills
            .iter()
            .map(|p| {
                (
                    p.ids[0].clone(),
                    (p.start * 1000.0).round(),
                    (p.end * 1000.0).round(),
                    &p.member,
                )
            })
            .collect();
    zooms.sort_by(|a, b| a.1.total_cmp(&b.1));

    // Chained pans among non-trimmed zooms.
    let active_order: Vec<usize> = (0..zooms.len())
        .filter(|&i| {
            let (_, s, e, _) = zooms[i];
            !all_cuts.iter().any(|&(cs, ce)| cs <= s && ce >= e)
        })
        .collect();

    let mut pan_out_map: HashMap<usize, (usize, f64)> = HashMap::new();
    let mut pan_in_map: HashMap<usize, usize> = HashMap::new();
    let mut chained_pans = Vec::new();
    for pair in active_order.windows(2) {
        let from = pair[0];
        let to = pair[1];
        let pan_from_screen = screen_time_ms(&speeds, zooms[from].2);
        let to_screen = screen_time_ms(&speeds, zooms[to].1);
        let blocked = all_cuts
            .iter()
            .any(|&(cs, ce)| cs <= zooms[to].1 && ce >= zooms[from].2);
        if to_screen - pan_from_screen <= CHAINED_ZOOM_PAN_GAP_MS && !blocked {
            let until_ms = timeline_time_ms(&speeds, pan_from_screen + CONNECTED_ZOOM_PAN_DURATION_MS);
            pan_out_map.insert(from, (to, until_ms));
            pan_in_map.insert(to, from);
            chained_pans.push(ChainedPanView {
                from_zoom_id: zooms[from].0.clone(),
                to_zoom_id: zooms[to].0.clone(),
                until_sec: round_sec_from_ms(until_ms),
            });
        }
    }

    let mut views = Vec::with_capacity(zooms.len());
    for (i, (id, start_ms, end_ms, member)) in zooms.iter().enumerate() {
        let scale = effective_zoom_scale(member.depth, member.custom_scale);
        let duration_ms = zoom_transition_ms(scale);
        let in_from_ms = timeline_time_ms(&speeds, screen_time_ms(&speeds, *start_ms) - duration_ms).max(0.0);
        let out_until_ms = timeline_time_ms(&speeds, screen_time_ms(&speeds, *end_ms) + duration_ms);

        let mut resumes_at = in_from_ms;
        let mut jumps_at = out_until_ms;
        let mut in_by_junction = false;
        let mut out_by_junction = false;

        let fully_trimmed = trim_spans_ms
            .iter()
            .any(|&(ts, te)| ts <= *start_ms && te >= *end_ms);
        if !fully_trimmed {
            for (cuts, is_junc) in [(&trim_spans_ms, false), (&junction_spans_ms, true)] {
                for &(cs, ce) in cuts {
                    let resumes = ce.min(*start_ms);
                    if cs <= *start_ms && resumes > resumes_at {
                        resumes_at = resumes;
                        in_by_junction = is_junc;
                    }
                    let jumps = cs.max(*end_ms);
                    if ce >= *end_ms && jumps < jumps_at {
                        jumps_at = jumps;
                        out_by_junction = is_junc;
                    }
                }
            }
        }

        let pan_in = pan_in_map.get(&i).copied();
        let pan_out = pan_out_map.get(&i).copied();

        let cut_in_ms = if pan_in.is_some() {
            0.0
        } else {
            (resumes_at - in_from_ms).max(0.0)
        };
        let cut_out_ms = if pan_out.is_some() {
            0.0
        } else {
            (out_until_ms - jumps_at).max(0.0)
        };

        views.push(ZoomTransitionView {
            id: id.clone(),
            start_ms: *start_ms,
            end_ms: *end_ms,
            depth: member.depth,
            rendered_scale: scale,
            custom_scale: member.custom_scale,
            focus: member.focus,
            focus_mode: if auto_focus_all {
                ZoomFocusMode::Auto
            } else {
                member.focus_mode.unwrap_or(ZoomFocusMode::Manual)
            },
            rotation_preset: member.rotation_preset,
            hide_cursor: member.hide_cursor.unwrap_or(false),
            source: member.source.unwrap_or(ZoomSource::Manual),
            in_from_ms,
            out_until_ms,
            duration_ms,
            cut_in_ms,
            cut_out_ms,
            cut_in_by_junction: in_by_junction,
            cut_out_by_junction: out_by_junction,
            pan_to_zoom_id: pan_out.map(|(to, _)| zooms[to].0.clone()),
            pan_until_ms: pan_out.map(|(_, until)| until),
            pan_from_zoom_id: pan_in.map(|from| zooms[from].0.clone()),
        });
    }

    (views, chained_pans)
}

fn cut_side_label(in_ms: f64, in_junc: bool, out_ms: f64, out_junc: bool, want_junc: bool) -> Option<&'static str> {
    let ci = in_ms > 0.5 && in_junc == want_junc;
    let co = out_ms > 0.5 && out_junc == want_junc;
    match (ci, co) {
        (true, true) => Some("both"),
        (true, false) => Some("in"),
        (false, true) => Some("out"),
        (false, false) => None,
    }
}

pub(super) fn cut_transitions_report(before: &AxcutDocument, after: &AxcutDocument) -> Option<Value> {
    let cuts_of = |doc: &AxcutDocument| -> Vec<(String, String, f64, &'static str, String)> {
        let (views, _) = zoom_transitions_for_doc(doc);
        let mut out = Vec::new();
        for v in views {
            for (side, cut_ms, by_junc) in [
                ("in", v.cut_in_ms, v.cut_in_by_junction),
                ("out", v.cut_out_ms, v.cut_out_by_junction),
            ] {
                let cut_sec = round_sec_from_ms(cut_ms);
                if cut_sec > 0.0 {
                    let key = format!("{}:{}:{}:{}:{cut_sec}", v.id, side, v.start_ms, v.end_ms);
                    out.push((
                        v.id.clone(),
                        side.to_owned(),
                        cut_sec,
                        if by_junc { "junction" } else { "trim" },
                        key,
                    ));
                }
            }
        }
        out
    };
    let known: std::collections::HashSet<String> =
        cuts_of(before).into_iter().map(|c| c.4).collect();
    let fresh: Vec<Value> = cuts_of(after)
        .into_iter()
        .filter(|c| !known.contains(&c.4))
        .map(|(zoom_id, side, cut_sec, by, _)| {
            json!({
                "zoomId": zoom_id,
                "side": side,
                "cutSec": cut_sec,
                "by": by,
            })
        })
        .collect();
    (!fresh.is_empty()).then_some(Value::Array(fresh))
}

// ---------------------------------------------------------------------------
// Annotations & Audio pill helpers
// ---------------------------------------------------------------------------

pub(super) fn resolve_text_font_family(raw: &str) -> &'static str {
    let trimmed = raw.trim();
    TEXT_FONT_FAMILIES
        .iter()
        .copied()
        .find(|f| f.eq_ignore_ascii_case(trimmed))
        .unwrap_or("Inter")
}

pub(super) fn annotation_for_agent(a: &AxcutAnnotationRegion) -> Map<String, Value> {
    let mut map = Map::new();
    let kind_str = match a.kind {
        AnnotationType::Text => "text",
        AnnotationType::Figure => "figure",
        AnnotationType::Blur => "blur",
        AnnotationType::Image => "image",
    };
    let box_name = if a.space.as_deref() == Some("frame") {
        "frame"
    } else {
        "footage"
    };
    map.insert("type".into(), json!(kind_str));
    map.insert("box".into(), json!(box_name));
    map.insert("x".into(), json!(round2(a.position.x + a.size.width / 2.0)));
    map.insert("y".into(), json!(round2(a.position.y + a.size.height / 2.0)));
    map.insert("width".into(), json!(round2(a.size.width)));
    map.insert("height".into(), json!(round2(a.size.height)));

    match a.kind {
        AnnotationType::Text => {
            let text = if !a.content.is_empty() {
                a.content.as_str()
            } else {
                a.text_content.as_deref().unwrap_or("")
            };
            let bg = if a.style.background_color.eq_ignore_ascii_case("transparent") {
                "none"
            } else {
                a.style.background_color.as_str()
            };
            map.insert("text".into(), json!(text));
            map.insert("fontSize".into(), json!(a.style.font_size));
            map.insert(
                "fontFamily".into(),
                json!(resolve_text_font_family(&a.style.font_family)),
            );
            map.insert("color".into(), json!(a.style.color));
            map.insert("background".into(), json!(bg));
            map.insert(
                "bold".into(),
                json!(matches!(a.style.font_weight, FontWeightKind::Bold)),
            );
            map.insert(
                "animation".into(),
                json!(a.style.animation_for(a.kind).as_str()),
            );
        }
        AnnotationType::Figure => {
            let fd = a.figure_data.clone().unwrap_or_else(|| FigureData {
                arrow_direction: Default::default(),
                color: "#34B27B".into(),
                stroke_width: 4.0,
            });
            map.insert("figureData".into(), serde_json::to_value(fd).unwrap_or(Value::Null));
        }
        AnnotationType::Blur => {
            let bd = a.blur_data.clone().unwrap_or_else(|| BlurData {
                kind: Default::default(),
                shape: Default::default(),
                color: Default::default(),
                intensity: 12.0,
                block_size: 12.0,
                freehand_points: None,
            });
            map.insert("blurData".into(), serde_json::to_value(bd).unwrap_or(Value::Null));
        }
        AnnotationType::Image => {}
    }
    map
}

pub(super) fn track_group_id(track: &AxcutAudioTrack) -> &str {
    track
        .track_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&track.id)
}

pub(super) fn collapse_audio_tracks_to_pills(tracks: &[AxcutAudioTrack]) -> Vec<AxcutAudioTrack> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<&AxcutAudioTrack>> = HashMap::new();
    for t in tracks {
        let key = track_group_id(t).to_owned();
        if !groups.contains_key(&key) {
            order.push(key.clone());
        }
        groups.entry(key).or_default().push(t);
    }
    let mut out = Vec::with_capacity(order.len());
    for key in order {
        let Some(mut frags) = groups.remove(&key) else {
            continue;
        };
        frags.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        let head = frags[0];
        let tail = frags[frags.len() - 1];
        let mut pill = head.clone();
        pill.id = key;
        pill.track_id = None;
        pill.clip_id = None;
        pill.source_start_sec = None;
        pill.source_end_sec = None;
        pill.start_ms = head.start_ms;
        pill.end_ms = tail.end_ms;
        pill.fade_in_ms = head.fade_in_ms;
        pill.fade_out_ms = tail.fade_out_ms;
        pill.end_overflow_ms = tail.end_overflow_ms;
        out.push(pill);
    }
    out
}

// ---------------------------------------------------------------------------
// Effective editor settings + inactive-knob reporting (`editor-settings-tool.ts`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CropRegionView {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CropPanView {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CursorSettingsView {
    pub show: bool,
    pub auto_hide: bool,
    pub theme: String,
    pub as_arrow: Vec<String>,
    pub size: f64,
    pub smoothing: f64,
    pub motion_blur: f64,
    pub click_bounce: f64,
    pub click_impact: bool,
    pub click_sound: bool,
    pub click_sound_gain_db: f64,
    pub model3d: bool,
    pub touch_trail: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EffectiveEditorSettings {
    pub wallpaper: String,
    pub wallpaper_motion: String,
    pub frame: String,
    pub frame_theme: String,
    pub aspect_ratio: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_follow_cursor: Option<bool>,
    pub shadow_intensity: f64,
    pub background_blur: f64,
    pub motion_blur_amount: f64,
    pub depth_of_field: bool,
    pub lut_preset: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lut_custom_path: Option<String>,
    pub lut_intensity: f64,
    pub border_radius: f64,
    pub padding: f64,
    pub webcam_layout_preset: String,
    pub webcam_mask_shape: String,
    pub webcam_roundness: f64,
    pub webcam_mirrored: bool,
    pub webcam_reactive_zoom: bool,
    pub webcam_size_preset: f64,
    pub webcam_anchor: String,
    pub webcam_crop_region: CropRegionView,
    pub webcam_crop_pan: CropPanView,
    pub webcam_background_mode: String,
    pub webcam_keying_method: String,
    pub webcam_chroma_key_color: String,
    pub webcam_chroma_key_similarity: f64,
    pub webcam_chroma_key_smoothness: f64,
    pub webcam_chroma_key_spill: f64,
    pub webcam_wallpaper: String,
    pub webcam_blur_intensity: f64,
    pub audio_gain_db: f64,
    pub recording_muted: bool,
    pub mix_to_mono: bool,
    pub loudness_preset: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loudness_target_lufs: Option<f64>,
    pub auto_focus_all: bool,
    pub cursor: CursorSettingsView,
}

pub(super) fn elide_data_url(value: &str) -> String {
    if value.starts_with("data:") {
        let kb = ((value.len() as f64) * 0.75 / 1024.0).round() as usize;
        format!("[embedded image, {kb} KB: leave this key out to keep it]")
    } else {
        value.to_owned()
    }
}

pub(super) fn is_solid_color_wallpaper(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("url(") {
        return false;
    }
    if lower.starts_with('#')
        || lower.starts_with("rgb(")
        || lower.starts_with("rgba(")
        || lower.starts_with("hsl(")
        || lower.starts_with("hsla(")
        || lower.starts_with("hwb(")
        || lower.starts_with("lab(")
        || lower.starts_with("lch(")
        || lower.starts_with("oklab(")
        || lower.starts_with("oklch(")
        || lower.starts_with("color(")
    {
        return true;
    }
    if lower.starts_with("linear-gradient(")
        || lower.starts_with("radial-gradient(")
        || lower.starts_with("conic-gradient(")
        || lower.starts_with("repeating-linear-gradient(")
        || lower.starts_with("repeating-radial-gradient(")
        || lower.starts_with("repeating-conic-gradient(")
        || lower.starts_with('/')
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file://")
        || lower.starts_with("data:")
    {
        return false;
    }
    true
}

pub(super) fn read_effective_editor_settings(doc: &AxcutDocument) -> EffectiveEditorSettings {
    let legacy = doc.legacy_editor.as_ref().and_then(Value::as_object);
    let get_f64 = |k: &str, min: f64, max: f64, def: f64| -> f64 {
        legacy
            .and_then(|m| m.get(k))
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(min, max))
            .unwrap_or(def)
    };
    let get_bool = |k: &str, def: bool| -> bool {
        legacy
            .and_then(|m| m.get(k))
            .and_then(Value::as_bool)
            .unwrap_or(def)
    };
    let get_str = |k: &str| -> Option<&str> { legacy.and_then(|m| m.get(k)).and_then(Value::as_str) };

    let wallpaper = get_str("wallpaper")
        .unwrap_or(DEFAULT_WALLPAPER)
        .to_owned();
    let wallpaper_motion = get_str("wallpaperMotion")
        .filter(|s| WALLPAPER_MOTIONS.contains(s))
        .unwrap_or("none")
        .to_owned();

    let (frame, split_theme) = match get_str("frame") {
        Some("window-light") => ("window", Some("light")),
        Some("window-dark") => ("window", Some("dark")),
        Some(f) if RECORDING_FRAMES.contains(&f) => (f, None),
        _ => ("none", None),
    };
    let frame_theme = get_str("frameTheme")
        .filter(|t| FRAME_THEMES.contains(t))
        .or(split_theme)
        .unwrap_or("light")
        .to_owned();

    let aspect_ratio = get_str("aspectRatio").unwrap_or("auto").to_owned();
    let format_follow_cursor = legacy
        .and_then(|m| m.get("formatFollowCursor"))
        .and_then(Value::as_bool);

    let background_blur = match legacy.and_then(|m| m.get("backgroundBlur")).and_then(Value::as_f64)
    {
        Some(v) if v.is_finite() => v.clamp(0.0, 1.0),
        _ => {
            if get_bool("showBlur", false) {
                0.5
            } else {
                0.0
            }
        }
    };

    let raw_shape = get_str("webcamMaskShape");
    let webcam_mask_shape = match raw_shape {
        Some("rectangle" | "rounded") => "rectangle",
        Some("square" | "circle") => "square",
        _ => "square",
    }
    .to_owned();
    let default_roundness = match raw_shape {
        Some("circle") => 1.0,
        Some("rounded") => 0.6,
        Some("rectangle" | "square") => 0.3,
        _ => {
            if webcam_mask_shape == "rectangle" {
                DEFAULT_WEBCAM_ROUNDNESS_RECTANGLE
            } else {
                DEFAULT_WEBCAM_ROUNDNESS_SQUARE
            }
        }
    };
    let webcam_roundness = get_f64("webcamRoundness", 0.0, 1.0, default_roundness);

    let webcam_layout_preset = get_str("webcamLayoutPreset")
        .filter(|p| {
            matches!(
                *p,
                "picture-in-picture" | "dual-frame" | "vertical-stack" | "camera-only" | "no-webcam"
            )
        })
        .unwrap_or("picture-in-picture")
        .to_owned();

    let webcam_anchor = get_str("webcamAnchor")
        .filter(|a| WEBCAM_ANCHORS.contains(a))
        .unwrap_or("bottom-right")
        .to_owned();

    let stored_crop = legacy
        .and_then(|m| m.get("webcamCropRegion"))
        .and_then(Value::as_object)
        .and_then(|obj| {
            let x = obj.get("x")?.as_f64()?;
            let y = obj.get("y")?.as_f64()?;
            let w = obj.get("width")?.as_f64()?;
            let h = obj.get("height")?.as_f64()?;
            if x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite() {
                let w = w.clamp(1.0 / 3.0, 1.0);
                let h = h.clamp(1.0 / 3.0, 1.0);
                Some(CropRegionView {
                    x: x.clamp(0.0, (1.0 - w).max(0.0)),
                    y: y.clamp(0.0, (1.0 - h).max(0.0)),
                    width: w,
                    height: h,
                })
            } else {
                None
            }
        })
        .unwrap_or(CropRegionView {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        });

    let webcam_crop_pan = legacy
        .and_then(|m| m.get("webcamCropPan"))
        .and_then(Value::as_object)
        .and_then(|obj| {
            let x = obj.get("x")?.as_f64()?;
            let y = obj.get("y")?.as_f64()?;
            if x.is_finite() && y.is_finite() {
                Some(CropPanView {
                    x: x.clamp(0.0, 1.0),
                    y: y.clamp(0.0, 1.0),
                })
            } else {
                None
            }
        })
        .unwrap_or_else(|| CropPanView {
            x: if stored_crop.width < 1.0 - 1e-6 {
                (stored_crop.x / (1.0 - stored_crop.width)).clamp(0.0, 1.0)
            } else {
                0.5
            },
            y: if stored_crop.height < 1.0 - 1e-6 {
                (stored_crop.y / (1.0 - stored_crop.height)).clamp(0.0, 1.0)
            } else {
                0.5
            },
        });

    let webcam_crop_region = CropRegionView {
        x: webcam_crop_pan.x * (1.0 - stored_crop.width),
        y: webcam_crop_pan.y * (1.0 - stored_crop.height),
        width: stored_crop.width,
        height: stored_crop.height,
    };

    let raw_bg_mode = get_str("webcamBackgroundMode");
    let webcam_background_mode = match raw_bg_mode {
        Some("chromakey") => "transparent",
        Some(m) if WEBCAM_BACKGROUND_MODES.contains(&m) => m,
        _ => "none",
    }
    .to_owned();
    let webcam_keying_method = match get_str("webcamKeyingMethod") {
        Some(m) if WEBCAM_KEYING_METHODS.contains(&m) => m,
        _ if raw_bg_mode == Some("chromakey") => "chromakey",
        _ => "ai",
    }
    .to_owned();
    let webcam_chroma_key_color = get_str("webcamChromaKeyColor")
        .filter(|c| c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or("#00FF00")
        .to_owned();
    let webcam_chroma_key_similarity = get_f64("webcamChromaKeySimilarity", 0.0, 1.0, 0.4);
    let webcam_chroma_key_smoothness = get_f64("webcamChromaKeySmoothness", 0.0, 1.0, 0.15);
    let webcam_chroma_key_spill = get_f64("webcamChromaKeySpill", 0.0, 1.0, 0.5);
    let webcam_wallpaper = get_str("webcamWallpaper")
        .unwrap_or(DEFAULT_WALLPAPER)
        .to_owned();

    let cursor_theme = get_str("cursorTheme")
        .filter(|id| CURSOR_THEME_ENTRIES.iter().any(|(tid, _)| tid == id))
        .unwrap_or("default")
        .to_owned();

    let as_arrow: Vec<String> = match legacy.and_then(|m| m.get("cursorAsArrow")).and_then(Value::as_array) {
        Some(arr) => {
            let chosen: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
            CURSOR_KIND_IDS
                .iter()
                .filter(|k| chosen.contains(k))
                .map(|k| (*k).to_owned())
                .collect()
        }
        None => {
            if get_bool("cursorAlwaysArrow", false) {
                CURSOR_KIND_IDS.iter().map(|k| (*k).to_owned()).collect()
            } else {
                DEFAULT_CURSOR_AS_ARROW
                    .iter()
                    .map(|k| (*k).to_owned())
                    .collect()
            }
        }
    };

    let color_lut = openscreen_core::lut::read_color_lut_settings(legacy, doc.color_lut.as_ref());
    let lut_preset = color_lut
        .as_ref()
        .map(openscreen_core::lut::ColorLutSettings::canonical_preset_id)
        .unwrap_or_else(|| openscreen_core::lut::LUT_PRESET_NONE.to_owned());
    let lut_custom_path = color_lut
        .as_ref()
        .and_then(|c| c.resolved_custom_path().map(ToOwned::to_owned));
    let lut_intensity = color_lut
        .as_ref()
        .map(|c| c.effective_intensity() as f64)
        .unwrap_or_else(|| get_f64("lutIntensity", 0.0, 1.0, 1.0));

    EffectiveEditorSettings {
        wallpaper,
        wallpaper_motion,
        frame: frame.to_owned(),
        frame_theme,
        aspect_ratio,
        format_follow_cursor,
        shadow_intensity: get_f64("shadowIntensity", 0.0, 1.0, 0.6),
        background_blur,
        motion_blur_amount: get_f64("motionBlurAmount", 0.0, 1.0, 0.2),
        depth_of_field: get_bool("depthOfField", true),
        lut_preset,
        lut_custom_path,
        lut_intensity,
        border_radius: get_f64("borderRadius", 0.0, 64.0, 40.0),
        padding: get_f64("padding", 0.0, 100.0, 50.0),
        webcam_layout_preset,
        webcam_mask_shape,
        webcam_roundness,
        webcam_mirrored: get_bool("webcamMirrored", false),
        webcam_reactive_zoom: get_bool("webcamReactiveZoom", true),
        webcam_size_preset: get_f64("webcamSizePreset", 15.0, 60.0, 40.0),
        webcam_anchor,
        webcam_crop_region,
        webcam_crop_pan,
        webcam_background_mode,
        webcam_keying_method,
        webcam_chroma_key_color,
        webcam_chroma_key_similarity,
        webcam_chroma_key_smoothness,
        webcam_chroma_key_spill,
        webcam_wallpaper,
        webcam_blur_intensity: get_f64("webcamBlurIntensity", 0.0, 1.0, 0.5),
        audio_gain_db: get_f64("audioGainDb", -12.0, 12.0, 0.0),
        recording_muted: get_bool("recordingMuted", false) || get_bool("muteRecording", false),
        mix_to_mono: doc.mix_to_mono(),
        loudness_preset: doc.loudness_preset().as_str().to_owned(),
        loudness_target_lufs: doc.loudness_target_lufs(),
        auto_focus_all: doc.auto_focus_all(),
        cursor: CursorSettingsView {
            show: get_bool("cursorShow", true),
            auto_hide: get_bool("cursorAutoHide", false),
            theme: cursor_theme,
            as_arrow,
            size: get_f64("cursorSize", 0.5, 6.0, 3.6),
            smoothing: get_f64("cursorSmoothing", 0.0, 1.0, 0.3),
            motion_blur: get_f64("cursorMotionBlur", 0.0, 1.0, 0.35),
            click_bounce: get_f64("cursorClickBounce", 0.0, 2.0, 1.0),
            click_impact: get_bool("cursorClickImpact", false),
            click_sound: get_bool("cursorClickSound", false),
            click_sound_gain_db: get_f64("cursorClickSoundGainDb", -24.0, 0.0, 0.0),
            model3d: get_bool("cursorModel3d", false),
            touch_trail: get_bool("cursorTouchTrail", false),
        },
    }
}

pub(super) fn settings_for_model(doc: &AxcutDocument) -> Value {
    let mut s = read_effective_editor_settings(doc);
    s.wallpaper = elide_data_url(&s.wallpaper);
    s.webcam_wallpaper = elide_data_url(&s.webcam_wallpaper);
    serde_json::to_value(s).unwrap_or_else(|_| json!({}))
}

pub(super) fn has_any_clip_with_camera(doc: &AxcutDocument) -> bool {
    doc.timeline.clips.iter().any(|c| {
        doc.assets
            .iter()
            .find(|a| a.id == c.asset_id)
            .and_then(|a| a.camera_track.as_ref())
            .is_some()
    })
}

pub(super) fn inactive_settings(doc: &AxcutDocument) -> Map<String, Value> {
    let s = read_effective_editor_settings(doc);
    let mut out = Map::new();

    if is_solid_color_wallpaper(&s.wallpaper) {
        out.insert(
            "wallpaperMotion".into(),
            json!("Only a gradient or image wallpaper moves; this one is a solid colour."),
        );
    }

    match format_fill_availability(doc) {
        FormatFillAvailability::Available => {}
        FormatFillAvailability::None => {
            out.insert(
                "formatFollowCursor".into(),
                json!("The format is auto or the recording's own shape, so the recording already fills it."),
            );
        }
        FormatFillAvailability::Mixed => {
            out.insert(
                "formatFollowCursor".into(),
                json!("The clips differ in shape, so no single window rule suits them all."),
            );
        }
        FormatFillAvailability::Layout => {
            out.insert(
                "formatFollowCursor".into(),
                json!("A side-by-side or stacked camera layout already fills its own slot."),
            );
        }
        FormatFillAvailability::Frame => {
            out.insert(
                "formatFollowCursor".into(),
                json!("A device frame is drawn around the whole recording."),
            );
        }
    }

    if s.frame == "none" {
        out.insert("frameTheme".into(), json!("No frame is drawn (frame is none)."));
    }
    if s.padding == 0.0 && s.frame == "none" {
        out.insert(
            "borderRadius".into(),
            json!("At padding 0 with no frame the corners are square."),
        );
    }
    if !doc.zoom_ranges.iter().any(|z| z.rotation_preset.is_some()) {
        out.insert(
            "depthOfField".into(),
            json!("It only blurs a 3D-tilted zoom (rotationPreset), and there is none."),
        );
    }
    if s.lut_preset == openscreen_core::lut::LUT_PRESET_NONE && s.lut_custom_path.is_none() {
        out.insert(
            "lutIntensity".into(),
            json!("No color grade LUT is active (lutPreset is none)."),
        );
    }

    if !has_any_clip_with_camera(doc) {
        for key in [
            "webcamLayoutPreset",
            "webcamMaskShape",
            "webcamRoundness",
            "webcamMirrored",
            "webcamReactiveZoom",
            "webcamSizePreset",
            "webcamAnchor",
            "webcamCropRegion",
            "webcamCropPan",
            "webcamBackgroundMode",
            "webcamKeyingMethod",
            "webcamChromaKeyColor",
            "webcamChromaKeySimilarity",
            "webcamChromaKeySmoothness",
            "webcamChromaKeySpill",
            "webcamWallpaper",
            "webcamBlurIntensity",
        ] {
            out.insert(key.into(), json!("No clip on the timeline has a camera."));
        }
    } else {
        let has_pip_passage = layout_runs(doc)
            .iter()
            .any(|r| r.member.preset == LayoutPreset::PictureInPicture);
        if s.webcam_layout_preset != "picture-in-picture" && !has_pip_passage {
            let why = format!(
                "Only the picture-in-picture layout has it; the layout is {}.",
                s.webcam_layout_preset
            );
            for key in [
                "webcamMaskShape",
                "webcamRoundness",
                "webcamSizePreset",
                "webcamAnchor",
            ] {
                out.insert(key.into(), json!(why));
            }
            out.insert(
                "webcamReactiveZoom".into(),
                json!(format!(
                    "Only a picture-in-picture camera shrinks on zoom; the layout is {}.",
                    s.webcam_layout_preset
                )),
            );
        }
        if s.webcam_background_mode == "none" {
            out.insert(
                "webcamKeyingMethod".into(),
                json!("Only used when webcamBackgroundMode is transparent, blur, or custom."),
            );
        }
        if s.webcam_background_mode == "none" || s.webcam_keying_method != "chromakey" {
            for key in [
                "webcamChromaKeyColor",
                "webcamChromaKeySimilarity",
                "webcamChromaKeySmoothness",
                "webcamChromaKeySpill",
            ] {
                out.insert(
                    key.into(),
                    json!("Only used when webcamKeyingMethod is chromakey and webcamBackgroundMode is not none."),
                );
            }
        }
        if s.webcam_background_mode != "blur" {
            out.insert(
                "webcamBlurIntensity".into(),
                json!("Only used when webcamBackgroundMode is blur."),
            );
        }
        if s.webcam_background_mode != "custom" {
            out.insert(
                "webcamWallpaper".into(),
                json!("Only used when webcamBackgroundMode is custom."),
            );
        }
    }

    if !s.cursor.show {
        let why = "The cursor is hidden (cursor.show is false).";
        for key in [
            "cursor.autoHide",
            "cursor.model3d",
            "cursor.touchTrail",
            "cursor.asArrow",
            "cursor.clickImpact",
            "cursor.clickSound",
            "cursor.clickSoundGainDb",
        ] {
            out.insert(key.into(), json!(why));
        }
    } else {
        if s.cursor.theme == "touch" {
            for key in [
                "cursor.model3d",
                "cursor.asArrow",
                "cursor.motionBlur",
                "cursor.clickBounce",
            ] {
                out.insert(key.into(), json!("Not used by the Touch cursor style."));
            }
        } else {
            out.insert(
                "cursor.touchTrail".into(),
                json!("Only used when cursor.theme is touch."),
            );
        }
        if !s.cursor.click_sound {
            out.insert(
                "cursor.clickSoundGainDb".into(),
                json!("The click sound is off (cursor.clickSound is false)."),
            );
        }
    }

    out
}

pub(super) fn settings_context(doc: &AxcutDocument) -> Value {
    let mut aspect_ratios: Vec<&str> = Vec::new();
    if is_auto_format_available(doc) {
        aspect_ratios.push("auto");
    }
    aspect_ratios.extend(ASPECT_RATIO_PRESETS);

    let original_ratios: Vec<Value> = collect_native_formats(doc)
        .into_iter()
        .map(|f| {
            json!({
                "token": f.token,
                "width": f.width,
                "height": f.height,
                "clipCount": f.clip_count,
            })
        })
        .collect();

    let format_fill = match format_fill_availability(doc) {
        FormatFillAvailability::None => "none",
        FormatFillAvailability::Mixed => "mixed",
        FormatFillAvailability::Layout => "layout",
        FormatFillAvailability::Frame => "frame",
        FormatFillAvailability::Available => "available",
    };

    let cursor_themes: Vec<Value> = CURSOR_THEME_ENTRIES
        .iter()
        .map(|(id, name)| json!({ "id": id, "name": name }))
        .collect();

    json!({
        "note": "settings uses setEditorSettings' own shape. inactive lists each setting the editor hides in this state, and why. The captions are not here: getCaptions reads them, setCaptionSettings sets them.",
        "aspectRatios": aspect_ratios,
        "originalAspectRatios": original_ratios,
        "formatFill": format_fill,
        "hasTiltedZoom": doc.zoom_ranges.iter().any(|z| z.rotation_preset.is_some()),
        "bundledWallpapers": BUNDLED_WALLPAPERS,
        "cursorThemes": cursor_themes,
        "cameraSegmentation": Value::Null,
        "inactive": inactive_settings(doc),
    })
}

// ---------------------------------------------------------------------------
// Complete `getCurrentDocument` projection
// ---------------------------------------------------------------------------

pub(super) fn build_current_document_json(doc: &AxcutDocument) -> Value {
    let raw_duration_sec = round3(raw_timeline_duration_sec(doc));
    let speeds = doc_speed_spans(doc);
    let edited_duration_sec = round3(total_programme_duration_sec(
        &doc.timeline.clips,
        &doc.timeline.trim_ranges,
        &speeds,
    ));

    let primary_asset_id = doc
        .project
        .primary_asset_id
        .clone()
        .or_else(|| doc.assets.first().map(|a| a.id.clone()));

    let asset_labels: HashMap<&str, &str> = doc
        .assets
        .iter()
        .map(|a| (a.id.as_str(), a.label.as_str()))
        .collect();

    let assets: Vec<Value> = doc
        .assets
        .iter()
        .map(|a| {
            let has_transcript = doc.transcripts.iter().any(|t| t.asset_id == a.id)
                || doc.transcript.as_ref().is_some_and(|t| t.asset_id == a.id);
            let mut obj = Map::new();
            obj.insert("id".into(), json!(a.id));
            obj.insert("kind".into(), serde_json::to_value(a.kind).unwrap_or(json!("video")));
            obj.insert("label".into(), json!(a.label));
            obj.insert("durationSec".into(), json!(a.duration_sec));
            obj.insert("hasCameraTrack".into(), json!(a.camera_track.is_some()));
            obj.insert(
                "cameraVisible".into(),
                json!(a.camera_track.as_ref().is_some_and(|c| c.visible)),
            );
            obj.insert(
                "hasCursorTelemetry".into(),
                match has_cursor_telemetry_tri_state(a) {
                    Some(b) => Value::Bool(b),
                    None => Value::Null,
                },
            );
            obj.insert("hasTranscript".into(), json!(has_transcript));
            if let Some(ref v) = a.video {
                obj.insert(
                    "video".into(),
                    json!({
                        "codec": v.codec,
                        "width": v.width,
                        "height": v.height,
                        "fps": v.fps,
                    }),
                );
            }
            if let Some(ref fail) = a.transcription_failure {
                obj.insert(
                    "transcriptionFailure".into(),
                    json!({
                        "kind": fail.kind,
                        "message": fail.message,
                    }),
                );
            }
            Value::Object(obj)
        })
        .collect();

    let clips: Vec<Value> = doc
        .timeline
        .clips
        .iter()
        .enumerate()
        .map(|(index, c)| {
            let mut obj = Map::new();
            obj.insert("id".into(), json!(c.id));
            obj.insert("index".into(), json!(index));
            obj.insert("assetId".into(), json!(c.asset_id));
            let label = if !c.reason.is_empty() {
                c.reason.as_str()
            } else {
                asset_labels.get(c.asset_id.as_str()).copied().unwrap_or("")
            };
            obj.insert("label".into(), json!(label));
            obj.insert("reason".into(), json!(c.reason));
            obj.insert("origin".into(), serde_json::to_value(c.origin).unwrap_or(json!("user")));
            obj.insert("sourceStartSec".into(), json!(c.source_start_sec));
            obj.insert("sourceEndSec".into(), json!(c.source_end_sec));
            obj.insert("timelineStartSec".into(), json!(c.timeline_start_sec));
            obj.insert("timelineEndSec".into(), json!(c.timeline_end_sec));
            if let Some(crop) = c.crop_region {
                obj.insert("cropRegion".into(), serde_json::to_value(crop).unwrap_or(Value::Null));
            }
            if c.rotation == Some(180) {
                obj.insert("rotation".into(), json!(180));
            }
            Value::Object(obj)
        })
        .collect();

    let trim_ranges: Vec<Value> = doc
        .timeline
        .trim_ranges
        .iter()
        .map(|t| {
            json!({
                "id": t.id,
                "assetId": t.asset_id,
                "clipId": t.clip_id,
                "startSec": t.start_sec,
                "endSec": t.end_sec,
                "reason": t.reason,
            })
        })
        .collect();

    let (zoom_views, chained_pans) = zoom_transitions_for_doc(doc);
    let zoom_ranges: Vec<Value> = zoom_views
        .into_iter()
        .map(|v| {
            let mut obj = Map::new();
            obj.insert("id".into(), json!(v.id));
            obj.insert("startMs".into(), json!(v.start_ms));
            obj.insert("endMs".into(), json!(v.end_ms));
            obj.insert("startSec".into(), json!(round_sec_from_ms(v.start_ms)));
            obj.insert("endSec".into(), json!(round_sec_from_ms(v.end_ms)));
            if let Some(ref from_id) = v.pan_from_zoom_id {
                obj.insert("panFromZoomId".into(), json!(from_id));
            } else {
                obj.insert("zoomInFromSec".into(), json!(round_sec_from_ms(v.in_from_ms)));
            }
            if let (Some(ref to_id), Some(until_ms)) = (&v.pan_to_zoom_id, v.pan_until_ms) {
                obj.insert("panToZoomId".into(), json!(to_id));
                obj.insert("panUntilSec".into(), json!(round_sec_from_ms(until_ms)));
            } else {
                obj.insert("zoomOutUntilSec".into(), json!(round_sec_from_ms(v.out_until_ms)));
            }
            obj.insert("transitionSec".into(), json!(round_sec_from_ms(v.duration_ms)));
            if let Some(side) = cut_side_label(
                v.cut_in_ms,
                v.cut_in_by_junction,
                v.cut_out_ms,
                v.cut_out_by_junction,
                false,
            ) {
                obj.insert("cutByTrim".into(), json!(side));
            }
            if let Some(side) = cut_side_label(
                v.cut_in_ms,
                v.cut_in_by_junction,
                v.cut_out_ms,
                v.cut_out_by_junction,
                true,
            ) {
                obj.insert("cutByJunction".into(), json!(side));
            }
            obj.insert("depth".into(), json!(v.depth));
            obj.insert("renderedScale".into(), json!(v.rendered_scale));
            if let Some(cs) = v.custom_scale {
                obj.insert("customScale".into(), json!(cs));
                obj.insert("depthIsOverridden".into(), json!(true));
            } else {
                obj.insert("depthIsOverridden".into(), json!(false));
            }
            if let Some(rp) = v.rotation_preset {
                obj.insert("rotationPreset".into(), serde_json::to_value(rp).unwrap_or(Value::Null));
            }
            obj.insert("focus".into(), json!({ "cx": v.focus.cx, "cy": v.focus.cy }));
            obj.insert(
                "focusMode".into(),
                serde_json::to_value(v.focus_mode).unwrap_or(json!("manual")),
            );
            obj.insert("hideCursor".into(), json!(v.hide_cursor));
            obj.insert("source".into(), serde_json::to_value(v.source).unwrap_or(json!("manual")));
            Value::Object(obj)
        })
        .collect();

    let speed_regions: Vec<Value> = read_speed_pills(doc)
        .into_iter()
        .map(|s| {
            json!({
                "id": s.id,
                "startSec": s.start_sec,
                "endSec": s.end_sec,
                "speed": s.speed,
            })
        })
        .collect();

    let annotations: Vec<Value> = pills::region_pills(&doc.annotations)
        .into_iter()
        .map(|p| {
            let mut obj = annotation_for_agent(&p.member);
            obj.insert("id".into(), json!(p.ids[0]));
            obj.insert("startSec".into(), json!(round3(p.start)));
            obj.insert("endSec".into(), json!(round3(p.end)));
            Value::Object(obj)
        })
        .collect();

    let layout_segments: Vec<Value> = layout_runs(doc)
        .into_iter()
        .map(|r| {
            let mut obj = Map::new();
            obj.insert("id".into(), json!(r.ids[0]));
            obj.insert("startSec".into(), json!(round3(r.start)));
            obj.insert("endSec".into(), json!(round3(r.end)));
            obj.insert("preset".into(), json!(r.member.preset));
            if let Some(anc) = effective_pip_anchor(doc, &r.member) {
                obj.insert("pipAnchor".into(), json!(anc));
            }
            Value::Object(obj)
        })
        .collect();

    let audio_tracks: Vec<Value> = collapse_audio_tracks_to_pills(&doc.audio_tracks)
        .into_iter()
        .map(|t| {
            json!({
                "id": t.id,
                "assetId": t.asset_id,
                "label": t.label,
                "kind": t.kind,
                "startMs": t.start_ms,
                "endMs": t.end_ms,
                "startSec": round_sec_from_ms(t.start_ms),
                "endSec": round_sec_from_ms(t.end_ms),
                "offsetSec": round_sec_from_ms(t.offset_ms as f64),
                "gainDb": t.gain_db,
                "fadeInMs": t.fade_in_ms,
                "fadeOutMs": t.fade_out_ms,
                "muted": t.muted,
                "loop": t.loop_enabled,
            })
        })
        .collect();

    let (effects, effect_definitions) =
        openscreen_core::shader_effects::shader_effect_summary_json(doc);
    let depth_legend = (1u8..=6)
        .map(|d| format!("{d}={:.2}×", zoom_scale_for_depth(d)))
        .collect::<Vec<_>>()
        .join(", ");

    let has_transcript = !doc.transcripts.is_empty() || doc.transcript.is_some();

    json!({
        "timeBaseNote": "clips and trims are in source-time seconds; zooms, speedRegions, annotations, effects and audioTracks are in virtual (edited-timeline) seconds.",
        "zoomNote": format!("renderedScale is what the viewer sees (depth is an ordinal: {depth_legend}). When customScale is set, depthIsOverridden is true."),
        "layoutNote": "layoutSegments use RAW document-timeline seconds and form a continuous partition. Positioned PiP segments carry `pipAnchor` (`bottom-right`, `bottom-left`, `top-left`, `top-right`, etc.). Camera presets require linked webcam footage (assets[].hasCameraTrack).",
        "cursorNote": "assets[].hasCursorTelemetry is three-valued: true (readable sidecar), false (checked and absent), null (could not inspect from here).",
        "project": {
            "id": doc.project.id,
            "title": doc.project.title,
            "createdAt": doc.project.created_at,
            "updatedAt": doc.project.updated_at,
            "primaryAssetId": primary_asset_id,
            "vocabulary": doc.project.vocabulary,
        },
        "primaryAssetId": primary_asset_id,
        "vocabulary": doc.project.vocabulary,
        "timelineEndSec": raw_duration_sec,
        "rawDurationSec": raw_duration_sec,
        "editedDurationSec": edited_duration_sec,
        "hasAnyCamera": has_any_clip_with_camera(doc),
        "autoFocusAll": doc.auto_focus_all(),
        "hasTranscript": has_transcript,
        "assets": assets,
        "clips": clips,
        "trimRanges": trim_ranges,
        "zoomRanges": zoom_ranges,
        "chainedPans": chained_pans,
        "speedRegions": speed_regions,
        "annotations": annotations,
        "layoutSegments": layout_segments,
        "audioTracks": audio_tracks,
        "effects": effects,
        "effectDefinitions": effect_definitions,
        "settings": settings_for_model(doc),
        "settingsContext": settings_context(doc),
    })
}

/// Snapshot of all current modifier IDs + trim IDs for reporting edit casualties (`droppedByEdit`).
pub(super) fn snapshot_modifier_and_trim_ids(doc: &AxcutDocument) -> (Vec<String>, Vec<String>) {
    let mut mods = Vec::new();
    mods.extend(doc.zoom_ranges.iter().map(|r| r.id.clone()));
    mods.extend(doc.annotations.iter().map(|r| r.id.clone()));
    if let Some(lrs) = &doc.layout_regions {
        mods.extend(lrs.iter().map(|r| r.id.clone()));
    }
    if let Some(fxs) = &doc.shader_effect_ranges {
        mods.extend(fxs.iter().map(|r| r.id.clone()));
    }
    mods.extend(read_speed_pills(doc).into_iter().map(|s| s.id));
    let trims = doc.timeline.trim_ranges.iter().map(|t| t.id.clone()).collect();
    (mods, trims)
}

pub(super) fn dropped_by_edit(before: &AxcutDocument, after: &AxcutDocument) -> BTreeMap<&'static str, Vec<String>> {
    let (before_mods, before_trims) = snapshot_modifier_and_trim_ids(before);
    let (after_mods, after_trims) = snapshot_modifier_and_trim_ids(after);
    let after_mod_set: std::collections::HashSet<&str> = after_mods.iter().map(String::as_str).collect();
    let after_trim_set: std::collections::HashSet<&str> = after_trims.iter().map(String::as_str).collect();
    let mut out = BTreeMap::new();
    out.insert(
        "droppedModifierIds",
        before_mods
            .into_iter()
            .filter(|id| !after_mod_set.contains(id.as_str()))
            .collect(),
    );
    out.insert(
        "droppedTrimIds",
        before_trims
            .into_iter()
            .filter(|id| !after_trim_set.contains(id.as_str()))
            .collect(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{call_tool, McpCoreContext};
    use openscreen_core::document::{
        create_empty_document, AnnotationStyle, AxcutAssetVideo, AxcutCameraTrack, AxcutClip,
        AxcutRange, AxcutTrimRange, AxcutZoomRegion, Point2D, RegionOrigin, Rotation3DPreset,
        Size2D, ZoomFocus,
    };
    use openscreen_core::store::{next_unique_id, ProjectStore};

    #[test]
    fn get_current_document_projects_complete_v25_snapshot_and_cursor_tristate() {
        let dir = std::env::temp_dir().join(format!("os_mcp_docview_{}", next_unique_id("t")));
        std::fs::create_dir_all(&dir).unwrap();

        let vid_with_cursor = dir.join("rec_with_cursor.mp4");
        std::fs::write(&vid_with_cursor, b"fake").unwrap();
        std::fs::write(
            format!("{}.cursor.json", vid_with_cursor.display()),
            r#"{"samples":[{"timeMs":1000,"cx":0.4,"cy":0.5,"visible":true,"interactionType":"click"}]}"#,
        )
        .unwrap();

        let vid_no_cursor = dir.join("imported_no_cursor.mp4");
        std::fs::write(&vid_no_cursor, b"fake").unwrap();

        let missing_vid = dir.join("unmounted_missing.mp4");

        let store = ProjectStore::new(dir.join("projects"));
        let mut doc = create_empty_document("p_doc", "Doc View Test", "2026-12-26T00:00:00Z");
        doc.project.primary_asset_id = Some("a1".into());
        doc.project.vocabulary = Some("OpenScreen, WGSL".into());
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Take 1".into(),
            original_path: vid_with_cursor.to_string_lossy().into_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(15.0),
            size_bytes: None,
            video: Some(AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 60.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: Some(AxcutCameraTrack {
                source_path: "cam.mp4".into(),
                visible: true,
                ..Default::default()
            }),
        });
        doc.assets.push(AxcutAsset {
            id: "a2".into(),
            kind: AssetKind::Video,
            label: "Imported".into(),
            original_path: vid_no_cursor.to_string_lossy().into_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(5.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.assets.push(AxcutAsset {
            id: "a3".into(),
            kind: AssetKind::Video,
            label: "Unmounted".into(),
            original_path: missing_vid.to_string_lossy().into_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(5.0),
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
            source_end_sec: Some(15.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 15.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Intro".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: "t1".into(),
            asset_id: "a1".into(),
            clip_id: Some("c1".into()),
            start_sec: 1.5,
            end_sec: 2.5,
            reason: "pause".into(),
            origin: RegionOrigin::Agent,
        });
        doc.timeline.speed_ranges.push(AxcutRange {
            start_sec: 10.0,
            end_sec: 14.0,
            reason: "2×".into(),
        });
        // Two zooms: z1 near trim (cutByTrim = "in"), z2 chained 0.5s after z1!
        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "z1".into(),
            start_ms: 2800.0,
            end_ms: 5000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(2.8),
            source_end_sec: Some(5.0),
            depth: 3,
            focus: ZoomFocus { cx: 0.4, cy: 0.5 },
            focus_mode: Some(ZoomFocusMode::Manual),
            rotation_preset: Some(Rotation3DPreset::Left),
            custom_scale: None,
            source: Some(ZoomSource::Manual),
            hide_cursor: Some(true),
        });
        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "z2".into(),
            start_ms: 5500.0,
            end_ms: 7500.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(5.5),
            source_end_sec: Some(7.5),
            depth: 2,
            focus: ZoomFocus { cx: 0.7, cy: 0.3 },
            focus_mode: Some(ZoomFocusMode::Auto),
            rotation_preset: None,
            custom_scale: Some(2.75),
            source: Some(ZoomSource::Auto),
            hide_cursor: None,
        });
        doc.annotations.push(AxcutAnnotationRegion {
            id: "ann1".into(),
            start_ms: 3000.0,
            end_ms: 6000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(3.0),
            source_end_sec: Some(6.0),
            kind: AnnotationType::Text,
            content: "Hello".into(),
            text_content: Some("Hello".into()),
            image_content: None,
            space: Some("frame".into()),
            position: Point2D { x: 35.0, y: 40.0 },
            size: Size2D { width: 30.0, height: 10.0 },
            style: AnnotationStyle {
                color: "#ffffff".into(),
                background_color: "rgba(0, 0, 0, 0.7)".into(),
                last_background_color: None,
                font_size: 48.0,
                font_family: "Oswald".into(),
                font_weight: FontWeightKind::Bold,
                font_style: Default::default(),
                text_decoration: Default::default(),
                text_align: Default::default(),
                text_animation: Some(openscreen_core::document::TextAnimationKind::Pop),
            },
            z_index: 1,
            annotation_source: None,
            figure_data: None,
            blur_data: None,
        });
        store.save_project(doc).unwrap();

        let ctx = McpCoreContext::new(ProjectStore::new(dir.join("projects")), false);
        let res = call_tool(&ctx, "getCurrentDocument", &json!({ "projectId": "p_doc" }));
        assert!(!res.is_error, "{}", res.first_text());
        let val: Value = serde_json::from_str(&res.first_text()).unwrap();

        assert_eq!(val["project"]["id"], "p_doc");
        assert_eq!(val["project"]["vocabulary"], "OpenScreen, WGSL");
        assert_eq!(val["timelineEndSec"], 15.0);
        assert_eq!(val["rawDurationSec"], 15.0);
        // 15s - 1s trim - 2s saved by 2x over 4s = 12.0s edited duration
        assert_eq!(val["editedDurationSec"], 12.0);
        assert_eq!(val["hasAnyCamera"], true);

        // Three-valued cursor telemetry!
        let assets = val["assets"].as_array().unwrap();
        assert_eq!(assets[0]["hasCursorTelemetry"], Value::Bool(true));
        assert_eq!(assets[1]["hasCursorTelemetry"], Value::Bool(false));
        assert_eq!(assets[2]["hasCursorTelemetry"], Value::Null);
        assert_eq!(assets[0]["video"]["width"], 1920);
        assert_eq!(assets[0]["video"]["fps"], 60.0);

        // Zooms: canonical scale + customScale override + chained pan + cutByTrim
        let zooms = val["zoomRanges"].as_array().unwrap();
        assert_eq!(zooms.len(), 2);
        assert_eq!(zooms[0]["renderedScale"], 1.8);
        assert_eq!(zooms[0]["depthIsOverridden"], false);
        assert_eq!(zooms[0]["cutByTrim"], "in");
        assert_eq!(zooms[0]["panToZoomId"], "z2");
        assert_eq!(zooms[0]["hideCursor"], true);
        assert_eq!(zooms[1]["renderedScale"], 2.75);
        assert_eq!(zooms[1]["depthIsOverridden"], true);
        assert_eq!(zooms[1]["panFromZoomId"], "z1");
        assert_eq!(val["chainedPans"].as_array().unwrap().len(), 1);

        // Speed & annotations & layout & settings
        assert_eq!(val["speedRegions"][0]["speed"], 2.0);
        assert_eq!(val["annotations"][0]["type"], "text");
        assert_eq!(val["annotations"][0]["fontFamily"], "Oswald");
        assert_eq!(val["annotations"][0]["animation"], "pop");
        assert_eq!(val["layoutSegments"].as_array().unwrap().len(), 1);
        assert_eq!(val["settings"]["padding"], 50.0);
        assert!(val["settingsContext"]["bundledWallpapers"].as_array().unwrap().len() == 18);

        // Unknown project fails cleanly
        let err = call_tool(&ctx, "getCurrentDocument", &json!({ "projectId": "missing" }));
        assert!(err.is_error);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
