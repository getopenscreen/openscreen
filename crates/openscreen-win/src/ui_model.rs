//! Pure-Rust editor & HUD UI layout, hit-testing, UIA accessibility tree, and IME composition state
//! aligned with OpenScreen v4 (`EditorTopBar`, `ChatStripPanel`, `FloatingInspector`, `V4Timeline`,
//! `MediaStage`, `RecStage`, `ExportDialog`, and `SettingsDialog`).

use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use openscreen_core::ai::ChatMessage;
use openscreen_core::audio_live::{resolve_audio_mix, AudioMixerPlan};
use openscreen_core::commands::{CommandHistory, CommandOutcome, DocumentCommand};
use openscreen_core::document::{
    create_empty_document, AnnotationStyle, AnnotationType, ArrowDirection, AssetKind,
    AxcutAnnotationRegion, AxcutAsset, AxcutClip, AxcutClipCropRegion, AxcutDocument, AxcutRange,
    AxcutTranscript, AxcutWord, AxcutZoomRegion, BlurColor, BlurData, BlurShape, BlurType,
    FigureData, Point2D, RegionOrigin, Rotation3DPreset, Size2D, TextAnimationKind, WordSource,
    ZoomFocus, ZoomFocusMode, ANNOTATION_FONT_SIZE_MAX, ANNOTATION_FONT_SIZE_MIN,
};
use openscreen_core::export::{build_export_plan, ExportConfig, ExportFormat, ExportPlan, ExportQuality};
use openscreen_core::surface::{
    compute_preview_viewport, hit_test_overlays, project_overlays_at_time, OverlayHitBox,
    OverlayKind, ViewportRect,
};
use openscreen_core::region_clipboard;
use openscreen_core::timeline::pills;
use crate::pill_ops;

use crate::theme::{
    design_profile_for, is_rtl_locale, resolve_locale_bundle, AccessibilityPrefs, DesignPlatform,
    DesignProfile, LocaleBundle, ThemeMode, ThemeTokens,
};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RectF {
    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.width && py >= self.y && py <= self.y + self.height
    }
}

/// Panic-free size clamp: never panics when dynamic upper bound `max_v` drops below `min_v`
/// (e.g. narrow `9:16` portrait preview card or resized small window) or when any input is NaN.
#[inline]
pub fn safe_clamp_size(val: f32, min_v: f32, max_v: f32) -> f32 {
    let hi = if max_v.is_finite() { max_v.max(1.0) } else { 1.0 };
    let lo = if min_v.is_finite() { min_v.min(hi) } else { 1.0 };
    if val.is_finite() {
        val.clamp(lo, hi)
    } else {
        lo
    }
}

/// Panic-free coordinate clamp: pins to `min_v` when `max_v < min_v` instead of panicking in `f32::clamp`.
#[inline]
pub fn safe_clamp_pos(val: f32, min_v: f32, max_v: f32) -> f32 {
    let lo = if min_v.is_finite() { min_v } else { 0.0 };
    let hi = if max_v.is_finite() { max_v.max(lo) } else { lo };
    if val.is_finite() {
        val.clamp(lo, hi)
    } else {
        lo
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NativeCursorKind {
    Arrow,
    Hand,
    ResizeEw,
    ResizeNs,
    ResizeNwse,
    ResizeNesw,
    GrabMove,
    TextIbeam,
    Cross,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CropHandleKind {
    Move,
    Nw,
    Ne,
    Sw,
    Se,
    N,
    S,
    W,
    E,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditClipTrimHandle {
    Start,
    End,
    Playhead,
}

/// Hit-test interactive crop box handles (4 corner L-brackets, optional 4 edge bars, and interior move).
pub fn hit_test_crop_handles(
    crop_rect: RectF,
    px: f32,
    py: f32,
    corners_only: bool,
) -> Option<CropHandleKind> {
    let r = crop_rect;
    let x1 = r.x;
    let y1 = r.y;
    let x2 = r.x + r.width;
    let y2 = r.y + r.height;
    let c = 11.0_f32;
    let near = |a: f32, b: f32, tol: f32| (a - b).abs() <= tol;

    if near(px, x1, c) && near(py, y1, c) {
        return Some(CropHandleKind::Nw);
    }
    if near(px, x2, c) && near(py, y1, c) {
        return Some(CropHandleKind::Ne);
    }
    if near(px, x1, c) && near(py, y2, c) {
        return Some(CropHandleKind::Sw);
    }
    if near(px, x2, c) && near(py, y2, c) {
        return Some(CropHandleKind::Se);
    }
    if !corners_only {
        let e = 8.0_f32;
        if near(py, y1, e) && px >= x1 && px <= x2 {
            return Some(CropHandleKind::N);
        }
        if near(py, y2, e) && px >= x1 && px <= x2 {
            return Some(CropHandleKind::S);
        }
        if near(px, x1, e) && py >= y1 && py <= y2 {
            return Some(CropHandleKind::W);
        }
        if near(px, x2, e) && py >= y1 && py <= y2 {
            return Some(CropHandleKind::E);
        }
    }
    if crop_rect.contains(px, py) {
        return Some(CropHandleKind::Move);
    }
    None
}

/// Apply normalized crop box drag delta `[dx_norm, dy_norm]` with optional aspect ratio lock.
/// `locked_ratio` is visual `(width / height)` in display coordinates, and `preview_aspect` is
/// `preview_rect.width / preview_rect.height`.
pub fn apply_crop_drag(
    orig: [f32; 4],
    handle: CropHandleKind,
    dx_norm: f32,
    dy_norm: f32,
    locked_ratio: Option<f32>,
    preview_aspect: f32,
) -> [f32; 4] {
    apply_rect_drag(orig, handle, dx_norm, dy_norm, locked_ratio, preview_aspect, 0.10)
}

fn apply_rect_drag(
    orig: [f32; 4],
    handle: CropHandleKind,
    dx_norm: f32,
    dy_norm: f32,
    locked_ratio: Option<f32>,
    preview_aspect: f32,
    min_sz: f32,
) -> [f32; 4] {
    let [ox, oy, ow, oh] = orig;
    let right = (ox + ow).clamp(min_sz, 1.0);
    let bottom = (oy + oh).clamp(min_sz, 1.0);

    if handle == CropHandleKind::Move {
        let nx = (ox + dx_norm).clamp(0.0, (1.0 - ow).max(0.0));
        let ny = (oy + dy_norm).clamp(0.0, (1.0 - oh).max(0.0));
        return [nx, ny, ow, oh];
    }

    let mut nx1 = ox;
    let mut ny1 = oy;
    let mut nx2 = right;
    let mut ny2 = bottom;

    match handle {
        CropHandleKind::Nw => {
            nx1 = (ox + dx_norm).clamp(0.0, right - min_sz);
            ny1 = (oy + dy_norm).clamp(0.0, bottom - min_sz);
        }
        CropHandleKind::Ne => {
            nx2 = (right + dx_norm).clamp(ox + min_sz, 1.0);
            ny1 = (oy + dy_norm).clamp(0.0, bottom - min_sz);
        }
        CropHandleKind::Sw => {
            nx1 = (ox + dx_norm).clamp(0.0, right - min_sz);
            ny2 = (bottom + dy_norm).clamp(oy + min_sz, 1.0);
        }
        CropHandleKind::Se => {
            nx2 = (right + dx_norm).clamp(ox + min_sz, 1.0);
            ny2 = (bottom + dy_norm).clamp(oy + min_sz, 1.0);
        }
        CropHandleKind::N => ny1 = (oy + dy_norm).clamp(0.0, bottom - min_sz),
        CropHandleKind::S => ny2 = (bottom + dy_norm).clamp(oy + min_sz, 1.0),
        CropHandleKind::W => nx1 = (ox + dx_norm).clamp(0.0, right - min_sz),
        CropHandleKind::E => nx2 = (right + dx_norm).clamp(ox + min_sz, 1.0),
        CropHandleKind::Move => {}
    }

    let mut nw = (nx2 - nx1).max(min_sz);
    let mut nh = (ny2 - ny1).max(min_sz);

    if let Some(ratio) = locked_ratio {
        let norm_ratio = (ratio / preview_aspect.max(0.1)).max(0.05);
        // Fit `nw` and `nh` to `nw / nh == norm_ratio` while staying inside bounds anchored to the opposite edge
        match handle {
            CropHandleKind::N | CropHandleKind::S => {
                nw = (nh * norm_ratio).max(min_sz);
                let cx = ox + ow * 0.5;
                nx1 = (cx - nw * 0.5).clamp(0.0, (1.0 - nw).max(0.0));
                if nx1 + nw > 1.0 {
                    nw = 1.0 - nx1;
                    nh = (nw / norm_ratio).max(min_sz);
                }
                if handle == CropHandleKind::N {
                    ny1 = (bottom - nh).max(0.0);
                } else {
                    ny2 = (oy + nh).min(1.0);
                    nh = ny2 - oy;
                }
            }
            _ => {
                nh = nw / norm_ratio;
                if matches!(handle, CropHandleKind::Nw | CropHandleKind::Ne) {
                    if nh > bottom {
                        nh = bottom;
                        nw = nh * norm_ratio;
                    }
                    if matches!(handle, CropHandleKind::Nw) {
                        nx1 = (right - nw).max(0.0);
                    }
                    ny1 = (bottom - nh).max(0.0);
                } else {
                    if oy + nh > 1.0 {
                        nh = 1.0 - oy;
                        nw = nh * norm_ratio;
                    }
                    if matches!(handle, CropHandleKind::Sw | CropHandleKind::W) {
                        nx1 = (right - nw).max(0.0);
                    }
                }
                nh = nh.max(min_sz);
                nw = nw.max(min_sz);
            }
        }
    }

    let final_x = nx1.clamp(0.0, (1.0 - min_sz).max(0.0));
    let final_y = ny1.clamp(0.0, (1.0 - min_sz).max(0.0));
    let final_w = nw.clamp(min_sz, 1.0 - final_x);
    let final_h = nh.clamp(min_sz, 1.0 - final_y);
    [final_x, final_y, final_w, final_h]
}

/// Center a normalized crop rectangle matching `target_ratio` inside a viewport of `preview_aspect`.
pub fn fit_crop_to_ratio(target_ratio: f32, preview_aspect: f32) -> [f32; 4] {
    let norm_ratio = (target_ratio / preview_aspect.max(0.1)).max(0.05);
    let (w, h) = if norm_ratio >= 1.0 {
        (1.0_f32, (1.0 / norm_ratio).clamp(0.1, 1.0))
    } else {
        (norm_ratio.clamp(0.1, 1.0), 1.0_f32)
    };
    [((1.0 - w) * 0.5).max(0.0), ((1.0 - h) * 0.5).max(0.0), w, h]
}

/// Hit-test the EditClip trim track: left trim handle, right trim handle, or scrubber body.
pub fn hit_test_edit_clip_trim(
    track_rect: RectF,
    start_sec: f64,
    end_sec: f64,
    orig_dur: f64,
    px: f32,
    py: f32,
) -> Option<EditClipTrimHandle> {
    if py < track_rect.y - 6.0 || py > track_rect.y + track_rect.height + 6.0 {
        return None;
    }
    let dur = orig_dur.max(0.2);
    let sx = track_rect.x + ((start_sec / dur).clamp(0.0, 1.0) as f32) * track_rect.width;
    let ex = track_rect.x + ((end_sec / dur).clamp(0.0, 1.0) as f32) * track_rect.width;
    if (px - sx).abs() <= 11.0 && (ex - sx >= 14.0 || px <= sx) {
        return Some(EditClipTrimHandle::Start);
    }
    if (px - ex).abs() <= 11.0 {
        return Some(EditClipTrimHandle::End);
    }
    if px >= track_rect.x - 4.0 && px <= track_rect.x + track_rect.width + 4.0 {
        return Some(EditClipTrimHandle::Playhead);
    }
    None
}

/// Legacy `WebcamFraming` minimum uniform crop size (1/3 = 300% zoom).
pub const WEBCAM_MIN_CROP_SIZE: f32 = 1.0 / 3.0;

/// Free-aspect `WebcamFraming` minimum normalized crop width/height (`#16`).
pub const WEBCAM_FREE_MIN_CROP_SIZE: f32 = 0.15;

/// Normalize a free-aspect webcam crop `[x, y, width, height]` inside `[0..1]` with independent
/// minimum width/height of [`WEBCAM_FREE_MIN_CROP_SIZE`] (`0.15`).
pub fn normalize_webcam_crop_rect(rect: [f32; 4]) -> [f32; 4] {
    let w = if rect[2].is_finite() {
        rect[2].clamp(WEBCAM_FREE_MIN_CROP_SIZE, 1.0)
    } else {
        1.0
    };
    let h = if rect[3].is_finite() {
        rect[3].clamp(WEBCAM_FREE_MIN_CROP_SIZE, 1.0)
    } else {
        1.0
    };
    let x = if rect[0].is_finite() {
        rect[0].clamp(0.0, (1.0 - w).max(0.0))
    } else {
        0.0
    };
    let y = if rect[1].is_finite() {
        rect[1].clamp(0.0, (1.0 - h).max(0.0))
    } else {
        0.0
    };
    [x, y, w, h]
}

/// Apply free-aspect corner, edge, or interior-pan drag on the `WebcamFraming` widget (`#16`).
/// All 4 corners and 4 edges resize `x, y, width, height` independently with min `0.15` each.
pub fn apply_webcam_crop_drag(
    orig: [f32; 4],
    handle: CropHandleKind,
    dx_norm: f32,
    dy_norm: f32,
) -> [f32; 4] {
    let min_sz = WEBCAM_FREE_MIN_CROP_SIZE;
    let [ox, oy, ow, oh] = normalize_webcam_crop_rect(orig);
    let right = (ox + ow).clamp(min_sz, 1.0);
    let bottom = (oy + oh).clamp(min_sz, 1.0);

    if handle == CropHandleKind::Move {
        let nx = (ox + dx_norm).clamp(0.0, (1.0 - ow).max(0.0));
        let ny = (oy + dy_norm).clamp(0.0, (1.0 - oh).max(0.0));
        return [nx, ny, ow, oh];
    }

    let mut nx1 = ox;
    let mut ny1 = oy;
    let mut nx2 = right;
    let mut ny2 = bottom;

    match handle {
        CropHandleKind::Nw => {
            nx1 = (ox + dx_norm).clamp(0.0, right - min_sz);
            ny1 = (oy + dy_norm).clamp(0.0, bottom - min_sz);
        }
        CropHandleKind::Ne => {
            nx2 = (right + dx_norm).clamp(ox + min_sz, 1.0);
            ny1 = (oy + dy_norm).clamp(0.0, bottom - min_sz);
        }
        CropHandleKind::Sw => {
            nx1 = (ox + dx_norm).clamp(0.0, right - min_sz);
            ny2 = (bottom + dy_norm).clamp(oy + min_sz, 1.0);
        }
        CropHandleKind::Se => {
            nx2 = (right + dx_norm).clamp(ox + min_sz, 1.0);
            ny2 = (bottom + dy_norm).clamp(oy + min_sz, 1.0);
        }
        CropHandleKind::N => ny1 = (oy + dy_norm).clamp(0.0, bottom - min_sz),
        CropHandleKind::S => ny2 = (bottom + dy_norm).clamp(oy + min_sz, 1.0),
        CropHandleKind::W => nx1 = (ox + dx_norm).clamp(0.0, right - min_sz),
        CropHandleKind::E => nx2 = (right + dx_norm).clamp(ox + min_sz, 1.0),
        CropHandleKind::Move => {}
    }

    normalize_webcam_crop_rect([nx1, ny1, nx2 - nx1, ny2 - ny1])
}

/// Selection frame of an annotation: what is drawn of it (`project_overlays_at_time`), never too
/// small to be grabbed.
pub fn annotation_gimbal_rect(ov: &OverlayHitBox) -> RectF {
    let (width, height) = (ov.width.max(12.0), ov.height.max(12.0));
    RectF {
        x: ov.x + (ov.width - width) * 0.5,
        y: ov.y + (ov.height - height) * 0.5,
        width,
        height,
    }
}

/// Only a blur may change shape, so only a blur has handles on its sides.
fn annotation_has_corners_only(ov: &OverlayHitBox) -> bool {
    ov.kind != OverlayKind::BlurAnnotation
}

pub struct AnnotationDrag {
    pub handle: CropHandleKind,
    pub dx_norm: f32,
    pub dy_norm: f32,
    pub viewport_aspect: f32,
}

/// Apply a preview gimbal move/resize drag to an annotation (and any coalesced multi-clip
/// sibling fragments): the gesture itself is `openscreen_core::annotation_space::drag`, shared by
/// the three apps.
///
/// `orig_doc` holds the annotation as the gesture starts, already in the box it moves in
/// (`openscreen_core::annotation_space::reanchor`); its `space` is written along with the rect.
pub fn apply_preview_annotation_drag(
    doc: &mut AxcutDocument,
    orig_doc: &AxcutDocument,
    id: &str,
    drag: AnnotationDrag,
) -> bool {
    let Some(start) = orig_doc.annotations.iter().find(|a| a.id == id) else {
        return false;
    };
    let handle = match drag.handle {
        CropHandleKind::Move => [0, 0],
        CropHandleKind::N => [0, -1],
        CropHandleKind::S => [0, 1],
        CropHandleKind::W => [-1, 0],
        CropHandleKind::E => [1, 0],
        CropHandleKind::Nw => [-1, -1],
        CropHandleKind::Ne => [1, -1],
        CropHandleKind::Sw => [-1, 1],
        CropHandleKind::Se => [1, 1],
    };
    let next = openscreen_core::annotation_space::drag(
        start,
        handle,
        [f64::from(drag.dx_norm) * 100.0, f64::from(drag.dy_norm) * 100.0],
        f64::from(drag.viewport_aspect.max(0.1)),
    );
    pill_ops::edit_annotation(doc, id, |ann| {
        ann.space.clone_from(&next.space);
        ann.position = next.position;
        ann.size = next.size;
        ann.style.font_size = next.style.font_size;
    })
}

fn legacy_framing_from_crop_rect(rect: [f32; 4]) -> (f32, f32, f32) {
    let [cx, cy, cw, ch] = normalize_webcam_crop_rect(rect);
    let sz = cw.min(ch);
    let px = if 1.0 - cw > 0.0005 {
        (cx / (1.0 - cw)).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let py = if 1.0 - ch > 0.0005 {
        (cy / (1.0 - ch)).clamp(0.0, 1.0)
    } else {
        0.5
    };
    (sz, px, py)
}

fn parse_legacy_webcam_crop_rect(
    legacy: Option<&serde_json::Map<String, serde_json::Value>>,
) -> [f32; 4] {
    legacy
        .and_then(|m| m.get("webcamCropRegion"))
        .and_then(|v| v.as_object())
        .and_then(|cr| {
            let w = cr.get("width").and_then(|v| v.as_f64())? as f32;
            let h = cr.get("height").and_then(|v| v.as_f64()).unwrap_or(w as f64) as f32;
            let x = cr.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let y = cr.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            Some(normalize_webcam_crop_rect([x, y, w, h]))
        })
        .unwrap_or([0.0, 0.0, 1.0, 1.0])
}

/// Compute normalized `SceneCrop` `[x, y, width, height]` from legacy `WebcamFraming` `(size, pan_x, pan_y)`.
pub fn webcam_crop_region_from_framing(size: f32, pan_x: f32, pan_y: f32) -> [f32; 4] {
    let s = size.clamp(WEBCAM_MIN_CROP_SIZE, 1.0);
    let slack = (1.0 - s).max(0.0);
    let x = pan_x.clamp(0.0, 1.0) * slack;
    let y = pan_y.clamp(0.0, 1.0) * slack;
    [x, y, s, s]
}

/// Apply corner-zoom or interior-pan drag on the `WebcamFraming` widget (`RightPanes.tsx`).
pub fn apply_webcam_framing_drag(
    orig_size: f32,
    orig_pan: [f32; 2],
    handle: CropHandleKind,
    dx_norm: f32,
    dy_norm: f32,
) -> (f32, [f32; 2]) {
    let os = orig_size.clamp(WEBCAM_MIN_CROP_SIZE, 1.0);
    let orig_slack = (1.0 - os).max(0.0);
    if handle == CropHandleKind::Move {
        if orig_slack <= 0.0005 {
            return (os, [0.5, 0.5]);
        }
        let px = (orig_pan[0] + dx_norm / orig_slack).clamp(0.0, 1.0);
        let py = (orig_pan[1] + dy_norm / orig_slack).clamp(0.0, 1.0);
        return (os, [px, py]);
    }
    let ox = orig_pan[0].clamp(0.0, 1.0) * orig_slack;
    let oy = orig_pan[1].clamp(0.0, 1.0) * orig_slack;
    let delta = match handle {
        CropHandleKind::Se => dx_norm.max(dy_norm),
        CropHandleKind::Nw => (-dx_norm).max(-dy_norm),
        CropHandleKind::Ne => dx_norm.max(-dy_norm),
        CropHandleKind::Sw => (-dx_norm).max(dy_norm),
        _ => 0.0,
    };
    let anchor_right = matches!(handle, CropHandleKind::Nw | CropHandleKind::Sw);
    let anchor_bottom = matches!(handle, CropHandleKind::Nw | CropHandleKind::Ne);
    let max_size = {
        let mx = if anchor_right { ox + os } else { 1.0 - ox };
        let my = if anchor_bottom { oy + os } else { 1.0 - oy };
        mx.min(my).clamp(WEBCAM_MIN_CROP_SIZE, 1.0)
    };
    let ns = (os + delta).clamp(WEBCAM_MIN_CROP_SIZE, max_size);
    let nx = if anchor_right { (ox + os) - ns } else { ox };
    let ny = if anchor_bottom { (oy + os) - ns } else { oy };
    let new_slack = (1.0 - ns).max(0.0);
    if new_slack <= 0.0005 {
        (ns, [0.5, 0.5])
    } else {
        (
            ns,
            [
                (nx / new_slack).clamp(0.0, 1.0),
                (ny / new_slack).clamp(0.0, 1.0),
            ],
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillEdge {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomTrailKind {
    ZoomIn,
    ZoomOut,
    Pan,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ZoomTrailRect {
    pub zoom_id: String,
    pub kind: ZoomTrailKind,
    pub rect: RectF,
    pub cut_rect: Option<RectF>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimelineMarkerRect {
    pub id: String,
    pub raw_sec: f64,
    pub t_ms: f64,
    pub x: f32,
    pub rect: RectF,
    pub label: Option<String>,
    pub formatted_time: String,
}

/// Pure geometry hit-test for timeline pill resize handles (left/right edge).
///
/// Mirrors `V4Timeline.tsx`'s dual-mode handle affordance:
/// - Roomy pills (`width >= 20px`) host 8px inside resize handles (`-2..+8` from each edge)
/// - Compact narrow pills (`width < 20px`) mount flanking handles just outside the pill
///   so short pills remain both movable and resizable at any zoom level.
pub fn pill_resize_edge_hit(
    rect: RectF,
    kind: TimelinePillKind,
    px: f32,
    py: f32,
) -> Option<PillEdge> {
    if kind == TimelinePillKind::Clip || py < rect.y - 1.0 || py > rect.y + rect.height + 1.0 {
        return None;
    }
    if rect.width >= 20.0 {
        if px >= rect.x - 2.0 && px <= rect.x + 8.0 {
            Some(PillEdge::Left)
        } else if px >= rect.x + rect.width - 8.0 && px <= rect.x + rect.width + 2.0 {
            Some(PillEdge::Right)
        } else {
            None
        }
    } else if px >= rect.x - 9.0 && px <= rect.x - 1.0 {
        Some(PillEdge::Left)
    } else if px >= rect.x + rect.width + 1.0 && px <= rect.x + rect.width + 9.0 {
        Some(PillEdge::Right)
    } else {
        None
    }
}

pub fn pill_expanded_hit(rect: RectF, kind: TimelinePillKind, px: f32, py: f32) -> bool {
    rect.contains(px, py) || pill_resize_edge_hit(rect, kind, px, py).is_some()
}

/// The strip on top of a clip card: its duration, the handle, then the pencil and the trash.
/// Clicking anywhere else on it selects the clip, and dragging it moves the clip.
fn clip_strip_button(card: RectF, from_end: f32) -> RectF {
    let size = openscreen_core::level_lane::clip_grip(card.height.into()) as f32;
    RectF { x: card.x + card.width - 5.0 - (size + 4.0) * from_end - size, y: card.y, width: size, height: size }
}

/// Opens the start and end of the clip. Alone on a card too narrow for the trash.
pub fn clip_edit_badge_rect(card: RectF) -> Option<RectF> {
    let from_end = if clip_delete_badge_rect(card).is_some() { 1.0 } else { 0.0 };
    (card.width > 40.0).then(|| clip_strip_button(card, from_end))
}

pub fn clip_delete_badge_rect(card: RectF) -> Option<RectF> {
    (card.width >= 76.0).then(|| clip_strip_button(card, 0.0))
}

pub fn zoom_transition_sec(scale: f64) -> f64 {
    0.600 + 0.550 * scale.max(1.0).ln()
}

pub fn raw_timeline_duration_sec(doc: &AxcutDocument) -> f64 {
    openscreen_core::audio_live::raw_timeline_duration_sec(doc)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportPhase {
    #[default]
    Idle,
    Configuring,
    Rendering,
    Writing,
    Done,
    Error,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SharePhase {
    #[default]
    Idle,
    Authorizing,
    Uploading,
    Done,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportCopyFeedback {
    VideoFile,
    FilePath,
    ShareUrl,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SttPhase {
    #[default]
    Idle,
    Downloading,
    Starting,
    Transcribing,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelinePillRect {
    pub id: String,
    pub kind: TimelinePillKind,
    pub label: String,
    pub selected: bool,
    #[serde(default)]
    pub is_synth_speech: bool,
    pub rect: RectF,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TimelinePillKind {
    Clip,
    Zoom,
    Trim,
    Annotation,
    Speed,
    Audio,
    Layout,
    ShaderEffect,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EditorWorkspaceMode {
    Media,
    #[default]
    Edit,
    Rec,
}

/// Real 5 facets matching `src/components/ai-edition/v4/FloatingInspector.tsx`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranscriptSubtab {
    #[default]
    Transcript,
    Captions,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InspectorFacet {
    #[default]
    Effects,
    Layout,
    Audio,
    Cursor,
    Transcript,
}

pub const ALL_INSPECTOR_FACETS: [InspectorFacet; 5] = [
    InspectorFacet::Effects,
    InspectorFacet::Layout,
    InspectorFacet::Audio,
    InspectorFacet::Cursor,
    InspectorFacet::Transcript,
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SettingsTab {
    #[default]
    Llm,
    AudioStt,
    #[serde(alias = "tts-heygen", alias = "avatars")]
    VoiceLipSync,
    Mcp,
    Sharing,
    Hotkeys,
    SafeStorageMigration,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActiveDialog {
    #[default]
    None,
    Export,
    Settings,
    EditClip,
    ManageRecordings,
    Shortcuts,
    About,
    RecordSourcePicker,
    ChatHistory,
    UnsavedChanges,
    TranscriptReview,
    OpenProject,
    NewProject,
    ElevenLabsSetupGuide,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingUnsavedAction {
    Close,
    New,
    Open(Option<PathBuf>),
    Record,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditClipCropField {
    X,
    Y,
    W,
    H,
}

/// Rotate normalized crop rect `[x, y, w, h]` when clip rotation changes (`F6-2`).
pub fn turn_crop_region(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    from_deg: u16,
    to_deg: u16,
) -> [f32; 4] {
    let crop = AxcutClipCropRegion {
        x: x.into(), y: y.into(), width: w.into(), height: h.into(),
    }.rotated(to_deg % 360 + 360 - from_deg % 360);
    [crop.x as f32, crop.y as f32, crop.width as f32, crop.height as f32]
}

pub use openscreen_app::style_types::{
    BgTabKind, CamAnchorKind, CamBackgroundMode, CamCornerKind, CamLayoutPreset, CamMaskShape,
    FrameStyleKind, FrameThemeKind, ShadowLevelKind, StudioPresetSpec, WallpaperMotionKind,
    STUDIO_PRESETS,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineToolKind {
    AutoEnhance,
    AddTrim,
    SplitClip,
    AddAnnotation,
    AddAudio,
    AddSpeed,
    AddZoom,
    AutoFocusAll,
    ChangeLayout,
    ClearTimeline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppMenuAction {
    NewProject,
    OpenProject,
    ManageRecordings,
    SaveProject,
    SaveProjectAs,
    OpenShortcuts,
    OpenSettings,
    ToggleNotes,
    ToggleTheme,
    ToggleLanguageSubmenu,
    SelectLocale(&'static str),
    UpdateAvailable,
    CheckForUpdates,
    ShowAbout,
    SaveDiagnostics,
    StarOnGithub,
    OpenExport,
    Quit,
    CloseMenu,
}

/// Identifies which selector or right-click menu opened the shared native dropdown overlay (`B-1..B-12`, `D-12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropdownKind {
    RecMicDevice,
    RecCamDevice,
    TtsProvider,
    CaptionTargetLang,
    CaptionDisplayLang,
    WhisperModel,
    Locale,
    AcpModel,
    AcpMode,
    MediaTranscriptLang,
    TimelineContext,
    MediaCardContext,
    TranscriptInsertProvider,
    TranscriptInsertVoice,
    InsertedClipProvider,
    InsertedClipVoice,
    SettingsTtsVoice,
    SettingsElevenLabsModel,
    SettingsFalVoiceModel,
    SettingsFalVideoModel,
    SettingsFalAvatarModel,
    ColorLut,
}

/// Action executed when a row inside `OpenDropdownState` is activated via click or `Enter`.
#[derive(Debug, Clone, PartialEq)]
pub enum DropdownOptionAction {
    SelectRecMicDevice(usize),
    SelectRecCamDevice(usize),
    SelectTtsProvider(usize),
    SelectCaptionTargetLang(String),
    SelectCaptionDisplayLang(Option<String>),
    SelectWhisperModel(usize),
    SelectLocale(String),
    AcpSelectModel(String),
    AcpSelectMode(String),
    SelectMediaTranscriptLang(String),
    ContextDeleteItem(String),
    ContextJumpToMarker(String),
    ContextDeleteMarker(String),
    ContextDuplicateItem(String),
    ContextSplitClipAtPlayhead(String),
    ContextEditClip(String),
    /// An entry of the menu of a volume curve. The clip has its own menu.
    /// Names what the menu is about. Not a choice.
    Title,
    ContextLevel(Box<openscreen_core::level_lane::LevelLane>, openscreen_core::level_lane::LevelEdit),
    ContextRevealInExplorer(String),
    ContextRevealWebcamInExplorer(String),
    ContextCopyFilePath(String),
    ContextSaveRawCopy(String),
    ContextAddMediaToTimeline(String),
    SelectTranscriptInsertProvider(String),
    SelectTranscriptInsertVoice(String),
    SelectInsertedClipProvider(String),
    SelectInsertedClipVoice(String),
    SelectSettingsTtsVoice(String),
    SelectElevenLabsModel(String),
    SelectFalVoiceModel(String),
    SelectFalVideoModel(String),
    SelectFalAvatarModel(String),
    SelectColorLutPreset(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct DropdownOption {
    pub id: String,
    pub label: String,
    pub badge: Option<String>,
    pub checked: bool,
    pub danger: bool,
    pub action: DropdownOptionAction,
}

/// Reusable floating native dropdown / context-menu overlay rendered above all panels and dialogs.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenDropdownState {
    pub kind: DropdownKind,
    pub anchor: RectF,
    pub items: Vec<DropdownOption>,
    pub scroll_y: f32,
    pub hovered_idx: Option<usize>,
    pub min_width: f32,
}

impl OpenDropdownState {
    pub const ROW_H: f32 = 30.0;
    pub const PAD_Y: f32 = 6.0;
    pub const MAX_VISIBLE_ROWS: usize = 8;

    pub fn visible_rows(&self) -> usize {
        self.items.len().clamp(1, Self::MAX_VISIBLE_ROWS)
    }

    pub fn max_scroll(&self) -> f32 {
        let content_h = (self.items.len() as f32) * Self::ROW_H;
        let view_h = (self.visible_rows() as f32) * Self::ROW_H;
        (content_h - view_h).max(0.0)
    }

    pub fn panel_rect(&self, win_w: f32, win_h: f32) -> RectF {
        let w = self
            .anchor
            .width
            .max(self.min_width)
            .clamp(160.0, (win_w - 24.0).max(160.0));
        let h = (self.visible_rows() as f32) * Self::ROW_H + Self::PAD_Y * 2.0;
        let x = self.anchor.x.clamp(12.0, (win_w - w - 12.0).max(12.0));
        let below_y = self.anchor.y + self.anchor.height + 4.0;
        let y = if below_y + h <= win_h - 12.0 {
            below_y
        } else {
            (self.anchor.y - h - 4.0).clamp(12.0, (win_h - h - 12.0).max(12.0))
        };
        RectF { x: x.round(), y: y.round(), width: w.round(), height: h.round() }
    }

    pub fn row_rect(&self, panel: RectF, idx: usize) -> RectF {
        RectF {
            x: panel.x + 5.0,
            y: panel.y + Self::PAD_Y + (idx as f32) * Self::ROW_H - self.scroll_y,
            width: (panel.width - 10.0).max(40.0),
            height: Self::ROW_H - 2.0,
        }
    }

    pub fn hit_test(&self, win_w: f32, win_h: f32, px: f32, py: f32) -> Option<usize> {
        let panel = self.panel_rect(win_w, win_h);
        if !panel.contains(px, py) {
            return None;
        }
        let body_top = panel.y + Self::PAD_Y;
        let body_bot = panel.y + panel.height - Self::PAD_Y;
        if py < body_top || py > body_bot {
            return None;
        }
        for i in 0..self.items.len() {
            let r = self.row_rect(panel, i);
            if r.y + r.height < body_top || r.y > body_bot {
                continue;
            }
            if r.contains(px, py) {
                return (self.items[i].action != DropdownOptionAction::Title).then_some(i);
            }
        }
        None
    }

    pub fn scroll_by(&mut self, delta_px: f32) {
        self.scroll_y = (self.scroll_y + delta_px).clamp(0.0, self.max_scroll());
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.items.is_empty() {
            self.hovered_idx = None;
            return;
        }
        let len = self.items.len() as isize;
        let cur = self
            .hovered_idx
            .or_else(|| self.items.iter().position(|it| it.checked))
            .map(|i| i as isize)
            .unwrap_or(if delta >= 0 { -1 } else { 0 });
        let next = (cur + delta).rem_euclid(len) as usize;
        self.hovered_idx = Some(next);
        let row_top = (next as f32) * Self::ROW_H;
        let row_bot = row_top + Self::ROW_H;
        let view_h = (self.visible_rows() as f32) * Self::ROW_H;
        if row_top < self.scroll_y {
            self.scroll_y = row_top;
        } else if row_bot > self.scroll_y + view_h {
            self.scroll_y = (row_bot - view_h).clamp(0.0, self.max_scroll());
        }
    }

    pub fn active_action(&self) -> Option<DropdownOptionAction> {
        let idx = self
            .hovered_idx
            .or_else(|| self.items.iter().position(|it| it.checked))?;
        self.items.get(idx).map(|it| it.action.clone())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelControlKind {
    SegmentedTab,
    PillButton,
    Swatch,
    Slider,
    ToggleRow,
    WordChip,
    ActionButton,
    SectionHeader,
    TextInput,
    LayoutPresetTile,
    CamBgModeTile,
    AnchorCell,
    WebcamFramingBox,
    KeycapRow,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControlVisual {
    Default,
    Narration(crate::narration_view::Decoration),
    UploadPlus,
    WallpaperThumb(u8),
    CursorThemeThumb(&'static str),
    CustomImage(String),
    GradientSwatch(u32, u32),
    SolidSwatch(u32),
    FrameTile(crate::lucide_data::VectorIcon),
    CamPreset(CamLayoutPreset),
    CamPresetDisabled(CamLayoutPreset),
    LayoutTile(openscreen_core::layout_regions::LayoutTile),
    LayoutTileDisabled(openscreen_core::layout_regions::LayoutTile),
    CamShape(CamMaskShape),
    CamBgMode(CamBackgroundMode),
    CamAnchor(CamAnchorKind),
    DangerOutline,
    HelpPopover,
    ProseWord {
        offset: Option<usize>,
        active_playhead: bool,
        trimmed: bool,
        edited: bool,
        editing: bool,
        blanked: bool,
        synth: bool,
        pending_camera: bool,
    },
    InlineInsertDraft {
        is_first: bool,
        is_last: bool,
        is_placeholder: bool,
        busy: bool,
        editing_existing: bool,
        char_start: usize,
        char_end: usize,
    },
    SilencePill {
        trimmed: bool,
    },
    ClipBlockHead(usize),
    DashedNotice,
    GuideImage(usize),
    EmptyTranscriptHero,
    DisclosureRow {
        expanded: bool,
    },
    InlineActionBadge(crate::lucide_data::VectorIcon),
    RecRowToggle {
        icon: crate::lucide_data::VectorIcon,
    },
    RecRowPicker {
        icon: crate::lucide_data::VectorIcon,
    },
    SourceThumbCard {
        is_window: bool,
        resolution: String,
    },
    ExportFormatCard(crate::lucide_data::VectorIcon),
    ExportQualityCard,
    AcpHarnessCard {
        tagline: String,
        badge_kind: crate::acp_ui::AcpBadgeKind,
        badge_label: String,
        selected: bool,
        connected: bool,
    },
    AcpStatusBanner {
        tone: crate::acp_ui::AcpBannerTone,
        subtitle: String,
    },
    AcpPermissionCard {
        scope: openscreen_acp::PermissionScope,
        tool_name: String,
        description: String,
    },
    AcpToolCard {
        status: crate::acp_ui::AcpToolCallStatus,
        scope: openscreen_acp::PermissionScope,
        summary: String,
    },
    AcpThoughtToggle {
        expanded: bool,
    },
    AcpPlanStrip {
        entries: Vec<(String, String)>,
    },
    PrimaryIconButton(crate::lucide_data::VectorIcon),
    SettingsToggleRow {
        side_label: String,
        note: Option<String>,
    },
    Zoom3dCard(&'static str),
    ResetIconButton,
    PresetMenuRow {
        is_builtin: bool,
        is_default: bool,
    },
    PresetDivider,
    DividerLine,
    InlineSectionHeader,
    GhostButton,
    GhostIconButton(crate::lucide_data::VectorIcon),
    ReferenceVideoFrame,
    AvatarGenProgress {
        step_index: u8,
        total_steps: u8,
        from_script: bool,
    },
    BgSegmentedTab,
    InlineLabeledInput,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InspectorControlAction {
    None,
    Narration(crate::narration::Action),
    TranscriptReview(crate::transcript_review::Command),
    SetBgTab(BgTabKind),
    UploadCustomWallpaper,
    SelectWallpaperNum(u8),
    SelectCustomWallpaper(String),
    SelectGradientPreset(usize),
    SelectSolidColor(usize),
    SelectBgPreset(usize),
    SetWallpaperMotion(WallpaperMotionKind),
    SetBgBlur(f32),
    SetAspectRatio(String),
    SetFormatFollowCursor(bool),
    SetFrameStyle(FrameStyleKind),
    SetFrameTheme(FrameThemeKind),
    SetShadowLevel(ShadowLevelKind),
    SetPadding(f32),
    SetRoundness(f32),
    SetMotionBlur(f32),
    SelectColorLutPreset(String),
    ImportCustomLut,
    SetCustomLutPath(String),
    SetLutIntensity(f32),
    ResetColorLut,
    ToggleCamPip,
    SetCamCorner(CamCornerKind),
    SetCamSize(f32),
    ToggleCamMirror,
    SetCamPreset(CamLayoutPreset),
    ToggleCamReactiveZoom,
    SetCamShadow(ShadowLevelKind),
    SetCamShape(CamMaskShape),
    SetCamRoundness(f32),
    SetCamAnchor(CamAnchorKind),
    SetCamBgMode(CamBackgroundMode),
    SetCamKeyingMethod(&'static str),
    SetCamChromaColor(String),
    SetCamChromaSensitivity(f32),
    SetCamBlurIntensity(f32),
    SetCamCustomBg(String),
    SetCamBgTab(BgTabKind),
    SelectCamWallpaperNum(u8),
    SelectCamGradientPreset(usize),
    SelectCamSolidColor(usize),
    OpenColorPicker(ColorPickerTarget),
    ResetCamFraming,
    ToggleMuteRecording,
    SetOutputGain(f32),
    ToggleVoiceEnhance,
    ToggleEchoCancellation,
    ToggleMixToMono,
    SetLoudnessPreset(openscreen_core::document::LoudnessPreset),
    SelectTtsProvider(usize),
    ResetAudio,
    ToggleShowCursor,
    ToggleCursorAutoHide,
    SelectCursorTheme(&'static str),
    SetCursorSize(f32),
    ResetCursorSize,
    ToggleCursorSmooth,
    ToggleClickBounce,
    ToggleClickImpact,
    ToggleCursor3d,
    ToggleCursorTouchTrail,
    SetCursorMotionBlur(f32),
    ResetCursorMotionBlur,
    SetTranscriptSubtab(TranscriptSubtab),
    ToggleCaptions,
    SelectCaptionStyle(usize),
    SetCaptionFont(&'static str),
    ToggleCaptionBold,
    SetCaptionFontSize(f32),
    SetCaptionColor(&'static str),
    SetCaptionPlate(&'static str),
    SetCaptionPlateOpacity(f32),
    SetCaptionAnchor(&'static str, &'static str),
    SetCaptionInsetY(f32),
    SetCaptionInsetX(f32),
    SetCaptionMinWords(usize),
    SetCaptionMaxWords(usize),
    SelectCaptionDisplayLang(Option<String>),
    SelectCaptionTargetLang(String),
    DeleteCaptionTranslation,
    SetCaptionLane(&'static str),
    TranslateCaptions,
    ToggleCaptionsCustomize,
    SeekTranscriptWord(f64),
    SelectTranscriptWord(String, f64),
    ToggleTrimSelectedWord,
    CutSelectedTranscriptWords { backward: bool },
    TrimSelectedProseWords,
    ToggleTrimSilence(f64, f64),
    RevertEditedWord(String),
    RestoreTrimmedWord(String),
    StartEditSelectedWord,
    CommitEditSelectedWord,
    InsertSynthWord,
    OpenTranscriptInsertCard,
    CloseTranscriptInsertCard,
    SetTranscriptInsertSide(bool),
    SetTranscriptInsertSubtitleOnly(bool),
    CycleTranscriptInsertProvider,
    CycleTranscriptInsertVoice,
    SelectTranscriptInsertProvider(String),
    SelectTranscriptInsertVoice(String),
    SelectSettingsTtsVoice(String),
    SelectElevenLabsModel(String),
    SelectFalVoiceModel(String),
    SelectFalVideoModel(String),
    SelectFalVideoResolution(String),
    SelectFalLipsyncMode(String),
    ToggleSettingsSyncHelp,
    SelectAvatarModel(String),
    SelectAvatarResolution(String),
    AvatarStartGuidedCapture,
    AvatarStopGuidedCapture,
    AvatarCancelGuidedCapture,
    AvatarImportPortrait,
    AvatarImportVoice,
    AvatarClearProfile,
    OpenAvatarStudioSettings,
    SelectLayoutAvatarMode(u8),
    GenerateLayoutAvatarFromAudio,
    GenerateLayoutAvatarFromScript,
    CancelLayoutAvatarGen,
    RefreshElevenLabsVoices,
    CloneVoiceFromRecording,
    ResetProjectVoiceClone,
    SubmitTranscriptInsert,
    CancelTranscriptInsert,
    SelectInsertedSpeechClip(String),
    CloseInsertedSpeechInspector,
    CycleInsertedClipProvider,
    CycleInsertedClipVoice,
    SelectInsertedClipProvider(String),
    SelectInsertedClipVoice(String),
    SetInsertedClipSubtitleOnly(bool),
    RegenerateInsertedSpeechClip(String),
    DeleteInsertedSpeechClip(String),
    BeginInlineEditInsertedClip(String),
    DismissTranscriptInsertBanner,
    OpenVoiceSettings,
    OpenElevenLabsSetupGuide,
    OpenExternalUrl(&'static str),
    CutTranscriptSilences,
    CutTranscriptFillers,
    SetZoomDepth(u8),
    SetZoom3dCamera(&'static str),
    SetZoomFocusMode(&'static str),
    SetZoomHideCursor(bool),
    ResetZoomFocus,
    SetSpeedMultiplier(f32),
    SetAnnotationType(AnnotationType),
    SetAnnotationFontSize(f32),
    SetAnnotationTextColor(&'static str),
    SetAnnotationBgPlate(&'static str),
    SetAnnotationTextAnimation(TextAnimationKind),
    SetAnnotationArrowDirection(ArrowDirection),
    SetAnnotationArrowColor(&'static str),
    SetAnnotationArrowStrokeWidth(f32),
    SetAnnotationBlurType(BlurType),
    SetAnnotationBlurShape(BlurShape),
    PickAnnotationImage,
    SetAnnotationImagePath(String),
    SplitSelectedClip,
    DeleteSelectedRegion,
    ClearSelection,
    RecToggleSystemAudio,
    RecToggleMic,
    RecToggleCamera,
    RecToggleEditableCursor,
    RecToggleAutoZoom,
    RecToggleEchoCancellation,
    RecToggleHideIcons,
    ApplyStudioPreset(usize),
    DialogSelectFormat(&'static str),
    DialogSelectFps(u32),
    DialogSelectQuality(&'static str),
    DialogConfirmExport,
    DialogCancel,
    DialogSettingsTab(SettingsTab),
    DialogToggleAgentEdits,
    SelectWhisperModel(usize),
    SelectMediaTranscriptLang(String),
    OpenDropdown(DropdownKind),
    ToggleAutoTranscribe,
    SelectSttLanguage(&'static str),
    TranscribeActiveClip,
    FocusSettingsField(InputFocusTarget),
    AcpSelectHarness(String),
    AcpToggleUseFalWithOpenCode,
    AcpOpenFalVoiceSettings,
    AcpInstallManagedOpenCode,
    AcpRecheckHarnesses,
    AcpBrowseRegistry,
    AcpSelectRegistryAgent(usize),
    AcpSaveCustomHarness,
    AcpToggleAllowEdits,
    AcpConnect,
    AcpDisconnect,
    AcpOpenWizard,
    AcpSwitchToOpenCodeFal,
    AcpCopyInstallCommand,
    AcpCopyLiveMcpSnippet,
    AcpCopyAuthLoginCommand,
    AcpDismissAuthBanner,
    AcpToggleThought(usize),
    AcpRespondPermission {
        request_id: String,
        allow: bool,
    },
    AcpSelectModel(String),
    AcpSelectMode(String),
    SaveTtsApiKey,
    ClearTtsApiKey,
    ToggleMcpServer,
    ToggleMcpAllowEdits,
    ApplyMcpPort,
    ToggleMcpShowToken,
    CopyMcpToken,
    RegenerateMcpToken,
    CopyMcpClaudeCmd,
    CopyMcpCodexCmd,
    RunMigrationDryRun,
    RunMigrationApply,
    VerifyNativeVault,
    ShortcutsResetDefaults,
    OpenSettingsFromChat,
    ChatNewConversation,
    ChatSelectSession(String),
    ChatDeleteSession(String),
    ChatCancelTurn,
    ChatUndoBatch,
    ChatSummarize,
    ApplyStylePresetById(String),
    PresetStartCreate,
    PresetSubmitCreate,
    PresetCancelInline,
    PresetExpandRow(String),
    PresetUpdate(String),
    PresetStartRename(String),
    PresetSubmitRename,
    PresetDelete(String),
    PresetSetDefault(String),
    PresetRevealFolder,
    CancelExport,
    RevealExportFile,
    OpenExportFile,
    SetExportGifSize(openscreen_core::export::GifSizePreset),
    ToggleExportGifLoop,
    ExportStarOnGithub,
    DismissExportStarPrompt,
    CloseExportModal,
    CancelSttTranscription,
    InspectLegacyTake(String),
    SetAudioTrackGainDb(f32),
    SetClipGainDb(openscreen_core::clip_sound::Curve, f32),
    ToggleClipMute(openscreen_core::clip_sound::Curve),
    SetAudioTrackFadeInMs(u32),
    SetAudioTrackFadeOutMs(u32),
    ToggleAudioTrackMute,
    ToggleAudioTrackLoop,
    ResetSelectedAudioTrack,
    OpenEditClip(Option<String>),
    EditClipSelectClip(String),
    EditClipSetStart(f64),
    EditClipSetEnd(f64),
    EditClipSetCropX(f32),
    EditClipSetCropY(f32),
    EditClipSetCropW(f32),
    EditClipSetCropH(f32),
    EditClipSetCropRatio(Option<f32>),
    EditClipSetRotation(u16),
    EditClipSetPlayhead(f64),
    EditClipReset,
    EditClipSplitAtPlayhead,
    EditClipApply,
    UploadCustomCamBg,
    ToggleNotesWindow,
    RecSetSourceFilter(&'static str),
    OpenRecordSourcePicker,
    RefreshRecordSources,
    SetRecordSourceModalTab(&'static str),
    SelectRecordSourceById(String),
    SelectRecMicDevice(usize),
    SelectRecCamDevice(usize),
    RecToggleCountdown,
    RecToggleKeystrokes,
    RecChangeFolder,
    RecResetFolder,
    RecOpenFolder,
    ManageRecRefresh,
    ManageRecOpen(PathBuf),
    ManageRecReveal(PathBuf),
    ManageRecDelete(PathBuf),
    ShortcutBeginCapture(crate::shortcuts_store::ShortcutActionId),
    ToggleAudioTts,
    PresetRequestDelete(String),
    PresetCancelDelete,
    OpenChatHistory,
    // Wave 2 — Unsaved Guard, Open/New Project, EditClip, Shortcuts Draft, ManageRecordings
    UnsavedCancel,
    UnsavedDiscard,
    UnsavedSaveContinue,
    OpenProjectSelect(usize),
    OpenProjectConfirm(PathBuf),
    OpenProjectBrowse,
    OpenProjectRequestDelete(PathBuf),
    OpenProjectToggleDeleteRecs,
    OpenProjectConfirmDelete(PathBuf),
    OpenProjectCancelDelete,
    NewProjectCreateMedia,
    NewProjectCreateRecord,
    EditClipTogglePlay,
    ShortcutsSaveDraft,
    ShortcutsCancelDraft,
    ShortcutsSwapConflict,
    ShortcutsCancelConflict,
    ShortcutsResetSingle(crate::shortcuts_store::ShortcutActionId),
    ShortcutsResetGlobalDefaults,
    ManageRecToggleSelect(PathBuf),
    ManageRecSelectUnused,
    ManageRecSelectAll,
    ManageRecRequestDeleteSelected,
    ManageRecCancelDelete,
    ManageRecConfirmDelete,
    // Wave 3 — Chat, Media Detail, Captions Export, Settings Whisper, About, Cursor SFX, Auto-Enhance
    ChatRevertCheckpoint(usize),
    ChatConfirmRevert,
    ChatCancelRevert,
    ChatCopyMessage(usize),
    MediaAddToTimeline(String),
    MediaRevealAsset(String),
    MediaDeleteAsset(String),
    MediaCloseDetail,
    ExportCaptionsSrt,
    ExportCaptionsVtt,
    DownloadWhisperModel(usize),
    DeleteWhisperModel(usize),
    DownloadSileroVad,
    DeleteSileroVad,
    AboutCopyInfo,
    AboutSaveDiagnostics,
    AboutOpenUrl(&'static str),
    SetSelectedClipRotation(u16),
    ToggleCursorClickSound,
    SetCursorClickVolumeDb(f32),
    ToggleCursorType(String),
    ToggleShowKeystrokes,
    SetKeystrokePosition(openscreen_core::keystrokes::KeystrokePosition),
    SetKeystrokeSize(openscreen_core::keystrokes::KeystrokeSize),
    SetKeystrokeTheme(openscreen_core::keystrokes::KeystrokeTheme),
    JumpToTimelineMarker(String),
    AddTimelineMarkerAtPlayhead,
    RemoveTimelineMarker(String),
    AutoEnhanceZooms,
    AutoEnhanceCutAudioSilences,
    AutoEnhanceSmartCuts,
    RemoveAllTranscriptSilences,
    ToggleExportCredit,
    DialogSelectExportDestination(openscreen_app::sharing::ExportDestination),
    DialogExportToDestination(openscreen_app::sharing::ExportDestination),
    DialogEditExportSettings,
    CopyExportFilePath,
    CopyExportFile,
    ShareExportToProvider(openscreen_app::sharing::ShareProvider),
    CancelShareUpload,
    CopySharedUrl,
    OpenSharedUrl,
    DisconnectGoogleShare,
    ImportGoogleOAuthJson,
    TimelineImportAudioFile,
    AddLayoutChange(CamLayoutPreset),
    AddLayoutChangeTile(openscreen_core::layout_regions::LayoutTile),
    SetCamLayoutTile(openscreen_core::layout_regions::LayoutTile),
    SetLayoutSegmentPreset {
        segment_id: String,
        preset: CamLayoutPreset,
    },
    SetLayoutSegmentTile {
        segment_id: String,
        tile: openscreen_core::layout_regions::LayoutTile,
    },
    RemoveLayoutChange(String),
    SetShaderEffectParamNumber {
        range_id: String,
        name: String,
        value: f64,
    },
    ToggleShaderEffectParamBool {
        range_id: String,
        name: String,
    },
    SetShaderEffectParamColor {
        range_id: String,
        name: String,
        hex: String,
    },
    SetShaderEffectTarget {
        range_id: String,
        target: openscreen_core::document::ShaderEffectTarget,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct PanelControl {
    pub id: String,
    pub rect: RectF,
    pub kind: PanelControlKind,
    pub label: String,
    pub value_label: String,
    pub active: bool,
    pub slider_frac: f32,
    pub swatch_colors: Option<[u32; 2]>,
    pub visual: ControlVisual,
    pub action: InspectorControlAction,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutSegmentRect {
    pub id: String,
    pub ids: Vec<String>,
    pub index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub preset: CamLayoutPreset,
    pub pip_anchor: Option<openscreen_core::document::CameraAnchor>,
    pub selected: bool,
    pub rect: RectF,
    pub boundary_handle: Option<RectF>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TooltipSide {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EditorTooltipSpec {
    pub id: String,
    pub text: String,
    pub shortcut: Option<String>,
    pub anchor: RectF,
    pub preferred_side: TooltipSide,
}

pub fn cam_preset_to_core(p: CamLayoutPreset) -> openscreen_core::document::LayoutPreset {
    match p {
        CamLayoutPreset::PictureInPicture => openscreen_core::document::LayoutPreset::PictureInPicture,
        CamLayoutPreset::DualFrame => openscreen_core::document::LayoutPreset::DualFrame,
        CamLayoutPreset::VerticalStack => openscreen_core::document::LayoutPreset::VerticalStack,
        CamLayoutPreset::CameraOnly => openscreen_core::document::LayoutPreset::CameraOnly,
        CamLayoutPreset::NoWebcam => openscreen_core::document::LayoutPreset::NoWebcam,
    }
}

pub fn core_to_cam_preset(p: openscreen_core::document::LayoutPreset) -> CamLayoutPreset {
    match p {
        openscreen_core::document::LayoutPreset::PictureInPicture => CamLayoutPreset::PictureInPicture,
        openscreen_core::document::LayoutPreset::DualFrame => CamLayoutPreset::DualFrame,
        openscreen_core::document::LayoutPreset::VerticalStack => CamLayoutPreset::VerticalStack,
        openscreen_core::document::LayoutPreset::CameraOnly => CamLayoutPreset::CameraOnly,
        openscreen_core::document::LayoutPreset::NoWebcam => CamLayoutPreset::NoWebcam,
    }
}

pub fn cam_anchor_to_core(a: CamAnchorKind) -> openscreen_core::document::CameraAnchor {
    use openscreen_core::document::CameraAnchor;
    match a {
        CamAnchorKind::TopLeft => CameraAnchor::TopLeft,
        CamAnchorKind::Top => CameraAnchor::Top,
        CamAnchorKind::TopRight => CameraAnchor::TopRight,
        CamAnchorKind::Left => CameraAnchor::Left,
        CamAnchorKind::Right => CameraAnchor::Right,
        CamAnchorKind::BottomLeft => CameraAnchor::BottomLeft,
        CamAnchorKind::Bottom => CameraAnchor::Bottom,
        CamAnchorKind::BottomRight => CameraAnchor::BottomRight,
    }
}

pub fn core_to_cam_anchor(a: openscreen_core::document::CameraAnchor) -> CamAnchorKind {
    use openscreen_core::document::CameraAnchor;
    match a {
        CameraAnchor::TopLeft => CamAnchorKind::TopLeft,
        CameraAnchor::Top => CamAnchorKind::Top,
        CameraAnchor::TopRight => CamAnchorKind::TopRight,
        CameraAnchor::Left => CamAnchorKind::Left,
        CameraAnchor::Right => CamAnchorKind::Right,
        CameraAnchor::BottomLeft => CamAnchorKind::BottomLeft,
        CameraAnchor::Bottom => CamAnchorKind::Bottom,
        CameraAnchor::BottomRight => CamAnchorKind::BottomRight,
    }
}

pub fn layout_tile_display_name(
    state: &EditorPilotState,
    tile: openscreen_core::layout_regions::LayoutTile,
) -> String {
    use openscreen_core::layout_regions::LayoutTile;
    match tile {
        LayoutTile::PipBottomRight => state
            .tr_bi(
                "timeline.layouts.pip-bottom-right",
                "PiP · Bottom right",
                "Incrustation · Bas droite",
            )
            .to_string(),
        LayoutTile::PipBottomLeft => state
            .tr_bi(
                "timeline.layouts.pip-bottom-left",
                "PiP · Bottom left",
                "Incrustation · Bas gauche",
            )
            .to_string(),
        LayoutTile::PipTopLeft => state
            .tr_bi(
                "timeline.layouts.pip-top-left",
                "PiP · Top left",
                "Incrustation · Haut gauche",
            )
            .to_string(),
        LayoutTile::PipTopRight => state
            .tr_bi(
                "timeline.layouts.pip-top-right",
                "PiP · Top right",
                "Incrustation · Haut droite",
            )
            .to_string(),
        LayoutTile::DualFrame => layout_preset_display_name(state, CamLayoutPreset::DualFrame),
        LayoutTile::VerticalStack => {
            layout_preset_display_name(state, CamLayoutPreset::VerticalStack)
        }
        LayoutTile::CameraOnly => layout_preset_display_name(state, CamLayoutPreset::CameraOnly),
        LayoutTile::NoWebcam => layout_preset_display_name(state, CamLayoutPreset::NoWebcam),
    }
}

pub fn layout_tile_short_label(
    state: &EditorPilotState,
    tile: openscreen_core::layout_regions::LayoutTile,
) -> String {
    use openscreen_core::layout_regions::LayoutTile;
    match tile {
        LayoutTile::PipBottomRight => state
            .tr_bi("settings.layout.anchors.bottomRight", "Bottom right", "Bas droite")
            .to_string(),
        LayoutTile::PipBottomLeft => state
            .tr_bi("settings.layout.anchors.bottomLeft", "Bottom left", "Bas gauche")
            .to_string(),
        LayoutTile::PipTopLeft => state
            .tr_bi("settings.layout.anchors.topLeft", "Top left", "Haut gauche")
            .to_string(),
        LayoutTile::PipTopRight => state
            .tr_bi("settings.layout.anchors.topRight", "Top right", "Haut droite")
            .to_string(),
        LayoutTile::DualFrame => layout_preset_display_name(state, CamLayoutPreset::DualFrame),
        LayoutTile::VerticalStack => {
            layout_preset_display_name(state, CamLayoutPreset::VerticalStack)
        }
        LayoutTile::CameraOnly => layout_preset_display_name(state, CamLayoutPreset::CameraOnly),
        LayoutTile::NoWebcam => layout_preset_display_name(state, CamLayoutPreset::NoWebcam),
    }
}

pub fn layout_choice_display_name(
    state: &EditorPilotState,
    preset: CamLayoutPreset,
    pip_anchor: Option<openscreen_core::document::CameraAnchor>,
) -> String {
    if let Some(tile) = openscreen_core::layout_regions::LayoutTile::from_preset_and_anchor(
        cam_preset_to_core(preset),
        pip_anchor,
    ) {
        return layout_tile_display_name(state, tile);
    }
    if preset == CamLayoutPreset::PictureInPicture {
        if let Some(anc) = pip_anchor {
            let pip = layout_preset_display_name(state, CamLayoutPreset::PictureInPicture);
            let a_lbl = match anc {
                openscreen_core::document::CameraAnchor::Top => {
                    state.tr_bi("settings.layout.anchors.top", "Top", "Haut")
                }
                openscreen_core::document::CameraAnchor::Left => {
                    state.tr_bi("settings.layout.anchors.left", "Left", "Gauche")
                }
                openscreen_core::document::CameraAnchor::Right => {
                    state.tr_bi("settings.layout.anchors.right", "Right", "Droite")
                }
                openscreen_core::document::CameraAnchor::Bottom => {
                    state.tr_bi("settings.layout.anchors.bottom", "Bottom", "Bas")
                }
                _ => "",
            };
            if !a_lbl.is_empty() {
                return format!("{pip} · {a_lbl}");
            }
        }
    }
    layout_preset_display_name(state, preset)
}

pub fn layout_preset_display_name(state: &EditorPilotState, p: CamLayoutPreset) -> String {
    match p {
        CamLayoutPreset::PictureInPicture => state
            .tr_bi("timeline.layouts.picture-in-picture", "Picture in picture", "Incrustation")
            .to_string(),
        CamLayoutPreset::DualFrame => state
            .tr_bi("timeline.layouts.dual-frame", "Side by side", "Côte à côte")
            .to_string(),
        CamLayoutPreset::VerticalStack => state
            .tr_bi("timeline.layouts.vertical-stack", "Top / bottom", "Haut / bas")
            .to_string(),
        CamLayoutPreset::CameraOnly => state
            .tr_bi("timeline.layouts.camera-only", "Camera only", "Caméra seule")
            .to_string(),
        CamLayoutPreset::NoWebcam => state
            .tr_bi("timeline.layouts.no-webcam", "Screen only", "Écran seul")
            .to_string(),
    }
}

pub fn format_layout_from_until(state: &EditorPilotState, start_sec: f64, end_sec: f64) -> String {
    let raw = state.tr_bi(
        "timeline.layouts.fromUntil",
        "From {{start}} to {{end}}",
        "De {{start}} à {{end}}",
    );
    raw.replace("{{start}}", &format_timecode(start_sec))
        .replace("{{end}}", &format_timecode(end_sec))
}

#[derive(Debug, Clone, PartialEq)]
pub struct EditorLayout {
    pub width: f32,
    pub height: f32,
    pub rtl: bool,
    pub topbar: RectF,
    pub chat_toggle_btn: RectF,
    pub brand_menu_btn: RectF,
    pub project_badge_rect: RectF,
    pub mode_switch_bg: RectF,
    pub mode_media_btn: RectF,
    pub mode_edit_btn: RectF,
    pub mode_rec_btn: RectF,
    pub undo_btn: RectF,
    pub redo_btn: RectF,
    pub presets_btn: RectF,
    pub theme_btn: RectF,
    pub locale_btn: RectF,
    pub settings_btn: RectF,
    pub export_btn: RectF,
    pub win_min_btn: RectF,
    pub win_max_btn: RectF,
    pub win_close_btn: RectF,
    pub chat_panel: Option<RectF>,
    pub chat_close_btn: RectF,
    pub chat_messages_rect: RectF,
    pub chat_input_rect: RectF,
    pub chat_send_btn: RectF,
    pub rail: RectF,
    pub rail_edit_clip_btn: RectF,
    pub stage: RectF,
    pub viewport: ViewportRect,
    pub inspector: RectF,
    pub inspector_body_rect: RectF,
    pub inspector_content_height: f32,
    pub inspector_help_btn: RectF,
    pub inspector_settings_btn: Option<RectF>,
    pub inspector_collapse_btn: RectF,
    pub inspector_header_action_btn: Option<RectF>,
    pub inspector_facet_btns: Vec<(InspectorFacet, RectF)>,
    pub inspector_controls: Vec<PanelControl>,
    pub media_search_rect: RectF,
    pub media_stt_lang_btn: RectF,
    pub media_regen_btn: RectF,
    pub media_vocab_rect: RectF,
    pub media_import_btn: RectF,
    pub media_grid: crate::media_grid::MediaGrid,
    pub media_cards: Vec<(String, String, RectF)>,
    pub rec_preview_rect: RectF,
    pub rec_source_pill: RectF,
    pub rec_settings_card: RectF,
    pub rec_add_to_project_btn: RectF,
    pub rec_new_recording_btn: RectF,
    pub rec_cancel_btn: RectF,
    pub timeline_dock: RectF,
    pub timeline_toolbar_rect: RectF,
    pub timeline_tools: Vec<(TimelineToolKind, RectF)>,
    pub timeline_zoom_out_btn: RectF,
    pub timeline_zoom_fit_btn: RectF,
    pub timeline_zoom_in_btn: RectF,
    pub transport_play_btn: RectF,
    pub transport_timecode_rect: RectF,
    pub scrub_track: RectF,
    pub track_viewport: RectF,
    pub max_track_scroll: f32,
    pub lane_clip_rect: RectF,
    pub lane_zoom_rect: RectF,
    pub lane_layout_rect: Option<RectF>,
    pub lane_ann_rect: RectF,
    pub lane_speed_rect: RectF,
    pub lane_trim_rect: RectF,
    pub lane_audio_rect: RectF,
    pub playhead_x: f32,
    pub pills: Vec<TimelinePillRect>,
    pub layout_segments: Vec<LayoutSegmentRect>,
    pub zoom_trails: Vec<ZoomTrailRect>,
    /// Projected mid-recording & user timeline markers positioned on the ruler (PR #1575).
    pub timeline_markers: Vec<TimelineMarkerRect>,
    /// The level lines, in volume mode only.
    pub levels: Vec<openscreen_core::level_lane::LevelLane>,
    /// Whether the pointer works on `levels`, in the Edit mode.
    pub levels_live: bool,
    pub overlays: Vec<OverlayHitBox>,
    pub app_menu_panel: Option<RectF>,
    /// Action, label, hit rectangle, and whether to draw a separator after this row.
    pub app_menu_items: Vec<(AppMenuAction, String, RectF, bool)>,
    pub presets_menu_panel: Option<RectF>,
    pub presets_menu_items: Vec<(usize, String, RectF)>,
    pub presets_controls: Vec<PanelControl>,
    pub chat_controls: Vec<PanelControl>,
    pub dialog_panel: Option<RectF>,
    pub dialog_body_rect: Option<RectF>,
    pub dialog_content_height: f32,
    pub dialog_controls: Vec<PanelControl>,
    pub clip_picker_panel: Option<RectF>,
    pub clip_picker_controls: Vec<PanelControl>,
    pub chat_resize_handle_rect: RectF,
    pub edit_clip_preview_rect: Option<RectF>,
    pub edit_clip_crop_rect: Option<RectF>,
    pub edit_clip_trim_track_rect: Option<RectF>,
    pub webcam_framing_box_rect: Option<RectF>,
    pub webcam_framing_crop_rect: Option<RectF>,
    pub webcam_pip_preview_rect: Option<RectF>,
    pub zoom_focus_box_rect: Option<RectF>,
    pub chat_summarize_btn: RectF,
    pub chat_settings_btn: RectF,
    pub chat_history_btn: RectF,
    pub chat_new_btn: RectF,
    pub chat_harness_pill_rect: RectF,
    pub topbar_update_btn: RectF,
    pub chat_model_pill_rect: RectF,
    pub chat_mode_pill_rect: RectF,
    pub chat_content_height: f32,
    pub auto_enhance_popover_panel: Option<RectF>,
    pub auto_enhance_popover_controls: Vec<PanelControl>,
    pub add_audio_popover_panel: Option<RectF>,
    pub add_audio_popover_controls: Vec<PanelControl>,
    pub layout_popover_panel: Option<RectF>,
    pub layout_popover_header: String,
    pub layout_popover_no_camera: bool,
    pub layout_popover_controls: Vec<PanelControl>,
    pub nav_thumb_rect: Option<RectF>,
    pub nav_left_grip: Option<RectF>,
    pub nav_right_grip: Option<RectF>,
    pub media_detail_panel: Option<RectF>,
    pub media_detail_controls: Vec<PanelControl>,
    pub media_detail_transcript_rect: Option<RectF>,
    pub media_detail_transcript_content_h: f32,
    pub media_detail_transcript_scroll_y: f32,
    pub transcript_prose_rects: Vec<RectF>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudSourceTab {
    Screens,
    Windows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudPopoverKind {
    None,
    SourcePicker {
        tab: HudSourceTab,
        record_after_select: bool,
    },
    DeviceSettings,
    LanguageMenu,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HudPopoverAction {
    Close,
    SwitchSourceTab(HudSourceTab),
    RefreshSources,
    SelectSource(usize),
    SelectMic(usize),
    SelectCamera(usize),
    SelectCameraQuality(String),
    ToggleCountdown,
    ToggleAutoZoom,
    ToggleKeystrokes,
    ToggleEchoCancellation,
    CheckForUpdates,
    SelectLocale(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudPopoverItemKind {
    CloseButton,
    Tab,
    RefreshButton,
    SourceCard { is_window: bool },
    RadioRow,
    ToggleRow,
    QualityChip,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HudPopoverItem {
    pub id: String,
    pub label: String,
    pub sublabel: String,
    pub rect: RectF,
    pub active: bool,
    pub kind: HudPopoverItemKind,
    pub action: HudPopoverAction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HudHitAction {
    DragBar,
    ToggleLayout,
    ToggleSourcePicker,
    ToggleSysAudio,
    ToggleMic,
    ToggleCamera,
    ToggleCameraPreview,
    OpenDeviceSettings,
    ToggleCursor,
    ToggleRecord,
    PauseResume,
    RestartRecord,
    CancelRecord,
    AddMarker,
    OpenStudio,
    ToggleNotes,
    ToggleLanguageMenu,
    HideHud,
    CloseHud,
    UpdateAvailable,
    PopoverItem(HudPopoverAction),
}

pub const HUD_CANVAS_W: f32 = 906.0;
pub const HUD_CANVAS_H: f32 = 694.0;

/// Process-wide cached `LocaleBundle` lookup for HUD / helper strings so changing
/// `active_locale` immediately resolves localized JSON strings without repeated disk I/O.
pub(crate) fn cached_locale_bundle(locale: &str) -> std::sync::Arc<LocaleBundle> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<LocaleBundle>>>> = OnceLock::new();
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = locale.trim();
    let norm = if key.is_empty() { "en" } else { key };
    if let Ok(guard) = map.lock() {
        if let Some(hit) = guard.get(norm) {
            return Arc::clone(hit);
        }
    }
    let loaded = Arc::new(resolve_locale_bundle(None, norm));
    if let Ok(mut guard) = map.lock() {
        guard.insert(norm.to_string(), Arc::clone(&loaded));
    }
    loaded
}

#[derive(Debug, Clone, PartialEq)]
pub struct HudPilotState {
    pub visible: bool,
    pub recording: bool,
    pub saving: bool,
    pub paused: bool,
    pub elapsed_sec: f64,
    pub content_protection_enabled: bool,
    pub vertical_layout: bool,
    pub mic_enabled: bool,
    pub system_audio_enabled: bool,
    pub camera_enabled: bool,
    pub camera_preview_visible: bool,
    pub editable_cursor: bool,
    pub auto_zoom_enabled: bool,
    pub keystrokes_enabled: bool,
    pub echo_cancellation_enabled: bool,
    pub managed_install_channel: bool,
    pub marker_count: usize,
    pub source_chosen: bool,
    pub notes_open: bool,
    pub source_label: String,
    pub locale_label: String,
    pub active_locale: String,
    pub mic_level: f32,
    pub camera_quality: String,
    pub countdown_sec: u8,
    pub status_notice: Option<String>,
    pub checking_for_updates: bool,
    pub open_popover: HudPopoverKind,
    pub popover_rect: Option<RectF>,
    pub popover_scroll_y: f32,
    pub popover_content_h: f32,
    pub popover_items: Vec<HudPopoverItem>,
    pub popover_source_ids: Vec<String>,
    pub popover_mic_meter_rect: Option<RectF>,
    pub popover_cam_preview_rect: Option<RectF>,
    pub popover_has_camera: bool,
    pub popover_mic_empty: bool,
    pub popover_cam_empty: bool,
    pub hover_action: Option<HudHitAction>,
    pub hover_rect: Option<RectF>,
    pub pressed_action: Option<HudHitAction>,
    /// Full transparent DirectComposition overlay window rect in virtual screen coordinates (`906×694`).
    pub bounds: RectF,
    /// Painted HUD pill bar rect in screen coordinates (`666×54` horizontal idle at local `(120, 620)`).
    pub bar_rect: RectF,
    pub dividers: Vec<RectF>,
    pub drag_btn: RectF,
    pub layout_toggle_btn: RectF,
    pub source_btn: RectF,
    pub sys_audio_btn: RectF,
    pub device_group_rect: RectF,
    pub mic_btn: RectF,
    pub camera_btn: RectF,
    pub camera_preview_btn: RectF,
    pub device_settings_btn: RectF,
    pub cursor_btn: RectF,
    pub record_btn: RectF,
    pub studio_btn: RectF,
    pub pause_btn: RectF,
    pub restart_btn: RectF,
    pub cancel_btn: RectF,
    pub marker_btn: RectF,
    pub notes_btn: RectF,
    pub locale_btn: RectF,
    pub hide_btn: RectF,
    pub close_btn: RectF,
    pub available_update_version: Option<String>,
    pub update_btn: RectF,
    /// When `true`, `recompute_layout` anchors the pill to its user-dragged / pivoted screen
    /// position rather than re-centering at the bottom of `bounds`.
    pub bar_pinned: bool,
    /// Saved horizontal bar screen position before toggling H → V so V → H restores the exact
    /// anchor even if the tall vertical bar had to be clamped upward inside the work area (`hud_05`).
    pub pre_vertical_bar_pos: Option<(f32, f32)>,
    /// Live Windows OS accessibility preferences (`EnableTransparency` / `SPI_GETHIGHCONTRAST`).
    pub accessibility: AccessibilityPrefs,
}

impl HudPilotState {
    /// Returns `true` when `act` is actively pressed (pointer went down on `act` and is still
    /// hovering over `act`).
    pub fn is_action_pressed(&self, act: &HudHitAction) -> bool {
        self.pressed_action.as_ref() == Some(act) && self.hover_action.as_ref() == Some(act)
    }

    /// Bottom-centered transparent `906×694` HUD overlay anchored to the primary monitor work area,
    /// placing the `666×54` idle bar at local `(120, 620)` matching Legacy `01_hud.png` to the pixel.
    pub fn bottom_centered(screen_w: f32, screen_h: f32, content_protection_enabled: bool) -> Self {
        Self::bottom_centered_in_work_area(0.0, 0.0, screen_w, screen_h, content_protection_enabled)
    }

    pub fn bottom_centered_in_work_area(
        work_x: f32,
        work_y: f32,
        work_w: f32,
        work_h: f32,
        content_protection_enabled: bool,
    ) -> Self {
        let placed = openscreen_app::hud_bounds::hud_default_bounds_for_work_area(
            HUD_CANVAS_W,
            HUD_CANVAS_H,
            openscreen_app::hud_bounds::DisplayWorkArea {
                x: work_x,
                y: work_y,
                width: work_w.max(320.0),
                height: work_h.max(240.0),
            },
            Some(0.0),
        );
        let cw = placed.width;
        let ch = placed.height;
        let x = placed.x;
        let y = placed.y;
        let zero = RectF { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
        let mut hud = Self {
            visible: true,
            recording: false,
            saving: false,
            paused: false,
            elapsed_sec: 0.0,
            content_protection_enabled,
            vertical_layout: false,
            mic_enabled: false,
            system_audio_enabled: false,
            camera_enabled: false,
            camera_preview_visible: true,
            editable_cursor: true,
            auto_zoom_enabled: true,
            keystrokes_enabled: false,
            echo_cancellation_enabled: false,
            managed_install_channel: false,
            marker_count: 0,
            source_chosen: false,
            notes_open: false,
            source_label: "Screen".into(),
            locale_label: "EN".into(),
            active_locale: "en".into(),
            mic_level: 0.0,
            camera_quality: "2160p".into(),
            countdown_sec: 0,
            status_notice: None,
            checking_for_updates: false,
            open_popover: HudPopoverKind::None,
            popover_rect: None,
            popover_scroll_y: 0.0,
            popover_content_h: 0.0,
            popover_items: Vec::new(),
            popover_source_ids: Vec::new(),
            popover_mic_meter_rect: None,
            popover_cam_preview_rect: None,
            popover_has_camera: false,
            popover_mic_empty: false,
            popover_cam_empty: false,
            hover_action: None,
            hover_rect: None,
            pressed_action: None,
            bounds: RectF { x, y, width: cw, height: ch },
            bar_rect: zero,
            dividers: Vec::new(),
            drag_btn: zero,
            layout_toggle_btn: zero,
            source_btn: zero,
            sys_audio_btn: zero,
            device_group_rect: zero,
            mic_btn: zero,
            camera_btn: zero,
            camera_preview_btn: zero,
            device_settings_btn: zero,
            cursor_btn: zero,
            record_btn: zero,
            studio_btn: zero,
            pause_btn: zero,
            restart_btn: zero,
            cancel_btn: zero,
            marker_btn: zero,
            notes_btn: zero,
            locale_btn: zero,
            hide_btn: zero,
            close_btn: zero,
            available_update_version: None,
            update_btn: zero,
            bar_pinned: false,
            pre_vertical_bar_pos: None,
            accessibility: AccessibilityPrefs::default(),
        };
        hud.recompute_layout();
        hud
    }

    /// Re-anchor the HUD bottom-centered inside a new cursor monitor's work area (PR #1820).
    pub fn move_to_work_area(&mut self, work_x: f32, work_y: f32, work_w: f32, work_h: f32) {
        let placed = openscreen_app::hud_bounds::hud_default_bounds_for_work_area(
            HUD_CANVAS_W,
            HUD_CANVAS_H,
            openscreen_app::hud_bounds::DisplayWorkArea {
                x: work_x,
                y: work_y,
                width: work_w.max(320.0),
                height: work_h.max(240.0),
            },
            Some(0.0),
        );
        self.bounds = RectF {
            x: placed.x,
            y: placed.y,
            width: placed.width,
            height: placed.height,
        };
        self.bar_pinned = false;
        self.pre_vertical_bar_pos = None;
        self.recompute_layout();
    }

    /// Resolve the canonical Windows [`DesignProfile`] for the floating HUD overlay.
    pub fn design_profile(&self) -> DesignProfile {
        design_profile_for(DesignPlatform::Windows, true, self.accessibility)
    }

    pub fn is_rtl(&self) -> bool {
        is_rtl_locale(&self.active_locale)
    }

    pub fn tr(&self, key: &str, fallback: &str) -> String {
        cached_locale_bundle(&self.active_locale)
            .get(key, fallback)
            .to_string()
    }

    pub fn tr_bi(&self, key: &str, en: &str, fr: &str) -> String {
        let fallback = if self.active_locale.starts_with("fr") { fr } else { en };
        cached_locale_bundle(&self.active_locale)
            .get(key, fallback)
            .to_string()
    }

    /// Update the HUD's active locale, short badge label, default `"Screen"` label (when no source
    /// has been explicitly chosen yet), and re-layout horizontal controls for LTR/RTL direction.
    pub fn set_locale(&mut self, locale: &str) {
        self.active_locale = locale.to_string();
        self.locale_label = locale
            .split('-')
            .next()
            .unwrap_or("en")
            .to_ascii_uppercase();
        if !self.source_chosen {
            self.source_label = self.tr("launch.sourceSelector.defaultSourceName", "Screen");
        }
        self.recompute_layout();
    }

    /// Sticky footer reserve height inside the HUD Device Settings popover.
    pub(crate) fn device_settings_footer_reserve(&self) -> f32 {
        let show_check_updates = !self.recording && !self.saving && !self.managed_install_channel;
        if show_check_updates { 60.0 } else { 34.0 }
    }

    /// Scrollable body viewport rect (screen coordinates) inside the HUD Device Settings popover.
    pub(crate) fn device_settings_body_rect(&self) -> Option<RectF> {
        if !matches!(self.open_popover, HudPopoverKind::DeviceSettings) {
            return None;
        }
        let pr = self.popover_rect?;
        let header_h = 38.0_f32;
        let footer_h = self.device_settings_footer_reserve();
        Some(RectF {
            x: pr.x + 2.0,
            y: pr.y + header_h,
            width: (pr.width - 4.0).max(2.0),
            height: (pr.height - header_h - footer_h).max(2.0),
        })
    }

    /// Subtle scrollbar thumb rect (screen coordinates) when the active HUD popover's content
    /// exceeds its scroll viewport (`DeviceSettings`, `SourcePicker`, `LanguageMenu`).
    pub fn popover_scrollbar_rects(&self) -> Option<(RectF, RectF)> {
        let pr = self.popover_rect?;
        let viewport = match self.open_popover {
            HudPopoverKind::DeviceSettings => self.device_settings_body_rect()?,
            HudPopoverKind::SourcePicker { .. } => RectF {
                x: pr.x + 2.0,
                y: pr.y + 82.0,
                width: (pr.width - 4.0).max(2.0),
                height: (pr.height - 90.0).max(2.0),
            },
            HudPopoverKind::LanguageMenu => RectF {
                x: pr.x + 2.0,
                y: pr.y + 6.0,
                width: (pr.width - 4.0).max(2.0),
                height: (pr.height - 12.0).max(2.0),
            },
            HudPopoverKind::None => return None,
        };
        if self.popover_content_h <= viewport.height + 1.0 {
            return None;
        }
        let track_w = 4.0_f32;
        let track_x = if self.is_rtl() {
            viewport.x + 2.0
        } else {
            viewport.x + viewport.width - track_w - 2.0
        };
        let track_r = RectF {
            x: track_x,
            y: viewport.y + 2.0,
            width: track_w,
            height: (viewport.height - 4.0).max(16.0),
        };
        let max_scroll = (self.popover_content_h - viewport.height).max(1.0);
        let frac = (self.popover_scroll_y / max_scroll).clamp(0.0, 1.0);
        let thumb_h = (track_r.height * (viewport.height / self.popover_content_h))
            .clamp(24.0, track_r.height);
        let thumb_y = track_r.y + frac * (track_r.height - thumb_h);
        let thumb_r = RectF {
            x: track_r.x,
            y: thumb_y,
            width: track_r.width,
            height: thumb_h,
        };
        Some((track_r, thumb_r))
    }

    pub fn translate_by(&mut self, dx: f32, dy: f32) {
        if dx.abs() <= 0.01 && dy.abs() <= 0.01 {
            return;
        }
        self.bounds.x += dx;
        self.bounds.y += dy;
        self.translate_contents_by(dx, dy);
    }

    fn translate_contents_by(&mut self, dx: f32, dy: f32) {
        if dx.abs() <= 0.01 && dy.abs() <= 0.01 {
            return;
        }
        self.bar_rect.x += dx;
        self.bar_rect.y += dy;
        for d in &mut self.dividers {
            d.x += dx;
            d.y += dy;
        }
        if let Some(pr) = &mut self.popover_rect {
            pr.x += dx;
            pr.y += dy;
        }
        if let Some(mr) = &mut self.popover_mic_meter_rect {
            mr.x += dx;
            mr.y += dy;
        }
        if let Some(cr) = &mut self.popover_cam_preview_rect {
            cr.x += dx;
            cr.y += dy;
        }
        for it in &mut self.popover_items {
            it.rect.x += dx;
            it.rect.y += dy;
        }
        for r in [
            &mut self.drag_btn,
            &mut self.layout_toggle_btn,
            &mut self.source_btn,
            &mut self.sys_audio_btn,
            &mut self.device_group_rect,
            &mut self.mic_btn,
            &mut self.camera_btn,
            &mut self.camera_preview_btn,
            &mut self.device_settings_btn,
            &mut self.cursor_btn,
            &mut self.record_btn,
            &mut self.studio_btn,
            &mut self.pause_btn,
            &mut self.restart_btn,
            &mut self.cancel_btn,
            &mut self.notes_btn,
            &mut self.locale_btn,
            &mut self.hide_btn,
            &mut self.close_btn,
            &mut self.update_btn,
        ] {
            r.x += dx;
            r.y += dy;
        }
    }

    /// Keep the transparent reserve canvas (`bounds`) strictly inside `work` while keeping
    /// `bar_rect` (and all buttons) at their exact screen coordinates so dragging to the top
    /// or side edges leaves full on-screen reserve for auto-flipped popovers and tooltips.
    pub fn reanchor_canvas_in_work_area(&mut self, work: RectF) {
        let cw = HUD_CANVAS_W.min(work.width.max(320.0));
        let ch = HUD_CANVAS_H.min(work.height.max(240.0));
        self.bounds.width = cw;
        self.bounds.height = ch;

        let min_bx = work.x;
        let max_bx = (work.x + work.width - cw).max(min_bx);
        let ideal_bx = (self.bar_rect.x + self.bar_rect.width * 0.5 - cw * 0.5).clamp(min_bx, max_bx);
        let contain_min_bx = (self.bar_rect.x + self.bar_rect.width + 4.0 - cw).max(min_bx);
        let contain_max_bx = (self.bar_rect.x - 4.0).min(max_bx).max(contain_min_bx);
        self.bounds.x = ideal_bx.clamp(contain_min_bx, contain_max_bx).round();

        let min_by = work.y;
        let max_by = (work.y + work.height - ch).max(min_by);
        // Prefer placing canvas above bar when bar sits in lower half, below bar when in upper half.
        let bar_mid_y = self.bar_rect.y + self.bar_rect.height * 0.5;
        let work_mid_y = work.y + work.height * 0.5;
        let ideal_by = if bar_mid_y <= work_mid_y {
            (self.bar_rect.y - 8.0).clamp(min_by, max_by)
        } else {
            (self.bar_rect.y + self.bar_rect.height + 20.0 - ch).clamp(min_by, max_by)
        };
        let contain_min_by = (self.bar_rect.y + self.bar_rect.height + 4.0 - ch).max(min_by);
        let contain_max_by = (self.bar_rect.y - 4.0).min(max_by).max(contain_min_by);
        self.bounds.y = ideal_by.clamp(contain_min_by, contain_max_by).round();
    }

    /// Move the HUD pill bar directly to `(target_bar_x, target_bar_y)` in screen DIPs,
    /// clamping strictly inside `work` (all the way to the top edge with `margin`) and
    /// keeping the transparent reserve window inside `work`.
    pub fn move_bar_to_screen(
        &mut self,
        target_bar_x: f32,
        target_bar_y: f32,
        work: RectF,
        margin: f32,
    ) {
        let min_x = work.x + margin;
        let max_x = (work.x + work.width - margin - self.bar_rect.width).max(min_x);
        let clamped_x = target_bar_x.clamp(min_x, max_x).round();

        let min_y = work.y + margin;
        let max_y = (work.y + work.height - margin - self.bar_rect.height).max(min_y);
        let clamped_y = target_bar_y.clamp(min_y, max_y).round();

        let dx = clamped_x - self.bar_rect.x;
        let dy = clamped_y - self.bar_rect.y;
        self.bar_pinned = true;
        self.pre_vertical_bar_pos = None;
        self.translate_contents_by(dx, dy);
        self.reanchor_canvas_in_work_area(work);
    }

    /// Pivot Horizontal ↔ Vertical IN PLACE around the orientation toggle button, clamping the
    /// resulting pill cleanly inside `work` (no teleport, no off-screen clipping at 720p!).
    pub fn toggle_orientation_in_place(&mut self, work: RectF, margin: f32) {
        if !self.vertical_layout {
            // Leaving horizontal mode: remember where the horizontal bar sat so toggling back
            // restores it instead of jumping upward from a clamped vertical pivot (`hud_05`).
            let saved_h = (self.bar_rect.x, self.bar_rect.y);
            let pivot_x = self.layout_toggle_btn.x + self.layout_toggle_btn.width * 0.5;
            let pivot_y = self.layout_toggle_btn.y + self.layout_toggle_btn.height * 0.5;
            self.bounds.width = HUD_CANVAS_W.min(work.width.max(320.0));
            self.bounds.height = HUD_CANVAS_H.min(work.height.max(240.0));
            self.vertical_layout = true;
            self.bar_pinned = false;
            self.recompute_layout();
            let new_pivot_x = self.layout_toggle_btn.x + self.layout_toggle_btn.width * 0.5;
            let new_pivot_y = self.layout_toggle_btn.y + self.layout_toggle_btn.height * 0.5;
            let target_x = self.bar_rect.x + (pivot_x - new_pivot_x);
            let target_y = self.bar_rect.y + (pivot_y - new_pivot_y);
            self.move_bar_to_screen(target_x, target_y, work, margin);
            self.pre_vertical_bar_pos = Some(saved_h);
        } else {
            let restore = self.pre_vertical_bar_pos.take();
            let pivot_x = self.layout_toggle_btn.x + self.layout_toggle_btn.width * 0.5;
            let pivot_y = self.layout_toggle_btn.y + self.layout_toggle_btn.height * 0.5;
            self.bounds.width = HUD_CANVAS_W.min(work.width.max(320.0));
            self.bounds.height = HUD_CANVAS_H.min(work.height.max(240.0));
            self.vertical_layout = false;
            self.bar_pinned = false;
            self.recompute_layout();
            let (target_x, target_y) = if let Some((hx, hy)) = restore {
                (hx, hy)
            } else {
                let new_pivot_x = self.layout_toggle_btn.x + self.layout_toggle_btn.width * 0.5;
                let new_pivot_y = self.layout_toggle_btn.y + self.layout_toggle_btn.height * 0.5;
                (
                    self.bar_rect.x + (pivot_x - new_pivot_x),
                    self.bar_rect.y + (pivot_y - new_pivot_y),
                )
            };
            self.move_bar_to_screen(target_x, target_y, work, margin);
        }
    }

    /// Clamp the visible HUD pill (`bar_rect`) strictly inside `work` with `margin` DIPs,
    /// translating the whole HUD canvas (`bounds` + all child rects) and returning `(dx, dy)`.
    pub fn clamp_bar_to_work_area(&mut self, work: RectF, margin: f32) -> (f32, f32) {
        let min_x = work.x + margin;
        let max_x = (work.x + work.width - margin - self.bar_rect.width).max(min_x);
        let target_x = self.bar_rect.x.clamp(min_x, max_x);

        let min_y = work.y + margin;
        let max_y = (work.y + work.height - margin - self.bar_rect.height).max(min_y);
        let target_y = self.bar_rect.y.clamp(min_y, max_y);

        let dx = (target_x - self.bar_rect.x).round();
        let dy = (target_y - self.bar_rect.y).round();
        if dx.abs() > 0.01 || dy.abs() > 0.01 {
            self.translate_by(dx, dy);
            (dx, dy)
        } else {
            (0.0, 0.0)
        }
    }

    /// Recompute exact bar geometry across Horizontal Idle (`666×54` matching `01_hud.png`),
    /// Horizontal Recording (`Stop+timer` pill + Pause/Restart/Cancel + Notes), and Vertical H↔V.
    pub fn recompute_layout(&mut self) {
        let zero = RectF { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
        let prev_bar = self.bar_rect;
        self.dividers.clear();
        let active_take = self.recording || self.saving;
        let show_cam_eye = self.camera_enabled && !self.saving;
        let show_update = self.available_update_version.is_some()
            && !active_take
            && !self.managed_install_channel;

        if !self.vertical_layout {
            let src_extra = if self.source_chosen || self.source_label.chars().count() > 6 {
                let extra_chars = self.source_label.chars().count().saturating_sub(6) as f32;
                (18.0 + extra_chars * 6.5).clamp(18.0, 56.0)
            } else {
                0.0
            };
            let cam_extra = if show_cam_eye { 34.0 } else { 0.0 };
            let rec_extra = if active_take { 148.0 } else { 0.0 };
            let upd_extra = if show_update { 108.0 } else { 0.0 };
            let bar_w = 666.0 + src_extra + cam_extra + rec_extra + upd_extra;
            let bar_h = 54.0;
            let (bx, by) = if self.bar_pinned && prev_bar.width > 0.0 {
                (prev_bar.x.round(), prev_bar.y.round())
            } else {
                (
                    (self.bounds.x + (self.bounds.width - bar_w) * 0.5).round(),
                    (self.bounds.y + self.bounds.height - 20.0 - bar_h).round(),
                )
            };
            self.bar_rect = RectF { x: bx, y: by, width: bar_w, height: bar_h };

            let div_y = by + (bar_h - 20.0) * 0.5;
            let push_div = |divs: &mut Vec<RectF>, rel_x: f32| {
                divs.push(RectF { x: bx + rel_x, y: div_y, width: 1.0, height: 20.0 });
            };

            self.drag_btn = RectF { x: bx + 12.0, y: by + 10.0, width: 28.0, height: 34.0 };
            push_div(&mut self.dividers, 46.5);
            self.layout_toggle_btn = RectF { x: bx + 52.0, y: by + 10.0, width: 32.0, height: 34.0 };
            self.source_btn =
                RectF { x: bx + 90.0, y: by + 10.0, width: 88.0 + src_extra, height: 34.0 };
            push_div(&mut self.dividers, 186.5 + src_extra);
            self.sys_audio_btn =
                RectF { x: bx + 194.0 + src_extra, y: by + 10.0, width: 32.0, height: 34.0 };

            let dg_w = 106.0 + cam_extra;
            self.device_group_rect =
                RectF { x: bx + 235.0 + src_extra, y: by + 8.0, width: dg_w, height: 38.0 };
            self.mic_btn =
                RectF { x: bx + 238.0 + src_extra, y: by + 11.0, width: 32.0, height: 32.0 };
            self.camera_btn =
                RectF { x: bx + 272.0 + src_extra, y: by + 11.0, width: 32.0, height: 32.0 };
            if show_cam_eye {
                self.camera_preview_btn =
                    RectF { x: bx + 306.0 + src_extra, y: by + 11.0, width: 32.0, height: 32.0 };
                self.device_settings_btn =
                    RectF { x: bx + 340.0 + src_extra, y: by + 11.0, width: 32.0, height: 32.0 };
            } else {
                self.camera_preview_btn = zero;
                self.device_settings_btn =
                    RectF { x: bx + 306.0 + src_extra, y: by + 11.0, width: 32.0, height: 32.0 };
            }

            let ox = src_extra + cam_extra;
            self.cursor_btn = RectF { x: bx + 349.0 + ox, y: by + 10.0, width: 35.0, height: 34.0 };
            push_div(&mut self.dividers, 388.5 + ox);

            if active_take {
                self.record_btn = RectF { x: bx + 394.0 + ox, y: by + 10.0, width: 82.0, height: 34.0 };
                self.studio_btn = zero;
                self.pause_btn = RectF { x: bx + 482.0 + ox, y: by + 11.0, width: 32.0, height: 32.0 };
                self.restart_btn = RectF { x: bx + 516.0 + ox, y: by + 11.0, width: 32.0, height: 32.0 };
                self.cancel_btn = RectF { x: bx + 550.0 + ox, y: by + 11.0, width: 32.0, height: 32.0 };
                self.marker_btn = RectF { x: bx + 584.0 + ox, y: by + 11.0, width: 32.0, height: 32.0 };
                self.notes_btn = RectF { x: bx + 619.0 + ox, y: by + 10.0, width: 34.0, height: 34.0 };
                push_div(&mut self.dividers, 658.5 + ox);
                self.update_btn = zero;
                self.locale_btn = RectF { x: bx + 666.0 + ox, y: by + 10.0, width: 58.0, height: 34.0 };
                push_div(&mut self.dividers, 729.5 + ox);
                self.hide_btn = RectF { x: bx + 734.0 + ox, y: by + 10.0, width: 32.0, height: 34.0 };
                self.close_btn = RectF { x: bx + 770.0 + ox, y: by + 10.0, width: 34.0, height: 34.0 };
            } else {
                self.record_btn = RectF { x: bx + 394.0 + ox, y: by + 10.0, width: 34.0, height: 34.0 };
                self.studio_btn = RectF { x: bx + 433.0 + ox, y: by + 10.0, width: 34.0, height: 34.0 };
                self.pause_btn = zero;
                self.restart_btn = zero;
                self.cancel_btn = zero;
                self.marker_btn = zero;
                self.notes_btn = RectF { x: bx + 471.0 + ox, y: by + 10.0, width: 34.0, height: 34.0 };
                push_div(&mut self.dividers, 510.5 + ox);
                if show_update {
                    self.update_btn =
                        RectF { x: bx + 518.0 + ox, y: by + 11.0, width: 102.0, height: 32.0 };
                } else {
                    self.update_btn = zero;
                }
                let uox = ox + upd_extra;
                self.locale_btn = RectF { x: bx + 518.0 + uox, y: by + 10.0, width: 58.0, height: 34.0 };
                push_div(&mut self.dividers, 581.5 + uox);
                self.hide_btn = RectF { x: bx + 586.0 + uox, y: by + 10.0, width: 32.0, height: 34.0 };
                self.close_btn = RectF { x: bx + 622.0 + uox, y: by + 10.0, width: 34.0, height: 34.0 };
            }
            // Mirror horizontal HUD controls for RTL locales (Persian/Arabic) so the floating
            // recording bar flips cleanly right-to-left in lockstep with macOS/Linux (`I18N-RTL-FA`).
            if self.is_rtl() {
                let mirror = |r: &mut RectF| {
                    if r.width > 0.0 {
                        r.x = (bx + bar_w - (r.x - bx) - r.width).round();
                    }
                };
                for r in [
                    &mut self.drag_btn,
                    &mut self.layout_toggle_btn,
                    &mut self.source_btn,
                    &mut self.sys_audio_btn,
                    &mut self.device_group_rect,
                    &mut self.mic_btn,
                    &mut self.camera_btn,
                    &mut self.camera_preview_btn,
                    &mut self.device_settings_btn,
                    &mut self.cursor_btn,
                    &mut self.record_btn,
                    &mut self.studio_btn,
                    &mut self.pause_btn,
                    &mut self.restart_btn,
                    &mut self.cancel_btn,
                    &mut self.marker_btn,
                    &mut self.notes_btn,
                    &mut self.update_btn,
                    &mut self.locale_btn,
                    &mut self.hide_btn,
                    &mut self.close_btn,
                ] {
                    mirror(r);
                }
                for d in &mut self.dividers {
                    d.x = bx + bar_w - (d.x - bx) - d.width;
                }
            }
        } else {
            // Vertical HUD pill layout (`54px` idle / `86px` recording); compact vertical rhythm on
            // short 720p / high-DPI work areas so `close_btn` NEVER overflows `bar_rect` or screen!
            let bar_w = if active_take { 86.0 } else { 54.0 };
            let cam_extra = if show_cam_eye { 34.0 } else { 0.0 };
            let rec_extra = if active_take { 102.0 } else { 0.0 };
            let upd_extra = if show_update { 35.0 } else { 0.0 };
            let nominal_h = 533.0_f32 + cam_extra + rec_extra + upd_extra;
            let max_bar_h = (self.bounds.height - 20.0).max(320.0);
            let scale_v = (max_bar_h / nominal_h).clamp(0.72, 1.0);
            let sv = |v: f32| (v * scale_v).round().max(1.0);
            let bar_h = (nominal_h * scale_v).round().min(max_bar_h);
            let (bx, by) = if self.bar_pinned && prev_bar.width > 0.0 {
                (prev_bar.x.round(), prev_bar.y.round())
            } else {
                (
                    (self.bounds.x + (self.bounds.width - bar_w) * 0.5).round(),
                    (self.bounds.y + self.bounds.height - 20.0 - bar_h)
                        .max(self.bounds.y + 8.0)
                        .round(),
                )
            };
            self.bar_rect = RectF { x: bx, y: by, width: bar_w, height: bar_h };

            let cx_btn = |bw: f32| bx + (bar_w - bw) * 0.5;
            let mut cy = by + sv(9.0);
            self.drag_btn = RectF { x: cx_btn(34.0), y: cy, width: 34.0, height: sv(22.0) };
            cy += sv(26.0);
            self.dividers.push(RectF { x: cx_btn(22.0), y: cy, width: 22.0, height: 1.0 });
            cy += sv(6.0);
            self.layout_toggle_btn = RectF { x: cx_btn(34.0), y: cy, width: 34.0, height: sv(32.0) };
            cy += sv(36.0);
            self.source_btn = RectF { x: cx_btn(34.0), y: cy, width: 34.0, height: sv(32.0) };
            cy += sv(36.0);
            self.dividers.push(RectF { x: cx_btn(22.0), y: cy, width: 22.0, height: 1.0 });
            cy += sv(6.0);
            self.sys_audio_btn = RectF { x: cx_btn(34.0), y: cy, width: 34.0, height: sv(32.0) };
            cy += sv(36.0);

            let dg_y = cy;
            let dg_btn_h = sv(30.0);
            let dg_step = sv(32.0);
            let dg_count = if show_cam_eye { 4.0 } else { 3.0 };
            let dg_h = sv(6.0) + dg_step * (dg_count - 1.0) + dg_btn_h;
            self.device_group_rect = RectF { x: cx_btn(38.0), y: dg_y, width: 38.0, height: dg_h };
            self.mic_btn = RectF { x: cx_btn(32.0), y: dg_y + sv(3.0), width: 32.0, height: dg_btn_h };
            self.camera_btn =
                RectF { x: cx_btn(32.0), y: dg_y + sv(3.0) + dg_step, width: 32.0, height: dg_btn_h };
            if show_cam_eye {
                self.camera_preview_btn = RectF {
                    x: cx_btn(32.0),
                    y: dg_y + sv(3.0) + dg_step * 2.0,
                    width: 32.0,
                    height: dg_btn_h,
                };
                self.device_settings_btn = RectF {
                    x: cx_btn(32.0),
                    y: dg_y + sv(3.0) + dg_step * 3.0,
                    width: 32.0,
                    height: dg_btn_h,
                };
            } else {
                self.camera_preview_btn = zero;
                self.device_settings_btn = RectF {
                    x: cx_btn(32.0),
                    y: dg_y + sv(3.0) + dg_step * 2.0,
                    width: 32.0,
                    height: dg_btn_h,
                };
            }
            cy += dg_h + sv(5.0);
            self.cursor_btn = RectF { x: cx_btn(34.0), y: cy, width: 34.0, height: sv(32.0) };
            cy += sv(37.0);
            self.dividers.push(RectF { x: cx_btn(22.0), y: cy, width: 22.0, height: 1.0 });
            cy += sv(6.0);

            if active_take {
                self.record_btn = RectF { x: cx_btn(74.0), y: cy, width: 74.0, height: sv(32.0) };
                cy += sv(36.0);
                self.studio_btn = zero;
                self.pause_btn = RectF { x: cx_btn(32.0), y: cy, width: 32.0, height: sv(30.0) };
                cy += sv(33.0);
                self.restart_btn = RectF { x: cx_btn(32.0), y: cy, width: 32.0, height: sv(30.0) };
                cy += sv(33.0);
                self.cancel_btn = RectF { x: cx_btn(32.0), y: cy, width: 32.0, height: sv(30.0) };
                cy += sv(33.0);
                self.marker_btn = RectF { x: cx_btn(32.0), y: cy, width: 32.0, height: sv(30.0) };
                cy += sv(34.0);
            } else {
                self.record_btn = RectF { x: cx_btn(34.0), y: cy, width: 34.0, height: sv(34.0) };
                cy += sv(38.0);
                self.studio_btn = RectF { x: cx_btn(34.0), y: cy, width: 34.0, height: sv(32.0) };
                cy += sv(36.0);
                self.pause_btn = zero;
                self.restart_btn = zero;
                self.cancel_btn = zero;
                self.marker_btn = zero;
            }
            self.notes_btn = RectF { x: cx_btn(34.0), y: cy, width: 34.0, height: sv(30.0) };
            cy += sv(35.0);
            self.dividers.push(RectF { x: cx_btn(22.0), y: cy, width: 22.0, height: 1.0 });
            cy += sv(6.0);
            if show_update {
                self.update_btn = RectF { x: cx_btn(34.0), y: cy, width: 34.0, height: sv(30.0) };
                cy += sv(35.0);
            } else {
                self.update_btn = zero;
            }
            self.locale_btn = RectF { x: cx_btn(34.0), y: cy, width: 34.0, height: sv(30.0) };
            cy += sv(35.0);
            self.dividers.push(RectF { x: cx_btn(22.0), y: cy, width: 22.0, height: 1.0 });
            cy += sv(6.0);
            self.hide_btn = RectF { x: cx_btn(32.0), y: cy, width: 32.0, height: sv(28.0) };
            cy += sv(31.0);
            self.close_btn = RectF { x: cx_btn(32.0), y: cy, width: 32.0, height: sv(28.0) };
            cy += sv(35.0);
            // Tight-fit bar_rect height to exact vertical stack
            self.bar_rect.height = (cy - by).round();
        }
    }

    /// Recompute floating popover card & interactive items inside the `906×694` transparent reserve.
    pub fn sync_popover_layout(
        &mut self,
        sources: &[DisplaySourceOption],
        active_source_idx: usize,
        mics: &[String],
        active_mic_idx: usize,
        cams: &[String],
        active_cam_idx: usize,
    ) {
        self.popover_items.clear();
        self.popover_rect = None;
        self.popover_mic_meter_rect = None;
        self.popover_cam_preview_rect = None;
        self.popover_has_camera = !cams.is_empty();
        self.popover_mic_empty = mics.is_empty();
        self.popover_cam_empty = cams.is_empty();
        self.popover_content_h = 0.0;

        let anchor_box = |bounds: RectF, bar: RectF, vertical: bool, pw: f32, ph: f32| -> RectF {
            let max_h = (bounds.height - 32.0).max(160.0);
            let h = ph.min(max_h);
            let (px, py) = if vertical {
                let right_x = bar.x + bar.width + 10.0;
                let left_x = bar.x - pw - 10.0;
                let x = if right_x + pw <= bounds.x + bounds.width - 8.0 {
                    right_x
                } else {
                    left_x.max(bounds.x + 8.0)
                };
                let y = safe_clamp_pos(
                    bar.y + bar.height - h,
                    bounds.y + 8.0,
                    bounds.y + bounds.height - h - 8.0,
                );
                (x, y)
            } else {
                let x = safe_clamp_pos(
                    bar.x + (bar.width - pw) * 0.5,
                    bounds.x + 8.0,
                    bounds.x + bounds.width - pw - 8.0,
                );
                let space_above = (bar.y - 8.0) - (bounds.y + 8.0);
                let space_below = (bounds.y + bounds.height - 8.0) - (bar.y + bar.height + 8.0);
                let y = if space_above >= h || space_above >= space_below {
                    (bar.y - 8.0 - h).max(bounds.y + 8.0)
                } else {
                    (bar.y + bar.height + 8.0).min((bounds.y + bounds.height - h - 8.0).max(bounds.y + 8.0))
                };
                (x, y)
            };
            RectF { x: px.round(), y: py.round(), width: pw, height: h.round() }
        };

        match self.open_popover {
            HudPopoverKind::None => {
                self.popover_scroll_y = 0.0;
            }
            HudPopoverKind::SourcePicker { tab, .. } => {
                self.popover_source_ids = sources.iter().map(|s| s.id.clone()).collect();
                let displays: Vec<(usize, &DisplaySourceOption)> = sources
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.source_type != "window")
                    .collect();
                let windows: Vec<(usize, &DisplaySourceOption)> = sources
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.source_type == "window")
                    .collect();
                let active_list = if tab == HudSourceTab::Windows { &windows } else { &displays };
                let rows = active_list.len().div_ceil(2).clamp(1, 3);
                let pw = 468.0_f32;
                let ph = (106.0 + (rows as f32) * 116.0).clamp(240.0, 460.0);
                let pr = anchor_box(self.bounds, self.bar_rect, self.vertical_layout, pw, ph);
                self.popover_rect = Some(pr);

                let rtl = self.is_rtl();
                let (refresh_x, close_x) = if rtl {
                    (pr.x + 42.0, pr.x + 8.0)
                } else {
                    (pr.x + pr.width - 72.0, pr.x + pr.width - 38.0)
                };
                self.popover_items.push(HudPopoverItem {
                    id: "hud.pop.refresh".into(),
                    label: self.tr("common.actions.reload", "Refresh"),
                    sublabel: String::new(),
                    rect: RectF { x: refresh_x, y: pr.y + 8.0, width: 30.0, height: 30.0 },
                    active: false,
                    kind: HudPopoverItemKind::RefreshButton,
                    action: HudPopoverAction::RefreshSources,
                });
                self.popover_items.push(HudPopoverItem {
                    id: "hud.pop.close".into(),
                    label: self.tr("launch.deviceSettings.close", "Close"),
                    sublabel: String::new(),
                    rect: RectF { x: close_x, y: pr.y + 8.0, width: 30.0, height: 30.0 },
                    active: false,
                    kind: HudPopoverItemKind::CloseButton,
                    action: HudPopoverAction::Close,
                });

                let tab_w = (pr.width - 30.0) * 0.5;
                let (screens_x, windows_x) = if rtl {
                    (pr.x + 18.0 + tab_w, pr.x + 12.0)
                } else {
                    (pr.x + 12.0, pr.x + 18.0 + tab_w)
                };
                let screens_lbl = self
                    .tr("launch.sourceSelector.screens", "Screens ({{count}})")
                    .replace("{{count}}", &displays.len().to_string());
                let windows_lbl = self
                    .tr("launch.sourceSelector.windows", "Windows ({{count}})")
                    .replace("{{count}}", &windows.len().to_string());
                self.popover_items.push(HudPopoverItem {
                    id: "hud.pop.tab.screens".into(),
                    label: screens_lbl,
                    sublabel: String::new(),
                    rect: RectF { x: screens_x, y: pr.y + 44.0, width: tab_w, height: 30.0 },
                    active: tab == HudSourceTab::Screens,
                    kind: HudPopoverItemKind::Tab,
                    action: HudPopoverAction::SwitchSourceTab(HudSourceTab::Screens),
                });
                self.popover_items.push(HudPopoverItem {
                    id: "hud.pop.tab.windows".into(),
                    label: windows_lbl,
                    sublabel: String::new(),
                    rect: RectF {
                        x: windows_x,
                        y: pr.y + 44.0,
                        width: tab_w,
                        height: 30.0,
                    },
                    active: tab == HudSourceTab::Windows,
                    kind: HudPopoverItemKind::Tab,
                    action: HudPopoverAction::SwitchSourceTab(HudSourceTab::Windows),
                });

                let card_w = (pr.width - 34.0) * 0.5;
                let card_h = 104.0_f32;
                let grid_y0 = pr.y + 84.0;
                let total_rows = active_list.len().div_ceil(2);
                self.popover_content_h = (total_rows as f32) * (card_h + 10.0);
                let visible_h = (pr.height - 94.0).max(80.0);
                let max_scroll = (self.popover_content_h - visible_h).max(0.0);
                self.popover_scroll_y = self.popover_scroll_y.clamp(0.0, max_scroll);

                for (vis_idx, (src_idx, src)) in active_list.iter().enumerate() {
                    let col = vis_idx % 2;
                    let row = vis_idx / 2;
                    let cx = pr.x + 12.0 + (col as f32) * (card_w + 10.0);
                    let cy = grid_y0 + (row as f32) * (card_h + 10.0) - self.popover_scroll_y;
                    if cy + card_h < pr.y + 78.0 || cy > pr.y + pr.height - 4.0 {
                        continue;
                    }
                    let short_name = src
                        .label
                        .split(" · ")
                        .next()
                        .unwrap_or(&src.label)
                        .to_string();
                    self.popover_items.push(HudPopoverItem {
                        id: format!("hud.pop.source.{src_idx}"),
                        label: short_name,
                        sublabel: format!("{}×{}", src.width, src.height),
                        rect: RectF { x: cx, y: cy, width: card_w, height: card_h },
                        active: self.source_chosen && *src_idx == active_source_idx,
                        kind: HudPopoverItemKind::SourceCard {
                            is_window: src.source_type == "window",
                        },
                        action: HudPopoverAction::SelectSource(*src_idx),
                    });
                }
            }
            HudPopoverKind::DeviceSettings => {
                let rtl = self.is_rtl();
                let pw = 360.0_f32;
                let header_h = 38.0_f32;
                let mic_rows = mics.len().max(1) as f32;
                let cam_rows = cams.len().max(1) as f32;
                let row_h = 24.0_f32;
                let row_step = 26.0_f32;
                let toggle_h = 26.0_f32;
                let toggle_step = 28.0_f32;
                let pv_h = 126.0_f32;
                let show_auto_zoom = self.editable_cursor;
                let show_aec = self.mic_enabled;
                let show_check_updates =
                    !self.recording && !self.saving && !self.managed_install_channel;
                let footer_reserve = self.device_settings_footer_reserve();
                let cam_section_h = if cams.is_empty() {
                    22.0
                } else {
                    cam_rows * row_step + 30.0 + pv_h + 8.0
                };
                let body_content_h = 20.0
                    + mic_rows * row_step
                    + 56.0
                    + cam_section_h
                    + if show_auto_zoom { toggle_step } else { 0.0 }
                    + toggle_step
                    + if show_aec { toggle_step } else { 0.0 }
                    + 6.0;
                let full_content_h = header_h + body_content_h + footer_reserve;
                let max_h = (self.bounds.height - 92.0).clamp(240.0, 602.0);
                let ph = full_content_h.min(max_h);
                let pr = anchor_box(self.bounds, self.bar_rect, self.vertical_layout, pw, ph);
                self.popover_rect = Some(pr);

                let vis_top = pr.y + header_h;
                let vis_bot = pr.y + pr.height - footer_reserve;
                let vis_h = (vis_bot - vis_top).max(40.0);
                self.popover_content_h = body_content_h;
                let max_scroll = (body_content_h - vis_h).max(0.0);
                self.popover_scroll_y = self.popover_scroll_y.clamp(0.0, max_scroll);
                let scroll = self.popover_scroll_y;
                let scroll_gutter = if max_scroll > 0.5 { 8.0 } else { 0.0 };
                let row_left = pr.x + 8.0 + if rtl { scroll_gutter } else { 0.0 };
                let row_w = (pr.width - 16.0 - scroll_gutter).max(80.0);
                let inset_left = pr.x + 12.0 + if rtl { scroll_gutter } else { 0.0 };
                let inset_w = (pr.width - 24.0 - scroll_gutter).max(80.0);

                // Push sticky header & footer items FIRST so they always win clicks over
                // partially clipped scrollable rows in `hit_screen`.
                self.popover_items.push(HudPopoverItem {
                    id: "hud.pop.close".into(),
                    label: self.tr("launch.deviceSettings.close", "Close"),
                    sublabel: String::new(),
                    rect: RectF {
                        x: if rtl { pr.x + 8.0 } else { pr.x + pr.width - 38.0 },
                        y: pr.y + 4.0,
                        width: 30.0,
                        height: 30.0,
                    },
                    active: false,
                    kind: HudPopoverItemKind::CloseButton,
                    action: HudPopoverAction::Close,
                });
                if show_check_updates {
                    self.popover_items.push(HudPopoverItem {
                        id: "hud.pop.checkUpdates".into(),
                        label: self.tr("common.actions.checkForUpdates", "Check for Updates"),
                        sublabel: String::new(),
                        rect: RectF {
                            x: pr.x + 12.0,
                            y: pr.y + pr.height - 56.0,
                            width: pr.width - 24.0,
                            height: 24.0,
                        },
                        active: false,
                        kind: HudPopoverItemKind::QualityChip,
                        action: HudPopoverAction::CheckForUpdates,
                    });
                }
                let cd_label = format!(
                    "{}: {}",
                    self.tr("editor.rec.countdown", "Countdown"),
                    if self.countdown_sec > 0 {
                        "3s".to_string()
                    } else {
                        self.tr("editor.rec.off", "Off")
                    }
                );
                let cd_w = (button_label_width(&cd_label) + 18.0).clamp(106.0, 156.0);
                self.popover_items.push(HudPopoverItem {
                    id: "hud.pop.countdown".into(),
                    label: cd_label,
                    sublabel: String::new(),
                    rect: RectF {
                        x: if rtl { pr.x + 12.0 } else { pr.x + pr.width - cd_w - 12.0 },
                        y: pr.y + pr.height - 28.0,
                        width: cd_w,
                        height: 22.0,
                    },
                    active: self.countdown_sec > 0,
                    kind: HudPopoverItemKind::QualityChip,
                    action: HudPopoverAction::ToggleCountdown,
                });

                let mut y = vis_top + 20.0 - scroll;
                if mics.is_empty() {
                    y += row_step;
                } else {
                    for (idx, name) in mics.iter().enumerate() {
                        if y + row_h > vis_top && y < vis_bot {
                            self.popover_items.push(HudPopoverItem {
                                id: format!("hud.pop.mic.{idx}"),
                                label: name.clone(),
                                sublabel: String::new(),
                                rect: RectF { x: row_left, y, width: row_w, height: row_h },
                                active: idx == active_mic_idx,
                                kind: HudPopoverItemKind::RadioRow,
                                action: HudPopoverAction::SelectMic(idx),
                            });
                        }
                        y += row_step;
                    }
                }
                if y + 78.0 >= vis_top && y <= vis_bot {
                    self.popover_mic_meter_rect = Some(RectF {
                        x: inset_left,
                        y: y + 2.0,
                        width: inset_w,
                        height: 16.0,
                    });
                }
                y += 56.0;

                if !cams.is_empty() {
                    for (idx, name) in cams.iter().enumerate() {
                        if y + row_h > vis_top && y < vis_bot {
                            self.popover_items.push(HudPopoverItem {
                                id: format!("hud.pop.cam.{idx}"),
                                label: name.clone(),
                                sublabel: String::new(),
                                rect: RectF { x: row_left, y, width: row_w, height: row_h },
                                active: idx == active_cam_idx,
                                kind: HudPopoverItemKind::RadioRow,
                                action: HudPopoverAction::SelectCamera(idx),
                            });
                        }
                        y += row_step;
                    }
                    let qw = (inset_w - 12.0) / 3.0;
                    if y + 26.0 > vis_top && y < vis_bot {
                        for (qi, &(qid, qlbl)) in [("1080p", "1080p"), ("1440p", "1440p"), ("2160p", "4K")]
                            .iter()
                            .enumerate()
                        {
                            let slot = if rtl { 2 - qi } else { qi };
                            self.popover_items.push(HudPopoverItem {
                                id: format!("hud.pop.camq.{qid}"),
                                label: qlbl.into(),
                                sublabel: String::new(),
                                rect: RectF {
                                    x: inset_left + (slot as f32) * (qw + 6.0),
                                    y: y + 2.0,
                                    width: qw,
                                    height: 24.0,
                                },
                                active: self.camera_quality == qid,
                                kind: HudPopoverItemKind::QualityChip,
                                action: HudPopoverAction::SelectCameraQuality(qid.into()),
                            });
                        }
                    }
                    y += 30.0;
                    if y + pv_h >= vis_top && y <= vis_bot {
                        self.popover_cam_preview_rect = Some(RectF {
                            x: inset_left,
                            y,
                            width: inset_w,
                            height: pv_h,
                        });
                    }
                    y += pv_h + 8.0;
                } else {
                    y += 22.0;
                }
                if show_auto_zoom {
                    if y + toggle_h > vis_top && y < vis_bot {
                        self.popover_items.push(HudPopoverItem {
                            id: "hud.pop.autoZoom".into(),
                            label: self.tr("editor.rec.autoZoom", "Auto-zoom on clicks"),
                            sublabel: String::new(),
                            rect: RectF { x: row_left, y, width: row_w, height: toggle_h },
                            active: self.auto_zoom_enabled,
                            kind: HudPopoverItemKind::ToggleRow,
                            action: HudPopoverAction::ToggleAutoZoom,
                        });
                    }
                    y += toggle_step;
                }
                if y + toggle_h > vis_top && y < vis_bot {
                    self.popover_items.push(HudPopoverItem {
                        id: "hud.pop.keystrokes".into(),
                        label: self.tr("editor.inspector.keystrokes.show", "Show keystrokes"),
                        sublabel: String::new(),
                        rect: RectF { x: row_left, y, width: row_w, height: toggle_h },
                        active: self.keystrokes_enabled,
                        kind: HudPopoverItemKind::ToggleRow,
                        action: HudPopoverAction::ToggleKeystrokes,
                    });
                }
                y += toggle_step;
                if show_aec && y + toggle_h > vis_top && y < vis_bot {
                    self.popover_items.push(HudPopoverItem {
                        id: "hud.device.echo_cancellation".into(),
                        label: self.tr("settings.audio.echoCancellation", "Speaker echo cancellation"),
                        sublabel: String::new(),
                        rect: RectF { x: row_left, y, width: row_w, height: toggle_h },
                        active: self.echo_cancellation_enabled,
                        kind: HudPopoverItemKind::ToggleRow,
                        action: HudPopoverAction::ToggleEchoCancellation,
                    });
                }
            }
            HudPopoverKind::LanguageMenu => {
                let pw = 220.0_f32;
                let ph = 320.0_f32;
                let mut pr = anchor_box(self.bounds, self.bar_rect, self.vertical_layout, pw, ph);
                if !self.vertical_layout {
                    // Align above Language button cleanly
                    pr.x = safe_clamp_pos(
                        self.locale_btn.x + self.locale_btn.width * 0.5 - pw * 0.5,
                        self.bounds.x + 8.0,
                        self.bounds.x + self.bounds.width - pw - 8.0,
                    )
                    .round();
                }
                self.popover_rect = Some(pr);
                let row_h = 30.0_f32;
                self.popover_content_h = (crate::theme::SUPPORTED_LOCALES.len() as f32) * row_h + 12.0;
                let max_scroll = (self.popover_content_h - (pr.height - 12.0)).max(0.0);
                self.popover_scroll_y = self.popover_scroll_y.clamp(0.0, max_scroll);

                for (i, &code) in crate::theme::SUPPORTED_LOCALES.iter().enumerate() {
                    let ry = pr.y + 6.0 + (i as f32) * row_h - self.popover_scroll_y;
                    if ry + row_h < pr.y + 4.0 || ry > pr.y + pr.height - 4.0 {
                        continue;
                    }
                    let native_name = locale_display_name(code);
                    self.popover_items.push(HudPopoverItem {
                        id: format!("hud.pop.lang.{code}"),
                        label: native_name.into(),
                        sublabel: code.to_ascii_uppercase(),
                        rect: RectF { x: pr.x + 6.0, y: ry, width: pr.width - 12.0, height: 28.0 },
                        active: self.active_locale == code,
                        kind: HudPopoverItemKind::RadioRow,
                        action: HudPopoverAction::SelectLocale(code.into()),
                    });
                }
            }
        }
    }

    pub fn hit_local(&self, lx: f32, ly: f32) -> Option<HudHitAction> {
        let gx = self.bounds.x + lx;
        let gy = self.bounds.y + ly;
        self.hit_screen(gx, gy).map(|(act, _)| act)
    }

    pub fn hit_screen(&self, gx: f32, gy: f32) -> Option<(HudHitAction, RectF)> {
        if !self.visible {
            return None;
        }
        // Check open floating popover first (on top of bar reserve)
        if let Some(pr) = self.popover_rect {
            if pr.contains(gx, gy) {
                let dev_body = self.device_settings_body_rect();
                for item in &self.popover_items {
                    let is_sticky = matches!(
                        item.action,
                        HudPopoverAction::Close
                            | HudPopoverAction::CheckForUpdates
                            | HudPopoverAction::ToggleCountdown
                    );
                    if !is_sticky {
                        if let Some(body) = dev_body {
                            if gy < body.y || gy > body.y + body.height {
                                continue;
                            }
                        }
                    }
                    if item.rect.contains(gx, gy) {
                        return Some((HudHitAction::PopoverItem(item.action.clone()), item.rect));
                    }
                }
                return None;
            }
        }
        if self.update_btn.width > 0.0 && self.update_btn.contains(gx, gy) {
            return Some((HudHitAction::UpdateAvailable, self.update_btn));
        }
        if !self.bar_rect.contains(gx, gy) {
            return None;
        }
        let locked = self.recording || self.saving;
        if self.record_btn.contains(gx, gy) {
            return Some((HudHitAction::ToggleRecord, self.record_btn));
        }
        if self.recording {
            if self.pause_btn.contains(gx, gy) {
                return Some((HudHitAction::PauseResume, self.pause_btn));
            }
            if self.restart_btn.contains(gx, gy) {
                return Some((HudHitAction::RestartRecord, self.restart_btn));
            }
            if self.cancel_btn.contains(gx, gy) {
                return Some((HudHitAction::CancelRecord, self.cancel_btn));
            }
            if self.marker_btn.width > 0.0 && self.marker_btn.contains(gx, gy) {
                return Some((HudHitAction::AddMarker, self.marker_btn));
            }
        } else if self.studio_btn.contains(gx, gy) {
            return Some((HudHitAction::OpenStudio, self.studio_btn));
        }
        if self.notes_btn.contains(gx, gy) {
            return Some((HudHitAction::ToggleNotes, self.notes_btn));
        }
        if self.close_btn.contains(gx, gy) {
            return Some((HudHitAction::CloseHud, self.close_btn));
        }
        if self.hide_btn.contains(gx, gy) {
            return Some((HudHitAction::HideHud, self.hide_btn));
        }
        if self.layout_toggle_btn.contains(gx, gy) {
            return Some((HudHitAction::ToggleLayout, self.layout_toggle_btn));
        }
        if self.source_btn.contains(gx, gy) {
            return Some((HudHitAction::ToggleSourcePicker, self.source_btn));
        }
        if self.sys_audio_btn.contains(gx, gy) {
            return Some((HudHitAction::ToggleSysAudio, self.sys_audio_btn));
        }
        if self.mic_btn.contains(gx, gy) {
            return Some((HudHitAction::ToggleMic, self.mic_btn));
        }
        if self.camera_btn.contains(gx, gy) {
            return Some((HudHitAction::ToggleCamera, self.camera_btn));
        }
        if self.camera_preview_btn.width > 0.0 && self.camera_preview_btn.contains(gx, gy) {
            return Some((HudHitAction::ToggleCameraPreview, self.camera_preview_btn));
        }
        if self.device_settings_btn.contains(gx, gy) {
            return Some((HudHitAction::OpenDeviceSettings, self.device_settings_btn));
        }
        if self.cursor_btn.contains(gx, gy) {
            return Some((HudHitAction::ToggleCursor, self.cursor_btn));
        }
        if self.locale_btn.contains(gx, gy) {
            return Some((HudHitAction::ToggleLanguageMenu, self.locale_btn));
        }
        if self.drag_btn.contains(gx, gy) || (!locked && self.bar_rect.contains(gx, gy)) || self.bar_rect.contains(gx, gy) {
            return Some((HudHitAction::DragBar, self.drag_btn));
        }
        None
    }

    pub fn is_action_locked(&self, act: &HudHitAction) -> bool {
        if matches!(act, HudHitAction::CloseHud) {
            return false;
        }
        if self.saving {
            return true;
        }
        if !self.recording {
            return false;
        }
        if matches!(act, HudHitAction::AddMarker) {
            return self.paused || self.saving;
        }
        matches!(
            act,
            HudHitAction::ToggleSourcePicker
                | HudHitAction::ToggleSysAudio
                | HudHitAction::ToggleMic
                | HudHitAction::ToggleCamera
                | HudHitAction::OpenDeviceSettings
                | HudHitAction::ToggleCursor
                | HudHitAction::ToggleLanguageMenu
                | HudHitAction::OpenStudio
        )
    }

    pub fn tooltip_text_for(&self, act: &HudHitAction) -> Option<String> {
        let on_off = |enabled: bool| {
            if enabled {
                self.tr("editor.rec.on", "On")
            } else {
                self.tr("editor.rec.off", "Off")
            }
        };
        let s: String = match act {
            HudHitAction::DragBar => return None,
            HudHitAction::ToggleLayout => {
                if self.vertical_layout {
                    self.tr("launch.tooltips.useHorizontalTray", "Switch to horizontal bar")
                } else {
                    self.tr("launch.tooltips.useVerticalTray", "Switch to vertical bar")
                }
            }
            HudHitAction::ToggleSourcePicker => {
                if self.source_chosen {
                    self.tr("common.actions.recordingStatus", "Recording: {{source}}")
                        .replace("{{source}}", &self.source_label)
                } else {
                    self.tr(
                        "launch.recording.selectSource",
                        "Choose a screen or window to record",
                    )
                }
            }
            HudHitAction::ToggleSysAudio => format!(
                "{}: {}",
                self.tr("launch.audio.systemAudio", "System audio"),
                on_off(self.system_audio_enabled)
            ),
            HudHitAction::ToggleMic => format!(
                "{}: {}",
                self.tr("launch.audio.microphone", "Microphone"),
                on_off(self.mic_enabled)
            ),
            HudHitAction::ToggleCamera => format!(
                "{}: {}",
                self.tr("launch.webcam.camera", "Camera"),
                on_off(self.camera_enabled)
            ),
            HudHitAction::ToggleCameraPreview => {
                if self.camera_preview_visible {
                    self.tr("launch.floatingCamera.hide", "Hide camera preview")
                } else {
                    self.tr("launch.floatingCamera.show", "Show camera preview")
                }
            }
            HudHitAction::OpenDeviceSettings => {
                self.tr("launch.deviceSettings.title", "Device settings")
            }
            HudHitAction::ToggleCursor => {
                if self.editable_cursor {
                    self.tr(
                        "launch.cursor.editableTip",
                        "Editable cursor (styled in Studio)",
                    )
                } else {
                    self.tr(
                        "launch.cursor.systemTip",
                        "System cursor (baked into video)",
                    )
                }
            }
            HudHitAction::ToggleRecord => {
                if self.saving {
                    self.tr("launch.recording.saving", "Saving…")
                } else if self.recording {
                    self.tr("launch.recording.stop", "Stop recording")
                } else if !self.source_chosen {
                    self.tr(
                        "launch.recording.selectSource",
                        "Choose a screen or window to record",
                    )
                } else {
                    self.tr("launch.recording.start", "Start recording")
                }
            }
            HudHitAction::PauseResume => {
                if self.paused {
                    self.tr("launch.tooltips.resumeRecording", "Resume recording")
                } else {
                    self.tr("launch.tooltips.pauseRecording", "Pause recording")
                }
            }
            HudHitAction::RestartRecord => {
                self.tr("launch.tooltips.restartRecording", "Restart recording")
            }
            HudHitAction::CancelRecord => {
                self.tr("launch.tooltips.cancelRecording", "Cancel recording")
            }
            HudHitAction::AddMarker => {
                let base = self.tr("shortcuts.actions.addMarker", "Add a timeline marker");
                if self.marker_count > 0 {
                    format!("{base} ({})", self.marker_count)
                } else {
                    base
                }
            }
            HudHitAction::OpenStudio => self.tr("launch.tooltips.openStudio", "Open Studio"),
            HudHitAction::ToggleNotes => self.tr("launch.tooltips.openNotes", "Speaker notes"),
            HudHitAction::ToggleLanguageMenu => self
                .tr("launch.languageWithName", "Language: {{language}}")
                .replace("{{language}}", locale_display_name(&self.active_locale)),
            HudHitAction::HideHud => self.tr("launch.tooltips.hideHUDTip", "Hide recording bar"),
            HudHitAction::CloseHud => self.tr("launch.tooltips.closeApp", "Quit OpenScreen"),
            HudHitAction::UpdateAvailable => format_update_available_label(
                &self.active_locale,
                self.available_update_version.as_deref().unwrap_or(""),
            ),
            HudHitAction::PopoverItem(HudPopoverAction::RefreshSources) => {
                if self.active_locale.starts_with("en") {
                    "Refresh".into()
                } else if self.active_locale.starts_with("fr") {
                    "Actualiser".into()
                } else {
                    self.tr("common.actions.reload", "Refresh")
                }
            }
            HudHitAction::PopoverItem(HudPopoverAction::Close) => {
                self.tr("launch.deviceSettings.close", "Close")
            }
            HudHitAction::PopoverItem(_) => return None,
        };
        Some(s)
    }

    /// Click-through HUD rule: only points over painted interactive surfaces (`bar_rect` or open
    /// `popover_rect`) lift `WS_EX_TRANSPARENT`; empty reserve pixels pass clicks straight through!
    pub fn hit_test_interactive(&self, px: f32, py: f32) -> bool {
        if !self.visible {
            return false;
        }
        if self.bar_rect.contains(px, py) {
            return true;
        }
        if self.update_btn.width > 0.0 && self.update_btn.contains(px, py) {
            return true;
        }
        if let Some(pr) = self.popover_rect {
            if pr.contains(px, py) {
                return true;
            }
        }
        false
    }

    pub fn hit_test_interactive_local(&self, lx: f32, ly: f32) -> bool {
        self.hit_test_interactive(self.bounds.x + lx, self.bounds.y + ly)
    }
}

pub fn locale_display_name(code: &str) -> &'static str {
    match code.split('-').next().unwrap_or("en") {
        "ar" => "العربية",
        "cs" => "Čeština",
        "de" => "Deutsch",
        "es" => "Español",
        "fa" => "فارسی",
        "fr" => "Français",
        "hi" => "हिन्दी",
        "id" => "Bahasa Indonesia",
        "it" => "Italiano",
        "ja" => "日本語",
        "ko" => "한국어",
        "nl" => "Nederlands",
        "pl" => "Polski",
        "pt" => "Português",
        "ru" => "Русский",
        "tr" => "Türkçe",
        "zh" => "中文",
        _ => "English",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineNavDragMode {
    Pan,
    ResizeLeft,
    ResizeRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextInputSpec {
    pub multiline: bool,
    pub secret_mask: bool,
    pub digits_only: Option<usize>,
    pub hex_only: bool,
}

/// Exact text-box geometry shared 1:1 between DirectWrite rendering (`win_gpu.rs`) and mouse
/// click/drag/double-click hit-testing + vertical caret navigation (`win_shell.rs`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditableTextBoxGeometry {
    pub target: InputFocusTarget,
    pub outer_rect: RectF,
    pub inner_rect: RectF,
    pub font_size: f32,
    pub monospace: bool,
    pub multiline: bool,
}

/// Pure SSOT helper computing the exact inner text box for any `PanelControlKind::TextInput`.
pub fn editable_text_box_geometry_for_control(ctrl: &PanelControl) -> Option<EditableTextBoxGeometry> {
    if ctrl.kind != PanelControlKind::TextInput {
        return None;
    }
    let target = match ctrl.action {
        InspectorControlAction::FocusSettingsField(t) => t,
        _ => return None,
    };
    if !EditorPilotState::is_unified_text_target(target) {
        return None;
    }
    let spec = EditorPilotState::text_input_spec(target);
    let is_composer = ctrl.id == "tr.insertCard.text"
        || ctrl.id == "tr.synthInspector.text"
        || ctrl.id == "lay.av.script"
        || spec.multiline;
    if matches!(ctrl.visual, ControlVisual::InlineLabeledInput) {
        let lbl_w = ((ctrl.label.chars().count() as f32) * 6.8 + 14.0).clamp(34.0, 74.0) + 8.0;
        let box_r = RectF {
            x: ctrl.rect.x + lbl_w,
            y: ctrl.rect.y + 1.0,
            width: (ctrl.rect.width - lbl_w).max(24.0),
            height: (ctrl.rect.height - 2.0).max(18.0),
        };
        return Some(EditableTextBoxGeometry {
            target,
            outer_rect: ctrl.rect,
            inner_rect: RectF {
                x: box_r.x + 8.0,
                y: box_r.y,
                width: (box_r.width - 14.0).max(16.0),
                height: box_r.height,
            },
            font_size: 12.0,
            monospace: false,
            multiline: false,
        });
    }
    if is_composer {
        return Some(EditableTextBoxGeometry {
            target,
            outer_rect: ctrl.rect,
            inner_rect: RectF {
                x: ctrl.rect.x + 10.0,
                y: ctrl.rect.y + 7.0,
                width: (ctrl.rect.width - 20.0).max(24.0),
                height: (ctrl.rect.height - 14.0).max(18.0),
            },
            font_size: 12.0,
            monospace: false,
            multiline: true,
        });
    }
    if ctrl.label.is_empty() {
        return Some(EditableTextBoxGeometry {
            target,
            outer_rect: ctrl.rect,
            inner_rect: RectF {
                x: ctrl.rect.x + 12.0,
                y: ctrl.rect.y,
                width: (ctrl.rect.width - 24.0).max(20.0),
                height: ctrl.rect.height,
            },
            font_size: 12.5,
            monospace: true,
            multiline: false,
        });
    }
    let lbl_w = if ctrl.rect.width < 180.0 {
        (ctrl.rect.width * 0.58).max(46.0)
    } else {
        ((ctrl.label.chars().count() as f32) * 6.8 + 24.0).clamp(84.0, ctrl.rect.width * 0.44)
    };
    Some(EditableTextBoxGeometry {
        target,
        outer_rect: ctrl.rect,
        inner_rect: RectF {
            x: ctrl.rect.x + lbl_w,
            y: ctrl.rect.y,
            width: (ctrl.rect.width - lbl_w - 10.0).max(20.0),
            height: ctrl.rect.height,
        },
        font_size: 11.5,
        monospace: true,
        multiline: false,
    })
}

pub fn chat_input_text_box_geometry(layout: &EditorLayout) -> Option<EditableTextBoxGeometry> {
    if layout.chat_panel.is_none() || layout.chat_input_rect.width <= 0.0 {
        return None;
    }
    let r = layout.chat_input_rect;
    Some(EditableTextBoxGeometry {
        target: InputFocusTarget::ChatInput,
        outer_rect: r,
        inner_rect: RectF {
            x: r.x + 14.0,
            y: r.y + 10.0,
            width: (r.width - 28.0).max(40.0),
            height: (r.height - 52.0).max(24.0),
        },
        font_size: 12.5,
        monospace: false,
        multiline: true,
    })
}

/// Find the unified editable text box under client point `(px, py)` (respecting modal z-order).
pub fn find_editable_text_box_at(
    state: &EditorPilotState,
    layout: &EditorLayout,
    px: f32,
    py: f32,
) -> Option<EditableTextBoxGeometry> {
    if state.open_dropdown.is_some() {
        return None;
    }
    if let Some(ref cp) = state.color_picker {
        let g = cp.geometry(layout.width, layout.height, layout.rtl);
        if g.hex_input_rect.contains(px, py) {
            return Some(EditableTextBoxGeometry {
                target: InputFocusTarget::ColorPickerHex,
                outer_rect: g.hex_input_rect,
                inner_rect: RectF {
                    x: g.hex_input_rect.x + 8.0,
                    y: g.hex_input_rect.y,
                    width: (g.hex_input_rect.width - 16.0).max(20.0),
                    height: g.hex_input_rect.height,
                },
                font_size: 12.0,
                monospace: true,
                multiline: false,
            });
        }
        return None;
    }
    if state.dialog != ActiveDialog::None {
        for ctrl in layout.dialog_controls.iter().rev() {
            if ctrl.rect.contains(px, py) {
                if let Some(geom) = editable_text_box_geometry_for_control(ctrl) {
                    return Some(geom);
                }
            }
        }
        return None;
    }
    if state.presets_menu_open {
        for ctrl in layout.presets_controls.iter().rev() {
            if ctrl.rect.contains(px, py) {
                if let Some(geom) = editable_text_box_geometry_for_control(ctrl) {
                    return Some(geom);
                }
            }
        }
        return None;
    }
    // Toolbar popovers are drawn over the chat composer and own the click.
    let popovers = [
        layout.auto_enhance_popover_panel,
        layout.layout_popover_panel,
        layout.clip_picker_panel,
        layout.app_menu_panel,
    ];
    if popovers.into_iter().flatten().any(|panel| panel.contains(px, py)) {
        return None;
    }
    if state.mode == EditorWorkspaceMode::Media {
        if let Some(dp) = layout.media_detail_panel {
            if dp.contains(px, py) {
                for ctrl in layout.media_detail_controls.iter().rev() {
                    if ctrl.rect.contains(px, py) {
                        if let Some(geom) = editable_text_box_geometry_for_control(ctrl) {
                            return Some(geom);
                        }
                    }
                }
                return None;
            }
        }
        if layout.media_search_rect.width > 0.0 && layout.media_search_rect.contains(px, py) {
            let r = layout.media_search_rect;
            return Some(EditableTextBoxGeometry {
                target: InputFocusTarget::MediaSearch,
                outer_rect: r,
                inner_rect: RectF {
                    x: r.x + 32.0,
                    y: r.y,
                    width: (r.width - 40.0).max(24.0),
                    height: r.height,
                },
                font_size: 12.5,
                monospace: false,
                multiline: false,
            });
        }
        if layout.media_grid.visible(layout.media_vocab_rect).is_some_and(|r| r.contains(px, py)) {
            let r = layout.media_vocab_rect;
            return Some(EditableTextBoxGeometry {
                target: InputFocusTarget::SttVocabulary,
                outer_rect: r,
                inner_rect: RectF {
                    x: r.x + 12.0,
                    y: r.y,
                    width: (r.width - 24.0).max(24.0),
                    height: r.height,
                },
                font_size: 12.0,
                monospace: false,
                multiline: false,
            });
        }
    }
    if let Some(chat_g) = chat_input_text_box_geometry(layout) {
        if chat_g.outer_rect.contains(px, py)
            && !layout.chat_send_btn.contains(px, py)
            && !(layout.chat_model_pill_rect.width > 0.0
                && layout.chat_model_pill_rect.contains(px, py))
            && !(layout.chat_mode_pill_rect.width > 0.0
                && layout.chat_mode_pill_rect.contains(px, py))
        {
            return Some(chat_g);
        }
    }
    if layout.chat_panel.is_some() && layout.chat_messages_rect.contains(px, py) {
        for ctrl in layout.chat_controls.iter().rev() {
            if ctrl.rect.contains(px, py) {
                if let Some(geom) = editable_text_box_geometry_for_control(ctrl) {
                    return Some(geom);
                }
            }
        }
    }
    if state.mode == EditorWorkspaceMode::Edit
        && layout.inspector.width > 0.0
        && layout.inspector_body_rect.contains(px, py)
    {
        for ctrl in layout.inspector_controls.iter().rev() {
            if ctrl.rect.contains(px, py) {
                if let Some(geom) = editable_text_box_geometry_for_control(ctrl) {
                    return Some(geom);
                }
            }
        }
    }
    None
}

/// Find the geometry for the currently focused `InputFocusTarget` (used for Up/Down line navigation).
pub fn find_editable_text_box_for_target(
    state: &EditorPilotState,
    layout: &EditorLayout,
    target: InputFocusTarget,
) -> Option<EditableTextBoxGeometry> {
    if target == InputFocusTarget::ChatInput {
        return chat_input_text_box_geometry(layout);
    }
    if state.dialog != ActiveDialog::None {
        for ctrl in &layout.dialog_controls {
            if let Some(g) = editable_text_box_geometry_for_control(ctrl) {
                if g.target == target {
                    return Some(g);
                }
            }
        }
    }
    if layout.chat_panel.is_some() {
        for ctrl in &layout.chat_controls {
            if let Some(g) = editable_text_box_geometry_for_control(ctrl) {
                if g.target == target {
                    return Some(g);
                }
            }
        }
    }
    for ctrl in &layout.inspector_controls {
        if let Some(g) = editable_text_box_geometry_for_control(ctrl) {
            if g.target == target {
                return Some(g);
            }
        }
    }
    for ctrl in &layout.presets_controls {
        if let Some(g) = editable_text_box_geometry_for_control(ctrl) {
            if g.target == target {
                return Some(g);
            }
        }
    }
    for ctrl in &layout.media_detail_controls {
        if let Some(g) = editable_text_box_geometry_for_control(ctrl) {
            if g.target == target {
                return Some(g);
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq)]
pub enum ActiveDrag {
    TimelineScrub,
    TimelineNav {
        mode: TimelineNavDragMode,
        anchor_x: f32,
        orig_zoom: f32,
        orig_scroll_x: f32,
    },
    Slider {
        index: usize,
    },
    DialogSlider {
        index: usize,
    },
    TimelinePillMove {
        id: String,
        kind: TimelinePillKind,
        anchor_x: f32,
        anchor_y: f32,
        orig_start_sec: f64,
        orig_end_sec: f64,
    },
    TimelinePillResizeLeft {
        id: String,
        kind: TimelinePillKind,
        anchor_x: f32,
        orig_start_sec: f64,
        orig_end_sec: f64,
    },
    TimelinePillResizeRight {
        id: String,
        kind: TimelinePillKind,
        anchor_x: f32,
        orig_start_sec: f64,
        orig_end_sec: f64,
    },
    ClipReorder(crate::clip_reorder::ClipReorder),
    Level(Box<openscreen_core::level_lane::LevelDrag>),
    EditClipCrop {
        handle: CropHandleKind,
        anchor_x: f32,
        anchor_y: f32,
        orig_crop: [f32; 4],
        preview_rect: RectF,
    },
    EditClipTrim {
        handle: EditClipTrimHandle,
        track_rect: RectF,
    },
    WebcamFraming {
        handle: CropHandleKind,
        anchor_x: f32,
        anchor_y: f32,
        orig_rect: [f32; 4],
        box_rect: RectF,
    },
    ZoomFocus {
        id: String,
        viewport_rect: RectF,
    },
    PreviewAnnotation {
        id: String,
        handle: CropHandleKind,
        anchor_x: f32,
        anchor_y: f32,
        viewport_rect: RectF,
        /// The document before the gesture, for undo.
        orig_doc: Box<AxcutDocument>,
        /// The same, with the annotation moved to the box it is dragged in.
        start_doc: Box<AxcutDocument>,
    },
    PreviewWebcamPip {
        viewport_rect: RectF,
        orig_anchor: CamAnchorKind,
    },
    MediaScroll { grab_y: f32 },
    MediaCardDrag {
        asset_id: String,
        anchor_x: f32,
        anchor_y: f32,
        cur_x: f32,
        cur_y: f32,
    },
    TranscriptProseSelect {
        anchor_word_id: String,
        anchor_word_sec: f64,
        anchor_x: f32,
        anchor_y: f32,
        dragged: bool,
    },
    InlineTextSelect {
        editing_existing: bool,
    },
    TextInputSelect(EditableTextBoxGeometry),
    LayoutBoundary {
        segment_id: String,
        orig_start_sec: f64,
        orig_doc: Box<AxcutDocument>,
    },
    TimelineAudioSlip {
        id: String,
        anchor_x: f32,
        orig_offset_ms: i64,
        duration_sec: f64,
    },
    PanelResize(crate::panel_resize::PanelDrag),
    ColorPickerSv,
    ColorPickerHue,
}

pub const BG_PRESETS: &[(u32, u32, &str)] = &[
    (0xff6b5b, 0x3b82f6, "Sunset Studio"),
    (0x10b981, 0x0f766e, "Emerald Mint"),
    (0x6366f1, 0xa855f7, "Ultraviolet"),
    (0xf97316, 0xec4899, "Coral Glow"),
    (0x0ea5e9, 0x1d4ed8, "Cobalt Ocean"),
    (0x84cc16, 0x14b8a6, "Aurora Lime"),
    (0x1e293b, 0x0f172a, "Obsidian Slate"),
    (0xf43f5e, 0xfb923c, "Crimson Peach"),
];

/// Exact 16 curated gradients matching `RightPanes.tsx` `GRAD_PRESETS`.
pub const GRAD_PRESETS: &[(&str, u32, u32)] = &[
    ("linear-gradient(135deg, #eaebed, #bcc0c6)", 0xeaebed, 0xbcc0c6),
    ("linear-gradient(135deg, #3b82f6, #8b5cf6)", 0x3b82f6, 0x8b5cf6),
    ("linear-gradient(135deg, #8b5cf6, #ec4899)", 0x8b5cf6, 0xec4899),
    ("linear-gradient(135deg, #f97316, #ec4899)", 0xf97316, 0xec4899),
    ("linear-gradient(135deg, #f59e0b, #f97316)", 0xf59e0b, 0xf97316),
    ("linear-gradient(135deg, #10b981, #3b82f6)", 0x10b981, 0x3b82f6),
    ("linear-gradient(135deg, #22c55e, #10b981)", 0x22c55e, 0x10b981),
    ("linear-gradient(135deg, #6b7280, #16171d)", 0x6b7280, 0x16171d),
    ("linear-gradient(135deg, #ec4899, #ef4444)", 0xec4899, 0xef4444),
    ("linear-gradient(135deg, #3b82f6, #22c55e)", 0x3b82f6, 0x22c55e),
    ("linear-gradient(135deg, #8b5cf6, #3b82f6)", 0x8b5cf6, 0x3b82f6),
    ("linear-gradient(135deg, #f59e0b, #ef4444)", 0xf59e0b, 0xef4444),
    ("linear-gradient(135deg, #16171d, #1e293b)", 0x16171d, 0x1e293b),
    ("linear-gradient(135deg, #34d399, #3b82f6)", 0x34d399, 0x3b82f6),
    ("linear-gradient(135deg, #ef4444, #8b5cf6)", 0xef4444, 0x8b5cf6),
    ("linear-gradient(135deg, #bcc0c6, #eaebed)", 0xbcc0c6, 0xeaebed),
];

/// Exact 16 common ColorField presets (2 rows × 8 cols) matching `ColorField.tsx:22-39`.
pub const COLOR_FIELD_PRESETS: &[(&str, u32)] = &[
    ("#ffffff", 0xffffff),
    ("#bcc0c6", 0xbcc0c6),
    ("#6b7280", 0x6b7280),
    ("#16171d", 0x16171d),
    ("#0f172a", 0x0f172a),
    ("#10b981", 0x10b981),
    ("#22c55e", 0x22c55e),
    ("#3b82f6", 0x3b82f6),
    ("#0ea5e9", 0x0ea5e9),
    ("#6366f1", 0x6366f1),
    ("#8b5cf6", 0x8b5cf6),
    ("#ec4899", 0xec4899),
    ("#f43f5e", 0xf43f5e),
    ("#ef4444", 0xef4444),
    ("#f97316", 0xf97316),
    ("#f59e0b", 0xf59e0b),
];

pub fn normalize_hex_color(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let body = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if body.len() == 3 && body.chars().all(|c| c.is_ascii_hexdigit()) {
        let mut out = String::with_capacity(7);
        out.push('#');
        for ch in body.chars() {
            let lc = ch.to_ascii_lowercase();
            out.push(lc);
            out.push(lc);
        }
        Some(out)
    } else if body.len() == 6 && body.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("#{}", body.to_ascii_lowercase()))
    } else {
        None
    }
}

pub fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let norm = normalize_hex_color(hex)?;
    let n = u32::from_str_radix(&norm[1..], 16).ok()?;
    Some((((n >> 16) & 0xff) as u8, ((n >> 8) & 0xff) as u8, (n & 0xff) as u8))
}

pub fn parse_hex_u32(hex: &str) -> Option<u32> {
    let norm = normalize_hex_color(hex)?;
    u32::from_str_radix(&norm[1..], 16).ok()
}

pub fn rgb_to_hex(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

pub fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;
    let v = max;
    let s = if max <= 1e-6 { 0.0 } else { d / max };
    let h = if d <= 1e-6 {
        0.0
    } else if (max - rf).abs() <= 1e-6 {
        (((gf - bf) / d) + if gf < bf { 6.0 } else { 0.0 }) * 60.0
    } else if (max - gf).abs() <= 1e-6 {
        (((bf - rf) / d) + 2.0) * 60.0
    } else {
        (((rf - gf) / d) + 4.0) * 60.0
    };
    (h.rem_euclid(360.0), s.clamp(0.0, 1.0), v.clamp(0.0, 1.0))
}

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    (
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

/// Exact port of Legacy `src/lib/gradientBuilder.ts:10-22` (`oneColorGradient`):
/// delegates to shared SSOT `openscreen_core::style_math::one_color_gradient`.
pub fn one_color_gradient(hex: &str) -> String {
    const ANGLE_DEG: i32 = 135;
    const L_MIN: f32 = 35.0;
    const L_MAX: f32 = 85.0;
    const HUE_TURN: f32 = 18.0;
    const LIGHTNESS_STEP: f32 = 12.0;
    let _ = (ANGLE_DEG, L_MIN, L_MAX, HUE_TURN, LIGHTNESS_STEP);
    openscreen_core::style_math::one_color_gradient(hex)
}

pub fn two_stop_gradient(angle_deg: f32, stop1: &str, stop2: &str) -> String {
    let c1 = normalize_hex_color(stop1).unwrap_or_else(|| "#10b981".to_string());
    let c2 = normalize_hex_color(stop2).unwrap_or_else(|| "#0f766e".to_string());
    let deg = angle_deg.round().rem_euclid(360.0) as i32;
    format!("linear-gradient({deg}deg, {c1}, {c2})")
}

/// Parses CSS `linear-gradient(...)` angle (default `135.0`) and first/last `#rrggbb` stops
/// via shared SSOT `openscreen_core::style_math::parse_css_gradient_stops_and_angle`.
pub fn parse_css_gradient_stops_and_angle(css: &str) -> Option<(f32, u32, u32)> {
    openscreen_core::style_math::parse_css_gradient_stops_and_angle(css)
        .map(|s| (s.angle_deg, s.start_rgb, s.end_rgb))
}

/// Exact port of Legacy `gradientSeedColor` (`gradientBuilder.ts:25-28`):
/// delegates to shared SSOT `openscreen_core::style_math::gradient_seed_color`.
pub fn gradient_seed_color(wallpaper: &str) -> Option<String> {
    openscreen_core::style_math::gradient_seed_color(wallpaper)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorPickerTarget {
    BgGradient,
    BgSolid,
    CamBgGradient,
    CamBgSolid,
    AnnotationText,
    AnnotationPlate,
    AnnotationArrow,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColorPickerGeometry {
    pub panel: RectF,
    pub sv_rect: RectF,
    pub hue_rect: RectF,
    pub hex_input_rect: RectF,
    pub preset_rects: Vec<(RectF, &'static str, u32)>,
    pub mode_toggle_rect: Option<RectF>,
    pub stop1_btn_rect: Option<RectF>,
    pub stop2_btn_rect: Option<RectF>,
    pub angle_btn_rect: Option<RectF>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorPickerHitKind {
    Preset(usize),
    HexInput,
    ToggleTwoStop,
    SelectStop(u8),
    CycleAngle,
    Dismiss,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColorPickerPopoverState {
    pub target: ColorPickerTarget,
    pub anchor_rect: RectF,
    pub hue: f32,
    pub sat: f32,
    pub val: f32,
    pub hex_draft: String,
    pub two_stop_mode: bool,
    pub active_stop: u8,
    pub stop1_hex: String,
    pub stop2_hex: String,
    pub angle_deg: f32,
    pub undo_snapshot: Option<AxcutDocument>,
}

impl ColorPickerPopoverState {
    pub fn is_gradient_target(&self) -> bool {
        matches!(
            self.target,
            ColorPickerTarget::BgGradient | ColorPickerTarget::CamBgGradient
        )
    }

    pub fn current_hex(&self) -> String {
        let (r, g, b) = hsv_to_rgb(self.hue, self.sat, self.val);
        rgb_to_hex(r, g, b)
    }

    pub fn set_from_hex(&mut self, hex: &str) {
        if let Some(norm) = normalize_hex_color(hex) {
            if let Some((r, g, b)) = parse_hex_rgb(&norm) {
                let (h, s, v) = rgb_to_hsv(r, g, b);
                if s > 0.001 {
                    self.hue = h;
                }
                self.sat = s;
                self.val = v;
            }
            self.hex_draft = norm.clone();
            if self.active_stop == 1 && self.two_stop_mode {
                self.stop2_hex = norm;
            } else {
                self.stop1_hex = norm;
            }
        }
    }

    pub fn set_sv(&mut self, sat: f32, val: f32) {
        self.sat = sat.clamp(0.0, 1.0);
        self.val = val.clamp(0.0, 1.0);
        let hex = self.current_hex();
        self.hex_draft = hex.clone();
        if self.active_stop == 1 && self.two_stop_mode {
            self.stop2_hex = hex;
        } else {
            self.stop1_hex = hex;
        }
    }

    pub fn set_hue(&mut self, hue: f32) {
        self.hue = hue.clamp(0.0, 359.9);
        let hex = self.current_hex();
        self.hex_draft = hex.clone();
        if self.active_stop == 1 && self.two_stop_mode {
            self.stop2_hex = hex;
        } else {
            self.stop1_hex = hex;
        }
    }

    pub fn select_active_stop(&mut self, stop: u8) {
        self.active_stop = if stop == 1 { 1 } else { 0 };
        let hex = if self.active_stop == 1 {
            self.stop2_hex.clone()
        } else {
            self.stop1_hex.clone()
        };
        if let Some((r, g, b)) = parse_hex_rgb(&hex) {
            let (h, s, v) = rgb_to_hsv(r, g, b);
            if s > 0.001 {
                self.hue = h;
            }
            self.sat = s;
            self.val = v;
        }
        self.hex_draft = hex;
    }

    pub fn output_value(&self) -> String {
        if !self.is_gradient_target() {
            return self.current_hex();
        }
        if self.two_stop_mode {
            two_stop_gradient(self.angle_deg, &self.stop1_hex, &self.stop2_hex)
        } else {
            one_color_gradient(&self.stop1_hex)
        }
    }

    pub fn geometry(&self, win_w: f32, win_h: f32, rtl: bool) -> ColorPickerGeometry {
        let pw = 216.0_f32;
        let pad = 12.0_f32;
        let inner_w = pw - pad * 2.0; // 192px
        let sv_h = 132.0_f32;
        let hue_h = 14.0_f32;
        let hex_h = 28.0_f32;
        let swatch_h = 20.0_f32;
        let swatch_gap = 5.0_f32;
        let swatch_grid_h = swatch_h * 2.0 + swatch_gap;
        let grad_bar_h = if self.is_gradient_target() { 26.0 } else { 0.0 };
        let grad_bar_gap = if self.is_gradient_target() { 8.0 } else { 0.0 };
        let ph = pad
            + grad_bar_h
            + grad_bar_gap
            + sv_h
            + 10.0
            + hue_h
            + 10.0
            + hex_h
            + 10.0
            + swatch_grid_h
            + pad;

        let pref_x = if rtl {
            self.anchor_rect.x + self.anchor_rect.width + 10.0
        } else {
            self.anchor_rect.x - pw - 10.0
        };
        let px = safe_clamp_pos(pref_x, 12.0, (win_w - pw - 12.0).max(12.0));
        let py = safe_clamp_pos(
            self.anchor_rect.y - 18.0,
            12.0,
            (win_h - ph - 12.0).max(12.0),
        );
        let panel = RectF {
            x: px,
            y: py,
            width: pw,
            height: ph,
        };
        let mut cy = py + pad;
        let (mode_toggle_rect, stop1_btn_rect, stop2_btn_rect, angle_btn_rect) =
            if self.is_gradient_target() {
                let mode_r = RectF {
                    x: px + pad,
                    y: cy,
                    width: 66.0,
                    height: 24.0,
                };
                let (s1, s2, ang) = if self.two_stop_mode {
                    (
                        Some(RectF {
                            x: px + pad + 72.0,
                            y: cy,
                            width: 34.0,
                            height: 24.0,
                        }),
                        Some(RectF {
                            x: px + pad + 110.0,
                            y: cy,
                            width: 34.0,
                            height: 24.0,
                        }),
                        Some(RectF {
                            x: px + pad + 148.0,
                            y: cy,
                            width: 44.0,
                            height: 24.0,
                        }),
                    )
                } else {
                    (None, None, None)
                };
                cy += grad_bar_h + grad_bar_gap;
                (Some(mode_r), s1, s2, ang)
            } else {
                (None, None, None, None)
            };
        let sv_rect = RectF {
            x: px + pad,
            y: cy,
            width: inner_w,
            height: sv_h,
        };
        cy += sv_h + 10.0;
        let hue_rect = RectF {
            x: px + pad,
            y: cy,
            width: inner_w,
            height: hue_h,
        };
        cy += hue_h + 10.0;
        let hex_input_rect = RectF {
            x: px + pad,
            y: cy,
            width: inner_w,
            height: hex_h,
        };
        cy += hex_h + 10.0;
        let sw = (inner_w - swatch_gap * 7.0) / 8.0;
        let mut preset_rects = Vec::with_capacity(COLOR_FIELD_PRESETS.len());
        for (i, &(hex_s, hex_u)) in COLOR_FIELD_PRESETS.iter().enumerate() {
            let col = i % 8;
            let row = i / 8;
            preset_rects.push((
                RectF {
                    x: px + pad + (col as f32) * (sw + swatch_gap),
                    y: cy + (row as f32) * (swatch_h + swatch_gap),
                    width: sw,
                    height: swatch_h,
                },
                hex_s,
                hex_u,
            ));
        }
        ColorPickerGeometry {
            panel,
            sv_rect,
            hue_rect,
            hex_input_rect,
            preset_rects,
            mode_toggle_rect,
            stop1_btn_rect,
            stop2_btn_rect,
            angle_btn_rect,
        }
    }
}

/// Exact 16 solid colors matching `RightPanes.tsx` `COLOR_PALETTE`.
pub const COLOR_PALETTE: &[(&str, u32)] = &[
    ("#16171d", 0x16171d),
    ("#6b7280", 0x6b7280),
    ("#bcc0c6", 0xbcc0c6),
    ("#eaebed", 0xeaebed),
    ("#ffffff", 0xffffff),
    ("#10b981", 0x10b981),
    ("#0ea371", 0x0ea371),
    ("#34d399", 0x34d399),
    ("#f59e0b", 0xf59e0b),
    ("#ef4444", 0xef4444),
    ("#3b82f6", 0x3b82f6),
    ("#8b5cf6", 0x8b5cf6),
    ("#ec4899", 0xec4899),
    ("#f97316", 0xf97316),
    ("#22c55e", 0x22c55e),
    ("#1e293b", 0x1e293b),
];

pub const ASPECT_PRESETS: &[&str] = &["Auto", "16:9", "9:16", "1:1", "4:3", "4:5", "16:10", "10:16"];

pub const WHISPER_MODELS: &[&str] = &["Tiny", "Base", "Small", "Medium", "Large v3 Turbo"];
pub const TTS_PROVIDERS: &[&str] =
    &["Gemini", "ElevenLabs", "Kokoro (Local)", "Piper (Local)", "HeyGen", "fal.ai"];
pub const CAPTION_STYLES: &[&str] = &["Classic", "Bold", "Minimal", "Light"];

fn default_display_source_type() -> String {
    "display".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaDeviceOption {
    pub id: String,
    pub name: String,
    /// Optional DirectShow filter CLSID (populated for virtual cameras such as OBS Virtual Camera
    /// / NVIDIA Broadcast so `wgc-capture.exe` can fall back cleanly to DirectShow capture).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub clsid: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplaySourceOption {
    pub id: String,
    #[serde(default = "default_display_source_type")]
    pub source_type: String,
    pub label: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default)]
    pub display_id: i64,
    #[serde(default)]
    pub is_primary: bool,
}

// `StudioPresetSpec` and `STUDIO_PRESETS` are re-exported from `openscreen_app::style_types`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputFocusTarget {
    ChatInput,
    MediaSearch,
    ProjectTitle,
    AcpCustomCommand,
    AcpCustomArgs,
    SettingsTtsApiKey,
    SettingsTtsVoice,
    McpPortInput,
    SpeedMultiplier,
    AnnotationText,
    PresetNameInput,
    TranscriptWordEdit,
    TranscriptInsertText,
    InsertedClipEditText,
    SttVocabulary,
    LayoutAvatarScript,
    EditClipCropField(EditClipCropField),
    OpenProjectSearch,
    NewProjectTitle,
    ColorPickerHex,
}

pub struct EditorPilotState {
    pub doc: AxcutDocument,
    pub doc_revision: u64,
    doc_revision_fingerprint: u64,
    pub narration: crate::narration::Editor,
    pub transcript_review: crate::transcript_review::Review,
    pub(crate) transcript_projection: crate::narration::projection::Cache,
    pub history: CommandHistory,
    pub theme: ThemeMode,
    pub locale: String,
    pub locale_bundle: LocaleBundle,
    pub mode: EditorWorkspaceMode,
    pub facet: InspectorFacet,
    pub chat_open: bool,
    pub inspector_open: bool,
    pub app_menu_open: bool,
    pub presets_menu_open: bool,
    pub dialog: ActiveDialog,
    pub settings_tab: SettingsTab,
    pub whisper_model_idx: usize,
    pub auto_transcribe_import: bool,
    pub timeline_sec: f64,
    pub playing: bool,
    pub dirty: bool,
    pub mute_recording: bool,
    pub selected_id: Option<String>,
    pub allow_agent_edits: bool,
    pub acp: crate::acp_ui::AcpUiState,
    pub chat_history: Vec<ChatMessage>,
    pub chat_messages: Vec<String>,
    pub bg_tab: BgTabKind,
    pub bg_preset_idx: usize,
    pub wallpaper_value: String,
    pub custom_wallpapers: Vec<String>,
    pub wallpaper_motion: WallpaperMotionKind,
    pub bg_blur_pct: f32,
    pub padding_pct: f32,
    pub roundness_px: f32,
    pub frame_style: FrameStyleKind,
    pub frame_theme: FrameThemeKind,
    pub shadow_level: ShadowLevelKind,
    pub motion_blur_pct: f32,
    pub depth_of_field: bool,
    pub lut_preset: String,
    pub lut_custom_path: Option<String>,
    pub lut_intensity_pct: f32,
    pub aspect_ratio: String,
    pub format_follow_cursor: bool,
    pub app_menu_lang_open: bool,
    pub app_menu_lang_scroll: f32,
    pub app_menu_focus_idx: Option<usize>,
    pub help_popover_open: bool,
    pub settings_sync_help_open: bool,
    pub captions_customize_open: bool,
    pub transcript_prose_selected_ids: Vec<String>,
    pub transcript_selection_anchor_id: Option<String>,
    pub transcript_caret_on_left: bool,
    pub transcript_hovered_word_id: Option<String>,
    pub media_selected_asset_id: Option<String>,
    pub timeline_zoom: f32,
    pub timeline_scroll_x: f32,
    pub timeline_scroll_y: f32,
    pub clip_waves: openscreen_app::clip_wave::ClipWaves,
    pub cam_pip_enabled: bool,
    pub cam_corner: CamCornerKind,
    pub cam_size_pct: f32,
    pub cam_mirror: bool,
    pub cam_layout_preset: CamLayoutPreset,
    pub cam_reactive_zoom: bool,
    pub cam_shadow_level: ShadowLevelKind,
    pub cam_mask_shape: CamMaskShape,
    pub cam_roundness_pct: f32,
    pub cam_anchor: CamAnchorKind,
    pub cam_bg_mode: CamBackgroundMode,
    pub cam_keying_method: String,
    pub cam_chroma_color: String,
    pub cam_chroma_sensitivity_pct: f32,
    pub cam_blur_intensity_pct: f32,
    pub cam_custom_bg: String,
    pub cam_bg_tab: BgTabKind,
    pub cam_crop_rect: [f32; 4],
    pub cam_crop_size: f32,
    pub cam_crop_pan_x: f32,
    pub cam_crop_pan_y: f32,
    cam_crop_legacy_snapshot: (f32, f32, f32),
    pub onnx_ready: bool,
    pub output_gain_pct: f32,
    pub voice_enhance_enabled: bool,
    pub echo_cancellation_enabled: bool,
    pub mix_to_mono: bool,
    pub loudness_preset: openscreen_core::document::LoudnessPreset,
    pub aec_computing: bool,
    pub tts_provider_idx: usize,
    pub status_banner: Option<String>,
    pub cursor_visible: bool,
    pub cursor_auto_hide: bool,
    pub cursor_theme: String,
    pub cursor_size_pct: f32,
    pub cursor_smoothing: bool,
    pub cursor_click_bounce: bool,
    pub click_impact: bool,
    pub cursor_3d: bool,
    pub cursor_touch_trail: bool,
    pub cursor_motion_blur_pct: f32,
    pub transcript_subtab: TranscriptSubtab,
    pub captions_enabled: bool,
    pub caption_style_idx: usize,
    pub caption_language: String,
    pub caption_settings: openscreen_core::captions::CaptionSettings,
    pub caption_target_lang: String,
    pub selected_transcript_word_id: Option<String>,
    pub transcript_word_edit_draft: String,
    pub mcp_server_enabled: bool,
    pub mcp_status: crate::mcp_runtime::McpRuntimeStatus,
    pub mcp_port_draft: String,
    speed_draft: String,
    annotation_text_draft: String,
    annotation_text_undo_doc: Option<AxcutDocument>,
    pub mcp_show_token: bool,
    pub style_presets: Vec<crate::presets_store::StylePresetEntry>,
    pub preset_inline_mode: crate::presets_store::PresetInlineMode,
    pub preset_name_draft: String,
    pub preset_expanded_id: Option<String>,
    pub preset_confirm_delete_id: Option<String>,
    pub dialog_scroll_y: f32,
    pub clip_picker_open: bool,
    pub panel_sizes: crate::panel_resize::PanelSizes,
    pub audio_tts_expanded: bool,
    pub chat_sessions: crate::chat_store::ChatSessionStore,
    pub chat_undo_batch_doc: Option<AxcutDocument>,
    pub export_running: bool,
    pub export_last_output_path: Option<PathBuf>,
    pub rec_system_audio: bool,
    pub rec_mic: bool,
    pub rec_camera: bool,
    pub rec_editable_cursor: bool,
    pub rec_auto_zoom: bool,
    pub rec_echo_cancellation: bool,
    pub rec_hide_icons: bool,
    pub rec_keystrokes_enabled: bool,
    pub keystroke_settings: openscreen_core::keystrokes::KeystrokeOverlaySettings,
    pub selected_marker_id: Option<String>,
    pub rec_sources: Vec<DisplaySourceOption>,
    pub rec_source_idx: usize,
    pub rec_source_chosen: bool,
    pub rec_source_modal_tab: &'static str,
    pub rec_source_filter: String,
    pub rec_mic_devices: Vec<String>,
    pub rec_mic_device_ids: Vec<String>,
    pub rec_mic_device_idx: usize,
    pub rec_preferred_mic_id: Option<String>,
    pub rec_cam_devices: Vec<String>,
    pub rec_cam_device_ids: Vec<String>,
    pub rec_cam_device_clsids: Vec<String>,
    pub rec_cam_device_idx: usize,
    pub rec_preferred_cam_id: Option<String>,
    pub rec_camera_quality: String,
    pub rec_camera_preview_png: Option<Vec<u8>>,
    pub rec_camera_starting: bool,
    pub rec_countdown_sec: u8,
    pub rec_countdown_remaining: Option<u8>,
    pub rec_add_to_current_project: bool,
    pub rec_mic_level: f32,
    pub notes_window_open: bool,
    pub shortcuts: crate::shortcuts_store::ShortcutMap,
    pub capturing_shortcut: Option<crate::shortcuts_store::ShortcutActionId>,
    pub recordings_dir_override: Option<PathBuf>,
    pub projects_dir_override: Option<PathBuf>,
    pub recordings_entries: Vec<crate::recordings_store::RecordingFolderEntry>,
    pub export_format: String,
    pub export_fps: u32,
    pub export_quality: String,
    pub project_path: Option<PathBuf>,
    pub default_export_out: Option<PathBuf>,
    pub export_status_text: Option<String>,
    pub hover_point: Option<(f32, f32)>,
    pub pressed_point: Option<(f32, f32)>,
    pub active_drag: Option<ActiveDrag>,
    pub window_maximized: bool,
    pub scene_dirty: bool,
    pub wallpaper_anim_sec: f64,
    pub inspector_scroll_y: f32,
    pub chat_scroll_y: f32,
    pub media_search_query: String,
    pub media_scroll_y: f32,
    pub focused_input: Option<InputFocusTarget>,
    pub text_caret_char: usize,
    pub text_sel_anchor_char: Option<usize>,
    pub text_blink_epoch: std::time::Instant,
    pub ime: ImeCompositionState,
    // Edit Clip Modal Draft
    pub editing_clip_id: Option<String>,
    pub edit_clip_source_start_sec: f64,
    pub edit_clip_source_end_sec: f64,
    pub edit_clip_orig_dur_sec: f64,
    pub edit_clip_crop_x: f32,
    pub edit_clip_crop_y: f32,
    pub edit_clip_crop_w: f32,
    pub edit_clip_crop_h: f32,
    pub edit_clip_rotation_deg: u16,
    pub edit_clip_playhead_sec: f64,
    pub edit_clip_crop_ratio: Option<f32>,
    pub edit_clip_video_w: u32,
    pub edit_clip_video_h: u32,
    // Persisted AI / STT / TTS Settings
    /// True when a `fal.ai` key exists in vault (`openscreen.tts.fal` / `openscreen.llm.fal`)
    /// or env (`FAL_KEY` / `FAL_API_KEY`), refreshed by `refresh_credential_statuses`.
    pub fal_key_saved: bool,
    pub stt_language: String,
    pub stt_status: String,
    pub tts_voice: String,
    pub settings_tts_key_draft: String,
    pub settings_tts_key_status: Result<String, String>,
    pub migration_status: String,
    pub settings_dir: PathBuf,
    pub settings_status_line: String,
    /// In-memory timeline clipboard for `Copy` / `Paste` shortcuts (`C-3`).
    pub clipboard_region: Option<CopiedRegion>,
    /// Shared floating native dropdown / context-menu overlay (`B-1..B-12`, `D-12`).
    pub open_dropdown: Option<OpenDropdownState>,
    /// Reusable floating `216 px` ColorField / Custom Gradient popover (`#229`).
    pub color_picker: Option<ColorPickerPopoverState>,
    /// Language selected in Media Stage for regenerating clip transcripts (`B-9`).
    pub media_transcript_lang: String,
    /// Latest release download URL populated by real HTTPS `CheckForUpdates` (`D-7`).
    pub available_update_url: Option<String>,
    /// Verified local installer staged by the native V3 self-updater (never auto-installed on quit).
    pub available_update_staged_path: Option<PathBuf>,
    /// Expected SHA-256 hex digest of `available_update_staged_path` for final TOCTOU check.
    pub available_update_sha256: Option<String>,
    /// Installation channel (`nsis`, `portable`, `store`, `dev`, etc.).
    pub install_channel: openscreen_app::updater::InstallChannel,
    // Wave 0 — STT Lifecycle (`STT-1..STT-8`)
    pub stt_phase: SttPhase,
    pub stt_progress_pct: f32,
    pub stt_progress_label: String,
    pub stt_backend_label: String,
    pub stt_models_disk_bytes: u64,
    pub stt_vocabulary: String,
    // Wave 1 — Export Modal Lifecycle (`EXP-1..EXP-12`)
    pub export_phase: ExportPhase,
    pub export_current_frame: u64,
    pub export_total_frames: u64,
    pub export_elapsed_sec: f64,
    pub export_video_duration_s: f64,
    pub export_output_bytes: u64,
    pub export_error_message: Option<String>,
    pub export_cancel_pending: bool,
    pub export_gif_size: openscreen_core::export::GifSizePreset,
    pub export_gif_loop: bool,
    pub export_used_cpu_compositor: bool,
    pub successful_exports: u32,
    pub star_prompt_dismissed: bool,
    pub export_star_prompt_visible: bool,
    pub transport_clock: openscreen_core::audio_live::TransportClockMode,
    pub export_credit: bool,
    pub export_saved_with_credit: bool,
    pub export_destination: openscreen_app::sharing::ExportDestination,
    pub export_pending_destination: Option<openscreen_app::sharing::ExportDestination>,
    pub export_last_fingerprint: Option<openscreen_app::sharing::ExportRenderFingerprint>,
    pub export_last_file_stamp: Option<(u64, u128)>,
    pub share_phase: SharePhase,
    pub share_provider: Option<openscreen_app::sharing::ShareProvider>,
    pub share_uploaded_bytes: u64,
    pub share_total_bytes: u64,
    pub share_url: Option<String>,
    pub share_error_message: Option<String>,
    pub share_google_connected: bool,
    pub share_google_drive_connected: bool,
    pub share_google_youtube_connected: bool,
    pub share_oauth_missing: bool,
    pub export_copy_feedback: Option<ExportCopyFeedback>,
    pub export_copy_failed: bool,
    pub audio_silence_scanning: bool,
    // Wave 2 — Data-Safety Guards, Autosave, Open/New Project, EditClip, Shortcuts Draft, ManageRecordings
    pub pending_unsaved_action: Option<PendingUnsavedAction>,
    pub last_edit_instant: Option<std::time::Instant>,
    pub recent_project_paths: Vec<PathBuf>,
    pub open_project_entries: Vec<crate::recordings_store::OpenProjectEntry>,
    pub open_project_search: String,
    pub open_project_selected_idx: usize,
    pub open_project_confirm_delete_path: Option<PathBuf>,
    pub open_project_delete_recordings: bool,
    pub open_project_error: Option<String>,
    pub new_project_title_draft: String,
    pub edit_clip_crop_x_draft: String,
    pub edit_clip_crop_y_draft: String,
    pub edit_clip_crop_w_draft: String,
    pub edit_clip_crop_h_draft: String,
    pub edit_clip_playing: bool,
    pub shortcuts_draft: Option<crate::shortcuts_store::ShortcutMap>,
    pub shortcut_conflict_error: Option<String>,
    pub shortcut_pending_swap: Option<(
        crate::shortcuts_store::ShortcutActionId,
        crate::shortcuts_store::ShortcutActionId,
        crate::shortcuts_store::ShortcutBinding,
    )>,
    pub managed_recordings: Vec<crate::recordings_store::ManagedRecordingBundle>,
    pub managed_recordings_corrupt: Vec<String>,
    pub managed_recordings_error: Option<String>,
    pub managed_recordings_selected: std::collections::HashSet<PathBuf>,
    pub managed_recordings_confirm_delete: bool,
    // Wave 3 — Chat Streaming/Checkpoints, Captions, Presets, Settings Busy, Updates/About, Cursor SFX, Auto-Enhance
    pub chat_running: bool,
    pub chat_stream_partial: String,
    pub chat_active_steps: Vec<String>,
    pub chat_checkpoints: Vec<(usize, AxcutDocument)>,
    pub chat_confirm_revert_idx: Option<usize>,
    pub caption_translating: bool,
    pub caption_translate_error: Option<String>,
    pub preset_form_error: Option<String>,
    pub available_update_version: Option<String>,
    pub gpu_backend_label: String,
    pub cursor_click_sound: bool,
    pub cursor_click_volume_db: f32,
    pub cursor_as_arrow: Vec<String>,
    pub recorded_cursor_types: Vec<String>,
    pub has_recorded_cursor_data: bool,
    pub auto_enhance_popover_open: bool,
    pub add_audio_popover_open: bool,
    pub layout_change_popover_open: bool,
    /// The part of a level line that the next edits change alone.
    pub level_stretch: Option<openscreen_core::level_lane::LevelStretch>,
    pub media_detail_transcript_scroll_y: f32,
    pub hover_tooltip_target: Option<EditorTooltipSpec>,
    pub hover_tooltip_since: Option<std::time::Instant>,
    pub hover_tooltip_visible: bool,
    pub hover_tooltip_last_closed_at: Option<std::time::Instant>,
    // Round 15 — Atomic Inserted-Speech Clip composer & contextual inspector
    pub transcript_insert_open: bool,
    pub transcript_insert_text: String,
    pub transcript_insert_anchor_word_id: Option<String>,
    pub transcript_insert_anchor_label: String,
    pub transcript_insert_side_after: bool,
    pub transcript_insert_subtitle_only: bool,
    pub transcript_insert_provider: String,
    pub transcript_insert_voice: String,
    pub transcript_insert_busy: bool,
    pub transcript_insert_status: String,
    pub transcript_insert_error: Option<String>,
    pub transcript_insert_notice: Option<String>,
    pub selected_inserted_clip_id: Option<String>,
    pub inserted_clip_edit_text: String,
    pub inserted_clip_edit_provider: String,
    pub inserted_clip_edit_voice: String,
    pub inserted_clip_edit_subtitle_only: bool,
    pub updating_inserted_clip_id: Option<String>,
    pub inserted_clip_status: String,
    // Round 15.5 — Live ElevenLabs voice catalog (`GET /v1/voices`) & Instant Voice Cloning
    pub elevenlabs_voices: Vec<crate::settings_store::TtsVoiceOption>,
    pub elevenlabs_voices_loading: bool,
    pub elevenlabs_voices_loaded: bool,
    pub elevenlabs_voices_status: String,
    pub elevenlabs_model_id: String,
    pub voice_clone_busy: bool,
    pub voice_clone_status: String,
    // Round 17 — Live ElevenLabs key plan & permission diagnostics (`#314`)
    pub elevenlabs_key_caps: Option<crate::settings_store::ElevenLabsKeyCapabilities>,
    pub elevenlabs_key_caps_loading: bool,
    pub elevenlabs_key_caps_probed: bool,
    // Round 18 — Unified `fal.ai` voice model, PiP video model, & cached MiniMax cloned voice ID
    pub fal_voice_model: String,
    pub fal_video_model: String,
    pub fal_video_resolution: String,
    pub fal_lipsync_mode: String,
    pub fal_minimax_voice_id: Option<String>,
    // Round 22 — Single Personal Avatar Studio SSOT (`config_dir/avatar/`)
    pub avatar_profile: crate::avatar_store::AvatarProfile,
    pub avatar_capture_recording: bool,
    pub avatar_capture_elapsed_sec: f32,
    pub avatar_status_msg: String,
    pub avatar_capture_error: bool,
    pub layout_avatar_mode: u8,
    pub layout_avatar_script: String,
    pub layout_avatar_busy: bool,
    pub layout_avatar_from_script: bool,
    pub layout_avatar_step: u8,
    pub layout_avatar_total_steps: u8,
    pub layout_avatar_started: Option<std::time::Instant>,
    pub layout_avatar_progress: String,
    pub layout_avatar_error: String,
    // Round 19 — Free-caret & substring selection inside inline transcript drafts
    pub inline_caret_char: usize,
    pub inline_sel_anchor_char: Option<usize>,
    /// Live Windows OS accessibility preferences (`EnableTransparency` / `SPI_GETHIGHCONTRAST`).
    pub accessibility: AccessibilityPrefs,
}

pub use openscreen_core::region_clipboard::CopiedRegion;

/// Collect distinct non-arrow cursor types from cursor sidecars, falling back to
/// `legacyEditor.cursorTypes` when a project/fixture explicitly declares them.
pub fn doc_recorded_cursor_types(doc: &AxcutDocument) -> Vec<String> {
    let from_sidecar = openscreen_app::scene_assets::collect_recorded_cursor_types(doc);
    if !from_sidecar.is_empty() {
        return from_sidecar;
    }
    doc.legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .and_then(|m| m.get("cursorTypes"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            let mut out = Vec::new();
            for item in arr {
                if let Some(s) = item.as_str().map(|s| s.trim().to_ascii_lowercase()) {
                    if !s.is_empty() && s != "arrow" && s != "default" && !out.contains(&s) {
                        out.push(s);
                    }
                }
            }
            out
        })
        .unwrap_or_default()
}

/// Whether `doc` has recorded cursor telemetry so the Cursor inspector rail tab should be shown
/// (`cur_06`). Explicit `legacyEditor.hasCursor` overrides sidecar probing.
pub fn doc_has_recorded_cursor_data(doc: &AxcutDocument, recorded_types: &[String]) -> bool {
    if let Some(explicit) = doc
        .legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .and_then(|m| m.get("hasCursor"))
        .and_then(|v| v.as_bool())
    {
        return explicit;
    }
    if !recorded_types.is_empty() {
        return true;
    }
    for asset in &doc.assets {
        let p = std::path::Path::new(&asset.original_path);
        let mut candidates = vec![
            std::path::PathBuf::from(format!("{}.cursor.json", asset.original_path)),
            p.with_extension("cursor.json"),
        ];
        if let (Some(parent), Some(stem)) = (p.parent(), p.file_stem()) {
            candidates.push(parent.join(format!("{}.cursor.json", stem.to_string_lossy())));
        }
        for cand in candidates {
            if let Ok(raw) = std::fs::read_to_string(&cand) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                    let has_samples = val
                        .as_array()
                        .is_some_and(|a| !a.is_empty())
                        || val
                            .get("samples")
                            .and_then(|s| s.as_array())
                            .is_some_and(|a| !a.is_empty());
                    if has_samples {
                        return true;
                    }
                }
            }
        }
    }
    false
}

impl EditorPilotState {
    pub fn new(doc: AxcutDocument, theme: ThemeMode, locale: impl Into<String>) -> Self {
        let locale_str = locale.into();
        let locale_bundle = resolve_locale_bundle(None, &locale_str);
        Self::with_bundle(doc, theme, locale_bundle)
    }

    pub fn with_bundle(mut doc: AxcutDocument, theme: ThemeMode, locale_bundle: LocaleBundle) -> Self {
        pills::prepare_clip_edit(&mut doc);
        pills::rederive_region_times(&mut doc);
        let locale = locale_bundle.locale.clone();
        let welcome = locale_bundle
            .get(
                "editor.chat.emptyState",
                "Ask the AI assistant to tighten pauses, trim silences, add zooms, or generate captions.",
            )
            .to_string();
        let legacy = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
        let raw_wallpaper = legacy
            .and_then(|m| m.get("wallpaper"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let wallpaper_value = raw_wallpaper.clone().unwrap_or_else(|| {
            if let Some(grad) = legacy.and_then(|m| m.get("wallpaperGradient")) {
                if let Some(stops) = grad.get("stops").and_then(|v| v.as_array()) {
                    let s0 = stops.first().and_then(|v| v.as_str()).unwrap_or("#3b82f6");
                    let s1 = stops.get(1).and_then(|v| v.as_str()).unwrap_or("#8b5cf6");
                    return format!("linear-gradient(135deg, {s0}, {s1})");
                }
            }
            openscreen_core::scene::DEFAULT_WALLPAPER.to_string()
        });
        let bg_tab = if legacy.and_then(|m| m.get("wallpaperGradient")).is_some()
            || wallpaper_value.starts_with("linear-gradient(")
            || wallpaper_value.starts_with("radial-gradient(")
            || wallpaper_value.starts_with("conic-gradient(")
        {
            BgTabKind::Gradient
        } else if wallpaper_value.starts_with('#') {
            BgTabKind::Color
        } else {
            BgTabKind::Image
        };
        let mut custom_wallpapers = Vec::new();
        if bg_tab == BgTabKind::Image
            && !wallpaper_value.starts_with("/wallpapers/")
            && !wallpaper_value.starts_with("wallpapers/")
        {
            custom_wallpapers.push(wallpaper_value.clone());
        }
        let wallpaper_motion = match legacy.and_then(|m| m.get("wallpaperMotion")).and_then(|v| v.as_str()) {
            Some("drift") => WallpaperMotionKind::Drift,
            Some("aurora") => WallpaperMotionKind::Aurora,
            Some("waves") => WallpaperMotionKind::Waves,
            _ => WallpaperMotionKind::None,
        };
        let bg_blur_pct = legacy
            .and_then(|m| m.get("backgroundBlur"))
            .and_then(|v| v.as_f64())
            .map(|b| (b * 100.0).round().clamp(0.0, 100.0) as f32)
            .unwrap_or(0.0);
        let padding_pct = legacy
            .and_then(|m| m.get("padding"))
            .and_then(|v| v.as_f64())
            .map(|p| p.clamp(0.0, 100.0) as f32)
            .unwrap_or(50.0);
        let roundness_px = legacy
            .and_then(|m| m.get("borderRadius"))
            .and_then(|v| v.as_f64())
            .map(|r| r.clamp(0.0, 48.0) as f32)
            .unwrap_or(12.0);
        let shadow_level = legacy
            .and_then(|m| m.get("shadowIntensity"))
            .and_then(|v| v.as_f64())
            .map(ShadowLevelKind::from_intensity)
            .unwrap_or(ShadowLevelKind::Medium);
        let frame_style = match legacy.and_then(|m| m.get("frame")).and_then(|v| v.as_str()) {
            Some("window") | Some("browser") | Some("window-light") | Some("window-dark") => {
                FrameStyleKind::Window
            }
            Some("monitor") | Some("screen") => FrameStyleKind::Browser,
            Some("laptop") => FrameStyleKind::Laptop,
            Some("phone") => FrameStyleKind::Phone,
            _ => FrameStyleKind::None,
        };
        let frame_theme = match legacy.and_then(|m| m.get("frameTheme")).and_then(|v| v.as_str()) {
            Some("light") => FrameThemeKind::Light,
            _ => FrameThemeKind::Dark,
        };
        let motion_blur_pct = legacy
            .and_then(|m| m.get("motionBlurAmount"))
            .and_then(|v| v.as_f64())
            .map(|m| (m * 100.0).clamp(0.0, 100.0) as f32)
            .unwrap_or(0.0);
        let depth_of_field = legacy
            .and_then(|m| m.get("depthOfField"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let init_lut = openscreen_core::lut::read_color_lut_settings(legacy, doc.color_lut.as_ref());
        let lut_preset = init_lut
            .as_ref()
            .map(openscreen_core::lut::ColorLutSettings::canonical_preset_id)
            .unwrap_or_else(|| openscreen_core::lut::LUT_PRESET_NONE.to_owned());
        let lut_custom_path = init_lut
            .as_ref()
            .and_then(|c| c.resolved_custom_path().map(ToOwned::to_owned));
        let lut_intensity_pct = init_lut
            .as_ref()
            .map(|c| (c.effective_intensity() * 100.0).clamp(0.0, 100.0))
            .unwrap_or(100.0);
        let aspect_ratio = match legacy.and_then(|m| m.get("aspectRatio")).and_then(|v| v.as_str()) {
            Some("auto") | Some("Auto") | None => "Auto".to_string(),
            Some(other) => other.to_string(),
        };
        let format_follow_cursor = legacy
            .and_then(|m| m.get("formatFollowCursor"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let mute_recording = legacy
            .and_then(|m| m.get("recordingMuted"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let cursor_visible = legacy
            .and_then(|m| m.get("cursorShow"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let cursor_auto_hide = legacy
            .and_then(|m| m.get("cursorAutoHide"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let cursor_theme = legacy
            .and_then(|m| m.get("cursorTheme"))
            .and_then(|v| v.as_str())
            .unwrap_or("default")
            .to_string();
        let cursor_3d = legacy
            .and_then(|m| m.get("cursorModel3d").or_else(|| m.get("cursor3d")))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let cursor_touch_trail = legacy
            .and_then(|m| m.get("cursorTouchTrail"))
            .or_else(|| {
                legacy
                    .and_then(|m| m.get("cursor"))
                    .and_then(|v| v.as_object())
                    .and_then(|c| c.get("touchTrail"))
            })
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let click_impact = legacy
            .and_then(|m| m.get("cursorClickImpact"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let cursor_click_sound = legacy
            .and_then(|m| m.get("cursorClickSound"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let cursor_click_volume_db = legacy
            .and_then(|m| m.get("cursorClickSoundGainDb"))
            .and_then(|v| v.as_f64())
            .map(|v| (v as f32).clamp(-24.0, 0.0))
            .unwrap_or(0.0);
        let cursor_as_arrow: Vec<String> = legacy
            .and_then(|m| m.get("cursorAsArrow"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_ascii_lowercase()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let recorded_cursor_types = doc_recorded_cursor_types(&doc);
        let has_recorded_cursor_data = doc_has_recorded_cursor_data(&doc, &recorded_cursor_types);
        let cursor_motion_blur_pct = legacy
            .and_then(|m| m.get("cursorMotionBlur"))
            .and_then(|v| v.as_f64())
            .map(|b| (b * 100.0).clamp(0.0, 100.0) as f32)
            .unwrap_or(30.0);
        let cursor_smoothing = legacy_bool_or_positive(legacy, "cursorSmoothing", true);
        let cursor_click_bounce = legacy_bool_or_positive(legacy, "cursorClickBounce", true);
        let output_gain_pct = legacy
            .and_then(|m| m.get("audioGainDb").or_else(|| m.get("outputGainDb")))
            .and_then(|v| v.as_f64())
            .map(|db| output_gain_db_to_pct(db as f32))
            .unwrap_or(100.0);
        let cam_mirror = legacy
            .and_then(|m| m.get("webcamMirrored").or_else(|| m.get("webcamMirror")))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let cam_layout_preset = legacy
            .and_then(|m| m.get("webcamLayoutPreset"))
            .and_then(|v| v.as_str())
            .map(CamLayoutPreset::from_key)
            .unwrap_or_else(|| {
                if legacy.and_then(|m| m.get("showWebcam")).and_then(|v| v.as_bool()) == Some(false)
                {
                    CamLayoutPreset::NoWebcam
                } else {
                    CamLayoutPreset::PictureInPicture
                }
            });
        let cam_pip_enabled = cam_layout_preset != CamLayoutPreset::NoWebcam;
        let cam_reactive_zoom = legacy
            .and_then(|m| m.get("webcamReactiveZoom"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let cam_mask_shape = match legacy.and_then(|m| m.get("webcamMaskShape")).and_then(|v| v.as_str()) {
            Some("rectangle") => CamMaskShape::Rectangle,
            _ => CamMaskShape::Square,
        };
        let cam_roundness_pct = legacy
            .and_then(|m| m.get("webcamRoundness"))
            .and_then(|v| v.as_f64())
            .map(|r| (r * 100.0).clamp(0.0, 100.0) as f32)
            .unwrap_or(if cam_mask_shape == CamMaskShape::Square { 70.0 } else { 40.0 });
        let cam_size_pct = legacy
            .and_then(|m| m.get("webcamSizePreset"))
            .and_then(|v| v.as_f64())
            .map(|s| (s as f32).clamp(12.0, 50.0))
            .unwrap_or(40.0);
        let cam_anchor = legacy
            .and_then(|m| m.get("webcamAnchor"))
            .and_then(|v| v.as_str())
            .map(CamAnchorKind::from_key)
            .unwrap_or(CamAnchorKind::BottomRight);
        let cam_corner = match cam_anchor {
            CamAnchorKind::TopLeft | CamAnchorKind::Top | CamAnchorKind::Left => CamCornerKind::TopLeft,
            CamAnchorKind::TopRight | CamAnchorKind::Right => CamCornerKind::TopRight,
            CamAnchorKind::BottomLeft | CamAnchorKind::Bottom => CamCornerKind::BottomLeft,
            CamAnchorKind::BottomRight => CamCornerKind::BottomRight,
        };
        let cam_shadow_level = legacy
            .and_then(|m| m.get("webcamShadowIntensity"))
            .and_then(|v| v.as_f64())
            .map(ShadowLevelKind::from_intensity)
            .unwrap_or(ShadowLevelKind::Medium);
        let raw_bg_mode = legacy
            .and_then(|m| m.get("webcamBackgroundMode"))
            .and_then(|v| v.as_str());
        let cam_bg_mode = match raw_bg_mode {
            Some("chromakey") => CamBackgroundMode::Transparent,
            Some(k) => CamBackgroundMode::from_key(k),
            None => CamBackgroundMode::None,
        };
        let cam_keying_method = match legacy
            .and_then(|m| m.get("webcamKeyingMethod"))
            .and_then(|v| v.as_str())
        {
            Some("chromakey") => "chromakey".to_string(),
            Some("ai") => "ai".to_string(),
            _ if raw_bg_mode == Some("chromakey") => "chromakey".to_string(),
            _ => "ai".to_string(),
        };
        let cam_chroma_color = legacy
            .and_then(|m| m.get("webcamChromaKeyColor"))
            .and_then(|v| v.as_str())
            .filter(|s| s.len() == 7 && s.starts_with('#'))
            .unwrap_or("#00FF00")
            .to_string();
        let cam_chroma_sensitivity_pct = legacy
            .and_then(|m| m.get("webcamChromaKeySimilarity"))
            .and_then(|v| v.as_f64())
            .map(|s| (s * 100.0).clamp(0.0, 100.0) as f32)
            .unwrap_or(40.0);
        let cam_blur_intensity_pct = legacy
            .and_then(|m| m.get("webcamBlurIntensity"))
            .and_then(|v| v.as_f64())
            .map(|b| (b * 100.0).clamp(0.0, 100.0) as f32)
            .unwrap_or(50.0);
        let cam_custom_bg = legacy
            .and_then(|m| m.get("webcamWallpaper"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| "#10b981".to_string());
        let cam_bg_tab = if cam_custom_bg.trim().starts_with("linear-gradient(") {
            BgTabKind::Gradient
        } else if cam_custom_bg.trim().starts_with('#') || cam_custom_bg.trim().is_empty() {
            BgTabKind::Color
        } else {
            BgTabKind::Image
        };
        let cam_crop_rect = parse_legacy_webcam_crop_rect(legacy);
        let (cam_crop_size, cam_crop_pan_x, cam_crop_pan_y) =
            legacy_framing_from_crop_rect(cam_crop_rect);
        let cam_crop_legacy_snapshot = (cam_crop_size, cam_crop_pan_x, cam_crop_pan_y);
        let onnx_ready = crate::settings_store::onnx_segmentation_ready();
        let mut caption_settings = openscreen_core::captions::read_caption_settings(&doc);
        if legacy.is_none_or(|m| m.get("captions").is_none() && m.get("captionSettings").is_none()) {
            caption_settings.enabled = false;
        }
        let caption_style_idx = caption_settings
            .active_style_id()
            .and_then(|id| {
                openscreen_core::captions::CAPTION_STYLE_NAMES
                    .iter()
                    .position(|s| *s == id)
            })
            .unwrap_or(0);
        let settings_dir = crate::settings_store::default_app_config_dir();
        let style_presets = crate::presets_store::StylePresetStore::new(&settings_dir).list();
        let chat_sessions = crate::chat_store::ChatSessionStore::load(&settings_dir, &doc.project.id);
        let initial_rec_add_to_project = !doc.timeline.clips.is_empty();
        let voice_enhance_enabled = legacy
            .and_then(|m| m.get("voiceEnhance"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let echo_cancellation_enabled = legacy
            .and_then(|m| m.get("echoCancellation"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let mix_to_mono = doc.mix_to_mono();
        let loudness_preset = doc.loudness_preset();
        let cursor_size_pct = legacy
            .and_then(|m| m.get("cursorSize"))
            .and_then(|v| v.as_f64())
            .map(|c| ((c as f32) * 50.0).clamp(25.0, 300.0))
            .unwrap_or(180.0);
        let legacy_stt_vocab = legacy
            .and_then(|m| m.get("sttVocabulary"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let doc_revision_fingerprint = Self::compute_doc_fingerprint(&doc);
        Self {
            doc,
            doc_revision: 1,
            doc_revision_fingerprint,
            history: CommandHistory::default(),
            theme,
            locale,
            locale_bundle,
            mode: EditorWorkspaceMode::Edit,
            facet: InspectorFacet::Effects,
            chat_open: false,
            inspector_open: true,
            app_menu_open: false,
            presets_menu_open: false,
            dialog: ActiveDialog::None,
            settings_tab: SettingsTab::Llm,
            whisper_model_idx: 1,
            auto_transcribe_import: false,
            timeline_sec: 0.0,
            playing: false,
            dirty: false,
            mute_recording,
            selected_id: None,
            allow_agent_edits: true,
            acp: crate::acp_ui::AcpUiState::default(),
            chat_history: Vec::new(),
            chat_messages: vec![welcome],
            bg_tab,
            bg_preset_idx: 0,
            wallpaper_value,
            custom_wallpapers,
            wallpaper_motion,
            bg_blur_pct,
            padding_pct,
            roundness_px,
            frame_style,
            frame_theme,
            shadow_level,
            motion_blur_pct,
            depth_of_field,
            lut_preset,
            lut_custom_path,
            lut_intensity_pct,
            aspect_ratio,
            format_follow_cursor,
            app_menu_lang_open: false,
            app_menu_lang_scroll: 0.0,
            app_menu_focus_idx: None,
            help_popover_open: false,
            settings_sync_help_open: false,
            captions_customize_open: false,
            transcript_prose_selected_ids: Vec::new(),
            narration: Default::default(),
            transcript_review: Default::default(),
            transcript_projection: Default::default(),
            transcript_selection_anchor_id: None,
            transcript_caret_on_left: false,
            transcript_hovered_word_id: None,
            media_selected_asset_id: None,
            timeline_zoom: 1.0,
            timeline_scroll_x: 0.0,
            timeline_scroll_y: 0.0,
            clip_waves: openscreen_app::clip_wave::ClipWaves::with_added_sounds(),
            cam_pip_enabled,
            cam_corner,
            cam_size_pct,
            cam_mirror,
            cam_layout_preset,
            cam_reactive_zoom,
            cam_shadow_level,
            cam_mask_shape,
            cam_roundness_pct,
            cam_anchor,
            cam_bg_mode,
            cam_keying_method,
            cam_chroma_color,
            cam_chroma_sensitivity_pct,
            cam_blur_intensity_pct,
            cam_custom_bg,
            cam_bg_tab,
            cam_crop_rect,
            cam_crop_size,
            cam_crop_pan_x,
            cam_crop_pan_y,
            cam_crop_legacy_snapshot,
            onnx_ready,
            output_gain_pct,
            voice_enhance_enabled,
            echo_cancellation_enabled,
            mix_to_mono,
            loudness_preset,
            aec_computing: false,
            tts_provider_idx: crate::settings_store::default_tts_provider_index(),
            status_banner: None,
            cursor_visible,
            cursor_auto_hide,
            cursor_theme,
            cursor_size_pct,
            cursor_smoothing,
            cursor_click_bounce,
            click_impact,
            cursor_3d,
            cursor_touch_trail,
            cursor_motion_blur_pct,
            transcript_subtab: TranscriptSubtab::Transcript,
            captions_enabled: caption_settings.enabled,
            caption_style_idx,
            caption_language: caption_settings
                .language
                .clone()
                .unwrap_or_else(|| "Original".into()),
            caption_settings,
            caption_target_lang: "fr".into(),
            selected_transcript_word_id: None,
            transcript_word_edit_draft: String::new(),
            mcp_server_enabled: false,
            mcp_status: crate::mcp_runtime::McpRuntimeStatus::default(),
            mcp_port_draft: openscreen_core::secrets::DEFAULT_MCP_PORT.to_string(),
            speed_draft: String::new(),
            annotation_text_draft: String::new(),
            annotation_text_undo_doc: None,
            mcp_show_token: false,
            style_presets,
            preset_inline_mode: crate::presets_store::PresetInlineMode::Idle,
            preset_name_draft: String::new(),
            preset_expanded_id: None,
            preset_confirm_delete_id: None,
            dialog_scroll_y: 0.0,
            clip_picker_open: false,
            panel_sizes: Default::default(),
            audio_tts_expanded: false,
            chat_sessions,
            chat_undo_batch_doc: None,
            export_running: false,
            export_last_output_path: None,
            rec_system_audio: false,
            rec_mic: false,
            rec_camera: false,
            rec_editable_cursor: true,
            rec_auto_zoom: true,
            rec_echo_cancellation: false,
            rec_hide_icons: false,
            rec_keystrokes_enabled: false,
            keystroke_settings: openscreen_core::keystrokes::KeystrokeOverlaySettings::default(),
            selected_marker_id: None,
            rec_sources: Vec::new(),
            rec_source_idx: 0,
            rec_source_chosen: false,
            rec_source_modal_tab: "screens",
            rec_source_filter: "display".into(),
            rec_mic_devices: Vec::new(),
            rec_mic_device_ids: Vec::new(),
            rec_mic_device_idx: 0,
            rec_preferred_mic_id: None,
            rec_cam_devices: Vec::new(),
            rec_cam_device_ids: Vec::new(),
            rec_cam_device_clsids: Vec::new(),
            rec_cam_device_idx: 0,
            rec_preferred_cam_id: None,
            rec_camera_quality: "2160p".into(),
            rec_camera_preview_png: None,
            rec_camera_starting: false,
            rec_countdown_sec: 0,
            rec_countdown_remaining: None,
            rec_add_to_current_project: initial_rec_add_to_project,
            rec_mic_level: 0.0,
            notes_window_open: false,
            shortcuts: crate::shortcuts_store::ShortcutMap::default_bindings(),
            capturing_shortcut: None,
            recordings_dir_override: None,
            projects_dir_override: None,
            recordings_entries: Vec::new(),
            export_format: "mp4".into(),
            export_fps: 60,
            export_quality: "1080p".into(),
            project_path: None,
            default_export_out: None,
            export_status_text: None,
            hover_point: None,
            pressed_point: None,
            active_drag: None,
            window_maximized: false,
            scene_dirty: true,
            wallpaper_anim_sec: 0.0,
            inspector_scroll_y: 0.0,
            chat_scroll_y: 0.0,
            media_search_query: String::new(),
            media_scroll_y: 0.0,
            focused_input: None,
            text_caret_char: 0,
            text_sel_anchor_char: None,
            text_blink_epoch: std::time::Instant::now(),
            ime: ImeCompositionState::default(),
            editing_clip_id: None,
            edit_clip_source_start_sec: 0.0,
            edit_clip_source_end_sec: 1.0,
            edit_clip_orig_dur_sec: 1.0,
            edit_clip_crop_x: 0.0,
            edit_clip_crop_y: 0.0,
            edit_clip_crop_w: 1.0,
            edit_clip_crop_h: 1.0,
            edit_clip_rotation_deg: 0,
            edit_clip_playhead_sec: 0.0,
            edit_clip_crop_ratio: None,
            edit_clip_video_w: 1920,
            edit_clip_video_h: 1080,
            fal_key_saved: false,
            stt_language: "auto".into(),
            stt_status: "Not checked".into(),
            tts_voice: crate::settings_store::AUTO_CLONE_VOICE_ID.into(),
            settings_tts_key_draft: String::new(),
            settings_tts_key_status: Err("Not set".into()),
            migration_status: "Ready".into(),
            settings_dir,
            settings_status_line: String::new(),
            clipboard_region: None,
            open_dropdown: None,
            color_picker: None,
            media_transcript_lang: "auto".into(),
            available_update_url: None,
            available_update_staged_path: None,
            available_update_sha256: None,
            install_channel: openscreen_app::updater::probe_install_channel(),
            stt_phase: SttPhase::Idle,
            stt_progress_pct: 0.0,
            stt_progress_label: String::new(),
            stt_backend_label: String::new(),
            stt_models_disk_bytes: 0,
            stt_vocabulary: legacy_stt_vocab,
            export_phase: ExportPhase::Idle,
            export_current_frame: 0,
            export_total_frames: 0,
            export_elapsed_sec: 0.0,
            export_video_duration_s: 0.0,
            export_output_bytes: 0,
            export_error_message: None,
            export_cancel_pending: false,
            export_gif_size: openscreen_core::export::GifSizePreset::Medium,
            export_gif_loop: true,
            export_used_cpu_compositor: false,
            successful_exports: 0,
            star_prompt_dismissed: false,
            export_star_prompt_visible: false,
            transport_clock: openscreen_core::audio_live::TransportClockMode::Timeline,
            export_credit: false,
            export_saved_with_credit: false,
            export_destination: openscreen_app::sharing::ExportDestination::LocalFile,
            export_pending_destination: None,
            export_last_fingerprint: None,
            export_last_file_stamp: None,
            share_phase: SharePhase::Idle,
            share_provider: None,
            share_uploaded_bytes: 0,
            share_total_bytes: 0,
            share_url: None,
            share_error_message: None,
            share_google_connected: false,
            share_google_drive_connected: false,
            share_google_youtube_connected: false,
            share_oauth_missing: false,
            export_copy_feedback: None,
            export_copy_failed: false,
            audio_silence_scanning: false,
            pending_unsaved_action: None,
            last_edit_instant: None,
            recent_project_paths: Vec::new(),
            open_project_entries: Vec::new(),
            open_project_search: String::new(),
            open_project_selected_idx: 0,
            open_project_confirm_delete_path: None,
            open_project_delete_recordings: false,
            open_project_error: None,
            new_project_title_draft: String::new(),
            edit_clip_crop_x_draft: "0".into(),
            edit_clip_crop_y_draft: "0".into(),
            edit_clip_crop_w_draft: "1920".into(),
            edit_clip_crop_h_draft: "1080".into(),
            edit_clip_playing: false,
            shortcuts_draft: None,
            shortcut_conflict_error: None,
            shortcut_pending_swap: None,
            managed_recordings: Vec::new(),
            managed_recordings_corrupt: Vec::new(),
            managed_recordings_error: None,
            managed_recordings_selected: std::collections::HashSet::new(),
            managed_recordings_confirm_delete: false,
            chat_running: false,
            chat_stream_partial: String::new(),
            chat_active_steps: Vec::new(),
            chat_checkpoints: Vec::new(),
            chat_confirm_revert_idx: None,
            caption_translating: false,
            caption_translate_error: None,
            preset_form_error: None,
            available_update_version: None,
            gpu_backend_label: "Direct3D 11 Hardware".into(),
            cursor_click_sound,
            cursor_click_volume_db,
            cursor_as_arrow,
            recorded_cursor_types,
            has_recorded_cursor_data,
            auto_enhance_popover_open: false,
            add_audio_popover_open: false,
            layout_change_popover_open: false,
            level_stretch: None,
            media_detail_transcript_scroll_y: 0.0,
            hover_tooltip_target: None,
            hover_tooltip_since: None,
            hover_tooltip_visible: false,
            hover_tooltip_last_closed_at: None,
            transcript_insert_open: false,
            transcript_insert_text: String::new(),
            transcript_insert_anchor_word_id: None,
            transcript_insert_anchor_label: String::new(),
            transcript_insert_side_after: true,
            transcript_insert_subtitle_only: false,
            transcript_insert_provider: crate::settings_store::DEFAULT_TTS_PROVIDER_ID.into(),
            transcript_insert_voice: crate::settings_store::AUTO_CLONE_VOICE_ID.into(),
            transcript_insert_busy: false,
            transcript_insert_status: String::new(),
            transcript_insert_error: None,
            transcript_insert_notice: None,
            selected_inserted_clip_id: None,
            inserted_clip_edit_text: String::new(),
            inserted_clip_edit_provider: crate::settings_store::DEFAULT_TTS_PROVIDER_ID.into(),
            inserted_clip_edit_voice: crate::settings_store::AUTO_CLONE_VOICE_ID.into(),
            inserted_clip_edit_subtitle_only: false,
            updating_inserted_clip_id: None,
            inserted_clip_status: String::new(),
            elevenlabs_voices: Vec::new(),
            elevenlabs_voices_loading: false,
            elevenlabs_voices_loaded: false,
            elevenlabs_voices_status: String::new(),
            elevenlabs_model_id: crate::settings_store::DEFAULT_ELEVENLABS_TTS_MODEL_ID.into(),
            voice_clone_busy: false,
            voice_clone_status: String::new(),
            elevenlabs_key_caps: None,
            elevenlabs_key_caps_loading: false,
            elevenlabs_key_caps_probed: false,
            fal_voice_model: crate::settings_store::DEFAULT_FAL_VOICE_MODEL_ID.into(),
            fal_video_model: crate::settings_store::DEFAULT_FAL_VIDEO_MODEL_ID.into(),
            fal_video_resolution: crate::settings_store::DEFAULT_FAL_VIDEO_RESOLUTION.into(),
            fal_lipsync_mode: crate::settings_store::DEFAULT_FAL_LIPSYNC_MODE.into(),
            fal_minimax_voice_id: None,
            avatar_profile: crate::avatar_store::AvatarProfile::default(),
            avatar_capture_recording: false,
            avatar_capture_elapsed_sec: 0.0,
            avatar_status_msg: String::new(),
            avatar_capture_error: false,
            layout_avatar_mode: 0,
            layout_avatar_script: String::new(),
            layout_avatar_busy: false,
            layout_avatar_from_script: false,
            layout_avatar_step: 0,
            layout_avatar_total_steps: 4,
            layout_avatar_started: None,
            layout_avatar_progress: String::new(),
            layout_avatar_error: String::new(),
            inline_caret_char: 0,
            inline_sel_anchor_char: None,
            accessibility: AccessibilityPrefs::default(),
        }
    }

    /// Parse structured backend avatar progress strings like `"[3/5] Uploading portrait…"` into
    /// `(Some((3, 5)), "Uploading portrait…")`.
    pub fn parse_avatar_gen_stage(msg: &str) -> (Option<(u8, u8)>, &str) {
        let trimmed = msg.trim();
        if let Some(rest) = trimmed.strip_prefix('[') {
            if let Some((tag, tail)) = rest.split_once(']') {
                if let Some((a, b)) = tag.split_once('/') {
                    if let (Ok(step), Ok(total)) = (a.trim().parse::<u8>(), b.trim().parse::<u8>()) {
                        if step >= 1 && total >= step {
                            return (Some((step, total)), tail.trim());
                        }
                    }
                }
            }
        }
        (None, trimmed)
    }

    fn camera_clip(&self) -> Option<&openscreen_core::document::AxcutClip> {
        let clips = &self.doc.timeline.clips;
        self.selected_id.as_ref().and_then(|id| clips.iter().find(|c| &c.id == id))
            .or_else(|| clips.iter().find(|c| self.timeline_sec >= c.timeline_start_sec
                && self.timeline_sec < c.timeline_end_sec))
            .or_else(|| clips.last())
    }

    pub fn active_camera_asset_index(&self) -> Option<usize> {
        let clip_asset_id = self.camera_clip().map(|c| c.asset_id.as_str());
        if let Some(aid) = clip_asset_id {
            if let Some(idx) = self.doc.assets.iter().position(|a| a.id == aid) {
                return Some(idx);
            }
        }
        self.doc.assets.iter().position(|a| a.camera_track.is_some())
    }

    /// Project-cached Qwen3-TTS `.safetensors` speaker embedding URL (`doc.legacy_editor["falQwenSpeakerEmbeddingUrl"]`).
    pub fn cached_fal_qwen_embedding_url(&self) -> Option<String> {
        self.doc
            .legacy_editor
            .as_ref()
            .and_then(|v| v.get("falQwenSpeakerEmbeddingUrl"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    }

    pub fn set_cached_fal_qwen_embedding_url(&mut self, url: Option<&str>) {
        match url.map(str::trim).filter(|s| !s.is_empty()) {
            Some(u) => {
                set_legacy_editor_field(
                    &mut self.doc,
                    "falQwenSpeakerEmbeddingUrl",
                    serde_json::json!(u),
                );
                self.dirty = true;
            }
            None => {
                if let Some(obj) = self
                    .doc
                    .legacy_editor
                    .as_mut()
                    .and_then(serde_json::Value::as_object_mut)
                {
                    if obj.remove("falQwenSpeakerEmbeddingUrl").is_some() {
                        self.dirty = true;
                    }
                }
            }
        }
    }

    /// Project-cached Chatterbox uploaded reference audio URL (`doc.legacy_editor["falChatterboxRefAudioUrl"]`).
    pub fn cached_fal_chatterbox_ref_url(&self) -> Option<String> {
        self.doc
            .legacy_editor
            .as_ref()
            .and_then(|v| v.get("falChatterboxRefAudioUrl"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    }

    pub fn set_cached_fal_chatterbox_ref_url(&mut self, url: Option<&str>) {
        match url.map(str::trim).filter(|s| !s.is_empty()) {
            Some(u) => {
                set_legacy_editor_field(
                    &mut self.doc,
                    "falChatterboxRefAudioUrl",
                    serde_json::json!(u),
                );
                self.dirty = true;
            }
            None => {
                if let Some(obj) = self
                    .doc
                    .legacy_editor
                    .as_mut()
                    .and_then(serde_json::Value::as_object_mut)
                {
                    if obj.remove("falChatterboxRefAudioUrl").is_some() {
                        self.dirty = true;
                    }
                }
            }
        }
    }

    /// Whether any user-level (`fal_minimax_voice_id`) or project-level cloned voice cache exists.
    pub fn has_any_cached_fal_voice_clone(&self) -> bool {
        self.fal_minimax_voice_id
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
            || self.cached_fal_qwen_embedding_url().is_some()
            || self.cached_fal_chatterbox_ref_url().is_some()
            || self.cached_auto_cloned_voice_id().is_some()
    }

    /// Project-cached ElevenLabs voice ID created by transparent Auto-Clone (`doc.legacy_editor["autoClonedVoiceId"]`).
    pub fn cached_auto_cloned_voice_id(&self) -> Option<String> {
        self.doc
            .legacy_editor
            .as_ref()
            .and_then(|v| v.get("autoClonedVoiceId"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    }

    pub fn set_cached_auto_cloned_voice_id(&mut self, voice_id: Option<&str>) {
        match voice_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => {
                set_legacy_editor_field(&mut self.doc, "autoClonedVoiceId", serde_json::json!(id));
                self.dirty = true;
            }
            None => {
                if let Some(obj) = self
                    .doc
                    .legacy_editor
                    .as_mut()
                    .and_then(serde_json::Value::as_object_mut)
                {
                    if obj.remove("autoClonedVoiceId").is_some() {
                        self.dirty = true;
                    }
                }
            }
        }
    }

    /// Live ElevenLabs voices when fetched, falling back cleanly to curated provider defaults.
    pub fn voices_for_provider(&self, provider_id: &str) -> Vec<crate::settings_store::TtsVoiceOption> {
        if provider_id == "elevenlabs" && !self.elevenlabs_voices.is_empty() {
            return self.elevenlabs_voices.clone();
        }
        crate::settings_store::voices_for_tts_provider(provider_id)
            .iter()
            .map(|&(id, name)| crate::settings_store::TtsVoiceOption {
                voice_id: id.to_owned(),
                name: name.to_owned(),
                category: "premade".into(),
                badge: None,
            })
            .collect()
    }

    /// Voice options for the Transcript Insertion Card: prepends `"Auto-clone from recording"`
    /// at index 0 for ElevenLabs ahead of real account voices from `GET /v1/voices`.
    pub fn insert_card_voices_for_provider(
        &self,
        provider_id: &str,
    ) -> Vec<crate::settings_store::TtsVoiceOption> {
        let mut list = Vec::new();
        if provider_id == "elevenlabs" {
            let cached = self.cached_auto_cloned_voice_id().is_some();
            list.push(crate::settings_store::TtsVoiceOption {
                voice_id: crate::settings_store::AUTO_CLONE_VOICE_ID.to_owned(),
                name: "Auto-clone from recording".to_owned(),
                category: "auto".into(),
                badge: Some(if cached { "Cached" } else { "Auto" }.into()),
            });
        }
        list.extend(self.voices_for_provider(provider_id));
        list
    }

    pub fn voice_display_label(&self, provider_id: &str, voice_id: &str) -> String {
        if voice_id == crate::settings_store::AUTO_CLONE_VOICE_ID {
            return if self.cached_auto_cloned_voice_id().is_some() {
                "Auto-clone (Cached)".to_owned()
            } else {
                "Auto-clone from recording".to_owned()
            };
        }
        let voices = self.voices_for_provider(provider_id);
        if let Some(found) = voices.iter().find(|v| v.voice_id == voice_id) {
            return found.display_label();
        }
        if voice_id.trim().is_empty() {
            let def_id = crate::settings_store::default_voice_for_tts_provider(provider_id);
            if let Some(found) = voices.iter().find(|v| v.voice_id == def_id) {
                return found.display_label();
            }
            def_id.to_owned()
        } else {
            voice_id.to_owned()
        }
    }

    /// Apply freshly fetched ElevenLabs account voices (sorted personal/cloned first).
    /// Keeps `AUTO_CLONE_VOICE_ID` untouched as the Transcript Insertion Card default while
    /// promoting the user's top personal/cloned voice for AI Settings when still on stock Rachel.
    pub fn apply_fetched_elevenlabs_voices(
        &mut self,
        voices: Vec<crate::settings_store::TtsVoiceOption>,
    ) {
        self.elevenlabs_voices_loading = false;
        self.elevenlabs_voices_loaded = true;
        let count = voices.len();
        let top_personal = voices
            .first()
            .filter(|v| v.badge.is_some())
            .map(|v| v.voice_id.clone());
        self.elevenlabs_voices = voices;
        if let Some(personal_id) = top_personal {
            if self.inserted_clip_edit_provider == "elevenlabs"
                && (self.inserted_clip_edit_voice.trim().is_empty()
                    || self.inserted_clip_edit_voice == crate::settings_store::DEFAULT_ELEVENLABS_VOICE_ID)
            {
                self.inserted_clip_edit_voice = personal_id.clone();
            }
            let active_id = crate::settings_store::TTS_PROVIDER_SPECS
                [self.tts_provider_idx % crate::settings_store::TTS_PROVIDER_SPECS.len()]
                .0;
            if active_id == "elevenlabs"
                && (self.tts_voice.trim().is_empty()
                    || self.tts_voice == crate::settings_store::DEFAULT_ELEVENLABS_VOICE_ID)
            {
                self.tts_voice = personal_id;
            }
        }
        self.elevenlabs_voices_status = if count == 0 {
            "No ElevenLabs voices returned".into()
        } else {
            format!("{count} ElevenLabs voices loaded")
        };
    }

    /// The Audio tab stays open on a clip, with the volumes of that clip.
    pub fn clip_sound_panel(&self) -> bool {
        self.mode == EditorWorkspaceMode::Edit
            && self.facet == InspectorFacet::Audio
            && self.selected_id.as_ref().is_some_and(|id| self.doc.timeline.clips.iter().any(|c| &c.id == id))
    }

    /// Whether the selected item replaces the tab of the inspector.
    pub fn selection_pane(&self) -> bool {
        self.selected_id.is_some() && !self.narration_panel() && !self.clip_sound_panel()
    }

    pub(crate) fn select_inspector_facet(&mut self, facet: InspectorFacet) {
        let had_selection = self.selection_pane();
        let on_clip = self.selected_id.as_ref().is_some_and(|id| self.doc.timeline.clips.iter().any(|c| &c.id == id));
        if facet != InspectorFacet::Audio || !on_clip {
            self.selected_id = None;
        }
        if facet == InspectorFacet::Transcript && !self.transcript_insert_busy {
            self.selected_inserted_clip_id = None;
        }
        self.commit_and_close_color_picker();
        self.help_popover_open = false;
        self.inspector_scroll_y = 0.0;
        self.inspector_open = had_selection || self.facet != facet || !self.inspector_open;
        self.facet = facet;
        if self.narration_panel() {
            // Another panel reset the scroll offset even if the playhead never moved.
            self.narration.follow = true;
        }
    }

    /// One selection path for the timeline, the inspector and accessibility.
    /// The provider that produced a clip has no bearing on the editor shown.
    pub fn select_timeline_clip(&mut self, clip_id: &str) -> bool {
        let Some(clip) = self.doc.timeline.clips.iter().find(|c| c.id == clip_id) else {
            return false;
        };
        let show_transcript = clip.is_synth_speech()
            || (self.facet == InspectorFacet::Transcript
                && self.transcript_subtab == TranscriptSubtab::Transcript);
        self.selected_id = Some(clip.id.clone());
        self.inspector_open = true;
        self.selected_inserted_clip_id = None;
        self.selected_transcript_word_id = None;
        self.transcript_selection_anchor_id = None;
        self.transcript_prose_selected_ids.clear();
        self.narration.blur();
        if show_transcript {
            self.timeline_sec = clip.timeline_start_sec;
            self.narration.follow = true;
            self.transcript_insert_open = false;
            self.focused_input = None;
            self.facet = InspectorFacet::Transcript;
            self.transcript_subtab = TranscriptSubtab::Transcript;
        }
        true
    }

    pub fn select_inserted_speech_clip(&mut self, clip_id: &str) -> bool {
        self.doc.timeline.clips.iter().any(|c| c.id == clip_id && c.is_synth_speech())
            && self.select_timeline_clip(clip_id)
    }

    /// Only for an explicit edit of a legacy inline draft. Merely selecting
    /// a generated clip must never request the old editor.
    fn load_inserted_speech_draft(&mut self, clip_id: &str) -> bool {
        let Some(clip) = self.doc.timeline.clips.iter().find(|c| c.id == clip_id).cloned() else {
            return false;
        };
        let Some(meta) = clip.inserted_speech else { return false };
        self.selected_id = None;
        self.selected_transcript_word_id = None;
        self.transcript_prose_selected_ids.clear();
        self.selected_inserted_clip_id = Some(clip.id);
        self.inserted_clip_edit_text = meta.text;
        self.inserted_clip_edit_provider = if meta.provider.trim().is_empty()
            || !crate::settings_store::is_tts_provider_enabled(&meta.provider)
        {
            crate::settings_store::DEFAULT_TTS_PROVIDER_ID.into()
        } else {
            meta.provider
        };
        self.inserted_clip_edit_voice = if meta.voice_id.trim().is_empty()
            || (self.inserted_clip_edit_provider == "elevenlabs" && meta.voice_id == "Kore")
        {
            crate::settings_store::default_voice_for_tts_provider(&self.inserted_clip_edit_provider)
                .to_owned()
        } else {
            meta.voice_id
        };
        self.inserted_clip_edit_subtitle_only =
            meta.mode == openscreen_core::document::InsertedSpeechMode::SubtitleOnly;
        self.inserted_clip_status.clear();
        self.transcript_insert_open = false;
        if self.focused_input == Some(InputFocusTarget::TranscriptInsertText) {
            self.focused_input = None;
        }
        self.facet = InspectorFacet::Transcript;
        self.transcript_subtab = TranscriptSubtab::Transcript;
        self.inspector_open = true;
        true
    }

    pub fn has_transcript_words(&self) -> bool {
        let lane = self.caption_settings.caption_lane.as_str();
        !crate::transcript_ops::build_transcript_words(&self.doc, lane).is_empty()
    }

    /// True when the Transcript prose caret is active and ready to accept pure Descript inline typing.
    pub fn transcript_caret_ready_for_inline_typing(&self) -> bool {
        !self.narration.generating()
            && self.dialog == ActiveDialog::None
            && self.mode == EditorWorkspaceMode::Edit
            && self.facet == InspectorFacet::Transcript
            && self.transcript_subtab == TranscriptSubtab::Transcript
            && self.inspector_open
            && self.selected_id.is_none()
            && self.selected_inserted_clip_id.is_none()
            && self.open_dropdown.is_none()
            && self.focused_input.is_none()
            && !self.transcript_insert_busy
            && (self.selected_transcript_word_id.is_some()
                || (!self.chat_open && self.has_transcript_words()))
    }

    /// Block single-letter timeline/editor shortcuts (`C`, `S`, `Z`, `V`, `A`, `I`, `M`, etc.)
    /// AND `Space` (`0x20`) when the Transcript caret is active so typing or pressing Space
    /// NEVER hijacks playback/shortcuts while editing prose (`#295`, Round 19).
    /// Keeps `Ctrl+*` shortcuts, `AltGr`, arrows, `Backspace`/`Delete`, and `Escape`.
    pub fn should_block_single_key_shortcut_for_transcript(
        &self,
        vk: u16,
        ctrl: bool,
        alt: bool,
    ) -> bool {
        if ctrl || alt || !self.transcript_caret_ready_for_inline_typing() {
            return false;
        }
        matches!(vk, 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0xBA..=0xDF | 0xE2)
    }

    /// Open a Descript-style inline editable insertion run right at the active transcript caret,
    /// optionally seeded with the first typed character.
    pub fn begin_inline_transcript_insert(&mut self, initial_char: Option<char>) {
        if self.narration.generating() {
            return;
        }
        self.facet = InspectorFacet::Transcript;
        self.transcript_subtab = TranscriptSubtab::Transcript;
        self.inspector_open = true;
        self.selected_id = None;
        self.selected_inserted_clip_id = None;
        self.transcript_insert_open = true;
        self.transcript_insert_error = None;
        self.transcript_insert_notice = None;
        self.transcript_insert_status.clear();
        self.transcript_insert_subtitle_only = false;
        self.transcript_insert_side_after = !self.transcript_caret_on_left;

        let lane = self.caption_settings.caption_lane.clone();
        let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
        let anchor = self
            .selected_transcript_word_id
            .as_deref()
            .and_then(|wid| words.iter().find(|w| w.word_id == wid))
            .or_else(|| words.last());
        if let Some(w) = anchor {
            self.selected_transcript_word_id = Some(w.word_id.clone());
            self.transcript_insert_anchor_word_id = Some(w.word_id.clone());
            let at_sec = if self.transcript_insert_side_after {
                w.timeline_end_sec
            } else {
                w.timeline_start_sec
            };
            self.transcript_insert_anchor_label =
                format!("\"{}\" ({})", w.text, format_timecode(at_sec));
        } else {
            self.transcript_insert_anchor_word_id = None;
            let end_s = raw_timeline_duration_sec(&self.doc);
            self.transcript_insert_anchor_label = format!("end ({})", format_timecode(end_s));
        }

        if let Some(ch) = initial_char {
            self.transcript_insert_text.clear();
            self.transcript_insert_text.push(ch);
            self.inline_caret_char = 1;
        } else {
            self.inline_caret_char = self.transcript_insert_text.chars().count();
        }
        self.inline_sel_anchor_char = None;
        self.focused_input = Some(InputFocusTarget::TranscriptInsertText);
    }

    /// Open inline prose editing directly on an existing inserted speech clip (`Enter` regenerates).
    pub fn begin_inline_edit_inserted_clip(&mut self, clip_id: &str) -> bool {
        if !self.load_inserted_speech_draft(clip_id) {
            return false;
        }
        self.transcript_insert_error = None;
        self.transcript_insert_notice = None;
        self.inline_caret_char = self.inserted_clip_edit_text.chars().count();
        self.inline_sel_anchor_char = None;
        self.focused_input = Some(InputFocusTarget::InsertedClipEditText);
        true
    }

    /// Return the active inline draft string when focused on either new insertion or existing clip edit.
    pub fn inline_active_text(&self) -> Option<&str> {
        match self.focused_input {
            Some(InputFocusTarget::TranscriptInsertText) => Some(self.transcript_insert_text.as_str()),
            Some(InputFocusTarget::InsertedClipEditText) => Some(self.inserted_clip_edit_text.as_str()),
            _ => None,
        }
    }

    /// Return a mutable reference to the active inline draft string.
    pub fn inline_active_text_mut(&mut self) -> Option<&mut String> {
        match self.focused_input {
            Some(InputFocusTarget::TranscriptInsertText) => Some(&mut self.transcript_insert_text),
            Some(InputFocusTarget::InsertedClipEditText) => Some(&mut self.inserted_clip_edit_text),
            _ => None,
        }
    }

    /// Return sorted `(lo, hi)` char selection range clamped to `char_len`, or `None` if collapsed.
    pub fn inline_sel_range(&self) -> Option<(usize, usize)> {
        let text = self.inline_active_text()?;
        let anchor = self.inline_sel_anchor_char?;
        let len = text.chars().count();
        let a = anchor.min(len);
        let b = self.inline_caret_char.min(len);
        if a == b {
            None
        } else if a < b {
            Some((a, b))
        } else {
            Some((b, a))
        }
    }

    /// Move the inline caret to `char_idx`, optionally extending the active selection.
    pub fn inline_set_caret(&mut self, char_idx: usize, extend_sel: bool) {
        let len = self
            .inline_active_text()
            .map(|s| s.chars().count())
            .unwrap_or(0);
        let clamped = char_idx.min(len);
        if extend_sel {
            if self.inline_sel_anchor_char.is_none() {
                self.inline_sel_anchor_char = Some(self.inline_caret_char.min(len));
            }
            self.inline_caret_char = clamped;
        } else {
            self.inline_caret_char = clamped;
            self.inline_sel_anchor_char = None;
        }
    }

    // ── Unified Native `<input>` / `<textarea>` Caret & Selection Engine (SSOT) ──

    pub fn is_unified_text_target(target: InputFocusTarget) -> bool {
        !matches!(
            target,
            InputFocusTarget::TranscriptInsertText | InputFocusTarget::InsertedClipEditText
        )
    }

    pub fn text_input_spec(target: InputFocusTarget) -> TextInputSpec {
        match target {
            InputFocusTarget::LayoutAvatarScript
            | InputFocusTarget::ChatInput
            | InputFocusTarget::AnnotationText => TextInputSpec {
                multiline: true,
                secret_mask: false,
                digits_only: None,
                hex_only: false,
            },
            InputFocusTarget::SettingsTtsApiKey => {
                TextInputSpec {
                    multiline: false,
                    secret_mask: true,
                    digits_only: None,
                    hex_only: false,
                }
            }
            InputFocusTarget::McpPortInput | InputFocusTarget::EditClipCropField(_) => {
                TextInputSpec {
                    multiline: false,
                    secret_mask: false,
                    digits_only: Some(5),
                    hex_only: false,
                }
            }
            InputFocusTarget::ColorPickerHex => TextInputSpec {
                multiline: false,
                secret_mask: false,
                digits_only: None,
                hex_only: true,
            },
            _ => TextInputSpec {
                multiline: false,
                secret_mask: false,
                digits_only: None,
                hex_only: false,
            },
        }
    }

    pub fn text_buffer_for(&self, target: InputFocusTarget) -> Option<String> {
        if !Self::is_unified_text_target(target) {
            return None;
        }
        Some(match target {
            InputFocusTarget::ChatInput => self.ime.committed.clone(),
            InputFocusTarget::MediaSearch => self.media_search_query.clone(),
            InputFocusTarget::ProjectTitle => self.doc.project.title.clone(),
            InputFocusTarget::AcpCustomCommand => self.acp.custom_command_draft.clone(),
            InputFocusTarget::AcpCustomArgs => self.acp.custom_args_draft.clone(),
            InputFocusTarget::SettingsTtsApiKey => self.settings_tts_key_draft.clone(),
            InputFocusTarget::SettingsTtsVoice => self.tts_voice.clone(),
            InputFocusTarget::McpPortInput => self.mcp_port_draft.clone(),
            InputFocusTarget::SpeedMultiplier if self.focused_input == Some(target) => {
                self.speed_draft.clone()
            }
            InputFocusTarget::SpeedMultiplier => self.speed_value_label(),
            InputFocusTarget::AnnotationText if self.focused_input == Some(target) => {
                self.annotation_text_draft.clone()
            }
            InputFocusTarget::AnnotationText => self.selected_annotation_text(),
            InputFocusTarget::PresetNameInput => self.preset_name_draft.clone(),
            InputFocusTarget::TranscriptWordEdit => self.transcript_word_edit_draft.clone(),
            InputFocusTarget::SttVocabulary => self.stt_vocabulary.clone(),
            InputFocusTarget::LayoutAvatarScript => self.layout_avatar_script.clone(),
            InputFocusTarget::EditClipCropField(field) => match field {
                EditClipCropField::X => self.edit_clip_crop_x_draft.clone(),
                EditClipCropField::Y => self.edit_clip_crop_y_draft.clone(),
                EditClipCropField::W => self.edit_clip_crop_w_draft.clone(),
                EditClipCropField::H => self.edit_clip_crop_h_draft.clone(),
            },
            InputFocusTarget::OpenProjectSearch => self.open_project_search.clone(),
            InputFocusTarget::NewProjectTitle => self.new_project_title_draft.clone(),
            InputFocusTarget::ColorPickerHex => self
                .color_picker
                .as_ref()
                .map(|cp| cp.hex_draft.clone())
                .unwrap_or_default(),
            InputFocusTarget::TranscriptInsertText | InputFocusTarget::InsertedClipEditText => {
                return None;
            }
        })
    }

    fn text_buffer_mut_for(&mut self, target: InputFocusTarget) -> Option<&mut String> {
        match target {
            InputFocusTarget::ChatInput => Some(&mut self.ime.committed),
            InputFocusTarget::MediaSearch => {
                self.media_scroll_y = 0.0;
                Some(&mut self.media_search_query)
            }
            InputFocusTarget::ProjectTitle => Some(&mut self.doc.project.title),
            InputFocusTarget::AcpCustomCommand => Some(&mut self.acp.custom_command_draft),
            InputFocusTarget::AcpCustomArgs => Some(&mut self.acp.custom_args_draft),
            InputFocusTarget::SettingsTtsApiKey => Some(&mut self.settings_tts_key_draft),
            InputFocusTarget::SettingsTtsVoice => Some(&mut self.tts_voice),
            InputFocusTarget::McpPortInput => Some(&mut self.mcp_port_draft),
            InputFocusTarget::SpeedMultiplier => Some(&mut self.speed_draft),
            InputFocusTarget::AnnotationText => Some(&mut self.annotation_text_draft),
            InputFocusTarget::PresetNameInput => Some(&mut self.preset_name_draft),
            InputFocusTarget::TranscriptWordEdit => Some(&mut self.transcript_word_edit_draft),
            InputFocusTarget::SttVocabulary => Some(&mut self.stt_vocabulary),
            InputFocusTarget::LayoutAvatarScript => Some(&mut self.layout_avatar_script),
            InputFocusTarget::EditClipCropField(field) => Some(match field {
                EditClipCropField::X => &mut self.edit_clip_crop_x_draft,
                EditClipCropField::Y => &mut self.edit_clip_crop_y_draft,
                EditClipCropField::W => &mut self.edit_clip_crop_w_draft,
                EditClipCropField::H => &mut self.edit_clip_crop_h_draft,
            }),
            InputFocusTarget::OpenProjectSearch => Some(&mut self.open_project_search),
            InputFocusTarget::NewProjectTitle => Some(&mut self.new_project_title_draft),
            InputFocusTarget::ColorPickerHex => {
                self.color_picker.as_mut().map(|cp| &mut cp.hex_draft)
            }
            InputFocusTarget::TranscriptInsertText | InputFocusTarget::InsertedClipEditText => None,
        }
    }

    fn post_edit_unified_text(&mut self, target: InputFocusTarget) {
        match target {
            InputFocusTarget::ProjectTitle => {
                self.dirty = true;
            }
            InputFocusTarget::SttVocabulary => {
                self.sync_stt_vocabulary_to_doc();
            }
            InputFocusTarget::LayoutAvatarScript => {
                self.layout_avatar_error.clear();
            }
            InputFocusTarget::OpenProjectSearch => {
                self.open_project_selected_idx = 0;
            }
            InputFocusTarget::EditClipCropField(field) => {
                self.commit_edit_clip_crop_px_field(field);
            }
            InputFocusTarget::ColorPickerHex => {
                self.apply_color_picker_hex_draft();
            }
            InputFocusTarget::AnnotationText => {
                if let Some(sel) = self.selected_id.clone() {
                    if let Some(prev) = self.annotation_text_undo_doc.take() {
                        self.history.push_snapshot("Edit annotation text", prev);
                    }
                    let text = self.annotation_text_draft.clone();
                    if pill_ops::edit_annotation(&mut self.doc, &sel, |a| {
                        a.content = text.clone();
                        a.text_content = Some(text.clone());
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn selected_speed(&self) -> Option<f64> {
        let index = self.selected_id.as_ref()?.strip_prefix("speed_")?.parse::<usize>().ok()?;
        let span = self.doc.timeline.speed_ranges.get(index)?;
        Some(openscreen_core::audio_live::parse_speed_multiplier(&span.reason))
    }

    pub(crate) fn speed_label(&self, speed: f64) -> String {
        let value = speed.to_string();
        if self.locale.starts_with("fr") { value.replace('.', ",") } else { value }
    }

    fn speed_value_label(&self) -> String {
        self.selected_speed().map(|speed| self.speed_label(speed)).unwrap_or_default()
    }

    pub(crate) fn finish_speed_input(&mut self, commit: bool) {
        if self.focused_input != Some(InputFocusTarget::SpeedMultiplier) {
            return;
        }
        self.focused_input = None;
        let draft = std::mem::take(&mut self.speed_draft);
        if commit {
            let input = draft.trim().trim_end_matches(['x', 'X', '×']).trim().replace(',', ".");
            if let Ok(value) = input.parse::<f64>() {
                self.change_speed(value);
            }
        }
    }

    fn change_speed(&mut self, value: f64) {
        let Some(current) = self.selected_speed() else { return };
        use openscreen_core::timeline::{MAX_PLAYBACK_SPEED, MIN_PLAYBACK_SPEED};
        if !(MIN_PLAYBACK_SPEED..=MAX_PLAYBACK_SPEED).contains(&value) {
            return;
        }
        let value = (value * 100.0).round() / 100.0;
        if (value - current).abs() < 1e-8 {
            return;
        }
        if let Some(id) = self.selected_id.as_deref() {
            let before = self.doc.clone();
            pill_ops::set_speed(&mut self.doc, id, &format!("{value}×"));
            self.history.push_snapshot("Change speed", before);
            self.dirty = true;
            self.scene_dirty = true;
        }
    }

    pub(crate) fn selected_annotation_text(&self) -> String {
        let Some(sel) = self.selected_id.as_deref() else {
            return String::new();
        };
        self.doc
            .annotations
            .iter()
            .find(|a| a.id == sel)
            .map(|a| {
                a.text_content
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(a.content.as_str())
                    .to_string()
            })
            .unwrap_or_default()
    }

    pub fn focus_text_input(
        &mut self,
        target: InputFocusTarget,
        caret_char: Option<usize>,
        select_all: bool,
    ) {
        let first_speed_click = target == InputFocusTarget::SpeedMultiplier
            && self.focused_input != Some(target);
        if first_speed_click {
            self.speed_draft = self.speed_value_label();
        }
        let first_ann_click = target == InputFocusTarget::AnnotationText
            && self.focused_input != Some(target);
        if first_ann_click {
            self.annotation_text_draft = self.selected_annotation_text();
            self.annotation_text_undo_doc = Some(self.doc.clone());
        }
        self.focused_input = Some(target);
        if Self::is_unified_text_target(target) {
            let len = self
                .text_buffer_for(target)
                .map(|s| s.chars().count())
                .unwrap_or(0);
            if (select_all || first_speed_click) && len > 0 {
                self.text_sel_anchor_char = Some(0);
                self.text_caret_char = len;
            } else {
                self.text_sel_anchor_char = None;
                self.text_caret_char = caret_char.unwrap_or(len).min(len);
            }
            self.text_blink_epoch = std::time::Instant::now();
        }
    }

    pub fn text_caret_clamped(&self) -> usize {
        let len = self
            .focused_input
            .and_then(|t| self.text_buffer_for(t))
            .map(|s| s.chars().count())
            .unwrap_or(0);
        self.text_caret_char.min(len)
    }

    pub fn text_sel_range(&self) -> Option<(usize, usize)> {
        let target = self.focused_input?;
        let len = self.text_buffer_for(target)?.chars().count();
        let anchor = self.text_sel_anchor_char?.min(len);
        let caret = self.text_caret_char.min(len);
        let (lo, hi) = if anchor <= caret {
            (anchor, caret)
        } else {
            (caret, anchor)
        };
        (lo < hi).then_some((lo, hi))
    }

    pub fn text_selected_slice(&self) -> Option<String> {
        let target = self.focused_input?;
        if Self::text_input_spec(target).secret_mask {
            return None;
        }
        let (lo, hi) = self.text_sel_range()?;
        let buf = self.text_buffer_for(target)?;
        let b0 = char_to_byte_idx(&buf, lo);
        let b1 = char_to_byte_idx(&buf, hi);
        Some(buf[b0..b1].to_owned())
    }

    pub fn text_copy_slice(&self) -> Option<String> {
        let target = self.focused_input?;
        if Self::text_input_spec(target).secret_mask {
            return None;
        }
        if let Some(sel) = self.text_selected_slice() {
            return Some(sel);
        }
        let buf = self.text_buffer_for(target)?;
        (!buf.is_empty()).then_some(buf)
    }

    pub fn text_select_all(&mut self) {
        let Some(target) = self.focused_input else {
            return;
        };
        if !Self::is_unified_text_target(target) {
            return;
        }
        let len = self
            .text_buffer_for(target)
            .map(|s| s.chars().count())
            .unwrap_or(0);
        if len > 0 {
            self.text_sel_anchor_char = Some(0);
            self.text_caret_char = len;
        } else {
            self.text_sel_anchor_char = None;
            self.text_caret_char = 0;
        }
        self.text_blink_epoch = std::time::Instant::now();
    }

    pub fn text_set_caret(&mut self, char_idx: usize, extend_sel: bool) {
        let Some(target) = self.focused_input else {
            return;
        };
        if !Self::is_unified_text_target(target) {
            return;
        }
        let len = self
            .text_buffer_for(target)
            .map(|s| s.chars().count())
            .unwrap_or(0);
        let clamped = char_idx.min(len);
        if extend_sel {
            if self.text_sel_anchor_char.is_none() {
                self.text_sel_anchor_char = Some(self.text_caret_char.min(len));
            }
            self.text_caret_char = clamped;
        } else {
            self.text_caret_char = clamped;
            self.text_sel_anchor_char = None;
        }
        self.text_blink_epoch = std::time::Instant::now();
    }

    pub fn text_select_word_at(&mut self, char_idx: usize) {
        let Some(target) = self.focused_input else {
            return;
        };
        let Some(buf) = self.text_buffer_for(target) else {
            return;
        };
        let chars: Vec<char> = buf.chars().collect();
        if chars.is_empty() {
            self.text_caret_char = 0;
            self.text_sel_anchor_char = None;
            return;
        }
        let mut idx = char_idx.min(chars.len() - 1);
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'' || c == '’';
        if !is_word(chars[idx]) && idx > 0 && is_word(chars[idx - 1]) {
            idx -= 1;
        }
        let target_is_word = is_word(chars[idx]);
        let mut lo = idx;
        while lo > 0 && is_word(chars[lo - 1]) == target_is_word && chars[lo - 1] != '\n' {
            lo -= 1;
        }
        let mut hi = idx + 1;
        while hi < chars.len() && is_word(chars[hi]) == target_is_word && chars[hi] != '\n' {
            hi += 1;
        }
        self.text_sel_anchor_char = Some(lo);
        self.text_caret_char = hi;
        self.text_blink_epoch = std::time::Instant::now();
    }

    pub fn text_move_left(&mut self, by_word: bool, extend: bool) {
        let Some(target) = self.focused_input else {
            return;
        };
        let Some(buf) = self.text_buffer_for(target) else {
            return;
        };
        let chars: Vec<char> = buf.chars().collect();
        let cur = self.text_caret_char.min(chars.len());
        if !extend && !by_word {
            if let Some((lo, _)) = self.text_sel_range() {
                self.text_set_caret(lo, false);
                return;
            }
        }
        let next = if by_word {
            let mut p = cur;
            while p > 0 && chars[p - 1].is_whitespace() {
                p -= 1;
            }
            while p > 0 && !chars[p - 1].is_whitespace() {
                p -= 1;
            }
            p
        } else {
            cur.saturating_sub(1)
        };
        self.text_set_caret(next, extend);
    }

    pub fn text_move_right(&mut self, by_word: bool, extend: bool) {
        let Some(target) = self.focused_input else {
            return;
        };
        let Some(buf) = self.text_buffer_for(target) else {
            return;
        };
        let chars: Vec<char> = buf.chars().collect();
        let cur = self.text_caret_char.min(chars.len());
        if !extend && !by_word {
            if let Some((_, hi)) = self.text_sel_range() {
                self.text_set_caret(hi, false);
                return;
            }
        }
        let next = if by_word {
            let mut p = cur;
            while p < chars.len() && !chars[p].is_whitespace() {
                p += 1;
            }
            while p < chars.len() && chars[p].is_whitespace() {
                p += 1;
            }
            p
        } else {
            (cur + 1).min(chars.len())
        };
        self.text_set_caret(next, extend);
    }

    pub fn text_move_home(&mut self, extend: bool) {
        let Some(target) = self.focused_input else {
            return;
        };
        let Some(buf) = self.text_buffer_for(target) else {
            return;
        };
        let next = if Self::text_input_spec(target).multiline {
            let chars: Vec<char> = buf.chars().collect();
            let mut p = self.text_caret_char.min(chars.len());
            while p > 0 && chars[p - 1] != '\n' {
                p -= 1;
            }
            p
        } else {
            0
        };
        self.text_set_caret(next, extend);
    }

    pub fn text_move_end(&mut self, extend: bool) {
        let Some(target) = self.focused_input else {
            return;
        };
        let Some(buf) = self.text_buffer_for(target) else {
            return;
        };
        let chars: Vec<char> = buf.chars().collect();
        let next = if Self::text_input_spec(target).multiline {
            let mut p = self.text_caret_char.min(chars.len());
            while p < chars.len() && chars[p] != '\n' {
                p += 1;
            }
            p
        } else {
            chars.len()
        };
        self.text_set_caret(next, extend);
    }

    pub fn text_insert_str(&mut self, raw: &str) -> bool {
        let Some(target) = self.focused_input else {
            return false;
        };
        if !Self::is_unified_text_target(target) {
            return false;
        }
        let spec = Self::text_input_spec(target);
        let sanitized: String = if spec.digits_only.is_some() {
            raw.chars().filter(|c| c.is_ascii_digit()).collect()
        } else if spec.hex_only {
            raw.chars()
                .filter(|c| *c == '#' || c.is_ascii_hexdigit())
                .map(|c| c.to_ascii_lowercase())
                .collect()
        } else if spec.multiline {
            raw.replace("\r\n", "\n")
                .replace('\r', "\n")
                .chars()
                .filter(|c| *c == '\n' || !c.is_control())
                .collect()
        } else {
            raw.chars()
                .map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c })
                .filter(|c| !c.is_control())
                .collect()
        };
        if sanitized.is_empty() {
            return false;
        }
        let sel = self.text_sel_range();
        let caret = self.text_caret_char;
        let Some(buf) = self.text_buffer_mut_for(target) else {
            return false;
        };
        let char_len = buf.chars().count();
        let insert_at = if let Some((lo, hi)) = sel {
            let b0 = char_to_byte_idx(buf, lo);
            let b1 = char_to_byte_idx(buf, hi);
            buf.replace_range(b0..b1, "");
            lo
        } else {
            caret.min(char_len)
        };
        let b_ins = char_to_byte_idx(buf, insert_at);
        buf.insert_str(b_ins, &sanitized);
        let mut new_caret = insert_at + sanitized.chars().count();
        if let Some(max_d) = spec.digits_only {
            let cur_len = buf.chars().count();
            if cur_len > max_d {
                let cut = char_to_byte_idx(buf, max_d);
                buf.truncate(cut);
                new_caret = new_caret.min(max_d);
            }
        } else if spec.hex_only {
            if !buf.is_empty() && !buf.starts_with('#') {
                buf.insert(0, '#');
                new_caret += 1;
            }
            if buf.chars().count() > 7 {
                let cut = char_to_byte_idx(buf, 7);
                buf.truncate(cut);
                new_caret = new_caret.min(7);
            }
        }
        self.text_caret_char = new_caret;
        self.text_sel_anchor_char = None;
        self.text_blink_epoch = std::time::Instant::now();
        self.post_edit_unified_text(target);
        true
    }

    pub fn text_backspace(&mut self, by_word: bool) -> bool {
        let Some(target) = self.focused_input else {
            return false;
        };
        if !Self::is_unified_text_target(target) {
            return false;
        }
        if let Some((lo, hi)) = self.text_sel_range() {
            let Some(buf) = self.text_buffer_mut_for(target) else {
                return false;
            };
            let b0 = char_to_byte_idx(buf, lo);
            let b1 = char_to_byte_idx(buf, hi);
            buf.replace_range(b0..b1, "");
            self.text_caret_char = lo;
            self.text_sel_anchor_char = None;
            self.text_blink_epoch = std::time::Instant::now();
            self.post_edit_unified_text(target);
            return true;
        }
        let cur = self.text_caret_clamped();
        if cur == 0 {
            return false;
        }
        let lo = if by_word {
            let chars: Vec<char> = self
                .text_buffer_for(target)
                .map(|s| s.chars().collect())
                .unwrap_or_default();
            let mut p = cur;
            while p > 0 && chars[p - 1].is_whitespace() {
                p -= 1;
            }
            while p > 0 && !chars[p - 1].is_whitespace() {
                p -= 1;
            }
            p
        } else {
            cur - 1
        };
        let Some(buf) = self.text_buffer_mut_for(target) else {
            return false;
        };
        let b0 = char_to_byte_idx(buf, lo);
        let b1 = char_to_byte_idx(buf, cur);
        buf.replace_range(b0..b1, "");
        self.text_caret_char = lo;
        self.text_sel_anchor_char = None;
        self.text_blink_epoch = std::time::Instant::now();
        self.post_edit_unified_text(target);
        true
    }

    pub fn text_delete_forward(&mut self, by_word: bool) -> bool {
        let Some(target) = self.focused_input else {
            return false;
        };
        if !Self::is_unified_text_target(target) {
            return false;
        }
        if let Some((lo, hi)) = self.text_sel_range() {
            let Some(buf) = self.text_buffer_mut_for(target) else {
                return false;
            };
            let b0 = char_to_byte_idx(buf, lo);
            let b1 = char_to_byte_idx(buf, hi);
            buf.replace_range(b0..b1, "");
            self.text_caret_char = lo;
            self.text_sel_anchor_char = None;
            self.text_blink_epoch = std::time::Instant::now();
            self.post_edit_unified_text(target);
            return true;
        }
        let chars: Vec<char> = self
            .text_buffer_for(target)
            .map(|s| s.chars().collect())
            .unwrap_or_default();
        let cur = self.text_caret_char.min(chars.len());
        if cur >= chars.len() {
            return false;
        }
        let hi = if by_word {
            let mut p = cur;
            while p < chars.len() && !chars[p].is_whitespace() {
                p += 1;
            }
            while p < chars.len() && chars[p].is_whitespace() {
                p += 1;
            }
            p
        } else {
            cur + 1
        };
        let Some(buf) = self.text_buffer_mut_for(target) else {
            return false;
        };
        let b0 = char_to_byte_idx(buf, cur);
        let b1 = char_to_byte_idx(buf, hi);
        buf.replace_range(b0..b1, "");
        self.text_caret_char = cur;
        self.text_sel_anchor_char = None;
        self.text_blink_epoch = std::time::Instant::now();
        self.post_edit_unified_text(target);
        true
    }

    pub fn text_cut(&mut self) -> Option<String> {
        let sel = self.text_selected_slice()?;
        self.text_delete_forward(false);
        Some(sel)
    }

    /// Select the entire active inline draft (`Ctrl+A`).
    pub fn inline_select_all(&mut self) {
        let len = self
            .inline_active_text()
            .map(|s| s.chars().count())
            .unwrap_or(0);
        if len > 0 {
            self.inline_sel_anchor_char = Some(0);
            self.inline_caret_char = len;
        } else {
            self.inline_sel_anchor_char = None;
            self.inline_caret_char = 0;
        }
    }

    /// Return the currently selected UTF-8 substring inside the active inline draft, if non-empty.
    pub fn inline_selected_text(&self) -> Option<String> {
        let (lo, hi) = self.inline_sel_range()?;
        let text = self.inline_active_text()?;
        let b0 = char_to_byte_idx(text, lo);
        let b1 = char_to_byte_idx(text, hi);
        Some(text[b0..b1].to_owned())
    }

    /// Insert `s` at the inline caret (replacing any active selection), clearing selection and advancing caret.
    pub fn inline_insert_str(&mut self, s: &str) {
        let sel = self.inline_sel_range();
        let caret = self.inline_caret_char;
        let Some(buf) = self.inline_active_text_mut() else {
            return;
        };
        let char_len = buf.chars().count();
        let insert_at = if let Some((lo, hi)) = sel {
            let b0 = char_to_byte_idx(buf, lo);
            let b1 = char_to_byte_idx(buf, hi);
            buf.replace_range(b0..b1, s);
            lo
        } else {
            let pos = caret.min(char_len);
            let b = char_to_byte_idx(buf, pos);
            buf.insert_str(b, s);
            pos
        };
        self.inline_caret_char = insert_at + s.chars().count();
        self.inline_sel_anchor_char = None;
    }

    /// Delete selection or character before caret. Returns `false` if buffer was already empty
    /// (allowing empty new drafts to close cleanly on Backspace).
    pub fn inline_backspace(&mut self) -> bool {
        let sel = self.inline_sel_range();
        let caret = self.inline_caret_char;
        let Some(buf) = self.inline_active_text_mut() else {
            return false;
        };
        if buf.is_empty() {
            self.inline_caret_char = 0;
            self.inline_sel_anchor_char = None;
            return false;
        }
        if let Some((lo, hi)) = sel {
            let b0 = char_to_byte_idx(buf, lo);
            let b1 = char_to_byte_idx(buf, hi);
            buf.drain(b0..b1);
            self.inline_caret_char = lo;
            self.inline_sel_anchor_char = None;
            return true;
        }
        let char_len = buf.chars().count();
        let pos = caret.min(char_len);
        if pos > 0 {
            let b0 = char_to_byte_idx(buf, pos - 1);
            let b1 = char_to_byte_idx(buf, pos);
            buf.drain(b0..b1);
            self.inline_caret_char = pos - 1;
        } else {
            self.inline_caret_char = 0;
        }
        self.inline_sel_anchor_char = None;
        true
    }

    /// Delete selection or character after caret (forward `Delete`).
    pub fn inline_delete_forward(&mut self) {
        let sel = self.inline_sel_range();
        let caret = self.inline_caret_char;
        let Some(buf) = self.inline_active_text_mut() else {
            return;
        };
        if let Some((lo, hi)) = sel {
            let b0 = char_to_byte_idx(buf, lo);
            let b1 = char_to_byte_idx(buf, hi);
            buf.drain(b0..b1);
            self.inline_caret_char = lo;
            self.inline_sel_anchor_char = None;
            return;
        }
        let char_len = buf.chars().count();
        let pos = caret.min(char_len);
        if pos < char_len {
            let b0 = char_to_byte_idx(buf, pos);
            let b1 = char_to_byte_idx(buf, pos + 1);
            buf.drain(b0..b1);
        }
        self.inline_caret_char = pos;
        self.inline_sel_anchor_char = None;
    }

    /// Jump caret left by one word (`Ctrl+Left`), optionally extending selection (`Ctrl+Shift+Left`).
    pub fn inline_move_word_left(&mut self, extend_sel: bool) {
        let Some(text) = self.inline_active_text() else {
            return;
        };
        let chars: Vec<char> = text.chars().collect();
        let mut i = self.inline_caret_char.min(chars.len());
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        if i > 0 {
            if is_inline_word_char(chars[i - 1]) {
                while i > 0 && is_inline_word_char(chars[i - 1]) {
                    i -= 1;
                }
            } else {
                while i > 0 && !chars[i - 1].is_whitespace() && !is_inline_word_char(chars[i - 1]) {
                    i -= 1;
                }
            }
        }
        self.inline_set_caret(i, extend_sel);
    }

    /// Jump caret right by one word (`Ctrl+Right`), optionally extending selection (`Ctrl+Shift+Right`).
    pub fn inline_move_word_right(&mut self, extend_sel: bool) {
        let Some(text) = self.inline_active_text() else {
            return;
        };
        let chars: Vec<char> = text.chars().collect();
        let mut i = self.inline_caret_char.min(chars.len());
        if i < chars.len() {
            if chars[i].is_whitespace() {
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
            } else if is_inline_word_char(chars[i]) {
                while i < chars.len() && is_inline_word_char(chars[i]) {
                    i += 1;
                }
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
            } else {
                while i < chars.len()
                    && !chars[i].is_whitespace()
                    && !is_inline_word_char(chars[i])
                {
                    i += 1;
                }
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
            }
        }
        self.inline_set_caret(i, extend_sel);
    }

    /// Select the word around `char_idx` (for double-click inside inline draft).
    pub fn inline_select_word_at(&mut self, char_idx: usize) {
        let Some(text) = self.inline_active_text() else {
            return;
        };
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            self.inline_caret_char = 0;
            self.inline_sel_anchor_char = None;
            return;
        }
        let mut idx = char_idx.min(chars.len());
        if idx == chars.len() {
            idx = chars.len() - 1;
        } else if chars[idx].is_whitespace() && idx > 0 && !chars[idx - 1].is_whitespace() {
            idx -= 1;
        }
        let kind = inline_char_class(chars[idx]);
        let mut lo = idx;
        while lo > 0 && inline_char_class(chars[lo - 1]) == kind {
            lo -= 1;
        }
        let mut hi = idx + 1;
        while hi < chars.len() && inline_char_class(chars[hi]) == kind {
            hi += 1;
        }
        self.inline_sel_anchor_char = Some(lo);
        self.inline_caret_char = hi;
    }

    /// 1-click natural editing directly inside an inserted speech passage:
    /// selects the clip (showing the compact 28px mini-bar), immediately enters inline edit
    /// at the exact clicked character inside `clip.inserted_speech.text`, and sets the
    /// selection anchor at `target_char` ready for drag selection.
    pub fn click_inserted_speech_word_in_layout(
        &mut self,
        layout: &EditorLayout,
        clip_id: &str,
        clicked_ctrl_idx: usize,
        click_x: f32,
    ) -> Option<f64> {
        let clicked_ctrl = layout.inspector_controls.get(clicked_ctrl_idx)?;
        let word_ordinal = layout.inspector_controls[..clicked_ctrl_idx]
            .iter()
            .filter(|c| {
                matches!(c.visual, ControlVisual::ProseWord { .. })
                    && c.action == InspectorControlAction::SelectInsertedSpeechClip(clip_id.to_owned())
            })
            .count();
        let clip = self
            .doc
            .timeline
            .clips
            .iter()
            .find(|c| c.id == clip_id && c.is_synth_speech())
            .cloned()?;
        let tl_start = clip.timeline_start_sec;
        let full_text = clip
            .inserted_speech
            .as_ref()
            .map(|m| m.text.as_str())
            .unwrap_or("");
        let word_char_start = synth_word_char_offset_in_clip(full_text, word_ordinal);
        let target_char = hit_test_inline_char_in_segment(
            &clicked_ctrl.label,
            clicked_ctrl.rect,
            word_char_start,
            click_x,
        )
        .min(full_text.chars().count());
        if !self.begin_inline_edit_inserted_clip(clip_id) {
            return None;
        }
        self.inline_caret_char = target_char;
        self.inline_sel_anchor_char = Some(target_char);
        Some(tl_start)
    }

    /// Seamless edge exit when pressing `Left` at char 0 or `Right` at end of an unmodified
    /// existing inserted speech clip: closes inline edit and places the normal transcript caret
    /// right next to the clip (`dir < 0` -> word before clip, `dir > 0` -> word after clip).
    pub fn exit_inline_edit_to_adjacent_normal_word(&mut self, dir: i32) -> Option<f64> {
        if self.focused_input != Some(InputFocusTarget::InsertedClipEditText) {
            return None;
        }
        let cid = self.selected_inserted_clip_id.clone()?;
        let orig_text = self
            .doc
            .timeline
            .clips
            .iter()
            .find(|c| c.id == cid)
            .and_then(|c| c.inserted_speech.as_ref())
            .map(|m| m.text.as_str())?;
        if self.inserted_clip_edit_text != orig_text {
            return None;
        }
        let lane = self.caption_settings.caption_lane.clone();
        let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
        let first_synth = words.iter().position(|w| w.clip_id.as_deref() == Some(cid.as_str()))?;
        let last_synth = words.iter().rposition(|w| w.clip_id.as_deref() == Some(cid.as_str()))?;
        let target = if dir < 0 {
            words[..first_synth].iter().rev().find(|w| !w.is_synth)
        } else {
            words[last_synth + 1..].iter().find(|w| !w.is_synth)
        }?;
        self.focused_input = None;
        self.selected_inserted_clip_id = None;
        self.inline_caret_char = 0;
        self.inline_sel_anchor_char = None;
        self.selected_transcript_word_id = Some(target.word_id.clone());
        self.transcript_selection_anchor_id = Some(target.word_id.clone());
        self.transcript_prose_selected_ids = vec![target.word_id.clone()];
        self.transcript_word_edit_draft = target.text.clone();
        // Stepping LEFT into the preceding word lands on its RIGHT edge; stepping RIGHT lands on LEFT edge.
        let on_left = dir > 0;
        self.transcript_caret_on_left = on_left;
        self.transcript_insert_side_after = !on_left;
        Some(if on_left {
            target.timeline_start_sec
        } else {
            target.timeline_end_sec
        })
    }

    pub fn has_clearable_timeline_regions(&self) -> bool {
        !self.doc.zoom_ranges.is_empty()
            || !self.doc.timeline.trim_ranges.is_empty()
            || !self.doc.timeline.speed_ranges.is_empty()
            || !self.doc.annotations.is_empty()
            || openscreen_core::layout_regions::has_layout_lane(&self.doc)
    }

    pub fn sync_edit_clip_crop_px_drafts(&mut self) {
        let vw = self.edit_clip_video_w.max(1) as f32;
        let vh = self.edit_clip_video_h.max(1) as f32;
        self.edit_clip_crop_x_draft = format!("{}", (self.edit_clip_crop_x * vw).round() as i32);
        self.edit_clip_crop_y_draft = format!("{}", (self.edit_clip_crop_y * vh).round() as i32);
        self.edit_clip_crop_w_draft = format!("{}", (self.edit_clip_crop_w * vw).round() as i32);
        self.edit_clip_crop_h_draft = format!("{}", (self.edit_clip_crop_h * vh).round() as i32);
    }

    pub fn commit_edit_clip_crop_px_field(&mut self, field: EditClipCropField) {
        let vw = self.edit_clip_video_w.max(1) as f32;
        let vh = self.edit_clip_video_h.max(1) as f32;
        let raw = match field {
            EditClipCropField::X => self.edit_clip_crop_x_draft.trim(),
            EditClipCropField::Y => self.edit_clip_crop_y_draft.trim(),
            EditClipCropField::W => self.edit_clip_crop_w_draft.trim(),
            EditClipCropField::H => self.edit_clip_crop_h_draft.trim(),
        };
        if let Ok(px) = raw.parse::<f32>() {
            if px.is_finite() {
                match field {
                    EditClipCropField::X => {
                        let nx = (px / vw).clamp(0.0, (1.0 - self.edit_clip_crop_w).max(0.0));
                        self.edit_clip_crop_x = nx;
                    }
                    EditClipCropField::Y => {
                        let ny = (px / vh).clamp(0.0, (1.0 - self.edit_clip_crop_h).max(0.0));
                        self.edit_clip_crop_y = ny;
                    }
                    EditClipCropField::W => {
                        let nw = (px / vw).clamp(0.05, (1.0 - self.edit_clip_crop_x).max(0.05));
                        self.edit_clip_crop_w = nw;
                        if let Some(ratio) = self.edit_clip_crop_ratio {
                            let target_h = (nw * vw / ratio.max(0.1)) / vh;
                            self.edit_clip_crop_h = target_h.clamp(0.05, (1.0 - self.edit_clip_crop_y).max(0.05));
                        }
                    }
                    EditClipCropField::H => {
                        let nh = (px / vh).clamp(0.05, (1.0 - self.edit_clip_crop_y).max(0.05));
                        self.edit_clip_crop_h = nh;
                        if let Some(ratio) = self.edit_clip_crop_ratio {
                            let target_w = (nh * vh * ratio.max(0.1)) / vw;
                            self.edit_clip_crop_w = target_w.clamp(0.05, (1.0 - self.edit_clip_crop_x).max(0.05));
                        }
                    }
                }
            }
        }
        self.sync_edit_clip_crop_px_drafts();
    }

    pub fn nudge_edit_clip_crop_px(&mut self, dx_px: f32, dy_px: f32) {
        let vw = self.edit_clip_video_w.max(1) as f32;
        let vh = self.edit_clip_video_h.max(1) as f32;
        self.edit_clip_crop_x = (self.edit_clip_crop_x + dx_px / vw).clamp(0.0, (1.0 - self.edit_clip_crop_w).max(0.0));
        self.edit_clip_crop_y = (self.edit_clip_crop_y + dy_px / vh).clamp(0.0, (1.0 - self.edit_clip_crop_h).max(0.0));
        self.sync_edit_clip_crop_px_drafts();
    }

    pub fn sync_cursor_click_sound_to_doc(&mut self) {
        set_legacy_editor_field(
            &mut self.doc,
            "cursorClickSound",
            serde_json::json!(self.cursor_click_sound),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "cursorClickSoundGainDb",
            serde_json::json!(self.cursor_click_volume_db.clamp(-24.0, 0.0)),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "cursorAsArrow",
            serde_json::json!(self.cursor_as_arrow),
        );
        self.dirty = true;
        self.scene_dirty = true;
    }

    pub fn apply_keystroke_settings_with_undo(
        &mut self,
        next: openscreen_core::keystrokes::KeystrokeOverlaySettings,
    ) {
        if self
            .history
            .apply(
                &mut self.doc,
                DocumentCommand::SetKeystrokeSettings {
                    settings: next.clone(),
                },
            )
            .is_ok()
        {
            self.keystroke_settings = openscreen_core::keystrokes::read_keystroke_settings(&self.doc);
            self.dirty = true;
            self.scene_dirty = true;
            self.bump_doc_revision();
        }
    }

    pub fn export_is_busy(&self) -> bool {
        matches!(
            self.export_phase,
            ExportPhase::Configuring | ExportPhase::Rendering | ExportPhase::Writing
        )
    }

    pub fn current_export_fingerprint(&self) -> openscreen_app::sharing::ExportRenderFingerprint {
        openscreen_app::sharing::ExportRenderFingerprint {
            doc_fingerprint: Self::compute_export_doc_fingerprint(&self.doc),
            format: self.export_format.clone(),
            quality: self.export_quality.clone(),
            fps: self.export_fps,
            gif_size_id: self.export_gif_size.id().to_string(),
            gif_loop: self.export_gif_loop,
            aspect_ratio: self.aspect_ratio.clone(),
            mute_recording: self.mute_recording,
            include_credit: self.export_credit,
        }
    }

    /// Render-relevant document fingerprint that ignores non-visual save metadata
    /// (`project.updated_at` / `project.created_at`) so autosave does not spuriously
    /// invalidate the smart render cache when the user closes and reopens Export.
    fn compute_export_doc_fingerprint(doc: &AxcutDocument) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        if let Ok(mut val) = serde_json::to_value(doc) {
            if let Some(proj) = val.get_mut("project").and_then(|v| v.as_object_mut()) {
                proj.remove("updated_at");
                proj.remove("updatedAt");
                proj.remove("created_at");
                proj.remove("createdAt");
            }
            if let Ok(raw) = serde_json::to_string(&val) {
                raw.hash(&mut hasher);
                return hasher.finish();
            }
        }
        Self::compute_doc_fingerprint(doc)
    }

    pub fn can_reuse_current_export(&self) -> bool {
        openscreen_app::sharing::can_reuse_export_verified(
            &self.current_export_fingerprint(),
            self.export_last_fingerprint.as_ref(),
            self.export_last_output_path.as_deref(),
            self.export_last_file_stamp,
        )
    }

    pub fn export_active_summary_badge(&self) -> String {
        let fr = self.locale.starts_with("fr");
        self.current_export_fingerprint().summary_badge(fr)
    }

    pub fn export_done_summary_badge(&self) -> String {
        let fr = self.locale.starts_with("fr");
        self.export_last_fingerprint
            .as_ref()
            .map(|fp| fp.summary_badge(fr))
            .unwrap_or_else(|| self.current_export_fingerprint().summary_badge(fr))
    }

    pub fn reset_export_modal_state(&mut self) {
        self.export_phase = ExportPhase::Idle;
        self.export_running = false;
        self.export_current_frame = 0;
        self.export_total_frames = 0;
        self.export_elapsed_sec = 0.0;
        self.export_video_duration_s = 0.0;
        self.export_output_bytes = 0;
        self.export_error_message = None;
        self.export_cancel_pending = false;
        self.export_star_prompt_visible = false;
        self.export_pending_destination = None;
        self.reset_share_state();
    }

    pub fn reset_share_state(&mut self) {
        self.share_phase = SharePhase::Idle;
        self.share_provider = None;
        self.share_uploaded_bytes = 0;
        self.share_total_bytes = 0;
        self.share_url = None;
        self.share_error_message = None;
        self.share_oauth_missing = false;
        self.export_copy_feedback = None;
        self.export_copy_failed = false;
    }

    pub fn refresh_google_share_status(&mut self, store: &dyn openscreen_core::secrets::SecretStore) {
        self.share_google_drive_connected = openscreen_app::sharing::is_provider_connected(
            store,
            openscreen_app::sharing::ShareProvider::GoogleDrive,
        );
        self.share_google_youtube_connected = openscreen_app::sharing::is_provider_connected(
            store,
            openscreen_app::sharing::ShareProvider::YouTubeUnlisted,
        );
        self.share_google_connected =
            self.share_google_drive_connected || self.share_google_youtube_connected;
    }

    pub fn share_is_busy(&self) -> bool {
        matches!(self.share_phase, SharePhase::Authorizing | SharePhase::Uploading)
    }

    pub fn sync_stt_vocabulary_to_doc(&mut self) {
        let trimmed = self.stt_vocabulary.trim();
        if trimmed.is_empty() {
            remove_legacy_editor_field(&mut self.doc, "sttVocabulary");
        } else {
            set_legacy_editor_field(&mut self.doc, "sttVocabulary", serde_json::json!(trimmed));
        }
        self.dirty = true;
    }

    pub fn open_edit_clip(&mut self, clip_id: Option<&str>) {
        let target = clip_id
            .and_then(|id| self.doc.timeline.clips.iter().find(|c| c.id == id))
            .or_else(|| {
                self.selected_id
                    .as_deref()
                    .and_then(|id| self.doc.timeline.clips.iter().find(|c| c.id == id))
            })
            .or_else(|| {
                let t = self.timeline_sec;
                self.doc
                    .timeline
                    .clips
                    .iter()
                    .find(|c| t >= c.timeline_start_sec && t <= c.timeline_end_sec)
            })
            .or_else(|| self.doc.timeline.clips.first())
            .cloned();

        let Some(clip) = target else {
            self.status_banner = Some(
                self.tr_bi("editor.editClipDialog.noClip", "No clip on timeline", "Aucun clip sur la timeline")
                    .to_string(),
            );
            return;
        };

        let end_src = clip
            .source_end_sec
            .unwrap_or(clip.source_start_sec + (clip.timeline_end_sec - clip.timeline_start_sec).max(0.5));
        let asset_dur = self
            .doc
            .assets
            .iter()
            .find(|a| a.id == clip.asset_id)
            .and_then(|a| a.duration_sec)
            .unwrap_or(end_src)
            .max(end_src)
            .max(0.5);

        self.editing_clip_id = Some(clip.id.clone());
        self.selected_id = Some(clip.id.clone());
        self.edit_clip_source_start_sec = clip.source_start_sec.clamp(0.0, (asset_dur - 0.2).max(0.0));
        let min_end = self.edit_clip_source_start_sec + 0.2;
        self.edit_clip_source_end_sec = end_src.clamp(min_end, asset_dur.max(min_end));
        self.edit_clip_orig_dur_sec = asset_dur;
        self.edit_clip_rotation_deg = match clip.rotation.unwrap_or(0) % 360 {
            90 => 90,
            180 => 180,
            270 => 270,
            _ => 0,
        };
        let crop = clip.crop_region.unwrap_or(Self::FULL_CROP).rotated(self.edit_clip_rotation_deg);
        self.edit_clip_crop_x = crop.x as f32;
        self.edit_clip_crop_y = crop.y as f32;
        self.edit_clip_crop_w = crop.width as f32;
        self.edit_clip_crop_h = crop.height as f32;
        let (vw, vh) = self
            .doc
            .assets
            .iter()
            .find(|a| a.id == clip.asset_id)
            .and_then(|a| a.video.as_ref())
            .filter(|v| v.width > 0 && v.height > 0)
            .map(|v| (v.width, v.height))
            .unwrap_or((1920, 1080));
        self.edit_clip_video_w = vw;
        self.edit_clip_video_h = vh;
        self.edit_clip_playhead_sec = self
            .edit_clip_source_start_sec
            .max(0.0)
            .min(self.edit_clip_source_end_sec);
        self.edit_clip_crop_ratio = None;
        self.edit_clip_playing = false;
        self.sync_edit_clip_crop_px_drafts();
        self.dialog = ActiveDialog::EditClip;
        self.dialog_scroll_y = 0.0;
        self.clip_picker_open = false;
        self.app_menu_open = false;
        self.presets_menu_open = false;
    }

    const FULL_CROP: AxcutClipCropRegion = AxcutClipCropRegion {
        x: 0., y: 0., width: 1., height: 1.,
    };

    // The drag handles and pixel inputs address the picture as displayed.
    // Keep an untouched source crop verbatim, including on rotation-only edits.
    fn edit_clip_source_crop(&self, clip: &AxcutClip) -> Option<AxcutClipCropRegion> {
        let crop = AxcutClipCropRegion {
            x: self.edit_clip_crop_x.into(),
            y: self.edit_clip_crop_y.into(),
            width: self.edit_clip_crop_w.into(),
            height: self.edit_clip_crop_h.into(),
        }.rotated(360 - self.edit_clip_rotation_deg % 360);
        let same = |other: AxcutClipCropRegion| {
            (crop.x - other.x).abs() < 1e-6
                && (crop.y - other.y).abs() < 1e-6
                && (crop.width - other.width).abs() < 1e-6
                && (crop.height - other.height).abs() < 1e-6
        };
        if same(clip.crop_region.unwrap_or(Self::FULL_CROP)) {
            return clip.crop_region;
        }
        (!same(Self::FULL_CROP)).then_some(crop)
    }

    pub fn edit_clip_is_dirty(&self) -> bool {
        let clip = self
            .editing_clip_id
            .as_deref()
            .and_then(|cid| self.doc.timeline.clips.iter().find(|c| c.id == cid))
            .or_else(|| self.doc.timeline.clips.first());
        let Some(clip) = clip else {
            return false;
        };
        let orig_start = clip.source_start_sec;
        let orig_end = clip
            .source_end_sec
            .unwrap_or(clip.source_start_sec + (clip.timeline_end_sec - clip.timeline_start_sec).max(0.5));
        let orig_rot = match clip.rotation.unwrap_or(0) % 360 {
            90 => 90,
            180 => 180,
            270 => 270,
            _ => 0,
        };
        (self.edit_clip_source_start_sec - orig_start).abs() > 0.02
            || (self.edit_clip_source_end_sec - orig_end).abs() > 0.02
            || self.edit_clip_source_crop(clip) != clip.crop_region
            || self.edit_clip_rotation_deg != orig_rot
    }

    pub fn hydrate_settings(
        &mut self,
        config_dir: PathBuf,
        vault: &dyn openscreen_core::secrets::SecretStore,
    ) {
        self.settings_dir = config_dir.clone();
        self.panel_sizes = crate::panel_resize::PanelSizes::load(&config_dir);
        let loaded = crate::settings_store::load_persisted_settings(&config_dir);
        self.allow_agent_edits = loaded
            .llm_config
            .allow_agent_edits
            .unwrap_or(loaded.mcp_settings.allow_edits);

        self.whisper_model_idx = WHISPER_MODELS
            .iter()
            .position(|m| m.eq_ignore_ascii_case(&loaded.tts_audio_config.whisper_model))
            .unwrap_or(1);
        self.stt_language = loaded.tts_audio_config.stt_language.clone();
        self.media_transcript_lang = self.stt_language.clone();
        self.auto_transcribe_import = loaded.tts_audio_config.auto_transcribe_import;
        // `voice_enhance_enabled` is strictly per-project (`legacyEditor.voiceEnhance`, default false);
        // never let global `tts-config.json` bleed into an open project's Voice Enhance state.
        // `mute_recording` is strictly per-project (`legacyEditor.recordingMuted`, default false);
        // never let global `tts-config.json` overwrite an open project's mute state.
        let saved_tts_enabled =
            crate::settings_store::is_tts_provider_enabled(&loaded.tts_audio_config.tts_provider);
        self.tts_provider_idx = if saved_tts_enabled {
            crate::settings_store::TTS_PROVIDER_SPECS
                .iter()
                .position(|(id, _, _, _)| *id == loaded.tts_audio_config.tts_provider)
                .unwrap_or_else(crate::settings_store::default_tts_provider_index)
        } else {
            crate::settings_store::default_tts_provider_index()
        };
        let (hydrated_tts_id, _, hydrated_def_voice, _) =
            crate::settings_store::TTS_PROVIDER_SPECS[self.tts_provider_idx];
        self.tts_voice = if !saved_tts_enabled || loaded.tts_audio_config.tts_voice.trim().is_empty()
        {
            hydrated_def_voice.to_string()
        } else {
            loaded.tts_audio_config.tts_voice.clone()
        };
        self.transcript_insert_provider = hydrated_tts_id.to_owned();
        self.transcript_insert_voice = self.tts_voice.clone();
        self.inserted_clip_edit_provider = hydrated_tts_id.to_owned();
        self.inserted_clip_edit_voice = self.tts_voice.clone();
        self.elevenlabs_model_id = if loaded.tts_audio_config.elevenlabs_model_id.trim().is_empty() {
            crate::settings_store::DEFAULT_ELEVENLABS_TTS_MODEL_ID.to_owned()
        } else {
            loaded.tts_audio_config.elevenlabs_model_id.clone()
        };
        self.fal_voice_model = if loaded.tts_audio_config.fal_voice_model.trim().is_empty() {
            crate::settings_store::DEFAULT_FAL_VOICE_MODEL_ID.to_owned()
        } else {
            loaded.tts_audio_config.fal_voice_model.clone()
        };
        self.fal_video_model = if loaded.tts_audio_config.fal_video_model.trim().is_empty() {
            crate::settings_store::DEFAULT_FAL_VIDEO_MODEL_ID.to_owned()
        } else {
            loaded.tts_audio_config.fal_video_model.clone()
        };
        self.fal_video_resolution = crate::settings_store::fal_normalize_video_resolution(
            &loaded.tts_audio_config.fal_video_resolution,
        )
        .to_owned();
        self.fal_lipsync_mode = crate::settings_store::fal_normalize_lipsync_mode(
            &loaded.tts_audio_config.fal_lipsync_mode,
        )
        .to_owned();
        self.fal_minimax_voice_id = loaded
            .tts_audio_config
            .fal_minimax_voice_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let models_dir = config_dir.join("models");
        self.stt_status = crate::settings_store::probe_stt_runtime(&models_dir).summary;
        self.mcp_server_enabled = loaded.mcp_settings.enabled;
        self.mcp_port_draft = loaded.mcp_settings.port.to_string();
        self.mcp_status.enabled = loaded.mcp_settings.enabled;
        self.mcp_status.allow_edits = loaded.mcp_settings.allow_edits;
        self.mcp_status.port = loaded.mcp_settings.port;
        self.mcp_status.token =
            crate::mcp_runtime::load_or_create_mcp_token(vault, &config_dir);
        self.style_presets = crate::presets_store::StylePresetStore::new(&config_dir).list();
        self.load_project_chat();
        self.shortcuts = crate::shortcuts_store::ShortcutMap::load(&config_dir);
        self.recordings_dir_override = loaded
            .recordings_dir
            .as_deref()
            .or(loaded.recording_prefs.recordings_dir.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let cd = if loaded.rec_countdown_sec > 0 {
            loaded.rec_countdown_sec
        } else {
            loaded.recording_prefs.countdown_sec
        };
        self.rec_countdown_sec = if cd >= 3 { 3 } else { 0 };
        self.rec_system_audio = loaded.recording_prefs.system_audio;
        self.rec_mic = loaded.recording_prefs.mic_enabled;
        self.rec_camera = loaded.recording_prefs.camera_enabled;
        self.rec_editable_cursor = loaded.recording_prefs.editable_cursor;
        self.rec_auto_zoom = loaded.recording_prefs.auto_zoom;
        self.rec_echo_cancellation = loaded.recording_prefs.echo_cancellation;
        self.rec_hide_icons = loaded.recording_prefs.hide_desktop_icons;
        self.rec_keystrokes_enabled = loaded.recording_prefs.keystroke_overlay_enabled;
        if !loaded.recording_prefs.camera_quality.trim().is_empty() {
            self.rec_camera_quality = loaded.recording_prefs.camera_quality.clone();
        }
        self.rec_preferred_mic_id = loaded
            .recording_prefs
            .mic_device_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        self.rec_preferred_cam_id = loaded
            .recording_prefs
            .cam_device_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        self.successful_exports = loaded.successful_exports;
        self.star_prompt_dismissed = loaded.star_prompt_dismissed;
        self.transport_clock = loaded.transport_clock;
        self.export_credit = loaded.export_credit;
        if let Some(loc) = loaded
            .recording_prefs
            .ui_locale
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.set_locale(loc);
        }
        self.refresh_credential_statuses(vault);
        self.acp.hydrate(&config_dir, self.fal_key_saved);
        self.allow_agent_edits = self.acp.config.allow_openscreen_edits;
    }

    /// Canonical output gain in dB (`-12.0..=+12.0 dB`), matching `compositor::audio::finish_audio`
    /// (`AUDIO_GAIN_DB_LIMIT`) and `legacyEditor.audioGainDb`.
    pub fn output_gain_db(&self) -> f32 {
        output_gain_pct_to_db(self.output_gain_pct)
    }

    /// Linear playback gain derived from `output_gain_pct` (`0..200%` -> `-12..+12 dB`),
    /// matching `compositor::audio::finish_audio`'s `10^(gain_db / 20)` curve.
    pub fn output_gain_linear(&self) -> f32 {
        output_gain_db_to_linear(self.output_gain_db())
    }

    pub fn effective_recordings_dir(&self) -> PathBuf {
        self.recordings_dir_override
            .clone()
            .unwrap_or_else(|| crate::recordings_store::default_recordings_dir(&self.settings_dir))
    }

    pub fn effective_projects_dir(&self) -> PathBuf {
        self.projects_dir_override
            .clone()
            .unwrap_or_else(|| self.effective_recordings_dir())
    }

    pub fn refresh_recordings_entries(&mut self) {
        let dir = self.effective_recordings_dir();
        self.recordings_entries = crate::recordings_store::scan_recordings_dir(&dir);
    }

    pub fn is_acp_ready_or_connected(&self) -> bool {
        self.acp.is_ready_or_connected()
    }

    /// Apply one normalized [`openscreen_acp::AcpEvent`] from `AcpChatController::poll_events()`,
    /// synchronizing `chat_running`, persisting completed/errored turns to `chat_sessions`,
    /// and returning the reducer side-effect.
    pub fn apply_acp_event(
        &mut self,
        ev: openscreen_acp::AcpEvent,
    ) -> crate::acp_ui::AcpReduceEffect {
        let eff = self.acp.apply_event(ev);
        self.chat_running = self.acp.streaming;
        if matches!(eff, crate::acp_ui::AcpReduceEffect::TurnFinalized { .. }) {
            let now = crate::capture::utc_iso_now();
            self.acp
                .sync_to_session_record(self.chat_sessions.active_session_mut(), &now);
            self.chat_history = self.chat_sessions.active_session().messages.clone();
            if let Err(err) = self.chat_sessions.save(&self.settings_dir) {
                eprintln!("[ui_model] chat_sessions save failed: {err:#}");
            }
        }
        eff
    }

    pub fn refresh_credential_statuses(&mut self, vault: &dyn openscreen_core::secrets::SecretStore) {
        let has_fal_tts = crate::settings_store::resolve_tts_api_key(vault, "fal")
            .ok()
            .and_then(|(s, _)| s)
            .is_some_and(|s| !s.expose().trim().is_empty());
        let has_fal_legacy = openscreen_core::secrets::resolve_provider_api_key(
            vault,
            "fal",
            &["FAL_KEY", "FAL_API_KEY"],
        )
        .ok()
        .and_then(|(s, _)| s)
        .is_some_and(|s| !s.expose().trim().is_empty());
        self.fal_key_saved = has_fal_tts || has_fal_legacy;
        self.acp.detection.has_fal_key = self.fal_key_saved;

        let (tts_id, _, _, is_local) = crate::settings_store::TTS_PROVIDER_SPECS
            [self.tts_provider_idx % crate::settings_store::TTS_PROVIDER_SPECS.len()];
        self.settings_tts_key_status = if is_local {
            let (available, status) = crate::settings_store::probe_local_tts_runtime(tts_id);
            if available { Ok(status) } else { Err(status) }
        } else {
            match crate::settings_store::resolve_tts_api_key(vault, tts_id) {
                Ok((sec, src)) if sec.as_ref().is_some_and(|s| !s.is_empty()) => {
                    Ok(crate::settings_store::format_credential_status(&sec, src))
                }
                Ok(_) => Err("Not set".into()),
                Err(_) => Err("Vault error".into()),
            }
        };
    }

    pub fn to_persisted_settings(&self) -> crate::settings_store::PersistedNativeSettings {
        let (tts_id, _, _, _) = crate::settings_store::TTS_PROVIDER_SPECS
            [self.tts_provider_idx % crate::settings_store::TTS_PROVIDER_SPECS.len()];
        crate::settings_store::PersistedNativeSettings {
            llm_config: openscreen_core::secrets::LlmConfig {
                provider: self
                    .acp
                    .config
                    .harness_id
                    .clone()
                    .unwrap_or_else(|| "opencode".into()),
                model: self
                    .acp
                    .active_model_id
                    .clone()
                    .or_else(|| self.acp.config.model_id.clone())
                    .unwrap_or_default(),
                base_url: None,
                reasoning_effort: None,
                allow_agent_edits: Some(self.acp.config.allow_openscreen_edits),
            },
            mcp_settings: openscreen_core::secrets::McpSettings {
                enabled: self.mcp_server_enabled,
                port: self
                    .mcp_port_draft
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p >= 1024)
                    .unwrap_or(self.mcp_status.port),
                allow_edits: self.mcp_status.allow_edits,
            },
            audio_config: openscreen_core::secrets::AudioConfig {
                stt_language: (!self.stt_language.eq_ignore_ascii_case("auto"))
                    .then(|| self.stt_language.clone()),
                ..openscreen_core::secrets::AudioConfig::default()
            },
            tts_audio_config: crate::settings_store::NativeTtsAudioConfig {
                tts_provider: tts_id.to_string(),
                tts_voice: self.tts_voice.clone(),
                elevenlabs_model_id: self.elevenlabs_model_id.clone(),
                fal_voice_model: self.fal_voice_model.clone(),
                fal_video_model: self.fal_video_model.clone(),
                fal_video_resolution: self.fal_video_resolution.clone(),
                fal_lipsync_mode: self.fal_lipsync_mode.clone(),
                fal_minimax_voice_id: self.fal_minimax_voice_id.clone(),
                whisper_model: WHISPER_MODELS[self.whisper_model_idx % WHISPER_MODELS.len()]
                    .to_string(),
                stt_language: self.stt_language.clone(),
                auto_transcribe_import: self.auto_transcribe_import,
                voice_enhance_enabled: self.voice_enhance_enabled,
                // Keep global tts-config.json clean; mute state lives per-project in `legacyEditor.recordingMuted`.
                mute_recording: false,
            },
            recordings_dir: self
                .recordings_dir_override
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            rec_countdown_sec: self.rec_countdown_sec,
            recording_prefs: crate::settings_store::RecordingPrefs {
                system_audio: self.rec_system_audio,
                mic_enabled: self.rec_mic,
                camera_enabled: self.rec_camera,
                mic_device_id: self
                    .rec_mic_device_ids
                    .get(self.rec_mic_device_idx)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(|| self.rec_preferred_mic_id.clone()),
                cam_device_id: self
                    .rec_cam_device_ids
                    .get(self.rec_cam_device_idx)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(|| self.rec_preferred_cam_id.clone()),
                camera_quality: self.rec_camera_quality.clone(),
                editable_cursor: self.rec_editable_cursor,
                auto_zoom: self.rec_auto_zoom,
                hide_desktop_icons: self.rec_hide_icons,
                keystroke_overlay_enabled: self.rec_keystrokes_enabled,
                echo_cancellation: self.rec_echo_cancellation,
                countdown_sec: self.rec_countdown_sec,
                recordings_dir: self
                    .recordings_dir_override
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
                ui_locale: Some(self.locale.clone()),
                ui_theme: Some(
                    match self.theme {
                        ThemeMode::Light => "light",
                        ThemeMode::Dark => "dark",
                    }
                    .to_string(),
                ),
            },
            successful_exports: self.successful_exports,
            star_prompt_dismissed: self.star_prompt_dismissed,
            transport_clock: self.transport_clock,
            export_credit: self.export_credit,
        }
    }

    pub fn sync_caption_settings_to_doc(&mut self) {
        self.caption_settings = self.caption_settings.clone().clamped();
        self.captions_enabled = self.caption_settings.enabled;
        self.caption_language = self
            .caption_settings
            .language
            .clone()
            .unwrap_or_else(|| "Original".into());
        self.caption_style_idx = self
            .caption_settings
            .active_style_id()
            .and_then(|id| {
                openscreen_core::captions::CAPTION_STYLE_NAMES
                    .iter()
                    .position(|s| *s == id)
            })
            .unwrap_or(self.caption_style_idx);
        openscreen_core::captions::write_caption_settings(&mut self.doc, &self.caption_settings);
        self.dirty = true;
        self.scene_dirty = true;
    }

    pub fn apply_style_preset_entry(&mut self, entry: &crate::presets_store::StylePresetEntry) {
        let prev = self.doc.clone();
        let a = &entry.appearance;
        self.wallpaper_value = a.wallpaper_value.clone();
        self.bg_tab = if self.wallpaper_value.starts_with("linear-gradient(")
            || self.wallpaper_value.starts_with("radial-gradient(")
            || self.wallpaper_value.starts_with("conic-gradient(")
        {
            BgTabKind::Gradient
        } else if self.wallpaper_value.starts_with('#') {
            BgTabKind::Color
        } else {
            BgTabKind::Image
        };
        self.wallpaper_motion = a.wallpaper_motion;
        self.bg_blur_pct = a.bg_blur_pct.clamp(0.0, 100.0);
        self.aspect_ratio = a.aspect_ratio.clone();
        self.frame_style = a.frame_style;
        self.frame_theme = a.frame_theme;
        self.shadow_level = a.shadow_level;
        self.padding_pct = a.padding_pct.clamp(0.0, 100.0);
        self.roundness_px = a.roundness_px.clamp(0.0, 48.0);
        self.motion_blur_pct = a.motion_blur_pct.clamp(0.0, 100.0);
        self.cam_layout_preset = a.cam_preset;
        self.cam_pip_enabled = a.cam_preset != CamLayoutPreset::NoWebcam;
        self.cam_mask_shape = a.cam_shape;
        self.cam_anchor = a.cam_anchor;
        self.cam_corner = match a.cam_anchor {
            CamAnchorKind::TopLeft | CamAnchorKind::Top | CamAnchorKind::Left => {
                CamCornerKind::TopLeft
            }
            CamAnchorKind::TopRight | CamAnchorKind::Right => CamCornerKind::TopRight,
            CamAnchorKind::BottomLeft | CamAnchorKind::Bottom => CamCornerKind::BottomLeft,
            CamAnchorKind::BottomRight => CamCornerKind::BottomRight,
        };
        self.cam_size_pct = a.cam_size_pct.clamp(12.0, 50.0);
        self.cam_bg_mode = a.cam_bg_mode;
        self.cam_shadow_level = a.cam_shadow;
        if let Some(t) = crate::settings_store::CURSOR_THEME_IDS
            .iter()
            .find(|(id, _)| *id == a.cursor_theme)
            .map(|(id, _)| *id)
        {
            self.cursor_theme = t.to_owned();
        }
        self.cursor_size_pct = a.cursor_size.clamp(25.0, 300.0);
        self.cursor_smoothing = a.cursor_smooth;
        self.cursor_3d = a.cursor_3d;
        self.cursor_click_bounce = a.click_bounce;
        self.click_impact = a.click_impact;
        self.lut_custom_path = a.lut_custom_path.clone();
        self.lut_preset = if self.lut_custom_path.is_some() {
            openscreen_core::lut::LUT_PRESET_CUSTOM.to_owned()
        } else {
            a.lut_preset
                .as_deref()
                .filter(|id| openscreen_core::lut::is_builtin_lut_id(id))
                .unwrap_or(openscreen_core::lut::LUT_PRESET_NONE)
                .to_owned()
        };
        self.lut_intensity_pct = (a.lut_intensity.clamp(0.0, 1.0) * 100.0).round();

        remove_legacy_editor_field(&mut self.doc, "wallpaperGradient");
        set_legacy_editor_field(&mut self.doc, "wallpaper", serde_json::json!(self.wallpaper_value));
        let motion_str = match self.wallpaper_motion {
            WallpaperMotionKind::None => "none",
            WallpaperMotionKind::Drift => "drift",
            WallpaperMotionKind::Aurora => "aurora",
            WallpaperMotionKind::Waves => "waves",
        };
        set_legacy_editor_field(&mut self.doc, "wallpaperMotion", serde_json::json!(motion_str));
        set_legacy_editor_field(
            &mut self.doc,
            "backgroundBlur",
            serde_json::json!((self.bg_blur_pct / 100.0) as f64),
        );
        let ratio_str = if self.aspect_ratio.eq_ignore_ascii_case("auto") {
            "auto".to_string()
        } else {
            self.aspect_ratio.clone()
        };
        set_legacy_editor_field(&mut self.doc, "aspectRatio", serde_json::json!(ratio_str));
        let frame_str = match self.frame_style {
            FrameStyleKind::None => "none",
            FrameStyleKind::Window => "window",
            FrameStyleKind::Browser => "monitor",
            FrameStyleKind::Laptop => "laptop",
            FrameStyleKind::Phone => "phone",
        };
        let frame_theme_str = match self.frame_theme {
            FrameThemeKind::Dark => "dark",
            FrameThemeKind::Light => "light",
        };
        let shadow_val = self.shadow_level.intensity();
        set_legacy_editor_field(&mut self.doc, "frame", serde_json::json!(frame_str));
        set_legacy_editor_field(&mut self.doc, "frameTheme", serde_json::json!(frame_theme_str));
        set_legacy_editor_field(&mut self.doc, "shadowIntensity", serde_json::json!(shadow_val));
        set_legacy_editor_field(&mut self.doc, "padding", serde_json::json!(self.padding_pct as f64));
        set_legacy_editor_field(&mut self.doc, "borderRadius", serde_json::json!(self.roundness_px as f64));
        set_legacy_editor_field(
            &mut self.doc,
            "motionBlurAmount",
            serde_json::json!((self.motion_blur_pct / 100.0) as f64),
        );
        set_legacy_editor_field(&mut self.doc, "lutPreset", serde_json::json!(self.lut_preset));
        if let Some(cp) = self.lut_custom_path.as_deref() {
            set_legacy_editor_field(&mut self.doc, "lutCustomPath", serde_json::json!(cp));
        } else {
            remove_legacy_editor_field(&mut self.doc, "lutCustomPath");
        }
        set_legacy_editor_field(
            &mut self.doc,
            "lutIntensity",
            serde_json::json!((self.lut_intensity_pct / 100.0) as f64),
        );
        self.sync_camera_to_doc();
        set_legacy_editor_field(&mut self.doc, "cursorTheme", serde_json::json!(self.cursor_theme));
        set_legacy_editor_field(
            &mut self.doc,
            "cursorSize",
            serde_json::json!((self.cursor_size_pct / 50.0) as f64),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "cursorSmoothing",
            serde_json::json!(if self.cursor_smoothing { 0.3 } else { 0.0 }),
        );
        set_legacy_editor_field(&mut self.doc, "cursorModel3d", serde_json::json!(self.cursor_3d));
        set_legacy_editor_field(
            &mut self.doc,
            "cursorClickBounce",
            serde_json::json!(if self.cursor_click_bounce { 1.0 } else { 0.0 }),
        );
        set_legacy_editor_field(&mut self.doc, "cursorClickImpact", serde_json::json!(self.click_impact));
        if let Some(lp) = a.loudness_preset {
            self.loudness_preset = lp;
            set_legacy_editor_field(&mut self.doc, "loudnessPreset", serde_json::json!(lp.as_str()));
            match lp.target_lufs() {
                Some(lufs) => set_legacy_editor_field(
                    &mut self.doc,
                    "loudnessTargetLufs",
                    serde_json::json!(lufs),
                ),
                None => set_legacy_editor_field(
                    &mut self.doc,
                    "loudnessTargetLufs",
                    serde_json::Value::Null,
                ),
            }
        }
        self.history.push_snapshot(format!("Apply preset: {}", entry.name), prev);
        self.presets_menu_open = false;
        self.preset_expanded_id = None;
        self.preset_inline_mode = crate::presets_store::PresetInlineMode::Idle;
        self.dirty = true;
        self.scene_dirty = true;
        self.status_banner = Some(format!("Preset applied: {}", entry.name));
    }

    pub fn reference_video_dims(&self) -> (u32, u32) {
        for clip in &self.doc.timeline.clips {
            if let Some(asset) = self.doc.assets.iter().find(|a| a.id == clip.asset_id) {
                if let Some(v) = &asset.video {
                    if v.width > 0 && v.height > 0 {
                        return (v.width, v.height);
                    }
                }
            }
        }
        (1920, 1080)
    }

    pub fn resolved_auto_aspect_ratio(&self) -> f32 {
        let mut screen = {
            let (rw, rh) = self.reference_video_dims();
            (rw as f32, rh as f32)
        };
        let mut has_cam = false;
        for clip in &self.doc.timeline.clips {
            if let Some(asset) = self.doc.assets.iter().find(|a| a.id == clip.asset_id) {
                has_cam = asset
                    .camera_track
                    .as_ref()
                    .is_some_and(|ct| ct.visible && !ct.source_path.trim().is_empty());
                if let Some(v) = &asset.video {
                    if v.width > 0 && v.height > 0 {
                        let cw = clip.crop_region.map_or(1.0, |c| c.width as f32).clamp(0.05, 1.0);
                        let ch = clip.crop_region.map_or(1.0, |c| c.height as f32).clamp(0.05, 1.0);
                        screen = (
                            (v.width as f32 * cw).round().max(2.0),
                            (v.height as f32 * ch).round().max(2.0),
                        );
                        break;
                    }
                }
            }
        }
        let scene_frame = match self.frame_style {
            FrameStyleKind::None => openscreen_core::scene::SceneFrame::None,
            FrameStyleKind::Window => openscreen_core::scene::SceneFrame::Window,
            FrameStyleKind::Browser => openscreen_core::scene::SceneFrame::Monitor,
            FrameStyleKind::Laptop => openscreen_core::scene::SceneFrame::Laptop,
            FrameStyleKind::Phone => openscreen_core::scene::SceneFrame::Phone,
        };
        let preset = if has_cam && self.cam_pip_enabled {
            self.cam_layout_preset.as_str()
        } else {
            "no-webcam"
        };
        openscreen_core::scene::auto_format_aspect(screen, preset, scene_frame, self.padding_pct)
    }

    pub fn auto_dims_label(&self) -> String {
        if let Some((w, h)) = openscreen_core::style_math::auto_format_dims(&self.doc) {
            return format!("{w}×{h}");
        }
        let (rw, rh) = self.reference_video_dims();
        let ratio = self.resolved_auto_aspect_ratio();
        let to_even = |val: f32| -> u32 { (((val / 2.0).round() * 2.0) as i32).max(2) as u32 };
        let long_side = to_even(rw.max(rh) as f32);
        let (w, h) = if ratio >= 1.0 {
            (long_side, to_even((long_side as f32) / ratio))
        } else {
            (to_even((long_side as f32) * ratio), long_side)
        };
        format!("{w}×{h}")
    }

    pub fn format_fill_available(&self) -> bool {
        let mut doc = self.doc.clone();
        set_legacy_editor_field(&mut doc, "aspectRatio", serde_json::json!(self.aspect_ratio));
        let frame_str = match self.frame_style {
            FrameStyleKind::None => "none",
            FrameStyleKind::Window => "window",
            FrameStyleKind::Browser => "monitor",
            FrameStyleKind::Laptop => "laptop",
            FrameStyleKind::Phone => "phone",
        };
        set_legacy_editor_field(&mut doc, "frame", serde_json::json!(frame_str));
        set_legacy_editor_field(
            &mut doc,
            "webcamLayoutPreset",
            serde_json::json!(self.cam_layout_preset.as_str()),
        );
        set_legacy_editor_field(
            &mut doc,
            "showWebcam",
            serde_json::json!(self.cam_layout_preset != CamLayoutPreset::NoWebcam),
        );
        openscreen_core::style_math::format_fill_availability(&doc).is_available()
    }

    pub fn original_format_infos(&self) -> Vec<(String, String)> {
        let formats = openscreen_core::style_math::collect_native_formats(&self.doc);
        if !formats.is_empty() {
            return formats
                .into_iter()
                .map(|f| {
                    let label = format!("{} · {}×{}", f.token, f.width, f.height);
                    (f.token, label)
                })
                .collect();
        }
        self.original_format_info().into_iter().collect()
    }

    pub fn original_format_info(&self) -> Option<(String, String)> {
        if let Some(first) = openscreen_core::style_math::collect_native_formats(&self.doc)
            .into_iter()
            .next()
        {
            let label = format!("{} · {}×{}", first.token, first.width, first.height);
            return Some((first.token, label));
        }
        let (rw, rh) = self.reference_video_dims();
        if rw == 0 || rh == 0 {
            return None;
        }
        fn gcd(mut a: u32, mut b: u32) -> u32 {
            while b != 0 {
                let t = b;
                b = a % b;
                a = t;
            }
            a.max(1)
        }
        let g = gcd(rw, rh);
        let token = format!("{}:{}", rw / g, rh / g);
        let label = format!("{token} · {rw}×{rh}");
        Some((token, label))
    }

    pub fn set_locale(&mut self, next_locale: &str) {
        self.locale = next_locale.to_string();
        let root = self.locale_bundle.locales_root.clone();
        self.locale_bundle = resolve_locale_bundle(root.as_deref(), next_locale);
    }

    pub fn tr<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.locale_bundle.get(key, fallback)
    }

    pub fn tr_bi<'a>(&'a self, key: &str, en: &'a str, fr: &'a str) -> &'a str {
        let fallback = if self.locale.starts_with("fr") { fr } else { en };
        self.locale_bundle.get(key, fallback)
    }

    pub fn tr_hint(&self, key: &str, shortcut: &str, en_fb: &str, fr_fb: &str) -> String {
        let raw = self.tr_bi(key, en_fb, fr_fb);
        raw.replace("{{key}}", shortcut)
    }

    pub fn tr_annotation_hint(&self) -> String {
        let k = self
            .shortcuts
            .binding_for(crate::shortcuts_store::ShortcutActionId::AddAnnotation)
            .format_keycap();
        self.tr_hint(
            "timeline.hints.pressAnnotation",
            &k,
            "Press {{key}} to add annotation",
            "Appuyez sur {{key}} pour ajouter une annotation",
        )
    }

    pub fn tr_speed_hint(&self) -> String {
        let k = self
            .shortcuts
            .binding_for(crate::shortcuts_store::ShortcutActionId::AddSpeed)
            .format_keycap();
        self.tr_hint(
            "timeline.hints.pressSpeed",
            &k,
            "Press {{key}} to add speed",
            "Appuyez sur {{key}} pour ajouter une vitesse",
        )
    }

    pub fn tr_trim_hint(&self) -> String {
        let k = self
            .shortcuts
            .binding_for(crate::shortcuts_store::ShortcutActionId::AddTrim)
            .format_keycap();
        self.tr_hint(
            "timeline.hints.pressTrim",
            &k,
            "Press {{key}} to add trim",
            "Appuyez sur {{key}} pour ajouter une coupe",
        )
    }

    pub fn tr_zoom_hint(&self) -> String {
        let k = self
            .shortcuts
            .binding_for(crate::shortcuts_store::ShortcutActionId::AddZoom)
            .format_keycap();
        self.tr_hint(
            "timeline.hints.pressZoom",
            &k,
            "Press {{key}} to add zoom",
            "Appuyez sur {{key}} pour ajouter un zoom",
        )
    }

    pub fn captions_label(&self) -> &str {
        if self.locale.starts_with("fr") { "Sous-titres" } else { self.tr("settings.captions.title", "Captions") }
    }

    pub fn mode_labels(&self) -> [&str; 3] {
        [
            self.tr("editor.topbar.modes.media", "Media"),
            self.tr("editor.topbar.modes.edit", "Edit"),
            self.tr("editor.topbar.modes.rec", "Record"),
        ]
    }

    pub fn tr_audio_hint(&self) -> String {
        let aud_k = self
            .shortcuts
            .binding_for(crate::shortcuts_store::ShortcutActionId::AddAudio)
            .format_keycap();
        if let Some(raw) = self
            .locale_bundle
            .strings
            .get("timeline.hints.importAudio")
            .filter(|s| !s.is_empty())
        {
            return raw.replace("{{key}}", &aud_k);
        }
        if self.locale.starts_with("en") {
            return format!("Press {aud_k} to import music or sound effects");
        }
        if self.locale.starts_with("fr") {
            return format!(
                "Appuyez sur {aud_k} pour importer de la musique ou un effet sonore"
            );
        }
        let localized = self.tr(
            "timeline.audio.importFileHint",
            "Bring in music or an audio file",
        );
        if is_rtl_locale(&self.locale) {
            format!("\u{2067}{localized} ({aud_k})\u{2069}")
        } else {
            format!("{localized} ({aud_k})")
        }
    }

    pub const TOOLTIP_OPEN_DELAY_MS: u64 = 400;
    pub const TOOLTIP_INSTANT_SWITCH_WINDOW_MS: u64 = 300;

    pub fn has_blocking_tooltip_overlay(&self) -> bool {
        self.active_drag.is_some() || self.floating_menu_open()
    }

    /// A menu or picker drawn above the panels. It owns every click and key.
    pub fn floating_menu_open(&self) -> bool {
        self.open_dropdown.is_some()
            || self.color_picker.is_some()
            || self.app_menu_open
            || self.presets_menu_open
            || self.auto_enhance_popover_open
            || self.add_audio_popover_open
            || self.layout_change_popover_open
            || self.clip_picker_open
    }

    /// Format a source asset's read-only transcript into wrapped preview lines for the Media detail drawer.
    pub fn media_detail_transcript_lines(&self, asset_id: &str, max_chars: usize) -> Vec<String> {
        let wrap_chars = max_chars.max(16);
        let tr_opt = self
            .doc
            .transcripts
            .iter()
            .find(|t| t.asset_id == asset_id)
            .or_else(|| self.doc.transcript.as_ref().filter(|t| t.asset_id == asset_id));
        let Some(tr) = tr_opt else {
            return Vec::new();
        };
        let mut raw_blocks: Vec<String> = Vec::new();
        if !tr.segments.is_empty() {
            for seg in &tr.segments {
                let text = seg.text.trim();
                if text.is_empty() {
                    continue;
                }
                raw_blocks.push(format!("[{}] {}", format_timecode(seg.start_sec.max(0.0)), text));
            }
        }
        if raw_blocks.is_empty() && !tr.words.is_empty() {
            let mut chunk_start = tr.words[0].start_sec.max(0.0);
            let mut chunk_words: Vec<&str> = Vec::new();
            for word in &tr.words {
                let text = word.text.trim();
                if text.is_empty() {
                    continue;
                }
                if chunk_words.is_empty() {
                    chunk_start = word.start_sec.max(0.0);
                }
                chunk_words.push(text);
                let ends_sentence = text.ends_with('.') || text.ends_with('!') || text.ends_with('?');
                if chunk_words.len() >= 14 || (chunk_words.len() >= 6 && ends_sentence) {
                    raw_blocks.push(format!(
                        "[{}] {}",
                        format_timecode(chunk_start),
                        chunk_words.join(" ")
                    ));
                    chunk_words.clear();
                }
            }
            if !chunk_words.is_empty() {
                raw_blocks.push(format!(
                    "[{}] {}",
                    format_timecode(chunk_start),
                    chunk_words.join(" ")
                ));
            }
        }
        let mut lines = Vec::new();
        for block in raw_blocks {
            let mut cur = String::new();
            for token in block.split_whitespace() {
                let token_len = token.chars().count();
                let cur_len = cur.chars().count();
                if !cur.is_empty() && cur_len + 1 + token_len > wrap_chars {
                    lines.push(std::mem::take(&mut cur));
                }
                if cur.is_empty() {
                    cur.push_str(token);
                } else {
                    cur.push(' ');
                    cur.push_str(token);
                }
            }
            if !cur.is_empty() {
                lines.push(cur);
            }
        }
        lines
    }

    /// Update global Editor hover tooltip target using exact `tooltips.md §5` timing:
    /// - 400 ms delay on cold hover,
    /// - 0 ms instant switch between neighboring controls (while visible or within 300 ms of closing),
    /// - immediate dismissal while dragging or when any menu/popover/dialog is open.
    ///
    /// Returns `true` when visual tooltip visibility or displayed content changed.
    pub fn update_hover_tooltip(
        &mut self,
        next: Option<EditorTooltipSpec>,
        now: std::time::Instant,
    ) -> bool {
        if self.has_blocking_tooltip_overlay() {
            return self.dismiss_hover_tooltip(now, false);
        }
        let Some(spec) = next else {
            return self.dismiss_hover_tooltip(now, true);
        };
        let same_target = self
            .hover_tooltip_target
            .as_ref()
            .is_some_and(|cur| cur.id == spec.id);
        if same_target {
            let text_changed = self
                .hover_tooltip_target
                .as_ref()
                .is_some_and(|cur| cur.text != spec.text || cur.shortcut != spec.shortcut);
            self.hover_tooltip_target = Some(spec);
            if !self.hover_tooltip_visible
                && self.hover_tooltip_since.is_some_and(|t| {
                    now.saturating_duration_since(t)
                        >= std::time::Duration::from_millis(Self::TOOLTIP_OPEN_DELAY_MS)
                })
            {
                self.hover_tooltip_visible = true;
                return true;
            }
            return self.hover_tooltip_visible && text_changed;
        }
        let instant = self.hover_tooltip_visible
            || self.hover_tooltip_last_closed_at.is_some_and(|t| {
                now.saturating_duration_since(t)
                    <= std::time::Duration::from_millis(Self::TOOLTIP_INSTANT_SWITCH_WINDOW_MS)
            });
        self.hover_tooltip_target = Some(spec);
        self.hover_tooltip_since = Some(now);
        let was_visible = self.hover_tooltip_visible;
        self.hover_tooltip_visible = instant;
        instant || was_visible
    }

    /// Check whether a pending cold-hover tooltip has reached its 400 ms delay.
    pub fn poll_hover_tooltip(&mut self, now: std::time::Instant) -> bool {
        if self.has_blocking_tooltip_overlay() {
            return self.dismiss_hover_tooltip(now, false);
        }
        if !self.hover_tooltip_visible && self.hover_tooltip_target.is_some() {
            if let Some(since) = self.hover_tooltip_since {
                if now.saturating_duration_since(since)
                    >= std::time::Duration::from_millis(Self::TOOLTIP_OPEN_DELAY_MS)
                {
                    self.hover_tooltip_visible = true;
                    return true;
                }
            }
        }
        false
    }

    /// Immediately dismiss any active or armed hover tooltip (`WM_MOUSELEAVE`, click, drag, wheel, Escape, popover).
    pub fn dismiss_hover_tooltip(
        &mut self,
        now: std::time::Instant,
        record_closed_window: bool,
    ) -> bool {
        let was_visible = self.hover_tooltip_visible;
        if was_visible && record_closed_window {
            self.hover_tooltip_last_closed_at = Some(now);
        } else if !record_closed_window {
            self.hover_tooltip_last_closed_at = None;
        }
        self.hover_tooltip_target = None;
        self.hover_tooltip_since = None;
        self.hover_tooltip_visible = false;
        was_visible
    }

    /// Remaining milliseconds until an armed tooltip should appear (used to cap `MsgWaitForMultipleObjectsEx`
    /// without spinning).
    pub fn tooltip_remaining_delay_ms(&self, now: std::time::Instant) -> Option<u32> {
        if self.hover_tooltip_visible || self.has_blocking_tooltip_overlay() {
            return None;
        }
        let _ = self.hover_tooltip_target.as_ref()?;
        let since = self.hover_tooltip_since?;
        let elapsed = now.saturating_duration_since(since).as_millis() as u64;
        if elapsed >= Self::TOOLTIP_OPEN_DELAY_MS {
            Some(1)
        } else {
            Some((Self::TOOLTIP_OPEN_DELAY_MS - elapsed).min(400) as u32)
        }
    }

    pub fn tokens(&self) -> ThemeTokens {
        ThemeTokens::for_mode(self.theme)
    }

    /// Resolve the canonical Windows [`DesignProfile`] for the current theme & OS accessibility state.
    pub fn is_rect_pressed(&self, r: RectF) -> bool {
        self.pressed_point.is_some_and(|(px, py)| r.contains(px, py))
            && self.hover_point.is_some_and(|(hx, hy)| r.contains(hx, hy))
    }

    pub fn design_profile(&self) -> DesignProfile {
        design_profile_for(
            DesignPlatform::Windows,
            self.theme == ThemeMode::Dark,
            self.accessibility,
        )
    }

    pub fn audio_plan(&self) -> AudioMixerPlan {
        resolve_audio_mix(&self.doc, self.timeline_sec, self.mute_recording)
    }

    /// Effective PiP camera anchor at the current playhead: honors an explicit positioned PiP
    /// layout segment (`!follows_default`) when one is active, falling back to `self.cam_anchor`.
    pub fn effective_pip_anchor_at_playhead(&self) -> CamAnchorKind {
        if openscreen_core::layout_regions::has_layout_lane(&self.doc) {
            let runs = openscreen_core::layout_regions::layout_runs(&self.doc);
            let active_seg = runs
                .iter()
                .find(|r| self.timeline_sec >= r.start && self.timeline_sec < r.end)
                .or_else(|| {
                    runs.last()
                        .filter(|r| (self.timeline_sec - r.end).abs() <= 0.05)
                });
            if let Some(run) = active_seg.filter(|r| {
                r.member.preset == openscreen_core::document::LayoutPreset::PictureInPicture
            }) {
                if let Some(anc) =
                    openscreen_core::layout_regions::effective_pip_anchor(&self.doc, &run.member)
                {
                    return core_to_cam_anchor(anc);
                }
            }
        }
        self.cam_anchor
    }

    /// Update live PiP drag anchor against the pre-drag document snapshot (`orig_doc`) so passing
    /// across a neighbor segment's corner never coalesces/deletes `layout_regions` mid-drag, and
    /// does not push intermediate Undo snapshots before release.
    pub fn preview_pip_drag_anchor(&mut self, orig_doc: &AxcutDocument, anchor: CamAnchorKind) {
        let mut updated_explicit = false;
        if openscreen_core::layout_regions::has_layout_lane(orig_doc) {
            let runs = openscreen_core::layout_regions::layout_runs(orig_doc);
            let active_seg = runs
                .iter()
                .find(|r| self.timeline_sec >= r.start && self.timeline_sec < r.end)
                .or_else(|| {
                    runs.last()
                        .filter(|r| (self.timeline_sec - r.end).abs() <= 0.05)
                });
            if let Some(run) = active_seg.filter(|r| {
                r.member.preset == openscreen_core::document::LayoutPreset::PictureInPicture
                    && !r.member.follows_default
            }) {
                self.doc = openscreen_core::layout_regions::set_layout_segment(
                    orig_doc,
                    &run.ids[0],
                    openscreen_core::document::LayoutPreset::PictureInPicture,
                    Some(cam_anchor_to_core(anchor)),
                );
                self.sync_cached_fields_from_doc();
                self.dirty = true;
                self.scene_dirty = true;
                updated_explicit = true;
            }
        }
        if !updated_explicit {
            self.doc = orig_doc.clone();
            self.cam_anchor = anchor;
            self.cam_corner = match anchor {
                CamAnchorKind::TopLeft | CamAnchorKind::Top | CamAnchorKind::Left => {
                    CamCornerKind::TopLeft
                }
                CamAnchorKind::TopRight | CamAnchorKind::Right => CamCornerKind::TopRight,
                CamAnchorKind::BottomLeft | CamAnchorKind::Bottom => CamCornerKind::BottomLeft,
                CamAnchorKind::BottomRight => CamCornerKind::BottomRight,
            };
            self.sync_camera_to_doc();
        }
    }

    fn compute_doc_fingerprint(doc: &AxcutDocument) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        if let Ok(raw) = serde_json::to_string(doc) {
            raw.hash(&mut hasher);
        } else {
            doc.project.id.hash(&mut hasher);
            doc.project.updated_at.hash(&mut hasher);
        }
        hasher.finish()
    }

    /// Explicitly advance `doc_revision` and record the new document fingerprint.
    pub fn bump_doc_revision(&mut self) -> u64 {
        self.doc_revision = self.doc_revision.wrapping_add(1).max(1);
        self.doc_revision_fingerprint = Self::compute_doc_fingerprint(&self.doc);
        self.doc_revision
    }

    /// Detect any direct in-place UI edits to `self.doc` since the last revision check
    /// and advance `doc_revision` so concurrent MCP edits reliably catch stale revisions.
    pub fn sync_doc_revision(&mut self) -> u64 {
        let fp = Self::compute_doc_fingerprint(&self.doc);
        if fp != self.doc_revision_fingerprint {
            self.doc_revision_fingerprint = fp;
            self.doc_revision = self.doc_revision.wrapping_add(1).max(1);
        }
        self.doc_revision
    }

    pub fn apply_command(&mut self, cmd: DocumentCommand) -> Result<CommandOutcome> {
        let out = self.history.apply(&mut self.doc, cmd)?;
        self.dirty = true;
        self.scene_dirty = true;
        self.bump_doc_revision();
        Ok(out)
    }

    pub fn sync_cached_fields_from_doc(&mut self) {
        self.keystroke_settings = openscreen_core::keystrokes::read_keystroke_settings(&self.doc);
        let legacy = self.doc.legacy_editor.as_ref().and_then(|v| v.as_object());
        let raw_wallpaper = legacy
            .and_then(|m| m.get("wallpaper"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        self.wallpaper_value = raw_wallpaper.unwrap_or_else(|| {
            if let Some(grad) = legacy.and_then(|m| m.get("wallpaperGradient")) {
                if let Some(stops) = grad.get("stops").and_then(|v| v.as_array()) {
                    let s0 = stops.first().and_then(|v| v.as_str()).unwrap_or("#3b82f6");
                    let s1 = stops.get(1).and_then(|v| v.as_str()).unwrap_or("#8b5cf6");
                    return format!("linear-gradient(135deg, {s0}, {s1})");
                }
            }
            openscreen_core::scene::DEFAULT_WALLPAPER.to_string()
        });
        self.bg_tab = if legacy.and_then(|m| m.get("wallpaperGradient")).is_some()
            || self.wallpaper_value.starts_with("linear-gradient(")
            || self.wallpaper_value.starts_with("radial-gradient(")
            || self.wallpaper_value.starts_with("conic-gradient(")
        {
            BgTabKind::Gradient
        } else if self.wallpaper_value.starts_with('#') {
            BgTabKind::Color
        } else {
            BgTabKind::Image
        };
        self.wallpaper_motion =
            match legacy.and_then(|m| m.get("wallpaperMotion")).and_then(|v| v.as_str()) {
                Some("drift") => WallpaperMotionKind::Drift,
                Some("aurora") => WallpaperMotionKind::Aurora,
                Some("waves") => WallpaperMotionKind::Waves,
                _ => WallpaperMotionKind::None,
            };
        self.bg_blur_pct = legacy
            .and_then(|m| m.get("backgroundBlur"))
            .and_then(|v| v.as_f64())
            .map(|b| (b * 100.0).round().clamp(0.0, 100.0) as f32)
            .unwrap_or(0.0);
        self.padding_pct = legacy
            .and_then(|m| m.get("padding"))
            .and_then(|v| v.as_f64())
            .map(|p| p.clamp(0.0, 100.0) as f32)
            .unwrap_or(50.0);
        self.roundness_px = legacy
            .and_then(|m| m.get("borderRadius"))
            .and_then(|v| v.as_f64())
            .map(|r| r.clamp(0.0, 48.0) as f32)
            .unwrap_or(12.0);
        self.shadow_level = legacy
            .and_then(|m| m.get("shadowIntensity"))
            .and_then(|v| v.as_f64())
            .map(ShadowLevelKind::from_intensity)
            .unwrap_or(ShadowLevelKind::Medium);
        self.frame_style = match legacy.and_then(|m| m.get("frame")).and_then(|v| v.as_str()) {
            Some("window") | Some("browser") | Some("window-light") | Some("window-dark") => {
                FrameStyleKind::Window
            }
            Some("monitor") | Some("screen") => FrameStyleKind::Browser,
            Some("laptop") => FrameStyleKind::Laptop,
            Some("phone") => FrameStyleKind::Phone,
            _ => FrameStyleKind::None,
        };
        self.frame_theme = match legacy.and_then(|m| m.get("frameTheme")).and_then(|v| v.as_str()) {
            Some("light") => FrameThemeKind::Light,
            _ => FrameThemeKind::Dark,
        };
        self.motion_blur_pct = legacy
            .and_then(|m| m.get("motionBlurAmount"))
            .and_then(|v| v.as_f64())
            .map(|m| (m * 100.0).clamp(0.0, 100.0) as f32)
            .unwrap_or(0.0);
        self.depth_of_field = legacy
            .and_then(|m| m.get("depthOfField"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let synced_lut =
            openscreen_core::lut::read_color_lut_settings(legacy, self.doc.color_lut.as_ref());
        self.lut_preset = synced_lut
            .as_ref()
            .map(openscreen_core::lut::ColorLutSettings::canonical_preset_id)
            .unwrap_or_else(|| openscreen_core::lut::LUT_PRESET_NONE.to_owned());
        self.lut_custom_path = synced_lut
            .as_ref()
            .and_then(|c| c.resolved_custom_path().map(ToOwned::to_owned));
        self.lut_intensity_pct = synced_lut
            .as_ref()
            .map(|c| (c.effective_intensity() * 100.0).clamp(0.0, 100.0))
            .unwrap_or(100.0);
        self.aspect_ratio = match legacy.and_then(|m| m.get("aspectRatio")).and_then(|v| v.as_str())
        {
            Some("auto") | Some("Auto") | None => "Auto".to_string(),
            Some(other) => other.to_string(),
        };
        self.format_follow_cursor = legacy
            .and_then(|m| m.get("formatFollowCursor"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        self.mute_recording = legacy
            .and_then(|m| m.get("recordingMuted"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.voice_enhance_enabled = legacy
            .and_then(|m| m.get("voiceEnhance"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.echo_cancellation_enabled = legacy
            .and_then(|m| m.get("echoCancellation"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.mix_to_mono = self.doc.mix_to_mono();
        self.loudness_preset = self.doc.loudness_preset();
        self.recorded_cursor_types = doc_recorded_cursor_types(&self.doc);
        self.has_recorded_cursor_data =
            doc_has_recorded_cursor_data(&self.doc, &self.recorded_cursor_types);
        if !self.has_recorded_cursor_data && self.facet == InspectorFacet::Cursor {
            self.facet = InspectorFacet::Effects;
        }
        self.output_gain_pct = legacy
            .and_then(|m| m.get("audioGainDb").or_else(|| m.get("outputGainDb")))
            .and_then(|v| v.as_f64())
            .map(|db| output_gain_db_to_pct(db as f32))
            .unwrap_or(100.0);
        self.cursor_visible = legacy
            .and_then(|m| m.get("cursorShow"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        self.cursor_auto_hide = legacy
            .and_then(|m| m.get("cursorAutoHide"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.cursor_theme = legacy
            .and_then(|m| m.get("cursorTheme"))
            .and_then(|v| v.as_str())
            .unwrap_or("default")
            .to_string();
        if let Some(csz) = legacy.and_then(|m| m.get("cursorSize")).and_then(|v| v.as_f64()) {
            self.cursor_size_pct = ((csz as f32) * 50.0).clamp(25.0, 300.0);
        } else {
            self.cursor_size_pct = 180.0;
        }
        self.cursor_smoothing = legacy_bool_or_positive(legacy, "cursorSmoothing", true);
        self.cursor_click_bounce = legacy_bool_or_positive(legacy, "cursorClickBounce", true);
        self.cursor_3d = legacy
            .and_then(|m| m.get("cursorModel3d").or_else(|| m.get("cursor3d")))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.click_impact = legacy
            .and_then(|m| m.get("cursorClickImpact"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.cursor_click_sound = legacy
            .and_then(|m| m.get("cursorClickSound"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.cursor_click_volume_db = legacy
            .and_then(|m| m.get("cursorClickSoundGainDb"))
            .and_then(|v| v.as_f64())
            .map(|v| (v as f32).clamp(-24.0, 0.0))
            .unwrap_or(0.0);
        self.cursor_as_arrow = legacy
            .and_then(|m| m.get("cursorAsArrow"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_ascii_lowercase()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        self.cursor_motion_blur_pct = legacy
            .and_then(|m| m.get("cursorMotionBlur"))
            .and_then(|v| v.as_f64())
            .map(|b| (b * 100.0).clamp(0.0, 100.0) as f32)
            .unwrap_or(30.0);
        self.cam_mirror = legacy
            .and_then(|m| m.get("webcamMirrored").or_else(|| m.get("webcamMirror")))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.cam_layout_preset = legacy
            .and_then(|m| m.get("webcamLayoutPreset"))
            .and_then(|v| v.as_str())
            .map(CamLayoutPreset::from_key)
            .unwrap_or_else(|| {
                if legacy.and_then(|m| m.get("showWebcam")).and_then(|v| v.as_bool()) == Some(false)
                {
                    CamLayoutPreset::NoWebcam
                } else {
                    CamLayoutPreset::PictureInPicture
                }
            });
        self.cam_pip_enabled = self.cam_layout_preset != CamLayoutPreset::NoWebcam;
        self.cam_reactive_zoom = legacy
            .and_then(|m| m.get("webcamReactiveZoom"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        self.cam_mask_shape =
            match legacy.and_then(|m| m.get("webcamMaskShape")).and_then(|v| v.as_str()) {
                Some("rectangle") => CamMaskShape::Rectangle,
                _ => CamMaskShape::Square,
            };
        self.cam_roundness_pct = legacy
            .and_then(|m| m.get("webcamRoundness"))
            .and_then(|v| v.as_f64())
            .map(|r| (r * 100.0).clamp(0.0, 100.0) as f32)
            .unwrap_or(if self.cam_mask_shape == CamMaskShape::Square {
                70.0
            } else {
                40.0
            });
        self.cam_size_pct = legacy
            .and_then(|m| m.get("webcamSizePreset"))
            .and_then(|v| v.as_f64())
            .map(|s| (s as f32).clamp(12.0, 50.0))
            .unwrap_or(40.0);
        self.cam_anchor = legacy
            .and_then(|m| m.get("webcamAnchor"))
            .and_then(|v| v.as_str())
            .map(CamAnchorKind::from_key)
            .unwrap_or(CamAnchorKind::BottomRight);
        self.cam_corner = match self.cam_anchor {
            CamAnchorKind::TopLeft | CamAnchorKind::Top | CamAnchorKind::Left => {
                CamCornerKind::TopLeft
            }
            CamAnchorKind::TopRight | CamAnchorKind::Right => CamCornerKind::TopRight,
            CamAnchorKind::BottomLeft | CamAnchorKind::Bottom => CamCornerKind::BottomLeft,
            CamAnchorKind::BottomRight => CamCornerKind::BottomRight,
        };
        self.cam_shadow_level = legacy
            .and_then(|m| m.get("webcamShadowIntensity"))
            .and_then(|v| v.as_f64())
            .map(ShadowLevelKind::from_intensity)
            .unwrap_or(ShadowLevelKind::Medium);
        self.cam_bg_mode = legacy
            .and_then(|m| m.get("webcamBackgroundMode"))
            .and_then(|v| v.as_str())
            .map(CamBackgroundMode::from_key)
            .unwrap_or(CamBackgroundMode::None);
        self.cam_blur_intensity_pct = legacy
            .and_then(|m| m.get("webcamBlurIntensity"))
            .and_then(|v| v.as_f64())
            .map(|b| (b * 100.0).clamp(0.0, 100.0) as f32)
            .unwrap_or(50.0);
        self.cam_custom_bg = legacy
            .and_then(|m| m.get("webcamWallpaper"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| "#10b981".to_string());
        self.cam_bg_tab = if self.cam_custom_bg.trim().starts_with("linear-gradient(") {
            BgTabKind::Gradient
        } else if self.cam_custom_bg.trim().starts_with('#') || self.cam_custom_bg.trim().is_empty()
        {
            BgTabKind::Color
        } else {
            BgTabKind::Image
        };
        let crop_rect = parse_legacy_webcam_crop_rect(legacy);
        let (csz, cpx, cpy) = legacy_framing_from_crop_rect(crop_rect);
        self.cam_crop_rect = crop_rect;
        self.cam_crop_size = csz;
        self.cam_crop_pan_x = cpx;
        self.cam_crop_pan_y = cpy;
        self.cam_crop_legacy_snapshot = (csz, cpx, cpy);

        let mut caption_settings = openscreen_core::captions::read_caption_settings(&self.doc);
        if legacy.is_none_or(|m| m.get("captions").is_none() && m.get("captionSettings").is_none())
        {
            caption_settings.enabled = false;
        }
        self.caption_style_idx = caption_settings
            .active_style_id()
            .and_then(|id| {
                openscreen_core::captions::CAPTION_STYLE_NAMES
                    .iter()
                    .position(|s| *s == id)
            })
            .unwrap_or(0);
        self.captions_enabled = caption_settings.enabled;
        self.caption_language = caption_settings
            .language
            .clone()
            .unwrap_or_else(|| "Original".into());
        self.caption_settings = caption_settings;
        if let Some(vocab) = legacy.and_then(|m| m.get("sttVocabulary")).and_then(|v| v.as_str()) {
            self.stt_vocabulary = vocab.to_string();
        }
    }

    pub fn undo(&mut self) -> Option<String> {
        let res = self.history.undo(&mut self.doc);
        if res.is_some() {
            self.narration.after_history();
            self.sync_cached_fields_from_doc();
            self.dirty = true;
            self.scene_dirty = true;
            self.bump_doc_revision();
        }
        res
    }

    pub fn redo(&mut self) -> Option<String> {
        let res = self.history.redo(&mut self.doc);
        if res.is_some() {
            self.narration.after_history();
            self.sync_cached_fields_from_doc();
            self.dirty = true;
            self.scene_dirty = true;
            self.bump_doc_revision();
        }
        res
    }

    /// Update the free-aspect webcam crop `[x, y, width, height]` and keep legacy mirror fields in sync.
    pub fn set_cam_crop_rect(&mut self, rect: [f32; 4]) {
        let clamped = normalize_webcam_crop_rect(rect);
        self.cam_crop_rect = clamped;
        let (sz, px, py) = legacy_framing_from_crop_rect(clamped);
        self.cam_crop_size = sz;
        self.cam_crop_pan_x = px;
        self.cam_crop_pan_y = py;
        self.cam_crop_legacy_snapshot = (sz, px, py);
    }

    /// Return the active free-aspect webcam crop `[x, y, width, height]`, honoring any direct
    /// legacy `cam_crop_size`/`cam_crop_pan_*` mutation for backward compatibility with older callers.
    pub fn effective_cam_crop_rect(&self) -> [f32; 4] {
        if (self.cam_crop_size - self.cam_crop_legacy_snapshot.0).abs() > 1e-5
            || (self.cam_crop_pan_x - self.cam_crop_legacy_snapshot.1).abs() > 1e-5
            || (self.cam_crop_pan_y - self.cam_crop_legacy_snapshot.2).abs() > 1e-5
        {
            return webcam_crop_region_from_framing(
                self.cam_crop_size,
                self.cam_crop_pan_x,
                self.cam_crop_pan_y,
            );
        }
        normalize_webcam_crop_rect(self.cam_crop_rect)
    }

    /// Persist all native camera layout, framing, anchor, shape, and ONNX background fields back to
    /// `doc.legacy_editor` and flag `dirty` + `scene_dirty` for immediate GPU compositor sync.
    pub fn sync_camera_to_doc(&mut self) {
        let shadow_val = self.cam_shadow_level.intensity();
        let shape_str = match self.cam_mask_shape {
            CamMaskShape::Square => "square",
            CamMaskShape::Rectangle => "rectangle",
        };
        let [cx, cy, cw, ch] = self.effective_cam_crop_rect();
        self.set_cam_crop_rect([cx, cy, cw, ch]);
        let core_preset = openscreen_core::layout_regions::parse_layout_preset(
            self.cam_layout_preset.as_str(),
        )
        .unwrap_or(openscreen_core::document::LayoutPreset::PictureInPicture);
        let core_anchor = cam_anchor_to_core(self.cam_anchor);
        self.doc = openscreen_core::layout_regions::set_default_layout_with_anchor(
            &self.doc,
            core_preset,
            (core_preset == openscreen_core::document::LayoutPreset::PictureInPicture)
                .then_some(core_anchor),
        );
        set_legacy_editor_field(&mut self.doc, "webcamMirrored", serde_json::json!(self.cam_mirror));
        set_legacy_editor_field(&mut self.doc, "webcamMirror", serde_json::json!(self.cam_mirror));
        set_legacy_editor_field(
            &mut self.doc,
            "webcamReactiveZoom",
            serde_json::json!(self.cam_reactive_zoom),
        );
        set_legacy_editor_field(&mut self.doc, "webcamMaskShape", serde_json::json!(shape_str));
        set_legacy_editor_field(
            &mut self.doc,
            "webcamRoundness",
            serde_json::json!((self.cam_roundness_pct / 100.0) as f64),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamSizePreset",
            serde_json::json!(self.cam_size_pct as f64),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamAnchor",
            serde_json::json!(self.cam_anchor.as_str()),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamShadowIntensity",
            serde_json::json!(shadow_val),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamBackgroundMode",
            serde_json::json!(self.cam_bg_mode.as_str()),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamKeyingMethod",
            serde_json::json!(self.cam_keying_method),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamChromaKeyColor",
            serde_json::json!(self.cam_chroma_color),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamChromaKeySimilarity",
            serde_json::json!((self.cam_chroma_sensitivity_pct / 100.0) as f64),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamChromaKeySmoothness",
            serde_json::json!(0.15_f64),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamChromaKeySpill",
            serde_json::json!(0.50_f64),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamBlurIntensity",
            serde_json::json!((self.cam_blur_intensity_pct / 100.0) as f64),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamWallpaper",
            serde_json::json!(self.cam_custom_bg),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamCropRegion",
            serde_json::json!({ "x": cx, "y": cy, "width": cw, "height": ch }),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamCropPan",
            serde_json::json!({ "x": self.cam_crop_pan_x, "y": self.cam_crop_pan_y }),
        );
        self.dirty = true;
        self.scene_dirty = true;
    }

    /// Build the active FFmpeg export plan for the `ExportDialog` state.
    pub fn build_current_export_plan(&self, output_path: PathBuf) -> Result<ExportPlan> {
        let format = match self.export_format.to_ascii_lowercase().as_str() {
            "gif" => ExportFormat::Gif,
            "mov" => ExportFormat::Mov,
            _ => ExportFormat::Mp4,
        };
        let quality = match self.export_quality.to_ascii_lowercase().as_str() {
            "480p" | "draft" => ExportQuality::Draft,
            "720p" | "balanced" => ExportQuality::Balanced,
            "source" | "master" => ExportQuality::Master,
            _ => ExportQuality::High,
        };
        build_export_plan(
            &self.doc,
            &ExportConfig {
                width: 1920,
                height: 1080,
                fps: self.export_fps.max(1) as f64,
                format,
                quality,
                output_path,
                mute_recording: self.mute_recording,
                ffmpeg_binary: None,
            },
        )
    }
}

/// Canonical output trim range (`±12 dB`), matching `compositor::audio::finish_audio`
/// (`AUDIO_GAIN_DB_LIMIT`) and `openscreen_core::scene`.
pub const OUTPUT_GAIN_DB_LIMIT: f32 = 12.0;

/// Map the Output Level slider value (`0..=200%`, center `100% = 0 dB`) to canonical dB (`-12..=+12 dB`).
pub fn output_gain_pct_to_db(pct: f32) -> f32 {
    (((pct.clamp(0.0, 200.0) - 100.0) / 100.0) * OUTPUT_GAIN_DB_LIMIT)
        .clamp(-OUTPUT_GAIN_DB_LIMIT, OUTPUT_GAIN_DB_LIMIT)
}

/// Inverse of [`output_gain_pct_to_db`]: map persisted `audioGainDb` (`-12..=+12 dB`) back to `0..=200%`.
pub fn output_gain_db_to_pct(db: f32) -> f32 {
    (100.0 + (db.clamp(-OUTPUT_GAIN_DB_LIMIT, OUTPUT_GAIN_DB_LIMIT) / OUTPUT_GAIN_DB_LIMIT) * 100.0)
        .clamp(0.0, 200.0)
}

/// Convert canonical output gain dB (`-12..=+12 dB`) to linear amplitude multiplier (`10^(dB/20)`).
pub fn output_gain_db_to_linear(db: f32) -> f32 {
    10.0_f32.powf(db.clamp(-OUTPUT_GAIN_DB_LIMIT, OUTPUT_GAIN_DB_LIMIT) / 20.0)
}

/// Read a legacy editor setting that may be serialized either as a numeric intensity (`> 0` = on,
/// `0` = off, matching `cursorSmoothing` / `cursorClickBounce`) or as a legacy boolean.
fn legacy_bool_or_positive(
    legacy: Option<&serde_json::Map<String, serde_json::Value>>,
    key: &str,
    default: bool,
) -> bool {
    let Some(val) = legacy.and_then(|m| m.get(key)) else {
        return default;
    };
    if let Some(b) = val.as_bool() {
        b
    } else if let Some(n) = val.as_f64() {
        n > 0.001
    } else {
        default
    }
}

fn set_legacy_editor_field(
    doc: &mut AxcutDocument,
    key: &str,
    value: serde_json::Value,
) {
    let obj = doc
        .legacy_editor
        .get_or_insert_with(|| serde_json::json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert(key.to_string(), value);
    }
}

fn remove_legacy_editor_field(doc: &mut AxcutDocument, key: &str) {
    if let Some(map) = doc.legacy_editor.as_mut().and_then(|v| v.as_object_mut()) {
        map.remove(key);
    }
}

fn apply_bg_preset_to_doc(doc: &mut AxcutDocument, tab: BgTabKind, preset_idx: usize) {
    let (c1, c2, _) = BG_PRESETS[preset_idx % BG_PRESETS.len()];
    match tab {
        BgTabKind::Image => {
            remove_legacy_editor_field(doc, "wallpaperGradient");
            let wp_num = (preset_idx % 8) + 1;
            set_legacy_editor_field(
                doc,
                "wallpaper",
                serde_json::Value::String(format!("/wallpapers/wallpaper{wp_num}.jpg")),
            );
        }
        BgTabKind::Gradient => {
            set_legacy_editor_field(
                doc,
                "wallpaperGradient",
                serde_json::json!({
                    "angleDeg": 135.0,
                    "stops": [format!("#{c1:06x}"), format!("#{c2:06x}")]
                }),
            );
        }
        BgTabKind::Color => {
            remove_legacy_editor_field(doc, "wallpaperGradient");
            set_legacy_editor_field(
                doc,
                "wallpaper",
                serde_json::Value::String(format!("#{c1:06x}")),
            );
        }
    }
}

fn panel_action_undo_label(action: &InspectorControlAction, dragging: bool) -> Option<&'static str> {
    if dragging {
        return None;
    }
    match action {
        InspectorControlAction::SelectWallpaperNum(_)
        | InspectorControlAction::SelectCustomWallpaper(_)
        | InspectorControlAction::SelectGradientPreset(_)
        | InspectorControlAction::SelectSolidColor(_)
        | InspectorControlAction::SelectBgPreset(_) => Some("Change background"),
        InspectorControlAction::SetWallpaperMotion(_) => Some("Change background motion"),
        InspectorControlAction::SetBgBlur(_) => Some("Adjust background blur"),
        InspectorControlAction::SetAspectRatio(_)
        | InspectorControlAction::SetFormatFollowCursor(_) => Some("Change aspect ratio"),
        InspectorControlAction::SetFrameStyle(_) | InspectorControlAction::SetFrameTheme(_) => {
            Some("Change frame")
        }
        InspectorControlAction::SetShadowLevel(_) => Some("Change shadow"),
        InspectorControlAction::SetPadding(_) => Some("Adjust padding"),
        InspectorControlAction::SetRoundness(_) => Some("Adjust roundness"),
        InspectorControlAction::SetMotionBlur(_) => Some("Adjust motion blur"),
        InspectorControlAction::SelectColorLutPreset(_)
        | InspectorControlAction::SetCustomLutPath(_)
        | InspectorControlAction::ResetColorLut => Some("Change color grade LUT"),
        InspectorControlAction::SetLutIntensity(_) => Some("Adjust LUT intensity"),
        InspectorControlAction::ToggleCamPip
        | InspectorControlAction::SetCamCorner(_)
        | InspectorControlAction::SetCamSize(_)
        | InspectorControlAction::ToggleCamMirror
        | InspectorControlAction::SetCamPreset(_)
        | InspectorControlAction::SetCamLayoutTile(_)
        | InspectorControlAction::ToggleCamReactiveZoom
        | InspectorControlAction::SetCamShadow(_)
        | InspectorControlAction::SetCamShape(_)
        | InspectorControlAction::SetCamRoundness(_)
        | InspectorControlAction::SetCamAnchor(_)
        | InspectorControlAction::SetCamBgMode(_)
        | InspectorControlAction::SetCamKeyingMethod(_)
        | InspectorControlAction::SetCamChromaColor(_)
        | InspectorControlAction::SetCamChromaSensitivity(_)
        | InspectorControlAction::SetCamBlurIntensity(_)
        | InspectorControlAction::SetCamCustomBg(_)
        | InspectorControlAction::SelectCamWallpaperNum(_)
        | InspectorControlAction::SelectCamGradientPreset(_)
        | InspectorControlAction::SelectCamSolidColor(_)
        | InspectorControlAction::ResetCamFraming => Some("Update camera layout"),
        InspectorControlAction::ToggleMuteRecording
        | InspectorControlAction::SetOutputGain(_)
        | InspectorControlAction::ToggleVoiceEnhance
        | InspectorControlAction::ToggleEchoCancellation
        | InspectorControlAction::ToggleMixToMono
        | InspectorControlAction::SetLoudnessPreset(_)
        | InspectorControlAction::ResetAudio => Some("Update audio"),
        InspectorControlAction::ToggleShowCursor
        | InspectorControlAction::ToggleCursorAutoHide
        | InspectorControlAction::SelectCursorTheme(_)
        | InspectorControlAction::SetCursorSize(_)
        | InspectorControlAction::ResetCursorSize
        | InspectorControlAction::ToggleCursorSmooth
        | InspectorControlAction::ToggleClickBounce
        | InspectorControlAction::ToggleClickImpact
        | InspectorControlAction::ToggleCursor3d
        | InspectorControlAction::ToggleCursorTouchTrail
        | InspectorControlAction::SetCursorMotionBlur(_)
        | InspectorControlAction::ResetCursorMotionBlur
        | InspectorControlAction::ToggleCursorClickSound
        | InspectorControlAction::SetCursorClickVolumeDb(_)
        | InspectorControlAction::ToggleCursorType(_) => Some("Update cursor"),
        InspectorControlAction::ApplyStudioPreset(_) => Some("Apply studio preset"),
        InspectorControlAction::ToggleCaptions
        | InspectorControlAction::SelectCaptionStyle(_)
        | InspectorControlAction::SetCaptionFont(_)
        | InspectorControlAction::ToggleCaptionBold
        | InspectorControlAction::SetCaptionFontSize(_)
        | InspectorControlAction::SetCaptionColor(_)
        | InspectorControlAction::SetCaptionPlate(_)
        | InspectorControlAction::SetCaptionPlateOpacity(_)
        | InspectorControlAction::SetCaptionAnchor(_, _)
        | InspectorControlAction::SetCaptionInsetY(_)
        | InspectorControlAction::SetCaptionInsetX(_)
        | InspectorControlAction::SetCaptionMinWords(_)
        | InspectorControlAction::SetCaptionMaxWords(_)
        | InspectorControlAction::SelectCaptionDisplayLang(_)
        | InspectorControlAction::SetCaptionLane(_) => Some("Update captions"),
        InspectorControlAction::SetSelectedClipRotation(_) => Some("Rotate clip"),
        InspectorControlAction::AddLayoutChange(_)
        | InspectorControlAction::AddLayoutChangeTile(_) => Some("Change layout"),
        InspectorControlAction::SetLayoutSegmentPreset { .. }
        | InspectorControlAction::SetLayoutSegmentTile { .. } => Some("Change layout preset"),
        InspectorControlAction::RemoveLayoutChange(_) => Some("Remove layout change"),
        InspectorControlAction::SetAnnotationType(_)
        | InspectorControlAction::SetAnnotationFontSize(_)
        | InspectorControlAction::SetAnnotationTextColor(_)
        | InspectorControlAction::SetAnnotationBgPlate(_)
        | InspectorControlAction::SetAnnotationTextAnimation(_)
        | InspectorControlAction::SetAnnotationArrowDirection(_)
        | InspectorControlAction::SetAnnotationArrowColor(_)
        | InspectorControlAction::SetAnnotationArrowStrokeWidth(_)
        | InspectorControlAction::SetAnnotationBlurType(_)
        | InspectorControlAction::SetAnnotationBlurShape(_)
        | InspectorControlAction::SetAnnotationImagePath(_) => Some("Update annotation"),
        InspectorControlAction::SetShaderEffectParamNumber { .. }
        | InspectorControlAction::ToggleShaderEffectParamBool { .. }
        | InspectorControlAction::SetShaderEffectParamColor { .. }
        | InspectorControlAction::SetShaderEffectTarget { .. } => Some("Update shader effect"),
        _ => None,
    }
}

impl EditorPilotState {
    /// After a type change: a blur goes back to the footage, anything else to the frame.
    fn reanchor_annotation(&mut self, id: &str) {
        openscreen_core::annotation_space::reanchor(&mut self.doc, id, self.timeline_sec);
    }

    pub fn apply_panel_action(&mut self, action: InspectorControlAction) {
        use openscreen_core::scene::resolve_document_aspect_ratio;
        let from_aspect = resolve_document_aspect_ratio(&self.doc, None);
        self.run_panel_action(action);
        let to_aspect = resolve_document_aspect_ratio(&self.doc, None);
        openscreen_core::annotation_space::refit(&mut self.doc, from_aspect, to_aspect);
    }

    fn run_panel_action(&mut self, action: InspectorControlAction) {
        let undo_snapshot =
            panel_action_undo_label(&action, self.active_drag.is_some()).map(|lbl| (lbl, self.doc.clone()));
        match action {
            InspectorControlAction::None => {}
            InspectorControlAction::TranscriptReview(cmd) => {
                if let Err(err) = self.apply_review_command(cmd) {
                    self.status_banner = Some(err.to_string());
                }
            }
            InspectorControlAction::Narration(a) => self.narration_action(a),
            InspectorControlAction::SetBgTab(tab) => {
                self.bg_tab = tab;
            }
            InspectorControlAction::UploadCustomWallpaper => {}
            InspectorControlAction::SelectWallpaperNum(num) => {
                let path = format!("/wallpapers/wallpaper{num}.jpg");
                self.wallpaper_value = path.clone();
                self.bg_tab = BgTabKind::Image;
                remove_legacy_editor_field(&mut self.doc, "wallpaperGradient");
                set_legacy_editor_field(
                    &mut self.doc,
                    "wallpaper",
                    serde_json::Value::String(path),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SelectCustomWallpaper(path) => {
                self.wallpaper_value = path.clone();
                self.bg_tab = BgTabKind::Image;
                if !self.custom_wallpapers.contains(&path) {
                    self.custom_wallpapers.insert(0, path.clone());
                    self.custom_wallpapers.truncate(6);
                }
                remove_legacy_editor_field(&mut self.doc, "wallpaperGradient");
                set_legacy_editor_field(
                    &mut self.doc,
                    "wallpaper",
                    serde_json::Value::String(path),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SelectGradientPreset(idx) => {
                let (css, c1, c2) = GRAD_PRESETS[idx % GRAD_PRESETS.len()];
                self.wallpaper_value = css.to_string();
                self.bg_tab = BgTabKind::Gradient;
                set_legacy_editor_field(
                    &mut self.doc,
                    "wallpaper",
                    serde_json::Value::String(css.to_string()),
                );
                set_legacy_editor_field(
                    &mut self.doc,
                    "wallpaperGradient",
                    serde_json::json!({
                        "angleDeg": 135.0,
                        "stops": [format!("#{c1:06x}"), format!("#{c2:06x}")]
                    }),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SelectSolidColor(idx) => {
                let (hex, _) = COLOR_PALETTE[idx % COLOR_PALETTE.len()];
                self.wallpaper_value = hex.to_string();
                self.bg_tab = BgTabKind::Color;
                remove_legacy_editor_field(&mut self.doc, "wallpaperGradient");
                set_legacy_editor_field(
                    &mut self.doc,
                    "wallpaper",
                    serde_json::Value::String(hex.to_string()),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SelectBgPreset(i) => {
                self.bg_preset_idx = i % BG_PRESETS.len();
                apply_bg_preset_to_doc(&mut self.doc, self.bg_tab, self.bg_preset_idx);
                if let Some(w) = self
                    .doc
                    .legacy_editor
                    .as_ref()
                    .and_then(|v| v.get("wallpaper"))
                    .and_then(|v| v.as_str())
                {
                    self.wallpaper_value = w.to_string();
                }
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetWallpaperMotion(m) => {
                self.wallpaper_motion = m;
                let s = match m {
                    WallpaperMotionKind::None => "none",
                    WallpaperMotionKind::Drift => "drift",
                    WallpaperMotionKind::Aurora => "aurora",
                    WallpaperMotionKind::Waves => "waves",
                };
                set_legacy_editor_field(&mut self.doc, "wallpaperMotion", serde_json::json!(s));
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetBgBlur(v) => {
                self.bg_blur_pct = v.round().clamp(0.0, 100.0);
                set_legacy_editor_field(
                    &mut self.doc,
                    "backgroundBlur",
                    serde_json::json!((self.bg_blur_pct / 100.0) as f64),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetAspectRatio(r) => {
                self.aspect_ratio = r;
                let legacy_val = if self.aspect_ratio.eq_ignore_ascii_case("auto") {
                    "auto".to_string()
                } else {
                    self.aspect_ratio.clone()
                };
                set_legacy_editor_field(&mut self.doc, "aspectRatio", serde_json::json!(legacy_val));
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetFormatFollowCursor(follow) => {
                self.format_follow_cursor = follow;
                set_legacy_editor_field(
                    &mut self.doc,
                    "formatFollowCursor",
                    serde_json::json!(follow),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetFrameStyle(s) => {
                self.frame_style = s;
                let str_val = match s {
                    FrameStyleKind::None => "none",
                    FrameStyleKind::Window => "window",
                    FrameStyleKind::Browser => "monitor",
                    FrameStyleKind::Laptop => "laptop",
                    FrameStyleKind::Phone => "phone",
                };
                let theme_str = match self.frame_theme {
                    FrameThemeKind::Dark => "dark",
                    FrameThemeKind::Light => "light",
                };
                set_legacy_editor_field(&mut self.doc, "frame", serde_json::json!(str_val));
                set_legacy_editor_field(&mut self.doc, "frameTheme", serde_json::json!(theme_str));
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetFrameTheme(t) => {
                self.frame_theme = t;
                let str_val = match t {
                    FrameThemeKind::Dark => "dark",
                    FrameThemeKind::Light => "light",
                };
                set_legacy_editor_field(&mut self.doc, "frameTheme", serde_json::json!(str_val));
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetShadowLevel(s) => {
                self.shadow_level = s;
                let intensity = s.intensity();
                set_legacy_editor_field(
                    &mut self.doc,
                    "shadowIntensity",
                    serde_json::json!(intensity),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetPadding(v) => {
                self.padding_pct = v.clamp(0.0, 100.0);
                set_legacy_editor_field(
                    &mut self.doc,
                    "padding",
                    serde_json::json!(self.padding_pct.round() as i32),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetRoundness(v) => {
                self.roundness_px = v.clamp(0.0, 48.0);
                set_legacy_editor_field(
                    &mut self.doc,
                    "borderRadius",
                    serde_json::json!(self.roundness_px as f64),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetMotionBlur(v) => {
                self.motion_blur_pct = v.clamp(0.0, 100.0);
                set_legacy_editor_field(
                    &mut self.doc,
                    "motionBlurAmount",
                    serde_json::json!((self.motion_blur_pct / 100.0) as f64),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ImportCustomLut => {}
            InspectorControlAction::SelectColorLutPreset(id) => {
                if id == openscreen_core::lut::LUT_PRESET_CUSTOM && self.lut_custom_path.is_some() {
                    self.lut_preset = openscreen_core::lut::LUT_PRESET_CUSTOM.to_owned();
                } else if openscreen_core::lut::is_builtin_lut_id(&id) {
                    self.lut_preset = id;
                    self.lut_custom_path = None;
                } else {
                    self.lut_preset = openscreen_core::lut::LUT_PRESET_NONE.to_owned();
                    self.lut_custom_path = None;
                }
                self.doc.color_lut = None;
                set_legacy_editor_field(&mut self.doc, "lutPreset", serde_json::json!(self.lut_preset));
                if let Some(cp) = self.lut_custom_path.as_deref() {
                    set_legacy_editor_field(&mut self.doc, "lutCustomPath", serde_json::json!(cp));
                } else {
                    remove_legacy_editor_field(&mut self.doc, "lutCustomPath");
                }
                set_legacy_editor_field(
                    &mut self.doc,
                    "lutIntensity",
                    serde_json::json!((self.lut_intensity_pct / 100.0) as f64),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetCustomLutPath(path) => {
                let trimmed = path.trim().to_owned();
                if trimmed.is_empty() {
                    self.lut_preset = openscreen_core::lut::LUT_PRESET_NONE.to_owned();
                    self.lut_custom_path = None;
                    remove_legacy_editor_field(&mut self.doc, "lutCustomPath");
                } else {
                    self.lut_preset = openscreen_core::lut::LUT_PRESET_CUSTOM.to_owned();
                    self.lut_custom_path = Some(trimmed.clone());
                    set_legacy_editor_field(&mut self.doc, "lutCustomPath", serde_json::json!(trimmed));
                }
                self.doc.color_lut = None;
                set_legacy_editor_field(&mut self.doc, "lutPreset", serde_json::json!(self.lut_preset));
                set_legacy_editor_field(
                    &mut self.doc,
                    "lutIntensity",
                    serde_json::json!((self.lut_intensity_pct / 100.0) as f64),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetLutIntensity(pct) => {
                self.lut_intensity_pct = pct.clamp(0.0, 100.0);
                self.doc.color_lut = None;
                set_legacy_editor_field(
                    &mut self.doc,
                    "lutPreset",
                    serde_json::json!(self.lut_preset),
                );
                if let Some(cp) = self.lut_custom_path.as_deref() {
                    set_legacy_editor_field(&mut self.doc, "lutCustomPath", serde_json::json!(cp));
                } else {
                    remove_legacy_editor_field(&mut self.doc, "lutCustomPath");
                }
                set_legacy_editor_field(
                    &mut self.doc,
                    "lutIntensity",
                    serde_json::json!((self.lut_intensity_pct / 100.0) as f64),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ResetColorLut => {
                self.lut_preset = openscreen_core::lut::LUT_PRESET_NONE.to_owned();
                self.lut_custom_path = None;
                self.lut_intensity_pct = 100.0;
                self.doc.color_lut = None;
                set_legacy_editor_field(
                    &mut self.doc,
                    "lutPreset",
                    serde_json::json!(openscreen_core::lut::LUT_PRESET_NONE),
                );
                remove_legacy_editor_field(&mut self.doc, "lutCustomPath");
                set_legacy_editor_field(&mut self.doc, "lutIntensity", serde_json::json!(1.0));
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ToggleCamPip => {
                self.cam_pip_enabled = !self.cam_pip_enabled;
                self.cam_layout_preset = if self.cam_pip_enabled {
                    CamLayoutPreset::PictureInPicture
                } else {
                    CamLayoutPreset::NoWebcam
                };
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamCorner(c) => {
                self.cam_corner = c;
                self.cam_anchor = match c {
                    CamCornerKind::TopLeft => CamAnchorKind::TopLeft,
                    CamCornerKind::TopRight => CamAnchorKind::TopRight,
                    CamCornerKind::BottomLeft => CamAnchorKind::BottomLeft,
                    CamCornerKind::BottomRight => CamAnchorKind::BottomRight,
                };
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamSize(v) => {
                self.cam_size_pct = v.clamp(12.0, 50.0);
                self.sync_camera_to_doc();
            }
            InspectorControlAction::ToggleCamMirror => {
                self.cam_mirror = !self.cam_mirror;
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamPreset(preset) => {
                self.cam_layout_preset = preset;
                self.cam_pip_enabled = preset != CamLayoutPreset::NoWebcam;
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamLayoutTile(tile) => {
                let preset = core_to_cam_preset(tile.preset());
                self.cam_layout_preset = preset;
                self.cam_pip_enabled = preset != CamLayoutPreset::NoWebcam;
                if let Some(anc) = tile.pip_anchor() {
                    self.cam_anchor = core_to_cam_anchor(anc);
                }
                self.sync_camera_to_doc();
            }
            InspectorControlAction::ToggleCamReactiveZoom => {
                self.cam_reactive_zoom = !self.cam_reactive_zoom;
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamShadow(level) => {
                self.cam_shadow_level = level;
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamShape(shape) => {
                if self.cam_mask_shape != shape {
                    // Preserve user-customized roundness when switching Square <-> Rectangle (`E-10`):
                    // only swap to the new shape's factory default if roundness was still untouched.
                    let old_default = match self.cam_mask_shape {
                        CamMaskShape::Square => 100.0_f32,
                        CamMaskShape::Rectangle => 15.0_f32,
                    };
                    let old_v250_default = match self.cam_mask_shape {
                        CamMaskShape::Square => 70.0_f32,
                        CamMaskShape::Rectangle => 40.0_f32,
                    };
                    let was_default = (self.cam_roundness_pct - old_default).abs() < 0.5
                        || (self.cam_roundness_pct - old_v250_default).abs() < 0.5;
                    self.cam_mask_shape = shape;
                    if was_default {
                        self.cam_roundness_pct = match shape {
                            CamMaskShape::Square => 70.0,
                            CamMaskShape::Rectangle => 40.0,
                        };
                    }
                    self.sync_camera_to_doc();
                }
            }
            InspectorControlAction::SetCamRoundness(v) => {
                self.cam_roundness_pct = v.clamp(0.0, 100.0);
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamAnchor(anchor) => {
                self.cam_anchor = anchor;
                self.cam_corner = match anchor {
                    CamAnchorKind::TopLeft | CamAnchorKind::Top | CamAnchorKind::Left => CamCornerKind::TopLeft,
                    CamAnchorKind::TopRight | CamAnchorKind::Right => CamCornerKind::TopRight,
                    CamAnchorKind::BottomLeft | CamAnchorKind::Bottom => CamCornerKind::BottomLeft,
                    CamAnchorKind::BottomRight => CamCornerKind::BottomRight,
                };
                let mut updated_explicit_segment = false;
                if openscreen_core::layout_regions::has_layout_lane(&self.doc) {
                    let runs = openscreen_core::layout_regions::layout_runs(&self.doc);
                    let active_seg = runs
                        .iter()
                        .find(|r| self.timeline_sec >= r.start && self.timeline_sec < r.end)
                        .or_else(|| {
                            runs.last()
                                .filter(|r| (self.timeline_sec - r.end).abs() <= 0.05)
                        });
                    if let Some(run) = active_seg.filter(|r| {
                        r.member.preset
                            == openscreen_core::document::LayoutPreset::PictureInPicture
                            && !r.member.follows_default
                    }) {
                        let next = openscreen_core::layout_regions::set_layout_segment(
                            &self.doc,
                            &run.ids[0],
                            openscreen_core::document::LayoutPreset::PictureInPicture,
                            Some(cam_anchor_to_core(anchor)),
                        );
                        if next != self.doc {
                            self.doc = next;
                            self.sync_cached_fields_from_doc();
                            self.dirty = true;
                            self.scene_dirty = true;
                        }
                        updated_explicit_segment = true;
                    }
                }
                if !updated_explicit_segment {
                    self.sync_camera_to_doc();
                }
            }
            InspectorControlAction::SetCamBgMode(mode) => {
                self.cam_bg_mode = mode;
                self.onnx_ready = crate::settings_store::onnx_segmentation_ready();
                if mode != CamBackgroundMode::None && !self.onnx_ready {
                    self.cam_keying_method = "chromakey".to_string();
                }
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamKeyingMethod(method) => {
                self.cam_keying_method = method.to_string();
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamChromaColor(hex) => {
                self.cam_chroma_color = hex;
                self.cam_keying_method = "chromakey".to_string();
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamChromaSensitivity(v) => {
                self.cam_chroma_sensitivity_pct = v.clamp(0.0, 100.0);
                self.cam_keying_method = "chromakey".to_string();
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamBlurIntensity(v) => {
                self.cam_blur_intensity_pct = v.clamp(0.0, 100.0);
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamCustomBg(val) => {
                self.cam_custom_bg = val;
                self.cam_bg_mode = CamBackgroundMode::Custom;
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamBgTab(tab) => {
                self.cam_bg_tab = tab;
            }
            InspectorControlAction::SelectCamWallpaperNum(num) => {
                self.cam_custom_bg = format!("/wallpapers/wallpaper{num}.jpg");
                self.cam_bg_tab = BgTabKind::Image;
                self.cam_bg_mode = CamBackgroundMode::Custom;
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SelectCamGradientPreset(idx) => {
                let (css, _, _) = GRAD_PRESETS[idx % GRAD_PRESETS.len()];
                self.cam_custom_bg = css.to_string();
                self.cam_bg_tab = BgTabKind::Gradient;
                self.cam_bg_mode = CamBackgroundMode::Custom;
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SelectCamSolidColor(idx) => {
                let (hex, _) = COLOR_PALETTE[idx % COLOR_PALETTE.len()];
                self.cam_custom_bg = hex.to_string();
                self.cam_bg_tab = BgTabKind::Color;
                self.cam_bg_mode = CamBackgroundMode::Custom;
                self.sync_camera_to_doc();
            }
            InspectorControlAction::OpenColorPicker(_) => {
                // Handled in `win_shell.rs` with exact control `anchor_rect`.
            }
            InspectorControlAction::ResetCamFraming => {
                self.set_cam_crop_rect([0.0, 0.0, 1.0, 1.0]);
                self.sync_camera_to_doc();
            }
            InspectorControlAction::ToggleMuteRecording => {
                self.mute_recording = !self.mute_recording;
                set_legacy_editor_field(
                    &mut self.doc,
                    "recordingMuted",
                    serde_json::json!(self.mute_recording),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetOutputGain(v) => {
                self.output_gain_pct = v.clamp(0.0, 200.0);
                let db = self.output_gain_db();
                set_legacy_editor_field(&mut self.doc, "audioGainDb", serde_json::json!(db));
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ToggleVoiceEnhance => {
                self.voice_enhance_enabled = !self.voice_enhance_enabled;
                set_legacy_editor_field(
                    &mut self.doc,
                    "voiceEnhance",
                    serde_json::json!(self.voice_enhance_enabled),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ToggleEchoCancellation => {
                self.echo_cancellation_enabled = !self.echo_cancellation_enabled;
                set_legacy_editor_field(
                    &mut self.doc,
                    "echoCancellation",
                    serde_json::json!(self.echo_cancellation_enabled),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ToggleMixToMono => {
                self.mix_to_mono = !self.mix_to_mono;
                set_legacy_editor_field(
                    &mut self.doc,
                    "mixToMono",
                    serde_json::json!(self.mix_to_mono),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetLoudnessPreset(preset) => {
                self.loudness_preset = preset;
                set_legacy_editor_field(
                    &mut self.doc,
                    "loudnessPreset",
                    serde_json::json!(preset.as_str()),
                );
                match preset.target_lufs() {
                    Some(lufs) => set_legacy_editor_field(
                        &mut self.doc,
                        "loudnessTargetLufs",
                        serde_json::json!(lufs),
                    ),
                    None => set_legacy_editor_field(
                        &mut self.doc,
                        "loudnessTargetLufs",
                        serde_json::Value::Null,
                    ),
                }
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SelectTtsProvider(idx) => {
                let cand = idx % crate::settings_store::TTS_PROVIDER_SPECS.len();
                let next = if crate::settings_store::is_tts_provider_enabled(
                    crate::settings_store::TTS_PROVIDER_SPECS[cand].0,
                ) {
                    cand
                } else {
                    crate::settings_store::default_tts_provider_index()
                };
                self.tts_provider_idx = next;
                let (id, _, default_voice, _) = crate::settings_store::TTS_PROVIDER_SPECS[next];
                let picked_voice = if id == "elevenlabs" {
                    self.elevenlabs_voices
                        .first()
                        .filter(|v| v.badge.is_some())
                        .map(|v| v.voice_id.clone())
                        .unwrap_or_else(|| default_voice.to_string())
                } else {
                    default_voice.to_string()
                };
                self.tts_voice = picked_voice.clone();
                self.transcript_insert_provider = id.to_owned();
                self.transcript_insert_voice = if id == "elevenlabs" || id == "fal" {
                    crate::settings_store::AUTO_CLONE_VOICE_ID.to_owned()
                } else {
                    picked_voice
                };
                set_legacy_editor_field(&mut self.doc, "ttsProvider", serde_json::json!(id));
            }
            InspectorControlAction::ResetAudio => {
                self.output_gain_pct = 100.0;
                self.mute_recording = false;
                self.voice_enhance_enabled = false;
                self.echo_cancellation_enabled = false;
                self.mix_to_mono = false;
                self.loudness_preset = openscreen_core::document::LoudnessPreset::Podcast;
                set_legacy_editor_field(&mut self.doc, "recordingMuted", serde_json::json!(false));
                set_legacy_editor_field(&mut self.doc, "audioGainDb", serde_json::json!(0.0));
                set_legacy_editor_field(&mut self.doc, "voiceEnhance", serde_json::json!(false));
                set_legacy_editor_field(&mut self.doc, "echoCancellation", serde_json::json!(false));
                set_legacy_editor_field(&mut self.doc, "mixToMono", serde_json::json!(false));
                set_legacy_editor_field(
                    &mut self.doc,
                    "loudnessPreset",
                    serde_json::json!(openscreen_core::document::LoudnessPreset::Podcast.as_str()),
                );
                set_legacy_editor_field(&mut self.doc, "loudnessTargetLufs", serde_json::json!(-16.0));
                self.dirty = true;
                self.scene_dirty = true;
                self.status_banner = Some("Audio reset to 0.0 dB".into());
            }
            InspectorControlAction::ToggleShowCursor => {
                self.cursor_visible = !self.cursor_visible;
                set_legacy_editor_field(&mut self.doc, "cursorShow", serde_json::json!(self.cursor_visible));
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ToggleCursorAutoHide => {
                self.cursor_auto_hide = !self.cursor_auto_hide;
                set_legacy_editor_field(
                    &mut self.doc,
                    "cursorAutoHide",
                    serde_json::json!(self.cursor_auto_hide),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SelectCursorTheme(theme_id) => {
                self.cursor_theme = theme_id.to_string();
                set_legacy_editor_field(&mut self.doc, "cursorTheme", serde_json::json!(theme_id));
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetCursorSize(v) => {
                self.cursor_size_pct = v.clamp(25.0, 300.0);
                set_legacy_editor_field(
                    &mut self.doc,
                    "cursorSize",
                    serde_json::json!((self.cursor_size_pct / 50.0) as f64),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ResetCursorSize => {
                self.cursor_size_pct = 180.0;
                set_legacy_editor_field(&mut self.doc, "cursorSize", serde_json::json!(3.6));
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ToggleCursorSmooth => {
                self.cursor_smoothing = !self.cursor_smoothing;
                set_legacy_editor_field(
                    &mut self.doc,
                    "cursorSmoothing",
                    serde_json::json!(if self.cursor_smoothing { 0.3 } else { 0.0 }),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ToggleClickBounce => {
                self.cursor_click_bounce = !self.cursor_click_bounce;
                set_legacy_editor_field(
                    &mut self.doc,
                    "cursorClickBounce",
                    serde_json::json!(if self.cursor_click_bounce { 1.0 } else { 0.0 }),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ToggleClickImpact => {
                self.click_impact = !self.click_impact;
                set_legacy_editor_field(
                    &mut self.doc,
                    "cursorClickImpact",
                    serde_json::json!(self.click_impact),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ToggleCursor3d => {
                self.cursor_3d = !self.cursor_3d;
                set_legacy_editor_field(
                    &mut self.doc,
                    "cursorModel3d",
                    serde_json::json!(self.cursor_3d),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ToggleCursorTouchTrail => {
                self.cursor_touch_trail = !self.cursor_touch_trail;
                set_legacy_editor_field(
                    &mut self.doc,
                    "cursorTouchTrail",
                    serde_json::json!(self.cursor_touch_trail),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetCursorMotionBlur(v) => {
                self.cursor_motion_blur_pct = v.clamp(0.0, 100.0);
                set_legacy_editor_field(
                    &mut self.doc,
                    "cursorMotionBlur",
                    serde_json::json!((self.cursor_motion_blur_pct / 100.0) as f64),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ResetCursorMotionBlur => {
                self.cursor_motion_blur_pct = 30.0;
                set_legacy_editor_field(&mut self.doc, "cursorMotionBlur", serde_json::json!(0.30));
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::SetTranscriptSubtab(tab) => {
                if self.narration_panel() {
                    self.selected_id = None;
                    self.narration.blur();
                }
                self.transcript_subtab = tab;
                self.inspector_scroll_y = 0.0;
                if self.narration_panel() {
                    self.narration.follow = true;
                }
            }
            InspectorControlAction::ToggleCaptions => {
                self.caption_settings.enabled = !self.caption_settings.enabled;
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SelectCaptionStyle(idx) => {
                self.caption_style_idx = idx % CAPTION_STYLES.len();
                let name = openscreen_core::captions::CAPTION_STYLE_NAMES[self.caption_style_idx];
                openscreen_core::captions::apply_named_caption_style(&mut self.caption_settings, name);
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SetCaptionFont(font) => {
                self.caption_settings.font_family = font.to_string();
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::ToggleCaptionBold => {
                self.caption_settings.font_weight = if self.caption_settings.font_weight == "bold" {
                    "normal".into()
                } else {
                    "bold".into()
                };
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SetCaptionFontSize(sz) => {
                self.caption_settings.font_size = sz;
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SetCaptionColor(hex) => {
                self.caption_settings.color = hex.to_string();
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SetCaptionPlate(plate) => {
                match plate {
                    "none" => self.caption_settings.background_enabled = false,
                    "light" => {
                        self.caption_settings.background_enabled = true;
                        self.caption_settings.background_color = "#ffffff".into();
                        if self.caption_settings.color.eq_ignore_ascii_case("#ffffff") {
                            self.caption_settings.color = "#111111".into();
                        }
                    }
                    _ => {
                        self.caption_settings.background_enabled = true;
                        self.caption_settings.background_color = "#000000".into();
                        if self.caption_settings.color.eq_ignore_ascii_case("#111111") {
                            self.caption_settings.color = "#ffffff".into();
                        }
                    }
                }
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SetCaptionPlateOpacity(op) => {
                self.caption_settings.background_opacity = op;
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SetCaptionAnchor(v, h) => {
                self.caption_settings.anchor_v = v.to_string();
                self.caption_settings.anchor_h = h.to_string();
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SetCaptionInsetY(v) => {
                self.caption_settings.inset_y = v;
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SetCaptionInsetX(v) => {
                self.caption_settings.inset_x = v;
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SetCaptionMinWords(n) => {
                self.caption_settings.min_words_per_line =
                    n.min(self.caption_settings.max_words_per_line.max(1));
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SetCaptionMaxWords(n) => {
                self.caption_settings.max_words_per_line =
                    n.max(self.caption_settings.min_words_per_line);
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SelectCaptionDisplayLang(lang) => {
                self.caption_settings.language = lang;
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SelectCaptionTargetLang(code) => {
                self.caption_target_lang = code;
            }
            InspectorControlAction::DeleteCaptionTranslation => {
                if let Some(code) = self.caption_settings.language.clone() {
                    let prev = self.doc.clone();
                    openscreen_core::captions::delete_caption_translation(&mut self.doc, &code);
                    self.history.push_snapshot("Delete caption translation", prev);
                    self.caption_settings.language = None;
                    self.sync_caption_settings_to_doc();
                    self.status_banner = Some(format!("Deleted translation `{code}`"));
                }
            }
            InspectorControlAction::SetCaptionLane(lane) => {
                self.caption_settings.caption_lane = lane.to_string();
                self.sync_caption_settings_to_doc();
                self.inspector_scroll_y = 0.0;
            }
            InspectorControlAction::TranslateCaptions => {
                // Async LLM translation handled cleanly in win_shell::handle_ui_hit.
                self.status_banner = Some(format!("Translating captions -> {}...", self.caption_target_lang));
            }
            InspectorControlAction::ToggleCaptionsCustomize => {
                self.captions_customize_open = !self.captions_customize_open;
            }
            InspectorControlAction::SeekTranscriptWord(sec) => {
                let max_t = raw_timeline_duration_sec(&self.doc).max(1.0);
                self.timeline_sec = sec.clamp(0.0, max_t);
            }
            InspectorControlAction::SelectTranscriptWord(word_id, sec) => {
                let max_t = raw_timeline_duration_sec(&self.doc).max(1.0);
                self.timeline_sec = sec.clamp(0.0, max_t);
                let lane = self.caption_settings.caption_lane.clone();
                let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
                if let Some(w) = words.iter().find(|item| item.word_id == word_id) {
                    self.transcript_word_edit_draft = w.text.clone();
                }
                self.selected_transcript_word_id = Some(word_id.clone());
                self.transcript_selection_anchor_id = Some(word_id.clone());
                self.transcript_prose_selected_ids = vec![word_id];
            }
            InspectorControlAction::CutSelectedTranscriptWords { backward } => {
                let target_ids: Vec<String> = if !self.transcript_prose_selected_ids.is_empty() {
                    self.transcript_prose_selected_ids.clone()
                } else {
                    self.selected_transcript_word_id.clone().into_iter().collect()
                };
                if !target_ids.is_empty() {
                    let lane = self.caption_settings.caption_lane.clone();
                    let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
                    let sel_indices: Vec<usize> = words
                        .iter()
                        .enumerate()
                        .filter(|(_, w)| target_ids.iter().any(|id| id == &w.word_id))
                        .map(|(i, _)| i)
                        .collect();
                    let prev = self.doc.clone();
                    let changed = crate::transcript_ops::cut_kept_words_with_breathe(
                        &mut self.doc,
                        &words,
                        &target_ids,
                    );
                    if changed {
                        self.history.push_snapshot("Cut transcript words", prev);
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                    // Advance caret to previous (Backspace) or next (Delete) remaining kept word!
                    let updated = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
                    let next_word = if let (Some(&first_i), Some(&last_i)) =
                        (sel_indices.first(), sel_indices.last())
                    {
                        if backward {
                            (0..first_i)
                                .rev()
                                .find_map(|idx| updated.get(idx).filter(|w| !w.trimmed))
                                .or_else(|| {
                                    ((last_i + 1)..updated.len())
                                        .find_map(|idx| updated.get(idx).filter(|w| !w.trimmed))
                                })
                        } else {
                            ((last_i + 1)..updated.len())
                                .find_map(|idx| updated.get(idx).filter(|w| !w.trimmed))
                                .or_else(|| {
                                    (0..first_i)
                                        .rev()
                                        .find_map(|idx| updated.get(idx).filter(|w| !w.trimmed))
                                })
                        }
                    } else {
                        None
                    };
                    if let Some(nw) = next_word {
                        self.selected_transcript_word_id = Some(nw.word_id.clone());
                        self.transcript_selection_anchor_id = Some(nw.word_id.clone());
                        self.transcript_prose_selected_ids = vec![nw.word_id.clone()];
                        self.transcript_word_edit_draft = nw.text.clone();
                    } else {
                        self.selected_transcript_word_id = None;
                        self.transcript_selection_anchor_id = None;
                        self.transcript_prose_selected_ids.clear();
                    }
                }
            }
            InspectorControlAction::ToggleTrimSelectedWord => {
                let target_ids: Vec<String> = if !self.transcript_prose_selected_ids.is_empty() {
                    self.transcript_prose_selected_ids.clone()
                } else {
                    self.selected_transcript_word_id.clone().into_iter().collect()
                };
                if !target_ids.is_empty() {
                    let lane = self.caption_settings.caption_lane.clone();
                    let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
                    let matched: Vec<_> = words
                        .into_iter()
                        .filter(|w| target_ids.iter().any(|id| id == &w.word_id))
                        .collect();
                    if !matched.is_empty() {
                        let prev = self.doc.clone();
                        let changed = if matched.len() == 1 {
                            crate::transcript_ops::toggle_trim_for_word(&mut self.doc, &matched[0])
                        } else {
                            crate::transcript_ops::trim_word_span(&mut self.doc, &matched)
                        };
                        if changed {
                            self.history.push_snapshot("Toggle transcript trim", prev);
                            self.dirty = true;
                            self.scene_dirty = true;
                        }
                    }
                }
            }
            InspectorControlAction::TrimSelectedProseWords => {
                self.apply_panel_action(InspectorControlAction::ToggleTrimSelectedWord);
            }
            InspectorControlAction::ToggleTrimSilence(s0, s1) => {
                if s1 > s0 + 0.05 {
                    let asset_id = self
                        .active_clip_for_edit()
                        .map(|c| c.asset_id.clone())
                        .unwrap_or_else(|| "asset_screen_1".into());
                    let prev = self.doc.clone();
                    if crate::transcript_ops::toggle_trim_span(&mut self.doc, &asset_id, s0, s1, "Silence cut") {
                        self.history.push_snapshot("Toggle silence trim", prev);
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::RestoreTrimmedWord(word_id) => {
                let lane = self.caption_settings.caption_lane.clone();
                let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
                if let Some(item) = words.into_iter().find(|w| w.word_id == word_id && w.trimmed) {
                    let prev = self.doc.clone();
                    if crate::transcript_ops::toggle_trim_for_word(&mut self.doc, &item) {
                        self.history.push_snapshot("Restore trimmed word", prev);
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::RevertEditedWord(word_id) => {
                let lane = self.caption_settings.caption_lane.clone();
                let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
                if let Some(item) = words.into_iter().find(|w| w.word_id == word_id) {
                    let prev = self.doc.clone();
                    if crate::transcript_ops::revert_word_text(&mut self.doc, &item.asset_id, &word_id) {
                        self.history.push_snapshot("Revert edited word", prev);
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::StartEditSelectedWord => {
                if let Some(wid) = self.selected_transcript_word_id.clone() {
                    let lane = self.caption_settings.caption_lane.clone();
                    let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
                    if let Some(item) = words.into_iter().find(|w| w.word_id == wid) {
                        self.transcript_word_edit_draft = item.text;
                        self.focused_input = Some(InputFocusTarget::TranscriptWordEdit);
                    }
                }
            }
            InspectorControlAction::CommitEditSelectedWord => {
                if let Some(wid) = self.selected_transcript_word_id.clone() {
                    let lane = self.caption_settings.caption_lane.clone();
                    let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
                    if let Some(item) = words.into_iter().find(|w| w.word_id == wid) {
                        let prev = self.doc.clone();
                        if crate::transcript_ops::set_word_text(
                            &mut self.doc,
                            &item.asset_id,
                            &wid,
                            &self.transcript_word_edit_draft,
                        ) {
                            self.history.push_snapshot("Edit transcript word", prev);
                            self.dirty = true;
                            self.scene_dirty = true;
                            self.status_banner = Some("Word updated".into());
                        }
                    }
                }
                if self.focused_input == Some(InputFocusTarget::TranscriptWordEdit) {
                    self.focused_input = None;
                }
            }
            InspectorControlAction::OpenTranscriptInsertCard => {
                if self.narration_panel() {
                    self.narration_action(crate::narration::Action::Mode(crate::narration::Mode::Insert));
                } else {
                    self.begin_inline_transcript_insert(None);
                }
            }
            InspectorControlAction::CloseTranscriptInsertCard => {
                self.transcript_insert_open = false;
                self.transcript_insert_text.clear();
                self.inline_caret_char = 0;
                self.inline_sel_anchor_char = None;
                self.transcript_insert_error = None;
                self.transcript_insert_notice = None;
                if !self.transcript_insert_busy {
                    self.transcript_insert_status.clear();
                }
                self.inserted_clip_status.clear();
                if self.focused_input == Some(InputFocusTarget::TranscriptInsertText) {
                    self.focused_input = None;
                }
            }
            InspectorControlAction::SetTranscriptInsertSide(after) => {
                self.transcript_insert_side_after = after;
                if let Some(wid) = self.transcript_insert_anchor_word_id.clone() {
                    let lane = self.caption_settings.caption_lane.clone();
                    let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
                    if let Some(w) = words.iter().find(|item| item.word_id == wid) {
                        let at_sec = if after {
                            w.timeline_end_sec
                        } else {
                            w.timeline_start_sec
                        };
                        self.transcript_insert_anchor_label =
                            format!("\"{}\" ({})", w.text, format_timecode(at_sec));
                    }
                }
            }
            InspectorControlAction::SetTranscriptInsertSubtitleOnly(sub_only) => {
                self.transcript_insert_subtitle_only = sub_only;
            }
            InspectorControlAction::CycleTranscriptInsertProvider => {
                let enabled = crate::settings_store::enabled_tts_provider_specs();
                if !enabled.is_empty() {
                    let idx = enabled
                        .iter()
                        .position(|(_, id, _, _, _)| *id == self.transcript_insert_provider.as_str())
                        .unwrap_or(0);
                    let (_, next, _, _, _) = enabled[(idx + 1) % enabled.len()];
                    self.transcript_insert_provider = next.to_owned();
                    self.transcript_insert_voice = self
                        .insert_card_voices_for_provider(next)
                        .first()
                        .map(|v| v.voice_id.clone())
                        .unwrap_or_else(|| {
                            crate::settings_store::default_voice_for_tts_provider(next).to_owned()
                        });
                }
            }
            InspectorControlAction::CycleTranscriptInsertVoice => {
                let voices = self.insert_card_voices_for_provider(&self.transcript_insert_provider);
                if !voices.is_empty() {
                    let idx = voices
                        .iter()
                        .position(|v| v.voice_id == self.transcript_insert_voice)
                        .unwrap_or(0);
                    self.transcript_insert_voice =
                        voices[(idx + 1) % voices.len()].voice_id.clone();
                }
            }
            InspectorControlAction::SelectTranscriptInsertProvider(pid) => {
                if crate::settings_store::is_tts_provider_enabled(&pid) {
                    self.transcript_insert_provider = pid.clone();
                    self.transcript_insert_voice = self
                        .insert_card_voices_for_provider(&pid)
                        .first()
                        .map(|v| v.voice_id.clone())
                        .unwrap_or_else(|| {
                            crate::settings_store::default_voice_for_tts_provider(&pid).to_owned()
                        });
                }
            }
            InspectorControlAction::SelectTranscriptInsertVoice(vid) => {
                if !vid.trim().is_empty() {
                    self.transcript_insert_voice = vid;
                }
            }
            InspectorControlAction::SelectSettingsTtsVoice(vid) => {
                if !vid.trim().is_empty() {
                    self.tts_voice = vid.clone();
                    self.transcript_insert_voice = vid;
                }
            }
            InspectorControlAction::SelectElevenLabsModel(mid) => {
                if !mid.trim().is_empty() {
                    self.elevenlabs_model_id = mid;
                }
            }
            InspectorControlAction::SelectFalVoiceModel(mid) => {
                if !mid.trim().is_empty() {
                    self.fal_voice_model = mid;
                }
            }
            InspectorControlAction::SelectFalVideoModel(mid) => {
                if !mid.trim().is_empty() {
                    self.fal_video_model = mid;
                }
            }
            InspectorControlAction::SelectFalVideoResolution(res) => {
                self.fal_video_resolution =
                    crate::settings_store::fal_normalize_video_resolution(&res).to_owned();
            }
            InspectorControlAction::SelectFalLipsyncMode(mode) => {
                self.fal_lipsync_mode =
                    crate::settings_store::fal_normalize_lipsync_mode(&mode).to_owned();
            }
            InspectorControlAction::ToggleSettingsSyncHelp => {
                self.settings_sync_help_open = !self.settings_sync_help_open;
            }
            InspectorControlAction::SelectAvatarModel(mid) => {
                self.avatar_profile.avatar_model =
                    crate::settings_store::fal_normalize_avatar_model(&mid).to_owned();
            }
            InspectorControlAction::SelectAvatarResolution(res) => {
                self.avatar_profile.avatar_resolution =
                    crate::settings_store::fal_normalize_video_resolution(&res).to_owned();
            }
            InspectorControlAction::AvatarStartGuidedCapture
            | InspectorControlAction::AvatarStopGuidedCapture
            | InspectorControlAction::AvatarCancelGuidedCapture
            | InspectorControlAction::AvatarImportPortrait
            | InspectorControlAction::AvatarImportVoice
            | InspectorControlAction::AvatarClearProfile
            | InspectorControlAction::GenerateLayoutAvatarFromAudio
            | InspectorControlAction::GenerateLayoutAvatarFromScript
            | InspectorControlAction::CancelLayoutAvatarGen => {
                // Guided capture, native file dialogs, async fal.ai generation, and disk
                // persistence are handled in `win_shell.rs`.
            }
            InspectorControlAction::SelectLayoutAvatarMode(mode) => {
                self.layout_avatar_mode = mode.min(1);
                self.layout_avatar_error.clear();
                if self.focused_input == Some(InputFocusTarget::LayoutAvatarScript) {
                    self.focused_input = None;
                }
            }
            InspectorControlAction::RefreshElevenLabsVoices
            | InspectorControlAction::CloneVoiceFromRecording
            | InspectorControlAction::ResetProjectVoiceClone
            | InspectorControlAction::SubmitTranscriptInsert
            | InspectorControlAction::CancelTranscriptInsert
            | InspectorControlAction::RegenerateInsertedSpeechClip(_) => {
                // Async off-thread voice fetch/cloning/synthesis/ffmpeg/continuity handled in `win_shell.rs`.
            }
            InspectorControlAction::SelectInsertedSpeechClip(clip_id) => {
                self.select_inserted_speech_clip(&clip_id);
            }
            InspectorControlAction::CloseInsertedSpeechInspector => {
                if self.selected_id == self.selected_inserted_clip_id {
                    self.selected_id = None;
                }
                self.selected_inserted_clip_id = None;
                self.inline_caret_char = 0;
                self.inline_sel_anchor_char = None;
                if self.focused_input == Some(InputFocusTarget::InsertedClipEditText) {
                    self.focused_input = None;
                }
            }
            InspectorControlAction::CycleInsertedClipProvider => {
                let enabled = crate::settings_store::enabled_tts_provider_specs();
                if !enabled.is_empty() {
                    let idx = enabled
                        .iter()
                        .position(|(_, id, _, _, _)| *id == self.inserted_clip_edit_provider.as_str())
                        .unwrap_or(0);
                    let (_, next, _, _, _) = enabled[(idx + 1) % enabled.len()];
                    self.inserted_clip_edit_provider = next.to_owned();
                    self.inserted_clip_edit_voice = self
                        .voices_for_provider(next)
                        .first()
                        .map(|v| v.voice_id.clone())
                        .unwrap_or_else(|| {
                            crate::settings_store::default_voice_for_tts_provider(next).to_owned()
                        });
                }
            }
            InspectorControlAction::CycleInsertedClipVoice => {
                let voices = self.voices_for_provider(&self.inserted_clip_edit_provider);
                if !voices.is_empty() {
                    let idx = voices
                        .iter()
                        .position(|v| v.voice_id == self.inserted_clip_edit_voice)
                        .unwrap_or(0);
                    self.inserted_clip_edit_voice =
                        voices[(idx + 1) % voices.len()].voice_id.clone();
                }
            }
            InspectorControlAction::SelectInsertedClipProvider(pid) => {
                if crate::settings_store::is_tts_provider_enabled(&pid) {
                    self.inserted_clip_edit_provider = pid.clone();
                    self.inserted_clip_edit_voice = self
                        .voices_for_provider(&pid)
                        .first()
                        .map(|v| v.voice_id.clone())
                        .unwrap_or_else(|| {
                            crate::settings_store::default_voice_for_tts_provider(&pid).to_owned()
                        });
                }
            }
            InspectorControlAction::SelectInsertedClipVoice(vid) => {
                if !vid.trim().is_empty() {
                    self.inserted_clip_edit_voice = vid;
                }
            }
            InspectorControlAction::SetInsertedClipSubtitleOnly(sub_only) => {
                self.inserted_clip_edit_subtitle_only = sub_only;
            }
            InspectorControlAction::DeleteInsertedSpeechClip(clip_id) => {
                let prev = self.doc.clone();
                if crate::transcript_ops::remove_inserted_speech_clip(&mut self.doc, &clip_id) {
                    self.history.push_snapshot("Delete inserted speech", prev);
                    if self.selected_inserted_clip_id.as_deref() == Some(clip_id.as_str()) {
                        self.selected_inserted_clip_id = None;
                    }
                    if self.updating_inserted_clip_id.as_deref() == Some(clip_id.as_str()) {
                        self.updating_inserted_clip_id = None;
                    }
                    if self.selected_id.as_deref() == Some(clip_id.as_str()) {
                        self.selected_id = None;
                    }
                    if self.focused_input == Some(InputFocusTarget::InsertedClipEditText) {
                        self.focused_input = None;
                        self.inline_caret_char = 0;
                        self.inline_sel_anchor_char = None;
                    }
                    self.dirty = true;
                    self.scene_dirty = true;
                    self.status_banner = Some("Deleted inserted speech & rejoined clip".into());
                }
            }
            InspectorControlAction::BeginInlineEditInsertedClip(clip_id) => {
                let _ = self.begin_inline_edit_inserted_clip(&clip_id);
            }
            InspectorControlAction::DismissTranscriptInsertBanner => {
                self.transcript_insert_error = None;
                self.transcript_insert_notice = None;
                if !self.transcript_insert_busy {
                    self.transcript_insert_status.clear();
                }
                self.inserted_clip_status.clear();
            }
            InspectorControlAction::OpenAvatarStudioSettings | InspectorControlAction::OpenVoiceSettings => {
                self.dialog = ActiveDialog::Settings;
                self.settings_tab = SettingsTab::VoiceLipSync;
                self.dialog_scroll_y = 0.0;
                self.open_dropdown = None;
                self.focused_input = None;
            }
            InspectorControlAction::OpenElevenLabsSetupGuide => {
                self.dialog = ActiveDialog::ElevenLabsSetupGuide;
                self.dialog_scroll_y = 0.0;
                self.open_dropdown = None;
                self.focused_input = None;
            }
            InspectorControlAction::OpenExternalUrl(_) => {
                // Handled in `win_shell.rs` via Win32 `ShellExecuteW`.
            }
            InspectorControlAction::InsertSynthWord => {
                let asset_id = self
                    .active_clip_for_edit()
                    .map(|c| c.asset_id.clone())
                    .or_else(|| self.doc.transcripts.first().map(|t| t.asset_id.clone()))
                    .or_else(|| self.doc.transcript.as_ref().map(|t| t.asset_id.clone()));
                if let Some(aid) = asset_id {
                    let prev = self.doc.clone();
                    if let Some(new_id) = crate::transcript_ops::insert_synth_word(
                        &mut self.doc,
                        &aid,
                        self.selected_transcript_word_id.as_deref(),
                        "[note]",
                    ) {
                        self.history.push_snapshot("Insert transcript word", prev);
                        self.selected_transcript_word_id = Some(new_id);
                        self.transcript_word_edit_draft = "[note]".into();
                        self.focused_input = Some(InputFocusTarget::TranscriptWordEdit);
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::CutTranscriptSilences => {
                let prev = self.doc.clone();
                let count = crate::transcript_ops::cut_silences(&mut self.doc, 0.7);
                if count > 0 {
                    self.history.push_snapshot("Cut silences", prev);
                    self.dirty = true;
                    self.scene_dirty = true;
                    self.status_banner = Some(format!("Cut {count} silence gap(s)"));
                } else {
                    self.status_banner = Some("No long silences detected".into());
                }
            }
            InspectorControlAction::CutTranscriptFillers => {
                let prev = self.doc.clone();
                let count = crate::transcript_ops::cut_fillers(&mut self.doc);
                if count > 0 {
                    self.history.push_snapshot("Cut filler words", prev);
                    self.dirty = true;
                    self.scene_dirty = true;
                    self.status_banner = Some(format!("Cut {count} filler word(s)"));
                } else {
                    self.status_banner = Some("No filler words found".into());
                }
            }
            InspectorControlAction::SetZoomDepth(depth) => {
                if let Some(sel) = self.selected_id.clone() {
                    if pill_ops::edit_zoom(&mut self.doc, &sel, |z| {
                        z.depth = depth;
                        z.custom_scale = None;
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetZoom3dCamera(mode) => {
                if let Some(sel) = self.selected_id.clone() {
                    let preset = match mode {
                        "orbit" => Some(Rotation3DPreset::Orbit),
                        "left" => Some(Rotation3DPreset::Left),
                        "right" => Some(Rotation3DPreset::Right),
                        _ => None,
                    };
                    if pill_ops::edit_zoom(&mut self.doc, &sel, |z| {
                        openscreen_core::style_math::apply_zoom_rotation_preset(z, preset);
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetZoomFocusMode(mode) => {
                if let Some(sel) = self.selected_id.clone() {
                    self.doc.expand_auto_focus_all();
                    if pill_ops::edit_zoom(&mut self.doc, &sel, |z| {
                        z.focus_mode = Some(if mode == "auto" {
                            ZoomFocusMode::Auto
                        } else {
                            ZoomFocusMode::Manual
                        });
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetZoomHideCursor(hide) => {
                if let Some(sel) = self.selected_id.clone() {
                    if pill_ops::edit_zoom(&mut self.doc, &sel, |z| {
                        z.hide_cursor = Some(hide);
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::ResetZoomFocus => {
                if let Some(sel) = self.selected_id.clone() {
                    if pill_ops::edit_zoom(&mut self.doc, &sel, |z| {
                        z.focus.cx = 0.5;
                        z.focus.cy = 0.5;
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetSpeedMultiplier(mult) => {
                self.change_speed(f64::from(mult));
            }
            InspectorControlAction::SetAnnotationType(kind) => {
                if let Some(sel) = self.selected_id.clone() {
                    if self.focused_input == Some(InputFocusTarget::AnnotationText) {
                        self.focused_input = None;
                    }
                    if pill_ops::edit_annotation(&mut self.doc, &sel, |a| {
                        a.kind = kind;
                        match kind {
                            AnnotationType::Text => {
                                let txt = a
                                    .text_content
                                    .as_deref()
                                    .filter(|s| !s.is_empty())
                                    .or_else(|| {
                                        (!a.content.is_empty() && !a.content.starts_with("data:"))
                                            .then_some(a.content.as_str())
                                    })
                                    .unwrap_or("Callout")
                                    .to_string();
                                a.content = txt.clone();
                                a.text_content = Some(txt);
                            }
                            AnnotationType::Figure => {
                                if a.figure_data.is_none() {
                                    a.figure_data = Some(default_annotation_figure_data());
                                }
                            }
                            AnnotationType::Blur => {
                                if a.blur_data.is_none() {
                                    a.blur_data = Some(default_annotation_blur_data());
                                }
                            }
                            AnnotationType::Image => {
                                if let Some(ref img) = a.image_content {
                                    a.content = img.clone();
                                } else if a.content == "Callout" {
                                    a.content.clear();
                                }
                            }
                        }
                    }) {
                        self.reanchor_annotation(&sel);
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetAnnotationFontSize(sz) => {
                if let Some(sel) = self.selected_id.clone() {
                    let clamped =
                        f64::from(sz).clamp(ANNOTATION_FONT_SIZE_MIN, ANNOTATION_FONT_SIZE_MAX).round();
                    if pill_ops::edit_annotation(&mut self.doc, &sel, |a| {
                        let prev = a.style.font_size;
                        a.style.font_size = clamped;
                        if a.kind == AnnotationType::Text && prev.is_finite() && prev > 1e-3 {
                            let ratio = (clamped / prev).clamp(0.1, 10.0);
                            let cx = a.position.x + a.size.width * 0.5;
                            let cy = a.position.y + a.size.height * 0.5;
                            let nw = (a.size.width * ratio).clamp(2.0, 100.0);
                            let nh = (a.size.height * ratio).clamp(2.0, 100.0);
                            a.size.width = nw;
                            a.size.height = nh;
                            a.position.x = (cx - nw * 0.5).clamp(0.0, (100.0 - nw).max(0.0));
                            a.position.y = (cy - nh * 0.5).clamp(0.0, (100.0 - nh).max(0.0));
                        }
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetAnnotationTextColor(hex) => {
                if let Some(sel) = self.selected_id.clone() {
                    if pill_ops::edit_annotation(&mut self.doc, &sel, |a| {
                        a.style.color = hex.to_owned();
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetAnnotationBgPlate(plate) => {
                if let Some(sel) = self.selected_id.clone() {
                    if pill_ops::edit_annotation(&mut self.doc, &sel, |a| {
                        apply_annotation_text_plate(&mut a.style, plate);
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetAnnotationTextAnimation(anim) => {
                if let Some(sel) = self.selected_id.clone() {
                    if pill_ops::edit_annotation(&mut self.doc, &sel, |a| {
                        a.style.text_animation = Some(anim);
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetAnnotationArrowDirection(dir) => {
                if let Some(sel) = self.selected_id.clone() {
                    if pill_ops::edit_annotation(&mut self.doc, &sel, |a| {
                        a.figure_data
                            .get_or_insert_with(default_annotation_figure_data)
                            .arrow_direction = dir;
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetAnnotationArrowColor(hex) => {
                if let Some(sel) = self.selected_id.clone() {
                    if pill_ops::edit_annotation(&mut self.doc, &sel, |a| {
                        a.figure_data
                            .get_or_insert_with(default_annotation_figure_data)
                            .color = hex.to_owned();
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetAnnotationArrowStrokeWidth(w) => {
                if let Some(sel) = self.selected_id.clone() {
                    let clamped = f64::from(w.round().clamp(1.0, 20.0));
                    if pill_ops::edit_annotation(&mut self.doc, &sel, |a| {
                        a.figure_data
                            .get_or_insert_with(default_annotation_figure_data)
                            .stroke_width = clamped;
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetAnnotationBlurType(bt) => {
                if let Some(sel) = self.selected_id.clone() {
                    if pill_ops::edit_annotation(&mut self.doc, &sel, |a| {
                        a.blur_data
                            .get_or_insert_with(default_annotation_blur_data)
                            .kind = bt;
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetAnnotationBlurShape(bs) => {
                if let Some(sel) = self.selected_id.clone() {
                    if pill_ops::edit_annotation(&mut self.doc, &sel, |a| {
                        a.blur_data
                            .get_or_insert_with(default_annotation_blur_data)
                            .shape = bs;
                    }) {
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::PickAnnotationImage => {}
            InspectorControlAction::SetAnnotationImagePath(path) => {
                if let Some(sel) = self.selected_id.clone() {
                    if pill_ops::edit_annotation(&mut self.doc, &sel, |a| {
                        a.kind = AnnotationType::Image;
                        a.image_content = Some(path.clone());
                        a.content = path.clone();
                    }) {
                        self.reanchor_annotation(&sel);
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SplitSelectedClip => {
                if let Some(sel) = self.selected_id.clone() {
                    let at_sec = self.timeline_sec;
                    let _ = self.apply_command(DocumentCommand::SplitClip {
                        clip_id: sel,
                        at_timeline_sec: at_sec,
                    });
                }
            }
            InspectorControlAction::DeleteSelectedRegion => {
                if let Some(sel) = self.selected_id.clone() {
                    if self.doc.timeline.clips.iter().any(|c| c.id == sel) {
                        if self
                            .apply_command(DocumentCommand::DeleteClip { clip_id: sel })
                            .is_ok()
                        {
                            self.selected_id = None;
                            let max_t = raw_timeline_duration_sec(&self.doc).max(0.0);
                            self.timeline_sec = self.timeline_sec.clamp(0.0, max_t);
                            self.sync_legacy_speed_regions();
                        }
                    } else if self
                        .doc
                        .shader_effect_ranges
                        .as_ref()
                        .is_some_and(|rs| rs.iter().any(|r| r.id == sel))
                    {
                        if self
                            .apply_command(DocumentCommand::RemoveShaderEffectRange {
                                range_id: sel,
                            })
                            .is_ok()
                        {
                            self.selected_id = None;
                        }
                    } else {
                        let prev = self.doc.clone();
                        let mut removed = pills::remove_region_pill(&mut self.doc.zoom_ranges, &sel)
                            || pills::remove_region_pill(&mut self.doc.annotations, &sel)
                            || pills::remove_trim_pill(&mut self.doc, &sel)
                            || pill_ops::delete_speed(&mut self.doc, &sel);
                        let au_before = self.doc.audio_tracks.len();
                        self.doc.audio_tracks.retain(|a| a.id != sel);
                        removed |= self.doc.audio_tracks.len() != au_before;

                        self.selected_id = None;
                        if removed {
                            self.history.push_snapshot("Delete region", prev);
                            self.dirty = true;
                            self.scene_dirty = true;
                        }
                    }
                }
            }
            InspectorControlAction::ClearSelection => {
                self.selected_id = None;
            }
            InspectorControlAction::RecToggleSystemAudio => {
                self.rec_system_audio = !self.rec_system_audio;
            }
            InspectorControlAction::RecToggleMic => {
                self.rec_mic = !self.rec_mic;
            }
            InspectorControlAction::RecToggleCamera => {
                self.rec_camera = !self.rec_camera;
            }
            InspectorControlAction::RecToggleEditableCursor => {
                self.rec_editable_cursor = !self.rec_editable_cursor;
            }
            InspectorControlAction::RecToggleAutoZoom => {
                self.rec_auto_zoom = !self.rec_auto_zoom;
            }
            InspectorControlAction::RecToggleEchoCancellation => {
                self.rec_echo_cancellation = !self.rec_echo_cancellation;
            }
            InspectorControlAction::RecToggleHideIcons => {
                self.rec_hide_icons = !self.rec_hide_icons;
            }
            InspectorControlAction::DialogSelectExportDestination(dest) => {
                if self.export_is_busy() || self.share_is_busy() {
                    return;
                }
                self.export_destination = dest;
                self.export_error_message = None;
                if dest.requires_mp4() && self.export_format == "gif" {
                    self.export_format = "mp4".to_string();
                    if ![24_u32, 30, 60].contains(&self.export_fps) {
                        self.export_fps = 60;
                    }
                    if self.export_quality == "480p" {
                        self.export_quality = "1080p".to_string();
                    }
                }
            }
            InspectorControlAction::DialogEditExportSettings => {
                if self.export_is_busy() || self.share_is_busy() {
                    return;
                }
                self.export_phase = ExportPhase::Idle;
                self.export_error_message = None;
                self.export_star_prompt_visible = false;
                self.export_pending_destination = None;
                self.dialog_scroll_y = 0.0;
                self.reset_share_state();
            }
            InspectorControlAction::DialogSelectFormat(fmt) => {
                if self.export_is_busy() {
                    return;
                }
                if self.export_phase == ExportPhase::Done {
                    self.export_phase = ExportPhase::Idle;
                    self.reset_share_state();
                }
                self.export_format = fmt.to_string();
                if fmt == "gif" {
                    if self.export_destination.requires_mp4() {
                        self.export_destination =
                            openscreen_app::sharing::ExportDestination::LocalFile;
                    }
                    if ![15_u32, 20, 25, 30].contains(&self.export_fps) {
                        self.export_fps = 15;
                    }
                    if self.export_quality == "Source" {
                        self.export_quality = "720p".to_string();
                    }
                } else {
                    if ![24_u32, 30, 60].contains(&self.export_fps) {
                        self.export_fps = 60;
                    }
                    if self.export_quality == "480p" {
                        self.export_quality = "1080p".to_string();
                    }
                }
            }
            InspectorControlAction::DialogSelectFps(fps) => {
                if !self.export_is_busy() {
                    if self.export_phase == ExportPhase::Done {
                        self.export_phase = ExportPhase::Idle;
                        self.reset_share_state();
                    }
                    self.export_fps = fps;
                }
            }
            InspectorControlAction::DialogSelectQuality(q) => {
                if !self.export_is_busy() {
                    if self.export_phase == ExportPhase::Done {
                        self.export_phase = ExportPhase::Idle;
                        self.reset_share_state();
                    }
                    self.export_quality = q.to_string();
                }
            }
            InspectorControlAction::SetExportGifSize(sz) => {
                if !self.export_is_busy() {
                    if self.export_phase == ExportPhase::Done {
                        self.export_phase = ExportPhase::Idle;
                        self.reset_share_state();
                    }
                    self.export_gif_size = sz;
                }
            }
            InspectorControlAction::ToggleExportGifLoop => {
                if !self.export_is_busy() {
                    if self.export_phase == ExportPhase::Done {
                        self.export_phase = ExportPhase::Idle;
                        self.reset_share_state();
                    }
                    self.export_gif_loop = !self.export_gif_loop;
                }
            }
            InspectorControlAction::ExportStarOnGithub
            | InspectorControlAction::DismissExportStarPrompt => {
                self.star_prompt_dismissed = true;
                self.export_star_prompt_visible = false;
            }
            InspectorControlAction::CloseExportModal => {
                if !self.export_is_busy() && !self.share_is_busy() {
                    self.reset_export_modal_state();
                    self.dialog = ActiveDialog::None;
                    self.dialog_scroll_y = 0.0;
                    self.focused_input = None;
                }
            }
            InspectorControlAction::DialogExportToDestination(dest) => {
                if self.export_is_busy() || self.share_is_busy() {
                    return;
                }
                self.export_destination = dest;
                if dest.requires_mp4() && self.export_format == "gif" {
                    self.export_format = "mp4".to_string();
                    if ![24_u32, 30, 60].contains(&self.export_fps) {
                        self.export_fps = 60;
                    }
                    if self.export_quality == "480p" {
                        self.export_quality = "1080p".to_string();
                    }
                }
                let out_path = PathBuf::from(openscreen_core::export::sanitize_export_filename(
                    &self.doc.project.title,
                    &self.export_format,
                ));
                let _ = self.build_current_export_plan(out_path.clone());
                let fp = self.current_export_fingerprint();
                self.export_phase = ExportPhase::Done;
                self.export_running = false;
                self.export_saved_with_credit = self.export_credit;
                self.export_last_output_path = Some(out_path);
                self.export_last_fingerprint = Some(fp);
                self.export_elapsed_sec = 0.1;
                self.export_video_duration_s =
                    openscreen_core::export::speed_adjusted_output_duration_sec(&self.doc);
                self.successful_exports = self.successful_exports.saturating_add(1);
                self.export_star_prompt_visible = crate::settings_store::offers_star_prompt(
                    self.successful_exports,
                    self.star_prompt_dismissed,
                    false,
                );
            }
            InspectorControlAction::DialogConfirmExport => {
                if !self.export_is_busy() {
                    let out_path = PathBuf::from(openscreen_core::export::sanitize_export_filename(
                        &self.doc.project.title,
                        &self.export_format,
                    ));
                    let _ = self.build_current_export_plan(out_path.clone());
                    let fp = self.current_export_fingerprint();
                    self.export_phase = ExportPhase::Done;
                    self.export_running = false;
                    self.export_saved_with_credit = self.export_credit;
                    self.export_last_output_path = Some(out_path);
                    self.export_last_fingerprint = Some(fp);
                    self.export_elapsed_sec = 0.1;
                    self.export_video_duration_s =
                        openscreen_core::export::speed_adjusted_output_duration_sec(&self.doc);
                    self.successful_exports = self.successful_exports.saturating_add(1);
                    self.export_star_prompt_visible = crate::settings_store::offers_star_prompt(
                        self.successful_exports,
                        self.star_prompt_dismissed,
                        false,
                    );
                    self.status_banner = Some(format!(
                        "Export plan ready: {} · {} · {} fps",
                        self.export_format.to_ascii_uppercase(),
                        self.export_quality,
                        self.export_fps
                    ));
                }
            }
            InspectorControlAction::DialogCancel => {
                if self.dialog == ActiveDialog::Export && self.export_is_busy() {
                    return;
                }
                if self.dialog == ActiveDialog::Export {
                    self.reset_export_modal_state();
                }
                self.edit_clip_playing = false;
                self.dialog = self.transcript_review.after(self.dialog);
                self.dialog_scroll_y = 0.0;
                self.settings_sync_help_open = false;
                self.capturing_shortcut = None;
                self.focused_input = None;
            }
            InspectorControlAction::SetClipGainDb(curve, db) => {
                // The whole drag is one undo step, taken by the shell.
                let Some(clip_id) = self.selected_id.clone() else { return };
                let snapped = f64::from((db * 2.0).round() / 2.0);
                let edit = openscreen_core::level_lane::set_clip_volume(&self.doc, &clip_id, curve, Some(snapped), None);
                if openscreen_core::commands::apply_command_raw(&mut self.doc, edit).is_ok() {
                    self.dirty = true;
                    self.scene_dirty = true;
                }
            }
            InspectorControlAction::ToggleClipMute(curve) => {
                let Some(clip_id) = self.selected_id.clone() else { return };
                let volumes = openscreen_core::level_lane::clip_volumes(&self.doc, &clip_id);
                let Some(volume) = volumes.iter().find(|v| v.curve == curve) else { return };
                let edit = openscreen_core::level_lane::set_clip_volume(&self.doc, &clip_id, curve, None, Some(!volume.muted));
                let _ = self.apply_command(edit);
            }
            InspectorControlAction::SetAudioTrackGainDb(db) => {
                let snapped = ((db.clamp(-36.0, 12.0) * 2.0).round() / 2.0) as f64;
                if let Some(sel_id) = self.selected_id.clone() {
                    if let Some(track) = self.doc.audio_tracks.iter_mut().find(|t| t.id == sel_id) {
                        track.gain_db = snapped;
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetAudioTrackFadeInMs(ms) => {
                let snapped = (((ms.min(5000) + 25) / 50) * 50) as u64;
                if let Some(sel_id) = self.selected_id.clone() {
                    if let Some(track) = self.doc.audio_tracks.iter_mut().find(|t| t.id == sel_id) {
                        track.fade_in_ms = snapped;
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetAudioTrackFadeOutMs(ms) => {
                let snapped = (((ms.min(5000) + 25) / 50) * 50) as u64;
                if let Some(sel_id) = self.selected_id.clone() {
                    if let Some(track) = self.doc.audio_tracks.iter_mut().find(|t| t.id == sel_id) {
                        track.fade_out_ms = snapped;
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::ToggleAudioTrackMute => {
                if let Some(sel_id) = self.selected_id.clone() {
                    let prev = self.doc.clone();
                    if let Some(track) = self.doc.audio_tracks.iter_mut().find(|t| t.id == sel_id) {
                        track.muted = !track.muted;
                        self.history.push_snapshot("Toggle audio track mute", prev);
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::ToggleAudioTrackLoop => {
                if let Some(sel_id) = self.selected_id.clone() {
                    let prev = self.doc.clone();
                    let prog_end_ms = raw_timeline_duration_sec(&self.doc) * 1000.0;
                    if let Some(track) = self.doc.audio_tracks.iter_mut().find(|t| t.id == sel_id) {
                        track.loop_enabled = !track.loop_enabled;
                        if track.loop_enabled && prog_end_ms > track.end_ms {
                            track.end_ms = prog_end_ms;
                        }
                        self.history.push_snapshot("Toggle audio track loop", prev);
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::ResetSelectedAudioTrack => {
                if let Some(sel_id) = self.selected_id.clone() {
                    let prev = self.doc.clone();
                    if let Some(track) = self.doc.audio_tracks.iter_mut().find(|t| t.id == sel_id) {
                        if track.kind == openscreen_core::document::AudioTrackKind::Music {
                            track.gain_db = -18.0;
                            track.fade_in_ms = 1000;
                            track.fade_out_ms = 1000;
                        } else {
                            track.gain_db = 0.0;
                            track.fade_in_ms = 0;
                            track.fade_out_ms = 0;
                        }
                        track.muted = false;
                        track.loop_enabled = false;
                        self.history.push_snapshot("Reset audio track", prev);
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::InspectLegacyTake(id) => {
                self.selected_id = Some(id);
                self.inspector_scroll_y = 0.0;
            }
            InspectorControlAction::OpenExportFile
            | InspectorControlAction::CancelSttTranscription => {}
            InspectorControlAction::DialogSettingsTab(tab) => {
                self.settings_tab = tab;
                self.dialog_scroll_y = 0.0;
                self.settings_sync_help_open = false;
                self.settings_status_line.clear();
                self.focused_input = None;
                self.open_dropdown = None;
            }
            InspectorControlAction::ToggleAudioTts => {
                self.audio_tts_expanded = !self.audio_tts_expanded;
            }
            InspectorControlAction::OpenChatHistory => {
                self.dialog = ActiveDialog::ChatHistory;
                self.dialog_scroll_y = 0.0;
            }
            InspectorControlAction::DialogToggleAgentEdits
            | InspectorControlAction::AcpToggleAllowEdits => {
                self.acp.config.allow_openscreen_edits = !self.acp.config.allow_openscreen_edits;
                self.allow_agent_edits = self.acp.config.allow_openscreen_edits;
                let _ = self.acp.persist_config(&self.settings_dir);
            }
            InspectorControlAction::AcpSelectHarness(id) => {
                self.acp.select_harness(&id);
                self.focused_input = None;
            }
            InspectorControlAction::AcpToggleUseFalWithOpenCode => {
                self.acp.config.use_fal_with_opencode = !self.acp.config.use_fal_with_opencode;
                let _ = self.acp.persist_config(&self.settings_dir);
            }
            InspectorControlAction::AcpOpenFalVoiceSettings => {
                self.dialog = ActiveDialog::Settings;
                self.settings_tab = SettingsTab::VoiceLipSync;
                self.dialog_scroll_y = 0.0;
                self.focused_input = None;
                self.open_dropdown = None;
            }
            InspectorControlAction::AcpSaveCustomHarness => {
                self.acp.sync_custom_draft_to_config();
                self.acp.selected_harness_id = openscreen_acp::HarnessId::Custom.as_str().to_string();
                let _ = self.acp.persist_config(&self.settings_dir);
                self.acp.detection = crate::acp_runtime::detect_harnesses_for_app(
                    &self.settings_dir,
                    self.fal_key_saved,
                );
            }
            InspectorControlAction::AcpSelectRegistryAgent(idx) => {
                if let Some(name) = self.acp.apply_registry_agent(idx) {
                    let _ = self.acp.persist_config(&self.settings_dir);
                    self.acp.detection = crate::acp_runtime::detect_harnesses_for_app(
                        &self.settings_dir,
                        self.fal_key_saved,
                    );
                    let msg = format!("Selected ACP Registry agent: {name}");
                    self.acp.status_message = Some(msg.clone());
                    self.status_banner = Some(msg);
                }
            }
            InspectorControlAction::AcpOpenWizard => {
                self.chat_open = true;
                self.acp.wizard_override = true;
                self.chat_scroll_y = 0.0;
            }
            InspectorControlAction::AcpDisconnect => {
                self.acp.mark_disconnected(true);
                self.chat_running = false;
                self.acp.status_message = Some("Disconnected ACP harness".into());
            }
            InspectorControlAction::AcpDismissAuthBanner => {
                self.acp.auth_banner = None;
            }
            InspectorControlAction::AcpToggleThought(idx) => {
                self.acp.toggle_thought(idx);
            }
            InspectorControlAction::AcpSelectModel(model_id) => {
                self.acp.active_model_id = Some(model_id.clone());
                self.acp.config.model_id = Some(model_id);
                let _ = self.acp.persist_config(&self.settings_dir);
            }
            InspectorControlAction::AcpSelectMode(mode_id) => {
                self.acp.active_mode_id = Some(mode_id.clone());
                self.acp.config.mode_id = Some(mode_id);
                let _ = self.acp.persist_config(&self.settings_dir);
            }
            InspectorControlAction::AcpInstallManagedOpenCode
            | InspectorControlAction::AcpRecheckHarnesses
            | InspectorControlAction::AcpBrowseRegistry
            | InspectorControlAction::AcpConnect
            | InspectorControlAction::AcpSwitchToOpenCodeFal
            | InspectorControlAction::AcpCopyInstallCommand
            | InspectorControlAction::AcpCopyLiveMcpSnippet
            | InspectorControlAction::AcpCopyAuthLoginCommand
            | InspectorControlAction::AcpRespondPermission { .. } => {
                // Handled in `win_shell.rs` with live controller / background worker / clipboard.
            }
            InspectorControlAction::ApplyStudioPreset(idx) => {
                let preset = STUDIO_PRESETS[idx % STUDIO_PRESETS.len()];
                self.bg_preset_idx = idx % STUDIO_PRESETS.len();
                self.bg_tab = preset.bg_tab;
                self.wallpaper_value = preset.wallpaper.to_string();
                self.padding_pct = preset.padding_pct;
                self.roundness_px = preset.roundness_px;
                self.shadow_level = preset.shadow;
                self.frame_style = preset.frame;
                self.aspect_ratio = preset.ratio.to_string();
                let frame_str = match preset.frame {
                    FrameStyleKind::None => "none",
                    FrameStyleKind::Window => "window",
                    FrameStyleKind::Browser => "monitor",
                    FrameStyleKind::Laptop => "laptop",
                    FrameStyleKind::Phone => "phone",
                };
                let shadow_val = preset.shadow.intensity();
                remove_legacy_editor_field(&mut self.doc, "wallpaperGradient");
                set_legacy_editor_field(&mut self.doc, "wallpaper", serde_json::json!(preset.wallpaper));
                set_legacy_editor_field(&mut self.doc, "padding", serde_json::json!(preset.padding_pct as f64));
                set_legacy_editor_field(&mut self.doc, "borderRadius", serde_json::json!(preset.roundness_px as f64));
                let ratio_val = if preset.ratio.eq_ignore_ascii_case("auto") {
                    "auto"
                } else {
                    preset.ratio
                };
                set_legacy_editor_field(&mut self.doc, "aspectRatio", serde_json::json!(ratio_val));
                let frame_theme_str = match self.frame_theme {
                    FrameThemeKind::Dark => "dark",
                    FrameThemeKind::Light => "light",
                };
                set_legacy_editor_field(&mut self.doc, "frame", serde_json::json!(frame_str));
                set_legacy_editor_field(&mut self.doc, "frameTheme", serde_json::json!(frame_theme_str));
                set_legacy_editor_field(&mut self.doc, "shadowIntensity", serde_json::json!(shadow_val));
                self.presets_menu_open = false;
                self.dirty = true;
                self.scene_dirty = true;
                self.status_banner = Some(format!("Preset applied: {}", preset.label));
            }
            InspectorControlAction::SelectWhisperModel(idx) => {
                self.whisper_model_idx = idx % openscreen_core::stt::WHISPER_DOWNLOAD_CATALOG.len();
            }
            InspectorControlAction::SelectMediaTranscriptLang(lang) => {
                self.media_transcript_lang = lang.clone();
                self.stt_language = lang;
            }
            InspectorControlAction::OpenDropdown(_) => {
                // Anchored dropdown opening handled in `win_shell.rs` with control rect.
            }
            InspectorControlAction::ToggleAutoTranscribe => {
                self.auto_transcribe_import = !self.auto_transcribe_import;
            }
            InspectorControlAction::SelectSttLanguage(lang) => {
                self.stt_language = lang.to_string();
            }
            InspectorControlAction::TranscribeActiveClip => {
                let st = crate::settings_store::probe_stt_runtime(&self.settings_dir.join("models"));
                self.stt_status = st.summary.clone();
                self.settings_status_line = st.summary;
            }
            InspectorControlAction::FocusSettingsField(target) => {
                self.focus_text_input(target, None, false);
            }
            InspectorControlAction::ToggleMcpServer => {
                self.mcp_server_enabled = !self.mcp_server_enabled;
                self.mcp_status.enabled = self.mcp_server_enabled;
                self.settings_status_line = if self.mcp_server_enabled {
                    "Starting MCP HTTP server...".into()
                } else {
                    "MCP server stopped".into()
                };
            }
            InspectorControlAction::ToggleMcpAllowEdits => {
                self.mcp_status.allow_edits = !self.mcp_status.allow_edits;
                self.allow_agent_edits = self.mcp_status.allow_edits;
            }
            InspectorControlAction::ToggleMcpShowToken => {
                self.mcp_show_token = !self.mcp_show_token;
            }
            InspectorControlAction::ApplyMcpPort
            | InspectorControlAction::CopyMcpToken
            | InspectorControlAction::RegenerateMcpToken
            | InspectorControlAction::CopyMcpClaudeCmd
            | InspectorControlAction::CopyMcpCodexCmd => {}
            InspectorControlAction::ShortcutsResetDefaults => {
                if let Some(ref mut draft) = self.shortcuts_draft {
                    draft.reset_defaults();
                    self.shortcut_conflict_error = None;
                    self.shortcut_pending_swap = None;
                } else {
                    self.shortcuts.reset_defaults();
                    if let Err(err) = self.shortcuts.save(&self.settings_dir) {
                        eprintln!("[ui_model] shortcuts save failed: {err:#}");
                    }
                }
                self.capturing_shortcut = None;
                self.status_banner = Some("Shortcuts reset to defaults".into());
            }
            InspectorControlAction::ShortcutBeginCapture(act) => {
                self.shortcut_conflict_error = None;
                self.shortcut_pending_swap = None;
                self.capturing_shortcut = if self.capturing_shortcut == Some(act) {
                    None
                } else {
                    Some(act)
                };
            }
            InspectorControlAction::RecSetSourceFilter(filter) => {
                self.rec_source_filter = filter.to_string();
                if let Some(idx) = self
                    .rec_sources
                    .iter()
                    .position(|s| s.source_type == filter)
                {
                    self.rec_source_idx = idx;
                }
            }
            InspectorControlAction::OpenRecordSourcePicker => {
                self.dialog = ActiveDialog::RecordSourcePicker;
                self.app_menu_open = false;
                self.presets_menu_open = false;
            }
            InspectorControlAction::RefreshRecordSources => {
                let prev_id = self
                    .rec_sources
                    .get(self.rec_source_idx)
                    .map(|s| s.id.clone());
                self.rec_sources = crate::capture::enumerate_capture_sources();
                if let Some(pid) = prev_id {
                    if let Some(pos) = self.rec_sources.iter().position(|s| s.id == pid) {
                        self.rec_source_idx = pos;
                    } else {
                        self.rec_source_idx = 0;
                    }
                }
            }
            InspectorControlAction::SetRecordSourceModalTab(tab) => {
                self.rec_source_modal_tab = tab;
                self.rec_source_filter = if tab == "windows" {
                    "window".into()
                } else {
                    "display".into()
                };
            }
            InspectorControlAction::SelectRecordSourceById(id) => {
                if let Some(pos) = self.rec_sources.iter().position(|s| s.id == id) {
                    self.rec_source_idx = pos;
                    self.rec_source_chosen = true;
                    self.rec_source_filter = self.rec_sources[pos].source_type.clone();
                }
                self.dialog = ActiveDialog::None;
            }
            InspectorControlAction::SelectRecMicDevice(idx) => {
                if !self.rec_mic_devices.is_empty() {
                    self.rec_mic_device_idx = idx.min(self.rec_mic_devices.len() - 1);
                    self.rec_preferred_mic_id = self
                        .rec_mic_device_ids
                        .get(self.rec_mic_device_idx)
                        .filter(|s| !s.is_empty())
                        .cloned();
                }
            }
            InspectorControlAction::SelectRecCamDevice(idx) => {
                if !self.rec_cam_devices.is_empty() {
                    self.rec_cam_device_idx = idx.min(self.rec_cam_devices.len() - 1);
                    self.rec_preferred_cam_id = self
                        .rec_cam_device_ids
                        .get(self.rec_cam_device_idx)
                        .filter(|s| !s.is_empty())
                        .cloned();
                }
            }
            InspectorControlAction::RecToggleCountdown => {
                self.rec_countdown_sec = if self.rec_countdown_sec == 0 { 3 } else { 0 };
            }
            InspectorControlAction::RecToggleKeystrokes => {
                self.rec_keystrokes_enabled = !self.rec_keystrokes_enabled;
            }
            InspectorControlAction::ToggleNotesWindow => {
                self.notes_window_open = !self.notes_window_open;
            }
            InspectorControlAction::UploadCustomCamBg
            | InspectorControlAction::RecChangeFolder
            | InspectorControlAction::RecResetFolder
            | InspectorControlAction::RecOpenFolder
            | InspectorControlAction::ManageRecRefresh
            | InspectorControlAction::ManageRecOpen(_)
            | InspectorControlAction::ManageRecReveal(_)
            | InspectorControlAction::ManageRecDelete(_) => {}
            InspectorControlAction::OpenSettingsFromChat => {
                self.dialog = ActiveDialog::Settings;
                self.settings_tab = SettingsTab::Llm;
                self.dialog_scroll_y = 0.0;
            }
            InspectorControlAction::ChatNewConversation => {
                let _ = self.chat_sessions.create_session();
                if let Err(err) = self.chat_sessions.save(&self.settings_dir) {
                    eprintln!("[ui_model] chat_sessions save failed: {err:#}");
                }
                self.chat_history.clear();
                self.chat_messages.clear();
                self.chat_checkpoints.clear();
                self.chat_undo_batch_doc = None;
                self.acp.items.clear();
                self.acp.active_plan.clear();
                self.acp.pending_permissions.clear();
                self.acp.auth_banner = None;
                if self.dialog == ActiveDialog::ChatHistory {
                    self.dialog = ActiveDialog::None;
                }
            }
            InspectorControlAction::ChatSelectSession(id) => {
                if self.chat_sessions.select_session(&id) {
                    if let Err(err) = self.chat_sessions.save(&self.settings_dir) {
                        eprintln!("[ui_model] chat_sessions save failed: {err:#}");
                    }
                    self.show_active_chat();
                    if self.dialog == ActiveDialog::ChatHistory {
                        self.dialog = ActiveDialog::None;
                    }
                }
            }
            InspectorControlAction::ChatDeleteSession(id) => {
                if self.chat_sessions.delete_session(&id) {
                    let active_id = self.chat_sessions.active_session_id.clone();
                    self.apply_panel_action(InspectorControlAction::ChatSelectSession(active_id));
                }
            }
            InspectorControlAction::ChatCancelTurn => {
                self.status_banner = Some("Cancelling AI turn...".into());
            }
            InspectorControlAction::ChatUndoBatch => {
                if let Some(prev) = self.chat_undo_batch_doc.take() {
                    let current = self.doc.clone();
                    self.doc = prev;
                    self.history.push_snapshot("Undo AI batch", current);
                    self.sync_cached_fields_from_doc();
                    self.bump_doc_revision();
                    self.dirty = true;
                    self.scene_dirty = true;
                    self.status_banner = Some("Reverted last AI edit turn".into());
                }
            }
            InspectorControlAction::ChatSummarize => {
                self.chat_sessions.active_session_mut().messages = self.chat_history.clone();
                let (reduced, before, after) = self.chat_sessions.compact_active_session();
                self.chat_history = self.chat_sessions.active_session().messages.clone();
                if let Err(err) = self.chat_sessions.save(&self.settings_dir) {
                    eprintln!("[ui_model] chat_sessions save failed: {err:#}");
                }
                if reduced {
                    self.acp.items.push(crate::acp_ui::AcpChatItem::SystemNotice {
                        text: format!("Context compacted (~{before} -> ~{after} tok)."),
                        is_error: false,
                    });
                    self.status_banner = Some(format!("Compacted ~{before} -> ~{after} tokens"));
                } else {
                    self.status_banner = Some(format!("Context ready (~{before} tokens)"));
                }
            }
            InspectorControlAction::ApplyStylePresetById(id) => {
                if let Some(entry) = self.style_presets.iter().find(|p| p.id == id).cloned() {
                    self.apply_style_preset_entry(&entry);
                }
            }
            InspectorControlAction::PresetStartCreate => {
                self.preset_inline_mode = crate::presets_store::PresetInlineMode::Create;
                self.preset_name_draft.clear();
                self.preset_form_error = None;
                self.focused_input = Some(InputFocusTarget::PresetNameInput);
            }
            InspectorControlAction::PresetCancelInline => {
                self.preset_inline_mode = crate::presets_store::PresetInlineMode::Idle;
                self.preset_name_draft.clear();
                self.preset_form_error = None;
                if self.focused_input == Some(InputFocusTarget::PresetNameInput) {
                    self.focused_input = None;
                }
            }
            InspectorControlAction::PresetExpandRow(id) => {
                self.preset_expanded_id = if self.preset_expanded_id.as_deref() == Some(id.as_str()) {
                    None
                } else {
                    Some(id)
                };
            }
            InspectorControlAction::PresetSubmitCreate => {
                let store = crate::presets_store::StylePresetStore::new(&self.settings_dir);
                let app = crate::presets_store::appearance_from_editor_state(self);
                match store.create(&self.preset_name_draft, app) {
                    Ok(created) => {
                        self.style_presets = store.list();
                        self.preset_inline_mode = crate::presets_store::PresetInlineMode::Idle;
                        self.preset_name_draft.clear();
                        self.preset_form_error = None;
                        self.focused_input = None;
                        self.status_banner = Some(format!("Preset saved: {}", created.name));
                    }
                    Err(err) => {
                        let msg = format!("{err}");
                        self.preset_form_error = Some(msg.clone());
                        self.status_banner = Some(msg);
                    }
                }
            }
            InspectorControlAction::PresetStartRename(id) => {
                if let Some(entry) = self.style_presets.iter().find(|p| p.id == id) {
                    self.preset_name_draft = entry.name.clone();
                    self.preset_form_error = None;
                    self.preset_inline_mode = crate::presets_store::PresetInlineMode::Rename(id);
                    self.focused_input = Some(InputFocusTarget::PresetNameInput);
                }
            }
            InspectorControlAction::PresetSubmitRename => {
                if let crate::presets_store::PresetInlineMode::Rename(id) =
                    self.preset_inline_mode.clone()
                {
                    let store = crate::presets_store::StylePresetStore::new(&self.settings_dir);
                    match store.rename(&id, &self.preset_name_draft) {
                        Ok(renamed) => {
                            self.style_presets = store.list();
                            self.preset_inline_mode = crate::presets_store::PresetInlineMode::Idle;
                            self.preset_name_draft.clear();
                            self.preset_form_error = None;
                            self.focused_input = None;
                            self.status_banner = Some(format!("Renamed preset: {}", renamed.name));
                        }
                        Err(err) => {
                            let msg = format!("{err}");
                            self.preset_form_error = Some(msg.clone());
                            self.status_banner = Some(msg);
                        }
                    }
                }
            }
            InspectorControlAction::PresetUpdate(id) => {
                let store = crate::presets_store::StylePresetStore::new(&self.settings_dir);
                let app = crate::presets_store::appearance_from_editor_state(self);
                if let Err(err) = store.update(&id, app) {
                    self.status_banner = Some(format!("{err}"));
                } else {
                    self.style_presets = store.list();
                    self.status_banner = Some("Preset updated from current composition".into());
                }
            }
            InspectorControlAction::PresetRequestDelete(id) => {
                self.preset_confirm_delete_id = Some(id);
            }
            InspectorControlAction::PresetCancelDelete => {
                self.preset_confirm_delete_id = None;
            }
            InspectorControlAction::PresetDelete(id) => {
                let store = crate::presets_store::StylePresetStore::new(&self.settings_dir);
                if let Err(err) = store.delete(&id) {
                    self.status_banner = Some(format!("{err}"));
                } else {
                    self.style_presets = store.list();
                    self.preset_expanded_id = None;
                    self.preset_confirm_delete_id = None;
                    self.status_banner = Some("Preset deleted".into());
                }
            }
            InspectorControlAction::PresetSetDefault(id) => {
                let store = crate::presets_store::StylePresetStore::new(&self.settings_dir);
                let next = if store.default_preset_id().as_deref() == Some(id.as_str()) {
                    None
                } else {
                    Some(id.as_str())
                };
                if let Err(err) = store.set_default_for_new(next) {
                    self.status_banner = Some(format!("{err}"));
                } else {
                    self.style_presets = store.list();
                    self.status_banner = Some(if next.is_some() {
                        "Default preset set for new projects".into()
                    } else {
                        "Cleared default preset for new projects".into()
                    });
                }
            }
            InspectorControlAction::PresetRevealFolder
            | InspectorControlAction::CancelExport
            | InspectorControlAction::RevealExportFile => {}
            InspectorControlAction::SaveTtsApiKey
            | InspectorControlAction::ClearTtsApiKey
            | InspectorControlAction::RunMigrationDryRun
            | InspectorControlAction::RunMigrationApply => {}
            InspectorControlAction::VerifyNativeVault => {
                let status = format!("{:?}", crate::vault::open_native_vault().backend());
                self.status_banner = Some(format!("Vault ready: {status}"));
                self.settings_status_line = format!("Vault ready: {status}");
            }
            InspectorControlAction::OpenEditClip(clip_id) => {
                self.open_edit_clip(clip_id.as_deref());
            }
            InspectorControlAction::EditClipSelectClip(clip_id) => {
                self.open_edit_clip(Some(&clip_id));
            }
            InspectorControlAction::EditClipSetStart(sec) => {
                let max_start = (self.edit_clip_source_end_sec - 0.2).max(0.0);
                self.edit_clip_source_start_sec = sec.clamp(0.0, max_start);
                self.edit_clip_playhead_sec = self
                    .edit_clip_playhead_sec
                    .clamp(self.edit_clip_source_start_sec, self.edit_clip_source_end_sec);
            }
            InspectorControlAction::EditClipSetEnd(sec) => {
                let min_end = (self.edit_clip_source_start_sec + 0.2).min(self.edit_clip_orig_dur_sec);
                self.edit_clip_source_end_sec = sec.clamp(min_end, self.edit_clip_orig_dur_sec.max(min_end));
                self.edit_clip_playhead_sec = self
                    .edit_clip_playhead_sec
                    .clamp(self.edit_clip_source_start_sec, self.edit_clip_source_end_sec);
            }
            InspectorControlAction::EditClipSetCropX(v) => {
                let x = v.clamp(0.0, 0.9);
                self.edit_clip_crop_x = x;
                if self.edit_clip_crop_x + self.edit_clip_crop_w > 1.0 {
                    self.edit_clip_crop_w = (1.0 - self.edit_clip_crop_x).max(0.1);
                }
                self.sync_edit_clip_crop_px_drafts();
            }
            InspectorControlAction::EditClipSetCropY(v) => {
                let y = v.clamp(0.0, 0.9);
                self.edit_clip_crop_y = y;
                if self.edit_clip_crop_y + self.edit_clip_crop_h > 1.0 {
                    self.edit_clip_crop_h = (1.0 - self.edit_clip_crop_y).max(0.1);
                }
                self.sync_edit_clip_crop_px_drafts();
            }
            InspectorControlAction::EditClipSetCropW(v) => {
                self.edit_clip_crop_w = v.clamp(0.1, (1.0 - self.edit_clip_crop_x).max(0.1));
                self.sync_edit_clip_crop_px_drafts();
            }
            InspectorControlAction::EditClipSetCropH(v) => {
                self.edit_clip_crop_h = v.clamp(0.1, (1.0 - self.edit_clip_crop_y).max(0.1));
                self.sync_edit_clip_crop_px_drafts();
            }
            InspectorControlAction::EditClipSetCropRatio(ratio) => {
                self.edit_clip_crop_ratio = ratio;
                if let Some(r) = ratio {
                    let va = (self.edit_clip_video_w.max(1) as f32) / (self.edit_clip_video_h.max(1) as f32);
                    let [x, y, w, h] = fit_crop_to_ratio(r, va);
                    self.edit_clip_crop_x = x;
                    self.edit_clip_crop_y = y;
                    self.edit_clip_crop_w = w;
                    self.edit_clip_crop_h = h;
                }
                self.sync_edit_clip_crop_px_drafts();
            }
            InspectorControlAction::EditClipSetRotation(deg) => {
                let prev_deg = self.edit_clip_rotation_deg;
                let next_deg = match deg % 360 {
                    90 => 90,
                    180 => 180,
                    270 => 270,
                    _ => 0,
                };
                if next_deg != prev_deg {
                    let [nx, ny, nw, nh] = turn_crop_region(
                        self.edit_clip_crop_x,
                        self.edit_clip_crop_y,
                        self.edit_clip_crop_w,
                        self.edit_clip_crop_h,
                        prev_deg,
                        next_deg,
                    );
                    self.edit_clip_crop_x = nx;
                    self.edit_clip_crop_y = ny;
                    self.edit_clip_crop_w = nw;
                    self.edit_clip_crop_h = nh;
                    self.edit_clip_rotation_deg = next_deg;
                    self.sync_edit_clip_crop_px_drafts();
                }
            }
            InspectorControlAction::EditClipSetPlayhead(sec) => {
                let lo = self.edit_clip_source_start_sec.max(0.0);
                let hi = self.edit_clip_source_end_sec.max(lo);
                self.edit_clip_playhead_sec = sec.clamp(lo, hi);
            }
            InspectorControlAction::EditClipTogglePlay => {
                self.edit_clip_playing = !self.edit_clip_playing;
            }
            InspectorControlAction::EditClipReset => {
                // F6-2: Restore pre-modal clip state cleanly (not raw 0..orig)
                let cid = self.editing_clip_id.clone();
                self.open_edit_clip(cid.as_deref());
            }
            InspectorControlAction::EditClipSplitAtPlayhead => {
                if let Some(clip_id) = self.editing_clip_id.clone() {
                    if let Some(c) = self.doc.timeline.clips.iter().find(|c| c.id == clip_id).cloned() {
                        let at = if self.timeline_sec > c.timeline_start_sec + 0.1
                            && self.timeline_sec < c.timeline_end_sec - 0.1
                        {
                            self.timeline_sec
                        } else {
                            (c.timeline_start_sec + c.timeline_end_sec) * 0.5
                        };
                        if let Ok(out) = self.apply_command(DocumentCommand::SplitClip {
                            clip_id,
                            at_timeline_sec: at,
                        }) {
                            let next_id = out.created_id.or_else(|| {
                                self.doc.timeline.clips.first().map(|clip| clip.id.clone())
                            });
                            self.open_edit_clip(next_id.as_deref());
                            self.status_banner = Some(
                                self.tr_bi("editor.editClipDialog.splitDone", "Clip split", "Clip divisé")
                                    .to_string(),
                            );
                        }
                    }
                }
            }
            InspectorControlAction::EditClipApply => {
                if let Some(clip_id) = self.editing_clip_id.clone() {
                    if let Some(clip) = self.doc.timeline.clips.iter().find(|c| c.id == clip_id) {
                        let edit = DocumentCommand::EditClip {
                            crop_region: self.edit_clip_source_crop(clip),
                            clip_id,
                            source_start_sec: self.edit_clip_source_start_sec,
                            source_end_sec: self.edit_clip_source_end_sec,
                            rotation: (self.edit_clip_rotation_deg != 0)
                                .then_some(self.edit_clip_rotation_deg),
                        };
                        if let Err(err) = self.apply_command(edit) {
                            self.status_banner = Some(err.to_string());
                            return;
                        }
                    }
                    let total_dur = raw_timeline_duration_sec(&self.doc);
                    self.timeline_sec = self.timeline_sec.clamp(0.0, total_dur);
                    self.edit_clip_playing = false;
                    self.dialog = ActiveDialog::None;
                    self.status_banner = Some(
                        self.tr_bi("editor.editClipDialog.applied", "Clip updated", "Clip mis à jour")
                            .to_string(),
                    );
                }
            }
            InspectorControlAction::UnsavedCancel => {
                self.pending_unsaved_action = None;
                self.dialog = ActiveDialog::None;
            }
            InspectorControlAction::OpenProjectSelect(idx) => {
                self.open_project_selected_idx = idx;
                self.open_project_confirm_delete_path = None;
            }
            InspectorControlAction::OpenProjectRequestDelete(path) => {
                self.open_project_confirm_delete_path = Some(path);
                self.open_project_delete_recordings = false;
            }
            InspectorControlAction::OpenProjectToggleDeleteRecs => {
                self.open_project_delete_recordings = !self.open_project_delete_recordings;
            }
            InspectorControlAction::OpenProjectCancelDelete => {
                self.open_project_confirm_delete_path = None;
                self.open_project_delete_recordings = false;
            }
            InspectorControlAction::ShortcutsSaveDraft => {
                if let Some(draft) = self.shortcuts_draft.take() {
                    self.shortcuts = draft;
                    let _ = self.shortcuts.save(&self.settings_dir);
                    self.status_banner = Some("Keyboard shortcuts saved".into());
                }
                self.capturing_shortcut = None;
                self.shortcut_conflict_error = None;
                self.shortcut_pending_swap = None;
                if self.dialog == ActiveDialog::Shortcuts {
                    self.dialog = ActiveDialog::None;
                }
            }
            InspectorControlAction::ShortcutsCancelDraft => {
                self.shortcuts_draft = None;
                self.capturing_shortcut = None;
                self.shortcut_conflict_error = None;
                self.shortcut_pending_swap = None;
                if self.dialog == ActiveDialog::Shortcuts {
                    self.dialog = ActiveDialog::None;
                }
            }
            InspectorControlAction::ShortcutsSwapConflict => {
                if let Some((act, _other, binding)) = self.shortcut_pending_swap.take() {
                    let draft = self
                        .shortcuts_draft
                        .get_or_insert_with(|| self.shortcuts.clone());
                    match draft.rebind_validated(act, binding) {
                        Ok(_) => {
                            self.shortcut_conflict_error = None;
                            self.capturing_shortcut = None;
                        }
                        Err(err) => {
                            self.shortcut_conflict_error = Some(err.to_string());
                        }
                    }
                }
            }
            InspectorControlAction::ShortcutsCancelConflict => {
                self.shortcut_pending_swap = None;
                self.shortcut_conflict_error = None;
                self.capturing_shortcut = None;
            }
            InspectorControlAction::ShortcutsResetSingle(act) => {
                let draft = self
                    .shortcuts_draft
                    .get_or_insert_with(|| self.shortcuts.clone());
                draft.reset_action(act);
                self.shortcut_conflict_error = None;
                self.shortcut_pending_swap = None;
            }
            InspectorControlAction::ShortcutsResetGlobalDefaults => {
                let draft = self
                    .shortcuts_draft
                    .get_or_insert_with(|| self.shortcuts.clone());
                draft.reset_global_defaults();
                self.shortcut_conflict_error = None;
                self.shortcut_pending_swap = None;
            }
            InspectorControlAction::ManageRecToggleSelect(path) => {
                let is_locked = self
                    .managed_recordings
                    .iter()
                    .any(|b| b.primary_path == path && b.in_open_project);
                if !is_locked {
                    if !self.managed_recordings_selected.remove(&path) {
                        self.managed_recordings_selected.insert(path);
                    }
                    self.managed_recordings_confirm_delete = false;
                }
            }
            InspectorControlAction::ManageRecSelectUnused => {
                self.managed_recordings_selected.clear();
                for b in &self.managed_recordings {
                    if !b.in_open_project && b.used_by.is_empty() {
                        self.managed_recordings_selected.insert(b.primary_path.clone());
                    }
                }
                self.managed_recordings_confirm_delete = false;
            }
            InspectorControlAction::ManageRecSelectAll => {
                self.managed_recordings_selected.clear();
                for b in &self.managed_recordings {
                    if !b.in_open_project {
                        self.managed_recordings_selected.insert(b.primary_path.clone());
                    }
                }
                self.managed_recordings_confirm_delete = false;
            }
            InspectorControlAction::ManageRecRequestDeleteSelected => {
                if !self.managed_recordings_selected.is_empty() {
                    self.managed_recordings_confirm_delete = true;
                }
            }
            InspectorControlAction::ManageRecCancelDelete => {
                self.managed_recordings_confirm_delete = false;
            }
            InspectorControlAction::ChatRevertCheckpoint(msg_idx) => {
                self.chat_confirm_revert_idx = Some(msg_idx);
            }
            InspectorControlAction::ChatCancelRevert => {
                self.chat_confirm_revert_idx = None;
            }
            InspectorControlAction::ChatConfirmRevert => {
                if let Some(target_idx) = self.chat_confirm_revert_idx.take() {
                    if let Some((_, snap_doc)) = self
                        .chat_checkpoints
                        .iter()
                        .find(|(idx, _)| *idx == target_idx)
                        .cloned()
                    {
                        let current = self.doc.clone();
                        self.doc = snap_doc;
                        self.history.push_snapshot("Revert chat turn", current);
                        self.sync_cached_fields_from_doc();
                        self.bump_doc_revision();
                        self.acp.items.truncate(target_idx);
                        self.chat_checkpoints.retain(|(idx, _)| *idx < target_idx);
                        let now = crate::capture::utc_iso_now();
                        self.acp.sync_to_session_record(
                            self.chat_sessions.active_session_mut(),
                            &now,
                        );
                        self.chat_history = self.chat_sessions.active_session().messages.clone();
                        let _ = self.chat_sessions.save(&self.settings_dir);
                        self.dirty = true;
                        self.scene_dirty = true;
                        self.status_banner = Some("Reverted project to selected chat checkpoint".into());
                    }
                }
            }
            InspectorControlAction::MediaCloseDetail => {
                self.media_selected_asset_id = None;
                self.media_detail_transcript_scroll_y = 0.0;
            }
            InspectorControlAction::ToggleCursorClickSound => {
                self.cursor_click_sound = !self.cursor_click_sound;
                self.sync_cursor_click_sound_to_doc();
            }
            InspectorControlAction::SetCursorClickVolumeDb(db) => {
                self.cursor_click_volume_db = db.clamp(-24.0, 0.0);
                self.sync_cursor_click_sound_to_doc();
            }
            InspectorControlAction::ToggleCursorType(shape) => {
                let key = shape.trim().to_ascii_lowercase();
                if let Some(pos) = self.cursor_as_arrow.iter().position(|s| s == &key) {
                    self.cursor_as_arrow.remove(pos);
                } else if !key.is_empty() {
                    self.cursor_as_arrow.push(key);
                }
                self.sync_cursor_click_sound_to_doc();
            }
            InspectorControlAction::ToggleShowKeystrokes => {
                let mut next = self.keystroke_settings.clone();
                next.show_keystrokes = !next.show_keystrokes;
                self.apply_keystroke_settings_with_undo(next);
            }
            InspectorControlAction::SetKeystrokePosition(pos) => {
                let mut next = self.keystroke_settings.clone();
                next.position = pos;
                self.apply_keystroke_settings_with_undo(next);
            }
            InspectorControlAction::SetKeystrokeSize(sz) => {
                let mut next = self.keystroke_settings.clone();
                next.size = sz;
                self.apply_keystroke_settings_with_undo(next);
            }
            InspectorControlAction::SetKeystrokeTheme(th) => {
                let mut next = self.keystroke_settings.clone();
                next.theme = th;
                self.apply_keystroke_settings_with_undo(next);
            }
            InspectorControlAction::JumpToTimelineMarker(id) => {
                if let Some(m) = openscreen_core::markers::project_timeline_markers(&self.doc)
                    .into_iter()
                    .find(|m| m.id == id)
                {
                    self.timeline_sec = m.raw_sec;
                    self.selected_marker_id = Some(m.id);
                    self.scene_dirty = true;
                }
            }
            InspectorControlAction::AddTimelineMarkerAtPlayhead => {
                let target = self
                    .doc
                    .timeline
                    .clips
                    .iter()
                    .find(|c| {
                        self.timeline_sec >= c.timeline_start_sec - 1e-4
                            && self.timeline_sec <= c.timeline_end_sec + 1e-4
                    })
                    .map(|clip| {
                        let src_sec = clip.source_start_sec
                            + (self.timeline_sec - clip.timeline_start_sec).max(0.0);
                        (clip.asset_id.clone(), (src_sec * 1000.0).round())
                    });
                if let Some((asset_id, t_ms)) = target {
                    if let Ok(outcome) = self.history.apply(
                        &mut self.doc,
                        openscreen_core::commands::DocumentCommand::AddTimelineMarker {
                            asset_id,
                            t_ms,
                            label: None,
                            color: None,
                        },
                    ) {
                        self.selected_marker_id = outcome.created_id;
                        self.dirty = true;
                        self.bump_doc_revision();
                    }
                }
            }
            InspectorControlAction::RemoveTimelineMarker(id) => {
                if self
                    .history
                    .apply(
                        &mut self.doc,
                        openscreen_core::commands::DocumentCommand::RemoveTimelineMarker {
                            id: id.clone(),
                        },
                    )
                    .is_ok()
                {
                    if self.selected_marker_id.as_deref() == Some(id.as_str()) {
                        self.selected_marker_id = None;
                    }
                    self.dirty = true;
                    self.bump_doc_revision();
                }
            }
            InspectorControlAction::AddLayoutChange(preset) => {
                let next = openscreen_core::layout_regions::add_layout_change(
                    &self.doc,
                    self.timeline_sec,
                    cam_preset_to_core(preset),
                );
                if next != self.doc {
                    self.doc = next;
                    self.sync_cached_fields_from_doc();
                    self.dirty = true;
                    self.scene_dirty = true;
                }
                self.layout_change_popover_open = false;
            }
            InspectorControlAction::AddLayoutChangeTile(tile) => {
                let next = openscreen_core::layout_regions::add_layout_change_with_anchor(
                    &self.doc,
                    self.timeline_sec,
                    tile.preset(),
                    tile.pip_anchor(),
                );
                if next != self.doc {
                    self.doc = next;
                    self.sync_cached_fields_from_doc();
                    self.dirty = true;
                    self.scene_dirty = true;
                }
                self.layout_change_popover_open = false;
            }
            InspectorControlAction::SetLayoutSegmentPreset { segment_id, preset } => {
                let next = openscreen_core::layout_regions::set_layout_preset(
                    &self.doc,
                    &segment_id,
                    cam_preset_to_core(preset),
                );
                if next != self.doc {
                    self.doc = next;
                    self.sync_cached_fields_from_doc();
                    if !openscreen_core::layout_regions::has_layout_lane(&self.doc)
                        && self.selected_id.as_deref() == Some(segment_id.as_str())
                    {
                        self.selected_id = None;
                    }
                    self.dirty = true;
                    self.scene_dirty = true;
                }
            }
            InspectorControlAction::SetLayoutSegmentTile { segment_id, tile } => {
                let next = openscreen_core::layout_regions::set_layout_segment(
                    &self.doc,
                    &segment_id,
                    tile.preset(),
                    tile.pip_anchor(),
                );
                if next != self.doc {
                    self.doc = next;
                    self.sync_cached_fields_from_doc();
                    if !openscreen_core::layout_regions::has_layout_lane(&self.doc)
                        && self.selected_id.as_deref() == Some(segment_id.as_str())
                    {
                        self.selected_id = None;
                    }
                    self.dirty = true;
                    self.scene_dirty = true;
                }
            }
            InspectorControlAction::RemoveLayoutChange(segment_id) => {
                let next = openscreen_core::layout_regions::remove_layout_change(
                    &self.doc,
                    &segment_id,
                );
                if next != self.doc {
                    self.doc = next;
                    self.sync_cached_fields_from_doc();
                    self.selected_id = None;
                    self.dirty = true;
                    self.scene_dirty = true;
                }
            }
            InspectorControlAction::SetShaderEffectParamNumber {
                range_id,
                name,
                value,
            } => {
                if let Some(ranges) = self.doc.shader_effect_ranges.as_mut() {
                    if let Some(range) = ranges.iter_mut().find(|r| r.id == range_id) {
                        range.values.insert(
                            name,
                            openscreen_core::document::ShaderEffectValue::Number(value),
                        );
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::ToggleShaderEffectParamBool { range_id, name } => {
                let default_val = self
                    .doc
                    .shader_effect_ranges
                    .as_ref()
                    .and_then(|rs| rs.iter().find(|r| r.id == range_id))
                    .and_then(|r| {
                        self.doc
                            .shader_effects
                            .as_ref()
                            .and_then(|fx| fx.iter().find(|d| d.id == r.effect_id))
                    })
                    .and_then(|def| {
                        def.params.iter().find_map(|p| match p {
                            openscreen_core::document::ShaderEffectParam::Toggle {
                                name: pn,
                                default,
                                ..
                            } if pn == &name => Some(*default),
                            _ => None,
                        })
                    })
                    .unwrap_or(false);
                if let Some(ranges) = self.doc.shader_effect_ranges.as_mut() {
                    if let Some(range) = ranges.iter_mut().find(|r| r.id == range_id) {
                        let cur = match range.values.get(&name) {
                            Some(openscreen_core::document::ShaderEffectValue::Toggle(b)) => *b,
                            _ => default_val,
                        };
                        range.values.insert(
                            name,
                            openscreen_core::document::ShaderEffectValue::Toggle(!cur),
                        );
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetShaderEffectParamColor {
                range_id,
                name,
                hex,
            } => {
                if let Some(ranges) = self.doc.shader_effect_ranges.as_mut() {
                    if let Some(range) = ranges.iter_mut().find(|r| r.id == range_id) {
                        range.values.insert(
                            name,
                            openscreen_core::document::ShaderEffectValue::Color(hex),
                        );
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetShaderEffectTarget { range_id, target } => {
                if let Some(ranges) = self.doc.shader_effect_ranges.as_mut() {
                    if let Some(range) = ranges.iter_mut().find(|r| r.id == range_id) {
                        range.target = target;
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetSelectedClipRotation(deg) => {
                let next_deg = match deg % 360 {
                    90 => 90,
                    180 => 180,
                    270 => 270,
                    _ => 0,
                };
                if let Some(sel) = self.selected_id.clone() {
                    if let Some(clip) = self.doc.timeline.clips.iter_mut().find(|c| c.id == sel) {
                        let prev_deg = clip.rotation.unwrap_or(0) % 360;
                        if prev_deg != next_deg {
                            // `clip.crop_region` is stored in source coordinates, so preserve it verbatim.
                            clip.rotation = (next_deg != 0).then_some(next_deg);
                            self.dirty = true;
                            self.scene_dirty = true;
                        }
                    }
                }
            }
            InspectorControlAction::UnsavedDiscard
            | InspectorControlAction::UnsavedSaveContinue
            | InspectorControlAction::OpenProjectConfirm(_)
            | InspectorControlAction::OpenProjectBrowse
            | InspectorControlAction::OpenProjectConfirmDelete(_)
            | InspectorControlAction::NewProjectCreateMedia
            | InspectorControlAction::NewProjectCreateRecord
            | InspectorControlAction::ManageRecConfirmDelete
            | InspectorControlAction::ChatCopyMessage(_)
            | InspectorControlAction::MediaAddToTimeline(_)
            | InspectorControlAction::MediaRevealAsset(_)
            | InspectorControlAction::MediaDeleteAsset(_)
            | InspectorControlAction::ExportCaptionsSrt
            | InspectorControlAction::ExportCaptionsVtt
            | InspectorControlAction::DownloadWhisperModel(_)
            | InspectorControlAction::DeleteWhisperModel(_)
            | InspectorControlAction::DownloadSileroVad
            | InspectorControlAction::DeleteSileroVad
            | InspectorControlAction::AboutCopyInfo
            | InspectorControlAction::AboutSaveDiagnostics
            | InspectorControlAction::AboutOpenUrl(_) => {}
            InspectorControlAction::RemoveAllTranscriptSilences => {
                let count = openscreen_core::transcript_ops::count_transcript_silences(&self.doc);
                if count > 0 {
                    if let Err(err) =
                        self.apply_command(DocumentCommand::RemoveAllTranscriptSilences)
                    {
                        self.status_banner = Some(format!("{err}"));
                    } else {
                        self.status_banner = Some(
                            self.tr(
                                "settings.transcript.removeAllSilences",
                                "Remove all silences ({{n}})",
                            )
                            .replace("{{n}}", &count.to_string()),
                        );
                    }
                }
            }
            InspectorControlAction::ToggleExportCredit => {
                if !self.export_is_busy() {
                    if self.export_phase == ExportPhase::Done {
                        self.export_phase = ExportPhase::Idle;
                        self.reset_share_state();
                    }
                    self.export_credit = !self.export_credit;
                    self.scene_dirty = true;
                }
            }
            InspectorControlAction::AutoEnhanceZooms
            | InspectorControlAction::AutoEnhanceCutAudioSilences
            | InspectorControlAction::AutoEnhanceSmartCuts
            | InspectorControlAction::CopyExportFilePath
            | InspectorControlAction::CopyExportFile
            | InspectorControlAction::ShareExportToProvider(_)
            | InspectorControlAction::CancelShareUpload
            | InspectorControlAction::CopySharedUrl
            | InspectorControlAction::OpenSharedUrl
            | InspectorControlAction::DisconnectGoogleShare
            | InspectorControlAction::ImportGoogleOAuthJson
            | InspectorControlAction::TimelineImportAudioFile => {}
        }
        if let Some((lbl, prev_doc)) = undo_snapshot {
            if self.doc != prev_doc {
                self.history.push_snapshot(lbl, prev_doc);
            }
        }
    }

    /// Conversations are stored per project: call this whenever `doc` becomes another project.
    pub fn load_project_chat(&mut self) {
        self.chat_sessions =
            crate::chat_store::ChatSessionStore::load(&self.settings_dir, &self.doc.project.id);
        self.chat_checkpoints.clear();
        self.chat_undo_batch_doc = None;
        self.show_active_chat();
    }

    fn show_active_chat(&mut self) {
        let sess = self.chat_sessions.active_session().clone();
        self.chat_history = sess.messages.clone();
        self.acp.hydrate_from_session_record(&sess);
        self.chat_messages = self
            .chat_history
            .iter()
            .map(|m| {
                let prefix = match m.role {
                    openscreen_core::ai::ChatRole::User => "User: ",
                    openscreen_core::ai::ChatRole::Assistant => "Assistant: ",
                    openscreen_core::ai::ChatRole::Tool => "Tool: ",
                    openscreen_core::ai::ChatRole::System => "System: ",
                };
                format!("{prefix}{}", m.content)
            })
            .collect();
    }

    /// Reset the editor state to a fresh, empty project while preserving UI theme, locale, and settings.
    pub fn reset_to_new_project(&mut self) {
        let fresh_doc = create_empty_document(
            openscreen_core::store::next_unique_id("proj"),
            "Untitled Project",
            crate::capture::utc_iso_now(),
        );
        self.doc = fresh_doc;
        self.bump_doc_revision();
        self.load_project_chat();
        self.transcript_review = Default::default();
        self.history = CommandHistory::default();
        self.project_path = None;
        self.selected_id = None;
        self.editing_clip_id = None;
        self.dialog = ActiveDialog::None;
        self.app_menu_open = false;
        self.presets_menu_open = false;
        self.auto_enhance_popover_open = false;
        self.add_audio_popover_open = false;
        self.layout_change_popover_open = false;
        self.media_detail_transcript_scroll_y = 0.0;
        self.timeline_sec = 0.0;
        self.playing = false;
        self.selected_transcript_word_id = None;
        self.caption_settings = openscreen_core::captions::CaptionSettings::default();
        self.captions_enabled = false;
        self.caption_language = "Original".into();
        if let Some(def_id) =
            crate::presets_store::StylePresetStore::new(&self.settings_dir).default_preset_id()
        {
            if let Some(entry) = self.style_presets.iter().find(|p| p.id == def_id).cloned() {
                self.apply_style_preset_entry(&entry);
            }
        }
        self.dirty = false;
        self.scene_dirty = true;
        self.status_banner = Some("New project created".into());
    }

    /// Resolve the active clip for multi-clip operations (`D-5`):
    /// 1. Explicitly selected clip (`selected_id`) if it names a clip,
    /// 2. Clip containing the current playhead (`timeline_sec`),
    /// 3. Fallback to first clip on timeline.
    pub fn active_clip_for_edit(&self) -> Option<&AxcutClip> {
        if let Some(sel) = self.selected_id.as_deref() {
            if let Some(c) = self.doc.timeline.clips.iter().find(|c| c.id == sel) {
                return Some(c);
            }
        }
        let visible = openscreen_core::timeline::resolve_playback_segments(
            &self.doc.timeline.clips,
            &self.doc.timeline.trim_ranges,
        );
        if let Some(pos) = openscreen_core::timeline::resolve_native_position(
            self.timeline_sec,
            &visible,
            &self.doc.timeline.clips,
        ) {
            if let Some(c) = self
                .doc
                .timeline
                .clips
                .iter()
                .find(|c| c.id == pos.clip.id)
            {
                return Some(c);
            }
        }
        self.doc
            .timeline
            .clips
            .iter()
            .find(|c| {
                self.timeline_sec >= c.timeline_start_sec - 0.01
                    && self.timeline_sec <= c.timeline_end_sec + 0.01
            })
            .or_else(|| self.doc.timeline.clips.first())
    }

    /// Build a reusable floating dropdown state for any selector kind (`B-1..B-9`).
    pub fn build_dropdown_for_kind(
        &self,
        kind: DropdownKind,
        anchor: RectF,
    ) -> Option<OpenDropdownState> {
        let mut items: Vec<DropdownOption> = Vec::new();
        let min_width: f32;

        match kind {
            DropdownKind::RecMicDevice => {
                min_width = anchor.width.max(240.0);
                if self.rec_mic_devices.is_empty() {
                    items.push(DropdownOption {
                        id: "dd.mic.0".into(),
                        label: if self.dialog == ActiveDialog::Settings
                            && self.settings_tab == SettingsTab::VoiceLipSync
                        {
                            if self.locale.starts_with("fr") {
                                "Aucun micro détecté".into()
                            } else {
                                "No microphone found".into()
                            }
                        } else {
                            "Default microphone".into()
                        },
                        badge: None,
                        checked: true,
                        danger: false,
                        action: DropdownOptionAction::SelectRecMicDevice(0),
                    });
                } else {
                    for (idx, name) in self.rec_mic_devices.iter().enumerate() {
                        items.push(DropdownOption {
                            id: format!("dd.mic.{idx}"),
                            label: name.clone(),
                            badge: (idx == 0).then(|| "System".into()),
                            checked: idx == self.rec_mic_device_idx,
                            danger: false,
                            action: DropdownOptionAction::SelectRecMicDevice(idx),
                        });
                    }
                }
            }
            DropdownKind::RecCamDevice => {
                min_width = anchor.width.max(240.0);
                if self.rec_cam_devices.is_empty() {
                    items.push(DropdownOption {
                        id: "dd.cam.0".into(),
                        label: if self.locale.starts_with("fr") {
                            "Aucune caméra détectée".into()
                        } else {
                            "No camera found".into()
                        },
                        badge: None,
                        checked: true,
                        danger: false,
                        action: DropdownOptionAction::SelectRecCamDevice(0),
                    });
                } else {
                    for (idx, name) in self.rec_cam_devices.iter().enumerate() {
                        items.push(DropdownOption {
                            id: format!("dd.cam.{idx}"),
                            label: name.clone(),
                            badge: None,
                            checked: idx == self.rec_cam_device_idx,
                            danger: false,
                            action: DropdownOptionAction::SelectRecCamDevice(idx),
                        });
                    }
                }
            }
            DropdownKind::TtsProvider => {
                min_width = anchor.width.max(230.0);
                let vault = crate::vault::open_native_vault();
                for (idx, id, label, _, is_local) in
                    crate::settings_store::enabled_tts_provider_specs()
                {
                    let badge = if is_local {
                        if crate::settings_store::probe_local_tts_runtime(id).0 {
                            Some("Ready".into())
                        } else {
                            Some("Local".into())
                        }
                    } else if crate::settings_store::resolve_tts_api_key(vault.as_ref(), id)
                        .ok()
                        .and_then(|(s, _)| s)
                        .is_some()
                    {
                        Some("Ready".into())
                    } else {
                        Some("API key".into())
                    };
                    items.push(DropdownOption {
                        id: format!("dd.tts.{id}"),
                        label: label.to_string(),
                        badge,
                        checked: idx == self.tts_provider_idx,
                        danger: false,
                        action: DropdownOptionAction::SelectTtsProvider(idx),
                    });
                }
            }
            DropdownKind::TranscriptInsertProvider | DropdownKind::InsertedClipProvider => {
                min_width = anchor.width.max(210.0);
                let is_edit = kind == DropdownKind::InsertedClipProvider;
                let current = if is_edit {
                    self.inserted_clip_edit_provider.as_str()
                } else {
                    self.transcript_insert_provider.as_str()
                };
                let vault = crate::vault::open_native_vault();
                for (_, id, label, _, is_local) in
                    crate::settings_store::enabled_tts_provider_specs()
                {
                    let badge = if is_local {
                        if crate::settings_store::probe_local_tts_runtime(id).0 {
                            Some("Ready".into())
                        } else {
                            Some("Local".into())
                        }
                    } else if crate::settings_store::resolve_tts_api_key(vault.as_ref(), id)
                        .ok()
                        .and_then(|(s, _)| s)
                        .is_some()
                    {
                        Some("Ready".into())
                    } else {
                        Some("API key".into())
                    };
                    items.push(DropdownOption {
                        id: format!("dd.insProv.{id}"),
                        label: label.to_string(),
                        badge,
                        checked: current == id,
                        danger: false,
                        action: if is_edit {
                            DropdownOptionAction::SelectInsertedClipProvider(id.to_owned())
                        } else {
                            DropdownOptionAction::SelectTranscriptInsertProvider(id.to_owned())
                        },
                    });
                }
            }
            DropdownKind::TranscriptInsertVoice
            | DropdownKind::InsertedClipVoice
            | DropdownKind::SettingsTtsVoice => {
                min_width = anchor.width.max(250.0);
                let (provider_id, current_voice) = match kind {
                    DropdownKind::TranscriptInsertVoice => (
                        self.transcript_insert_provider.as_str(),
                        self.transcript_insert_voice.as_str(),
                    ),
                    DropdownKind::InsertedClipVoice => (
                        self.inserted_clip_edit_provider.as_str(),
                        self.inserted_clip_edit_voice.as_str(),
                    ),
                    _ => (
                        crate::settings_store::TTS_PROVIDER_SPECS
                            [self.tts_provider_idx % crate::settings_store::TTS_PROVIDER_SPECS.len()]
                            .0,
                        self.tts_voice.as_str(),
                    ),
                };
                let voice_list = if matches!(
                    kind,
                    DropdownKind::TranscriptInsertVoice | DropdownKind::SettingsTtsVoice
                ) {
                    self.insert_card_voices_for_provider(provider_id)
                } else {
                    self.voices_for_provider(provider_id)
                };
                for v in voice_list {
                    let checked = v.voice_id == current_voice;
                    let vid = v.voice_id.clone();
                    items.push(DropdownOption {
                        id: format!("dd.voice.{vid}"),
                        label: v.name,
                        badge: v.badge,
                        checked,
                        danger: false,
                        action: match kind {
                            DropdownKind::TranscriptInsertVoice => {
                                DropdownOptionAction::SelectTranscriptInsertVoice(vid)
                            }
                            DropdownKind::InsertedClipVoice => {
                                DropdownOptionAction::SelectInsertedClipVoice(vid)
                            }
                            _ => DropdownOptionAction::SelectSettingsTtsVoice(vid),
                        },
                    });
                }
            }
            DropdownKind::SettingsElevenLabsModel => {
                min_width = anchor.width.max(250.0);
                for &(mid, label) in crate::settings_store::ELEVENLABS_TTS_MODELS {
                    items.push(DropdownOption {
                        id: format!("dd.elModel.{mid}"),
                        label: label.to_string(),
                        badge: (mid == crate::settings_store::DEFAULT_ELEVENLABS_TTS_MODEL_ID)
                            .then(|| "Default".into()),
                        checked: self.elevenlabs_model_id == mid,
                        danger: false,
                        action: DropdownOptionAction::SelectElevenLabsModel(mid.to_owned()),
                    });
                }
            }
            DropdownKind::SettingsFalVoiceModel => {
                min_width = anchor.width.max(280.0);
                for &(mid, label) in crate::settings_store::FAL_VOICE_MODELS {
                    items.push(DropdownOption {
                        id: format!("dd.falVoice.{mid}"),
                        label: label.to_string(),
                        badge: (mid == crate::settings_store::DEFAULT_FAL_VOICE_MODEL_ID)
                            .then(|| "Default".into()),
                        checked: self.fal_voice_model == mid,
                        danger: false,
                        action: DropdownOptionAction::SelectFalVoiceModel(mid.to_owned()),
                    });
                }
            }
            DropdownKind::SettingsFalVideoModel => {
                min_width = anchor.width.max(280.0);
                for &(mid, label) in crate::settings_store::FAL_VIDEO_MODELS {
                    items.push(DropdownOption {
                        id: format!("dd.falVideo.{mid}"),
                        label: label.to_string(),
                        badge: (mid == crate::settings_store::DEFAULT_FAL_VIDEO_MODEL_ID)
                            .then(|| "Default".into()),
                        checked: self.fal_video_model == mid,
                        danger: false,
                        action: DropdownOptionAction::SelectFalVideoModel(mid.to_owned()),
                    });
                }
            }
            DropdownKind::SettingsFalAvatarModel => {
                min_width = anchor.width.max(300.0);
                for &(mid, label) in crate::settings_store::FAL_PHOTO_AVATAR_MODELS {
                    items.push(DropdownOption {
                        id: format!("dd.falAvatar.{mid}"),
                        label: label.to_string(),
                        badge: (mid == crate::settings_store::DEFAULT_FAL_AVATAR_MODEL_ID)
                            .then(|| "Default".into()),
                        checked: self.avatar_profile.avatar_model == mid,
                        danger: false,
                        action: DropdownOptionAction::SelectFalAvatarModel(mid.to_owned()),
                    });
                }
            }
            DropdownKind::CaptionTargetLang => {
                min_width = anchor.width.max(210.0);
                for &(code, label) in crate::settings_store::TRANSLATION_LANGUAGES {
                    items.push(DropdownOption {
                        id: format!("dd.capTarget.{code}"),
                        label: label.to_string(),
                        badge: Some(code.to_ascii_uppercase()),
                        checked: self.caption_target_lang.eq_ignore_ascii_case(code),
                        danger: false,
                        action: DropdownOptionAction::SelectCaptionTargetLang(code.to_string()),
                    });
                }
            }
            DropdownKind::CaptionDisplayLang => {
                min_width = anchor.width.max(210.0);
                items.push(DropdownOption {
                    id: "dd.capDisp.orig".into(),
                    label: "Original".into(),
                    badge: None,
                    checked: self.caption_settings.language.is_none(),
                    danger: false,
                    action: DropdownOptionAction::SelectCaptionDisplayLang(None),
                });
                let translations = openscreen_core::captions::read_caption_translations(&self.doc);
                let mut codes: Vec<String> = translations.keys().cloned().collect();
                codes.sort();
                for code in codes {
                    let lbl = crate::settings_store::TRANSLATION_LANGUAGES
                        .iter()
                        .find(|(c, _)| c.eq_ignore_ascii_case(&code))
                        .map(|(_, l)| (*l).to_string())
                        .unwrap_or_else(|| code.clone());
                    let is_cur = self
                        .caption_settings
                        .language
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case(&code));
                    items.push(DropdownOption {
                        id: format!("dd.capDisp.{code}"),
                        label: lbl,
                        badge: Some(code.to_ascii_uppercase()),
                        checked: is_cur,
                        danger: false,
                        action: DropdownOptionAction::SelectCaptionDisplayLang(Some(code)),
                    });
                }
            }
            DropdownKind::WhisperModel => {
                min_width = anchor.width.max(280.0);
                let ggml_dir = self.settings_dir.join("models").join("whisper-ggml");
                let existing_files: Vec<String> = std::fs::read_dir(&ggml_dir)
                    .ok()
                    .map(|rd| {
                        rd.filter_map(|e| e.ok())
                            .filter_map(|e| e.file_name().into_string().ok())
                            .map(|s| s.to_ascii_lowercase())
                            .collect()
                    })
                    .unwrap_or_default();
                for (idx, entry) in openscreen_core::stt::WHISPER_DOWNLOAD_CATALOG.iter().enumerate()
                {
                    let installed = existing_files
                        .iter()
                        .any(|f| f.starts_with(entry.filename_prefix));
                    let badge = if installed {
                        format!("{} · Installed", entry.size_label)
                    } else {
                        entry.size_label.to_string()
                    };
                    items.push(DropdownOption {
                        id: format!("dd.whisper.{idx}"),
                        label: entry.display_name.to_string(),
                        badge: Some(badge),
                        checked: idx == self.whisper_model_idx,
                        danger: false,
                        action: DropdownOptionAction::SelectWhisperModel(idx),
                    });
                }
            }
            DropdownKind::Locale => {
                min_width = 220.0;
                for &code in crate::theme::SUPPORTED_LOCALES {
                    items.push(DropdownOption {
                        id: format!("dd.locale.{code}"),
                        label: locale_display_name(code).to_string(),
                        badge: Some(code.to_ascii_uppercase()),
                        checked: self.locale == code,
                        danger: false,
                        action: DropdownOptionAction::SelectLocale(code.to_string()),
                    });
                }
            }
            DropdownKind::AcpModel => {
                min_width = anchor.width.max(240.0);
                for (idx, model) in self.acp.available_models.iter().enumerate() {
                    let checked = self.acp.active_model_id.as_deref() == Some(model.id.as_str());
                    items.push(DropdownOption {
                        id: format!("dd.acpModel.{idx}"),
                        label: model.name.clone(),
                        badge: (model.name != model.id).then(|| model.id.clone()),
                        checked,
                        danger: false,
                        action: DropdownOptionAction::AcpSelectModel(model.id.clone()),
                    });
                }
            }
            DropdownKind::AcpMode => {
                min_width = anchor.width.max(180.0);
                for (idx, mode) in self.acp.available_modes.iter().enumerate() {
                    let checked = self.acp.active_mode_id.as_deref() == Some(mode.id.as_str());
                    items.push(DropdownOption {
                        id: format!("dd.acpMode.{idx}"),
                        label: mode.name.clone(),
                        badge: mode.description.clone(),
                        checked,
                        danger: false,
                        action: DropdownOptionAction::AcpSelectMode(mode.id.clone()),
                    });
                }
            }
            DropdownKind::MediaTranscriptLang => {
                min_width = 216.0;
                for &(code, label) in openscreen_core::stt::WHISPER_LANGUAGES {
                    items.push(DropdownOption {
                        id: format!("dd.mediaLang.{code}"),
                        label: label.to_string(),
                        badge: Some(code.to_ascii_uppercase()),
                        checked: self.media_transcript_lang.eq_ignore_ascii_case(code),
                        danger: false,
                        action: DropdownOptionAction::SelectMediaTranscriptLang(code.to_string()),
                    });
                }
            }
            DropdownKind::ColorLut => {
                min_width = 216.0;
                for spec in openscreen_core::lut::BUILTIN_LUT_PRESETS {
                    items.push(DropdownOption {
                        id: format!("dd.lut.{}", spec.id),
                        label: self.tr(spec.i18n_key, spec.label).to_string(),
                        badge: None,
                        checked: self.lut_preset == spec.id && self.lut_custom_path.is_none(),
                        danger: false,
                        action: DropdownOptionAction::SelectColorLutPreset(spec.id.to_owned()),
                    });
                }
                if let Some(cp) = self.lut_custom_path.as_deref() {
                    let fname = std::path::Path::new(cp)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(cp);
                    items.push(DropdownOption {
                        id: "dd.lut.custom".into(),
                        label: fname.to_owned(),
                        badge: Some(".CUBE".into()),
                        checked: self.lut_preset == openscreen_core::lut::LUT_PRESET_CUSTOM,
                        danger: false,
                        action: DropdownOptionAction::SelectColorLutPreset(
                            openscreen_core::lut::LUT_PRESET_CUSTOM.to_owned(),
                        ),
                    });
                }
            }
            DropdownKind::TimelineContext | DropdownKind::MediaCardContext => return None,
        }

        if items.is_empty() {
            return None;
        }
        let checked_idx = items.iter().position(|it| it.checked);
        let mut dd = OpenDropdownState {
            kind,
            anchor,
            items,
            scroll_y: 0.0,
            hovered_idx: checked_idx,
            min_width,
        };
        if let Some(ci) = checked_idx {
            let row_bot = ((ci + 1) as f32) * OpenDropdownState::ROW_H;
            let view_h = (dd.visible_rows() as f32) * OpenDropdownState::ROW_H;
            if row_bot > view_h {
                dd.scroll_y = (row_bot - view_h).clamp(0.0, dd.max_scroll());
            }
        }
        Some(dd)
    }

    pub fn toggle_dropdown_for_kind(&mut self, kind: DropdownKind, anchor: RectF) {
        if self.open_dropdown.as_ref().is_some_and(|d| d.kind == kind) {
            self.open_dropdown = None;
        } else {
            self.open_dropdown = self.build_dropdown_for_kind(kind, anchor);
        }
    }

    pub fn selected_transcript_plain_text(&self) -> String {
        let target_ids: Vec<&str> = if !self.transcript_prose_selected_ids.is_empty() {
            self.transcript_prose_selected_ids
                .iter()
                .map(|s| s.as_str())
                .collect()
        } else {
            self.selected_transcript_word_id.as_deref().into_iter().collect()
        };
        if target_ids.is_empty() {
            return String::new();
        }
        let lane = self.caption_settings.caption_lane.clone();
        let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
        words
            .iter()
            .filter(|w| target_ids.contains(&w.word_id.as_str()))
            .map(|w| w.text.trim())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn select_all_transcript_words(&mut self) -> usize {
        let lane = self.caption_settings.caption_lane.clone();
        let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
        if words.is_empty() {
            return 0;
        }
        // If a word is selected and belongs to a clip, select that clip's block; otherwise select all.
        let active_clip = self.selected_transcript_word_id.as_deref().and_then(|wid| {
            words
                .iter()
                .find(|w| w.word_id == wid)
                .and_then(|w| w.clip_id.clone())
        });
        let ids: Vec<String> = words
            .iter()
            .filter(|w| active_clip.is_none() || w.clip_id == active_clip)
            .map(|w| w.word_id.clone())
            .collect();
        let n = ids.len();
        if let (Some(first), Some(last)) = (ids.first().cloned(), ids.last().cloned()) {
            self.transcript_selection_anchor_id = Some(first);
            self.selected_transcript_word_id = Some(last);
            self.transcript_prose_selected_ids = ids;
        }
        n
    }

    /// Move word caret by `delta` (`-1` or `+1`); with `extend`, grows/shrinks selection from anchor.
    /// When `!extend`, visits every inter-word boundary seamlessly including before word 0 (`|w0`)
    /// and after the last word (`w_{N-1}|`), keeping `transcript_caret_on_left` and
    /// `transcript_insert_side_after` strictly synchronized (`#295`).
    pub fn navigate_transcript_caret(&mut self, delta: i32, extend: bool) -> Option<f64> {
        let lane = self.caption_settings.caption_lane.clone();
        let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
        if words.is_empty() {
            return None;
        }
        let cur_idx = self
            .selected_transcript_word_id
            .as_deref()
            .and_then(|wid| words.iter().position(|w| w.word_id == wid))?;

        if extend {
            let next_idx = (cur_idx as isize + delta as isize)
                .clamp(0, (words.len() as isize) - 1) as usize;
            let target = &words[next_idx];
            self.selected_transcript_word_id = Some(target.word_id.clone());
            self.transcript_word_edit_draft = target.text.clone();
            let anchor_id = self
                .transcript_selection_anchor_id
                .clone()
                .unwrap_or_else(|| words[cur_idx].word_id.clone());
            self.transcript_selection_anchor_id = Some(anchor_id.clone());
            let anchor_idx = words
                .iter()
                .position(|w| w.word_id == anchor_id)
                .unwrap_or(cur_idx);
            let (lo, hi) = if anchor_idx <= next_idx {
                (anchor_idx, next_idx)
            } else {
                (next_idx, anchor_idx)
            };
            self.transcript_prose_selected_ids = words[lo..=hi]
                .iter()
                .map(|w| w.word_id.clone())
                .collect();
            self.transcript_caret_on_left = delta < 0;
            self.transcript_insert_side_after = !self.transcript_caret_on_left;
            return Some(target.timeline_start_sec);
        }

        // Non-shift caret stepping: every boundary between words (0..=N) is 1 step apart.
        let (next_idx, on_left) = if delta > 0 {
            if self.transcript_caret_on_left {
                (cur_idx, false)
            } else if cur_idx + 1 < words.len() {
                (cur_idx + 1, false)
            } else {
                (cur_idx, false)
            }
        } else if delta < 0 {
            if !self.transcript_caret_on_left {
                if cur_idx > 0 {
                    (cur_idx - 1, false)
                } else {
                    (0, true)
                }
            } else if cur_idx > 0 {
                (cur_idx - 1, true)
            } else {
                (0, true)
            }
        } else {
            (cur_idx, self.transcript_caret_on_left)
        };

        let target = &words[next_idx];
        self.selected_transcript_word_id = Some(target.word_id.clone());
        self.transcript_word_edit_draft = target.text.clone();
        self.transcript_selection_anchor_id = Some(target.word_id.clone());
        self.transcript_prose_selected_ids = vec![target.word_id.clone()];
        self.transcript_caret_on_left = on_left;
        self.transcript_insert_side_after = !on_left;
        Some(if on_left {
            target.timeline_start_sec
        } else {
            target.timeline_end_sec
        })
    }

    pub fn open_color_picker(&mut self, target: ColorPickerTarget, anchor_rect: RectF) {
        // If already open for the same target, commit & close (toggle behavior matching Radix Popover).
        if self
            .color_picker
            .as_ref()
            .is_some_and(|cp| cp.target == target)
        {
            self.commit_and_close_color_picker();
            return;
        }
        // Commit any previous color picker before switching target.
        if self.color_picker.is_some() {
            self.commit_and_close_color_picker();
        }
        self.open_dropdown = None;
        let current_val = match target {
            ColorPickerTarget::BgGradient | ColorPickerTarget::BgSolid => {
                self.wallpaper_value.clone()
            }
            ColorPickerTarget::CamBgGradient | ColorPickerTarget::CamBgSolid => {
                self.cam_custom_bg.clone()
            }
            ColorPickerTarget::AnnotationText
            | ColorPickerTarget::AnnotationPlate
            | ColorPickerTarget::AnnotationArrow => {
                self.annotation_color(target).unwrap_or_default()
            }
        };
        let (seed_hex, stop2_hex, angle_deg, two_stop_mode) = match target {
            ColorPickerTarget::BgGradient | ColorPickerTarget::CamBgGradient => {
                if let Some((ang, c1, c2)) = parse_css_gradient_stops_and_angle(&current_val) {
                    let s1 = format!("#{c1:06x}");
                    let s2 = format!("#{c2:06x}");
                    // Default clicking `Custom` gradient swatch to 2-stop gradient mode so users
                    // immediately land in a true gradient creator (`07d`).
                    let is_one_color = one_color_gradient(&s1).eq_ignore_ascii_case(current_val.trim());
                    let stop2 = if is_one_color { "#0f766e".to_string() } else { s2 };
                    (s1, stop2, ang, true)
                } else {
                    ("#10b981".to_string(), "#0f766e".to_string(), 135.0, true)
                }
            }
            ColorPickerTarget::BgSolid
            | ColorPickerTarget::CamBgSolid
            | ColorPickerTarget::AnnotationText
            | ColorPickerTarget::AnnotationPlate
            | ColorPickerTarget::AnnotationArrow => {
                let s = normalize_hex_color(&current_val).unwrap_or_else(|| "#10b981".to_string());
                (s.clone(), s, 135.0, false)
            }
        };
        let (h, s, v) = parse_hex_rgb(&seed_hex)
            .map(|(r, g, b)| rgb_to_hsv(r, g, b))
            .unwrap_or((160.0, 0.91, 0.73));
        self.color_picker = Some(ColorPickerPopoverState {
            target,
            anchor_rect,
            hue: h,
            sat: s,
            val: v,
            hex_draft: seed_hex.clone(),
            two_stop_mode,
            active_stop: 0,
            stop1_hex: seed_hex,
            stop2_hex,
            angle_deg,
            undo_snapshot: Some(self.doc.clone()),
        });
    }

    pub fn apply_color_picker_live(&mut self) {
        let Some(ref cp) = self.color_picker else {
            return;
        };
        let target = cp.target;
        let val = cp.output_value();
        match target {
            ColorPickerTarget::BgGradient => {
                self.wallpaper_value = val.clone();
                self.bg_tab = BgTabKind::Gradient;
                set_legacy_editor_field(
                    &mut self.doc,
                    "wallpaper",
                    serde_json::Value::String(val.clone()),
                );
                if let Some((ang, c1, c2)) = parse_css_gradient_stops_and_angle(&val) {
                    set_legacy_editor_field(
                        &mut self.doc,
                        "wallpaperGradient",
                        serde_json::json!({
                            "angleDeg": ang,
                            "stops": [format!("#{c1:06x}"), format!("#{c2:06x}")]
                        }),
                    );
                }
                self.dirty = true;
                self.scene_dirty = true;
            }
            ColorPickerTarget::BgSolid => {
                self.wallpaper_value = val.clone();
                self.bg_tab = BgTabKind::Color;
                remove_legacy_editor_field(&mut self.doc, "wallpaperGradient");
                set_legacy_editor_field(
                    &mut self.doc,
                    "wallpaper",
                    serde_json::Value::String(val),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            ColorPickerTarget::CamBgGradient => {
                self.cam_custom_bg = val;
                self.cam_bg_tab = BgTabKind::Gradient;
                self.cam_bg_mode = CamBackgroundMode::Custom;
                self.sync_camera_to_doc();
            }
            ColorPickerTarget::CamBgSolid => {
                self.cam_custom_bg = val;
                self.cam_bg_tab = BgTabKind::Color;
                self.cam_bg_mode = CamBackgroundMode::Custom;
                self.sync_camera_to_doc();
            }
            ColorPickerTarget::AnnotationText
            | ColorPickerTarget::AnnotationPlate
            | ColorPickerTarget::AnnotationArrow => {
                let Some(sel) = self.selected_id.clone() else {
                    return;
                };
                if pill_ops::edit_annotation(&mut self.doc, &sel, |a| match target {
                    ColorPickerTarget::AnnotationText => a.style.color.clone_from(&val),
                    ColorPickerTarget::AnnotationPlate => a.style.background_color.clone_from(&val),
                    _ => {
                        a.figure_data
                            .get_or_insert_with(default_annotation_figure_data)
                            .color
                            .clone_from(&val);
                    }
                }) {
                    self.dirty = true;
                    self.scene_dirty = true;
                }
            }
        }
    }

    /// The colour of the selected annotation that `target` edits, as `#rrggbb`. `None` when it has
    /// none (no background).
    pub fn annotation_color(&self, target: ColorPickerTarget) -> Option<String> {
        let sel = self.selected_id.as_deref()?;
        let ann = self.doc.annotations.iter().find(|a| a.id == sel)?;
        let stored = match target {
            ColorPickerTarget::AnnotationText => ann.style.color.as_str(),
            ColorPickerTarget::AnnotationPlate => ann.style.background_color.as_str(),
            _ => ann.figure_data.as_ref()?.color.as_str(),
        };
        openscreen_core::style_math::opaque_hex(stored)
    }

    pub fn apply_color_picker_hex_draft(&mut self) {
        let valid_norm = self
            .color_picker
            .as_ref()
            .and_then(|cp| normalize_hex_color(&cp.hex_draft));
        if let Some(norm) = valid_norm {
            if let Some(ref mut cp) = self.color_picker {
                if let Some((r, g, b)) = parse_hex_rgb(&norm) {
                    let (h, s, v) = rgb_to_hsv(r, g, b);
                    if s > 0.001 {
                        cp.hue = h;
                    }
                    cp.sat = s;
                    cp.val = v;
                }
                if cp.active_stop == 1 && cp.two_stop_mode {
                    cp.stop2_hex = norm;
                } else {
                    cp.stop1_hex = norm;
                }
            }
            self.apply_color_picker_live();
        }
    }

    pub fn commit_and_close_color_picker(&mut self) {
        if let Some(cp) = self.color_picker.take() {
            if let Some(prev_doc) = cp.undo_snapshot {
                if self.doc != prev_doc {
                    let label = match cp.target {
                        ColorPickerTarget::BgGradient | ColorPickerTarget::BgSolid => {
                            "Change background"
                        }
                        ColorPickerTarget::CamBgGradient | ColorPickerTarget::CamBgSolid => {
                            "Update camera layout"
                        }
                        ColorPickerTarget::AnnotationText
                        | ColorPickerTarget::AnnotationPlate
                        | ColorPickerTarget::AnnotationArrow => "Update annotation",
                    };
                    self.history.push_snapshot(label, prev_doc);
                }
            }
        }
        if self.focused_input == Some(InputFocusTarget::ColorPickerHex) {
            self.focused_input = None;
        }
    }

    /// What the split button cuts at the playhead.
    pub fn split_target(&self) -> Option<&str> {
        openscreen_core::commands::split_target(&self.doc, self.selected_id.as_deref(), self.timeline_sec)
    }

    /// Open a native right-click context menu on a timeline pill (`D-12`).
    pub fn open_timeline_context_menu(&mut self, id: String, kind: TimelinePillKind, px: f32, py: f32) {
        self.selected_id = Some(id.clone());
        let mut items = Vec::new();
        let clip_asset = if kind == TimelinePillKind::Clip {
            self.doc
                .timeline
                .clips
                .iter()
                .find(|c| c.id == id)
                .and_then(|c| self.doc.assets.iter().find(|a| a.id == c.asset_id))
                .cloned()
        } else {
            None
        };
        if kind == TimelinePillKind::Clip {
            items.push(DropdownOption {
                id: "ctx.editClip".into(),
                label: self.tr("editor.editClipDialog.title", "Edit clip").to_string(),
                badge: None,
                checked: false,
                danger: false,
                action: DropdownOptionAction::ContextEditClip(id.clone()),
            });
        }
        if self.split_target() == Some(id.as_str()) {
            items.push(DropdownOption {
                id: "ctx.splitClip".into(),
                label: self.tr("timeline.toolbar.splitAtPlayhead", "Split at playhead").to_string(),
                badge: None,
                checked: false,
                danger: false,
                action: DropdownOptionAction::ContextSplitClipAtPlayhead(id.clone()),
            });
        }
        if let Some(asset) = clip_asset {
            items.push(DropdownOption {
                id: "ctx.clip.reveal".into(),
                label: self
                    .tr("editor.contextMenu.showInExplorer", "Show in File Explorer")
                    .to_string(),
                badge: None,
                checked: false,
                danger: false,
                action: DropdownOptionAction::ContextRevealInExplorer(asset.id.clone()),
            });
            if asset.camera_track.is_some() {
                items.push(DropdownOption {
                    id: "ctx.clip.revealCam".into(),
                    label: self
                        .tr("editor.contextMenu.showWebcamInFolder", "Show webcam file in folder")
                        .to_string(),
                    badge: None,
                    checked: false,
                    danger: false,
                    action: DropdownOptionAction::ContextRevealWebcamInExplorer(asset.id.clone()),
                });
            }
            items.push(DropdownOption {
                id: "ctx.clip.copyPath".into(),
                label: self
                    .tr("editor.contextMenu.copyFilePath", "Copy file path")
                    .to_string(),
                badge: None,
                checked: false,
                danger: false,
                action: DropdownOptionAction::ContextCopyFilePath(asset.id.clone()),
            });
            items.push(DropdownOption {
                id: "ctx.clip.rawCopy".into(),
                label: self
                    .tr("editor.contextMenu.saveRawCopy", "Save a copy of the original…")
                    .to_string(),
                badge: None,
                checked: false,
                danger: false,
                action: DropdownOptionAction::ContextSaveRawCopy(asset.id),
            });
        }
        items.push(DropdownOption {
            id: "ctx.duplicate".into(),
            label: self.tr("common.actions.duplicate", "Duplicate").to_string(),
            badge: Some("Ctrl+D".into()),
            checked: false,
            danger: false,
            action: DropdownOptionAction::ContextDuplicateItem(id.clone()),
        });
        items.push(DropdownOption {
            id: "ctx.delete".into(),
            label: self.tr("common.actions.delete", "Delete").to_string(),
            badge: Some("Del".into()),
            checked: false,
            danger: true,
            action: DropdownOptionAction::ContextDeleteItem(id),
        });
        self.open_dropdown = Some(OpenDropdownState {
            kind: DropdownKind::TimelineContext,
            anchor: RectF { x: px, y: py, width: 1.0, height: 1.0 },
            items,
            scroll_y: 0.0,
            hovered_idx: Some(0),
            min_width: 242.0,
        });
    }

    pub fn open_marker_context_menu(
        &mut self,
        id: String,
        formatted_time: &str,
        px: f32,
        py: f32,
    ) {
        self.selected_marker_id = Some(id.clone());
        let fr = self.locale.starts_with("fr");
        let items = vec![
            DropdownOption {
                id: "ctx.markerJump".into(),
                label: if fr {
                    format!("Aller au repère ({formatted_time})")
                } else {
                    format!("Jump to marker ({formatted_time})")
                },
                badge: None,
                checked: false,
                danger: false,
                action: DropdownOptionAction::ContextJumpToMarker(id.clone()),
            },
            DropdownOption {
                id: "ctx.markerDelete".into(),
                label: if fr {
                    "Supprimer le repère".into()
                } else {
                    "Remove marker".into()
                },
                badge: None,
                checked: false,
                danger: true,
                action: DropdownOptionAction::ContextDeleteMarker(id),
            },
        ];
        self.open_dropdown = Some(OpenDropdownState {
            kind: DropdownKind::TimelineContext,
            anchor: RectF { x: px, y: py, width: 1.0, height: 1.0 },
            items,
            scroll_y: 0.0,
            hovered_idx: Some(0),
            min_width: 204.0,
        });
    }

    /// What a level line changes, as the tooltips and the Audio tab call it.
    pub fn level_name(&self, lane: &openscreen_core::level_lane::LevelLane) -> String {
        use openscreen_core::level_lane::{LevelSound, LevelTarget};
        match (lane.sound, &lane.target) {
            (LevelSound::Added, LevelTarget::Track { track_id }) => self.doc.audio_tracks.iter()
                .find(|t| &t.id == track_id).map(|t| t.label.trim()).filter(|l| !l.is_empty())
                .unwrap_or("Audio").to_owned(),
            (LevelSound::Voice, _) => self.tr("settings.audio.voice", "Voice").to_owned(),
            (LevelSound::System, _) => self.tr("settings.audio.systemSound", "System sound").to_owned(),
            _ => self.tr("settings.audio.clipSound", "Clip sound").to_owned(),
        }
    }

    /// A curve has its own menu, titled so that it is never taken for the menu of the clip.
    /// False when that one should open.
    pub fn open_level_context_menu(&mut self, layout: &EditorLayout, px: f32, py: f32) -> bool {
        use openscreen_core::level_lane::LevelEdit;
        let Some(lane) = layout.level_at(px, py) else { return false };
        let edits = lane.menu(px.into(), py.into());
        if edits.is_empty() {
            return false;
        }
        self.level_stretch = None;
        self.selected_id = Some(level_pill(&lane.target).0.to_owned());
        let item = |id: &str, label: String, action| DropdownOption {
            id: id.into(), label, badge: None, checked: false, danger: false, action,
        };
        let title = self.tr("timeline.volume.title", "Volume, {{name}}").replace("{{name}}", &self.level_name(lane));
        let mut items = vec![item("ctx.levelTitle", title, DropdownOptionAction::Title)];
        items.extend(edits.into_iter().filter_map(|edit| {
            let (id, key, fallback) = match edit {
                LevelEdit::SelectStretch { .. } => ("ctx.levelStretch", "selectStretch", "Select a part to mute"),
                LevelEdit::AddPoint { .. } => ("ctx.levelAdd", "addPoint", "Add a volume point here"),
                LevelEdit::RemovePoint { .. } => ("ctx.levelDelete", "deletePoint", "Delete this volume point"),
                LevelEdit::RemoveAllPoints => ("ctx.levelClear", "clearPoints", "Delete all volume points"),
                LevelEdit::MuteStretch { .. } | LevelEdit::LowerStretch { .. } | LevelEdit::RestoreStretch { .. } => return None,
            };
            let label = self.tr(&format!("timeline.volume.{key}"), fallback).to_owned();
            Some(item(id, label, DropdownOptionAction::ContextLevel(Box::new(lane.clone()), edit)))
        }));
        self.open_dropdown = Some(OpenDropdownState {
            kind: DropdownKind::TimelineContext,
            anchor: RectF { x: px, y: py, width: 1.0, height: 1.0 },
            items,
            scroll_y: 0.0,
            hovered_idx: Some(1),
            min_width: 270.0,
        });
        true
    }

    /// Whether the lines and the icons of a card show: only under the pointer, during a
    /// gesture on it, or while a part of it is selected.
    pub fn levels_shown(&self, pill: &TimelinePillRect) -> bool {
        let on = |target| level_pill(target) == (&pill.id, pill.kind);
        if let Some(drag) = &self.active_drag {
            return matches!(drag, ActiveDrag::Level(level) if on(&level.lane.target));
        }
        match &self.open_dropdown {
            Some(menu) => menu.kind == DropdownKind::TimelineContext && pill.selected,
            None => self.level_stretch.as_ref().is_some_and(|s| on(&s.target))
                || self.hover_point.is_some_and(|(x, y)| pill.rect.contains(x, y)),
        }
    }

    /// The bar above the selected part of a line.
    pub fn level_stretch_bar(&self, layout: &EditorLayout) -> Vec<LevelStretchButton> {
        use openscreen_core::level_lane::LevelEdit;
        if self.active_drag.is_some() || self.open_dropdown.is_some() {
            return Vec::new();
        }
        let Some((lane, part)) = self.level_stretch.as_ref().and_then(|stretch| {
            layout.levels.iter().find_map(|lane| Some((lane, lane.stretch_rect(stretch)?)))
        }) else { return Vec::new() };
        let Some(stretch) = &self.level_stretch else { return Vec::new() };
        let secs = stretch.secs;
        let mut buttons: Vec<_> = [
            (LevelEdit::MuteStretch { secs }, "mute", "Mute", true),
            (LevelEdit::LowerStretch { secs }, "lower", "Lower", true),
            (LevelEdit::RestoreStretch { secs }, "restore", "Restore", lane.stretch_changed(stretch)),
        ].into_iter().map(|(edit, key, fallback, enabled)| {
            let label = self.tr(&format!("timeline.volume.{key}"), fallback).to_owned();
            // Wide scripts take about twice the room of a Latin letter.
            let units: f32 = label.chars().map(|c| if c > '\u{2e80}' { 13.0 } else { 7.2 }).sum();
            let icon = if matches!(edit, LevelEdit::MuteStretch { .. }) { 20.0 } else { 0.0 };
            LevelStretchButton { edit, label, enabled, rect: RectF { x: 0.0, y: 0.0, width: units + 20.0 + icon, height: 26.0 } }
        }).collect();
        let width = buttons.iter().map(|b| b.rect.width).sum::<f32>();
        let view = layout.track_viewport;
        let middle = (part.x + part.width / 2.0) as f32;
        let mut x = (middle - width / 2.0).min(view.x + view.width - width - 4.0).max(view.x + 4.0);
        for button in &mut buttons {
            button.rect.x = x;
            button.rect.y = lane.rect.y as f32 - 36.0;
            x += button.rect.width;
        }
        buttons
    }

    /// One of the three buttons of that bar. Lowering can go on, so the part stays selected.
    pub fn apply_level_stretch(&mut self, layout: &EditorLayout, button: &LevelStretchButton) -> anyhow::Result<()> {
        use openscreen_core::level_lane::LevelEdit;
        let Some(stretch) = self.level_stretch.as_ref().filter(|_| button.enabled) else { return Ok(()) };
        let Some(lane) = layout.levels.iter().find(|l| l.target == stretch.target) else { return Ok(()) };
        let edit = lane.clone().edited(button.edit).command(&self.doc);
        if !matches!(button.edit, LevelEdit::LowerStretch { .. }) {
            self.level_stretch = None;
        }
        self.apply_command(edit).map(|_| ())
    }

    /// The sentence beside the timeline tools: what the pointer can do here.
    pub fn level_help(&self, layout: &EditorLayout) -> Option<String> {
        use openscreen_core::level_lane::LevelHelp;
        let (px, py) = self.hover_point.filter(|_| self.open_dropdown.is_none())?;
        let (help, lane) = if let Some(ActiveDrag::Level(drag)) = &self.active_drag {
            (drag.help(), Some(&drag.lane))
        } else if self.active_drag.is_some() || !layout.track_viewport.contains(px, py) {
            return None;
        } else {
            let lane = layout.level_at(px, py);
            let on_curve = lane.and_then(|l| l.help(self.level_stretch.as_ref(), px.into(), py.into()));
            let on_card = || layout.pills.iter()
                .any(|p| matches!(p.kind, TimelinePillKind::Clip | TimelinePillKind::Audio) && p.rect.contains(px, py));
            (on_curve.or_else(|| on_card().then_some(LevelHelp::Move))?, lane)
        };
        let fallback = match help {
            LevelHelp::Line => "{{name}}: drag to raise or lower the level",
            LevelHelp::Stretch => "Drag the line inside the selection to change only that part",
            LevelHelp::Point => "Drag to move the point, right-click to delete it",
            LevelHelp::Add => "Drag to select a part to mute, click to add a point",
            LevelHelp::Release => "Release to mute or lower this part",
            LevelHelp::Side => "Drag to adjust the selection",
            LevelHelp::Mute => "{{name}}: click to mute",
            LevelHelp::Unmute => "{{name}}: click to unmute",
            LevelHelp::Muted => "Click the icon to unmute",
            LevelHelp::Cancel => "Esc to cancel",
            LevelHelp::Move => "Drag to move",
        };
        let name = lane.map(|l| self.level_name(l)).unwrap_or_default();
        Some(self.tr(&format!("timeline.volume.help.{}", help.key()), fallback).replace("{{name}}", &name))
    }

    /// Open a native right-click context menu on a Media Stage card (`D-12`, `#1817`).
    pub fn open_media_card_context_menu(&mut self, asset_id: String, px: f32, py: f32) {
        self.media_selected_asset_id = Some(asset_id.clone());
        let has_cam = self
            .doc
            .assets
            .iter()
            .find(|a| a.id == asset_id)
            .and_then(|a| a.camera_track.as_ref())
            .is_some();
        let mut items = vec![
            DropdownOption {
                id: "ctx.media.add".into(),
                label: self.tr("editor.mediaStage.addToTimeline", "Add to timeline").to_string(),
                badge: None,
                checked: false,
                danger: false,
                action: DropdownOptionAction::ContextAddMediaToTimeline(asset_id.clone()),
            },
            DropdownOption {
                id: "ctx.media.reveal".into(),
                label: self
                    .tr("editor.contextMenu.showInExplorer", "Show in File Explorer")
                    .to_string(),
                badge: None,
                checked: false,
                danger: false,
                action: DropdownOptionAction::ContextRevealInExplorer(asset_id.clone()),
            },
        ];
        if has_cam {
            items.push(DropdownOption {
                id: "ctx.media.revealCam".into(),
                label: self
                    .tr("editor.contextMenu.showWebcamInFolder", "Show webcam file in folder")
                    .to_string(),
                badge: None,
                checked: false,
                danger: false,
                action: DropdownOptionAction::ContextRevealWebcamInExplorer(asset_id.clone()),
            });
        }
        items.push(DropdownOption {
            id: "ctx.media.copyPath".into(),
            label: self
                .tr("editor.contextMenu.copyFilePath", "Copy file path")
                .to_string(),
            badge: None,
            checked: false,
            danger: false,
            action: DropdownOptionAction::ContextCopyFilePath(asset_id.clone()),
        });
        items.push(DropdownOption {
            id: "ctx.media.rawCopy".into(),
            label: self
                .tr("editor.contextMenu.saveRawCopy", "Save a copy of the original…")
                .to_string(),
            badge: None,
            checked: false,
            danger: false,
            action: DropdownOptionAction::ContextSaveRawCopy(asset_id),
        });
        self.open_dropdown = Some(OpenDropdownState {
            kind: DropdownKind::MediaCardContext,
            anchor: RectF { x: px, y: py, width: 1.0, height: 1.0 },
            items,
            scroll_y: 0.0,
            hovered_idx: Some(0),
            min_width: 242.0,
        });
    }

    /// Mirror canonical `doc.timeline.speed_ranges` into `legacyEditor.speedRegions` so legacy
    /// Electron readers and any fallback code see identical speed regions.
    pub fn sync_legacy_speed_regions(&mut self) {
        pills::sync_speed_cache(&mut self.doc);
    }

    /// Copy the currently selected timeline item (clip, zoom, annotation, speed, trim, or audio track).
    pub fn copy_selected_region(&mut self) -> bool {
        let Some(sel_id) = self.selected_id.clone() else {
            return false;
        };
        let Some((item, _)) = region_clipboard::copy(&self.doc, &sel_id) else {
            return false;
        };
        self.clipboard_region = Some(item);
        true
    }

    /// Paste the previously copied timeline item at the current playhead (or end of clips for clips).
    pub fn paste_copied_region(&mut self) -> bool {
        let Some(item) = self.clipboard_region.clone() else {
            return false;
        };
        let prev = self.doc.clone();
        let at_sec = self.timeline_sec.max(0.0);
        let Some(id) = region_clipboard::paste(&mut self.doc, item, at_sec) else {
            return false;
        };
        self.selected_id = Some(id);
        self.history.push_snapshot("Paste region", prev);
        self.dirty = true;
        self.scene_dirty = true;
        true
    }

    /// Duplicate the currently selected clip, zoom, annotation, speed, trim, or audio track (`Ctrl+D`).
    pub fn duplicate_selected_region(&mut self) -> bool {
        let Some(sel_id) = self.selected_id.clone() else {
            return false;
        };
        let prev = self.doc.clone();
        if self.doc.timeline.clips.iter().any(|c| c.id == sel_id) {
            let Ok(new_id) = openscreen_app::narration_clips::duplicate_clip(&mut self.doc, &sel_id) else {
                return false;
            };
            self.selected_id = Some(new_id);
        } else if let Some((item, span)) = region_clipboard::copy(&self.doc, &sel_id) {
            // Preserve the established half-second offset for overlays and audio.
            // A second speed/trim interval must start beyond the first one.
            let at = match &item {
                CopiedRegion::Speed(_) | CopiedRegion::Trim(_) => span.end + 0.5,
                _ => span.start + 0.5,
            };
            let Some(id) = region_clipboard::paste(&mut self.doc, item, at) else { return false; };
            self.selected_id = Some(id);
        } else {
            return false;
        }
        self.history.push_snapshot("Duplicate region", prev);
        self.dirty = true;
        self.scene_dirty = true;
        true
    }
}

/// Parse an OpenScreen project JSON file supporting both v9 `AxcutDocument` and legacy Electron v2 files.
pub fn load_document_any_version(raw_json: &str, fallback_title: &str) -> anyhow::Result<AxcutDocument> {
    let mut doc = openscreen_core::document::parse_document_file(raw_json).or_else(|_| {
        openscreen_core::document::migrate_v2_project_to_axcut_document(
            raw_json,
            &openscreen_core::store::next_unique_id("proj_v2"),
            fallback_title,
            &crate::capture::utc_iso_now(),
        )
    })?;
    openscreen_app::media_probe::prepare_document(&mut doc);
    Ok(doc)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCaptionAction {
    Minimize,
    MaximizeToggle,
    Close,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UiControlHit {
    FocusInput(InputFocusTarget),
    ToggleChatPanel,
    ToggleAppMenu,
    AppMenuItem(AppMenuAction),
    SetMode(EditorWorkspaceMode),
    Undo,
    Redo,
    TogglePresetsMenu,
    ApplyPreset(usize),
    ToggleTheme,
    OpenLocaleDropdown,
    OpenDialog(ActiveDialog),
    WindowCaption(WindowCaptionAction),
    SelectFacet(InspectorFacet),
    ToggleInspectorHelp,
    ToggleInspectorOpen,
    CloseChatPanel,
    SendChat,
    PanelControl(InspectorControlAction),
    MediaImport,
    MediaSelectAsset(String),
    MediaTranscriptLangDropdown,
    MediaRegenerateTranscript,
    RecAddToCurrentProject,
    RecNewRecording,
    RecCancel,
    TimelineTool(TimelineToolKind),
    TimelineZoomOut,
    TimelineZoomFit,
    TimelineZoomIn,
    PlayPause,
    TransportClockToggle,
    ScrubToSec(f64),
    TimelinePill { id: String, kind: TimelinePillKind },
    TimelineMarker { id: String, raw_sec: f64 },
    OpenEditClip(Option<String>),
    DeleteClip(String),
    Overlay(String),
    LevelStretchButton(usize),
    DropdownOption(usize),
    DismissDropdown,
    ColorPickerHit(ColorPickerHitKind),
    DismissAutoEnhancePopover,
    DismissAddAudioPopover,
    DismissLayoutPopover,
    LayoutBoundaryHandle {
        segment_id: String,
        start_sec: f64,
    },
    ChatModelPill,
    ChatModePill,
    ChatHarnessPill,
    UpdateAvailableClick,
}

pub fn format_update_available_label(locale: &str, version: &str) -> String {
    if locale.starts_with("en") {
        format!("Update to v{version}")
    } else if locale.starts_with("fr") {
        format!("Mettre à jour v{version}")
    } else {
        cached_locale_bundle(locale)
            .get("common.actions.updateTo", "Update to {{version}}")
            .replace("{{version}}", &format!("v{version}"))
    }
}

/// Imported music and sounds are the only audio pills of the timeline.
/// Every voice, old takes included, is handled in the Transcript tab.
pub fn is_timeline_audio_lane_track(track: &openscreen_core::document::AxcutAudioTrack) -> bool {
    track.kind == openscreen_core::document::AudioTrackKind::Music
}

pub fn create_demo_project_document() -> AxcutDocument {
    let mut doc = create_empty_document("win_native_demo", "OpenScreen Demo", "2026-12-12T00:00:00Z");
    doc.assets.push(AxcutAsset {
        id: "asset_screen_1".into(),
        kind: AssetKind::Video,
        label: "openscreen-demo.mp4".into(),
        original_path: "openscreen-demo.mp4".into(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(12.4),
        size_bytes: Some(4_820_000),
        video: Some(openscreen_core::document::AxcutAssetVideo {
            codec: "h264".into(),
            width: 1920,
            height: 1080,
            fps: 60.0,
        }),
        audio: None,
        transcription_failure: None,
        camera_track: None,
    });
    doc.timeline.clips.push(AxcutClip {
        id: "clip_1".into(),
        asset_id: "asset_screen_1".into(),
        source_start_sec: 0.0,
        source_end_sec: Some(12.4),
        timeline_start_sec: 0.0,
        timeline_end_sec: 12.4,
        word_refs: Vec::new(),
        origin: RegionOrigin::System,
        reason: "openscreen-demo.mp4".into(),
        crop_region: None,
        rotation: None,
        inserted_speech: None,
        sound: None,
    });
    doc.zoom_ranges.push(AxcutZoomRegion {
        id: "zoom_1".into(),
        start_ms: 2400.0,
        end_ms: 6200.0,
        clip_id: Some("clip_1".into()),
        source_start_sec: Some(2.4),
        source_end_sec: Some(6.2),
        depth: 2,
        focus: ZoomFocus { cx: 0.42, cy: 0.48 },
        focus_mode: None,
        rotation_preset: None,
        custom_scale: Some(1.8),
        source: None,
        hide_cursor: None,
    });
    doc.zoom_ranges.push(AxcutZoomRegion {
        id: "zoom_2".into(),
        start_ms: 8200.0,
        end_ms: 10800.0,
        clip_id: Some("clip_1".into()),
        source_start_sec: Some(8.2),
        source_end_sec: Some(10.8),
        depth: 3,
        focus: ZoomFocus { cx: 0.65, cy: 0.40 },
        focus_mode: None,
        rotation_preset: None,
        custom_scale: Some(2.0),
        source: None,
        hide_cursor: None,
    });
    doc.annotations.push(AxcutAnnotationRegion {
        id: "ann_1".into(),
        start_ms: 1200.0,
        end_ms: 3600.0,
        clip_id: Some("clip_1".into()),
        source_start_sec: Some(1.2),
        source_end_sec: Some(3.6),
        kind: AnnotationType::Text,
        content: "Zero-Copy GPU Preview".into(),
        text_content: Some("Zero-Copy GPU Preview".into()),
        image_content: None,
        space: None,
        position: Point2D { x: 14.0, y: 12.0 },
        size: Size2D {
            width: 34.0,
            height: 12.0,
        },
        style: AnnotationStyle {
            color: "#ffffff".into(),
            background_color: "rgba(16, 185, 129, 0.25)".into(),
            last_background_color: None,
            font_size: 20.0,
            font_family: "Segoe UI".into(),
            font_weight: Default::default(),
            font_style: Default::default(),
            text_decoration: Default::default(),
            text_align: Default::default(),
            text_animation: None,
        },
        z_index: 2,
        annotation_source: None,
        figure_data: None,
        blur_data: None,
    });
    doc.timeline.speed_ranges.push(AxcutRange {
        start_sec: 6.6,
        end_sec: 7.8,
        reason: "1.50×".into(),
    });
    let words_data = [
        ("Welcome", 0.3, 0.8),
        ("to", 0.8, 1.0),
        ("OpenScreen", 1.0, 1.8),
        ("Studio", 1.8, 2.4),
        ("native", 2.5, 3.1),
        ("GPU", 3.1, 3.6),
        ("compositor", 3.6, 4.5),
        ("and", 4.6, 4.9),
        ("timeline", 4.9, 5.8),
        ("editor.", 5.8, 6.6),
    ];
    doc.transcripts.push(AxcutTranscript {
        asset_id: "asset_screen_1".into(),
        language: "en".into(),
        source_dsl_path: None,
        source_json_path: None,
        words: words_data
            .iter()
            .enumerate()
            .map(|(i, (text, s, e))| AxcutWord {
                fragment_of: None,
                keep_voice: false,
                camera_requested: None,
                id: format!("w_{i}"),
                segment_id: "seg_0".into(),
                text: (*text).into(),
                start_sec: *s,
                end_sec: *e,
                original_text: None,
                source: Some(WordSource::Asr),
            })
            .collect(),
        segments: Vec::new(),
    });
    doc
}

pub fn format_timecode(sec: f64) -> String {
    let clamped = sec.max(0.0);
    let mins = (clamped / 60.0).floor() as u32;
    let rem = clamped - (mins as f64) * 60.0;
    format!("{mins}:{rem:04.1}")
}

/// Wrap `cur / total` with Unicode Left-to-Right Mark (`U+200E`) so RTL Arabic BiDi never swaps them.
pub fn format_timecode_pair(cur: f64, total: f64) -> String {
    format!("\u{200E}{} / {}\u{200E}", format_timecode(cur), format_timecode(total))
}

struct ShellTaffyBoxes {
    topbar: RectF,
    chat_panel: Option<RectF>,
    stage: RectF,
    inspector: RectF,
    rail: RectF,
    timeline_dock: RectF,
}

struct ShellTaffySpec {
    w: f32,
    h: f32,
    rtl: bool,
    topbar_h: f32,
    chat_w: f32,
    show_inspector: bool,
    inspector_w: f32,
    rail_w: f32,
    bottom_h: f32,
}

fn solve_shell_taffy(spec: ShellTaffySpec) -> ShellTaffyBoxes {
    let ShellTaffySpec {
        w,
        h,
        rtl,
        topbar_h,
        chat_w,
        show_inspector,
        inspector_w,
        rail_w,
        bottom_h,
    } = spec;
    use taffy::prelude::*;
    let mut tree: TaffyTree<()> = TaffyTree::with_capacity(12);

    let topbar_node = tree
        .new_leaf(Style {
            size: Size {
                width: percent(1.0),
                height: length(topbar_h),
            },
            flex_shrink: 0.0,
            ..Default::default()
        })
        .expect("taffy topbar leaf");

    let chat_node = tree
        .new_leaf(Style {
            size: Size {
                width: length(chat_w),
                height: percent(1.0),
            },
            flex_shrink: 0.0,
            ..Default::default()
        })
        .expect("taffy chat leaf");

    let stage_node = tree
        .new_leaf(Style {
            flex_grow: 1.0,
            min_size: Size {
                width: length(crate::panel_resize::MIN_STAGE_WIDTH),
                height: length(160.0),
            },
            ..Default::default()
        })
        .expect("taffy stage leaf");

    let inspector_pad = if show_inspector { 20.0_f32 } else { 0.0 };
    let inspector_node = tree
        .new_leaf(Style {
            size: Size {
                width: length(inspector_w),
                height: auto(),
            },
            flex_shrink: 0.0,
            margin: Rect {
                left: if inspector_w > 0.0 { length(1.0) } else { zero() },
                right: if inspector_w > 0.0 { length(10.0) } else { zero() },
                top: length(inspector_pad),
                bottom: length(inspector_pad),
            },
            ..Default::default()
        })
        .expect("taffy inspector leaf");

    let rail_node = tree
        .new_leaf(Style {
            size: Size {
                width: length(if show_inspector { rail_w } else { 0.0 }),
                height: auto(),
            },
            flex_shrink: 0.0,
            margin: Rect {
                left: if rtl && show_inspector { length(inspector_pad) } else { zero() },
                right: if !rtl && show_inspector { length(inspector_pad) } else { zero() },
                top: length(inspector_pad),
                bottom: length(inspector_pad),
            },
            ..Default::default()
        })
        .expect("taffy rail leaf");

    let body_children = if rtl {
        vec![rail_node, inspector_node, stage_node, chat_node]
    } else {
        vec![chat_node, stage_node, inspector_node, rail_node]
    };
    let body_node = tree
        .new_with_children(
            Style {
                flex_direction: FlexDirection::Row,
                flex_grow: 1.0,
                size: Size {
                    width: percent(1.0),
                    height: auto(),
                },
                min_size: Size {
                    width: length(0.0),
                    height: length(0.0),
                },
                ..Default::default()
            },
            &body_children,
        )
        .expect("taffy body node");

    let timeline_node = tree
        .new_leaf(Style {
            size: Size {
                width: percent(1.0),
                height: length(bottom_h),
            },
            flex_shrink: 0.0,
            ..Default::default()
        })
        .expect("taffy timeline leaf");

    let root = tree
        .new_with_children(
            Style {
                flex_direction: FlexDirection::Column,
                size: Size {
                    width: length(w),
                    height: length(h),
                },
                ..Default::default()
            },
            &[topbar_node, body_node, timeline_node],
        )
        .expect("taffy root node");

    let _ = tree.compute_layout(
        root,
        Size {
            width: AvailableSpace::Definite(w),
            height: AvailableSpace::Definite(h),
        },
    );

    let to_rect = |n, ox: f32, oy: f32| -> RectF {
        let l = tree.layout(n).expect("taffy computed layout");
        RectF {
            x: ox + l.location.x,
            y: oy + l.location.y,
            width: l.size.width,
            height: l.size.height,
        }
    };

    let topbar = to_rect(topbar_node, 0.0, 0.0);
    let body = to_rect(body_node, 0.0, 0.0);
    let chat_r = to_rect(chat_node, body.x, body.y);
    let stage = to_rect(stage_node, body.x, body.y);
    let insp_full = to_rect(inspector_node, body.x, body.y);
    let rail_full = to_rect(rail_node, body.x, body.y);
    let timeline_dock = to_rect(timeline_node, 0.0, 0.0);

    let body_top = topbar.y + topbar.height;
    let body_bottom = timeline_dock.y;
    let avail_h = (body_bottom - body_top - 2.0 * inspector_pad).max(0.0);
    let insp_clamped = RectF {
        x: insp_full.x,
        y: body_top + inspector_pad,
        width: insp_full.width,
        height: if inspector_w > 0.0 { avail_h } else { 0.0 },
    };
    let rail_h = 260.0_f32.min(avail_h);
    ShellTaffyBoxes {
        topbar,
        chat_panel: if chat_w > 0.0 { Some(chat_r) } else { None },
        stage,
        inspector: insp_clamped,
        rail: RectF {
            x: rail_full.x,
            y: body_top + inspector_pad,
            width: rail_full.width,
            height: if show_inspector { rail_h } else { 0.0 },
        },
        timeline_dock,
    }
}

pub(crate) fn button_label_width(text: &str) -> f32 {
    text.chars()
        .map(|ch| if (ch as u32) >= 0x2e80 { 14.0 } else { 8.3 })
        .sum::<f32>()
        .ceil()
}

pub fn compute_editor_layout(state: &EditorPilotState, width: f32, height: f32) -> EditorLayout {
    let tokens = state.tokens();
    let w = width.max(760.0);
    let h = height.max(540.0);
    let rtl = is_rtl_locale(&state.locale);

    // ── TopBar (57px, matching EditorTopBar.tsx + EditorShellV4.module.css) ──
    let top_btn_y = (tokens.topbar_h - 32.0) * 0.5;
    let show_chat_toggle = state.mode == EditorWorkspaceMode::Edit;
    let hidden_rect = RectF {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };
    let cap_w = 40.0;
    let cap_h = 30.0;
    let cap_gap = 4.0;
    let cap_edge = 10.0;
    let cap_y = ((tokens.topbar_h - cap_h) * 0.5).round();
    let (win_min_btn, win_max_btn, win_close_btn) = if rtl {
        let close_x = cap_edge;
        let max_x = close_x + cap_w + cap_gap;
        let min_x = max_x + cap_w + cap_gap;
        (
            RectF { x: min_x, y: cap_y, width: cap_w, height: cap_h },
            RectF { x: max_x, y: cap_y, width: cap_w, height: cap_h },
            RectF { x: close_x, y: cap_y, width: cap_w, height: cap_h },
        )
    } else {
        let close_x = w - cap_edge - cap_w;
        let max_x = close_x - cap_gap - cap_w;
        let min_x = max_x - cap_gap - cap_w;
        (
            RectF { x: min_x, y: cap_y, width: cap_w, height: cap_h },
            RectF { x: max_x, y: cap_y, width: cap_w, height: cap_h },
            RectF { x: close_x, y: cap_y, width: cap_w, height: cap_h },
        )
    };
    let cap_reserve = cap_edge + cap_w * 3.0 + cap_gap * 2.0;
    let show_topbar_update = (state.available_update_url.is_some()
        || state.available_update_version.is_some())
        && state.install_channel.offers_update_check(false);

    // Target mode-switcher width for localized labels (EN >= 76px/tab, FR ~114px/tab).
    let widest = state
        .mode_labels()
        .map(|text| button_label_width(text) + 22.0)
        .into_iter()
        .fold(76.0_f32, f32::max);
    let ideal_switch_w = 3.0 * widest + 10.0;

    let base_project_w = if w < 900.0 {
        68.0
    } else if w < 1240.0 {
        130.0
    } else {
        180.0
    };
    let full_presets_w = if rtl || state.locale.starts_with("fr") {
        112.0
    } else {
        88.0
    };
    let full_export_w = if state.locale.starts_with("fr") {
        104.0
    } else {
        93.0
    };
    let full_update_w = if !show_topbar_update {
        0.0
    } else if w < 1200.0 {
        32.0
    } else if state.locale.starts_with("fr") {
        156.0
    } else {
        134.0
    };

    // Keep w >= 1320 (including 1360/1440/1920 reference widths) at exact legacy coordinates.
    // Below 1320px, progressively shrink project badge -> tighten gaps -> compact right pills
    // so Media|Edit|Record never overlaps left or right clusters in EN, FR, or RTL.
    let mut chat_inset = 18.0_f32;
    let mut brand_inset = 72.0_f32;
    let mut brand_w = 154.0_f32;
    let mut proj_inset = 250.0_f32;
    let mut right_gutter = 18.0_f32;
    let mut r_gap = 14.0_f32;
    let mut upd_gap = 10.0_f32;
    let mut switch_margin = 14.0_f32;
    let mut presets_w = if w < 1040.0 { 32.0 } else { full_presets_w };
    let mut export_w = if w < 1040.0 { 40.0 } else { full_export_w };
    let mut topbar_update_w = full_update_w;
    let mut project_w = base_project_w;

    let calc_right_cluster_w = |ew: f32, uw: f32, pw: f32, rg: f32, ug: f32| -> f32 {
        let mut total = ew + rg + 32.0 + rg + pw + rg + 32.0 + rg + 32.0;
        if show_topbar_update {
            total = ew + ug + uw + ug + 32.0 + rg + pw + rg + 32.0 + rg + 32.0;
        }
        total
    };
    let avail_for_switch = |p_in: f32, p_w: f32, r_g: f32, rc_w: f32, s_m: f32| -> f32 {
        (w - cap_reserve - r_g - rc_w - s_m) - (p_in + p_w + s_m)
    };

    if w < 1320.0 {
        let rc0 = calc_right_cluster_w(export_w, topbar_update_w, presets_w, r_gap, upd_gap);
        if avail_for_switch(proj_inset, project_w, right_gutter, rc0, switch_margin) < ideal_switch_w {
            // Step A: tighten outer gutters & gaps while keeping full text labels
            chat_inset = 12.0;
            brand_inset = 52.0;
            brand_w = 146.0;
            proj_inset = 206.0;
            right_gutter = 12.0;
            r_gap = 8.0;
            upd_gap = 6.0;
            switch_margin = 10.0;
            // Start with full labels at 1024+ if they fit once project badge shrinks
            if w >= 1024.0 {
                presets_w = full_presets_w;
                export_w = full_export_w;
            }
            let min_proj_w = 64.0_f32;
            let rc1 = calc_right_cluster_w(export_w, topbar_update_w, presets_w, r_gap, upd_gap);
            let budget1 = (w - cap_reserve - right_gutter - rc1 - switch_margin)
                - (proj_inset + switch_margin)
                - ideal_switch_w;
            if budget1 >= min_proj_w {
                project_w = budget1.min(base_project_w);
            } else {
                // Step B: compact update pill to icon-only if shown
                if show_topbar_update && topbar_update_w > 32.0 {
                    topbar_update_w = 32.0;
                }
                let rc2 = calc_right_cluster_w(export_w, topbar_update_w, presets_w, r_gap, upd_gap);
                let budget2 = (w - cap_reserve - right_gutter - rc2 - switch_margin)
                    - (proj_inset + switch_margin)
                    - ideal_switch_w;
                if budget2 >= min_proj_w {
                    project_w = budget2.min(base_project_w);
                } else {
                    // Step C: compact Presets to icon-only (tooltip active)
                    presets_w = 32.0;
                    let rc3 =
                        calc_right_cluster_w(export_w, topbar_update_w, presets_w, r_gap, upd_gap);
                    let budget3 = (w - cap_reserve - right_gutter - rc3 - switch_margin)
                        - (proj_inset + switch_margin)
                        - ideal_switch_w;
                    if budget3 >= min_proj_w {
                        project_w = budget3.min(base_project_w);
                    } else {
                        // Step D: compact Export to icon-only (tooltip active)
                        export_w = 40.0;
                        let rc4 = calc_right_cluster_w(
                            export_w,
                            topbar_update_w,
                            presets_w,
                            r_gap,
                            upd_gap,
                        );
                        let budget4 = (w - cap_reserve - right_gutter - rc4 - switch_margin)
                            - (proj_inset + switch_margin)
                            - ideal_switch_w;
                        project_w = budget4.clamp(48.0, base_project_w);
                    }
                }
            }
        }
    }

    let chat_toggle_btn = if !show_chat_toggle {
        hidden_rect
    } else if rtl {
        RectF {
            x: w - chat_inset - 32.0,
            y: top_btn_y,
            width: 32.0,
            height: 32.0,
        }
    } else {
        RectF {
            x: chat_inset,
            y: top_btn_y,
            width: 32.0,
            height: 32.0,
        }
    };
    let brand_menu_btn = if rtl {
        RectF {
            x: w - brand_inset - brand_w,
            y: top_btn_y,
            width: brand_w,
            height: 32.0,
        }
    } else {
        RectF {
            x: brand_inset,
            y: top_btn_y,
            width: brand_w,
            height: 32.0,
        }
    };
    let project_badge_rect = if rtl {
        RectF {
            x: w - proj_inset - project_w,
            y: top_btn_y + 1.0,
            width: project_w,
            height: 30.0,
        }
    } else {
        RectF {
            x: proj_inset,
            y: top_btn_y + 1.0,
            width: project_w,
            height: 30.0,
        }
    };

    let (
        export_btn,
        topbar_update_btn,
        settings_btn,
        locale_btn,
        theme_btn,
        presets_btn,
        redo_btn,
        undo_btn,
    ) = if rtl {
        let x0 = cap_reserve + right_gutter;
        let (upd_btn, s_x) = if show_topbar_update {
            let ux = x0 + export_w + upd_gap;
            (
                RectF { x: ux, y: top_btn_y, width: topbar_update_w, height: 32.0 },
                ux + topbar_update_w + upd_gap,
            )
        } else {
            (hidden_rect, x0 + export_w + r_gap)
        };
        let p_x = s_x + 32.0 + r_gap;
        let r_x = p_x + presets_w + r_gap;
        let u_x = r_x + 32.0 + r_gap;
        (
            RectF { x: x0, y: top_btn_y, width: export_w, height: 32.0 },
            upd_btn,
            RectF { x: s_x, y: top_btn_y, width: 32.0, height: 32.0 },
            hidden_rect,
            hidden_rect,
            RectF { x: p_x, y: top_btn_y, width: presets_w, height: 32.0 },
            RectF { x: r_x, y: top_btn_y, width: 32.0, height: 32.0 },
            RectF { x: u_x, y: top_btn_y, width: 32.0, height: 32.0 },
        )
    } else {
        let xr = w - cap_reserve - right_gutter;
        let exp_x = xr - export_w;
        let (upd_btn, set_x) = if show_topbar_update {
            let ux = exp_x - upd_gap - topbar_update_w;
            (
                RectF { x: ux, y: top_btn_y, width: topbar_update_w, height: 32.0 },
                ux - upd_gap - 32.0,
            )
        } else {
            (hidden_rect, exp_x - r_gap - 32.0)
        };
        let pre_x = set_x - r_gap - presets_w;
        let redo_x = pre_x - r_gap - 32.0;
        let undo_x = redo_x - r_gap - 32.0;
        (
            RectF { x: exp_x, y: top_btn_y, width: export_w, height: 32.0 },
            upd_btn,
            RectF { x: set_x, y: top_btn_y, width: 32.0, height: 32.0 },
            hidden_rect,
            hidden_rect,
            RectF { x: pre_x, y: top_btn_y, width: presets_w, height: 32.0 },
            RectF { x: redo_x, y: top_btn_y, width: 32.0, height: 32.0 },
            RectF { x: undo_x, y: top_btn_y, width: 32.0, height: 32.0 },
        )
    };

    // Size tabs for their localized labels. Drawing, hit testing and UIA share these bounds.
    let left_edge = if rtl {
        undo_btn.x + undo_btn.width + switch_margin
    } else {
        project_badge_rect.x + project_badge_rect.width + switch_margin
    };
    let right_edge = if rtl {
        project_badge_rect.x - switch_margin
    } else {
        undo_btn.x - switch_margin
    };
    // Keep the three hit targets identical, even when the window forces
    // the whole switcher to shrink or to fall back to icons.
    let tab_w = widest.min((right_edge - left_edge - 10.0).max(0.0) / 3.0);
    let switch_w = 3.0 * tab_w + 10.0;
    let switch_x = (left_edge + right_edge - switch_w) * 0.5;
    let mode_switch_bg = RectF {
        x: switch_x,
        y: (tokens.topbar_h - 36.0) * 0.5,
        width: switch_w,
        height: 36.0,
    };
    let mode_tab = |index: f32| RectF {
        x: switch_x + 3.0 + index * (tab_w + 2.0),
        y: mode_switch_bg.y + 3.0,
        width: tab_w,
        height: 30.0,
    };
    let [mode_media_btn, mode_edit_btn, mode_rec_btn] = [0.0, 1.0, 2.0].map(mode_tab);

    // ── Body & Timeline Regions solved via Taffy Flexbox Engine ───────────────
    let show_layout_lane = state.mode == EditorWorkspaceMode::Edit
        && openscreen_core::layout_regions::has_layout_lane(&state.doc);
    let body_top = tokens.topbar_h;
    // Multi-row greedy interval packing for overlapping audio tracks (`AUD-4`).
    // Preserves the exact single-row `audio_h` when 0 or 1 row is needed (zero visual regression).
    let mut audio_track_rows: Vec<(usize, usize)> = Vec::with_capacity(state.doc.audio_tracks.len());
    let mut audio_row_ends: Vec<f64> = Vec::new();
    {
        let mut order: Vec<usize> = (0..state.doc.audio_tracks.len())
            .filter(|&i| is_timeline_audio_lane_track(&state.doc.audio_tracks[i]))
            .collect();
        order.sort_by(|&a, &b| {
            state.doc.audio_tracks[a]
                .start_ms
                .total_cmp(&state.doc.audio_tracks[b].start_ms)
        });
        for idx in order {
            let tr = &state.doc.audio_tracks[idx];
            let mut assigned = None;
            for (r, end_ms) in audio_row_ends.iter_mut().enumerate() {
                if *end_ms <= tr.start_ms + 1.0 {
                    *end_ms = tr.end_ms;
                    assigned = Some(r);
                    break;
                }
            }
            let row = match assigned {
                Some(r) => r,
                None => {
                    if audio_row_ends.len() < 4 {
                        let r = audio_row_ends.len();
                        audio_row_ends.push(tr.end_ms);
                        r
                    } else {
                        let r = audio_row_ends.len() - 1;
                        audio_row_ends[r] = audio_row_ends[r].max(tr.end_ms);
                        r
                    }
                }
            };
            audio_track_rows.push((idx, row));
        }
    }
    let audio_row_count = audio_row_ends.len().max(1);
    let audio_row_gap = 3.0_f32;
    // Inspector selection never changes the dock height or the set of tracks.
    let (chat_w, effective_inspector_w, bottom_h) = state.panel_dimensions(w, h);
    let show_right_inspector = state.mode == EditorWorkspaceMode::Edit;
    let shell = solve_shell_taffy(ShellTaffySpec {
        w,
        h,
        rtl,
        topbar_h: tokens.topbar_h,
        chat_w,
        show_inspector: show_right_inspector,
        inspector_w: effective_inspector_w,
        rail_w: tokens.rail_w,
        bottom_h,
    });
    let topbar = shell.topbar;
    let chat_panel = shell.chat_panel;
    let chat_panel_rect = chat_panel.unwrap_or(RectF {
        x: 0.0,
        y: body_top,
        width: 0.0,
        height: 0.0,
    });
    let chat_resize_handle_rect = if state.chat_open && chat_panel_rect.width > 0.0 {
        let seam = if rtl { chat_panel_rect.x } else { chat_panel_rect.x + chat_panel_rect.width };
        RectF {
            x: seam - crate::panel_resize::GRIP * 0.5,
            y: chat_panel_rect.y,
            width: crate::panel_resize::GRIP,
            height: chat_panel_rect.height,
        }
    } else {
        hidden_rect
    };
    // Left ACP Chat Header (48px high):
    // left active harness pill (clickable to switch harness); right ghost 30×30 icons (Settings, History, New Chat).
    let chat_close_btn = hidden_rect;
    let chat_new_btn = RectF {
        x: chat_panel_rect.x + (chat_panel_rect.width - 40.0).max(0.0),
        y: chat_panel_rect.y + 9.0,
        width: 30.0,
        height: 30.0,
    };
    let chat_history_btn = RectF {
        x: chat_new_btn.x - 34.0,
        y: chat_panel_rect.y + 9.0,
        width: 30.0,
        height: 30.0,
    };
    let chat_settings_btn = RectF {
        x: chat_history_btn.x - 34.0,
        y: chat_panel_rect.y + 9.0,
        width: 30.0,
        height: 30.0,
    };
    let chat_summarize_btn = hidden_rect;
    let chat_harness_pill_rect = if state.chat_open && chat_panel_rect.width > 160.0 {
        let max_pill_w = (chat_settings_btn.x - (chat_panel_rect.x + 12.0) - 8.0).max(60.0);
        RectF {
            x: chat_panel_rect.x + 12.0,
            y: chat_panel_rect.y + 11.0,
            width: max_pill_w.min(188.0),
            height: 26.0,
        }
    } else {
        hidden_rect
    };
    let compact_composer = chat_panel_rect.height < 380.0;
    let composer_h = if compact_composer { 80.0 } else { 98.0 };
    let composer_bottom_pad = if compact_composer { 10.0 } else { 16.0 };
    let composer_top_gap = if compact_composer { 8.0 } else { 12.0 };
    let chat_input_rect = RectF {
        x: chat_panel_rect.x + 14.0,
        y: chat_panel_rect.y + (chat_panel_rect.height - composer_h - composer_bottom_pad).max(0.0),
        width: (chat_panel_rect.width - 28.0).max(0.0),
        height: composer_h,
    };
    let mut chat_controls = Vec::new();
    let mut chat_content_height = 0.0_f32;
    let mut feed_top = chat_panel_rect.y + 52.0;
    let mut dock_top = (chat_input_rect.y - composer_top_gap).max(feed_top);
    let show_wizard = state.acp.should_show_wizard();

    if state.chat_open && chat_panel_rect.width > 120.0 && !show_wizard {
        let px = chat_panel_rect.x + 14.0;
        let pw = (chat_panel_rect.width - 28.0).max(120.0);
        let fr = state.locale.starts_with("fr");
        let chrome = crate::acp_ui::compute_acp_chat_chrome_layout(
            crate::acp_ui::AcpChatChromeInput {
                body_top: feed_top,
                body_bottom: dock_top,
                plan_entry_count: state.acp.active_plan.len(),
                has_permission: !state.acp.pending_permissions.is_empty(),
                auth_banner_has_login: state
                    .acp
                    .auth_banner
                    .as_ref()
                    .map(|b| b.login_command.is_some()),
                has_confirm_revert: state.chat_confirm_revert_idx.is_some(),
            },
        );
        feed_top = chrome.feed_top;
        dock_top = chrome.feed_bottom;

        // 1. Compact Plan Checklist Strip pinned at top of chat body (auto-hides when tight)
        if let Some((plan_y, plan_h)) = chrome.plan_slot {
            let shown_entries: Vec<(String, String)> = state
                .acp
                .active_plan
                .iter()
                .take(4)
                .map(|e| (e.status.clone(), e.content.clone()))
                .collect();
            chat_controls.push(PanelControl {
                id: "chat.plan".into(),
                rect: RectF {
                    x: px,
                    y: plan_y,
                    width: pw,
                    height: plan_h,
                },
                kind: PanelControlKind::SectionHeader,
                label: "Plan".into(),
                value_label: format!("{}", state.acp.active_plan.len()),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::AcpPlanStrip {
                    entries: shown_entries,
                },
                action: InspectorControlAction::None,
            });
        }

        // 2. Pinned footer action bar (Undo AI / Confirm Revert + Switch harness)
        if let Some((by, bar_h)) = chrome.footer_slot {
            if state.chat_confirm_revert_idx.is_some() {
                chat_controls.push(PanelControl {
                    id: "chat.revertConfirm".into(),
                    rect: RectF { x: px, y: by, width: 112.0, height: bar_h },
                    kind: PanelControlKind::ActionButton,
                    label: "Confirm revert".into(),
                    value_label: String::new(),
                    active: true,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DangerOutline,
                    action: InspectorControlAction::ChatConfirmRevert,
                });
                chat_controls.push(PanelControl {
                    id: "chat.revertCancel".into(),
                    rect: RectF { x: px + 118.0, y: by, width: 64.0, height: bar_h },
                    kind: PanelControlKind::PillButton,
                    label: "Cancel".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ChatCancelRevert,
                });
            } else {
                if state.chat_undo_batch_doc.is_some() {
                    chat_controls.push(PanelControl {
                        id: "chat.undoAi".into(),
                        rect: RectF { x: px, y: by, width: 92.0, height: bar_h },
                        kind: PanelControlKind::PillButton,
                        label: if fr { "Annuler IA".into() } else { "Undo AI".into() },
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ChatUndoBatch,
                    });
                }
                let sw_w = 108.0_f32.min((pw - 98.0).max(76.0));
                chat_controls.push(PanelControl {
                    id: "chat.switchHarness".into(),
                    rect: RectF {
                        x: px + pw - sw_w,
                        y: by,
                        width: sw_w,
                        height: bar_h,
                    },
                    kind: PanelControlKind::PillButton,
                    label: if fr {
                        "Changer d’agent".into()
                    } else {
                        "Switch harness".into()
                    },
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::AcpOpenWizard,
                });
            }
        }

        // 3. Pinned Interactive Permission Request Card (Allow / Deny — Priority 1)
        if let (Some(perm), Some((cy_card, card_h))) =
            (state.acp.pending_permissions.first(), chrome.perm_slot)
        {
            let count_tag = if state.acp.pending_permissions.len() > 1 {
                format!("1/{}", state.acp.pending_permissions.len())
            } else {
                String::new()
            };
            chat_controls.push(PanelControl {
                id: "chat.perm.card".into(),
                rect: RectF { x: px, y: cy_card, width: pw, height: card_h },
                kind: PanelControlKind::SectionHeader,
                label: perm.title.clone(),
                value_label: count_tag,
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::AcpPermissionCard {
                    scope: perm.scope,
                    tool_name: perm.tool_name.clone(),
                    description: perm.description.clone().unwrap_or_default(),
                },
                action: InspectorControlAction::None,
            });
            let btn_h = 24.0_f32.min(card_h);
            let btn_y = if card_h >= 94.0 {
                cy_card + card_h - 32.0
            } else {
                (cy_card + card_h - btn_h - 4.0).max(cy_card)
            };
            let bw = ((pw - 26.0) * 0.5).max(60.0);
            chat_controls.push(PanelControl {
                id: "chat.perm.allow".into(),
                rect: RectF { x: px + 10.0, y: btn_y, width: bw, height: btn_h },
                kind: PanelControlKind::ActionButton,
                label: if fr { "Autoriser".into() } else { "Allow".into() },
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::AcpRespondPermission {
                    request_id: perm.request_id.clone(),
                    allow: true,
                },
            });
            chat_controls.push(PanelControl {
                id: "chat.perm.deny".into(),
                rect: RectF { x: px + 16.0 + bw, y: btn_y, width: bw, height: btn_h },
                kind: PanelControlKind::PillButton,
                label: if fr { "Refuser".into() } else { "Deny".into() },
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::DangerOutline,
                action: InspectorControlAction::AcpRespondPermission {
                    request_id: perm.request_id.clone(),
                    allow: false,
                },
            });
        }

        // 4. Pinned Auth / Quota Remediation Banner (Priority 2)
        if let (Some(banner), Some((cy_card, card_h))) =
            (state.acp.auth_banner.as_ref(), chrome.auth_slot)
        {
            let has_login = banner.login_command.is_some();
            let sub = match banner.login_command.as_deref() {
                Some(cmd) => format!("{} · Run: `{cmd}`", banner.message),
                None => banner.message.clone(),
            };
            chat_controls.push(PanelControl {
                id: "chat.auth.card".into(),
                rect: RectF { x: px, y: cy_card, width: pw, height: card_h },
                kind: PanelControlKind::SectionHeader,
                label: banner.title.clone(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::AcpStatusBanner {
                    tone: if banner.is_quota {
                        crate::acp_ui::AcpBannerTone::Warning
                    } else {
                        crate::acp_ui::AcpBannerTone::Error
                    },
                    subtitle: sub,
                },
                action: InspectorControlAction::None,
            });
            chat_controls.push(PanelControl {
                id: "chat.auth.dismiss".into(),
                rect: RectF {
                    x: px + pw - 26.0,
                    y: cy_card + 4.0,
                    width: 22.0,
                    height: 22.0,
                },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GhostButton,
                action: InspectorControlAction::AcpDismissAuthBanner,
            });
            let btn_h = 24.0_f32;
            let row_y = if card_h >= 86.0 {
                cy_card + card_h - 32.0
            } else {
                (cy_card + card_h - btn_h - 4.0).max(cy_card + 24.0)
            };
            let copy_y = if card_h >= 110.0 {
                row_y - 28.0
            } else {
                row_y - 26.0
            };
            if has_login && copy_y >= cy_card + 28.0 {
                let cmd_lbl = banner.login_command.as_deref().unwrap_or("");
                chat_controls.push(PanelControl {
                    id: "chat.auth.copyLogin".into(),
                    rect: RectF {
                        x: px + 10.0,
                        y: copy_y,
                        width: (pw - 20.0).max(80.0),
                        height: 22.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: format!("Copy `{cmd_lbl}`"),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::AcpCopyAuthLoginCommand,
                });
            }
            let wiz_w = 88.0_f32.min((pw - 26.0) * 0.36);
            let fal_w = (pw - 26.0 - wiz_w).max(80.0);
            chat_controls.push(PanelControl {
                id: "chat.auth.switchOpenCodeFal".into(),
                rect: RectF { x: px + 10.0, y: row_y, width: fal_w, height: btn_h },
                kind: PanelControlKind::ActionButton,
                label: if fr {
                    "OpenCode + fal.ai".into()
                } else {
                    "Switch to OpenCode + fal.ai".into()
                },
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::AcpSwitchToOpenCodeFal,
            });
            chat_controls.push(PanelControl {
                id: "chat.auth.openWizard".into(),
                rect: RectF {
                    x: px + 16.0 + fal_w,
                    y: row_y,
                    width: wiz_w,
                    height: btn_h,
                },
                kind: PanelControlKind::PillButton,
                label: if fr { "Assistant".into() } else { "Open Wizard".into() },
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::AcpOpenWizard,
            });
        }
    }

    let chat_messages_rect = RectF {
        x: chat_panel_rect.x + 14.0,
        y: feed_top,
        width: (chat_panel_rect.width - 28.0).max(0.0),
        height: (dock_top - feed_top).max(0.0),
    };

    if state.chat_open && chat_panel_rect.width > 120.0 {
        if show_wizard {
            // Inline ACP Harness Setup Wizard (scrollable inside chat_messages_rect)
            let wiz_w = (chat_messages_rect.width - 8.0).max(120.0);
            let mut raw_wiz = Vec::new();
            let end_y = crate::dialogs_layout::layout_acp_harness_panel(
                state,
                &mut raw_wiz,
                "chat.wiz",
                chat_messages_rect.x,
                chat_messages_rect.y + 4.0,
                wiz_w,
                true,
            );
            chat_content_height = (end_y - chat_messages_rect.y + 8.0).max(0.0);
            let effective_scroll = state
                .chat_scroll_y
                .clamp(0.0, (chat_content_height - chat_messages_rect.height).max(0.0));
            for mut ctrl in raw_wiz {
                ctrl.rect.y -= effective_scroll;
                chat_controls.push(ctrl);
            }
        } else {
            // Active ACP Chat Feed controls (Thought toggles, Tool Call cards, Copy, Revert)
            let msg_w = (chat_messages_rect.width - 10.0).max(120.0);
            let (rows, total_h) = crate::acp_ui::compute_acp_chat_item_metrics(
                &state.acp.items,
                &state.chat_checkpoints,
                msg_w,
            );
            chat_content_height = total_h;
            let effective_chat_scroll = state
                .chat_scroll_y
                .clamp(0.0, (chat_content_height - chat_messages_rect.height).max(0.0));
            let fr = state.locale.starts_with("fr");
            for row in rows {
                if chat_messages_rect.height <= 4.0 {
                    break;
                }
                let screen_y = chat_messages_rect.y + row.y - effective_chat_scroll;
                if screen_y + row.height < chat_messages_rect.y - 2.0
                    || screen_y > chat_messages_rect.y + chat_messages_rect.height + 2.0
                {
                    continue;
                }
                if let Some(crate::acp_ui::AcpChatItem::AssistantTurn {
                    thought_expanded,
                    tool_calls,
                    ..
                }) = state.acp.items.get(row.item_idx)
                {
                    if let Some(th_off) = row.thought_header_offset {
                        chat_controls.push(PanelControl {
                            id: format!("chat.thought.{}", row.item_idx),
                            rect: RectF {
                                x: chat_messages_rect.x + 8.0,
                                y: screen_y + th_off,
                                width: (msg_w - 16.0).max(80.0),
                                height: 22.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: if fr {
                                "Réflexion".into()
                            } else {
                                "Thinking".into()
                            },
                            value_label: String::new(),
                            active: *thought_expanded,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::AcpThoughtToggle {
                                expanded: *thought_expanded,
                            },
                            action: InspectorControlAction::AcpToggleThought(row.item_idx),
                        });
                    }
                    for (t_idx, (tc, &(tc_off, tc_h))) in
                        tool_calls.iter().zip(row.tool_offsets.iter()).enumerate()
                    {
                        let summary = tc
                            .result_summary
                            .as_deref()
                            .or(tc.args_summary.as_deref())
                            .unwrap_or("")
                            .to_string();
                        chat_controls.push(PanelControl {
                            id: format!("chat.tool.{}.{}", row.item_idx, t_idx),
                            rect: RectF {
                                x: chat_messages_rect.x + 8.0,
                                y: screen_y + tc_off,
                                width: (msg_w - 16.0).max(80.0),
                                height: tc_h,
                            },
                            kind: PanelControlKind::SectionHeader,
                            label: tc.title.clone(),
                            value_label: tc.status.label(fr).to_string(),
                            active: tc.status == crate::acp_ui::AcpToolCallStatus::Running,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::AcpToolCard {
                                status: tc.status,
                                scope: tc.scope,
                                summary,
                            },
                            action: InspectorControlAction::None,
                        });
                    }
                }
                if row.has_copy {
                    chat_controls.push(PanelControl {
                        id: format!("chat.copy.{}", row.item_idx),
                        rect: RectF {
                            x: chat_messages_rect.x + 8.0,
                            y: screen_y + row.height - 20.0,
                            width: 48.0,
                            height: 18.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: "Copy".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ChatCopyMessage(row.item_idx),
                    });
                }
                if row.has_revert {
                    chat_controls.push(PanelControl {
                        id: format!("chat.revert.{}", row.item_idx),
                        rect: RectF {
                            x: chat_messages_rect.x + msg_w - 72.0,
                            y: screen_y + row.height - 20.0,
                            width: 66.0,
                            height: 18.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: "↩ Revert".into(),
                        value_label: String::new(),
                        active: state.chat_confirm_revert_idx == Some(row.item_idx),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ChatRevertCheckpoint(row.item_idx),
                    });
                }
            }
        }
    }

    let chat_send_btn = RectF {
        x: chat_input_rect.x + (chat_input_rect.width - 42.0).max(0.0),
        y: chat_input_rect.y + chat_input_rect.height - 40.0,
        width: 32.0,
        height: 32.0,
    };
    let has_modes = !show_wizard && !state.acp.available_modes.is_empty();
    let (chat_model_pill_rect, chat_mode_pill_rect) =
        if state.chat_open && chat_input_rect.width > 120.0 {
            let avail = (chat_input_rect.width - 62.0).max(80.0);
            let py = chat_input_rect.y + chat_input_rect.height - 34.0;
            if has_modes && avail >= 156.0 {
                let mode_w = (avail * 0.36).clamp(64.0, 96.0);
                let model_w = (avail - mode_w - 6.0).clamp(72.0, 160.0);
                (
                    RectF {
                        x: chat_input_rect.x + 8.0,
                        y: py,
                        width: model_w,
                        height: 24.0,
                    },
                    RectF {
                        x: chat_input_rect.x + 8.0 + model_w + 6.0,
                        y: py,
                        width: mode_w,
                        height: 24.0,
                    },
                )
            } else {
                (
                    RectF {
                        x: chat_input_rect.x + 8.0,
                        y: py,
                        width: avail.clamp(80.0, 196.0),
                        height: 24.0,
                    },
                    hidden_rect,
                )
            }
        } else {
            (hidden_rect, hidden_rect)
        };
    let rail = shell.rail;
    let mut inspector = shell.inspector;
    let stage = shell.stage;
    let timeline_dock = shell.timeline_dock;
    let _body_h = stage.height;

    // Floating vertical rail buttons (5 facets + edit clip, evenly spaced 6x38px inside 52x260 rail)
    let rail_btn_w = 38.0_f32;
    let rail_btn_x = rail.x + (rail.width - rail_btn_w) * 0.5;
    let rail_step = if rail.height < 252.0 {
        ((rail.height - 12.0) / 6.0).max(28.0)
    } else {
        42.0
    };
    let rail_btn_h = (rail_step - 4.0).clamp(24.0, 38.0);
    let inspector_facet_btns: Vec<(InspectorFacet, RectF)> = if show_right_inspector {
        ALL_INSPECTOR_FACETS
            .iter()
            .copied()
            .filter(|f| *f != InspectorFacet::Cursor || state.has_recorded_cursor_data)
            .enumerate()
            .map(|(i, facet)| {
                (
                    facet,
                    RectF {
                        x: rail_btn_x,
                        y: rail.y + 6.0 + (i as f32) * rail_step,
                        width: rail_btn_w,
                        height: rail_btn_h,
                    },
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    let rail_edit_clip_btn = RectF {
        x: rail_btn_x,
        y: rail.y + 6.0 + (inspector_facet_btns.len() as f32) * rail_step,
        width: rail_btn_w,
        height: rail_btn_h,
    };
    let insp_header_h = 52.0_f32;
    let is_selection_pane = state.mode == EditorWorkspaceMode::Edit
        && state.selection_pane();
    let is_captions_pane = state.mode == EditorWorkspaceMode::Edit
        && state.selected_id.is_none()
        && state.facet == InspectorFacet::Transcript
        && state.transcript_subtab == TranscriptSubtab::Captions;
    let is_transcript_pane = state.mode == EditorWorkspaceMode::Edit
        && !is_selection_pane
        && state.facet == InspectorFacet::Transcript
        && state.transcript_subtab == TranscriptSubtab::Transcript;
    let inspector_collapse_btn = if is_selection_pane {
        hidden_rect
    } else {
        let right_off = if is_transcript_pane { 36.0 } else { 39.0 };
        RectF {
            x: inspector.x + (inspector.width - right_off).max(0.0),
            y: inspector.y + 16.0,
            width: 26.0,
            height: 26.0,
        }
    };
    let inspector_help_btn = if is_captions_pane || is_selection_pane {
        hidden_rect
    } else {
        let right_off = if is_transcript_pane { 66.0 } else { 76.0 };
        RectF {
            x: inspector.x + (inspector.width - right_off).max(0.0),
            y: inspector.y + 16.0,
            width: 26.0,
            height: 26.0,
        }
    };
    let inspector_settings_btn = if show_right_inspector
        && effective_inspector_w > 0.0
        && is_transcript_pane
    {
        Some(RectF {
            x: inspector.x + (inspector.width - 96.0).max(0.0),
            y: inspector.y + 16.0,
            width: 26.0,
            height: 26.0,
        })
    } else {
        None
    };
    let inspector_header_action_btn = if show_right_inspector && effective_inspector_w > 0.0 {
        if is_selection_pane {
            Some(RectF {
                x: inspector.x + (inspector.width - 39.0).max(0.0),
                y: inspector.y + 16.0,
                width: 26.0,
                height: 26.0,
            })
        } else if is_transcript_pane {
            let width = if inspector.width < 333. { 30. } else if state.locale.starts_with("fr") { 110. } else { 88. };
            Some(RectF {
                x: inspector.x + (inspector.width - 102.0 - width).max(0.0),
                y: inspector.y + 14.0,
                width,
                height: 30.0,
            })
        } else if is_captions_pane {
            Some(RectF {
                x: inspector.x + (inspector.width - 76.0).max(0.0),
                y: inspector.y + 16.0,
                width: 26.0,
                height: 26.0,
            })
        } else {
            None
        }
    } else {
        None
    };
    let mut inspector_body_rect = RectF {
        x: inspector.x,
        y: inspector.y + insp_header_h,
        width: inspector.width,
        height: (inspector.height - insp_header_h - 10.0).max(0.0),
    };

    // Stage preview viewport (respects selected aspect ratio including exact Auto dimensions!)
    let (ar_w, ar_h) = if state.aspect_ratio.eq_ignore_ascii_case("auto") {
        (state.resolved_auto_aspect_ratio(), 1.0_f32)
    } else {
        match state.aspect_ratio.as_str() {
            "9:16" => (9.0_f32, 16.0),
            "1:1" => (1.0, 1.0),
            "4:3" => (4.0, 3.0),
            "4:5" => (4.0, 5.0),
            "16:10" => (16.0, 10.0),
            "10:16" => (10.0, 16.0),
            "16:9" => (16.0, 9.0),
            other => {
                if let Some((a, b)) = other.split_once(':') {
                    if let (Ok(aw), Ok(ah)) = (a.parse::<f32>(), b.parse::<f32>()) {
                        if aw > 0.0 && ah > 0.0 {
                            (aw, ah)
                        } else {
                            (16.0, 9.0)
                        }
                    } else {
                        (16.0, 9.0)
                    }
                } else {
                    (16.0, 9.0)
                }
            }
        }
    };
    let rel_vp = compute_preview_viewport(stage.width, stage.height, ar_w * 100.0, ar_h * 100.0, 17.0);
    let viewport = ViewportRect {
        x: (stage.x + rel_vp.x).floor(),
        y: (stage.y + rel_vp.y).round(),
        width: rel_vp.width.round(),
        height: rel_vp.height.round(),
        scale: rel_vp.scale,
    };
    let overlays = project_editor_overlays(state, viewport);

    // ── Inspector Body Controls (real scrollable widgets!) ──────────────────
    let (inspector_controls, inspector_content_height) =
        if show_right_inspector && effective_inspector_w > 0.0 {
            crate::inspector_layout::build_inspector_controls(state, inspector, inspector_body_rect)
        } else {
            (Vec::new(), 0.0)
        };
    if show_right_inspector && effective_inspector_w > 0.0 && inspector_content_height > 0.0 {
        let natural_h = insp_header_h + inspector_content_height + 10.0;
        if natural_h < inspector.height {
            inspector.height = natural_h.max(160.0_f32.min(inspector.height));
            inspector_body_rect.height = (inspector.height - insp_header_h - 10.0).max(0.0);
        }
    }

    // ── Media Stage Controls (exact v2.5.0 MediaStage.tsx 900px centered layout + F10-1 Detail Drawer) ─
    let media_selected_asset = if state.mode == EditorWorkspaceMode::Media {
        state
            .media_selected_asset_id
            .as_deref()
            .and_then(|id| state.doc.assets.iter().find(|a| a.id == id))
    } else {
        None
    };
    let detail_reserve_w = if media_selected_asset.is_some() && stage.width >= 760.0 {
        312.0_f32
    } else {
        0.0
    };
    let media_stage_avail_w = (stage.width - detail_reserve_w).max(360.0);
    let media_panel_w = (media_stage_avail_w - 80.0).clamp(320.0, 900.0);
    let media_panel_x = stage.x + (media_stage_avail_w - media_panel_w) * 0.5;
    let media_regen_w = 132.0_f32;
    let media_lang_w = 104.0_f32;
    let media_tools_reserve = if media_panel_w >= 540.0 {
        media_regen_w + media_lang_w + 16.0
    } else {
        0.0
    };
    let media_search_rect = RectF {
        x: media_panel_x + 28.0,
        y: stage.y + 34.0,
        width: (media_panel_w - 28.0 - media_tools_reserve).max(160.0),
        height: 40.0,
    };
    let media_stt_lang_btn = if media_tools_reserve > 0.0 {
        RectF {
            x: media_search_rect.x + media_search_rect.width + 8.0,
            y: stage.y + 37.0,
            width: media_lang_w,
            height: 34.0,
        }
    } else {
        hidden_rect
    };
    let media_regen_btn = if media_tools_reserve > 0.0 {
        RectF {
            x: media_stt_lang_btn.x + media_stt_lang_btn.width + 8.0,
            y: stage.y + 37.0,
            width: media_regen_w,
            height: 34.0,
        }
    } else {
        hidden_rect
    };
    let mut media_cards = Vec::new();
    let card_gap = 18.0_f32;
    let cols = if media_panel_w >= 640.0 { 3 } else { 2 };
    let card_w = ((media_panel_w - card_gap * (cols as f32 - 1.0)) / (cols as f32)).max(160.0);
    let card_h = 141.0_f32;
    let media_q = state.media_search_query.trim().to_ascii_lowercase();
    for (idx, asset) in state
        .doc
        .assets
        .iter()
        .filter(|a| {
            a.kind != AssetKind::Audio
                && (media_q.is_empty()
                    || a.label.to_ascii_lowercase().contains(&media_q)
                    || a.original_path.to_ascii_lowercase().contains(&media_q))
        })
        .enumerate()
    {
        let col = idx % cols;
        let row = idx / cols;
        let cx = media_panel_x + (col as f32) * (card_w + card_gap);
        let cy = media_search_rect.y + 57.0 + (row as f32) * (card_h + card_gap);
        media_cards.push((
            asset.id.clone(),
            asset.label.clone(),
            RectF {
                x: cx,
                y: cy,
                width: card_w,
                height: card_h,
            },
        ));
    }
    let rows_used = if media_cards.is_empty() {
        0
    } else {
        ((media_cards.len() - 1) / cols) + 1
    };
    let cards_bottom = if rows_used == 0 && !media_q.is_empty() {
        media_search_rect.y + 100.0
    } else if rows_used == 0 {
        media_search_rect.y + 62.0
    } else {
        media_search_rect.y + 57.0 + (rows_used as f32) * card_h + ((rows_used - 1) as f32) * card_gap
    };
    let mut media_import_btn = RectF {
        x: media_panel_x,
        y: cards_bottom + 52.0,
        width: media_panel_w,
        height: 44.0,
    };
    let mut media_vocab_rect =
        if detail_reserve_w == 0.0 && (state.media_selected_asset_id.is_some() || !state.stt_vocabulary.is_empty()) {
            RectF {
                x: media_panel_x,
                y: media_import_btn.y + media_import_btn.height + 12.0,
                width: media_panel_w,
                height: 34.0,
            }
        } else {
            hidden_rect
        };
    let grid_top = media_search_rect.y + media_search_rect.height + 8.0;
    let media_grid = crate::media_grid::MediaGrid::new(
        RectF {
            x: stage.x,
            y: grid_top,
            width: media_stage_avail_w,
            height: (timeline_dock.y - grid_top - 8.0).max(0.0),
        },
        (media_import_btn.y + media_import_btn.height)
            .max(media_vocab_rect.y + media_vocab_rect.height),
        media_panel_x + media_panel_w,
        state.media_scroll_y,
    );
    if media_grid.offset > 0.0 {
        for (_, _, card) in &mut media_cards {
            card.y -= media_grid.offset;
        }
        media_import_btn.y -= media_grid.offset;
        if media_vocab_rect.width > 0.0 {
            media_vocab_rect.y -= media_grid.offset;
        }
    }
    let (
        media_detail_panel,
        media_detail_controls,
        media_detail_transcript_rect,
        media_detail_transcript_content_h,
        media_detail_transcript_scroll_y,
    ) = if let Some(asset) = media_selected_asset {
        let dp_w = 296.0_f32.min((stage.width - 40.0).max(240.0));
        let dp_x = stage.x + stage.width - dp_w - 16.0;
        let dp_pad = if stage.height < 360.0 { 10.0 } else { 20.0 };
        let dp_y = stage.y + dp_pad;
        let dp_h = (stage.height - dp_pad * 2.0).max(160.0_f32.min((stage.height - 16.0).max(80.0)));
        let dp = RectF { x: dp_x, y: dp_y, width: dp_w, height: dp_h };
        let in_timeline = state.doc.timeline.clips.iter().any(|c| c.asset_id == asset.id);
        let mut dctrls = Vec::new();
        dctrls.push(PanelControl {
            id: "media.detail.close".into(),
            rect: RectF { x: dp.x + dp.width - 36.0, y: dp.y + 12.0, width: 26.0, height: 26.0 },
            kind: PanelControlKind::PillButton,
            label: "×".into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::MediaCloseDetail,
        });
        let btn_w = dp.width - 28.0;
        let mut dy = dp.y + 168.0;
        dctrls.push(PanelControl {
            id: "media.detail.add".into(),
            rect: RectF { x: dp.x + 14.0, y: dy, width: btn_w, height: 32.0 },
            kind: PanelControlKind::ActionButton,
            label: format!("+ {}", state.tr_bi("editor.mediaStage.addToTimeline", "Add to timeline", "Ajouter à la timeline")),
            value_label: String::new(),
            active: true,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::MediaAddToTimeline(asset.id.clone()),
        });
        dy += 38.0;
        let hw = (btn_w - 8.0) * 0.5;
        dctrls.push(PanelControl {
            id: "media.detail.reveal".into(),
            rect: RectF { x: dp.x + 14.0, y: dy, width: hw, height: 28.0 },
            kind: PanelControlKind::PillButton,
            label: state.tr_bi("editor.mediaStage.reveal", "Reveal", "Localiser").into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::MediaRevealAsset(asset.id.clone()),
        });
        dctrls.push(PanelControl {
            id: "media.detail.delete".into(),
            rect: RectF { x: dp.x + 22.0 + hw, y: dy, width: hw, height: 28.0 },
            kind: PanelControlKind::PillButton,
            label: if in_timeline {
                state.tr_bi("editor.mediaStage.inTimeline", "In timeline", "Déjà utilisé")
            } else {
                state.tr_bi("common.actions.delete", "Delete", "Supprimer")
            }.into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: if in_timeline {
                ControlVisual::Default
            } else {
                ControlVisual::DangerOutline
            },
            action: if in_timeline {
                InspectorControlAction::None
            } else {
                InspectorControlAction::MediaDeleteAsset(asset.id.clone())
            },
        });
        dy += 44.0;
        dctrls.push(PanelControl {
            id: "media.detail.vocab".into(),
            rect: RectF { x: dp.x + 14.0, y: dy, width: btn_w, height: 30.0 },
            kind: PanelControlKind::TextInput,
            label: state.tr_bi("editor.mediaStage.namesAndTerms", "Names and terms", "Noms et termes").into(),
            value_label: if state.stt_vocabulary.is_empty() {
                state.tr_bi("editor.mediaStage.termsExample", "e.g. OpenScreen", "Ex. OpenScreen").into()
            } else {
                state.stt_vocabulary.clone()
            },
            active: state.focused_input == Some(InputFocusTarget::SttVocabulary),
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::FocusSettingsField(InputFocusTarget::SttVocabulary),
        });
        dy += 38.0;
        let lang_w = 84.0_f32.min(btn_w * 0.36);
        let regen_w = (btn_w - lang_w - 6.0).max(80.0);
        let lang_lbl = if state.media_transcript_lang.eq_ignore_ascii_case("auto") {
            state.tr_bi("common.auto", "Auto", "Auto").to_string()
        } else {
            state.media_transcript_lang.to_ascii_uppercase()
        };
        dctrls.push(PanelControl {
            id: "media.detail.regenLang".into(),
            rect: RectF { x: dp.x + 14.0, y: dy, width: lang_w, height: 30.0 },
            kind: PanelControlKind::PillButton,
            label: lang_lbl,
            value_label: "▾".into(),
            active: state
                .open_dropdown
                .as_ref()
                .is_some_and(|d| d.kind == DropdownKind::MediaTranscriptLang),
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::OpenDropdown(DropdownKind::MediaTranscriptLang),
        });
        dctrls.push(PanelControl {
            id: "media.detail.regen".into(),
            rect: RectF { x: dp.x + 14.0 + lang_w + 6.0, y: dy, width: regen_w, height: 30.0 },
            kind: PanelControlKind::PillButton,
            label: if state.narration.generating() {
                if state.locale.starts_with("fr") { "Génération en cours".into() } else { "Generating media…".into() }
            } else if state.stt_phase == SttPhase::Transcribing {
                state.tr_bi("editor.mediaStage.transcribing", "Transcribing…", "Transcription en cours").into()
            } else {
                state.tr_bi("editor.mediaStage.regenerate", "Regenerate", "Régénérer").into()
            },
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: if state.narration.generating() { InspectorControlAction::None } else { InspectorControlAction::TranscribeActiveClip },
        });
        dy += 40.0;
        let bottom_reserve = if state.stt_phase != SttPhase::Idle { 42.0 } else { 14.0 };
        let preview_y = dy + 20.0;
        let avail_h = dp.y + dp.height - bottom_reserve - preview_y;
        let (tr_rect, tr_content_h, tr_scroll_y) = if avail_h >= 44.0 {
            let r = RectF {
                x: dp.x + 14.0,
                y: preview_y,
                width: btn_w,
                height: avail_h,
            };
            let max_chars = (((r.width - 24.0) / 6.6).floor() as usize).max(16);
            let lines = state.media_detail_transcript_lines(&asset.id, max_chars);
            let content_h = (lines.len() as f32 * 17.5 + 16.0).max(r.height);
            let max_scroll = (content_h - r.height).max(0.0);
            let scroll = state.media_detail_transcript_scroll_y.clamp(0.0, max_scroll);
            (Some(r), content_h, scroll)
        } else {
            (None, 0.0, 0.0)
        };
        (Some(dp), dctrls, tr_rect, tr_content_h, tr_scroll_y)
    } else {
        (None, Vec::new(), None, 0.0, 0.0)
    };

    // ── Rec Stage Controls (exact v2.5.0 RecStage.tsx 08_mode_record.png + T-001) ─
    let rec_card_w = 360.0_f32.min((stage.width * 0.42).max(260.0));
    let rec_card_top_pad = if stage.height < 560.0 { 12.0 } else { 25.0 };
    let rec_footer_gap = if stage.height < 560.0 { 10.0 } else { 15.0 };
    let rec_max_h = (stage.height - rec_card_top_pad - rec_footer_gap - 64.0).max(220.0);
    let rec_card_h = (stage.height - 143.0).clamp(rec_max_h.min(480.0), rec_max_h.min(700.0));
    let rec_settings_card = RectF {
        x: if rtl {
            stage.x + 30.0
        } else {
            stage.x + stage.width - rec_card_w - 30.0
        },
        y: stage.y + rec_card_top_pad,
        width: rec_card_w,
        height: rec_card_h,
    };
    let rec_left_area_w = (stage.width - rec_card_w - 30.0).max(240.0);
    let rec_pv_w = (rec_left_area_w - 40.0).clamp(240.0, 720.0);
    let rec_pv_h = (rec_pv_w * 9.0 / 16.0).min((rec_card_h - 40.0).max(160.0));
    let rec_preview_rect = RectF {
        x: if rtl {
            rec_settings_card.x + rec_settings_card.width + (rec_left_area_w - rec_pv_w) * 0.5
        } else {
            stage.x + (rec_left_area_w - rec_pv_w) * 0.5
        },
        y: rec_settings_card.y + (rec_card_h - rec_pv_h) * 0.5,
        width: rec_pv_w,
        height: rec_pv_h,
    };
    let rec_source_pill = RectF {
        x: rec_preview_rect.x + 14.0,
        y: rec_preview_rect.y + 14.0,
        width: 188.0_f32.min((rec_pv_w - 28.0).max(140.0)),
        height: 30.0,
    };
    // Keep the 2.5 minimum sizes, including room for the recording dot.
    // Drawing, hit testing and accessibility consume these same rectangles.
    let cancel_w = (button_label_width(state.tr("editor.rec.cancel", "Cancel")) + 24.).max(82.);
    let start_w = (button_label_width(state.tr("editor.rec.startRecording", "Start recording")) + 40.).max(176.);
    let rec_footer_x = stage.x + (stage.width - cancel_w - 10. - start_w) * 0.5;
    let rec_footer_y = (rec_settings_card.y + rec_settings_card.height + rec_footer_gap)
        .min((stage.y + stage.height - 58.0).max(rec_settings_card.y + rec_settings_card.height + 6.0));
    let rec_cancel_btn = RectF {
        x: rec_footer_x,
        y: rec_footer_y + 4.0,
        width: cancel_w,
        height: 44.0,
    };
    let rec_new_recording_btn = RectF {
        x: rec_footer_x + cancel_w + 10.,
        y: rec_footer_y,
        width: start_w,
        height: 52.0,
    };
    // T-001 additive `Add to current project` button cleanly housed inside bottom of settings card
    let rec_add_to_project_btn = RectF {
        x: rec_settings_card.x + 18.0,
        y: rec_settings_card.y + rec_settings_card.height - 48.0,
        width: (rec_settings_card.width - 36.0).max(140.0),
        height: 34.0,
    };

    // ── Bottom V4Timeline Dock (exact v2.5.0 proportions: 48px toolbar, 41px ruler, bottom-anchored tracks) ─
    let timeline_toolbar_rect = RectF {
        x: 0.0,
        y: timeline_dock.y,
        width: w,
        height: if bottom_h > 0.0 { 48.0 } else { 0.0 },
    };

    // Left timeline tool strip (AutoEnhance | AddTrim, SplitClip, AddAnnotation, AddAudio, AddSpeed, AddZoom, AutoFocusAll, ChangeLayout | ClearTimeline)
    let mut timeline_tools = Vec::new();
    let mut tools_end_extent = 16.0_f32;
    if state.mode == EditorWorkspaceMode::Edit && bottom_h > 0.0 {
        let mut tools = vec![
            TimelineToolKind::AutoEnhance,
            TimelineToolKind::AddTrim,
            TimelineToolKind::SplitClip,
            TimelineToolKind::AddAnnotation,
            TimelineToolKind::AddAudio,
            TimelineToolKind::AddSpeed,
            TimelineToolKind::AddZoom,
            TimelineToolKind::AutoFocusAll,
            TimelineToolKind::ChangeLayout,
        ];
        if state.has_clearable_timeline_regions() {
            tools.push(TimelineToolKind::ClearTimeline);
        }
        let compact_tl = w < 1120.0;
        let btn_sz = if compact_tl { 30.0_f32 } else { 32.0_f32 };
        let start_x = if compact_tl { 12.0_f32 } else { 16.0_f32 };
        let group_start = if compact_tl { 50.0_f32 } else { 64.0_f32 };
        let step_x = if compact_tl { 32.0_f32 } else { 36.0_f32 };
        let clear_gap = if compact_tl { 10.0_f32 } else { 14.0_f32 };
        let btn_y = timeline_dock.y + (48.0 - btn_sz) * 0.5;
        for (i, kind) in tools.iter().enumerate() {
            let offset_x = if i == 0 {
                start_x
            } else if *kind == TimelineToolKind::ClearTimeline {
                group_start + ((i - 2) as f32) * step_x + btn_sz + clear_gap
            } else {
                group_start + ((i - 1) as f32) * step_x
            };
            tools_end_extent = tools_end_extent.max(offset_x + btn_sz);
            let tx = if rtl { w - btn_sz - offset_x } else { offset_x };
            timeline_tools.push((
                *kind,
                RectF {
                    x: tx,
                    y: btn_y,
                    width: btn_sz,
                    height: btn_sz,
                },
            ));
        }
    }

    // Right-side timeline zoom controls (`-` | `1.0×` | `+`)
    let (timeline_zoom_out_btn, timeline_zoom_fit_btn, timeline_zoom_in_btn, zoom_cluster_edge) =
        if state.mode == EditorWorkspaceMode::Edit && bottom_h > 0.0 {
            let zy = timeline_dock.y + 11.0;
            let zh = 26.0;
            let btn_w = 26.0;
            let fit_w = 44.0;
            let gap = 4.0;
            if rtl {
                let x_out = 16.0;
                let x_fit = x_out + btn_w + gap;
                let x_in = x_fit + fit_w + gap;
                (
                    RectF { x: x_out, y: zy, width: btn_w, height: zh },
                    RectF { x: x_fit, y: zy, width: fit_w, height: zh },
                    RectF { x: x_in, y: zy, width: btn_w, height: zh },
                    x_in + btn_w,
                )
            } else {
                let x_in = w - 16.0 - btn_w;
                let x_fit = x_in - gap - fit_w;
                let x_out = x_fit - gap - btn_w;
                (
                    RectF { x: x_out, y: zy, width: btn_w, height: zh },
                    RectF { x: x_fit, y: zy, width: fit_w, height: zh },
                    RectF { x: x_in, y: zy, width: btn_w, height: zh },
                    x_out,
                )
            }
        } else {
            (hidden_rect, hidden_rect, hidden_rect, if rtl { 16.0 } else { w - 16.0 })
        };

    // Center transport cluster (34px white circular Play/Pause + clickable tabular timecode + Output pill)
    let transport_cluster_w = 216.0_f32; // 34px play + 12px gap + 170px timecode/badge
    let ideal_play_x = w * 0.5 - 88.0;
    let (min_play_x, max_play_x) = if rtl {
        (
            zoom_cluster_edge + 10.0,
            (w - tools_end_extent - 10.0 - transport_cluster_w).max(zoom_cluster_edge + 10.0),
        )
    } else {
        (
            tools_end_extent + 10.0,
            (zoom_cluster_edge - 10.0 - transport_cluster_w).max(tools_end_extent + 10.0),
        )
    };
    let play_x = if ideal_play_x >= min_play_x && ideal_play_x <= max_play_x {
        ideal_play_x
    } else {
        safe_clamp_pos(ideal_play_x, min_play_x, max_play_x)
    };
    let transport_play_btn = RectF {
        x: play_x,
        y: timeline_dock.y + 7.5,
        width: 34.0,
        height: 34.0,
    };
    let transport_timecode_rect = RectF {
        x: play_x + 46.0,
        y: timeline_dock.y + 10.0,
        width: 170.0,
        height: 28.0,
    };

    let track_x = if state.mode == EditorWorkspaceMode::Media {
        20.0_f32
    } else {
        21.0_f32
    };
    let track_w = (w - track_x * 2.0).max(120.0);
    let scrub_track = RectF {
        x: track_x,
        y: if state.mode == EditorWorkspaceMode::Media {
            timeline_dock.y + 52.0
        } else {
            timeline_dock.y + 49.0
        },
        width: track_w,
        height: 41.0,
    };

    let total_dur = raw_timeline_duration_sec(&state.doc).max(1.0);
    let vis_span = (total_dur / (state.timeline_zoom.max(1.0) as f64)).max(0.25);
    let max_scroll_s = (total_dur - vis_span).max(0.0);
    let scroll_s = (state.timeline_scroll_x as f64).clamp(0.0, max_scroll_s);
    let playhead_x = compute_playhead_x(state, scrub_track, false);

    // Bottom-anchored lanes matching V4Timeline.tsx flex-direction: column-reverse.
    let dock_bottom = timeline_dock.y + timeline_dock.height;
    let nav_band_h = 36.0_f32; // 14px nav thumb + 8px bottom + 14px top gap
    let tracks_y = scrub_track.y + scrub_track.height;
    let editing = state.mode == EditorWorkspaceMode::Edit;
    let track_viewport_h = (dock_bottom - tracks_y - if editing { 28.0 } else { 0.0 }).max(0.0);
    let annotations = pill_ops::annotation_rows(&state.doc.annotations);
    let extra_rows = annotations.iter().map(|(row, _)| *row).max().unwrap_or(0);
    let has_shader_ranges = state
        .doc
        .shader_effect_ranges
        .as_ref()
        .is_some_and(|rs| !rs.is_empty());
    let normal_audio_row_h = if audio_row_count == 1 { 36.0 } else { 28.0 };
    let normal_audio_h = audio_row_count as f32 * (normal_audio_row_h + audio_row_gap) - audio_row_gap;
    let normal_stack_h = 82.0
        + 6.0
        + normal_audio_h
        + if show_layout_lane { 28.0 + 5.0 } else { 0.0 }
        + (4 + extra_rows + usize::from(has_shader_ranges)) as f32 * (24.0 + 5.0);
    let compact_lanes = timeline_dock.height < 320.0
        || (editing && normal_stack_h > track_viewport_h - 4.0);
    let clip_h = if state.mode == EditorWorkspaceMode::Media {
        65.0_f32.min((timeline_dock.height - 96.0).max(40.0))
    } else if compact_lanes {
        62.0
    } else {
        82.0
    };
    let effect_h = if compact_lanes { 20.0 } else { 24.0 };
    let lane_gap = if compact_lanes { 3.0 } else { 5.0 };
    let audio_row_h = match (compact_lanes, audio_row_count) {
        (true, 1) => 26.0,
        (true, _) => 22.0,
        (false, 1) => 36.0,
        (false, _) => 28.0,
    };
    let layout_lane_h = if compact_lanes { 24.0 } else { 28.0 };
    let lane_clip_rect = if state.mode == EditorWorkspaceMode::Media {
        RectF {
            x: track_x,
            y: (dock_bottom - 9.0 - clip_h).max(scrub_track.y + scrub_track.height + 6.0),
            width: track_w,
            height: clip_h,
        }
    } else {
        RectF {
            x: track_x,
            y: dock_bottom - nav_band_h - clip_h - 1.0,
            width: track_w,
            height: clip_h,
        }
    };
    let lane_audio_h = audio_row_count as f32 * (audio_row_h + audio_row_gap) - audio_row_gap;

    let lane_audio_rect = RectF {
        x: track_x,
        y: lane_clip_rect.y - 6.0 - lane_audio_h,
        width: track_w,
        height: lane_audio_h,
    };
    let (lane_layout_rect, above_layout_y) = if show_layout_lane {
        let lr = RectF {
            x: track_x,
            y: lane_audio_rect.y - lane_gap - layout_lane_h,
            width: track_w,
            height: layout_lane_h,
        };
        (Some(lr), lr.y)
    } else {
        (None, lane_audio_rect.y)
    };
    let mut top = above_layout_y;
    let mut effect_lane = || {
        top -= lane_gap + effect_h;
        RectF { x: track_x, y: top, width: track_w, height: effect_h }
    };
    let lane_zoom_rect = effect_lane();
    let lane_trim_rect = effect_lane();
    let lane_speed_rect = effect_lane();
    let lane_shader_rect = has_shader_ranges.then(&mut effect_lane);
    let annotation_step = effect_h + lane_gap;
    let mut lane_ann_rect = effect_lane();
    lane_ann_rect.y -= extra_rows as f32 * annotation_step;
    lane_ann_rect.height += extra_rows as f32 * annotation_step;

    // Scroll only the track stack. The ruler, toolbar and navigator stay pinned.
    // In a column-reverse timeline, zero is the bottom (footage) edge.
    let track_viewport = RectF {
        x: 0.0,
        y: tracks_y,
        width: w,
        height: track_viewport_h,
    };
    let max_track_scroll = if editing { (tracks_y + 3.0 - lane_ann_rect.y).max(0.0) } else { 0.0 };
    let offset = state.timeline_scroll_y.clamp(0.0, max_track_scroll);
    let shifted = |r: RectF| RectF { y: r.y + offset, ..r };
    let lane_clip_rect = shifted(lane_clip_rect);
    let lane_audio_rect = shifted(lane_audio_rect);
    let lane_layout_rect = lane_layout_rect.map(shifted);
    let lane_zoom_rect = shifted(lane_zoom_rect);
    let lane_trim_rect = shifted(lane_trim_rect);
    let lane_speed_rect = shifted(lane_speed_rect);
    let lane_ann_rect = shifted(lane_ann_rect);

    // Timeline tracks, clips, effect pills, trails, markers, and curves stay strictly
    // chronological LTR (`0:00 -> duration`) in all locales (matching macOS & `I18N-RTL-FA`),
    // while labels/hints/tooltips inside pills still follow `state.locale` RTL shaping.
    let pill_x_for = |start_s: f64, end_s: f64| -> (f32, f32) {
        let s = ((start_s - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
        let e = ((end_s - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
        let pw = ((e - s) * track_w).max(28.0);
        let px = track_x + s * track_w;
        (px, pw)
    };

    let mut pills = Vec::new();
    let mut zoom_trails = Vec::new();
    let span_x_for = |start_s: f64, end_s: f64| -> (f32, f32) {
        let s = ((start_s - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
        let e = ((end_s - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
        let x0 = track_x + s * track_w;
        let x1 = track_x + e * track_w;
        (x0.min(x1), (x1 - x0).abs())
    };
    let trim_raw_spans: Vec<_> = pills::trim_pills(&state.doc)
        .into_iter()
        .map(|p| (pill_ops::handle(&p.ids, state.selected_id.as_deref()).to_owned(), p.start, p.end))
        .collect();
    let overlap_trim_rect = |start_s: f64, end_s: f64, ry: f32, rh: f32| -> Option<RectF> {
        for (_, ts, te) in &trim_raw_spans {
            let cs = ts.max(start_s);
            let ce = te.min(end_s);
            if ce > cs + 0.01 {
                let (cx, cw) = span_x_for(cs, ce);
                if cw >= 1.5 {
                    return Some(RectF {
                        x: cx,
                        y: ry,
                        width: cw,
                        height: rh,
                    });
                }
            }
        }
        None
    };
    let clip_count = state.doc.timeline.clips.len();
    for (ci, clip) in state.doc.timeline.clips.iter().enumerate() {
        // A short insert must not cover the beginning of the next clip.
        // Extra hit area belongs to hit testing, never to the painted duration.
        let (px, mut pw) = span_x_for(clip.timeline_start_sec, clip.timeline_end_sec);
        if pw <= 0.0 { continue; }
        // Subtract 6px gutter between adjacent clips without displacing clip start times (V4Timeline.tsx).
        if ci + 1 < clip_count && pw > 3.0 {
            let gutter = (pw * 0.09).clamp(1.0,6.0);
            pw -= gutter;
        }
        let dur_sec = (clip.timeline_end_sec - clip.timeline_start_sec).max(0.0);
        let dur_lbl = if let Some(meta) = &clip.inserted_speech {
            let preview: String = if meta.text.chars().count() <= 20 {
                meta.text.clone()
            } else {
                format!("{}…", meta.text.chars().take(19).collect::<String>())
            };
            format!("✨ \"{preview}\" · {dur_sec:.1}s")
        } else {
            format_timecode(dur_sec)
        };
        pills.push(TimelinePillRect {
            id: clip.id.clone(),
            kind: TimelinePillKind::Clip,
            label: dur_lbl,
            selected: state.selected_id.as_deref() == Some(clip.id.as_str()),
            is_synth_speech: clip.is_synth_speech(),
            rect: RectF {
                x: px,
                y: lane_clip_rect.y,
                width: pw,
                height: lane_clip_rect.height,
            },
        });
    }
    if state.mode == EditorWorkspaceMode::Edit {
        let sorted_zooms = pills::region_pills(&state.doc.zoom_ranges);
        let trail_h = 12.0_f32;
        let trail_y = lane_zoom_rect.y + (lane_zoom_rect.height - trail_h) * 0.5;
        let has_trim_between = |s0: f64, s1: f64| -> bool {
            trim_raw_spans.iter().any(|(_, ts, te)| *te > s0 && *ts < s1)
        };

        for (zi, group) in sorted_zooms.iter().enumerate() {
            let zoom = &group.member;
            let zoom_id = pill_ops::handle(&group.ids, state.selected_id.as_deref());
            let start_s = group.start;
            let end_s = group.end;
            let (px, pw) = span_x_for(start_s, end_s);
            let scale = openscreen_core::scene::effective_zoom_scale(zoom.depth, zoom.custom_scale);
            let dur_s = zoom_transition_sec(scale);

            let prev_chained = zi > 0 && {
                let prev_end_s = sorted_zooms[zi - 1].end;
                start_s - prev_end_s <= 1.5 && !has_trim_between(prev_end_s, start_s)
            };
            if !prev_chained {
                let in_from_s = (start_s - dur_s).max(0.0);
                if start_s > in_from_s + 0.01 {
                    let (tx, _) = span_x_for(in_from_s, start_s);
                    let tw = (px - tx).max(0.0);
                    if tw >= 2.0 {
                        zoom_trails.push(ZoomTrailRect {
                            zoom_id: zoom_id.to_owned(),
                            kind: ZoomTrailKind::ZoomIn,
                            rect: RectF {
                                x: tx,
                                y: trail_y,
                                width: tw,
                                height: trail_h,
                            },
                            cut_rect: overlap_trim_rect(in_from_s, start_s, trail_y, trail_h),
                        });
                    }
                }
            }

            let next_chained = sorted_zooms.get(zi + 1).is_some_and(|nxt| {
                let next_start_s = nxt.start;
                next_start_s - end_s <= 1.5 && !has_trim_between(end_s, next_start_s)
            });
            if next_chained {
                let pan_end_s = sorted_zooms[zi + 1].start.min(end_s + 1.0);
                if pan_end_s > end_s + 0.01 {
                    let (nx, _) = span_x_for(pan_end_s, sorted_zooms[zi + 1].end.max(pan_end_s));
                    let start_x = px + pw;
                    let (bx, bw) = (start_x, (nx - start_x).max(0.0));
                    if bw >= 2.0 {
                        zoom_trails.push(ZoomTrailRect {
                            zoom_id: zoom_id.to_owned(),
                            kind: ZoomTrailKind::Pan,
                            rect: RectF {
                                x: bx,
                                y: trail_y,
                                width: bw,
                                height: trail_h,
                            },
                            cut_rect: None,
                        });
                    }
                }
            } else {
                let out_until_s = (end_s + dur_s).min(total_dur);
                if out_until_s > end_s + 0.01 {
                    let (ox_raw, ow_raw) = span_x_for(end_s, out_until_s);
                    let right_edge = ox_raw + ow_raw;
                    let ox = px + pw;
                    let ow = (right_edge - ox).max(0.0);
                    if ow >= 2.0 {
                        zoom_trails.push(ZoomTrailRect {
                            zoom_id: zoom_id.to_owned(),
                            kind: ZoomTrailKind::ZoomOut,
                            rect: RectF {
                                x: ox,
                                y: trail_y,
                                width: ow,
                                height: trail_h,
                            },
                            cut_rect: overlap_trim_rect(end_s, out_until_s, trail_y, trail_h),
                        });
                    }
                }
            }

            if pw <= 0.0 { continue; }
            pills.push(TimelinePillRect {
                id: zoom_id.to_owned(),
                kind: TimelinePillKind::Zoom,
                label: format!("{scale:.2}×"),
                selected: state.selected_id.as_deref() == Some(zoom_id),
                is_synth_speech: false,
                rect: RectF {
                    x: px,
                    y: lane_zoom_rect.y + 1.0,
                    width: pw,
                    height: lane_zoom_rect.height - 2.0,
                },
            });
        }
        for (row, group) in annotations {
            let (px, pw) = span_x_for(group.start, group.end);
            if pw <= 0.0 { continue; }
            let id = pill_ops::handle(&group.ids, state.selected_id.as_deref());
            pills.push(TimelinePillRect {
                id: id.to_owned(),
                kind: TimelinePillKind::Annotation,
                label: group.member.content,
                selected: state.selected_id.as_deref() == Some(id),
                is_synth_speech: false,
                rect: RectF {
                    x: px,
                    y: lane_ann_rect.y + row as f32 * annotation_step + 1.0,
                    width: pw,
                    height: effect_h - 2.0,
                },
            });
        }
        if let Some(shader_lane) = lane_shader_rect.map(shifted) {
            if let Some(ranges) = &state.doc.shader_effect_ranges {
                for range in ranges {
                    let (px, pw) = span_x_for(range.start_ms / 1000.0, range.end_ms / 1000.0);
                    if pw <= 0.0 {
                        continue;
                    }
                    let label = state
                        .doc
                        .shader_effects
                        .as_ref()
                        .and_then(|defs| defs.iter().find(|d| d.id == range.effect_id))
                        .map(|d| d.name.clone())
                        .unwrap_or_else(|| range.effect_id.clone());
                    pills.push(TimelinePillRect {
                        id: range.id.clone(),
                        kind: TimelinePillKind::ShaderEffect,
                        label,
                        selected: state.selected_id.as_deref() == Some(range.id.as_str()),
                        is_synth_speech: false,
                        rect: RectF {
                            x: px,
                            y: shader_lane.y + 1.0,
                            width: pw,
                            height: shader_lane.height - 2.0,
                        },
                    });
                }
            }
        }
        for group in pills::speed_pills(&state.doc.timeline.speed_ranges) {
            let (px, pw) = span_x_for(group.start, group.end);
            if pw <= 0.0 { continue; }
            let id = pill_ops::handle(&group.ids, state.selected_id.as_deref()).to_owned();
            let mult: f64 = group.identity.parse().unwrap_or(1.5);
            let eff_dur = (group.end - group.start) / mult.max(0.25);
            let label = format!("{mult}× · {}", format_timecode(eff_dur));
            pills.push(TimelinePillRect {
                selected: state.selected_id.as_deref() == Some(id.as_str()),
                id,
                kind: TimelinePillKind::Speed,
                label,
                is_synth_speech: false,
                rect: RectF {
                    x: px,
                    y: lane_speed_rect.y + 1.0,
                    width: pw,
                    height: lane_speed_rect.height - 2.0,
                },
            });
        }
        for (tr_id, raw_s, raw_e) in &trim_raw_spans {
            let (px, pw) = span_x_for(*raw_s, *raw_e);
            if pw <= 0.0 { continue; }
            let trim_dur = (*raw_e - *raw_s).max(0.0);
            pills.push(TimelinePillRect {
                id: tr_id.clone(),
                kind: TimelinePillKind::Trim,
                label: format_timecode(trim_dur),
                selected: state.selected_id.as_deref() == Some(tr_id.as_str()),
                is_synth_speech: false,
                rect: RectF {
                    x: px,
                    y: lane_trim_rect.y + 1.0,
                    width: pw,
                    height: lane_trim_rect.height - 2.0,
                },
            });
        }
        for (idx, aud) in state.doc.audio_tracks.iter().enumerate() {
            if !is_timeline_audio_lane_track(aud) {
                continue;
            }
            let (px, pw) = pill_x_for(aud.start_ms / 1000.0, aud.end_ms / 1000.0);
            let row = audio_track_rows
                .iter()
                .find(|(ti, _)| *ti == idx)
                .map(|(_, r)| *r)
                .unwrap_or(0);
            let pill_y = lane_audio_rect.y + (row as f32) * (audio_row_h + audio_row_gap) + 1.0;
            let pill_h = (audio_row_h - 2.0).max(14.0);
            let lbl = if aud.label.trim().is_empty() {
                "Audio".to_string()
            } else {
                aud.label.clone()
            };
            pills.push(TimelinePillRect {
                id: aud.id.clone(),
                kind: TimelinePillKind::Audio,
                label: lbl,
                selected: state.selected_id.as_deref() == Some(aud.id.as_str()),
                is_synth_speech: false,
                rect: RectF {
                    x: px,
                    y: pill_y,
                    width: pw,
                    height: pill_h,
                },
            });
        }
    }

    let mut levels = Vec::new();
    {
        let shown = |start: f64, end: f64| {
            let part = |sec: f64| ((sec - start) / (end - start).max(1e-9)).clamp(0.0, 1.0);
            [part(scroll_s), part(scroll_s + vis_span)]
        };
        for pill in &pills {
            let rect = openscreen_core::level_lane::Rect {
                x: pill.rect.x.into(),
                y: pill.rect.y.into(),
                width: pill.rect.width.into(),
                height: pill.rect.height.into(),
            };
            match pill.kind {
                TimelinePillKind::Clip => {
                    let Some(clip) = state.doc.timeline.clips.iter().find(|c| c.id == pill.id) else { continue };
                    let others = state.clip_waves.get(&pill.id).is_some_and(|w| !w.others.is_empty());
                    let part = shown(clip.timeline_start_sec, clip.timeline_end_sec);
                    levels.extend(
                        openscreen_core::level_lane::clip_lanes(&state.doc, &pill.id, rect, others, false)
                            .into_iter()
                            .map(|lane| lane.showing(part)),
                    );
                }
                TimelinePillKind::Audio => {
                    let Some(track) = state.doc.audio_tracks.iter().find(|t| t.id == pill.id) else { continue };
                    let part = shown(track.start_ms / 1000.0, track.end_ms / 1000.0);
                    levels.extend(
                        openscreen_core::level_lane::track_lane(&state.doc, &pill.id, rect, false)
                            .map(|lane| lane.showing(part)),
                    );
                }
                _ => {}
            }
        }
    }

    // ── LayoutLane segments & draggable boundary handles (shown when > 1 layout segment) ─
    let mut layout_segments = Vec::new();
    if let Some(lane_r) = lane_layout_rect {
        let runs = openscreen_core::layout_regions::layout_runs(&state.doc);
        for (index, run) in runs.iter().enumerate() {
            let (sx, sw) = span_x_for(run.start, run.end);
            if sw < 2.0 {
                continue;
            }
            let primary_id = run
                .ids
                .first()
                .cloned()
                .unwrap_or_else(|| format!("layout_seg_{index}"));
            let selected = state
                .selected_id
                .as_deref()
                .is_some_and(|sel| run.ids.iter().any(|x| x == sel));
            let seg_rect = RectF {
                x: sx,
                y: lane_r.y + 1.0,
                width: sw,
                height: (lane_r.height - 2.0).max(16.0),
            };
            let boundary_handle = (index > 0).then_some(RectF {
                x: sx - 6.0,
                y: seg_rect.y,
                width: 12.0,
                height: seg_rect.height,
            });
            layout_segments.push(LayoutSegmentRect {
                id: primary_id,
                ids: run.ids.clone(),
                index,
                start_sec: run.start,
                end_sec: run.end,
                preset: core_to_cam_preset(run.member.preset),
                pip_anchor: openscreen_core::layout_regions::effective_pip_anchor(
                    &state.doc,
                    &run.member,
                ),
                selected,
                rect: seg_rect,
                boundary_handle,
            });
        }
    }

    // ── Bottom Pan/Zoom Navigator Scrollbar bounds (for tooltip & hit-test parity) ─
    let (nav_thumb_rect, nav_left_grip, nav_right_grip) = if state.mode == EditorWorkspaceMode::Edit
    {
        let nav_h = 14.0_f32;
        let nav_y = timeline_dock.y + timeline_dock.height - 23.0;
        let thumb_w = safe_clamp_size(
            scrub_track.width / state.timeline_zoom.max(1.0),
            36.0,
            scrub_track.width,
        );
        let thumb_x = if max_scroll_s > 0.0 {
            scrub_track.x + ((scroll_s / max_scroll_s) as f32) * (scrub_track.width - thumb_w)
        } else {
            scrub_track.x
        };
        let thumb = RectF {
            x: thumb_x,
            y: nav_y,
            width: thumb_w,
            height: nav_h,
        };
        let left_g = RectF {
            x: thumb.x,
            y: thumb.y,
            width: 12.0_f32.min(thumb.width * 0.3),
            height: thumb.height,
        };
        let right_g = RectF {
            x: thumb.x + thumb.width - 12.0_f32.min(thumb.width * 0.3),
            y: thumb.y,
            width: 12.0_f32.min(thumb.width * 0.3),
            height: thumb.height,
        };
        (Some(thumb), Some(left_g), Some(right_g))
    } else {
        (None, None, None)
    };

    // ── AppMenu Popover (exact v2.5.0 EditorTopBar.tsx + inline scrollable locale list) ─
    let (app_menu_panel, app_menu_items) = if state.app_menu_open {
        let my = tokens.topbar_h - 6.0;
        let lang_name = match state.locale.split('-').next().unwrap_or("en") {
            "ar" => "عربي",
            "cs" => "Čeština",
            "de" => "Deutsch",
            "es" => "Español",
            "fa" => "فارسی",
            "fr" => "Français",
            "hi" => "हिन्दी",
            "id" => "Bahasa Indonesia",
            "it" => "Italiano",
            "ja" => "日本語",
            "ko" => "한국어",
            "nl" => "Nederlands",
            "pl" => "Polski",
            "pt" => "Português",
            "ru" => "Русский",
            "tr" => "Türkçe",
            "zh" => "中文",
            _ => "English",
        };
        let mut entries: Vec<(AppMenuAction, String, bool)> = vec![
            (
                AppMenuAction::NewProject,
                state.tr("editor.topbar.newProject", "New project").to_string(),
                false,
            ),
            (
                AppMenuAction::OpenProject,
                state.tr("editor.topbar.openProject", "Open project").to_string(),
                false,
            ),
            (
                AppMenuAction::ManageRecordings,
                state.tr("editor.recordingsDialog.title", "Manage recordings").to_string(),
                false,
            ),
            (
                AppMenuAction::SaveProject,
                state.tr("editor.topbar.saveProject", "Save project").to_string(),
                false,
            ),
            (
                AppMenuAction::SaveProjectAs,
                {
                    let raw = state.tr("dialogs.unsavedChanges.saveProjectAs", "Save project as…");
                    if raw.eq_ignore_ascii_case("Save Project As…")
                        || raw.eq_ignore_ascii_case("Save Project As...")
                    {
                        "Save project as…".to_string()
                    } else {
                        raw.to_string()
                    }
                },
                true,
            ),
            (
                AppMenuAction::OpenSettings,
                if state.locale.starts_with("fr") {
                    "Paramètres…\tCtrl+,".to_string()
                } else {
                    "Settings…\tCtrl+,".to_string()
                },
                false,
            ),
            (
                AppMenuAction::OpenShortcuts,
                state.tr("shortcuts.title", "Keyboard Shortcuts").to_string(),
                false,
            ),
            (
                AppMenuAction::ToggleTheme,
                if state.theme == ThemeMode::Dark {
                    state.tr("editor.topbar.switchToLightTheme", "Switch to light theme").to_string()
                } else {
                    state.tr("editor.topbar.switchToDarkTheme", "Switch to dark theme").to_string()
                },
                false,
            ),
            (
                AppMenuAction::ToggleLanguageSubmenu,
                format!(
                    "{}\t{}",
                    state.tr("editor.topbar.changeLanguage", "Change language"),
                    lang_name
                ),
                !state.app_menu_lang_open,
            ),
        ];
        let has_update_row = !state.install_channel.platform_owns_updates()
            && state.available_update_version.is_some();
        let has_check_updates_row = !state.install_channel.platform_owns_updates();
        if state.app_menu_lang_open {
            const LOCALE_LABELS: &[(&str, &str)] = &[
                ("en", "English"),
                ("ar", "عربي"),
                ("cs", "Čeština"),
                ("de", "Deutsch"),
                ("es", "Español"),
                ("fa", "فارسی"),
                ("fr", "Français"),
                ("hi", "हिन्दी"),
                ("id", "Bahasa Indonesia"),
                ("it", "Italiano"),
                ("ja", "日本語"),
                ("ko", "한국어"),
                ("nl", "Nederlands"),
                ("pl", "Polski"),
                ("pt", "Português"),
                ("ru", "Русский"),
                ("tr", "Türkçe"),
                ("zh", "中文"),
            ];
            let base_rows = entries.len()
                + usize::from(has_update_row)
                + usize::from(has_check_updates_row)
                + 4;
            let base_h = (base_rows as f32) * 31.0 + 40.0;
            let avail_h = (h - my - 8.0).max(240.0);
            let visible_count = (((avail_h - base_h).max(0.0) / 29.0).floor() as usize).clamp(3, 7);
            let max_start = LOCALE_LABELS.len().saturating_sub(visible_count);
            let start = (state.app_menu_lang_scroll.round() as usize).min(max_start);
            let slice = &LOCALE_LABELS[start..(start + visible_count).min(LOCALE_LABELS.len())];
            for (idx, &(code, label)) in slice.iter().enumerate() {
                entries.push((
                    AppMenuAction::SelectLocale(code),
                    label.to_string(),
                    idx + 1 == slice.len(),
                ));
            }
        }
        if !state.install_channel.platform_owns_updates() {
            if let Some(ref ver) = state.available_update_version {
                entries.push((
                    AppMenuAction::UpdateAvailable,
                    format_update_available_label(&state.locale, ver),
                    false,
                ));
            }
            entries.push((
                AppMenuAction::CheckForUpdates,
                state.tr("common.actions.checkForUpdates", "Check for Updates").to_string(),
                false,
            ));
        }
        entries.extend([
            (
                AppMenuAction::ShowAbout,
                format!(
                    "{}\t{}",
                    state.tr("common.actions.about", "About OpenScreen"),
                    crate::settings_store::APP_VERSION
                ),
                false,
            ),
            (
                AppMenuAction::SaveDiagnostics,
                state.tr("common.actions.saveDiagnostics", "Save Diagnostics").to_string(),
                false,
            ),
            (
                AppMenuAction::StarOnGithub,
                state.tr("common.actions.starOnGithub", "Star on GitHub").to_string(),
                true,
            ),
            (
                AppMenuAction::Quit,
                state.tr("common.actions.quit", "Quit").to_string(),
                false,
            ),
        ]);
        // A translated label and the trailing version or language share a row.
        // Match the icon, chevron and padding in the menu painter.
        let mw = entries.iter().map(|(action, label, _)| {
            let chevron = matches!(action, AppMenuAction::ToggleLanguageSubmenu);
            let extra = if chevron { 14.0 } else { 0.0 };
            let (left, right) = label.split_once('\t').unwrap_or((label.as_str(), ""));
            let trailing = if right.is_empty() { 0.0 } else { 10.0 + button_label_width(right) };
            58.0 + button_label_width(left) + trailing + extra
        }).fold(230.0_f32, f32::max).min(w - 16.0);
        let mx = safe_clamp_pos(
            if rtl {
                brand_menu_btn.x + brand_menu_btn.width - mw
            } else {
                80.0_f32
            },
            8.0,
            w - mw - 8.0,
        );
        let nom_rows_h: f32 = entries
            .iter()
            .map(|(act, _, sep_after)| {
                let step = if matches!(act, AppMenuAction::SelectLocale(_)) {
                    29.0
                } else {
                    31.0
                };
                step + if *sep_after { 8.0 } else { 0.0 }
            })
            .sum();
        let max_menu_h = (h - my - 8.0).max(180.0);
        let scale_y = if nom_rows_h + 16.0 > max_menu_h {
            ((max_menu_h - 16.0) / nom_rows_h.max(1.0)).clamp(0.68, 1.0)
        } else {
            1.0
        };
        let mut cy = my + 8.0;
        let mut items = Vec::with_capacity(entries.len());
        for (act, lbl, sep_after) in entries {
            let is_sub_locale = matches!(act, AppMenuAction::SelectLocale(_));
            let row_h = (29.0_f32 * scale_y).floor().max(20.0);
            let step = ((if is_sub_locale { 29.0 } else { 31.0 }) * scale_y)
                .floor()
                .max(row_h);
            items.push((
                act,
                lbl,
                RectF {
                    x: mx + 8.0,
                    y: cy,
                    width: mw - 16.0,
                    height: row_h,
                },
                sep_after,
            ));
            cy += step;
            if sep_after {
                cy += (8.0 * scale_y).floor().max(4.0);
            }
        }
        let mh = (cy - my) + 8.0;
        (
            Some(RectF {
                x: mx,
                y: my,
                width: mw,
                height: mh,
            }),
            items,
        )
    } else {
        (None, Vec::new())
    };

    // ── Style Presets Popover (exact v2.5.0 `04_presets_menu.png`, 216px wide) ─
    let (presets_menu_panel, presets_menu_items, presets_controls) = if state.presets_menu_open {
        let pmw = 216.0_f32;
        let pmx = safe_clamp_pos(presets_btn.x + presets_btn.width - pmw, 8.0, w - pmw - 8.0);
        let pmy = tokens.topbar_h - 6.0;
        let mut pcy = pmy + 36.0;
        let mut pitems = Vec::new();
        let mut pctrls = Vec::new();
        for (i, entry) in state.style_presets.iter().enumerate() {
            let row_w = if entry.builtin { pmw - 16.0 } else { pmw - 44.0 };
            let r = RectF {
                x: pmx + 8.0,
                y: pcy,
                width: row_w,
                height: 30.0,
            };
            let lbl = entry.name.clone();
            if entry.builtin {
                pitems.push((i, lbl.clone(), r));
            }
            pctrls.push(PanelControl {
                id: format!("preset.row.{}", entry.id),
                rect: r,
                kind: PanelControlKind::PillButton,
                label: lbl,
                value_label: if entry.builtin { "Built-in".into() } else { String::new() },
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::PresetMenuRow {
                    is_builtin: entry.builtin,
                    is_default: entry.default_for_new,
                },
                action: InspectorControlAction::ApplyStylePresetById(entry.id.clone()),
            });
            if !entry.builtin {
                pctrls.push(PanelControl {
                    id: format!("preset.more.{}", entry.id),
                    rect: RectF {
                        x: pmx + pmw - 34.0,
                        y: pcy + 2.0,
                        width: 26.0,
                        height: 26.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: "⋯".into(),
                    value_label: String::new(),
                    active: state.preset_expanded_id.as_deref() == Some(entry.id.as_str()),
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::PresetExpandRow(entry.id.clone()),
                });
            }
            pcy += 34.0;

            if !entry.builtin && state.preset_expanded_id.as_deref() == Some(entry.id.as_str()) {
                if state.preset_confirm_delete_id.as_deref() == Some(entry.id.as_str()) {
                    let hw = (pmw - 24.0) * 0.5;
                    pctrls.push(PanelControl {
                        id: format!("preset.delCancel.{}", entry.id),
                        rect: RectF { x: pmx + 10.0, y: pcy, width: hw, height: 24.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Cancel".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::PresetCancelDelete,
                    });
                    pctrls.push(PanelControl {
                        id: format!("preset.delConfirm.{}", entry.id),
                        rect: RectF { x: pmx + 14.0 + hw, y: pcy, width: hw, height: 24.0 },
                        kind: PanelControlKind::ActionButton,
                        label: "Delete".into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::DangerOutline,
                        action: InspectorControlAction::PresetDelete(entry.id.clone()),
                    });
                    pcy += 30.0;
                } else {
                    let bw = (pmw - 28.0) / 3.0;
                    for (bi, (bid, blbl, act)) in [
                        ("upd", "Update", InspectorControlAction::PresetUpdate(entry.id.clone())),
                        ("ren", "Rename", InspectorControlAction::PresetStartRename(entry.id.clone())),
                        ("del", "Delete", InspectorControlAction::PresetRequestDelete(entry.id.clone())),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        pctrls.push(PanelControl {
                            id: format!("preset.{bid}.{}", entry.id),
                            rect: RectF {
                                x: pmx + 10.0 + (bi as f32) * (bw + 4.0),
                                y: pcy,
                                width: bw,
                                height: 24.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: blbl.into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: act,
                        });
                    }
                    pcy += 28.0;
                    let hw2 = (pmw - 24.0) * 0.5;
                    pctrls.push(PanelControl {
                        id: format!("preset.def.{}", entry.id),
                        rect: RectF { x: pmx + 10.0, y: pcy, width: hw2, height: 24.0 },
                        kind: PanelControlKind::PillButton,
                        label: if entry.default_for_new { "Stop for new" } else { "Set for new" }.into(),
                        value_label: String::new(),
                        active: entry.default_for_new,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::PresetSetDefault(entry.id.clone()),
                    });
                    pctrls.push(PanelControl {
                        id: format!("preset.dir.{}", entry.id),
                        rect: RectF { x: pmx + 14.0 + hw2, y: pcy, width: hw2, height: 24.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Show folder".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::PresetRevealFolder,
                    });
                    pcy += 30.0;
                }
            }
        }
        // Subtle divider above footer (`04_presets_menu.png`)
        pctrls.push(PanelControl {
            id: "preset.divider".into(),
            rect: RectF { x: pmx + 1.0, y: pcy + 2.0, width: pmw - 2.0, height: 1.0 },
            kind: PanelControlKind::SectionHeader,
            label: String::new(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::PresetDivider,
            action: InspectorControlAction::None,
        });
        pcy += 8.0;
        if state.preset_inline_mode != crate::presets_store::PresetInlineMode::Idle {
            let is_ren = matches!(
                state.preset_inline_mode,
                crate::presets_store::PresetInlineMode::Rename(_)
            );
            pctrls.push(PanelControl {
                id: "preset.nameInput".into(),
                rect: RectF { x: pmx + 8.0, y: pcy, width: pmw - 16.0, height: 30.0 },
                kind: PanelControlKind::TextInput,
                label: if is_ren { "Name".into() } else { "Preset".into() },
                value_label: state.preset_name_draft.clone(),
                active: state.focused_input == Some(InputFocusTarget::PresetNameInput),
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::FocusSettingsField(InputFocusTarget::PresetNameInput),
            });
            pcy += 36.0;
            if let Some(ref err_msg) = state.preset_form_error {
                pctrls.push(PanelControl {
                    id: "preset.formError".into(),
                    rect: RectF { x: pmx + 8.0, y: pcy, width: pmw - 16.0, height: 20.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: err_msg.clone(),
                    value_label: String::new(),
                    active: true,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DangerOutline,
                    action: InspectorControlAction::None,
                });
                pcy += 24.0;
            }
            let hw = (pmw - 22.0) * 0.5;
            pctrls.push(PanelControl {
                id: "preset.inlineCancel".into(),
                rect: RectF { x: pmx + 8.0, y: pcy, width: hw, height: 28.0 },
                kind: PanelControlKind::PillButton,
                label: "Cancel".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::PresetCancelInline,
            });
            pctrls.push(PanelControl {
                id: "preset.inlineSave".into(),
                rect: RectF { x: pmx + 14.0 + hw, y: pcy, width: hw, height: 28.0 },
                kind: PanelControlKind::ActionButton,
                label: "Save".into(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: if is_ren {
                    InspectorControlAction::PresetSubmitRename
                } else {
                    InspectorControlAction::PresetSubmitCreate
                },
            });
            pcy += 34.0;
        } else {
            pctrls.push(PanelControl {
                id: "preset.create".into(),
                rect: RectF { x: pmx + 8.0, y: pcy, width: pmw - 16.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state
                    .tr("settings.stylePresets.createNew", "Create new preset...")
                    .to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::PresetMenuRow {
                    is_builtin: false,
                    is_default: false,
                },
                action: InspectorControlAction::PresetStartCreate,
            });
            pcy += 38.0;
        }
        (
            Some(RectF {
                x: pmx,
                y: pmy,
                width: pmw,
                height: (pcy - pmy) + 4.0,
            }),
            pitems,
            pctrls,
        )
    } else {
        (None, Vec::new(), Vec::new())
    };

    // ── Portalled "Choose a clip to edit" Popover (`S06/step_01..02`) ────────
    let (clip_picker_panel, clip_picker_controls) =
        if state.clip_picker_open && state.mode == EditorWorkspaceMode::Edit && state.dialog == ActiveDialog::None {
            let cpw = 248.0_f32;
            let cpx = if rtl {
                (rail_edit_clip_btn.x + rail_edit_clip_btn.width + 10.0).min(w - cpw - 8.0)
            } else {
                (rail_edit_clip_btn.x - cpw - 10.0).max(8.0)
            };
            let mut cctrls = Vec::new();
            let n_clips = state.doc.timeline.clips.len().clamp(1, 8);
            let cph = 40.0 + (n_clips as f32) * 34.0 + 8.0;
            let cpy = (rail_edit_clip_btn.y - 16.0).clamp(tokens.topbar_h + 8.0, (h - cph - 12.0).max(tokens.topbar_h + 8.0));
            let mut row_y = cpy + 36.0;
            for (ci, clip) in state.doc.timeline.clips.iter().take(8).enumerate() {
                let dur_lbl = format!(
                    "{}–{}",
                    format_timecode(clip.timeline_start_sec),
                    format_timecode(clip.timeline_end_sec)
                );
                cctrls.push(PanelControl {
                    id: format!("clipPicker.{ci}"),
                    rect: RectF {
                        x: cpx + 8.0,
                        y: row_y,
                        width: cpw - 16.0,
                        height: 30.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: format!("Clip {}", ci + 1),
                    value_label: dur_lbl,
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::PresetMenuRow {
                        is_builtin: false,
                        is_default: false,
                    },
                    action: InspectorControlAction::OpenEditClip(Some(clip.id.clone())),
                });
                row_y += 34.0;
            }
            (
                Some(RectF {
                    x: cpx,
                    y: cpy,
                    width: cpw,
                    height: cph,
                }),
                cctrls,
            )
        } else {
            (None, Vec::new())
        };

    // ── Auto-Enhance Toolbar Popover (`CHK-6`: Automatic zooms + Smart cuts) ─
    let (auto_enhance_popover_panel, auto_enhance_popover_controls) = if state.auto_enhance_popover_open
        && state.mode == EditorWorkspaceMode::Edit
        && state.dialog == ActiveDialog::None
    {
        let anchor_r = timeline_tools
            .iter()
            .find(|(k, _)| *k == TimelineToolKind::AutoEnhance)
            .map(|(_, r)| *r)
            .unwrap_or(RectF { x: 16.0, y: timeline_dock.y + 8.0, width: 32.0, height: 32.0 });
        let apw = 272.0_f32;
        let aph = 118.0_f32;
        let apx = safe_clamp_pos(anchor_r.x, 8.0, w - apw - 8.0);
        let apy = (anchor_r.y - aph - 8.0).max(tokens.topbar_h + 8.0);
        let has_clips = !state.doc.timeline.clips.is_empty();
        let has_transcript = !state.doc.transcripts.is_empty()
            || state.doc.transcript.is_some();
        let has_ai = state.is_acp_ready_or_connected();
        let smart_badge = if !has_transcript {
            "No transcript"
        } else if !has_ai {
            "AI needed"
        } else {
            "AI"
        };
        let aectrls = vec![
            PanelControl {
                id: "autoEnhance.zooms".into(),
                rect: RectF { x: apx + 6.0, y: apy + 6.0, width: apw - 12.0, height: 30.0 },
                kind: PanelControlKind::PillButton,
                label: state
                    .tr("timeline.toolbar.automaticZooms", "Automatic zooms")
                    .to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::PresetMenuRow {
                    is_builtin: false,
                    is_default: false,
                },
                action: InspectorControlAction::AutoEnhanceZooms,
            },
            PanelControl {
                id: "autoEnhance.cutSilences".into(),
                rect: RectF { x: apx + 6.0, y: apy + 42.0, width: apw - 12.0, height: 30.0 },
                kind: PanelControlKind::PillButton,
                label: state
                    .tr("timeline.toolbar.cutSilences", "Cut silences")
                    .to_string(),
                value_label: if state.audio_silence_scanning {
                    "Scanning…".into()
                } else {
                    state
                        .tr("timeline.toolbar.cutSilencesHint", "From recorded audio")
                        .to_string()
                },
                active: has_clips && !state.audio_silence_scanning,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::PresetMenuRow {
                    is_builtin: false,
                    is_default: false,
                },
                action: if has_clips && !state.audio_silence_scanning {
                    InspectorControlAction::AutoEnhanceCutAudioSilences
                } else {
                    InspectorControlAction::None
                },
            },
            PanelControl {
                id: "autoEnhance.smartCuts".into(),
                rect: RectF { x: apx + 6.0, y: apy + 78.0, width: apw - 12.0, height: 30.0 },
                kind: PanelControlKind::PillButton,
                label: state
                    .tr("timeline.toolbar.smartZoomsAndCuts", "Smart cuts")
                    .to_string(),
                value_label: smart_badge.into(),
                active: has_transcript && has_ai,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::PresetMenuRow {
                    is_builtin: false,
                    is_default: false,
                },
                action: InspectorControlAction::AutoEnhanceSmartCuts,
            },
        ];
        (
            Some(RectF { x: apx, y: apy, width: apw, height: aph }),
            aectrls,
        )
    } else {
        (None, Vec::new())
    };

    // ── Add Audio Toolbar Popover removed (superseded by Transcript V3 Mic; `AddAudio` directly imports files) ─
    let (add_audio_popover_panel, add_audio_popover_controls): (Option<RectF>, Vec<PanelControl>) =
        (None, Vec::new());

    // ── Change Layout Popover (`LayoutChangeMenu`, 290px wide anchored above `PanelsTopLeft`) ─
    let (
        layout_popover_panel,
        layout_popover_header,
        layout_popover_no_camera,
        layout_popover_controls,
    ) = if state.layout_change_popover_open
        && state.mode == EditorWorkspaceMode::Edit
        && state.dialog == ActiveDialog::None
    {
        let anchor_r = timeline_tools
            .iter()
            .find(|(k, _)| *k == TimelineToolKind::ChangeLayout)
            .map(|(_, r)| *r)
            .unwrap_or(RectF {
                x: 296.0,
                y: timeline_dock.y + 8.0,
                width: 32.0,
                height: 32.0,
            });
        let runs = openscreen_core::layout_regions::layout_runs(&state.doc);
        let t_now = state.timeline_sec;
        let active_run = runs
            .iter()
            .find(|r| t_now >= r.start && t_now < r.end)
            .or_else(|| runs.last().filter(|r| (t_now - r.end).abs() <= 0.05));
        let active_core_preset = active_run
            .map(|r| r.member.preset)
            .unwrap_or_else(|| cam_preset_to_core(state.cam_layout_preset));
        let active_pip_anchor = active_run
            .and_then(|r| {
                openscreen_core::layout_regions::effective_pip_anchor(&state.doc, &r.member)
            })
            .or_else(|| {
                (active_core_preset == openscreen_core::document::LayoutPreset::PictureInPicture)
                    .then(|| cam_anchor_to_core(state.cam_anchor))
            });
        let active_tile = openscreen_core::layout_regions::LayoutTile::from_preset_and_anchor(
            active_core_preset,
            active_pip_anchor,
        );
        let seg_end = active_run.map(|r| r.end).unwrap_or(total_dur);
        let header = format_layout_from_until(state, t_now, seg_end);
        let has_cam = openscreen_core::layout_regions::clip_has_camera_at(&state.doc, t_now);

        let lpw = 348.0_f32;
        let tile_gap = 6.0_f32;
        let pad = 12.0_f32;
        let tile_w = (lpw - pad * 2.0 - tile_gap * 3.0) / 4.0;
        let tile_h = 56.0_f32;
        let note_h = if has_cam { 0.0 } else { 22.0 };
        let lph = pad + 24.0 + tile_h * 2.0 + tile_gap + note_h + pad;
        let lpx = safe_clamp_pos(
            anchor_r.x + anchor_r.width * 0.5 - lpw * 0.5,
            8.0,
            w - lpw - 8.0,
        );
        let lpy = (anchor_r.y - lph - 8.0).max(tokens.topbar_h + 8.0);

        let mut lctrls = Vec::with_capacity(8);
        for (idx, tile) in openscreen_core::layout_regions::LAYOUT_TILES
            .iter()
            .enumerate()
        {
            let col = (idx % 4) as f32;
            let row = (idx / 4) as f32;
            let unavailable =
                !has_cam && tile.preset() != openscreen_core::document::LayoutPreset::NoWebcam;
            let name = layout_tile_short_label(state, *tile);
            lctrls.push(PanelControl {
                id: format!("layoutPopover.preset.{idx}"),
                rect: RectF {
                    x: lpx + pad + col * (tile_w + tile_gap),
                    y: lpy + pad + 24.0 + row * (tile_h + tile_gap),
                    width: tile_w,
                    height: tile_h,
                },
                kind: PanelControlKind::LayoutPresetTile,
                label: name,
                value_label: String::new(),
                active: active_tile == Some(*tile),
                slider_frac: 0.0,
                swatch_colors: None,
                visual: if unavailable {
                    ControlVisual::LayoutTileDisabled(*tile)
                } else {
                    ControlVisual::LayoutTile(*tile)
                },
                action: if unavailable {
                    InspectorControlAction::None
                } else {
                    InspectorControlAction::AddLayoutChangeTile(*tile)
                },
            });
        }
        (
            Some(RectF {
                x: lpx,
                y: lpy,
                width: lpw,
                height: lph,
            }),
            header,
            !has_cam,
            lctrls,
        )
    } else {
        (None, String::new(), false, Vec::new())
    };
    // ── Export, Settings, EditClip, Shortcuts, ChatHistory & About Modals ────
    let crate::dialogs_layout::DialogLayoutResult {
        panel: dialog_panel,
        body_rect: dialog_body_rect,
        content_height: dialog_content_height,
        controls: dialog_controls,
        preview_rect: edit_clip_preview_rect,
        crop_rect: edit_clip_crop_rect,
        trim_track_rect: edit_clip_trim_track_rect,
    } = if state.dialog == ActiveDialog::Settings {
        // At high DPI the editor's minimum workspace can be wider than the
        // physical window. Anchor modal controls to the visible area.
        crate::dialogs_layout::build_dialog_layout(state, width, height)
    } else {
        crate::dialogs_layout::build_dialog_layout(state, w, h)
    };

    // Combine Rec toggles into inspector_controls when in Rec mode so drawing/hit-testing stay unified
    let mut all_controls = inspector_controls;
    if state.mode == EditorWorkspaceMode::Rec {
        all_controls.extend(crate::inspector_layout::build_rec_controls(state, rec_settings_card));
    }

    let mut transcript_prose_rects: Vec<RectF> = Vec::new();
    if state.mode == EditorWorkspaceMode::Edit
        && state.facet == InspectorFacet::Transcript
        && state.transcript_subtab == TranscriptSubtab::Transcript
    {
        let mut by_block: std::collections::BTreeMap<String, (f32, f32, f32, f32)> =
            std::collections::BTreeMap::new();
        for c in &all_controls {
            if matches!(c.visual, ControlVisual::ProseWord { .. }) {
                let block_key = c
                    .id
                    .strip_prefix("tr.word.")
                    .and_then(|s| s.split('.').next())
                    .unwrap_or("0")
                    .to_string();
                let x0 = c.rect.x;
                let y0 = c.rect.y;
                let x1 = c.rect.x + c.rect.width;
                let y1 = c.rect.y + c.rect.height;
                by_block
                    .entry(block_key)
                    .and_modify(|b| {
                        b.0 = b.0.min(x0);
                        b.1 = b.1.min(y0);
                        b.2 = b.2.max(x1);
                        b.3 = b.3.max(y1);
                    })
                    .or_insert((x0, y0, x1, y1));
            }
        }
        for (_, (x0, y0, x1, y1)) in by_block {
            let full_x = inspector_body_rect.x + 12.0;
            let full_w = (inspector_body_rect.width - 24.0).max(x1 - x0);
            transcript_prose_rects.push(RectF {
                x: x0.min(full_x),
                y: y0 - 2.0,
                width: full_w.max(x1 - x0 + 8.0),
                height: (y1 - y0) + 4.0,
            });
        }
    }

    let (webcam_framing_box_rect, webcam_framing_crop_rect) = if state.mode == EditorWorkspaceMode::Edit
        && state.dialog == ActiveDialog::None
        && state.inspector_open
        && state.facet == InspectorFacet::Layout
        && state.selected_id.is_none()
    {
        if let Some(box_ctrl) = all_controls
            .iter()
            .find(|c| c.kind == PanelControlKind::WebcamFramingBox)
        {
            let r = box_ctrl.rect;
            let [cx, cy, cw, ch] = state.effective_cam_crop_rect();
            let crop_r = RectF {
                x: r.x + cx * r.width,
                y: r.y + cy * r.height,
                width: (cw * r.width).max(16.0),
                height: (ch * r.height).max(10.0),
            };
            (Some(r), Some(crop_r))
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let zoom_focus_box_rect = if state.mode == EditorWorkspaceMode::Edit
        && state.dialog == ActiveDialog::None
        && !state.doc.auto_focus_all()
    {
        state.selected_id.as_deref().and_then(|sel_id| {
            state
                .doc
                .zoom_ranges
                .iter()
                .find(|z| z.id == sel_id && z.focus_mode != Some(ZoomFocusMode::Auto))
                .map(|z| {
                let scale = openscreen_core::scene::effective_zoom_scale(z.depth, z.custom_scale)
                    .max(1.1) as f32;
                let bw = safe_clamp_size(viewport.width / scale, 48.0, viewport.width * 0.92);
                let bh = safe_clamp_size(viewport.height / scale, 32.0, viewport.height * 0.92);
                let fx = viewport.x + (z.focus.cx as f32).clamp(0.05, 0.95) * viewport.width;
                let fy = viewport.y + (z.focus.cy as f32).clamp(0.05, 0.95) * viewport.height;
                RectF {
                    x: safe_clamp_pos(
                        fx - bw * 0.5,
                        viewport.x + 2.0,
                        viewport.x + viewport.width - bw - 2.0,
                    ),
                    y: safe_clamp_pos(
                        fy - bh * 0.5,
                        viewport.y + 2.0,
                        viewport.y + viewport.height - bh - 2.0,
                    ),
                    width: bw,
                    height: bh,
                }
            })
        })
    } else {
        None
    };

    let webcam_pip_preview_rect = if state.mode == EditorWorkspaceMode::Edit && state.dialog == ActiveDialog::None {
        compute_preview_webcam_pip_rect(state, viewport)
    } else {
        None
    };

    let timeline_markers: Vec<TimelineMarkerRect> = if state.mode == EditorWorkspaceMode::Edit {
        openscreen_core::markers::project_timeline_markers(&state.doc)
            .into_iter()
            .filter_map(|m| {
                if m.raw_sec < scroll_s - 0.001 || m.raw_sec > scroll_s + vis_span + 0.001 {
                    return None;
                }
                let f = ((m.raw_sec - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
                let mx = scrub_track.x + f * scrub_track.width;
                Some(TimelineMarkerRect {
                    id: m.id,
                    raw_sec: m.raw_sec,
                    t_ms: m.t_ms,
                    x: mx,
                    rect: RectF {
                        x: mx - 7.0,
                        y: scrub_track.y,
                        width: 14.0,
                        height: scrub_track.height,
                    },
                    label: m.label,
                    formatted_time: m.formatted_time,
                })
            })
            .collect()
    } else {
        Vec::new()
    };

    EditorLayout {
        width: w,
        height: h,
        rtl,
        topbar,
        chat_toggle_btn,
        brand_menu_btn,
        project_badge_rect,
        mode_switch_bg,
        mode_media_btn,
        mode_edit_btn,
        mode_rec_btn,
        undo_btn,
        redo_btn,
        presets_btn,
        theme_btn,
        locale_btn,
        settings_btn,
        export_btn,
        win_min_btn,
        win_max_btn,
        win_close_btn,
        chat_panel,
        chat_close_btn,
        chat_messages_rect,
        chat_input_rect,
        chat_send_btn,
        rail,
        rail_edit_clip_btn,
        stage,
        viewport,
        inspector,
        inspector_body_rect,
        inspector_content_height,
        inspector_help_btn,
        inspector_settings_btn,
        inspector_collapse_btn,
        inspector_header_action_btn,
        inspector_facet_btns,
        inspector_controls: all_controls,
        media_search_rect,
        media_stt_lang_btn,
        media_regen_btn,
        media_vocab_rect,
        media_import_btn,
        media_grid,
        media_cards,
        rec_preview_rect,
        rec_source_pill,
        rec_settings_card,
        rec_add_to_project_btn,
        rec_new_recording_btn,
        rec_cancel_btn,
        timeline_dock,
        timeline_toolbar_rect,
        timeline_tools,
        timeline_zoom_out_btn,
        timeline_zoom_fit_btn,
        timeline_zoom_in_btn,
        transport_play_btn,
        transport_timecode_rect,
        scrub_track,
        track_viewport,
        max_track_scroll,
        lane_clip_rect,
        lane_zoom_rect,
        lane_layout_rect,
        lane_ann_rect,
        lane_speed_rect,
        lane_trim_rect,
        lane_audio_rect,
        playhead_x,
        pills,
        layout_segments,
        zoom_trails,
        timeline_markers,
        levels,
        levels_live: editing,
        overlays,
        app_menu_panel,
        app_menu_items,
        presets_menu_panel,
        presets_menu_items,
        presets_controls,
        chat_controls,
        dialog_panel,
        dialog_body_rect,
        dialog_content_height,
        dialog_controls,
        clip_picker_panel,
        clip_picker_controls,
        chat_resize_handle_rect,
        edit_clip_preview_rect,
        edit_clip_crop_rect,
        edit_clip_trim_track_rect,
        webcam_framing_box_rect,
        webcam_framing_crop_rect,
        webcam_pip_preview_rect,
        zoom_focus_box_rect,
        chat_summarize_btn,
        chat_settings_btn,
        chat_history_btn,
        chat_new_btn,
        chat_harness_pill_rect,
        topbar_update_btn,
        chat_model_pill_rect,
        chat_mode_pill_rect,
        chat_content_height,
        auto_enhance_popover_panel,
        auto_enhance_popover_controls,
        add_audio_popover_panel,
        add_audio_popover_controls,
        layout_popover_panel,
        layout_popover_header,
        layout_popover_no_camera,
        layout_popover_controls,
        nav_thumb_rect,
        nav_left_grip,
        nav_right_grip,
        media_detail_panel,
        media_detail_controls,
        media_detail_transcript_rect,
        media_detail_transcript_content_h,
        media_detail_transcript_scroll_y,
        transcript_prose_rects,
    }
}

impl EditorLayout {
    /// Clicks and drags use the same topmost control. The recording workspace
    /// draws its controls on the stage instead of in the scrollable inspector.
    pub(crate) fn inspector_control_at(
        &self,
        mode: EditorWorkspaceMode,
        x: f32,
        y: f32,
    ) -> Option<(usize, &PanelControl)> {
        if mode != EditorWorkspaceMode::Rec && !self.inspector_body_rect.contains(x, y) {
            return None;
        }
        for (index, control) in self.inspector_controls.iter().enumerate().rev() {
            if !control.rect.contains(x, y) {
                continue;
            }
            if matches!(control.visual, ControlVisual::Narration(
                crate::narration_view::Decoration::Menu | crate::narration_view::Decoration::Footer
            )) {
                return None;
            }
            if control.action != InspectorControlAction::None {
                return Some((index, control));
            }
        }
        None
    }
}

impl EditorPilotState {
    pub(crate) fn begin_inspector_slider_drag(
        &mut self,
        layout: &EditorLayout,
        x: f32,
        y: f32,
    ) -> Option<usize> {
        let (index, control) = layout.inspector_control_at(self.mode, x, y)?;
        if control.kind != PanelControlKind::Slider {
            return None;
        }
        // Arm before applying the press so the entire gesture has one undo entry.
        self.active_drag = Some(ActiveDrag::Slider { index });
        Some(index)
    }
}

/// Visual thumb radius (in logical DIP) used by slider drawing and hit-testing so dragging
/// or clicking to the visual left/right stop reliably hits exact `0.0%` and `100.0%` (`#197`).
pub const SLIDER_THUMB_RADIUS: f32 = 7.5;

pub fn slider_frac_from_x(rect: RectF, px: f32) -> f32 {
    let inset = SLIDER_THUMB_RADIUS.min(rect.width * 0.45);
    let usable = (rect.width - inset * 2.0).max(1.0);
    ((px - (rect.x + inset)) / usable).clamp(0.0, 1.0)
}

pub fn slider_value_from_x(rect: RectF, px: f32, action: &InspectorControlAction) -> Option<InspectorControlAction> {
    let frac = slider_frac_from_x(rect, px);
    match action {
        InspectorControlAction::SetBgBlur(_) => {
            Some(InspectorControlAction::SetBgBlur((frac * 100.0).round()))
        }
        InspectorControlAction::SetPadding(_) => Some(InspectorControlAction::SetPadding(frac * 100.0)),
        InspectorControlAction::SetRoundness(_) => Some(InspectorControlAction::SetRoundness(frac * 48.0)),
        InspectorControlAction::SetMotionBlur(_) => Some(InspectorControlAction::SetMotionBlur(frac * 100.0)),
        InspectorControlAction::SetLutIntensity(_) => Some(InspectorControlAction::SetLutIntensity((frac * 100.0).round())),
        InspectorControlAction::SetCamSize(_) => Some(InspectorControlAction::SetCamSize(12.0 + frac * 38.0)),
        InspectorControlAction::SetCamRoundness(_) => Some(InspectorControlAction::SetCamRoundness(frac * 100.0)),
        InspectorControlAction::SetCamBlurIntensity(_) => {
            Some(InspectorControlAction::SetCamBlurIntensity(frac * 100.0))
        }
        InspectorControlAction::SetCamChromaSensitivity(_) => {
            Some(InspectorControlAction::SetCamChromaSensitivity(frac * 100.0))
        }
        InspectorControlAction::SetOutputGain(_) => Some(InspectorControlAction::SetOutputGain(frac * 200.0)),
        InspectorControlAction::SetClipGainDb(curve, _) => Some(InspectorControlAction::SetClipGainDb(
            *curve,
            (openscreen_core::level_lane::MIN_DB
                + f64::from(frac) * (openscreen_core::level_lane::MAX_DB - openscreen_core::level_lane::MIN_DB)) as f32,
        )),
        InspectorControlAction::SetAudioTrackGainDb(_) => {
            Some(InspectorControlAction::SetAudioTrackGainDb(-36.0 + frac * 48.0))
        }
        InspectorControlAction::SetAudioTrackFadeInMs(_) => {
            Some(InspectorControlAction::SetAudioTrackFadeInMs((frac * 5000.0).round() as u32))
        }
        InspectorControlAction::SetAudioTrackFadeOutMs(_) => {
            Some(InspectorControlAction::SetAudioTrackFadeOutMs((frac * 5000.0).round() as u32))
        }
        InspectorControlAction::SetCursorSize(_) => Some(InspectorControlAction::SetCursorSize(25.0 + frac * 275.0)),
        InspectorControlAction::SetCursorMotionBlur(_) => {
            Some(InspectorControlAction::SetCursorMotionBlur(frac * 100.0))
        }
        InspectorControlAction::SetCursorClickVolumeDb(_) => {
            Some(InspectorControlAction::SetCursorClickVolumeDb(-24.0 + frac * 24.0))
        }
        InspectorControlAction::SetCaptionFontSize(_) => {
            let min = openscreen_core::captions::CAPTION_FONT_SIZE_MIN;
            let max = openscreen_core::captions::CAPTION_FONT_SIZE_MAX;
            Some(InspectorControlAction::SetCaptionFontSize(min + frac * (max - min)))
        }
        InspectorControlAction::SetCaptionPlateOpacity(_) => {
            let min = openscreen_core::captions::CAPTION_PLATE_OPACITY_MIN;
            let max = openscreen_core::captions::CAPTION_PLATE_OPACITY_MAX;
            Some(InspectorControlAction::SetCaptionPlateOpacity(min + frac * (max - min)))
        }
        InspectorControlAction::SetCaptionInsetY(_) => Some(InspectorControlAction::SetCaptionInsetY(
            frac * openscreen_core::captions::CAPTION_INSET_Y_MAX,
        )),
        InspectorControlAction::SetCaptionInsetX(_) => Some(InspectorControlAction::SetCaptionInsetX(
            frac * openscreen_core::captions::CAPTION_INSET_X_MAX,
        )),
        InspectorControlAction::SetCaptionMinWords(_) => {
            let n = (1.0 + frac * 11.0).round() as usize;
            Some(InspectorControlAction::SetCaptionMinWords(n.clamp(1, 12)))
        }
        InspectorControlAction::SetCaptionMaxWords(_) => {
            let n = (1.0 + frac * 11.0).round() as usize;
            Some(InspectorControlAction::SetCaptionMaxWords(n.clamp(1, 12)))
        }
        InspectorControlAction::SetAnnotationArrowStrokeWidth(_) => {
            Some(InspectorControlAction::SetAnnotationArrowStrokeWidth(
                (1.0 + frac * 19.0).round().clamp(1.0, 20.0),
            ))
        }
        InspectorControlAction::EditClipSetCropX(_) => Some(InspectorControlAction::EditClipSetCropX(frac * 0.9)),
        InspectorControlAction::EditClipSetCropY(_) => Some(InspectorControlAction::EditClipSetCropY(frac * 0.9)),
        InspectorControlAction::EditClipSetCropW(_) => Some(InspectorControlAction::EditClipSetCropW(0.1 + frac * 0.9)),
        InspectorControlAction::EditClipSetCropH(_) => Some(InspectorControlAction::EditClipSetCropH(0.1 + frac * 0.9)),
        _ => None,
    }
}

pub fn slider_action_for_state(
    state: &EditorPilotState,
    rect: RectF,
    px: f32,
    action: &InspectorControlAction,
) -> Option<InspectorControlAction> {
    let frac = slider_frac_from_x(rect, px) as f64;
    let orig = state.edit_clip_orig_dur_sec.max(0.5);
    match action {
        InspectorControlAction::EditClipSetStart(_) => {
            Some(InspectorControlAction::EditClipSetStart(frac * orig))
        }
        InspectorControlAction::EditClipSetEnd(_) => {
            Some(InspectorControlAction::EditClipSetEnd(frac * orig))
        }
        _ => slider_value_from_x(rect, px, action),
    }
}

/// Compute the live playhead horizontal coordinate (`playhead_x`) in `O(1)` from
/// `state.timeline_sec`, zoom, scroll, and `scrub_track` without rebuilding `EditorLayout`.
/// Timeline canvas coordinates stay strictly chronological LTR (`0:00 -> duration`) in all locales.
pub fn compute_playhead_x(state: &EditorPilotState, scrub_track: RectF, _rtl: bool) -> f32 {
    let total_dur = raw_timeline_duration_sec(&state.doc).max(1.0);
    let vis_span = (total_dur / (state.timeline_zoom.max(1.0) as f64)).max(0.25);
    let max_scroll_s = (total_dur - vis_span).max(0.0);
    let scroll_s = (state.timeline_scroll_x as f64).clamp(0.0, max_scroll_s);
    let frac = ((state.timeline_sec - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
    scrub_track.x + frac * scrub_track.width
}

pub fn scrub_sec_from_x(state: &EditorPilotState, layout: &EditorLayout, px: f32) -> f64 {
    let frac = ((px - layout.scrub_track.x) / layout.scrub_track.width.max(1.0)).clamp(0.0, 1.0) as f64;
    let total_dur = raw_timeline_duration_sec(&state.doc).max(1.0);
    let vis_span = (total_dur / (state.timeline_zoom.max(1.0) as f64)).max(0.25);
    let max_scroll_s = (total_dur - vis_span).max(0.0);
    let scroll_s = (state.timeline_scroll_x as f64).clamp(0.0, max_scroll_s);
    (scroll_s + frac * vis_span).clamp(0.0, total_dur)
}

/// Interactive hit rect for the violet map-pin playhead cap (Edit mode only).
/// Matches the cap painted in `gpu_timeline.rs` (`head_top = timeline_dock.y + toolbar_h - 4`,
/// `head_w = 16`, `head_h = 18`, padded slightly horizontally to 20 px for comfortable grabbing).
pub fn playhead_cap_rect(state: &EditorPilotState, layout: &EditorLayout) -> Option<RectF> {
    if state.mode != EditorWorkspaceMode::Edit || layout.timeline_dock.height <= 0.0 {
        return None;
    }
    let ph_x = compute_playhead_x(state, layout.scrub_track, false);
    let head_top = layout.timeline_dock.y + layout.timeline_toolbar_rect.height - 4.0;
    Some(RectF {
        x: ph_x - 10.0,
        y: head_top,
        width: 20.0,
        height: 18.0,
    })
}

/// Returns `true` when `(px, py)` hits the playhead map-pin cap or anywhere along
/// the graduated ruler band (including left/right horizontal margins so `0:00` and
/// end-of-timeline edges are always directly scrubbable).
pub fn is_timeline_ruler_scrub_hit(
    state: &EditorPilotState,
    layout: &EditorLayout,
    px: f32,
    py: f32,
) -> bool {
    if layout.timeline_dock.height <= 0.0 {
        return false;
    }
    if playhead_cap_rect(state, layout).is_some_and(|cap| cap.contains(px, py)) {
        return true;
    }
    if state.mode != EditorWorkspaceMode::Edit {
        return layout.scrub_track.contains(px, py);
    }
    if !layout.timeline_dock.contains(px, py) {
        return false;
    }
    let ruler_top_y =
        (layout.timeline_dock.y + layout.timeline_toolbar_rect.height).min(layout.scrub_track.y);
    py >= ruler_top_y && py < layout.track_viewport.y
}

/// Returns `true` when `(px, py)` falls inside the scrubbable timeline region:
/// the playhead cap, the full ruler band, or the track-lanes area above the
/// bottom navigator scrollbar (across the entire horizontal width of the dock).
/// Callers hit-test clips, pills, resize handles, layout segments/boundaries,
/// and toolbar buttons first; any remaining press here starts `TimelineScrub`.
pub fn is_timeline_empty_scrub_region(
    state: &EditorPilotState,
    layout: &EditorLayout,
    px: f32,
    py: f32,
) -> bool {
    if is_timeline_ruler_scrub_hit(state, layout, px, py) {
        return true;
    }
    if state.mode != EditorWorkspaceMode::Edit
        || layout.timeline_dock.height <= 0.0
        || !layout.timeline_dock.contains(px, py)
    {
        return false;
    }
    let ruler_top_y =
        (layout.timeline_dock.y + layout.timeline_toolbar_rect.height).min(layout.scrub_track.y);
    let nav_top_y = layout
        .nav_thumb_rect
        .map(|r| r.y - 4.0)
        .unwrap_or(layout.timeline_dock.y + layout.timeline_dock.height);
    py >= ruler_top_y && py < nav_top_y
}

/// Gap-tolerant nearest transcript prose word lookup (`#230` Fix 3.5).
/// Returns `(word_id, timeline_start_sec, clicked_on_left_half)`.
pub fn nearest_transcript_word(layout: &EditorLayout, x: f32, y: f32) -> Option<(String, f64, bool)> {
    let mut exact: Option<(String, f64, bool)> = None;
    let mut best_same_row: Option<(f32, String, f64, bool)> = None;
    let mut best_any: Option<(f32, String, f64, bool)> = None;
    for c in &layout.inspector_controls {
        if !matches!(c.visual, ControlVisual::ProseWord { .. }) {
            continue;
        }
        let InspectorControlAction::SelectTranscriptWord(ref wid, sec) = c.action else {
            continue;
        };
        let on_left = x < c.rect.x + c.rect.width * 0.5;
        if c.rect.contains(x, y) {
            exact = Some((wid.clone(), sec, on_left));
            break;
        }
        let dx = if x < c.rect.x {
            c.rect.x - x
        } else if x > c.rect.x + c.rect.width {
            x - (c.rect.x + c.rect.width)
        } else {
            0.0
        };
        if y >= c.rect.y - 4.0
            && y <= c.rect.y + c.rect.height + 6.0
            && best_same_row.as_ref().is_none_or(|b| dx < b.0)
        {
            best_same_row = Some((dx, wid.clone(), sec, on_left));
        }
        let cy = c.rect.y + c.rect.height * 0.5;
        let dy = (y - cy).abs();
        let score = dy * 4.0 + dx;
        if best_any.as_ref().is_none_or(|b| score < b.0) {
            best_any = Some((score, wid.clone(), sec, on_left));
        }
    }
    exact
        .or_else(|| best_same_row.map(|(_, id, s, l)| (id, s, l)))
        .or_else(|| best_any.map(|(_, id, s, l)| (id, s, l)))
}

pub fn ordered_transcript_word_ids(layout: &EditorLayout) -> Vec<String> {
    layout
        .inspector_controls
        .iter()
        .filter_map(|c| match &c.action {
            InspectorControlAction::SelectTranscriptWord(wid, _) => Some(wid.clone()),
            _ => None,
        })
        .collect()
}

pub fn inspector_help_popover_rect(inspector: RectF) -> RectF {
    RectF {
        x: inspector.x + 14.0,
        y: inspector.y + 44.0,
        width: (inspector.width - 28.0).max(120.0),
        height: 68.0,
    }
}

pub fn settings_sync_help_popover_rect(dialog_panel: RectF, anchor_btn: Option<RectF>) -> RectF {
    let pop_w = 340.0_f32.min((dialog_panel.width - 32.0).max(200.0));
    let pop_h = 128.0_f32;
    let (ax, ay, ah) = anchor_btn.map_or(
        (dialog_panel.x + 28.0, dialog_panel.y + 160.0, 24.0),
        |r| (r.x, r.y, r.height),
    );
    let x = safe_clamp_pos(
        ax - 12.0,
        dialog_panel.x + 16.0,
        dialog_panel.x + dialog_panel.width - pop_w - 16.0,
    );
    let below_y = ay + ah + 6.0;
    let max_y = dialog_panel.y + dialog_panel.height - pop_h - 16.0;
    let y = if below_y <= max_y {
        below_y
    } else {
        (ay - pop_h - 6.0).max(dialog_panel.y + 52.0)
    };
    RectF {
        x,
        y,
        width: pop_w,
        height: pop_h,
    }
}

/// Exact unzoomed screen anchor rect (`s_ann`) inside `viewport`, matching the compositor's
/// `padded_content_size` + clip aspect fit so preview annotation gimbal boxes hug rendered text
/// and arrows pixel-for-pixel at every padding value (`09b`, `09c`).
pub fn annotation_anchor_viewport(state: &EditorPilotState, viewport: ViewportRect) -> ViewportRect {
    if viewport.width <= 1.0 || viewport.height <= 1.0 {
        return viewport;
    }
    let even_border = state.aspect_ratio.eq_ignore_ascii_case("auto");
    let (cw, ch) = openscreen_core::scene::padded_content_size(
        viewport.width,
        viewport.height,
        state.padding_pct,
        even_border,
    );
    let active_clip = state
        .doc
        .timeline
        .clips
        .iter()
        .find(|c| state.timeline_sec >= c.timeline_start_sec && state.timeline_sec <= c.timeline_end_sec)
        .or_else(|| state.doc.timeline.clips.first());
    let crop_aspect = active_clip
        .and_then(|c| {
            let vid = state
                .doc
                .assets
                .iter()
                .find(|a| a.id == c.asset_id)
                .and_then(|a| a.video.as_ref())?;
            let cr_w = c.crop_region.map_or(1.0_f32, |r| r.width as f32).max(1e-4);
            let cr_h = c.crop_region.map_or(1.0_f32, |r| r.height as f32).max(1e-4);
            let rot = c.rotation.unwrap_or(0);
            let (sw, sh) = if rot == 90 || rot == 270 {
                (vid.height as f32 * cr_h, vid.width as f32 * cr_w)
            } else {
                (vid.width as f32 * cr_w, vid.height as f32 * cr_h)
            };
            (sh > 1e-4).then_some((sw / sh).clamp(0.1, 10.0))
        })
        .unwrap_or_else(|| (viewport.width / viewport.height.max(1.0)).clamp(0.1, 10.0));
    let box_ar = (cw / ch.max(1.0)).max(1e-4);
    let (nw, nh) = if crop_aspect > box_ar {
        (cw, (cw / crop_aspect).min(ch))
    } else {
        ((ch * crop_aspect).min(cw), ch)
    };
    ViewportRect {
        x: viewport.x + (viewport.width - nw) * 0.5,
        y: viewport.y + (viewport.height - nh) * 0.5,
        width: nw.max(1.0),
        height: nh.max(1.0),
        scale: viewport.scale,
    }
}

/// Project active annotations using each annotation's true compositor anchor rect:
/// screen-space annotations sit inside `s_ann` (`annotation_anchor_viewport`),
/// while `space: "frame"` overlays (e.g., auto-captions) span the full `viewport`.
pub fn project_editor_overlays(state: &EditorPilotState, viewport: ViewportRect) -> Vec<OverlayHitBox> {
    let all_frame = project_overlays_at_time(&state.doc, state.timeline_sec, viewport);
    let anchor = annotation_anchor_viewport(state, viewport);
    let all_screen = project_overlays_at_time(&state.doc, state.timeline_sec, anchor);
    all_frame
        .into_iter()
        .zip(all_screen)
        .map(|(frame_ov, screen_ov)| {
            let is_frame = state
                .doc
                .annotations
                .iter()
                .find(|a| a.id == frame_ov.id)
                .is_some_and(|a| a.space.as_deref() == Some("frame"));
            if is_frame {
                frame_ov
            } else {
                screen_ov
            }
        })
        .collect()
}

/// Computes the exact on-stage rectangle of the Picture-in-Picture webcam bubble when active,
/// matching `win_gpu.rs` preview rendering so direct preview PiP dragging stays pixel-aligned.
pub fn compute_preview_webcam_pip_rect(
    state: &EditorPilotState,
    viewport: ViewportRect,
) -> Option<RectF> {
    if state.cam_layout_preset != CamLayoutPreset::PictureInPicture || !state.cam_pip_enabled {
        return None;
    }
    if viewport.width < 80.0 || viewport.height < 60.0 {
        return None;
    }
    let pad_frac = (state.padding_pct / 100.0).clamp(0.0, 0.35);
    let win_w = (viewport.width * (1.0 - pad_frac * 2.0)).max(80.0);
    let win_h = (viewport.height * (1.0 - pad_frac * 2.0)).max(60.0);
    let win_rect = RectF {
        x: viewport.x + (viewport.width - win_w) * 0.5,
        y: viewport.y + (viewport.height - win_h) * 0.5,
        width: win_w,
        height: win_h,
    };
    let active_zoom = state
        .doc
        .zoom_ranges
        .iter()
        .find(|z| state.timeline_sec * 1000.0 >= z.start_ms && state.timeline_sec * 1000.0 <= z.end_ms);
    let zoom_scale = active_zoom.map_or(1.0_f32, |z| {
        openscreen_core::scene::effective_zoom_scale(z.depth, z.custom_scale) as f32
    });
    let frac = (state.cam_size_pct / 100.0).clamp(0.12, 0.50);
    let reactive = if state.cam_reactive_zoom && zoom_scale > 1.05 {
        0.72
    } else {
        1.0
    };
    let mut pip_w = safe_clamp_size(win_rect.width * frac * reactive, 56.0, win_rect.width * 0.48);
    let mut pip_h = if state.cam_mask_shape == CamMaskShape::Square {
        pip_w
    } else {
        pip_w * 0.66
    };
    if pip_h > win_rect.height * 0.46 {
        pip_h = win_rect.height * 0.46;
        if state.cam_mask_shape == CamMaskShape::Square {
            pip_w = pip_h;
        }
    }
    let margin = 14.0;
    let top_pad = if state.frame_style != FrameStyleKind::None {
        34.0
    } else {
        margin
    };
    let (ax, ay) = state.cam_anchor.fractions();
    let px = win_rect.x + margin + ax * (win_rect.width - pip_w - margin * 2.0).max(0.0);
    let py = win_rect.y + top_pad + ay * (win_rect.height - pip_h - top_pad - margin).max(0.0);
    Some(RectF {
        x: px,
        y: py,
        width: pip_w,
        height: pip_h,
    })
}

/// Snap a preview pointer position to the closest of the 8 perimeter [`CamAnchorKind`] positions.
pub fn nearest_cam_anchor(viewport: RectF, px: f32, py: f32) -> CamAnchorKind {
    let nx = ((px - viewport.x) / viewport.width.max(1.0)).clamp(0.0, 1.0);
    let ny = ((py - viewport.y) / viewport.height.max(1.0)).clamp(0.0, 1.0);
    const ANCHORS: [CamAnchorKind; 8] = [
        CamAnchorKind::TopLeft,
        CamAnchorKind::Top,
        CamAnchorKind::TopRight,
        CamAnchorKind::Left,
        CamAnchorKind::Right,
        CamAnchorKind::BottomLeft,
        CamAnchorKind::Bottom,
        CamAnchorKind::BottomRight,
    ];
    let mut best = CamAnchorKind::BottomRight;
    let mut best_d2 = f32::INFINITY;
    for anchor in ANCHORS {
        let (ax, ay) = anchor.fractions();
        let dx = nx - ax;
        let dy = ny - ay;
        let d2 = dx * dx + dy * dy;
        if d2 < best_d2 {
            best_d2 = d2;
            best = anchor;
        }
    }
    best
}

/// Hit-test visible Preview annotation overlays for resize handles (on the selected annotation)
/// or interior move drag (on any active overlay, top z-order first).
pub fn hit_test_preview_annotation(
    overlays: &[OverlayHitBox],
    selected_id: Option<&str>,
    px: f32,
    py: f32,
) -> Option<(String, CropHandleKind)> {
    if let Some(ov) = selected_id.and_then(|sel| overlays.iter().rev().find(|o| o.id == sel)) {
        let corners_only = annotation_has_corners_only(ov);
        if let Some(handle) =
            hit_test_crop_handles(annotation_gimbal_rect(ov), px, py, corners_only)
        {
            return Some((ov.id.clone(), handle));
        }
    }
    overlays
        .iter()
        .rev()
        .find(|ov| annotation_gimbal_rect(ov).contains(px, py))
        .map(|ov| (ov.id.clone(), CropHandleKind::Move))
}

/// Single source of truth for non-scrolling fixed chrome controls inside modal dialogs
/// (used by both hit-testing/cursor clipping and GPU clipped-body painting).
pub fn is_dialog_fixed_control(ctrl_id: &str) -> bool {
    ctrl_id == "dlg.closeX"
        || ctrl_id.starts_with("tr.review.")
        || ctrl_id == "dlg.set.back"
        || ctrl_id.starts_with("dlg.set.tab.")
        || ctrl_id == "dlg.sc.reset"
        || ctrl_id == "dlg.sc.cancel"
        || ctrl_id == "dlg.sc.save"
        || ctrl_id.starts_with("dlg.ch.")
        || ctrl_id.starts_with("dlg.unsaved.")
        || ctrl_id.starts_with("dlg.op.search")
        || ctrl_id.starts_with("dlg.op.browse")
        || ctrl_id.starts_with("dlg.op.cancel")
        || ctrl_id.starts_with("dlg.np.")
        || ctrl_id.starts_with("dlg.mr.dir")
        || ctrl_id.starts_with("dlg.mr.chg")
        || ctrl_id.starts_with("dlg.mr.opn")
        || ctrl_id.starts_with("dlg.mr.ref")
        || ctrl_id.starts_with("dlg.mr.sel")
        || ctrl_id.starts_with("dlg.mr.delSel")
        || ctrl_id.starts_with("dlg.mr.confirm")
        || ctrl_id.starts_with("dlg.mr.cancel")
        || ctrl_id.starts_with("dlg.mr.reset")
        || ctrl_id.starts_with("dlg.mr.close")
        || ctrl_id.starts_with("dlg.about.")
        || ctrl_id.starts_with("src.tab.")
        || ctrl_id == "src.cancel"
        || ctrl_id == "src.refresh"
        || ctrl_id == "dlg.elg.back"
        || ctrl_id == "dlg.elg.close"
        || ctrl_id == "dlg.cancel"
        || ctrl_id == "dlg.cancelExport"
        || ctrl_id == "dlg.confirm"
        || ctrl_id == "dlg.exportActionCopy"
        || ctrl_id == "dlg.exportActionDrive"
        || ctrl_id == "dlg.exportActionYouTube"
        || ctrl_id == "dlg.exportCancelShare"
}

pub fn is_dialog_control_clipped(ctrl_id: &str, body_rect: Option<RectF>, px: f32, py: f32) -> bool {
    if is_dialog_fixed_control(ctrl_id) {
        return false;
    }
    body_rect.is_some_and(|body_r| !body_r.contains(px, py))
}

pub fn is_chat_control_clipped(ctrl_id: &str, chat_messages_rect: RectF, px: f32, py: f32) -> bool {
    let is_scrolled_feed_ctrl = ctrl_id.starts_with("chat.copy.")
        || ctrl_id.starts_with("chat.revert.")
        || ctrl_id.starts_with("chat.thought.")
        || ctrl_id.starts_with("chat.tool.")
        || ctrl_id.starts_with("chat.wiz.");
    is_scrolled_feed_ctrl && !chat_messages_rect.contains(px, py)
}

/// What the empty preview offers: its card, then record, import and open.
pub(crate) fn empty_stage(
    state: &EditorPilotState,
    layout: &EditorLayout,
) -> Option<(RectF, [UiAutomationNode; 3])> {
    if state.mode != EditorWorkspaceMode::Edit || !state.doc.timeline.clips.is_empty() {
        return None;
    }
    let vp = layout.viewport;
    let (width, height) = ((vp.width - 32.0).clamp(240.0, 420.0), 146.0);
    let card = RectF {
        x: vp.x + (vp.width - width) * 0.5,
        y: vp.y + (vp.height - height) * 0.5,
        width,
        height,
    };
    let half = (width - 40.0) * 0.5;
    let button = |id: &str, key: &str, name: &str, x: f32, y: f32, width: f32| UiAutomationNode {
        automation_id: id.into(),
        role: UiaRole::Button,
        name: state.tr(key, name).into(),
        locale: state.locale.clone(),
        rtl: layout.rtl,
        bounds: RectF { x: card.x + x, y: card.y + y, width, height: if y < 100.0 { 32.0 } else { 26.0 } },
        value: None,
        children: Vec::new(),
    };
    Some((card, [
        button("stage.record", "editor.emptyState.recordButton", "Record your screen", 16.0, 68.0, half),
        button("stage.import", "editor.emptyState.importVideoButton", "Import video", 24.0 + half, 68.0, half),
        button("stage.open", "editor.emptyState.loadProjectButton", "Open project", 16.0, 106.0, width - 32.0),
    ]))
}

pub fn hit_test_editor_ui(
    state: &EditorPilotState,
    layout: &EditorLayout,
    px: f32,
    py: f32,
) -> Option<UiControlHit> {
    if state.divider_at(layout, px, py).is_some() {
        return None;
    }
    // 0. Open native dropdown / right-click context menu has highest priority above panels & dialogs (`B-1..B-12`, `D-12`).
    if let Some(ref dd) = state.open_dropdown {
        if let Some(idx) = dd.hit_test(layout.width, layout.height, px, py) {
            return Some(UiControlHit::DropdownOption(idx));
        }
        if dd
            .panel_rect(layout.width, layout.height)
            .contains(px, py)
        {
            return None;
        }
        return Some(UiControlHit::DismissDropdown);
    }

    // 0b. Floating 216px ColorField / Custom Gradient popover (`#229`).
    if let Some(ref cp) = state.color_picker {
        let g = cp.geometry(layout.width, layout.height, layout.rtl);
        if let Some(r) = g.mode_toggle_rect {
            if r.contains(px, py) {
                return Some(UiControlHit::ColorPickerHit(ColorPickerHitKind::ToggleTwoStop));
            }
        }
        if let Some(r) = g.stop1_btn_rect {
            if r.contains(px, py) {
                return Some(UiControlHit::ColorPickerHit(ColorPickerHitKind::SelectStop(0)));
            }
        }
        if let Some(r) = g.stop2_btn_rect {
            if r.contains(px, py) {
                return Some(UiControlHit::ColorPickerHit(ColorPickerHitKind::SelectStop(1)));
            }
        }
        if let Some(r) = g.angle_btn_rect {
            if r.contains(px, py) {
                return Some(UiControlHit::ColorPickerHit(ColorPickerHitKind::CycleAngle));
            }
        }
        if g.hex_input_rect.contains(px, py) {
            return Some(UiControlHit::ColorPickerHit(ColorPickerHitKind::HexInput));
        }
        for (idx, (r, _, _)) in g.preset_rects.iter().enumerate() {
            if r.contains(px, py) {
                return Some(UiControlHit::ColorPickerHit(ColorPickerHitKind::Preset(idx)));
            }
        }
        if g.panel.contains(px, py) {
            return None;
        }
        return Some(UiControlHit::ColorPickerHit(ColorPickerHitKind::Dismiss));
    }

    // 1. Modals block background hits when open
    if let Some(dialog_rect) = layout.dialog_panel {
        if state.dialog == ActiveDialog::Settings && state.settings_sync_help_open {
            let anchor = layout
                .dialog_controls
                .iter()
                .find(|c| c.id == "dlg.set.tts.syncHelp")
                .map(|c| c.rect);
            if anchor.is_some_and(|r| r.contains(px, py)) {
                return Some(UiControlHit::PanelControl(
                    InspectorControlAction::ToggleSettingsSyncHelp,
                ));
            }
            if settings_sync_help_popover_rect(dialog_rect, anchor).contains(px, py) {
                return None;
            }
        }
        for ctrl in &layout.dialog_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                if is_dialog_control_clipped(&ctrl.id, layout.dialog_body_rect, px, py) {
                    continue;
                }
                if ctrl.kind == PanelControlKind::Slider {
                    if let Some(updated) = slider_action_for_state(state, ctrl.rect, px, &ctrl.action) {
                        return Some(UiControlHit::PanelControl(updated));
                    }
                }
                return Some(UiControlHit::PanelControl(ctrl.action.clone()));
            }
        }
        if !dialog_rect.contains(px, py) {
            if (state.dialog == ActiveDialog::Export
                && (state.export_is_busy() || state.share_is_busy()))
                || (state.dialog == ActiveDialog::EditClip && state.edit_clip_is_dirty())
                || matches!(state.dialog, ActiveDialog::UnsavedChanges)
            {
                return None;
            }
            if state.dialog == ActiveDialog::Export && state.export_phase != ExportPhase::Idle {
                return Some(UiControlHit::PanelControl(
                    InspectorControlAction::DialogEditExportSettings,
                ));
            }
            if state.dialog == ActiveDialog::Shortcuts {
                return Some(UiControlHit::PanelControl(
                    InspectorControlAction::ShortcutsCancelDraft,
                ));
            }
            return Some(UiControlHit::OpenDialog(ActiveDialog::None));
        }
        return None;
    }

    // 1a-0. Timeline Auto-Enhance Popover (`CHK-6`)
    if let Some(ae_rect) = layout.auto_enhance_popover_panel {
        for ctrl in &layout.auto_enhance_popover_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                return Some(UiControlHit::PanelControl(ctrl.action.clone()));
            }
        }
        let on_ae_tool = layout
            .timeline_tools
            .iter()
            .find(|(k, _)| *k == TimelineToolKind::AutoEnhance)
            .is_some_and(|(_, r)| r.contains(px, py));
        if !ae_rect.contains(px, py) && !on_ae_tool {
            return Some(UiControlHit::DismissAutoEnhancePopover);
        }
        if ae_rect.contains(px, py) {
            return None;
        }
    }

    // 1a-0b. Timeline Add Audio Popover (`tl.add_audio_menu`: Import Audio File + Record Voiceover)
    if let Some(aa_rect) = layout.add_audio_popover_panel {
        for ctrl in &layout.add_audio_popover_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                return Some(UiControlHit::PanelControl(ctrl.action.clone()));
            }
        }
        let on_audio_tool = layout
            .timeline_tools
            .iter()
            .find(|(k, _)| *k == TimelineToolKind::AddAudio)
            .is_some_and(|(_, r)| r.contains(px, py));
        if !aa_rect.contains(px, py) && !on_audio_tool {
            return Some(UiControlHit::DismissAddAudioPopover);
        }
        if aa_rect.contains(px, py) {
            return None;
        }
    }

    // 1a-1. Timeline Change Layout Popover (`LayoutChangeMenu`, `#198.3`, `#199`)
    if let Some(lp_rect) = layout.layout_popover_panel {
        for ctrl in &layout.layout_popover_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                return Some(UiControlHit::PanelControl(ctrl.action.clone()));
            }
        }
        let on_layout_tool = layout
            .timeline_tools
            .iter()
            .find(|(k, _)| *k == TimelineToolKind::ChangeLayout)
            .is_some_and(|(_, r)| r.contains(px, py));
        if !lp_rect.contains(px, py) && !on_layout_tool {
            return Some(UiControlHit::DismissLayoutPopover);
        }
        if lp_rect.contains(px, py) {
            return None;
        }
    }

    // 1b. Portalled "Choose a clip to edit" popover blocks background hits when open
    if let Some(cp_rect) = layout.clip_picker_panel {
        for ctrl in &layout.clip_picker_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                return Some(UiControlHit::PanelControl(ctrl.action.clone()));
            }
        }
        if !cp_rect.contains(px, py) && !layout.rail_edit_clip_btn.contains(px, py) {
            return Some(UiControlHit::OpenEditClip(None));
        }
    }

    // 2. AppMenu & Style Presets Popovers block background hits when open
    if let Some(menu_rect) = layout.app_menu_panel {
        for (act, _, rect, _) in &layout.app_menu_items {
            if rect.contains(px, py) {
                return Some(UiControlHit::AppMenuItem(*act));
            }
        }
        if !menu_rect.contains(px, py) && !layout.brand_menu_btn.contains(px, py) {
            return Some(UiControlHit::AppMenuItem(AppMenuAction::CloseMenu));
        }
        if menu_rect.contains(px, py) {
            return None;
        }
    }
    if let Some(pm_rect) = layout.presets_menu_panel {
        for ctrl in &layout.presets_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                return Some(UiControlHit::PanelControl(ctrl.action.clone()));
            }
        }
        for (idx, _, rect) in &layout.presets_menu_items {
            if rect.contains(px, py) {
                return Some(UiControlHit::ApplyPreset(*idx));
            }
        }
        if !pm_rect.contains(px, py) && !layout.presets_btn.contains(px, py) {
            return Some(UiControlHit::TogglePresetsMenu);
        }
    }

    // 3. TopBar
    if layout.chat_toggle_btn.width > 0.0 && layout.chat_toggle_btn.contains(px, py) {
        return Some(UiControlHit::ToggleChatPanel);
    }
    if layout.brand_menu_btn.contains(px, py) {
        return Some(UiControlHit::ToggleAppMenu);
    }
    if layout.mode_media_btn.contains(px, py) {
        return Some(UiControlHit::SetMode(EditorWorkspaceMode::Media));
    }
    if layout.mode_edit_btn.contains(px, py) {
        return Some(UiControlHit::SetMode(EditorWorkspaceMode::Edit));
    }
    if layout.mode_rec_btn.contains(px, py) {
        return Some(UiControlHit::SetMode(EditorWorkspaceMode::Rec));
    }
    if layout.topbar_update_btn.width > 0.0 && layout.topbar_update_btn.contains(px, py) {
        return Some(UiControlHit::UpdateAvailableClick);
    }
    if layout.undo_btn.contains(px, py) {
        return state.history.can_undo().then_some(UiControlHit::Undo);
    }
    if layout.redo_btn.contains(px, py) {
        return state.history.can_redo().then_some(UiControlHit::Redo);
    }
    if layout.presets_btn.contains(px, py) {
        return Some(UiControlHit::TogglePresetsMenu);
    }
    if layout.settings_btn.width > 0.0 && layout.settings_btn.contains(px, py) {
        let next = if state.dialog == ActiveDialog::Settings {
            ActiveDialog::None
        } else {
            ActiveDialog::Settings
        };
        return Some(UiControlHit::OpenDialog(next));
    }
    if layout.locale_btn.width > 0.0 && layout.locale_btn.contains(px, py) {
        return Some(UiControlHit::OpenLocaleDropdown);
    }
    if layout.win_min_btn.contains(px, py) {
        return Some(UiControlHit::WindowCaption(WindowCaptionAction::Minimize));
    }
    if layout.win_max_btn.contains(px, py) {
        return Some(UiControlHit::WindowCaption(WindowCaptionAction::MaximizeToggle));
    }
    if layout.win_close_btn.contains(px, py) {
        return Some(UiControlHit::WindowCaption(WindowCaptionAction::Close));
    }
    if layout.export_btn.contains(px, py) {
        if state.doc.timeline.clips.is_empty() && state.dialog != ActiveDialog::Export {
            return None;
        }
        let next = if state.dialog == ActiveDialog::Export {
            ActiveDialog::None
        } else {
            ActiveDialog::Export
        };
        return Some(UiControlHit::OpenDialog(next));
    }

    // 4. Left ChatStripPanel & TopBar Editable Inputs
    if layout.project_badge_rect.contains(px, py) {
        return Some(UiControlHit::FocusInput(InputFocusTarget::ProjectTitle));
    }
    if layout.chat_panel.is_some() {
        if layout.chat_close_btn.width > 0.0 && layout.chat_close_btn.contains(px, py) {
            return Some(UiControlHit::CloseChatPanel);
        }
        if layout.chat_harness_pill_rect.width > 0.0
            && layout.chat_harness_pill_rect.contains(px, py)
        {
            return Some(UiControlHit::ChatHarnessPill);
        }
        if layout.chat_settings_btn.contains(px, py) {
            return Some(UiControlHit::OpenDialog(ActiveDialog::Settings));
        }
        if layout.chat_history_btn.contains(px, py) {
            return Some(UiControlHit::PanelControl(InspectorControlAction::OpenChatHistory));
        }
        if layout.chat_new_btn.contains(px, py) {
            return Some(UiControlHit::PanelControl(InspectorControlAction::ChatNewConversation));
        }
        if layout.chat_summarize_btn.width > 0.0 && layout.chat_summarize_btn.contains(px, py) {
            return Some(UiControlHit::PanelControl(InspectorControlAction::ChatSummarize));
        }
        for ctrl in layout.chat_controls.iter().rev() {
            if ctrl.rect.contains(px, py)
                && ctrl.action != InspectorControlAction::None
                && !is_chat_control_clipped(&ctrl.id, layout.chat_messages_rect, px, py)
            {
                return Some(UiControlHit::PanelControl(ctrl.action.clone()));
            }
        }
        if layout.chat_send_btn.contains(px, py) {
            return Some(UiControlHit::SendChat);
        }
        if layout.chat_mode_pill_rect.width > 0.0 && layout.chat_mode_pill_rect.contains(px, py) {
            return Some(UiControlHit::ChatModePill);
        }
        if layout.chat_model_pill_rect.width > 0.0 && layout.chat_model_pill_rect.contains(px, py) {
            return Some(UiControlHit::ChatModelPill);
        }
        if layout.chat_input_rect.contains(px, py) {
            return Some(UiControlHit::FocusInput(InputFocusTarget::ChatInput));
        }
    }

    // 5. Right FloatingInspector Rail + Header + Clipped Scrollable Controls
    for &(facet, rect) in &layout.inspector_facet_btns {
        if rect.contains(px, py) {
            return Some(UiControlHit::SelectFacet(facet));
        }
    }
    if state.mode == EditorWorkspaceMode::Edit && layout.inspector.width > 0.0 {
        if layout.inspector_help_btn.width > 0.0 && layout.inspector_help_btn.contains(px, py) {
            return Some(UiControlHit::ToggleInspectorHelp);
        }
        if state.help_popover_open
            && inspector_help_popover_rect(layout.inspector).contains(px, py)
        {
            return None;
        }
        if let Some(act_btn) = layout.inspector_header_action_btn {
            if act_btn.contains(px, py) {
                if state.selection_pane() {
                    return Some(UiControlHit::PanelControl(InspectorControlAction::ClearSelection));
                }
                let target_tab = if state.transcript_subtab == TranscriptSubtab::Captions {
                    TranscriptSubtab::Transcript
                } else {
                    TranscriptSubtab::Captions
                };
                return Some(UiControlHit::PanelControl(
                    InspectorControlAction::SetTranscriptSubtab(target_tab),
                ));
            }
        }
        if let Some(set_btn) = layout.inspector_settings_btn {
            if set_btn.contains(px, py) {
                return Some(UiControlHit::PanelControl(
                    InspectorControlAction::OpenVoiceSettings,
                ));
            }
        }
        if layout.inspector_collapse_btn.width > 0.0 && layout.inspector_collapse_btn.contains(px, py) {
            return Some(UiControlHit::ToggleInspectorOpen);
        }
    }
    if state.mode == EditorWorkspaceMode::Edit && layout.rail_edit_clip_btn.contains(px, py) {
        return Some(UiControlHit::OpenEditClip(None));
    }
    if let Some((_, ctrl)) = layout.inspector_control_at(state.mode, px, py) {
        if ctrl.kind == PanelControlKind::Slider {
            if let Some(updated) = slider_action_for_state(state, ctrl.rect, px, &ctrl.action) {
                return Some(UiControlHit::PanelControl(updated));
            }
        }
        return Some(UiControlHit::PanelControl(ctrl.action.clone()));
    }

    // 6. Media & Rec stage hits
    if let Some((_, [record, import, open])) = empty_stage(state, layout) {
        if record.bounds.contains(px, py) {
            return Some(UiControlHit::SetMode(EditorWorkspaceMode::Rec));
        }
        if import.bounds.contains(px, py) {
            return Some(UiControlHit::MediaImport);
        }
        if open.bounds.contains(px, py) {
            return Some(UiControlHit::AppMenuItem(AppMenuAction::OpenProject));
        }
    }
    if state.mode == EditorWorkspaceMode::Media {
        if let Some(dp) = layout.media_detail_panel {
            if dp.contains(px, py) {
                for ctrl in &layout.media_detail_controls {
                    if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                        return Some(UiControlHit::PanelControl(ctrl.action.clone()));
                    }
                }
                return None;
            }
        }
        if layout.media_stt_lang_btn.width > 0.0 && layout.media_stt_lang_btn.contains(px, py) {
            return Some(UiControlHit::MediaTranscriptLangDropdown);
        }
        if layout.media_regen_btn.width > 0.0 && layout.media_regen_btn.contains(px, py) {
            return (!state.narration.generating()).then_some(UiControlHit::MediaRegenerateTranscript);
        }
        if layout.media_search_rect.contains(px, py) {
            return Some(UiControlHit::FocusInput(InputFocusTarget::MediaSearch));
        }
        if layout.media_grid.visible(layout.media_vocab_rect).is_some_and(|r| r.contains(px, py)) {
            return Some(UiControlHit::FocusInput(InputFocusTarget::SttVocabulary));
        }
        if layout.media_grid.visible(layout.media_import_btn).is_some_and(|r| r.contains(px, py)) {
            return Some(UiControlHit::MediaImport);
        }
        if let Some(id) = layout.media_card_at(px, py) {
            return Some(UiControlHit::MediaSelectAsset(id.to_owned()));
        }
    } else if state.mode == EditorWorkspaceMode::Rec {
        if layout.rec_source_pill.contains(px, py) {
            return Some(UiControlHit::PanelControl(
                InspectorControlAction::OpenRecordSourcePicker,
            ));
        }
        if layout.rec_add_to_project_btn.contains(px, py) {
            return Some(UiControlHit::RecAddToCurrentProject);
        }
        if layout.rec_new_recording_btn.contains(px, py) {
            return Some(UiControlHit::RecNewRecording);
        }
        if layout.rec_cancel_btn.contains(px, py) {
            return Some(UiControlHit::RecCancel);
        }
    }

    // 7. Timeline Toolbar, Transport, Ruler & Pills
    for &(kind, rect) in &layout.timeline_tools {
        if rect.contains(px, py) {
            return Some(UiControlHit::TimelineTool(kind));
        }
    }
    if layout.timeline_zoom_out_btn.width > 0.0 && layout.timeline_zoom_out_btn.contains(px, py) {
        return Some(UiControlHit::TimelineZoomOut);
    }
    if layout.timeline_zoom_fit_btn.width > 0.0 && layout.timeline_zoom_fit_btn.contains(px, py) {
        return Some(UiControlHit::TimelineZoomFit);
    }
    if layout.timeline_zoom_in_btn.width > 0.0 && layout.timeline_zoom_in_btn.contains(px, py) {
        return Some(UiControlHit::TimelineZoomIn);
    }
    if layout.transport_play_btn.contains(px, py) {
        return Some(UiControlHit::PlayPause);
    }
    for mkr in &layout.timeline_markers {
        if mkr.rect.contains(px, py) {
            return Some(UiControlHit::TimelineMarker {
                id: mkr.id.clone(),
                raw_sec: mkr.raw_sec,
            });
        }
    }
    if layout.transport_timecode_rect.contains(px, py) {
        return Some(UiControlHit::TransportClockToggle);
    }
    if playhead_cap_rect(state, layout).is_some_and(|cap| cap.contains(px, py))
        || layout.scrub_track.contains(px, py)
    {
        return Some(UiControlHit::ScrubToSec(scrub_sec_from_x(state, layout, px)));
    }
    if !layout.track_viewport.contains(px, py) {
        return hit_test_overlays(&layout.overlays, px, py)
            .map(|overlay| UiControlHit::Overlay(overlay.id.clone()));
    }
    // Check LayoutLane boundary handles first (so dragging adjacent transition wins over segment click)
    for seg in &layout.layout_segments {
        if let Some(bh) = seg.boundary_handle {
            if bh.contains(px, py) {
                return Some(UiControlHit::LayoutBoundaryHandle {
                    segment_id: seg.id.clone(),
                    start_sec: seg.start_sec,
                });
            }
        }
    }
    for seg in &layout.layout_segments {
        if seg.rect.contains(px, py) {
            return Some(UiControlHit::TimelinePill {
                id: seg.id.clone(),
                kind: TimelinePillKind::Layout,
            });
        }
    }
    // The strip above the curves, and a muted curve, belong to the clip.
    if let Some(lane) = layout.level_at(px, py).filter(|l| l.spot(px.into(), py.into()).is_some()) {
        let (id, kind) = level_pill(&lane.target);
        return Some(UiControlHit::TimelinePill { id: id.to_owned(), kind });
    }
    for pill in layout.pills.iter().rev() {
        if pill.kind == TimelinePillKind::Clip {
            if clip_delete_badge_rect(pill.rect)
                .is_some_and(|b| b.contains(px, py))
            {
                return Some(UiControlHit::DeleteClip(pill.id.clone()));
            }
            if clip_edit_badge_rect(pill.rect).is_some_and(|b| b.contains(px, py)) {
                return Some(UiControlHit::OpenEditClip(Some(pill.id.clone())));
            }
        }
        if pill_expanded_hit(pill.rect, pill.kind, px, py) {
            return Some(UiControlHit::TimelinePill {
                id: pill.id.clone(),
                kind: pill.kind,
            });
        }
    }
    None
}

/// A button of the bar above the selected part of a level line.
#[derive(Debug, Clone, PartialEq)]
pub struct LevelStretchButton {
    pub edit: openscreen_core::level_lane::LevelEdit,
    pub label: String,
    pub enabled: bool,
    pub rect: RectF,
}

/// The pill that carries a level line.
pub fn level_pill(target: &openscreen_core::level_lane::LevelTarget) -> (&str, TimelinePillKind) {
    use openscreen_core::level_lane::LevelTarget;
    match target {
        LevelTarget::Clip { clip_id, .. } => (clip_id, TimelinePillKind::Clip),
        LevelTarget::Track { track_id } => (track_id, TimelinePillKind::Audio),
    }
}

impl EditorLayout {
    pub fn level_at(&self, px: f32, py: f32) -> Option<&openscreen_core::level_lane::LevelLane> {
        // The other modes show the curves without their lines.
        self.levels.iter().filter(|_| self.levels_live).find(|l| self.track_viewport.contains(px, py) && l.contains(px.into(), py.into()))
    }
}

fn level_cursor(spot: openscreen_core::level_lane::LevelSpot) -> NativeCursorKind {
    use openscreen_core::level_lane::LevelSpot;
    match spot {
        LevelSpot::Speaker => NativeCursorKind::Hand,
        LevelSpot::Line | LevelSpot::End => NativeCursorKind::ResizeNs,
        LevelSpot::Key => NativeCursorKind::GrabMove,
        LevelSpot::Side => NativeCursorKind::ResizeEw,
        LevelSpot::Add => NativeCursorKind::Cross,
    }
}

fn cursor_for_crop_handle(handle: CropHandleKind) -> NativeCursorKind {
    match handle {
        CropHandleKind::Nw | CropHandleKind::Se => NativeCursorKind::ResizeNwse,
        CropHandleKind::Ne | CropHandleKind::Sw => NativeCursorKind::ResizeNesw,
        CropHandleKind::N | CropHandleKind::S => NativeCursorKind::ResizeNs,
        CropHandleKind::W | CropHandleKind::E => NativeCursorKind::ResizeEw,
        CropHandleKind::Move => NativeCursorKind::GrabMove,
    }
}

/// Resolve the OS native cursor shape (`Arrow`, `Hand`, `ResizeEw`, `ResizeNs`, `ResizeNwse`,
/// `ResizeNesw`, `GrabMove`, `TextIbeam`) across TopBar, Inspector, Modals, Inputs, and Timeline.
pub fn resolve_editor_cursor(
    state: &EditorPilotState,
    layout: &EditorLayout,
    px: f32,
    py: f32,
) -> NativeCursorKind {
    if let Some(ref drag) = state.active_drag {
        return match drag {
            ActiveDrag::TimelinePillResizeLeft { .. }
            | ActiveDrag::TimelinePillResizeRight { .. }
            | ActiveDrag::TimelineAudioSlip { .. }
            | ActiveDrag::LayoutBoundary { .. }
            | ActiveDrag::TimelineScrub
            | ActiveDrag::TimelineNav {
                mode: TimelineNavDragMode::ResizeLeft | TimelineNavDragMode::ResizeRight,
                ..
            }
            | ActiveDrag::Slider { .. }
            | ActiveDrag::DialogSlider { .. }
            | ActiveDrag::ColorPickerHue => NativeCursorKind::ResizeEw,
            ActiveDrag::PanelResize(drag) => drag.panel.cursor(),
            ActiveDrag::ColorPickerSv => NativeCursorKind::Hand,
            ActiveDrag::Level(drag) => level_cursor(drag.hint().map_or(drag.spot, |h| h.spot)),
            ActiveDrag::TimelinePillMove { .. }
            | ActiveDrag::TimelineNav {
                mode: TimelineNavDragMode::Pan,
                ..
            }
            | ActiveDrag::ClipReorder(_)
            | ActiveDrag::ZoomFocus { .. }
            | ActiveDrag::PreviewWebcamPip { .. }
            | ActiveDrag::MediaCardDrag { .. }
            | ActiveDrag::MediaScroll { .. } => NativeCursorKind::GrabMove,
            ActiveDrag::TranscriptProseSelect { .. }
            | ActiveDrag::InlineTextSelect { .. }
            | ActiveDrag::TextInputSelect(_) => NativeCursorKind::TextIbeam,
            ActiveDrag::EditClipCrop { handle, .. }
            | ActiveDrag::WebcamFraming { handle, .. }
            | ActiveDrag::PreviewAnnotation { handle, .. } => cursor_for_crop_handle(*handle),
            ActiveDrag::EditClipTrim { handle, .. } => match handle {
                EditClipTrimHandle::Start | EditClipTrimHandle::End => NativeCursorKind::ResizeEw,
                EditClipTrimHandle::Playhead => NativeCursorKind::Hand,
            },
        };
    }

    if let Some(ref dd) = state.open_dropdown {
        if dd
            .hit_test(layout.width, layout.height, px, py)
            .is_some()
        {
            return NativeCursorKind::Hand;
        }
        return NativeCursorKind::Arrow;
    }

    if let Some(ref cp) = state.color_picker {
        let g = cp.geometry(layout.width, layout.height, layout.rtl);
        if g.hex_input_rect.contains(px, py) {
            return NativeCursorKind::TextIbeam;
        }
        if g.sv_rect.contains(px, py)
            || g.hue_rect.contains(px, py)
            || g.preset_rects.iter().any(|(r, _, _)| r.contains(px, py))
            || g.mode_toggle_rect.is_some_and(|r| r.contains(px, py))
            || g.stop1_btn_rect.is_some_and(|r| r.contains(px, py))
            || g.stop2_btn_rect.is_some_and(|r| r.contains(px, py))
            || g.angle_btn_rect.is_some_and(|r| r.contains(px, py))
        {
            return NativeCursorKind::Hand;
        }
        return NativeCursorKind::Arrow;
    }

    if let Some(dialog_rect) = layout.dialog_panel {
        if state.dialog == ActiveDialog::Settings && state.settings_sync_help_open {
            let anchor = layout
                .dialog_controls
                .iter()
                .find(|c| c.id == "dlg.set.tts.syncHelp")
                .map(|c| c.rect);
            if anchor.is_some_and(|r| r.contains(px, py)) {
                return NativeCursorKind::Hand;
            }
            if settings_sync_help_popover_rect(dialog_rect, anchor).contains(px, py) {
                return NativeCursorKind::Arrow;
            }
        }
        if state.dialog == ActiveDialog::EditClip {
            if let Some(crop_r) = layout.edit_clip_crop_rect {
                if let Some(handle) = hit_test_crop_handles(crop_r, px, py, false) {
                    return cursor_for_crop_handle(handle);
                }
            }
            if let Some(track_r) = layout.edit_clip_trim_track_rect {
                let dur = state.edit_clip_orig_dur_sec.max(0.5);
                if let Some(th) = hit_test_edit_clip_trim(
                    track_r,
                    state.edit_clip_source_start_sec,
                    state.edit_clip_source_end_sec,
                    dur,
                    px,
                    py,
                ) {
                    return match th {
                        EditClipTrimHandle::Start | EditClipTrimHandle::End => NativeCursorKind::ResizeEw,
                        EditClipTrimHandle::Playhead => NativeCursorKind::Hand,
                    };
                }
            }
        }
        for ctrl in &layout.dialog_controls {
            if ctrl.rect.contains(px, py)
                && ctrl.action != InspectorControlAction::None
                && !is_dialog_control_clipped(&ctrl.id, layout.dialog_body_rect, px, py)
            {
                return match ctrl.kind {
                    PanelControlKind::TextInput => NativeCursorKind::TextIbeam,
                    PanelControlKind::Slider => NativeCursorKind::ResizeEw,
                    _ => NativeCursorKind::Hand,
                };
            }
        }
        let _ = dialog_rect;
        return NativeCursorKind::Arrow;
    }

    if let Some(menu_rect) = layout.app_menu_panel {
        for (_, _, rect, _) in &layout.app_menu_items {
            if rect.contains(px, py) {
                return NativeCursorKind::Hand;
            }
        }
        if menu_rect.contains(px, py) {
            return NativeCursorKind::Arrow;
        }
    }

    if let Some(pm_rect) = layout.presets_menu_panel {
        for ctrl in &layout.presets_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                return match ctrl.kind {
                    PanelControlKind::TextInput => NativeCursorKind::TextIbeam,
                    _ => NativeCursorKind::Hand,
                };
            }
        }
        for (_, _, rect) in &layout.presets_menu_items {
            if rect.contains(px, py) {
                return NativeCursorKind::Hand;
            }
        }
        if pm_rect.contains(px, py) {
            return NativeCursorKind::Arrow;
        }
    }

    if let Some(panel) = state.divider_at(layout, px, py) {
        return panel.cursor();
    }

    if let Some(ae_rect) = layout.auto_enhance_popover_panel {
        for ctrl in &layout.auto_enhance_popover_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                return NativeCursorKind::Hand;
            }
        }
        if ae_rect.contains(px, py) {
            return NativeCursorKind::Arrow;
        }
    }

    if let Some(aa_rect) = layout.add_audio_popover_panel {
        for ctrl in &layout.add_audio_popover_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                return NativeCursorKind::Hand;
            }
        }
        if aa_rect.contains(px, py) {
            return NativeCursorKind::Arrow;
        }
    }

    if let Some(lp_rect) = layout.layout_popover_panel {
        for ctrl in &layout.layout_popover_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                return NativeCursorKind::Hand;
            }
        }
        if lp_rect.contains(px, py) {
            return NativeCursorKind::Arrow;
        }
    }

    if let Some(cp_rect) = layout.clip_picker_panel {
        for ctrl in &layout.clip_picker_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                return NativeCursorKind::Hand;
            }
        }
        if cp_rect.contains(px, py) {
            return NativeCursorKind::Arrow;
        }
    }

    if (layout.topbar_update_btn.width > 0.0 && layout.topbar_update_btn.contains(px, py))
        || (layout.chat_panel.is_some()
            && ((layout.chat_model_pill_rect.width > 0.0
                && layout.chat_model_pill_rect.contains(px, py))
                || (layout.chat_mode_pill_rect.width > 0.0
                    && layout.chat_mode_pill_rect.contains(px, py))
                || (layout.chat_harness_pill_rect.width > 0.0
                    && layout.chat_harness_pill_rect.contains(px, py))))
    {
        return NativeCursorKind::Hand;
    }
    if layout.chat_panel.is_some() {
        for ctrl in layout.chat_controls.iter().rev() {
            if ctrl.rect.contains(px, py)
                && ctrl.action != InspectorControlAction::None
                && !is_chat_control_clipped(&ctrl.id, layout.chat_messages_rect, px, py)
            {
                return if ctrl.kind == PanelControlKind::TextInput {
                    NativeCursorKind::TextIbeam
                } else {
                    NativeCursorKind::Hand
                };
            }
        }
    }

    if state.mode == EditorWorkspaceMode::Media {
        if layout.media_grid.grab(px, py).is_some() {
            return NativeCursorKind::Hand;
        }
        if let Some(dp) = layout.media_detail_panel {
            if dp.contains(px, py) {
                for ctrl in &layout.media_detail_controls {
                    if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                        return if ctrl.kind == PanelControlKind::TextInput {
                            NativeCursorKind::TextIbeam
                        } else {
                            NativeCursorKind::Hand
                        };
                    }
                }
                return NativeCursorKind::Arrow;
            }
        }
    }

    if layout.project_badge_rect.contains(px, py)
        || (layout.chat_panel.is_some() && layout.chat_input_rect.contains(px, py))
        || (state.mode == EditorWorkspaceMode::Media
            && (layout.media_search_rect.contains(px, py)
                || layout.media_grid.visible(layout.media_vocab_rect).is_some_and(|r| r.contains(px, py))))
    {
        return NativeCursorKind::TextIbeam;
    }

    if state.mode == EditorWorkspaceMode::Edit && layout.inspector.width > 0.0 {
        if layout.inspector_help_btn.width > 0.0 && layout.inspector_help_btn.contains(px, py) {
            return NativeCursorKind::Hand;
        }
        if state.help_popover_open
            && inspector_help_popover_rect(layout.inspector).contains(px, py)
        {
            return NativeCursorKind::Arrow;
        }
        let in_scroll = layout.inspector_body_rect.contains(px, py);
        if in_scroll {
            if state.narration_panel() {
                if crate::narration_view::footer_y(&layout.inspector_controls).is_some_and(|y|py>=y)
                    || crate::narration_view::menu(&layout.inspector_controls).is_some_and(|c| c.rect.contains(px, py))
                {
                    return layout.inspector_controls.iter().rev()
                        .find(|c|c.rect.contains(px,py))
                        .map_or(NativeCursorKind::Arrow, |c| match c.action {
                            InspectorControlAction::None => NativeCursorKind::Arrow,
                            _ => NativeCursorKind::Hand,
                        });
                }
                if state.narration.generating() {
                    return NativeCursorKind::Arrow;
                }
                if layout.inspector_controls.iter().any(|c|c.rect.contains(px,py)
                    && matches!(c.action, InspectorControlAction::Narration(crate::narration::Action::RestoreCut { .. }))) {
                    return NativeCursorKind::Hand;
                }
                if layout.inspector_controls.iter().any(|c|c.rect.contains(px,py)
                    && matches!(c.visual, ControlVisual::Narration(crate::narration_view::Decoration::Row{..}))) {
                    return NativeCursorKind::TextIbeam;
                }
            }
            if let Some(cam_crop_r) = layout.webcam_framing_crop_rect {
                if let Some(handle) = hit_test_crop_handles(cam_crop_r, px, py, false) {
                    return cursor_for_crop_handle(handle);
                }
            }
            for ctrl in layout.inspector_controls.iter().rev() {
                if ctrl.rect.contains(px, py) {
                    if ctrl.kind == PanelControlKind::TextInput {
                        return NativeCursorKind::TextIbeam;
                    }
                    if ctrl.kind == PanelControlKind::Slider {
                        return NativeCursorKind::ResizeEw;
                    }
                    if matches!(
                        ctrl.visual,
                        ControlVisual::InlineActionBadge(_) | ControlVisual::SilencePill { .. }
                    ) {
                        return NativeCursorKind::Hand;
                    }
                    if matches!(
                        ctrl.visual,
                        ControlVisual::ProseWord { .. }
                            | ControlVisual::InlineInsertDraft { busy: false, .. }
                    ) {
                        return NativeCursorKind::TextIbeam;
                    }
                    if ctrl.action != InspectorControlAction::None {
                        return NativeCursorKind::Hand;
                    }
                }
            }
            if layout
                .transcript_prose_rects
                .iter()
                .any(|r| r.contains(px, py))
            {
                return NativeCursorKind::TextIbeam;
            }
        }
    }

    if layout.track_viewport.contains(px, py) {
        for seg in &layout.layout_segments {
            if seg.boundary_handle.is_some_and(|bh| bh.contains(px, py)) {
                return NativeCursorKind::ResizeEw;
            }
        }
        if state.level_stretch_bar(layout).iter().any(|b| b.rect.contains(px, py)) {
            return NativeCursorKind::Hand;
        }
        let stretch = state.level_stretch.as_ref();
        if let Some(spot) = layout.level_at(px, py).and_then(|l| l.spot_with(stretch, px.into(), py.into())) {
            return level_cursor(spot);
        }
        for seg in &layout.layout_segments {
            if seg.rect.contains(px, py) {
                return NativeCursorKind::Hand;
            }
        }

        for pill in layout.pills.iter().rev() {
            if pill_resize_edge_hit(pill.rect, pill.kind, px, py).is_some() {
                return NativeCursorKind::ResizeEw;
            }
            if pill.rect.contains(px, py) {
                return if pill.kind == TimelinePillKind::Clip {
                    NativeCursorKind::Hand
                } else {
                    NativeCursorKind::GrabMove
                };
            }
        }
    }

    if layout.nav_left_grip.is_some_and(|r| r.contains(px, py))
        || layout.nav_right_grip.is_some_and(|r| r.contains(px, py))
    {
        return NativeCursorKind::ResizeEw;
    }
    if layout.nav_thumb_rect.is_some_and(|r| r.contains(px, py)) {
        return NativeCursorKind::GrabMove;
    }

    if layout.zoom_focus_box_rect.is_some_and(|r| r.contains(px, py)) {
        return NativeCursorKind::GrabMove;
    }

    if state.mode == EditorWorkspaceMode::Edit && !layout.track_viewport.contains(px, py) {
        if let Some((_, handle)) = hit_test_preview_annotation(
            &layout.overlays,
            state.selected_id.as_deref(),
            px,
            py,
        ) {
            return cursor_for_crop_handle(handle);
        }
        if layout.webcam_pip_preview_rect.is_some_and(|r| r.contains(px, py)) {
            return NativeCursorKind::GrabMove;
        }
    }

    match hit_test_editor_ui(state, layout, px, py) {
        Some(UiControlHit::FocusInput(_)) => NativeCursorKind::TextIbeam,
        Some(UiControlHit::WindowCaption(_)) => NativeCursorKind::Arrow,
        Some(UiControlHit::Undo) if !state.history.can_undo() => NativeCursorKind::Arrow,
        Some(UiControlHit::Redo) if !state.history.can_redo() => NativeCursorKind::Arrow,
        Some(UiControlHit::SendChat)
            if !state.chat_running && state.ime.display_text().trim().is_empty() =>
        {
            NativeCursorKind::Arrow
        }
        Some(UiControlHit::PanelControl(InspectorControlAction::ChatSummarize))
            if state.chat_messages.is_empty() =>
        {
            NativeCursorKind::Arrow
        }
        Some(UiControlHit::TimelineTool(TimelineToolKind::ChangeLayout)) => {
            let over_clip = state.doc.timeline.clips.iter().any(|c| {
                state.timeline_sec >= c.timeline_start_sec - 1e-4
                    && state.timeline_sec <= c.timeline_end_sec + 1e-4
            });
            if over_clip {
                NativeCursorKind::Hand
            } else {
                NativeCursorKind::Arrow
            }
        }
        Some(UiControlHit::TimelineTool(TimelineToolKind::SplitClip)) => {
            if state.split_target().is_some() {
                NativeCursorKind::Hand
            } else {
                NativeCursorKind::Arrow
            }
        }
        Some(_) => NativeCursorKind::Hand,
        None => NativeCursorKind::Arrow,
    }
}

fn hover_key(tag: u64, sub: u64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in tag.to_le_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for b in sub.to_le_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn hover_str_key(tag: u64, s: &str) -> u64 {
    let mut h = hover_key(tag, s.len() as u64);
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Pure lightweight hit-test key identifying the currently hovered interactive Editor control.
///
/// Comparing successive return values in `WM_MOUSEMOVE` guarantees immediate hover repaints when
/// gliding across adjacent interactive buttons (including `Hand -> Hand` or `Arrow -> Arrow`
/// transitions such as Mode Switcher tabs, caption buttons, inspector controls, and modal chrome)
/// with zero idle CPU overhead.
pub fn resolve_editor_hover_target(
    state: &EditorPilotState,
    layout: &EditorLayout,
    px: f32,
    py: f32,
) -> Option<u64> {
    let hit_ctrl = |tag: u64, controls: &[PanelControl]| -> Option<u64> {
        controls.iter().rev().find_map(|c| {
            (c.kind != PanelControlKind::SectionHeader
                && c.rect.width > 0.0
                && c.rect.height > 0.0
                && c.rect.contains(px, py))
            .then(|| hover_str_key(tag, &c.id))
        })
    };

    // 1. Open dropdown menu (topmost overlay)
    if let Some(ref dd) = state.open_dropdown {
        if dd.panel_rect(layout.width, layout.height).contains(px, py) {
            return dd
                .hit_test(layout.width, layout.height, px, py)
                .map(|idx| hover_key(1, idx as u64));
        }
        return None;
    }

    // 2. Open floating Color Picker popover
    if let Some(ref cp) = state.color_picker {
        let g = cp.geometry(layout.width, layout.height, layout.rtl);
        if g.panel.contains(px, py) {
            if g.hex_input_rect.contains(px, py) {
                return Some(hover_key(2, 1));
            }
            if g.mode_toggle_rect.is_some_and(|r| r.contains(px, py)) {
                return Some(hover_key(2, 2));
            }
            if g.stop1_btn_rect.is_some_and(|r| r.contains(px, py)) {
                return Some(hover_key(2, 3));
            }
            if g.stop2_btn_rect.is_some_and(|r| r.contains(px, py)) {
                return Some(hover_key(2, 4));
            }
            if g.angle_btn_rect.is_some_and(|r| r.contains(px, py)) {
                return Some(hover_key(2, 5));
            }
            if let Some((idx, _)) = g
                .preset_rects
                .iter()
                .enumerate()
                .find(|(_, (r, _, _))| r.contains(px, py))
            {
                return Some(hover_key(2, 100 + idx as u64));
            }
            if g.sv_rect.contains(px, py) {
                return Some(hover_key(2, 6));
            }
            if g.hue_rect.contains(px, py) {
                return Some(hover_key(2, 7));
            }
            return None;
        }
    }

    // 3. Open modal dialog (blocks all background editor hover targets)
    if state.dialog != ActiveDialog::None {
        if let Some(ctrl) = layout.dialog_controls.iter().rev().find(|c| {
            c.kind != PanelControlKind::SectionHeader
                && c.rect.width > 0.0
                && c.rect.height > 0.0
                && c.rect.contains(px, py)
                && !is_dialog_control_clipped(&c.id, layout.dialog_body_rect, px, py)
        }) {
            return Some(hover_str_key(3, &ctrl.id));
        }
        if state.dialog == ActiveDialog::EditClip {
            if let Some(crop_r) = layout.edit_clip_crop_rect {
                if let Some(handle) = hit_test_crop_handles(crop_r, px, py, false) {
                    return Some(hover_key(4, handle as u64));
                }
            }
            if let Some(tr) = layout.edit_clip_trim_track_rect {
                let orig = state.edit_clip_orig_dur_sec.max(0.5);
                if let Some(handle) = hit_test_edit_clip_trim(
                    tr,
                    state.edit_clip_source_start_sec,
                    state.edit_clip_source_end_sec,
                    orig,
                    px,
                    py,
                ) {
                    return Some(hover_key(5, handle as u64));
                }
            }
        }
        return None;
    }

    // 4. Open menus & floating editor popovers
    if let Some(panel) = layout.app_menu_panel {
        if panel.contains(px, py) {
            return layout
                .app_menu_items
                .iter()
                .enumerate()
                .find_map(|(idx, (_, _, r, _))| r.contains(px, py).then(|| hover_key(10, idx as u64)));
        }
    }
    if let Some(panel) = layout.presets_menu_panel {
        if panel.contains(px, py) {
            if let Some(k) = hit_ctrl(11, &layout.presets_controls) {
                return Some(k);
            }
            return layout
                .presets_menu_items
                .iter()
                .enumerate()
                .find_map(|(idx, (_, _, r))| r.contains(px, py).then(|| hover_key(12, idx as u64)));
        }
    }
    if let Some(panel) = layout.clip_picker_panel {
        if panel.contains(px, py) {
            return hit_ctrl(13, &layout.clip_picker_controls);
        }
    }
    if let Some(panel) = layout.auto_enhance_popover_panel {
        if panel.contains(px, py) {
            return hit_ctrl(14, &layout.auto_enhance_popover_controls);
        }
    }
    if let Some(panel) = layout.add_audio_popover_panel {
        if panel.contains(px, py) {
            return hit_ctrl(15, &layout.add_audio_popover_controls);
        }
    }
    if let Some(panel) = layout.layout_popover_panel {
        if panel.contains(px, py) {
            return hit_ctrl(16, &layout.layout_popover_controls);
        }
    }

    // 5. Topbar controls & window caption buttons
    let topbar_slots: [(u64, RectF); 17] = [
        (1, layout.chat_toggle_btn),
        (2, layout.brand_menu_btn),
        (3, layout.project_badge_rect),
        (4, layout.mode_media_btn),
        (5, layout.mode_edit_btn),
        (6, layout.mode_rec_btn),
        (7, layout.topbar_update_btn),
        (8, layout.undo_btn),
        (9, layout.redo_btn),
        (10, layout.presets_btn),
        (11, layout.export_btn),
        (12, layout.win_min_btn),
        (13, layout.win_max_btn),
        (14, layout.win_close_btn),
        (15, layout.settings_btn),
        (16, layout.locale_btn),
        (17, layout.theme_btn),
    ];
    for (id, r) in topbar_slots {
        if r.width > 0.0 && r.height > 0.0 && r.contains(px, py) {
            return Some(hover_key(20, id));
        }
    }

    // 6. Collapsible Left Chat panel
    if let Some(chat_box) = layout.chat_panel {
        if chat_box.contains(px, py) {
            let chat_slots: [(u64, RectF); 9] = [
                (1, layout.chat_harness_pill_rect),
                (2, layout.chat_settings_btn),
                (3, layout.chat_history_btn),
                (4, layout.chat_new_btn),
                (5, layout.chat_close_btn),
                (6, layout.chat_summarize_btn),
                (7, layout.chat_model_pill_rect),
                (8, layout.chat_mode_pill_rect),
                (9, layout.chat_send_btn),
            ];
            for (id, r) in chat_slots {
                if r.width > 0.0 && r.height > 0.0 && r.contains(px, py) {
                    return Some(hover_key(30, id));
                }
            }
            if let Some(k) = hit_ctrl(31, &layout.chat_controls) {
                return Some(k);
            }
            return None;
        }
    }

    // 7. Mode-specific workspace surfaces
    match state.mode {
        EditorWorkspaceMode::Edit => {
            // Right icon rail
            for (idx, &(_, rect)) in layout.inspector_facet_btns.iter().enumerate() {
                if rect.width > 0.0 && rect.contains(px, py) {
                    return Some(hover_key(40, idx as u64));
                }
            }
            if layout.rail_edit_clip_btn.width > 0.0 && layout.rail_edit_clip_btn.contains(px, py) {
                return Some(hover_key(40, 100));
            }
            // Inspector header & body controls
            if layout.inspector.width > 10.0 && layout.inspector.contains(px, py) {
                if layout
                    .inspector_header_action_btn
                    .is_some_and(|r| r.contains(px, py))
                {
                    return Some(hover_key(41, 1));
                }
                if layout
                    .inspector_settings_btn
                    .is_some_and(|r| r.contains(px, py))
                {
                    return Some(hover_key(41, 2));
                }
                if layout.inspector_help_btn.width > 0.0 && layout.inspector_help_btn.contains(px, py) {
                    return Some(hover_key(41, 3));
                }
                if layout.inspector_collapse_btn.width > 0.0
                    && layout.inspector_collapse_btn.contains(px, py)
                {
                    return Some(hover_key(41, 4));
                }
                if layout.inspector_body_rect.contains(px, py) {
                    return hit_ctrl(42, &layout.inspector_controls);
                }
                return None;
            }
            // Timeline toolbar & transport / zoom controls
            if layout.timeline_dock.height > 10.0 && layout.timeline_dock.contains(px, py) {
                for (idx, &(_, rect)) in layout.timeline_tools.iter().enumerate() {
                    if rect.width > 0.0 && rect.contains(px, py) {
                        return Some(hover_key(50, idx as u64));
                    }
                }
                let transport_slots: [(u64, RectF); 5] = [
                    (1, layout.transport_play_btn),
                    (2, layout.transport_timecode_rect),
                    (3, layout.timeline_zoom_out_btn),
                    (4, layout.timeline_zoom_fit_btn),
                    (5, layout.timeline_zoom_in_btn),
                ];
                for (id, r) in transport_slots {
                    if r.width > 0.0 && r.height > 0.0 && r.contains(px, py) {
                        return Some(hover_key(51, id));
                    }
                }
                if layout.track_viewport.contains(px, py) {
                    for pill in layout.pills.iter().rev() {
                        if pill.kind == TimelinePillKind::Clip {
                            if clip_edit_badge_rect(pill.rect).is_some_and(|r| r.contains(px, py)) {
                                return Some(hover_str_key(52, &pill.id));
                            }
                            if state.doc.timeline.clips.len() > 1
                                && clip_delete_badge_rect(pill.rect)
                                    .is_some_and(|del| del.contains(px, py))
                            {
                                return Some(hover_str_key(53, &pill.id));
                            }
                        }
                        if pill.rect.contains(px, py) {
                            return Some(hover_str_key(54, &pill.id));
                        }
                    }
                    for mkr in &layout.timeline_markers {
                        if mkr.rect.contains(px, py) {
                            return Some(hover_str_key(55, &mkr.id));
                        }
                    }
                }
                return None;
            }
        }
        EditorWorkspaceMode::Media => {
            if let Some(dp) = layout.media_detail_panel {
                if dp.contains(px, py) {
                    return hit_ctrl(60, &layout.media_detail_controls);
                }
            }
            if layout.media_stt_lang_btn.width > 0.0 && layout.media_stt_lang_btn.contains(px, py) {
                return Some(hover_key(61, 1));
            }
            if layout.media_regen_btn.width > 0.0 && layout.media_regen_btn.contains(px, py) {
                return Some(hover_key(61, 2));
            }
            if layout.media_grid.viewport.contains(px, py) {
                for (id, _, card) in &layout.media_cards {
                    if card.contains(px, py) {
                        return Some(hover_str_key(62, id));
                    }
                }
                if layout.media_import_btn.width > 0.0 && layout.media_import_btn.contains(px, py) {
                    return Some(hover_key(61, 3));
                }
            }
        }
        EditorWorkspaceMode::Rec => {
            let rec_slots: [(u64, RectF); 4] = [
                (1, layout.rec_source_pill),
                (2, layout.rec_add_to_project_btn),
                (3, layout.rec_cancel_btn),
                (4, layout.rec_new_recording_btn),
            ];
            for (id, r) in rec_slots {
                if r.width > 0.0 && r.height > 0.0 && r.contains(px, py) {
                    return Some(hover_key(70, id));
                }
            }
            if layout.rec_settings_card.contains(px, py) {
                return hit_ctrl(71, &layout.inspector_controls);
            }
        }
    }

    None
}

pub fn resolve_hud_cursor(hud: &HudPilotState, lx: f32, ly: f32) -> NativeCursorKind {
    match hud.hit_local(lx, ly) {
        Some(HudHitAction::DragBar) => NativeCursorKind::GrabMove,
        Some(act) if hud.is_action_locked(&act) => NativeCursorKind::Arrow,
        Some(_) => NativeCursorKind::Hand,
        None => NativeCursorKind::Arrow,
    }
}

// ---------------------------------------------------------------------------
// Invariant (2a): Windows UI Automation (UIA) Tree Contract across 18 Locales
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiaRole {
    Window,
    Button,
    Slider,
    Pane,
    Text,
    ListItem,
    Tab,
    TextInput,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiAutomationNode {
    pub automation_id: String,
    pub role: UiaRole,
    pub name: String,
    pub locale: String,
    pub rtl: bool,
    pub bounds: RectF,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default)]
    pub children: Vec<UiAutomationNode>,
}

pub fn build_uia_tree(state: &EditorPilotState, layout: &EditorLayout) -> UiAutomationNode {
    let mut topbar_children = Vec::new();
    if layout.chat_toggle_btn.width > 0.0 {
        topbar_children.push(UiAutomationNode {
            automation_id: "topbar.chatToggle".into(),
            role: UiaRole::Button,
            name: state.tr("editor.topbar.toggleChatPanel", "Chat panel").into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.chat_toggle_btn,
            value: Some(state.chat_open.to_string()),
            children: Vec::new(),
        });
    }
    topbar_children.extend([
        UiAutomationNode {
            automation_id: "topbar.brandMenu".into(),
            role: UiaRole::Button,
            name: "OpenScreen".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.brand_menu_btn,
            value: Some(state.app_menu_open.to_string()),
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "topbar.mode.media".into(),
            role: UiaRole::Tab,
            name: state.tr("editor.topbar.modes.media", "Media").into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.mode_media_btn,
            value: Some((state.mode == EditorWorkspaceMode::Media).to_string()),
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "topbar.mode.edit".into(),
            role: UiaRole::Tab,
            name: state.tr("editor.topbar.modes.edit", "Edit").into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.mode_edit_btn,
            value: Some((state.mode == EditorWorkspaceMode::Edit).to_string()),
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "topbar.mode.rec".into(),
            role: UiaRole::Tab,
            name: state.tr("editor.topbar.modes.rec", "Record").into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.mode_rec_btn,
            value: Some((state.mode == EditorWorkspaceMode::Rec).to_string()),
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "topbar.undo".into(),
            role: UiaRole::Button,
            name: state.tr("common.actions.undo", "Undo").into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.undo_btn,
            value: None,
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "topbar.redo".into(),
            role: UiaRole::Button,
            name: state.tr("common.actions.redo", "Redo").into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.redo_btn,
            value: None,
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "topbar.presets".into(),
            role: UiaRole::Button,
            name: state.tr("settings.stylePresets.button", "Presets").into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.presets_btn,
            value: Some(state.presets_menu_open.to_string()),
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "topbar.settings".into(),
            role: UiaRole::Button,
            name: if state.locale.starts_with("fr") {
                "Paramètres".into()
            } else {
                "Settings".into()
            },
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.settings_btn,
            value: Some((state.dialog == ActiveDialog::Settings).to_string()),
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "topbar.export".into(),
            role: UiaRole::Button,
            name: state.tr("editor.topbar.export", "Export").into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.export_btn,
            value: None,
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "topbar.minimize".into(),
            role: UiaRole::Button,
            name: "Minimize".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.win_min_btn,
            value: None,
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "topbar.maximize".into(),
            role: UiaRole::Button,
            name: if state.window_maximized { "Restore" } else { "Maximize" }.into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.win_max_btn,
            value: Some(state.window_maximized.to_string()),
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "topbar.close".into(),
            role: UiaRole::Button,
            name: "Close".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.win_close_btn,
            value: None,
            children: Vec::new(),
        },
    ]);
    for &(facet, rect) in &layout.inspector_facet_btns {
        let name = match facet {
            InspectorFacet::Effects => state.tr("settings.effects.title", "Composition"),
            InspectorFacet::Layout => state.tr("settings.layout.title", "Camera layout"),
            InspectorFacet::Audio => state.tr("settings.audio.title", "Audio"),
            InspectorFacet::Cursor => state.tr("settings.cursor.title", "Cursor"),
            InspectorFacet::Transcript => state.tr("settings.facets.transcript", "Transcript"),
        };
        topbar_children.push(UiAutomationNode {
            automation_id: format!("rail.{facet:?}"),
            role: UiaRole::Button,
            name: name.into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: rect,
            value: Some((state.facet == facet).to_string()),
            children: Vec::new(),
        });
    }
    if state.mode == EditorWorkspaceMode::Edit && !layout.inspector_facet_btns.is_empty() {
        topbar_children.push(UiAutomationNode {
            automation_id: "rail.editClip".into(),
            role: UiaRole::Button,
            name: state.tr("editor.editClipDialog.title", "Edit clip").into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.rail_edit_clip_btn,
            value: None,
            children: Vec::new(),
        });
    }

    let mut inspector_children = Vec::new();
    if state.mode == EditorWorkspaceMode::Edit && layout.inspector.width > 0.0 {
        if let Some(act_btn) = layout.inspector_header_action_btn {
            let (aid, name) = if state.transcript_subtab == TranscriptSubtab::Captions {
                ("inspector.captionsClose", "Back to transcript")
            } else {
                ("inspector.captionsBtn", state.captions_label())
            };
            inspector_children.push(UiAutomationNode {
                automation_id: aid.into(),
                role: UiaRole::Button,
                name: name.into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: act_btn,
                value: None,
                children: Vec::new(),
            });
        }
        if let Some(set_btn) = layout.inspector_settings_btn {
            inspector_children.push(UiAutomationNode {
                automation_id: "inspector.aiSettings".into(),
                role: UiaRole::Button,
                name: state
                    .tr_bi(
                        "settings.transcript.aiSettingsTip",
                        "AI Settings",
                        "Paramètres IA",
                    )
                    .into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: set_btn,
                value: None,
                children: Vec::new(),
            });
        }
        if layout.inspector_help_btn.width > 0.0 {
            inspector_children.push(UiAutomationNode {
                automation_id: "inspector.help".into(),
                role: UiaRole::Button,
                name: state.tr("settings.panes.help", "Help").into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.inspector_help_btn,
                value: Some(state.help_popover_open.to_string()),
                children: Vec::new(),
            });
        }
        inspector_children.push(UiAutomationNode {
            automation_id: "inspector.collapse".into(),
            role: UiaRole::Button,
            name: state.tr("common.actions.close", "Close").into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.inspector_collapse_btn,
            value: None,
            children: Vec::new(),
        });
    }
    for ctrl in &layout.inspector_controls {
        let role = match ctrl.kind {
            PanelControlKind::Slider => UiaRole::Slider,
            PanelControlKind::SectionHeader => UiaRole::Text,
            PanelControlKind::SegmentedTab => UiaRole::Tab,
            PanelControlKind::TextInput => UiaRole::TextInput,
            _ => UiaRole::Button,
        };
        inspector_children.push(UiAutomationNode {
            automation_id: format!("ctrl.{}", ctrl.id),
            role,
            name: ctrl.label.clone(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: ctrl.rect,
            value: if ctrl.kind == PanelControlKind::ToggleRow {
                Some(ctrl.active.to_string())
            } else if !ctrl.value_label.is_empty() {
                Some(ctrl.value_label.clone())
            } else {
                None
            },
            children: Vec::new(),
        });
    }

    let uia_node_from_ctrl = |ctrl: &PanelControl| {
        let role = match ctrl.kind {
            PanelControlKind::Slider => UiaRole::Slider,
            PanelControlKind::SectionHeader => UiaRole::Text,
            PanelControlKind::SegmentedTab => UiaRole::Tab,
            PanelControlKind::TextInput => UiaRole::TextInput,
            _ => UiaRole::Button,
        };
        UiAutomationNode {
            automation_id: format!("ctrl.{}", ctrl.id),
            role,
            name: ctrl.label.clone(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: ctrl.rect,
            value: if ctrl.kind == PanelControlKind::ToggleRow {
                Some(ctrl.active.to_string())
            } else if !ctrl.value_label.is_empty() {
                Some(ctrl.value_label.clone())
            } else {
                None
            },
            children: Vec::new(),
        }
    };

    let mut timeline_children = vec![
        UiAutomationNode {
            automation_id: "transport.playPause".into(),
            role: UiaRole::Button,
            name: if state.playing {
                state.tr("editor.transport.pause", "Pause")
            } else {
                state.tr("editor.transport.play", "Play")
            }
            .into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.transport_play_btn,
            value: Some(if state.playing { "playing" } else { "paused" }.into()),
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "timeline.transportClock".into(),
            role: UiaRole::Button,
            name: state
                .tr("editor.transport.outputClock", "Exported video time")
                .into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.transport_timecode_rect,
            value: Some(if state.transport_clock.is_output() {
                "output"
            } else {
                "timeline"
            }
            .into()),
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "timeline.scrub".into(),
            role: UiaRole::Slider,
            name: "Playhead".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.scrub_track,
            value: Some(if state.playing {
                format!("{}s", state.timeline_sec as u64)
            } else {
                format!("{:.2}s", state.timeline_sec)
            }),
            children: Vec::new(),
        },
    ];

    for &(kind, rect) in &layout.timeline_tools {
        let (tid, tname) = match kind {
            TimelineToolKind::AutoEnhance => ("autoEnhance", "Auto-enhance"),
            TimelineToolKind::AddZoom => ("addZoom", "Add zoom"),
            TimelineToolKind::AddTrim => ("addTrim", "Add trim"),
            TimelineToolKind::SplitClip => ("splitClip", "Split clip at playhead"),
            TimelineToolKind::AddAnnotation => ("addAnnotation", "Add annotation"),
            TimelineToolKind::AddSpeed => ("addSpeed", "Add speed"),
            TimelineToolKind::AddAudio => ("addAudio", "Import audio file"),
            TimelineToolKind::AutoFocusAll => ("autoFocusAll", "Auto-focus zooms"),
            TimelineToolKind::ChangeLayout => ("changeLayout", "Change layout here"),
            TimelineToolKind::ClearTimeline => ("clearTimeline", "Clear timeline"),
        };
        timeline_children.push(UiAutomationNode {
            automation_id: format!("timeline.tool.{tid}"),
            role: UiaRole::Button,
            name: tname.into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: rect,
            value: None,
            children: Vec::new(),
        });
    }
    if layout.timeline_zoom_out_btn.width > 0.0 {
        for (zid, zname, zrect) in [
            ("zoomOut", "Zoom out timeline", layout.timeline_zoom_out_btn),
            ("zoomFit", "Reset timeline zoom", layout.timeline_zoom_fit_btn),
            ("zoomIn", "Zoom in timeline", layout.timeline_zoom_in_btn),
        ] {
            timeline_children.push(UiAutomationNode {
                automation_id: format!("timeline.{zid}"),
                role: UiaRole::Button,
                name: zname.into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: zrect,
                value: None,
                children: Vec::new(),
            });
        }
    }

    for seg in &layout.layout_segments {
        let Some(bounds) = layout.visible_track_rect(seg.rect) else { continue };
        timeline_children.push(UiAutomationNode {
            automation_id: format!("timeline.layout.{}", seg.id),
            role: UiaRole::Button,
            name: format!(
                "{} · {} – {}",
                layout_choice_display_name(state, seg.preset, seg.pip_anchor),
                format_timecode(seg.start_sec),
                format_timecode(seg.end_sec),
            ),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds,
            value: None,
            children: Vec::new(),
        });
    }

    for mkr in &layout.timeline_markers {
        timeline_children.push(UiAutomationNode {
            automation_id: format!("timeline.marker.{}", mkr.id),
            role: UiaRole::Button,
            name: mkr
                .label
                .clone()
                .filter(|l| !l.trim().is_empty())
                .unwrap_or_else(|| format!("Marker {}", mkr.formatted_time)),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: mkr.rect,
            value: Some(mkr.formatted_time.clone()),
            children: Vec::new(),
        });
    }

    for pill in &layout.pills {
        let Some(bounds) = layout.visible_track_rect(pill.rect) else { continue };
        timeline_children.push(UiAutomationNode {
            automation_id: format!("timeline.pill.{}", pill.id),
            role: UiaRole::ListItem,
            name: pill.label.clone(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds,
            value: None,
            children: Vec::new(),
        });
    }

    let mut stage_children = Vec::new();
    if state.mode == EditorWorkspaceMode::Rec {
        let src_name = if state.rec_source_chosen {
            state
                .rec_sources
                .get(state.rec_source_idx)
                .map(|s| s.label.clone())
                .unwrap_or_else(|| "Display 1".into())
        } else {
            state
                .tr("editor.rec.selectSource", "Choose what to record")
                .to_string()
        };
        stage_children.extend([
            UiAutomationNode {
                automation_id: "rec.sourcePill".into(),
                role: UiaRole::Button,
                name: src_name,
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.rec_source_pill,
                value: None,
                children: Vec::new(),
            },
            UiAutomationNode {
                automation_id: "rec.cancel".into(),
                role: UiaRole::Button,
                name: state.tr("editor.rec.cancel", "Cancel").into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.rec_cancel_btn,
                value: None,
                children: Vec::new(),
            },
            UiAutomationNode {
                automation_id: "rec.startRecording".into(),
                role: UiaRole::Button,
                name: state
                    .tr("editor.rec.startRecording", "Start recording")
                    .into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.rec_new_recording_btn,
                value: None,
                children: Vec::new(),
            },
            UiAutomationNode {
                automation_id: "rec.addToProject".into(),
                role: UiaRole::Button,
                name: state
                    .tr_bi(
                        "editor.rec.addToProject",
                        "Add to current project",
                        "Ajouter à ce projet",
                    )
                    .into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.rec_add_to_project_btn,
                value: Some(
                    if state.rec_add_to_current_project {
                        state.tr("editor.rec.on", "On")
                    } else {
                        state.tr("editor.rec.off", "Off")
                    }
                    .into(),
                ),
                children: Vec::new(),
            },
        ]);
    } else if let Some((_, buttons)) = empty_stage(state, layout) {
        stage_children.extend(buttons);
    } else if state.mode == EditorWorkspaceMode::Media {
        stage_children.push(UiAutomationNode {
            automation_id: "media.search".into(),
            role: UiaRole::TextInput,
            name: state
                .tr("editor.mediaStage.searchPlaceholder", "Search media...")
                .into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.media_search_rect,
            value: Some(state.media_search_query.clone()),
            children: Vec::new(),
        });
        if let Some(bounds) = layout.media_grid.visible(layout.media_import_btn) {
            stage_children.push(UiAutomationNode {
                automation_id: "media.import".into(),
                role: UiaRole::Button,
                name: state.tr("editor.mediaStage.importMedia", "Import media").into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds,
                value: None,
                children: Vec::new(),
            });
        }
        if layout.media_stt_lang_btn.width > 0.0 {
            stage_children.push(UiAutomationNode {
                automation_id: "media.sttLang".into(),
                role: UiaRole::Button,
                name: state
                    .tr("editor.mediaStage.transcriptLanguage", "Transcript language")
                    .into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.media_stt_lang_btn,
                value: Some(state.media_transcript_lang.clone()),
                children: Vec::new(),
            });
        }
        if let Some(bounds) = layout.media_grid.visible(layout.media_vocab_rect) {
            stage_children.push(UiAutomationNode {
                automation_id: "media.sttVocabulary".into(),
                role: UiaRole::TextInput,
                name: state
                    .tr("editor.mediaStage.namesAndTerms", "Names and terms")
                    .into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds,
                value: Some(state.stt_vocabulary.clone()),
                children: Vec::new(),
            });
        }
        if layout.media_regen_btn.width > 0.0 && !state.narration.generating() {
            stage_children.push(UiAutomationNode {
                automation_id: "media.regenTranscript".into(),
                role: UiaRole::Button,
                name: state
                    .tr("editor.mediaStage.regenerateTranscript", "Regenerate transcript")
                    .into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.media_regen_btn,
                value: None,
                children: Vec::new(),
            });
        }
        for (idx, (aid, label, rect)) in layout.media_cards.iter().enumerate() {
            let Some(bounds) = layout.media_grid.visible(*rect) else { continue };
            let selected = state.media_selected_asset_id.as_deref() == Some(aid.as_str());
            stage_children.push(UiAutomationNode {
                automation_id: format!("media.card.{idx}"),
                role: UiaRole::Button,
                name: label.clone(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds,
                value: Some(if selected { "selected".into() } else { aid.clone() }),
                children: Vec::new(),
            });
        }
        if let Some(dp) = layout.media_detail_panel {
            let mut detail_children: Vec<UiAutomationNode> = layout
                .media_detail_controls
                .iter()
                .map(&uia_node_from_ctrl)
                .collect();
            if let Some(tr_rect) = layout.media_detail_transcript_rect {
                let preview_val = state
                    .media_selected_asset_id
                    .as_deref()
                    .map(|aid| state.media_detail_transcript_lines(aid, 40).join("\n"))
                    .filter(|s| !s.is_empty());
                detail_children.push(UiAutomationNode {
                    automation_id: "media.detail.transcriptPreview".into(),
                    role: UiaRole::Text,
                    name: if state.locale.starts_with("fr") {
                        "Aperçu de la transcription".into()
                    } else {
                        "Transcript preview".into()
                    },
                    locale: state.locale.clone(),
                    rtl: layout.rtl,
                    bounds: tr_rect,
                    value: preview_val,
                    children: Vec::new(),
                });
            }
            stage_children.push(UiAutomationNode {
                automation_id: "openscreen.mediaDetail".into(),
                role: UiaRole::Pane,
                name: "Media Details".into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: dp,
                value: state.media_selected_asset_id.clone(),
                children: detail_children,
            });
        }
    }

    let mut root_children = vec![
            UiAutomationNode {
                automation_id: "openscreen.topbar".into(),
                role: UiaRole::Pane,
                name: "TopBar".into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.topbar,
                value: None,
                children: topbar_children,
            },
            UiAutomationNode {
                automation_id: "openscreen.stage".into(),
                role: UiaRole::Pane,
                name: state.tr("editor.shell.previewStage", "Preview stage").into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.stage,
                value: None,
                children: stage_children,
            },
            UiAutomationNode {
                automation_id: "openscreen.inspector".into(),
                role: UiaRole::Pane,
                name: state.tr("settings.effects.title", "Inspector").into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: if state.mode == EditorWorkspaceMode::Rec {
                    layout.rec_settings_card
                } else {
                    layout.inspector
                },
                value: Some(state.ime.display_text()),
                children: inspector_children,
            },
            UiAutomationNode {
                automation_id: "openscreen.timeline".into(),
                role: UiaRole::Pane,
                name: state.tr("timeline.toolbar.timelineTools", "Timeline").into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.timeline_dock,
                value: None,
                children: timeline_children,
            },
        ];

    if let Some(menu_bounds) = layout.app_menu_panel {
        let mut menu_children = Vec::new();
        for (i, (_, lbl, rect, _)) in layout.app_menu_items.iter().enumerate() {
            menu_children.push(UiAutomationNode {
                automation_id: format!("appmenu.{i}"),
                role: UiaRole::Button,
                name: lbl.clone(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: *rect,
                value: None,
                children: Vec::new(),
            });
        }
        root_children.push(UiAutomationNode {
            automation_id: "openscreen.appMenu".into(),
            role: UiaRole::Pane,
            name: "OpenScreen Menu".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: menu_bounds,
            value: None,
            children: menu_children,
        });
    }

    if let Some(pm_bounds) = layout.presets_menu_panel {
        let mut pm_children: Vec<UiAutomationNode> = layout
            .presets_menu_items
            .iter()
            .map(|(i, lbl, rect)| UiAutomationNode {
                automation_id: format!("preset.{i}"),
                role: UiaRole::Button,
                name: lbl.clone(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: *rect,
                value: None,
                children: Vec::new(),
            })
            .collect();
        for ctrl in &layout.presets_controls {
            pm_children.push(uia_node_from_ctrl(ctrl));
        }
        root_children.push(UiAutomationNode {
            automation_id: "openscreen.presetsMenu".into(),
            role: UiaRole::Pane,
            name: "Style Presets".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: pm_bounds,
            value: None,
            children: pm_children,
        });
    }

    if let Some(ae_bounds) = layout.auto_enhance_popover_panel {
        let ae_children: Vec<UiAutomationNode> = layout
            .auto_enhance_popover_controls
            .iter()
            .map(&uia_node_from_ctrl)
            .collect();
        root_children.push(UiAutomationNode {
            automation_id: "openscreen.autoEnhancePopover".into(),
            role: UiaRole::Pane,
            name: "Auto-enhance".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: ae_bounds,
            value: None,
            children: ae_children,
        });
    }

    if let Some(aa_bounds) = layout.add_audio_popover_panel {
        let aa_children: Vec<UiAutomationNode> = layout
            .add_audio_popover_controls
            .iter()
            .map(&uia_node_from_ctrl)
            .collect();
        root_children.push(UiAutomationNode {
            automation_id: "openscreen.addAudioPopover".into(),
            role: UiaRole::Pane,
            name: if state.locale.starts_with("fr") {
                "Ajouter de l'audio".into()
            } else {
                "Add audio".into()
            },
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: aa_bounds,
            value: None,
            children: aa_children,
        });
    }

    if let Some(lp_bounds) = layout.layout_popover_panel {
        let lp_children: Vec<UiAutomationNode> = layout
            .layout_popover_controls
            .iter()
            .map(&uia_node_from_ctrl)
            .collect();
        root_children.push(UiAutomationNode {
            automation_id: "openscreen.layoutChangePopover".into(),
            role: UiaRole::Pane,
            name: "Change layout here".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: lp_bounds,
            value: None,
            children: lp_children,
        });
    }

    if let Some(cp_bounds) = layout.clip_picker_panel {
        let cp_children: Vec<UiAutomationNode> = layout
            .clip_picker_controls
            .iter()
            .map(uia_node_from_ctrl)
            .collect();
        root_children.push(UiAutomationNode {
            automation_id: "openscreen.clipPicker".into(),
            role: UiaRole::Pane,
            name: state.tr("editor.editClipDialog.pickClipTitle", "Choose a clip to edit").into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: cp_bounds,
            value: None,
            children: cp_children,
        });
    }

    if let Some(chat_bounds) = layout.chat_panel {
        let mut chat_children: Vec<UiAutomationNode> =
            layout.chat_controls.iter().map(uia_node_from_ctrl).collect();
        for (aid, name, rect) in [
            ("chat.harness", "Switch ACP harness", layout.chat_harness_pill_rect),
            ("chat.settings", "AI settings", layout.chat_settings_btn),
            ("chat.history", "Chat history", layout.chat_history_btn),
            ("chat.new", "New chat", layout.chat_new_btn),
            ("chat.model", "Select ACP model", layout.chat_model_pill_rect),
            ("chat.mode", "Select ACP mode", layout.chat_mode_pill_rect),
            ("chat.send", "Send", layout.chat_send_btn),
        ] {
            if rect.width > 0.0 {
                chat_children.push(UiAutomationNode {
                    automation_id: aid.into(),
                    role: UiaRole::Button,
                    name: name.into(),
                    locale: state.locale.clone(),
                    rtl: layout.rtl,
                    bounds: rect,
                    value: None,
                    children: Vec::new(),
                });
            }
        }
        chat_children.push(UiAutomationNode {
            automation_id: "chat.input".into(),
            role: UiaRole::TextInput,
            name: "Chat prompt".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.chat_input_rect,
            value: None,
            children: Vec::new(),
        });
        root_children.push(UiAutomationNode {
            automation_id: "openscreen.chat".into(),
            role: UiaRole::Pane,
            name: "AI Editor".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: chat_bounds,
            value: Some(state.acp.active_harness_label()),
            children: chat_children,
        });
    }

    if let Some(dialog_bounds) = layout.dialog_panel {
        let mut dlg_children = Vec::new();
        for ctrl in &layout.dialog_controls {
            let role = match ctrl.kind {
                PanelControlKind::SectionHeader => UiaRole::Text,
                PanelControlKind::SegmentedTab => UiaRole::Tab,
                PanelControlKind::Slider => UiaRole::Slider,
                PanelControlKind::TextInput => UiaRole::TextInput,
                _ => UiaRole::Button,
            };
            dlg_children.push(UiAutomationNode {
                automation_id: format!("ctrl.{}", ctrl.id),
                role,
                name: ctrl.label.clone(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: ctrl.rect,
                value: if !ctrl.value_label.is_empty() {
                    Some(ctrl.value_label.clone())
                } else if ctrl.active {
                    Some("active".into())
                } else {
                    None
                },
                children: Vec::new(),
            });
        }
        root_children.push(UiAutomationNode {
            automation_id: "openscreen.dialog".into(),
            role: UiaRole::Pane,
            name: match state.dialog {
                ActiveDialog::Export => state.tr("editor.topbar.export", "Export").into(),
                ActiveDialog::Settings => state.tr("editor.providerSettings.title", "Settings").into(),
                ActiveDialog::EditClip => state.tr("editor.editClipDialog.title", "Edit clip").into(),
                ActiveDialog::ManageRecordings => state.tr("editor.recordingsDialog.title", "Manage recordings").into(),
                ActiveDialog::Shortcuts => state.tr("shortcuts.title", "Keyboard Shortcuts").into(),
                ActiveDialog::About => state.tr("common.actions.about", "About OpenScreen").into(),
                ActiveDialog::RecordSourcePicker => {
                    state.tr("editor.rec.selectSource", "Choose what to record").into()
                }
                ActiveDialog::ChatHistory => "Chat history".into(),
                ActiveDialog::UnsavedChanges => {
                    state.tr("dialogs.unsavedChanges.title", "Unsaved changes").into()
                }
                ActiveDialog::TranscriptReview => crate::transcript_review::title(state).into(),
                ActiveDialog::OpenProject => "Open project".into(),
                ActiveDialog::NewProject => "New project".into(),
                ActiveDialog::ElevenLabsSetupGuide => "ElevenLabs API Key Setup".into(),
                ActiveDialog::None => "Dialog".into(),
            },
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: dialog_bounds,
            value: state.export_status_text.clone(),
            children: dlg_children,
        });
    }

    let stretch_bar = state.level_stretch_bar(layout);
    if let (Some(first), Some(last)) = (stretch_bar.first(), stretch_bar.last()) {
        let bar_bounds = RectF {
            x: first.rect.x - 3.0,
            y: first.rect.y - 3.0,
            width: last.rect.x + last.rect.width - first.rect.x + 6.0,
            height: first.rect.height + 6.0,
        };
        let bar_children = stretch_bar
            .iter()
            .enumerate()
            .map(|(i, btn)| UiAutomationNode {
                automation_id: format!("timeline.levelStretch.{i}"),
                role: UiaRole::Button,
                name: btn.label.clone(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: btn.rect,
                value: if btn.enabled { None } else { Some("disabled".into()) },
                children: Vec::new(),
            })
            .collect();
        root_children.push(UiAutomationNode {
            automation_id: "openscreen.levelStretchBar".into(),
            role: UiaRole::Pane,
            name: state
                .tr("timeline.volume.selectStretch", "Select a part to mute")
                .into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: bar_bounds,
            value: None,
            children: bar_children,
        });
    }

    if let Some(ref dd) = state.open_dropdown {
        let panel = dd.panel_rect(layout.width, layout.height);
        let body_top = panel.y + OpenDropdownState::PAD_Y;
        let body_bot = panel.y + panel.height - OpenDropdownState::PAD_Y;
        let mut dd_children = Vec::new();
        for (i, item) in dd.items.iter().enumerate() {
            let r = dd.row_rect(panel, i);
            if r.y + r.height < body_top || r.y > body_bot {
                continue;
            }
            dd_children.push(UiAutomationNode {
                automation_id: format!("dropdown.{i}"),
                role: if item.action == DropdownOptionAction::Title {
                    UiaRole::Text
                } else {
                    UiaRole::Button
                },
                name: item.label.clone(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: r,
                value: if item.checked {
                    Some("checked".into())
                } else {
                    item.badge.clone()
                },
                children: Vec::new(),
            });
        }
        root_children.push(UiAutomationNode {
            automation_id: "openscreen.dropdown".into(),
            role: UiaRole::Pane,
            name: "Dropdown".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: panel,
            value: None,
            children: dd_children,
        });
    }

    UiAutomationNode {
        automation_id: "openscreen.editor.root".into(),
        role: UiaRole::Window,
        name: state.doc.project.title.clone(),
        locale: state.locale.clone(),
        rtl: layout.rtl,
        bounds: RectF {
            x: 0.0,
            y: 0.0,
            width: layout.width,
            height: layout.height,
        },
        value: None,
        children: root_children,
    }
}

/// Build the full Windows UI Automation (UIA) child tree for the floating click-through HUD window
/// using HUD window-client coordinates (`0..width, 0..height`), so AccessKit exposes every control.
pub fn build_hud_uia_tree(hud: &HudPilotState) -> UiAutomationNode {
    let ox = hud.bounds.x;
    let oy = hud.bounds.y;
    let hud_rtl = hud.is_rtl();
    let local = |r: RectF| RectF {
        x: r.x - ox,
        y: r.y - oy,
        width: r.width,
        height: r.height,
    };
    let btn = |id: &str, name: &str, rect: RectF, val: Option<String>| UiAutomationNode {
        automation_id: id.into(),
        role: UiaRole::Button,
        name: name.into(),
        locale: hud.active_locale.clone(),
        rtl: hud_rtl,
        bounds: local(rect),
        value: val,
        children: Vec::new(),
    };
    let mut children = vec![
        btn(
            "hud.drag",
            &hud.tr_bi(
                "launch.tooltips.dragBar",
                "Drag recording bar",
                "Déplacer la barre d'enregistrement",
            ),
            hud.drag_btn,
            None,
        ),
        btn(
            "hud.orientation",
            &if hud.vertical_layout {
                hud.tr("launch.tooltips.useHorizontalTray", "Switch to horizontal bar")
            } else {
                hud.tr("launch.tooltips.useVerticalTray", "Switch to vertical bar")
            },
            hud.layout_toggle_btn,
            Some(hud.vertical_layout.to_string()),
        ),
        btn(
            "hud.source",
            &format!("{}: {}", hud.tr("editor.rec.source", "Source"), hud.source_label),
            hud.source_btn,
            Some(hud.source_label.clone()),
        ),
        btn(
            "hud.sysAudio",
            &hud.tr("launch.audio.systemAudio", "System audio"),
            hud.sys_audio_btn,
            Some(hud.system_audio_enabled.to_string()),
        ),
        btn(
            "hud.mic",
            &hud.tr("launch.audio.microphone", "Microphone"),
            hud.mic_btn,
            Some(hud.mic_enabled.to_string()),
        ),
        btn(
            "hud.camera",
            &hud.tr("launch.webcam.camera", "Camera"),
            hud.camera_btn,
            Some(hud.camera_enabled.to_string()),
        ),
    ];
    if hud.camera_preview_btn.width > 0.0 {
        children.push(btn(
            "hud.cameraPreview",
            &if hud.camera_preview_visible {
                hud.tr("launch.floatingCamera.hide", "Hide camera preview")
            } else {
                hud.tr("launch.floatingCamera.show", "Show camera preview")
            },
            hud.camera_preview_btn,
            Some(hud.camera_preview_visible.to_string()),
        ));
    }
    children.extend([
        btn(
            "hud.deviceSettings",
            &hud.tr("launch.deviceSettings.title", "Device settings"),
            hud.device_settings_btn,
            Some(matches!(hud.open_popover, HudPopoverKind::DeviceSettings).to_string()),
        ),
        btn(
            "hud.cursor",
            &hud.tr("launch.cursor.name", "Editable cursor"),
            hud.cursor_btn,
            Some(hud.editable_cursor.to_string()),
        ),
        btn(
            "hud.record",
            &if hud.saving {
                hud.tr("launch.recording.saving", "Saving…")
            } else if hud.recording {
                hud.tr("launch.recording.stop", "Stop recording")
            } else {
                hud.tr("launch.recording.start", "Start recording")
            },
            hud.record_btn,
            Some(hud.recording.to_string()),
        ),
    ]);
    if hud.recording {
        children.push(btn(
            "hud.pause",
            &if hud.paused {
                hud.tr("launch.tooltips.resumeRecording", "Resume recording")
            } else {
                hud.tr("launch.tooltips.pauseRecording", "Pause recording")
            },
            hud.pause_btn,
            Some(hud.paused.to_string()),
        ));
        children.push(btn(
            "hud.restart",
            &hud.tr("launch.tooltips.restartRecording", "Restart recording"),
            hud.restart_btn,
            None,
        ));
        children.push(btn(
            "hud.cancel",
            &hud.tr("launch.tooltips.cancelRecording", "Cancel recording"),
            hud.cancel_btn,
            None,
        ));
        children.push(btn(
            "hud.marker",
            &hud.tr("shortcuts.actions.addMarker", "Add marker"),
            hud.marker_btn,
            Some(hud.marker_count.to_string()),
        ));
    } else {
        children.push(btn(
            "hud.openStudio",
            &hud.tr("launch.tooltips.openStudio", "Open Studio"),
            hud.studio_btn,
            None,
        ));
    }
    children.push(btn(
        "hud.notes",
        &hud.tr("launch.tooltips.openNotes", "Speaker notes"),
        hud.notes_btn,
        Some(hud.notes_open.to_string()),
    ));
    children.push(btn(
        "hud.language",
        &format!("{}: {}", hud.tr("launch.language", "Language"), hud.locale_label),
        hud.locale_btn,
        Some(hud.locale_label.clone()),
    ));
    children.push(btn(
        "hud.hide",
        &hud.tr("launch.tooltips.hideHUD", "Hide recording bar"),
        hud.hide_btn,
        None,
    ));
    children.push(btn(
        "hud.quit",
        &hud.tr("launch.tooltips.closeApp", "Quit OpenScreen"),
        hud.close_btn,
        None,
    ));
    for item in &hud.popover_items {
        children.push(btn(
            &item.id,
            &item.label,
            item.rect,
            Some(item.active.to_string()),
        ));
    }

    UiAutomationNode {
        automation_id: "openscreen.hud.root".into(),
        role: UiaRole::Window,
        name: "OpenScreen HUD".into(),
        locale: hud.active_locale.clone(),
        rtl: crate::theme::is_rtl_locale(&hud.active_locale),
        bounds: RectF {
            x: 0.0,
            y: 0.0,
            width: hud.bounds.width,
            height: hud.bounds.height,
        },
        value: None,
        children,
    }
}

// ---------------------------------------------------------------------------
// Invariant (2b): Win32 IME Composition State (CJK & RTL input)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImeCompositionState {
    pub committed: String,
    pub composing: String,
    pub cursor_utf16: usize,
    pub active: bool,
}

impl ImeCompositionState {
    pub fn start_composition(&mut self) {
        self.active = true;
        self.composing.clear();
    }

    pub fn update_composition(&mut self, comp_str: &str, cursor_utf16: usize) {
        self.active = true;
        self.composing = comp_str.to_string();
        self.cursor_utf16 = cursor_utf16;
    }

    pub fn commit_result(&mut self, result_str: &str) {
        self.committed.push_str(result_str);
        self.composing.clear();
        self.cursor_utf16 = self.committed.encode_utf16().count();
    }

    pub fn end_composition(&mut self) {
        self.active = false;
        self.composing.clear();
    }

    pub fn push_char(&mut self, ch: char) {
        if ch == '\x08' {
            self.committed.pop();
        } else if !ch.is_control() {
            self.committed.push(ch);
        }
        self.cursor_utf16 = self.committed.encode_utf16().count();
    }

    pub fn display_text(&self) -> String {
        if self.composing.is_empty() {
            self.committed.clone()
        } else {
            format!("{}{}", self.committed, self.composing)
        }
    }
}

/// Complete verbatim Editor hover tooltip resolver (`technical-documentation/engineering/tooltips.md`
/// & `round_14_cutout_perf_audit.md §5.2`).
///
/// Rules enforced here:
/// - Text-labelled mode tabs (`Edit`, `Media`, `Rec`), `Style`, and `Export` pills carry NO tooltip.
/// - Disabled Undo/Redo buttons STILL resolve tooltips (`tooltips.md §6`).
/// - Shortcut keys are NEVER baked into `text`; they are passed separately in `shortcut` for `<kbd>` pill rendering.
/// - Suppresses tooltips automatically whenever any drag, menu, popover, dropdown, or dialog is active.
pub fn resolve_editor_tooltip(
    state: &EditorPilotState,
    layout: &EditorLayout,
    px: f32,
    py: f32,
) -> Option<EditorTooltipSpec> {
    if state.has_blocking_tooltip_overlay() || state.divider_at(layout, px, py).is_some() {
        return None;
    }

    let kbd = |act: crate::shortcuts_store::ShortcutActionId| -> Option<String> {
        Some(state.shortcuts.binding_for(act).format_keycap())
    };
    let tip = |id: &str,
               text: String,
               shortcut: Option<String>,
               anchor: RectF,
               preferred_side: TooltipSide|
     -> EditorTooltipSpec {
        EditorTooltipSpec {
            id: id.to_owned(),
            text,
            shortcut,
            anchor,
            preferred_side,
        }
    };

    // ── 0. Modal Dialog Tooltips (all modals; never leak background editor controls) ──
    if state.dialog != ActiveDialog::None {
        for ctrl in layout.dialog_controls.iter().rev() {
            if !ctrl.rect.contains(px, py)
                || is_dialog_control_clipped(&ctrl.id, layout.dialog_body_rect, px, py)
            {
                continue;
            }
            if ctrl.id == "dlg.closeX" {
                return Some(tip(
                    "dlg.closeX",
                    state.tr_bi("common.actions.close", "Close", "Fermer").to_string(),
                    Some("Esc".to_string()),
                    ctrl.rect,
                    TooltipSide::Bottom,
                ));
            }
            if ctrl.id == "dlg.set.back" {
                return Some(tip(
                    "dlg.set.back",
                    state.tr_bi("common.actions.back", "Back", "Retour").to_string(),
                    None,
                    ctrl.rect,
                    TooltipSide::Bottom,
                ));
            }
            if ctrl.id.starts_with("dlg.ch.del.") {
                return Some(tip(
                    &ctrl.id,
                    state
                        .tr_bi(
                            "ai.chat.deleteConversation",
                            "Delete conversation",
                            "Supprimer la conversation",
                        )
                        .to_string(),
                    None,
                    ctrl.rect,
                    TooltipSide::Top,
                ));
            }
            if ctrl.id == "dlg.mr.ref" {
                return Some(tip(
                    "dlg.mr.ref",
                    state.tr_bi("common.actions.refresh", "Refresh", "Actualiser").to_string(),
                    None,
                    ctrl.rect,
                    TooltipSide::Top,
                ));
            }
            if ctrl.id == "dlg.avst.delCue" {
                return Some(tip(
                    "dlg.avst.delCue",
                    state.tr_bi("avatar.deleteCue", "Delete cue", "Supprimer le repère").to_string(),
                    None,
                    ctrl.rect,
                    TooltipSide::Top,
                ));
            }
            if ctrl.id.starts_with("dlg.sc.oneReset.") {
                return Some(tip(
                    &ctrl.id,
                    state
                        .tr_bi("shortcuts.resetOne", "Reset shortcut", "Réinitialiser le raccourci")
                        .to_string(),
                    None,
                    ctrl.rect,
                    TooltipSide::Top,
                ));
            }
            match &ctrl.action {
                InspectorControlAction::RefreshRecordSources => {
                    return Some(tip(
                        "src.refresh",
                        state
                            .tr_bi("rec.refreshSources", "Refresh sources", "Actualiser les sources")
                            .to_string(),
                        None,
                        ctrl.rect,
                        TooltipSide::Bottom,
                    ));
                }
                InspectorControlAction::ToggleSettingsSyncHelp => {
                    return Some(tip(
                        "dlg.set.tts.syncHelp",
                        state
                            .tr_bi(
                                "settings.tts.syncModeHelpTip",
                                "About sync modes",
                                "À propos des modes de synchronisation",
                            )
                            .to_string(),
                        None,
                        ctrl.rect,
                        TooltipSide::Top,
                    ));
                }
                InspectorControlAction::SelectFalLipsyncMode(m) => {
                    let txt = match m.as_str() {
                        "bounce" => state.tr_bi(
                            "settings.tts.syncBounceTip",
                            "Bounce (Recommended): plays your webcam clip forward and backward smoothly when the inserted speech is longer than the webcam segment.",
                            "Bounce (Recommandé) : lit la webcam en aller-retour fluide lorsque la phrase insérée est plus longue que le segment vidéo.",
                        ),
                        "loop" => state.tr_bi(
                            "settings.tts.syncLoopTip",
                            "Loop: repeats the webcam segment from the start when the inserted speech is longer than the source clip.",
                            "Loop : répète le segment webcam depuis le début lorsque la phrase insérée est plus longue.",
                        ),
                        _ => state.tr_bi(
                            "settings.tts.syncCutoffTip",
                            "Cut off: trims the output to the shorter duration between audio and webcam without looping video.",
                            "Cut off : coupe la sortie à la durée la plus courte entre l'audio et la webcam sans boucler la vidéo.",
                        ),
                    };
                    return Some(tip(
                        &format!("dlg.sync.{m}"),
                        txt.to_string(),
                        None,
                        ctrl.rect,
                        TooltipSide::Top,
                    ));
                }
                InspectorControlAction::SelectFalVideoResolution(r)
                | InspectorControlAction::SelectAvatarResolution(r) => {
                    let txt = match r.as_str() {
                        "480p" => state.tr_bi(
                            "settings.tts.res480Tip",
                            "480p: fastest and lowest cost — ideal for small PiP webcam overlays.",
                            "480p : plus rapide et économique — idéal en petite vignette PiP.",
                        ),
                        "1080p" => state.tr_bi(
                            "settings.tts.res1080Tip",
                            "1080p: Full HD — best for fullscreen presenters and large camera layouts.",
                            "1080p : Full HD — idéal en plein écran ou grande caméra.",
                        ),
                        _ => state.tr_bi(
                            "settings.tts.res720Tip",
                            "720p: balanced sharpness and speed (supports longer clips up to 60s on OmniHuman).",
                            "720p : bon équilibre netteté / vitesse (supporte des clips jusqu'à 60 s sur OmniHuman).",
                        ),
                    };
                    return Some(tip(
                        &format!("dlg.res.{}.{r}", ctrl.id),
                        txt.to_string(),
                        None,
                        ctrl.rect,
                        TooltipSide::Top,
                    ));
                }
                InspectorControlAction::AvatarStartGuidedCapture => {
                    let txt = if state.avatar_profile.has_video_sample()
                        || state.avatar_profile.has_voice_sample()
                        || state.avatar_profile.has_portrait()
                    {
                        state.tr_bi(
                            "settings.avatar.rerecordTip",
                            "Record a new 10s video and voice sample. Cancel to keep your current files.",
                            "Enregistrez une nouvelle prise vidéo et voix de 10 s. Annuler conserve vos fichiers.",
                        )
                    } else {
                        state.tr_bi(
                            "settings.avatar.recordTip",
                            "Record 10s of video and voice locally for clips without a camera.",
                            "Enregistrez 10 s de vidéo et de voix sur cet appareil pour les clips sans caméra.",
                        )
                    };
                    return Some(tip(
                        "dlg.av.rec",
                        txt.to_string(),
                        None,
                        ctrl.rect,
                        TooltipSide::Top,
                    ));
                }
                InspectorControlAction::AvatarClearProfile => {
                    let txt = state.tr_bi(
                        "settings.avatar.deleteTip",
                        "Deletes your video, portrait, voice sample and cached clones.",
                        "Supprime votre vidéo, votre portrait, votre échantillon vocal et les clones en cache.",
                    );
                    return Some(tip(
                        "dlg.av.clear",
                        txt.to_string(),
                        None,
                        ctrl.rect,
                        TooltipSide::Top,
                    ));
                }
                _ if ctrl.id == "dlg.set.tts.syncLbl" => {
                    let txt = state.tr_bi(
                        "settings.tts.syncModeOverview",
                        "Controls how the webcam clip adapts when the inserted speech is longer than the source webcam segment.",
                        "Définit comment la webcam s'adapte quand la parole insérée est plus longue que le segment webcam.",
                    );
                    return Some(tip(
                        "dlg.sync.lbl",
                        txt.to_string(),
                        None,
                        ctrl.rect,
                        TooltipSide::Top,
                    ));
                }
                _ if ctrl.label == "×" => {
                    return Some(tip(
                        &ctrl.id,
                        state.tr_bi("common.actions.close", "Close", "Fermer").to_string(),
                        None,
                        ctrl.rect,
                        TooltipSide::Top,
                    ));
                }
                _ => {}
            }
        }
        return None;
    }

    // ── 1. TopBar (`preferred_side = Bottom`) ────────────────────────────────
    if layout.chat_toggle_btn.width > 0.0 && layout.chat_toggle_btn.contains(px, py) {
        return Some(tip(
            "topbar.chatToggle",
            state
                .tr_bi(
                    "editor.topbar.toggleChatPanel",
                    "Toggle AI chat panel",
                    "Afficher/masquer le panneau de discussion IA",
                )
                .to_string(),
            None,
            layout.chat_toggle_btn,
            TooltipSide::Bottom,
        ));
    }
    if layout.project_badge_rect.width > 0.0 && layout.project_badge_rect.contains(px, py) {
        let dot_r = RectF {
            x: if layout.rtl {
                layout.project_badge_rect.x + layout.project_badge_rect.width - 24.0
            } else {
                layout.project_badge_rect.x
            },
            y: layout.project_badge_rect.y,
            width: 24.0,
            height: layout.project_badge_rect.height,
        };
        if dot_r.contains(px, py) {
            let txt = if state.dirty {
                state
                    .tr_bi(
                        "editor.topbar.unsavedChanges",
                        "Unsaved changes",
                        "Modifications non enregistrées",
                    )
                    .to_string()
            } else {
                state
                    .tr_bi(
                        "editor.topbar.allSaved",
                        "All changes saved",
                        "Toutes les modifications sont enregistrées",
                    )
                    .to_string()
            };
            return Some(tip("topbar.saveDot", txt, None, dot_r, TooltipSide::Bottom));
        }
    }
    if layout.undo_btn.width > 0.0 && layout.undo_btn.contains(px, py) {
        return Some(tip(
            "topbar.undo",
            state.tr_bi("common.actions.undo", "Undo", "Annuler").to_string(),
            Some("Ctrl + Z".to_string()),
            layout.undo_btn,
            TooltipSide::Bottom,
        ));
    }
    if layout.redo_btn.width > 0.0 && layout.redo_btn.contains(px, py) {
        return Some(tip(
            "topbar.redo",
            state.tr_bi("common.actions.redo", "Redo", "Rétablir").to_string(),
            Some("Ctrl + Shift + Z".to_string()),
            layout.redo_btn,
            TooltipSide::Bottom,
        ));
    }
    if layout.topbar_update_btn.width > 0.0 && layout.topbar_update_btn.contains(px, py) {
        if let Some(ref ver) = state.available_update_version {
            let txt = state
                .tr_bi(
                    "editor.topbar.updateTo",
                    "Update to {{version}}",
                    "Mettre à jour vers {{version}}",
                )
                .replace("{{version}}", ver);
            return Some(tip(
                "topbar.update",
                txt,
                None,
                layout.topbar_update_btn,
                TooltipSide::Bottom,
            ));
        }
    }
    // HeaderBar Presets always provides a hover tooltip (both full and compact icon-only widths, `WIN-10`).
    if layout.presets_btn.width > 0.0 && layout.presets_btn.contains(px, py) {
        return Some(tip(
            "topbar.presets",
            state.tr_bi("settings.stylePresets.title", "Style presets", "Styles").to_string(),
            None,
            layout.presets_btn,
            TooltipSide::Bottom,
        ));
    }
    if layout.settings_btn.width > 0.0 && layout.settings_btn.contains(px, py) {
        return Some(tip(
            "topbar.settings",
            if state.locale.starts_with("fr") {
                "Paramètres".to_string()
            } else {
                "Settings".to_string()
            },
            Some("Ctrl+,".to_string()),
            layout.settings_btn,
            TooltipSide::Bottom,
        ));
    }
    if layout.export_btn.width > 0.0
        && layout.export_btn.width <= 44.0
        && layout.export_btn.contains(px, py)
    {
        return Some(tip(
            "topbar.export",
            state.tr_bi("editor.topbar.export", "Export", "Exporter").to_string(),
            None,
            layout.export_btn,
            TooltipSide::Bottom,
        ));
    }
    if layout.mode_media_btn.width > 0.0 && layout.mode_media_btn.width < 52.0 {
        let [m_lbl, e_lbl, r_lbl] = state.mode_labels();
        for (id, lbl, r) in [
            ("topbar.modeMedia", m_lbl, layout.mode_media_btn),
            ("topbar.modeEdit", e_lbl, layout.mode_edit_btn),
            ("topbar.modeRec", r_lbl, layout.mode_rec_btn),
        ] {
            if r.contains(px, py) {
                return Some(tip(id, lbl.to_string(), None, r, TooltipSide::Bottom));
            }
        }
    }

    // ── 2. Timeline Toolbar, Transport, Clips, Trails, LayoutLane & Nav Bar ─
    if state.mode == EditorWorkspaceMode::Edit {
        for &(kind, rect) in &layout.timeline_tools {
            if rect.contains(px, py) {
                let (id, text, sc) = match kind {
                    TimelineToolKind::AutoEnhance => (
                        "tl.autoEnhance",
                        state
                            .tr_bi("timeline.toolbar.autoEnhance", "Auto-enhance", "Amélioration auto")
                            .to_string(),
                        None,
                    ),
                    TimelineToolKind::AddTrim => (
                        "tl.addTrim",
                        state
                            .tr_bi(
                                "timeline.buttons.addTrim",
                                "Add a trim: removes a section of the video at the current time",
                                "Ajouter une coupe : supprime une section de la vidéo à l'instant actuel",
                            )
                            .to_string(),
                        kbd(crate::shortcuts_store::ShortcutActionId::AddTrim),
                    ),
                    TimelineToolKind::SplitClip => (
                        "tl.splitClip",
                        state
                            .tr_bi(
                                "timeline.buttons.splitClip",
                                "Split clip at playhead",
                                "Couper le clip à la tête de lecture",
                            )
                            .to_string(),
                        None,
                    ),
                    TimelineToolKind::AddAnnotation => (
                        "tl.addAnnotation",
                        state
                            .tr_bi(
                                "timeline.buttons.addAnnotation",
                                "Add text, an arrow, an image or a blur at the current time",
                                "Ajouter du texte, une flèche, une image ou un flou à l'instant actuel",
                            )
                            .to_string(),
                        kbd(crate::shortcuts_store::ShortcutActionId::AddAnnotation),
                    ),
                    TimelineToolKind::AddAudio => (
                        "tl.addAudio",
                        if state.locale.starts_with("fr") {
                            "Importer un fichier audio".to_string()
                        } else {
                            "Import audio file".to_string()
                        },
                        kbd(crate::shortcuts_store::ShortcutActionId::AddAudio),
                    ),
                    TimelineToolKind::AddSpeed => (
                        "tl.addSpeed",
                        state
                            .tr_bi(
                                "timeline.buttons.addSpeed",
                                "Add a speed change at the current time",
                                "Ajouter un changement de vitesse à l'instant actuel",
                            )
                            .to_string(),
                        kbd(crate::shortcuts_store::ShortcutActionId::AddSpeed),
                    ),
                    TimelineToolKind::AddZoom => (
                        "tl.addZoom",
                        state
                            .tr_bi(
                                "timeline.buttons.addZoom",
                                "Add a zoom at the current time",
                                "Ajouter un zoom à l'instant actuel",
                            )
                            .to_string(),
                        kbd(crate::shortcuts_store::ShortcutActionId::AddZoom),
                    ),
                    TimelineToolKind::AutoFocusAll => (
                        "tl.autoFocusAll",
                        state
                            .tr_bi(
                                "timeline.buttons.autoFocusAllTip",
                                "All zooms follow the cursor. Off: you choose the focus of each zoom.",
                                "Tous les zooms suivent le curseur. Désactivé : vous choisissez le focus de chaque zoom.",
                            )
                            .to_string(),
                        None,
                    ),
                    TimelineToolKind::ChangeLayout => (
                        "tl.changeLayout",
                        state
                            .tr_bi(
                                "timeline.layouts.changeHere",
                                "Change layout here",
                                "Changer la disposition ici",
                            )
                            .to_string(),
                        kbd(crate::shortcuts_store::ShortcutActionId::ChangeLayout),
                    ),
                    TimelineToolKind::ClearTimeline => (
                        "tl.clearTimeline",
                        state
                            .tr_bi(
                                "timeline.buttons.clearTimeline",
                                "Remove all zooms, trims, speeds, annotations and Full Camera. Clips, audio and captions stay.",
                                "Supprimer tous les zooms, coupes, vitesses, annotations et Plein écran caméra. Les clips, l'audio et les sous-titres restent.",
                            )
                            .to_string(),
                        None,
                    ),
                };
                return Some(tip(id, text, sc, rect, TooltipSide::Top));
            }
        }
        if layout.timeline_zoom_out_btn.width > 0.0 && layout.timeline_zoom_out_btn.contains(px, py)
        {
            return Some(tip(
                "tl.zoomOut",
                state
                    .tr_bi("timeline.zoom.out", "Zoom out timeline", "Dézoomer la timeline")
                    .to_string(),
                Some("Ctrl + -".to_string()),
                layout.timeline_zoom_out_btn,
                TooltipSide::Top,
            ));
        }
        if layout.timeline_zoom_fit_btn.width > 0.0 && layout.timeline_zoom_fit_btn.contains(px, py)
        {
            return Some(tip(
                "tl.zoomFit",
                state
                    .tr_bi(
                        "timeline.zoom.reset",
                        "Reset timeline zoom",
                        "Réinitialiser le zoom de la timeline",
                    )
                    .to_string(),
                Some("Ctrl + 0".to_string()),
                layout.timeline_zoom_fit_btn,
                TooltipSide::Top,
            ));
        }
        if layout.timeline_zoom_in_btn.width > 0.0 && layout.timeline_zoom_in_btn.contains(px, py) {
            return Some(tip(
                "tl.zoomIn",
                state
                    .tr_bi("timeline.zoom.in", "Zoom in timeline", "Zoomer la timeline")
                    .to_string(),
                Some("Ctrl + +".to_string()),
                layout.timeline_zoom_in_btn,
                TooltipSide::Top,
            ));
        }
        if layout.transport_play_btn.contains(px, py) {
            let txt = if state.playing {
                state.tr_bi("common.actions.pause", "Pause", "Pause").to_string()
            } else {
                state.tr_bi("common.actions.play", "Play", "Lecture").to_string()
            };
            return Some(tip(
                "tl.playPause",
                txt,
                kbd(crate::shortcuts_store::ShortcutActionId::PlayPause),
                layout.transport_play_btn,
                TooltipSide::Top,
            ));
        }
        if layout.transport_timecode_rect.contains(px, py) {
            let readout = openscreen_core::audio_live::transport_clock_readout(
                &state.doc,
                state.timeline_sec,
                state.transport_clock,
            );
            let txt = if state.transport_clock.is_output() {
                state
                    .tr(
                        "editor.transport.timelineClockHint",
                        "Time in the exported video, after cuts and speed changes. Click to show timeline time",
                    )
                    .to_string()
            } else {
                state
                    .tr(
                        "editor.transport.outputClockHint",
                        "In the exported video: {{position}} / {{length}}. Click to show this time instead",
                    )
                    .replace("{{position}}", &format_timecode(readout.output_current_sec))
                    .replace("{{length}}", &format_timecode(readout.output_total_sec))
            };
            return Some(tip(
                "tl.transportClock",
                txt,
                None,
                layout.transport_timecode_rect,
                TooltipSide::Top,
            ));
        }

        if layout.track_viewport.contains(px, py) {
            // Clip card pencil/sparkles & trash badges
            for pill in layout.pills.iter().rev() {
                if pill.kind == TimelinePillKind::Clip {
                    if let Some(del_r) =
                        clip_delete_badge_rect(pill.rect)
                    {
                        if del_r.contains(px, py) {
                            return Some(tip(
                                &format!("clip.del.{}", pill.id),
                                if pill.is_synth_speech {
                                    "Delete inserted speech & rejoin clip".to_string()
                                } else {
                                    state
                                        .tr_bi(
                                            "timeline.toolbar.deleteClip",
                                            "Delete clip",
                                            "Supprimer le clip",
                                        )
                                        .to_string()
                                },
                                None,
                                del_r,
                                TooltipSide::Top,
                            ));
                        }
                    }
                    if let Some(edit_r) = clip_edit_badge_rect(pill.rect) {
                        if edit_r.contains(px, py) {
                            return Some(tip(
                                &format!("clip.edit.{}", pill.id),
                                state
                                    .tr_bi(
                                        "timeline.toolbar.editInOutPoints",
                                        "Edit start and end",
                                        "Modifier le début et la fin",
                                    )
                                    .to_string(),
                                None,
                                edit_r,
                                TooltipSide::Top,
                            ));
                        }
                    }
                }
            }

            // LayoutLane boundary handles & segments
            for seg in &layout.layout_segments {
                if let Some(bh) = seg.boundary_handle {
                    if bh.contains(px, py) {
                        let txt = state
                            .tr_bi(
                                "timeline.layouts.moveBoundary",
                                "Move the change at {{time}}",
                                "Déplacer le changement à {{time}}",
                            )
                            .replace("{{time}}", &format_timecode(seg.start_sec));
                        return Some(tip(
                            &format!("layout.bound.{}", seg.id),
                            txt,
                            None,
                            bh,
                            TooltipSide::Top,
                        ));
                    }
                }
                if seg.rect.contains(px, py) {
                    let txt = format!(
                        "{} · {} – {}",
                        layout_choice_display_name(state, seg.preset, seg.pip_anchor),
                        format_timecode(seg.start_sec),
                        format_timecode(seg.end_sec),
                    );
                    return Some(tip(
                        &format!("layout.seg.{}", seg.id),
                        txt,
                        None,
                        seg.rect,
                        TooltipSide::Top,
                    ));
                }
            }

            // Zoom transition trails (zoom-in / zoom-out / pan + cut warnings)
            for (idx, trail) in layout.zoom_trails.iter().enumerate() {
                if trail.rect.contains(px, py) {
                    let txt = match trail.kind {
                        ZoomTrailKind::ZoomIn => {
                            if trail.cut_rect.is_some() {
                                state
                                    .tr_bi(
                                        "timeline.trails.zoomInCut",
                                        "A trim removes part of the zoom-in. The export jumps at the cut.",
                                        "Une coupe supprime une partie du zoom avant. L'export saute à la coupe.",
                                    )
                                    .replace("{{seconds}} s", "part")
                            } else {
                                state
                                    .tr_bi(
                                        "timeline.trails.zoomIn",
                                        "Zoom-in: the view moves in until the zoom starts",
                                        "Zoom avant : la vue se rapproche jusqu'au début du zoom",
                                    )
                                    .to_string()
                            }
                        }
                        ZoomTrailKind::ZoomOut => {
                            if trail.cut_rect.is_some() {
                                state
                                    .tr_bi(
                                        "timeline.trails.zoomOutCut",
                                        "A trim removes part of the zoom-out. The export jumps at the cut.",
                                        "Une coupe supprime une partie du zoom arrière. L'export saute à la coupe.",
                                    )
                                    .replace("{{seconds}} s", "part")
                            } else {
                                state
                                    .tr_bi(
                                        "timeline.trails.zoomOut",
                                        "Zoom-out: the view moves back out after the zoom ends",
                                        "Zoom arrière : la vue s'éloigne après la fin du zoom",
                                    )
                                    .to_string()
                            }
                        }
                        ZoomTrailKind::Pan => state
                            .tr_bi(
                                "timeline.trails.pan",
                                "Pan: the view moves straight to the next zoom",
                                "Panoramique : la vue se déplace directement vers le zoom suivant",
                            )
                            .to_string(),
                    };
                    return Some(tip(
                        &format!("tl.trail.{idx}"),
                        txt,
                        None,
                        trail.rect,
                        TooltipSide::Top,
                    ));
                }
            }
        }

        // Bottom pan/zoom navigator bar grips & thumb
        if let Some(lg) = layout.nav_left_grip {
            if lg.contains(px, py) {
                return Some(tip(
                    "tl.nav.leftGrip",
                    state
                        .tr_bi("timeline.labels.zoomTip", "Zoom the timeline", "Zoomer la timeline")
                        .to_string(),
                    None,
                    lg,
                    TooltipSide::Top,
                ));
            }
        }
        if let Some(rg) = layout.nav_right_grip {
            if rg.contains(px, py) {
                return Some(tip(
                    "tl.nav.rightGrip",
                    state
                        .tr_bi("timeline.labels.zoomTip", "Zoom the timeline", "Zoomer la timeline")
                        .to_string(),
                    None,
                    rg,
                    TooltipSide::Top,
                ));
            }
        }
        if let Some(thumb) = layout.nav_thumb_rect {
            if thumb.contains(px, py) {
                return Some(tip(
                    "tl.nav.thumb",
                    state
                        .tr_bi("timeline.labels.panTip", "Scroll the timeline", "Faire défiler la timeline")
                        .to_string(),
                    None,
                    thumb,
                    TooltipSide::Top,
                ));
            }
        }

        // ── 3. Right Facet Rail (`preferred_side = Left`) ────────────────────
        for &(facet, rect) in &layout.inspector_facet_btns {
            if rect.contains(px, py) {
                if facet == InspectorFacet::Transcript {
                    if let Some(p) = &state.narration.generation {
                        let fr = state.locale.starts_with("fr");
                        let stage = p.title(fr);
                        let label = if fr { "Transcription" } else { "Transcript" };
                        return Some(tip("rail.transcript.progress", format!("{label} · {stage}"), None, rect, TooltipSide::Left));
                    }
                }
                let (id, txt) = match facet {
                    InspectorFacet::Effects => (
                        "rail.effects",
                        state.tr_bi(
                            "settings.facets.tips.effects",
                            "Background, frame, padding, roundness and shadow",
                            "Arrière-plan, cadre, marge, arrondi et ombre",
                        ),
                    ),
                    InspectorFacet::Layout => (
                        "rail.layout",
                        state.tr_bi(
                            "settings.facets.tips.layout",
                            "Camera layout, shape, position and background",
                            "Disposition caméra, forme, position et arrière-plan",
                        ),
                    ),
                    InspectorFacet::Audio => (
                        "rail.audio",
                        state.tr_bi(
                            "settings.facets.tips.audio",
                            "Recording volume and voice enhancement",
                            "Volume de la capture et amélioration vocale",
                        ),
                    ),
                    InspectorFacet::Cursor => (
                        "rail.cursor",
                        state.tr_bi(
                            "settings.facets.tips.cursor",
                            "Cursor theme, size, smoothing and click effects",
                            "Thème du curseur, taille, lissage et effets de clic",
                        ),
                    ),
                    InspectorFacet::Transcript => (
                        "rail.transcript",
                        state.tr_bi(
                            "settings.facets.tips.transcript",
                            "Transcript, word editing and captions",
                            "Transcription, édition de mots et sous-titres",
                        ),
                    ),
                };
                return Some(tip(id, txt.to_string(), None, rect, TooltipSide::Left));
            }
        }
        if layout.rail_edit_clip_btn.width > 0.0 && layout.rail_edit_clip_btn.contains(px, py) {
            return Some(tip(
                "rail.editClip",
                state
                    .tr_bi(
                        "editor.inspector.editClipTip",
                        "Trim, crop and rotate a clip",
                        "Couper, recadrer et pivoter un clip",
                    )
                    .to_string(),
                None,
                layout.rail_edit_clip_btn,
                TooltipSide::Left,
            ));
        }

        // ── 4. Inspector Header & Icon-Only Controls ─────────────────────────
        if layout.inspector.width > 0.0 {
            if let Some(act_btn) = layout.inspector_header_action_btn {
                if act_btn.contains(px, py) {
                    if state.selection_pane() {
                        return Some(tip(
                            "insp.header.closeSelection",
                            state.tr_bi("common.actions.close", "Close", "Fermer").to_string(),
                            None,
                            act_btn,
                            TooltipSide::Bottom,
                        ));
                    } else if state.transcript_subtab == TranscriptSubtab::Captions {
                        return Some(tip(
                            "insp.header.backTranscript",
                            state
                                .tr_bi(
                                    "settings.captions.backToTranscript",
                                    "Back to transcript",
                                    "Retour à la transcription",
                                )
                                .to_string(),
                            None,
                            act_btn,
                            TooltipSide::Bottom,
                        ));
                    } else if act_btn.width <= 40.0 {
                        return Some(tip(
                            "insp.header.captions",
                            state
                                .tr_bi("settings.facets.captions", "Captions", "Sous-titres")
                                .to_string(),
                            None,
                            act_btn,
                            TooltipSide::Bottom,
                        ));
                    }
                }
            }
            if let Some(set_btn) = layout.inspector_settings_btn {
                if set_btn.contains(px, py) {
                    return Some(tip(
                        "insp.aiSettings",
                        state
                            .tr_bi(
                                "editor.inspector.aiSettingsTip",
                                "AI Settings (Voice & Lip-Sync)",
                                "Paramètres IA (Voix et lip-sync)",
                            )
                            .to_string(),
                        None,
                        set_btn,
                        TooltipSide::Bottom,
                    ));
                }
            }
            if layout.inspector_help_btn.width > 0.0 && layout.inspector_help_btn.contains(px, py) {
                return Some(tip(
                    "insp.help",
                    state
                        .tr_bi("editor.inspector.aboutPane", "About this pane", "À propos de ce panneau")
                        .to_string(),
                    None,
                    layout.inspector_help_btn,
                    TooltipSide::Bottom,
                ));
            }
            if layout.inspector_collapse_btn.width > 0.0
                && layout.inspector_collapse_btn.contains(px, py)
            {
                let txt = if state.selected_id.is_some() {
                    state.tr_bi("common.actions.close", "Close", "Fermer").to_string()
                } else {
                    state
                        .tr_bi(
                            "editor.inspector.collapse",
                            "Collapse inspector",
                            "Replier l'inspecteur",
                        )
                        .to_string()
                };
                return Some(tip(
                    "insp.collapse",
                    txt,
                    None,
                    layout.inspector_collapse_btn,
                    TooltipSide::Bottom,
                ));
            }

            if layout.inspector_body_rect.contains(px, py) {
                for ctrl in layout.inspector_controls.iter().rev() {
                    if !ctrl.rect.contains(px, py) {
                        continue;
                    }
                    if matches!(ctrl.action, InspectorControlAction::Narration(crate::narration::Action::Record)) {
                        return Some(tip(&ctrl.id, ctrl.value_label.clone(), kbd(crate::shortcuts_store::ShortcutActionId::RecordVoiceover), ctrl.rect, TooltipSide::Top));
                    }
                    if matches!(ctrl.action, InspectorControlAction::TranscriptReview(crate::transcript_review::Command::Options)) {
                        return Some(tip(&ctrl.id, ctrl.value_label.clone(), None, ctrl.rect, TooltipSide::Top));
                    }
                    if let InspectorControlAction::Narration(action) = &ctrl.action {
                        use crate::narration::Action;
                        let fr = state.locale.starts_with("fr");
                        match action {
                            Action::RestoreCut { .. } => return Some(tip(&ctrl.id, ctrl.label.clone(), None, ctrl.rect, TooltipSide::Top)),
                            Action::Generate => return Some(tip(&ctrl.id, if fr { "Finaliser les voix et les caméras" } else { "Finalize voices and cameras" }.into(), Some("Ctrl + Enter".into()), ctrl.rect, TooltipSide::Top)),
                            _ => {}
                        }
                    }
                    if matches!(ctrl.visual, ControlVisual::Narration(crate::narration_view::Decoration::Menu | crate::narration_view::Decoration::Footer)) {
                        return None;
                    }
                    if matches!(ctrl.visual, ControlVisual::ResetIconButton) {
                        return Some(tip(
                            &format!("insp.reset.{}", ctrl.id),
                            state
                                .tr_bi(
                                    "common.actions.resetToDefault",
                                    "Reset to default",
                                    "Réinitialiser par défaut",
                                )
                                .to_string(),
                            None,
                            ctrl.rect,
                            TooltipSide::Top,
                        ));
                    }
                    match &ctrl.action {
                        InspectorControlAction::UploadCustomWallpaper => {
                            return Some(tip(
                                "insp.wp.upload",
                                state
                                    .tr_bi(
                                        "settings.effects.uploadCustomImage",
                                        "Upload custom image",
                                        "Importer une image personnalisée",
                                    )
                                    .to_string(),
                                None,
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        InspectorControlAction::SelectWallpaperNum(n) => {
                            return Some(tip(
                                &format!("insp.wp.{n}"),
                                format!("Wallpaper {n}"),
                                None,
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        InspectorControlAction::SelectCustomWallpaper(_) => {
                            let name = if ctrl.label.trim().is_empty() {
                                "Custom wallpaper".to_string()
                            } else {
                                ctrl.label.clone()
                            };
                            return Some(tip(
                                &format!("insp.cwp.{}", ctrl.id),
                                name,
                                None,
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        InspectorControlAction::SelectGradientPreset(_)
                        | InspectorControlAction::SelectSolidColor(_)
                        | InspectorControlAction::SelectCamGradientPreset(_)
                        | InspectorControlAction::SelectCamSolidColor(_)
                        | InspectorControlAction::OpenColorPicker(_)
                        | InspectorControlAction::SetCaptionColor(_)
                        | InspectorControlAction::SetCaptionPlate(_)
                        | InspectorControlAction::SetCamCustomBg(_)
                            if ctrl.kind == PanelControlKind::Swatch
                                && !ctrl.label.trim().is_empty() =>
                        {
                            return Some(tip(
                                &format!("insp.swatch.{}", ctrl.id),
                                ctrl.label.clone(),
                                None,
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        InspectorControlAction::SelectCursorTheme(_)
                            if !ctrl.label.trim().is_empty() =>
                        {
                            return Some(tip(
                                &format!("insp.cur.{}", ctrl.id),
                                ctrl.label.clone(),
                                None,
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        InspectorControlAction::SubmitTranscriptInsert => {
                            return Some(tip(
                                "insp.inline.commit",
                                state
                                    .tr_bi(
                                        "settings.transcript.commitInsertTip",
                                        "Generate voice & lip-sync",
                                        "Générer la voix et le lip-sync",
                                    )
                                    .to_string(),
                                Some("Enter".into()),
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        InspectorControlAction::RegenerateInsertedSpeechClip(_) => {
                            return Some(tip(
                                "insp.inline.regen",
                                state
                                    .tr_bi(
                                        "settings.transcript.regenInsertTip",
                                        "Regenerate voice & lip-sync",
                                        "Régénérer la voix et le lip-sync",
                                    )
                                    .to_string(),
                                Some("Enter".into()),
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        InspectorControlAction::DeleteInsertedSpeechClip(_)
                            if ctrl.id == "tr.inline.delete" || ctrl.id.starts_with("tr.delSynth.") =>
                        {
                            return Some(tip(
                                &format!("insp.delSynth.{}", ctrl.id),
                                state
                                    .tr_bi(
                                        "settings.transcript.deleteInsertedTip",
                                        "Delete inserted speech",
                                        "Supprimer l'insertion vocale",
                                    )
                                    .to_string(),
                                None,
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        InspectorControlAction::RestoreTrimmedWord { .. } => {
                            return Some(tip(
                                &format!("insp.restore.{}", ctrl.id),
                                state
                                    .tr_bi(
                                        "settings.transcript.restoreWordTip",
                                        "Restore cut word",
                                        "Restaurer le mot coupé",
                                    )
                                    .to_string(),
                                None,
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        InspectorControlAction::RevertEditedWord { .. } => {
                            return Some(tip(
                                &format!("insp.revert.{}", ctrl.id),
                                state
                                    .tr_bi(
                                        "settings.transcript.revertWordTip",
                                        "Revert edited word",
                                        "Annuler la modification du mot",
                                    )
                                    .to_string(),
                                None,
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        _ if ctrl.id == "tr.inlineErr.dismiss" => {
                            return Some(tip(
                                "tr.inlineErr.dismiss",
                                state.tr_bi("common.actions.dismiss", "Dismiss", "Fermer").to_string(),
                                None,
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        _ if ctrl.id == "tr.inline.cancel" => {
                            return Some(tip(
                                "tr.inline.cancel",
                                state.tr_bi("common.actions.cancel", "Cancel", "Annuler").to_string(),
                                Some("Esc".to_string()),
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        _ if ctrl.label == "×" => {
                            return Some(tip(
                                &ctrl.id,
                                state.tr_bi("common.actions.close", "Close", "Fermer").to_string(),
                                None,
                                ctrl.rect,
                                TooltipSide::Top,
                            ));
                        }
                        _ => {}
                    }
                    if ctrl.kind == PanelControlKind::LayoutPresetTile && ctrl.rect.height < 48.0 {
                        match ctrl.visual {
                            ControlVisual::CamPreset(p) => {
                                return Some(tip(
                                    &format!("insp.layout.{}", ctrl.id),
                                    layout_preset_display_name(state, p),
                                    None,
                                    ctrl.rect,
                                    TooltipSide::Top,
                                ));
                            }
                            ControlVisual::LayoutTile(t) => {
                                return Some(tip(
                                    &format!("insp.layout.{}", ctrl.id),
                                    layout_tile_display_name(state, t),
                                    None,
                                    ctrl.rect,
                                    TooltipSide::Top,
                                ));
                            }
                            ControlVisual::CamPresetDisabled(_)
                            | ControlVisual::LayoutTileDisabled(_) => {
                                return Some(tip(
                                    &format!("insp.layout.dis.{}", ctrl.id),
                                    state
                                        .tr_bi(
                                            "timeline.layouts.noCamera",
                                            "No webcam on this footage; screen only is shown.",
                                            "Pas de webcam sur cette vidéo ; l'écran seul est affiché.",
                                        )
                                        .to_string(),
                                    None,
                                    ctrl.rect,
                                    TooltipSide::Top,
                                ));
                            }
                            _ => {}
                        }
                    }
                    break;
                }
            }
        }

        // ── 5. Left AI Chat Panel ────────────────────────────────────────────
        if layout.chat_panel.is_some() {
            if layout.chat_harness_pill_rect.width > 0.0
                && layout.chat_harness_pill_rect.contains(px, py)
            {
                return Some(tip(
                    "chat.harness",
                    state
                        .tr_bi(
                            "ai.chat.switchHarnessTip",
                            "Switch or configure ACP harness",
                            "Changer ou configurer le harnais ACP",
                        )
                        .to_string(),
                    None,
                    layout.chat_harness_pill_rect,
                    TooltipSide::Bottom,
                ));
            }
            if layout.chat_summarize_btn.width > 0.0 && layout.chat_summarize_btn.contains(px, py) {
                return Some(tip(
                    "chat.compact",
                    state
                        .tr_bi(
                            "ai.chat.compactTip",
                            "Summarize earlier messages to use less context",
                            "Résumer les messages précédents pour utiliser moins de contexte",
                        )
                        .to_string(),
                    None,
                    layout.chat_summarize_btn,
                    TooltipSide::Bottom,
                ));
            }
            if layout.chat_settings_btn.width > 0.0 && layout.chat_settings_btn.contains(px, py) {
                return Some(tip(
                    "chat.settings",
                    state
                        .tr_bi("ai.chat.settingsTip", "AI settings", "Paramètres IA")
                        .to_string(),
                    None,
                    layout.chat_settings_btn,
                    TooltipSide::Bottom,
                ));
            }
            if layout.chat_history_btn.width > 0.0 && layout.chat_history_btn.contains(px, py) {
                return Some(tip(
                    "chat.history",
                    state
                        .tr_bi(
                            "ai.chat.historyTip",
                            "Conversation history",
                            "Historique des conversations",
                        )
                        .to_string(),
                    None,
                    layout.chat_history_btn,
                    TooltipSide::Bottom,
                ));
            }
            if layout.chat_new_btn.width > 0.0 && layout.chat_new_btn.contains(px, py) {
                return Some(tip(
                    "chat.new",
                    state
                        .tr_bi("ai.chat.newTip", "New conversation", "Nouvelle conversation")
                        .to_string(),
                    None,
                    layout.chat_new_btn,
                    TooltipSide::Bottom,
                ));
            }
            if layout.chat_send_btn.width > 0.0 && layout.chat_send_btn.contains(px, py) {
                let (txt, sc) = if state.chat_running {
                    (
                        state.tr_bi("common.actions.stop", "Stop", "Arrêter").to_string(),
                        None,
                    )
                } else {
                    (
                        state.tr_bi("common.actions.send", "Send", "Envoyer").to_string(),
                        Some("Enter".to_string()),
                    )
                };
                return Some(tip("chat.send", txt, sc, layout.chat_send_btn, TooltipSide::Top));
            }
            for ctrl in layout.chat_controls.iter().rev() {
                if !ctrl.rect.contains(px, py) {
                    continue;
                }
                match ctrl.action {
                    InspectorControlAction::ChatCopyMessage(_) => {
                        return Some(tip(
                            &format!("chat.copy.{}", ctrl.id),
                            state
                                .tr_bi("ai.chat.copyMessage", "Copy message", "Copier le message")
                                .to_string(),
                            None,
                            ctrl.rect,
                            TooltipSide::Top,
                        ));
                    }
                    InspectorControlAction::ChatRevertCheckpoint(_) => {
                        return Some(tip(
                            &format!("chat.revert.{}", ctrl.id),
                            state
                                .tr_bi(
                                    "ai.chat.rewindTip",
                                    "Rewind to before this message",
                                    "Revenir avant ce message",
                                )
                                .to_string(),
                            None,
                            ctrl.rect,
                            TooltipSide::Top,
                        ));
                    }
                    _ => {}
                }
            }
        }
    }

    // ── 6. Media Mode ────────────────────────────────────────────────────────
    if state.mode == EditorWorkspaceMode::Media {
        if let Some(dp) = layout.media_detail_panel {
            if dp.contains(px, py) {
                for ctrl in layout.media_detail_controls.iter().rev() {
                    if !ctrl.rect.contains(px, py) {
                        continue;
                    }
                    if ctrl.id == "media.detail.close" || ctrl.label == "×" {
                        return Some(tip(
                            "media.detail.close",
                            state.tr_bi("common.actions.close", "Close", "Fermer").to_string(),
                            None,
                            ctrl.rect,
                            TooltipSide::Bottom,
                        ));
                    }
                    break;
                }
            }
        }
    }
    if state.mode == EditorWorkspaceMode::Media
        && layout.media_regen_btn.width > 0.0
        && layout.media_regen_btn.contains(px, py)
    {
        if let Some(p) = &state.narration.generation {
            let fr = state.locale.starts_with("fr");
            let note = if fr {
                "Transcription disponible après la génération"
            } else {
                "Transcription available after generation"
            };
            return Some(tip("media.regen.progress", format!("{} · {note}", p.title(fr)), None,
                layout.media_regen_btn, TooltipSide::Bottom));
        }
        return Some(tip(
            "media.regen",
            state
                .tr_bi(
                    "media.regenerateTranscript",
                    "Regenerate transcript",
                    "Régénérer la transcription",
                )
                .to_string(),
            None,
            layout.media_regen_btn,
            TooltipSide::Bottom,
        ));
    }

    // ── 7. Record Mode ───────────────────────────────────────────────────────
    if state.mode == EditorWorkspaceMode::Rec {
        for ctrl in layout.inspector_controls.iter().rev() {
            if !ctrl.rect.contains(px, py) {
                continue;
            }
            match ctrl.action {
                InspectorControlAction::RecToggleSystemAudio => {
                    return Some(tip(
                        "rec.sysAudio",
                        state
                            .tr_bi(
                                "rec.systemAudioTip",
                                "Capture desktop and app sound during recording",
                                "Capturer le son du bureau et des applications pendant l'enregistrement",
                            )
                            .to_string(),
                        None,
                        ctrl.rect,
                        TooltipSide::Top,
                    ));
                }
                InspectorControlAction::RecToggleEditableCursor => {
                    return Some(tip(
                        "rec.editCursor",
                        state
                            .tr_bi(
                                "rec.editableCursorTip",
                                "Record cursor separately so you can resize, restyle, or hide it later",
                                "Enregistrer le curseur séparément pour le redimensionner, changer son style ou le masquer plus tard",
                            )
                            .to_string(),
                        None,
                        ctrl.rect,
                        TooltipSide::Top,
                    ));
                }
                InspectorControlAction::RecToggleHideIcons => {
                    return Some(tip(
                        "rec.hideIcons",
                        state
                            .tr_bi(
                                "rec.hideIconsTip",
                                "Hide desktop icons cleanly while recording",
                                "Masquer les icônes du bureau pendant l'enregistrement",
                            )
                            .to_string(),
                        None,
                        ctrl.rect,
                        TooltipSide::Top,
                    ));
                }
                _ => {}
            }
        }
    }

    None
}

/// Panic-proof UTF-8 char index -> byte offset conversion.
pub(crate) fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

fn is_inline_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '\'' || c == '’'
}

fn inline_char_class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if is_inline_word_char(c) {
        1
    } else {
        2
    }
}

/// Proportional glyph width estimator for 13 px UI prose typography (`#230`, Round 19).
pub(crate) fn prose_char_advance(ch: char) -> f32 {
    match ch {
        'i' | 'l' | 'I' | '!' | '.' | ',' | ';' | ':' | '\'' | '’' | '|' | '`' => 3.6,
        't' | 'f' | 'r' | 'j' | '(' | ')' | '[' | ']' | '-' | '/' => 4.8,
        'm' | 'M' | 'W' | '@' => 12.4,
        'w' => 10.2,
        'A'..='Z' => 8.2,
        '0'..='9' => 7.2,
        ' ' => 4.0,
        c if (c as u32) >= 0x2E80 => 13.0,
        _ => 6.9,
    }
}

/// Proportional character hit-test inside a rendered inline draft segment or prose word rect.
/// Accounts for narrow glyphs (`i/l/t/f/ /'`) vs wide glyphs (`m/w/M/W`) so clicking anywhere
/// in a word lands directly on the clicked letter.
pub fn hit_test_inline_char_in_segment(
    seg_text: &str,
    seg_rect: RectF,
    char_start: usize,
    click_x: f32,
) -> usize {
    let chars: Vec<char> = seg_text.chars().collect();
    if chars.is_empty() {
        return char_start;
    }
    let pad = 4.0_f32.min(seg_rect.width * 0.12);
    let inner_x = seg_rect.x + pad;
    let inner_w = (seg_rect.width - pad * 2.0).max(1.0);
    if click_x <= inner_x {
        return char_start;
    }
    if click_x >= inner_x + inner_w {
        return char_start + chars.len();
    }
    let advs: Vec<f32> = chars.iter().copied().map(prose_char_advance).collect();
    let total_adv: f32 = advs.iter().sum::<f32>().max(1.0);
    let scale = inner_w / total_adv;
    let rel = click_x - inner_x;
    let mut acc = 0.0_f32;
    for (i, adv) in advs.into_iter().enumerate() {
        let w = adv * scale;
        if rel < acc + w * 0.5 {
            return char_start + i;
        }
        acc += w;
    }
    char_start + chars.len()
}

/// Locate the starting UTF-8 character offset of the `word_ordinal`-th whitespace-separated word
/// in `full_text` (matching `build_synth_transcript`'s `split_whitespace()` tokenization).
pub fn synth_word_char_offset_in_clip(full_text: &str, word_ordinal: usize) -> usize {
    let mut in_word = false;
    let mut cur_word = 0usize;
    for (ci, ch) in full_text.chars().enumerate() {
        if ch.is_whitespace() {
            in_word = false;
        } else if !in_word {
            if cur_word == word_ordinal {
                return ci;
            }
            cur_word += 1;
            in_word = true;
        }
    }
    full_text.chars().count()
}

pub(crate) fn default_annotation_figure_data() -> FigureData {
    FigureData {
        arrow_direction: ArrowDirection::Right,
        color: "#34b27b".into(),
        stroke_width: 4.0,
    }
}

pub(crate) fn default_annotation_blur_data() -> BlurData {
    BlurData {
        kind: BlurType::Mosaic,
        shape: BlurShape::Rectangle,
        color: BlurColor::White,
        intensity: 16.0,
        block_size: 16.0,
        freehand_points: None,
    }
}

pub(crate) fn annotation_text_plate_of(style: &AnnotationStyle) -> &'static str {
    let compact: String = style
        .background_color
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if compact.is_empty() || compact == "transparent" {
        "none"
    } else if compact == "rgba(0,0,0,0.7)"
        || compact == "rgba(15,23,42,0.86)"
        || compact == "#000000"
        || compact == "#0f172a"
        || compact == "#111827"
    {
        "dark"
    } else if compact == "rgba(255,255,255,0.85)"
        || compact == "#ffffff"
        || compact == "#f8fafc"
    {
        "light"
    } else {
        "custom"
    }
}

fn apply_annotation_text_plate(style: &mut AnnotationStyle, plate: &str) {
    match plate {
        "dark" => {
            style.background_color = "rgba(0, 0, 0, 0.7)".into();
            style.last_background_color = Some(style.background_color.clone());
            if style.color.eq_ignore_ascii_case("#0f172a")
                || style.color.eq_ignore_ascii_case("#000000")
                || style.color.eq_ignore_ascii_case("#111827")
            {
                style.color = "#ffffff".into();
            }
        }
        "light" => {
            style.background_color = "rgba(255, 255, 255, 0.85)".into();
            style.last_background_color = Some(style.background_color.clone());
            if style.color.eq_ignore_ascii_case("#ffffff")
                || style.color.eq_ignore_ascii_case("#f8fafc")
            {
                style.color = "#0f172a".into();
            }
        }
        _ => {
            style.background_color = "transparent".into();
        }
    }
}

#[cfg(test)]
mod zoom_3d_parity_tests {
    use super::*;

    #[test]
    fn set_zoom_3d_camera_orbit_defaults_focus_mode_to_auto() {
        let mut doc = create_demo_project_document();
        let zoom_id = doc
            .zoom_ranges
            .first()
            .expect("demo document has a zoom range")
            .id
            .clone();
        doc.zoom_ranges[0].focus_mode = Some(ZoomFocusMode::Manual);
        doc.zoom_ranges[0].rotation_preset = None;

        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        state.selected_id = Some(zoom_id.clone());

        // Non-orbit 3D presets must preserve existing Manual focus mode.
        state.apply_panel_action(InspectorControlAction::SetZoom3dCamera("left"));
        let z_left = state
            .doc
            .zoom_ranges
            .iter()
            .find(|z| z.id == zoom_id)
            .unwrap();
        assert_eq!(z_left.rotation_preset, Some(Rotation3DPreset::Left));
        assert_eq!(z_left.focus_mode, Some(ZoomFocusMode::Manual));

        // Selecting Orbit must switch rotation_preset to Orbit AND focus_mode to Auto.
        state.apply_panel_action(InspectorControlAction::SetZoom3dCamera("orbit"));
        let z_orbit = state
            .doc
            .zoom_ranges
            .iter()
            .find(|z| z.id == zoom_id)
            .unwrap();
        assert_eq!(z_orbit.rotation_preset, Some(Rotation3DPreset::Orbit));
        assert_eq!(z_orbit.focus_mode, Some(ZoomFocusMode::Auto));

        // User can still explicitly override focus_mode back to Manual afterwards.
        state.apply_panel_action(InspectorControlAction::SetZoomFocusMode("manual"));
        let z_manual = state
            .doc
            .zoom_ranges
            .iter()
            .find(|z| z.id == zoom_id)
            .unwrap();
        assert_eq!(z_manual.rotation_preset, Some(Rotation3DPreset::Orbit));
        assert_eq!(z_manual.focus_mode, Some(ZoomFocusMode::Manual));
    }

    #[test]
    fn zoom_focus_gimbal_hidden_in_auto_focus_mode_and_auto_focus_all() {
        let mut doc = create_demo_project_document();
        let zoom_id = doc
            .zoom_ranges
            .first()
            .expect("demo document has a zoom range")
            .id
            .clone();
        doc.zoom_ranges[0].focus_mode = Some(ZoomFocusMode::Manual);

        let mut st = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        st.mode = EditorWorkspaceMode::Edit;
        st.selected_id = Some(zoom_id.clone());

        // Manual focus mode -> gimbal/reticle is visible and interactive (GrabMove cursor).
        let lay_manual = compute_editor_layout(&st, 1440.0, 900.0);
        let zf = lay_manual
            .zoom_focus_box_rect
            .expect("Manual zoom must expose zoom_focus_box_rect");
        assert_eq!(
            resolve_editor_cursor(&st, &lay_manual, zf.x + zf.width * 0.5, zf.y + zf.height * 0.5),
            NativeCursorKind::GrabMove
        );

        // Switching to Auto focus mode (including via Orbit) -> gimbal/reticle MUST be hidden.
        st.apply_panel_action(InspectorControlAction::SetZoom3dCamera("orbit"));
        let lay_auto = compute_editor_layout(&st, 1440.0, 900.0);
        assert!(
            lay_auto.zoom_focus_box_rect.is_none(),
            "Auto focus mode must hide manual zoom focus gimbal/reticle"
        );
        assert_ne!(
            resolve_editor_cursor(&st, &lay_auto, zf.x + zf.width * 0.5, zf.y + zf.height * 0.5),
            NativeCursorKind::GrabMove
        );

        // Project-level auto_focus_all -> MUST hide gimbal even if a zoom is still Manual.
        st.apply_panel_action(InspectorControlAction::SetZoomFocusMode("manual"));
        set_legacy_editor_field(&mut st.doc, "autoFocusAll", serde_json::json!(true));
        let lay_all = compute_editor_layout(&st, 1440.0, 900.0);
        assert!(
            lay_all.zoom_focus_box_rect.is_none(),
            "auto_focus_all must hide manual zoom focus gimbal/reticle"
        );

        // Explicitly switching a zoom back to Manual clears auto_focus_all and shows gimbal again.
        st.apply_panel_action(InspectorControlAction::SetZoomFocusMode("manual"));
        assert!(!st.doc.auto_focus_all());
        st.doc.toggle_auto_focus_all();
        assert!(st.doc.auto_focus_all());
        st.doc.toggle_auto_focus_all();
        assert!(!st.doc.auto_focus_all());
        let lay_restored = compute_editor_layout(&st, 1440.0, 900.0);
        assert!(lay_restored.zoom_focus_box_rect.is_some());
    }

    /// Next to the presets, text, background and arrow open the colour picker, in one undo step.
    #[test]
    fn an_annotation_takes_any_color() {
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        let id = st.doc.annotations.iter().find(|a| a.kind == AnnotationType::Text).unwrap().id.clone();
        st.selected_id = Some(id.clone());
        st.inspector_open = true;
        for target in [
            ColorPickerTarget::AnnotationText,
            ColorPickerTarget::AnnotationPlate,
            ColorPickerTarget::AnnotationArrow,
        ] {
            let kind = if target == ColorPickerTarget::AnnotationArrow {
                AnnotationType::Figure
            } else {
                AnnotationType::Text
            };
            st.doc.annotations.iter_mut().find(|a| a.id == id).unwrap().kind = kind;
            let layout = compute_editor_layout(&st, 1440.0, 2400.0);
            let swatch = layout
                .inspector_controls
                .iter()
                .find(|c| c.action == InspectorControlAction::OpenColorPicker(target))
                .unwrap_or_else(|| panic!("no custom color for {target:?}"));
            let undo_steps = st.history.undo_labels().len();
            st.open_color_picker(target, swatch.rect);
            for hex in ["#123456", "#ff66cc"] {
                st.color_picker.as_mut().unwrap().hex_draft = hex.into();
                st.apply_color_picker_hex_draft();
            }
            st.commit_and_close_color_picker();
            assert_eq!(st.annotation_color(target).as_deref(), Some("#ff66cc"));
            assert_eq!(st.history.undo_labels().len(), undo_steps + 1);
        }
    }

    #[test]
    fn annotation_gimbal_resize_scales_text_font_size_proportionally() {
        let mut doc = create_demo_project_document();
        let text_id = doc
            .annotations
            .iter()
            .find(|a| a.kind == AnnotationType::Text)
            .expect("demo document has a text annotation")
            .id
            .clone();
        {
            let ann = doc
                .annotations
                .iter_mut()
                .find(|a| a.id == text_id)
                .unwrap();
            ann.position = Point2D { x: 20.0, y: 20.0 };
            ann.size = Size2D {
                width: 30.0,
                height: 20.0,
            };
            ann.style.font_size = 32.0;
        }
        let orig_doc = doc.clone();
        let aspect = 16.0_f32 / 9.0;
        let drawn = |doc: &AxcutDocument| {
            let ann = doc.annotations.iter().find(|a| a.id == text_id).unwrap();
            openscreen_core::annotation_space::drawn_rect(ann, f64::from(aspect), aspect)
        };
        let from = drawn(&orig_doc);

        // Corner Se drag doubling what is drawn doubles font_size 32 -> 64.
        assert!(apply_preview_annotation_drag(
            &mut doc,
            &orig_doc,
            &text_id,
            AnnotationDrag {
                handle: CropHandleKind::Se,
                dx_norm: from[2] as f32 / 100.0,
                dy_norm: from[3] as f32 / 100.0,
                viewport_aspect: aspect,
            },
        ));
        let grown = doc.annotations.iter().find(|a| a.id == text_id).unwrap();
        assert!((drawn(&doc)[2] - from[2] * 2.0).abs() < 0.05);
        assert_eq!(grown.style.font_size, 64.0);

        // Moving the annotation MUST NOT alter font_size.
        doc = orig_doc.clone();
        assert!(apply_preview_annotation_drag(
            &mut doc,
            &orig_doc,
            &text_id,
            AnnotationDrag {
                handle: CropHandleKind::Move,
                dx_norm: 0.10,
                dy_norm: 0.15,
                viewport_aspect: 16.0 / 9.0,
            },
        ));
        let moved = doc.annotations.iter().find(|a| a.id == text_id).unwrap();
        assert_eq!(moved.style.font_size, 32.0);

        // Non-text (Figure) annotation resize MUST NOT mutate font_size, and keeps square pixel box
        // hugging the arrow bounds (`arrowRect` <-> `arrowBox`).
        doc = orig_doc.clone();
        {
            let ann = doc
                .annotations
                .iter_mut()
                .find(|a| a.id == text_id)
                .unwrap();
            ann.kind = AnnotationType::Figure;
            ann.style.font_size = 24.0;
            ann.figure_data = Some(FigureData {
                arrow_direction: ArrowDirection::Right,
                color: "#34b27b".into(),
                stroke_width: 4.0,
            });
            ann.position = Point2D { x: 20.0, y: 20.0 };
            ann.size = Size2D {
                width: 18.0,
                height: 32.0,
            };
        }
        let fig_orig = doc.clone();
        let aspect = 16.0_f32 / 9.0;
        assert!(apply_preview_annotation_drag(
            &mut doc,
            &fig_orig,
            &text_id,
            AnnotationDrag {
                handle: CropHandleKind::Se,
                dx_norm: 0.10,
                dy_norm: 0.02,
                viewport_aspect: aspect,
            },
        ));
        let fig = doc.annotations.iter().find(|a| a.id == text_id).unwrap();
        assert_eq!(fig.style.font_size, 24.0);
        let fig_px_w = fig.size.width as f32 * aspect;
        let fig_px_h = fig.size.height as f32;
        assert!(
            (fig_px_w - fig_px_h).abs() < 0.1,
            "arrow stored box must be square in pixel space, got {fig_px_w} x {fig_px_h}"
        );
        // Export dialog GIF progress anchor must sit BELOW `dlg.gifSummary` (no overlap),
        // and `format_hms` matches v2.5 `ExportDialog.tsx`.
        assert_eq!(crate::dialogs_layout::format_hms(0.0), "00:00:00");
        assert_eq!(crate::dialogs_layout::format_hms(12.4), "00:00:12");
        assert_eq!(crate::dialogs_layout::format_hms(3661.0), "01:01:01");
        let mut st = EditorPilotState::new(
            create_empty_document("p", "t", "2026-01-01T00:00:00Z"),
            ThemeMode::Dark,
            "en",
        );
        st.dialog = ActiveDialog::Export;
        st.export_format = "gif".into();
        st.export_phase = ExportPhase::Idle;
        let gif_lay = compute_editor_layout(&st, 1440.0, 900.0);
        let summary_ctrl = gif_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.gifSummary")
            .expect("GIF summary control missing");
        let card_top = gif_lay.dialog_panel.unwrap().y
            + crate::dialogs_layout::export_status_anchor_y_for_state(&st)
            + 6.0;
        assert!(
            card_top >= summary_ctrl.rect.y + summary_ctrl.rect.height,
            "GIF status anchor ({card_top}) overlaps dlg.gifSummary bottom ({})",
            summary_ctrl.rect.y + summary_ctrl.rect.height
        );
        // Rendering enters the unified compact overlay above Export & Share.
        st.export_phase = ExportPhase::Rendering;
        let gif_ren_lay = compute_editor_layout(&st, 1440.0, 900.0);
        assert!(gif_ren_lay.dialog_panel.unwrap().width <= 621.0);
        assert!(gif_ren_lay.dialog_controls.iter().any(|c| c.id == "dlg.cancelExport"));
    }

    #[test]
    fn export_modal_layout_invariants_zero_overlap_across_mp4_gif_and_all_phases() {
        assert_eq!(crate::dialogs_layout::export_status_anchor_y(false), 355.0);
        assert_eq!(crate::dialogs_layout::export_status_anchor_y(true), 466.0);

        let rects_overlap = |a: RectF, b: RectF| -> bool {
            a.x < b.x + b.width - 0.5
                && a.x + a.width > b.x + 0.5
                && a.y < b.y + b.height - 0.5
                && a.y + a.height > b.y + 0.5
        };

        for format in ["mp4", "gif"] {
            for (phase, cpu, credit, star) in [
                (ExportPhase::Idle, false, false, false),
                (ExportPhase::Idle, true, true, false),
                (ExportPhase::Rendering, false, false, false),
                (ExportPhase::Rendering, true, true, false),
                (ExportPhase::Done, false, false, false),
                (ExportPhase::Done, false, true, false),
                (ExportPhase::Done, false, true, true),
                (ExportPhase::Error, false, false, false),
                (ExportPhase::Error, true, false, false),
            ] {
                let mut st = EditorPilotState::new(
                    create_demo_project_document(),
                    ThemeMode::Dark,
                    "en",
                );
                st.dialog = ActiveDialog::Export;
                st.export_format = format.into();
                st.export_phase = phase;
                st.export_used_cpu_compositor = cpu;
                st.export_credit = credit;
                st.export_saved_with_credit = credit;
                st.export_star_prompt_visible = star;

                let lay = compute_editor_layout(&st, 1440.0, 900.0);
                let panel = lay.dialog_panel.expect("export dialog panel");
                let body = lay.dialog_body_rect.expect("export dialog body");
                let anchor_y = panel.y + crate::dialogs_layout::export_status_anchor_y_for_state(&st);
                let cpu_h = if cpu && phase != ExportPhase::Done { 38.0 } else { 0.0 };
                let card_y = anchor_y + cpu_h + 6.0;

                if phase != ExportPhase::Idle {
                    // Unified 620px floating overlay for ALL non-Idle phases (`Rendering`, `Error`, `Done`):
                    // identical progress, error, and completion modal across Export MP4/GIF, Copy, Drive & YouTube.
                    assert!(
                        panel.width <= 621.0,
                        "{format}/{phase:?}: unified export overlay must stay compact above Export modal (got {})",
                        panel.width
                    );
                    assert!(
                        lay.dialog_controls.iter().all(|c| {
                            c.id != "dlg.exportCredit"
                                && c.id != "dlg.confirm"
                                && c.id != "dlg.exportEditSettings"
                                && c.id != "dlg.exportFooterDisconnect"
                                && c.id != "dlg.exportShareDisconnect"
                                && c.id != "dlg.exportShareDrive"
                                && c.id != "dlg.exportShareYouTube"
                        }),
                        "{format}/{phase:?}: configure/share/disconnect controls must be hidden in unified overlay"
                    );
                    let card_h = crate::dialogs_layout::export_overlay_card_height(&st);
                    let card_rect = RectF {
                        x: panel.x + 28.0,
                        y: card_y,
                        width: panel.width - 56.0,
                        height: card_h,
                    };
                    let footer_btn = lay
                        .dialog_controls
                        .iter()
                        .find(|c| c.id == "dlg.cancel" || c.id == "dlg.cancelExport")
                        .unwrap_or_else(|| panic!("{format}/{phase:?}: missing overlay footer button"));
                    assert!(
                        !rects_overlap(card_rect, footer_btn.rect),
                        "{format}/{phase:?}: overlay card overlaps footer"
                    );
                    assert!(
                        card_rect.y + card_rect.height <= body.y + body.height + 0.5,
                        "{format}/{phase:?}: overlay card overflows body"
                    );
                    if phase != ExportPhase::Done {
                        if phase == ExportPhase::Error {
                            assert_eq!(
                                footer_btn.action,
                                InspectorControlAction::DialogEditExportSettings
                            );
                        } else {
                            assert_eq!(footer_btn.action, InspectorControlAction::CancelExport);
                        }
                        continue;
                    }
                    let done_close = footer_btn;
                    assert_eq!(
                        done_close.action,
                        InspectorControlAction::DialogEditExportSettings,
                        "closing layered Done overlay must return to Export & Share"
                    );

                    let expected_btns = vec![
                        "dlg.exportReveal",
                        "dlg.exportCopyPath",
                        "dlg.exportOpen",
                        "dlg.exportCopyFile",
                    ];
                    assert!(
                        lay.dialog_controls.iter().all(|c| c.id != "dlg.exportShareX"),
                        "{format}: legacy X share button must never appear in OpenScreen UI"
                    );
                    let mut done_rects = Vec::new();
                    for bid in expected_btns {
                        let btn = lay
                            .dialog_controls
                            .iter()
                            .find(|c| c.id == bid)
                            .unwrap_or_else(|| panic!("{format}: missing {bid}"));
                        assert!(
                            btn.rect.y >= card_rect.y + 44.0
                                && btn.rect.y + btn.rect.height <= card_rect.y + card_rect.height - 4.0,
                            "{format}: {bid} {:?} not cleanly inside Done card {card_rect:?}",
                            btn.rect
                        );
                        for prev in &done_rects {
                            assert!(!rects_overlap(*prev, btn.rect), "{format}: Done buttons overlap");
                        }
                        done_rects.push(btn.rect);
                    }
                    if star {
                        let star_card = RectF {
                            x: panel.x + 28.0,
                            y: card_y + crate::dialogs_layout::export_done_star_offset_y(&st),
                            width: panel.width - 56.0,
                            height: 70.0,
                        };
                        assert!(!rects_overlap(card_rect, star_card));
                        assert!(!rects_overlap(star_card, done_close.rect));
                        assert!(star_card.y + star_card.height <= body.y + body.height + 0.5);
                        for sid in ["dlg.exportStar", "dlg.exportStarDismiss"] {
                            let sb = lay
                                .dialog_controls
                                .iter()
                                .find(|c| c.id == sid)
                                .unwrap_or_else(|| panic!("{format}: missing {sid}"));
                            assert!(
                                sb.rect.y >= star_card.y + 24.0
                                    && sb.rect.y + sb.rect.height <= star_card.y + star_card.height - 2.0,
                                "{format}: {sid} {:?} outside star card {star_card:?}",
                                sb.rect
                            );
                        }
                    }

                    // Also verify focused YouTube / Drive / CopyClipboard Done views have zero overlap
                    // and only the exact buttons needed for that destination.
                    if format == "mp4" && !cpu && !credit && !star {
                        // CopyClipboard Done: only Copy again + Show in folder + Done
                        st.export_destination =
                            openscreen_app::sharing::ExportDestination::CopyClipboard;
                        let lay_copy = compute_editor_layout(&st, 1440.0, 900.0);
                        assert!(lay_copy.dialog_controls.iter().any(|c| c.id == "dlg.exportCopyFile"));
                        assert!(lay_copy.dialog_controls.iter().any(|c| c.id == "dlg.exportReveal"));
                        assert!(lay_copy.dialog_controls.iter().all(|c| c.id != "dlg.exportCopyPath"));

                        // YouTube Done with link: ONLY Copy link + Open link + Done
                        st.export_destination =
                            openscreen_app::sharing::ExportDestination::YouTubeUnlisted;
                        st.share_provider =
                            Some(openscreen_app::sharing::ShareProvider::YouTubeUnlisted);
                        st.share_phase = SharePhase::Done;
                        st.share_url = Some("https://youtu.be/abc123".into());
                        let lay_yt = compute_editor_layout(&st, 1440.0, 900.0);
                        let copy_l = lay_yt
                            .dialog_controls
                            .iter()
                            .find(|c| c.id == "dlg.exportCopyShareUrl")
                            .expect("YouTube Done must have Copy link");
                        let open_l = lay_yt
                            .dialog_controls
                            .iter()
                            .find(|c| c.id == "dlg.exportOpenShareUrl")
                            .expect("YouTube Done must have Open link");
                        assert!(!rects_overlap(copy_l.rect, open_l.rect));
                        assert!(
                            lay_yt.dialog_controls.iter().all(|c| {
                                c.id != "dlg.exportReveal"
                                    && c.id != "dlg.exportCopyPath"
                                    && c.id != "dlg.exportShareX"
                                    && c.id != "dlg.exportCopyFile"
                                    && c.id != "dlg.exportEditSettings"
                            }),
                            "YouTube Done must stay focused on link actions only"
                        );
                    }
                    continue;
                }

                // Option C View 1 (`Idle` / `Error`) & View 2 (`Rendering`): settings + direct footer action buttons (when idle).
                if !st.export_is_busy() {
                    let yt_enabled = openscreen_app::sharing::is_youtube_share_enabled();
                    let mut footer_ids = vec!["dlg.cancel", "dlg.exportActionCopy", "dlg.exportActionDrive", "dlg.confirm"];
                    if format != "gif" && yt_enabled {
                        footer_ids.push("dlg.exportActionYouTube");
                    } else {
                        assert!(
                            lay.dialog_controls.iter().all(|c| c.id != "dlg.exportActionYouTube"),
                            "YouTube button must be hidden in GIF mode or when feature flag is off"
                        );
                    }
                    let mut frects = Vec::new();
                    for fid in footer_ids {
                        let fc = lay
                            .dialog_controls
                            .iter()
                            .find(|c| c.id == fid)
                            .unwrap_or_else(|| panic!("{format}/{phase:?}: missing footer button {fid}"));
                        for prev in &frects {
                            assert!(
                                !rects_overlap(*prev, fc.rect),
                                "{format}/{phase:?}: footer button {fid} overlaps another footer button"
                            );
                        }
                        frects.push(fc.rect);
                    }
                }
                let credit_ctrl = lay
                    .dialog_controls
                    .iter()
                    .find(|c| c.id == "dlg.exportCredit")
                    .expect("dlg.exportCredit present");
                let confirm_ctrl = lay
                    .dialog_controls
                    .iter()
                    .find(|c| c.id == "dlg.confirm")
                    .expect("dlg.confirm present");
                let cancel_ctrl = lay
                    .dialog_controls
                    .iter()
                    .find(|c| c.id == "dlg.cancel" || c.id == "dlg.cancelExport")
                    .expect("footer cancel/close present");

                assert!(
                    credit_ctrl.rect.y + credit_ctrl.rect.height <= body.y + body.height + 0.5,
                    "{format}/{phase:?}: credit row overflows body"
                );
                assert!(
                    !rects_overlap(credit_ctrl.rect, confirm_ctrl.rect)
                        && !rects_overlap(credit_ctrl.rect, cancel_ctrl.rect),
                    "{format}/{phase:?}: credit row overlaps footer buttons"
                );
                assert!(
                    anchor_y >= credit_ctrl.rect.y + credit_ctrl.rect.height + 4.0,
                    "{format}/{phase:?}: status anchor ({anchor_y}) overlaps dlg.exportCredit bottom ({})",
                    credit_ctrl.rect.y + credit_ctrl.rect.height
                );

                let card_h = match phase {
                    ExportPhase::Idle => 0.0,
                    ExportPhase::Configuring | ExportPhase::Rendering | ExportPhase::Writing => 68.0,
                    ExportPhase::Error => 52.0,
                    ExportPhase::Done => 0.0,
                };
                if card_h > 0.0 {
                    let card_rect = RectF {
                        x: panel.x + 28.0,
                        y: card_y,
                        width: panel.width - 56.0,
                        height: card_h,
                    };
                    assert!(
                        !rects_overlap(credit_ctrl.rect, card_rect),
                        "{format}/{phase:?}: status card {card_rect:?} overlaps dlg.exportCredit {:?}",
                        credit_ctrl.rect
                    );
                    assert!(
                        !rects_overlap(card_rect, confirm_ctrl.rect)
                            && !rects_overlap(card_rect, cancel_ctrl.rect),
                        "{format}/{phase:?}: status card {card_rect:?} overlaps footer"
                    );
                    assert!(
                        card_rect.y + card_rect.height <= body.y + body.height + 0.5,
                        "{format}/{phase:?}: status card overflows body ({} > {})",
                        card_rect.y + card_rect.height,
                        body.y + body.height
                    );
                }
            }
        }

        // Regression test for stale-render bug: toggling Credit after Done returns to View 1 and invalidates reuse!
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        st.dialog = ActiveDialog::Export;
        let tmp_mp4 = std::env::temp_dir().join("openscreen-optc-stale-test.mp4");
        let _ = std::fs::write(&tmp_mp4, b"fake");
        st.apply_panel_action(InspectorControlAction::DialogSelectExportDestination(
            openscreen_app::sharing::ExportDestination::YouTubeUnlisted,
        ));
        st.apply_panel_action(InspectorControlAction::DialogConfirmExport);
        st.export_last_output_path = Some(tmp_mp4.clone());
        assert_eq!(st.export_phase, ExportPhase::Done);
        assert!(st.can_reuse_current_export());

        st.apply_panel_action(InspectorControlAction::DialogEditExportSettings);
        assert_eq!(st.export_phase, ExportPhase::Idle);
        assert!(st.can_reuse_current_export(), "unchanged settings must still allow cache reuse");

        st.apply_panel_action(InspectorControlAction::ToggleExportCredit);
        assert!(
            !st.can_reuse_current_export(),
            "toggling Made with OpenScreen credit must invalidate previous render so YouTube re-renders!"
        );
        let _ = std::fs::remove_file(&tmp_mp4);
    }

    #[test]
    fn export_youtube_feature_flag_footer_spacing_and_settings_topbar_hover_pressed() {
        let center = |r: RectF| (r.x + r.width * 0.5, r.y + r.height * 0.5);
        let rects_overlap = |a: RectF, b: RectF| {
            a.x < b.x + b.width - 0.5
                && a.x + a.width > b.x + 0.5
                && a.y < b.y + b.height - 0.5
                && a.y + a.height > b.y + 0.5
        };

        // 1. Export footer layout with YouTube flag OFF vs ON across 1024px and 1440px, EN & FR.
        for locale in ["en", "fr"] {
            for width in [1024.0_f32, 1440.0_f32] {
                for format in ["mp4", "gif"] {
                    for yt_flag in [false, true] {
                        let mut st =
                            EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, locale);
                        st.dialog = ActiveDialog::Export;
                        st.export_format = format.into();
                        let res = crate::dialogs_layout::build_export_dialog_layout_with_youtube(
                            &st, width, 800.0, false, yt_flag,
                        );
                        let cancel = res
                            .controls
                            .iter()
                            .find(|c| c.id == "dlg.cancel")
                            .expect("dlg.cancel");
                        let copy = res
                            .controls
                            .iter()
                            .find(|c| c.id == "dlg.exportActionCopy")
                            .expect("dlg.exportActionCopy");
                        let drive = res
                            .controls
                            .iter()
                            .find(|c| c.id == "dlg.exportActionDrive")
                            .expect("dlg.exportActionDrive");
                        let confirm = res
                            .controls
                            .iter()
                            .find(|c| c.id == "dlg.confirm")
                            .expect("dlg.confirm");
                        let yt = res.controls.iter().find(|c| c.id == "dlg.exportActionYouTube");

                        if yt_flag && format != "gif" {
                            let yt = yt.expect("YouTube button must appear when flag is ON for MP4");
                            assert!((drive.rect.x - (copy.rect.x + copy.rect.width) - 8.0).abs() <= 0.5);
                            assert!((yt.rect.x - (drive.rect.x + drive.rect.width) - 8.0).abs() <= 0.5);
                            assert!((confirm.rect.x - (yt.rect.x + yt.rect.width) - 8.0).abs() <= 0.5);
                            assert!(cancel.rect.x + cancel.rect.width + 8.0 <= copy.rect.x);
                        } else {
                            assert!(
                                yt.is_none(),
                                "YouTube button must be hidden for format={format} yt_flag={yt_flag}"
                            );
                            // Zero awkward gap: Google Drive sits cleanly 8px left of Export MP4/GIF.
                            assert!((drive.rect.x - (copy.rect.x + copy.rect.width) - 8.0).abs() <= 0.5);
                            assert!((confirm.rect.x - (drive.rect.x + drive.rect.width) - 8.0).abs() <= 0.5);
                            assert!(cancel.rect.x + cancel.rect.width + 8.0 <= copy.rect.x);
                        }
                    }
                }
            }
        }

        // 2. TopBar Settings gear button hover/pressed & zero collision at 1024px & 1440px.
        for locale in ["en", "fr"] {
            for with_update in [false, true] {
                for width in [1024.0_f32, 1440.0_f32] {
                    let mut st =
                        EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, locale);
                    if with_update {
                        st.available_update_version = Some("3.2.0".into());
                        st.available_update_url = Some("https://example.com/os.exe".into());
                    }
                    let lay = compute_editor_layout(&st, width, 800.0);
                    assert!(lay.settings_btn.width >= 30.0 && lay.settings_btn.height >= 30.0);
                    assert!(lay.presets_btn.x + lay.presets_btn.width < lay.settings_btn.x);
                    if with_update {
                        assert!(lay.settings_btn.x + lay.settings_btn.width < lay.topbar_update_btn.x);
                        assert!(lay.topbar_update_btn.x + lay.topbar_update_btn.width < lay.export_btn.x);
                    } else {
                        assert!(lay.settings_btn.x + lay.settings_btn.width < lay.export_btn.x);
                    }
                    assert!(!rects_overlap(lay.mode_switch_bg, lay.presets_btn));
                    assert!(!rects_overlap(lay.mode_switch_bg, lay.settings_btn));

                    let (sx, sy) = center(lay.settings_btn);
                    assert_eq!(
                        hit_test_editor_ui(&st, &lay, sx, sy),
                        Some(UiControlHit::OpenDialog(ActiveDialog::Settings))
                    );
                    assert_eq!(resolve_editor_cursor(&st, &lay, sx, sy), NativeCursorKind::Hand);
                    let k_set = resolve_editor_hover_target(&st, &lay, sx, sy);
                    let k_pre = resolve_editor_hover_target(
                        &st,
                        &lay,
                        center(lay.presets_btn).0,
                        center(lay.presets_btn).1,
                    );
                    let k_exp = resolve_editor_hover_target(
                        &st,
                        &lay,
                        center(lay.export_btn).0,
                        center(lay.export_btn).1,
                    );
                    assert!(k_set.is_some() && k_set != k_pre && k_set != k_exp);

                    st.hover_point = Some((sx, sy));
                    st.pressed_point = Some((sx, sy));
                    assert!(st.is_rect_pressed(lay.settings_btn));
                    assert!(!st.is_rect_pressed(lay.export_btn));
                }
            }
        }

        // 3. Export & Share footer buttons & Settings -> Sharing controls yield distinct hover keys.
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        st.dialog = ActiveDialog::Export;
        let exp_lay = compute_editor_layout(&st, 1440.0, 900.0);
        let copy_c = exp_lay.dialog_controls.iter().find(|c| c.id == "dlg.exportActionCopy").unwrap();
        let drive_c = exp_lay.dialog_controls.iter().find(|c| c.id == "dlg.exportActionDrive").unwrap();
        let confirm_c = exp_lay.dialog_controls.iter().find(|c| c.id == "dlg.confirm").unwrap();
        let k_copy = resolve_editor_hover_target(&st, &exp_lay, center(copy_c.rect).0, center(copy_c.rect).1);
        let k_drive = resolve_editor_hover_target(&st, &exp_lay, center(drive_c.rect).0, center(drive_c.rect).1);
        let k_conf = resolve_editor_hover_target(&st, &exp_lay, center(confirm_c.rect).0, center(confirm_c.rect).1);
        assert!(k_copy.is_some() && k_drive.is_some() && k_conf.is_some());
        assert_ne!(k_copy, k_drive);
        assert_ne!(k_drive, k_conf);

        st.dialog = ActiveDialog::Settings;
        st.settings_tab = SettingsTab::Sharing;
        st.share_google_connected = true;
        st.share_google_drive_connected = true;
        let sh_lay = compute_editor_layout(&st, 1440.0, 900.0);
        let disc = sh_lay.dialog_controls.iter().find(|c| c.id == "dlg.set.share.disconnect").unwrap();
        let perms = sh_lay.dialog_controls.iter().find(|c| c.id == "dlg.set.share.googlePerms").unwrap();
        let k_disc = resolve_editor_hover_target(&st, &sh_lay, center(disc.rect).0, center(disc.rect).1);
        let k_perms = resolve_editor_hover_target(&st, &sh_lay, center(perms.rect).0, center(perms.rect).1);
        assert!(k_disc.is_some() && k_perms.is_some() && k_disc != k_perms);
    }

    #[test]
    fn hud_device_settings_fits_3_mics_1_cam_on_1080p_and_shows_scrollbar_on_overflow() {
        let mut hud = HudPilotState::bottom_centered(1920.0, 1080.0, false);
        hud.mic_enabled = true;
        hud.editable_cursor = true;
        hud.managed_install_channel = false;
        hud.open_popover = HudPopoverKind::DeviceSettings;
        let mics3 = vec![
            "Default (Microphone)".to_string(),
            "CABLE Output (VB-Audio)".to_string(),
            "Microphone (High Definition Audio)".to_string(),
        ];
        let cams1 = vec!["Rusuban Virtual Camera".to_string()];
        hud.sync_popover_layout(&[], 0, &mics3, 1, &cams1, 0);

        let body = hud
            .device_settings_body_rect()
            .expect("device settings body rect");
        assert!(
            hud.popover_scrollbar_rects().is_none(),
            "3 mics + 1 cam + all 3 toggles must fit on 1080p without scrolling (content_h={}, body_h={})",
            hud.popover_content_h,
            body.height
        );
        for id in [
            "hud.pop.autoZoom",
            "hud.pop.keystrokes",
            "hud.device.echo_cancellation",
        ] {
            let item = hud
                .popover_items
                .iter()
                .find(|it| it.id == id)
                .unwrap_or_else(|| panic!("missing {id} without scrolling on 1080p"));
            assert!(
                item.rect.y >= body.y && item.rect.y + item.rect.height <= body.y + body.height + 0.5,
                "{id} {:?} must fit completely inside body {body:?}",
                item.rect
            );
        }

        // With many mics (overflow), scrollbar thumb MUST appear on the right in LTR and left in RTL!
        let mics8: Vec<String> = (1..=8).map(|i| format!("Virtual Mic {i}")).collect();
        hud.sync_popover_layout(&[], 0, &mics8, 0, &cams1, 0);
        let pr = hud.popover_rect.expect("popover rect");
        let (track_ltr, thumb_ltr) = hud
            .popover_scrollbar_rects()
            .expect("scrollbar must appear when 8 mics overflow Device Settings");
        assert!(track_ltr.x > pr.x + pr.width * 0.5, "LTR scrollbar must sit on right edge");
        assert!(thumb_ltr.height >= 24.0 && thumb_ltr.height < track_ltr.height);

        // Scrolling down brings Speaker echo cancellation cleanly into view!
        hud.popover_scroll_y = 300.0;
        hud.sync_popover_layout(&[], 0, &mics8, 0, &cams1, 0);
        assert!(
            hud.popover_items
                .iter()
                .any(|it| it.id == "hud.device.echo_cancellation"),
            "scrolling down must reveal hud.device.echo_cancellation"
        );

        // In Persian RTL, scrollbar flips to left edge and all HUD/Device Settings labels localize!
        hud.set_locale("fa");
        assert!(hud.is_rtl());
        assert_eq!(hud.locale_label, "FA");
        assert_eq!(hud.source_label, "صفحه‌نمایش");
        assert!(
            hud.drag_btn.x > hud.close_btn.x && hud.source_btn.x > hud.record_btn.x,
            "horizontal HUD bar must flip right-to-left under Persian locale"
        );
        hud.sync_popover_layout(&[], 0, &mics8, 0, &cams1, 0);
        let pr_fa = hud.popover_rect.expect("fa popover rect");
        let (track_rtl, _thumb_rtl) = hud
            .popover_scrollbar_rects()
            .expect("RTL overflow scrollbar");
        assert!(
            track_rtl.x < pr_fa.x + pr_fa.width * 0.5,
            "RTL scrollbar must sit on left edge"
        );
        let aec_lbl = hud
            .popover_items
            .iter()
            .find(|it| it.id == "hud.device.echo_cancellation")
            .map(|it| it.label.as_str())
            .expect("AEC item in FA");
        assert_eq!(aec_lbl, "حذف پژواک بلندگو");
        let ks_lbl = hud
            .popover_items
            .iter()
            .find(|it| it.id == "hud.pop.keystrokes")
            .map(|it| it.label.as_str())
            .expect("keystrokes item in FA");
        assert_eq!(ks_lbl, "نمایش کلیدها");
        let uia_fa = build_hud_uia_tree(&hud);
        assert!(uia_fa.rtl && uia_fa.locale == "fa");
        assert!(uia_fa.children.iter().all(|c| c.rtl && c.locale == "fa"));
        let dev_uia = uia_fa
            .children
            .iter()
            .find(|c| c.automation_id == "hud.deviceSettings")
            .expect("hud.deviceSettings UIA node");
        assert_eq!(dev_uia.name, "تنظیمات دستگاه‌ها");
    }

    #[test]
    fn free_aspect_webcam_crop_supports_independent_edges_min_15_and_persists() {
        // Dragging East edge shrinks ONLY width, preserving height = 1.0 (free aspect!).
        let r_east = apply_webcam_crop_drag([0.0, 0.0, 1.0, 1.0], CropHandleKind::E, -0.5, 0.0);
        assert!((r_east[0] - 0.0).abs() < 1e-4);
        assert!((r_east[1] - 0.0).abs() < 1e-4);
        assert!((r_east[2] - 0.5).abs() < 1e-4);
        assert!((r_east[3] - 1.0).abs() < 1e-4);

        // Dragging North edge shrinks ONLY height from top, preserving x/width.
        let r_north = apply_webcam_crop_drag(r_east, CropHandleKind::N, 0.0, 0.25);
        assert!((r_north[0] - 0.0).abs() < 1e-4);
        assert!((r_north[1] - 0.25).abs() < 1e-4);
        assert!((r_north[2] - 0.5).abs() < 1e-4);
        assert!((r_north[3] - 0.75).abs() < 1e-4);

        // Minimum size clamps independently at 0.15 on both axes.
        let r_min = apply_webcam_crop_drag([0.0, 0.0, 1.0, 1.0], CropHandleKind::Se, -0.95, -0.95);
        assert!((r_min[2] - WEBCAM_FREE_MIN_CROP_SIZE).abs() < 1e-4);
        assert!((r_min[3] - WEBCAM_FREE_MIN_CROP_SIZE).abs() < 1e-4);

        // Panning clamps inside [0..1] while preserving independent width & height.
        let r_pan = apply_webcam_crop_drag([0.1, 0.2, 0.4, 0.7], CropHandleKind::Move, 0.8, 0.8);
        assert!((r_pan[0] - 0.6).abs() < 1e-4);
        assert!((r_pan[1] - 0.3).abs() < 1e-4);
        assert!((r_pan[2] - 0.4).abs() < 1e-4);
        assert!((r_pan[3] - 0.7).abs() < 1e-4);

        // Persisting to legacyEditor["webcamCropRegion"] & reloading preserves non-square ratio.
        let doc = create_demo_project_document();
        let mut st = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        st.facet = InspectorFacet::Layout;
        st.set_cam_crop_rect([0.10, 0.15, 0.40, 0.75]);
        st.sync_camera_to_doc();

        let scene = openscreen_core::scene::build_scene_description(
            &st.doc,
            openscreen_core::scene::SceneOutput {
                width: 1280,
                height: 720,
                fps: Some(60.0),
            },
        );
        let sc = scene.layout.webcam_crop.expect("webcam_crop in scene");
        assert!((sc.x - 0.10).abs() < 1e-4);
        assert!((sc.y - 0.15).abs() < 1e-4);
        assert!((sc.width - 0.40).abs() < 1e-4);
        assert!((sc.height - 0.75).abs() < 1e-4);

        // Reloading into a fresh EditorPilotState preserves independent width & height.
        let reloaded = EditorPilotState::new(st.doc.clone(), ThemeMode::Dark, "en");
        let eff = reloaded.effective_cam_crop_rect();
        assert!((eff[0] - 0.10).abs() < 1e-4);
        assert!((eff[1] - 0.15).abs() < 1e-4);
        assert!((eff[2] - 0.40).abs() < 1e-4);
        assert!((eff[3] - 0.75).abs() < 1e-4);

        // Layout has NO redundant crop zoom slider and resolves edge cursors (E/S) on crop rect.
        let probe = compute_editor_layout(&st, 1440.0, 900.0);
        st.inspector_scroll_y = (probe.inspector_content_height - probe.inspector_body_rect.height)
            .max(0.0);
        let lay = compute_editor_layout(&st, 1440.0, 900.0);
        assert!(
            !lay.inspector_controls
                .iter()
                .any(|c| c.id.starts_with("lay.framing.") && c.kind == PanelControlKind::Slider),
            "Webcam crop must NOT render a redundant zoom slider"
        );
        let crop_r = lay.webcam_framing_crop_rect.expect("webcam framing crop rect");
        assert_eq!(
            resolve_editor_cursor(&st, &lay, crop_r.x + crop_r.width, crop_r.y + crop_r.height * 0.5),
            NativeCursorKind::ResizeEw
        );
        assert_eq!(
            resolve_editor_cursor(&st, &lay, crop_r.x + crop_r.width * 0.5, crop_r.y + crop_r.height),
            NativeCursorKind::ResizeNs
        );
    }

    #[test]
    fn every_sound_has_a_level_line_that_shows_under_the_pointer_and_leaves_the_clip_its_strip() {
        use openscreen_core::level_lane::{LevelDrag, LevelEdit};
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        st.mode = EditorWorkspaceMode::Edit;
        let clip = st.doc.timeline.clips[0].clone();
        st.doc.audio_tracks.push(serde_json::from_value(serde_json::json!({
            "id": "music", "assetId": clip.asset_id, "startMs": 0.0, "endMs": 4000.0
        })).unwrap());
        for (w, h) in [(1024.0, 680.0), (1440.0, 900.0)] {
            let lay = compute_editor_layout(&st, w, h);
            assert_eq!(lay.levels.len(), st.doc.timeline.clips.len() + st.doc.audio_tracks.len());
            for lane in &lay.levels {
                let (x, y) = (lane.rect.x as f32 + lane.rect.width as f32 * 0.5, lane.rect.y as f32 + 3.0);
                assert!(lane.rect.y + lane.rect.height <= f64::from(lay.track_viewport.y + lay.track_viewport.height));
                let (id, kind) = level_pill(&lane.target);
                let card = lay.pills.iter().find(|p| (p.id.as_str(), p.kind) == (id, kind)).unwrap();
                let hit = Some(UiControlHit::TimelinePill { id: id.to_owned(), kind });
                assert_eq!(hit_test_editor_ui(&st, &lay, x, y), hit);
                // A cross beside the line, up and down on it, and the strip above is the clip's.
                assert_eq!(resolve_editor_cursor(&st, &lay, x, y), NativeCursorKind::Cross);
                let on_line = lane.y_of(0.5) as f32;
                assert_eq!(resolve_editor_cursor(&st, &lay, x, on_line), NativeCursorKind::ResizeNs);
                let strip = card.rect.y + 2.0;
                assert_eq!(hit_test_editor_ui(&st, &lay, x, strip), hit);
                assert!(!st.open_level_context_menu(&lay, x, strip));
                // The title of the menu of a curve says which one, and cannot be chosen.
                assert!(st.open_level_context_menu(&lay, x, on_line));
                let uia_dd = build_uia_tree(&st, &lay);
                let dd_pane = uia_dd.children.iter().find(|c| c.automation_id == "openscreen.dropdown").unwrap();
                assert_eq!(dd_pane.children[0].role, UiaRole::Text);
                assert_eq!(dd_pane.children[1].role, UiaRole::Button);
                let menu = st.open_dropdown.take().unwrap();
                assert!(menu.items[0].label.starts_with("Volume, ") && menu.items.len() == 3);
                let title = menu.row_rect(menu.panel_rect(w, h), 0);
                assert_eq!(menu.hit_test(w, h, title.x + 9.0, title.y + 9.0), None);

                st.hover_point = Some((1.0, 1.0));
                assert!(!st.levels_shown(card) && st.level_help(&lay).is_none());
                st.hover_point = Some((x, strip));
                assert!(st.levels_shown(card) && st.level_help(&lay).as_deref() == Some("Drag to move"));
            }
        }

        // A drag beside the line selects a part, and its bar mutes only that part.
        let lay = compute_editor_layout(&st, 1440.0, 900.0);
        let lane = lay.levels[0].clone();
        let (from, to, y) = (lane.rect.x + lane.rect.width * 0.4, lane.rect.x + lane.rect.width * 0.6, lane.rect.y + 3.0);
        let mut drag = LevelDrag::press(lane.clone(), None, from, y).unwrap();
        drag.moved(to, y);
        st.level_stretch = drag.stretch.clone();
        let bar = st.level_stretch_bar(&lay);
        let uia_bar = build_uia_tree(&st, &lay);
        let bar_pane = uia_bar.children.iter().find(|c| c.automation_id == "openscreen.levelStretchBar").unwrap();
        assert_eq!(bar_pane.children.len(), 3);
        assert_eq!(bar_pane.children[0].role, UiaRole::Button);
        assert_eq!(bar_pane.children[2].value.as_deref(), Some("disabled"));
        assert_eq!(bar.iter().map(|b| b.enabled).collect::<Vec<_>>(), [true, true, false]);
        assert!(bar.iter().all(|b| lay.track_viewport.x <= b.rect.x && b.rect.y + b.rect.height < lane.rect.y as f32));
        st.apply_level_stretch(&lay, &bar[1]).unwrap();
        assert!(st.level_stretch.is_some());
        st.apply_level_stretch(&lay, &bar[0]).unwrap();
        assert!(st.level_stretch.is_none() && matches!(bar[0].edit, LevelEdit::MuteStretch { .. }));
        let line = &compute_editor_layout(&st, 1440.0, 900.0).levels[0].line;
        assert_eq!((line.level_at(lane.sec_at_x((from + to) / 2.0)), line.level_at(lane.sec_at_x(from - 20.0))), (0.0, 0.5));
        assert!(st.undo().is_some() && st.undo().is_some());
        assert!(compute_editor_layout(&st, 1440.0, 900.0).levels[0].line.is_neutral());

        // The volume of the clip sits in the Audio tab, and moves the same line.
        st.facet = InspectorFacet::Audio;
        st.selected_id = Some(clip.id.clone());
        assert!(st.clip_sound_panel() && !st.selection_pane());
        st.apply_panel_action(InspectorControlAction::SetClipGainDb(openscreen_core::clip_sound::Curve::Voice, -6.0));
        let volumes = openscreen_core::level_lane::clip_volumes(&st.doc, &clip.id);
        assert!((volumes[0].gain_db + 6.0).abs() < 1e-6);
        let lay = compute_editor_layout(&st, 1440.0, 900.0);
        let panel: Vec<_> = lay.inspector_controls.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            panel,
            [
                "aud.clip",
                "aud.clip.voice",
                "aud.clip.voice.mute",
                "aud.clip.div",
                "aud.enhance",
                "insp.audio.echo_cancellation",
                "insp.audio.echo_cancellation.hint",
                "aud.mix_to_mono",
                "aud.loudness_preset",
                "aud.loudness_preset.off",
                "aud.loudness_preset.broadcast",
                "aud.loudness_preset.podcast",
                "aud.loudness_preset.youtube",
                "aud.loudness_preset.loud",
            ]
        );
        assert_eq!(lay.inspector_controls[1].value_label, "-6.0 dB");
    }

    #[test]
    fn volume_context_menu_works_after_chat_toggle_resize_without_hover_and_muted_fallback() {
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        st.mode = EditorWorkspaceMode::Edit;
        let clip_id = st.doc.timeline.clips[0].id.clone();

        // Toggle Chat panel open and resize window with NO prior hover (`hover_point = None`).
        st.chat_open = true;
        st.hover_point = None;
        for (w, h) in [(1024.0, 680.0), (1440.0, 900.0)] {
            let lay = compute_editor_layout(&st, w, h);
            let lane = lay
                .levels
                .iter()
                .find(|l| matches!(&l.target, openscreen_core::level_lane::LevelTarget::Clip { clip_id: id, .. } if id == &clip_id))
                .expect("clip level lane");
            let card = lay
                .pills
                .iter()
                .find(|p| p.id == clip_id && p.kind == TimelinePillKind::Clip)
                .expect("clip card");
            let x = lane.rect.x as f32 + lane.rect.width as f32 * 0.5;
            let vol_y = lane.rect.y as f32 + lane.rect.height as f32 * 0.5;
            let strip_y = card.rect.y + 3.0;

            // Volume curve zone opens Volume menu (never Clip menu), even without prior hover.
            assert!(st.open_level_context_menu(&lay, x, vol_y));
            let vol_menu = st.open_dropdown.take().expect("volume dropdown");
            assert!(vol_menu.items[0].label.starts_with("Volume, "));
            assert!(vol_menu.items.iter().any(|i| i.id == "ctx.levelStretch"));
            assert!(vol_menu.items.iter().any(|i| i.id == "ctx.levelAdd"));

            // Top grip strip does NOT open Volume menu, falling through to Clip menu.
            assert!(!st.open_level_context_menu(&lay, x, strip_y));
            st.open_timeline_context_menu(card.id.clone(), card.kind, x, strip_y);
            let clip_menu = st.open_dropdown.take().expect("clip dropdown");
            assert!(!clip_menu.items[0].label.starts_with("Volume, "));
        }

        // Muted curve outside speaker returns false so right-click falls back to Clip menu.
        st.facet = InspectorFacet::Audio;
        st.selected_id = Some(clip_id.clone());
        st.apply_panel_action(InspectorControlAction::ToggleClipMute(
            openscreen_core::clip_sound::Curve::Voice,
        ));
        let lay = compute_editor_layout(&st, 1280.0, 720.0);
        let lane = lay
            .levels
            .iter()
            .find(|l| matches!(&l.target, openscreen_core::level_lane::LevelTarget::Clip { clip_id: id, .. } if id == &clip_id))
            .expect("muted clip level lane");
        assert!(lane.line.muted);
        let x = lane.rect.x as f32 + lane.rect.width as f32 * 0.6;
        let vol_y = lane.rect.y as f32 + lane.rect.height as f32 * 0.5;
        assert!(!st.open_level_context_menu(&lay, x, vol_y));
    }

    #[test]
    fn all_timeline_toolbar_buttons_resolve_localized_hover_tooltips() {
        for locale in ["en", "fr"] {
            let doc = create_demo_project_document();
            let mut st = EditorPilotState::new(doc, ThemeMode::Dark, locale);
            st.mode = EditorWorkspaceMode::Edit;
            let lay = compute_editor_layout(&st, 1440.0, 900.0);
            assert!(!lay.timeline_tools.is_empty());
            for &(kind, rect) in &lay.timeline_tools {
                let tip = resolve_editor_tooltip(
                    &st,
                    &lay,
                    rect.x + rect.width * 0.5,
                    rect.y + rect.height * 0.5,
                )
                .unwrap_or_else(|| panic!("missing tooltip for {kind:?} ({locale})"));
                assert!(
                    !tip.text.trim().is_empty(),
                    "empty tooltip for {kind:?} ({locale})"
                );
            }
            for (name, rect) in [
                ("play", lay.transport_play_btn),
                ("zoomOut", lay.timeline_zoom_out_btn),
                ("zoomFit", lay.timeline_zoom_fit_btn),
                ("zoomIn", lay.timeline_zoom_in_btn),
            ] {
                if rect.width > 0.0 {
                    let tip = resolve_editor_tooltip(
                        &st,
                        &lay,
                        rect.x + rect.width * 0.5,
                        rect.y + rect.height * 0.5,
                    )
                    .unwrap_or_else(|| panic!("missing tooltip for {name} ({locale})"));
                    assert!(!tip.text.trim().is_empty());
                }
            }
        }
    }

    #[test]
    fn ssot_catalogs_shadow_levels_and_mixed_format_fill_match_shared_crates() {
        use openscreen_app::catalogs;

        assert_eq!(crate::bitmap_cache::WALLPAPER_ORDER, catalogs::WALLPAPER_ORDER);
        assert_eq!(GRAD_PRESETS.len(), catalogs::GRADIENT_PRESETS.len());
        for (a, b) in GRAD_PRESETS.iter().zip(catalogs::GRADIENT_PRESETS.iter()) {
            assert_eq!(a.0, b.css);
            assert_eq!(a.1, b.start_rgb);
            assert_eq!(a.2, b.end_rgb);
        }
        assert_eq!(COLOR_PALETTE, catalogs::SOLID_COLOR_PRESETS);
        assert_eq!(COLOR_FIELD_PRESETS, catalogs::COLOR_FIELD_PRESETS);
        assert_eq!(ASPECT_PRESETS[0], "Auto");
        assert_eq!(&ASPECT_PRESETS[1..], catalogs::FIXED_ASPECT_RATIO_PRESETS);

        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        for (lvl, expected) in [
            (ShadowLevelKind::None, 0.0),
            (ShadowLevelKind::Light, 0.3),
            (ShadowLevelKind::Medium, 0.6),
            (ShadowLevelKind::Strong, 0.9),
        ] {
            st.apply_panel_action(InspectorControlAction::SetShadowLevel(lvl));
            assert_eq!(
                st.doc.legacy_editor.as_ref().unwrap()["shadowIntensity"].as_f64(),
                Some(expected),
                "screen shadow drift for {lvl:?}"
            );
            st.apply_panel_action(InspectorControlAction::SetCamShadow(lvl));
            assert_eq!(
                st.doc.legacy_editor.as_ref().unwrap()["webcamShadowIntensity"].as_f64(),
                Some(expected),
                "camera shadow drift for {lvl:?}"
            );
        }

        // Single 16:9 clip in 1:1 allows Format Fill; adding a 9:16 clip makes it Mixed -> false.
        let mut mixed_doc = create_demo_project_document();
        let mut single_st = EditorPilotState::new(mixed_doc.clone(), ThemeMode::Dark, "en");
        single_st.apply_panel_action(InspectorControlAction::SetAspectRatio("1:1".into()));
        single_st.frame_style = FrameStyleKind::None;
        single_st.cam_layout_preset = CamLayoutPreset::PictureInPicture;
        assert!(single_st.format_fill_available(), "single 16:9 clip in 1:1 allows format fill");

        let mut second_asset = mixed_doc.assets[0].clone();
        second_asset.id = "asset_portrait".into();
        second_asset.video.as_mut().expect("demo asset has video").width = 1080;
        second_asset.video.as_mut().expect("demo asset has video").height = 1920;
        mixed_doc.assets.push(second_asset);
        let mut second_clip = mixed_doc.timeline.clips[0].clone();
        second_clip.id = "clip_portrait".into();
        second_clip.asset_id = "asset_portrait".into();
        second_clip.timeline_start_sec = 10.0;
        second_clip.timeline_end_sec = 15.0;
        mixed_doc.timeline.clips.push(second_clip);
        let mut mixed_st = EditorPilotState::new(mixed_doc, ThemeMode::Dark, "en");
        mixed_st.apply_panel_action(InspectorControlAction::SetAspectRatio("1:1".into()));
        mixed_st.frame_style = FrameStyleKind::None;
        mixed_st.cam_layout_preset = CamLayoutPreset::PictureInPicture;
        assert!(!mixed_st.format_fill_available(), "mixed clip shapes must disable format fill");
    }

    #[test]
    fn cursor_rail_hidden_without_data_and_override_grid_shown_with_types() {
        let mut no_cur_doc = create_demo_project_document();
        set_legacy_editor_field(&mut no_cur_doc, "hasCursor", serde_json::json!(false));
        let st = EditorPilotState::new(no_cur_doc, ThemeMode::Dark, "en");
        assert!(!st.has_recorded_cursor_data);
        let lay = compute_editor_layout(&st, 1440.0, 900.0);
        assert!(
            lay.inspector_facet_btns
                .iter()
                .all(|(f, _)| *f != InspectorFacet::Cursor),
            "rail.Cursor must be hidden when no cursor data exists (cur_06)"
        );

        let mut cur_doc = create_demo_project_document();
        set_legacy_editor_field(&mut cur_doc, "hasCursor", serde_json::json!(true));
        set_legacy_editor_field(
            &mut cur_doc,
            "cursorTypes",
            serde_json::json!(["arrow", "pointer", "text", "open-hand"]),
        );
        let mut cur_st = EditorPilotState::new(cur_doc, ThemeMode::Dark, "en");
        assert!(cur_st.has_recorded_cursor_data);
        cur_st.facet = InspectorFacet::Cursor;
        cur_st.cursor_visible = true;
        let cur_lay = compute_editor_layout(&cur_st, 1440.0, 900.0);
        assert!(
            cur_lay
                .inspector_facet_btns
                .iter()
                .any(|(f, _)| *f == InspectorFacet::Cursor),
            "rail.Cursor must be visible when cursor data exists"
        );
        assert!(cur_lay.inspector_controls.iter().any(|c| c.id == "cur.types.hdr"));
        assert!(cur_lay.inspector_controls.iter().any(|c| c.id == "cur.type.pointer"));
        assert!(cur_lay.inspector_controls.iter().any(|c| c.id == "cur.type.text"));
    }

    #[test]
    fn timeline_exposes_unclipped_annotations_and_shader_effect_pill_and_inspector() {
        use openscreen_core::document::{
            AxcutAnnotationRegion, AxcutShaderEffect, AxcutShaderEffectRange, AnnotationType,
            ShaderEffectParam, ShaderEffectTarget, ShaderEffectValue,
        };
        let mut doc = create_demo_project_document();
        doc.annotations = vec![
            AxcutAnnotationRegion {
                id: "ann_text".into(),
                start_ms: 500.0,
                end_ms: 4500.0,
                clip_id: None,
                source_start_sec: None,
                source_end_sec: None,
                kind: AnnotationType::Text,
                content: "Hello".into(),
                position: openscreen_core::document::Point2D { x: 10.0, y: 10.0 },
                size: openscreen_core::document::Size2D { width: 20.0, height: 10.0 },
                style: serde_json::from_value(serde_json::json!({})).unwrap(),
                z_index: 1,
                text_content: Some("Hello".into()),
                image_content: None,
                space: None,
                annotation_source: None,
                figure_data: None,
                blur_data: None,
            },
            AxcutAnnotationRegion {
                id: "ann_arrow".into(),
                start_ms: 1000.0,
                end_ms: 5000.0,
                clip_id: None,
                source_start_sec: None,
                source_end_sec: None,
                kind: AnnotationType::Figure,
                content: "Arrow".into(),
                position: openscreen_core::document::Point2D { x: 30.0, y: 30.0 },
                size: openscreen_core::document::Size2D { width: 20.0, height: 10.0 },
                style: serde_json::from_value(serde_json::json!({})).unwrap(),
                z_index: 2,
                text_content: None,
                image_content: None,
                space: None,
                annotation_source: None,
                figure_data: None,
                blur_data: None,
            },
            AxcutAnnotationRegion {
                id: "ann_image".into(),
                start_ms: 1500.0,
                end_ms: 5500.0,
                clip_id: None,
                source_start_sec: None,
                source_end_sec: None,
                kind: AnnotationType::Image,
                content: "Image".into(),
                position: openscreen_core::document::Point2D { x: 50.0, y: 50.0 },
                size: openscreen_core::document::Size2D { width: 15.0, height: 15.0 },
                style: serde_json::from_value(serde_json::json!({})).unwrap(),
                z_index: 3,
                text_content: None,
                image_content: None,
                space: None,
                annotation_source: None,
                figure_data: None,
                blur_data: None,
            },
        ];
        doc.shader_effects = Some(vec![AxcutShaderEffect {
            id: "fx_glow".into(),
            name: "Neon Glow".into(),
            description: "Soft glow".into(),
            contract: 1,
            code: "fn main() {}".into(),
            params: vec![
                ShaderEffectParam::Number {
                    name: "intensity".into(),
                    label: "Intensity".into(),
                    default: 0.5,
                    min: 0.0,
                    max: 1.0,
                },
                ShaderEffectParam::Toggle {
                    name: "invert".into(),
                    label: "Invert".into(),
                    default: false,
                },
            ],
            image: None,
            origin: openscreen_core::document::RegionOrigin::Agent,
            cost: None,
        }]);
        doc.shader_effect_ranges = Some(vec![AxcutShaderEffectRange {
            id: "fxr_1".into(),
            start_ms: 2000.0,
            end_ms: 6000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            effect_id: "fx_glow".into(),
            values: Default::default(),
            animate: None,
            target: ShaderEffectTarget::Image,
        }]);

        let mut st = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        let lay = compute_editor_layout(&st, 1440.0, 900.0);
        let uia = build_uia_tree(&st, &lay);
        fn collect_nodes<'a>(n: &'a UiAutomationNode, out: &mut Vec<&'a UiAutomationNode>) {
            out.push(n);
            for c in &n.children {
                collect_nodes(c, out);
            }
        }
        let mut nodes = Vec::new();
        collect_nodes(&uia, &mut nodes);
        for pill_id in [
            "timeline.pill.ann_text",
            "timeline.pill.ann_arrow",
            "timeline.pill.ann_image",
            "timeline.pill.fxr_1",
        ] {
            let node = nodes
                .iter()
                .find(|n| n.automation_id == pill_id)
                .unwrap_or_else(|| panic!("missing UIA node {pill_id}"));
            assert!(
                node.bounds.height >= 16.0,
                "{pill_id} clipped to height {}",
                node.bounds.height
            );
        }

        // Selecting fxr_1 renders dynamic params, target selector, and delete button.
        st.selected_id = Some("fxr_1".into());
        let sel_lay = compute_editor_layout(&st, 1440.0, 900.0);
        assert!(sel_lay.inspector_controls.iter().any(|c| c.id == "sel.shader.name" && c.label == "Neon Glow"));
        assert!(sel_lay.inspector_controls.iter().any(|c| c.id == "sel.shader.param.0"));
        assert!(sel_lay.inspector_controls.iter().any(|c| c.id == "sel.shader.param.1"));
        assert!(sel_lay.inspector_controls.iter().any(|c| c.id == "sel.shader.target.Both"));
        assert!(sel_lay.inspector_controls.iter().any(|c| c.id == "sel.shader.delete"));

        st.apply_panel_action(InspectorControlAction::SetShaderEffectParamNumber {
            range_id: "fxr_1".into(),
            name: "intensity".into(),
            value: 0.8,
        });
        assert_eq!(
            st.doc.shader_effect_ranges.as_ref().unwrap()[0].values.get("intensity"),
            Some(&ShaderEffectValue::Number(0.8))
        );
        st.apply_panel_action(InspectorControlAction::SetShaderEffectTarget {
            range_id: "fxr_1".into(),
            target: ShaderEffectTarget::Both,
        });
        assert_eq!(
            st.doc.shader_effect_ranges.as_ref().unwrap()[0].target,
            ShaderEffectTarget::Both
        );
        st.apply_panel_action(InspectorControlAction::DeleteSelectedRegion);
        assert!(
            st.doc
                .shader_effect_ranges
                .as_ref()
                .is_none_or(|rs| rs.is_empty())
        );
    }

    #[test]
    fn hud_orientation_toggle_roundtrip_during_recording_restores_y() {
        let work = RectF { x: 0.0, y: 0.0, width: 1280.0, height: 720.0 };
        let mut hud = HudPilotState::bottom_centered_in_work_area(0.0, 0.0, 1280.0, 720.0, true);
        hud.recording = true;
        hud.recompute_layout();
        let initial_y = hud.bar_rect.y;
        hud.toggle_orientation_in_place(work, 8.0);
        assert!(hud.vertical_layout);
        hud.toggle_orientation_in_place(work, 8.0);
        assert!(!hud.vertical_layout);
        assert!(
            (hud.bar_rect.y - initial_y).abs() < 1.0,
            "HUD vertical jump after H->V->H during recording: initial_y={initial_y} after={}",
            hud.bar_rect.y
        );
    }

    #[test]
    fn edit_clip_ratios_and_voice_enhance_default() {
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        assert!(!st.voice_enhance_enabled);

        st.editing_clip_id = Some(st.doc.timeline.clips[0].id.clone());
        st.dialog = ActiveDialog::EditClip;
        let clip_lay = compute_editor_layout(&st, 1440.0, 900.0);
        let labels: Vec<&str> = clip_lay
            .dialog_controls
            .iter()
            .filter(|c| c.id.starts_with("dlg.clip.ratio.") && c.id != "dlg.clip.ratioHdr")
            .map(|c| c.label.as_str())
            .collect();
        assert!(labels.contains(&"16:10"), "Edit Clip ratios missing 16:10: {labels:?}");
        assert!(labels.contains(&"10:16"), "Edit Clip ratios missing 10:16: {labels:?}");
        assert!(!labels.contains(&"21:9"), "Edit Clip ratios should not include 21:9: {labels:?}");
    }

    #[test]
    fn brand_menu_btn_hit_testable_no_overlap_across_widths_and_rtl() {
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        for locale in ["en", "fr", "ar"] {
            st.set_locale(locale);
            for (w, h) in [
                (760.0_f32, 540.0_f32),
                (960.0, 640.0),
                (1024.0, 720.0),
                (1280.0, 720.0),
                (1440.0, 900.0),
                (1920.0, 1080.0),
            ] {
                let lay = compute_editor_layout(&st, w, h);
                let bm = lay.brand_menu_btn;
                assert!(bm.width >= 100.0 && bm.height >= 28.0, "{locale} {w}x{h}: bm={bm:?}");
                // Never inside the 6px resize border.
                assert!(bm.x >= 6.0 && bm.y >= 6.0, "{locale} {w}x{h}: bm too close to edge {bm:?}");
                // Never overlaps chat_toggle_btn or project_badge_rect.
                let overlap = |a: RectF, b: RectF| -> bool {
                    a.width > 0.0
                        && b.width > 0.0
                        && a.x < b.x + b.width
                        && a.x + a.width > b.x
                        && a.y < b.y + b.height
                        && a.y + a.height > b.y
                };
                assert!(
                    !overlap(bm, lay.chat_toggle_btn),
                    "{locale} {w}x{h}: brand overlaps chat ({bm:?} vs {:?})",
                    lay.chat_toggle_btn
                );
                assert!(
                    !overlap(bm, lay.project_badge_rect),
                    "{locale} {w}x{h}: brand overlaps badge ({bm:?} vs {:?})",
                    lay.project_badge_rect
                );
                // Center and edge points always hit ToggleAppMenu.
                for (px, py) in [
                    (bm.x + 8.0, bm.y + bm.height * 0.5),
                    (bm.x + bm.width * 0.5, bm.y + bm.height * 0.5),
                    (bm.x + bm.width - 8.0, bm.y + bm.height * 0.5),
                ] {
                    assert_eq!(
                        hit_test_editor_ui(&st, &lay, px, py),
                        Some(UiControlHit::ToggleAppMenu),
                        "{locale} {w}x{h}: ({px},{py}) missed brand_menu_btn {bm:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn annotation_overlay_gimbal_matches_padded_screen_anchor_s_ann() {
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        st.padding_pct = 50.0;
        let vp = ViewportRect {
            x: 100.0,
            y: 60.0,
            width: 800.0,
            height: 450.0,
            scale: 1.0,
        };
        let anchor = annotation_anchor_viewport(&st, vp);
        // At 50% padding, padding_fit = 0.8 => inset by 10% on each side for 16:9 matching viewport.
        assert!((anchor.width - 640.0).abs() < 2.0, "anchor={anchor:?}");
        assert!((anchor.height - 360.0).abs() < 2.0, "anchor={anchor:?}");
        assert!((anchor.x - 180.0).abs() < 2.0, "anchor={anchor:?}");
        assert!((anchor.y - 105.0).abs() < 2.0, "anchor={anchor:?}");

        let ann = st.doc.annotations[0].clone();
        st.timeline_sec = (ann.start_ms + 100.0) / 1000.0;
        let ovs = project_editor_overlays(&st, vp);
        let ov = ovs.iter().find(|o| o.id == ann.id).expect("overlay");
        let aspect = anchor.width / anchor.height;
        let frame = openscreen_core::scene::resolve_document_aspect_ratio(&st.doc, None);
        let drawn = openscreen_core::annotation_space::drawn_rect(&ann, f64::from(aspect), frame);
        let expected_y = anchor.y + (drawn[1] as f32 / 100.0) * anchor.height;
        assert!(
            (ov.y - expected_y).abs() < 1.0,
            "overlay y={} must match padded s_ann y={expected_y}",
            ov.y
        );
    }

    #[test]
    fn voice_enhance_visible_at_default_1024x720_and_gradient_defaults_to_two_stop() {
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        st.facet = InspectorFacet::Audio;
        let lay = compute_editor_layout(&st, 1024.0, 720.0);
        let ve = lay
            .inspector_controls
            .iter()
            .find(|c| c.id == "aud.enhance")
            .expect("aud.enhance control");
        assert!(
            ve.rect.y >= lay.inspector_body_rect.y
                && ve.rect.y + ve.rect.height <= lay.inspector_body_rect.y + lay.inspector_body_rect.height + 0.5,
            "Studio AI Voice Enhance must be fully visible at 1024x720: ve={:?} body={:?}",
            ve.rect,
            lay.inspector_body_rect
        );

        // Custom gradient picker defaults to 2-stop mode (even from a 1-color gradient or solid).
        st.wallpaper_value = one_color_gradient("#10b981");
        st.open_color_picker(
            ColorPickerTarget::BgGradient,
            RectF { x: 0.0, y: 0.0, width: 24.0, height: 24.0 },
        );
        assert!(
            st.color_picker.as_ref().unwrap().two_stop_mode,
            "Custom gradient picker must default to 2-stop mode"
        );
    }

    #[test]
    fn window_caption_buttons_are_balanced_centered_pills_in_ltr_and_rtl() {
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        let tokens = st.tokens();
        let expected_y = ((tokens.topbar_h - 30.0) * 0.5).round();

        // LTR layout (en)
        let ltr = compute_editor_layout(&st, 1440.0, 900.0);
        for btn in [ltr.win_min_btn, ltr.win_max_btn, ltr.win_close_btn] {
            assert_eq!(btn.width, 40.0);
            assert_eq!(btn.height, 30.0);
            assert!(btn.width > btn.height);
            assert!(btn.height < tokens.topbar_h);
            assert_eq!(btn.y, expected_y);
            let center_y = btn.y + btn.height * 0.5;
            assert!((center_y - tokens.topbar_h * 0.5).abs() <= 0.5);
        }
        // LTR ordering: min < max < close, 4px gaps, 10px right edge, total reserve = 138px
        assert_eq!(ltr.win_close_btn.x + ltr.win_close_btn.width, 1440.0 - 10.0);
        assert_eq!(ltr.win_close_btn.x - (ltr.win_max_btn.x + ltr.win_max_btn.width), 4.0);
        assert_eq!(ltr.win_max_btn.x - (ltr.win_min_btn.x + ltr.win_min_btn.width), 4.0);
        assert_eq!(1440.0 - ltr.win_min_btn.x, 138.0);
        // Hit-testing centers and verifying space above/below/between misses buttons (HTCAPTION)
        assert_eq!(
            hit_test_editor_ui(&st, &ltr, ltr.win_min_btn.x + 20.0, ltr.win_min_btn.y + 15.0),
            Some(UiControlHit::WindowCaption(WindowCaptionAction::Minimize))
        );
        assert_eq!(
            hit_test_editor_ui(&st, &ltr, ltr.win_max_btn.x + 20.0, ltr.win_max_btn.y + 15.0),
            Some(UiControlHit::WindowCaption(WindowCaptionAction::MaximizeToggle))
        );
        assert_eq!(
            hit_test_editor_ui(&st, &ltr, ltr.win_close_btn.x + 20.0, ltr.win_close_btn.y + 15.0),
            Some(UiControlHit::WindowCaption(WindowCaptionAction::Close))
        );
        assert_eq!(
            hit_test_editor_ui(&st, &ltr, ltr.win_close_btn.x + 20.0, 4.0),
            None,
            "strip above caption pill must remain draggable titlebar"
        );
        assert_eq!(
            hit_test_editor_ui(&st, &ltr, ltr.win_max_btn.x + ltr.win_max_btn.width + 2.0, expected_y + 15.0),
            None,
            "4px gap between caption pills must not trigger caption buttons"
        );

        // RTL layout (ar)
        st.set_locale("ar");
        let rtl = compute_editor_layout(&st, 1440.0, 900.0);
        for btn in [rtl.win_min_btn, rtl.win_max_btn, rtl.win_close_btn] {
            assert_eq!(btn.width, 40.0);
            assert_eq!(btn.height, 30.0);
            assert_eq!(btn.y, expected_y);
        }
        // RTL ordering: close < max < min, 10px left edge, 4px gaps, total reserve = 138px
        assert_eq!(rtl.win_close_btn.x, 10.0);
        assert_eq!(rtl.win_max_btn.x - (rtl.win_close_btn.x + rtl.win_close_btn.width), 4.0);
        assert_eq!(rtl.win_min_btn.x - (rtl.win_max_btn.x + rtl.win_max_btn.width), 4.0);
        assert_eq!(rtl.win_min_btn.x + rtl.win_min_btn.width, 138.0);
    }

    #[test]
    fn resolve_editor_hover_target_distinguishes_adjacent_controls_and_pressed_lifecycle() {
        let mut st = EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en");
        let lay = compute_editor_layout(&st, 1440.0, 900.0);
        let center = |r: RectF| (r.x + r.width * 0.5, r.y + r.height * 0.5);

        // Adjacent Mode Switcher buttons (`Media` vs `Edit` vs `Record`) yield distinct keys.
        let k_media = resolve_editor_hover_target(&st, &lay, center(lay.mode_media_btn).0, center(lay.mode_media_btn).1);
        let k_edit = resolve_editor_hover_target(&st, &lay, center(lay.mode_edit_btn).0, center(lay.mode_edit_btn).1);
        let k_rec = resolve_editor_hover_target(&st, &lay, center(lay.mode_rec_btn).0, center(lay.mode_rec_btn).1);
        assert!(k_media.is_some() && k_edit.is_some() && k_rec.is_some());
        assert_ne!(k_media, k_edit);
        assert_ne!(k_edit, k_rec);
        assert_ne!(k_media, k_rec);

        // Adjacent Caption buttons (`Min` vs `Max` vs `Close`) yield distinct keys.
        let k_min = resolve_editor_hover_target(&st, &lay, center(lay.win_min_btn).0, center(lay.win_min_btn).1);
        let k_max = resolve_editor_hover_target(&st, &lay, center(lay.win_max_btn).0, center(lay.win_max_btn).1);
        let k_close = resolve_editor_hover_target(&st, &lay, center(lay.win_close_btn).0, center(lay.win_close_btn).1);
        assert!(k_min.is_some() && k_max.is_some() && k_close.is_some());
        assert_ne!(k_min, k_max);
        assert_ne!(k_max, k_close);
        assert_ne!(k_min, k_close);

        // Adjacent interactive Inspector controls yield distinct keys.
        let clickable_inspector: Vec<&PanelControl> = lay
            .inspector_controls
            .iter()
            .filter(|c| {
                c.kind != PanelControlKind::SectionHeader
                    && lay.inspector_body_rect.contains(center(c.rect).0, center(c.rect).1)
            })
            .collect();
        assert!(clickable_inspector.len() >= 2);
        let k_i0 = resolve_editor_hover_target(
            &st,
            &lay,
            center(clickable_inspector[0].rect).0,
            center(clickable_inspector[0].rect).1,
        );
        let k_i1 = resolve_editor_hover_target(
            &st,
            &lay,
            center(clickable_inspector[1].rect).0,
            center(clickable_inspector[1].rect).1,
        );
        assert!(k_i0.is_some() && k_i1.is_some());
        assert_ne!(k_i0, k_i1);

        // Empty stage background yields None.
        assert_eq!(
            resolve_editor_hover_target(&st, &lay, lay.stage.x + 8.0, lay.stage.y + 8.0),
            None
        );

        // Open Settings modal: close `×` and adjacent Settings header tabs yield distinct keys,
        // and background topbar buttons are blocked (None).
        st.dialog = ActiveDialog::Settings;
        let dlg_lay = compute_editor_layout(&st, 1440.0, 900.0);
        let close_ctrl = dlg_lay
            .dialog_controls
            .iter()
            .find(|c| c.id == "dlg.closeX")
            .expect("dlg.closeX");
        let tab_ctrls: Vec<&PanelControl> = dlg_lay
            .dialog_controls
            .iter()
            .filter(|c| c.id.starts_with("dlg.set.tab."))
            .collect();
        assert!(tab_ctrls.len() >= 2);
        let k_dlg_close = resolve_editor_hover_target(&st, &dlg_lay, center(close_ctrl.rect).0, center(close_ctrl.rect).1);
        let k_tab0 = resolve_editor_hover_target(&st, &dlg_lay, center(tab_ctrls[0].rect).0, center(tab_ctrls[0].rect).1);
        let k_tab1 = resolve_editor_hover_target(&st, &dlg_lay, center(tab_ctrls[1].rect).0, center(tab_ctrls[1].rect).1);
        assert!(k_dlg_close.is_some() && k_tab0.is_some() && k_tab1.is_some());
        assert_ne!(k_dlg_close, k_tab0);
        assert_ne!(k_tab0, k_tab1);
        assert_eq!(
            resolve_editor_hover_target(&st, &dlg_lay, center(dlg_lay.export_btn).0, center(dlg_lay.export_btn).1),
            None,
            "open modal must block hover targets behind backdrop"
        );
        st.dialog = ActiveDialog::None;

        // Editor `pressed_point` lifecycle: press inside export_btn, move off, release.
        let exp_c = center(lay.export_btn);
        assert!(!st.is_rect_pressed(lay.export_btn));
        st.hover_point = Some(exp_c);
        st.pressed_point = Some(exp_c);
        assert!(st.is_rect_pressed(lay.export_btn));
        assert!(!st.is_rect_pressed(lay.presets_btn));
        // Dragging pointer off button (or clearing hover_point) clears active visual press.
        st.hover_point = Some(center(lay.presets_btn));
        assert!(!st.is_rect_pressed(lay.export_btn));
        assert!(!st.is_rect_pressed(lay.presets_btn));
        st.hover_point = None;
        assert!(!st.is_rect_pressed(lay.export_btn));
        // Releasing clears pressed_point cleanly.
        st.pressed_point = None;
        assert!(!st.is_rect_pressed(lay.export_btn));

        // HUD `pressed_action` lifecycle: press, hover away to another button or blank area (`None`), release.
        let mut hud = HudPilotState::bottom_centered(1920.0, 1080.0, false);
        assert!(!hud.is_action_pressed(&HudHitAction::ToggleRecord));
        hud.hover_action = Some(HudHitAction::ToggleRecord);
        hud.pressed_action = Some(HudHitAction::ToggleRecord);
        assert!(hud.is_action_pressed(&HudHitAction::ToggleRecord));
        assert!(!hud.is_action_pressed(&HudHitAction::OpenStudio));
        hud.hover_action = Some(HudHitAction::OpenStudio);
        assert!(!hud.is_action_pressed(&HudHitAction::ToggleRecord));
        hud.hover_action = None;
        assert!(
            !hud.is_action_pressed(&HudHitAction::ToggleRecord),
            "moving off a HUD button into blank space (`hover_action = None`) must clear pressed visual"
        );
        hud.pressed_action = None;
        assert!(!hud.is_action_pressed(&HudHitAction::ToggleRecord));
    }
}
