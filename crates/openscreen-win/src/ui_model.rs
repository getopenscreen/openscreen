//! Pure-Rust editor & HUD UI layout, hit-testing, UIA accessibility tree, and IME composition state
//! aligned with OpenScreen v4 (`EditorTopBar`, `ChatStripPanel`, `FloatingInspector`, `V4Timeline`,
//! `MediaStage`, `RecStage`, `ExportDialog`, and `SettingsDialog`).

use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use openscreen_core::ai::{run_agent_loop, AgentLoopConfig, AgentTransport, ChatMessage};
use openscreen_core::audio_live::{edited_timeline_duration_sec, resolve_audio_mix, AudioMixerPlan};
use openscreen_core::commands::{CommandHistory, CommandOutcome, DocumentCommand};
use openscreen_core::document::{
    create_empty_document, AnnotationStyle, AnnotationType, AssetKind, AudioTrackKind,
    AxcutAnnotationRegion, AxcutAsset, AxcutAudioTrack, AxcutClip, AxcutClipCropRegion,
    AxcutDocument, AxcutRange, AxcutTranscript, AxcutWord, AxcutZoomRegion, Point2D,
    RegionOrigin, Rotation3DPreset, Size2D, WordSource, ZoomFocus, ZoomFocusMode,
};
use openscreen_core::export::{build_export_plan, ExportConfig, ExportFormat, ExportPlan, ExportQuality};
use openscreen_core::stt::{
    normalize_whisper_inference, parse_backend, SttTiming, SttTranscribeResponse, SttTransport,
};
use openscreen_core::surface::{
    compute_preview_viewport, hit_test_overlays, project_overlays_at_time, OverlayHitBox,
    ViewportRect,
};
use openscreen_core::timeline::resequence_clips;

use crate::theme::{is_rtl_locale, resolve_locale_bundle, LocaleBundle, ThemeMode, ThemeTokens};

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
    let min_sz = 0.10_f32;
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

/// Electron `WebcamFraming` minimum crop size (1/3 = 300% zoom).
pub const WEBCAM_MIN_CROP_SIZE: f32 = 1.0 / 3.0;

/// Compute normalized `SceneCrop` `[x, y, width, height]` from `WebcamFraming` `(size, pan_x, pan_y)`.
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

/// Circular edit-clip badge centered on the top-left of roomy `Clip` pills in `V4Timeline`.
pub fn clip_edit_badge_rect(pill_rect: RectF) -> Option<RectF> {
    if pill_rect.width <= 42.0 {
        return None;
    }
    Some(RectF {
        x: pill_rect.x + 6.0,
        y: pill_rect.y + 6.0,
        width: 24.0,
        height: 24.0,
    })
}

pub fn zoom_transition_sec(scale: f64) -> f64 {
    0.600 + 0.550 * scale.max(1.0).ln()
}

pub fn raw_timeline_duration_sec(doc: &AxcutDocument) -> f64 {
    doc.timeline
        .clips
        .iter()
        .map(|c| c.timeline_end_sec)
        .fold(0.0_f64, f64::max)
        .max(edited_timeline_duration_sec(doc))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelinePillRect {
    pub id: String,
    pub kind: TimelinePillKind,
    pub label: String,
    pub selected: bool,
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
    TtsHeygen,
    Mcp,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BgTabKind {
    Image,
    Gradient,
    Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameStyleKind {
    None,
    Window,
    Browser,
    Laptop,
    Phone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameThemeKind {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WallpaperMotionKind {
    None,
    Drift,
    Aurora,
    Waves,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShadowLevelKind {
    None,
    Light,
    Medium,
    Strong,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CamCornerKind {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CamLayoutPreset {
    PictureInPicture,
    DualFrame,
    VerticalStack,
    CameraOnly,
    NoWebcam,
}

impl CamLayoutPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PictureInPicture => "picture-in-picture",
            Self::DualFrame => "dual-frame",
            Self::VerticalStack => "vertical-stack",
            Self::CameraOnly => "camera-only",
            Self::NoWebcam => "no-webcam",
        }
    }

    pub fn from_key(raw: &str) -> Self {
        match raw {
            "dual-frame" => Self::DualFrame,
            "vertical-stack" => Self::VerticalStack,
            "camera-only" => Self::CameraOnly,
            "no-webcam" => Self::NoWebcam,
            _ => Self::PictureInPicture,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CamMaskShape {
    Square,
    Rectangle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CamAnchorKind {
    TopLeft,
    Top,
    TopRight,
    Left,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl CamAnchorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::Top => "top",
            Self::TopRight => "top-right",
            Self::Left => "left",
            Self::Right => "right",
            Self::BottomLeft => "bottom-left",
            Self::Bottom => "bottom",
            Self::BottomRight => "bottom-right",
        }
    }

    pub fn from_key(raw: &str) -> Self {
        match raw {
            "top-left" => Self::TopLeft,
            "top" => Self::Top,
            "top-right" => Self::TopRight,
            "left" => Self::Left,
            "right" => Self::Right,
            "bottom-left" => Self::BottomLeft,
            "bottom" => Self::Bottom,
            _ => Self::BottomRight,
        }
    }

    pub fn fractions(self) -> (f32, f32) {
        match self {
            Self::TopLeft => (0.0, 0.0),
            Self::Top => (0.5, 0.0),
            Self::TopRight => (1.0, 0.0),
            Self::Left => (0.0, 0.5),
            Self::Right => (1.0, 0.5),
            Self::BottomLeft => (0.0, 1.0),
            Self::Bottom => (0.5, 1.0),
            Self::BottomRight => (1.0, 1.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CamBackgroundMode {
    None,
    Transparent,
    Blur,
    Custom,
}

impl CamBackgroundMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Transparent => "transparent",
            Self::Blur => "blur",
            Self::Custom => "custom",
        }
    }

    pub fn from_key(raw: &str) -> Self {
        match raw {
            "transparent" => Self::Transparent,
            "blur" => Self::Blur,
            "custom" => Self::Custom,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineToolKind {
    AutoEnhance,
    AddTrim,
    AddAnnotation,
    AddAudio,
    AddSpeed,
    AddZoom,
    AutoFocusAll,
    SplitClip,
    ClearTimeline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppMenuAction {
    NewProject,
    OpenProject,
    ManageRecordings,
    SaveProject,
    OpenShortcuts,
    OpenSettings,
    ToggleNotes,
    ToggleTheme,
    CycleLocale,
    ShowAbout,
    SaveDiagnostics,
    StarOnGithub,
    OpenExport,
    CloseMenu,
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
    UploadPlus,
    WallpaperThumb(u8),
    CursorThemeThumb(&'static str),
    CustomImage(String),
    GradientSwatch(u32, u32),
    SolidSwatch(u32),
    FrameTile(crate::lucide_data::VectorIcon),
    CamPreset(CamLayoutPreset),
    CamShape(CamMaskShape),
    CamBgMode(CamBackgroundMode),
    CamAnchor(CamAnchorKind),
    DangerOutline,
    HelpPopover,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InspectorControlAction {
    None,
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
    SetFrameStyle(FrameStyleKind),
    SetFrameTheme(FrameThemeKind),
    SetShadowLevel(ShadowLevelKind),
    SetPadding(f32),
    SetRoundness(f32),
    SetMotionBlur(f32),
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
    SetCamBlurIntensity(f32),
    SetCamCustomBg(String),
    ResetCamFraming,
    ToggleMuteRecording,
    SetOutputGain(f32),
    ToggleVoiceEnhance,
    CycleTtsProvider,
    SelectTtsProvider(usize),
    GenerateVoiceover,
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
    SetCursorMotionBlur(f32),
    ResetCursorMotionBlur,
    SetTranscriptSubtab(TranscriptSubtab),
    ToggleCaptions,
    CycleCaptionStyle,
    SelectCaptionStyle(usize),
    CycleCaptionLanguage,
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
    CycleCaptionTargetLang,
    DeleteCaptionTranslation,
    SetCaptionLane(&'static str),
    TranslateCaptions,
    SeekTranscriptWord(f64),
    SelectTranscriptWord(String, f64),
    ToggleTrimSelectedWord,
    StartEditSelectedWord,
    CommitEditSelectedWord,
    InsertSynthWord,
    CutTranscriptSilences,
    CutTranscriptFillers,
    SetZoomDepth(u8),
    SetZoom3dCamera(&'static str),
    SetZoomFocusMode(&'static str),
    SetZoomHideCursor(bool),
    ResetZoomFocus,
    SetSpeedMultiplier(f32),
    SplitSelectedClip,
    DeleteSelectedRegion,
    ClearSelection,
    RecToggleSystemAudio,
    RecToggleMic,
    RecToggleCamera,
    RecToggleEditableCursor,
    RecToggleAutoZoom,
    RecToggleHideIcons,
    ApplyStudioPreset(usize),
    DialogSelectFormat(&'static str),
    DialogSelectFps(u32),
    DialogSelectQuality(&'static str),
    DialogConfirmExport,
    DialogCancel,
    DialogSettingsTab(SettingsTab),
    DialogToggleAgentEdits,
    CycleLlmProvider,
    SelectLlmProvider(usize),
    CycleWhisperModel,
    ToggleAutoTranscribe,
    SelectSttLanguage(&'static str),
    ProbeSttRuntime,
    TranscribeActiveClip,
    FocusSettingsField(InputFocusTarget),
    SaveLlmApiKey,
    ClearLlmApiKey,
    TestLlmConnection,
    SaveTtsApiKey,
    ClearTtsApiKey,
    TestTtsVoice,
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
    RefreshLlmModels,
    SelectLlmModel(String),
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
    RecordVoiceoverToggle,
    ToggleNotesWindow,
    RecSetSourceFilter(&'static str),
    RecCycleSource,
    RecToggleCountdown,
    RecChangeFolder,
    RecResetFolder,
    RecOpenFolder,
    ManageRecRefresh,
    ManageRecOpen(PathBuf),
    ManageRecReveal(PathBuf),
    ManageRecDelete(PathBuf),
    ShortcutBeginCapture(crate::shortcuts_store::ShortcutActionId),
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
pub struct LabeledButtonRect {
    pub id: String,
    pub label: String,
    pub rect: RectF,
    pub active: bool,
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
    pub inspector_collapse_btn: RectF,
    pub inspector_facet_btns: Vec<(InspectorFacet, RectF)>,
    pub inspector_controls: Vec<PanelControl>,
    pub media_search_rect: RectF,
    pub media_import_btn: RectF,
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
    pub transport_play_btn: RectF,
    pub transport_timecode_rect: RectF,
    pub transport_mute_btn: RectF,
    pub scrub_track: RectF,
    pub lane_clip_rect: RectF,
    pub lane_zoom_rect: RectF,
    pub lane_ann_rect: RectF,
    pub lane_speed_rect: RectF,
    pub lane_trim_rect: RectF,
    pub lane_audio_rect: RectF,
    pub playhead_x: f32,
    pub pills: Vec<TimelinePillRect>,
    pub zoom_trails: Vec<ZoomTrailRect>,
    pub overlays: Vec<OverlayHitBox>,
    pub app_menu_panel: Option<RectF>,
    pub app_menu_items: Vec<(AppMenuAction, String, RectF, bool)>,
    pub presets_menu_panel: Option<RectF>,
    pub presets_menu_items: Vec<(usize, String, RectF)>,
    pub presets_controls: Vec<PanelControl>,
    pub chat_controls: Vec<PanelControl>,
    pub dialog_panel: Option<RectF>,
    pub dialog_controls: Vec<PanelControl>,
    pub edit_clip_preview_rect: Option<RectF>,
    pub edit_clip_crop_rect: Option<RectF>,
    pub edit_clip_trim_track_rect: Option<RectF>,
    pub webcam_framing_box_rect: Option<RectF>,
    pub webcam_framing_crop_rect: Option<RectF>,
    pub zoom_focus_box_rect: Option<RectF>,
    pub chat_summarize_btn: RectF,
    pub chat_settings_btn: RectF,
    pub chat_history_btn: RectF,
    pub chat_new_btn: RectF,
    pub chat_onboarding_btn: RectF,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudHitAction {
    DragBar,
    ToggleLayout,
    CycleSource,
    ToggleSysAudio,
    ToggleMic,
    ToggleCamera,
    OpenDeviceSettings,
    ToggleCursor,
    ToggleRecord,
    PauseResume,
    CancelRecord,
    OpenStudio,
    ToggleNotes,
    CycleLocale,
    HideHud,
    CloseHud,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HudPilotState {
    pub visible: bool,
    pub recording: bool,
    pub paused: bool,
    pub elapsed_sec: f64,
    pub content_protection_enabled: bool,
    pub vertical_layout: bool,
    pub mic_enabled: bool,
    pub system_audio_enabled: bool,
    pub camera_enabled: bool,
    pub editable_cursor: bool,
    pub source_label: String,
    pub locale_label: String,
    pub bounds: RectF,
    pub drag_btn: RectF,
    pub layout_toggle_btn: RectF,
    pub source_btn: RectF,
    pub sys_audio_btn: RectF,
    pub device_group_rect: RectF,
    pub mic_btn: RectF,
    pub camera_btn: RectF,
    pub device_settings_btn: RectF,
    pub cursor_btn: RectF,
    pub record_btn: RectF,
    pub studio_btn: RectF,
    pub cancel_btn: RectF,
    pub notes_btn: RectF,
    pub locale_btn: RectF,
    pub hide_btn: RectF,
    pub close_btn: RectF,
}

impl HudPilotState {
    pub fn bottom_centered(screen_w: f32, screen_h: f32, content_protection_enabled: bool) -> Self {
        let bar_w = 576.0_f32;
        let bar_h = 54.0_f32;
        let x = ((screen_w - bar_w) * 0.5).max(0.0);
        let y = (screen_h - bar_h - 76.0).max(0.0);
        Self {
            visible: true,
            recording: false,
            paused: false,
            elapsed_sec: 0.0,
            content_protection_enabled,
            vertical_layout: false,
            mic_enabled: true,
            system_audio_enabled: true,
            camera_enabled: false,
            editable_cursor: true,
            source_label: "Screen".into(),
            locale_label: "EN".into(),
            bounds: RectF {
                x,
                y,
                width: bar_w,
                height: bar_h,
            },
            drag_btn: RectF { x: x + 8.0, y: y + 11.0, width: 18.0, height: 32.0 },
            layout_toggle_btn: RectF { x: x + 28.0, y: y + 11.0, width: 28.0, height: 32.0 },
            source_btn: RectF { x: x + 60.0, y: y + 11.0, width: 84.0, height: 32.0 },
            sys_audio_btn: RectF { x: x + 150.0, y: y + 11.0, width: 32.0, height: 32.0 },
            device_group_rect: RectF { x: x + 188.0, y: y + 10.0, width: 102.0, height: 34.0 },
            mic_btn: RectF { x: x + 191.0, y: y + 12.0, width: 30.0, height: 30.0 },
            camera_btn: RectF { x: x + 224.0, y: y + 12.0, width: 30.0, height: 30.0 },
            device_settings_btn: RectF { x: x + 257.0, y: y + 12.0, width: 30.0, height: 30.0 },
            cursor_btn: RectF { x: x + 296.0, y: y + 11.0, width: 32.0, height: 32.0 },
            record_btn: RectF {
                x: x + 336.0,
                y: y + 9.0,
                width: 36.0,
                height: 36.0,
            },
            studio_btn: RectF {
                x: x + 380.0,
                y: y + 11.0,
                width: 34.0,
                height: 32.0,
            },
            cancel_btn: RectF { x: x + 416.0, y: y + 11.0, width: 46.0, height: 32.0 },
            notes_btn: RectF { x: x + 422.0, y: y + 11.0, width: 30.0, height: 32.0 },
            locale_btn: RectF { x: x + 456.0, y: y + 11.0, width: 34.0, height: 32.0 },
            hide_btn: RectF { x: x + 494.0, y: y + 11.0, width: 30.0, height: 32.0 },
            close_btn: RectF { x: x + 530.0, y: y + 11.0, width: 34.0, height: 32.0 },
        }
    }

    pub fn hit_local(&self, lx: f32, ly: f32) -> Option<HudHitAction> {
        let gx = self.bounds.x + lx;
        let gy = self.bounds.y + ly;
        if !self.visible {
            return None;
        }
        if self.record_btn.contains(gx, gy) {
            return Some(HudHitAction::ToggleRecord);
        }
        if self.studio_btn.contains(gx, gy) {
            return Some(if self.recording {
                HudHitAction::PauseResume
            } else {
                HudHitAction::OpenStudio
            });
        }
        if self.close_btn.contains(gx, gy) {
            return Some(HudHitAction::CloseHud);
        }
        if self.hide_btn.contains(gx, gy) {
            return Some(HudHitAction::HideHud);
        }
        if self.recording && self.cancel_btn.contains(gx, gy) {
            return Some(HudHitAction::CancelRecord);
        }
        if !self.recording && self.notes_btn.contains(gx, gy) {
            return Some(HudHitAction::ToggleNotes);
        }
        if !self.recording && self.locale_btn.contains(gx, gy) {
            return Some(HudHitAction::CycleLocale);
        }
        if self.sys_audio_btn.contains(gx, gy) {
            return Some(HudHitAction::ToggleSysAudio);
        }
        if self.mic_btn.contains(gx, gy) {
            return Some(HudHitAction::ToggleMic);
        }
        if self.camera_btn.contains(gx, gy) {
            return Some(HudHitAction::ToggleCamera);
        }
        if self.device_settings_btn.contains(gx, gy) {
            return Some(HudHitAction::OpenDeviceSettings);
        }
        if self.cursor_btn.contains(gx, gy) {
            return Some(HudHitAction::ToggleCursor);
        }
        if self.layout_toggle_btn.contains(gx, gy) {
            return Some(HudHitAction::ToggleLayout);
        }
        if self.source_btn.contains(gx, gy) {
            return Some(HudHitAction::CycleSource);
        }
        if self.drag_btn.contains(gx, gy) || self.bounds.contains(gx, gy) {
            return Some(HudHitAction::DragBar);
        }
        None
    }

    /// Click-through HUD rule: only points over interactive controls lift `WS_EX_TRANSPARENT`.
    pub fn hit_test_interactive(&self, px: f32, py: f32) -> bool {
        self.visible
            && (self.drag_btn.contains(px, py)
                || self.layout_toggle_btn.contains(px, py)
                || self.source_btn.contains(px, py)
                || self.sys_audio_btn.contains(px, py)
                || self.mic_btn.contains(px, py)
                || self.camera_btn.contains(px, py)
                || self.device_settings_btn.contains(px, py)
                || self.cursor_btn.contains(px, py)
                || self.record_btn.contains(px, py)
                || self.studio_btn.contains(px, py)
                || (self.recording && self.cancel_btn.contains(px, py))
                || (!self.recording && (self.notes_btn.contains(px, py) || self.locale_btn.contains(px, py)))
                || self.hide_btn.contains(px, py)
                || self.close_btn.contains(px, py))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ActiveDrag {
    TimelineScrub,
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
        orig_start_sec: f64,
        orig_end_sec: f64,
    },
    TimelinePillResizeLeft {
        id: String,
        kind: TimelinePillKind,
        orig_start_sec: f64,
        orig_end_sec: f64,
    },
    TimelinePillResizeRight {
        id: String,
        kind: TimelinePillKind,
        orig_start_sec: f64,
        orig_end_sec: f64,
    },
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
        orig_size: f32,
        orig_pan: [f32; 2],
        box_rect: RectF,
    },
    ZoomFocus {
        id: String,
        viewport_rect: RectF,
    },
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

pub const LLM_PROVIDERS: &[&str] = &[
    "Gemini",
    "OpenAI",
    "Claude",
    "Mistral",
    "OpenRouter",
    "Custom / Ollama",
];
pub const WHISPER_MODELS: &[&str] = &["Tiny", "Base", "Small", "Medium"];
pub const TTS_PROVIDERS: &[&str] =
    &["Gemini", "ElevenLabs", "Kokoro (Local)", "Piper (Local)", "HeyGen"];
pub const CAPTION_STYLES: &[&str] = &["Classic", "Bold", "Minimal", "Light"];

fn default_display_source_type() -> String {
    "display".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplaySourceOption {
    pub id: String,
    #[serde(default = "default_display_source_type")]
    pub source_type: String,
    pub label: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct StudioPresetSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub bg_tab: BgTabKind,
    pub wallpaper: &'static str,
    pub padding_pct: f32,
    pub roundness_px: f32,
    pub shadow: ShadowLevelKind,
    pub frame: FrameStyleKind,
    pub ratio: &'static str,
}

pub const STUDIO_PRESETS: &[StudioPresetSpec] = &[
    StudioPresetSpec {
        id: "clean_studio",
        label: "Clean Studio",
        bg_tab: BgTabKind::Image,
        wallpaper: "/wallpapers/wallpaper9.jpg",
        padding_pct: 59.0,
        roundness_px: 12.0,
        shadow: ShadowLevelKind::Medium,
        frame: FrameStyleKind::None,
        ratio: "Auto",
    },
    StudioPresetSpec {
        id: "warm_sunset",
        label: "Warm Sunset",
        bg_tab: BgTabKind::Image,
        wallpaper: "/wallpapers/wallpaper1.jpg",
        padding_pct: 48.0,
        roundness_px: 16.0,
        shadow: ShadowLevelKind::Strong,
        frame: FrameStyleKind::Window,
        ratio: "16:9",
    },
    StudioPresetSpec {
        id: "ocean_glass",
        label: "Ocean Glass",
        bg_tab: BgTabKind::Gradient,
        wallpaper: "linear-gradient(135deg, #3b82f6, #8b5cf6)",
        padding_pct: 42.0,
        roundness_px: 14.0,
        shadow: ShadowLevelKind::Medium,
        frame: FrameStyleKind::Browser,
        ratio: "16:9",
    },
    StudioPresetSpec {
        id: "minimal_frame",
        label: "Minimal Frame",
        bg_tab: BgTabKind::Color,
        wallpaper: "#18181b",
        padding_pct: 28.0,
        roundness_px: 8.0,
        shadow: ShadowLevelKind::Light,
        frame: FrameStyleKind::None,
        ratio: "16:10",
    },
    StudioPresetSpec {
        id: "social_vertical",
        label: "Social 9:16",
        bg_tab: BgTabKind::Gradient,
        wallpaper: "linear-gradient(135deg, #ec4899, #f97316)",
        padding_pct: 32.0,
        roundness_px: 16.0,
        shadow: ShadowLevelKind::Strong,
        frame: FrameStyleKind::Phone,
        ratio: "9:16",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputFocusTarget {
    ChatInput,
    MediaSearch,
    ProjectTitle,
    SettingsApiKey,
    SettingsModel,
    SettingsBaseUrl,
    SettingsTtsApiKey,
    SettingsTtsVoice,
    McpPortInput,
    PresetNameInput,
    TranscriptWordEdit,
}

pub struct EditorPilotState {
    pub doc: AxcutDocument,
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
    pub llm_provider_idx: usize,
    pub whisper_model_idx: usize,
    pub auto_transcribe_import: bool,
    pub timeline_sec: f64,
    pub playing: bool,
    pub dirty: bool,
    pub mute_recording: bool,
    pub selected_id: Option<String>,
    pub provider_id: String,
    pub model_id: String,
    pub allow_agent_edits: bool,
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
    pub aspect_ratio: String,
    pub help_popover_open: bool,
    pub timeline_zoom: f32,
    pub timeline_scroll_x: f32,
    pub waveform_peaks: Vec<f32>,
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
    pub cam_blur_intensity_pct: f32,
    pub cam_custom_bg: String,
    pub cam_crop_size: f32,
    pub cam_crop_pan_x: f32,
    pub cam_crop_pan_y: f32,
    pub onnx_ready: bool,
    pub output_gain_pct: f32,
    pub voice_enhance_enabled: bool,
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
    pub mcp_show_token: bool,
    pub style_presets: Vec<crate::presets_store::StylePresetEntry>,
    pub preset_inline_mode: crate::presets_store::PresetInlineMode,
    pub preset_name_draft: String,
    pub preset_expanded_id: Option<String>,
    pub chat_sessions: crate::chat_store::ChatSessionStore,
    pub chat_undo_batch_doc: Option<AxcutDocument>,
    pub available_llm_models: Vec<String>,
    pub export_running: bool,
    pub export_last_output_path: Option<PathBuf>,
    pub auto_focus_all: bool,
    pub rec_system_audio: bool,
    pub rec_mic: bool,
    pub rec_camera: bool,
    pub rec_editable_cursor: bool,
    pub rec_auto_zoom: bool,
    pub rec_hide_icons: bool,
    pub rec_sources: Vec<DisplaySourceOption>,
    pub rec_source_idx: usize,
    pub rec_source_filter: String,
    pub rec_countdown_sec: u8,
    pub rec_countdown_remaining: Option<u8>,
    pub rec_mic_level: f32,
    pub voiceover_recording: bool,
    pub notes_window_open: bool,
    pub shortcuts: crate::shortcuts_store::ShortcutMap,
    pub capturing_shortcut: Option<crate::shortcuts_store::ShortcutActionId>,
    pub recordings_dir_override: Option<PathBuf>,
    pub recordings_entries: Vec<crate::recordings_store::RecordingFolderEntry>,
    pub export_format: String,
    pub export_fps: u32,
    pub export_quality: String,
    pub project_path: Option<PathBuf>,
    pub default_export_out: Option<PathBuf>,
    pub export_status_text: Option<String>,
    pub hover_point: Option<(f32, f32)>,
    pub active_drag: Option<ActiveDrag>,
    pub window_maximized: bool,
    pub scene_dirty: bool,
    pub wallpaper_anim_sec: f64,
    pub inspector_scroll_y: f32,
    pub chat_scroll_y: f32,
    pub media_search_query: String,
    pub focused_input: Option<InputFocusTarget>,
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
    pub llm_base_url: String,
    pub settings_api_key_draft: String,
    pub settings_api_key_status: String,
    pub stt_language: String,
    pub stt_status: String,
    pub tts_voice: String,
    pub settings_tts_key_draft: String,
    pub settings_tts_key_status: String,
    pub migration_status: String,
    pub settings_dir: PathBuf,
    pub settings_status_line: String,
}

impl EditorPilotState {
    pub fn new(doc: AxcutDocument, theme: ThemeMode, locale: impl Into<String>) -> Self {
        let locale_str = locale.into();
        let locale_bundle = resolve_locale_bundle(None, &locale_str);
        Self::with_bundle(doc, theme, locale_bundle)
    }

    pub fn with_bundle(doc: AxcutDocument, theme: ThemeMode, locale_bundle: LocaleBundle) -> Self {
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
            "/wallpapers/wallpaper11.jpg".to_string()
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
            .map(|b| (b * 100.0).clamp(0.0, 100.0) as f32)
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
            .map(|s| {
                if s <= 0.05 {
                    ShadowLevelKind::None
                } else if s < 0.5 {
                    ShadowLevelKind::Light
                } else if s < 0.8 {
                    ShadowLevelKind::Medium
                } else {
                    ShadowLevelKind::Strong
                }
            })
            .unwrap_or(ShadowLevelKind::Medium);
        let frame_style = match legacy.and_then(|m| m.get("frame")).and_then(|v| v.as_str()) {
            Some("window") => FrameStyleKind::Window,
            Some("browser") => FrameStyleKind::Browser,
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
        let aspect_ratio = match legacy.and_then(|m| m.get("aspectRatio")).and_then(|v| v.as_str()) {
            Some("auto") | Some("Auto") | None => "Auto".to_string(),
            Some(other) => other.to_string(),
        };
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
            .unwrap_or(true);
        let cursor_theme = legacy
            .and_then(|m| m.get("cursorTheme"))
            .and_then(|v| v.as_str())
            .unwrap_or("default")
            .to_string();
        let cursor_3d = legacy
            .and_then(|m| m.get("cursorModel3d").or_else(|| m.get("cursor3d")))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let click_impact = legacy
            .and_then(|m| m.get("cursorClickImpact"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let cursor_motion_blur_pct = legacy
            .and_then(|m| m.get("cursorMotionBlur"))
            .and_then(|v| v.as_f64())
            .map(|b| (b * 100.0).clamp(0.0, 100.0) as f32)
            .unwrap_or(30.0);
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
            .unwrap_or(if cam_mask_shape == CamMaskShape::Square { 100.0 } else { 15.0 });
        let cam_size_pct = legacy
            .and_then(|m| m.get("webcamSizePreset"))
            .and_then(|v| v.as_f64())
            .map(|s| (s as f32).clamp(12.0, 50.0))
            .unwrap_or(24.0);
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
            .map(|s| {
                if s <= 0.05 {
                    ShadowLevelKind::None
                } else if s < 0.35 {
                    ShadowLevelKind::Light
                } else if s < 0.65 {
                    ShadowLevelKind::Medium
                } else {
                    ShadowLevelKind::Strong
                }
            })
            .unwrap_or(ShadowLevelKind::Medium);
        let cam_bg_mode = legacy
            .and_then(|m| m.get("webcamBackgroundMode"))
            .and_then(|v| v.as_str())
            .map(CamBackgroundMode::from_key)
            .unwrap_or(CamBackgroundMode::None);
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
        let (cam_crop_size, cam_crop_pan_x, cam_crop_pan_y) = legacy
            .and_then(|m| m.get("webcamCropRegion"))
            .and_then(|v| v.as_object())
            .and_then(|cr| {
                let s = (cr.get("width").and_then(|v| v.as_f64())? as f32)
                    .clamp(WEBCAM_MIN_CROP_SIZE, 1.0);
                let slack = (1.0 - s).max(0.0);
                if slack <= 0.0005 {
                    Some((s, 0.5, 0.5))
                } else {
                    let x = cr.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                    let y = cr.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                    Some((s, (x / slack).clamp(0.0, 1.0), (y / slack).clamp(0.0, 1.0)))
                }
            })
            .unwrap_or((1.0, 0.5, 0.5));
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
        let chat_sessions = crate::chat_store::ChatSessionStore::load(&settings_dir);
        let available_llm_models = crate::chat_store::curated_models_for_provider("google");

        Self {
            doc,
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
            llm_provider_idx: 0,
            whisper_model_idx: 1,
            auto_transcribe_import: true,
            timeline_sec: 0.0,
            playing: false,
            dirty: false,
            mute_recording,
            selected_id: None,
            provider_id: "google".into(),
            model_id: "gemini-3-flash-preview".into(),
            allow_agent_edits: true,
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
            aspect_ratio,
            help_popover_open: false,
            timeline_zoom: 1.0,
            timeline_scroll_x: 0.0,
            waveform_peaks: Vec::new(),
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
            cam_blur_intensity_pct,
            cam_custom_bg,
            cam_crop_size,
            cam_crop_pan_x,
            cam_crop_pan_y,
            onnx_ready,
            output_gain_pct: 100.0,
            voice_enhance_enabled: true,
            tts_provider_idx: 0,
            status_banner: None,
            cursor_visible,
            cursor_auto_hide,
            cursor_theme,
            cursor_size_pct: 100.0,
            cursor_smoothing: true,
            cursor_click_bounce: true,
            click_impact,
            cursor_3d,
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
            mcp_server_enabled: true,
            mcp_status: crate::mcp_runtime::McpRuntimeStatus::default(),
            mcp_port_draft: openscreen_core::secrets::DEFAULT_MCP_PORT.to_string(),
            mcp_show_token: false,
            style_presets,
            preset_inline_mode: crate::presets_store::PresetInlineMode::Idle,
            preset_name_draft: String::new(),
            preset_expanded_id: None,
            chat_sessions,
            chat_undo_batch_doc: None,
            available_llm_models,
            export_running: false,
            export_last_output_path: None,
            auto_focus_all: false,
            rec_system_audio: true,
            rec_mic: true,
            rec_camera: false,
            rec_editable_cursor: true,
            rec_auto_zoom: true,
            rec_hide_icons: false,
            rec_sources: vec![DisplaySourceOption {
                id: "0".into(),
                source_type: "display".into(),
                label: "Display 1 · 1920×1080".into(),
                width: 1920,
                height: 1080,
            }],
            rec_source_idx: 0,
            rec_source_filter: "display".into(),
            rec_countdown_sec: 0,
            rec_countdown_remaining: None,
            rec_mic_level: 0.0,
            voiceover_recording: false,
            notes_window_open: false,
            shortcuts: crate::shortcuts_store::ShortcutMap::default_bindings(),
            capturing_shortcut: None,
            recordings_dir_override: None,
            recordings_entries: Vec::new(),
            export_format: "mp4".into(),
            export_fps: 60,
            export_quality: "1080p".into(),
            project_path: None,
            default_export_out: None,
            export_status_text: None,
            hover_point: None,
            active_drag: None,
            window_maximized: false,
            scene_dirty: true,
            wallpaper_anim_sec: 0.0,
            inspector_scroll_y: 0.0,
            chat_scroll_y: 0.0,
            media_search_query: String::new(),
            focused_input: None,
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
            llm_base_url: String::new(),
            settings_api_key_draft: String::new(),
            settings_api_key_status: "Not set".into(),
            stt_language: "auto".into(),
            stt_status: "Not checked".into(),
            tts_voice: "Kore".into(),
            settings_tts_key_draft: String::new(),
            settings_tts_key_status: "Not set".into(),
            migration_status: "Ready".into(),
            settings_dir,
            settings_status_line: String::new(),
        }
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
        self.edit_clip_source_end_sec = end_src.clamp(self.edit_clip_source_start_sec + 0.2, asset_dur);
        self.edit_clip_orig_dur_sec = asset_dur;
        if let Some(crop) = &clip.crop_region {
            self.edit_clip_crop_x = (crop.x as f32).clamp(0.0, 0.9);
            self.edit_clip_crop_y = (crop.y as f32).clamp(0.0, 0.9);
            self.edit_clip_crop_w = (crop.width as f32).clamp(0.1, 1.0 - self.edit_clip_crop_x);
            self.edit_clip_crop_h = (crop.height as f32).clamp(0.1, 1.0 - self.edit_clip_crop_y);
        } else {
            self.edit_clip_crop_x = 0.0;
            self.edit_clip_crop_y = 0.0;
            self.edit_clip_crop_w = 1.0;
            self.edit_clip_crop_h = 1.0;
        }
        self.edit_clip_rotation_deg = match clip.rotation.unwrap_or(0) % 360 {
            90 => 90,
            180 => 180,
            270 => 270,
            _ => 0,
        };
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
        self.dialog = ActiveDialog::EditClip;
        self.app_menu_open = false;
        self.presets_menu_open = false;
    }

    pub fn hydrate_settings(
        &mut self,
        config_dir: PathBuf,
        vault: &dyn openscreen_core::secrets::SecretStore,
    ) {
        self.settings_dir = config_dir.clone();
        let loaded = crate::settings_store::load_persisted_settings(&config_dir);
        let canonical = crate::settings_store::normalize_llm_provider_id(&loaded.llm_config.provider);
        self.provider_id = canonical.to_string();
        self.llm_provider_idx = crate::settings_store::LLM_PROVIDER_SPECS
            .iter()
            .position(|(id, _)| *id == canonical)
            .unwrap_or(0);
        self.model_id = if loaded.llm_config.model.trim().is_empty() {
            openscreen_core::ai::get_provider_definition(canonical)
                .map(|d| d.default_model.to_string())
                .unwrap_or_else(|| "gemini-3-flash-preview".to_string())
        } else {
            loaded.llm_config.model.clone()
        };
        self.llm_base_url = loaded.llm_config.base_url.clone().unwrap_or_default();
        self.allow_agent_edits = loaded
            .llm_config
            .allow_agent_edits
            .unwrap_or(loaded.mcp_settings.allow_edits);

        self.whisper_model_idx = WHISPER_MODELS
            .iter()
            .position(|m| m.eq_ignore_ascii_case(&loaded.tts_audio_config.whisper_model))
            .unwrap_or(1);
        self.stt_language = loaded.tts_audio_config.stt_language.clone();
        self.auto_transcribe_import = loaded.tts_audio_config.auto_transcribe_import;
        self.voice_enhance_enabled = loaded.tts_audio_config.voice_enhance_enabled;
        self.mute_recording = loaded.tts_audio_config.mute_recording;
        self.tts_provider_idx = crate::settings_store::TTS_PROVIDER_SPECS
            .iter()
            .position(|(id, _, _, _)| *id == loaded.tts_audio_config.tts_provider)
            .unwrap_or(0);
        self.tts_voice = if loaded.tts_audio_config.tts_voice.trim().is_empty() {
            crate::settings_store::TTS_PROVIDER_SPECS[self.tts_provider_idx]
                .2
                .to_string()
        } else {
            loaded.tts_audio_config.tts_voice.clone()
        };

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
        self.chat_sessions = crate::chat_store::ChatSessionStore::load(&config_dir);
        if !self.chat_sessions.active_session().messages.is_empty() {
            self.chat_history = self.chat_sessions.active_session().messages.clone();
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
        self.available_llm_models =
            crate::chat_store::curated_models_for_provider(&self.provider_id);
        self.shortcuts = crate::shortcuts_store::ShortcutMap::load(&config_dir);
        self.recordings_dir_override = loaded
            .recordings_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        self.rec_countdown_sec = if loaded.rec_countdown_sec >= 3 { 3 } else { 0 };
        self.refresh_credential_statuses(vault);
    }

    pub fn effective_recordings_dir(&self) -> PathBuf {
        self.recordings_dir_override
            .clone()
            .unwrap_or_else(|| crate::recordings_store::default_recordings_dir(&self.settings_dir))
    }

    pub fn refresh_recordings_entries(&mut self) {
        let dir = self.effective_recordings_dir();
        self.recordings_entries = crate::recordings_store::scan_recordings_dir(&dir);
    }

    pub fn refresh_credential_statuses(&mut self, vault: &dyn openscreen_core::secrets::SecretStore) {
        let env_keys = openscreen_core::ai::get_provider_definition(&self.provider_id)
            .map(|d| d.env_keys)
            .unwrap_or(&[]);
        self.settings_api_key_status = match openscreen_core::secrets::resolve_provider_api_key(
            vault,
            &self.provider_id,
            env_keys,
        ) {
            Ok((sec, src)) => crate::settings_store::format_credential_status(&sec, src),
            Err(_) => "Vault error".into(),
        };

        let (tts_id, _, _, is_local) = crate::settings_store::TTS_PROVIDER_SPECS
            [self.tts_provider_idx % crate::settings_store::TTS_PROVIDER_SPECS.len()];
        self.settings_tts_key_status = if is_local {
            crate::settings_store::probe_local_tts_runtime(tts_id).1
        } else {
            match crate::settings_store::resolve_tts_api_key(vault, tts_id) {
                Ok((sec, src)) => crate::settings_store::format_credential_status(&sec, src),
                Err(_) => "Vault error".into(),
            }
        };
    }

    pub fn to_persisted_settings(&self) -> crate::settings_store::PersistedNativeSettings {
        let (tts_id, _, _, _) = crate::settings_store::TTS_PROVIDER_SPECS
            [self.tts_provider_idx % crate::settings_store::TTS_PROVIDER_SPECS.len()];
        crate::settings_store::PersistedNativeSettings {
            llm_config: openscreen_core::secrets::LlmConfig {
                provider: self.provider_id.clone(),
                model: self.model_id.clone(),
                base_url: (!self.llm_base_url.trim().is_empty())
                    .then(|| self.llm_base_url.trim().to_string()),
                reasoning_effort: None,
                allow_agent_edits: Some(self.allow_agent_edits),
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
                whisper_model: WHISPER_MODELS[self.whisper_model_idx % WHISPER_MODELS.len()]
                    .to_string(),
                stt_language: self.stt_language.clone(),
                auto_transcribe_import: self.auto_transcribe_import,
                voice_enhance_enabled: self.voice_enhance_enabled,
                mute_recording: self.mute_recording,
            },
            recordings_dir: self
                .recordings_dir_override
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            rec_countdown_sec: self.rec_countdown_sec,
        }
    }

    fn apply_llm_provider_selection(&mut self, idx: usize) {
        let specs = crate::settings_store::LLM_PROVIDER_SPECS;
        self.llm_provider_idx = idx % specs.len();
        let (canonical, _) = specs[self.llm_provider_idx];
        self.provider_id = canonical.to_string();
        if canonical == "openai-compatible" {
            if self.llm_base_url.trim().is_empty() {
                self.llm_base_url = "http://127.0.0.1:11434/v1".into();
            }
            if self.model_id.trim().is_empty() || !self.model_id.contains(':') {
                self.model_id = "qwen2.5:7b".into();
            }
        } else if let Some(def) = openscreen_core::ai::get_provider_definition(canonical) {
            self.model_id = def.default_model.to_string();
            self.llm_base_url.clear();
        }
        self.available_llm_models = crate::chat_store::curated_models_for_provider(canonical);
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
        self.bg_tab = if self.wallpaper_value.starts_with("linear-gradient(") {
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
        self.cursor_size_pct = a.cursor_size.clamp(60.0, 180.0);
        self.cursor_smoothing = a.cursor_smooth;
        self.cursor_3d = a.cursor_3d;
        self.cursor_click_bounce = a.click_bounce;
        self.click_impact = a.click_impact;

        remove_legacy_editor_field(&mut self.doc, "wallpaperGradient");
        set_legacy_editor_field(&mut self.doc, "wallpaper", serde_json::json!(self.wallpaper_value));
        set_legacy_editor_field(
            &mut self.doc,
            "backgroundBlur",
            serde_json::json!((self.bg_blur_pct / 100.0) as f64),
        );
        set_legacy_editor_field(&mut self.doc, "aspectRatio", serde_json::json!(self.aspect_ratio));
        set_legacy_editor_field(&mut self.doc, "padding", serde_json::json!(self.padding_pct as f64));
        set_legacy_editor_field(&mut self.doc, "borderRadius", serde_json::json!(self.roundness_px as f64));
        set_legacy_editor_field(&mut self.doc, "cursorModel3d", serde_json::json!(self.cursor_3d));
        set_legacy_editor_field(&mut self.doc, "cursorClickImpact", serde_json::json!(self.click_impact));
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
        let (rw, rh) = self.reference_video_dims();
        let src_aspect = (rw as f32) / (rh.max(1) as f32);
        let fit = 1.0 - (self.padding_pct.clamp(0.0, 100.0) / 100.0) * 0.4;
        let elong = src_aspect.max(1.0 / src_aspect);
        let framed = fit * elong + (1.0 - fit);
        if src_aspect >= 1.0 {
            framed
        } else {
            1.0 / framed
        }
    }

    pub fn auto_dims_label(&self) -> String {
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

    pub fn original_format_info(&self) -> Option<(String, String)> {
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

    pub fn friendly_selection_label(&self, sel_id: &str) -> String {
        if let Some(z) = self.doc.zoom_ranges.iter().find(|z| z.id == sel_id) {
            return format!(
                "{} · {} – {}",
                self.tr("settings.zoom.level", "Zoom level"),
                format_timecode(z.start_ms / 1000.0),
                format_timecode(z.end_ms / 1000.0)
            );
        }
        if let Some(c) = self.doc.timeline.clips.iter().find(|c| c.id == sel_id) {
            return format!(
                "Clip · {} – {}",
                format_timecode(c.timeline_start_sec),
                format_timecode(c.timeline_end_sec)
            );
        }
        if let Some(a) = self.doc.annotations.iter().find(|a| a.id == sel_id) {
            return format!(
                "Annotation · {} – {}",
                format_timecode(a.start_ms / 1000.0),
                format_timecode(a.end_ms / 1000.0)
            );
        }
        if let Some(t) = self.doc.timeline.trim_ranges.iter().find(|t| t.id == sel_id) {
            return format!(
                "Trim · {} – {}",
                format_timecode(t.start_sec),
                format_timecode(t.end_sec)
            );
        }
        if let Some(idx) = sel_id.strip_prefix("speed_").and_then(|s| s.parse::<usize>().ok()) {
            if let Some(sp) = self.doc.timeline.speed_ranges.get(idx) {
                return format!(
                    "Speed · {} – {}",
                    format_timecode(sp.start_sec),
                    format_timecode(sp.end_sec)
                );
            }
        }
        sel_id.to_string()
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

    pub fn tr_audio_hint(&self) -> String {
        let raw = self.tr_bi(
            "timeline.hints.pressAudio",
            "Press {{audioKey}} to add audio, {{voiceoverKey}} to record a voiceover",
            "Appuyez sur {{audioKey}} pour ajouter de l'audio, {{voiceoverKey}} pour enregistrer une voix off",
        );
        raw.replace("{{audioKey}}", "M")
            .replace("{{voiceoverKey}}", "V")
    }

    pub fn tokens(&self) -> ThemeTokens {
        ThemeTokens::for_mode(self.theme)
    }

    pub fn audio_plan(&self) -> AudioMixerPlan {
        resolve_audio_mix(&self.doc, self.timeline_sec, self.mute_recording)
    }

    pub fn apply_command(&mut self, cmd: DocumentCommand) -> Result<CommandOutcome> {
        let out = self.history.apply(&mut self.doc, cmd)?;
        self.dirty = true;
        self.scene_dirty = true;
        Ok(out)
    }

    pub fn undo(&mut self) -> Option<String> {
        let res = self.history.undo(&mut self.doc);
        if res.is_some() {
            self.dirty = true;
            self.scene_dirty = true;
        }
        res
    }

    pub fn redo(&mut self) -> Option<String> {
        let res = self.history.redo(&mut self.doc);
        if res.is_some() {
            self.dirty = true;
            self.scene_dirty = true;
        }
        res
    }

    /// Execute one chat/agent turn over any [`AgentTransport`] (`HttpsSseTransport` or mock),
    /// updating `doc`, `chat_history`, and `chat_messages`.
    pub fn trigger_chat_turn(
        &mut self,
        prompt: &str,
        transport: &mut dyn AgentTransport,
    ) -> Result<String> {
        self.chat_messages.push(format!("User: {prompt}"));
        let cfg = AgentLoopConfig {
            provider_id: self.provider_id.clone(),
            model: self.model_id.clone(),
            allow_agent_edits: self.allow_agent_edits,
            reasoning_effort: None,
            max_turns: 8,
        };
        let res = run_agent_loop(&self.doc, &self.chat_history, prompt, &cfg, transport)?;
        if res.mutated {
            self.doc = res.after;
            self.dirty = true;
            self.scene_dirty = true;
        }
        self.chat_history = res.final_history;
        let reply = res.answer;
        self.chat_messages.push(format!("Assistant: {reply}"));
        Ok(reply)
    }

    /// Persist all native camera layout, framing, anchor, shape, and ONNX background fields back to
    /// `doc.legacy_editor` and flag `dirty` + `scene_dirty` for immediate GPU compositor sync.
    pub fn sync_camera_to_doc(&mut self) {
        let shadow_val = match self.cam_shadow_level {
            ShadowLevelKind::None => 0.0,
            ShadowLevelKind::Light => 0.25,
            ShadowLevelKind::Medium => 0.5,
            ShadowLevelKind::Strong => 0.85,
        };
        let shape_str = match self.cam_mask_shape {
            CamMaskShape::Square => "square",
            CamMaskShape::Rectangle => "rectangle",
        };
        let [cx, cy, cw, ch] = webcam_crop_region_from_framing(
            self.cam_crop_size,
            self.cam_crop_pan_x,
            self.cam_crop_pan_y,
        );
        set_legacy_editor_field(
            &mut self.doc,
            "webcamLayoutPreset",
            serde_json::json!(self.cam_layout_preset.as_str()),
        );
        set_legacy_editor_field(
            &mut self.doc,
            "showWebcam",
            serde_json::json!(self.cam_layout_preset != CamLayoutPreset::NoWebcam),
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
            "cameraBackgroundImage",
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
        let quality = match self.export_quality.as_str() {
            "720p" => ExportQuality::Balanced,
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

    /// Transcribe an audio/WAV file via [`SttTransport`] (`TcpWhisperTransport`) and align with VAD.
    pub fn transcribe_via_stt(
        &self,
        wav_path: PathBuf,
        wav_bytes: &[u8],
        language: Option<&str>,
        transport: &dyn SttTransport,
    ) -> Result<SttTranscribeResponse> {
        let fname = wav_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("audio.wav");
        let raw = transport.infer(
            wav_bytes,
            fname,
            language,
            self.doc.project.vocabulary.as_deref(),
        )?;
        Ok(normalize_whisper_inference(
            wav_path,
            parse_backend(None),
            raw,
            None,
            self.doc.assets.first().and_then(|a| a.duration_sec),
            SttTiming::default(),
        ))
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

impl EditorPilotState {
    pub fn apply_panel_action(&mut self, action: InspectorControlAction) {
        match action {
            InspectorControlAction::None => {}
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
                self.bg_blur_pct = v.clamp(0.0, 100.0);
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
            InspectorControlAction::SetFrameStyle(s) => {
                self.frame_style = s;
                let str_val = match s {
                    FrameStyleKind::None => "none",
                    FrameStyleKind::Window => "window",
                    FrameStyleKind::Browser => "browser",
                    FrameStyleKind::Laptop => "laptop",
                    FrameStyleKind::Phone => "phone",
                };
                set_legacy_editor_field(&mut self.doc, "frame", serde_json::json!(str_val));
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
                let intensity = match s {
                    ShadowLevelKind::None => 0.0,
                    ShadowLevelKind::Light => 0.35,
                    ShadowLevelKind::Medium => 0.65,
                    ShadowLevelKind::Strong => 0.95,
                };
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
                    self.cam_mask_shape = shape;
                    self.cam_roundness_pct = match shape {
                        CamMaskShape::Square => 100.0,
                        CamMaskShape::Rectangle => 15.0,
                    };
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
                self.sync_camera_to_doc();
            }
            InspectorControlAction::SetCamBgMode(mode) => {
                self.cam_bg_mode = mode;
                self.onnx_ready = crate::settings_store::onnx_segmentation_ready();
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
            InspectorControlAction::ResetCamFraming => {
                self.cam_crop_size = 1.0;
                self.cam_crop_pan_x = 0.5;
                self.cam_crop_pan_y = 0.5;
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
                let db = ((self.output_gain_pct - 100.0) / 100.0) * 12.0;
                set_legacy_editor_field(&mut self.doc, "outputGainDb", serde_json::json!(db));
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ToggleVoiceEnhance => {
                self.voice_enhance_enabled = !self.voice_enhance_enabled;
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::CycleTtsProvider => {
                let next = (self.tts_provider_idx + 1) % crate::settings_store::TTS_PROVIDER_SPECS.len();
                self.tts_provider_idx = next;
                let (id, _, default_voice, _) = crate::settings_store::TTS_PROVIDER_SPECS[next];
                self.tts_voice = default_voice.to_string();
                set_legacy_editor_field(&mut self.doc, "ttsProvider", serde_json::json!(id));
            }
            InspectorControlAction::SelectTtsProvider(idx) => {
                let next = idx % crate::settings_store::TTS_PROVIDER_SPECS.len();
                self.tts_provider_idx = next;
                let (id, _, default_voice, _) = crate::settings_store::TTS_PROVIDER_SPECS[next];
                self.tts_voice = default_voice.to_string();
                set_legacy_editor_field(&mut self.doc, "ttsProvider", serde_json::json!(id));
            }
            InspectorControlAction::GenerateVoiceover => {
                let provider = TTS_PROVIDERS[self.tts_provider_idx];
                let idx = self.doc.audio_tracks.len() + 1;
                let total_dur = edited_timeline_duration_sec(&self.doc).max(3.5);
                let start_sec = self.timeline_sec.clamp(0.0, (total_dur - 1.0).max(0.0));
                let end_sec = (start_sec + 3.0).min(total_dur).max(start_sec + 0.8);
                let track_id = format!("voiceover_{idx}");
                self.doc.audio_tracks.push(AxcutAudioTrack {
                    id: track_id.clone(),
                    track_id: Some("voiceover".into()),
                    start_ms: start_sec * 1000.0,
                    end_ms: end_sec * 1000.0,
                    clip_id: None,
                    source_start_sec: Some(0.0),
                    source_end_sec: Some(end_sec - start_sec),
                    asset_id: format!("tts_asset_{idx}"),
                    kind: AudioTrackKind::Voiceover,
                    duration_sec: end_sec - start_sec,
                    offset_ms: 0,
                    gain_db: 0.0,
                    loop_enabled: false,
                    fade_in_ms: 40,
                    fade_out_ms: 60,
                    end_overflow_ms: None,
                    muted: false,
                    label: format!("{provider} voiceover"),
                    origin: RegionOrigin::Agent,
                });
                self.selected_id = Some(track_id);
                self.dirty = true;
                self.scene_dirty = true;
                self.status_banner = Some(format!("Generated {provider} voiceover"));
            }
            InspectorControlAction::ResetAudio => {
                self.output_gain_pct = 100.0;
                self.mute_recording = false;
                self.voice_enhance_enabled = false;
                set_legacy_editor_field(&mut self.doc, "recordingMuted", serde_json::json!(false));
                set_legacy_editor_field(&mut self.doc, "outputGainDb", serde_json::json!(0.0));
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
                self.cursor_size_pct = v.clamp(60.0, 180.0);
                set_legacy_editor_field(
                    &mut self.doc,
                    "cursorSize",
                    serde_json::json!((self.cursor_size_pct / 50.0) as f64),
                );
                self.dirty = true;
                self.scene_dirty = true;
            }
            InspectorControlAction::ResetCursorSize => {
                self.cursor_size_pct = 100.0;
                set_legacy_editor_field(&mut self.doc, "cursorSize", serde_json::json!(2.0));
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
                    serde_json::json!(if self.cursor_click_bounce { 0.35 } else { 0.0 }),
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
                self.transcript_subtab = tab;
                self.inspector_scroll_y = 0.0;
            }
            InspectorControlAction::ToggleCaptions => {
                self.caption_settings.enabled = !self.caption_settings.enabled;
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::CycleCaptionStyle => {
                self.caption_style_idx = (self.caption_style_idx + 1) % CAPTION_STYLES.len();
                let name = openscreen_core::captions::CAPTION_STYLE_NAMES[self.caption_style_idx];
                openscreen_core::captions::apply_named_caption_style(&mut self.caption_settings, name);
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::SelectCaptionStyle(idx) => {
                self.caption_style_idx = idx % CAPTION_STYLES.len();
                let name = openscreen_core::captions::CAPTION_STYLE_NAMES[self.caption_style_idx];
                openscreen_core::captions::apply_named_caption_style(&mut self.caption_settings, name);
                self.sync_caption_settings_to_doc();
            }
            InspectorControlAction::CycleCaptionLanguage => {
                let translations = openscreen_core::captions::read_caption_translations(&self.doc);
                let mut langs: Vec<Option<String>> = vec![None];
                for code in translations.keys() {
                    langs.push(Some(code.clone()));
                }
                let cur = self.caption_settings.language.as_deref();
                let pos = langs
                    .iter()
                    .position(|l| l.as_deref() == cur)
                    .unwrap_or(0);
                self.caption_settings.language = langs[(pos + 1) % langs.len()].clone();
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
            InspectorControlAction::CycleCaptionTargetLang => {
                const TARGETS: &[&str] = &["fr", "en", "es", "de", "it", "pt", "ja", "ko", "zh"];
                let pos = TARGETS
                    .iter()
                    .position(|c| *c == self.caption_target_lang)
                    .unwrap_or(0);
                self.caption_target_lang = TARGETS[(pos + 1) % TARGETS.len()].to_string();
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
            InspectorControlAction::SeekTranscriptWord(sec) => {
                let max_t = edited_timeline_duration_sec(&self.doc).max(1.0);
                self.timeline_sec = sec.clamp(0.0, max_t);
            }
            InspectorControlAction::SelectTranscriptWord(word_id, sec) => {
                let max_t = edited_timeline_duration_sec(&self.doc).max(1.0);
                self.timeline_sec = sec.clamp(0.0, max_t);
                let lane = self.caption_settings.caption_lane.clone();
                let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
                if let Some(w) = words.iter().find(|item| item.word_id == word_id) {
                    self.transcript_word_edit_draft = w.text.clone();
                }
                self.selected_transcript_word_id = Some(word_id);
            }
            InspectorControlAction::ToggleTrimSelectedWord => {
                if let Some(wid) = self.selected_transcript_word_id.clone() {
                    let lane = self.caption_settings.caption_lane.clone();
                    let words = crate::transcript_ops::build_transcript_words(&self.doc, &lane);
                    if let Some(item) = words.into_iter().find(|w| w.word_id == wid) {
                        let prev = self.doc.clone();
                        if crate::transcript_ops::toggle_trim_for_word(&mut self.doc, &item) {
                            self.history.push_snapshot("Toggle transcript trim", prev);
                            self.dirty = true;
                            self.scene_dirty = true;
                        }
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
            InspectorControlAction::InsertSynthWord => {
                let asset_id = self
                    .doc
                    .timeline
                    .clips
                    .first()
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
                    if let Some(z) = self.doc.zoom_ranges.iter_mut().find(|z| z.id == sel) {
                        z.depth = depth;
                        z.custom_scale = None;
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetZoom3dCamera(mode) => {
                if let Some(sel) = self.selected_id.clone() {
                    if let Some(z) = self.doc.zoom_ranges.iter_mut().find(|z| z.id == sel) {
                        z.rotation_preset = match mode {
                            "orbit" => Some(Rotation3DPreset::Orbit),
                            "left" => Some(Rotation3DPreset::Left),
                            "right" => Some(Rotation3DPreset::Right),
                            _ => None,
                        };
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetZoomFocusMode(mode) => {
                if let Some(sel) = self.selected_id.clone() {
                    if let Some(z) = self.doc.zoom_ranges.iter_mut().find(|z| z.id == sel) {
                        z.focus_mode = Some(if mode == "auto" {
                            ZoomFocusMode::Auto
                        } else {
                            ZoomFocusMode::Manual
                        });
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetZoomHideCursor(hide) => {
                if let Some(sel) = self.selected_id.clone() {
                    if let Some(z) = self.doc.zoom_ranges.iter_mut().find(|z| z.id == sel) {
                        z.hide_cursor = Some(hide);
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::ResetZoomFocus => {
                if let Some(sel) = self.selected_id.clone() {
                    if let Some(z) = self.doc.zoom_ranges.iter_mut().find(|z| z.id == sel) {
                        z.focus.cx = 0.5;
                        z.focus.cy = 0.5;
                        self.dirty = true;
                        self.scene_dirty = true;
                    }
                }
            }
            InspectorControlAction::SetSpeedMultiplier(mult) => {
                if let Some(sel) = self.selected_id.clone() {
                    if let Some(idx) = sel.strip_prefix("speed_").and_then(|s| s.parse::<usize>().ok()) {
                        if let Some(sp) = self.doc.timeline.speed_ranges.get_mut(idx) {
                            sp.reason = format!("{mult:.2}×");
                            self.dirty = true;
                            self.scene_dirty = true;
                        }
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
                if let Some(sel) = self.selected_id.take() {
                    self.doc.zoom_ranges.retain(|z| z.id != sel);
                    self.doc.annotations.retain(|a| a.id != sel);
                    if let Some(idx) = sel.strip_prefix("speed_").and_then(|s| s.parse::<usize>().ok()) {
                        if idx < self.doc.timeline.speed_ranges.len() {
                            self.doc.timeline.speed_ranges.remove(idx);
                        }
                    }
                    self.doc.timeline.trim_ranges.retain(|t| t.id != sel);
                    self.doc.audio_tracks.retain(|a| a.id != sel);
                    self.dirty = true;
                    self.scene_dirty = true;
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
            InspectorControlAction::RecToggleHideIcons => {
                self.rec_hide_icons = !self.rec_hide_icons;
            }
            InspectorControlAction::DialogSelectFormat(fmt) => {
                self.export_format = fmt.to_string();
            }
            InspectorControlAction::DialogSelectFps(fps) => {
                self.export_fps = fps;
            }
            InspectorControlAction::DialogSelectQuality(q) => {
                self.export_quality = q.to_string();
            }
            InspectorControlAction::DialogConfirmExport => {
                let out_path = PathBuf::from(format!("openscreen-export.{}", self.export_format));
                let _ = self.build_current_export_plan(out_path);
                self.status_banner = Some(format!(
                    "Export plan ready: {} · {} · {} fps",
                    self.export_format.to_ascii_uppercase(),
                    self.export_quality,
                    self.export_fps
                ));
                self.dialog = ActiveDialog::None;
            }
            InspectorControlAction::DialogCancel => {
                self.dialog = ActiveDialog::None;
            }
            InspectorControlAction::DialogSettingsTab(tab) => {
                self.settings_tab = tab;
            }
            InspectorControlAction::DialogToggleAgentEdits => {
                self.allow_agent_edits = !self.allow_agent_edits;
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
                set_legacy_editor_field(&mut self.doc, "wallpaper", serde_json::json!(preset.wallpaper));
                set_legacy_editor_field(&mut self.doc, "padding", serde_json::json!(preset.padding_pct as f64));
                set_legacy_editor_field(&mut self.doc, "borderRadius", serde_json::json!(preset.roundness_px as f64));
                set_legacy_editor_field(&mut self.doc, "aspectRatio", serde_json::json!(preset.ratio));
                self.presets_menu_open = false;
                self.dirty = true;
                self.scene_dirty = true;
                self.status_banner = Some(format!("Preset applied: {}", preset.label));
            }
            InspectorControlAction::CycleLlmProvider => {
                self.apply_llm_provider_selection(self.llm_provider_idx + 1);
            }
            InspectorControlAction::SelectLlmProvider(idx) => {
                self.apply_llm_provider_selection(idx);
            }
            InspectorControlAction::CycleWhisperModel => {
                self.whisper_model_idx = (self.whisper_model_idx + 1) % WHISPER_MODELS.len();
            }
            InspectorControlAction::ToggleAutoTranscribe => {
                self.auto_transcribe_import = !self.auto_transcribe_import;
            }
            InspectorControlAction::SelectSttLanguage(lang) => {
                self.stt_language = lang.to_string();
            }
            InspectorControlAction::ProbeSttRuntime => {
                let st = crate::settings_store::probe_stt_runtime(&self.settings_dir.join("models"));
                self.stt_status = st.summary.clone();
                self.settings_status_line = st.summary;
            }
            InspectorControlAction::TranscribeActiveClip => {
                let st = crate::settings_store::probe_stt_runtime(&self.settings_dir.join("models"));
                self.stt_status = st.summary.clone();
                self.settings_status_line = st.summary;
            }
            InspectorControlAction::FocusSettingsField(target) => {
                self.focused_input = Some(target);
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
                self.shortcuts.reset_defaults();
                if let Err(err) = self.shortcuts.save(&self.settings_dir) {
                    eprintln!("[ui_model] shortcuts save failed: {err:#}");
                }
                self.capturing_shortcut = None;
                self.status_banner = Some("Shortcuts reset to defaults".into());
            }
            InspectorControlAction::ShortcutBeginCapture(act) => {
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
            InspectorControlAction::RecCycleSource => {
                let matching: Vec<usize> = self
                    .rec_sources
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.source_type == self.rec_source_filter)
                    .map(|(i, _)| i)
                    .collect();
                let pool = if matching.is_empty() {
                    (0..self.rec_sources.len()).collect::<Vec<_>>()
                } else {
                    matching
                };
                if !pool.is_empty() {
                    let pos = pool
                        .iter()
                        .position(|&i| i == self.rec_source_idx)
                        .map(|p| (p + 1) % pool.len())
                        .unwrap_or(0);
                    self.rec_source_idx = pool[pos];
                }
            }
            InspectorControlAction::RecToggleCountdown => {
                self.rec_countdown_sec = if self.rec_countdown_sec == 0 { 3 } else { 0 };
            }
            InspectorControlAction::ToggleNotesWindow => {
                self.notes_window_open = !self.notes_window_open;
            }
            InspectorControlAction::UploadCustomCamBg
            | InspectorControlAction::RecordVoiceoverToggle
            | InspectorControlAction::RecChangeFolder
            | InspectorControlAction::RecResetFolder
            | InspectorControlAction::RecOpenFolder
            | InspectorControlAction::ManageRecRefresh
            | InspectorControlAction::ManageRecOpen(_)
            | InspectorControlAction::ManageRecReveal(_)
            | InspectorControlAction::ManageRecDelete(_) => {}
            InspectorControlAction::OpenSettingsFromChat => {
                self.dialog = ActiveDialog::Settings;
            }
            InspectorControlAction::ChatNewConversation => {
                let rec_title = self.chat_sessions.create_session().title.clone();
                let _ = self.chat_sessions.save(&self.settings_dir);
                self.chat_history.clear();
                self.chat_messages = vec![format!(
                    "[{rec_title}] {}",
                    self.tr_bi(
                        "editor.chat.welcome",
                        "Ask AI Editor to add zooms, cut pauses, or polish captions.",
                        "Demandez à l'éditeur IA d'ajouter des zooms ou de couper les silences.",
                    )
                )];
            }
            InspectorControlAction::ChatSelectSession(id) => {
                if self.chat_sessions.select_session(&id) {
                    let _ = self.chat_sessions.save(&self.settings_dir);
                    self.chat_history = self.chat_sessions.active_session().messages.clone();
                    self.chat_messages = if self.chat_history.is_empty() {
                        vec![self
                            .tr_bi(
                                "editor.chat.welcome",
                                "Ask AI Editor to add zooms, cut pauses, or polish captions.",
                                "Demandez à l'éditeur IA d'ajouter des zooms ou de couper les silences.",
                            )
                            .to_string()]
                    } else {
                        self.chat_history
                            .iter()
                            .map(|m| {
                                let p = match m.role {
                                    openscreen_core::ai::ChatRole::User => "User: ",
                                    openscreen_core::ai::ChatRole::Assistant => "Assistant: ",
                                    openscreen_core::ai::ChatRole::Tool => "Tool: ",
                                    openscreen_core::ai::ChatRole::System => "System: ",
                                };
                                format!("{p}{}", m.content)
                            })
                            .collect()
                    };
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
                    self.dirty = true;
                    self.scene_dirty = true;
                    self.status_banner = Some("Reverted last AI edit batch".into());
                }
            }
            InspectorControlAction::ChatSummarize => {
                self.chat_sessions.active_session_mut().messages = self.chat_history.clone();
                let (reduced, before, after) = self.chat_sessions.compact_active_session();
                self.chat_history = self.chat_sessions.active_session().messages.clone();
                let _ = self.chat_sessions.save(&self.settings_dir);
                if reduced {
                    self.chat_messages.push(format!(
                        "Assistant: Context compacted (~{before} -> ~{after} tok)."
                    ));
                    self.status_banner = Some(format!("Compacted ~{before} -> ~{after} tokens"));
                } else {
                    self.status_banner = Some(format!("Context ready (~{before} tokens)"));
                }
            }
            InspectorControlAction::RefreshLlmModels => {
                self.status_banner = Some("Refreshing model list...".into());
            }
            InspectorControlAction::SelectLlmModel(model) => {
                self.model_id = model;
            }
            InspectorControlAction::ApplyStylePresetById(id) => {
                if let Some(entry) = self.style_presets.iter().find(|p| p.id == id).cloned() {
                    self.apply_style_preset_entry(&entry);
                }
            }
            InspectorControlAction::PresetStartCreate => {
                self.preset_inline_mode = crate::presets_store::PresetInlineMode::Create;
                self.preset_name_draft.clear();
                self.focused_input = Some(InputFocusTarget::PresetNameInput);
            }
            InspectorControlAction::PresetCancelInline => {
                self.preset_inline_mode = crate::presets_store::PresetInlineMode::Idle;
                self.preset_name_draft.clear();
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
                let app = crate::presets_store::StylePresetAppearance::from_state(self);
                match store.create(&self.preset_name_draft, app) {
                    Ok(created) => {
                        self.style_presets = store.list();
                        self.preset_inline_mode = crate::presets_store::PresetInlineMode::Idle;
                        self.preset_name_draft.clear();
                        self.focused_input = None;
                        self.status_banner = Some(format!("Preset saved: {}", created.name));
                    }
                    Err(err) => {
                        self.status_banner = Some(format!("{err}"));
                    }
                }
            }
            InspectorControlAction::PresetStartRename(id) => {
                if let Some(entry) = self.style_presets.iter().find(|p| p.id == id) {
                    self.preset_name_draft = entry.name.clone();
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
                            self.focused_input = None;
                            self.status_banner = Some(format!("Renamed preset: {}", renamed.name));
                        }
                        Err(err) => self.status_banner = Some(format!("{err}")),
                    }
                }
            }
            InspectorControlAction::PresetUpdate(id) => {
                let store = crate::presets_store::StylePresetStore::new(&self.settings_dir);
                let app = crate::presets_store::StylePresetAppearance::from_state(self);
                if let Err(err) = store.update(&id, app) {
                    self.status_banner = Some(format!("{err}"));
                } else {
                    self.style_presets = store.list();
                    self.status_banner = Some("Preset updated from current composition".into());
                }
            }
            InspectorControlAction::PresetDelete(id) => {
                let store = crate::presets_store::StylePresetStore::new(&self.settings_dir);
                if let Err(err) = store.delete(&id) {
                    self.status_banner = Some(format!("{err}"));
                } else {
                    self.style_presets = store.list();
                    self.preset_expanded_id = None;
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
            InspectorControlAction::SaveLlmApiKey
            | InspectorControlAction::ClearLlmApiKey
            | InspectorControlAction::TestLlmConnection
            | InspectorControlAction::SaveTtsApiKey
            | InspectorControlAction::ClearTtsApiKey
            | InspectorControlAction::TestTtsVoice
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
            }
            InspectorControlAction::EditClipSetEnd(sec) => {
                let min_end = (self.edit_clip_source_start_sec + 0.2).min(self.edit_clip_orig_dur_sec);
                self.edit_clip_source_end_sec = sec.clamp(min_end, self.edit_clip_orig_dur_sec.max(min_end));
            }
            InspectorControlAction::EditClipSetCropX(v) => {
                let x = v.clamp(0.0, 0.9);
                self.edit_clip_crop_x = x;
                if self.edit_clip_crop_x + self.edit_clip_crop_w > 1.0 {
                    self.edit_clip_crop_w = (1.0 - self.edit_clip_crop_x).max(0.1);
                }
            }
            InspectorControlAction::EditClipSetCropY(v) => {
                let y = v.clamp(0.0, 0.9);
                self.edit_clip_crop_y = y;
                if self.edit_clip_crop_y + self.edit_clip_crop_h > 1.0 {
                    self.edit_clip_crop_h = (1.0 - self.edit_clip_crop_y).max(0.1);
                }
            }
            InspectorControlAction::EditClipSetCropW(v) => {
                self.edit_clip_crop_w = v.clamp(0.1, (1.0 - self.edit_clip_crop_x).max(0.1));
            }
            InspectorControlAction::EditClipSetCropH(v) => {
                self.edit_clip_crop_h = v.clamp(0.1, (1.0 - self.edit_clip_crop_y).max(0.1));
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
            }
            InspectorControlAction::EditClipSetRotation(deg) => {
                self.edit_clip_rotation_deg = match deg % 360 {
                    90 => 90,
                    180 => 180,
                    270 => 270,
                    _ => 0,
                };
            }
            InspectorControlAction::EditClipSetPlayhead(sec) => {
                self.edit_clip_playhead_sec = sec.clamp(0.0, self.edit_clip_orig_dur_sec.max(0.5));
            }
            InspectorControlAction::EditClipReset => {
                self.edit_clip_source_start_sec = 0.0;
                self.edit_clip_source_end_sec = self.edit_clip_orig_dur_sec.max(0.5);
                self.edit_clip_playhead_sec = 0.0;
                self.edit_clip_crop_x = 0.0;
                self.edit_clip_crop_y = 0.0;
                self.edit_clip_crop_w = 1.0;
                self.edit_clip_crop_h = 1.0;
                self.edit_clip_crop_ratio = None;
                self.edit_clip_rotation_deg = 0;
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
                    let prev_doc = self.doc.clone();
                    if let Some(clip) = self.doc.timeline.clips.iter_mut().find(|c| c.id == clip_id) {
                        let start = self.edit_clip_source_start_sec.max(0.0);
                        let end = self.edit_clip_source_end_sec.max(start + 0.2);
                        clip.source_start_sec = start;
                        clip.source_end_sec = Some(end);
                        clip.timeline_end_sec = clip.timeline_start_sec + (end - start);
                        let full_frame = self.edit_clip_crop_x <= 0.002
                            && self.edit_clip_crop_y <= 0.002
                            && self.edit_clip_crop_w >= 0.998
                            && self.edit_clip_crop_h >= 0.998;
                        clip.crop_region = if full_frame {
                            None
                        } else {
                            Some(AxcutClipCropRegion {
                                x: self.edit_clip_crop_x as f64,
                                y: self.edit_clip_crop_y as f64,
                                width: self.edit_clip_crop_w as f64,
                                height: self.edit_clip_crop_h as f64,
                            })
                        };
                        clip.rotation = (self.edit_clip_rotation_deg != 0)
                            .then_some(self.edit_clip_rotation_deg);
                    }
                    self.doc.timeline.clips = resequence_clips(&self.doc.timeline.clips);
                    self.history.push_snapshot("Edit clip", prev_doc);
                    self.dirty = true;
                    self.scene_dirty = true;
                    self.dialog = ActiveDialog::None;
                    self.status_banner = Some(
                        self.tr_bi("editor.editClipDialog.applied", "Clip updated", "Clip mis à jour")
                            .to_string(),
                    );
                }
            }
        }
    }

    /// Reset the editor state to a fresh, empty project while preserving UI theme, locale, and settings.
    pub fn reset_to_new_project(&mut self) {
        let fresh_doc = create_empty_document(
            openscreen_core::store::next_unique_id("proj"),
            "Untitled Project",
            "2026-12-12T00:00:00Z",
        );
        self.doc = fresh_doc;
        self.history = CommandHistory::default();
        self.project_path = None;
        self.selected_id = None;
        self.editing_clip_id = None;
        self.dialog = ActiveDialog::None;
        self.app_menu_open = false;
        self.presets_menu_open = false;
        self.timeline_sec = 0.0;
        self.playing = false;
        self.waveform_peaks.clear();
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

    /// Duplicate the currently selected zoom, annotation, speed, or trim region (`Ctrl+D`).
    pub fn duplicate_selected_region(&mut self) -> bool {
        let Some(sel_id) = self.selected_id.clone() else {
            return false;
        };
        let prev = self.doc.clone();
        if let Some(z) = self.doc.zoom_ranges.iter().find(|z| z.id == sel_id).cloned() {
            let mut copy = z;
            let new_id = openscreen_core::store::next_unique_id("zoom");
            copy.id = new_id.clone();
            copy.start_ms += 500.0;
            copy.end_ms += 500.0;
            copy.source_start_sec = copy.source_start_sec.map(|s| s + 0.5);
            copy.source_end_sec = copy.source_end_sec.map(|s| s + 0.5);
            self.doc.zoom_ranges.push(copy);
            self.selected_id = Some(new_id);
        } else if let Some(a) = self.doc.annotations.iter().find(|a| a.id == sel_id).cloned() {
            let mut copy = a;
            let new_id = openscreen_core::store::next_unique_id("ann");
            copy.id = new_id.clone();
            copy.start_ms += 500.0;
            copy.end_ms += 500.0;
            copy.source_start_sec = copy.source_start_sec.map(|s| s + 0.5);
            copy.source_end_sec = copy.source_end_sec.map(|s| s + 0.5);
            self.doc.annotations.push(copy);
            self.selected_id = Some(new_id);
        } else if let Some(idx) = sel_id.strip_prefix("speed_").and_then(|s| s.parse::<usize>().ok()) {
            if let Some(sp) = self.doc.timeline.speed_ranges.get(idx).cloned() {
                let mut copy = sp;
                copy.start_sec += 0.5;
                copy.end_sec += 0.5;
                let new_idx = self.doc.timeline.speed_ranges.len();
                self.doc.timeline.speed_ranges.push(copy);
                self.selected_id = Some(format!("speed_{new_idx}"));
            } else {
                return false;
            }
        } else if let Some(tr) = self.doc.timeline.trim_ranges.iter().find(|t| t.id == sel_id).cloned() {
            let mut copy = tr;
            let new_id = openscreen_core::store::next_unique_id("trim");
            copy.id = new_id.clone();
            copy.start_sec += 0.5;
            copy.end_sec += 0.5;
            self.doc.timeline.trim_ranges.push(copy);
            self.selected_id = Some(new_id);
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
    if let Ok(doc) = openscreen_core::document::parse_document_file(raw_json) {
        return Ok(doc);
    }
    openscreen_core::document::migrate_v2_project_to_axcut_document(
        raw_json,
        &openscreen_core::store::next_unique_id("proj_v2"),
        fallback_title,
        "2026-12-12T00:00:00Z",
    )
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
    CyclePresets,
    TogglePresetsMenu,
    ApplyPreset(usize),
    ToggleTheme,
    CycleLocale,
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
    RecCycleSource,
    RecAddToCurrentProject,
    RecNewRecording,
    RecCancel,
    TimelineTool(TimelineToolKind),
    PlayPause,
    MuteToggle,
    ScrubToSec(f64),
    TimelinePill { id: String, kind: TimelinePillKind },
    OpenEditClip(Option<String>),
    Overlay(String),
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
        video: None,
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
    doc.transcript = Some(AxcutTranscript {
        asset_id: "asset_screen_1".into(),
        language: "en".into(),
        source_dsl_path: None,
        source_json_path: None,
        words: words_data
            .iter()
            .enumerate()
            .map(|(i, (text, s, e))| AxcutWord {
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
                width: length(200.0),
                height: length(160.0),
            },
            ..Default::default()
        })
        .expect("taffy stage leaf");

    let inspector_pad = if show_inspector { 12.0_f32 } else { 0.0 };
    let inspector_node = tree
        .new_leaf(Style {
            size: Size {
                width: length(inspector_w),
                height: auto(),
            },
            flex_shrink: 0.0,
            margin: Rect {
                left: if inspector_w > 0.0 { length(8.0) } else { zero() },
                right: if inspector_w > 0.0 { length(8.0) } else { zero() },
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
    let rail_h = 276.0_f32.min(avail_h);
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

pub fn compute_editor_layout(state: &EditorPilotState, width: f32, height: f32) -> EditorLayout {
    let tokens = state.tokens();
    let w = width.max(760.0);
    let h = height.max(540.0);
    let rtl = is_rtl_locale(&state.locale);

    // ── TopBar (48px) ───────────────────────────────────────────────────────
    let top_btn_y = (tokens.topbar_h - 30.0) * 0.5;
    let show_chat_toggle = state.mode == EditorWorkspaceMode::Edit;
    let chat_toggle_btn = if !show_chat_toggle {
        RectF {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        }
    } else if rtl {
        RectF {
            x: w - 42.0,
            y: top_btn_y,
            width: 30.0,
            height: 30.0,
        }
    } else {
        RectF {
            x: 12.0,
            y: top_btn_y,
            width: 30.0,
            height: 30.0,
        }
    };
    let brand_menu_btn = if rtl {
        RectF {
            x: w - 182.0,
            y: top_btn_y,
            width: 132.0,
            height: 30.0,
        }
    } else {
        RectF {
            x: 50.0,
            y: top_btn_y,
            width: 132.0,
            height: 30.0,
        }
    };
    let project_w = if w < 1220.0 { 148.0 } else { 184.0 };
    let presets_w = if rtl || state.locale.starts_with("fr") {
        118.0
    } else {
        98.0
    };
    let export_w = if state.locale.starts_with("fr") {
        100.0
    } else {
        90.0
    };
    let project_badge_rect = if rtl {
        RectF {
            x: w - 190.0 - project_w,
            y: top_btn_y,
            width: project_w,
            height: 30.0,
        }
    } else {
        RectF {
            x: 190.0,
            y: top_btn_y,
            width: project_w,
            height: 30.0,
        }
    };

    // Right action cluster matching Electron EditorTopBar.tsx: Undo, Redo, Presets, Export
    // plus integrated frameless Win32 caption buttons (Minimize, Maximize/Restore, Close).
    let hidden_rect = RectF {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };
    let cap_w = 36.0;
    let cap_h = tokens.topbar_h;
    let (win_min_btn, win_max_btn, win_close_btn) = if rtl {
        (
            RectF { x: cap_w * 2.0, y: 0.0, width: cap_w, height: cap_h },
            RectF { x: cap_w, y: 0.0, width: cap_w, height: cap_h },
            RectF { x: 0.0, y: 0.0, width: cap_w, height: cap_h },
        )
    } else {
        (
            RectF { x: w - cap_w * 3.0, y: 0.0, width: cap_w, height: cap_h },
            RectF { x: w - cap_w * 2.0, y: 0.0, width: cap_w, height: cap_h },
            RectF { x: w - cap_w, y: 0.0, width: cap_w, height: cap_h },
        )
    };
    let cap_reserve = cap_w * 3.0;
    let (export_btn, settings_btn, locale_btn, theme_btn, presets_btn, redo_btn, undo_btn) =
        if rtl {
            let x0 = cap_reserve + 10.0;
            (
                RectF { x: x0, y: top_btn_y, width: export_w, height: 30.0 },
                hidden_rect,
                hidden_rect,
                hidden_rect,
                RectF { x: x0 + 8.0 + export_w, y: top_btn_y, width: presets_w, height: 30.0 },
                RectF { x: x0 + 14.0 + export_w + presets_w, y: top_btn_y, width: 28.0, height: 30.0 },
                RectF { x: x0 + 46.0 + export_w + presets_w, y: top_btn_y, width: 28.0, height: 30.0 },
            )
        } else {
            let xr = w - cap_reserve - 10.0;
            (
                RectF { x: xr - export_w, y: top_btn_y, width: export_w, height: 30.0 },
                hidden_rect,
                hidden_rect,
                hidden_rect,
                RectF { x: xr - export_w - 8.0 - presets_w, y: top_btn_y, width: presets_w, height: 30.0 },
                RectF { x: xr - export_w - 42.0 - presets_w, y: top_btn_y, width: 28.0, height: 30.0 },
                RectF { x: xr - export_w - 74.0 - presets_w, y: top_btn_y, width: 28.0, height: 30.0 },
            )
        };

    // Centered equal-width 3-tab segmented switch (Media | Edit | Rec), responsive to window width
    let left_edge = if rtl {
        undo_btn.x + undo_btn.width + 10.0
    } else {
        project_badge_rect.x + project_badge_rect.width + 10.0
    };
    let right_edge = if rtl {
        project_badge_rect.x - 10.0
    } else {
        undo_btn.x - 10.0
    };
    let avail_mid = (right_edge - left_edge).max(180.0);
    let tab_w = ((avail_mid - 16.0) / 3.0).clamp(62.0, 92.0);
    let switch_w = tab_w * 3.0 + 10.0;
    let switch_x = ((w - switch_w) * 0.5)
        .clamp(left_edge, (right_edge - switch_w).max(left_edge));
    let mode_switch_bg = RectF {
        x: switch_x,
        y: (tokens.topbar_h - 32.0) * 0.5,
        width: switch_w,
        height: 32.0,
    };
    let mode_media_btn = RectF {
        x: switch_x + 3.0,
        y: mode_switch_bg.y + 3.0,
        width: tab_w,
        height: 26.0,
    };
    let mode_edit_btn = RectF {
        x: switch_x + 5.0 + tab_w,
        y: mode_switch_bg.y + 3.0,
        width: tab_w,
        height: 26.0,
    };
    let mode_rec_btn = RectF {
        x: switch_x + 7.0 + tab_w * 2.0,
        y: mode_switch_bg.y + 3.0,
        width: tab_w,
        height: 26.0,
    };

    // ── Body & Timeline Regions solved via Taffy Flexbox Engine ───────────────
    let body_top = tokens.topbar_h;
    let bottom_h = match state.mode {
        EditorWorkspaceMode::Edit => tokens.bottom_h.min((h - body_top) * 0.42),
        EditorWorkspaceMode::Media => 140.0,
        EditorWorkspaceMode::Rec => 0.0,
    };
    let chat_w = if state.chat_open {
        tokens.chat_w.min((w * 0.28).max(240.0))
    } else {
        0.0
    };
    let show_right_inspector = state.mode == EditorWorkspaceMode::Edit;
    let effective_inspector_w = if show_right_inspector && (state.inspector_open || state.selected_id.is_some()) {
        tokens.inspector_w.min((w - chat_w) * 0.36).max(240.0)
    } else {
        0.0
    };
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
    let chat_close_btn = RectF {
        x: chat_panel_rect.x + (chat_panel_rect.width - 30.0).max(0.0),
        y: chat_panel_rect.y + 8.0,
        width: 22.0,
        height: 22.0,
    };
    let chat_new_btn = RectF {
        x: chat_close_btn.x - 26.0,
        y: chat_panel_rect.y + 8.0,
        width: 22.0,
        height: 22.0,
    };
    let chat_history_btn = RectF {
        x: chat_new_btn.x - 26.0,
        y: chat_panel_rect.y + 8.0,
        width: 22.0,
        height: 22.0,
    };
    let chat_settings_btn = RectF {
        x: chat_history_btn.x - 26.0,
        y: chat_panel_rect.y + 8.0,
        width: 22.0,
        height: 22.0,
    };
    let chat_summarize_btn = RectF {
        x: chat_settings_btn.x - 26.0,
        y: chat_panel_rect.y + 8.0,
        width: 22.0,
        height: 22.0,
    };
    let chat_messages_rect = RectF {
        x: chat_panel_rect.x + 12.0,
        y: chat_panel_rect.y + 72.0,
        width: (chat_panel_rect.width - 24.0).max(0.0),
        height: (chat_panel_rect.height - 164.0).max(0.0),
    };
    let mut chat_controls = Vec::new();
    if state.chat_open && chat_panel_rect.width > 120.0 {
        let sx0 = chat_panel_rect.x + 12.0;
        let sw = (chat_panel_rect.width - 24.0).max(80.0);
        let sy = chat_panel_rect.y + 40.0;
        let n_sess = state.chat_sessions.sessions.len().clamp(1, 3);
        let tab_w = ((sw - 98.0) / (n_sess as f32)).max(44.0);
        for (si, sess) in state.chat_sessions.sessions.iter().take(3).enumerate() {
            let active = sess.id == state.chat_sessions.active_session_id;
            let short: String = sess.title.chars().take(10).collect();
            chat_controls.push(PanelControl {
                id: format!("chat.sess.{si}"),
                rect: RectF {
                    x: sx0 + (si as f32) * (tab_w + 3.0),
                    y: sy,
                    width: tab_w,
                    height: 22.0,
                },
                kind: PanelControlKind::SegmentedTab,
                label: short,
                value_label: String::new(),
                active,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ChatSelectSession(sess.id.clone()),
            });
        }
        chat_controls.push(PanelControl {
            id: "chat.tok".into(),
            rect: RectF {
                x: sx0 + sw - 92.0,
                y: sy,
                width: 44.0,
                height: 22.0,
            },
            kind: PanelControlKind::SectionHeader,
            label: state.chat_sessions.active_budget_label(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::None,
        });
        let right_action = if state.chat_undo_batch_doc.is_some() {
            InspectorControlAction::ChatUndoBatch
        } else {
            InspectorControlAction::ChatCancelTurn
        };
        chat_controls.push(PanelControl {
            id: "chat.undoOrStop".into(),
            rect: RectF {
                x: sx0 + sw - 45.0,
                y: sy,
                width: 45.0,
                height: 22.0,
            },
            kind: PanelControlKind::PillButton,
            label: if state.chat_undo_batch_doc.is_some() {
                "Undo AI".into()
            } else {
                "Stop".into()
            },
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: right_action,
        });
    }
    let chat_onboarding_btn = RectF {
        x: chat_messages_rect.x + 14.0,
        y: chat_messages_rect.y + 114.0,
        width: (chat_messages_rect.width - 28.0).max(120.0),
        height: 32.0,
    };
    let chat_input_rect = RectF {
        x: chat_panel_rect.x + 12.0,
        y: chat_panel_rect.y + (chat_panel_rect.height - 82.0).max(0.0),
        width: (chat_panel_rect.width - 24.0).max(0.0),
        height: 70.0,
    };
    let chat_send_btn = RectF {
        x: chat_input_rect.x + (chat_input_rect.width - 36.0).max(0.0),
        y: chat_input_rect.y + 34.0,
        width: 28.0,
        height: 28.0,
    };
    let rail = shell.rail;
    let inspector = shell.inspector;
    let stage = shell.stage;
    let timeline_dock = shell.timeline_dock;
    let _body_h = stage.height;

    // Floating vertical rail buttons (5 facets + edit clip)
    let inspector_facet_btns: Vec<(InspectorFacet, RectF)> = if show_right_inspector {
        ALL_INSPECTOR_FACETS
            .iter()
            .enumerate()
            .map(|(i, &facet)| {
                (
                    facet,
                    RectF {
                        x: rail.x + 6.0,
                        y: rail.y + 8.0 + (i as f32) * 42.0,
                        width: 36.0,
                        height: 36.0,
                    },
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    let rail_edit_clip_btn = RectF {
        x: rail.x + 6.0,
        y: rail.y + rail.height - 42.0,
        width: 36.0,
        height: 34.0,
    };
    let inspector_help_btn = RectF {
        x: inspector.x + (inspector.width - 60.0).max(0.0),
        y: inspector.y + 10.0,
        width: 24.0,
        height: 24.0,
    };
    let inspector_collapse_btn = RectF {
        x: inspector.x + (inspector.width - 32.0).max(0.0),
        y: inspector.y + 10.0,
        width: 24.0,
        height: 24.0,
    };
    let inspector_body_rect = RectF {
        x: inspector.x,
        y: inspector.y + 44.0,
        width: inspector.width,
        height: (inspector.height - 52.0).max(0.0),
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
    let rel_vp = compute_preview_viewport(stage.width, stage.height, ar_w * 100.0, ar_h * 100.0, 14.0);
    let viewport = ViewportRect {
        x: stage.x + rel_vp.x,
        y: stage.y + rel_vp.y,
        width: rel_vp.width,
        height: rel_vp.height,
        scale: rel_vp.scale,
    };
    let overlays = project_overlays_at_time(&state.doc, state.timeline_sec, viewport);

    // ── Inspector Body Controls (real scrollable widgets!) ──────────────────
    let (inspector_controls, inspector_content_height) =
        if show_right_inspector && effective_inspector_w > 0.0 {
            build_inspector_controls(state, inspector, inspector_body_rect)
        } else {
            (Vec::new(), 0.0)
        };

    // ── Media Stage Controls ────────────────────────────────────────────────
    let media_panel_w = (stage.width - 80.0).clamp(320.0, 760.0);
    let media_panel_x = stage.x + (stage.width - media_panel_w) * 0.5;
    let media_search_rect = RectF {
        x: media_panel_x,
        y: stage.y + 24.0,
        width: media_panel_w,
        height: 36.0,
    };
    let mut media_cards = Vec::new();
    let card_w = 216.0_f32;
    let card_h = 150.0_f32;
    let cols = ((media_panel_w + 16.0) / (card_w + 16.0)).floor().max(1.0) as usize;
    for (idx, asset) in state
        .doc
        .assets
        .iter()
        .filter(|a| a.kind != AssetKind::Audio)
        .enumerate()
    {
        let col = idx % cols;
        let row = idx / cols;
        let cx = media_panel_x + (col as f32) * (card_w + 16.0);
        let cy = media_search_rect.y + 52.0 + (row as f32) * (card_h + 16.0);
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
    let media_import_btn = RectF {
        x: media_panel_x,
        y: media_search_rect.y + 62.0 + (rows_used as f32) * (card_h + 16.0),
        width: media_panel_w,
        height: 44.0,
    };

    // ── Rec Stage Controls (with 2-button open-project vs new-recording UX!) ─
    let rec_card_w = 320.0_f32.min(stage.width * 0.38);
    let rec_settings_card = RectF {
        x: if rtl {
            stage.x + 20.0
        } else {
            stage.x + stage.width - rec_card_w - 20.0
        },
        y: stage.y + 20.0,
        width: rec_card_w,
        height: (stage.height - 96.0).max(260.0),
    };
    let rec_preview_area_w = (stage.width - rec_card_w - 64.0).max(220.0);
    let rec_pv_w = rec_preview_area_w.min(620.0);
    let rec_pv_h = (rec_pv_w * 9.0 / 16.0).min((stage.height - 120.0).max(160.0));
    let rec_preview_rect = RectF {
        x: if rtl {
            rec_settings_card.x + rec_settings_card.width + (rec_preview_area_w - rec_pv_w) * 0.5 + 16.0
        } else {
            stage.x + (rec_preview_area_w - rec_pv_w) * 0.5 + 20.0
        },
        y: stage.y + ((stage.height - 76.0) - rec_pv_h) * 0.5,
        width: rec_pv_w,
        height: rec_pv_h,
    };
    let rec_source_pill = RectF {
        x: rec_preview_rect.x + 14.0,
        y: rec_preview_rect.y + 14.0,
        width: 248.0_f32.min((rec_pv_w - 28.0).max(160.0)),
        height: 28.0,
    };
    let rec_btn_y = stage.y + stage.height - 60.0;
    let rec_add_to_project_btn = RectF {
        x: stage.x + stage.width * 0.5 - 230.0,
        y: rec_btn_y,
        width: 210.0,
        height: 40.0,
    };
    let rec_new_recording_btn = RectF {
        x: stage.x + stage.width * 0.5 - 10.0,
        y: rec_btn_y,
        width: 190.0,
        height: 40.0,
    };
    let rec_cancel_btn = RectF {
        x: stage.x + stage.width * 0.5 + 190.0,
        y: rec_btn_y,
        width: 86.0,
        height: 40.0,
    };

    // ── Bottom V4Timeline Dock (taken directly from Taffy shell) ─────────────
    let timeline_toolbar_rect = RectF {
        x: 0.0,
        y: timeline_dock.y,
        width: w,
        height: if bottom_h > 0.0 { 42.0 } else { 0.0 },
    };

    // Left timeline tool strip (exact 9 Lucide icons matching Electron V4Timeline)
    let mut timeline_tools = Vec::new();
    if state.mode == EditorWorkspaceMode::Edit {
        let tools = [
            TimelineToolKind::AutoEnhance,
            TimelineToolKind::AddTrim,
            TimelineToolKind::AddAnnotation,
            TimelineToolKind::AddAudio,
            TimelineToolKind::AddSpeed,
            TimelineToolKind::AddZoom,
            TimelineToolKind::AutoFocusAll,
            TimelineToolKind::SplitClip,
            TimelineToolKind::ClearTimeline,
        ];
        for (i, kind) in tools.iter().enumerate() {
            let extra_gap = if i >= 8 { 14.0 } else if i >= 1 { 8.0 } else { 0.0 };
            let tx = if rtl {
                w - 42.0 - (i as f32) * 30.0 - extra_gap
            } else {
                12.0 + (i as f32) * 30.0 + extra_gap
            };
            timeline_tools.push((
                *kind,
                RectF {
                    x: tx,
                    y: timeline_dock.y + 6.0,
                    width: 28.0,
                    height: 28.0,
                },
            ));
        }
    }

    // Center transport cluster (White circular Play/Pause + monospace timecode, no extra mute icon)
    let transport_play_btn = RectF {
        x: w * 0.5 - 64.0,
        y: timeline_dock.y + 5.0,
        width: 30.0,
        height: 30.0,
    };
    let transport_timecode_rect = RectF {
        x: w * 0.5 - 26.0,
        y: timeline_dock.y + 7.0,
        width: 112.0,
        height: 26.0,
    };
    let transport_mute_btn = RectF {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };

    let track_x = 16.0_f32;
    let track_w = (w - 32.0).max(120.0);
    let scrub_track = RectF {
        x: track_x,
        y: timeline_dock.y + 42.0,
        width: track_w,
        height: 22.0,
    };

    let total_dur = raw_timeline_duration_sec(&state.doc).max(1.0);
    let vis_span = (total_dur / (state.timeline_zoom.max(1.0) as f64)).max(0.25);
    let max_scroll_s = (total_dur - vis_span).max(0.0);
    let scroll_s = (state.timeline_scroll_x as f64).clamp(0.0, max_scroll_s);
    let frac = ((state.timeline_sec - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
    let playhead_x = if rtl {
        scrub_track.x + (1.0 - frac) * scrub_track.width
    } else {
        scrub_track.x + frac * scrub_track.width
    };

    // Lanes match Electron V4Timeline top -> bottom: Annotations, Speed, Trim, Zoom, Audio, Video
    let lane_ann_rect = RectF {
        x: track_x,
        y: timeline_dock.y + 68.0,
        width: track_w,
        height: 22.0,
    };
    let lane_speed_rect = RectF {
        x: track_x,
        y: timeline_dock.y + 93.0,
        width: track_w,
        height: 22.0,
    };
    let lane_trim_rect = RectF {
        x: track_x,
        y: timeline_dock.y + 118.0,
        width: track_w,
        height: 22.0,
    };
    let lane_zoom_rect = RectF {
        x: track_x,
        y: timeline_dock.y + 143.0,
        width: track_w,
        height: 24.0,
    };
    let lane_audio_rect = RectF {
        x: track_x,
        y: timeline_dock.y + 170.0,
        width: track_w,
        height: 22.0,
    };
    let lane_clip_rect = if state.mode == EditorWorkspaceMode::Media {
        RectF {
            x: track_x,
            y: timeline_dock.y + 72.0,
            width: track_w,
            height: 48.0,
        }
    } else {
        RectF {
            x: track_x,
            y: timeline_dock.y + 196.0,
            width: track_w,
            height: 48.0,
        }
    };

    let pill_x_for = |start_s: f64, end_s: f64| -> (f32, f32) {
        let s = ((start_s - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
        let e = ((end_s - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
        let pw = ((e - s) * track_w).max(28.0);
        let px = if rtl {
            track_x + (1.0 - e) * track_w
        } else {
            track_x + s * track_w
        };
        (px, pw)
    };

    let mut pills = Vec::new();
    let mut zoom_trails = Vec::new();
    let span_x_for = |start_s: f64, end_s: f64| -> (f32, f32) {
        let s = ((start_s - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
        let e = ((end_s - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
        let x0 = if rtl {
            track_x + (1.0 - e) * track_w
        } else {
            track_x + s * track_w
        };
        let x1 = if rtl {
            track_x + (1.0 - s) * track_w
        } else {
            track_x + e * track_w
        };
        (x0.min(x1), (x1 - x0).abs())
    };
    let overlap_trim_rect = |start_s: f64, end_s: f64, ry: f32, rh: f32| -> Option<RectF> {
        for tr in &state.doc.timeline.trim_ranges {
            let cs = tr.start_sec.max(start_s);
            let ce = tr.end_sec.min(end_s);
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
    for clip in &state.doc.timeline.clips {
        let (px, pw) = pill_x_for(clip.timeline_start_sec, clip.timeline_end_sec);
        let dur_lbl = format_timecode(clip.timeline_end_sec - clip.timeline_start_sec);
        pills.push(TimelinePillRect {
            id: clip.id.clone(),
            kind: TimelinePillKind::Clip,
            label: dur_lbl,
            selected: state.selected_id.as_deref() == Some(clip.id.as_str()),
            rect: RectF {
                x: px,
                y: lane_clip_rect.y,
                width: pw,
                height: lane_clip_rect.height,
            },
        });
    }
    if state.mode == EditorWorkspaceMode::Edit {
        let mut sorted_zooms: Vec<_> = state.doc.zoom_ranges.iter().collect();
        sorted_zooms.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        let trail_h = 12.0_f32;
        let trail_y = lane_zoom_rect.y + (lane_zoom_rect.height - trail_h) * 0.5;
        let has_trim_between = |s0: f64, s1: f64| -> bool {
            state
                .doc
                .timeline
                .trim_ranges
                .iter()
                .any(|t| t.end_sec > s0 && t.start_sec < s1)
        };

        for (zi, zoom) in sorted_zooms.iter().enumerate() {
            let start_s = (zoom.start_ms / 1000.0).max(0.0);
            let end_s = (zoom.end_ms / 1000.0).max(start_s + 0.05);
            let (px, pw) = pill_x_for(start_s, end_s);
            let scale = openscreen_core::scene::effective_zoom_scale(zoom.depth, zoom.custom_scale);
            let dur_s = zoom_transition_sec(scale);

            let prev_chained = zi > 0 && {
                let prev_end_s = sorted_zooms[zi - 1].end_ms / 1000.0;
                start_s - prev_end_s <= 1.5 && !has_trim_between(prev_end_s, start_s)
            };
            if !prev_chained {
                let in_from_s = (start_s - dur_s).max(0.0);
                if start_s > in_from_s + 0.01 {
                    let (mut tx, mut tw) = span_x_for(in_from_s, start_s);
                    if !rtl {
                        tw = (px - tx).max(0.0);
                    } else {
                        tx = px + pw;
                    }
                    if tw >= 2.0 {
                        zoom_trails.push(ZoomTrailRect {
                            zoom_id: zoom.id.clone(),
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
                let next_start_s = nxt.start_ms / 1000.0;
                next_start_s - end_s <= 1.5 && !has_trim_between(end_s, next_start_s)
            });
            if next_chained {
                let pan_end_s = (sorted_zooms[zi + 1].start_ms / 1000.0).min(end_s + 1.0);
                if pan_end_s > end_s + 0.01 {
                    let (nx, _) = pill_x_for(pan_end_s, (sorted_zooms[zi + 1].end_ms / 1000.0).max(pan_end_s));
                    let (bx, bw) = if !rtl {
                        let start_x = px + pw;
                        (start_x, (nx - start_x).max(0.0))
                    } else {
                        let start_x = nx;
                        (start_x, (px - start_x).max(0.0))
                    };
                    if bw >= 2.0 {
                        zoom_trails.push(ZoomTrailRect {
                            zoom_id: zoom.id.clone(),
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
                    let (mut ox, mut ow) = span_x_for(end_s, out_until_s);
                    if !rtl {
                        let right_edge = ox + ow;
                        ox = px + pw;
                        ow = (right_edge - ox).max(0.0);
                    } else {
                        ow = (px - ox).max(0.0);
                    }
                    if ow >= 2.0 {
                        zoom_trails.push(ZoomTrailRect {
                            zoom_id: zoom.id.clone(),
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

            pills.push(TimelinePillRect {
                id: zoom.id.clone(),
                kind: TimelinePillKind::Zoom,
                label: format!("{scale:.2}×"),
                selected: state.selected_id.as_deref() == Some(zoom.id.as_str()),
                rect: RectF {
                    x: px,
                    y: lane_zoom_rect.y + 1.0,
                    width: pw,
                    height: lane_zoom_rect.height - 2.0,
                },
            });
        }
        for ann in &state.doc.annotations {
            let (px, pw) = pill_x_for(ann.start_ms / 1000.0, ann.end_ms / 1000.0);
            pills.push(TimelinePillRect {
                id: ann.id.clone(),
                kind: TimelinePillKind::Annotation,
                label: ann.content.clone(),
                selected: state.selected_id.as_deref() == Some(ann.id.as_str()),
                rect: RectF {
                    x: px,
                    y: lane_ann_rect.y + 1.0,
                    width: pw,
                    height: lane_ann_rect.height - 2.0,
                },
            });
        }
        for (idx, sp) in state.doc.timeline.speed_ranges.iter().enumerate() {
            let (px, pw) = pill_x_for(sp.start_sec, sp.end_sec);
            let id = format!("speed_{idx}");
            let mult: f64 = sp
                .reason
                .trim()
                .trim_end_matches(['×', 'x', 'X'])
                .parse()
                .unwrap_or(1.5);
            let eff_dur = (sp.end_sec - sp.start_sec) / mult.max(0.25);
            let label = format!("{mult}× · {}", format_timecode(eff_dur));
            pills.push(TimelinePillRect {
                selected: state.selected_id.as_deref() == Some(id.as_str()),
                id,
                kind: TimelinePillKind::Speed,
                label,
                rect: RectF {
                    x: px,
                    y: lane_speed_rect.y + 1.0,
                    width: pw,
                    height: lane_speed_rect.height - 2.0,
                },
            });
        }
        for tr in &state.doc.timeline.trim_ranges {
            let (px, pw) = pill_x_for(tr.start_sec, tr.end_sec);
            let trim_dur = (tr.end_sec - tr.start_sec).max(0.0);
            pills.push(TimelinePillRect {
                id: tr.id.clone(),
                kind: TimelinePillKind::Trim,
                label: format_timecode(trim_dur),
                selected: state.selected_id.as_deref() == Some(tr.id.as_str()),
                rect: RectF {
                    x: px,
                    y: lane_trim_rect.y + 1.0,
                    width: pw,
                    height: lane_trim_rect.height - 2.0,
                },
            });
        }
        for aud in &state.doc.audio_tracks {
            let (px, pw) = pill_x_for(aud.start_ms / 1000.0, aud.end_ms / 1000.0);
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
                rect: RectF {
                    x: px,
                    y: lane_audio_rect.y + 1.0,
                    width: pw,
                    height: lane_audio_rect.height - 2.0,
                },
            });
        }
    }

    // ── AppMenu Popover (matching Electron EditorTopBar.tsx 100%) ─────────
    let (app_menu_panel, app_menu_items) = if state.app_menu_open {
        let mw = 258.0_f32;
        let mx = if rtl {
            brand_menu_btn.x + brand_menu_btn.width - mw
        } else {
            brand_menu_btn.x
        }
        .clamp(8.0, w - mw - 8.0);
        let my = tokens.topbar_h + 6.0;
        let entries = [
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
                true,
            ),
            (
                AppMenuAction::OpenShortcuts,
                state.tr("shortcuts.title", "Keyboard shortcuts").to_string(),
                false,
            ),
            (
                AppMenuAction::OpenSettings,
                state.tr("editor.providerSettings.title", "AI providers & audio").to_string(),
                false,
            ),
            (
                AppMenuAction::ToggleNotes,
                state.tr("hud.notes", "Floating notes").to_string(),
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
                AppMenuAction::CycleLocale,
                {
                    let lang_name = match state.locale.split('-').next().unwrap_or("en") {
                        "fr" => "Français",
                        "es" => "Español",
                        "de" => "Deutsch",
                        "it" => "Italiano",
                        "pt" => "Português",
                        "ja" => "日本語",
                        "ko" => "한국어",
                        "zh" => "中文",
                        "ar" => "العربية",
                        "hi" => "हिन्दी",
                        _ => "English",
                    };
                    format!(
                        "{}   {} ▾",
                        state.tr("editor.topbar.changeLanguage", "Change language"),
                        lang_name
                    )
                },
                true,
            ),
            (
                AppMenuAction::ShowAbout,
                format!(
                    "{}   2.5.0",
                    state.tr("common.actions.about", "About OpenScreen")
                ),
                false,
            ),
            (
                AppMenuAction::SaveDiagnostics,
                state.tr("common.actions.saveDiagnostics", "Save diagnostics").to_string(),
                false,
            ),
            (
                AppMenuAction::StarOnGithub,
                state.tr("common.actions.starOnGithub", "Star on GitHub").to_string(),
                false,
            ),
        ];
        let mut cy = my + 8.0;
        let mut items = Vec::with_capacity(entries.len());
        for (act, lbl, sep_after) in entries {
            items.push((
                act,
                lbl,
                RectF {
                    x: mx + 8.0,
                    y: cy,
                    width: mw - 16.0,
                    height: 30.0,
                },
                sep_after,
            ));
            cy += 32.0;
            if sep_after {
                cy += 9.0;
            }
        }
        let mh = (cy - my) + 6.0;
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

    // ── Style Presets Popover ───────────────────────────────────────────────
    let (presets_menu_panel, presets_menu_items, presets_controls) = if state.presets_menu_open {
        let pmw = 278.0_f32;
        let pmx = (presets_btn.x + presets_btn.width - pmw).clamp(8.0, w - pmw - 8.0);
        let pmy = tokens.topbar_h + 6.0;
        let mut pcy = pmy + 52.0;
        let mut pitems = Vec::new();
        let mut pctrls = Vec::new();
        for (i, entry) in state.style_presets.iter().enumerate() {
            let row_w = pmw - 46.0;
            let r = RectF {
                x: pmx + 8.0,
                y: pcy,
                width: row_w,
                height: 28.0,
            };
            let suffix = if entry.default_for_new { " ★" } else { "" };
            let lbl = format!("{}{}", entry.name, suffix);
            if i < STUDIO_PRESETS.len() && entry.builtin {
                pitems.push((i, lbl.clone(), r));
            }
            pctrls.push(PanelControl {
                id: format!("preset.row.{}", entry.id),
                rect: r,
                kind: PanelControlKind::PillButton,
                label: lbl,
                value_label: if entry.builtin { "Built-in" } else { "Saved" }.into(),
                active: i == state.bg_preset_idx && entry.builtin,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ApplyStylePresetById(entry.id.clone()),
            });
            pctrls.push(PanelControl {
                id: format!("preset.more.{}", entry.id),
                rect: RectF {
                    x: pmx + pmw - 34.0,
                    y: pcy,
                    width: 26.0,
                    height: 28.0,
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
            pcy += 31.0;

            if state.preset_expanded_id.as_deref() == Some(entry.id.as_str()) {
                if entry.builtin {
                    pctrls.push(PanelControl {
                        id: format!("preset.def.{}", entry.id),
                        rect: RectF { x: pmx + 12.0, y: pcy, width: pmw - 24.0, height: 24.0 },
                        kind: PanelControlKind::PillButton,
                        label: if entry.default_for_new {
                            "Default for new ✓".into()
                        } else {
                            "Set default for new".into()
                        },
                        value_label: String::new(),
                        active: entry.default_for_new,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::PresetSetDefault(entry.id.clone()),
                    });
                    pcy += 28.0;
                } else {
                    let bw = (pmw - 30.0) / 4.0;
                    for (bi, (bid, blbl, act)) in [
                        ("upd", "Update", InspectorControlAction::PresetUpdate(entry.id.clone())),
                        ("ren", "Rename", InspectorControlAction::PresetStartRename(entry.id.clone())),
                        (
                            "def",
                            if entry.default_for_new { "Def ✓" } else { "Default" },
                            InspectorControlAction::PresetSetDefault(entry.id.clone()),
                        ),
                        ("del", "Delete", InspectorControlAction::PresetDelete(entry.id.clone())),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        pctrls.push(PanelControl {
                            id: format!("preset.{bid}.{}", entry.id),
                            rect: RectF {
                                x: pmx + 12.0 + (bi as f32) * (bw + 2.0),
                                y: pcy,
                                width: bw,
                                height: 24.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: blbl.into(),
                            value_label: String::new(),
                            active: bid == "def" && entry.default_for_new,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: act,
                        });
                    }
                    pcy += 28.0;
                }
            }
        }
        pcy += 4.0;
        if state.preset_inline_mode != crate::presets_store::PresetInlineMode::Idle {
            let is_ren = matches!(
                state.preset_inline_mode,
                crate::presets_store::PresetInlineMode::Rename(_)
            );
            pctrls.push(PanelControl {
                id: "preset.nameInput".into(),
                rect: RectF { x: pmx + 8.0, y: pcy, width: pmw - 16.0, height: 28.0 },
                kind: PanelControlKind::TextInput,
                label: if is_ren { "Name".into() } else { "New".into() },
                value_label: state.preset_name_draft.clone(),
                active: state.focused_input == Some(InputFocusTarget::PresetNameInput),
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::FocusSettingsField(InputFocusTarget::PresetNameInput),
            });
            pcy += 32.0;
            let hw = (pmw - 20.0) * 0.5;
            pctrls.push(PanelControl {
                id: "preset.inlineCancel".into(),
                rect: RectF { x: pmx + 8.0, y: pcy, width: hw, height: 26.0 },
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
                rect: RectF { x: pmx + 12.0 + hw, y: pcy, width: hw, height: 26.0 },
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
            pcy += 30.0;
        } else {
            let bw = (pmw - 20.0) * 0.5;
            pctrls.push(PanelControl {
                id: "preset.create".into(),
                rect: RectF { x: pmx + 8.0, y: pcy, width: bw + 26.0, height: 28.0 },
                kind: PanelControlKind::ActionButton,
                label: state
                    .tr("settings.stylePresets.createNew", "+ New preset")
                    .to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::PresetStartCreate,
            });
            pctrls.push(PanelControl {
                id: "preset.folder".into(),
                rect: RectF { x: pmx + bw + 38.0, y: pcy, width: bw - 26.0, height: 28.0 },
                kind: PanelControlKind::PillButton,
                label: "Folder".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::PresetRevealFolder,
            });
            pcy += 32.0;
        }
        (
            Some(RectF {
                x: pmx,
                y: pmy,
                width: pmw,
                height: (pcy - pmy) + 6.0,
            }),
            pitems,
            pctrls,
        )
    } else {
        (None, Vec::new(), Vec::new())
    };

    // ── Export, Settings, EditClip, Shortcuts & About Modals ─────────────────
    let DialogLayoutResult {
        panel: dialog_panel,
        controls: dialog_controls,
        preview_rect: edit_clip_preview_rect,
        crop_rect: edit_clip_crop_rect,
        trim_track_rect: edit_clip_trim_track_rect,
    } = build_dialog_layout(state, w, h);

    // Combine Rec toggles into inspector_controls when in Rec mode so drawing/hit-testing stay unified
    let mut all_controls = inspector_controls;
    if state.mode == EditorWorkspaceMode::Rec {
        all_controls.extend(build_rec_controls(state, rec_settings_card));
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
            let [cx, cy, cw, ch] = webcam_crop_region_from_framing(
                state.cam_crop_size,
                state.cam_crop_pan_x,
                state.cam_crop_pan_y,
            );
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

    let zoom_focus_box_rect = if state.mode == EditorWorkspaceMode::Edit && state.dialog == ActiveDialog::None {
        state.selected_id.as_deref().and_then(|sel_id| {
            state.doc.zoom_ranges.iter().find(|z| z.id == sel_id).map(|z| {
                let scale = openscreen_core::scene::effective_zoom_scale(z.depth, z.custom_scale)
                    .max(1.1) as f32;
                let bw = (viewport.width / scale).clamp(48.0, viewport.width * 0.92);
                let bh = (viewport.height / scale).clamp(32.0, viewport.height * 0.92);
                let fx = viewport.x + (z.focus.cx as f32).clamp(0.05, 0.95) * viewport.width;
                let fy = viewport.y + (z.focus.cy as f32).clamp(0.05, 0.95) * viewport.height;
                RectF {
                    x: (fx - bw * 0.5).clamp(viewport.x + 2.0, viewport.x + viewport.width - bw - 2.0),
                    y: (fy - bh * 0.5).clamp(viewport.y + 2.0, viewport.y + viewport.height - bh - 2.0),
                    width: bw,
                    height: bh,
                }
            })
        })
    } else {
        None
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
        inspector_collapse_btn,
        inspector_facet_btns,
        inspector_controls: all_controls,
        media_search_rect,
        media_import_btn,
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
        transport_play_btn,
        transport_timecode_rect,
        transport_mute_btn,
        scrub_track,
        lane_clip_rect,
        lane_zoom_rect,
        lane_ann_rect,
        lane_speed_rect,
        lane_trim_rect,
        lane_audio_rect,
        playhead_x,
        pills,
        zoom_trails,
        overlays,
        app_menu_panel,
        app_menu_items,
        presets_menu_panel,
        presets_menu_items,
        presets_controls,
        chat_controls,
        dialog_panel,
        dialog_controls,
        edit_clip_preview_rect,
        edit_clip_crop_rect,
        edit_clip_trim_track_rect,
        webcam_framing_box_rect,
        webcam_framing_crop_rect,
        zoom_focus_box_rect,
        chat_summarize_btn,
        chat_settings_btn,
        chat_history_btn,
        chat_new_btn,
        chat_onboarding_btn,
    }
}

fn build_inspector_controls(
    state: &EditorPilotState,
    panel: RectF,
    body_rect: RectF,
) -> (Vec<PanelControl>, f32) {
    let mut controls = Vec::new();
    let ix = panel.x + 14.0;
    let iw = (panel.width - 28.0).max(160.0);
    let start_y = body_rect.y + 4.0;
    let mut y = start_y;

    if let Some(sel_id) = state.selected_id.as_deref() {
        // Contextual SelectionPane
        let is_zoom = state.doc.zoom_ranges.iter().any(|z| z.id == sel_id);
        let is_speed = sel_id.starts_with("speed_");
        let is_clip = state.doc.timeline.clips.iter().any(|c| c.id == sel_id);
        controls.push(PanelControl {
            id: "sel.header".into(),
            rect: RectF { x: ix, y, width: iw - 28.0, height: 24.0 },
            kind: PanelControlKind::SectionHeader,
            label: state.friendly_selection_label(sel_id),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::None,
        });
        controls.push(PanelControl {
            id: "sel.closeX".into(),
            rect: RectF { x: ix + iw - 24.0, y, width: 24.0, height: 24.0 },
            kind: PanelControlKind::PillButton,
            label: "×".into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::ClearSelection,
        });
        y += 30.0;

        if is_zoom {
            let sel_zoom = state.doc.zoom_ranges.iter().find(|z| z.id == sel_id);
            let cur_depth = sel_zoom.map_or(2, |z| z.depth);
            let cur_3d = sel_zoom.and_then(|z| z.rotation_preset);
            let cur_focus_mode = sel_zoom
                .and_then(|z| z.focus_mode)
                .unwrap_or(ZoomFocusMode::Manual);
            let cur_hide_cursor = sel_zoom.and_then(|z| z.hide_cursor).unwrap_or(false);

            controls.push(PanelControl {
                id: "sel.zoom.lvlHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.zoom.level", "Zoom level").to_string(),
                value_label: format!("{:.2}×", openscreen_core::scene::zoom_scale_for_depth(cur_depth)),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            let bw = (iw - 18.0) / 4.0;
            for (idx, depth) in [1_u8, 2, 3, 4].iter().enumerate() {
                let scale = openscreen_core::scene::zoom_scale_for_depth(*depth);
                controls.push(PanelControl {
                    id: format!("sel.zoom.{depth}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (bw + 6.0),
                        y,
                        width: bw,
                        height: 30.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: format!("{scale:.2}×"),
                    value_label: String::new(),
                    active: cur_depth == *depth,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetZoomDepth(*depth),
                });
            }
            y += 38.0;

            controls.push(PanelControl {
                id: "sel.zoom.3dHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.zoom.camera3d", "3D camera").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            for (idx, (key, lbl, preset)) in [
                ("off", "Off", None),
                ("orbit", "Orbit", Some(Rotation3DPreset::Orbit)),
                ("left", "Left", Some(Rotation3DPreset::Left)),
                ("right", "Right", Some(Rotation3DPreset::Right)),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("sel.zoom.3d.{key}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (bw + 6.0),
                        y,
                        width: bw,
                        height: 28.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: (*lbl).into(),
                    value_label: String::new(),
                    active: cur_3d == *preset,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetZoom3dCamera(key),
                });
            }
            y += 36.0;

            controls.push(PanelControl {
                id: "sel.zoom.focusHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.zoom.focusMode", "Focus mode").to_string(),
                value_label: sel_zoom
                    .map(|z| format!("{:.0}% · {:.0}%", z.focus.cx * 100.0, z.focus.cy * 100.0))
                    .unwrap_or_default(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            let hw = (iw - 6.0) * 0.5;
            for (idx, (key, lbl, mode)) in [
                ("manual", "Manual", ZoomFocusMode::Manual),
                ("auto", "Auto", ZoomFocusMode::Auto),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("sel.zoom.mode.{key}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (hw + 6.0),
                        y,
                        width: hw,
                        height: 28.0,
                    },
                    kind: PanelControlKind::SegmentedTab,
                    label: (*lbl).into(),
                    value_label: String::new(),
                    active: cur_focus_mode == *mode,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetZoomFocusMode(key),
                });
            }
            y += 36.0;

            controls.push(PanelControl {
                id: "sel.zoom.curHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.cursor.title", "Cursor").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            for (idx, (hide, lbl)) in [(false, "Visible"), (true, "Hidden")].iter().enumerate() {
                controls.push(PanelControl {
                    id: format!("sel.zoom.cur.{idx}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (hw + 6.0),
                        y,
                        width: hw,
                        height: 28.0,
                    },
                    kind: PanelControlKind::SegmentedTab,
                    label: (*lbl).into(),
                    value_label: String::new(),
                    active: cur_hide_cursor == *hide,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetZoomHideCursor(*hide),
                });
            }
            y += 36.0;

            controls.push(PanelControl {
                id: "sel.zoom.resetFocus".into(),
                rect: RectF { x: ix, y, width: iw, height: 30.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("settings.zoom.resetFocusPoint", "Reset focus point").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ResetZoomFocus,
            });
            y += 38.0;
        } else if is_clip {
            controls.push(PanelControl {
                id: "sel.clip.edit".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: state
                    .tr_bi(
                        "editor.editClipDialog.title",
                        "Edit clip (Trim / Crop / Rotate)",
                        "Éditer le clip (Trim / Crop / Rotation)",
                    )
                    .to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::OpenEditClip(Some(sel_id.to_string())),
            });
            y += 42.0;
            controls.push(PanelControl {
                id: "sel.clip.split".into(),
                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("timeline.toolbar.splitAtPlayhead", "Split at playhead").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SplitSelectedClip,
            });
            y += 40.0;
        } else if is_speed {
            let bw = (iw - 12.0) / 3.0;
            for (idx, mult) in [1.25_f32, 1.5, 2.0].iter().enumerate() {
                controls.push(PanelControl {
                    id: format!("sel.speed.{idx}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (bw + 6.0),
                        y,
                        width: bw,
                        height: 30.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: format!("{mult:.2}×"),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetSpeedMultiplier(*mult),
                });
            }
            y += 40.0;
        }

        controls.push(PanelControl {
            id: "sel.delete".into(),
            rect: RectF { x: ix, y, width: iw * 0.56, height: 32.0 },
            kind: PanelControlKind::ActionButton,
            label: state.tr("settings.inspector.deleteRegion", "Delete").to_string(),
            value_label: String::new(),
            active: true,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::DangerOutline,
            action: InspectorControlAction::DeleteSelectedRegion,
        });
        controls.push(PanelControl {
            id: "sel.close".into(),
            rect: RectF {
                x: ix + iw * 0.60,
                y,
                width: iw * 0.40,
                height: 32.0,
            },
            kind: PanelControlKind::PillButton,
            label: state.tr("common.actions.done", "Done").to_string(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::ClearSelection,
        });
        y += 40.0;
        let content_h = (y - start_y + 18.0).max(0.0);
        let max_scroll = (content_h - body_rect.height).max(0.0);
        let scroll = state.inspector_scroll_y.clamp(0.0, max_scroll);
        if scroll > 0.0 {
            for ctrl in &mut controls {
                ctrl.rect.y -= scroll;
            }
        }
        return (controls, content_h);
    }

    match state.facet {
        InspectorFacet::Effects => {
            controls.push(PanelControl {
                id: "fx.bg.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.background.title", "Background").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            // Segmented Image | Gradient | Color tabs
            let tw = (iw - 6.0) / 3.0;
            for (i, (tab, key, fb)) in [
                (BgTabKind::Image, "settings.background.image", "Image"),
                (BgTabKind::Gradient, "settings.background.gradient", "Gradient"),
                (BgTabKind::Color, "settings.background.color", "Color"),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("fx.bgtab.{i}"),
                    rect: RectF { x: ix + (i as f32) * (tw + 3.0), y, width: tw, height: 26.0 },
                    kind: PanelControlKind::SegmentedTab,
                    label: state.tr(key, fb).to_string(),
                    value_label: String::new(),
                    active: state.bg_tab == *tab,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetBgTab(*tab),
                });
            }
            y += 32.0;

            // 8-column thumbnail / swatch grid matching RightPanes.tsx (.bgGrid)
            let cols = 8_usize;
            let gap = 5.0_f32;
            let sw = (iw - gap * ((cols - 1) as f32)) / (cols as f32);
            let sh = 24.0_f32;
            let mut grid_count = 0_usize;

            match state.bg_tab {
                BgTabKind::Image => {
                    // Cell 0: Upload custom wallpaper (+)
                    controls.push(PanelControl {
                        id: "fx.wp.upload".into(),
                        rect: RectF { x: ix, y, width: sw, height: sh },
                        kind: PanelControlKind::Swatch,
                        label: state
                            .tr("settings.background.uploadCustom", "Upload image")
                            .to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::UploadPlus,
                        action: InspectorControlAction::UploadCustomWallpaper,
                    });
                    grid_count += 1;

                    for custom in &state.custom_wallpapers {
                        let col = grid_count % cols;
                        let row = grid_count / cols;
                        controls.push(PanelControl {
                            id: format!("fx.wp.custom.{grid_count}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + gap),
                                y: y + (row as f32) * (sh + gap),
                                width: sw,
                                height: sh,
                            },
                            kind: PanelControlKind::Swatch,
                            label: state
                                .tr("settings.background.customWallpaper", "Custom wallpaper")
                                .to_string(),
                            value_label: String::new(),
                            active: state.wallpaper_value == *custom,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::CustomImage(custom.clone()),
                            action: InspectorControlAction::SelectCustomWallpaper(custom.clone()),
                        });
                        grid_count += 1;
                    }

                    for &wp_num in &crate::bitmap_cache::WALLPAPER_ORDER {
                        let col = grid_count % cols;
                        let row = grid_count / cols;
                        let suffix = format!("/wallpaper{wp_num}.jpg");
                        controls.push(PanelControl {
                            id: format!("fx.wp.{wp_num}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + gap),
                                y: y + (row as f32) * (sh + gap),
                                width: sw,
                                height: sh,
                            },
                            kind: PanelControlKind::Swatch,
                            label: format!("Wallpaper {wp_num}"),
                            value_label: String::new(),
                            active: state.wallpaper_value.ends_with(&suffix),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::WallpaperThumb(wp_num),
                            action: InspectorControlAction::SelectWallpaperNum(wp_num),
                        });
                        grid_count += 1;
                    }
                }
                BgTabKind::Gradient => {
                    for (idx, &(css, c1, c2)) in GRAD_PRESETS.iter().enumerate() {
                        let col = idx % cols;
                        let row = idx / cols;
                        controls.push(PanelControl {
                            id: format!("fx.grad.{idx}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + gap),
                                y: y + (row as f32) * (sh + gap),
                                width: sw,
                                height: sh,
                            },
                            kind: PanelControlKind::Swatch,
                            label: format!("Gradient {}", idx + 1),
                            value_label: String::new(),
                            active: state.wallpaper_value == css,
                            slider_frac: 0.0,
                            swatch_colors: Some([c1, c2]),
                            visual: ControlVisual::GradientSwatch(c1, c2),
                            action: InspectorControlAction::SelectGradientPreset(idx),
                        });
                        grid_count += 1;
                    }
                }
                BgTabKind::Color => {
                    for (idx, &(hex_str, hex_u32)) in COLOR_PALETTE.iter().enumerate() {
                        let col = idx % cols;
                        let row = idx / cols;
                        controls.push(PanelControl {
                            id: format!("fx.color.{idx}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + gap),
                                y: y + (row as f32) * (sh + gap),
                                width: sw,
                                height: sh,
                            },
                            kind: PanelControlKind::Swatch,
                            label: hex_str.to_string(),
                            value_label: String::new(),
                            active: state.wallpaper_value.eq_ignore_ascii_case(hex_str),
                            slider_frac: 0.0,
                            swatch_colors: Some([hex_u32, hex_u32]),
                            visual: ControlVisual::SolidSwatch(hex_u32),
                            action: InspectorControlAction::SelectSolidColor(idx),
                        });
                        grid_count += 1;
                    }
                }
            }
            let grid_rows = grid_count.div_ceil(cols).max(1);
            y += (grid_rows as f32) * (sh + gap) + 6.0;

            // Animation (shown for image / gradient wallpapers, matching RightPanes.tsx)
            if state.bg_tab != BgTabKind::Color && !state.wallpaper_value.starts_with('#') {
                controls.push(PanelControl {
                    id: "fx.motion.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr("settings.background.motion", "Animation").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 20.0;

                let mw = (iw - 15.0) / 4.0;
                for (i, (mot, key, fb)) in [
                    (WallpaperMotionKind::None, "settings.background.motionNone", "None"),
                    (WallpaperMotionKind::Drift, "settings.background.motionDrift", "Drift"),
                    (WallpaperMotionKind::Aurora, "settings.background.motionAurora", "Aurora"),
                    (WallpaperMotionKind::Waves, "settings.background.motionWaves", "Waves"),
                ]
                .iter()
                .enumerate()
                {
                    controls.push(PanelControl {
                        id: format!("fx.motion.{i}"),
                        rect: RectF {
                            x: ix + (i as f32) * (mw + 5.0),
                            y,
                            width: mw,
                            height: 25.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: state.tr(key, fb).to_string(),
                        value_label: String::new(),
                        active: state.wallpaper_motion == *mot,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetWallpaperMotion(*mot),
                    });
                }
                y += 32.0;
            }

            // Blur background slider
            controls.push(PanelControl {
                id: "fx.blur".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.effects.blurBg", "Blur background").to_string(),
                value_label: format!("{}%", state.bg_blur_pct.round() as i32),
                active: false,
                slider_frac: (state.bg_blur_pct / 100.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetBgBlur(state.bg_blur_pct),
            });
            y += 42.0;

            // Frame section header
            controls.push(PanelControl {
                id: "fx.frame.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.frame", "Frame").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            // Format header + auto resolution readout (e.g. "960×602")
            controls.push(PanelControl {
                id: "fx.format.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.format", "Format").to_string(),
                value_label: if state.aspect_ratio.eq_ignore_ascii_case("auto") {
                    state.auto_dims_label()
                } else {
                    state.aspect_ratio.clone()
                },
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 20.0;

            // 4x2 Aspect ratio presets grid matching RightPanes.tsx
            let rw = (iw - 15.0) / 4.0;
            for (i, &r) in ASPECT_PRESETS.iter().enumerate() {
                let col = i % 4;
                let row = i / 4;
                controls.push(PanelControl {
                    id: format!("fx.ratio.{r}"),
                    rect: RectF {
                        x: ix + (col as f32) * (rw + 5.0),
                        y: y + (row as f32) * 30.0,
                        width: rw,
                        height: 25.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: r.to_string(),
                    value_label: String::new(),
                    active: state.aspect_ratio.eq_ignore_ascii_case(r),
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetAspectRatio(r.to_string()),
                });
            }
            y += 64.0;

            // Original clip format row
            if let Some((orig_token, orig_label)) = state.original_format_info() {
                controls.push(PanelControl {
                    id: "fx.orig.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr("settings.effects.formatOriginal", "Original").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 20.0;
                controls.push(PanelControl {
                    id: "fx.orig.0".into(),
                    rect: RectF { x: ix, y, width: (iw * 0.54).max(118.0), height: 26.0 },
                    kind: PanelControlKind::PillButton,
                    label: orig_label,
                    value_label: String::new(),
                    active: state.aspect_ratio == orig_token,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetAspectRatio(orig_token),
                });
                y += 34.0;
            }

            // Frame style tiles (5 options: None, Window, Browser, Laptop, Phone)
            let frame_label = match state.frame_style {
                FrameStyleKind::None => state.tr("settings.effects.frameNone", "None"),
                FrameStyleKind::Window => state.tr("settings.effects.frameWindow", "Window"),
                FrameStyleKind::Browser => state.tr("settings.effects.frameBrowser", "Browser"),
                FrameStyleKind::Laptop => state.tr("settings.effects.frameLaptop", "Laptop"),
                FrameStyleKind::Phone => state.tr("settings.effects.framePhone", "Phone"),
            };
            controls.push(PanelControl {
                id: "fx.framestyle.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.frameStyle", "Frame style").to_string(),
                value_label: frame_label.to_string(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;

            let fw = (iw - 20.0) / 5.0;
            for (i, (style_kind, icon, lbl)) in [
                (FrameStyleKind::None, crate::lucide_data::VectorIcon::SquareDashed, "None"),
                (FrameStyleKind::Window, crate::lucide_data::VectorIcon::AppWindow, "Window"),
                (FrameStyleKind::Browser, crate::lucide_data::VectorIcon::Monitor, "Browser"),
                (FrameStyleKind::Laptop, crate::lucide_data::VectorIcon::Laptop, "Laptop"),
                (FrameStyleKind::Phone, crate::lucide_data::VectorIcon::Smartphone, "Phone"),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("fx.frame.{i}"),
                    rect: RectF { x: ix + (i as f32) * (fw + 5.0), y, width: fw, height: 34.0 },
                    kind: PanelControlKind::PillButton,
                    label: (*lbl).to_string(),
                    value_label: String::new(),
                    active: state.frame_style == *style_kind,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::FrameTile(*icon),
                    action: InspectorControlAction::SetFrameStyle(*style_kind),
                });
            }
            y += 42.0;

            if state.frame_style != FrameStyleKind::None {
                controls.push(PanelControl {
                    id: "fx.frametheme.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr("settings.effects.frameTheme", "Frame theme").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 20.0;
                let btw = (iw - 6.0) / 2.0;
                for (i, (ft, lbl)) in [
                    (FrameThemeKind::Dark, state.tr("editor.topbar.dark", "Dark")),
                    (FrameThemeKind::Light, state.tr("editor.topbar.light", "Light")),
                ]
                .iter()
                .enumerate()
                {
                    controls.push(PanelControl {
                        id: format!("fx.ftheme.{i}"),
                        rect: RectF { x: ix + (i as f32) * (btw + 6.0), y, width: btw, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: (*lbl).to_string(),
                        value_label: String::new(),
                        active: state.frame_theme == *ft,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetFrameTheme(*ft),
                    });
                }
                y += 34.0;
            }

            // Shadow section
            controls.push(PanelControl {
                id: "fx.shadow.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.shadow", "Shadow").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 20.0;
            let shw = (iw - 15.0) / 4.0;
            for (i, (sh, key, fb)) in [
                (ShadowLevelKind::None, "settings.effects.shadowNone", "None"),
                (ShadowLevelKind::Light, "settings.effects.shadowLight", "Light"),
                (ShadowLevelKind::Medium, "settings.effects.shadowMedium", "Medium"),
                (ShadowLevelKind::Strong, "settings.effects.shadowStrong", "Strong"),
            ]
            .iter()
            .enumerate()
            {
                controls.push(PanelControl {
                    id: format!("fx.shadow.{i}"),
                    rect: RectF { x: ix + (i as f32) * (shw + 5.0), y, width: shw, height: 25.0 },
                    kind: PanelControlKind::PillButton,
                    label: state.tr(key, fb).to_string(),
                    value_label: String::new(),
                    active: state.shadow_level == *sh,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetShadowLevel(*sh),
                });
            }
            y += 34.0;

            // Padding slider (0..100%)
            controls.push(PanelControl {
                id: "fx.padding".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.effects.padding", "Padding").to_string(),
                value_label: format!("{}%", state.padding_pct.round() as i32),
                active: false,
                slider_frac: (state.padding_pct / 100.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetPadding(state.padding_pct),
            });
            y += 40.0;

            // Roundness slider (shown when padding > 0 or framed)
            if state.padding_pct > 0.0 || state.frame_style != FrameStyleKind::None {
                controls.push(PanelControl {
                    id: "fx.roundness".into(),
                    rect: RectF { x: ix, y, width: iw, height: 34.0 },
                    kind: PanelControlKind::Slider,
                    label: state.tr("settings.effects.roundness", "Roundness").to_string(),
                    value_label: format!("{}px", state.roundness_px.round() as i32),
                    active: false,
                    slider_frac: (state.roundness_px / 48.0).clamp(0.0, 1.0),
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::SetRoundness(state.roundness_px),
                });
                y += 40.0;
            }

            // Motion section
            controls.push(PanelControl {
                id: "fx.motionblur.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.effects.motion", "Motion").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 20.0;
            controls.push(PanelControl {
                id: "fx.motionblur".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.effects.motionBlur", "Motion blur").to_string(),
                value_label: format!("{}%", state.motion_blur_pct.round() as i32),
                active: false,
                slider_frac: (state.motion_blur_pct / 100.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetMotionBlur(state.motion_blur_pct),
            });
            y += 44.0;
        }
        InspectorFacet::Layout => {
            // 1. Layout Preset (5 visual tiles: PiP | Dual | Stack | Cam | Off)
            controls.push(PanelControl {
                id: "lay.preset.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr_bi("settings.layout.title", "Layout", "Disposition").to_string(),
                value_label: state.cam_layout_preset.as_str().into(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            let presets = [
                (CamLayoutPreset::PictureInPicture, "PiP"),
                (CamLayoutPreset::DualFrame, "Dual"),
                (CamLayoutPreset::VerticalStack, "Stack"),
                (CamLayoutPreset::CameraOnly, "Cam"),
                (CamLayoutPreset::NoWebcam, "Off"),
            ];
            let pw = (iw - 16.0) / 5.0;
            for (idx, (preset, short_lbl)) in presets.iter().enumerate() {
                controls.push(PanelControl {
                    id: format!("lay.preset.{idx}"),
                    rect: RectF {
                        x: ix + (idx as f32) * (pw + 4.0),
                        y,
                        width: pw,
                        height: 44.0,
                    },
                    kind: PanelControlKind::LayoutPresetTile,
                    label: (*short_lbl).to_string(),
                    value_label: String::new(),
                    active: state.cam_layout_preset == *preset,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::CamPreset(*preset),
                    action: InspectorControlAction::SetCamPreset(*preset),
                });
            }
            y += 52.0;

            if state.cam_layout_preset != CamLayoutPreset::NoWebcam {
                let is_pip = state.cam_layout_preset == CamLayoutPreset::PictureInPicture;
                // 2. Mirror webcam & Shrink on zoom
                controls.push(PanelControl {
                    id: "lay.mirror".into(),
                    rect: RectF { x: ix, y, width: iw, height: 32.0 },
                    kind: PanelControlKind::ToggleRow,
                    label: state.tr("settings.layout.mirrorWebcam", "Mirror webcam").to_string(),
                    value_label: if state.cam_mirror { "On" } else { "Off" }.into(),
                    active: state.cam_mirror,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ToggleCamMirror,
                });
                y += 36.0;

                if is_pip {
                    controls.push(PanelControl {
                        id: "lay.reactive".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: state.tr_bi("settings.layout.reactiveZoom", "Shrink on zoom", "Réduire au zoom").to_string(),
                        value_label: if state.cam_reactive_zoom { "On" } else { "Off" }.into(),
                        active: state.cam_reactive_zoom,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleCamReactiveZoom,
                    });
                    y += 38.0;
                }

                // 3. Interactive WebcamFraming widget (`RightPanes.tsx`)
                let zoom_pct = (100.0 / state.cam_crop_size.clamp(WEBCAM_MIN_CROP_SIZE, 1.0)).round() as i32;
                let is_cropped = state.cam_crop_size < 0.995;
                let hdr_w = if is_cropped { iw - 58.0 } else { iw };
                controls.push(PanelControl {
                    id: "lay.framing.hdr".into(),
                    rect: RectF { x: ix, y, width: hdr_w, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr_bi("settings.layout.framing", "Framing", "Cadrage").to_string(),
                    value_label: format!("{zoom_pct}%"),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                if is_cropped {
                    controls.push(PanelControl {
                        id: "lay.framing.reset".into(),
                        rect: RectF { x: ix + iw - 52.0, y: y - 2.0, width: 52.0, height: 22.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr("common.actions.reset", "Reset").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ResetCamFraming,
                    });
                }
                y += 22.0;
                let box_h = (iw * 9.0 / 16.0).clamp(108.0, 140.0);
                controls.push(PanelControl {
                    id: "lay.framing.box".into(),
                    rect: RectF { x: ix, y, width: iw, height: box_h },
                    kind: PanelControlKind::WebcamFramingBox,
                    label: state.tr_bi(
                        "settings.layout.framingHint",
                        "Drag to frame, pull a corner to zoom",
                        "Glisser pour cadrer, tirer un coin pour zoomer",
                    ).to_string(),
                    value_label: format!("{zoom_pct}%"),
                    active: is_cropped,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += box_h + 10.0;

                // 4. Camera Background (AI ONNX Segmentation: None | Remove | Blur | Custom)
                controls.push(PanelControl {
                    id: "lay.bg.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr_bi("settings.layout.cameraBackground", "Background", "Arrière-plan caméra").to_string(),
                    value_label: if state.onnx_ready { "ONNX OK".into() } else { "ONNX off".into() },
                    active: state.onnx_ready,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 22.0;
                let bw = (iw - 15.0) / 4.0;
                for (bi, (mode, label)) in [
                    (CamBackgroundMode::None, state.tr_bi("settings.layout.bgOff", "Off", "Aucun")),
                    (CamBackgroundMode::Transparent, state.tr_bi("settings.layout.bgRemove", "Remove", "Détourer")),
                    (CamBackgroundMode::Blur, state.tr_bi("settings.layout.bgBlur", "Blur", "Flouter")),
                    (CamBackgroundMode::Custom, state.tr_bi("settings.layout.bgCustom", "Custom", "Perso")),
                ]
                .iter()
                .enumerate()
                {
                    controls.push(PanelControl {
                        id: format!("lay.bg.{bi}"),
                        rect: RectF {
                            x: ix + (bi as f32) * (bw + 5.0),
                            y,
                            width: bw,
                            height: 46.0,
                        },
                        kind: PanelControlKind::CamBgModeTile,
                        label: (*label).to_string(),
                        value_label: String::new(),
                        active: state.cam_bg_mode == *mode,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::CamBgMode(*mode),
                        action: InspectorControlAction::SetCamBgMode(*mode),
                    });
                }
                y += 54.0;

                if state.cam_bg_mode == CamBackgroundMode::Blur {
                    controls.push(PanelControl {
                        id: "lay.bg.blur".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr_bi("settings.layout.blurIntensity", "Blur intensity", "Intensité du flou").to_string(),
                        value_label: format!("{}%", state.cam_blur_intensity_pct.round() as i32),
                        active: false,
                        slider_frac: (state.cam_blur_intensity_pct / 100.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCamBlurIntensity(state.cam_blur_intensity_pct),
                    });
                    y += 40.0;
                } else if state.cam_bg_mode == CamBackgroundMode::Custom {
                    let sw = (iw - 35.0) / 8.0;
                    for (si, &(_, hex_u32)) in COLOR_PALETTE.iter().take(8).enumerate() {
                        let hex_str = COLOR_PALETTE[si].0;
                        controls.push(PanelControl {
                            id: format!("lay.bg.swatch.{si}"),
                            rect: RectF {
                                x: ix + (si as f32) * (sw + 5.0),
                                y,
                                width: sw,
                                height: 22.0,
                            },
                            kind: PanelControlKind::Swatch,
                            label: hex_str.to_string(),
                            value_label: String::new(),
                            active: state.cam_custom_bg.eq_ignore_ascii_case(hex_str),
                            slider_frac: 0.0,
                            swatch_colors: Some([hex_u32, hex_u32]),
                            visual: ControlVisual::SolidSwatch(hex_u32),
                            action: InspectorControlAction::SetCamCustomBg(hex_str.to_string()),
                        });
                    }
                    y += 28.0;
                    let img_lbl = if !state.cam_custom_bg.is_empty() && !state.cam_custom_bg.starts_with('#') {
                        state
                            .cam_custom_bg
                            .rsplit(['\\', '/'])
                            .next()
                            .unwrap_or("Custom image")
                            .to_string()
                    } else {
                        String::new()
                    };
                    controls.push(PanelControl {
                        id: "lay.bg.chooseImg".into(),
                        rect: RectF { x: ix, y, width: iw, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr_bi("settings.layout.chooseBgImage", "Choose image...", "Choisir une image...").to_string(),
                        value_label: img_lbl,
                        active: !state.cam_custom_bg.is_empty() && !state.cam_custom_bg.starts_with('#'),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::UploadPlus,
                        action: InspectorControlAction::UploadCustomCamBg,
                    });
                    y += 32.0;
                }

                // 5. PiP-specific properties: Shadow (hidden on Transparent cutout), Shape, Roundness, Size, 3x3 Anchor Grid
                if is_pip {
                    if state.cam_bg_mode != CamBackgroundMode::Transparent {
                        controls.push(PanelControl {
                            id: "lay.shadow.hdr".into(),
                            rect: RectF { x: ix, y, width: iw, height: 18.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: state.tr("settings.effects.shadow", "Shadow").to_string(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += 20.0;
                        let sw = (iw - 12.0) / 4.0;
                        for (si, (lvl, lbl)) in [
                            (ShadowLevelKind::None, "None"),
                            (ShadowLevelKind::Light, "Light"),
                            (ShadowLevelKind::Medium, "Med"),
                            (ShadowLevelKind::Strong, "Strong"),
                        ]
                        .iter()
                        .enumerate()
                        {
                            controls.push(PanelControl {
                                id: format!("lay.shadow.{si}"),
                                rect: RectF { x: ix + (si as f32) * (sw + 4.0), y, width: sw, height: 26.0 },
                                kind: PanelControlKind::PillButton,
                                label: (*lbl).to_string(),
                                value_label: String::new(),
                                active: state.cam_shadow_level == *lvl,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SetCamShadow(*lvl),
                            });
                        }
                        y += 34.0;
                    }

                    controls.push(PanelControl {
                        id: "lay.shape.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr_bi("settings.layout.shape", "Shape", "Forme").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 20.0;
                    let shw = (iw - 8.0) * 0.5;
                    for (si, (shape, lbl)) in [
                        (CamMaskShape::Square, state.tr_bi("settings.layout.shapeSquare", "Square", "Carré")),
                        (CamMaskShape::Rectangle, state.tr_bi("settings.layout.shapeOriginal", "Original", "Original")),
                    ]
                    .iter()
                    .enumerate()
                    {
                        controls.push(PanelControl {
                            id: format!("lay.shape.{si}"),
                            rect: RectF { x: ix + (si as f32) * (shw + 8.0), y, width: shw, height: 32.0 },
                            kind: PanelControlKind::PillButton,
                            label: (*lbl).to_string(),
                            value_label: String::new(),
                            active: state.cam_mask_shape == *shape,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::CamShape(*shape),
                            action: InspectorControlAction::SetCamShape(*shape),
                        });
                    }
                    y += 38.0;

                    controls.push(PanelControl {
                        id: "lay.roundness".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr("settings.effects.roundness", "Roundness").to_string(),
                        value_label: format!("{}%", state.cam_roundness_pct.round() as i32),
                        active: false,
                        slider_frac: (state.cam_roundness_pct / 100.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCamRoundness(state.cam_roundness_pct),
                    });
                    y += 40.0;

                    controls.push(PanelControl {
                        id: "lay.size".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr("settings.layout.webcamSize", "Size").to_string(),
                        value_label: format!("{}%", state.cam_size_pct.round() as i32),
                        active: false,
                        slider_frac: ((state.cam_size_pct - 12.0) / 38.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCamSize(state.cam_size_pct),
                    });
                    y += 42.0;

                    controls.push(PanelControl {
                        id: "lay.anchor.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.layout.webcamPosition", "Position").to_string(),
                        value_label: state.cam_anchor.as_str().into(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    // 3x3 anchor grid centered (cell size 38x26)
                    let cell_w = ((iw - 12.0) / 3.0).min(56.0);
                    let cell_h = 26.0_f32;
                    let grid_w = cell_w * 3.0 + 12.0;
                    let gx0 = ix + (iw - grid_w) * 0.5;
                    let anchor_slots: [(usize, usize, Option<CamAnchorKind>); 9] = [
                        (0, 0, Some(CamAnchorKind::TopLeft)),
                        (1, 0, Some(CamAnchorKind::Top)),
                        (2, 0, Some(CamAnchorKind::TopRight)),
                        (0, 1, Some(CamAnchorKind::Left)),
                        (1, 1, None),
                        (2, 1, Some(CamAnchorKind::Right)),
                        (0, 2, Some(CamAnchorKind::BottomLeft)),
                        (1, 2, Some(CamAnchorKind::Bottom)),
                        (2, 2, Some(CamAnchorKind::BottomRight)),
                    ];
                    for (col, row, maybe_anchor) in anchor_slots {
                        let cx = gx0 + (col as f32) * (cell_w + 6.0);
                        let cy = y + (row as f32) * (cell_h + 5.0);
                        if let Some(anc) = maybe_anchor {
                            controls.push(PanelControl {
                                id: format!("lay.anchor.{}", anc.as_str()),
                                rect: RectF { x: cx, y: cy, width: cell_w, height: cell_h },
                                kind: PanelControlKind::AnchorCell,
                                label: anc.as_str().into(),
                                value_label: String::new(),
                                active: state.cam_anchor == anc,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::CamAnchor(anc),
                                action: InspectorControlAction::SetCamAnchor(anc),
                            });
                        }
                    }
                    y += cell_h * 3.0 + 18.0;
                }
            }
        }
        InspectorFacet::Audio => {
            let db_val = if state.output_gain_pct <= 1.0 {
                -60.0_f32
            } else {
                20.0 * (state.output_gain_pct / 100.0).log10()
            };
            let gain_label = if db_val.abs() < 0.05 {
                "0.0 dB".to_string()
            } else {
                format!("{db_val:+.1} dB")
            };
            controls.push(PanelControl {
                id: "aud.gain".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.audio.outputGain", "Volume").to_string(),
                value_label: gain_label,
                active: false,
                slider_frac: (state.output_gain_pct / 200.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetOutputGain(state.output_gain_pct),
            });
            y += 42.0;
            controls.push(PanelControl {
                id: "aud.mute".into(),
                rect: RectF { x: ix, y, width: iw, height: 36.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.audio.muteRecording", "Mute recording").to_string(),
                value_label: if state.mute_recording {
                    state.tr("editor.rec.on", "On")
                } else {
                    state.tr("editor.rec.off", "Off")
                }
                .to_string(),
                active: state.mute_recording,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleMuteRecording,
            });
            y += 44.0;
            controls.push(PanelControl {
                id: "aud.enhance".into(),
                rect: RectF { x: ix, y, width: iw, height: 36.0 },
                kind: PanelControlKind::ToggleRow,
                label: state
                    .tr_bi("settings.audio.voiceEnhance", "Studio AI Voice Enhance", "Amélioration voix IA")
                    .to_string(),
                value_label: if state.voice_enhance_enabled {
                    state.tr("editor.rec.on", "On")
                } else {
                    state.tr("editor.rec.off", "Off")
                }
                .to_string(),
                active: state.voice_enhance_enabled,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleVoiceEnhance,
            });
            y += 44.0;
            controls.push(PanelControl {
                id: "aud.reset".into(),
                rect: RectF { x: ix, y, width: iw, height: 30.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("settings.audio.resetAudio", "Reset audio").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ResetAudio,
            });
            y += 40.0;
            controls.push(PanelControl {
                id: "aud.tts.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 20.0 },
                kind: PanelControlKind::SectionHeader,
                label: state
                    .tr_bi("settings.audio.ttsProvider", "Voiceover TTS Provider", "Voix off TTS")
                    .to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 24.0;
            controls.push(PanelControl {
                id: "aud.tts.prov".into(),
                rect: RectF { x: ix, y, width: iw, height: 30.0 },
                kind: PanelControlKind::PillButton,
                label: TTS_PROVIDERS[state.tts_provider_idx].to_string(),
                value_label: "Switch".into(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::CycleTtsProvider,
            });
            y += 38.0;
            controls.push(PanelControl {
                id: "aud.tts.gen".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("timeline.audio.addVoiceover", "Generate Voiceover").to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::GenerateVoiceover,
            });
            y += 40.0;
            controls.push(PanelControl {
                id: "aud.vo.rec".into(),
                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: if state.voiceover_recording {
                    state
                        .tr_bi("timeline.audio.stopVoiceover", "Stop mic recording ●", "Arrêter micro ●")
                        .to_string()
                } else {
                    state
                        .tr_bi("timeline.audio.recordVoiceover", "Record voiceover (V)", "Enregistrer voix off (V)")
                        .to_string()
                },
                value_label: if state.voiceover_recording {
                    "REC".into()
                } else {
                    "WAV".into()
                },
                active: state.voiceover_recording,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::RecordVoiceoverToggle,
            });
            y += 38.0;
        }
        InspectorFacet::Cursor => {
            controls.push(PanelControl {
                id: "cur.show".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.show", "Show cursor").to_string(),
                value_label: if state.cursor_visible { "On" } else { "Off" }.into(),
                active: state.cursor_visible,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleShowCursor,
            });
            y += 40.0;
            controls.push(PanelControl {
                id: "cur.autoHide".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state
                    .tr("settings.cursor.autoHide", "Auto-hide when inactive")
                    .to_string(),
                value_label: if state.cursor_auto_hide { "On" } else { "Off" }.into(),
                active: state.cursor_auto_hide,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleCursorAutoHide,
            });
            y += 42.0;
            controls.push(PanelControl {
                id: "cur.styleHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.cursor.style", "Cursor style").to_string(),
                value_label: state.cursor_theme.clone(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            let tcols = 4_usize;
            let tgap = 6.0_f32;
            let tw = (iw - (tcols as f32 - 1.0) * tgap) / (tcols as f32);
            let th = 44.0_f32;
            for (ti, &(theme_id, theme_label)) in crate::settings_store::CURSOR_THEME_IDS.iter().enumerate() {
                let col = ti % tcols;
                let row = ti / tcols;
                let short_lbl = theme_label.split_whitespace().next().unwrap_or(theme_id);
                controls.push(PanelControl {
                    id: format!("cur.theme.{theme_id}"),
                    rect: RectF {
                        x: ix + (col as f32) * (tw + tgap),
                        y: y + (row as f32) * (th + tgap),
                        width: tw,
                        height: th,
                    },
                    kind: PanelControlKind::Swatch,
                    label: short_lbl.into(),
                    value_label: theme_id.into(),
                    active: state.cursor_theme == theme_id,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::CursorThemeThumb(theme_id),
                    action: InspectorControlAction::SelectCursorTheme(theme_id),
                });
            }
            let trows = crate::settings_store::CURSOR_THEME_IDS.len().div_ceil(tcols);
            y += (trows as f32) * (th + tgap) + 6.0;

            controls.push(PanelControl {
                id: "cur.size".into(),
                rect: RectF { x: ix, y, width: iw - 30.0, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.cursor.size", "Cursor size").to_string(),
                value_label: format!("{:.2}×", state.cursor_size_pct / 50.0),
                active: false,
                slider_frac: ((state.cursor_size_pct - 60.0) / 120.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetCursorSize(state.cursor_size_pct),
            });
            controls.push(PanelControl {
                id: "cur.size.reset".into(),
                rect: RectF { x: ix + iw - 24.0, y: y + 6.0, width: 24.0, height: 22.0 },
                kind: PanelControlKind::PillButton,
                label: "↺".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ResetCursorSize,
            });
            y += 42.0;
            controls.push(PanelControl {
                id: "cur.smooth".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.smoothing", "Smoothing").to_string(),
                value_label: if state.cursor_smoothing { "On" } else { "Off" }.into(),
                active: state.cursor_smoothing,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleCursorSmooth,
            });
            y += 40.0;
            controls.push(PanelControl {
                id: "cur.bounce".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.clickBounce", "Click bounce").to_string(),
                value_label: if state.cursor_click_bounce { "On" } else { "Off" }.into(),
                active: state.cursor_click_bounce,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleClickBounce,
            });
            y += 40.0;
            controls.push(PanelControl {
                id: "cur.3d".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.3d", "3D cursor").to_string(),
                value_label: if state.cursor_3d { "On" } else { "Off" }.into(),
                active: state.cursor_3d,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleCursor3d,
            });
            y += 40.0;
            controls.push(PanelControl {
                id: "cur.impact".into(),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::ToggleRow,
                label: state.tr("settings.cursor.clickImpact", "Click impact").to_string(),
                value_label: if state.click_impact { "On" } else { "Off" }.into(),
                active: state.click_impact,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ToggleClickImpact,
            });
            y += 42.0;
            controls.push(PanelControl {
                id: "cur.blur".into(),
                rect: RectF { x: ix, y, width: iw - 30.0, height: 34.0 },
                kind: PanelControlKind::Slider,
                label: state.tr("settings.cursor.motionBlur", "Motion blur").to_string(),
                value_label: format!("{}%", state.cursor_motion_blur_pct.round() as i32),
                active: false,
                slider_frac: (state.cursor_motion_blur_pct / 100.0).clamp(0.0, 1.0),
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetCursorMotionBlur(state.cursor_motion_blur_pct),
            });
            controls.push(PanelControl {
                id: "cur.blur.reset".into(),
                rect: RectF { x: ix + iw - 24.0, y: y + 6.0, width: 24.0, height: 22.0 },
                kind: PanelControlKind::PillButton,
                label: "↺".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ResetCursorMotionBlur,
            });
            y += 42.0;
        }
        InspectorFacet::Transcript => {
            let sub_w = (iw - 6.0) * 0.5;
            controls.push(PanelControl {
                id: "transcript.tab.transcript".into(),
                rect: RectF { x: ix, y, width: sub_w, height: 28.0 },
                kind: PanelControlKind::SegmentedTab,
                label: state.tr("settings.facets.transcript", "Transcript").to_string(),
                value_label: String::new(),
                active: state.transcript_subtab == TranscriptSubtab::Transcript,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetTranscriptSubtab(TranscriptSubtab::Transcript),
            });
            controls.push(PanelControl {
                id: "transcript.tab.captions".into(),
                rect: RectF { x: ix + sub_w + 6.0, y, width: sub_w, height: 28.0 },
                kind: PanelControlKind::SegmentedTab,
                label: state.tr("settings.captions.title", "Captions").to_string(),
                value_label: String::new(),
                active: state.transcript_subtab == TranscriptSubtab::Captions,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetTranscriptSubtab(TranscriptSubtab::Captions),
            });
            y += 36.0;

            match state.transcript_subtab {
                TranscriptSubtab::Transcript => {
                    if crate::transcript_ops::has_voiceover_lane(&state.doc) {
                        let lw = (iw - 6.0) * 0.5;
                        controls.push(PanelControl {
                            id: "tr.lane.rec".into(),
                            rect: RectF { x: ix, y, width: lw, height: 26.0 },
                            kind: PanelControlKind::SegmentedTab,
                            label: "Recording".into(),
                            value_label: String::new(),
                            active: state.caption_settings.caption_lane != "voiceover",
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionLane("recording"),
                        });
                        controls.push(PanelControl {
                            id: "tr.lane.vo".into(),
                            rect: RectF { x: ix + lw + 6.0, y, width: lw, height: 26.0 },
                            kind: PanelControlKind::SegmentedTab,
                            label: "Voiceover".into(),
                            value_label: String::new(),
                            active: state.caption_settings.caption_lane == "voiceover",
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionLane("voiceover"),
                        });
                        y += 32.0;
                    }

                    let bw = (iw - 6.0) * 0.5;
                    controls.push(PanelControl {
                        id: "tr.transcribeNow".into(),
                        rect: RectF { x: ix, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state.tr("settings.transcript.transcribeNow", "Transcribe").to_string(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::TranscribeActiveClip,
                    });
                    controls.push(PanelControl {
                        id: "tr.genVoiceover".into(),
                        rect: RectF { x: ix + bw + 6.0, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: format!("TTS ({})", TTS_PROVIDERS[state.tts_provider_idx]),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::GenerateVoiceover,
                    });
                    y += 36.0;

                    let tw = (iw - 12.0) / 3.0;
                    controls.push(PanelControl {
                        id: "tr.cutSilences".into(),
                        rect: RectF { x: ix, y, width: tw, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Cut pauses".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CutTranscriptSilences,
                    });
                    controls.push(PanelControl {
                        id: "tr.cutFillers".into(),
                        rect: RectF { x: ix + tw + 6.0, y, width: tw, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Cut fillers".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CutTranscriptFillers,
                    });
                    controls.push(PanelControl {
                        id: "tr.insertWord".into(),
                        rect: RectF { x: ix + (tw + 6.0) * 2.0, y, width: tw, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: "+ Word".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::InsertSynthWord,
                    });
                    y += 32.0;

                    let words = crate::transcript_ops::build_transcript_words(
                        &state.doc,
                        &state.caption_settings.caption_lane,
                    );
                    if let Some(sel_id) = state.selected_transcript_word_id.as_deref() {
                        let is_trimmed = words
                            .iter()
                            .find(|w| w.word_id == sel_id)
                            .is_some_and(|w| w.trimmed);
                        controls.push(PanelControl {
                            id: "tr.sel.cutRestore".into(),
                            rect: RectF { x: ix, y, width: bw, height: 26.0 },
                            kind: PanelControlKind::PillButton,
                            label: if is_trimmed { "Restore word" } else { "Cut word (Del)" }.into(),
                            value_label: String::new(),
                            active: is_trimmed,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ToggleTrimSelectedWord,
                        });
                        controls.push(PanelControl {
                            id: "tr.sel.editWord".into(),
                            rect: RectF { x: ix + bw + 6.0, y, width: bw, height: 26.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Edit word".into(),
                            value_label: String::new(),
                            active: state.focused_input == Some(InputFocusTarget::TranscriptWordEdit),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::StartEditSelectedWord,
                        });
                        y += 32.0;
                    }

                    if state.focused_input == Some(InputFocusTarget::TranscriptWordEdit) {
                        controls.push(PanelControl {
                            id: "tr.wordEdit".into(),
                            rect: RectF { x: ix, y, width: iw - 56.0, height: 28.0 },
                            kind: PanelControlKind::TextInput,
                            label: "Word".into(),
                            value_label: state.transcript_word_edit_draft.clone(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::FocusSettingsField(InputFocusTarget::TranscriptWordEdit),
                        });
                        controls.push(PanelControl {
                            id: "tr.wordEdit.ok".into(),
                            rect: RectF { x: ix + iw - 50.0, y, width: 50.0, height: 28.0 },
                            kind: PanelControlKind::ActionButton,
                            label: "Save".into(),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::CommitEditSelectedWord,
                        });
                        y += 34.0;
                    }

                    if words.is_empty() {
                        controls.push(PanelControl {
                            id: "tr.empty".into(),
                            rect: RectF { x: ix, y, width: iw, height: 24.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: state
                                .tr("settings.transcript.noTranscript", "No transcript yet — click Transcribe")
                                .to_string(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += 30.0;
                    } else {
                        controls.push(PanelControl {
                            id: "tr.hint".into(),
                            rect: RectF { x: ix, y, width: iw, height: 18.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: "Click word to seek · Del cuts · Double-click/Edit edits".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += 22.0;
                        let mut cx = ix;
                        let mut cy = y;
                        let active_cue = crate::transcript_ops::active_cue_word_id(&words, state.timeline_sec);
                        for w in &words {
                            let chip_w =
                                ((w.text.chars().count() as f32) * 7.8 + 14.0).clamp(32.0, iw);
                            if cx + chip_w > ix + iw {
                                cx = ix;
                                cy += 28.0;
                            }
                            let is_now = active_cue == Some(w.word_id.as_str());
                            let is_sel =
                                state.selected_transcript_word_id.as_deref() == Some(w.word_id.as_str());
                            let tag = match (w.trimmed, w.is_synth, is_sel) {
                                (true, _, _) => "TRIM",
                                (false, true, _) => "SYNTH",
                                (false, false, true) => "SEL",
                                _ => "OK",
                            };
                            controls.push(PanelControl {
                                id: format!("tr.word.{}", w.word_id),
                                rect: RectF { x: cx, y: cy, width: chip_w, height: 23.0 },
                                kind: PanelControlKind::WordChip,
                                label: w.text.clone(),
                                value_label: format!("{tag}|{:.1}s", w.start_sec),
                                active: is_now,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SelectTranscriptWord(
                                    w.word_id.clone(),
                                    w.start_sec,
                                ),
                            });
                            cx += chip_w + 4.0;
                        }
                        y = cy + 32.0;
                    }
                }
                TranscriptSubtab::Captions => {
                    let cap = &state.caption_settings;
                    let cues = openscreen_core::captions::derive_caption_cues(&state.doc, cap);
                    controls.push(PanelControl {
                        id: "tr.captions".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: state.tr("settings.captions.show", "Show captions").to_string(),
                        value_label: if cap.enabled {
                            format!("On · {} cues", cues.len())
                        } else {
                            "Off".into()
                        },
                        active: cap.enabled,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleCaptions,
                    });
                    y += 42.0;
                    controls.push(PanelControl {
                        id: "cap.style.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.captions.style", "Style").to_string(),
                        value_label: cap
                            .active_style_id()
                            .unwrap_or("custom")
                            .to_string(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    let sw = (iw - 6.0) * 0.5;
                    for (si, &style_name) in CAPTION_STYLES.iter().enumerate() {
                        let col = si % 2;
                        let row = si / 2;
                        controls.push(PanelControl {
                            id: format!("cap.style.{style_name}"),
                            rect: RectF {
                                x: ix + (col as f32) * (sw + 6.0),
                                y: y + (row as f32) * 34.0,
                                width: sw,
                                height: 29.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: style_name.into(),
                            value_label: String::new(),
                            active: cap
                                .active_style_id()
                                .is_some_and(|s| s.eq_ignore_ascii_case(style_name)),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SelectCaptionStyle(si),
                        });
                    }
                    y += 74.0;

                    // Language & Translation row
                    controls.push(PanelControl {
                        id: "cap.lang".into(),
                        rect: RectF { x: ix, y, width: iw, height: 28.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr("settings.captions.displayLanguage", "Display language").to_string(),
                        value_label: format!(
                            "{} ▾",
                            cap.language.as_deref().unwrap_or("Original")
                        ),
                        active: cap.language.is_some(),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CycleCaptionLanguage,
                    });
                    y += 34.0;
                    controls.push(PanelControl {
                        id: "cap.targetLang".into(),
                        rect: RectF { x: ix, y, width: iw * 0.42, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: format!("-> {}", state.caption_target_lang.to_ascii_uppercase()),
                        value_label: "Target".into(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CycleCaptionTargetLang,
                    });
                    controls.push(PanelControl {
                        id: "cap.translate".into(),
                        rect: RectF { x: ix + iw * 0.42 + 6.0, y, width: iw * 0.58 - 6.0, height: 30.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state.tr("settings.captions.translate", "Translate captions").to_string(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::TranslateCaptions,
                    });
                    y += 36.0;
                    if cap.language.is_some() {
                        controls.push(PanelControl {
                            id: "cap.delTrans".into(),
                            rect: RectF { x: ix, y, width: iw, height: 26.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Delete selected translation".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::DeleteCaptionTranslation,
                        });
                        y += 32.0;
                    }

                    // Typography & Plate customization
                    controls.push(PanelControl {
                        id: "cap.font.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "Typography & Plate".into(),
                        value_label: cap.font_family.clone(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    const CAP_FONTS: &[&str] = &["Inter", "Geist", "Oswald", "Georgia"];
                    let fw = (iw - 6.0) * 0.5;
                    for (fi, &fname) in CAP_FONTS.iter().enumerate() {
                        controls.push(PanelControl {
                            id: format!("cap.font.{fname}"),
                            rect: RectF {
                                x: ix + ((fi % 2) as f32) * (fw + 6.0),
                                y: y + ((fi / 2) as f32) * 28.0,
                                width: fw,
                                height: 24.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: fname.into(),
                            value_label: String::new(),
                            active: cap.font_family.eq_ignore_ascii_case(fname),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionFont(fname),
                        });
                    }
                    y += 58.0;
                    controls.push(PanelControl {
                        id: "cap.bold".into(),
                        rect: RectF { x: ix, y, width: iw, height: 30.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: state.tr("settings.captions.bold", "Bold text").to_string(),
                        value_label: if cap.font_weight == "bold" { "Bold" } else { "Regular" }.into(),
                        active: cap.font_weight == "bold",
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleCaptionBold,
                    });
                    y += 36.0;
                    controls.push(PanelControl {
                        id: "cap.fontSize".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr("settings.captions.fontSize", "Font size").to_string(),
                        value_label: format!("{}px", cap.font_size.round() as i32),
                        active: false,
                        slider_frac: ((cap.font_size - openscreen_core::captions::CAPTION_FONT_SIZE_MIN)
                            / (openscreen_core::captions::CAPTION_FONT_SIZE_MAX
                                - openscreen_core::captions::CAPTION_FONT_SIZE_MIN))
                            .clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCaptionFontSize(cap.font_size),
                    });
                    y += 40.0;
                    let pw3 = (iw - 12.0) / 3.0;
                    for (pi, (pid, plbl)) in [("none", "None"), ("dark", "Dark plate"), ("light", "Light plate")]
                        .into_iter()
                        .enumerate()
                    {
                        let active = if pid == "none" {
                            !cap.background_enabled
                        } else if pid == "light" {
                            cap.background_enabled && cap.background_color.eq_ignore_ascii_case("#ffffff")
                        } else {
                            cap.background_enabled && cap.background_color.eq_ignore_ascii_case("#000000")
                        };
                        controls.push(PanelControl {
                            id: format!("cap.plate.{pid}"),
                            rect: RectF { x: ix + (pi as f32) * (pw3 + 6.0), y, width: pw3, height: 26.0 },
                            kind: PanelControlKind::PillButton,
                            label: plbl.into(),
                            value_label: String::new(),
                            active,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionPlate(pid),
                        });
                    }
                    y += 32.0;
                    if cap.background_enabled {
                        controls.push(PanelControl {
                            id: "cap.plateOpacity".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::Slider,
                            label: state.tr("settings.captions.backgroundOpacity", "Plate opacity").to_string(),
                            value_label: format!("{}%", (cap.background_opacity * 100.0).round() as i32),
                            active: false,
                            slider_frac: ((cap.background_opacity
                                - openscreen_core::captions::CAPTION_PLATE_OPACITY_MIN)
                                / (openscreen_core::captions::CAPTION_PLATE_OPACITY_MAX
                                    - openscreen_core::captions::CAPTION_PLATE_OPACITY_MIN))
                                .clamp(0.0, 1.0),
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionPlateOpacity(cap.background_opacity),
                        });
                        y += 40.0;
                    }
                    const CAP_COLORS: &[(&str, u32)] = &[
                        ("#ffffff", 0xffffff),
                        ("#fde047", 0xfde047),
                        ("#34d399", 0x34d399),
                        ("#38bdf8", 0x38bdf8),
                        ("#111111", 0x111111),
                    ];
                    let cw = (iw - 20.0) / 5.0;
                    for (ci, &(chex, hex_u32)) in CAP_COLORS.iter().enumerate() {
                        controls.push(PanelControl {
                            id: format!("cap.color.{ci}"),
                            rect: RectF { x: ix + (ci as f32) * (cw + 5.0), y, width: cw, height: 22.0 },
                            kind: PanelControlKind::Swatch,
                            label: String::new(),
                            value_label: chex.into(),
                            active: cap.color.eq_ignore_ascii_case(chex),
                            slider_frac: 0.0,
                            swatch_colors: Some([hex_u32, hex_u32]),
                            visual: ControlVisual::SolidSwatch(hex_u32),
                            action: InspectorControlAction::SetCaptionColor(chex),
                        });
                    }
                    y += 30.0;

                    // 6-anchor Position Grid + Insets + Line Length
                    controls.push(PanelControl {
                        id: "cap.pos.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.captions.position", "Position & Line length").to_string(),
                        value_label: format!("{}-{}", cap.anchor_v, cap.anchor_h),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    const ANCHORS: &[(&str, &str, &str)] = &[
                        ("top", "left", "↖ Top-L"),
                        ("top", "center", "↑ Top"),
                        ("top", "right", "↗ Top-R"),
                        ("bottom", "left", "↙ Bot-L"),
                        ("bottom", "center", "↓ Bottom"),
                        ("bottom", "right", "↘ Bot-R"),
                    ];
                    for (ai, &(av, ah, albl)) in ANCHORS.iter().enumerate() {
                        controls.push(PanelControl {
                            id: format!("cap.anchor.{av}.{ah}"),
                            rect: RectF {
                                x: ix + ((ai % 3) as f32) * (pw3 + 6.0),
                                y: y + ((ai / 3) as f32) * 30.0,
                                width: pw3,
                                height: 26.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: albl.into(),
                            value_label: String::new(),
                            active: cap.anchor_v == av && cap.anchor_h == ah,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionAnchor(av, ah),
                        });
                    }
                    y += 64.0;
                    controls.push(PanelControl {
                        id: "cap.insetY".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: if cap.anchor_v == "bottom" {
                            "Distance from bottom"
                        } else {
                            "Distance from top"
                        }
                        .into(),
                        value_label: format!("{:.1}%", cap.inset_y),
                        active: false,
                        slider_frac: (cap.inset_y / openscreen_core::captions::CAPTION_INSET_Y_MAX)
                            .clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCaptionInsetY(cap.inset_y),
                    });
                    y += 38.0;
                    if cap.anchor_h != "center" {
                        controls.push(PanelControl {
                            id: "cap.insetX".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::Slider,
                            label: if cap.anchor_h == "left" {
                                "Distance from left"
                            } else {
                                "Distance from right"
                            }
                            .into(),
                            value_label: format!("{:.1}%", cap.inset_x),
                            active: false,
                            slider_frac: (cap.inset_x / openscreen_core::captions::CAPTION_INSET_X_MAX)
                                .clamp(0.0, 1.0),
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SetCaptionInsetX(cap.inset_x),
                        });
                        y += 38.0;
                    }
                    controls.push(PanelControl {
                        id: "cap.minWords".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr("settings.captions.minWords", "Min words").to_string(),
                        value_label: format!("{}", cap.min_words_per_line),
                        active: false,
                        slider_frac: ((cap.min_words_per_line as f32 - 1.0) / 11.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCaptionMinWords(cap.min_words_per_line),
                    });
                    y += 38.0;
                    controls.push(PanelControl {
                        id: "cap.maxWords".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::Slider,
                        label: state.tr("settings.captions.maxWords", "Max words").to_string(),
                        value_label: format!("{}", cap.max_words_per_line),
                        active: false,
                        slider_frac: ((cap.max_words_per_line as f32 - 1.0) / 11.0).clamp(0.0, 1.0),
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SetCaptionMaxWords(cap.max_words_per_line),
                    });
                    y += 42.0;
                }
            }
        }
    }

    let content_height = (y - start_y + 18.0).max(0.0);
    let max_scroll = (content_height - body_rect.height).max(0.0);
    let scroll = state.inspector_scroll_y.clamp(0.0, max_scroll);
    if scroll > 0.0 {
        for ctrl in &mut controls {
            ctrl.rect.y -= scroll;
        }
    }
    (controls, content_height)
}

fn build_rec_controls(state: &EditorPilotState, card: RectF) -> Vec<PanelControl> {
    let ix = card.x + 14.0;
    let iw = (card.width - 28.0).max(160.0);
    let mut y = card.y + 14.0;
    let mut out = Vec::new();
    let half_w = (iw - 6.0) * 0.5;
    out.push(PanelControl {
        id: "rec.flt.display".into(),
        rect: RectF { x: ix, y, width: half_w, height: 26.0 },
        kind: PanelControlKind::SegmentedTab,
        label: state.tr_bi("editor.rec.screen", "Screen", "Écran").to_string(),
        value_label: String::new(),
        active: state.rec_source_filter != "window",
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::RecSetSourceFilter("display"),
    });
    out.push(PanelControl {
        id: "rec.flt.window".into(),
        rect: RectF { x: ix + half_w + 6.0, y, width: half_w, height: 26.0 },
        kind: PanelControlKind::SegmentedTab,
        label: state.tr_bi("editor.rec.window", "Window", "Fenêtre").to_string(),
        value_label: String::new(),
        active: state.rec_source_filter == "window",
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::RecSetSourceFilter("window"),
    });
    y += 32.0;
    let src_lbl = state
        .rec_sources
        .get(state.rec_source_idx)
        .map(|s| s.label.clone())
        .unwrap_or_else(|| "Display 1 · 1920×1080".into());
    out.push(PanelControl {
        id: "rec.source.row".into(),
        rect: RectF { x: ix, y, width: iw, height: 30.0 },
        kind: PanelControlKind::PillButton,
        label: state.tr("editor.rec.source", "Source").to_string(),
        value_label: src_lbl,
        active: false,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::RecCycleSource,
    });
    y += 35.0;
    let items = [
        (
            "rec.sys",
            state.tr("editor.rec.systemAudio", "System audio"),
            state.rec_system_audio,
            InspectorControlAction::RecToggleSystemAudio,
        ),
        (
            "rec.mic",
            state.tr("editor.rec.microphone", "Microphone"),
            state.rec_mic,
            InspectorControlAction::RecToggleMic,
        ),
        (
            "rec.cam",
            state.tr("editor.rec.camera", "Camera"),
            state.rec_camera,
            InspectorControlAction::RecToggleCamera,
        ),
        (
            "rec.cur",
            state.tr("editor.rec.editableCursor", "Editable cursor"),
            state.rec_editable_cursor,
            InspectorControlAction::RecToggleEditableCursor,
        ),
        (
            "rec.zoom",
            state.tr("editor.rec.autoZoom", "Auto-zoom after recording"),
            state.rec_auto_zoom,
            InspectorControlAction::RecToggleAutoZoom,
        ),
        (
            "rec.icons",
            state.tr("editor.rec.hideDesktopIcons", "Hide desktop icons"),
            state.rec_hide_icons,
            InspectorControlAction::RecToggleHideIcons,
        ),
    ];
    for (id, lbl, active, action) in items {
        if y + 72.0 > card.y + card.height {
            break;
        }
        let val = if id == "rec.mic" && active {
            format!("On · {}%", (state.rec_mic_level * 100.0).round() as i32)
        } else if active {
            state.tr("editor.rec.on", "On").to_string()
        } else {
            state.tr("editor.rec.off", "Off").to_string()
        };
        out.push(PanelControl {
            id: id.into(),
            rect: RectF { x: ix, y, width: iw, height: 32.0 },
            kind: PanelControlKind::ToggleRow,
            label: lbl.to_string(),
            value_label: val,
            active,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action,
        });
        y += 35.0;
    }
    if y + 68.0 <= card.y + card.height {
        out.push(PanelControl {
            id: "rec.countdown".into(),
            rect: RectF { x: ix, y, width: iw, height: 30.0 },
            kind: PanelControlKind::ToggleRow,
            label: state.tr_bi("editor.rec.countdown", "3s countdown", "Compte à rebours 3s").to_string(),
            value_label: if state.rec_countdown_sec > 0 { "3s".into() } else { "Off".into() },
            active: state.rec_countdown_sec > 0,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::RecToggleCountdown,
        });
        y += 34.0;
    }
    if y + 36.0 <= card.y + card.height {
        let rec_dir = state.effective_recordings_dir().display().to_string();
        let short_dir: String = rec_dir
            .chars()
            .rev()
            .take(20)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        let fw = (iw - 116.0).max(90.0);
        out.push(PanelControl {
            id: "rec.folder.row".into(),
            rect: RectF { x: ix, y, width: fw, height: 28.0 },
            kind: PanelControlKind::PillButton,
            label: state.tr("editor.rec.recordingsFolder", "Folder").to_string(),
            value_label: short_dir,
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::RecChangeFolder,
        });
        out.push(PanelControl {
            id: "rec.folder.open".into(),
            rect: RectF { x: ix + fw + 6.0, y, width: 52.0, height: 28.0 },
            kind: PanelControlKind::PillButton,
            label: "Open".into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::RecOpenFolder,
        });
        out.push(PanelControl {
            id: "rec.folder.reset".into(),
            rect: RectF { x: ix + fw + 62.0, y, width: 54.0, height: 28.0 },
            kind: PanelControlKind::PillButton,
            label: "Reset".into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::RecResetFolder,
        });
    }
    out
}

struct DialogLayoutResult {
    panel: Option<RectF>,
    controls: Vec<PanelControl>,
    preview_rect: Option<RectF>,
    crop_rect: Option<RectF>,
    trim_track_rect: Option<RectF>,
}

impl DialogLayoutResult {
    fn simple(panel: Option<RectF>, controls: Vec<PanelControl>) -> Self {
        Self {
            panel,
            controls,
            preview_rect: None,
            crop_rect: None,
            trim_track_rect: None,
        }
    }
}

fn build_dialog_layout(state: &EditorPilotState, w: f32, h: f32) -> DialogLayoutResult {
    let mut ctrls = Vec::new();
    match state.dialog {
        ActiveDialog::None => DialogLayoutResult::simple(None, ctrls),
        ActiveDialog::Export => {
            let panel = RectF {
                x: (w - 480.0) * 0.5,
                y: (h - 410.0) * 0.5,
                width: 480.0,
                height: 410.0,
            };
            let ix = panel.x + 22.0;
            let iw = panel.width - 44.0;
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF { x: panel.x + panel.width - 38.0, y: panel.y + 12.0, width: 26.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            let mut y = panel.y + 42.0;
            ctrls.push(PanelControl {
                id: "dlg.exp.sub".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state
                    .tr("dialogs.export.subtitle", "Save your edit as a video or a GIF")
                    .to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 28.0;

            ctrls.push(PanelControl {
                id: "dlg.fmt.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 20.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("dialogs.export.format", "Format").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 24.0;
            let bw = (iw - 12.0) / 3.0;
            for (i, &fmt) in ["mp4", "gif", "mov"].iter().enumerate() {
                ctrls.push(PanelControl {
                    id: format!("dlg.fmt.{fmt}"),
                    rect: RectF { x: ix + (i as f32) * (bw + 6.0), y, width: bw, height: 32.0 },
                    kind: PanelControlKind::PillButton,
                    label: fmt.to_ascii_uppercase(),
                    value_label: String::new(),
                    active: state.export_format == fmt,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::DialogSelectFormat(fmt),
                });
            }
            y += 42.0;

            let (src_w, src_h) = state
                .doc
                .assets
                .first()
                .and_then(|a| a.video.as_ref())
                .filter(|v| v.width > 0 && v.height > 0)
                .map(|v| (v.width, v.height))
                .unwrap_or((1920, 1080));
            let res_dims = match state.export_quality.as_str() {
                "720p" => "1280×720".to_string(),
                "Source" => format!("{src_w}×{src_h}"),
                _ => "1920×1080".to_string(),
            };
            ctrls.push(PanelControl {
                id: "dlg.q.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 20.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.exportQuality.title", "Quality").to_string(),
                value_label: res_dims,
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 24.0;
            let qw = (iw - 12.0) / 3.0;
            for (i, &q) in ["720p", "1080p", "Source"].iter().enumerate() {
                ctrls.push(PanelControl {
                    id: format!("dlg.q.{q}"),
                    rect: RectF { x: ix + (i as f32) * (qw + 6.0), y, width: qw, height: 32.0 },
                    kind: PanelControlKind::PillButton,
                    label: q.into(),
                    value_label: String::new(),
                    active: state.export_quality == q,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::DialogSelectQuality(q),
                });
            }
            y += 42.0;

            ctrls.push(PanelControl {
                id: "dlg.fps.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 20.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("dialogs.export.frameRate", "Frame rate").to_string(),
                value_label: format!("{} fps", state.export_fps),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 24.0;
            for (i, &fps) in [24_u32, 30, 60].iter().enumerate() {
                ctrls.push(PanelControl {
                    id: format!("dlg.fps.{fps}"),
                    rect: RectF { x: ix + (i as f32) * (qw + 6.0), y, width: qw, height: 32.0 },
                    kind: PanelControlKind::PillButton,
                    label: format!("{fps} fps"),
                    value_label: String::new(),
                    active: state.export_fps == fps,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::DialogSelectFps(fps),
                });
            }
            y = panel.y + panel.height - 54.0;
            if state.export_running {
                ctrls.push(PanelControl {
                    id: "dlg.cancelExport".into(),
                    rect: RectF { x: ix, y, width: 136.0, height: 36.0 },
                    kind: PanelControlKind::PillButton,
                    label: "Cancel export".into(),
                    value_label: String::new(),
                    active: true,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::CancelExport,
                });
            } else {
                ctrls.push(PanelControl {
                    id: "dlg.cancel".into(),
                    rect: RectF { x: ix, y, width: 100.0, height: 36.0 },
                    kind: PanelControlKind::PillButton,
                    label: state.tr("common.actions.cancel", "Cancel").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::DialogCancel,
                });
                if state.export_last_output_path.is_some() {
                    ctrls.push(PanelControl {
                        id: "dlg.exportReveal".into(),
                        rect: RectF { x: ix + 108.0, y, width: 118.0, height: 36.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Show file".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::RevealExportFile,
                    });
                }
            }
            ctrls.push(PanelControl {
                id: "dlg.confirm".into(),
                rect: RectF { x: ix + iw - 154.0, y, width: 154.0, height: 36.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("editor.topbar.export", "Export").to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogConfirmExport,
            });
            DialogLayoutResult::simple(Some(panel), ctrls)
        }
        ActiveDialog::Settings => {
            let panel = RectF {
                x: (w - 580.0) * 0.5,
                y: (h - 520.0) * 0.5,
                width: 580.0,
                height: 520.0,
            };
            let ix = panel.x + 22.0;
            let iw = panel.width - 44.0;
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF { x: panel.x + panel.width - 38.0, y: panel.y + 12.0, width: 26.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            let mut y = panel.y + 54.0;
            let tw = (iw - 16.0) / 5.0;
            for (i, (tab, lbl)) in [
                (SettingsTab::Llm, "AI / LLM"),
                (SettingsTab::AudioStt, "Transcription"),
                (SettingsTab::TtsHeygen, "TTS & HeyGen"),
                (SettingsTab::Mcp, "MCP Server"),
                (SettingsTab::SafeStorageMigration, "Migration"),
            ]
            .iter()
            .enumerate()
            {
                ctrls.push(PanelControl {
                    id: format!("dlg.set.tab.{i}"),
                    rect: RectF { x: ix + (i as f32) * (tw + 4.0), y, width: tw, height: 28.0 },
                    kind: PanelControlKind::SegmentedTab,
                    label: (*lbl).into(),
                    value_label: String::new(),
                    active: state.settings_tab == *tab,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::DialogSettingsTab(*tab),
                });
            }
            y += 38.0;
            match state.settings_tab {
                SettingsTab::Llm => {
                    let vault = crate::vault::open_native_vault();
                    let pw = (iw - 10.0) / 3.0;
                    for (pi, &(pid, plabel)) in crate::settings_store::LLM_PROVIDER_SPECS.iter().enumerate() {
                        let col = pi % 3;
                        let row = pi / 3;
                        let env_keys = openscreen_core::ai::get_provider_definition(pid)
                            .map(|d| d.env_keys)
                            .unwrap_or(&[]);
                        let connected = openscreen_core::secrets::resolve_provider_api_key(
                            vault.as_ref(),
                            pid,
                            env_keys,
                        )
                        .ok()
                        .and_then(|(s, _)| s)
                        .is_some();
                        ctrls.push(PanelControl {
                            id: format!("dlg.set.llm.prov.{pi}"),
                            rect: RectF {
                                x: ix + (col as f32) * (pw + 5.0),
                                y: y + (row as f32) * 32.0,
                                width: pw,
                                height: 27.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: plabel.into(),
                            value_label: if connected { "Connected" } else { "API key" }.into(),
                            active: state.llm_provider_idx == pi,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SelectLlmProvider(pi),
                        });
                    }
                    y += 70.0;

                    ctrls.push(PanelControl {
                        id: "dlg.set.llmModel".into(),
                        rect: RectF { x: ix, y, width: iw - 94.0, height: 32.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Model".into(),
                        value_label: state.model_id.clone(),
                        active: state.focused_input == Some(InputFocusTarget::SettingsModel),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(InputFocusTarget::SettingsModel),
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.refreshModels".into(),
                        rect: RectF { x: ix + iw - 88.0, y, width: 88.0, height: 32.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Models ↻".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::RefreshLlmModels,
                    });
                    y += 36.0;
                    if !state.available_llm_models.is_empty() {
                        let mw3 = (iw - 12.0) / 3.0;
                        for (mi, mname) in state.available_llm_models.iter().take(3).enumerate() {
                            let short: String = mname.chars().take(20).collect();
                            ctrls.push(PanelControl {
                                id: format!("dlg.set.modelPick.{mi}"),
                                rect: RectF { x: ix + (mi as f32) * (mw3 + 6.0), y, width: mw3, height: 22.0 },
                                kind: PanelControlKind::PillButton,
                                label: short,
                                value_label: String::new(),
                                active: state.model_id == *mname,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SelectLlmModel(mname.clone()),
                            });
                        }
                        y += 26.0;
                    }

                    ctrls.push(PanelControl {
                        id: "dlg.set.llmBaseUrl".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Base URL".into(),
                        value_label: if state.llm_base_url.is_empty() {
                            openscreen_core::ai::get_provider_definition(&state.provider_id)
                                .and_then(|d| d.base_url)
                                .unwrap_or("http://127.0.0.1:11434/v1")
                                .to_string()
                        } else {
                            state.llm_base_url.clone()
                        },
                        active: state.focused_input == Some(InputFocusTarget::SettingsBaseUrl),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(InputFocusTarget::SettingsBaseUrl),
                    });
                    y += 38.0;

                    let key_preview = if state.settings_api_key_draft.is_empty() {
                        format!("{} (click & type/paste key)", state.settings_api_key_status)
                    } else {
                        let n = state.settings_api_key_draft.chars().count();
                        if n > 8 {
                            let head: String = state.settings_api_key_draft.chars().take(4).collect();
                            let tail: String = state.settings_api_key_draft.chars().skip(n - 4).collect();
                            format!("{head}...{tail} (unsaved)")
                        } else {
                            format!("{} (unsaved)", "*".repeat(n))
                        }
                    };
                    ctrls.push(PanelControl {
                        id: "dlg.set.apiKey".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::TextInput,
                        label: "API Key".into(),
                        value_label: key_preview,
                        active: state.focused_input == Some(InputFocusTarget::SettingsApiKey),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(InputFocusTarget::SettingsApiKey),
                    });
                    y += 38.0;

                    let bw = (iw - 12.0) / 3.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.saveKey".into(),
                        rect: RectF { x: ix, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state.tr_bi("common.actions.saveKey", "Save Key", "Enregistrer clé").into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SaveLlmApiKey,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.clearKey".into(),
                        rect: RectF { x: ix + bw + 6.0, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr_bi("common.actions.clear", "Clear Key", "Effacer clé").into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ClearLlmApiKey,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.testLlm".into(),
                        rect: RectF { x: ix + (bw + 6.0) * 2.0, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr_bi("editor.providerSettings.test", "Test Connection", "Tester connexion").into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::TestLlmConnection,
                    });
                    y += 38.0;

                    ctrls.push(PanelControl {
                        id: "dlg.set.edits".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: state.tr("editor.providerSettings.allowAgentEdits", "Allow agent edits (MCP)").to_string(),
                        value_label: if state.allow_agent_edits { "On" } else { "Off" }.into(),
                        active: state.allow_agent_edits,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::DialogToggleAgentEdits,
                    });
                    y += 38.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.llmStatus".into(),
                        rect: RectF { x: ix, y, width: iw, height: 22.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: if state.settings_status_line.is_empty() {
                            format!(
                                "Vault: Windows Credential Manager · {}",
                                state.settings_api_key_status
                            )
                        } else {
                            state.settings_status_line.clone()
                        },
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                }
                SettingsTab::AudioStt => {
                    ctrls.push(PanelControl {
                        id: "dlg.set.whisper".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::PillButton,
                        label: format!("Whisper STT Model: {}", WHISPER_MODELS[state.whisper_model_idx]),
                        value_label: "Switch".into(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CycleWhisperModel,
                    });
                    y += 38.0;
                    let lw = (iw - 30.0) / 7.0;
                    for (li, &lang) in crate::settings_store::STT_LANGUAGE_CODES.iter().enumerate() {
                        ctrls.push(PanelControl {
                            id: format!("dlg.set.stt.lang.{lang}"),
                            rect: RectF {
                                x: ix + (li as f32) * (lw + 5.0),
                                y,
                                width: lw,
                                height: 26.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: lang.to_ascii_uppercase(),
                            value_label: String::new(),
                            active: state.stt_language.eq_ignore_ascii_case(lang),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SelectSttLanguage(lang),
                        });
                    }
                    y += 34.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.autotranscribe".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: "Auto-transcribe on import".into(),
                        value_label: if state.auto_transcribe_import { "On" } else { "Off" }.into(),
                        active: state.auto_transcribe_import,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleAutoTranscribe,
                    });
                    y += 38.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.voiceEnhance".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: "Studio AI Voice Enhance (RNNoise / Loudness)".into(),
                        value_label: if state.voice_enhance_enabled { "On" } else { "Off" }.into(),
                        active: state.voice_enhance_enabled,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleVoiceEnhance,
                    });
                    y += 40.0;
                    let bw = (iw - 8.0) * 0.5;
                    ctrls.push(PanelControl {
                        id: "dlg.set.stt.probe".into(),
                        rect: RectF { x: ix, y, width: bw, height: 32.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr_bi("stt.checkRuntime", "Check Whisper Runtime", "Vérifier Whisper").into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ProbeSttRuntime,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.stt.run".into(),
                        rect: RectF { x: ix + bw + 8.0, y, width: bw, height: 32.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state.tr_bi("stt.transcribeNow", "Transcribe Active Clip", "Transcrire le clip").into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::TranscribeActiveClip,
                    });
                    y += 40.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.sttStatus".into(),
                        rect: RectF { x: ix, y, width: iw, height: 22.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: format!("STT: {}", state.stt_status),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                }
                SettingsTab::TtsHeygen => {
                    ctrls.push(PanelControl {
                        id: "dlg.set.tts.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "Transcript Voice & HeyGen Providers".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    let pw = (iw - 12.0) / 3.0;
                    for (pi, &pname) in TTS_PROVIDERS.iter().enumerate() {
                        let col = pi % 3;
                        let row = pi / 3;
                        ctrls.push(PanelControl {
                            id: format!("dlg.set.tts.prov.{pi}"),
                            rect: RectF {
                                x: ix + (col as f32) * (pw + 6.0),
                                y: y + (row as f32) * 32.0,
                                width: pw,
                                height: 27.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: pname.into(),
                            value_label: String::new(),
                            active: state.tts_provider_idx == pi,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SelectTtsProvider(pi),
                        });
                    }
                    y += 70.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.tts.voice".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Voice / Avatar ID".into(),
                        value_label: state.tts_voice.clone(),
                        active: state.focused_input == Some(InputFocusTarget::SettingsTtsVoice),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(InputFocusTarget::SettingsTtsVoice),
                    });
                    y += 38.0;
                    let tts_preview = if state.settings_tts_key_draft.is_empty() {
                        format!("{} (click & type/paste key)", state.settings_tts_key_status)
                    } else {
                        let n = state.settings_tts_key_draft.chars().count();
                        if n > 8 {
                            let head: String = state.settings_tts_key_draft.chars().take(4).collect();
                            let tail: String = state.settings_tts_key_draft.chars().skip(n - 4).collect();
                            format!("{head}...{tail} (unsaved)")
                        } else {
                            format!("{} (unsaved)", "*".repeat(n))
                        }
                    };
                    ctrls.push(PanelControl {
                        id: "dlg.set.tts.key".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Provider API Key".into(),
                        value_label: tts_preview,
                        active: state.focused_input == Some(InputFocusTarget::SettingsTtsApiKey),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(InputFocusTarget::SettingsTtsApiKey),
                    });
                    y += 38.0;
                    let bw = (iw - 12.0) / 3.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.tts.saveKey".into(),
                        rect: RectF { x: ix, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state.tr_bi("common.actions.saveKey", "Save Key", "Enregistrer clé").into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SaveTtsApiKey,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.tts.clearKey".into(),
                        rect: RectF { x: ix + bw + 6.0, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr_bi("common.actions.clear", "Clear Key", "Effacer clé").into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ClearTtsApiKey,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.tts.test".into(),
                        rect: RectF { x: ix + (bw + 6.0) * 2.0, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr_bi("tts.testVoice", "Test Voiceover", "Tester voix off").into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::TestTtsVoice,
                    });
                    y += 38.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.muteOrig".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: state.tr("settings.audio.muteRecording", "Mute original recording").to_string(),
                        value_label: if state.mute_recording { "On" } else { "Off" }.into(),
                        active: state.mute_recording,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleMuteRecording,
                    });
                    y += 38.0;
                    if !state.settings_status_line.is_empty() {
                        ctrls.push(PanelControl {
                            id: "dlg.set.tts.status".into(),
                            rect: RectF { x: ix, y, width: iw, height: 22.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: state.settings_status_line.clone(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                    }
                }
                SettingsTab::Mcp => {
                    let st = &state.mcp_status;
                    let badge = if st.running {
                        format!("Running on {}", st.url)
                    } else if let Some(err) = &st.error {
                        format!("Error: {err}")
                    } else {
                        "Stopped (off)".into()
                    };
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 20.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.mcp.title", "Local MCP HTTP Server").to_string(),
                        value_label: if st.running { "Running" } else if st.error.is_some() { "Error" } else { "Off" }.into(),
                        active: st.running,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 24.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.enable".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: "Enable local MCP server".into(),
                        value_label: if st.enabled { "On" } else { "Off" }.into(),
                        active: st.enabled,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleMcpServer,
                    });
                    y += 38.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.edits".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: "Allow MCP project edits".into(),
                        value_label: if st.allow_edits { "Allowed" } else { "Read-only" }.into(),
                        active: st.allow_edits,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleMcpAllowEdits,
                    });
                    y += 38.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.port".into(),
                        rect: RectF { x: ix, y, width: iw - 94.0, height: 32.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Port".into(),
                        value_label: state.mcp_port_draft.clone(),
                        active: state.focused_input == Some(InputFocusTarget::McpPortInput),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(InputFocusTarget::McpPortInput),
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.portApply".into(),
                        rect: RectF { x: ix + iw - 88.0, y, width: 88.0, height: 32.0 },
                        kind: PanelControlKind::ActionButton,
                        label: "Apply".into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ApplyMcpPort,
                    });
                    y += 38.0;
                    let tok_disp = if state.mcp_show_token && !st.token.is_empty() {
                        st.token.clone()
                    } else {
                        crate::mcp_runtime::mask_token(&st.token).to_owned()
                    };
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.tok".into(),
                        rect: RectF { x: ix, y, width: iw - 196.0, height: 30.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Token".into(),
                        value_label: tok_disp,
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleMcpShowToken,
                    });
                    for (bi, (bid, blbl, act)) in [
                        ("show", if state.mcp_show_token { "Hide" } else { "Show" }, InspectorControlAction::ToggleMcpShowToken),
                        ("copy", "Copy", InspectorControlAction::CopyMcpToken),
                        ("regen", "Regen", InspectorControlAction::RegenerateMcpToken),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        ctrls.push(PanelControl {
                            id: format!("dlg.set.mcp.tok.{bid}"),
                            rect: RectF { x: ix + iw - 190.0 + (bi as f32) * 64.0, y, width: 60.0, height: 30.0 },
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
                    y += 36.0;
                    let hw = (iw - 8.0) * 0.5;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.copyClaude".into(),
                        rect: RectF { x: ix, y, width: hw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Copy Claude Code cmd".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CopyMcpClaudeCmd,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.copyCodex".into(),
                        rect: RectF { x: ix + hw + 8.0, y, width: hw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Copy Codex CLI cmd".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CopyMcpCodexCmd,
                    });
                    y += 36.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.status".into(),
                        rect: RectF { x: ix, y, width: iw, height: 22.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: badge,
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                }
                SettingsTab::SafeStorageMigration => {
                    ctrls.push(PanelControl {
                        id: "dlg.set.mig.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 20.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "Electron safeStorage -> Windows DPAPI Vault".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 28.0;
                    let bw = (iw - 8.0) * 0.5;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mig.dry".into(),
                        rect: RectF { x: ix, y, width: bw, height: 32.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Scan Electron Store (Dry Run)".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::RunMigrationDryRun,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.mig.apply".into(),
                        rect: RectF { x: ix + bw + 8.0, y, width: bw, height: 32.0 },
                        kind: PanelControlKind::ActionButton,
                        label: "Migrate Keys to Native Vault".into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::RunMigrationApply,
                    });
                    y += 42.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mig.vault".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Verify Windows Credential Manager Vault".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::VerifyNativeVault,
                    });
                    y += 40.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mig.status".into(),
                        rect: RectF { x: ix, y, width: iw, height: 22.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.migration_status.clone(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                }
            }
            let close_y = panel.y + panel.height - 48.0;
            ctrls.push(PanelControl {
                id: "dlg.set.mcpQuickStatus".into(),
                rect: RectF { x: ix, y: close_y, width: iw - 134.0, height: 34.0 },
                kind: PanelControlKind::SectionHeader,
                label: if state.mcp_status.running {
                    format!("MCP: {}", state.mcp_status.url)
                } else {
                    "MCP server off".into()
                },
                value_label: if state.mcp_status.allow_edits {
                    "Edits On".into()
                } else {
                    "Read-only".into()
                },
                active: state.mcp_status.running,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            ctrls.push(PanelControl {
                id: "dlg.set.close".into(),
                rect: RectF { x: ix + iw - 120.0, y: close_y, width: 120.0, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("common.actions.close", "Close").to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            DialogLayoutResult::simple(Some(panel), ctrls)
        }
        ActiveDialog::EditClip => {
            let panel_w = (w - 40.0).clamp(520.0, 720.0);
            let panel_h = (h - 32.0).clamp(510.0, 620.0);
            let panel = RectF {
                x: (w - panel_w) * 0.5,
                y: (h - panel_h) * 0.5,
                width: panel_w,
                height: panel_h,
            };
            let ix = panel.x + 22.0;
            let iw = panel.width - 44.0;
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF { x: panel.x + panel.width - 38.0, y: panel.y + 12.0, width: 26.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            let mut y = panel.y + 46.0;

            if state.doc.timeline.clips.len() > 1 {
                let n = state.doc.timeline.clips.len().min(5);
                let cw = (iw - ((n as f32 - 1.0) * 6.0)) / (n as f32);
                for (ci, clip) in state.doc.timeline.clips.iter().take(5).enumerate() {
                    let selected = state.editing_clip_id.as_deref() == Some(clip.id.as_str());
                    ctrls.push(PanelControl {
                        id: format!("dlg.clip.pick.{ci}"),
                        rect: RectF {
                            x: ix + (ci as f32) * (cw + 6.0),
                            y,
                            width: cw,
                            height: 26.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: format!("Clip {}", ci + 1),
                        value_label: String::new(),
                        active: selected,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::EditClipSelectClip(clip.id.clone()),
                    });
                }
                y += 32.0;
            }

            // Visual Clip Preview Frame (`previewBoxStyle` in Modals.tsx)
            let avail_preview_h = (panel.y + panel.height - 256.0 - y).clamp(120.0, 224.0);
            let raw_vw = state.edit_clip_video_w.max(1) as f32;
            let raw_vh = state.edit_clip_video_h.max(1) as f32;
            let eff_aspect = if state.edit_clip_rotation_deg == 90 || state.edit_clip_rotation_deg == 270 {
                (raw_vh / raw_vw).max(0.2)
            } else {
                (raw_vw / raw_vh).max(0.2)
            };
            let (pv_w, pv_h) = if iw / avail_preview_h > eff_aspect {
                (avail_preview_h * eff_aspect, avail_preview_h)
            } else {
                (iw, (iw / eff_aspect).min(avail_preview_h))
            };
            let preview_rect = RectF {
                x: ix + (iw - pv_w) * 0.5,
                y: y + (avail_preview_h - pv_h) * 0.5,
                width: pv_w,
                height: pv_h,
            };
            let crop_rect = RectF {
                x: preview_rect.x + state.edit_clip_crop_x * preview_rect.width,
                y: preview_rect.y + state.edit_clip_crop_y * preview_rect.height,
                width: (state.edit_clip_crop_w * preview_rect.width).max(16.0),
                height: (state.edit_clip_crop_h * preview_rect.height).max(16.0),
            };
            y += avail_preview_h + 10.0;

            let orig = state.edit_clip_orig_dur_sec.max(0.5);
            let start = state.edit_clip_source_start_sec;
            let end = state.edit_clip_source_end_sec;
            let final_dur = (end - start).max(0.0);
            ctrls.push(PanelControl {
                id: "dlg.clip.summary".into(),
                rect: RectF { x: ix, y, width: iw, height: 20.0 },
                kind: PanelControlKind::SectionHeader,
                label: format!(
                    "{} {} · {} {}–{}",
                    state.tr_bi("editor.editClipDialog.original", "Original", "Original"),
                    format_timecode(orig),
                    state.tr_bi("editor.editClipDialog.trimRange", "Trim", "Coupe"),
                    format_timecode(start),
                    format_timecode(end),
                ),
                value_label: format!(
                    "{} {}",
                    state.tr_bi("editor.editClipDialog.final", "Final", "Final"),
                    format_timecode(final_dur),
                ),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 24.0;

            // Interactive Visual Trim Track (`styles.editClipTrack` in Modals.tsx)
            let trim_track_rect = RectF { x: ix, y, width: iw, height: 38.0 };
            y += 46.0;

            // Crop Ratio + Rotation pills row
            let left_w = iw * 0.66;
            let right_w = iw - left_w - 12.0;
            let ratios: &[(&str, Option<f32>)] = &[
                ("Free", None),
                ("16:9", Some(16.0 / 9.0)),
                ("16:10", Some(16.0 / 10.0)),
                ("4:3", Some(4.0 / 3.0)),
                ("3:4", Some(3.0 / 4.0)),
                ("1:1", Some(1.0)),
                ("9:16", Some(9.0 / 16.0)),
                ("21:9", Some(21.0 / 9.0)),
            ];
            let r_btn_w = (left_w - ((ratios.len() as f32 - 1.0) * 3.0)) / (ratios.len() as f32);
            for (ri, &(lbl, ratio_opt)) in ratios.iter().enumerate() {
                let is_active = match (state.edit_clip_crop_ratio, ratio_opt) {
                    (None, None) => true,
                    (Some(a), Some(b)) => (a - b).abs() < 0.02,
                    _ => false,
                };
                ctrls.push(PanelControl {
                    id: format!("dlg.clip.ratio.{ri}"),
                    rect: RectF {
                        x: ix + (ri as f32) * (r_btn_w + 3.0),
                        y,
                        width: r_btn_w,
                        height: 28.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: lbl.into(),
                    value_label: String::new(),
                    active: is_active,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::EditClipSetCropRatio(ratio_opt),
                });
            }

            let rot_x = ix + left_w + 12.0;
            let rot_btn_w = (right_w - 12.0) / 4.0;
            for (ri, &deg) in [0_u16, 90, 180, 270].iter().enumerate() {
                ctrls.push(PanelControl {
                    id: format!("dlg.clip.rot.{deg}"),
                    rect: RectF {
                        x: rot_x + (ri as f32) * (rot_btn_w + 4.0),
                        y,
                        width: rot_btn_w,
                        height: 28.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: format!("{deg}°"),
                    value_label: String::new(),
                    active: state.edit_clip_rotation_deg == deg,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::EditClipSetRotation(deg),
                });
            }
            y += 34.0;

            // Live 4 aligned numeric boxes (`X (px)`, `Y (px)`, `Width (px)`, `Height (px)`)
            let px_x = (state.edit_clip_crop_x * raw_vw).round() as i32;
            let px_y = (state.edit_clip_crop_y * raw_vh).round() as i32;
            let px_w = (state.edit_clip_crop_w * raw_vw).round().max(1.0) as i32;
            let px_h = (state.edit_clip_crop_h * raw_vh).round().max(1.0) as i32;
            let nw = (iw - 24.0) / 4.0;
            for (ni, (cid, lbl, val)) in [
                ("dlg.clip.x", "X (px)", format!("{px_x}")),
                ("dlg.clip.y", "Y (px)", format!("{px_y}")),
                ("dlg.clip.w", "Width (px)", format!("{px_w}")),
                ("dlg.clip.h", "Height (px)", format!("{px_h}")),
            ]
            .iter()
            .enumerate()
            {
                ctrls.push(PanelControl {
                    id: (*cid).into(),
                    rect: RectF {
                        x: ix + (ni as f32) * (nw + 8.0),
                        y,
                        width: nw,
                        height: 30.0,
                    },
                    kind: PanelControlKind::TextInput,
                    label: (*lbl).into(),
                    value_label: val.clone(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
            }

            let fy = panel.y + panel.height - 48.0;
            let fw = (iw - 24.0) / 4.0;
            ctrls.push(PanelControl {
                id: "dlg.clip.split".into(),
                rect: RectF { x: ix, y: fy, width: fw, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr_bi("timeline.toolbar.split", "Split", "Diviser").into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::EditClipSplitAtPlayhead,
            });
            ctrls.push(PanelControl {
                id: "dlg.clip.reset".into(),
                rect: RectF { x: ix + fw + 8.0, y: fy, width: fw, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.reset", "Reset").into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::EditClipReset,
            });
            ctrls.push(PanelControl {
                id: "dlg.clip.cancel".into(),
                rect: RectF { x: ix + (fw + 8.0) * 2.0, y: fy, width: fw, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.cancel", "Cancel").into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            ctrls.push(PanelControl {
                id: "dlg.clip.apply".into(),
                rect: RectF { x: ix + (fw + 8.0) * 3.0, y: fy, width: fw, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr_bi("common.actions.apply", "Apply", "Appliquer").into(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::EditClipApply,
            });
            DialogLayoutResult {
                panel: Some(panel),
                controls: ctrls,
                preview_rect: Some(preview_rect),
                crop_rect: Some(crop_rect),
                trim_track_rect: Some(trim_track_rect),
            }
        }
        ActiveDialog::ManageRecordings => {
            let panel = RectF {
                x: (w - 640.0) * 0.5,
                y: (h - 500.0) * 0.5,
                width: 640.0,
                height: 500.0,
            };
            let ix = panel.x + 22.0;
            let iw = panel.width - 44.0;
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF { x: panel.x + panel.width - 38.0, y: panel.y + 12.0, width: 26.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            let mut y = panel.y + 46.0;
            let dir_str = state.effective_recordings_dir().display().to_string();
            let short_dir: String = dir_str
                .chars()
                .rev()
                .take(40)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            ctrls.push(PanelControl {
                id: "dlg.mr.dir".into(),
                rect: RectF { x: ix, y, width: iw - 230.0, height: 28.0 },
                kind: PanelControlKind::PillButton,
                label: "Folder".into(),
                value_label: short_dir,
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::RecChangeFolder,
            });
            let bx0 = ix + iw - 224.0;
            for (bi, (bid, lbl, act)) in [
                ("chg", "Change", InspectorControlAction::RecChangeFolder),
                ("opn", "Open", InspectorControlAction::RecOpenFolder),
                ("ref", "Refresh", InspectorControlAction::ManageRecRefresh),
            ]
            .into_iter()
            .enumerate()
            {
                ctrls.push(PanelControl {
                    id: format!("dlg.mr.{bid}"),
                    rect: RectF { x: bx0 + (bi as f32) * 76.0, y, width: 70.0, height: 28.0 },
                    kind: PanelControlKind::PillButton,
                    label: lbl.into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: act,
                });
            }
            y += 38.0;
            if state.recordings_entries.is_empty() {
                ctrls.push(PanelControl {
                    id: "dlg.mr.empty".into(),
                    rect: RectF { x: ix, y: y + 18.0, width: iw, height: 34.0 },
                    kind: PanelControlKind::PillButton,
                    label: state
                        .tr_bi(
                            "editor.recordingsDialog.empty",
                            "No recordings or projects found in folder",
                            "Aucun enregistrement trouvé dans le dossier",
                        )
                        .to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ManageRecRefresh,
                });
            } else {
                for (ri, entry) in state.recordings_entries.iter().take(8).enumerate() {
                    let size_lbl = crate::recordings_store::format_bytes_human(entry.size_bytes);
                    let row_w = iw - 208.0;
                    ctrls.push(PanelControl {
                        id: format!("dlg.mr.item.{ri}"),
                        rect: RectF { x: ix, y, width: row_w, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: entry.name.clone(),
                        value_label: size_lbl,
                        active: entry.is_project,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ManageRecOpen(entry.path.clone()),
                    });
                    ctrls.push(PanelControl {
                        id: format!("dlg.mr.open.{ri}"),
                        rect: RectF { x: ix + row_w + 6.0, y, width: 62.0, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Open".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ManageRecOpen(entry.path.clone()),
                    });
                    ctrls.push(PanelControl {
                        id: format!("dlg.mr.rev.{ri}"),
                        rect: RectF { x: ix + row_w + 74.0, y, width: 62.0, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Reveal".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ManageRecReveal(entry.path.clone()),
                    });
                    ctrls.push(PanelControl {
                        id: format!("dlg.mr.del.{ri}"),
                        rect: RectF { x: ix + row_w + 142.0, y, width: 64.0, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Trash".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ManageRecDelete(entry.path.clone()),
                    });
                    y += 40.0;
                }
            }
            let fy = panel.y + panel.height - 48.0;
            ctrls.push(PanelControl {
                id: "dlg.mr.reset".into(),
                rect: RectF { x: ix, y: fy, width: 156.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: "Reset folder".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::RecResetFolder,
            });
            ctrls.push(PanelControl {
                id: "dlg.mr.close".into(),
                rect: RectF { x: ix + iw - 108.0, y: fy, width: 108.0, height: 32.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("common.actions.close", "Close").to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            DialogLayoutResult::simple(Some(panel), ctrls)
        }
        ActiveDialog::Shortcuts => {
            let panel_h = (h - 40.0).clamp(520.0, 620.0);
            let panel = RectF {
                x: (w - 520.0) * 0.5,
                y: (h - panel_h) * 0.5,
                width: 520.0,
                height: panel_h,
            };
            let ix = panel.x + 22.0;
            let iw = panel.width - 44.0;
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF { x: panel.x + panel.width - 38.0, y: panel.y + 12.0, width: 26.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            let mut y = panel.y + 46.0;
            ctrls.push(PanelControl {
                id: "dlg.sc.cfgHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("shortcuts.configurable", "Configurable (click row to rebind)").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            for (i, &sc_act) in crate::shortcuts_store::ShortcutActionId::all().iter().enumerate() {
                let capturing = state.capturing_shortcut == Some(sc_act);
                let keycap = if capturing {
                    "Press key...".to_owned()
                } else {
                    state.shortcuts.binding_for(sc_act).format_keycap()
                };
                ctrls.push(PanelControl {
                    id: format!("dlg.sc.{i}"),
                    rect: RectF { x: ix, y, width: iw, height: 26.0 },
                    kind: PanelControlKind::KeycapRow,
                    label: sc_act.label().into(),
                    value_label: keycap,
                    active: capturing,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ShortcutBeginCapture(sc_act),
                });
                y += 28.0;
            }
            y += 4.0;
            ctrls.push(PanelControl {
                id: "dlg.sc.fixHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("shortcuts.fixed", "Fixed").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            for (i, (desc, k)) in [("Undo", "Ctrl + Z"), ("Redo", "Ctrl + Y")].iter().enumerate() {
                ctrls.push(PanelControl {
                    id: format!("dlg.sc.fix.{i}"),
                    rect: RectF { x: ix, y, width: iw, height: 26.0 },
                    kind: PanelControlKind::KeycapRow,
                    label: (*desc).into(),
                    value_label: (*k).into(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 28.0;
            }
            let fy = panel.y + panel.height - 48.0;
            ctrls.push(PanelControl {
                id: "dlg.sc.reset".into(),
                rect: RectF { x: ix, y: fy, width: 152.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("shortcuts.reset", "Reset to defaults").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ShortcutsResetDefaults,
            });
            ctrls.push(PanelControl {
                id: "dlg.sc.cancel".into(),
                rect: RectF { x: ix + iw - 196.0, y: fy, width: 92.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.cancel", "Cancel").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            ctrls.push(PanelControl {
                id: "dlg.sc.save".into(),
                rect: RectF { x: ix + iw - 96.0, y: fy, width: 96.0, height: 32.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("common.actions.save", "Save").to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            DialogLayoutResult::simple(Some(panel), ctrls)
        }
        ActiveDialog::About => {
            let panel = RectF {
                x: (w - 420.0) * 0.5,
                y: (h - 240.0) * 0.5,
                width: 420.0,
                height: 240.0,
            };
            let ix = panel.x + 22.0;
            let iw = panel.width - 44.0;
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF { x: panel.x + panel.width - 38.0, y: panel.y + 12.0, width: 26.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            ctrls.push(PanelControl {
                id: "dlg.about.desc".into(),
                rect: RectF { x: ix, y: panel.y + 64.0, width: iw, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: "Win32 + D3D11 + DirectComposition + Rust".into(),
                value_label: "2.5.0".into(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            ctrls.push(PanelControl {
                id: "dlg.about.mcp".into(),
                rect: RectF { x: ix, y: panel.y + 108.0, width: iw, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: "Zero-Copy GPU Preview & MCP Server Ready".into(),
                value_label: "wgc-capture".into(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            ctrls.push(PanelControl {
                id: "dlg.about.close".into(),
                rect: RectF { x: ix + iw - 120.0, y: panel.y + panel.height - 52.0, width: 120.0, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("common.actions.close", "Close").to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            DialogLayoutResult::simple(Some(panel), ctrls)
        }
    }
}

pub fn slider_value_from_x(rect: RectF, px: f32, action: &InspectorControlAction) -> Option<InspectorControlAction> {
    let frac = ((px - rect.x) / rect.width.max(1.0)).clamp(0.0, 1.0);
    match action {
        InspectorControlAction::SetBgBlur(_) => Some(InspectorControlAction::SetBgBlur(frac * 100.0)),
        InspectorControlAction::SetPadding(_) => Some(InspectorControlAction::SetPadding(frac * 100.0)),
        InspectorControlAction::SetRoundness(_) => Some(InspectorControlAction::SetRoundness(frac * 48.0)),
        InspectorControlAction::SetMotionBlur(_) => Some(InspectorControlAction::SetMotionBlur(frac * 100.0)),
        InspectorControlAction::SetCamSize(_) => Some(InspectorControlAction::SetCamSize(12.0 + frac * 38.0)),
        InspectorControlAction::SetCamRoundness(_) => Some(InspectorControlAction::SetCamRoundness(frac * 100.0)),
        InspectorControlAction::SetCamBlurIntensity(_) => {
            Some(InspectorControlAction::SetCamBlurIntensity(frac * 100.0))
        }
        InspectorControlAction::SetOutputGain(_) => Some(InspectorControlAction::SetOutputGain(frac * 200.0)),
        InspectorControlAction::SetCursorSize(_) => Some(InspectorControlAction::SetCursorSize(60.0 + frac * 120.0)),
        InspectorControlAction::SetCursorMotionBlur(_) => {
            Some(InspectorControlAction::SetCursorMotionBlur(frac * 100.0))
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
    let frac = ((px - rect.x) / rect.width.max(1.0)).clamp(0.0, 1.0) as f64;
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

pub fn scrub_sec_from_x(state: &EditorPilotState, layout: &EditorLayout, px: f32) -> f64 {
    let raw_frac = ((px - layout.scrub_track.x) / layout.scrub_track.width.max(1.0)).clamp(0.0, 1.0);
    let frac = if layout.rtl { 1.0 - raw_frac } else { raw_frac } as f64;
    let total_dur = raw_timeline_duration_sec(&state.doc).max(1.0);
    let vis_span = (total_dur / (state.timeline_zoom.max(1.0) as f64)).max(0.25);
    let max_scroll_s = (total_dur - vis_span).max(0.0);
    let scroll_s = (state.timeline_scroll_x as f64).clamp(0.0, max_scroll_s);
    (scroll_s + frac * vis_span).clamp(0.0, total_dur)
}

pub fn hit_test_editor_ui(
    state: &EditorPilotState,
    layout: &EditorLayout,
    px: f32,
    py: f32,
) -> Option<UiControlHit> {
    // 1. Modals block background hits when open
    if let Some(dialog_rect) = layout.dialog_panel {
        for ctrl in &layout.dialog_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                if ctrl.kind == PanelControlKind::Slider {
                    if let Some(updated) = slider_action_for_state(state, ctrl.rect, px, &ctrl.action) {
                        return Some(UiControlHit::PanelControl(updated));
                    }
                }
                return Some(UiControlHit::PanelControl(ctrl.action.clone()));
            }
        }
        if !dialog_rect.contains(px, py) {
            return Some(UiControlHit::OpenDialog(ActiveDialog::None));
        }
        return None;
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
    if layout.undo_btn.contains(px, py) {
        return Some(UiControlHit::Undo);
    }
    if layout.redo_btn.contains(px, py) {
        return Some(UiControlHit::Redo);
    }
    if layout.presets_btn.contains(px, py) {
        return Some(UiControlHit::TogglePresetsMenu);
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
        if layout.chat_close_btn.contains(px, py) {
            return Some(UiControlHit::CloseChatPanel);
        }
        if layout.chat_settings_btn.contains(px, py) {
            return Some(UiControlHit::OpenDialog(ActiveDialog::Settings));
        }
        if layout.chat_new_btn.contains(px, py) {
            return Some(UiControlHit::PanelControl(InspectorControlAction::ChatNewConversation));
        }
        if layout.chat_summarize_btn.contains(px, py) {
            return Some(UiControlHit::PanelControl(InspectorControlAction::ChatSummarize));
        }
        if state.settings_api_key_status == "Not set"
            && state.chat_history.is_empty()
            && layout.chat_onboarding_btn.contains(px, py)
        {
            return Some(UiControlHit::OpenDialog(ActiveDialog::Settings));
        }
        for ctrl in &layout.chat_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                return Some(UiControlHit::PanelControl(ctrl.action.clone()));
            }
        }
        if layout.chat_send_btn.contains(px, py) {
            return Some(UiControlHit::SendChat);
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
        if layout.inspector_help_btn.contains(px, py) {
            return Some(UiControlHit::ToggleInspectorHelp);
        }
        if layout.inspector_collapse_btn.contains(px, py) {
            return Some(UiControlHit::ToggleInspectorOpen);
        }
    }
    if state.mode == EditorWorkspaceMode::Edit && layout.rail_edit_clip_btn.contains(px, py) {
        return Some(UiControlHit::OpenEditClip(None));
    }
    let in_scroll_area =
        state.mode == EditorWorkspaceMode::Rec || layout.inspector_body_rect.contains(px, py);
    if in_scroll_area {
        for ctrl in &layout.inspector_controls {
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
                if ctrl.kind == PanelControlKind::Slider {
                    if let Some(updated) = slider_value_from_x(ctrl.rect, px, &ctrl.action) {
                        return Some(UiControlHit::PanelControl(updated));
                    }
                }
                return Some(UiControlHit::PanelControl(ctrl.action.clone()));
            }
        }
    }

    // 6. Media & Rec stage hits
    if state.mode == EditorWorkspaceMode::Media {
        if layout.media_search_rect.contains(px, py) {
            return Some(UiControlHit::FocusInput(InputFocusTarget::MediaSearch));
        }
        if layout.media_import_btn.contains(px, py) {
            return Some(UiControlHit::MediaImport);
        }
        for (id, _, rect) in &layout.media_cards {
            if rect.contains(px, py) {
                return Some(UiControlHit::MediaSelectAsset(id.clone()));
            }
        }
    } else if state.mode == EditorWorkspaceMode::Rec {
        if layout.rec_source_pill.contains(px, py) {
            return Some(UiControlHit::RecCycleSource);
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
    if layout.transport_play_btn.contains(px, py) {
        return Some(UiControlHit::PlayPause);
    }
    if layout.scrub_track.contains(px, py) {
        return Some(UiControlHit::ScrubToSec(scrub_sec_from_x(state, layout, px)));
    }
    for pill in layout.pills.iter().rev() {
        if pill.kind == TimelinePillKind::Clip
            && clip_edit_badge_rect(pill.rect).is_some_and(|b| b.contains(px, py))
        {
            return Some(UiControlHit::OpenEditClip(Some(pill.id.clone())));
        }
        if pill_expanded_hit(pill.rect, pill.kind, px, py) {
            return Some(UiControlHit::TimelinePill {
                id: pill.id.clone(),
                kind: pill.kind,
            });
        }
    }
    if let Some(overlay) = hit_test_overlays(&layout.overlays, px, py) {
        return Some(UiControlHit::Overlay(overlay.id.clone()));
    }
    None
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
            | ActiveDrag::TimelineScrub
            | ActiveDrag::Slider { .. }
            | ActiveDrag::DialogSlider { .. } => NativeCursorKind::ResizeEw,
            ActiveDrag::TimelinePillMove { .. } | ActiveDrag::ZoomFocus { .. } => {
                NativeCursorKind::GrabMove
            }
            ActiveDrag::EditClipCrop { handle, .. }
            | ActiveDrag::WebcamFraming { handle, .. } => cursor_for_crop_handle(*handle),
            ActiveDrag::EditClipTrim { handle, .. } => match handle {
                EditClipTrimHandle::Start | EditClipTrimHandle::End => NativeCursorKind::ResizeEw,
                EditClipTrimHandle::Playhead => NativeCursorKind::Hand,
            },
        };
    }

    if let Some(dialog_rect) = layout.dialog_panel {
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
            if ctrl.rect.contains(px, py) && ctrl.action != InspectorControlAction::None {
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

    if layout.project_badge_rect.contains(px, py)
        || (layout.chat_panel.is_some() && layout.chat_input_rect.contains(px, py))
        || (state.mode == EditorWorkspaceMode::Media && layout.media_search_rect.contains(px, py))
    {
        return NativeCursorKind::TextIbeam;
    }

    if state.mode == EditorWorkspaceMode::Edit && layout.inspector.width > 0.0 {
        let in_scroll = layout.inspector_body_rect.contains(px, py);
        if in_scroll {
            if let Some(cam_crop_r) = layout.webcam_framing_crop_rect {
                if let Some(handle) = hit_test_crop_handles(cam_crop_r, px, py, true) {
                    return cursor_for_crop_handle(handle);
                }
            }
            for ctrl in &layout.inspector_controls {
                if ctrl.kind == PanelControlKind::Slider && ctrl.rect.contains(px, py) {
                    return NativeCursorKind::ResizeEw;
                }
            }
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

    if layout.zoom_focus_box_rect.is_some_and(|r| r.contains(px, py)) {
        return NativeCursorKind::GrabMove;
    }

    match hit_test_editor_ui(state, layout, px, py) {
        Some(UiControlHit::FocusInput(_)) => NativeCursorKind::TextIbeam,
        Some(UiControlHit::WindowCaption(_)) => NativeCursorKind::Arrow,
        Some(_) => NativeCursorKind::Hand,
        None => NativeCursorKind::Arrow,
    }
}

pub fn resolve_hud_cursor(hud: &HudPilotState, lx: f32, ly: f32) -> NativeCursorKind {
    match hud.hit_local(lx, ly) {
        Some(HudHitAction::DragBar) => NativeCursorKind::GrabMove,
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
            automation_id: "timeline.scrub".into(),
            role: UiaRole::Slider,
            name: "Playhead".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.scrub_track,
            value: Some(format!("{:.2}s", state.timeline_sec)),
            children: Vec::new(),
        },
    ];

    for pill in &layout.pills {
        timeline_children.push(UiAutomationNode {
            automation_id: format!("timeline.pill.{}", pill.id),
            role: UiaRole::ListItem,
            name: pill.label.clone(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: pill.rect,
            value: None,
            children: Vec::new(),
        });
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
                children: Vec::new(),
            },
            UiAutomationNode {
                automation_id: "openscreen.inspector".into(),
                role: UiaRole::Pane,
                name: state.tr("settings.effects.title", "Inspector").into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.inspector,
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

    if let Some(chat_bounds) = layout.chat_panel {
        let chat_children: Vec<UiAutomationNode> =
            layout.chat_controls.iter().map(uia_node_from_ctrl).collect();
        root_children.push(UiAutomationNode {
            automation_id: "openscreen.chat".into(),
            role: UiaRole::Pane,
            name: "AI Editor".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: chat_bounds,
            value: Some(state.chat_sessions.active_budget_label()),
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
                value: if ctrl.active {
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
                ActiveDialog::Shortcuts => state.tr("common.actions.shortcuts", "Keyboard Shortcuts").into(),
                ActiveDialog::About => state.tr("common.actions.about", "About OpenScreen").into(),
                ActiveDialog::None => "Dialog".into(),
            },
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: dialog_bounds,
            value: state.export_status_text.clone(),
            children: dlg_children,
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
