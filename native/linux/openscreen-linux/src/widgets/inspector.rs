//! `FloatingInspector` matching v2.5.0 / V3 right panel + canonical 5-tab rail + Edit Clip action:
//! 1. Composition (`Effects`): Image / Gradient / Color `GtkStack`, Animation, Blur, Format,
//!    Recording fill, Frame + Light/Dark theme, Shadow, Padding, Roundness, Motion blur (all undoable)
//! 2. Camera (`Layout`): 5 layout presets, Mirror, Shrink on zoom, Shadow, Camera shape
//!    (`Square`/`Original`, Roundness, 9-anchor Position), Size, ONNX AI Background mode
//!    (`Original`/`Cutout`/`Blur`/`Custom` color & image), Interactive Webcam crop (`GestureDrag` + scroll/zoom + Reset)
//! 3. Audio (`Audio`): Output level, Mute recording, Reset audio (resets both level & mute)
//! 4. Cursor (`Cursor`, hidden when `!has_cursor`): Show cursor, Auto-hide, Per-cursor-type override grid,
//!    Cursor style sprites, 3D cursor, Size, Smoothing, Motion blur, Click bounce, Click impact,
//!    Click sound toggle + volume gain, Auto-zoom
//! 5. Transcript & Captions (`Transcript | Captions` segmented sub-toggle inside Transcript panel):
//!    - Transcript (`TranscriptPaneWidget`)
//!    - Captions: Enable captions, Style presets, 6-anchor Position + insets, Customize
//!      (font size, bold, color, plate), Real async LLM translation + Revert to Original, Export SRT / WebVTT
//! + Explicit **Edit Clip** button on the right rail invoking the Edit Clip modal
//! + Full Region Selection Inspectors (`Zoom`, `Speed`, `Trim`, `Annotation`, `Clip`, `AudioTrack`, `LayoutRegion`)
//!   with zero `RefCell` borrow-across-callback hazards.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use openscreen_app::catalogs::{DEFAULT_STYLE_RANGES, WALLPAPER_ORDER};
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::scene_assets::{
    collect_recorded_cursor_types, document_has_keystrokes_sidecar, resolve_scene_asset_path,
};
use openscreen_app::settings_store::{
    onnx_segmentation_ready, PersistedNativeSettings, CURSOR_THEME_IDS, TRANSLATION_LANGUAGES,
};
use openscreen_app::style_types::ShadowLevelKind;
use openscreen_app::transcript_ops::{translate_segments_via_fal, DEFAULT_FAL_TRANSLATE_MODEL};
use openscreen_core::annotation_space;
use openscreen_core::captions::{
    apply_named_caption_style, delete_caption_translation, format_subtitle_file, raw_caption_cues,
    read_caption_settings, read_caption_translations, write_caption_settings,
    write_caption_translation, SubtitleFormat,
};
use openscreen_core::commands::{apply_command_raw, CommandHistory, DocumentCommand};
use openscreen_core::document::{
    AnnotationType, ArrowDirection, AudioTrackKind, AxcutClipCropRegion, AxcutDocument,
    AxcutTranscript, BlurData, BlurShape, BlurType, FigureData, LayoutPreset, Rotation3DPreset,
    ShaderEffectParam, ShaderEffectTarget, ShaderEffectValue, TextAnimationKind,
    TranscriptSegmentKind, ZoomFocusMode,
};
use openscreen_core::export::sanitize_export_filename;
use openscreen_core::keystrokes::{
    read_keystroke_settings, KeystrokePosition, KeystrokeSize, KeystrokeTheme,
};
use openscreen_core::markers::{collect_document_markers, format_marker_time};
use openscreen_core::scene::effective_zoom_scale;
use openscreen_core::store::write_file_atomic;
use openscreen_core::style_math::{
    self, CropHandle, FormatFillAvailability, NormalizedCropRect, WEBCAM_FREE_MIN_CROP_SIZE,
};
use openscreen_core::timeline::pills;

use crate::ai_client::resolve_fal_api_key;
use crate::audio::{doc_echo_cancellation_enabled, doc_voice_enhance_enabled};
use openscreen_core::{clip_sound::Curve, level_lane};
use crate::gpu_surface::{
    image_surface_from_shared_bgra, paint_linear_gradient, parse_hex_rgb,
    parse_linear_gradient_spec, resolve_wallpaper_path,
};
use crate::i18n::{LocaleCatalog, LocaleRegistry};
use crate::icons::{cursor_sprite_image, lucide_image, zoom_camera_preset_widget};
use crate::secrets_linux::LinuxSecretServiceStore;
use crate::theme::{apply_interactive_cursors, build_help_popover_button, mark_custom_cursor};
use crate::ui_state::{
    display_crop, extract_transcript_words, is_recording_muted, remove_legacy_editor_field,
    set_clip_crop_region, set_legacy_editor_field, toggle_mute_recording, InspectorFacet, TimelineSelection, FULL_FRAME,
};
use crate::video_player::DecodedFrame;
use crate::widgets::timeline::{Tool, ToolCallback};
use crate::widgets::transcript::TranscriptPaneWidget;

/// Exact 16 curated gradients matching v2.5 `RightPanes.tsx` `GRAD_PRESETS`.
pub const GRADIENT_PRESETS: &[&str] = &[
    "linear-gradient(135deg, #eaebed, #bcc0c6)",
    "linear-gradient(135deg, #3b82f6, #8b5cf6)",
    "linear-gradient(135deg, #8b5cf6, #ec4899)",
    "linear-gradient(135deg, #f97316, #ec4899)",
    "linear-gradient(135deg, #f59e0b, #f97316)",
    "linear-gradient(135deg, #10b981, #3b82f6)",
    "linear-gradient(135deg, #22c55e, #10b981)",
    "linear-gradient(135deg, #6b7280, #16171d)",
    "linear-gradient(135deg, #ec4899, #ef4444)",
    "linear-gradient(135deg, #3b82f6, #22c55e)",
    "linear-gradient(135deg, #8b5cf6, #3b82f6)",
    "linear-gradient(135deg, #f59e0b, #ef4444)",
    "linear-gradient(135deg, #16171d, #1e293b)",
    "linear-gradient(135deg, #34d399, #3b82f6)",
    "linear-gradient(135deg, #ef4444, #8b5cf6)",
    "linear-gradient(135deg, #bcc0c6, #eaebed)",
];

/// Exact 16 curated solid colors matching v2.5 `RightPanes.tsx` `COLOR_PALETTE`.
pub const SOLID_COLOR_PRESETS: &[&str] = &[
    "#16171d", "#6b7280", "#bcc0c6", "#eaebed", "#ffffff", "#10b981", "#0ea371", "#34d399",
    "#f59e0b", "#ef4444", "#3b82f6", "#8b5cf6", "#ec4899", "#f97316", "#22c55e", "#1e293b",
];

/// Exact 7 fixed aspect ratio presets matching v2.5 `ASPECT_RATIO_PRESETS` (after `auto` in 4×2 grid).
pub const ASPECT_RATIO_PRESETS: &[&str] = &["16:9", "9:16", "1:1", "4:3", "4:5", "16:10", "10:16"];

const GRADIENT_SEED_FALLBACK: &str = "#3b82f6";

const ANNOTATION_COLORS: &[&str] = &[
    "#ffffff", "#000000", "#ef4444", "#f97316", "#eab308", "#10b981", "#3b82f6", "#a855f7",
];

const CAPTION_TEXT_COLORS: &[&str] = &[
    "#ffffff", "#fde047", "#111111", "#10b981", "#38bdf8", "#f472b6",
];

const WEBCAM_BG_COLOR_PRESETS: &[&str] = &[
    "#10b981", "#0f172a", "#1e293b", "#3b82f6", "#6366f1", "#ec4899", "#f97316", "#ffffff",
];

const CHROMA_KEY_COLOR_PRESETS: &[(&str, &str)] = &[
    ("#00FF00", "Green"),
    ("#0000FF", "Blue"),
    ("#FF00FF", "Magenta"),
];
const CHROMA_KEY_DEFAULT_SMOOTHNESS: f64 = 0.15;
const CHROMA_KEY_DEFAULT_SPILL: f64 = 0.50;

const WEBCAM_MIN_CROP_SIZE: f64 = WEBCAM_FREE_MIN_CROP_SIZE;

const CANONICAL_CURSOR_TYPES: &[&str] = &[
    "pointer",
    "text",
    "crosshair",
    "open-hand",
    "wait",
    "move",
    "resize-ew",
];

const RAIL_FACETS: [InspectorFacet; 5] = [
    InspectorFacet::Effects,
    InspectorFacet::Layout,
    InspectorFacet::Audio,
    InspectorFacet::Cursor,
    InspectorFacet::Transcript,
];

pub struct InspectorDeps {
    pub locale: Rc<RefCell<LocaleCatalog>>,
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub history: Rc<RefCell<CommandHistory>>,
    pub settings: Rc<RefCell<PersistedNativeSettings>>,
    pub vault: Rc<LinuxSecretServiceStore>,
    pub latest_webcam: Rc<RefCell<Option<DecodedFrame>>>,
    pub on_tool: ToolCallback,
    pub transcript_pane: TranscriptPaneWidget,
    pub on_facet_selected: Rc<dyn Fn(InspectorFacet)>,
    pub on_clear_selection: Rc<dyn Fn()>,
    pub on_open_edit_clip: Rc<dyn Fn(String)>,
    pub on_open_preferences: Rc<dyn Fn()>,
    pub on_doc_changed: Rc<dyn Fn()>,
    pub on_toggle_mute: Rc<dyn Fn()>,
    pub on_voice_enhance: Rc<dyn Fn(bool)>,
    pub on_echo_cancellation: Rc<dyn Fn(bool)>,
}

/// Safe document mutation session that guarantees:
/// 1. Programmatic UI syncs (`syncing == true`) NEVER mutate `doc` or fire `on_doc_changed()`.
/// 2. `doc.borrow_mut()` and `history.borrow_mut()` are ALWAYS strictly dropped BEFORE invoking
///    `on_doc_changed()`, structurally preventing `RefCell already mutably borrowed` panics (`P0-1`).
/// 3. Slider drags coalesce into one Undo snapshot while discrete button clicks push individual Undo entries.
#[derive(Clone)]
struct EditSession {
    doc: Rc<RefCell<AxcutDocument>>,
    history: Rc<RefCell<CommandHistory>>,
    on_doc_changed: Rc<dyn Fn()>,
    syncing: Rc<Cell<bool>>,
    in_commit: Rc<Cell<bool>>,
    last_slider_undo: Rc<RefCell<Option<(String, Instant)>>>,
}

impl EditSession {
    fn new(
        doc: Rc<RefCell<AxcutDocument>>,
        history: Rc<RefCell<CommandHistory>>,
        on_doc_changed: Rc<dyn Fn()>,
    ) -> Self {
        Self {
            doc,
            history,
            on_doc_changed,
            syncing: Rc::new(Cell::new(false)),
            in_commit: Rc::new(Cell::new(false)),
            last_slider_undo: Rc::new(RefCell::new(None)),
        }
    }

    fn commit(&self, label: &str, mutate: impl FnOnce(&mut AxcutDocument) -> bool) -> bool {
        if self.syncing.get() {
            return false;
        }
        let before = self.doc.borrow().clone();
        let mut next = before.clone();
        if !annotation_space::refit_after(&mut next, mutate) || next == before {
            return false;
        }
        {
            *self.doc.borrow_mut() = next;
            self.history.borrow_mut().push_snapshot(label, before);
            *self.last_slider_undo.borrow_mut() = None;
        }
        let prev = self.in_commit.replace(true);
        (self.on_doc_changed)();
        self.in_commit.set(prev);
        true
    }

    fn apply_command(&self, cmd: DocumentCommand) -> bool {
        if self.syncing.get() {
            return false;
        }
        let applied = {
            let mut doc = self.doc.borrow_mut();
            let mut hist = self.history.borrow_mut();
            hist.apply(&mut doc, cmd).is_ok()
        };
        if !applied {
            return false;
        }
        *self.last_slider_undo.borrow_mut() = None;
        let prev = self.in_commit.replace(true);
        (self.on_doc_changed)();
        self.in_commit.set(prev);
        true
    }

    fn remove_layout_change(&self, id: &str) -> bool {
        self.commit("Remove layout region", |doc| {
            *doc = openscreen_core::layout_regions::remove_layout_change(doc, id);
            true
        })
    }

    fn commit_slider(&self, label: &str, mutate: impl FnOnce(&mut AxcutDocument) -> bool) -> bool {
        if self.syncing.get() {
            return false;
        }
        let before = self.doc.borrow().clone();
        let mut next = before.clone();
        if !annotation_space::refit_after(&mut next, mutate) || next == before {
            return false;
        }
        {
            let now = Instant::now();
            let coalesce = self
                .last_slider_undo
                .borrow()
                .as_ref()
                .is_some_and(|(l, t)| {
                    l == label && now.duration_since(*t) < Duration::from_millis(550)
                });
            *self.doc.borrow_mut() = next;
            if !coalesce {
                self.history.borrow_mut().push_snapshot(label, before);
            }
            *self.last_slider_undo.borrow_mut() = Some((label.to_string(), now));
        }
        let prev = self.in_commit.replace(true);
        (self.on_doc_changed)();
        self.in_commit.set(prev);
        true
    }

    fn with_sync_guard(&self, f: impl FnOnce()) {
        let prev = self.syncing.replace(true);
        f();
        self.syncing.set(prev);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WallpaperTabKind {
    Image,
    Gradient,
    Color,
}

fn classify_wallpaper_kind(
    wp: &str,
    le: Option<&serde_json::Map<String, serde_json::Value>>,
) -> WallpaperTabKind {
    let trimmed = wp.trim();
    if trimmed.starts_with('#') {
        WallpaperTabKind::Color
    } else if trimmed.starts_with("linear-gradient")
        || le.and_then(|m| m.get("wallpaperGradient")).is_some()
    {
        WallpaperTabKind::Gradient
    } else {
        WallpaperTabKind::Image
    }
}

fn normalize_hex_color(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('#');
    let full = match trimmed.len() {
        3 => {
            if !trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            let mut s = String::with_capacity(6);
            for ch in trimmed.chars() {
                s.push(ch);
                s.push(ch);
            }
            s
        }
        6 => {
            if !trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            trimmed.to_string()
        }
        _ => return None,
    };
    Some(format!("#{}", full.to_ascii_lowercase()))
}

fn hex_to_rgba(hex: &str) -> gtk4::gdk::RGBA {
    let (r, g, b) = parse_hex_rgb(hex).unwrap_or((0.23, 0.51, 0.96));
    gtk4::gdk::RGBA::new(r as f32, g as f32, b as f32, 1.0)
}

fn set_color_btn_tooltip(btn: &gtk4::ColorDialogButton, tip: &str) {
    btn.set_tooltip_text(Some(tip));
    if let Some(child) = btn.first_child() {
        child.set_tooltip_text(Some(tip));
    }
}

fn rgba_to_hex(rgba: gtk4::gdk::RGBA) -> String {
    let r = (rgba.red().clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba.green().clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba.blue().clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Delegates to the canonical SSOT implementation in `openscreen_core::style_math`.
fn one_color_gradient(hex: &str) -> String {
    // Delegates to openscreen_core::style_math (135 deg, L [35, 85], +18 deg hue, ±12 step).
    style_math::one_color_gradient(hex)
}

fn extract_gradient_stops_and_angle(wp: &str) -> Option<(f64, String, String)> {
    let parsed = style_math::parse_css_gradient_stops_and_angle(wp)?;
    Some((
        parsed.angle_deg as f64,
        format!("#{:06x}", parsed.start_rgb),
        format!("#{:06x}", parsed.end_rgb),
    ))
}

fn gradient_seed_color(wp: &str) -> Option<String> {
    style_math::gradient_seed_color(wp)
}

fn collect_native_formats(doc: &AxcutDocument) -> Vec<style_math::NativeFormatEntry> {
    style_math::collect_native_formats(doc)
}

fn is_auto_format_available(doc: &AxcutDocument) -> bool {
    style_math::is_auto_format_available(doc)
}

fn auto_format_dims(doc: &AxcutDocument) -> Option<(u32, u32)> {
    style_math::auto_format_dims(doc)
}

fn apply_aspect_ratio_selection(doc: &mut AxcutDocument, token: &str) {
    set_legacy_editor_field(doc, "aspectRatio", serde_json::json!(token));
}

fn format_fill_availability(doc: &AxcutDocument) -> FormatFillAvailability {
    style_math::format_fill_availability(doc)
}

fn apply_zoom_rotation_preset(
    z: &mut openscreen_core::document::AxcutZoomRegion,
    rot: Option<Rotation3DPreset>,
) {
    style_math::apply_zoom_rotation_preset(z, rot);
}

/// Visual state of the Inspector `Webcam crop` preview box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebcamCropPreviewState {
    /// A decoded webcam frame is available and rendered directly inside the crop box.
    LiveFrame,
    /// The active project/clip has a webcam track, waiting on async thumbnail decode.
    Loading,
    /// No active clip carries a webcam track.
    NoWebcam,
}

/// Decide what the `Webcam crop` preview box paints so an active webcam project never
/// erroneously falls back to `"No webcam"` while a live webcam track is present.
pub fn resolve_webcam_crop_preview_state(
    has_decoded_frame: bool,
    has_camera_track: bool,
) -> WebcamCropPreviewState {
    if has_decoded_frame {
        WebcamCropPreviewState::LiveFrame
    } else if has_camera_track {
        WebcamCropPreviewState::Loading
    } else {
        WebcamCropPreviewState::NoWebcam
    }
}

pub fn doc_has_camera_track(doc: &AxcutDocument) -> bool {
    doc.timeline.clips.iter().any(|c| {
        if c.inserted_speech
            .as_ref()
            .is_some_and(|m| m.has_generated_webcam())
        {
            return true;
        }
        doc.assets
            .iter()
            .find(|a| a.id == c.asset_id)
            .and_then(|a| a.camera_track.as_ref())
            .is_some_and(|ct| !ct.source_path.trim().is_empty())
    })
}

struct EffectsControls {
    tab_img: gtk4::ToggleButton,
    tab_grad: gtk4::ToggleButton,
    tab_col: gtk4::ToggleButton,
    bg_stack: gtk4::Stack,
    shown_wp_kind: Cell<WallpaperTabKind>,
    bg_motion_blur_box: gtk4::Box,
    wallpaper_buttons: Vec<(String, gtk4::Button)>,
    gradient_buttons: Vec<(String, gtk4::Button)>,
    grad_seed_btn: gtk4::ColorDialogButton,
    grad_seed_entry: gtk4::Entry,
    grad_seed_hex: Rc<RefCell<String>>,
    grad_seed_preview: gtk4::DrawingArea,
    grad_c1_btn: gtk4::ColorDialogButton,
    grad_c1_entry: gtk4::Entry,
    grad_c2_btn: gtk4::ColorDialogButton,
    grad_c2_entry: gtk4::Entry,
    grad_angle_spin: gtk4::SpinButton,
    color_buttons: Vec<(String, gtk4::Button)>,
    color_dialog_btn: gtk4::ColorDialogButton,
    custom_col_entry: gtk4::Entry,
    anim_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    blur_scale: gtk4::Scale,
    fmt_auto_state_lbl: gtk4::Label,
    format_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    orig_fmt_box: gtk4::Box,
    orig_fmt_grid: gtk4::Grid,
    orig_fmt_buttons: RefCell<Vec<(String, gtk4::ToggleButton)>>,
    orig_fmt_cache: RefCell<Vec<(String, u32, u32, usize)>>,
    recording_box: gtk4::Box,
    rec_whole: gtk4::ToggleButton,
    rec_follow: gtk4::ToggleButton,
    frame_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    frame_theme_box: gtk4::Box,
    frame_light: gtk4::ToggleButton,
    frame_dark: gtk4::ToggleButton,
    shadow_buttons: Vec<(f64, gtk4::ToggleButton)>,
    pad_scale: gtk4::Scale,
    rad_scale: gtk4::Scale,
    mb_scale: gtk4::Scale,
    lut_dropdown: gtk4::DropDown,
    lut_custom_path_cache: RefCell<Option<String>>,
    lut_reset_btn: gtk4::Button,
    lut_intensity_row: gtk4::Box,
    lut_intensity_scale: gtk4::Scale,
}

struct LayoutControls {
    preset_name_lbl: gtk4::Label,
    preset_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    webcam_all_box: gtk4::Box,
    webcam_pip_box: gtk4::Box,
    mirror_sw: gtk4::Switch,
    shrink_sw: gtk4::Switch,
    shadow_buttons: Vec<(f64, gtk4::ToggleButton)>,
    shape_square: gtk4::ToggleButton,
    shape_original: gtk4::ToggleButton,
    roundness_scale: gtk4::Scale,
    anchor_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    size_scale: gtk4::Scale,
    bg_mode_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    bg_keying_box: gtk4::Box,
    bg_keying_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    bg_onnx_hint: gtk4::Label,
    bg_chroma_box: gtk4::Box,
    bg_chroma_color_buttons: Vec<(&'static str, gtk4::Button)>,
    bg_chroma_sensitivity_scale: gtk4::Scale,
    bg_blur_box: gtk4::Box,
    bg_blur_scale: gtk4::Scale,
    bg_custom_box: gtk4::Box,
    bg_custom_tab_color: gtk4::ToggleButton,
    bg_custom_tab_gradient: gtk4::ToggleButton,
    bg_custom_tab_image: gtk4::ToggleButton,
    bg_custom_stack: gtk4::Stack,
    bg_color_buttons: Vec<(String, gtk4::Button)>,
    bg_color_entry: gtk4::Entry,
    bg_color_preview: gtk4::DrawingArea,
    bg_color_hex: Rc<RefCell<String>>,
    bg_gradient_buttons: Vec<(String, gtk4::Button)>,
    bg_image_label: gtk4::Label,
    bg_wallpaper_buttons: Vec<(String, gtk4::Button)>,
    crop_box: gtk4::DrawingArea,
    crop_reset_btn: gtk4::Button,
    no_webcam_notice: gtk4::Box,
    no_webcam_text: Rc<RefCell<String>>,
    loading_webcam_text: Rc<RefCell<String>>,
}

struct AudioControls {
    /// The volumes of the selected clip, empty without one.
    clip_box: gtk4::Box,
    /// Settings of an older project, empty without one.
    old_box: gtk4::Box,
    voice_enhance_sw: gtk4::Switch,
    echo_cancellation_sw: gtk4::Switch,
    echo_cancellation_hint: gtk4::Label,
    mix_to_mono_sw: gtk4::Switch,
    loudness_preset_dd: gtk4::DropDown,
}

struct CursorControls {
    show_sw: gtk4::Switch,
    cursor_body: gtk4::Box,
    auto_hide_sw: gtk4::Switch,
    model3d_row: gtk4::Box,
    model3d_sw: gtk4::Switch,
    touch_trail_row: gtk4::Box,
    touch_trail_sw: gtk4::Switch,
    blur_row: gtk4::Box,
    bounce_lbl: gtk4::Label,
    bounce_row: gtk4::Box,
    impact_sw: gtk4::Switch,
    click_sound_box: gtk4::Box,
    click_sound_sw: gtk4::Switch,
    click_sound_vol_row: gtk4::Box,
    click_sound_vol_scale: gtk4::Scale,
    cursor_types_section: gtk4::Box,
    cursor_types_grid_host: gtk4::Box,
    cursor_type_buttons: RefCell<Vec<(String, gtk4::ToggleButton)>>,
    cursor_types_state: Rc<RefCell<Vec<String>>>,
    cursor_types_cache_key: RefCell<(String, Vec<String>)>,
    theme_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    bounce_buttons: Vec<(f64, gtk4::ToggleButton)>,
    size_scale: gtk4::Scale,
    smooth_scale: gtk4::Scale,
    blur_scale: gtk4::Scale,
    keystrokes_section: gtk4::Box,
    keystrokes_show_sw: gtk4::Switch,
    keystrokes_body: gtk4::Box,
    keystrokes_position_buttons: Vec<(KeystrokePosition, gtk4::ToggleButton)>,
    keystrokes_size_buttons: Vec<(KeystrokeSize, gtk4::ToggleButton)>,
    keystrokes_theme_buttons: Vec<(KeystrokeTheme, gtk4::ToggleButton)>,
}

struct CaptionsControls {
    info_box: gtk4::Box,
    style_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    anchor_buttons: Vec<(&'static str, &'static str, gtk4::ToggleButton)>,
    inset_y_lbl: gtk4::Label,
    inset_y_scale: gtk4::Scale,
    inset_x_scale: gtk4::Scale,
    font_size_scale: gtk4::Scale,
    bold_sw: gtk4::Switch,
    bg_sw: gtk4::Switch,
    opacity_scale: gtk4::Scale,
    display_lang_lbl: gtk4::Label,
    revert_lang_btn: gtk4::Button,
    delete_tr_btn: gtk4::Button,
    export_srt_btn: gtk4::Button,
    export_vtt_btn: gtk4::Button,
}

pub struct FloatingInspectorWidget {
    pub root: gtk4::Box,
    pub card_frame: gtk4::Box,
    pub body_box: gtk4::Box,
    pub stack: gtk4::Stack,
    pub effects_scroll: gtk4::ScrolledWindow,
    pub layout_scroll: gtk4::ScrolledWindow,
    pub selection_icon_box: gtk4::Box,
    pub selection_label: gtk4::Label,
    pub selection_body: gtk4::Box,
    pub transcript_pane: TranscriptPaneWidget,
    pub transcript_sub_btn: gtk4::ToggleButton,
    pub captions_sub_btn: gtk4::ToggleButton,
    pub transcript_sub_stack: gtk4::Stack,
    pub rail_facet_buttons: Vec<(InspectorFacet, gtk4::ToggleButton)>,
    pub edit_clip_btn: gtk4::Button,
    pub export_srt_btn: gtk4::Button,
    pub export_vtt_btn: gtk4::Button,
    pub cursor_click_sound_sw: gtk4::Switch,
    pub cursor_keystrokes_section: gtk4::Box,
    pub cursor_keystrokes_sw: gtk4::Switch,
    pub cursor_touch_trail_sw: gtk4::Switch,
    pub cursor_theme_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    pub voice_enhance_sw: gtk4::Switch,
    pub echo_cancellation_sw: gtk4::Switch,
    pub mix_to_mono_sw: gtk4::Switch,
    pub loudness_preset_dd: gtk4::DropDown,
    pub webcam_crop_reset_btn: gtk4::Button,
    pub webcam_bg_mode_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    pub webcam_keying_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    pub webcam_chroma_color_buttons: Vec<(&'static str, gtk4::Button)>,
    pub webcam_chroma_sensitivity_scale: gtk4::Scale,
    effects_controls: EffectsControls,
    layout_controls: LayoutControls,
    audio_controls: AudioControls,
    cursor_controls: CursorControls,
    captions_controls: CaptionsControls,
    pub facet_buttons: Vec<(InspectorFacet, gtk4::ToggleButton)>,
    pub active_facet: Rc<RefCell<InspectorFacet>>,
    card_width_cap: Rc<Cell<i32>>,
    active_selection: Rc<RefCell<Option<TimelineSelection>>>,
    session: EditSession,
    locale: Rc<RefCell<LocaleCatalog>>,
    locale_reg: Rc<LocaleRegistry>,
    on_clear_selection: Rc<dyn Fn()>,
    on_open_edit_clip: Rc<dyn Fn(String)>,
}

impl FloatingInspectorWidget {
    pub fn new(deps: InspectorDeps) -> Self {
        let InspectorDeps {
            locale,
            doc,
            history,
            settings,
            vault,
            latest_webcam,
            on_tool,
            transcript_pane,
            on_facet_selected,
            on_clear_selection,
            on_open_edit_clip,
            on_open_preferences,
            on_doc_changed,
            on_toggle_mute,
            on_voice_enhance,
            on_echo_cancellation,
        } = deps;

        let session = EditSession::new(
            Rc::clone(&doc),
            Rc::clone(&history),
            Rc::clone(&on_doc_changed),
        );
        let locale_reg = Rc::new(LocaleRegistry::new());
        let catalog_snap = locale.borrow().clone();

        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        root.set_margin_top(19);
        root.set_margin_bottom(18);
        root.set_margin_end(20);
        root.set_valign(gtk4::Align::Fill);

        let card_frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        card_frame.add_css_class("openscreen-panel");
        card_frame.set_width_request(316);
        card_frame.set_hexpand(true);
        card_frame.set_valign(gtk4::Align::Fill);

        let body_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        body_box.set_hexpand(true);
        body_box.set_vexpand(true);
        body_box.set_margin_top(12);
        body_box.set_margin_bottom(12);
        // Horizontal padding lives inside each page/scroll child so scrollbars sit flush on the right edge.
        body_box.set_margin_start(0);
        body_box.set_margin_end(0);

        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);
        stack.set_hexpand(true);
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);

        // Facet 1: Composition / Effects
        let (effects_page, effects_controls) =
            build_effects_page(&catalog_snap, &locale_reg, session.clone());
        let effects_scroll = wrap_scroll(&effects_page);
        stack.add_named(&effects_scroll, Some(InspectorFacet::Effects.id()));

        // Facet 2: Camera Layout
        let (layout_page, layout_controls) = build_layout_page(
            &catalog_snap,
            Rc::clone(&locale),
            &locale_reg,
            session.clone(),
            Rc::clone(&latest_webcam),
        );
        let layout_scroll = wrap_scroll(&layout_page);
        stack.add_named(&layout_scroll, Some(InspectorFacet::Layout.id()));

        // Facet 3: Audio
        let _ = &on_toggle_mute;
        let (audio_page, audio_controls) = build_audio_page(
            &catalog_snap,
            &locale_reg,
            session.clone(),
            Rc::clone(&on_voice_enhance),
            Rc::clone(&on_echo_cancellation),
        );
        stack.add_named(&wrap_scroll(&audio_page), Some(InspectorFacet::Audio.id()));

        // Facet 4: Cursor + Auto-zoom
        let (cursor_page, cursor_controls) = build_cursor_page(
            &catalog_snap,
            Rc::clone(&locale),
            &locale_reg,
            session.clone(),
            on_tool,
        );
        stack.add_named(
            &wrap_scroll(&cursor_page),
            Some(InspectorFacet::Cursor.id()),
        );

        // Facet 5: Transcript + Captions segmented sub-toggle inside Transcript panel
        let (captions_page, captions_controls) = build_captions_page(
            &transcript_pane,
            &catalog_snap,
            Rc::clone(&locale),
            &locale_reg,
            session.clone(),
            Rc::clone(&vault),
            Rc::clone(&settings),
            Rc::clone(&on_open_preferences),
        );
        let transcript_host = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        transcript_host.set_vexpand(true);
        transcript_host.set_hexpand(true);

        let sub_tabs = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        sub_tabs.add_css_class("openscreen-mode-pill");
        sub_tabs.set_margin_start(12);
        sub_tabs.set_margin_end(12);
        let transcript_sub_btn = gtk4::ToggleButton::with_label(
            &catalog_snap.t_or("settings.facets.transcript", "Transcript"),
        );
        transcript_sub_btn.set_hexpand(true);
        transcript_sub_btn.set_active(true);
        locale_reg.bind_toggle(
            &transcript_sub_btn,
            "settings.facets.transcript",
            "Transcript",
        );
        let captions_sub_btn = gtk4::ToggleButton::with_label(
            &catalog_snap.t_or("settings.facets.captions", "Captions"),
        );
        captions_sub_btn.set_hexpand(true);
        captions_sub_btn.set_group(Some(&transcript_sub_btn));
        locale_reg.bind_toggle(&captions_sub_btn, "settings.facets.captions", "Captions");
        sub_tabs.append(&transcript_sub_btn);
        sub_tabs.append(&captions_sub_btn);

        let transcript_sub_stack = gtk4::Stack::new();
        transcript_sub_stack.set_vexpand(true);
        transcript_sub_stack.set_hexpand(true);
        transcript_sub_stack.set_hhomogeneous(false);
        transcript_sub_stack.set_vhomogeneous(false);
        transcript_sub_stack.add_named(&transcript_pane.root, Some("transcript"));
        transcript_sub_stack.add_named(&wrap_scroll(&captions_page), Some("captions"));
        transcript_sub_stack.set_visible_child_name("transcript");

        transcript_host.append(&sub_tabs);
        transcript_host.append(&transcript_sub_stack);
        stack.add_named(&transcript_host, Some(InspectorFacet::Transcript.id()));

        // Dynamic Selection Pane
        let selection_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        let sel_header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let selection_icon_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        selection_icon_box.append(&lucide_image(
            VectorIcon::ZoomIn,
            16,
            "#8b95a3",
            "zoom-in-symbolic",
        ));
        sel_header.append(&selection_icon_box);
        let selection_label = gtk4::Label::new(Some("Zoom"));
        selection_label.add_css_class("heading");
        selection_label.set_hexpand(true);
        selection_label.set_xalign(0.0);
        let close_sel_btn = gtk4::Button::new();
        close_sel_btn.add_css_class("flat");
        close_sel_btn.set_tooltip_text(Some(&catalog_snap.t_or("common.actions.close", "Close")));
        locale_reg.bind_tooltip(&close_sel_btn, "common.actions.close", "Close");
        close_sel_btn.set_child(Some(&lucide_image(
            VectorIcon::Close,
            14,
            "#8b95a3",
            "window-close-symbolic",
        )));
        {
            let cb = Rc::clone(&on_clear_selection);
            close_sel_btn.connect_clicked(move |_| cb());
        }
        sel_header.append(&selection_label);
        sel_header.append(&close_sel_btn);
        selection_box.append(&sel_header);
        selection_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let selection_body = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        selection_box.append(&selection_body);
        stack.add_named(&wrap_scroll(&selection_box), Some("selection"));

        stack.set_visible_child_name(InspectorFacet::Effects.id());
        body_box.append(&stack);
        card_frame.append(&body_box);

        // Right-edge canonical 5-facet vertical rail + explicit Edit Clip action
        let rail = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        rail.add_css_class("openscreen-rail");
        rail.set_size_request(52, 266);
        rail.set_valign(gtk4::Align::Start);
        let active_facet = Rc::new(RefCell::new(InspectorFacet::Effects));
        let card_width_cap = Rc::new(Cell::new(456_i32));
        let active_selection: Rc<RefCell<Option<TimelineSelection>>> = Rc::new(RefCell::new(None));
        let mut rail_facet_buttons = Vec::new();
        let mut first_btn: Option<gtk4::ToggleButton> = None;
        let mut transcript_rail_btn: Option<gtk4::ToggleButton> = None;

        for facet in RAIL_FACETS {
            let btn = gtk4::ToggleButton::new();
            let vicon = match facet {
                InspectorFacet::Effects => VectorIcon::SlidersHorizontal,
                InspectorFacet::Layout => VectorIcon::Camera,
                InspectorFacet::Audio => VectorIcon::AudioLines,
                InspectorFacet::Cursor => VectorIcon::MousePointer2,
                InspectorFacet::Transcript => VectorIcon::FileText,
                InspectorFacet::Captions => VectorIcon::Captions,
            };
            btn.set_child(Some(&lucide_image(vicon, 17, "#8b95a3", facet.icon_name())));
            btn.set_tooltip_text(Some(&catalog_snap.t(facet.title_key())));
            locale_reg.bind_tooltip(&btn, facet.title_key(), facet.id());
            if let Some(first) = &first_btn {
                btn.set_group(Some(first));
            } else {
                btn.set_active(true);
                first_btn = Some(btn.clone());
            }
            if facet == InspectorFacet::Transcript {
                transcript_rail_btn = Some(btn.clone());
            }
            {
                let stack_ref = stack.clone();
                let sub_stack_ref = transcript_sub_stack.clone();
                let cap_sub_ref = captions_sub_btn.clone();
                let card_ref = card_frame.clone();
                let cap_ref = Rc::clone(&card_width_cap);
                let af_ref = Rc::clone(&active_facet);
                let cb = Rc::clone(&on_facet_selected);
                btn.connect_toggled(move |b| {
                    if b.is_active() {
                        if facet == InspectorFacet::Transcript {
                            let on_captions = cap_sub_ref.is_active();
                            let eff = if on_captions {
                                InspectorFacet::Captions
                            } else {
                                InspectorFacet::Transcript
                            };
                            *af_ref.borrow_mut() = eff;
                            stack_ref.set_visible_child_name(InspectorFacet::Transcript.id());
                            sub_stack_ref.set_visible_child_name(if on_captions {
                                "captions"
                            } else {
                                "transcript"
                            });
                            let cap = cap_ref.get().max(260);
                            card_ref.set_width_request(if on_captions {
                                316.min(cap)
                            } else {
                                456.min(cap)
                            });
                            cb(eff);
                        } else {
                            *af_ref.borrow_mut() = facet;
                            stack_ref.set_visible_child_name(facet.id());
                            card_ref.set_width_request(316.min(cap_ref.get().max(260)));
                            cb(facet);
                        }
                    }
                });
            }
            rail.append(&btn);
            rail_facet_buttons.push((facet, btn));
        }

        if let Some(tr_rail_btn) = transcript_rail_btn {
            {
                let stack_ref = stack.clone();
                let sub_stack_ref = transcript_sub_stack.clone();
                let card_ref = card_frame.clone();
                let cap_ref = Rc::clone(&card_width_cap);
                let af_ref = Rc::clone(&active_facet);
                let tr_btn_ref = tr_rail_btn.clone();
                let cb = Rc::clone(&on_facet_selected);
                transcript_sub_btn.connect_toggled(move |b| {
                    if b.is_active() {
                        sub_stack_ref.set_visible_child_name("transcript");
                        stack_ref.set_visible_child_name(InspectorFacet::Transcript.id());
                        card_ref.set_width_request(456.min(cap_ref.get().max(260)));
                        *af_ref.borrow_mut() = InspectorFacet::Transcript;
                        if !tr_btn_ref.is_active() {
                            tr_btn_ref.set_active(true);
                        } else {
                            cb(InspectorFacet::Transcript);
                        }
                    }
                });
            }
            {
                let stack_ref = stack.clone();
                let sub_stack_ref = transcript_sub_stack.clone();
                let card_ref = card_frame.clone();
                let cap_ref = Rc::clone(&card_width_cap);
                let af_ref = Rc::clone(&active_facet);
                let tr_btn_ref = tr_rail_btn;
                let cb = Rc::clone(&on_facet_selected);
                captions_sub_btn.connect_toggled(move |b| {
                    if b.is_active() {
                        sub_stack_ref.set_visible_child_name("captions");
                        stack_ref.set_visible_child_name(InspectorFacet::Transcript.id());
                        card_ref.set_width_request(316.min(cap_ref.get().max(260)));
                        *af_ref.borrow_mut() = InspectorFacet::Captions;
                        if !tr_btn_ref.is_active() {
                            tr_btn_ref.set_active(true);
                        } else {
                            cb(InspectorFacet::Captions);
                        }
                    }
                });
            }
        }

        let rail_sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
        rail_sep.set_margin_top(2);
        rail_sep.set_margin_bottom(2);
        rail_sep.set_margin_start(6);
        rail_sep.set_margin_end(6);
        rail.append(&rail_sep);

        let edit_clip_btn = gtk4::Button::new();
        edit_clip_btn.add_css_class("flat");
        edit_clip_btn.set_size_request(38, 38);
        edit_clip_btn.set_child(Some(&lucide_image(
            VectorIcon::Pencil,
            17,
            "#8b95a3",
            "document-edit-symbolic",
        )));
        edit_clip_btn.set_tooltip_text(Some(
            &catalog_snap.t_or("editor.editClipDialog.title", "Edit clip"),
        ));
        locale_reg.bind_tooltip(&edit_clip_btn, "editor.editClipDialog.title", "Edit clip");
        {
            let doc_ref = Rc::clone(&doc);
            let sel_ref = Rc::clone(&active_selection);
            let open_cb = Rc::clone(&on_open_edit_clip);
            edit_clip_btn.connect_clicked(move |_| {
                let selected_clip = match sel_ref.borrow().as_ref() {
                    Some(TimelineSelection::Clip(cid)) => Some(cid.clone()),
                    _ => None,
                };
                let target = selected_clip.or_else(|| {
                    doc_ref
                        .borrow()
                        .timeline
                        .clips
                        .first()
                        .map(|c| c.id.clone())
                });
                if let Some(cid) = target {
                    open_cb(cid);
                }
            });
        }
        rail.append(&edit_clip_btn);

        let mut facet_buttons = rail_facet_buttons.clone();
        facet_buttons.push((InspectorFacet::Captions, captions_sub_btn.clone()));

        root.append(&card_frame);
        root.append(&rail);

        let export_srt_btn = captions_controls.export_srt_btn.clone();
        let export_vtt_btn = captions_controls.export_vtt_btn.clone();
        let cursor_click_sound_sw = cursor_controls.click_sound_sw.clone();
        let cursor_keystrokes_section = cursor_controls.keystrokes_section.clone();
        let cursor_keystrokes_sw = cursor_controls.keystrokes_show_sw.clone();
        let cursor_touch_trail_sw = cursor_controls.touch_trail_sw.clone();
        let cursor_theme_buttons = cursor_controls.theme_buttons.clone();
        let voice_enhance_sw = audio_controls.voice_enhance_sw.clone();
        let echo_cancellation_sw = audio_controls.echo_cancellation_sw.clone();
        let mix_to_mono_sw = audio_controls.mix_to_mono_sw.clone();
        let loudness_preset_dd = audio_controls.loudness_preset_dd.clone();
        let webcam_crop_reset_btn = layout_controls.crop_reset_btn.clone();
        let webcam_bg_mode_buttons = layout_controls.bg_mode_buttons.clone();
        let webcam_keying_buttons = layout_controls.bg_keying_buttons.clone();
        let webcam_chroma_color_buttons = layout_controls.bg_chroma_color_buttons.clone();
        let webcam_chroma_sensitivity_scale = layout_controls.bg_chroma_sensitivity_scale.clone();

        let widget = Self {
            root,
            card_frame,
            body_box,
            stack,
            effects_scroll,
            layout_scroll,
            selection_icon_box,
            selection_label,
            selection_body,
            transcript_pane,
            transcript_sub_btn,
            captions_sub_btn,
            transcript_sub_stack,
            rail_facet_buttons,
            edit_clip_btn,
            export_srt_btn,
            export_vtt_btn,
            cursor_click_sound_sw,
            cursor_keystrokes_section,
            cursor_keystrokes_sw,
            cursor_touch_trail_sw,
            cursor_theme_buttons,
            voice_enhance_sw,
            echo_cancellation_sw,
            mix_to_mono_sw,
            loudness_preset_dd,
            webcam_crop_reset_btn,
            webcam_bg_mode_buttons,
            webcam_keying_buttons,
            webcam_chroma_color_buttons,
            webcam_chroma_sensitivity_scale,
            effects_controls,
            layout_controls,
            audio_controls,
            cursor_controls,
            captions_controls,
            facet_buttons,
            active_facet,
            card_width_cap,
            active_selection,
            session,
            locale,
            locale_reg,
            on_clear_selection,
            on_open_edit_clip,
        };
        let initial_doc = widget.session.doc.borrow().clone();
        widget.sync_from_doc(&initial_doc);
        apply_interactive_cursors(&widget.root);
        widget
    }

    pub fn apply_locale(&self, catalog: &LocaleCatalog) {
        self.locale_reg.apply(catalog);
        self.transcript_pane.apply_locale();
        let doc = self.session.doc.borrow().clone();
        let active_key = read_camera_tile_key(&doc);
        self.layout_controls
            .preset_name_lbl
            .set_text(&camera_preset_label(catalog, &active_key));
        *self.layout_controls.no_webcam_text.borrow_mut() =
            catalog.t_or("settings.layout.noWebcam", "No webcam");
        *self.layout_controls.loading_webcam_text.borrow_mut() = catalog.t_or(
            "settings.layout.loadingWebcam",
            if catalog.locale.starts_with("fr") {
                "Chargement webcam…"
            } else {
                "Loading webcam…"
            },
        );
        self.session.with_sync_guard(|| {
            self.sync_effects_controls(&doc);
        });
        self.layout_controls.crop_box.queue_draw();
        self.session.with_sync_guard(|| {
            self.sync_cursor_controls(&doc);
            self.sync_captions_controls(&doc);
        });
        let cur_sel = self.active_selection.borrow().clone();
        if cur_sel.is_some() {
            self.show_selection(cur_sel.as_ref());
        }
    }

    pub fn queue_webcam_crop_redraw(&self) {
        self.layout_controls.crop_box.queue_draw();
    }

    /// Voices live in Transcript: open it there and start or finish a take.
    pub fn record_voice(&self) {
        self.transcript_sub_btn.set_active(true);
        for (facet, button) in &self.rail_facet_buttons {
            if *facet == InspectorFacet::Transcript {
                button.set_active(true);
            }
        }
        self.transcript_pane.record_voice();
    }

    pub fn is_transcript_wide_active(&self) -> bool {
        *self.active_facet.borrow() == InspectorFacet::Transcript
    }

    pub fn set_responsive_bounds(
        &self,
        max_card_width: i32,
        margin_top: i32,
        margin_bottom: i32,
        margin_end: i32,
    ) {
        let cap = max_card_width.max(260);
        self.card_width_cap.set(cap);
        let desired = if self.is_transcript_wide_active() {
            456
        } else {
            316
        };
        self.card_frame.set_width_request(desired.min(cap));
        self.root.set_margin_top(margin_top);
        self.root.set_margin_bottom(margin_bottom.max(12));
        self.root.set_margin_end(margin_end);
    }

    pub fn scroll_effects_to(&self, fraction: f64) {
        let adj = self.effects_scroll.vadjustment();
        let max_v = (adj.upper() - adj.page_size()).max(0.0);
        adj.set_value(max_v * fraction.clamp(0.0, 1.0));
    }

    pub fn scroll_layout_to(&self, fraction: f64) {
        let adj = self.layout_scroll.vadjustment();
        let max_v = (adj.upper() - adj.page_size()).max(0.0);
        adj.set_value(max_v * fraction.clamp(0.0, 1.0));
    }

    pub fn sync_recording_mute(&self, doc: &AxcutDocument) {
        self.sync_from_doc(doc);
    }

    pub fn sync_from_doc(&self, doc: &AxcutDocument) {
        self.session.with_sync_guard(|| {
            self.edit_clip_btn
                .set_sensitive(!doc.timeline.clips.is_empty());
            let has_cursor = doc_has_cursor(doc)
                || document_has_keystrokes_sidecar(doc)
                || read_keystroke_settings(doc).show_keystrokes;
            if let Some((_, cur_btn)) = self
                .rail_facet_buttons
                .iter()
                .find(|(f, _)| *f == InspectorFacet::Cursor)
            {
                cur_btn.set_visible(has_cursor);
            }
            let on_cursor = *self.active_facet.borrow() == InspectorFacet::Cursor;
            if !has_cursor && on_cursor {
                if let Some((_, fx_btn)) = self.rail_facet_buttons.first() {
                    fx_btn.set_active(true);
                }
            }
            self.sync_effects_controls(doc);
            self.sync_layout_controls(doc);
            self.sync_audio_controls(doc);
            self.sync_cursor_controls(doc);
            self.sync_captions_controls(doc);
        });
        if !self.session.in_commit.get() {
            self.show_clip_volumes();
        }
        if !self.session.in_commit.get()
            && self.stack.visible_child_name().as_deref() == Some("selection")
        {
            let active = self.active_selection.borrow().clone();
            if let Some(sel) = active {
                if selection_exists_in_doc(doc, &sel) {
                    self.show_selection(Some(&sel));
                } else {
                    self.show_selection(None);
                }
            }
        }
    }

    fn sync_effects_controls(&self, doc: &AxcutDocument) {
        let le = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
        let wp = le
            .and_then(|m| m.get("wallpaper"))
            .and_then(|v| v.as_str())
            .unwrap_or(openscreen_core::scene::DEFAULT_WALLPAPER);

        // Sync active wallpaper/gradient/color swatch borders
        for (spec, btn) in &self.effects_controls.wallpaper_buttons {
            if spec == wp {
                btn.add_css_class("openscreen-wallpaper-thumb-active");
            } else {
                btn.remove_css_class("openscreen-wallpaper-thumb-active");
            }
        }
        for (spec, btn) in &self.effects_controls.gradient_buttons {
            if spec == wp {
                btn.add_css_class("openscreen-swatch-active");
            } else {
                btn.remove_css_class("openscreen-swatch-active");
            }
        }
        for (hex, btn) in &self.effects_controls.color_buttons {
            if hex.eq_ignore_ascii_case(wp) {
                btn.add_css_class("openscreen-swatch-active");
            } else {
                btn.remove_css_class("openscreen-swatch-active");
            }
        }

        // Sync background tab ONLY when the active wallpaper genuinely changes kind (matching
        // v2.5 `WallpaperPicker` `shownKind`), so browsing tabs never gets yanked back.
        let wp_kind = classify_wallpaper_kind(wp, le);
        let is_color = wp_kind == WallpaperTabKind::Color;
        if self.effects_controls.shown_wp_kind.get() != wp_kind {
            self.effects_controls.shown_wp_kind.set(wp_kind);
            match wp_kind {
                WallpaperTabKind::Color => {
                    if !self.effects_controls.tab_col.is_active() {
                        self.effects_controls.tab_col.set_active(true);
                    }
                    self.effects_controls
                        .bg_stack
                        .set_visible_child_name("color");
                }
                WallpaperTabKind::Gradient => {
                    if !self.effects_controls.tab_grad.is_active() {
                        self.effects_controls.tab_grad.set_active(true);
                    }
                    self.effects_controls
                        .bg_stack
                        .set_visible_child_name("gradient");
                }
                WallpaperTabKind::Image => {
                    if !self.effects_controls.tab_img.is_active() {
                        self.effects_controls.tab_img.set_active(true);
                    }
                    self.effects_controls
                        .bg_stack
                        .set_visible_child_name("image");
                }
            }
        }
        // Animation + Blur depend on the active wallpaper (`wallpaperAcceptsMotion`), not the open tab.
        self.effects_controls
            .bg_motion_blur_box
            .set_visible(!is_color);

        // Sync custom color picker + hex entry when active wallpaper is a solid color.
        if let Some(norm_col) = is_color.then(|| normalize_hex_color(wp)).flatten() {
            if self.effects_controls.custom_col_entry.text() != norm_col {
                self.effects_controls.custom_col_entry.set_text(&norm_col);
            }
            let rgba = hex_to_rgba(&norm_col);
            if rgba_to_hex(self.effects_controls.color_dialog_btn.rgba()) != norm_col {
                self.effects_controls.color_dialog_btn.set_rgba(&rgba);
            }
        }

        // Sync one-color gradient seed + 2-stop custom gradient builder when active wallpaper is a gradient.
        if wp_kind == WallpaperTabKind::Gradient {
            let cur_seed = self.effects_controls.grad_seed_hex.borrow().clone();
            if one_color_gradient(&cur_seed) != wp {
                let next_seed =
                    gradient_seed_color(wp).unwrap_or_else(|| GRADIENT_SEED_FALLBACK.to_string());
                *self.effects_controls.grad_seed_hex.borrow_mut() = next_seed.clone();
                if self.effects_controls.grad_seed_entry.text() != next_seed {
                    self.effects_controls.grad_seed_entry.set_text(&next_seed);
                }
                let rgba = hex_to_rgba(&next_seed);
                if rgba_to_hex(self.effects_controls.grad_seed_btn.rgba()) != next_seed {
                    self.effects_controls.grad_seed_btn.set_rgba(&rgba);
                }
                self.effects_controls.grad_seed_preview.queue_draw();
            }
            if let Some((angle, s1, s2)) = extract_gradient_stops_and_angle(wp) {
                if self.effects_controls.grad_c1_entry.text() != s1 {
                    self.effects_controls.grad_c1_entry.set_text(&s1);
                }
                if rgba_to_hex(self.effects_controls.grad_c1_btn.rgba()) != s1 {
                    self.effects_controls
                        .grad_c1_btn
                        .set_rgba(&hex_to_rgba(&s1));
                }
                if self.effects_controls.grad_c2_entry.text() != s2 {
                    self.effects_controls.grad_c2_entry.set_text(&s2);
                }
                if rgba_to_hex(self.effects_controls.grad_c2_btn.rgba()) != s2 {
                    self.effects_controls
                        .grad_c2_btn
                        .set_rgba(&hex_to_rgba(&s2));
                }
                if (self.effects_controls.grad_angle_spin.value() - angle).abs() > 0.5 {
                    self.effects_controls.grad_angle_spin.set_value(angle);
                }
            }
        }

        let motion = le
            .and_then(|m| m.get("wallpaperMotion"))
            .and_then(|v| v.as_str())
            .unwrap_or("none");
        for &(val, ref btn) in &self.effects_controls.anim_buttons {
            if val == motion && !btn.is_active() {
                btn.set_active(true);
            }
        }

        let blur = le
            .and_then(|m| m.get("backgroundBlur"))
            .and_then(|v| v.as_f64())
            .map(unit_scalar_to_pct)
            .unwrap_or(0.0);
        if (self.effects_controls.blur_scale.value() - blur).abs() > 0.25 {
            self.effects_controls.blur_scale.set_value(blur);
        }

        let cat = self.locale.borrow();
        let fmt = le
            .and_then(|m| m.get("aspectRatio"))
            .and_then(|v| v.as_str())
            .unwrap_or("auto");
        let auto_available = is_auto_format_available(doc);
        let auto_dims = auto_format_dims(doc);
        let auto_state_txt = if !auto_available {
            Some(cat.t_or(
                "settings.effects.formatAutoMixed",
                if cat.locale.starts_with("fr") {
                    "Clips différents"
                } else {
                    "Clips differ"
                },
            ))
        } else {
            auto_dims.map(|(w, h)| format!("{w}×{h}"))
        };
        if fmt == "auto" {
            if let Some(ref st) = auto_state_txt {
                self.effects_controls.fmt_auto_state_lbl.set_text(st);
                self.effects_controls.fmt_auto_state_lbl.set_visible(true);
            } else {
                self.effects_controls.fmt_auto_state_lbl.set_visible(false);
            }
        } else {
            self.effects_controls.fmt_auto_state_lbl.set_visible(false);
        }

        for &(val, ref btn) in &self.effects_controls.format_buttons {
            let should_active = val == fmt;
            if btn.is_active() != should_active {
                btn.set_active(should_active);
            }
            if val == "auto" {
                btn.set_sensitive(auto_available);
                let auto_lbl = cat.t_or("settings.effects.formatAuto", "Auto");
                if let Some(ref st) = auto_state_txt {
                    btn.set_tooltip_text(Some(&format!("{auto_lbl} · {st}")));
                } else {
                    btn.set_tooltip_text(Some(&auto_lbl));
                }
            }
        }

        // Dynamic Original row enumerating distinct post-crop clip shapes (`"W:H · width×height"`).
        let native_formats = collect_native_formats(doc);
        let cache_key: Vec<(String, u32, u32, usize)> = native_formats
            .iter()
            .map(|f| (f.token.clone(), f.width, f.height, f.clip_count))
            .collect();
        if *self.effects_controls.orig_fmt_cache.borrow() != cache_key {
            *self.effects_controls.orig_fmt_cache.borrow_mut() = cache_key;
            while let Some(child) = self.effects_controls.orig_fmt_grid.first_child() {
                self.effects_controls.orig_fmt_grid.remove(&child);
            }
            let mut next_btns = Vec::with_capacity(native_formats.len());
            let cols = native_formats.len().clamp(1, 2) as i32;
            let show_counts = native_formats.len() > 1;
            for (idx, entry) in native_formats.iter().enumerate() {
                let label = format!("{} · {}×{}", entry.token, entry.width, entry.height);
                let btn = gtk4::ToggleButton::with_label(&label);
                btn.add_css_class("openscreen-seg-btn");
                btn.set_hexpand(true);
                if show_counts {
                    let count_str = if entry.clip_count == 1 {
                        "1 clip".to_string()
                    } else {
                        format!("{} clips", entry.clip_count)
                    };
                    btn.set_tooltip_text(Some(&format!("{label} · {count_str}")));
                } else {
                    btn.set_tooltip_text(Some(&label));
                }
                btn.set_active(entry.token == fmt);
                let sess = self.session.clone();
                let tok = entry.token.clone();
                btn.connect_toggled(move |b| {
                    if sess.syncing.get() {
                        return;
                    }
                    if !b.is_active() {
                        let cur = sess
                            .doc
                            .borrow()
                            .legacy_editor
                            .as_ref()
                            .and_then(|v| v.get("aspectRatio"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("auto")
                            .to_string();
                        if cur == tok {
                            sess.with_sync_guard(|| b.set_active(true));
                        }
                        return;
                    }
                    sess.commit("Change format", |d| {
                        apply_aspect_ratio_selection(d, &tok);
                        true
                    });
                });
                self.effects_controls.orig_fmt_grid.attach(
                    &btn,
                    (idx as i32) % cols,
                    (idx as i32) / cols,
                    1,
                    1,
                );
                next_btns.push((entry.token.clone(), btn));
            }
            apply_interactive_cursors(&self.effects_controls.orig_fmt_grid);
            *self.effects_controls.orig_fmt_buttons.borrow_mut() = next_btns;
        }
        self.effects_controls
            .orig_fmt_box
            .set_visible(!native_formats.is_empty());
        for (tok, btn) in self.effects_controls.orig_fmt_buttons.borrow().iter() {
            let should_active = tok == fmt;
            if btn.is_active() != should_active {
                btn.set_active(should_active);
            }
        }
        drop(cat);

        let fill_avail = format_fill_availability(doc);
        let show_rec_fill = fill_avail == FormatFillAvailability::Available;
        self.effects_controls
            .recording_box
            .set_visible(show_rec_fill);
        let follow = le
            .and_then(|m| m.get("formatFollowCursor"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if follow {
            if !self.effects_controls.rec_follow.is_active() {
                self.effects_controls.rec_follow.set_active(true);
            }
        } else if !self.effects_controls.rec_whole.is_active() {
            self.effects_controls.rec_whole.set_active(true);
        }

        let frame = le
            .and_then(|m| m.get("frame").or_else(|| m.get("frameStyle")))
            .and_then(|v| v.as_str())
            .unwrap_or("none");
        for &(val, ref btn) in &self.effects_controls.frame_buttons {
            if val == frame && !btn.is_active() {
                btn.set_active(true);
            }
        }
        self.effects_controls
            .frame_theme_box
            .set_visible(frame != "none");
        let ftheme = le
            .and_then(|m| m.get("frameTheme"))
            .and_then(|v| v.as_str())
            .unwrap_or("dark");
        if ftheme.eq_ignore_ascii_case("light") {
            if !self.effects_controls.frame_light.is_active() {
                self.effects_controls.frame_light.set_active(true);
            }
        } else if !self.effects_controls.frame_dark.is_active() {
            self.effects_controls.frame_dark.set_active(true);
        }

        let shadow = le
            .and_then(|m| m.get("shadowIntensity"))
            .and_then(|v| v.as_f64())
            .unwrap_or(ShadowLevelKind::Medium.intensity());
        for &(val, ref btn) in &self.effects_controls.shadow_buttons {
            if (shadow - val).abs() < 0.14 && !btn.is_active() {
                btn.set_active(true);
            }
        }

        let pad = le
            .and_then(|m| m.get("padding"))
            .and_then(|v| v.as_f64())
            .unwrap_or(DEFAULT_STYLE_RANGES.screen_padding_pct_default as f64)
            .clamp(
                DEFAULT_STYLE_RANGES.screen_padding_pct_min as f64,
                DEFAULT_STYLE_RANGES.screen_padding_pct_max as f64,
            );
        if (self.effects_controls.pad_scale.value() - pad).abs() > 0.25 {
            self.effects_controls.pad_scale.set_value(pad);
        }
        let rad = le
            .and_then(|m| m.get("borderRadius"))
            .and_then(|v| v.as_f64())
            .unwrap_or(DEFAULT_STYLE_RANGES.screen_roundness_px_default as f64)
            .clamp(
                DEFAULT_STYLE_RANGES.screen_roundness_px_min as f64,
                DEFAULT_STYLE_RANGES.screen_roundness_px_max as f64,
            );
        if (self.effects_controls.rad_scale.value() - rad).abs() > 0.25 {
            self.effects_controls.rad_scale.set_value(rad);
        }
        let mb = le
            .and_then(|m| m.get("motionBlurAmount"))
            .and_then(|v| v.as_f64())
            .map(unit_scalar_to_pct)
            .unwrap_or(0.0);
        if (self.effects_controls.mb_scale.value() - mb).abs() > 0.25 {
            self.effects_controls.mb_scale.set_value(mb);
        }

        let active_lut =
            openscreen_core::lut::read_color_lut_settings(le, doc.color_lut.as_ref());
        let custom_path = active_lut
            .as_ref()
            .and_then(|c| c.resolved_custom_path().map(ToOwned::to_owned));
        let preset_id = active_lut
            .as_ref()
            .map(openscreen_core::lut::ColorLutSettings::canonical_preset_id)
            .unwrap_or_else(|| openscreen_core::lut::LUT_PRESET_NONE.to_owned());
        let intensity_pct = active_lut
            .as_ref()
            .map(|c| f64::from(c.effective_intensity()) * 100.0)
            .unwrap_or(100.0);
        let is_active = active_lut.is_some();

        let prev_custom = self.effects_controls.lut_custom_path_cache.borrow().clone();
        if prev_custom != custom_path {
            let cat = self.locale.borrow();
            let mut labels: Vec<String> = openscreen_core::lut::BUILTIN_LUT_PRESETS
                .iter()
                .map(|s| cat.t_or(s.i18n_key, s.label))
                .collect();
            if let Some(cp) = custom_path.as_deref() {
                let fname = std::path::Path::new(cp)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(cp);
                labels.push(fname.to_owned());
            }
            let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
            let model = gtk4::StringList::new(&refs);
            self.effects_controls.lut_dropdown.set_model(Some(&model));
            *self.effects_controls.lut_custom_path_cache.borrow_mut() = custom_path.clone();
        }
        let target_idx: u32 = if custom_path.is_some()
            && preset_id == openscreen_core::lut::LUT_PRESET_CUSTOM
        {
            openscreen_core::lut::BUILTIN_LUT_PRESETS.len() as u32
        } else {
            openscreen_core::lut::BUILTIN_LUT_PRESETS
                .iter()
                .position(|s| s.id == preset_id)
                .unwrap_or(0) as u32
        };
        if self.effects_controls.lut_dropdown.selected() != target_idx {
            self.effects_controls.lut_dropdown.set_selected(target_idx);
        }
        self.effects_controls.lut_reset_btn.set_visible(is_active);
        self.effects_controls.lut_intensity_row.set_visible(is_active);
        if (self.effects_controls.lut_intensity_scale.value() - intensity_pct).abs() > 0.25 {
            self.effects_controls
                .lut_intensity_scale
                .set_value(intensity_pct);
        }
    }

    fn sync_layout_controls(&self, doc: &AxcutDocument) {
        let le = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
        let preset = read_camera_preset(doc);
        let tile_key = read_camera_tile_key(doc);
        let cat = self.locale.borrow();
        self.layout_controls
            .preset_name_lbl
            .set_text(&camera_preset_label(&cat, &tile_key));
        drop(cat);
        for &(val, ref btn) in &self.layout_controls.preset_buttons {
            let should_be_active = val == tile_key;
            if btn.is_active() != should_be_active {
                btn.set_active(should_be_active);
            }
            if let Some(child) = btn.child() {
                child.queue_draw();
            }
        }
        self.layout_controls
            .webcam_all_box
            .set_visible(preset != "no-webcam");
        self.layout_controls
            .webcam_pip_box
            .set_visible(preset == "picture-in-picture");

        let mirrored = le
            .and_then(|m| m.get("webcamMirrored").or_else(|| m.get("webcamMirror")))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if self.layout_controls.mirror_sw.is_active() != mirrored {
            self.layout_controls.mirror_sw.set_active(mirrored);
        }
        let shrink = le
            .and_then(|m| m.get("webcamReactiveZoom"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if self.layout_controls.shrink_sw.is_active() != shrink {
            self.layout_controls.shrink_sw.set_active(shrink);
        }
        let wsh = le
            .and_then(|m| m.get("webcamShadowIntensity"))
            .and_then(|v| v.as_f64())
            .unwrap_or(ShadowLevelKind::Medium.intensity());
        for &(val, ref btn) in &self.layout_controls.shadow_buttons {
            if (wsh - val).abs() < 0.14 && !btn.is_active() {
                btn.set_active(true);
            }
        }
        let shape = le
            .and_then(|m| m.get("webcamMaskShape"))
            .and_then(|v| v.as_str())
            .unwrap_or("square");
        if matches!(shape, "rectangle" | "original") {
            if !self.layout_controls.shape_original.is_active() {
                self.layout_controls.shape_original.set_active(true);
            }
        } else if !self.layout_controls.shape_square.is_active() {
            self.layout_controls.shape_square.set_active(true);
        }
        let round = le
            .and_then(|m| m.get("webcamRoundness"))
            .and_then(|v| v.as_f64())
            .unwrap_or_else(|| default_webcam_roundness_for_shape(shape))
            .clamp(0.0, 1.0)
            * 100.0;
        if (self.layout_controls.roundness_scale.value() - round).abs() > 0.5 {
            self.layout_controls.roundness_scale.set_value(round);
        }
        let anchor = le
            .and_then(|m| m.get("webcamAnchor"))
            .and_then(|v| v.as_str())
            .unwrap_or("bottom-right");
        for &(val, ref btn) in &self.layout_controls.anchor_buttons {
            if val == anchor && !btn.is_active() {
                btn.set_active(true);
            }
            if let Some(child) = btn.child() {
                child.queue_draw();
            }
        }
        let size = le
            .and_then(|m| m.get("webcamSizePreset"))
            .and_then(|v| v.as_f64())
            .unwrap_or(DEFAULT_STYLE_RANGES.cam_size_pct_default as f64)
            .clamp(
                DEFAULT_STYLE_RANGES.cam_size_pct_min as f64,
                DEFAULT_STYLE_RANGES.cam_size_pct_max as f64,
            );
        if (self.layout_controls.size_scale.value() - size).abs() > 0.25 {
            self.layout_controls.size_scale.set_value(size);
        }
        self.layout_controls
            .no_webcam_notice
            .set_visible(!doc_has_camera_track(doc));

        // Sync Webcam Background mode, keying method (AI / Green screen), chroma key, blur, and custom color/image
        let bg_mode = read_webcam_bg_mode(doc);
        let keying = read_webcam_keying_method(doc);
        let bg_active = bg_mode != "none";
        for &(val, ref btn) in &self.layout_controls.bg_mode_buttons {
            if val == bg_mode && !btn.is_active() {
                btn.set_active(true);
            }
        }
        self.layout_controls.bg_keying_box.set_visible(bg_active);
        for &(val, ref btn) in &self.layout_controls.bg_keying_buttons {
            if val == keying && !btn.is_active() {
                btn.set_active(true);
            }
        }
        self.layout_controls
            .bg_onnx_hint
            .set_visible(bg_active && keying == "ai" && !onnx_segmentation_ready());
        self.layout_controls
            .bg_chroma_box
            .set_visible(bg_active && keying == "chromakey");
        let chroma_color = read_webcam_chroma_key_color(doc);
        for &(hex, ref btn) in &self.layout_controls.bg_chroma_color_buttons {
            if hex.eq_ignore_ascii_case(&chroma_color) {
                btn.add_css_class("openscreen-swatch-active");
            } else {
                btn.remove_css_class("openscreen-swatch-active");
            }
        }
        let chroma_sim_pct = read_webcam_chroma_key_similarity_pct(doc);
        if (self.layout_controls.bg_chroma_sensitivity_scale.value() - chroma_sim_pct).abs() > 0.5 {
            self.layout_controls
                .bg_chroma_sensitivity_scale
                .set_value(chroma_sim_pct);
        }
        self.layout_controls
            .bg_blur_box
            .set_visible(bg_mode == "blur");
        self.layout_controls
            .bg_custom_box
            .set_visible(bg_mode == "custom");
        let blur_pct = read_webcam_blur_pct(doc);
        if (self.layout_controls.bg_blur_scale.value() - blur_pct).abs() > 0.5 {
            self.layout_controls.bg_blur_scale.set_value(blur_pct);
        }
        let custom_wp = read_webcam_wallpaper(doc);
        let trimmed_wp = custom_wp.trim();
        let is_hex = trimmed_wp.starts_with('#');
        let is_grad = trimmed_wp.starts_with("linear-gradient(");
        if is_hex {
            if !self.layout_controls.bg_custom_tab_color.is_active() {
                self.layout_controls.bg_custom_tab_color.set_active(true);
            }
            self.layout_controls
                .bg_custom_stack
                .set_visible_child_name("color");
            if self.layout_controls.bg_color_entry.text() != custom_wp {
                self.layout_controls.bg_color_entry.set_text(&custom_wp);
            }
            *self.layout_controls.bg_color_hex.borrow_mut() = custom_wp.clone();
            self.layout_controls.bg_color_preview.queue_draw();
        } else if is_grad {
            if !self.layout_controls.bg_custom_tab_gradient.is_active() {
                self.layout_controls.bg_custom_tab_gradient.set_active(true);
            }
            self.layout_controls
                .bg_custom_stack
                .set_visible_child_name("gradient");
        } else {
            if !self.layout_controls.bg_custom_tab_image.is_active() {
                self.layout_controls.bg_custom_tab_image.set_active(true);
            }
            self.layout_controls
                .bg_custom_stack
                .set_visible_child_name("image");
            let fname = Path::new(&custom_wp)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| custom_wp.clone());
            self.layout_controls.bg_image_label.set_text(&fname);
        }
        for (hex, btn) in &self.layout_controls.bg_color_buttons {
            if hex.eq_ignore_ascii_case(&custom_wp) {
                btn.add_css_class("openscreen-swatch-active");
            } else {
                btn.remove_css_class("openscreen-swatch-active");
            }
        }
        for (spec, btn) in &self.layout_controls.bg_gradient_buttons {
            if spec == &custom_wp {
                btn.add_css_class("openscreen-swatch-active");
            } else {
                btn.remove_css_class("openscreen-swatch-active");
            }
        }
        for (spec, btn) in &self.layout_controls.bg_wallpaper_buttons {
            if spec == &custom_wp {
                btn.add_css_class("openscreen-wallpaper-thumb-active");
            } else {
                btn.remove_css_class("openscreen-wallpaper-thumb-active");
            }
        }

        // Sync interactive free-aspect Webcam Crop Reset button and canvas
        let crop = read_webcam_crop(doc);
        self.layout_controls
            .crop_reset_btn
            .set_sensitive(is_webcam_cropped(crop));
        self.layout_controls.crop_box.queue_draw();
    }

    fn sync_audio_controls(&self, doc: &AxcutDocument) {
        let voice_enhance = doc_voice_enhance_enabled(doc);
        if self.audio_controls.voice_enhance_sw.is_active() != voice_enhance {
            self.audio_controls
                .voice_enhance_sw
                .set_active(voice_enhance);
        }
        let echo_cancel = doc_echo_cancellation_enabled(doc);
        if self.audio_controls.echo_cancellation_sw.is_active() != echo_cancel {
            self.audio_controls
                .echo_cancellation_sw
                .set_active(echo_cancel);
        }
        let has_ref = openscreen_core::take_sounds::doc_has_aec_reference(doc);
        self.audio_controls.echo_cancellation_hint.set_visible(!has_ref);
        let mix_mono = doc.mix_to_mono();
        if self.audio_controls.mix_to_mono_sw.is_active() != mix_mono {
            self.audio_controls.mix_to_mono_sw.set_active(mix_mono);
        }
        let target_idx = openscreen_core::document::LoudnessPreset::ALL
            .iter()
            .position(|&p| p == doc.loudness_preset())
            .unwrap_or(2) as u32;
        if self.audio_controls.loudness_preset_dd.selected() != target_idx {
            self.audio_controls
                .loudness_preset_dd
                .set_selected(target_idx);
        }
    }

    pub fn cursor_size_scale(&self) -> &gtk4::Scale {
        &self.cursor_controls.size_scale
    }

    pub fn sync_cursor_controls(&self, doc: &AxcutDocument) {
        self.session.with_sync_guard(|| {
            let le = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
            let show = le
                .and_then(|m| m.get("cursorShow"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let auto_hide = le
                .and_then(|m| m.get("cursorAutoHide"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let model3d = le
                .and_then(|m| m.get("cursorModel3d").or_else(|| m.get("cursor3d")))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let touch_trail = le
                .and_then(|m| {
                    m.get("cursorTouchTrail").or_else(|| {
                        m.get("cursor")
                            .and_then(|c| c.as_object())
                            .and_then(|c| c.get("touchTrail"))
                    })
                })
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let impact = le
                .and_then(|m| m.get("cursorClickImpact"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let click_sound = le
                .and_then(|m| m.get("cursorClickSound"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let click_vol_db = le
                .and_then(|m| m.get("cursorClickSoundGainDb"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0)
                .clamp(-24.0, 0.0);
            let theme = le
                .and_then(|m| m.get("cursorTheme"))
                .and_then(|v| v.as_str())
                .unwrap_or("default");
            let size = le
                .and_then(|m| m.get("cursorSize"))
                .and_then(|v| v.as_f64())
                .unwrap_or(3.6)
                .clamp(0.5, 6.0);
            let smooth = le
                .and_then(|m| m.get("cursorSmoothing"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.3)
                .clamp(0.0, 1.0);
            let blur = le
                .and_then(|m| m.get("cursorMotionBlur"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.35)
                .clamp(0.0, 1.0);
            let bounce = le
                .and_then(|m| m.get("cursorClickBounce"))
                .and_then(|v| {
                    v.as_f64()
                        .or_else(|| v.as_bool().map(|b| if b { 1.0 } else { 0.0 }))
                })
                .unwrap_or(1.0);

            if self.cursor_controls.show_sw.is_active() != show {
                self.cursor_controls.show_sw.set_active(show);
            }
            self.cursor_controls.cursor_body.set_visible(show);
            if self.cursor_controls.auto_hide_sw.is_active() != auto_hide {
                self.cursor_controls.auto_hide_sw.set_active(auto_hide);
            }
            if self.cursor_controls.model3d_sw.is_active() != model3d {
                self.cursor_controls.model3d_sw.set_active(model3d);
            }
            if self.cursor_controls.touch_trail_sw.is_active() != touch_trail {
                self.cursor_controls.touch_trail_sw.set_active(touch_trail);
            }
            if self.cursor_controls.impact_sw.is_active() != impact {
                self.cursor_controls.impact_sw.set_active(impact);
            }
            self.cursor_controls.click_sound_box.set_visible(show);
            if self.cursor_controls.click_sound_sw.is_active() != click_sound {
                self.cursor_controls.click_sound_sw.set_active(click_sound);
            }
            self.cursor_controls
                .click_sound_vol_row
                .set_visible(show && click_sound);
            if (self.cursor_controls.click_sound_vol_scale.value() - click_vol_db).abs() > 0.1 {
                self.cursor_controls
                    .click_sound_vol_scale
                    .set_value(click_vol_db);
            }

            let norm_theme = CURSOR_THEME_IDS
                .iter()
                .find(|(id, _)| *id == theme)
                .map(|(id, _)| *id)
                .unwrap_or("default");
            let is_touch = norm_theme == "touch";
            self.cursor_controls.model3d_row.set_visible(!is_touch);
            self.cursor_controls.touch_trail_row.set_visible(is_touch);
            self.cursor_controls.blur_row.set_visible(!is_touch);
            self.cursor_controls.bounce_lbl.set_visible(!is_touch);
            self.cursor_controls.bounce_row.set_visible(!is_touch);
            for &(id, ref btn) in &self.cursor_controls.theme_buttons {
                if id == norm_theme && !btn.is_active() {
                    btn.set_active(true);
                }
            }
            for &(lvl, ref btn) in &self.cursor_controls.bounce_buttons {
                if (bounce - lvl).abs() < 0.05 && !btn.is_active() {
                    btn.set_active(true);
                }
            }
            if (self.cursor_controls.size_scale.value() - size).abs() > 0.01 {
                self.cursor_controls.size_scale.set_value(size);
            }
            if (self.cursor_controls.smooth_scale.value() - smooth * 100.0).abs() > 0.5 {
                self.cursor_controls.smooth_scale.set_value(smooth * 100.0);
            }
            if (self.cursor_controls.blur_scale.value() - blur * 100.0).abs() > 0.5 {
                self.cursor_controls.blur_scale.set_value(blur * 100.0);
            }

            // Per-cursor-type override grid (canonical `cursorAsArrow`; hidden for Touch style)
            self.cursor_controls
                .cursor_types_section
                .set_visible(show && !is_touch);
            let all_types = effective_cursor_types(doc);
            *self.cursor_controls.cursor_types_state.borrow_mut() = all_types.clone();
            let as_arrow = read_cursor_as_arrow(doc, &all_types);
            let cache_key = (norm_theme.to_string(), all_types.clone());
            let needs_rebuild = *self.cursor_controls.cursor_types_cache_key.borrow() != cache_key;
            if needs_rebuild {
                let btns = rebuild_cursor_types_grid(
                    &self.cursor_controls.cursor_types_grid_host,
                    norm_theme,
                    &all_types,
                    &as_arrow,
                    &self.locale,
                    &self.session,
                    &self.cursor_controls.cursor_types_state,
                );
                *self.cursor_controls.cursor_type_buttons.borrow_mut() = btns;
                *self.cursor_controls.cursor_types_cache_key.borrow_mut() = cache_key;
            } else {
                let cat = self.locale.borrow().clone();
                for (shape, btn) in self.cursor_controls.cursor_type_buttons.borrow().iter() {
                    let kept = !as_arrow.iter().any(|s| s == shape);
                    if btn.is_active() != kept {
                        btn.set_active(kept);
                    }
                    btn.set_opacity(if kept { 1.0 } else { 0.45 });
                    btn.set_tooltip_text(Some(&cursor_type_tooltip(&cat, shape, kept)));
                }
            }

            // Keystrokes overlay section (`cur.keystrokes`, PR #1633)
            let ks = read_keystroke_settings(doc);
            if self.cursor_controls.keystrokes_show_sw.is_active() != ks.show_keystrokes {
                self.cursor_controls
                    .keystrokes_show_sw
                    .set_active(ks.show_keystrokes);
            }
            self.cursor_controls
                .keystrokes_body
                .set_visible(ks.show_keystrokes);
            for &(pos, ref btn) in &self.cursor_controls.keystrokes_position_buttons {
                if pos == ks.position && !btn.is_active() {
                    btn.set_active(true);
                }
            }
            for &(sz, ref btn) in &self.cursor_controls.keystrokes_size_buttons {
                if sz == ks.size && !btn.is_active() {
                    btn.set_active(true);
                }
            }
            for &(th, ref btn) in &self.cursor_controls.keystrokes_theme_buttons {
                if th == ks.theme && !btn.is_active() {
                    btn.set_active(true);
                }
            }
        });
    }

    fn sync_captions_controls(&self, doc: &AxcutDocument) {
        let has_transcript = !extract_transcript_words(doc).is_empty();
        self.captions_controls.info_box.set_visible(!has_transcript);

        let cs = read_caption_settings(doc);
        if let Some(active_style) = cs.active_style_id() {
            for &(id, ref btn) in &self.captions_controls.style_buttons {
                if id == active_style && !btn.is_active() {
                    btn.set_active(true);
                }
            }
        }
        for &(av, ah, ref btn) in &self.captions_controls.anchor_buttons {
            if av == cs.anchor_v && ah == cs.anchor_h && !btn.is_active() {
                btn.set_active(true);
            }
        }
        {
            let cat = self.locale.borrow();
            let (dist_key, dist_fb) = if cs.anchor_v == "top" {
                ("settings.captions.distanceFromTop", "Distance from top")
            } else {
                ("settings.captions.distanceFromBottom", "Distance from bottom")
            };
            self.captions_controls
                .inset_y_lbl
                .set_text(&cat.t_or(dist_key, dist_fb));
        }
        if (self.captions_controls.inset_y_scale.value() - cs.inset_y as f64).abs() > 0.25 {
            self.captions_controls
                .inset_y_scale
                .set_value(cs.inset_y as f64);
        }
        if (self.captions_controls.inset_x_scale.value() - cs.inset_x as f64).abs() > 0.25 {
            self.captions_controls
                .inset_x_scale
                .set_value(cs.inset_x as f64);
        }
        if (self.captions_controls.font_size_scale.value() - cs.font_size as f64).abs() > 0.5 {
            self.captions_controls
                .font_size_scale
                .set_value(cs.font_size as f64);
        }
        let is_bold = cs.font_weight == "bold";
        if self.captions_controls.bold_sw.is_active() != is_bold {
            self.captions_controls.bold_sw.set_active(is_bold);
        }
        if self.captions_controls.bg_sw.is_active() != cs.background_enabled {
            self.captions_controls
                .bg_sw
                .set_active(cs.background_enabled);
        }
        let op = (cs.background_opacity * 100.0) as f64;
        if (self.captions_controls.opacity_scale.value() - op).abs() > 0.5 {
            self.captions_controls.opacity_scale.set_value(op);
        }

        let cat = self.locale.borrow();
        let prefix = cat.t_or("settings.captions.displayLanguage", "Display");
        let active_lang = cs
            .language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let disp = match active_lang {
            Some(code) => translation_language_label(code).to_string(),
            None => cat.t_or("settings.captions.original", "Original (transcript)"),
        };
        self.captions_controls
            .display_lang_lbl
            .set_text(&format!("{prefix}: {disp}"));
        let has_translation_active = active_lang.is_some();
        self.captions_controls
            .revert_lang_btn
            .set_visible(has_translation_active);
        self.captions_controls
            .delete_tr_btn
            .set_visible(has_translation_active);

        let has_cues = has_transcript || !raw_caption_cues(doc, &cs).is_empty();
        self.captions_controls
            .export_srt_btn
            .set_sensitive(has_cues);
        self.captions_controls
            .export_vtt_btn
            .set_sensitive(has_cues);
    }

    fn set_selection_header(&self, icon: VectorIcon, fallback_icon: &str, title: &str) {
        while let Some(ch) = self.selection_icon_box.first_child() {
            self.selection_icon_box.remove(&ch);
        }
        self.selection_icon_box
            .append(&lucide_image(icon, 16, "#8b95a3", fallback_icon));
        self.selection_label.set_text(title);
    }

    pub fn selection(&self) -> Option<TimelineSelection> {
        self.active_selection.borrow().clone()
    }

    pub fn show_selection(&self, selection: Option<&TimelineSelection>) {
        *self.active_selection.borrow_mut() = selection.cloned();
        while let Some(ch) = self.selection_body.first_child() {
            self.selection_body.remove(&ch);
        }
        if *self.active_facet.borrow() == InspectorFacet::Transcript {
            self.transcript_sub_stack
                .set_visible_child_name("transcript");
            self.stack
                .set_visible_child_name(InspectorFacet::Transcript.id());
            return;
        }
        self.show_clip_volumes();
        let on_audio = *self.active_facet.borrow() == InspectorFacet::Audio;
        if on_audio && matches!(selection, Some(TimelineSelection::Clip(_))) {
            // The Audio tab stays open and shows the volumes of the clip.
            self.stack.set_visible_child_name(InspectorFacet::Audio.id());
            return;
        }
        self.selection_label.set_tooltip_text(None);
        let cat = self.locale.borrow().clone();
        if let Some(sel) = selection {
            match sel {
                TimelineSelection::Clip(clip_id) => {
                    self.set_selection_header(
                        VectorIcon::Scissors,
                        "edit-cut-symbolic",
                        &cat.t_or("editor.editClipDialog.title", "Edit clip"),
                    );
                    self.populate_edit_clip_controls(&cat, clip_id);
                }
                TimelineSelection::Zoom(zoom_id) => {
                    self.set_selection_header(
                        VectorIcon::ZoomIn,
                        "zoom-in-symbolic",
                        &cat.t_or("timeline.labels.zoom", "Zoom"),
                    );
                    self.populate_zoom_controls(&cat, zoom_id);
                }
                TimelineSelection::Speed(idx) => {
                    self.set_selection_header(
                        VectorIcon::Clock,
                        "preferences-system-time-symbolic",
                        &cat.t_or("timeline.labels.speed", "Speed"),
                    );
                    self.populate_speed_controls(&cat, *idx);
                }
                TimelineSelection::Trim(trim_id) => {
                    self.set_selection_header(
                        VectorIcon::Eraser,
                        "edit-delete-symbolic",
                        &cat.t_or("timeline.labels.trim", "Trim"),
                    );
                    self.populate_trim_controls(&cat, trim_id);
                }
                TimelineSelection::Annotation(ann_id) => {
                    self.set_selection_header(
                        VectorIcon::MessageSquare,
                        "insert-text-symbolic",
                        &cat.t_or("timeline.labels.annotationItem", "Annotation"),
                    );
                    self.populate_annotation_controls(&cat, ann_id);
                }
                TimelineSelection::AudioTrack(track_id) => {
                    self.set_selection_header(
                        VectorIcon::AudioLines,
                        "audio-x-generic-symbolic",
                        &cat.t_or("settings.audioTrack.defaultLabel", "Audio track"),
                    );
                    self.populate_audio_track_controls(&cat, track_id);
                }
                TimelineSelection::LayoutRegion(region_id) => {
                    self.set_selection_header(
                        VectorIcon::PanelsTopLeft,
                        "view-grid-symbolic",
                        &cat.t_or("timeline.layouts.title", "Layout"),
                    );
                    self.populate_layout_region_controls(&cat, region_id);
                }
                TimelineSelection::ShaderEffect(fx_range_id) => {
                    self.set_selection_header(
                        VectorIcon::Wand2,
                        "applications-graphics-symbolic",
                        &cat.t_or("timeline.labels.effect", "Effect"),
                    );
                    self.populate_shader_effect_controls(&cat, fx_range_id);
                }
                TimelineSelection::Marker(marker_id) => {
                    self.set_selection_header(
                        VectorIcon::Bookmark,
                        "bookmark-new-symbolic",
                        &cat.t_or("timeline.labels.marker", "Marker"),
                    );
                    self.populate_marker_controls(&cat, marker_id);
                }
            }
            apply_interactive_cursors(&self.selection_body);
            self.stack.set_visible_child_name("selection");
        } else {
            let facet = *self.active_facet.borrow();
            if facet == InspectorFacet::Captions {
                self.transcript_sub_stack.set_visible_child_name("captions");
                self.stack
                    .set_visible_child_name(InspectorFacet::Transcript.id());
            } else {
                self.stack.set_visible_child_name(facet.id());
            }
        }
    }

    fn populate_marker_controls(&self, cat: &LocaleCatalog, marker_id: &str) {
        let marker = {
            let doc = self.session.doc.borrow();
            collect_document_markers(&doc)
                .into_iter()
                .find(|m| m.id == marker_id)
        };
        let Some(marker) = marker else {
            return;
        };
        let fr = cat.locale.starts_with("fr");

        let time_lbl = gtk4::Label::new(Some(&format!(
            "{}: {}",
            if fr { "Horodatage" } else { "Timestamp" },
            format_marker_time(marker.t_ms)
        )));
        time_lbl.add_css_class("caption");
        time_lbl.add_css_class("monospace");
        time_lbl.add_css_class("openscreen-muted");
        time_lbl.set_xalign(0.0);
        self.selection_body.append(&time_lbl);

        let name_lbl = gtk4::Label::new(Some(if fr { "Libellé" } else { "Label" }));
        name_lbl.add_css_class("heading");
        name_lbl.set_xalign(0.0);
        self.selection_body.append(&name_lbl);

        let entry = gtk4::Entry::new();
        entry.set_placeholder_text(Some(if fr {
            "libellé optionnel…"
        } else {
            "Optional label…"
        }));
        if let Some(ref lbl) = marker.label {
            entry.set_text(lbl);
        }
        {
            let sess = self.session.clone();
            let mid = marker.id.clone();
            entry.connect_activate(move |e| {
                let txt = e.text().trim().to_string();
                let next_label = (!txt.is_empty()).then_some(txt);
                sess.apply_command(DocumentCommand::UpdateTimelineMarker {
                    id: mid.clone(),
                    t_ms: None,
                    label: Some(next_label),
                    color: None,
                });
            });
        }
        self.selection_body.append(&entry);

        let del_btn = gtk4::Button::with_label(if fr {
            "Supprimer le repère"
        } else {
            "Delete marker"
        });
        del_btn.add_css_class("openscreen-danger-btn");
        {
            let sess = self.session.clone();
            let mid = marker.id.clone();
            let clear = Rc::clone(&self.on_clear_selection);
            del_btn.connect_clicked(move |_| {
                if sess.apply_command(DocumentCommand::RemoveTimelineMarker { id: mid.clone() }) {
                    clear();
                }
            });
        }
        self.selection_body.append(&del_btn);
    }

    fn populate_edit_clip_controls(&self, cat: &LocaleCatalog, clip_id: &str) {
        let (crop, turned) = {
            let doc = self.session.doc.borrow();
            let Some(clip) = doc.timeline.clips.iter().find(|c| c.id == clip_id) else {
                return;
            };
            (display_crop(clip), clip.rotation == Some(180))
        };
        let fr = cat.locale.starts_with("fr");
        self.selection_label.set_tooltip_text(Some(clip_id));

        // Primary CTA to launch the full interactive Edit Clip modal
        let open_modal_btn = gtk4::Button::with_label(&cat.t_or(
            "editor.inspector.openCrop",
            if fr {
                "Ouvrir l'éditeur de clip…"
            } else {
                "Open Edit Clip…"
            },
        ));
        open_modal_btn.add_css_class("openscreen-export-btn");
        {
            let cb = Rc::clone(&self.on_open_edit_clip);
            let cid = clip_id.to_string();
            open_modal_btn.connect_clicked(move |_| cb(cid.clone()));
        }
        self.selection_body.append(&open_modal_btn);

        let turn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let label = gtk4::Label::new(Some(
            &cat.t_or("editor.editClipDialog.rotation", "Rotation"),
        ));
        label.set_hexpand(true);
        label.set_xalign(0.0);
        let upright = gtk4::ToggleButton::with_label("0°");
        upright.add_css_class("openscreen-seg-btn");
        let half_turn = gtk4::ToggleButton::with_label("180°");
        half_turn.add_css_class("openscreen-seg-btn");
        half_turn.set_group(Some(&upright));
        half_turn.set_tooltip_text(Some(&cat.t_or(
            "editor.editClipDialog.rotationTip",
            "Turn the picture upside down and keep the same crop",
        )));
        upright.set_active(!turned);
        half_turn.set_active(turned);
        turn_row.append(&label);
        turn_row.append(&upright);
        turn_row.append(&half_turn);
        self.selection_body.append(&turn_row);

        let grid = gtk4::Grid::builder()
            .column_homogeneous(true)
            .column_spacing(14)
            .row_spacing(6)
            .build();
        let labels = if fr {
            ["Gauche", "Haut", "Largeur", "Hauteur"]
        } else {
            ["Left", "Top", "Width", "Height"]
        };
        let fields = [crop.x, crop.y, crop.width, crop.height];
        let scales: [gtk4::Scale; 4] = std::array::from_fn(|i| {
            let value = fields[i];
            let (row, scale) = make_labeled_scale_unit(
                labels[i],
                if i < 2 { 0.0 } else { 1.0 },
                if i < 2 { 99.0 } else { 100.0 },
                value * 100.0,
                "%",
            );
            row.set_hexpand(true);
            grid.attach(&row, (i % 2) as i32, (i / 2) as i32, 1, 1);
            scale
        });
        for (start, size) in [(0, 2), (1, 3)] {
            let extent = scales[size].clone();
            extent.set_range(1.0, 100.0 - scales[start].value());
            scales[start].connect_value_changed(move |offset| {
                extent.set_range(1.0, 100.0 - offset.value());
            });
        }
        self.selection_body.append(&grid);

        let read = {
            let scales = scales.clone();
            move || {
                let [x, y, width, height] = scales.each_ref().map(|s| s.value() / 100.0);
                AxcutClipCropRegion {
                    x,
                    y,
                    width,
                    height,
                }
            }
        };
        let write = {
            let scales = scales.clone();
            move |r: AxcutClipCropRegion| {
                for (s, n) in scales.iter().zip([r.x, r.y, r.width, r.height]) {
                    s.set_value(n * 100.0);
                }
            }
        };
        // Immediately apply rotation on 0°/180° toggle so preview updates live (`P2-8`)!
        {
            let sess = self.session.clone();
            let cid = clip_id.to_string();
            let on_rotate = read.clone();
            let refresh = write.clone();
            half_turn.connect_toggled(move |btn| {
                let next_turned = btn.is_active();
                let rotated_region = on_rotate().rotated(180);
                refresh(rotated_region);
                sess.commit("Rotate clip", |d| {
                    set_clip_crop_region(d, &cid, rotated_region, next_turned)
                });
            });
        }

        let apply = gtk4::Button::with_label(&cat.t_or("editor.editClipDialog.apply", "Apply"));
        apply.add_css_class("suggested-action");
        let reset = gtk4::Button::with_label(&cat.t_or("editor.editClipDialog.reset", "Reset"));
        {
            let sess = self.session.clone();
            let cid = clip_id.to_string();
            let ht = half_turn.clone();
            let rd = read.clone();
            apply.connect_clicked(move |_| {
                let region = rd();
                let turned_now = ht.is_active();
                sess.commit("Crop clip", |d| {
                    set_clip_crop_region(d, &cid, region, turned_now)
                });
            });
        }
        {
            let sess = self.session.clone();
            let cid = clip_id.to_string();
            let up = upright.clone();
            let wr = write.clone();
            reset.connect_clicked(move |_| {
                up.set_active(true);
                wr(FULL_FRAME);
                sess.commit("Reset clip crop", |d| {
                    set_clip_crop_region(d, &cid, FULL_FRAME, false)
                });
            });
        }
        let btn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        btn_row.append(&apply);
        btn_row.append(&reset);
        self.selection_body.append(&btn_row);
    }

    fn populate_zoom_controls(&self, cat: &LocaleCatalog, zoom_id: &str) {
        let cur_fm = self.session.doc.borrow().zoom_focus_mode(zoom_id);
        let (cur_depth, cur_custom, cur_rot, cur_hide) = {
            let d = self.session.doc.borrow();
            d.zoom_ranges
                .iter()
                .find(|z| z.id == zoom_id)
                .map(|z| {
                    (
                        z.depth,
                        z.custom_scale,
                        z.rotation_preset,
                        z.hide_cursor.unwrap_or(false),
                    )
                })
                .unwrap_or((2, None, None, false))
        };

        let zl = gtk4::Label::new(Some(&cat.t_or("settings.zoom.level", "Zoom level")));
        zl.add_css_class("heading");
        zl.set_xalign(0.0);
        self.selection_body.append(&zl);

        let depth_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let mut first_d: Option<gtk4::ToggleButton> = None;
        let cur_scale = effective_zoom_scale(cur_depth, cur_custom);
        let custom_spin = gtk4::SpinButton::with_range(1.0, 5.0, 0.1);
        custom_spin.set_digits(2);
        custom_spin.set_value(cur_scale);

        for (idx, (lbl, depth_val)) in [("1.5×", 2u8), ("1.8×", 3), ("2.2×", 4), ("3.5×", 5)]
            .into_iter()
            .enumerate()
        {
            let b = gtk4::ToggleButton::with_label(lbl);
            b.add_css_class("openscreen-seg-btn");
            b.set_hexpand(true);
            if let Some(f) = &first_d {
                b.set_group(Some(f));
            } else {
                first_d = Some(b.clone());
            }
            if cur_custom.is_none() && (depth_val == cur_depth || (idx == 0 && cur_depth <= 2)) {
                b.set_active(true);
            }
            let sess = self.session.clone();
            let zid = zoom_id.to_string();
            let spin_ref = custom_spin.clone();
            b.connect_toggled(move |btn| {
                if !btn.is_active() {
                    return;
                }
                let updated = sess.commit("Zoom level", |d| {
                    if let Some(z) = d.zoom_ranges.iter_mut().find(|z| z.id == zid) {
                        z.depth = depth_val;
                        z.custom_scale = None;
                        true
                    } else {
                        false
                    }
                });
                if updated {
                    sess.with_sync_guard(|| {
                        spin_ref.set_value(effective_zoom_scale(depth_val, None));
                    });
                }
            });
            depth_row.append(&b);
        }
        self.selection_body.append(&depth_row);

        // Custom zoom scale numeric entry (1.00× .. 5.00×)
        let custom_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let custom_lbl =
            gtk4::Label::new(Some(&cat.t_or("settings.zoom.customScale", "Custom zoom")));
        custom_lbl.set_hexpand(true);
        custom_lbl.set_xalign(0.0);
        {
            let sess = self.session.clone();
            let zid = zoom_id.to_string();
            custom_spin.connect_value_changed(move |sp| {
                let val = sp.value().clamp(1.0, 5.0);
                sess.commit_slider("Custom zoom", |d| {
                    if let Some(z) = d.zoom_ranges.iter_mut().find(|z| z.id == zid) {
                        z.custom_scale = Some(val);
                        true
                    } else {
                        false
                    }
                });
            });
        }
        custom_row.append(&custom_lbl);
        custom_row.append(&custom_spin);
        self.selection_body.append(&custom_row);

        // 3D camera row
        let cam3d_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let c3l = gtk4::Label::new(Some(&cat.t_or("settings.zoom.camera.title", "3D camera")));
        c3l.add_css_class("heading");
        let c3s = gtk4::Label::new(Some(&match cur_rot {
            None => cat.t_or("settings.zoom.camera.off", "Off"),
            Some(Rotation3DPreset::Left) => cat.t_or("settings.zoom.camera.preset.left", "Left"),
            Some(Rotation3DPreset::Right) => cat.t_or("settings.zoom.camera.preset.right", "Right"),
            Some(Rotation3DPreset::Orbit) => cat.t_or("settings.zoom.camera.preset.orbit", "Orbit"),
        }));
        c3s.add_css_class("openscreen-muted");
        cam3d_hdr.append(&c3l);
        cam3d_hdr.append(&c3s);
        self.selection_body.append(&cam3d_hdr);

        // Focus mode toggles constructed ahead of 3D camera buttons so selecting Orbit immediately
        // reflects `Auto` cursor follow in the open selection inspector.
        let fm_manual =
            gtk4::ToggleButton::with_label(&cat.t_or("settings.zoom.focusMode.manual", "Manual"));
        fm_manual.add_css_class("openscreen-seg-btn");
        fm_manual.set_hexpand(true);
        let fm_auto =
            gtk4::ToggleButton::with_label(&cat.t_or("settings.zoom.focusMode.auto", "Auto"));
        fm_auto.add_css_class("openscreen-seg-btn");
        fm_auto.set_hexpand(true);
        fm_auto.set_group(Some(&fm_manual));
        if cur_fm == ZoomFocusMode::Auto {
            fm_auto.set_active(true);
        } else {
            fm_manual.set_active(true);
        }

        let cam3d_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let mut first_3d: Option<gtk4::ToggleButton> = None;
        for (rot_opt, rot_lbl) in [
            (None, cat.t_or("settings.zoom.camera.off", "Off")),
            (
                Some(Rotation3DPreset::Orbit),
                cat.t_or("settings.zoom.camera.preset.orbit", "Orbit"),
            ),
            (
                Some(Rotation3DPreset::Left),
                cat.t_or("settings.zoom.camera.preset.left", "Left"),
            ),
            (
                Some(Rotation3DPreset::Right),
                cat.t_or("settings.zoom.camera.preset.right", "Right"),
            ),
        ] {
            let b = gtk4::ToggleButton::new();
            b.add_css_class("openscreen-seg-btn");
            b.set_hexpand(true);
            b.set_tooltip_text(Some(&rot_lbl));
            b.set_child(Some(&zoom_camera_preset_widget(rot_opt, "#cbd5e1")));
            if let Some(f) = &first_3d {
                b.set_group(Some(f));
            } else {
                first_3d = Some(b.clone());
            }
            if cur_rot == rot_opt {
                b.set_active(true);
            }
            let sess = self.session.clone();
            let zid = zoom_id.to_string();
            let status_lbl = c3s.clone();
            let lbl_owned = rot_lbl.clone();
            let fm_auto_ref = fm_auto.clone();
            b.connect_toggled(move |btn| {
                if !btn.is_active() {
                    return;
                }
                status_lbl.set_text(&lbl_owned);
                if rot_opt == Some(Rotation3DPreset::Orbit) {
                    sess.with_sync_guard(|| {
                        fm_auto_ref.set_active(true);
                    });
                }
                sess.commit("3D camera preset", |d| {
                    if let Some(z) = d.zoom_ranges.iter_mut().find(|z| z.id == zid) {
                        apply_zoom_rotation_preset(z, rot_opt);
                        true
                    } else {
                        false
                    }
                });
            });
            cam3d_row.append(&b);
        }
        self.selection_body.append(&cam3d_row);

        // Focus mode: Manual | Auto
        let fm_lbl = gtk4::Label::new(Some(
            &cat.t_or("settings.zoom.focusMode.title", "Focus mode"),
        ));
        fm_lbl.add_css_class("heading");
        fm_lbl.set_xalign(0.0);
        self.selection_body.append(&fm_lbl);
        let fm_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        for (btn, mode) in [
            (&fm_manual, ZoomFocusMode::Manual),
            (&fm_auto, ZoomFocusMode::Auto),
        ] {
            let sess = self.session.clone();
            let zid = zoom_id.to_string();
            btn.connect_toggled(move |b| {
                if !b.is_active() {
                    return;
                }
                sess.commit("Zoom focus mode", |d| {
                    d.expand_auto_focus_all();
                    if let Some(z) = d.zoom_ranges.iter_mut().find(|z| z.id == zid) {
                        z.focus_mode = Some(mode);
                        true
                    } else {
                        false
                    }
                });
            });
        }
        fm_row.append(&fm_manual);
        fm_row.append(&fm_auto);
        self.selection_body.append(&fm_row);

        // Cursor: Visible | Hidden
        let cur_lbl = gtk4::Label::new(Some(&cat.t_or("settings.zoom.cursor.title", "Cursor")));
        cur_lbl.add_css_class("heading");
        cur_lbl.set_xalign(0.0);
        self.selection_body.append(&cur_lbl);
        let cur_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let cur_vis =
            gtk4::ToggleButton::with_label(&cat.t_or("settings.zoom.cursor.show", "Visible"));
        cur_vis.add_css_class("openscreen-seg-btn");
        cur_vis.set_hexpand(true);
        let cur_hid =
            gtk4::ToggleButton::with_label(&cat.t_or("settings.zoom.cursor.hide", "Hidden"));
        cur_hid.add_css_class("openscreen-seg-btn");
        cur_hid.set_hexpand(true);
        cur_hid.set_group(Some(&cur_vis));
        if cur_hide {
            cur_hid.set_active(true);
        } else {
            cur_vis.set_active(true);
        }
        for (btn, hide) in [(&cur_vis, false), (&cur_hid, true)] {
            let sess = self.session.clone();
            let zid = zoom_id.to_string();
            btn.connect_toggled(move |b| {
                if !b.is_active() {
                    return;
                }
                sess.commit("Zoom cursor visibility", |d| {
                    if let Some(z) = d.zoom_ranges.iter_mut().find(|z| z.id == zid) {
                        z.hide_cursor = Some(hide);
                        true
                    } else {
                        false
                    }
                });
            });
        }
        cur_row.append(&cur_vis);
        cur_row.append(&cur_hid);
        self.selection_body.append(&cur_row);

        let reset_focus = gtk4::Button::with_label(
            &cat.t_or("editor.inspector.resetFocusPoint", "Reset focus point"),
        );
        reset_focus.add_css_class("openscreen-seg-btn");
        {
            let sess = self.session.clone();
            let zid = zoom_id.to_string();
            reset_focus.connect_clicked(move |_| {
                sess.commit("Reset zoom focus", |d| {
                    if let Some(z) = d.zoom_ranges.iter_mut().find(|z| z.id == zid) {
                        z.focus.cx = 0.5;
                        z.focus.cy = 0.5;
                        true
                    } else {
                        false
                    }
                });
            });
        }
        self.selection_body.append(&reset_focus);

        // Destructive Delete Zoom button
        let del_btn =
            gtk4::Button::with_label(&cat.t_or("settings.zoom.deleteZoom", "Delete zoom"));
        del_btn.add_css_class("openscreen-danger-btn");
        {
            let sess = self.session.clone();
            let zid = zoom_id.to_string();
            let clear_cb = Rc::clone(&self.on_clear_selection);
            del_btn.connect_clicked(move |_| {
                if sess.commit("Delete zoom", |d| {
                    let before = d.zoom_ranges.len();
                    pills::remove_region_pill(&mut d.zoom_ranges, &zid);
                    d.zoom_ranges.len() < before
                }) {
                    clear_cb();
                }
            });
        }
        self.selection_body.append(&del_btn);
    }

    fn populate_speed_controls(&self, cat: &LocaleCatalog, idx: usize) {
        let cur_speed = {
            let d = self.session.doc.borrow();
            d.timeline
                .speed_ranges
                .get(idx)
                .map(|r| parse_speed_multiplier(&r.reason))
                .unwrap_or(1.5)
        };

        let hdr = gtk4::Label::new(Some(
            &cat.t_or("settings.speed.playbackSpeed", "Playback speed"),
        ));
        hdr.add_css_class("heading");
        hdr.set_xalign(0.0);
        self.selection_body.append(&hdr);

        let custom_spin = gtk4::SpinButton::with_range(0.25, 16.0, 0.25);
        custom_spin.set_digits(2);
        custom_spin.set_value(cur_speed);
        custom_spin.connect_input(|spin| typed_number(&spin.text()).map(Ok));
        {
            // Escape forgets what was typed.
            let keys = gtk4::EventControllerKey::new();
            keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let spin = custom_spin.downgrade();
            keys.connect_key_pressed(move |_, key, _, _| {
                let Some(spin) = spin.upgrade().filter(|_| key == gtk4::gdk::Key::Escape) else {
                    return gtk4::glib::Propagation::Proceed;
                };
                spin.set_text(&format!("{:.2}", spin.value()));
                gtk4::glib::Propagation::Stop
            });
            custom_spin.add_controller(keys);
        }

        let preset_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let mut first_sp: Option<gtk4::ToggleButton> = None;
        for (lbl, val) in [
            ("0.5×", 0.5_f64),
            ("1×", 1.0),
            ("1.5×", 1.5),
            ("2×", 2.0),
            ("4×", 4.0),
        ] {
            let b = gtk4::ToggleButton::with_label(lbl);
            b.add_css_class("openscreen-seg-btn");
            b.set_hexpand(true);
            if let Some(f) = &first_sp {
                b.set_group(Some(f));
            } else {
                first_sp = Some(b.clone());
            }
            if (cur_speed - val).abs() < 0.05 {
                b.set_active(true);
            }
            let sess = self.session.clone();
            let spin_ref = custom_spin.clone();
            b.connect_toggled(move |btn| {
                if !btn.is_active() {
                    return;
                }
                let updated = sess.commit("Change speed", |d| {
                    if let Some(r) = d.timeline.speed_ranges.get_mut(idx) {
                        r.reason = format!("{val:.2}×");
                        pills::sync_speed_cache(d);
                        true
                    } else {
                        false
                    }
                });
                if updated {
                    sess.with_sync_guard(|| spin_ref.set_value(val));
                }
            });
            preset_row.append(&b);
        }
        self.selection_body.append(&preset_row);

        let custom_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let custom_lbl = gtk4::Label::new(Some(&cat.t_or(
            "settings.speed.customPlaybackSpeed",
            "Custom speed (0.25–16×)",
        )));
        custom_lbl.set_hexpand(true);
        custom_lbl.set_xalign(0.0);
        custom_lbl.set_wrap(true);
        {
            let sess = self.session.clone();
            custom_spin.connect_value_changed(move |sp| {
                let val = sp.value().clamp(0.25, 16.0);
                sess.commit_slider("Custom speed", |d| {
                    if let Some(r) = d.timeline.speed_ranges.get_mut(idx) {
                        r.reason = format!("{val:.2}×");
                        pills::sync_speed_cache(d);
                        true
                    } else {
                        false
                    }
                });
            });
        }
        custom_row.append(&custom_lbl);
        custom_row.append(&custom_spin);
        self.selection_body.append(&custom_row);

        let del_btn =
            gtk4::Button::with_label(&cat.t_or("settings.speed.deleteRegion", "Delete speed"));
        del_btn.add_css_class("openscreen-danger-btn");
        {
            let sess = self.session.clone();
            let clear_cb = Rc::clone(&self.on_clear_selection);
            del_btn.connect_clicked(move |_| {
                if sess.commit("Delete speed", |d| {
                    if idx < d.timeline.speed_ranges.len() {
                        d.timeline.speed_ranges.remove(idx);
                        pills::sync_speed_cache(d);
                        true
                    } else {
                        false
                    }
                }) {
                    clear_cb();
                }
            });
        }
        self.selection_body.append(&del_btn);
    }

    fn populate_trim_controls(&self, cat: &LocaleCatalog, trim_id: &str) {
        let dur = {
            let d = self.session.doc.borrow();
            pills::trim_pills(&d)
                .into_iter()
                .find(|p| p.ids.iter().any(|id| id == trim_id))
                .map(|p| (p.end - p.start).max(0.0))
                .or_else(|| {
                    d.timeline
                        .trim_ranges
                        .iter()
                        .find(|t| t.id == trim_id)
                        .map(|t| (t.end_sec - t.start_sec).max(0.0))
                })
                .unwrap_or(0.0)
        };

        let dur_str = format!("{dur:.1}");
        let msg = cat
            .t_or(
                "editor.inspector.trimHiddenDuration",
                "{{duration}}s of source media hidden from the edited timeline.",
            )
            .replace("{{duration}}", &dur_str);
        let readout = gtk4::Label::new(Some(&msg));
        readout.set_wrap(true);
        readout.set_xalign(0.0);
        readout.add_css_class("openscreen-muted");
        self.selection_body.append(&readout);

        let restore_lbl = if cat.locale.starts_with("fr") {
            cat.t_or(
                "editor.inspector.restoreDeleteTrim",
                "Restaurer (supprimer le découpage)",
            )
        } else {
            "Bring this part back".to_string()
        };
        let restore_btn = gtk4::Button::with_label(&restore_lbl);
        restore_btn.add_css_class("openscreen-export-btn");
        {
            let sess = self.session.clone();
            let tid = trim_id.to_string();
            let clear_cb = Rc::clone(&self.on_clear_selection);
            restore_btn.connect_clicked(move |_| {
                if sess.commit("Restore trimmed part", |d| {
                    let before = d.timeline.trim_ranges.len();
                    pills::remove_trim_pill(d, &tid);
                    d.timeline.trim_ranges.len() < before
                }) {
                    clear_cb();
                }
            });
        }
        self.selection_body.append(&restore_btn);
    }

    fn populate_annotation_controls(&self, cat: &LocaleCatalog, ann_id: &str) {
        let Some(ann) = self
            .session
            .doc
            .borrow()
            .annotations
            .iter()
            .find(|a| a.id == ann_id)
            .cloned()
        else {
            return;
        };

        // Type tabs: Text | Arrow | Blur | Image
        let type_lbl = gtk4::Label::new(Some(&cat.t_or("settings.annotation.type", "Type")));
        type_lbl.add_css_class("heading");
        type_lbl.set_xalign(0.0);
        self.selection_body.append(&type_lbl);

        let type_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        type_row.add_css_class("openscreen-mode-pill");
        let type_stack = gtk4::Stack::new();
        type_stack.set_vhomogeneous(false);

        let mut first_t: Option<gtk4::ToggleButton> = None;
        for (kind, stack_name, key, fallback) in [
            (
                AnnotationType::Text,
                "text",
                "settings.annotation.typeText",
                "Text",
            ),
            (
                AnnotationType::Figure,
                "arrow",
                "settings.annotation.typeArrow",
                "Arrow",
            ),
            (
                AnnotationType::Blur,
                "blur",
                "settings.annotation.typeBlur",
                "Blur",
            ),
            (
                AnnotationType::Image,
                "image",
                "settings.annotation.typeImage",
                "Image",
            ),
        ] {
            let b = gtk4::ToggleButton::with_label(&cat.t_or(key, fallback));
            b.set_hexpand(true);
            if let Some(f) = &first_t {
                b.set_group(Some(f));
            } else {
                first_t = Some(b.clone());
            }
            if ann.kind == kind {
                b.set_active(true);
            }
            let st_ref = type_stack.clone();
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            b.connect_toggled(move |btn| {
                if !btn.is_active() {
                    return;
                }
                st_ref.set_visible_child_name(stack_name);
                sess.commit("Annotation type", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        a.kind = kind;
                        if kind == AnnotationType::Figure && a.figure_data.is_none() {
                            a.figure_data = Some(FigureData {
                                arrow_direction: ArrowDirection::Right,
                                color: "#10b981".into(),
                                stroke_width: 4.0,
                            });
                        }
                        if kind == AnnotationType::Blur && a.blur_data.is_none() {
                            a.blur_data = Some(BlurData {
                                kind: BlurType::Blur,
                                shape: BlurShape::Rectangle,
                                color: Default::default(),
                                intensity: 16.0,
                                block_size: 14.0,
                                freehand_points: None,
                            });
                        }
                        let at_sec = a.start_ms / 1000.0;
                        annotation_space::reanchor(d, &aid, at_sec);
                        true
                    } else {
                        false
                    }
                });
            });
            type_row.append(&b);
        }
        self.selection_body.append(&type_row);

        // --- Sub-panel 1: Text ---
        let text_page = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        let cur_text = ann
            .text_content
            .clone()
            .unwrap_or_else(|| ann.content.clone());
        let text_entry = gtk4::Entry::new();
        text_entry.set_text(&cur_text);
        text_entry.set_placeholder_text(Some(
            &cat.t_or("settings.annotation.textPlaceholder", "Enter text..."),
        ));
        {
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            text_entry.connect_changed(move |e| {
                let t = e.text().to_string();
                sess.commit_slider("Edit annotation text", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        a.content = t.clone();
                        a.text_content = Some(t);
                        true
                    } else {
                        false
                    }
                });
            });
        }
        let tc_lbl = gtk4::Label::new(Some(
            &cat.t_or("settings.annotation.textContent", "Text content"),
        ));
        tc_lbl.add_css_class("heading");
        tc_lbl.set_xalign(0.0);
        text_page.append(&tc_lbl);
        text_page.append(&text_entry);

        // Text color swatches
        let col_lbl = gtk4::Label::new(Some(
            &cat.t_or("settings.annotation.textColor", "Text color"),
        ));
        col_lbl.add_css_class("heading");
        col_lbl.set_xalign(0.0);
        text_page.append(&col_lbl);
        let col_row = build_annotation_color_controls(cat, &ann.style.color, {
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            Rc::new(move |hex: String| {
                sess.commit("Annotation color", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        a.style.color = hex.clone();
                        true
                    } else {
                        false
                    }
                });
            })
        });
        text_page.append(&col_row);

        // Background plate: None / Dark / Light
        let plate_lbl = gtk4::Label::new(Some(
            &cat.t_or("settings.annotation.background", "Background"),
        ));
        plate_lbl.add_css_class("heading");
        plate_lbl.set_xalign(0.0);
        text_page.append(&plate_lbl);
        let plate_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
        let mut first_pl: Option<gtk4::ToggleButton> = None;
        let plate_tabs: Rc<RefCell<Vec<gtk4::ToggleButton>>> = Rc::default();
        let plate_is = |css: &str| {
            style_math::opaque_hex(&ann.style.background_color) == style_math::opaque_hex(css)
        };
        let custom_plate = build_custom_color_row(
            cat,
            style_math::opaque_hex(&ann.style.background_color).as_deref(),
            {
                let sess = self.session.clone();
                let aid = ann_id.to_string();
                let tabs = Rc::clone(&plate_tabs);
                Rc::new(move |hex: String| {
                    for tab in tabs.borrow().iter() {
                        tab.set_active(false);
                    }
                    sess.commit("Annotation background", |d| {
                        if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                            a.style.background_color = hex.clone();
                            true
                        } else {
                            false
                        }
                    });
                })
            },
        );
        for (key, fb, val) in [
            ("settings.textPlate.none", "None", "transparent"),
            ("settings.textPlate.dark", "Dark", "rgba(0,0,0,0.78)"),
            (
                "settings.textPlate.light",
                "Light",
                "rgba(255,255,255,0.92)",
            ),
        ] {
            let b = gtk4::ToggleButton::with_label(&cat.t_or(key, fb));
            b.add_css_class("openscreen-seg-btn");
            b.add_css_class("openscreen-seg-btn-tight");
            b.set_hexpand(true);
            if let Some(f) = &first_pl {
                b.set_group(Some(f));
            } else {
                first_pl = Some(b.clone());
            }
            if plate_is(val) {
                b.set_active(true);
            }
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            let show_custom = Rc::clone(&custom_plate.show);
            b.connect_toggled(move |btn| {
                if !btn.is_active() {
                    return;
                }
                show_custom(style_math::opaque_hex(val).as_deref());
                sess.commit("Annotation background", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        a.style.background_color = val.to_string();
                        true
                    } else {
                        false
                    }
                });
            });
            plate_row.append(&b);
            plate_tabs.borrow_mut().push(b);
        }
        text_page.append(&plate_row);
        text_page.append(&custom_plate.row);

        text_page.append(&self.animation_controls(cat, &ann, AnnotationType::Text));
        type_stack.add_named(&text_page, Some("text"));

        // --- Sub-panel 2: Arrow ---
        let arrow_page = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        let fig = ann.figure_data.clone().unwrap_or(FigureData {
            arrow_direction: ArrowDirection::Right,
            color: "#10b981".into(),
            stroke_width: 4.0,
        });
        let dir_lbl = gtk4::Label::new(Some(
            &cat.t_or("settings.annotation.arrowDirection", "Arrow direction"),
        ));
        dir_lbl.add_css_class("heading");
        dir_lbl.set_xalign(0.0);
        arrow_page.append(&dir_lbl);

        let dir_grid = gtk4::Grid::new();
        dir_grid.set_row_spacing(4);
        dir_grid.set_column_spacing(3);
        dir_grid.set_column_homogeneous(true);
        let mut first_dir: Option<gtk4::ToggleButton> = None;
        for (i, (sym, dir)) in [
            ("↖", ArrowDirection::UpLeft),
            ("↑", ArrowDirection::Up),
            ("↗", ArrowDirection::UpRight),
            ("←", ArrowDirection::Left),
            ("→", ArrowDirection::Right),
            ("↙", ArrowDirection::DownLeft),
            ("↓", ArrowDirection::Down),
            ("↘", ArrowDirection::DownRight),
        ]
        .into_iter()
        .enumerate()
        {
            let b = gtk4::ToggleButton::with_label(sym);
            b.add_css_class("openscreen-seg-btn");
            b.add_css_class("openscreen-seg-btn-tight");
            if let Some(f) = &first_dir {
                b.set_group(Some(f));
            } else {
                first_dir = Some(b.clone());
            }
            if fig.arrow_direction == dir {
                b.set_active(true);
            }
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            b.connect_toggled(move |btn| {
                if !btn.is_active() {
                    return;
                }
                sess.commit("Arrow direction", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        let f = a.figure_data.get_or_insert(FigureData {
                            arrow_direction: dir,
                            color: "#10b981".into(),
                            stroke_width: 4.0,
                        });
                        f.arrow_direction = dir;
                        true
                    } else {
                        false
                    }
                });
            });
            dir_grid.attach(&b, (i % 4) as i32, (i / 4) as i32, 1, 1);
        }
        arrow_page.append(&dir_grid);

        let acol_lbl = gtk4::Label::new(Some(
            &cat.t_or("settings.annotation.arrowColor", "Arrow color"),
        ));
        acol_lbl.add_css_class("heading");
        acol_lbl.set_xalign(0.0);
        arrow_page.append(&acol_lbl);
        arrow_page.append(&build_annotation_color_controls(cat, &fig.color, {
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            Rc::new(move |hex: String| {
                sess.commit("Arrow color", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        let f = a.figure_data.get_or_insert(FigureData {
                            arrow_direction: ArrowDirection::Right,
                            color: hex.clone(),
                            stroke_width: 4.0,
                        });
                        f.color = hex.clone();
                        true
                    } else {
                        false
                    }
                });
            })
        }));

        let (sw_row, sw_scale) = make_labeled_scale_unit(
            "Thickness",
            2.0,
            16.0,
            fig.stroke_width.clamp(2.0, 16.0),
            "px",
        );
        {
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            sw_scale.connect_value_changed(move |s| {
                let val = s.value();
                sess.commit_slider("Arrow thickness", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        let f = a.figure_data.get_or_insert(FigureData {
                            arrow_direction: ArrowDirection::Right,
                            color: "#10b981".into(),
                            stroke_width: val,
                        });
                        f.stroke_width = val;
                        true
                    } else {
                        false
                    }
                });
            });
        }
        arrow_page.append(&sw_row);
        arrow_page.append(&self.animation_controls(cat, &ann, AnnotationType::Figure));
        type_stack.add_named(&arrow_page, Some("arrow"));

        // --- Sub-panel 3: Blur ---
        let blur_page = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        let bd = ann.blur_data.clone().unwrap_or(BlurData {
            kind: BlurType::Blur,
            shape: BlurShape::Rectangle,
            color: Default::default(),
            intensity: 16.0,
            block_size: 14.0,
            freehand_points: None,
        });
        let bt_lbl = gtk4::Label::new(Some(&cat.t_or("settings.annotation.blurType", "Blur type")));
        bt_lbl.add_css_class("heading");
        bt_lbl.set_xalign(0.0);
        blur_page.append(&bt_lbl);
        let bt_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let b_smooth =
            gtk4::ToggleButton::with_label(&cat.t_or("settings.annotation.blurTypeBlur", "Smooth"));
        b_smooth.add_css_class("openscreen-seg-btn");
        b_smooth.set_hexpand(true);
        let b_mosaic = gtk4::ToggleButton::with_label(
            &cat.t_or("settings.annotation.blurTypeMosaic", "Mosaic"),
        );
        b_mosaic.add_css_class("openscreen-seg-btn");
        b_mosaic.set_hexpand(true);
        b_mosaic.set_group(Some(&b_smooth));
        if bd.kind == BlurType::Mosaic {
            b_mosaic.set_active(true);
        } else {
            b_smooth.set_active(true);
        }
        for (btn, kind) in [(&b_smooth, BlurType::Blur), (&b_mosaic, BlurType::Mosaic)] {
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            btn.connect_toggled(move |b| {
                if !b.is_active() {
                    return;
                }
                sess.commit("Blur type", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        let data = a.blur_data.get_or_insert(BlurData {
                            kind,
                            shape: BlurShape::Rectangle,
                            color: Default::default(),
                            intensity: 16.0,
                            block_size: 14.0,
                            freehand_points: None,
                        });
                        data.kind = kind;
                        true
                    } else {
                        false
                    }
                });
            });
        }
        bt_row.append(&b_smooth);
        bt_row.append(&b_mosaic);
        blur_page.append(&bt_row);

        let bs_lbl = gtk4::Label::new(Some(
            &cat.t_or("settings.annotation.blurShape", "Blur shape"),
        ));
        bs_lbl.add_css_class("heading");
        bs_lbl.set_xalign(0.0);
        blur_page.append(&bs_lbl);
        let bs_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let b_rect = gtk4::ToggleButton::with_label(
            &cat.t_or("settings.annotation.blurShapeRectangle", "Rectangle"),
        );
        b_rect.add_css_class("openscreen-seg-btn");
        b_rect.set_hexpand(true);
        let b_oval =
            gtk4::ToggleButton::with_label(&cat.t_or("settings.annotation.blurShapeOval", "Oval"));
        b_oval.add_css_class("openscreen-seg-btn");
        b_oval.set_hexpand(true);
        b_oval.set_group(Some(&b_rect));
        if bd.shape == BlurShape::Oval {
            b_oval.set_active(true);
        } else {
            b_rect.set_active(true);
        }
        for (btn, shape) in [(&b_rect, BlurShape::Rectangle), (&b_oval, BlurShape::Oval)] {
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            btn.connect_toggled(move |b| {
                if !b.is_active() {
                    return;
                }
                sess.commit("Blur shape", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        let data = a.blur_data.get_or_insert(BlurData {
                            kind: BlurType::Blur,
                            shape,
                            color: Default::default(),
                            intensity: 16.0,
                            block_size: 14.0,
                            freehand_points: None,
                        });
                        data.shape = shape;
                        true
                    } else {
                        false
                    }
                });
            });
        }
        bs_row.append(&b_rect);
        bs_row.append(&b_oval);
        blur_page.append(&bs_row);

        let (bi_row, bi_scale) = make_labeled_scale_unit(
            &cat.t_or("settings.annotation.blurIntensity", "Blur intensity"),
            4.0,
            40.0,
            bd.intensity.clamp(4.0, 40.0),
            "px",
        );
        {
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            bi_scale.connect_value_changed(move |s| {
                let val = s.value();
                sess.commit_slider("Blur intensity", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        let data = a.blur_data.get_or_insert(BlurData {
                            kind: BlurType::Blur,
                            shape: BlurShape::Rectangle,
                            color: Default::default(),
                            intensity: val,
                            block_size: val,
                            freehand_points: None,
                        });
                        data.intensity = val;
                        data.block_size = val;
                        true
                    } else {
                        false
                    }
                });
            });
        }
        blur_page.append(&bi_row);
        blur_page.append(&self.animation_controls(cat, &ann, AnnotationType::Blur));
        type_stack.add_named(&blur_page, Some("blur"));

        // --- Sub-panel 4: Image ---
        let img_page = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        let img_entry = gtk4::Entry::new();
        img_entry.set_placeholder_text(Some("Image path…"));
        img_entry.set_text(ann.image_content.as_deref().unwrap_or(""));
        let browse_btn =
            gtk4::Button::with_label(&cat.t_or("settings.annotation.uploadImage", "Upload image"));
        browse_btn.add_css_class("openscreen-seg-btn");
        {
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            img_entry.connect_activate(move |e| {
                let p = e.text().to_string();
                sess.commit("Annotation image", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        a.image_content = Some(p.clone());
                        a.content = p;
                        true
                    } else {
                        false
                    }
                });
            });
        }
        {
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            let entry_ref = img_entry.clone();
            browse_btn.connect_clicked(move |btn| {
                let filter = gtk4::FileFilter::new();
                filter.set_name(Some("Images"));
                filter.add_mime_type("image/*");
                let dlg = gtk4::FileDialog::builder()
                    .title("Choose image")
                    .default_filter(&filter)
                    .build();
                let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
                let sess_c = sess.clone();
                let aid_c = aid.clone();
                let er = entry_ref.clone();
                dlg.open(parent.as_ref(), gtk4::gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res {
                        if let Some(path) = file.path() {
                            let ps = path.to_string_lossy().to_string();
                            er.set_text(&ps);
                            sess_c.commit("Annotation image", |d| {
                                if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid_c) {
                                    a.image_content = Some(ps.clone());
                                    a.content = ps.clone();
                                    true
                                } else {
                                    false
                                }
                            });
                        }
                    }
                });
            });
        }
        img_page.append(&img_entry);
        img_page.append(&browse_btn);
        img_page.append(&self.animation_controls(cat, &ann, AnnotationType::Image));
        type_stack.add_named(&img_page, Some("image"));

        type_stack.set_visible_child_name(match ann.kind {
            AnnotationType::Text => "text",
            AnnotationType::Figure => "arrow",
            AnnotationType::Blur => "blur",
            AnnotationType::Image => "image",
        });
        self.selection_body.append(&type_stack);

        // Red destructive Delete annotation button
        let del_btn = gtk4::Button::with_label(
            &cat.t_or("settings.annotation.deleteAnnotation", "Delete annotation"),
        );
        del_btn.add_css_class("openscreen-danger-btn");
        {
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            let clear_cb = Rc::clone(&self.on_clear_selection);
            del_btn.connect_clicked(move |_| {
                if sess.commit("Delete annotation", |d| {
                    let before = d.annotations.len();
                    pills::remove_region_pill(&mut d.annotations, &aid);
                    d.annotations.len() < before
                }) {
                    clear_cb();
                }
            });
        }
        self.selection_body.append(&del_btn);
    }

    /// How the annotation appears and disappears, from the choices its type offers.
    fn animation_controls(
        &self,
        cat: &LocaleCatalog,
        ann: &openscreen_core::document::AxcutAnnotationRegion,
        kind: AnnotationType,
    ) -> gtk4::Box {
        let body = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        let title = gtk4::Label::new(Some(&cat.t_or("settings.annotation.animation", "Animation")));
        title.add_css_class("heading");
        title.set_xalign(0.0);
        body.append(&title);
        let choices = TextAnimationKind::choices(kind);
        let names: Vec<String> = choices
            .iter()
            .map(|choice| match choice {
                TextAnimationKind::None => cat.t_or("settings.textAnimation.none", "None"),
                TextAnimationKind::Fade => cat.t_or("settings.textAnimation.fade", "Fade"),
                TextAnimationKind::Rise => cat.t_or("settings.textAnimation.rise", "Rise"),
                TextAnimationKind::Pop => cat.t_or("settings.textAnimation.pop", "Pop"),
                TextAnimationKind::SlideLeft => {
                    cat.t_or("settings.textAnimation.slideLeft", "Slide left")
                }
                TextAnimationKind::Typewriter => {
                    cat.t_or("settings.textAnimation.typewriter", "Typewriter")
                }
                TextAnimationKind::Pulse => cat.t_or("settings.textAnimation.pulse", "Pulse"),
            })
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let dropdown = gtk4::DropDown::from_strings(&names);
        let current = ann.style.animation_for(kind);
        if let Some(pos) = choices.iter().position(|&c| c == current) {
            dropdown.set_selected(pos as u32);
        }
        let sess = self.session.clone();
        let aid = ann.id.clone();
        dropdown.connect_selected_notify(move |dd| {
            let choice =
                choices.get(dd.selected() as usize).copied().unwrap_or(TextAnimationKind::None);
            sess.commit("Annotation animation", |d| {
                if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                    a.style.text_animation = Some(choice);
                    true
                } else {
                    false
                }
            });
        });
        body.append(&dropdown);
        body
    }

    pub fn open_facet(&self, facet: InspectorFacet) {
        let Some((_, button)) = self.rail_facet_buttons.iter().find(|(f, _)| *f == facet) else { return };
        if button.is_active() {
            self.stack.set_visible_child_name(facet.id());
        } else {
            button.set_active(true);
        }
    }

    /// Fills the top of the Audio tab with the volumes of the selected clip.
    fn show_clip_volumes(&self) {
        let body = &self.audio_controls.clip_box;
        while let Some(child) = body.first_child() {
            body.remove(&child);
        }
        self.show_old_mute();
        let selection = self.active_selection.borrow().clone();
        let Some(TimelineSelection::Clip(clip_id)) = selection else { return };
        let volumes = level_lane::clip_volumes(&self.session.doc.borrow(), &clip_id);
        if volumes.is_empty() {
            return;
        }
        let cat = self.locale.borrow().clone();
        let title = gtk4::Label::new(Some(&cat.t_or("settings.audio.selectedClip", "Selected clip")));
        title.add_css_class("caption");
        title.add_css_class("openscreen-muted");
        title.set_xalign(0.);
        body.append(&title);
        for volume in volumes {
            let curve = volume.curve;
            let name = match (curve, volume.apart) {
                (Curve::Others, _) => cat.t_or("settings.audio.systemSound", "System sound"),
                (Curve::Voice, true) => cat.t_or("settings.audio.voice", "Voice"),
                (Curve::Voice, false) => cat.t_or("settings.audio.clipSound", "Clip sound"),
            };
            let decibels = |db: f64| if db.abs() < 0.05 { "0.0 dB".to_owned() } else { format!("{db:+.1} dB") };
            let header = |text: &str, end: &gtk4::Widget| {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                let label = gtk4::Label::new(Some(text));
                label.add_css_class("heading");
                label.set_hexpand(true);
                label.set_xalign(0.);
                row.append(&label);
                row.append(end);
                row
            };
            let value = gtk4::Label::new(Some(&decibels(volume.gain_db)));
            value.add_css_class("caption");
            value.add_css_class("openscreen-muted");
            let scale = gtk4::Scale::with_range(
                gtk4::Orientation::Horizontal, level_lane::MIN_DB, level_lane::MAX_DB, 0.5,
            );
            scale.set_value(volume.gain_db);
            disable_scale_scroll(&scale);
            let edit = {
                let (session, clip_id) = (self.session.clone(), clip_id.clone());
                move |slider: bool, gain_db: Option<f64>, muted: Option<bool>| {
                    let mutate = |doc: &mut AxcutDocument| {
                        let command = level_lane::set_clip_volume(doc, &clip_id, curve, gain_db, muted);
                        apply_command_raw(doc, command).is_ok()
                    };
                    if slider {
                        session.commit_slider("Change clip volume", mutate)
                    } else {
                        session.commit("Mute clip sound", mutate)
                    }
                }
            };
            let mute = gtk4::Switch::new();
            mute.set_active(volume.muted);
            body.append(&header(&name, value.upcast_ref()));
            body.append(&scale);
            body.append(&header(&cat.t_or("settings.audioTrack.mute", "Mute"), mute.upcast_ref()));
            let set = edit.clone();
            scale.connect_value_changed(move |s| {
                let db = (s.value() * 2.).round() / 2.;
                value.set_text(&decibels(db));
                set(true, Some(db), None);
            });
            mute.connect_state_set(move |_, muted| {
                edit(false, None, Some(muted));
                gtk4::glib::Propagation::Proceed
            });
        }
        apply_interactive_cursors(body);
        body.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    }

    /// An older project can still mute its whole recording. The switch only shows there, to be
    /// turned off, and then it is gone.
    fn show_old_mute(&self) {
        let body = &self.audio_controls.old_box;
        while let Some(child) = body.first_child() {
            body.remove(&child);
        }
        if !is_recording_muted(&self.session.doc.borrow()) {
            return;
        }
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let label = gtk4::Label::new(Some(
            &self.locale.borrow().t_or("settings.audio.muteRecording", "Mute recording"),
        ));
        label.add_css_class("heading");
        label.set_hexpand(true);
        label.set_xalign(0.);
        label.set_wrap(true);
        let switch = gtk4::Switch::new();
        switch.set_valign(gtk4::Align::Center);
        switch.set_active(true);
        row.append(&label);
        row.append(&switch);
        body.append(&row);
        let session = self.session.clone();
        switch.connect_state_set(move |_, on| {
            if !on && session.commit("Unmute recording", |doc| toggle_mute_recording(doc).is_ok()) {
                row.set_visible(false);
            }
            gtk4::glib::Propagation::Proceed
        });
        apply_interactive_cursors(body);
    }

    fn populate_audio_track_controls(&self, cat: &LocaleCatalog, track_id: &str) {
        let Some(track) = self
            .session
            .doc
            .borrow()
            .audio_tracks
            .iter()
            .find(|t| t.id == track_id)
            .cloned()
        else {
            return;
        };

        let (g_row, g_scale) = make_labeled_scale_unit(
            &cat.t_or("settings.audio.outputLevel", "Volume"),
            -24.0,
            12.0,
            track.gain_db.clamp(-24.0, 12.0),
            " dB",
        );
        {
            let sess = self.session.clone();
            let tid = track_id.to_string();
            g_scale.connect_value_changed(move |s| {
                let db = s.value();
                sess.commit_slider("Audio track gain", |d| {
                    if let Some(t) = d.audio_tracks.iter_mut().find(|t| t.id == tid) {
                        t.gain_db = db;
                        true
                    } else {
                        false
                    }
                });
            });
        }
        self.selection_body.append(&g_row);

        let mute_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let ml = gtk4::Label::new(Some(&cat.t_or("settings.audioTrack.mute", "Mute")));
        ml.set_hexpand(true);
        ml.set_xalign(0.0);
        let msw = gtk4::Switch::new();
        msw.set_active(track.muted);
        {
            let sess = self.session.clone();
            let tid = track_id.to_string();
            msw.connect_state_set(move |_, active| {
                sess.commit("Mute audio track", |d| {
                    if let Some(t) = d.audio_tracks.iter_mut().find(|t| t.id == tid) {
                        t.muted = active;
                        true
                    } else {
                        false
                    }
                });
                gtk4::glib::Propagation::Proceed
            });
        }
        mute_row.append(&ml);
        mute_row.append(&msw);
        self.selection_body.append(&mute_row);

        let is_voiceover = track.kind == AudioTrackKind::Voiceover;
        let max_fade_sec = ((track.end_ms - track.start_ms) / 1000.0).clamp(0.5, 10.0);

        let (fade_in_row, fade_in_scale) = make_labeled_scale_unit(
            &cat.t_or("settings.audioTrack.fadeIn", "Fade in"),
            0.0,
            max_fade_sec,
            (track.fade_in_ms as f64 / 1000.0).clamp(0.0, max_fade_sec),
            " s",
        );
        {
            let sess = self.session.clone();
            let tid = track_id.to_string();
            fade_in_scale.connect_value_changed(move |s| {
                let ms = (s.value().max(0.0) * 1000.0).round() as u64;
                sess.commit_slider("Audio track fade in", |d| {
                    if let Some(t) = d.audio_tracks.iter_mut().find(|t| t.id == tid) {
                        t.fade_in_ms = ms;
                        true
                    } else {
                        false
                    }
                });
            });
        }
        self.selection_body.append(&fade_in_row);

        let (fade_out_row, fade_out_scale) = make_labeled_scale_unit(
            &cat.t_or("settings.audioTrack.fadeOut", "Fade out"),
            0.0,
            max_fade_sec,
            (track.fade_out_ms as f64 / 1000.0).clamp(0.0, max_fade_sec),
            " s",
        );
        {
            let sess = self.session.clone();
            let tid = track_id.to_string();
            fade_out_scale.connect_value_changed(move |s| {
                let ms = (s.value().max(0.0) * 1000.0).round() as u64;
                sess.commit_slider("Audio track fade out", |d| {
                    if let Some(t) = d.audio_tracks.iter_mut().find(|t| t.id == tid) {
                        t.fade_out_ms = ms;
                        true
                    } else {
                        false
                    }
                });
            });
        }
        self.selection_body.append(&fade_out_row);

        if !is_voiceover {
            let loop_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            let ll = gtk4::Label::new(Some(&cat.t_or("settings.audioTrack.loop", "Loop")));
            ll.set_hexpand(true);
            ll.set_xalign(0.0);
            let lsw = gtk4::Switch::new();
            lsw.set_active(track.loop_enabled);
            {
                let sess = self.session.clone();
                let tid = track_id.to_string();
                lsw.connect_state_set(move |_, active| {
                    sess.commit("Loop audio track", |d| {
                        if let Some(t) = d.audio_tracks.iter_mut().find(|t| t.id == tid) {
                            t.loop_enabled = active;
                            true
                        } else {
                            false
                        }
                    });
                    gtk4::glib::Propagation::Proceed
                });
            }
            loop_row.append(&ll);
            loop_row.append(&lsw);
            self.selection_body.append(&loop_row);
        }

        let del_btn =
            gtk4::Button::with_label(&cat.t_or("settings.audioTrack.remove", "Remove track"));
        del_btn.add_css_class("openscreen-danger-btn");
        {
            let sess = self.session.clone();
            let tid = track_id.to_string();
            let clear_cb = Rc::clone(&self.on_clear_selection);
            del_btn.connect_clicked(move |_| {
                if sess.commit("Remove audio track", |d| {
                    let before = d.audio_tracks.len();
                    d.audio_tracks.retain(|t| t.id != tid);
                    d.audio_tracks.len() < before
                }) {
                    clear_cb();
                }
            });
        }
        self.selection_body.append(&del_btn);
    }

    fn populate_shader_effect_controls(&self, cat: &LocaleCatalog, fx_range_id: &str) {
        let (range, def) = {
            let d = self.session.doc.borrow();
            let Some(r) = d
                .shader_effect_ranges
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .find(|r| r.id == fx_range_id)
                .cloned()
            else {
                return;
            };
            let def = d
                .shader_effects
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .find(|e| e.id == r.effect_id)
                .cloned();
            (r, def)
        };

        let title_text = def
            .as_ref()
            .map(|e| e.name.clone())
            .unwrap_or_else(|| range.effect_id.clone());
        let name_lbl = gtk4::Label::new(Some(&title_text));
        name_lbl.add_css_class("heading");
        name_lbl.set_xalign(0.0);
        name_lbl.set_wrap(true);
        self.selection_body.append(&name_lbl);

        if let Some(ref fx_def) = def {
            if !fx_def.description.trim().is_empty() {
                let desc_lbl = gtk4::Label::new(Some(&fx_def.description));
                desc_lbl.add_css_class("caption");
                desc_lbl.add_css_class("openscreen-muted");
                desc_lbl.set_xalign(0.0);
                desc_lbl.set_wrap(true);
                self.selection_body.append(&desc_lbl);
            }

            // Dynamic parameter controls (`number`, `toggle`, `color`)
            for param in &fx_def.params {
                match param {
                    ShaderEffectParam::Number {
                        name,
                        label,
                        default,
                        min,
                        max,
                    } => {
                        let lo = min.min(*max);
                        let hi = max.max(*min).max(lo + 0.01);
                        let cur = match range.values.get(name) {
                            Some(ShaderEffectValue::Number(v)) if v.is_finite() => *v,
                            _ => *default,
                        }
                        .clamp(lo, hi);
                        let disp_lbl = if label.trim().is_empty() {
                            name.as_str()
                        } else {
                            label.as_str()
                        };
                        let (row, scale) = make_labeled_scale_unit(disp_lbl, lo, hi, cur, "");
                        let sess = self.session.clone();
                        let rid = fx_range_id.to_string();
                        let pname = name.clone();
                        scale.connect_value_changed(move |s| {
                            let val = s.value();
                            sess.commit_slider("Shader effect parameter", |d| {
                                if let Some(r) = d
                                    .shader_effect_ranges
                                    .iter_mut()
                                    .flatten()
                                    .find(|r| r.id == rid)
                                {
                                    r.values.insert(pname.clone(), ShaderEffectValue::Number(val));
                                    true
                                } else {
                                    false
                                }
                            });
                        });
                        self.selection_body.append(&row);
                    }
                    ShaderEffectParam::Toggle {
                        name,
                        label,
                        default,
                    } => {
                        let cur = match range.values.get(name) {
                            Some(ShaderEffectValue::Toggle(v)) => *v,
                            _ => *default,
                        };
                        let disp_lbl = if label.trim().is_empty() {
                            name.as_str()
                        } else {
                            label.as_str()
                        };
                        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                        let lbl = gtk4::Label::new(Some(disp_lbl));
                        lbl.set_hexpand(true);
                        lbl.set_xalign(0.0);
                        let sw = gtk4::Switch::new();
                        sw.set_active(cur);
                        let sess = self.session.clone();
                        let rid = fx_range_id.to_string();
                        let pname = name.clone();
                        sw.connect_state_set(move |_, active| {
                            sess.commit("Shader effect toggle", |d| {
                                if let Some(r) = d
                                    .shader_effect_ranges
                                    .iter_mut()
                                    .flatten()
                                    .find(|r| r.id == rid)
                                {
                                    r.values
                                        .insert(pname.clone(), ShaderEffectValue::Toggle(active));
                                    true
                                } else {
                                    false
                                }
                            });
                            gtk4::glib::Propagation::Proceed
                        });
                        row.append(&lbl);
                        row.append(&sw);
                        self.selection_body.append(&row);
                    }
                    ShaderEffectParam::Color {
                        name,
                        label,
                        default,
                    } => {
                        let cur_hex = match range.values.get(name) {
                            Some(ShaderEffectValue::Color(s)) if !s.trim().is_empty() => {
                                s.trim().to_string()
                            }
                            _ => default.clone(),
                        };
                        let disp_lbl = if label.trim().is_empty() {
                            name.as_str()
                        } else {
                            label.as_str()
                        };
                        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                        let lbl = gtk4::Label::new(Some(disp_lbl));
                        lbl.set_hexpand(true);
                        lbl.set_xalign(0.0);
                        let dlg = gtk4::ColorDialog::new();
                        dlg.set_with_alpha(false);
                        let btn = gtk4::ColorDialogButton::new(Some(dlg));
                        btn.set_rgba(&hex_to_rgba(&cur_hex));
                        set_color_btn_tooltip(&btn, &format!("Pick color for {disp_lbl}"));
                        let sess = self.session.clone();
                        let rid = fx_range_id.to_string();
                        let pname = name.clone();
                        btn.connect_rgba_notify(move |b| {
                            let hex = rgba_to_hex(b.rgba());
                            sess.commit("Shader effect color", |d| {
                                if let Some(r) = d
                                    .shader_effect_ranges
                                    .iter_mut()
                                    .flatten()
                                    .find(|r| r.id == rid)
                                {
                                    r.values.insert(pname.clone(), ShaderEffectValue::Color(hex));
                                    true
                                } else {
                                    false
                                }
                            });
                        });
                        row.append(&lbl);
                        row.append(&btn);
                        self.selection_body.append(&row);
                    }
                    ShaderEffectParam::Point { .. } => {}
                }
            }
        }

        // Target selector: image | text | both
        let target_lbl = gtk4::Label::new(Some(&cat.t_or("settings.effects.target", "Applies to")));
        target_lbl.add_css_class("heading");
        target_lbl.set_xalign(0.0);
        self.selection_body.append(&target_lbl);

        let target_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let mut first_t: Option<gtk4::ToggleButton> = None;
        for (tgt, label) in [
            (ShaderEffectTarget::Image, "Image"),
            (ShaderEffectTarget::Text, "Text"),
            (ShaderEffectTarget::Both, "Both"),
        ] {
            let b = gtk4::ToggleButton::with_label(label);
            b.add_css_class("openscreen-seg-btn");
            b.set_hexpand(true);
            if let Some(f) = &first_t {
                b.set_group(Some(f));
            } else {
                first_t = Some(b.clone());
            }
            if range.target == tgt {
                b.set_active(true);
            }
            let sess = self.session.clone();
            let rid = fx_range_id.to_string();
            b.connect_toggled(move |btn| {
                if !btn.is_active() {
                    return;
                }
                sess.commit("Shader effect target", |d| {
                    if let Some(r) = d
                        .shader_effect_ranges
                        .iter_mut()
                        .flatten()
                        .find(|r| r.id == rid)
                    {
                        r.target = tgt;
                        true
                    } else {
                        false
                    }
                });
            });
            target_row.append(&b);
        }
        self.selection_body.append(&target_row);

        let del_btn = gtk4::Button::with_label(&cat.t_or("common.actions.delete", "Delete effect"));
        del_btn.add_css_class("openscreen-danger-btn");
        {
            let sess = self.session.clone();
            let rid = fx_range_id.to_string();
            let clear_cb = Rc::clone(&self.on_clear_selection);
            del_btn.connect_clicked(move |_| {
                if sess.commit("Remove shader effect", |d| {
                    let before = d.shader_effect_ranges.as_ref().map_or(0, Vec::len);
                    if let Some(ranges) = &mut d.shader_effect_ranges {
                        ranges.retain(|r| r.id != rid);
                    }
                    let after = d.shader_effect_ranges.as_ref().map_or(0, Vec::len);
                    if after < before {
                        openscreen_core::shader_effects::prune_unused_shader_effects(d);
                        true
                    } else {
                        false
                    }
                }) {
                    clear_cb();
                }
            });
        }
        self.selection_body.append(&del_btn);
    }

    fn populate_layout_region_controls(&self, cat: &LocaleCatalog, region_id: &str) {
        use openscreen_core::layout_regions::{
            effective_pip_anchor, layout_runs, set_layout_segment, LayoutTile, LAYOUT_TILES,
        };
        let doc_snap = self.session.doc.borrow().clone();
        let runs = layout_runs(&doc_snap);
        let seg_idx = runs
            .iter()
            .position(|r| r.ids.iter().any(|x| x == region_id))
            .unwrap_or(0);
        let cur_tile = runs.get(seg_idx).and_then(|r| {
            LayoutTile::from_preset_and_anchor(
                r.member.preset,
                effective_pip_anchor(&doc_snap, &r.member),
            )
        });

        let grid = gtk4::Grid::new();
        grid.set_column_homogeneous(true);
        grid.set_row_homogeneous(true);
        grid.set_column_spacing(4);
        grid.set_row_spacing(4);
        let mut first: Option<gtk4::ToggleButton> = None;
        for (idx, tile) in LAYOUT_TILES.iter().enumerate() {
            let val = tile.as_str();
            let b = gtk4::ToggleButton::new();
            b.add_css_class("openscreen-seg-btn");
            b.set_hexpand(true);
            b.set_size_request(0, 32);
            b.set_tooltip_text(Some(&camera_preset_label(cat, val)));
            let pic = gtk4::DrawingArea::new();
            pic.set_content_width(28);
            pic.set_content_height(20);
            pic.set_halign(gtk4::Align::Center);
            pic.set_valign(gtk4::Align::Center);
            let btn_w = b.downgrade();
            pic.set_draw_func(move |_, cr, w, h| {
                let active = btn_w.upgrade().is_some_and(|tb| tb.is_active());
                draw_camera_preset_pictogram(cr, w as f64, h as f64, val, active);
            });
            b.set_child(Some(&pic));
            if let Some(f) = &first {
                b.set_group(Some(f));
            } else {
                first = Some(b.clone());
            }
            if cur_tile == Some(*tile) {
                b.set_active(true);
            }
            let sess = self.session.clone();
            let rid = region_id.to_string();
            let chosen = *tile;
            let pic_ref = pic.clone();
            b.connect_toggled(move |btn| {
                pic_ref.queue_draw();
                if !btn.is_active() {
                    return;
                }
                sess.commit("Change layout region", |d| {
                    *d = set_layout_segment(d, &rid, chosen.preset(), chosen.pip_anchor());
                    true
                });
            });
            grid.attach(&b, (idx % 4) as i32, (idx / 4) as i32, 1, 1);
        }
        self.selection_body.append(&grid);

        if seg_idx > 0 {
            let del_btn = gtk4::Button::with_label(
                &cat.t_or("timeline.layouts.removeChange", "Remove layout change"),
            );
            del_btn.add_css_class("openscreen-danger-btn");
            {
                let sess = self.session.clone();
                let rid = region_id.to_string();
                let clear_cb = Rc::clone(&self.on_clear_selection);
                del_btn.connect_clicked(move |_| {
                    if sess.remove_layout_change(&rid) {
                        clear_cb();
                    }
                });
            }
            self.selection_body.append(&del_btn);
        }
    }
}

/// A number typed with a decimal point or, as in French, a comma.
fn typed_number(text: &str) -> Option<f64> {
    text.trim().replace(',', ".").parse().ok().filter(|n: &f64| n.is_finite())
}

fn parse_speed_multiplier(reason: &str) -> f64 {
    let cleaned = reason
        .trim()
        .trim_end_matches('×')
        .trim_end_matches('x')
        .trim();
    cleaned.parse::<f64>().unwrap_or(1.5).clamp(0.25, 16.0)
}

/// Returns `true` when the project carries recorded cursor telemetry (a `.cursor.json` sidecar
/// adjacent to any asset or explicit cursor telemetry stored in `legacy_editor`).
fn doc_has_cursor(doc: &AxcutDocument) -> bool {
    for asset in &doc.assets {
        let raw = asset.original_path.trim();
        if raw.is_empty() {
            continue;
        }
        let resolved = resolve_scene_asset_path(raw);
        let p = Path::new(&resolved);
        let candidates = [
            PathBuf::from(format!("{resolved}.cursor.json")),
            p.with_extension("cursor.json"),
        ];
        if candidates.iter().any(|c| c.is_file()) {
            return true;
        }
        if let (Some(parent), Some(stem)) = (p.parent(), p.file_stem().and_then(|s| s.to_str())) {
            if parent.join(format!("{stem}.cursor.json")).is_file() {
                return true;
            }
        }
    }
    doc.legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .is_some_and(|m| {
            m.get("cursorTelemetry")
                .and_then(|v| v.as_array())
                .is_some_and(|a| !a.is_empty())
                || m.get("hasCursor")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
        })
}

fn read_webcam_bg_mode(doc: &AxcutDocument) -> &'static str {
    let raw = doc
        .legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .and_then(|m| {
            m.get("webcamBackgroundMode")
                .or_else(|| m.get("webcamBgMode"))
        })
        .and_then(|v| v.as_str())
        .unwrap_or("none");
    match raw.trim().to_ascii_lowercase().as_str() {
        "transparent" | "cutout" | "chromakey" => "transparent",
        "blur" => "blur",
        "custom" => "custom",
        _ => "none",
    }
}

fn read_webcam_keying_method(doc: &AxcutDocument) -> &'static str {
    let le = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
    let raw_mode = le
        .and_then(|m| {
            m.get("webcamBackgroundMode")
                .or_else(|| m.get("webcamBgMode"))
        })
        .and_then(|v| v.as_str())
        .unwrap_or("none");
    if raw_mode.eq_ignore_ascii_case("chromakey") {
        return "chromakey";
    }
    if let Some(method) = le
        .and_then(|m| m.get("webcamKeyingMethod"))
        .and_then(|v| v.as_str())
    {
        if method.eq_ignore_ascii_case("chromakey") || method.eq_ignore_ascii_case("greenscreen") {
            return "chromakey";
        }
        if method.eq_ignore_ascii_case("ai") {
            return "ai";
        }
    }
    if onnx_segmentation_ready() {
        "ai"
    } else {
        "chromakey"
    }
}

fn read_webcam_chroma_key_color(doc: &AxcutDocument) -> String {
    doc.legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .and_then(|m| m.get("webcamChromaKeyColor"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit()))
        .unwrap_or(openscreen_core::scene::DEFAULT_WEBCAM_CHROMA_KEY_COLOR)
        .to_ascii_uppercase()
}

fn read_webcam_chroma_key_similarity_pct(doc: &AxcutDocument) -> f64 {
    doc.legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .and_then(|m| m.get("webcamChromaKeySimilarity"))
        .and_then(|v| v.as_f64())
        .unwrap_or(f64::from(
            openscreen_core::scene::DEFAULT_WEBCAM_CHROMA_KEY_SIMILARITY,
        ))
        .clamp(0.05, 0.95)
        * 100.0
}

fn write_chroma_key_fields(
    d: &mut AxcutDocument,
    color: Option<&str>,
    similarity: Option<f64>,
) {
    let cur_color = color
        .map(str::to_ascii_uppercase)
        .unwrap_or_else(|| read_webcam_chroma_key_color(d));
    let cur_sim = similarity
        .unwrap_or_else(|| (read_webcam_chroma_key_similarity_pct(d) / 100.0).clamp(0.01, 0.95));
    set_legacy_editor_field(d, "webcamKeyingMethod", serde_json::json!("chromakey"));
    set_legacy_editor_field(d, "webcamChromaKeyColor", serde_json::json!(cur_color));
    set_legacy_editor_field(d, "webcamChromaKeySimilarity", serde_json::json!(cur_sim));
    set_legacy_editor_field(
        d,
        "webcamChromaKeySmoothness",
        serde_json::json!(CHROMA_KEY_DEFAULT_SMOOTHNESS),
    );
    set_legacy_editor_field(
        d,
        "webcamChromaKeySpill",
        serde_json::json!(CHROMA_KEY_DEFAULT_SPILL),
    );
}

fn read_webcam_blur_pct(doc: &AxcutDocument) -> f64 {
    doc.legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .and_then(|m| m.get("webcamBlurIntensity"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.5)
        .clamp(0.0, 1.0)
        * 100.0
}

fn read_webcam_wallpaper(doc: &AxcutDocument) -> String {
    doc.legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .and_then(|m| {
            m.get("webcamWallpaper")
                .or_else(|| m.get("cameraBackgroundImage"))
        })
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("#10b981")
        .to_string()
}

fn read_webcam_mirrored(doc: &AxcutDocument) -> bool {
    doc.legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .and_then(|m| m.get("webcamMirrored").or_else(|| m.get("webcamMirror")))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn clamp_webcam_crop(crop: AxcutClipCropRegion) -> AxcutClipCropRegion {
    let n = style_math::clamp_free_webcam_crop(NormalizedCropRect {
        x: crop.x,
        y: crop.y,
        width: crop.width,
        height: crop.height,
    });
    AxcutClipCropRegion {
        x: n.x,
        y: n.y,
        width: n.width,
        height: n.height,
    }
}

fn read_webcam_crop(doc: &AxcutDocument) -> AxcutClipCropRegion {
    let le = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
    if let Some(obj) = le
        .and_then(|m| m.get("webcamCropRegion"))
        .and_then(|v| v.as_object())
    {
        let x = obj.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let y = obj.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let width = obj.get("width").and_then(|v| v.as_f64()).unwrap_or(1.0);
        let height = obj.get("height").and_then(|v| v.as_f64()).unwrap_or(1.0);
        return clamp_webcam_crop(AxcutClipCropRegion {
            x,
            y,
            width,
            height,
        });
    }
    if let Some(obj) = le
        .and_then(|m| m.get("webcamCropPan"))
        .and_then(|v| v.as_object())
    {
        let pan_x = obj.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let pan_y = obj.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let zoom = obj.get("zoom").and_then(|v| v.as_f64()).unwrap_or(1.0);
        if pan_x.is_finite() && pan_y.is_finite() && zoom.is_finite() {
            let side = (1.0 / zoom.clamp(1.0, 4.0)).clamp(WEBCAM_MIN_CROP_SIZE, 1.0);
            let max_off = (1.0 - side).max(0.0);
            let cx = (0.5 + pan_x * 0.5).clamp(0.0, 1.0);
            let cy = (0.5 + pan_y * 0.5).clamp(0.0, 1.0);
            return clamp_webcam_crop(AxcutClipCropRegion {
                x: (cx - side * 0.5).clamp(0.0, max_off),
                y: (cy - side * 0.5).clamp(0.0, max_off),
                width: side,
                height: side,
            });
        }
    }
    FULL_FRAME
}

fn write_webcam_crop(doc: &mut AxcutDocument, crop: AxcutClipCropRegion) {
    let clamped = clamp_webcam_crop(crop);
    set_legacy_editor_field(
        doc,
        "webcamCropRegion",
        serde_json::json!({
            "x": clamped.x,
            "y": clamped.y,
            "width": clamped.width,
            "height": clamped.height,
        }),
    );
    remove_legacy_editor_field(doc, "webcamCropPan");
}

fn is_webcam_cropped(crop: AxcutClipCropRegion) -> bool {
    crop.width < 0.995 || crop.height < 0.995 || crop.x > 0.005 || crop.y > 0.005
}

fn zoom_webcam_crop(crop: AxcutClipCropRegion, target_zoom: f64) -> AxcutClipCropRegion {
    let clamped = clamp_webcam_crop(crop);
    let side = (1.0 / target_zoom.clamp(1.0, 4.0)).clamp(WEBCAM_MIN_CROP_SIZE, 1.0);
    let cx = clamped.x + clamped.width * 0.5;
    let cy = clamped.y + clamped.height * 0.5;
    let max_off = (1.0 - side).max(0.0);
    AxcutClipCropRegion {
        x: (cx - side * 0.5).clamp(0.0, max_off),
        y: (cy - side * 0.5).clamp(0.0, max_off),
        width: side,
        height: side,
    }
}

fn pan_webcam_crop(
    start: AxcutClipCropRegion,
    dx_norm: f64,
    dy_norm: f64,
    mirrored: bool,
) -> AxcutClipCropRegion {
    let eff_dx = if mirrored { -dx_norm } else { dx_norm };
    let n = style_math::pan_free_webcam_crop(
        NormalizedCropRect {
            x: start.x,
            y: start.y,
            width: start.width,
            height: start.height,
        },
        eff_dx,
        dy_norm,
    );
    AxcutClipCropRegion {
        x: n.x,
        y: n.y,
        width: n.width,
        height: n.height,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WebcamCropDragMode {
    None,
    Move,
    Nw,
    Ne,
    Sw,
    Se,
}

fn resize_webcam_crop_corner(
    start: AxcutClipCropRegion,
    mode: WebcamCropDragMode,
    dx_norm: f64,
    dy_norm: f64,
    mirrored: bool,
) -> AxcutClipCropRegion {
    let s = clamp_webcam_crop(start);
    let (handle, eff_dx) = match (mode, mirrored) {
        (WebcamCropDragMode::Nw, false) => (CropHandle::Nw, dx_norm),
        (WebcamCropDragMode::Nw, true) => (CropHandle::Ne, -dx_norm),
        (WebcamCropDragMode::Ne, false) => (CropHandle::Ne, dx_norm),
        (WebcamCropDragMode::Ne, true) => (CropHandle::Nw, -dx_norm),
        (WebcamCropDragMode::Sw, false) => (CropHandle::Sw, dx_norm),
        (WebcamCropDragMode::Sw, true) => (CropHandle::Se, -dx_norm),
        (WebcamCropDragMode::Se, false) => (CropHandle::Se, dx_norm),
        (WebcamCropDragMode::Se, true) => (CropHandle::Sw, -dx_norm),
        (WebcamCropDragMode::Move | WebcamCropDragMode::None, _) => return s,
    };
    let n = style_math::resize_free_webcam_crop(
        NormalizedCropRect {
            x: s.x,
            y: s.y,
            width: s.width,
            height: s.height,
        },
        handle,
        eff_dx,
        dy_norm,
    );
    AxcutClipCropRegion {
        x: n.x,
        y: n.y,
        width: n.width,
        height: n.height,
    }
}

fn webcam_preview_viewport(w: f64, h: f64, cam: Option<&DecodedFrame>) -> (f64, f64, f64, f64) {
    let (fw, fh) = match cam {
        Some(cf) if cf.width > 0 && cf.height > 0 => (cf.width as f64, cf.height as f64),
        _ => (16.0, 9.0),
    };
    let s = (w / fw).min(h / fh);
    let dw = (fw * s).max(1.0);
    let dh = (fh * s).max(1.0);
    ((w - dw) * 0.5, (h - dh) * 0.5, dw, dh)
}

fn effective_cursor_types(doc: &AxcutDocument) -> Vec<String> {
    let mut out: Vec<String> = CANONICAL_CURSOR_TYPES
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    for ty in collect_recorded_cursor_types(doc) {
        let norm = ty.trim().to_ascii_lowercase();
        if !norm.is_empty()
            && norm != "arrow"
            && norm != "default"
            && !out.iter().any(|existing| existing == &norm)
        {
            out.push(norm);
        }
    }
    out
}

fn read_cursor_as_arrow(doc: &AxcutDocument, all_types: &[String]) -> Vec<String> {
    let le = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
    if let Some(arr) = le
        .and_then(|m| m.get("cursorAsArrow"))
        .and_then(|v| v.as_array())
    {
        return arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_ascii_lowercase()))
            .filter(|s| !s.is_empty() && s != "arrow")
            .collect();
    }
    if le
        .and_then(|m| m.get("cursorAlwaysArrow"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return all_types.to_vec();
    }
    Vec::new()
}

fn set_cursor_type_as_arrow(
    doc: &mut AxcutDocument,
    shape: &str,
    replace_with_arrow: bool,
    all_types: &[String],
) -> bool {
    let key = shape.trim().to_ascii_lowercase();
    if key.is_empty() || key == "arrow" {
        return false;
    }
    let mut list = read_cursor_as_arrow(doc, all_types);
    if replace_with_arrow {
        if !list.iter().any(|s| s == &key) {
            list.push(key);
        }
    } else {
        list.retain(|s| s != &key);
    }
    let all_arrow = !all_types.is_empty() && all_types.iter().all(|t| list.iter().any(|s| s == t));
    set_legacy_editor_field(doc, "cursorAsArrow", serde_json::json!(list));
    set_legacy_editor_field(doc, "cursorAlwaysArrow", serde_json::json!(all_arrow));
    true
}

fn cursor_type_label(cat: &LocaleCatalog, shape: &str) -> String {
    match shape {
        "arrow" => cat.t_or("settings.cursor.typeArrow", "Arrow"),
        "pointer" => cat.t_or("settings.cursor.typePointer", "Hand"),
        "text" => cat.t_or("settings.cursor.typeText", "Text"),
        "crosshair" => cat.t_or("settings.cursor.typeCrosshair", "Crosshair"),
        "open-hand" | "closed-hand" => cat.t_or("settings.cursor.typeGrab", "Grab"),
        "wait" | "app-starting" => cat.t_or("settings.cursor.typeBusy", "Busy"),
        "move" => {
            if cat.locale.starts_with("fr") {
                "Déplacer".to_string()
            } else {
                "Move".to_string()
            }
        }
        "resize-ew" | "resize-ns" | "resize-nesw" | "resize-nwse" => {
            cat.t_or("settings.cursor.typeResize", "Resize")
        }
        "not-allowed" => cat.t_or("settings.cursor.typeNotAllowed", "Not allowed"),
        "help" => cat.t_or("settings.cursor.typeHelp", "Help"),
        "up-arrow" => cat.t_or("settings.cursor.typeUpArrow", "Alternate select"),
        other => other.to_string(),
    }
}

fn cursor_type_tooltip(cat: &LocaleCatalog, shape: &str, kept: bool) -> String {
    let name = cursor_type_label(cat, shape);
    if kept {
        name
    } else {
        cat.t_or(
            "settings.cursor.typeAsArrow",
            "{{type}}: replaced by the arrow",
        )
        .replace("{{type}}", &name)
    }
}

fn rebuild_cursor_types_grid(
    host: &gtk4::Box,
    theme: &str,
    types: &[String],
    as_arrow: &[String],
    locale: &Rc<RefCell<LocaleCatalog>>,
    session: &EditSession,
    all_types_state: &Rc<RefCell<Vec<String>>>,
) -> Vec<(String, gtk4::ToggleButton)> {
    while let Some(ch) = host.first_child() {
        host.remove(&ch);
    }
    let cat = locale.borrow().clone();
    let grid = gtk4::Grid::new();
    grid.set_row_spacing(6);
    grid.set_column_spacing(6);
    grid.set_column_homogeneous(true);

    // Cell 0: Default Arrow (always enabled as baseline reference)
    let arrow_btn = gtk4::ToggleButton::new();
    arrow_btn.add_css_class("openscreen-seg-btn");
    arrow_btn.set_size_request(44, 36);
    arrow_btn.set_active(true);
    arrow_btn.set_can_target(false);
    arrow_btn.set_tooltip_text(Some(&cursor_type_label(&cat, "arrow")));
    if let Some(sprite) = cursor_sprite_image(theme, "arrow", 20) {
        arrow_btn.set_child(Some(&sprite));
    } else {
        arrow_btn.set_child(Some(&lucide_image(
            VectorIcon::MousePointer2,
            16,
            "#ffffff",
            "input-mouse-symbolic",
        )));
    }
    grid.attach(&arrow_btn, 0, 0, 1, 1);

    let mut out = Vec::with_capacity(types.len());
    for (idx, shape) in types.iter().enumerate() {
        let kept = !as_arrow.iter().any(|s| s == shape);
        let btn = gtk4::ToggleButton::new();
        btn.add_css_class("openscreen-seg-btn");
        btn.set_size_request(44, 36);
        btn.set_active(kept);
        btn.set_opacity(if kept { 1.0 } else { 0.45 });
        btn.set_tooltip_text(Some(&cursor_type_tooltip(&cat, shape, kept)));
        if let Some(sprite) = cursor_sprite_image(theme, shape, 20) {
            btn.set_child(Some(&sprite));
        } else {
            let short = cursor_type_label(&cat, shape);
            let lbl = gtk4::Label::new(Some(&short));
            lbl.add_css_class("caption");
            btn.set_child(Some(&lbl));
        }
        {
            let sess = session.clone();
            let loc_ref = Rc::clone(locale);
            let shape_owned = shape.clone();
            let types_ref = Rc::clone(all_types_state);
            btn.connect_toggled(move |b| {
                if sess.syncing.get() {
                    return;
                }
                let keep_native = b.is_active();
                b.set_opacity(if keep_native { 1.0 } else { 0.45 });
                b.set_tooltip_text(Some(&cursor_type_tooltip(
                    &loc_ref.borrow(),
                    &shape_owned,
                    keep_native,
                )));
                let all_snapshot = types_ref.borrow().clone();
                sess.commit("Cursor types", |d| {
                    set_cursor_type_as_arrow(d, &shape_owned, !keep_native, &all_snapshot)
                });
            });
        }
        let slot = idx + 1;
        grid.attach(&btn, (slot % 4) as i32, (slot / 4) as i32, 1, 1);
        out.push((shape.clone(), btn));
    }

    host.append(&grid);
    apply_interactive_cursors(host);
    out
}

fn translation_language_label(code: &str) -> &str {
    TRANSLATION_LANGUAGES
        .iter()
        .find(|(c, _)| c.eq_ignore_ascii_case(code))
        .map(|(_, label)| *label)
        .unwrap_or(code)
}

struct CaptionTranslationBatch {
    asset_id: String,
    segments: Vec<(String, String)>,
}

fn collect_untranslated_caption_batches(
    doc: &AxcutDocument,
    target_code: &str,
) -> (Vec<CaptionTranslationBatch>, usize) {
    let mut seen_assets = HashSet::new();
    let mut all_transcripts: Vec<&AxcutTranscript> = Vec::new();
    for clip in &doc.timeline.clips {
        if seen_assets.insert(clip.asset_id.clone()) {
            if let Some(tr) = doc.transcripts.iter().find(|t| t.asset_id == clip.asset_id) {
                all_transcripts.push(tr);
            }
        }
    }
    if all_transcripts.is_empty() {
        for tr in &doc.transcripts {
            if seen_assets.insert(tr.asset_id.clone()) {
                all_transcripts.push(tr);
            }
        }
    }
    if all_transcripts.is_empty() {
        if let Some(tr) = doc.transcript.as_ref() {
            all_transcripts.push(tr);
        }
    }
    let existing_all = read_caption_translations(doc);
    let existing_lang = existing_all.get(target_code);
    let mut batches = Vec::new();
    let mut already_done = 0usize;
    for tr in all_transcripts {
        let existing_map = existing_lang.and_then(|t| t.by_asset.get(&tr.asset_id));
        let mut segs: Vec<(String, String)> = Vec::new();
        if !tr.segments.is_empty() {
            for s in &tr.segments {
                if s.kind != TranscriptSegmentKind::Speech || s.text.trim().is_empty() {
                    continue;
                }
                let already = existing_map
                    .and_then(|m| m.get(&s.id))
                    .is_some_and(|v| !v.trim().is_empty());
                if already {
                    already_done += 1;
                } else {
                    segs.push((s.id.clone(), s.text.clone()));
                }
            }
        } else if !tr.words.is_empty() {
            let seg_id = tr
                .words
                .first()
                .map(|w| w.segment_id.clone())
                .unwrap_or_else(|| "seg_0".to_string());
            let already = existing_map
                .and_then(|m| m.get(&seg_id))
                .is_some_and(|v| !v.trim().is_empty());
            if already {
                already_done += 1;
            } else {
                let joined = tr
                    .words
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                if !joined.trim().is_empty() {
                    segs.push((seg_id, joined));
                }
            }
        }
        if !segs.is_empty() {
            batches.push(CaptionTranslationBatch {
                asset_id: tr.asset_id.clone(),
                segments: segs,
            });
        }
    }
    (batches, already_done)
}

fn wire_subtitle_export_button(
    btn: &gtk4::Button,
    fmt: SubtitleFormat,
    doc: Rc<RefCell<AxcutDocument>>,
    locale: Rc<RefCell<LocaleCatalog>>,
    status_lbl: gtk4::Label,
) {
    btn.connect_clicked(move |b| {
        let d = doc.borrow().clone();
        let cs = read_caption_settings(&d);
        let content = format_subtitle_file(&d, cs.language.as_deref(), fmt);
        let fr = locale.borrow().locale.starts_with("fr");
        if content.trim().is_empty() || content.trim() == "WEBVTT" {
            status_lbl.set_text(if fr {
                "Aucun sous-titre à exporter."
            } else {
                "No captions to export."
            });
            status_lbl.set_visible(true);
            return;
        }
        let (ext, filter_name, dlg_title) = match fmt {
            SubtitleFormat::Srt => (
                "srt",
                "SubRip Subtitles (*.srt)",
                if fr {
                    "Exporter les sous-titres SRT"
                } else {
                    "Export SRT Subtitles"
                },
            ),
            SubtitleFormat::Vtt => (
                "vtt",
                "WebVTT Subtitles (*.vtt)",
                if fr {
                    "Exporter les sous-titres WebVTT"
                } else {
                    "Export WebVTT Subtitles"
                },
            ),
        };
        let initial_name = sanitize_export_filename(&d.project.title, ext);
        let filter = gtk4::FileFilter::new();
        filter.set_name(Some(filter_name));
        filter.add_pattern(&format!("*.{ext}"));
        let saver = gtk4::FileDialog::builder()
            .title(dlg_title)
            .initial_name(&initial_name)
            .default_filter(&filter)
            .build();
        let parent = b.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
        let st = status_lbl.clone();
        saver.save(parent.as_ref(), gtk4::gio::Cancellable::NONE, move |res| {
            if let Ok(file) = res {
                if let Some(p) = file.path() {
                    let final_p = if p.extension().is_none() {
                        p.with_extension(ext)
                    } else {
                        p
                    };
                    match write_file_atomic(&final_p, content.as_bytes()) {
                        Ok(()) => {
                            let fname = final_p
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| final_p.display().to_string());
                            st.set_text(&if fr {
                                format!("Sous-titres exportés : {fname}")
                            } else {
                                format!("Exported subtitles: {fname}")
                            });
                            st.set_visible(true);
                        }
                        Err(err) => {
                            st.set_text(&if fr {
                                format!("Échec de l'export : {err}")
                            } else {
                                format!("Export failed: {err}")
                            });
                            st.set_visible(true);
                        }
                    }
                }
            }
        });
    });
}

/// Canonical 5 layout modes exposed by `openscreen_core::document::LayoutPreset`
/// (expanded into the 8 first-class tiles in `openscreen_core::layout_regions::LAYOUT_TILES`).
const CANONICAL_LAYOUT_PRESETS: [(LayoutPreset, &str); 5] = [
    (LayoutPreset::PictureInPicture, "picture-in-picture"),
    (LayoutPreset::DualFrame, "dual-frame"),
    (LayoutPreset::VerticalStack, "vertical-stack"),
    (LayoutPreset::CameraOnly, "camera-only"),
    (LayoutPreset::NoWebcam, "no-webcam"),
];

fn canonical_layout_preset_key(preset: LayoutPreset) -> &'static str {
    CANONICAL_LAYOUT_PRESETS
        .iter()
        .find_map(|&(p, key)| (p == preset).then_some(key))
        .unwrap_or("picture-in-picture")
}

fn read_camera_preset(doc: &AxcutDocument) -> String {
    let le = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
    if let Some(p) = le
        .and_then(|m| m.get("webcamLayoutPreset"))
        .and_then(|v| v.as_str())
    {
        return p.to_string();
    }
    let show = le
        .and_then(|m| m.get("showWebcam"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    if show {
        canonical_layout_preset_key(LayoutPreset::PictureInPicture).to_string()
    } else {
        canonical_layout_preset_key(LayoutPreset::NoWebcam).to_string()
    }
}

fn read_camera_tile_key(doc: &AxcutDocument) -> String {
    let preset_str = read_camera_preset(doc);
    let preset = openscreen_core::layout_regions::parse_layout_preset(&preset_str)
        .unwrap_or(LayoutPreset::PictureInPicture);
    let anchor = if preset == LayoutPreset::PictureInPicture {
        Some(openscreen_core::layout_regions::default_webcam_anchor(doc))
    } else {
        None
    };
    openscreen_core::layout_regions::LayoutTile::from_preset_and_anchor(preset, anchor)
        .map(|t| t.as_str().to_string())
        .unwrap_or(preset_str)
}

fn camera_preset_label(cat: &LocaleCatalog, preset: &str) -> String {
    match preset {
        "pip-bottom-right" => cat.t_or("timeline.layouts.pip-bottom-right", "PiP · Bottom right"),
        "pip-bottom-left" => cat.t_or("timeline.layouts.pip-bottom-left", "PiP · Bottom left"),
        "pip-top-left" => cat.t_or("timeline.layouts.pip-top-left", "PiP · Top left"),
        "pip-top-right" => cat.t_or("timeline.layouts.pip-top-right", "PiP · Top right"),
        "dual-frame" => cat.t_or("timeline.layouts.dual-frame", "Side by side"),
        "vertical-stack" => cat.t_or("timeline.layouts.vertical-stack", "Top / bottom"),
        "camera-only" => cat.t_or("timeline.layouts.camera-only", "Camera only"),
        "no-webcam" => cat.t_or("timeline.layouts.no-webcam", "Screen only"),
        _ => cat.t_or("settings.layout.pictureInPicture", "Picture in picture"),
    }
}

fn default_webcam_roundness_for_shape(shape: &str) -> f64 {
    match shape.trim().to_ascii_lowercase().as_str() {
        "circle" => 1.0,
        "rectangle" | "original" => style_math::DEFAULT_WEBCAM_ROUNDNESS_RECTANGLE,
        _ => style_math::DEFAULT_WEBCAM_ROUNDNESS_SQUARE,
    }
}

fn wrap_scroll(child: &impl IsA<gtk4::Widget>) -> gtk4::ScrolledWindow {
    let w = child.as_ref();
    w.set_margin_start(10);
    w.set_margin_end(8);
    let sc = gtk4::ScrolledWindow::new();
    sc.set_vexpand(true);
    sc.set_hexpand(true);
    sc.set_min_content_width(248);
    sc.set_min_content_height(0);
    sc.set_propagate_natural_width(false);
    sc.set_hscrollbar_policy(gtk4::PolicyType::Never);
    sc.set_overlay_scrolling(false);
    sc.set_child(Some(child));
    sc
}

/// Prevent scroll-wheel scrolling over the inspector panel from accidentally mutating `GtkScale`
/// slider values (`P1-1` / `P2-7`), forwarding wheel scroll smoothly to the parent `ScrolledWindow`.
fn selection_exists_in_doc(doc: &AxcutDocument, sel: &TimelineSelection) -> bool {
    match sel {
        TimelineSelection::Clip(id) => doc.timeline.clips.iter().any(|c| c.id == *id),
        TimelineSelection::Zoom(id) => doc.zoom_ranges.iter().any(|z| z.id == *id),
        TimelineSelection::Speed(idx) => *idx < doc.timeline.speed_ranges.len(),
        TimelineSelection::Trim(id) => {
            doc.timeline.trim_ranges.iter().any(|t| t.id == *id)
                || pills::trim_pills(doc)
                    .iter()
                    .any(|p| p.ids.iter().any(|x| x == id))
        }
        TimelineSelection::Annotation(id) => doc.annotations.iter().any(|a| a.id == *id),
        TimelineSelection::AudioTrack(id) => doc.audio_tracks.iter().any(|t| t.id == *id),
        TimelineSelection::LayoutRegion(id) => doc
            .layout_regions
            .as_ref()
            .is_some_and(|v| v.iter().any(|r| r.id == *id)),
        TimelineSelection::ShaderEffect(id) => doc
            .shader_effect_ranges
            .as_ref()
            .is_some_and(|v| v.iter().any(|r| r.id == *id)),
        TimelineSelection::Marker(id) => collect_document_markers(doc).iter().any(|m| m.id == *id),
    }
}

fn disable_scale_scroll(scale: &gtk4::Scale) {
    let ctrl = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
    ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = scale.downgrade();
    ctrl.connect_scroll(move |_, _dx, dy| {
        if let Some(sc) = weak.upgrade() {
            if let Some(anc) = sc.ancestor(gtk4::ScrolledWindow::static_type()) {
                if let Ok(sw) = anc.downcast::<gtk4::ScrolledWindow>() {
                    let vadj = sw.vadjustment();
                    let next = (vadj.value() + dy * 38.0).clamp(
                        vadj.lower(),
                        (vadj.upper() - vadj.page_size()).max(vadj.lower()),
                    );
                    vadj.set_value(next);
                }
            }
        }
        gtk4::glib::Propagation::Stop
    });
    scale.add_controller(ctrl);
}

fn facet_help_copy(key: &'static str, fr: bool) -> (&'static str, &'static str, &'static str) {
    match (key, fr) {
        ("settings.effects.title", true) => (
            "Aide sur la composition",
            "Composition & Arrière-plan",
            "Choisissez un fond (image, dégradé ou couleur), réglez le cadre, le flou, l’ombre, la marge, les coins arrondis et le flou de mouvement de la vidéo exportée.",
        ),
        ("settings.effects.title", false) => (
            "Composition help",
            "Composition & Background",
            "Choose a wallpaper, gradient, or solid color backdrop and tune aspect ratio, device frame, padding, roundness, shadow, and motion blur.",
        ),
        ("settings.layout.title", true) => (
            "Aide sur la disposition caméra",
            "Disposition caméra",
            "Basculez entre incrustation (PiP), double cadre, pile verticale ou caméra seule. Ajustez la forme, la taille, l’arrière-plan IA et recadrez directement la webcam à la souris.",
        ),
        ("settings.layout.title", false) => (
            "Camera layout help",
            "Camera Layout",
            "Switch between Picture-in-Picture, Dual Frame, Vertical Stack, or Camera Only. Tune shape, size, AI background cutout/blur, and drag the webcam crop frame directly.",
        ),
        ("settings.audio.title", true) => (
            "Aide audio",
            "Audio de l’enregistrement",
            "Ajustez le gain de sortie en dB, coupez le son principal ou réinitialisez les niveaux audio. Chaque réglage est annulable avec Ctrl+Z.",
        ),
        ("settings.audio.title", false) => (
            "Audio help",
            "Recording Audio",
            "Adjust output level in dB, mute the primary recording track, or reset audio levels. Every adjustment is undoable with Ctrl+Z.",
        ),
        ("settings.cursor.title", true) => (
            "Aide sur le curseur",
            "Curseur & Auto-zoom",
            "Personnalisez le thème, la taille, le lissage, le rebond et le son de clic du curseur enregistré, remplacez certains curseurs par la flèche, ou lancez Auto-zoom.",
        ),
        ("settings.cursor.title", false) => (
            "Cursor help",
            "Cursor & Auto-zoom",
            "Customize cursor sprite theme, size, smoothing, click bounce, click sound, per-shape overrides, or automatically generate zoom regions from recorded clicks.",
        ),
        ("settings.captions.title", true) => (
            "Aide sur les sous-titres",
            "Sous-titres",
            "Activez les sous-titres incrustés, choisissez un préréglage de style, personnalisez police/position/fond, traduisez par IA ou exportez en SRT / WebVTT.",
        ),
        _ => (
            "Captions help",
            "Captions",
            "Enable burned-in captions, pick a style preset, customize font, position, and plate opacity, translate via AI, or export SRT / WebVTT subtitles.",
        ),
    }
}

fn make_facet_header(
    icon: VectorIcon,
    key: &'static str,
    fallback: &'static str,
    cat: &LocaleCatalog,
    reg: &LocaleRegistry,
) -> gtk4::Box {
    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    hdr.append(&lucide_image(
        icon,
        16,
        "#8b95a3",
        "preferences-other-symbolic",
    ));
    let lbl = gtk4::Label::new(Some(&cat.t_or(key, fallback)));
    lbl.add_css_class("heading");
    lbl.set_xalign(0.0);
    lbl.set_hexpand(true);
    reg.bind_label(&lbl, key, fallback);
    hdr.append(&lbl);
    let (help_tip, help_title, help_body) = facet_help_copy(key, cat.locale.starts_with("fr"));
    let help = build_help_popover_button(help_tip, help_title, help_body);
    {
        let help_ref = help.clone();
        reg.bind_custom(move |next_cat| {
            let (tip, title, body) = facet_help_copy(key, next_cat.locale.starts_with("fr"));
            help_ref.set_content(tip, title, body);
        });
    }
    hdr.append(&help.button);
    hdr
}

#[allow(clippy::too_many_arguments)]
fn make_labeled_scale_loc(
    key: &'static str,
    fallback: &'static str,
    cat: &LocaleCatalog,
    reg: &LocaleRegistry,
    min: f64,
    max: f64,
    initial: f64,
    unit: &'static str,
) -> (gtk4::Box, gtk4::Scale) {
    let (row, scale, lbl) =
        make_labeled_scale_unit_with_label(&cat.t_or(key, fallback), min, max, initial, unit);
    reg.bind_label(&lbl, key, fallback);
    (row, scale)
}

#[allow(clippy::too_many_arguments)]
fn make_labeled_scale_decimal_loc(
    key: &'static str,
    fallback: &'static str,
    cat: &LocaleCatalog,
    reg: &LocaleRegistry,
    min: f64,
    max: f64,
    initial: f64,
    step: f64,
    unit: &'static str,
) -> (gtk4::Box, gtk4::Scale) {
    let row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let lbl = gtk4::Label::new(Some(&cat.t_or(key, fallback)));
    lbl.add_css_class("heading");
    lbl.set_xalign(0.0);
    lbl.set_hexpand(true);
    reg.bind_label(&lbl, key, fallback);
    let val_lbl = gtk4::Label::new(Some(&format!("{initial:.2}{unit}")));
    val_lbl.add_css_class("caption");
    val_lbl.add_css_class("openscreen-muted");
    hdr.append(&lbl);
    hdr.append(&val_lbl);

    let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, min, max, step);
    scale.set_value(initial);
    disable_scale_scroll(&scale);
    {
        let vl = val_lbl.clone();
        scale.connect_value_changed(move |s| {
            vl.set_text(&format!("{:.2}{unit}", s.value()));
        });
    }
    row.append(&hdr);
    row.append(&scale);
    (row, scale)
}

fn make_labeled_scale_unit(
    label: &str,
    min: f64,
    max: f64,
    initial: f64,
    unit: &'static str,
) -> (gtk4::Box, gtk4::Scale) {
    let (row, scale, _) = make_labeled_scale_unit_with_label(label, min, max, initial, unit);
    (row, scale)
}

fn make_labeled_scale_unit_with_label(
    label: &str,
    min: f64,
    max: f64,
    initial: f64,
    unit: &'static str,
) -> (gtk4::Box, gtk4::Scale, gtk4::Label) {
    let row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let lbl = gtk4::Label::new(Some(label));
    lbl.add_css_class("heading");
    lbl.set_xalign(0.0);
    lbl.set_hexpand(true);
    let val_lbl = gtk4::Label::new(Some(&format!("{initial:.0}{unit}")));
    val_lbl.add_css_class("caption");
    val_lbl.add_css_class("openscreen-muted");
    hdr.append(&lbl);
    hdr.append(&val_lbl);

    let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, min, max, 1.0);
    scale.set_value(initial);
    disable_scale_scroll(&scale);
    {
        let vl = val_lbl.clone();
        scale.connect_value_changed(move |s| {
            vl.set_text(&format!("{:.0}{unit}", s.value()));
        });
    }
    row.append(&hdr);
    row.append(&scale);
    (row, scale, lbl)
}

type ShowColor = Rc<dyn Fn(Option<&str>)>;

/// A "Custom color" row: its label, a button that opens the colour picker, and a hex field.
struct CustomColorRow {
    row: gtk4::Box,
    /// Show another colour (`None` for no colour) without picking it.
    show: ShowColor,
}

fn build_custom_color_row(
    cat: &LocaleCatalog,
    active: Option<&str>,
    on_pick: Rc<dyn Fn(String)>,
) -> CustomColorRow {
    let name = cat.t_or("settings.background.customColor", "Custom color");
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let label = gtk4::Label::new(Some(&name));
    label.set_hexpand(true);
    label.set_xalign(0.0);
    let dialog = gtk4::ColorDialog::new();
    dialog.set_with_alpha(false);
    let button = gtk4::ColorDialogButton::new(Some(dialog));
    set_color_btn_tooltip(&button, &name);
    let entry = gtk4::Entry::new();
    entry.set_width_chars(8);
    entry.set_max_width_chars(8);
    entry.set_placeholder_text(Some("#rrggbb"));

    let showing = Rc::new(Cell::new(false));
    let show: ShowColor = {
        let (button, entry, showing) = (button.clone(), entry.clone(), Rc::clone(&showing));
        Rc::new(move |hex| {
            showing.set(true);
            button.set_rgba(&hex.map_or(gtk4::gdk::RGBA::TRANSPARENT, hex_to_rgba));
            entry.set_text(hex.unwrap_or_default());
            showing.set(false);
        })
    };
    show(active);
    {
        let (show, on_pick) = (Rc::clone(&show), Rc::clone(&on_pick));
        button.connect_rgba_notify(move |b| {
            if !showing.get() {
                let hex = rgba_to_hex(b.rgba());
                show(Some(&hex));
                on_pick(hex);
            }
        });
    }
    {
        let show = Rc::clone(&show);
        entry.connect_activate(move |e| {
            if let Some(hex) = normalize_hex_color(&e.text()) {
                show(Some(&hex));
                on_pick(hex);
            }
        });
    }
    row.append(&label);
    row.append(&button);
    row.append(&entry);
    CustomColorRow { row, show }
}

/// The preset swatches of an annotation colour, and any other colour under them.
fn build_annotation_color_controls(
    cat: &LocaleCatalog,
    active: &str,
    on_pick: Rc<dyn Fn(String)>,
) -> gtk4::Box {
    let column = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let presets: Rc<RefCell<Option<gtk4::Box>>> = Rc::default();
    let custom = build_custom_color_row(cat, style_math::opaque_hex(active).as_deref(), {
        let presets = Rc::clone(&presets);
        let on_pick = Rc::clone(&on_pick);
        Rc::new(move |hex: String| {
            let mut swatch = presets.borrow().as_ref().and_then(|row| row.first_child());
            while let Some(s) = swatch {
                s.remove_css_class("openscreen-swatch-active");
                swatch = s.next_sibling();
            }
            on_pick(hex);
        })
    });
    let swatches = build_color_swatch_row(ANNOTATION_COLORS, active, {
        let show = Rc::clone(&custom.show);
        Rc::new(move |hex: String| {
            show(Some(&hex));
            on_pick(hex);
        })
    });
    column.append(&swatches);
    column.append(&custom.row);
    *presets.borrow_mut() = Some(swatches);
    column
}

fn build_color_swatch_row(
    colors: &[&'static str],
    active: &str,
    on_pick: Rc<dyn Fn(String)>,
) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
    let buttons: Rc<RefCell<Vec<(&'static str, gtk4::Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for &hex in colors {
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-swatch");
        btn.set_tooltip_text(Some(hex));
        if hex.eq_ignore_ascii_case(active) {
            btn.add_css_class("openscreen-swatch-active");
        }
        btn.set_size_request(22, 22);
        btn.set_hexpand(true);
        let area = gtk4::DrawingArea::new();
        area.set_content_width(18);
        area.set_content_height(18);
        let rgb = parse_hex_rgb(hex).unwrap_or((1.0, 1.0, 1.0));
        area.set_draw_func(move |_, cr, w, h| {
            cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
            cr.rectangle(0.0, 0.0, w as f64, h as f64);
            let _ = cr.fill();
        });
        btn.set_child(Some(&area));
        let cb = Rc::clone(&on_pick);
        let btns_ref = Rc::clone(&buttons);
        btn.connect_clicked(move |_| {
            for &(h, ref b) in btns_ref.borrow().iter() {
                if h == hex {
                    b.add_css_class("openscreen-swatch-active");
                } else {
                    b.remove_css_class("openscreen-swatch-active");
                }
            }
            cb(hex.to_string());
        });
        buttons.borrow_mut().push((hex, btn.clone()));
        row.append(&btn);
    }
    row
}

fn build_effects_page(
    cat: &LocaleCatalog,
    reg: &LocaleRegistry,
    session: EditSession,
) -> (gtk4::Box, EffectsControls) {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.append(&make_facet_header(
        VectorIcon::SlidersHorizontal,
        "settings.effects.title",
        "Composition",
        cat,
        reg,
    ));
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let bg_lbl = gtk4::Label::new(Some(&cat.t_or("settings.background.title", "Background")));
    bg_lbl.add_css_class("heading");
    bg_lbl.set_xalign(0.0);
    reg.bind_label(&bg_lbl, "settings.background.title", "Background");
    page.append(&bg_lbl);

    // Background mode tabs: Image | Gradient | Color wired to a real `gtk4::Stack`!
    let bg_tabs = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    bg_tabs.add_css_class("openscreen-mode-pill");
    let tab_img = gtk4::ToggleButton::with_label(&cat.t_or("settings.background.image", "Image"));
    let tab_grad =
        gtk4::ToggleButton::with_label(&cat.t_or("settings.background.gradient", "Gradient"));
    let tab_col = gtk4::ToggleButton::with_label(&cat.t_or("settings.background.color", "Color"));
    reg.bind_toggle(&tab_img, "settings.background.image", "Image");
    reg.bind_toggle(&tab_grad, "settings.background.gradient", "Gradient");
    reg.bind_toggle(&tab_col, "settings.background.color", "Color");
    tab_grad.set_group(Some(&tab_img));
    tab_col.set_group(Some(&tab_img));
    tab_img.set_active(true);
    tab_img.set_hexpand(true);
    tab_grad.set_hexpand(true);
    tab_col.set_hexpand(true);
    bg_tabs.append(&tab_img);
    bg_tabs.append(&tab_grad);
    bg_tabs.append(&tab_col);
    page.append(&bg_tabs);

    let bg_stack = gtk4::Stack::new();
    bg_stack.set_vhomogeneous(false);
    bg_stack.set_hhomogeneous(false);

    // --- Tab 1: Image wallpaper grid ---
    let swatch_grid = gtk4::Grid::new();
    swatch_grid.set_row_spacing(4);
    swatch_grid.set_column_spacing(4);
    swatch_grid.set_column_homogeneous(true);
    swatch_grid.set_hexpand(true);
    swatch_grid.set_width_request(248);

    let upload_tile = gtk4::Button::new();
    upload_tile.add_css_class("openscreen-wallpaper-thumb");
    upload_tile.set_size_request(30, 20);
    upload_tile.set_tooltip_text(Some(
        &cat.t_or("settings.background.uploadCustom", "Upload image"),
    ));
    reg.bind_tooltip(
        &upload_tile,
        "settings.background.uploadCustom",
        "Upload image",
    );
    upload_tile.set_child(Some(&lucide_image(
        VectorIcon::ImagePlus,
        13,
        "#8b95a3",
        "insert-image-symbolic",
    )));
    {
        let sess = session.clone();
        upload_tile.connect_clicked(move |btn| {
            let filter = gtk4::FileFilter::new();
            filter.set_name(Some("Images (JPG, PNG, WebP)"));
            filter.add_mime_type("image/*");
            let dlg = gtk4::FileDialog::builder()
                .title("Upload custom background image")
                .default_filter(&filter)
                .build();
            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            let sess_c = sess.clone();
            dlg.open(parent.as_ref(), gtk4::gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        let p = path.to_string_lossy().to_string();
                        sess_c.commit("Custom wallpaper", |d| {
                            remove_legacy_editor_field(d, "wallpaperGradient");
                            set_legacy_editor_field(d, "wallpaper", serde_json::json!(p));
                            true
                        });
                    }
                }
            });
        });
    }
    swatch_grid.attach(&upload_tile, 0, 0, 1, 1);

    let active_wp = session
        .doc
        .borrow()
        .legacy_editor
        .as_ref()
        .and_then(|v| v.get("wallpaper"))
        .and_then(|v| v.as_str())
        .unwrap_or(openscreen_core::scene::DEFAULT_WALLPAPER)
        .to_string();

    let mut wallpaper_buttons = Vec::new();
    let wp_btns_rc: Rc<RefCell<Vec<(String, gtk4::Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for (slot, &idx) in WALLPAPER_ORDER.iter().enumerate() {
        let wp_spec = format!("/wallpapers/wallpaper{idx}.jpg");
        let thumb_spec = format!("/wallpapers/thumbs/wallpaper{idx}.jpg");
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-wallpaper-thumb");
        btn.set_tooltip_text(Some(&format!("Wallpaper {idx}")));
        if active_wp == wp_spec {
            btn.add_css_class("openscreen-wallpaper-thumb-active");
        }
        btn.set_size_request(30, 20);
        if let Some(p) =
            resolve_wallpaper_path(&thumb_spec).or_else(|| resolve_wallpaper_path(&wp_spec))
        {
            let pic = gtk4::Picture::for_filename(&p);
            pic.set_content_fit(gtk4::ContentFit::Cover);
            pic.set_can_shrink(true);
            pic.set_size_request(28, 19);
            btn.set_child(Some(&pic));
        }
        let sess = session.clone();
        let spec_owned = wp_spec.clone();
        let all_ref = Rc::clone(&wp_btns_rc);
        btn.connect_clicked(move |_| {
            for (sp, b) in all_ref.borrow().iter() {
                if *sp == spec_owned {
                    b.add_css_class("openscreen-wallpaper-thumb-active");
                } else {
                    b.remove_css_class("openscreen-wallpaper-thumb-active");
                }
            }
            sess.commit("Change wallpaper", |d| {
                remove_legacy_editor_field(d, "wallpaperGradient");
                set_legacy_editor_field(d, "wallpaper", serde_json::json!(spec_owned));
                true
            });
        });
        let pos = slot + 1;
        let col = (pos % 8) as i32;
        let row = (pos / 8) as i32;
        swatch_grid.attach(&btn, col, row, 1, 1);
        wp_btns_rc.borrow_mut().push((wp_spec.clone(), btn.clone()));
        wallpaper_buttons.push((wp_spec, btn));
    }
    bg_stack.add_named(&swatch_grid, Some("image"));

    // --- Tab 2: Gradient presets + custom gradient pickers ---
    let grad_page = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    let grad_grid = gtk4::Grid::new();
    grad_grid.set_row_spacing(6);
    grad_grid.set_column_spacing(6);
    grad_grid.set_column_homogeneous(true);
    let mut gradient_buttons = Vec::new();
    let grad_btns_rc: Rc<RefCell<Vec<(String, gtk4::Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for (idx, &spec) in GRADIENT_PRESETS.iter().enumerate() {
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-swatch");
        btn.set_tooltip_text(Some(&format!("Gradient {}", idx + 1)));
        if active_wp == spec {
            btn.add_css_class("openscreen-swatch-active");
        }
        let area = gtk4::DrawingArea::new();
        area.set_content_width(58);
        area.set_content_height(28);
        let parsed = parse_linear_gradient_spec(spec, None)
            .unwrap_or((135.0, vec![(0.06, 0.72, 0.5), (0.23, 0.51, 0.96)]));
        area.set_draw_func(move |_, cr, w, h| {
            paint_linear_gradient(cr, 0.0, 0.0, w as f64, h as f64, parsed.0, &parsed.1);
        });
        btn.set_child(Some(&area));
        let sess = session.clone();
        let all_ref = Rc::clone(&grad_btns_rc);
        btn.connect_clicked(move |_| {
            for (sp, b) in all_ref.borrow().iter() {
                if sp == spec {
                    b.add_css_class("openscreen-swatch-active");
                } else {
                    b.remove_css_class("openscreen-swatch-active");
                }
            }
            sess.commit("Change gradient", |d| {
                remove_legacy_editor_field(d, "wallpaperGradient");
                set_legacy_editor_field(d, "wallpaper", serde_json::json!(spec));
                true
            });
        });
        grad_grid.attach(&btn, (idx % 4) as i32, (idx / 4) as i32, 1, 1);
        grad_btns_rc
            .borrow_mut()
            .push((spec.to_string(), btn.clone()));
        gradient_buttons.push((spec.to_string(), btn));
    }
    grad_page.append(&grad_grid);

    let initial_le = session.doc.borrow().legacy_editor.clone();
    let initial_kind = classify_wallpaper_kind(
        &active_wp,
        initial_le.as_ref().and_then(|v| v.as_object()),
    );
    let shown_wp_kind = Cell::new(initial_kind);

    let custom_grad_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.background.customGradient", "Custom gradient"),
    ));
    custom_grad_lbl.add_css_class("caption");
    custom_grad_lbl.add_css_class("openscreen-muted");
    custom_grad_lbl.set_xalign(0.0);
    reg.bind_label(
        &custom_grad_lbl,
        "settings.background.customGradient",
        "Custom gradient",
    );
    grad_page.append(&custom_grad_lbl);

    // One-color harmonious gradient builder (exact v2.5 `oneColorGradient`)
    let init_seed = gradient_seed_color(&active_wp)
        .unwrap_or_else(|| GRADIENT_SEED_FALLBACK.to_string());
    let grad_seed_hex = Rc::new(RefCell::new(init_seed.clone()));
    let seed_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let seed_dialog = gtk4::ColorDialog::new();
    seed_dialog.set_with_alpha(false);
    let grad_seed_btn = gtk4::ColorDialogButton::new(Some(seed_dialog));
    grad_seed_btn.set_rgba(&hex_to_rgba(&init_seed));
    set_color_btn_tooltip(&grad_seed_btn, "Pick gradient seed color");
    let grad_seed_entry = gtk4::Entry::new();
    grad_seed_entry.set_text(&init_seed);
    grad_seed_entry.set_width_chars(8);
    grad_seed_entry.set_hexpand(true);
    let grad_seed_preview = gtk4::DrawingArea::new();
    grad_seed_preview.set_content_width(40);
    grad_seed_preview.set_content_height(24);
    {
        let sh = Rc::clone(&grad_seed_hex);
        grad_seed_preview.set_draw_func(move |_, cr, w, h| {
            let css = one_color_gradient(&sh.borrow());
            let parsed = parse_linear_gradient_spec(&css, None)
                .unwrap_or((135.0, vec![(0.23, 0.51, 0.96), (0.38, 0.32, 0.88)]));
            paint_linear_gradient(cr, 0.0, 0.0, w as f64, h as f64, parsed.0, &parsed.1);
        });
    }
    let grad_seed_apply_cb = {
        let sess = session.clone();
        let sh = Rc::clone(&grad_seed_hex);
        let se = grad_seed_entry.clone();
        let sb = grad_seed_btn.clone();
        let sp = grad_seed_preview.clone();
        Rc::new(move |norm: String| {
            *sh.borrow_mut() = norm.clone();
            if se.text() != norm {
                se.set_text(&norm);
            }
            let rgba = hex_to_rgba(&norm);
            if rgba_to_hex(sb.rgba()) != norm {
                sb.set_rgba(&rgba);
            }
            sp.queue_draw();
            let css = one_color_gradient(&norm);
            sess.commit("One-color gradient", |d| {
                remove_legacy_editor_field(d, "wallpaperGradient");
                set_legacy_editor_field(d, "wallpaper", serde_json::json!(css));
                true
            });
        })
    };
    {
        let cb = Rc::clone(&grad_seed_apply_cb);
        let sess = session.clone();
        grad_seed_btn.connect_rgba_notify(move |b| {
            if sess.syncing.get() {
                return;
            }
            cb(rgba_to_hex(b.rgba()));
        });
        let cb2 = Rc::clone(&grad_seed_apply_cb);
        let se2 = grad_seed_entry.clone();
        grad_seed_entry.connect_activate(move |_| {
            if let Some(norm) = normalize_hex_color(&se2.text()) {
                cb2(norm);
            }
        });
    }
    seed_row.append(&grad_seed_btn);
    seed_row.append(&grad_seed_entry);
    seed_row.append(&grad_seed_preview);
    grad_page.append(&seed_row);

    // 2-stop custom gradient builder (with native ColorDialog buttons + angle spin)
    let (init_angle, init_s1, init_s2) = extract_gradient_stops_and_angle(&active_wp)
        .unwrap_or((135.0, "#10b981".to_string(), "#3b82f6".to_string()));
    let cg_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let c1_dlg = gtk4::ColorDialog::new();
    c1_dlg.set_with_alpha(false);
    let grad_c1_btn = gtk4::ColorDialogButton::new(Some(c1_dlg));
    grad_c1_btn.set_rgba(&hex_to_rgba(&init_s1));
    set_color_btn_tooltip(&grad_c1_btn, "Pick start gradient color");
    let grad_c1_entry = gtk4::Entry::new();
    grad_c1_entry.set_text(&init_s1);
    grad_c1_entry.set_width_chars(7);
    let c2_dlg = gtk4::ColorDialog::new();
    c2_dlg.set_with_alpha(false);
    let grad_c2_btn = gtk4::ColorDialogButton::new(Some(c2_dlg));
    grad_c2_btn.set_rgba(&hex_to_rgba(&init_s2));
    set_color_btn_tooltip(&grad_c2_btn, "Pick end gradient color");
    let grad_c2_entry = gtk4::Entry::new();
    grad_c2_entry.set_text(&init_s2);
    grad_c2_entry.set_width_chars(7);
    let grad_angle_spin = gtk4::SpinButton::with_range(0.0, 360.0, 5.0);
    grad_angle_spin.set_value(init_angle);
    grad_angle_spin.set_width_chars(3);
    grad_angle_spin.set_tooltip_text(Some("Angle (°)"));
    let g_apply = gtk4::Button::with_label(&cat.t_or("editor.editClipDialog.apply", "Apply"));
    g_apply.add_css_class("openscreen-seg-btn");
    reg.bind_button(&g_apply, "editor.editClipDialog.apply", "Apply");
    {
        let sess = session.clone();
        let e1 = grad_c1_entry.clone();
        let e2 = grad_c2_entry.clone();
        let ang = grad_angle_spin.clone();
        let b1 = grad_c1_btn.clone();
        let b2 = grad_c2_btn.clone();
        let apply_custom_grad = Rc::new(move || {
            let s1 = normalize_hex_color(&e1.text());
            let s2 = normalize_hex_color(&e2.text());
            if let (Some(n1), Some(n2)) = (s1, s2) {
                let deg = ang.value().clamp(0.0, 360.0).round();
                let css = format!("linear-gradient({deg:.0}deg, {n1}, {n2})");
                sess.commit("Custom gradient", |d| {
                    remove_legacy_editor_field(d, "wallpaperGradient");
                    set_legacy_editor_field(d, "wallpaper", serde_json::json!(css));
                    true
                });
            }
        });
        let ag1 = Rc::clone(&apply_custom_grad);
        g_apply.connect_clicked(move |_| ag1());
        let sess1 = session.clone();
        let e1_n = grad_c1_entry.clone();
        let ag2 = Rc::clone(&apply_custom_grad);
        b1.connect_rgba_notify(move |b| {
            if sess1.syncing.get() {
                return;
            }
            e1_n.set_text(&rgba_to_hex(b.rgba()));
            ag2();
        });
        let sess2 = session.clone();
        let e2_n = grad_c2_entry.clone();
        let ag3 = Rc::clone(&apply_custom_grad);
        b2.connect_rgba_notify(move |b| {
            if sess2.syncing.get() {
                return;
            }
            e2_n.set_text(&rgba_to_hex(b.rgba()));
            ag3();
        });
        let sess3 = session.clone();
        let ag4 = Rc::clone(&apply_custom_grad);
        grad_angle_spin.connect_value_changed(move |_| {
            if sess3.syncing.get() {
                return;
            }
            ag4();
        });
    }
    cg_row.append(&grad_c1_btn);
    cg_row.append(&grad_c1_entry);
    cg_row.append(&grad_c2_btn);
    cg_row.append(&grad_c2_entry);
    cg_row.append(&grad_angle_spin);
    grad_page.append(&cg_row);
    grad_page.append(&g_apply);
    bg_stack.add_named(&grad_page, Some("gradient"));

    // --- Tab 3: Solid Color swatches + native ColorDialog + custom hex entry ---
    let col_page = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    let col_grid = gtk4::Grid::new();
    col_grid.set_row_spacing(4);
    col_grid.set_column_spacing(4);
    col_grid.set_column_homogeneous(true);
    let mut color_buttons = Vec::new();
    let col_btns_rc: Rc<RefCell<Vec<(String, gtk4::Button)>>> = Rc::new(RefCell::new(Vec::new()));
    let custom_col_entry = gtk4::Entry::new();
    custom_col_entry.set_width_chars(8);
    custom_col_entry.set_placeholder_text(Some("#0f172a"));
    let init_col = if active_wp.starts_with('#') {
        normalize_hex_color(&active_wp).unwrap_or_else(|| "#0f172a".to_string())
    } else {
        "#0f172a".to_string()
    };
    custom_col_entry.set_text(&init_col);
    let col_dlg = gtk4::ColorDialog::new();
    col_dlg.set_with_alpha(false);
    let color_dialog_btn = gtk4::ColorDialogButton::new(Some(col_dlg));
    color_dialog_btn.set_rgba(&hex_to_rgba(&init_col));
    set_color_btn_tooltip(&color_dialog_btn, "Pick custom background color");
    for (idx, &hex) in SOLID_COLOR_PRESETS.iter().enumerate() {
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-swatch");
        btn.set_tooltip_text(Some(hex));
        if active_wp.eq_ignore_ascii_case(hex) {
            btn.add_css_class("openscreen-swatch-active");
        }
        let area = gtk4::DrawingArea::new();
        area.set_content_width(26);
        area.set_content_height(22);
        let rgb = parse_hex_rgb(hex).unwrap_or((0.1, 0.1, 0.1));
        area.set_draw_func(move |_, cr, w, h| {
            cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
            cr.rectangle(0.0, 0.0, w as f64, h as f64);
            let _ = cr.fill();
        });
        btn.set_child(Some(&area));
        let sess = session.clone();
        let all_ref = Rc::clone(&col_btns_rc);
        let ce = custom_col_entry.clone();
        let cdb = color_dialog_btn.clone();
        btn.connect_clicked(move |_| {
            ce.set_text(hex);
            cdb.set_rgba(&hex_to_rgba(hex));
            for (h, b) in all_ref.borrow().iter() {
                if h.eq_ignore_ascii_case(hex) {
                    b.add_css_class("openscreen-swatch-active");
                } else {
                    b.remove_css_class("openscreen-swatch-active");
                }
            }
            sess.commit("Change background color", |d| {
                remove_legacy_editor_field(d, "wallpaperGradient");
                set_legacy_editor_field(d, "wallpaper", serde_json::json!(hex));
                true
            });
        });
        col_grid.attach(&btn, (idx % 4) as i32, (idx / 4) as i32, 1, 1);
        col_btns_rc
            .borrow_mut()
            .push((hex.to_string(), btn.clone()));
        color_buttons.push((hex.to_string(), btn));
    }
    col_page.append(&col_grid);

    let cc_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    custom_col_entry.set_hexpand(true);
    let cc_apply = gtk4::Button::with_label(&cat.t_or("editor.editClipDialog.apply", "Apply"));
    cc_apply.add_css_class("openscreen-seg-btn");
    reg.bind_button(&cc_apply, "editor.editClipDialog.apply", "Apply");
    {
        let sess = session.clone();
        let ce = custom_col_entry.clone();
        let cdb = color_dialog_btn.clone();
        let apply_hex = Rc::new(move || {
            if let Some(norm) = normalize_hex_color(&ce.text()) {
                ce.set_text(&norm);
                cdb.set_rgba(&hex_to_rgba(&norm));
                sess.commit("Custom background color", |d| {
                    remove_legacy_editor_field(d, "wallpaperGradient");
                    set_legacy_editor_field(d, "wallpaper", serde_json::json!(norm));
                    true
                });
            }
        });
        let a1 = Rc::clone(&apply_hex);
        cc_apply.connect_clicked(move |_| a1());
        let a2 = Rc::clone(&apply_hex);
        custom_col_entry.connect_activate(move |_| a2());
        let sess_d = session.clone();
        let ce_d = custom_col_entry.clone();
        color_dialog_btn.connect_rgba_notify(move |b| {
            if sess_d.syncing.get() {
                return;
            }
            let norm = rgba_to_hex(b.rgba());
            ce_d.set_text(&norm);
            sess_d.commit("Custom background color", |d| {
                remove_legacy_editor_field(d, "wallpaperGradient");
                set_legacy_editor_field(d, "wallpaper", serde_json::json!(norm));
                true
            });
        });
    }
    cc_row.append(&color_dialog_btn);
    cc_row.append(&custom_col_entry);
    cc_row.append(&cc_apply);
    col_page.append(&cc_row);
    bg_stack.add_named(&col_page, Some("color"));
    let init_stack_name = match initial_kind {
        WallpaperTabKind::Color => "color",
        WallpaperTabKind::Gradient => "gradient",
        WallpaperTabKind::Image => "image",
    };
    bg_stack.set_visible_child_name(init_stack_name);
    page.append(&bg_stack);

    // Animation + Blur background wrapper — HIDDEN on Solid Color tab!
    let bg_motion_blur_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);

    let anim_lbl = gtk4::Label::new(Some(&cat.t_or("settings.background.motion", "Animation")));
    anim_lbl.add_css_class("heading");
    anim_lbl.set_xalign(0.0);
    reg.bind_label(&anim_lbl, "settings.background.motion", "Animation");
    bg_motion_blur_box.append(&anim_lbl);

    let anim_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let mut first_anim: Option<gtk4::ToggleButton> = None;
    let mut anim_buttons = Vec::new();
    for (i, (key, fb, val)) in [
        ("settings.background.motionNone", "None", "none"),
        ("settings.background.motionDrift", "Drift", "drift"),
        ("settings.background.motionAurora", "Aurora", "aurora"),
        ("settings.background.motionWaves", "Waves", "waves"),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::with_label(&cat.t_or(key, fb));
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        reg.bind_toggle(&b, key, fb);
        if let Some(f) = &first_anim {
            b.set_group(Some(f));
        } else {
            first_anim = Some(b.clone());
        }
        if i == 0 {
            b.set_active(true);
        }
        let sess = session.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            sess.commit("Background animation", |d| {
                set_legacy_editor_field(d, "wallpaperMotion", serde_json::json!(val));
                true
            });
        });
        anim_row.append(&b);
        anim_buttons.push((val, b));
    }
    bg_motion_blur_box.append(&anim_row);

    let (blur_row, blur_scale) = make_labeled_scale_loc(
        "settings.effects.blurBg",
        "Blur background",
        cat,
        reg,
        0.0,
        100.0,
        0.0,
        "%",
    );
    {
        let sess = session.clone();
        blur_scale.connect_value_changed(move |s| {
            let norm = pct_to_unit_scalar(s.value());
            sess.commit_slider("Blur background", |d| {
                set_legacy_editor_field(d, "backgroundBlur", serde_json::json!(norm));
                true
            });
        });
    }
    bg_motion_blur_box.append(&blur_row);
    page.append(&bg_motion_blur_box);

    // Wire Image | Gradient | Color tabs to `bg_stack` WITHOUT mutating document wallpaper!
    {
        let st = bg_stack.clone();
        tab_img.connect_toggled(move |b| {
            if b.is_active() {
                st.set_visible_child_name("image");
            }
        });
    }
    {
        let st = bg_stack.clone();
        tab_grad.connect_toggled(move |b| {
            if b.is_active() {
                st.set_visible_child_name("gradient");
            }
        });
    }
    {
        let st = bg_stack.clone();
        tab_col.connect_toggled(move |b| {
            if b.is_active() {
                st.set_visible_child_name("color");
            }
        });
    }

    // Format (4×2 grid: Auto + 7 fixed presets matching v2.5) + dynamic Original row + Recording (Whole | Follow cursor)
    let fmt_hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let fmt_lbl = gtk4::Label::new(Some(&cat.t_or("settings.effects.format", "Format")));
    fmt_lbl.add_css_class("heading");
    fmt_lbl.set_xalign(0.0);
    fmt_lbl.set_hexpand(true);
    reg.bind_label(&fmt_lbl, "settings.effects.format", "Format");
    let fmt_auto_state_lbl = gtk4::Label::new(None);
    fmt_auto_state_lbl.add_css_class("caption");
    fmt_auto_state_lbl.add_css_class("openscreen-muted");
    fmt_auto_state_lbl.set_visible(false);
    fmt_hdr_row.append(&fmt_lbl);
    fmt_hdr_row.append(&fmt_auto_state_lbl);
    page.append(&fmt_hdr_row);

    let orig_fmt_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let orig_fmt_lbl = gtk4::Label::new(Some(&cat.t_or("settings.effects.formatOriginal", "Original")));
    orig_fmt_lbl.add_css_class("caption");
    orig_fmt_lbl.add_css_class("openscreen-muted");
    orig_fmt_lbl.set_xalign(0.0);
    reg.bind_label(&orig_fmt_lbl, "settings.effects.formatOriginal", "Original");
    let orig_fmt_grid = gtk4::Grid::new();
    orig_fmt_grid.set_row_spacing(4);
    orig_fmt_grid.set_column_spacing(4);
    orig_fmt_grid.set_column_homogeneous(true);
    orig_fmt_box.append(&orig_fmt_lbl);
    orig_fmt_box.append(&orig_fmt_grid);
    orig_fmt_box.set_visible(false);

    let recording_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let rec_lbl = gtk4::Label::new(Some(&cat.t_or("settings.effects.formatFill", "Recording")));
    rec_lbl.add_css_class("heading");
    rec_lbl.set_xalign(0.0);
    reg.bind_label(&rec_lbl, "settings.effects.formatFill", "Recording");
    recording_box.append(&rec_lbl);
    let rec_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let rec_whole =
        gtk4::ToggleButton::with_label(&cat.t_or("settings.effects.formatFillFit", "Whole"));
    rec_whole.add_css_class("openscreen-seg-btn");
    rec_whole.set_hexpand(true);
    rec_whole.set_active(true);
    reg.bind_toggle(&rec_whole, "settings.effects.formatFillFit", "Whole");
    let rec_follow = gtk4::ToggleButton::with_label(
        &cat.t_or("settings.effects.formatFillFollow", "Follow cursor"),
    );
    rec_follow.add_css_class("openscreen-seg-btn");
    rec_follow.set_hexpand(true);
    rec_follow.set_group(Some(&rec_whole));
    reg.bind_toggle(
        &rec_follow,
        "settings.effects.formatFillFollow",
        "Follow cursor",
    );
    for (btn, follow_val) in [(&rec_whole, false), (&rec_follow, true)] {
        let sess = session.clone();
        btn.connect_toggled(move |b| {
            if !b.is_active() {
                return;
            }
            sess.commit("Recording framing", |d| {
                set_legacy_editor_field(d, "formatFollowCursor", serde_json::json!(follow_val));
                true
            });
        });
    }
    rec_row.append(&rec_whole);
    rec_row.append(&rec_follow);
    recording_box.append(&rec_row);
    recording_box.set_visible(false);

    let fmt_grid = gtk4::Grid::new();
    fmt_grid.set_row_spacing(4);
    fmt_grid.set_column_spacing(4);
    fmt_grid.set_column_homogeneous(true);
    let mut first_fmt: Option<gtk4::ToggleButton> = None;
    let mut format_buttons = Vec::new();
    let mut fmt_items: Vec<(&'static str, Option<&'static str>, &'static str)> =
        vec![("auto", Some("settings.effects.formatAuto"), "Auto")];
    for &preset in ASPECT_RATIO_PRESETS {
        fmt_items.push((preset, None, preset));
    }
    for (idx, (val, key, fb)) in fmt_items.into_iter().enumerate() {
        let text = key
            .map(|k| cat.t_or(k, fb))
            .unwrap_or_else(|| fb.to_string());
        let b = gtk4::ToggleButton::with_label(&text);
        b.add_css_class("openscreen-seg-btn");
        if let Some(k) = key {
            reg.bind_toggle(&b, k, fb);
        }
        if let Some(f) = &first_fmt {
            b.set_group(Some(f));
        } else {
            first_fmt = Some(b.clone());
        }
        if idx == 0 {
            b.set_active(true);
        }
        let sess = session.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            sess.commit("Change format", |d| {
                apply_aspect_ratio_selection(d, val);
                true
            });
        });
        fmt_grid.attach(&b, (idx % 4) as i32, (idx / 4) as i32, 1, 1);
        format_buttons.push((val, b));
    }
    page.append(&fmt_grid);
    page.append(&orig_fmt_box);
    page.append(&recording_box);

    // Device Frame (`None` | `Window` | `Laptop` | `Phone` | `Screen`) + Light/Dark theme toggle
    let frame_lbl = gtk4::Label::new(Some(&cat.t_or("settings.effects.frame", "Frame")));
    frame_lbl.add_css_class("heading");
    frame_lbl.set_xalign(0.0);
    reg.bind_label(&frame_lbl, "settings.effects.frame", "Frame");
    page.append(&frame_lbl);

    let frame_theme_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let ft_lbl = gtk4::Label::new(Some(&cat.t_or("settings.effects.frameTheme", "Theme")));
    ft_lbl.add_css_class("caption");
    ft_lbl.add_css_class("openscreen-muted");
    ft_lbl.set_hexpand(true);
    ft_lbl.set_xalign(0.0);
    reg.bind_label(&ft_lbl, "settings.effects.frameTheme", "Theme");
    let frame_light =
        gtk4::ToggleButton::with_label(&cat.t_or("settings.effects.frameThemeLight", "Light"));
    frame_light.add_css_class("openscreen-seg-btn");
    reg.bind_toggle(&frame_light, "settings.effects.frameThemeLight", "Light");
    let frame_dark =
        gtk4::ToggleButton::with_label(&cat.t_or("settings.effects.frameThemeDark", "Dark"));
    frame_dark.add_css_class("openscreen-seg-btn");
    frame_dark.set_group(Some(&frame_light));
    frame_dark.set_active(true);
    reg.bind_toggle(&frame_dark, "settings.effects.frameThemeDark", "Dark");
    for (btn, th) in [(&frame_light, "light"), (&frame_dark, "dark")] {
        let sess = session.clone();
        btn.connect_toggled(move |b| {
            if !b.is_active() {
                return;
            }
            sess.commit("Frame theme", |d| {
                set_legacy_editor_field(d, "frameTheme", serde_json::json!(th));
                true
            });
        });
    }
    frame_theme_box.append(&ft_lbl);
    frame_theme_box.append(&frame_light);
    frame_theme_box.append(&frame_dark);
    frame_theme_box.set_visible(false);

    let frame_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let mut first_fr: Option<gtk4::ToggleButton> = None;
    let mut frame_buttons = Vec::new();
    for (i, (icon, val, tip_key, tip_fb)) in [
        (
            VectorIcon::SquareDashed,
            "none",
            "settings.effects.windowNone",
            "None",
        ),
        (
            VectorIcon::AppWindow,
            "window",
            "settings.effects.frameWindow",
            "Window",
        ),
        (
            VectorIcon::Laptop,
            "laptop",
            "settings.effects.frameLaptop",
            "Laptop",
        ),
        (
            VectorIcon::Smartphone,
            "phone",
            "settings.effects.framePhone",
            "Phone",
        ),
        (
            VectorIcon::Monitor,
            "monitor",
            "settings.effects.frameScreen",
            "Screen",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::new();
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        b.set_tooltip_text(Some(&cat.t_or(tip_key, tip_fb)));
        reg.bind_tooltip(&b, tip_key, tip_fb);
        b.set_child(Some(&lucide_image(
            icon,
            16,
            "#cbd5e1",
            "video-display-symbolic",
        )));
        if let Some(f) = &first_fr {
            b.set_group(Some(f));
        } else {
            first_fr = Some(b.clone());
        }
        if i == 0 {
            b.set_active(true);
        }
        let sess = session.clone();
        let ftb = frame_theme_box.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            ftb.set_visible(val != "none");
            sess.commit("Change frame", |d| {
                set_legacy_editor_field(d, "frame", serde_json::json!(val));
                true
            });
        });
        frame_row.append(&b);
        frame_buttons.push((val, b));
    }
    page.append(&frame_row);
    page.append(&frame_theme_box);

    // Shadow
    let shad_lbl = gtk4::Label::new(Some(&cat.t_or("settings.effects.shadow", "Shadow")));
    shad_lbl.add_css_class("heading");
    shad_lbl.set_xalign(0.0);
    reg.bind_label(&shad_lbl, "settings.effects.shadow", "Shadow");
    page.append(&shad_lbl);
    let shad_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let mut first_sh: Option<gtk4::ToggleButton> = None;
    let mut shadow_buttons = Vec::new();
    for (i, (key, fb, val)) in [
        ("settings.effects.shadowNone", "None", ShadowLevelKind::None.intensity()),
        ("settings.effects.shadowLight", "Light", ShadowLevelKind::Light.intensity()),
        ("settings.effects.shadowMedium", "Medium", ShadowLevelKind::Medium.intensity()),
        ("settings.effects.shadowStrong", "Strong", ShadowLevelKind::Strong.intensity()),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::with_label(&cat.t_or(key, fb));
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        reg.bind_toggle(&b, key, fb);
        if let Some(f) = &first_sh {
            b.set_group(Some(f));
        } else {
            first_sh = Some(b.clone());
        }
        if i == 2 {
            b.set_active(true);
        }
        let sess = session.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            sess.commit("Change shadow", |d| {
                set_legacy_editor_field(d, "shadowIntensity", serde_json::json!(val));
                true
            });
        });
        shad_row.append(&b);
        shadow_buttons.push((val, b));
    }
    page.append(&shad_row);

    let (pad_row, pad_scale) = make_labeled_scale_loc(
        "settings.effects.padding",
        "Padding",
        cat,
        reg,
        DEFAULT_STYLE_RANGES.screen_padding_pct_min as f64,
        DEFAULT_STYLE_RANGES.screen_padding_pct_max as f64,
        DEFAULT_STYLE_RANGES.screen_padding_pct_default as f64,
        "%",
    );
    {
        let sess = session.clone();
        pad_scale.connect_value_changed(move |s| {
            let v = s.value();
            sess.commit_slider("Change padding", |d| {
                set_legacy_editor_field(d, "padding", serde_json::json!(v));
                true
            });
        });
    }
    page.append(&pad_row);

    let (rad_row, rad_scale) = make_labeled_scale_loc(
        "settings.effects.roundness",
        "Roundness",
        cat,
        reg,
        DEFAULT_STYLE_RANGES.screen_roundness_px_min as f64,
        DEFAULT_STYLE_RANGES.screen_roundness_px_max as f64,
        DEFAULT_STYLE_RANGES.screen_roundness_px_default as f64,
        "px",
    );
    {
        let sess = session.clone();
        rad_scale.connect_value_changed(move |s| {
            let v = s.value();
            sess.commit_slider("Change roundness", |d| {
                set_legacy_editor_field(d, "borderRadius", serde_json::json!(v));
                true
            });
        });
    }
    page.append(&rad_row);

    let motion_hdr = gtk4::Label::new(Some(&cat.t_or("settings.effects.motion", "Motion")));
    motion_hdr.add_css_class("heading");
    motion_hdr.set_xalign(0.0);
    reg.bind_label(&motion_hdr, "settings.effects.motion", "Motion");
    page.append(&motion_hdr);

    let (mb_row, mb_scale) = make_labeled_scale_loc(
        "settings.effects.motionBlur",
        "Motion blur",
        cat,
        reg,
        0.0,
        100.0,
        0.0,
        "%",
    );
    {
        let sess = session.clone();
        mb_scale.connect_value_changed(move |s| {
            let norm = pct_to_unit_scalar(s.value());
            sess.commit_slider("Motion blur", |d| {
                set_legacy_editor_field(d, "motionBlurAmount", serde_json::json!(norm));
                true
            });
        });
    }
    page.append(&mb_row);

    // Color Grade (LUT) section (`fx.color_lut`, issue #1869)
    let lut_hdr = gtk4::Label::new(Some(
        &cat.t_or("settings.effects.colorGrade", "Color grade (LUT)"),
    ));
    lut_hdr.add_css_class("heading");
    lut_hdr.set_xalign(0.0);
    reg.bind_label(&lut_hdr, "settings.effects.colorGrade", "Color grade (LUT)");
    page.append(&lut_hdr);

    let lut_names: Vec<String> = openscreen_core::lut::BUILTIN_LUT_PRESETS
        .iter()
        .map(|s| cat.t_or(s.i18n_key, s.label))
        .collect();
    let lut_name_refs: Vec<&str> = lut_names.iter().map(String::as_str).collect();
    let lut_dropdown = gtk4::DropDown::from_strings(&lut_name_refs);
    lut_dropdown.set_widget_name("fx.color_lut");
    lut_dropdown.set_hexpand(true);
    let lut_error_lbl = gtk4::Label::new(None);
    lut_error_lbl.add_css_class("error");
    lut_error_lbl.set_xalign(0.0);
    lut_error_lbl.set_wrap(true);
    lut_error_lbl.set_visible(false);

    {
        let sess = session.clone();
        let err_lbl = lut_error_lbl.clone();
        lut_dropdown.connect_selected_notify(move |dd| {
            let idx = dd.selected() as usize;
            if let Some(spec) = openscreen_core::lut::BUILTIN_LUT_PRESETS.get(idx) {
                err_lbl.set_visible(false);
                let id = spec.id;
                sess.commit("Change color grade LUT", |d| {
                    d.color_lut = None;
                    set_legacy_editor_field(d, "lutPreset", serde_json::json!(id));
                    remove_legacy_editor_field(d, "lutCustomPath");
                    true
                });
            }
        });
    }
    page.append(&lut_dropdown);

    let lut_actions_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let lut_import_btn = gtk4::Button::with_label(
        &cat.t_or("settings.effects.lutImportCube", "Import .cube…"),
    );
    lut_import_btn.set_widget_name("fx.color_lut.import");
    lut_import_btn.set_hexpand(true);
    reg.bind_button(
        &lut_import_btn,
        "settings.effects.lutImportCube",
        "Import .cube…",
    );

    let lut_reset_btn =
        gtk4::Button::with_label(&cat.t_or("settings.effects.lutReset", "Reset"));
    lut_reset_btn.set_widget_name("fx.color_lut.reset");
    lut_reset_btn.set_visible(false);
    reg.bind_button(&lut_reset_btn, "settings.effects.lutReset", "Reset");

    {
        let sess = session.clone();
        let err_lbl = lut_error_lbl.clone();
        let invalid_msg = cat.t_or("settings.effects.lutInvalidFile", "Invalid .cube LUT file");
        lut_import_btn.connect_clicked(move |btn| {
            let filter = gtk4::FileFilter::new();
            filter.set_name(Some("3D LUT (*.cube)"));
            filter.add_suffix("cube");
            let dlg = gtk4::FileDialog::builder()
                .title("Import .cube LUT")
                .default_filter(&filter)
                .build();
            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            let sess_c = sess.clone();
            let err_c = err_lbl.clone();
            let inv_c = invalid_msg.clone();
            dlg.open(parent.as_ref(), gtk4::gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        match openscreen_core::lut::validate_cube_file(&path) {
                            Ok(_) => {
                                err_c.set_visible(false);
                                let p = path.to_string_lossy().to_string();
                                sess_c.commit("Import custom LUT", |d| {
                                    d.color_lut = None;
                                    set_legacy_editor_field(
                                        d,
                                        "lutPreset",
                                        serde_json::json!(openscreen_core::lut::LUT_PRESET_CUSTOM),
                                    );
                                    set_legacy_editor_field(
                                        d,
                                        "lutCustomPath",
                                        serde_json::json!(p),
                                    );
                                    true
                                });
                            }
                            Err(err) => {
                                err_c.set_text(&format!("{inv_c}: {err}"));
                                err_c.set_visible(true);
                            }
                        }
                    }
                }
            });
        });
    }
    {
        let sess = session.clone();
        let err_lbl = lut_error_lbl.clone();
        lut_reset_btn.connect_clicked(move |_| {
            err_lbl.set_visible(false);
            sess.commit("Reset color grade LUT", |d| {
                d.color_lut = None;
                set_legacy_editor_field(
                    d,
                    "lutPreset",
                    serde_json::json!(openscreen_core::lut::LUT_PRESET_NONE),
                );
                remove_legacy_editor_field(d, "lutCustomPath");
                set_legacy_editor_field(d, "lutIntensity", serde_json::json!(1.0));
                true
            });
        });
    }
    lut_actions_row.append(&lut_import_btn);
    lut_actions_row.append(&lut_reset_btn);
    page.append(&lut_actions_row);
    page.append(&lut_error_lbl);

    let (lut_intensity_row, lut_intensity_scale) = make_labeled_scale_loc(
        "settings.effects.lutIntensity",
        "Intensity",
        cat,
        reg,
        0.0,
        100.0,
        100.0,
        "%",
    );
    lut_intensity_row.set_widget_name("fx.color_lut.intensity");
    lut_intensity_row.set_visible(false);
    {
        let sess = session.clone();
        lut_intensity_scale.connect_value_changed(move |s| {
            let norm = pct_to_unit_scalar(s.value());
            sess.commit_slider("LUT intensity", |d| {
                let effective = openscreen_core::lut::read_color_lut_settings(
                    d.legacy_editor.as_ref().and_then(|v| v.as_object()),
                    d.color_lut.as_ref(),
                );
                d.color_lut = None;
                if let Some(lut) = effective {
                    set_legacy_editor_field(
                        d,
                        "lutPreset",
                        serde_json::json!(lut.canonical_preset_id()),
                    );
                    if let Some(cp) = lut.resolved_custom_path() {
                        set_legacy_editor_field(d, "lutCustomPath", serde_json::json!(cp));
                    } else {
                        remove_legacy_editor_field(d, "lutCustomPath");
                    }
                }
                set_legacy_editor_field(d, "lutIntensity", serde_json::json!(norm));
                true
            });
        });
    }
    page.append(&lut_intensity_row);

    (
        page,
        EffectsControls {
            tab_img,
            tab_grad,
            tab_col,
            bg_stack,
            shown_wp_kind,
            bg_motion_blur_box,
            wallpaper_buttons,
            gradient_buttons,
            grad_seed_btn,
            grad_seed_entry,
            grad_seed_hex,
            grad_seed_preview,
            grad_c1_btn,
            grad_c1_entry,
            grad_c2_btn,
            grad_c2_entry,
            grad_angle_spin,
            color_buttons,
            color_dialog_btn,
            custom_col_entry,
            anim_buttons,
            blur_scale,
            fmt_auto_state_lbl,
            format_buttons,
            orig_fmt_box,
            orig_fmt_grid,
            orig_fmt_buttons: RefCell::new(Vec::new()),
            orig_fmt_cache: RefCell::new(Vec::new()),
            recording_box,
            rec_whole,
            rec_follow,
            frame_buttons,
            frame_theme_box,
            frame_light,
            frame_dark,
            shadow_buttons,
            pad_scale,
            rad_scale,
            mb_scale,
            lut_dropdown,
            lut_custom_path_cache: RefCell::new(None),
            lut_reset_btn,
            lut_intensity_row,
            lut_intensity_scale,
        },
    )
}

fn rounded_rect_cairo(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - rad, y + rad, rad, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + w - rad, y + h - rad, rad, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(
        x + rad,
        y + h - rad,
        rad,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::PI,
    );
    cr.arc(
        x + rad,
        y + rad,
        rad,
        std::f64::consts::PI,
        3.0 * std::f64::consts::FRAC_PI_2,
    );
    cr.close_path();
}

/// Custom Cairo mini-layout pictograms matching v2.5 camera Preset buttons.
fn draw_camera_preset_pictogram(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    preset: &str,
    active: bool,
) {
    use crate::theme::{RgbaColorGtkExt, BRAND};
    let fw = 24.0_f64.min(w - 6.0);
    let fh = 15.0_f64.min(h - 6.0);
    let fx = (w - fw) * 0.5;
    let fy = (h - fh) * 0.5;
    let (sr, sg, sb, sa) = if active {
        BRAND.with_alpha(0.96).to_cairo_tuple()
    } else {
        (0.62, 0.68, 0.76, 0.82)
    };
    let (fr, fg, fb, fa) = if active {
        BRAND.with_alpha(0.92).to_cairo_tuple()
    } else {
        (0.24, 0.62, 0.49, 0.78)
    };

    cr.set_line_width(1.25);
    match preset {
        "picture-in-picture" | "pip-bottom-right" | "pip-bottom-left" | "pip-top-left"
        | "pip-top-right" => {
            rounded_rect_cairo(cr, fx, fy, fw, fh, 2.0);
            cr.set_source_rgba(sr, sg, sb, sa * 0.85);
            let _ = cr.stroke();
            cr.set_source_rgba(fr, fg, fb, fa);
            let (cx, cy) = match preset {
                "pip-bottom-left" => (fx + 4.8, fy + fh - 4.5),
                "pip-top-left" => (fx + 4.8, fy + 4.5),
                "pip-top-right" => (fx + fw - 4.8, fy + 4.5),
                _ => (fx + fw - 4.8, fy + fh - 4.5),
            };
            cr.arc(cx, cy, 2.3, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        }
        "dual-frame" => {
            rounded_rect_cairo(cr, fx, fy, fw, fh, 2.0);
            cr.set_source_rgba(sr, sg, sb, sa * 0.85);
            let _ = cr.stroke();
            let gap = 1.5;
            let right_w = fw * 0.42 - gap * 0.5;
            rounded_rect_cairo(
                cr,
                fx + fw - right_w - 1.5,
                fy + 1.5,
                right_w,
                fh - 3.0,
                1.2,
            );
            cr.set_source_rgba(fr, fg, fb, fa);
            let _ = cr.fill();
        }
        "vertical-stack" => {
            rounded_rect_cairo(cr, fx, fy, fw, fh, 2.0);
            cr.set_source_rgba(sr, sg, sb, sa * 0.85);
            let _ = cr.stroke();
            let bot_h = fh * 0.36;
            rounded_rect_cairo(
                cr,
                fx + 1.5,
                fy + fh - bot_h - 1.5,
                fw - 3.0,
                bot_h,
                1.2,
            );
            cr.set_source_rgba(fr, fg, fb, fa);
            let _ = cr.fill();
        }
        "camera-only" => {
            rounded_rect_cairo(cr, fx, fy, fw, fh, 2.0);
            cr.set_source_rgba(fr, fg, fb, fa);
            let _ = cr.fill();
        }
        _ => {
            // "no-webcam": empty muted screen frame
            rounded_rect_cairo(cr, fx, fy, fw, fh, 2.0);
            cr.set_source_rgba(sr, sg, sb, sa * 0.55);
            let _ = cr.stroke();
        }
    }
}

/// Custom Cairo mini-screen + webcam square pictogram matching v2.5's 8-position grid.
fn draw_camera_anchor_pictogram(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    anchor: &str,
    active: bool,
) {
    let fw = 22.0_f64.min(w - 8.0);
    let fh = 14.0_f64.min(h - 6.0);
    let fx = (w - fw) * 0.5;
    let fy = (h - fh) * 0.5;
    let fg = if active {
        (0.95, 0.98, 0.99, 0.98)
    } else {
        (0.76, 0.81, 0.88, 0.85)
    };

    rounded_rect_cairo(cr, fx, fy, fw, fh, 2.0);
    cr.set_source_rgba(fg.0, fg.1, fg.2, fg.3);
    cr.set_line_width(1.25);
    let _ = cr.stroke();

    let dw = 5.4;
    let dh = 4.2;
    let pad = 2.0;
    let dx = if anchor.contains("left") {
        fx + pad
    } else if anchor.contains("right") {
        fx + fw - dw - pad
    } else {
        fx + (fw - dw) * 0.5
    };
    let dy = if anchor.contains("top") {
        fy + pad
    } else if anchor.contains("bottom") {
        fy + fh - dh - pad
    } else {
        fy + (fh - dh) * 0.5
    };
    rounded_rect_cairo(cr, dx, dy, dw, dh, 0.8);
    if active {
        crate::theme::set_brand_source(cr, 0.96);
    } else {
        cr.set_source_rgba(fg.0, fg.1, fg.2, fg.3);
    }
    let _ = cr.fill();
}

/// Distinct pure-Cairo cursor style icon fallback when PNG sprites aren't staged locally.
fn draw_cursor_theme_preview(cr: &gtk4::cairo::Context, w: f64, h: f64, theme_id: &str) {
    let cx = w * 0.5 - 1.5;
    let cy = h * 0.5;
    let s = 1.05;
    let draw_arrow = |cr: &gtk4::cairo::Context, dx: f64, dy: f64| {
        cr.move_to(cx - 5.0 * s + dx, cy - 8.5 * s + dy);
        cr.line_to(cx - 5.0 * s + dx, cy + 7.0 * s + dy);
        cr.line_to(cx - 0.8 * s + dx, cy + 3.4 * s + dy);
        cr.line_to(cx + 2.0 * s + dx, cy + 8.5 * s + dy);
        cr.line_to(cx + 4.4 * s + dx, cy + 7.4 * s + dy);
        cr.line_to(cx + 1.6 * s + dx, cy + 2.4 * s + dy);
        cr.line_to(cx + 6.4 * s + dx, cy + 2.2 * s + dy);
        cr.close_path();
    };

    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    match theme_id {
        "studio-ink" => {
            draw_arrow(cr, 0.0, 0.0);
            cr.set_source_rgb(0.08, 0.10, 0.14);
            let _ = cr.fill_preserve();
            cr.set_source_rgb(0.96, 0.97, 0.99);
            cr.set_line_width(1.6);
            let _ = cr.stroke();
        }
        "prism-glow" => {
            let g = gtk4::cairo::LinearGradient::new(cx - 5.0, cy - 8.0, cx + 6.0, cy + 8.0);
            g.add_color_stop_rgb(0.0, 0.22, 0.74, 0.97);
            g.add_color_stop_rgb(0.5, 0.55, 0.36, 0.96);
            g.add_color_stop_rgb(1.0, 0.93, 0.28, 0.60);
            draw_arrow(cr, 0.0, 0.0);
            let _ = cr.set_source(&g);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.85);
            cr.set_line_width(1.1);
            let _ = cr.stroke();
        }
        "pop-coral" => {
            draw_arrow(cr, 0.0, 0.0);
            cr.set_source_rgb(0.98, 0.44, 0.38);
            let _ = cr.fill_preserve();
            cr.set_source_rgb(0.10, 0.12, 0.16);
            cr.set_line_width(1.4);
            let _ = cr.stroke();
        }
        "pixel-candy" => {
            // Chunky stepped pixel cursor
            cr.set_source_rgb(0.96, 0.45, 0.71);
            let px = 2.6;
            for (gx, gy, gw, gh) in [
                (-2.0, -3.5, 1.0, 6.0),
                (-1.0, -2.5, 1.0, 4.5),
                (0.0, -1.5, 1.0, 3.5),
                (1.0, -0.5, 1.0, 2.0),
                (2.0, 0.5, 1.0, 1.0),
                (0.0, 2.0, 1.0, 2.0),
            ] {
                cr.rectangle(cx + gx * px, cy + gy * px, gw * px, gh * px);
            }
            let _ = cr.fill();
            cr.set_source_rgb(1.0, 0.92, 0.45);
            cr.rectangle(cx - 1.0 * px, cy - 1.5 * px, px, px * 2.0);
            let _ = cr.fill();
        }
        "star-sprout" => {
            draw_arrow(cr, 0.0, 0.0);
            cr.set_source_rgb(0.20, 0.83, 0.60);
            let _ = cr.fill_preserve();
            cr.set_source_rgb(0.05, 0.24, 0.18);
            cr.set_line_width(1.2);
            let _ = cr.stroke();
            // Tiny golden sparkle dot
            cr.set_source_rgb(0.99, 0.82, 0.29);
            cr.arc(cx + 6.5, cy - 6.0, 2.1, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        }
        "glass-lens" => {
            draw_arrow(cr, 0.0, 0.0);
            cr.set_source_rgba(0.88, 0.95, 1.0, 0.34);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(0.86, 0.94, 1.0, 0.94);
            cr.set_line_width(1.4);
            let _ = cr.stroke();
        }
        "touch" => {
            // Frosted touchscreen fingertip disk matching `cursors/touch/disk.png` (#1417)
            let tx = w * 0.5;
            let ty = h * 0.5;
            let r = (w.min(h) * 0.34).max(5.0);
            cr.arc(tx, ty, r, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(0.95, 0.97, 1.0, 0.42);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.92);
            cr.set_line_width(1.6);
            let _ = cr.stroke();
        }
        _ => {
            // Classic white arrow with dark outline ("default")
            draw_arrow(cr, 0.0, 0.0);
            cr.set_source_rgb(0.97, 0.98, 1.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgb(0.08, 0.10, 0.14);
            cr.set_line_width(1.3);
            let _ = cr.stroke();
        }
    }
}

fn build_layout_page(
    cat: &LocaleCatalog,
    locale: Rc<RefCell<LocaleCatalog>>,
    reg: &LocaleRegistry,
    session: EditSession,
    latest_webcam: Rc<RefCell<Option<DecodedFrame>>>,
) -> (gtk4::Box, LayoutControls) {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.append(&make_facet_header(
        VectorIcon::Camera,
        "settings.layout.title",
        "Camera layout",
        cat,
        reg,
    ));
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // Notice shown when the active project has no webcam track (`cam_12`).
    let no_webcam_notice = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    no_webcam_notice.add_css_class("openscreen-card");
    no_webcam_notice.set_widget_name("no-webcam-notice");
    no_webcam_notice.append(&lucide_image(
        VectorIcon::CameraOff,
        14,
        "#828c99",
        "camera-disabled-symbolic",
    ));
    let no_webcam_lbl = gtk4::Label::new(Some(&cat.t_or(
        "settings.layout.noWebcamTrack",
        "No webcam track in this clip.",
    )));
    no_webcam_lbl.add_css_class("caption");
    no_webcam_lbl.add_css_class("openscreen-muted");
    no_webcam_lbl.set_xalign(0.0);
    no_webcam_lbl.set_wrap(true);
    reg.bind_label(
        &no_webcam_lbl,
        "settings.layout.noWebcamTrack",
        "No webcam track in this clip.",
    );
    no_webcam_notice.append(&no_webcam_lbl);
    no_webcam_notice.set_visible(!doc_has_camera_track(&session.doc.borrow()));
    page.append(&no_webcam_notice);

    let preset_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let p_l = gtk4::Label::new(Some(&cat.t_or("settings.layout.preset", "Preset")));
    p_l.add_css_class("heading");
    reg.bind_label(&p_l, "settings.layout.preset", "Preset");
    let init_preset = read_camera_preset(&session.doc.borrow());
    let init_tile_key = read_camera_tile_key(&session.doc.borrow());
    let preset_name_lbl = gtk4::Label::new(Some(&camera_preset_label(cat, &init_tile_key)));
    preset_name_lbl.add_css_class("openscreen-muted");
    preset_hdr.append(&p_l);
    preset_hdr.append(&preset_name_lbl);
    page.append(&preset_hdr);

    let ev_lbl = gtk4::Label::new(Some(
        &cat.t_or("timeline.layouts.wholeVideo", "Entire video"),
    ));
    ev_lbl.add_css_class("caption");
    ev_lbl.add_css_class("openscreen-muted");
    ev_lbl.set_xalign(0.0);
    reg.bind_label(&ev_lbl, "timeline.layouts.wholeVideo", "Entire video");
    page.append(&ev_lbl);

    let webcam_all_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let webcam_pip_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);

    // 8 first-class layout tiles (`lay.pip_positioned_presets`, 4×2 grid: 4 positioned PiP corners + 4 modes)
    let preset_grid = gtk4::Grid::new();
    preset_grid.set_widget_name("layout-pip-positioned-presets");
    preset_grid.set_column_homogeneous(true);
    preset_grid.set_row_homogeneous(true);
    preset_grid.set_column_spacing(4);
    preset_grid.set_row_spacing(4);
    let mut first_p: Option<gtk4::ToggleButton> = None;
    let mut preset_buttons = Vec::new();
    for (idx, tile) in openscreen_core::layout_regions::LAYOUT_TILES
        .iter()
        .enumerate()
    {
        let val = tile.as_str();
        let chosen = *tile;
        let b = gtk4::ToggleButton::new();
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        b.set_size_request(0, 32);
        b.set_tooltip_text(Some(&camera_preset_label(cat, val)));
        let pic = gtk4::DrawingArea::new();
        pic.set_content_width(28);
        pic.set_content_height(20);
        pic.set_halign(gtk4::Align::Center);
        pic.set_valign(gtk4::Align::Center);
        let btn_w = b.downgrade();
        pic.set_draw_func(move |_, cr, w, h| {
            let active = btn_w.upgrade().is_some_and(|tb| tb.is_active());
            draw_camera_preset_pictogram(cr, w as f64, h as f64, val, active);
        });
        b.set_child(Some(&pic));
        if let Some(f) = &first_p {
            b.set_group(Some(f));
        } else {
            first_p = Some(b.clone());
        }
        if val == init_tile_key {
            b.set_active(true);
        }
        let sess = session.clone();
        let lbl_ref = preset_name_lbl.clone();
        let loc_ref = Rc::clone(&locale);
        let pic_ref = pic.clone();
        let all_b = webcam_all_box.clone();
        let pip_b = webcam_pip_box.clone();
        b.connect_toggled(move |btn| {
            pic_ref.queue_draw();
            if !btn.is_active() {
                return;
            }
            lbl_ref.set_text(&camera_preset_label(&loc_ref.borrow(), val));
            all_b.set_visible(chosen.preset() != LayoutPreset::NoWebcam);
            pip_b.set_visible(chosen.preset() == LayoutPreset::PictureInPicture);
            sess.commit("Change camera layout", |d| {
                *d = openscreen_core::layout_regions::set_default_layout_with_anchor(
                    d,
                    chosen.preset(),
                    chosen.pip_anchor(),
                );
                true
            });
        });
        preset_grid.attach(&b, (idx % 4) as i32, (idx / 4) as i32, 1, 1);
        preset_buttons.push((val, b));
    }
    page.append(&preset_grid);
    webcam_all_box.set_visible(init_preset != "no-webcam");
    webcam_pip_box.set_visible(init_preset == "picture-in-picture");

    let ws_lbl = gtk4::Label::new(Some(&cat.t_or(
        "timeline.layouts.sharedSettings",
        "Webcam settings · entire video",
    )));
    ws_lbl.add_css_class("caption");
    ws_lbl.add_css_class("heading");
    ws_lbl.set_xalign(0.0);
    reg.bind_label(
        &ws_lbl,
        "timeline.layouts.sharedSettings",
        "Webcam settings · entire video",
    );
    webcam_all_box.append(&ws_lbl);

    let mirror_sw = gtk4::Switch::new();
    let mirror_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mirror_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.layout.mirrorWebcam", "Mirror webcam"),
    ));
    mirror_lbl.set_hexpand(true);
    mirror_lbl.set_xalign(0.0);
    reg.bind_label(&mirror_lbl, "settings.layout.mirrorWebcam", "Mirror webcam");
    mirror_row.append(&mirror_lbl);
    mirror_row.append(&mirror_sw);
    {
        let sess = session.clone();
        mirror_sw.connect_state_set(move |_, active| {
            sess.commit("Mirror webcam", |d| {
                set_legacy_editor_field(d, "webcamMirrored", serde_json::json!(active));
                true
            });
            gtk4::glib::Propagation::Proceed
        });
    }
    webcam_all_box.append(&mirror_row);

    let shrink_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let shrink_sw = gtk4::Switch::new();
    shrink_sw.set_active(true);
    let shrink_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let shrink_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.layout.reactiveWebcam", "Shrink on zoom"),
    ));
    shrink_lbl.set_hexpand(true);
    shrink_lbl.set_xalign(0.0);
    reg.bind_label(
        &shrink_lbl,
        "settings.layout.reactiveWebcam",
        "Shrink on zoom",
    );
    shrink_row.append(&shrink_lbl);
    shrink_row.append(&shrink_sw);
    {
        let sess = session.clone();
        shrink_sw.connect_state_set(move |_, active| {
            sess.commit("Shrink webcam on zoom", |d| {
                set_legacy_editor_field(d, "webcamReactiveZoom", serde_json::json!(active));
                true
            });
            gtk4::glib::Propagation::Proceed
        });
    }
    let shrink_hint_fb = if cat.locale.starts_with("fr") {
        "Valable uniquement pour le picture-in-picture"
    } else {
        "Applies to Picture-in-Picture only"
    };
    let shrink_hint = gtk4::Label::new(Some(
        &cat.t_or("settings.layout.reactiveWebcamHint", shrink_hint_fb),
    ));
    shrink_hint.add_css_class("caption");
    shrink_hint.add_css_class("dim-label");
    shrink_hint.set_xalign(0.0);
    shrink_hint.set_wrap(true);
    shrink_hint.set_margin_bottom(3);
    shrink_wrap.set_margin_bottom(2);
    shrink_wrap.append(&shrink_row);
    shrink_wrap.append(&shrink_hint);
    webcam_all_box.append(&shrink_wrap);

    let sh_lbl = gtk4::Label::new(Some(&cat.t_or("settings.effects.shadow", "Shadow")));
    sh_lbl.add_css_class("heading");
    sh_lbl.set_xalign(0.0);
    reg.bind_label(&sh_lbl, "settings.effects.shadow", "Shadow");
    webcam_pip_box.append(&sh_lbl);
    let sh_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let mut first_ws: Option<gtk4::ToggleButton> = None;
    let mut shadow_buttons = Vec::new();
    for (i, (key, fb, val)) in [
        ("settings.effects.shadowNone", "None", ShadowLevelKind::None.intensity()),
        ("settings.effects.shadowLight", "Light", ShadowLevelKind::Light.intensity()),
        ("settings.effects.shadowMedium", "Medium", ShadowLevelKind::Medium.intensity()),
        ("settings.effects.shadowStrong", "Strong", ShadowLevelKind::Strong.intensity()),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::with_label(&cat.t_or(key, fb));
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        reg.bind_toggle(&b, key, fb);
        if let Some(f) = &first_ws {
            b.set_group(Some(f));
        } else {
            first_ws = Some(b.clone());
        }
        if i == 2 {
            b.set_active(true);
        }
        let sess = session.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            sess.commit("Webcam shadow", |d| {
                set_legacy_editor_field(d, "webcamShadowIntensity", serde_json::json!(val));
                true
            });
        });
        sh_row.append(&b);
        shadow_buttons.push((val, b));
    }
    webcam_pip_box.append(&sh_row);

    // Camera shape: Square / Original + Roundness slider + 8-anchor Position pictogram grid
    let shape_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.layout.webcamShape", "Camera shape"),
    ));
    shape_lbl.add_css_class("heading");
    shape_lbl.set_xalign(0.0);
    reg.bind_label(&shape_lbl, "settings.layout.webcamShape", "Camera shape");
    webcam_pip_box.append(&shape_lbl);

    let shape_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let shape_square =
        gtk4::ToggleButton::with_label(&cat.t_or("settings.layout.shapes.square", "Square"));
    shape_square.add_css_class("openscreen-seg-btn");
    shape_square.set_hexpand(true);
    shape_square.set_active(true);
    reg.bind_toggle(&shape_square, "settings.layout.shapes.square", "Square");
    let shape_original =
        gtk4::ToggleButton::with_label(&cat.t_or("settings.layout.shapes.original", "Original"));
    shape_original.add_css_class("openscreen-seg-btn");
    shape_original.set_hexpand(true);
    shape_original.set_group(Some(&shape_square));
    reg.bind_toggle(
        &shape_original,
        "settings.layout.shapes.original",
        "Original",
    );
    for (btn, val) in [(&shape_square, "square"), (&shape_original, "rectangle")] {
        let sess = session.clone();
        btn.connect_toggled(move |b| {
            if !b.is_active() {
                return;
            }
            sess.commit("Camera shape", |d| {
                let le = d.legacy_editor.as_ref().and_then(|v| v.as_object());
                let old_shape = le
                    .and_then(|m| m.get("webcamMaskShape"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("square");
                let cur_round = le
                    .and_then(|m| m.get("webcamRoundness"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or_else(|| default_webcam_roundness_for_shape(old_shape));
                let next_round =
                    style_math::resolve_webcam_roundness_for_shape(old_shape, val, cur_round);
                set_legacy_editor_field(d, "webcamMaskShape", serde_json::json!(val));
                set_legacy_editor_field(d, "webcamRoundness", serde_json::json!(next_round));
                true
            });
        });
    }
    shape_row.append(&shape_square);
    shape_row.append(&shape_original);
    webcam_pip_box.append(&shape_row);

    let (round_row, roundness_scale) = make_labeled_scale_loc(
        "settings.effects.roundness",
        "Roundness",
        cat,
        reg,
        0.0,
        100.0,
        style_math::DEFAULT_WEBCAM_ROUNDNESS_SQUARE * 100.0,
        "%",
    );
    {
        let sess = session.clone();
        roundness_scale.connect_value_changed(move |s| {
            let norm = (s.value() / 100.0).clamp(0.0, 1.0);
            sess.commit_slider("Camera roundness", |d| {
                set_legacy_editor_field(d, "webcamRoundness", serde_json::json!(norm));
                true
            });
        });
    }
    webcam_pip_box.append(&round_row);

    let pos_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.layout.webcamPosition", "Position"),
    ));
    pos_lbl.add_css_class("heading");
    pos_lbl.set_xalign(0.0);
    reg.bind_label(&pos_lbl, "settings.layout.webcamPosition", "Position");
    webcam_pip_box.append(&pos_lbl);

    let anchor_grid = gtk4::Grid::new();
    anchor_grid.set_row_spacing(4);
    anchor_grid.set_column_spacing(4);
    anchor_grid.set_column_homogeneous(true);
    let mut first_anc: Option<gtk4::ToggleButton> = None;
    let mut anchor_buttons = Vec::new();
    for (col, row, val, tip_key, tip_fb) in [
        (0, 0, "top-left", "settings.layout.anchors.topLeft", "Top left"),
        (1, 0, "top", "settings.layout.anchors.top", "Top"),
        (2, 0, "top-right", "settings.layout.anchors.topRight", "Top right"),
        (0, 1, "left", "settings.layout.anchors.left", "Left"),
        (2, 1, "right", "settings.layout.anchors.right", "Right"),
        (0, 2, "bottom-left", "settings.layout.anchors.bottomLeft", "Bottom left"),
        (1, 2, "bottom", "settings.layout.anchors.bottom", "Bottom"),
        (2, 2, "bottom-right", "settings.layout.anchors.bottomRight", "Bottom right"),
    ] {
        let b = gtk4::ToggleButton::new();
        b.add_css_class("openscreen-seg-btn");
        b.set_size_request(0, 28);
        b.set_tooltip_text(Some(&cat.t_or(tip_key, tip_fb)));
        reg.bind_tooltip(&b, tip_key, tip_fb);
        let pic = gtk4::DrawingArea::new();
        pic.set_content_width(26);
        pic.set_content_height(18);
        pic.set_halign(gtk4::Align::Center);
        pic.set_valign(gtk4::Align::Center);
        let bw = b.downgrade();
        pic.set_draw_func(move |_, cr, w, h| {
            let active = bw.upgrade().is_some_and(|tb| tb.is_active());
            draw_camera_anchor_pictogram(cr, w as f64, h as f64, val, active);
        });
        b.set_child(Some(&pic));
        if let Some(f) = &first_anc {
            b.set_group(Some(f));
        } else {
            first_anc = Some(b.clone());
        }
        if val == "bottom-right" {
            b.set_active(true);
        }
        let sess = session.clone();
        let pic_ref = pic.clone();
        b.connect_toggled(move |btn| {
            pic_ref.queue_draw();
            if !btn.is_active() {
                return;
            }
            sess.commit("Camera position", |d| {
                set_legacy_editor_field(d, "webcamAnchor", serde_json::json!(val));
                true
            });
        });
        anchor_grid.attach(&b, col, row, 1, 1);
        anchor_buttons.push((val, b));
    }
    webcam_pip_box.append(&anchor_grid);

    let (size_row, size_scale) = make_labeled_scale_loc(
        "settings.layout.webcamSize",
        "Camera size",
        cat,
        reg,
        DEFAULT_STYLE_RANGES.cam_size_pct_min as f64,
        DEFAULT_STYLE_RANGES.cam_size_pct_max as f64,
        DEFAULT_STYLE_RANGES.cam_size_pct_default as f64,
        "%",
    );
    {
        let sess = session.clone();
        size_scale.connect_value_changed(move |s| {
            let val = s.value();
            sess.commit_slider("Camera size", |d| {
                set_legacy_editor_field(d, "webcamSizePreset", serde_json::json!(val));
                true
            });
        });
    }
    webcam_pip_box.append(&size_row);
    webcam_all_box.append(&webcam_pip_box);

    // Webcam ONNX AI Background mode selector (`Original` / `Cutout` / `Blur` / `Custom`)
    let bg_hdr = gtk4::Label::new(Some(
        &cat.t_or("settings.layout.webcamBackground", "Camera background"),
    ));
    bg_hdr.add_css_class("heading");
    bg_hdr.set_xalign(0.0);
    reg.bind_label(
        &bg_hdr,
        "settings.layout.webcamBackground",
        "Camera background",
    );
    webcam_all_box.append(&bg_hdr);

    let (
        init_bg_mode,
        init_keying,
        init_chroma_color,
        init_chroma_sim,
        init_bg_blur,
        init_bg_wp,
        init_crop,
    ) = {
        let d = session.doc.borrow();
        (
            read_webcam_bg_mode(&d),
            read_webcam_keying_method(&d),
            read_webcam_chroma_key_color(&d),
            read_webcam_chroma_key_similarity_pct(&d),
            read_webcam_blur_pct(&d),
            read_webcam_wallpaper(&d),
            read_webcam_crop(&d),
        )
    };

    let bg_blur_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let (bg_blur_row, bg_blur_scale) = make_labeled_scale_loc(
        "settings.layout.webcamBlurIntensity",
        "Blur intensity",
        cat,
        reg,
        0.0,
        100.0,
        init_bg_blur,
        "%",
    );
    {
        let sess = session.clone();
        bg_blur_scale.connect_value_changed(move |s| {
            let norm = (s.value() / 100.0).clamp(0.0, 1.0);
            sess.commit_slider("Camera background blur", |d| {
                set_legacy_editor_field(d, "webcamBlurIntensity", serde_json::json!(norm));
                true
            });
        });
    }
    bg_blur_box.append(&bg_blur_row);
    bg_blur_box.set_visible(init_bg_mode == "blur");

    let bg_custom_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    let bg_custom_tabs = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    bg_custom_tabs.add_css_class("openscreen-mode-pill");
    let bg_custom_tab_color =
        gtk4::ToggleButton::with_label(&cat.t_or("settings.background.color", "Color"));
    bg_custom_tab_color.set_hexpand(true);
    reg.bind_toggle(&bg_custom_tab_color, "settings.background.color", "Color");
    let bg_custom_tab_gradient =
        gtk4::ToggleButton::with_label(&cat.t_or("settings.background.gradient", "Gradient"));
    bg_custom_tab_gradient.set_hexpand(true);
    bg_custom_tab_gradient.set_group(Some(&bg_custom_tab_color));
    reg.bind_toggle(
        &bg_custom_tab_gradient,
        "settings.background.gradient",
        "Gradient",
    );
    let bg_custom_tab_image =
        gtk4::ToggleButton::with_label(&cat.t_or("settings.background.image", "Image"));
    bg_custom_tab_image.set_hexpand(true);
    bg_custom_tab_image.set_group(Some(&bg_custom_tab_color));
    reg.bind_toggle(&bg_custom_tab_image, "settings.background.image", "Image");
    bg_custom_tabs.append(&bg_custom_tab_color);
    bg_custom_tabs.append(&bg_custom_tab_gradient);
    bg_custom_tabs.append(&bg_custom_tab_image);
    bg_custom_box.append(&bg_custom_tabs);

    let bg_custom_stack = gtk4::Stack::new();
    bg_custom_stack.set_vhomogeneous(false);
    bg_custom_stack.set_hhomogeneous(false);

    // Custom Color sub-panel (preset swatches + live preview + hex picker entry)
    let bg_color_page = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let bg_color_grid = gtk4::Grid::new();
    bg_color_grid.set_row_spacing(4);
    bg_color_grid.set_column_spacing(4);
    bg_color_grid.set_column_homogeneous(true);
    let init_hex = if init_bg_wp.starts_with('#') {
        init_bg_wp.clone()
    } else {
        "#10b981".to_string()
    };
    let bg_color_hex = Rc::new(RefCell::new(init_hex.clone()));
    let bg_color_preview = gtk4::DrawingArea::new();
    bg_color_preview.set_content_width(24);
    bg_color_preview.set_content_height(24);
    {
        let hex_ref = Rc::clone(&bg_color_hex);
        bg_color_preview.set_draw_func(move |_, cr, w, h| {
            let rgb = parse_hex_rgb(&hex_ref.borrow()).unwrap_or((0.06, 0.72, 0.50));
            cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
            cr.rectangle(0.0, 0.0, w as f64, h as f64);
            let _ = cr.fill();
        });
    }
    let bg_color_entry = gtk4::Entry::new();
    bg_color_entry.set_width_chars(8);
    bg_color_entry.set_placeholder_text(Some("#10b981"));
    bg_color_entry.set_text(&init_hex);
    bg_color_entry.set_hexpand(true);

    let mut bg_color_buttons = Vec::new();
    let bg_col_btns_rc: Rc<RefCell<Vec<(String, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));
    for (idx, &hex) in WEBCAM_BG_COLOR_PRESETS.iter().enumerate() {
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-swatch");
        btn.set_tooltip_text(Some(hex));
        if init_bg_wp.eq_ignore_ascii_case(hex) {
            btn.add_css_class("openscreen-swatch-active");
        }
        let area = gtk4::DrawingArea::new();
        area.set_content_width(26);
        area.set_content_height(20);
        let rgb = parse_hex_rgb(hex).unwrap_or((0.06, 0.72, 0.50));
        area.set_draw_func(move |_, cr, w, h| {
            cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
            cr.rectangle(0.0, 0.0, w as f64, h as f64);
            let _ = cr.fill();
        });
        btn.set_child(Some(&area));
        let sess = session.clone();
        let ce = bg_color_entry.clone();
        let hex_state = Rc::clone(&bg_color_hex);
        let prev_area = bg_color_preview.clone();
        let all_ref = Rc::clone(&bg_col_btns_rc);
        btn.connect_clicked(move |_| {
            ce.set_text(hex);
            *hex_state.borrow_mut() = hex.to_string();
            prev_area.queue_draw();
            for (h, b) in all_ref.borrow().iter() {
                if h.eq_ignore_ascii_case(hex) {
                    b.add_css_class("openscreen-swatch-active");
                } else {
                    b.remove_css_class("openscreen-swatch-active");
                }
            }
            sess.commit("Camera background color", |d| {
                set_legacy_editor_field(d, "webcamBackgroundMode", serde_json::json!("custom"));
                set_legacy_editor_field(d, "webcamWallpaper", serde_json::json!(hex));
                true
            });
        });
        bg_color_grid.attach(&btn, (idx % 4) as i32, (idx / 4) as i32, 1, 1);
        bg_col_btns_rc
            .borrow_mut()
            .push((hex.to_string(), btn.clone()));
        bg_color_buttons.push((hex.to_string(), btn));
    }
    bg_color_page.append(&bg_color_grid);

    let bg_color_input_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let bg_color_apply =
        gtk4::Button::with_label(&cat.t_or("editor.editClipDialog.apply", "Apply"));
    bg_color_apply.add_css_class("openscreen-seg-btn");
    reg.bind_button(&bg_color_apply, "editor.editClipDialog.apply", "Apply");
    {
        let sess = session.clone();
        let ce = bg_color_entry.clone();
        let hex_state = Rc::clone(&bg_color_hex);
        let prev_area = bg_color_preview.clone();
        let apply_hex = Rc::new(move || {
            let mut raw = ce.text().trim().to_string();
            if !raw.starts_with('#') && (raw.len() == 6 || raw.len() == 3) {
                raw.insert(0, '#');
            }
            if parse_hex_rgb(&raw).is_some() {
                *hex_state.borrow_mut() = raw.clone();
                prev_area.queue_draw();
                sess.commit("Camera background color", |d| {
                    set_legacy_editor_field(d, "webcamBackgroundMode", serde_json::json!("custom"));
                    set_legacy_editor_field(d, "webcamWallpaper", serde_json::json!(raw));
                    true
                });
            }
        });
        let a1 = Rc::clone(&apply_hex);
        bg_color_apply.connect_clicked(move |_| a1());
        let a2 = Rc::clone(&apply_hex);
        bg_color_entry.connect_activate(move |_| a2());
    }
    bg_color_input_row.append(&bg_color_preview);
    bg_color_input_row.append(&bg_color_entry);
    bg_color_input_row.append(&bg_color_apply);
    bg_color_page.append(&bg_color_input_row);
    bg_custom_stack.add_named(&bg_color_page, Some("color"));

    // Custom Gradient sub-panel (shared GRADIENT_PRESETS swatches)
    let bg_gradient_page = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let bg_grad_grid = gtk4::Grid::new();
    bg_grad_grid.set_row_spacing(4);
    bg_grad_grid.set_column_spacing(4);
    bg_grad_grid.set_column_homogeneous(true);
    let mut bg_gradient_buttons = Vec::new();
    let bg_grad_btns_rc: Rc<RefCell<Vec<(String, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));
    for (idx, &spec) in GRADIENT_PRESETS.iter().enumerate() {
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-swatch");
        btn.set_tooltip_text(Some(&format!("Gradient {}", idx + 1)));
        if init_bg_wp == spec {
            btn.add_css_class("openscreen-swatch-active");
        }
        let area = gtk4::DrawingArea::new();
        area.set_content_width(40);
        area.set_content_height(22);
        let parsed = parse_linear_gradient_spec(spec, None)
            .unwrap_or((135.0, vec![(0.06, 0.72, 0.5), (0.23, 0.51, 0.96)]));
        area.set_draw_func(move |_, cr, w, h| {
            paint_linear_gradient(cr, 0.0, 0.0, w as f64, h as f64, parsed.0, &parsed.1);
        });
        btn.set_child(Some(&area));
        let sess = session.clone();
        let all_ref = Rc::clone(&bg_grad_btns_rc);
        let spec_owned = spec.to_string();
        btn.connect_clicked(move |_| {
            for (sp, b) in all_ref.borrow().iter() {
                if *sp == spec_owned {
                    b.add_css_class("openscreen-swatch-active");
                } else {
                    b.remove_css_class("openscreen-swatch-active");
                }
            }
            sess.commit("Camera background gradient", |d| {
                set_legacy_editor_field(d, "webcamBackgroundMode", serde_json::json!("custom"));
                set_legacy_editor_field(d, "webcamWallpaper", serde_json::json!(spec_owned));
                true
            });
        });
        bg_grad_grid.attach(&btn, (idx % 4) as i32, (idx / 4) as i32, 1, 1);
        bg_grad_btns_rc
            .borrow_mut()
            .push((spec.to_string(), btn.clone()));
        bg_gradient_buttons.push((spec.to_string(), btn));
    }
    bg_gradient_page.append(&bg_grad_grid);
    bg_custom_stack.add_named(&bg_gradient_page, Some("gradient"));

    // Custom Image sub-panel (file chooser + quick built-in wallpapers)
    let bg_image_page = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let bg_image_label = gtk4::Label::new(Some(if !init_bg_wp.starts_with('#') {
        Path::new(&init_bg_wp)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&init_bg_wp)
    } else {
        ""
    }));
    bg_image_label.add_css_class("caption");
    bg_image_label.add_css_class("openscreen-muted");
    bg_image_label.set_xalign(0.0);
    bg_image_label.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);

    let bg_choose_img_btn = gtk4::Button::new();
    bg_choose_img_btn.add_css_class("openscreen-seg-btn");
    let choose_img_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    choose_img_inner.set_halign(gtk4::Align::Center);
    choose_img_inner.append(&lucide_image(
        VectorIcon::ImagePlus,
        14,
        "#cbd5e1",
        "insert-image-symbolic",
    ));
    let choose_img_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.layout.chooseBgImage", "Choose image…"),
    ));
    reg.bind_label(
        &choose_img_lbl,
        "settings.layout.chooseBgImage",
        "Choose image…",
    );
    choose_img_inner.append(&choose_img_lbl);
    bg_choose_img_btn.set_child(Some(&choose_img_inner));
    {
        let sess = session.clone();
        let img_lbl = bg_image_label.clone();
        let loc_ref = Rc::clone(&locale);
        bg_choose_img_btn.connect_clicked(move |btn| {
            let filter = gtk4::FileFilter::new();
            filter.set_name(Some("Images (JPG, PNG, WebP)"));
            filter.add_mime_type("image/*");
            let title = loc_ref.borrow().t_or(
                "settings.layout.chooseBgImage",
                "Choose camera background image",
            );
            let dlg = gtk4::FileDialog::builder()
                .title(&title)
                .default_filter(&filter)
                .build();
            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            let sess_c = sess.clone();
            let lbl_c = img_lbl.clone();
            dlg.open(parent.as_ref(), gtk4::gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        let p = path.to_string_lossy().to_string();
                        let fname = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| p.clone());
                        lbl_c.set_text(&fname);
                        sess_c.commit("Camera background image", |d| {
                            set_legacy_editor_field(
                                d,
                                "webcamBackgroundMode",
                                serde_json::json!("custom"),
                            );
                            set_legacy_editor_field(d, "webcamWallpaper", serde_json::json!(p));
                            true
                        });
                    }
                }
            });
        });
    }
    bg_image_page.append(&bg_choose_img_btn);
    bg_image_page.append(&bg_image_label);

    let bg_wp_grid = gtk4::Grid::new();
    bg_wp_grid.set_row_spacing(4);
    bg_wp_grid.set_column_spacing(4);
    bg_wp_grid.set_column_homogeneous(true);
    let mut bg_wallpaper_buttons = Vec::new();
    let bg_wp_btns_rc: Rc<RefCell<Vec<(String, gtk4::Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for idx in 1..=10usize {
        let wp_spec = format!("/wallpapers/wallpaper{idx}.jpg");
        let thumb_spec = format!("/wallpapers/thumbs/wallpaper{idx}.jpg");
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-wallpaper-thumb");
        btn.set_tooltip_text(Some(&format!("Wallpaper {idx}")));
        if init_bg_wp == wp_spec {
            btn.add_css_class("openscreen-wallpaper-thumb-active");
        }
        btn.set_size_request(36, 22);
        if let Some(p) =
            resolve_wallpaper_path(&thumb_spec).or_else(|| resolve_wallpaper_path(&wp_spec))
        {
            let pic = gtk4::Picture::for_filename(&p);
            pic.set_content_fit(gtk4::ContentFit::Cover);
            pic.set_can_shrink(true);
            pic.set_size_request(34, 20);
            btn.set_child(Some(&pic));
        }
        let sess = session.clone();
        let spec_owned = wp_spec.clone();
        let all_ref = Rc::clone(&bg_wp_btns_rc);
        let img_lbl = bg_image_label.clone();
        btn.connect_clicked(move |_| {
            for (sp, b) in all_ref.borrow().iter() {
                if *sp == spec_owned {
                    b.add_css_class("openscreen-wallpaper-thumb-active");
                } else {
                    b.remove_css_class("openscreen-wallpaper-thumb-active");
                }
            }
            img_lbl.set_text(&format!("wallpaper{idx}.jpg"));
            sess.commit("Camera background wallpaper", |d| {
                set_legacy_editor_field(d, "webcamBackgroundMode", serde_json::json!("custom"));
                set_legacy_editor_field(d, "webcamWallpaper", serde_json::json!(spec_owned));
                true
            });
        });
        bg_wp_grid.attach(&btn, ((idx - 1) % 5) as i32, ((idx - 1) / 5) as i32, 1, 1);
        bg_wp_btns_rc
            .borrow_mut()
            .push((wp_spec.clone(), btn.clone()));
        bg_wallpaper_buttons.push((wp_spec, btn));
    }
    bg_image_page.append(&bg_wp_grid);
    bg_custom_stack.add_named(&bg_image_page, Some("image"));

    if init_bg_wp.starts_with('#') {
        bg_custom_tab_color.set_active(true);
        bg_custom_stack.set_visible_child_name("color");
    } else if init_bg_wp.starts_with("linear-gradient(") {
        bg_custom_tab_gradient.set_active(true);
        bg_custom_stack.set_visible_child_name("gradient");
    } else {
        bg_custom_tab_image.set_active(true);
        bg_custom_stack.set_visible_child_name("image");
    }
    {
        let st = bg_custom_stack.clone();
        let sess = session.clone();
        let hex_ref = Rc::clone(&bg_color_hex);
        bg_custom_tab_color.connect_toggled(move |b| {
            if b.is_active() {
                st.set_visible_child_name("color");
                if !sess.syncing.get() {
                    let cur = read_webcam_wallpaper(&sess.doc.borrow());
                    if !cur.starts_with('#') {
                        let fallback = hex_ref.borrow().clone();
                        sess.commit("Camera background color", |d| {
                            set_legacy_editor_field(
                                d,
                                "webcamBackgroundMode",
                                serde_json::json!("custom"),
                            );
                            set_legacy_editor_field(
                                d,
                                "webcamWallpaper",
                                serde_json::json!(fallback),
                            );
                            true
                        });
                    }
                }
            }
        });
    }
    {
        let st = bg_custom_stack.clone();
        let sess = session.clone();
        bg_custom_tab_gradient.connect_toggled(move |b| {
            if b.is_active() {
                st.set_visible_child_name("gradient");
                if !sess.syncing.get() {
                    let cur = read_webcam_wallpaper(&sess.doc.borrow());
                    if !cur.starts_with("linear-gradient(") {
                        let default_grad = GRADIENT_PRESETS.first().copied().unwrap_or(
                            "linear-gradient(135deg, #3b82f6, #8b5cf6)",
                        );
                        sess.commit("Camera background gradient", |d| {
                            set_legacy_editor_field(
                                d,
                                "webcamBackgroundMode",
                                serde_json::json!("custom"),
                            );
                            set_legacy_editor_field(
                                d,
                                "webcamWallpaper",
                                serde_json::json!(default_grad),
                            );
                            true
                        });
                    }
                }
            }
        });
    }
    {
        let st = bg_custom_stack.clone();
        let sess = session.clone();
        bg_custom_tab_image.connect_toggled(move |b| {
            if b.is_active() {
                st.set_visible_child_name("image");
                if !sess.syncing.get() {
                    let cur = read_webcam_wallpaper(&sess.doc.borrow());
                    if cur.starts_with('#') || cur.starts_with("linear-gradient(") {
                        let default_wp = "/wallpapers/wallpaper1.jpg";
                        sess.commit("Camera background image", |d| {
                            set_legacy_editor_field(
                                d,
                                "webcamBackgroundMode",
                                serde_json::json!("custom"),
                            );
                            set_legacy_editor_field(
                                d,
                                "webcamWallpaper",
                                serde_json::json!(default_wp),
                            );
                            true
                        });
                    }
                }
            }
        });
    }
    bg_custom_box.append(&bg_custom_stack);
    bg_custom_box.set_visible(init_bg_mode == "custom");

    // Minimal Green Screen / AI keying controls inside the SAME Background section (#1321)
    let bg_keying_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    bg_keying_box.set_visible(init_bg_mode != "none");

    let bg_keying_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let bg_keying_lbl =
        gtk4::Label::new(Some(&cat.t_or("settings.layout.keyingMethod", "Keying")));
    bg_keying_lbl.add_css_class("heading");
    bg_keying_lbl.set_xalign(0.0);
    bg_keying_lbl.set_hexpand(true);
    reg.bind_label(&bg_keying_lbl, "settings.layout.keyingMethod", "Keying");
    bg_keying_row.append(&bg_keying_lbl);

    let bg_keying_pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    bg_keying_pill.add_css_class("openscreen-mode-pill");
    bg_keying_row.append(&bg_keying_pill);

    let bg_onnx_hint = gtk4::Label::new(Some(if cat.locale.starts_with("fr") {
        "Modèle ONNX non installé localement : choisissez Fond vert ou installez ONNX."
    } else {
        "ONNX segmentation model not staged locally — use Green screen or stage ONNX."
    }));
    bg_onnx_hint.add_css_class("caption");
    bg_onnx_hint.add_css_class("openscreen-muted");
    bg_onnx_hint.set_xalign(0.0);
    bg_onnx_hint.set_wrap(true);
    bg_onnx_hint.set_visible(
        init_bg_mode != "none" && init_keying == "ai" && !onnx_segmentation_ready(),
    );
    {
        let hint_w = bg_onnx_hint.downgrade();
        reg.bind_custom(move |c| {
            if let Some(l) = hint_w.upgrade() {
                l.set_text(if c.locale.starts_with("fr") {
                    "Modèle ONNX non installé localement : choisissez Fond vert ou installez ONNX."
                } else {
                    "ONNX segmentation model not staged locally — use Green screen or stage ONNX."
                });
            }
        });
    }

    let bg_chroma_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    bg_chroma_box.set_visible(init_bg_mode != "none" && init_keying == "chromakey");

    let chroma_color_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let chroma_color_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.layout.webcamChromaKeyColor", "Key color"),
    ));
    chroma_color_lbl.add_css_class("heading");
    chroma_color_lbl.set_xalign(0.0);
    chroma_color_lbl.set_hexpand(true);
    reg.bind_label(
        &chroma_color_lbl,
        "settings.layout.webcamChromaKeyColor",
        "Key color",
    );
    chroma_color_row.append(&chroma_color_lbl);

    let mut bg_chroma_color_buttons = Vec::new();
    let chroma_col_btns_rc: Rc<RefCell<Vec<(&'static str, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));
    for &(hex, name) in CHROMA_KEY_COLOR_PRESETS {
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-swatch");
        btn.set_tooltip_text(Some(&format!("{name} ({hex})")));
        if init_chroma_color.eq_ignore_ascii_case(hex) {
            btn.add_css_class("openscreen-swatch-active");
        }
        let area = gtk4::DrawingArea::new();
        area.set_content_width(24);
        area.set_content_height(18);
        let rgb = parse_hex_rgb(hex).unwrap_or((0.0, 1.0, 0.0));
        area.set_draw_func(move |_, cr, w, h| {
            cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
            cr.rectangle(0.0, 0.0, w as f64, h as f64);
            let _ = cr.fill();
        });
        btn.set_child(Some(&area));
        let sess = session.clone();
        let all_ref = Rc::clone(&chroma_col_btns_rc);
        btn.connect_clicked(move |_| {
            for &(h, ref b) in all_ref.borrow().iter() {
                if h.eq_ignore_ascii_case(hex) {
                    b.add_css_class("openscreen-swatch-active");
                } else {
                    b.remove_css_class("openscreen-swatch-active");
                }
            }
            sess.commit("Green screen key color", |d| {
                write_chroma_key_fields(d, Some(hex), None);
                true
            });
        });
        chroma_color_row.append(&btn);
        chroma_col_btns_rc.borrow_mut().push((hex, btn.clone()));
        bg_chroma_color_buttons.push((hex, btn));
    }
    bg_chroma_box.append(&chroma_color_row);

    let (chroma_sens_row, bg_chroma_sensitivity_scale) = make_labeled_scale_loc(
        "settings.layout.webcamChromaKeySensitivity",
        "Sensitivity",
        cat,
        reg,
        5.0,
        95.0,
        init_chroma_sim,
        "%",
    );
    {
        let sess = session.clone();
        bg_chroma_sensitivity_scale.connect_value_changed(move |s| {
            let norm = (s.value() / 100.0).clamp(0.01, 0.95);
            sess.commit_slider("Green screen sensitivity", |d| {
                write_chroma_key_fields(d, None, Some(norm));
                true
            });
        });
    }
    bg_chroma_box.append(&chroma_sens_row);

    let mut first_keying: Option<gtk4::ToggleButton> = None;
    let mut bg_keying_buttons = Vec::new();
    for (val, key, fb) in [
        ("ai", "settings.layout.keyingAi", "AI"),
        (
            "chromakey",
            "settings.layout.keyingGreenScreen",
            "Green screen",
        ),
    ] {
        let b = gtk4::ToggleButton::with_label(&cat.t_or(key, fb));
        reg.bind_toggle(&b, key, fb);
        if let Some(f) = &first_keying {
            b.set_group(Some(f));
        } else {
            first_keying = Some(b.clone());
        }
        if val == init_keying {
            b.set_active(true);
        }
        let sess = session.clone();
        let chroma_b = bg_chroma_box.clone();
        let onnx_h = bg_onnx_hint.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() || sess.syncing.get() {
                return;
            }
            chroma_b.set_visible(val == "chromakey");
            onnx_h.set_visible(val == "ai" && !onnx_segmentation_ready());
            sess.commit("Camera background keying", |d| {
                if val == "chromakey" {
                    write_chroma_key_fields(d, None, None);
                } else {
                    set_legacy_editor_field(d, "webcamKeyingMethod", serde_json::json!("ai"));
                }
                true
            });
        });
        bg_keying_pill.append(&b);
        bg_keying_buttons.push((val, b));
    }

    bg_keying_box.append(&bg_keying_row);
    bg_keying_box.append(&bg_onnx_hint);
    bg_keying_box.append(&bg_chroma_box);

    let bg_mode_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    bg_mode_row.set_homogeneous(true);
    let mut first_bg_mode: Option<gtk4::ToggleButton> = None;
    let mut bg_mode_buttons = Vec::new();
    for (val, key, fb) in [
        ("none", "settings.layout.bgModes.none", "Original"),
        (
            "transparent",
            "settings.layout.bgModes.transparent",
            "Cutout",
        ),
        ("blur", "settings.layout.bgModes.blur", "Blur"),
        ("custom", "settings.layout.bgModes.custom", "Custom"),
    ] {
        let b = gtk4::ToggleButton::with_label(&cat.t_or(key, fb));
        b.add_css_class("openscreen-seg-btn");
        reg.bind_toggle(&b, key, fb);
        if let Some(f) = &first_bg_mode {
            b.set_group(Some(f));
        } else {
            first_bg_mode = Some(b.clone());
        }
        if val == init_bg_mode {
            b.set_active(true);
        }
        let sess = session.clone();
        let keying_b = bg_keying_box.clone();
        let keying_btns = bg_keying_buttons.clone();
        let chroma_b = bg_chroma_box.clone();
        let onnx_h = bg_onnx_hint.clone();
        let blur_b = bg_blur_box.clone();
        let custom_b = bg_custom_box.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            let bg_active = val != "none";
            let eff_keying = read_webcam_keying_method(&sess.doc.borrow());
            keying_b.set_visible(bg_active);
            chroma_b.set_visible(bg_active && eff_keying == "chromakey");
            onnx_h.set_visible(bg_active && eff_keying == "ai" && !onnx_segmentation_ready());
            if bg_active {
                sess.with_sync_guard(|| {
                    for &(kv, ref kb) in &keying_btns {
                        if kv == eff_keying && !kb.is_active() {
                            kb.set_active(true);
                        }
                    }
                });
            }
            blur_b.set_visible(val == "blur");
            custom_b.set_visible(val == "custom");
            sess.commit("Camera background mode", |d| {
                set_legacy_editor_field(d, "webcamBackgroundMode", serde_json::json!(val));
                if val != "none" && read_webcam_keying_method(d) == "chromakey" {
                    write_chroma_key_fields(d, None, None);
                }
                if val == "custom" {
                    let has_wp = d
                        .legacy_editor
                        .as_ref()
                        .and_then(|v| v.as_object())
                        .and_then(|m| m.get("webcamWallpaper"))
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| !s.trim().is_empty());
                    if !has_wp {
                        let fallback = read_webcam_wallpaper(d);
                        set_legacy_editor_field(d, "webcamWallpaper", serde_json::json!(fallback));
                    }
                }
                true
            });
        });
        bg_mode_row.append(&b);
        bg_mode_buttons.push((val, b));
    }
    webcam_all_box.append(&bg_mode_row);
    webcam_all_box.append(&bg_keying_box);
    webcam_all_box.append(&bg_blur_box);
    webcam_all_box.append(&bg_custom_box);

    // Interactive Webcam crop widget (GestureDrag pan & corner resize + EventControllerScroll zoom + slider + Reset)
    let crop_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let crop_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.layout.webcamFraming", "Webcam crop"),
    ));
    crop_lbl.add_css_class("heading");
    crop_lbl.set_xalign(0.0);
    crop_lbl.set_hexpand(true);
    reg.bind_label(&crop_lbl, "settings.layout.webcamFraming", "Webcam crop");

    let crop_reset_btn = gtk4::Button::with_label(&cat.t_or("common.actions.reset", "Reset"));
    crop_reset_btn.add_css_class("openscreen-seg-btn");
    crop_reset_btn.set_sensitive(is_webcam_cropped(init_crop));
    reg.bind_button(&crop_reset_btn, "common.actions.reset", "Reset");

    crop_hdr.append(&crop_lbl);
    crop_hdr.append(&crop_reset_btn);
    webcam_all_box.append(&crop_hdr);

    let crop_box = gtk4::DrawingArea::new();
    crop_box.set_content_height(136);
    mark_custom_cursor(&crop_box);
    crop_box.set_cursor_from_name(Some("default"));
    let no_webcam_text = Rc::new(RefCell::new(
        cat.t_or("settings.layout.noWebcam", "No webcam"),
    ));
    let loading_webcam_text = Rc::new(RefCell::new(cat.t_or(
        "settings.layout.loadingWebcam",
        if cat.locale.starts_with("fr") {
            "Chargement webcam…"
        } else {
            "Loading webcam…"
        },
    )));
    {
        let cam_ref = Rc::clone(&latest_webcam);
        let doc_ref = Rc::clone(&session.doc);
        let no_webcam_ref = Rc::clone(&no_webcam_text);
        let loading_webcam_ref = Rc::clone(&loading_webcam_text);
        crop_box.set_draw_func(move |_area, cr, w, h| {
            let wf = w as f64;
            let hf = h as f64;
            cr.set_source_rgb(0.09, 0.11, 0.15);
            cr.rectangle(0.0, 0.0, wf, hf);
            let _ = cr.fill();

            let (mirrored, crop, has_camera_track) = {
                let d = doc_ref.borrow();
                (
                    read_webcam_mirrored(&d),
                    read_webcam_crop(&d),
                    doc_has_camera_track(&d),
                )
            };

            let cam_borrow = cam_ref.borrow();
            let (ox, oy, dw, dh) = webcam_preview_viewport(wf, hf, cam_borrow.as_ref());

            match resolve_webcam_crop_preview_state(cam_borrow.is_some(), has_camera_track) {
                WebcamCropPreviewState::LiveFrame => {
                    if let Some(cf) = cam_borrow.as_ref() {
                        let fw = cf.width as i32;
                        let fh = cf.height as i32;
                        if let Some(surf) = image_surface_from_shared_bgra(&cf.bgra, fw, fh) {
                            let s = dw / fw.max(1) as f64;
                            let _ = cr.save();
                            if mirrored {
                                cr.translate(ox + dw, oy);
                                cr.scale(-s, s);
                            } else {
                                cr.translate(ox, oy);
                                cr.scale(s, s);
                            }
                            let _ = cr.set_source_surface(&surf, 0.0, 0.0);
                            let _ = cr.paint();
                            let _ = cr.restore();
                        }
                    }
                }
                WebcamCropPreviewState::Loading => {
                    cr.set_source_rgba(0.14, 0.17, 0.23, 1.0);
                    cr.rectangle(ox, oy, dw, dh);
                    let _ = cr.fill();
                    cr.set_source_rgba(0.68, 0.74, 0.82, 0.90);
                    cr.set_font_size(11.5);
                    let txt = loading_webcam_ref.borrow();
                    let tx = cr
                        .text_extents(&txt)
                        .map(|ext| ox + ((dw - ext.width()) * 0.5).max(8.0))
                        .unwrap_or(ox + 12.0);
                    cr.move_to(tx, oy + dh * 0.5 + 4.0);
                    let _ = cr.show_text(&txt);
                }
                WebcamCropPreviewState::NoWebcam => {
                    cr.set_source_rgba(0.14, 0.17, 0.23, 1.0);
                    cr.rectangle(ox, oy, dw, dh);
                    let _ = cr.fill();
                    cr.set_source_rgba(0.55, 0.60, 0.68, 0.85);
                    cr.set_font_size(11.5);
                    let txt = no_webcam_ref.borrow();
                    let tx = cr
                        .text_extents(&txt)
                        .map(|ext| ox + ((dw - ext.width()) * 0.5).max(8.0))
                        .unwrap_or(ox + 12.0);
                    cr.move_to(tx, oy + dh * 0.5 + 4.0);
                    let _ = cr.show_text(&txt);
                }
            }

            // Live crop rectangle overlay (dimmed outer scrim + thirds grid + emerald border + 4 corner handles)
            let vis_x = if mirrored {
                (1.0 - crop.x - crop.width).clamp(0.0, (1.0 - crop.width).max(0.0))
            } else {
                crop.x
            };
            let rx = ox + vis_x * dw;
            let ry = oy + crop.y * dh;
            let rw = (crop.width * dw).max(12.0);
            let rh = (crop.height * dh).max(12.0);

            if is_webcam_cropped(crop) {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.52);
                // Top scrim
                if ry > oy {
                    cr.rectangle(ox, oy, dw, ry - oy);
                }
                // Bottom scrim
                if ry + rh < oy + dh {
                    cr.rectangle(ox, ry + rh, dw, (oy + dh) - (ry + rh));
                }
                // Left scrim
                if rx > ox {
                    cr.rectangle(ox, ry, rx - ox, rh);
                }
                // Right scrim
                if rx + rw < ox + dw {
                    cr.rectangle(rx + rw, ry, (ox + dw) - (rx + rw), rh);
                }
                let _ = cr.fill();

                // Rule-of-thirds interior guides
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.24);
                cr.set_line_width(0.8);
                for frac in [1.0 / 3.0, 2.0 / 3.0] {
                    cr.move_to(rx + rw * frac, ry);
                    cr.line_to(rx + rw * frac, ry + rh);
                    cr.move_to(rx, ry + rh * frac);
                    cr.line_to(rx + rw, ry + rh * frac);
                }
                let _ = cr.stroke();
            }

            crate::theme::set_brand_source(cr, 0.96);
            cr.set_line_width(2.0);
            cr.rectangle(rx + 1.0, ry + 1.0, (rw - 2.0).max(8.0), (rh - 2.0).max(8.0));
            let _ = cr.stroke();

            // 4 interactive corner resize handles
            let hs = 7.0;
            for (hx, hy) in [
                (rx, ry),
                (rx + rw - hs, ry),
                (rx, ry + rh - hs),
                (rx + rw - hs, ry + rh - hs),
            ] {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
                cr.rectangle(hx, hy, hs, hs);
                let _ = cr.fill();
                crate::theme::set_brand_source(cr, 1.0);
                cr.set_line_width(1.2);
                cr.rectangle(hx, hy, hs, hs);
                let _ = cr.stroke();
            }
        });
    }

    // GestureDrag + EventControllerMotion for interactive pan, corner zoom resize & cursor feedback
    {
        let drag = gtk4::GestureDrag::new();
        let drag_mode = Rc::new(Cell::new(WebcamCropDragMode::None));
        let start_crop = Rc::new(Cell::new(FULL_FRAME));
        let start_vp = Rc::new(Cell::new((0.0_f64, 0.0_f64, 1.0_f64, 1.0_f64)));
        let start_mirrored = Rc::new(Cell::new(false));
        let last_crop_cur = Rc::new(Cell::new("default"));
        let apply_crop_cur: Rc<dyn Fn(&'static str)> = {
            let slot = Rc::clone(&last_crop_cur);
            let box_c = crop_box.clone();
            Rc::new(move |name: &'static str| {
                if slot.replace(name) != name {
                    box_c.set_cursor_from_name(Some(name));
                }
            })
        };
        fn hit_crop_mode(
            vp: (f64, f64, f64, f64),
            crop: AxcutClipCropRegion,
            mirrored: bool,
            x: f64,
            y: f64,
        ) -> WebcamCropDragMode {
            let (ox, oy, dw, dh) = vp;
            let vis_x = if mirrored {
                (1.0 - crop.x - crop.width).clamp(0.0, (1.0 - crop.width).max(0.0))
            } else {
                crop.x
            };
            let rx = ox + vis_x * dw;
            let ry = oy + crop.y * dh;
            let rw = crop.width * dw;
            let rh = crop.height * dh;
            let tol = 14.0;
            let near_l = (x - rx).abs() <= tol;
            let near_r = (x - (rx + rw)).abs() <= tol;
            let near_t = (y - ry).abs() <= tol;
            let near_b = (y - (ry + rh)).abs() <= tol;
            let inside = (rx..=rx + rw).contains(&x) && (ry..=ry + rh).contains(&y);
            match (near_l, near_r, near_t, near_b, inside) {
                (true, _, true, _, _) => WebcamCropDragMode::Nw,
                (_, true, true, _, _) => WebcamCropDragMode::Ne,
                (true, _, _, true, _) => WebcamCropDragMode::Sw,
                (_, true, _, true, _) => WebcamCropDragMode::Se,
                (_, _, _, _, true) => WebcamCropDragMode::Move,
                _ => WebcamCropDragMode::None,
            }
        }
        fn crop_cur_for(mode: WebcamCropDragMode, dragging: bool) -> &'static str {
            match mode {
                WebcamCropDragMode::Nw | WebcamCropDragMode::Se => "nwse-resize",
                WebcamCropDragMode::Ne | WebcamCropDragMode::Sw => "nesw-resize",
                WebcamCropDragMode::Move => {
                    if dragging {
                        "grabbing"
                    } else {
                        "grab"
                    }
                }
                WebcamCropDragMode::None => "default",
            }
        }

        {
            let doc_ref = Rc::clone(&session.doc);
            let cam_ref = Rc::clone(&latest_webcam);
            let area_b = crop_box.clone();
            let dm_b = Rc::clone(&drag_mode);
            let sc_b = Rc::clone(&start_crop);
            let vp_b = Rc::clone(&start_vp);
            let mir_b = Rc::clone(&start_mirrored);
            let set_cur = Rc::clone(&apply_crop_cur);
            drag.connect_drag_begin(move |_, x, y| {
                let vp = webcam_preview_viewport(
                    area_b.width() as f64,
                    area_b.height() as f64,
                    cam_ref.borrow().as_ref(),
                );
                let (mirrored, crop) = {
                    let d = doc_ref.borrow();
                    (read_webcam_mirrored(&d), read_webcam_crop(&d))
                };
                vp_b.set(vp);
                sc_b.set(crop);
                mir_b.set(mirrored);
                let mode = hit_crop_mode(vp, crop, mirrored, x, y);
                dm_b.set(mode);
                set_cur(crop_cur_for(mode, true));
            });
        }
        {
            let sess = session.clone();
            let area_u = crop_box.clone();
            let dm_u = Rc::clone(&drag_mode);
            let sc_u = Rc::clone(&start_crop);
            let vp_u = Rc::clone(&start_vp);
            let mir_u = Rc::clone(&start_mirrored);
            drag.connect_drag_update(move |_, ox, oy| {
                let mode = dm_u.get();
                if mode == WebcamCropDragMode::None {
                    return;
                }
                let (_, _, dw, dh) = vp_u.get();
                let dx = ox / dw.max(1.0);
                let dy = oy / dh.max(1.0);
                let next = if mode == WebcamCropDragMode::Move {
                    pan_webcam_crop(sc_u.get(), dx, dy, mir_u.get())
                } else {
                    resize_webcam_crop_corner(sc_u.get(), mode, dx, dy, mir_u.get())
                };
                sess.commit_slider("Webcam crop", |d| {
                    write_webcam_crop(d, next);
                    true
                });
                area_u.queue_draw();
            });
        }
        {
            let dm_e = Rc::clone(&drag_mode);
            let set_cur = Rc::clone(&apply_crop_cur);
            drag.connect_drag_end(move |_, _, _| {
                dm_e.set(WebcamCropDragMode::None);
                set_cur("default");
            });
        }
        {
            let dm_c = Rc::clone(&drag_mode);
            let set_cur = Rc::clone(&apply_crop_cur);
            drag.connect_cancel(move |_, _| {
                dm_c.set(WebcamCropDragMode::None);
                set_cur("default");
            });
        }
        crop_box.add_controller(drag);

        let motion = gtk4::EventControllerMotion::new();
        {
            let doc_ref = Rc::clone(&session.doc);
            let cam_ref = Rc::clone(&latest_webcam);
            let area_m = crop_box.clone();
            let dm_m = Rc::clone(&drag_mode);
            let set_cur = Rc::clone(&apply_crop_cur);
            motion.connect_motion(move |_, x, y| {
                if dm_m.get() != WebcamCropDragMode::None {
                    return;
                }
                let vp = webcam_preview_viewport(
                    area_m.width() as f64,
                    area_m.height() as f64,
                    cam_ref.borrow().as_ref(),
                );
                let (mirrored, crop) = {
                    let d = doc_ref.borrow();
                    (read_webcam_mirrored(&d), read_webcam_crop(&d))
                };
                let mode = hit_crop_mode(vp, crop, mirrored, x, y);
                set_cur(crop_cur_for(mode, false));
            });
        }
        {
            let dm_l = Rc::clone(&drag_mode);
            let set_cur = Rc::clone(&apply_crop_cur);
            motion.connect_leave(move |_| {
                if dm_l.get() == WebcamCropDragMode::None {
                    set_cur("default");
                }
            });
        }
        crop_box.add_controller(motion);
    }

    // EventControllerScroll for smooth wheel-zoom over the webcam crop preview
    {
        let scroll_ctrl =
            gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        scroll_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let sess = session.clone();
        let area_s = crop_box.clone();
        scroll_ctrl.connect_scroll(move |_, _dx, dy| {
            let cur = read_webcam_crop(&sess.doc.borrow());
            let cur_zoom = (1.0 / cur.width.clamp(WEBCAM_MIN_CROP_SIZE, 1.0)).clamp(1.0, 4.0);
            let next_zoom = (cur_zoom - dy * 0.15).clamp(1.0, 4.0);
            let next = zoom_webcam_crop(cur, next_zoom);
            sess.commit_slider("Webcam crop zoom", |d| {
                write_webcam_crop(d, next);
                true
            });
            area_s.queue_draw();
            gtk4::glib::Propagation::Stop
        });
        crop_box.add_controller(scroll_ctrl);
    }
    webcam_all_box.append(&crop_box);

    {
        let sess = session.clone();
        let area_r = crop_box.clone();
        let btn_r = crop_reset_btn.clone();
        crop_reset_btn.connect_clicked(move |_| {
            btn_r.set_sensitive(false);
            sess.commit("Reset webcam crop", |d| {
                write_webcam_crop(d, FULL_FRAME);
                true
            });
            area_r.queue_draw();
        });
    }

    let crop_hint = gtk4::Label::new(Some(&cat.t_or(
        "settings.layout.webcamFramingDrag",
        "Drag the frame to move it, or a corner to zoom.",
    )));
    crop_hint.add_css_class("caption");
    crop_hint.add_css_class("openscreen-muted");
    crop_hint.set_xalign(0.0);
    crop_hint.set_wrap(true);
    reg.bind_label(
        &crop_hint,
        "settings.layout.webcamFramingDrag",
        "Drag the frame to move it, or a corner to zoom.",
    );
    webcam_all_box.append(&crop_hint);
    page.append(&webcam_all_box);

    (
        page,
        LayoutControls {
            preset_name_lbl,
            preset_buttons,
            webcam_all_box,
            webcam_pip_box,
            mirror_sw,
            shrink_sw,
            shadow_buttons,
            shape_square,
            shape_original,
            roundness_scale,
            anchor_buttons,
            size_scale,
            bg_mode_buttons,
            bg_keying_box,
            bg_keying_buttons,
            bg_onnx_hint,
            bg_chroma_box,
            bg_chroma_color_buttons,
            bg_chroma_sensitivity_scale,
            bg_blur_box,
            bg_blur_scale,
            bg_custom_box,
            bg_custom_tab_color,
            bg_custom_tab_gradient,
            bg_custom_tab_image,
            bg_custom_stack,
            bg_color_buttons,
            bg_color_entry,
            bg_color_preview,
            bg_color_hex,
            bg_gradient_buttons,
            bg_image_label,
            bg_wallpaper_buttons,
            crop_box,
            crop_reset_btn,
            no_webcam_notice,
            no_webcam_text,
            loading_webcam_text,
        },
    )
}

/// Facet 3: Audio (volumes of the selected clip + voice enhancement).
fn build_audio_page(
    cat: &LocaleCatalog,
    reg: &LocaleRegistry,
    session: EditSession,
    on_voice_enhance: Rc<dyn Fn(bool)>,
    on_echo_cancellation: Rc<dyn Fn(bool)>,
) -> (gtk4::Box, AudioControls) {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    page.append(&make_facet_header(
        VectorIcon::AudioLines,
        "settings.audio.title",
        "Audio",
        cat,
        reg,
    ));
    let help_lbl = gtk4::Label::new(Some(&cat.t_or(
        "settings.audio.mixHelp",
        "Adjust the volumes of the selected clip and enhance your voice.",
    )));
    help_lbl.add_css_class("caption");
    help_lbl.add_css_class("openscreen-muted");
    help_lbl.set_xalign(0.0);
    help_lbl.set_wrap(true);
    reg.bind_label(
        &help_lbl,
        "settings.audio.mixHelp",
        "Adjust the volumes of the selected clip and enhance your voice.",
    );
    page.append(&help_lbl);
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let clip_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.append(&clip_box);

    let ve_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let ve_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.audio.voiceEnhance", "Voice enhance"),
    ));
    ve_lbl.add_css_class("heading");
    ve_lbl.set_hexpand(true);
    ve_lbl.set_xalign(0.0);
    reg.bind_label(&ve_lbl, "settings.audio.voiceEnhance", "Voice enhance");
    let voice_enhance_sw = gtk4::Switch::new();
    voice_enhance_sw.set_active(doc_voice_enhance_enabled(&session.doc.borrow()));
    voice_enhance_sw.set_tooltip_text(Some(&cat.t_or(
        "settings.audio.voiceEnhanceHint",
        "High-pass 85 Hz + presence boost (+3.5 dB)",
    )));
    {
        let cb = Rc::clone(&on_voice_enhance);
        let sess = session.clone();
        voice_enhance_sw.connect_state_set(move |_sw, requested| {
            if sess.syncing.get() {
                return gtk4::glib::Propagation::Proceed;
            }
            cb(requested);
            sess.commit("Voice enhance", |d| {
                set_legacy_editor_field(d, "voiceEnhance", serde_json::json!(requested));
                true
            });
            gtk4::glib::Propagation::Proceed
        });
    }
    ve_row.append(&ve_lbl);
    ve_row.append(&voice_enhance_sw);
    page.append(&ve_row);

    let aec_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let aec_lbl = gtk4::Label::new(Some(&cat.t_or(
        "settings.audio.echoCancellation",
        "Speaker echo cancellation",
    )));
    aec_lbl.add_css_class("heading");
    aec_lbl.set_hexpand(true);
    aec_lbl.set_xalign(0.0);
    reg.bind_label(
        &aec_lbl,
        "settings.audio.echoCancellation",
        "Speaker echo cancellation",
    );
    let echo_cancellation_sw = gtk4::Switch::new();
    echo_cancellation_sw.set_widget_name("insp.audio.echo_cancellation");
    echo_cancellation_sw.set_active(doc_echo_cancellation_enabled(&session.doc.borrow()));
    echo_cancellation_sw.set_tooltip_text(Some(&cat.t_or(
        "settings.audio.echoCancellationHint",
        "Remove speaker bleed from your microphone without ducking system audio",
    )));
    {
        let cb = Rc::clone(&on_echo_cancellation);
        let sess = session.clone();
        echo_cancellation_sw.connect_state_set(move |_sw, requested| {
            if sess.syncing.get() {
                return gtk4::glib::Propagation::Proceed;
            }
            sess.commit("Speaker echo cancellation", |d| {
                set_legacy_editor_field(d, "echoCancellation", serde_json::json!(requested));
                true
            });
            cb(requested);
            gtk4::glib::Propagation::Proceed
        });
    }
    aec_row.append(&aec_lbl);
    aec_row.append(&echo_cancellation_sw);
    page.append(&aec_row);

    let echo_cancellation_hint = gtk4::Label::new(Some(&cat.t_or(
        "settings.audio.echoCancellationNoRef",
        "No system audio reference in this recording",
    )));
    echo_cancellation_hint.add_css_class("caption");
    echo_cancellation_hint.add_css_class("openscreen-muted");
    echo_cancellation_hint.set_xalign(0.0);
    echo_cancellation_hint.set_wrap(true);
    reg.bind_label(
        &echo_cancellation_hint,
        "settings.audio.echoCancellationNoRef",
        "No system audio reference in this recording",
    );
    echo_cancellation_hint.set_visible(!openscreen_core::take_sounds::doc_has_aec_reference(
        &session.doc.borrow(),
    ));
    page.append(&echo_cancellation_hint);

    let mono_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mono_lbl = gtk4::Label::new(Some(&cat.t_or(
        "settings.audio.mixToMono",
        "Mix stereo to mono",
    )));
    mono_lbl.add_css_class("heading");
    mono_lbl.set_hexpand(true);
    mono_lbl.set_xalign(0.0);
    reg.bind_label(&mono_lbl, "settings.audio.mixToMono", "Mix stereo to mono");
    let mix_to_mono_sw = gtk4::Switch::new();
    mix_to_mono_sw.set_widget_name("aud.mix_to_mono");
    mix_to_mono_sw.set_active(session.doc.borrow().mix_to_mono());
    mix_to_mono_sw.set_tooltip_text(Some(&cat.t_or(
        "settings.audio.mixToMonoHint",
        "Combines left and right channels equally — fixes single-channel XLR or audio interface microphones",
    )));
    {
        let sess = session.clone();
        mix_to_mono_sw.connect_state_set(move |_sw, requested| {
            if sess.syncing.get() {
                return gtk4::glib::Propagation::Proceed;
            }
            sess.commit("Mix stereo to mono", |d| {
                set_legacy_editor_field(d, "mixToMono", serde_json::json!(requested));
                true
            });
            gtk4::glib::Propagation::Proceed
        });
    }
    mono_row.append(&mono_lbl);
    mono_row.append(&mix_to_mono_sw);
    page.append(&mono_row);

    let lufs_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let lufs_lbl = gtk4::Label::new(Some(&cat.t_or(
        "settings.audio.loudnessPreset",
        "Loudness normalization",
    )));
    lufs_lbl.add_css_class("heading");
    lufs_lbl.set_xalign(0.0);
    reg.bind_label(
        &lufs_lbl,
        "settings.audio.loudnessPreset",
        "Loudness normalization",
    );
    let preset_labels: Vec<String> = openscreen_core::document::LoudnessPreset::ALL
        .iter()
        .map(|p| cat.t_or(p.i18n_key(), p.label_en()))
        .collect();
    let preset_label_refs: Vec<&str> = preset_labels.iter().map(String::as_str).collect();
    let loudness_preset_dd = gtk4::DropDown::from_strings(&preset_label_refs);
    loudness_preset_dd.set_widget_name("aud.loudness_preset");
    loudness_preset_dd.set_tooltip_text(Some(&cat.t_or(
        "settings.audio.loudnessPresetHint",
        "Target integrated loudness for voice playback and export",
    )));
    let initial_lufs_idx = openscreen_core::document::LoudnessPreset::ALL
        .iter()
        .position(|&p| p == session.doc.borrow().loudness_preset())
        .unwrap_or(2) as u32;
    loudness_preset_dd.set_selected(initial_lufs_idx);
    {
        let sess = session.clone();
        loudness_preset_dd.connect_selected_notify(move |dd| {
            if sess.syncing.get() {
                return;
            }
            let idx = dd.selected() as usize;
            let Some(&preset) = openscreen_core::document::LoudnessPreset::ALL.get(idx) else {
                return;
            };
            sess.commit("Loudness normalization", |d| {
                set_legacy_editor_field(d, "loudnessPreset", serde_json::json!(preset.as_str()));
                match preset.target_lufs() {
                    Some(lufs) => {
                        set_legacy_editor_field(d, "loudnessTargetLufs", serde_json::json!(lufs));
                    }
                    None => {
                        set_legacy_editor_field(
                            d,
                            "loudnessTargetLufs",
                            serde_json::Value::Null,
                        );
                    }
                }
                true
            });
        });
    }
    lufs_box.append(&lufs_lbl);
    lufs_box.append(&loudness_preset_dd);
    page.append(&lufs_box);

    let old_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.append(&old_box);

    (
        page,
        AudioControls {
            clip_box,
            old_box,
            voice_enhance_sw,
            echo_cancellation_sw,
            echo_cancellation_hint,
            mix_to_mono_sw,
            loudness_preset_dd,
        },
    )
}

fn build_cursor_page(
    cat: &LocaleCatalog,
    locale: Rc<RefCell<LocaleCatalog>>,
    reg: &LocaleRegistry,
    session: EditSession,
    on_tool: ToolCallback,
) -> (gtk4::Box, CursorControls) {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.append(&make_facet_header(
        VectorIcon::MousePointerClick,
        "settings.cursor.title",
        "Cursor",
        cat,
        reg,
    ));
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let d = session.doc.borrow();
    let le = d.legacy_editor.as_ref().and_then(|v| v.as_object());
    let init_show = le
        .and_then(|m| m.get("cursorShow"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let init_ah = le
        .and_then(|m| m.get("cursorAutoHide"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let init_theme = le
        .and_then(|m| m.get("cursorTheme"))
        .and_then(|v| v.as_str())
        .unwrap_or("default")
        .to_string();
    let init_3d = le
        .and_then(|m| m.get("cursorModel3d").or_else(|| m.get("cursor3d")))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let init_touch_trail = le
        .and_then(|m| {
            m.get("cursorTouchTrail").or_else(|| {
                m.get("cursor")
                    .and_then(|c| c.as_object())
                    .and_then(|c| c.get("touchTrail"))
            })
        })
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let init_size = le
        .and_then(|m| m.get("cursorSize"))
        .and_then(|v| v.as_f64())
        .unwrap_or(3.6)
        .clamp(0.5, 6.0);
    let init_smooth = le
        .and_then(|m| m.get("cursorSmoothing"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.3)
        .clamp(0.0, 1.0);
    let init_blur = le
        .and_then(|m| m.get("cursorMotionBlur"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.35)
        .clamp(0.0, 1.0);
    let init_bounce = le
        .and_then(|m| m.get("cursorClickBounce"))
        .and_then(|v| {
            v.as_f64()
                .or_else(|| v.as_bool().map(|b| if b { 1.0 } else { 0.0 }))
        })
        .unwrap_or(1.0);
    let init_impact = le
        .and_then(|m| m.get("cursorClickImpact"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let init_click_sound = le
        .and_then(|m| m.get("cursorClickSound"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let init_click_vol = le
        .and_then(|m| m.get("cursorClickSoundGainDb"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
        .clamp(-24.0, 0.0);
    let init_types = effective_cursor_types(&d);
    let init_as_arrow = read_cursor_as_arrow(&d, &init_types);
    drop(d);
    let active_theme = CURSOR_THEME_IDS
        .iter()
        .find(|(id, _)| *id == init_theme.as_str())
        .map(|(id, _)| *id)
        .unwrap_or("default");
    let init_is_touch = active_theme == "touch";

    let make_cursor_switch =
        |key: &'static str, fb: &'static str, init: bool, field: &'static str| {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            let lbl = gtk4::Label::new(Some(&cat.t_or(key, fb)));
            lbl.add_css_class("heading");
            lbl.set_hexpand(true);
            lbl.set_xalign(0.0);
            reg.bind_label(&lbl, key, fb);
            let sw = gtk4::Switch::new();
            sw.set_active(init);
            let sess = session.clone();
            sw.connect_state_set(move |_, active| {
                sess.commit(fb, |d| {
                    set_legacy_editor_field(d, field, serde_json::json!(active));
                    true
                });
                gtk4::glib::Propagation::Proceed
            });
            row.append(&lbl);
            row.append(&sw);
            (row, sw)
        };

    // Click sound section (`cursorClickSound` + conditional `-24..0 dB` volume slider)
    let click_sound_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    click_sound_box.set_visible(init_show);
    let click_sound_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let click_sound_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.cursor.clickSound", "Mouse clicks"),
    ));
    click_sound_lbl.add_css_class("heading");
    click_sound_lbl.set_hexpand(true);
    click_sound_lbl.set_xalign(0.0);
    reg.bind_label(
        &click_sound_lbl,
        "settings.cursor.clickSound",
        "Mouse clicks",
    );
    let click_sound_sw = gtk4::Switch::new();
    click_sound_sw.set_active(init_click_sound);
    click_sound_row.set_tooltip_text(Some(&cat.t_or(
        "settings.cursor.clickSoundTip",
        "Each click sounds, in the preview and in the export",
    )));
    reg.bind_tooltip(
        &click_sound_row,
        "settings.cursor.clickSoundTip",
        "Each click sounds, in the preview and in the export",
    );
    click_sound_row.append(&click_sound_lbl);
    click_sound_row.append(&click_sound_sw);

    let (click_sound_vol_row, click_sound_vol_scale) = make_labeled_scale_decimal_loc(
        "settings.cursor.clickSoundVolume",
        "Click volume",
        cat,
        reg,
        -24.0,
        0.0,
        init_click_vol,
        0.5,
        " dB",
    );
    click_sound_vol_row.set_visible(init_show && init_click_sound);
    {
        let sess = session.clone();
        let vol_row = click_sound_vol_row.clone();
        click_sound_sw.connect_state_set(move |_, active| {
            vol_row.set_visible(active);
            sess.commit("Mouse clicks", |d| {
                set_legacy_editor_field(d, "cursorClickSound", serde_json::json!(active));
                true
            });
            gtk4::glib::Propagation::Proceed
        });
    }
    {
        let sess = session.clone();
        click_sound_vol_scale.connect_value_changed(move |s| {
            let db = s.value().clamp(-24.0, 0.0);
            sess.commit_slider("Click volume", |d| {
                set_legacy_editor_field(d, "cursorClickSoundGainDb", serde_json::json!(db));
                true
            });
        });
    }
    click_sound_box.append(&click_sound_row);
    click_sound_box.append(&click_sound_vol_row);

    // Per-cursor-type override grid (canonical `cursorAsArrow`, hidden for Touch style)
    let cursor_types_section = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    cursor_types_section.set_visible(init_show && !init_is_touch);
    let types_lbl = gtk4::Label::new(Some(&cat.t_or("settings.cursor.types", "Cursor types")));
    types_lbl.add_css_class("heading");
    types_lbl.set_xalign(0.0);
    reg.bind_label(&types_lbl, "settings.cursor.types", "Cursor types");
    cursor_types_section.append(&types_lbl);

    let types_hint = gtk4::Label::new(Some(if cat.locale.starts_with("fr") {
        "Désactivez un curseur pour le remplacer par la flèche."
    } else {
        "Toggle off any cursor shape to replace it with the arrow."
    }));
    types_hint.add_css_class("caption");
    types_hint.add_css_class("openscreen-muted");
    types_hint.set_xalign(0.0);
    types_hint.set_wrap(true);
    {
        let hw = types_hint.downgrade();
        reg.bind_custom(move |c| {
            if let Some(l) = hw.upgrade() {
                l.set_text(if c.locale.starts_with("fr") {
                    "Désactivez un curseur pour le remplacer par la flèche."
                } else {
                    "Toggle off any cursor shape to replace it with the arrow."
                });
            }
        });
    }
    cursor_types_section.append(&types_hint);

    let cursor_types_grid_host = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let cursor_types_state = Rc::new(RefCell::new(init_types.clone()));
    let init_type_buttons = rebuild_cursor_types_grid(
        &cursor_types_grid_host,
        active_theme,
        &init_types,
        &init_as_arrow,
        &locale,
        &session,
        &cursor_types_state,
    );
    cursor_types_section.append(&cursor_types_grid_host);

    // All cursor sub-controls collapse/hide when `Show cursor` is OFF (`cur_02`).
    let cursor_body = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    cursor_body.set_visible(init_show);

    // Show cursor switch (also gates cursor_body, cursor types grid & click sound visibility)
    let show_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let show_lbl = gtk4::Label::new(Some(&cat.t_or("settings.cursor.show", "Show cursor")));
    show_lbl.add_css_class("heading");
    show_lbl.set_hexpand(true);
    show_lbl.set_xalign(0.0);
    reg.bind_label(&show_lbl, "settings.cursor.show", "Show cursor");
    let show_sw = gtk4::Switch::new();
    show_sw.set_active(init_show);
    {
        let sess = session.clone();
        let body_ref = cursor_body.clone();
        let cs_box = click_sound_box.clone();
        let cs_sw = click_sound_sw.clone();
        let cs_vol = click_sound_vol_row.clone();
        let ct_sec = cursor_types_section.clone();
        show_sw.connect_state_set(move |_, active| {
            let is_touch = sess
                .doc
                .borrow()
                .legacy_editor
                .as_ref()
                .and_then(|v| v.as_object())
                .and_then(|m| m.get("cursorTheme"))
                .and_then(|v| v.as_str())
                == Some("touch");
            body_ref.set_visible(active);
            cs_box.set_visible(active);
            cs_vol.set_visible(active && cs_sw.is_active());
            ct_sec.set_visible(active && !is_touch);
            sess.commit("Show cursor", |d| {
                set_legacy_editor_field(d, "cursorShow", serde_json::json!(active));
                true
            });
            gtk4::glib::Propagation::Proceed
        });
    }
    show_row.append(&show_lbl);
    show_row.append(&show_sw);
    page.append(&show_row);

    let (ah_row, ah_sw) = make_cursor_switch(
        "settings.cursor.autoHide",
        "Auto-hide when inactive",
        init_ah,
        "cursorAutoHide",
    );
    cursor_body.append(&ah_row);

    cursor_body.append(&cursor_types_section);

    let cs_lbl = gtk4::Label::new(Some(&cat.t_or("settings.cursor.theme", "Cursor style")));
    cs_lbl.add_css_class("heading");
    cs_lbl.set_xalign(0.0);
    reg.bind_label(&cs_lbl, "settings.cursor.theme", "Cursor style");
    cursor_body.append(&cs_lbl);

    let (c3_row, c3_sw) = make_cursor_switch(
        "settings.cursor.model3d",
        "3D cursor",
        init_3d,
        "cursorModel3d",
    );
    c3_row.set_visible(!init_is_touch);

    let (touch_trail_row, touch_trail_sw) = make_cursor_switch(
        "settings.cursor.touchTrail",
        "Drag trail",
        init_touch_trail,
        "cursorTouchTrail",
    );
    touch_trail_row.set_visible(init_is_touch);

    let (blur_row, blur_scale) = make_labeled_scale_loc(
        "settings.cursor.motionBlur",
        "Motion blur",
        cat,
        reg,
        0.0,
        100.0,
        init_blur * 100.0,
        "%",
    );
    blur_row.set_visible(!init_is_touch);
    {
        let sess = session.clone();
        blur_scale.connect_value_changed(move |s| {
            let v = (s.value() / 100.0).clamp(0.0, 1.0);
            sess.commit_slider("Cursor motion blur", |d| {
                set_legacy_editor_field(d, "cursorMotionBlur", serde_json::json!(v));
                true
            });
        });
    }

    let bounce_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.cursor.clickBounce", "Click bounce"),
    ));
    bounce_lbl.add_css_class("heading");
    bounce_lbl.set_xalign(0.0);
    reg.bind_label(&bounce_lbl, "settings.cursor.clickBounce", "Click bounce");
    bounce_lbl.set_visible(!init_is_touch);
    let bounce_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bounce_row.set_homogeneous(true);
    bounce_row.set_visible(!init_is_touch);
    let mut first_bounce: Option<gtk4::ToggleButton> = None;
    let mut bounce_buttons = Vec::new();
    for (lvl, key, fb) in [
        (0.0, "settings.cursor.bounceNone", "None"),
        (1.0, "settings.cursor.bounceLight", "Light"),
        (2.0, "settings.cursor.bounceStrong", "Strong"),
    ] {
        let b = gtk4::ToggleButton::with_label(&cat.t_or(key, fb));
        b.add_css_class("openscreen-seg-btn");
        reg.bind_toggle(&b, key, fb);
        if let Some(f) = &first_bounce {
            b.set_group(Some(f));
        } else {
            first_bounce = Some(b.clone());
        }
        if (init_bounce - lvl).abs() < 0.05 {
            b.set_active(true);
        }
        let sess = session.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            sess.commit("Cursor click bounce", |d| {
                set_legacy_editor_field(d, "cursorClickBounce", serde_json::json!(lvl));
                true
            });
        });
        bounce_row.append(&b);
        bounce_buttons.push((lvl, b));
    }

    let theme_grid = gtk4::Grid::new();
    theme_grid.set_row_spacing(6);
    theme_grid.set_column_spacing(6);
    let mut first_ct: Option<gtk4::ToggleButton> = None;
    let mut theme_buttons = Vec::new();
    for (idx, &(id, lbl)) in CURSOR_THEME_IDS.iter().enumerate() {
        let b = gtk4::ToggleButton::new();
        b.add_css_class("openscreen-seg-btn");
        b.set_size_request(46, 38);
        if let Some(sprite_img) = cursor_sprite_image(id, "arrow", 22) {
            b.set_child(Some(&sprite_img));
        } else {
            let preview = gtk4::DrawingArea::new();
            preview.set_content_width(24);
            preview.set_content_height(24);
            preview.set_halign(gtk4::Align::Center);
            preview.set_valign(gtk4::Align::Center);
            let theme_id = id;
            preview.set_draw_func(move |_, cr, w, h| {
                draw_cursor_theme_preview(cr, w as f64, h as f64, theme_id);
            });
            b.set_child(Some(&preview));
        }
        if id == "touch" {
            let touch_tip = cat.t_or("settings.cursor.themeTouch", "Touch");
            b.set_tooltip_text(Some(&touch_tip));
            reg.bind_tooltip(&b, "settings.cursor.themeTouch", "Touch");
        } else if id == "default" {
            let def_tip = cat.t_or("settings.cursor.themeDefault", "Default");
            b.set_tooltip_text(Some(&def_tip));
            reg.bind_tooltip(&b, "settings.cursor.themeDefault", "Default");
        } else {
            b.set_tooltip_text(Some(lbl));
        }
        if let Some(f) = &first_ct {
            b.set_group(Some(f));
        } else {
            first_ct = Some(b.clone());
        }
        if id == active_theme {
            b.set_active(true);
        }
        let sess = session.clone();
        let show_ref = show_sw.clone();
        let c3_r = c3_row.clone();
        let tt_r = touch_trail_row.clone();
        let bl_r = blur_row.clone();
        let bn_l = bounce_lbl.clone();
        let bn_r = bounce_row.clone();
        let ct_s = cursor_types_section.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            let is_touch = id == "touch";
            c3_r.set_visible(!is_touch);
            tt_r.set_visible(is_touch);
            bl_r.set_visible(!is_touch);
            bn_l.set_visible(!is_touch);
            bn_r.set_visible(!is_touch);
            ct_s.set_visible(show_ref.is_active() && !is_touch);
            sess.commit("Cursor style", |d| {
                set_legacy_editor_field(d, "cursorTheme", serde_json::json!(id));
                true
            });
        });
        theme_grid.attach(&b, (idx % 4) as i32, (idx / 4) as i32, 1, 1);
        theme_buttons.push((id, b));
    }
    cursor_body.append(&theme_grid);
    cursor_body.append(&c3_row);
    cursor_body.append(&touch_trail_row);

    let (size_row, size_scale) = make_labeled_scale_decimal_loc(
        "settings.cursor.size",
        "Size",
        cat,
        reg,
        0.5,
        6.0,
        init_size,
        0.1,
        "x",
    );
    {
        let sess = session.clone();
        size_scale.connect_value_changed(move |s| {
            let v = s.value();
            sess.commit_slider("Cursor size", |d| {
                set_legacy_editor_field(d, "cursorSize", serde_json::json!(v));
                true
            });
        });
    }
    cursor_body.append(&size_row);

    let (smooth_row, smooth_scale) = make_labeled_scale_loc(
        "settings.cursor.smoothing",
        "Smoothing",
        cat,
        reg,
        0.0,
        100.0,
        init_smooth * 100.0,
        "%",
    );
    {
        let sess = session.clone();
        smooth_scale.connect_value_changed(move |s| {
            let v = (s.value() / 100.0).clamp(0.0, 1.0);
            sess.commit_slider("Cursor smoothing", |d| {
                set_legacy_editor_field(d, "cursorSmoothing", serde_json::json!(v));
                true
            });
        });
    }
    cursor_body.append(&smooth_row);
    cursor_body.append(&blur_row);
    cursor_body.append(&bounce_lbl);
    cursor_body.append(&bounce_row);

    let (impact_row, impact_sw) = make_cursor_switch(
        "settings.cursor.clickImpact",
        "Click impact",
        init_impact,
        "cursorClickImpact",
    );
    cursor_body.append(&impact_row);

    cursor_body.append(&click_sound_box);

    let auto_zoom_btn = gtk4::Button::with_label(&cat.t_or(
        "timeline.toolbar.automaticZooms",
        "Generate Auto-Zoom from Cursor",
    ));
    auto_zoom_btn.add_css_class("openscreen-seg-btn");
    reg.bind_button(
        &auto_zoom_btn,
        "timeline.toolbar.automaticZooms",
        "Generate Auto-Zoom from Cursor",
    );
    auto_zoom_btn.connect_clicked(move |_| on_tool(Tool::AutoZoom, 0.));
    cursor_body.append(&auto_zoom_btn);
    page.append(&cursor_body);

    // Keystrokes Overlay section (`cur.keystrokes`, PR #1633 — non-destructive SSOT compositor)
    let init_ks = read_keystroke_settings(&session.doc.borrow());
    let keystrokes_section = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    keystrokes_section.set_widget_name("cur.keystrokes");
    keystrokes_section.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let ks_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    ks_hdr.append(&lucide_image(
        VectorIcon::Keyboard,
        15,
        "#8b95a3",
        "input-keyboard-symbolic",
    ));
    let ks_lbl = gtk4::Label::new(Some(
        &cat.t_or("editor.inspector.keystrokes.show", "Show keystrokes"),
    ));
    ks_lbl.add_css_class("heading");
    ks_lbl.set_hexpand(true);
    ks_lbl.set_xalign(0.0);
    reg.bind_label(&ks_lbl, "editor.inspector.keystrokes.show", "Show keystrokes");
    let keystrokes_show_sw = gtk4::Switch::new();
    keystrokes_show_sw.set_active(init_ks.show_keystrokes);
    ks_hdr.append(&ks_lbl);
    ks_hdr.append(&keystrokes_show_sw);
    keystrokes_section.append(&ks_hdr);

    let keystrokes_body = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    keystrokes_body.set_visible(init_ks.show_keystrokes);
    {
        let sess = session.clone();
        let body_ref = keystrokes_body.clone();
        keystrokes_show_sw.connect_state_set(move |_, active| {
            body_ref.set_visible(active);
            let mut next = read_keystroke_settings(&sess.doc.borrow());
            next.show_keystrokes = active;
            sess.apply_command(DocumentCommand::SetKeystrokeSettings { settings: next });
            gtk4::glib::Propagation::Proceed
        });
    }

    // Position (6-anchor 3x2 grid)
    let ks_pos_lbl = gtk4::Label::new(Some(
        &cat.t_or("editor.inspector.keystrokes.position", "Position"),
    ));
    ks_pos_lbl.add_css_class("caption");
    ks_pos_lbl.add_css_class("openscreen-muted");
    ks_pos_lbl.set_xalign(0.0);
    reg.bind_label(&ks_pos_lbl, "editor.inspector.keystrokes.position", "Position");
    keystrokes_body.append(&ks_pos_lbl);

    let ks_pos_grid = gtk4::Grid::new();
    ks_pos_grid.set_row_spacing(4);
    ks_pos_grid.set_column_spacing(4);
    ks_pos_grid.set_column_homogeneous(true);
    let mut first_ks_pos: Option<gtk4::ToggleButton> = None;
    let mut keystrokes_position_buttons = Vec::new();
    let pos_specs: &[(KeystrokePosition, &str, i32, i32)] = &[
        (KeystrokePosition::TopLeft, "Top L", 0, 0),
        (KeystrokePosition::TopCenter, "Top C", 1, 0),
        (KeystrokePosition::TopRight, "Top R", 2, 0),
        (KeystrokePosition::BottomLeft, "Bot L", 0, 1),
        (KeystrokePosition::BottomCenter, "Bot C", 1, 1),
        (KeystrokePosition::BottomRight, "Bot R", 2, 1),
    ];
    for &(pos, lbl, col, row) in pos_specs {
        let b = gtk4::ToggleButton::with_label(lbl);
        b.add_css_class("openscreen-seg-btn");
        if let Some(f) = &first_ks_pos {
            b.set_group(Some(f));
        } else {
            first_ks_pos = Some(b.clone());
        }
        if init_ks.position == pos {
            b.set_active(true);
        }
        let sess = session.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            let mut next = read_keystroke_settings(&sess.doc.borrow());
            if next.position != pos {
                next.position = pos;
                sess.apply_command(DocumentCommand::SetKeystrokeSettings { settings: next });
            }
        });
        ks_pos_grid.attach(&b, col, row, 1, 1);
        keystrokes_position_buttons.push((pos, b));
    }
    keystrokes_body.append(&ks_pos_grid);

    // Size (Small / Medium / Large)
    let ks_size_lbl = gtk4::Label::new(Some(
        &cat.t_or("editor.inspector.keystrokes.size", "Size"),
    ));
    ks_size_lbl.add_css_class("caption");
    ks_size_lbl.add_css_class("openscreen-muted");
    ks_size_lbl.set_xalign(0.0);
    reg.bind_label(&ks_size_lbl, "editor.inspector.keystrokes.size", "Size");
    keystrokes_body.append(&ks_size_lbl);

    let ks_size_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    ks_size_row.set_homogeneous(true);
    let mut first_ks_size: Option<gtk4::ToggleButton> = None;
    let mut keystrokes_size_buttons = Vec::new();
    for (sz, key, lbl) in [
        (KeystrokeSize::Small, "editor.inspector.keystrokes.small", "Small"),
        (KeystrokeSize::Medium, "editor.inspector.keystrokes.medium", "Medium"),
        (KeystrokeSize::Large, "editor.inspector.keystrokes.large", "Large"),
    ] {
        let b = gtk4::ToggleButton::with_label(&cat.t_or(key, lbl));
        reg.bind_toggle(&b, key, lbl);
        b.add_css_class("openscreen-seg-btn");
        if let Some(f) = &first_ks_size {
            b.set_group(Some(f));
        } else {
            first_ks_size = Some(b.clone());
        }
        if init_ks.size == sz {
            b.set_active(true);
        }
        let sess = session.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            let mut next = read_keystroke_settings(&sess.doc.borrow());
            if next.size != sz {
                next.size = sz;
                sess.apply_command(DocumentCommand::SetKeystrokeSettings { settings: next });
            }
        });
        ks_size_row.append(&b);
        keystrokes_size_buttons.push((sz, b));
    }
    keystrokes_body.append(&ks_size_row);

    // Theme (Dark / Light / Glass)
    let ks_theme_lbl = gtk4::Label::new(Some(
        &cat.t_or("editor.inspector.keystrokes.theme", "Theme"),
    ));
    ks_theme_lbl.add_css_class("caption");
    ks_theme_lbl.add_css_class("openscreen-muted");
    ks_theme_lbl.set_xalign(0.0);
    reg.bind_label(&ks_theme_lbl, "editor.inspector.keystrokes.theme", "Theme");
    keystrokes_body.append(&ks_theme_lbl);

    let ks_theme_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    ks_theme_row.set_homogeneous(true);
    let mut first_ks_theme: Option<gtk4::ToggleButton> = None;
    let mut keystrokes_theme_buttons = Vec::new();
    for (th, key, lbl) in [
        (KeystrokeTheme::Dark, "editor.inspector.keystrokes.dark", "Dark"),
        (KeystrokeTheme::Light, "editor.inspector.keystrokes.light", "Light"),
        (KeystrokeTheme::Glass, "editor.inspector.keystrokes.glass", "Glass"),
    ] {
        let b = gtk4::ToggleButton::with_label(&cat.t_or(key, lbl));
        reg.bind_toggle(&b, key, lbl);
        b.add_css_class("openscreen-seg-btn");
        if let Some(f) = &first_ks_theme {
            b.set_group(Some(f));
        } else {
            first_ks_theme = Some(b.clone());
        }
        if init_ks.theme == th {
            b.set_active(true);
        }
        let sess = session.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            let mut next = read_keystroke_settings(&sess.doc.borrow());
            if next.theme != th {
                next.theme = th;
                sess.apply_command(DocumentCommand::SetKeystrokeSettings { settings: next });
            }
        });
        ks_theme_row.append(&b);
        keystrokes_theme_buttons.push((th, b));
    }
    keystrokes_body.append(&ks_theme_row);

    keystrokes_section.append(&keystrokes_body);
    page.append(&keystrokes_section);

    (
        page,
        CursorControls {
            show_sw,
            cursor_body,
            auto_hide_sw: ah_sw,
            model3d_row: c3_row,
            model3d_sw: c3_sw,
            touch_trail_row,
            touch_trail_sw,
            blur_row,
            bounce_lbl,
            bounce_row,
            impact_sw,
            click_sound_box,
            click_sound_sw,
            click_sound_vol_row,
            click_sound_vol_scale,
            cursor_types_section,
            cursor_types_grid_host,
            cursor_type_buttons: RefCell::new(init_type_buttons),
            cursor_types_state,
            cursor_types_cache_key: RefCell::new((active_theme.to_string(), init_types)),
            theme_buttons,
            bounce_buttons,
            size_scale,
            smooth_scale,
            blur_scale,
            keystrokes_section,
            keystrokes_show_sw,
            keystrokes_body,
            keystrokes_position_buttons,
            keystrokes_size_buttons,
            keystrokes_theme_buttons,
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn build_captions_page(
    transcript: &TranscriptPaneWidget,
    cat: &LocaleCatalog,
    locale: Rc<RefCell<LocaleCatalog>>,
    reg: &LocaleRegistry,
    session: EditSession,
    vault: Rc<LinuxSecretServiceStore>,
    _settings: Rc<RefCell<PersistedNativeSettings>>,
    on_open_preferences: Rc<dyn Fn()>,
) -> (gtk4::Box, CaptionsControls) {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    page.append(&make_facet_header(
        VectorIcon::Captions,
        "settings.captions.title",
        "Captions",
        cat,
        reg,
    ));
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let enable_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let enable_lbl = gtk4::Label::new(Some(&cat.t_or("settings.captions.show", "Show captions")));
    enable_lbl.add_css_class("heading");
    enable_lbl.set_hexpand(true);
    enable_lbl.set_xalign(0.0);
    reg.bind_label(&enable_lbl, "settings.captions.show", "Show captions");
    let enable_sw = gtk4::Switch::new();
    transcript.bind_captions(&enable_sw);
    enable_row.append(&enable_lbl);
    enable_row.append(&enable_sw);
    page.append(&enable_row);

    // Empty-transcript dashed notice — hidden automatically when a transcript exists!
    let info_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    info_box.add_css_class("openscreen-dashed-btn");
    let info_lbl = gtk4::Label::new(Some(&cat.t_or(
        "settings.captions.noTranscript",
        "Captions are read from the media transcript. Transcribe this video to turn them on.",
    )));
    info_lbl.add_css_class("caption");
    info_lbl.add_css_class("openscreen-muted");
    info_lbl.set_wrap(true);
    info_lbl.set_xalign(0.0);
    reg.bind_label(
        &info_lbl,
        "settings.captions.noTranscript",
        "Captions are read from the media transcript. Transcribe this video to turn them on.",
    );
    info_box.append(&info_lbl);
    info_box.set_visible(extract_transcript_words(&session.doc.borrow()).is_empty());
    page.append(&info_box);

    // Style presets
    let st_lbl = gtk4::Label::new(Some(&cat.t_or("settings.captions.style", "Style")));
    st_lbl.add_css_class("heading");
    st_lbl.set_xalign(0.0);
    reg.bind_label(&st_lbl, "settings.captions.style", "Style");
    page.append(&st_lbl);

    let style_grid = gtk4::Grid::new();
    style_grid.set_row_spacing(6);
    style_grid.set_column_spacing(6);
    let mut first_st: Option<gtk4::ToggleButton> = None;
    let mut style_buttons = Vec::new();
    for (idx, (key, fb, val)) in [
        ("settings.captions.styles.classic", "Classic", "classic"),
        ("settings.captions.styles.bold", "Bold", "bold"),
        ("settings.captions.styles.minimal", "Minimal", "minimal"),
        ("settings.captions.styles.light", "Light", "light"),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::with_label(&cat.t_or(key, fb));
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        reg.bind_toggle(&b, key, fb);
        if let Some(f) = &first_st {
            b.set_group(Some(f));
        } else {
            first_st = Some(b.clone());
        }
        if idx == 0 {
            b.set_active(true);
        }
        let sess = session.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            sess.commit("Caption style", |d| {
                let mut cs = read_caption_settings(d);
                apply_named_caption_style(&mut cs, val);
                write_caption_settings(d, &cs);
                true
            });
        });
        style_grid.attach(&b, (idx % 2) as i32, (idx / 2) as i32, 1, 1);
        style_buttons.push((val, b));
    }
    page.append(&style_grid);

    // Position: 6-anchor grid + vertical/horizontal inset sliders
    let pos_lbl = gtk4::Label::new(Some(&cat.t_or("settings.captions.position", "Position")));
    pos_lbl.add_css_class("heading");
    pos_lbl.set_xalign(0.0);
    reg.bind_label(&pos_lbl, "settings.captions.position", "Position");
    page.append(&pos_lbl);

    let (iy_row, inset_y_scale, inset_y_lbl) = make_labeled_scale_unit_with_label(
        &cat.t_or("settings.captions.distanceFromBottom", "Distance from bottom"),
        0.0,
        50.0,
        4.0,
        "%",
    );
    let pos_grid = gtk4::Grid::new();
    pos_grid.set_row_spacing(4);
    pos_grid.set_column_spacing(4);
    pos_grid.set_column_homogeneous(true);
    let mut first_ca: Option<gtk4::ToggleButton> = None;
    let mut anchor_buttons = Vec::new();
    for (idx, (av, ah, en_lbl, fr_lbl)) in [
        ("top", "left", "Top L", "Haut G"),
        ("top", "center", "Top", "Haut"),
        ("top", "right", "Top R", "Haut D"),
        ("bottom", "left", "Bot L", "Bas G"),
        ("bottom", "center", "Bot", "Bas"),
        ("bottom", "right", "Bot R", "Bas D"),
    ]
    .into_iter()
    .enumerate()
    {
        let lbl_txt = if cat.locale.starts_with("fr") {
            fr_lbl
        } else {
            en_lbl
        };
        let b = gtk4::ToggleButton::with_label(lbl_txt);
        b.add_css_class("openscreen-seg-btn");
        let bw = b.downgrade();
        reg.bind_custom(move |c| {
            if let Some(tb) = bw.upgrade() {
                tb.set_label(if c.locale.starts_with("fr") {
                    fr_lbl
                } else {
                    en_lbl
                });
            }
        });
        if let Some(f) = &first_ca {
            b.set_group(Some(f));
        } else {
            first_ca = Some(b.clone());
        }
        if av == "bottom" && ah == "center" {
            b.set_active(true);
        }
        let sess = session.clone();
        let iy_l = inset_y_lbl.clone();
        let loc_ref = Rc::clone(&locale);
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            let (dist_key, dist_fb) = if av == "top" {
                ("settings.captions.distanceFromTop", "Distance from top")
            } else {
                ("settings.captions.distanceFromBottom", "Distance from bottom")
            };
            iy_l.set_text(&loc_ref.borrow().t_or(dist_key, dist_fb));
            sess.commit("Caption position", |d| {
                let mut cs = read_caption_settings(d);
                cs.anchor_v = av.to_string();
                cs.anchor_h = ah.to_string();
                write_caption_settings(d, &cs);
                true
            });
        });
        pos_grid.attach(&b, (idx % 3) as i32, (idx / 3) as i32, 1, 1);
        anchor_buttons.push((av, ah, b));
    }
    page.append(&pos_grid);

    {
        let sess = session.clone();
        let iy_l = inset_y_lbl.clone();
        reg.bind_custom(move |c| {
            let av = read_caption_settings(&sess.doc.borrow()).anchor_v;
            let (dist_key, dist_fb) = if av == "top" {
                ("settings.captions.distanceFromTop", "Distance from top")
            } else {
                ("settings.captions.distanceFromBottom", "Distance from bottom")
            };
            iy_l.set_text(&c.t_or(dist_key, dist_fb));
        });
    }
    {
        let sess = session.clone();
        inset_y_scale.connect_value_changed(move |s| {
            let v = s.value() as f32;
            sess.commit_slider("Caption vertical margin", |d| {
                let mut cs = read_caption_settings(d);
                cs.inset_y = v;
                write_caption_settings(d, &cs);
                true
            });
        });
    }
    page.append(&iy_row);

    let (ix_row, inset_x_scale) = make_labeled_scale_loc(
        "settings.captions.distanceFromLeft",
        "Horizontal margin",
        cat,
        reg,
        0.0,
        25.0,
        10.0,
        "%",
    );
    {
        let sess = session.clone();
        inset_x_scale.connect_value_changed(move |s| {
            let v = s.value() as f32;
            sess.commit_slider("Caption horizontal margin", |d| {
                let mut cs = read_caption_settings(d);
                cs.inset_x = v;
                write_caption_settings(d, &cs);
                true
            });
        });
    }
    page.append(&ix_row);

    // Customize: Size, Bold, Text Color, Background Plate + Opacity
    let cust_lbl = gtk4::Label::new(Some(&cat.t_or("settings.captions.customize", "Customize")));
    cust_lbl.add_css_class("heading");
    cust_lbl.set_xalign(0.0);
    reg.bind_label(&cust_lbl, "settings.captions.customize", "Customize");
    page.append(&cust_lbl);

    let (fs_row, font_size_scale) = make_labeled_scale_loc(
        "settings.captions.fontSize",
        "Size",
        cat,
        reg,
        16.0,
        140.0,
        48.0,
        "px",
    );
    {
        let sess = session.clone();
        font_size_scale.connect_value_changed(move |s| {
            let v = s.value() as f32;
            sess.commit_slider("Caption font size", |d| {
                let mut cs = read_caption_settings(d);
                cs.font_size = v;
                write_caption_settings(d, &cs);
                true
            });
        });
    }
    page.append(&fs_row);

    let bold_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let bold_lbl = gtk4::Label::new(Some(&cat.t_or("settings.captions.bold", "Bold")));
    bold_lbl.set_hexpand(true);
    bold_lbl.set_xalign(0.0);
    reg.bind_label(&bold_lbl, "settings.captions.bold", "Bold");
    let bold_sw = gtk4::Switch::new();
    bold_sw.set_active(true);
    {
        let sess = session.clone();
        bold_sw.connect_state_set(move |_, active| {
            sess.commit("Caption bold", |d| {
                let mut cs = read_caption_settings(d);
                cs.font_weight = if active { "bold" } else { "normal" }.to_string();
                write_caption_settings(d, &cs);
                true
            });
            gtk4::glib::Propagation::Proceed
        });
    }
    bold_row.append(&bold_lbl);
    bold_row.append(&bold_sw);
    page.append(&bold_row);

    let tc_lbl = gtk4::Label::new(Some(&cat.t_or("settings.captions.textColor", "Text color")));
    tc_lbl.add_css_class("caption");
    tc_lbl.add_css_class("openscreen-muted");
    tc_lbl.set_xalign(0.0);
    reg.bind_label(&tc_lbl, "settings.captions.textColor", "Text color");
    page.append(&tc_lbl);
    page.append(&build_color_swatch_row(CAPTION_TEXT_COLORS, "#ffffff", {
        let sess = session.clone();
        Rc::new(move |hex: String| {
            sess.commit("Caption text color", |d| {
                let mut cs = read_caption_settings(d);
                cs.color = hex.clone();
                write_caption_settings(d, &cs);
                true
            });
        })
    }));

    let bg_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let bg_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.captions.showBackground", "Show background"),
    ));
    bg_lbl.set_hexpand(true);
    bg_lbl.set_xalign(0.0);
    reg.bind_label(
        &bg_lbl,
        "settings.captions.showBackground",
        "Show background",
    );
    let bg_sw = gtk4::Switch::new();
    bg_sw.set_active(true);
    {
        let sess = session.clone();
        bg_sw.connect_state_set(move |_, active| {
            sess.commit("Caption background", |d| {
                let mut cs = read_caption_settings(d);
                cs.background_enabled = active;
                write_caption_settings(d, &cs);
                true
            });
            gtk4::glib::Propagation::Proceed
        });
    }
    bg_row.append(&bg_lbl);
    bg_row.append(&bg_sw);
    page.append(&bg_row);

    let (op_row, opacity_scale) = make_labeled_scale_loc(
        "settings.captions.backgroundOpacity",
        "Opacity",
        cat,
        reg,
        40.0,
        90.0,
        55.0,
        "%",
    );
    {
        let sess = session.clone();
        opacity_scale.connect_value_changed(move |s| {
            let v = (s.value() / 100.0) as f32;
            sess.commit_slider("Caption opacity", |d| {
                let mut cs = read_caption_settings(d);
                cs.background_opacity = v;
                write_caption_settings(d, &cs);
                true
            });
        });
    }
    page.append(&op_row);

    // Language & real async LLM translation (background thread, spinner, error banner, Revert to Original)
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let lang_lbl = gtk4::Label::new(Some(&cat.t_or("settings.captions.language", "Language")));
    lang_lbl.add_css_class("heading");
    lang_lbl.set_xalign(0.0);
    reg.bind_label(&lang_lbl, "settings.captions.language", "Language");
    page.append(&lang_lbl);

    let init_cs = read_caption_settings(&session.doc.borrow());
    let init_active_lang = init_cs
        .language
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let display_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let init_disp = match init_active_lang {
        Some(code) => translation_language_label(code).to_string(),
        None => cat.t_or("settings.captions.original", "Original (transcript)"),
    };
    let display_lang_lbl = gtk4::Label::new(Some(&format!(
        "{}: {init_disp}",
        cat.t_or("settings.captions.displayLanguage", "Display")
    )));
    display_lang_lbl.add_css_class("caption");
    display_lang_lbl.add_css_class("openscreen-muted");
    display_lang_lbl.set_hexpand(true);
    display_lang_lbl.set_xalign(0.0);
    display_lang_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

    let revert_lang_btn = gtk4::Button::with_label(if cat.locale.starts_with("fr") {
        "Original"
    } else {
        "Revert to original"
    });
    revert_lang_btn.add_css_class("openscreen-seg-btn");
    revert_lang_btn.set_visible(init_active_lang.is_some());
    {
        let rw = revert_lang_btn.downgrade();
        reg.bind_custom(move |c| {
            if let Some(b) = rw.upgrade() {
                b.set_label(if c.locale.starts_with("fr") {
                    "Original"
                } else {
                    "Revert to original"
                });
            }
        });
    }
    display_row.append(&display_lang_lbl);
    display_row.append(&revert_lang_btn);
    page.append(&display_row);

    let lang_names: Vec<&str> = TRANSLATION_LANGUAGES
        .iter()
        .map(|&(_, label)| label)
        .collect();
    let lang_dd = gtk4::DropDown::from_strings(&lang_names);
    if let Some(code) = init_active_lang {
        if let Some(pos) = TRANSLATION_LANGUAGES
            .iter()
            .position(|(c, _)| c.eq_ignore_ascii_case(code))
        {
            lang_dd.set_selected(pos as u32);
        }
    }
    let tr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    lang_dd.set_hexpand(true);
    let tr_btn = gtk4::Button::with_label(&cat.t_or("settings.captions.translate", "Translate"));
    tr_btn.add_css_class("openscreen-seg-btn");
    tr_btn.set_tooltip_text(Some(&cat.t_or(
        "settings.captions.translateHint",
        "Translate the transcript with the configured AI provider",
    )));
    reg.bind_button(&tr_btn, "settings.captions.translate", "Translate");
    reg.bind_tooltip(
        &tr_btn,
        "settings.captions.translateHint",
        "Translate the transcript with the configured AI provider",
    );
    tr_row.append(&lang_dd);
    tr_row.append(&tr_btn);
    page.append(&tr_row);

    let tr_progress_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let tr_spinner = gtk4::Spinner::new();
    tr_spinner.set_visible(false);
    let tr_status = gtk4::Label::new(None);
    tr_status.add_css_class("caption");
    tr_status.add_css_class("openscreen-muted");
    tr_status.set_wrap(true);
    tr_status.set_xalign(0.0);
    tr_status.set_hexpand(true);
    tr_progress_row.append(&tr_spinner);
    tr_progress_row.append(&tr_status);
    tr_progress_row.set_visible(false);
    page.append(&tr_progress_row);

    let tr_error_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    tr_error_box.add_css_class("openscreen-card");
    let tr_error_lbl = gtk4::Label::new(None);
    tr_error_lbl.add_css_class("caption");
    tr_error_lbl.add_css_class("error");
    tr_error_lbl.set_wrap(true);
    tr_error_lbl.set_xalign(0.0);
    let tr_setup_btn =
        gtk4::Button::with_label(&cat.t_or("editor.providerSettings.title", "AI settings"));
    tr_setup_btn.add_css_class("openscreen-seg-btn");
    tr_setup_btn.set_visible(false);
    reg.bind_button(
        &tr_setup_btn,
        "editor.providerSettings.title",
        "AI settings",
    );
    {
        let open_prefs = Rc::clone(&on_open_preferences);
        tr_setup_btn.connect_clicked(move |_| open_prefs());
    }
    tr_error_box.append(&tr_error_lbl);
    tr_error_box.append(&tr_setup_btn);
    tr_error_box.set_visible(false);
    page.append(&tr_error_box);

    let privacy_lbl = gtk4::Label::new(Some(&cat.t_or(
        "settings.captions.translationIsNonDestructive",
        "Translations are stored beside the transcript, never in it — the original text and its timings stay untouched.",
    )));
    privacy_lbl.add_css_class("caption");
    privacy_lbl.add_css_class("openscreen-muted");
    privacy_lbl.set_wrap(true);
    privacy_lbl.set_xalign(0.0);
    reg.bind_label(
        &privacy_lbl,
        "settings.captions.translationIsNonDestructive",
        "Translations are stored beside the transcript, never in it — the original text and its timings stay untouched.",
    );
    page.append(&privacy_lbl);

    let delete_tr_btn = gtk4::Button::with_label(&cat.t_or(
        "settings.captions.deleteTranslation",
        "Delete this translation",
    ));
    delete_tr_btn.add_css_class("openscreen-danger-btn");
    delete_tr_btn.set_visible(init_active_lang.is_some());
    reg.bind_button(
        &delete_tr_btn,
        "settings.captions.deleteTranslation",
        "Delete this translation",
    );
    page.append(&delete_tr_btn);

    {
        let sess = session.clone();
        let prog_row = tr_progress_row.clone();
        let err_box = tr_error_box.clone();
        revert_lang_btn.connect_clicked(move |_| {
            prog_row.set_visible(false);
            err_box.set_visible(false);
            sess.commit("Revert captions to original", |d| {
                let mut cs = read_caption_settings(d);
                if cs.language.is_none() {
                    return false;
                }
                cs.language = None;
                write_caption_settings(d, &cs);
                true
            });
        });
    }
    {
        let sess = session.clone();
        let prog_row = tr_progress_row.clone();
        let err_box = tr_error_box.clone();
        delete_tr_btn.connect_clicked(move |_| {
            let active = read_caption_settings(&sess.doc.borrow()).language;
            if let Some(code) = active {
                prog_row.set_visible(false);
                err_box.set_visible(false);
                sess.commit("Delete caption translation", |d| {
                    delete_caption_translation(d, &code);
                    true
                });
            }
        });
    }

    let translating = Rc::new(Cell::new(false));
    {
        let dd_ref = lang_dd.clone();
        let btn_ref = tr_btn.clone();
        let prog_row = tr_progress_row.clone();
        let spin_ref = tr_spinner.clone();
        let st_ref = tr_status.clone();
        let err_box = tr_error_box.clone();
        let err_lbl = tr_error_lbl.clone();
        let setup_ref = tr_setup_btn.clone();
        let v_ref = Rc::clone(&vault);
        let sess = session.clone();
        let loc_ref = Rc::clone(&locale);
        let busy_flag = Rc::clone(&translating);
        tr_btn.connect_clicked(move |_| {
            if busy_flag.get() {
                return;
            }
            let idx = dd_ref.selected() as usize;
            let (code, label) = TRANSLATION_LANGUAGES
                .get(idx)
                .copied()
                .unwrap_or(("en", "English"));
            let fr = loc_ref.borrow().locale.starts_with("fr");

            let (batches, already_done) =
                collect_untranslated_caption_batches(&sess.doc.borrow(), code);
            if batches.is_empty() {
                if already_done > 0 {
                    err_box.set_visible(false);
                    setup_ref.set_visible(false);
                    sess.commit("Caption language", |d| {
                        let mut cs = read_caption_settings(d);
                        cs.language = Some(code.to_string());
                        write_caption_settings(d, &cs);
                        true
                    });
                    spin_ref.set_spinning(false);
                    spin_ref.set_visible(false);
                    st_ref.set_text(&if fr {
                        format!("Traduction {label} active ({already_done} segments).")
                    } else {
                        format!("Switched captions to {label} ({already_done} cached segments).")
                    });
                    prog_row.set_visible(true);
                } else {
                    prog_row.set_visible(false);
                    err_lbl.set_text(if fr {
                        "Aucun segment de transcription à traduire. Transcrivez d'abord la vidéo."
                    } else {
                        "No transcript segments to translate. Transcribe this video first."
                    });
                    setup_ref.set_visible(false);
                    err_box.set_visible(true);
                }
                return;
            }

            let Some(api_key) = resolve_fal_api_key(v_ref.as_ref()) else {
                prog_row.set_visible(false);
                err_lbl.set_text(if fr {
                    "Configurez votre clé fal.ai dans Paramètres IA → Voix & Lip-Sync pour traduire les sous-titres."
                } else {
                    "Configure your fal.ai API key in AI Settings -> Voice & Lip-Sync to translate captions."
                });
                setup_ref.set_visible(true);
                err_box.set_visible(true);
                return;
            };

            busy_flag.set(true);
            btn_ref.set_sensitive(false);
            dd_ref.set_sensitive(false);
            err_box.set_visible(false);
            setup_ref.set_visible(false);
            spin_ref.set_visible(true);
            spin_ref.set_spinning(true);
            st_ref.set_text(&if fr {
                format!("Traduction des sous-titres vers {label}…")
            } else {
                format!("Translating captions to {label}…")
            });
            prog_row.set_visible(true);

            enum TranslateOutcome {
                Success {
                    code: String,
                    label: String,
                    model: String,
                    results: Vec<(String, BTreeMap<String, String>)>,
                    total_segments: usize,
                },
                Error(String),
            }

            let (tx, rx) = mpsc::channel::<TranslateOutcome>();
            let model_name = DEFAULT_FAL_TRANSLATE_MODEL.to_string();
            let code_owned = code.to_string();
            let label_owned = label.to_string();
            let target_prompt = format!("{label} ({code})");

            std::thread::spawn(move || {
                let mut results = Vec::new();
                let mut total_segments = 0usize;
                for batch in batches {
                    match translate_segments_via_fal(
                        api_key.clone(),
                        Some(model_name.as_str()),
                        &target_prompt,
                        &batch.segments,
                    ) {
                        Ok(map) => {
                            total_segments += map.len();
                            results.push((batch.asset_id, map));
                        }
                        Err(err) => {
                            let _ = tx.send(TranslateOutcome::Error(format!("{err:#}")));
                            return;
                        }
                    }
                }
                let _ = tx.send(TranslateOutcome::Success {
                    code: code_owned,
                    label: label_owned,
                    model: model_name,
                    results,
                    total_segments,
                });
            });

            let btn_w = btn_ref.downgrade();
            let dd_w = dd_ref.downgrade();
            let prog_w = prog_row.downgrade();
            let spin_w = spin_ref.downgrade();
            let st_w = st_ref.downgrade();
            let err_box_w = err_box.downgrade();
            let err_lbl_w = err_lbl.downgrade();
            let setup_w = setup_ref.downgrade();
            let busy_poll = Rc::clone(&busy_flag);
            let sess_poll = sess.clone();
            let loc_poll = Rc::clone(&loc_ref);
            gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
                let Some(btn_u) = btn_w.upgrade() else {
                    busy_poll.set(false);
                    return gtk4::glib::ControlFlow::Break;
                };
                match rx.try_recv() {
                    Ok(TranslateOutcome::Success {
                        code,
                        label,
                        model,
                        results,
                        total_segments,
                    }) => {
                        busy_poll.set(false);
                        btn_u.set_sensitive(true);
                        if let Some(dd_u) = dd_w.upgrade() {
                            dd_u.set_sensitive(true);
                        }
                        if let Some(sp_u) = spin_w.upgrade() {
                            sp_u.set_spinning(false);
                            sp_u.set_visible(false);
                        }
                        sess_poll.commit("Translate captions", |d| {
                            for (aid, seg_map) in &results {
                                write_caption_translation(
                                    d,
                                    &code,
                                    &label,
                                    aid,
                                    seg_map.clone(),
                                    Some(model.clone()),
                                );
                            }
                            let mut cs = read_caption_settings(d);
                            cs.language = Some(code.clone());
                            write_caption_settings(d, &cs);
                            true
                        });
                        if let Some(st_u) = st_w.upgrade() {
                            let is_fr = loc_poll.borrow().locale.starts_with("fr");
                            st_u.set_text(&if is_fr {
                                format!("{total_segments} segments traduits en {label}.")
                            } else {
                                format!("Translated {total_segments} segments into {label}.")
                            });
                        }
                        if let Some(pr_u) = prog_w.upgrade() {
                            pr_u.set_visible(true);
                        }
                        gtk4::glib::ControlFlow::Break
                    }
                    Ok(TranslateOutcome::Error(msg)) => {
                        busy_poll.set(false);
                        btn_u.set_sensitive(true);
                        if let Some(dd_u) = dd_w.upgrade() {
                            dd_u.set_sensitive(true);
                        }
                        if let Some(sp_u) = spin_w.upgrade() {
                            sp_u.set_spinning(false);
                            sp_u.set_visible(false);
                        }
                        if let Some(pr_u) = prog_w.upgrade() {
                            pr_u.set_visible(false);
                        }
                        if let Some(el_u) = err_lbl_w.upgrade() {
                            let prefix = loc_poll
                                .borrow()
                                .t_or("settings.captions.translateFailed", "Translation failed.");
                            el_u.set_text(&format!("{prefix} {msg}"));
                        }
                        if let Some(su_u) = setup_w.upgrade() {
                            su_u.set_visible(true);
                        }
                        if let Some(eb_u) = err_box_w.upgrade() {
                            eb_u.set_visible(true);
                        }
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        busy_poll.set(false);
                        btn_u.set_sensitive(true);
                        if let Some(dd_u) = dd_w.upgrade() {
                            dd_u.set_sensitive(true);
                        }
                        if let Some(sp_u) = spin_w.upgrade() {
                            sp_u.set_spinning(false);
                            sp_u.set_visible(false);
                        }
                        if let Some(pr_u) = prog_w.upgrade() {
                            pr_u.set_visible(false);
                        }
                        if let Some(el_u) = err_lbl_w.upgrade() {
                            el_u.set_text(if loc_poll.borrow().locale.starts_with("fr") {
                                "Traduction interrompue."
                            } else {
                                "Caption translation interrupted."
                            });
                        }
                        if let Some(eb_u) = err_box_w.upgrade() {
                            eb_u.set_visible(true);
                        }
                        gtk4::glib::ControlFlow::Break
                    }
                }
            });
        });
    }

    // Real subtitle file exports (`Export SRT` & `Export WebVTT` via `gtk4::FileDialog::save`)
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let export_hdr = gtk4::Label::new(Some(if cat.locale.starts_with("fr") {
        "Exporter les sous-titres"
    } else {
        "Export subtitles"
    }));
    export_hdr.add_css_class("heading");
    export_hdr.set_xalign(0.0);
    {
        let ew = export_hdr.downgrade();
        reg.bind_custom(move |c| {
            if let Some(l) = ew.upgrade() {
                l.set_text(if c.locale.starts_with("fr") {
                    "Exporter les sous-titres"
                } else {
                    "Export subtitles"
                });
            }
        });
    }
    page.append(&export_hdr);

    let export_status_lbl = gtk4::Label::new(None);
    export_status_lbl.add_css_class("caption");
    export_status_lbl.add_css_class("openscreen-muted");
    export_status_lbl.set_wrap(true);
    export_status_lbl.set_xalign(0.0);
    export_status_lbl.set_visible(false);

    let export_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    export_row.set_homogeneous(true);
    let export_srt_btn = gtk4::Button::with_label("Export SRT");
    export_srt_btn.add_css_class("openscreen-seg-btn");
    let export_vtt_btn = gtk4::Button::with_label("Export WebVTT");
    export_vtt_btn.add_css_class("openscreen-seg-btn");
    {
        let sw = export_srt_btn.downgrade();
        let vw = export_vtt_btn.downgrade();
        reg.bind_custom(move |c| {
            let is_fr = c.locale.starts_with("fr");
            if let Some(b) = sw.upgrade() {
                b.set_label(if is_fr { "Exporter SRT" } else { "Export SRT" });
            }
            if let Some(b) = vw.upgrade() {
                b.set_label(if is_fr {
                    "Exporter WebVTT"
                } else {
                    "Export WebVTT"
                });
            }
        });
    }
    let init_has_cues = !extract_transcript_words(&session.doc.borrow()).is_empty()
        || !raw_caption_cues(&session.doc.borrow(), &init_cs).is_empty();
    export_srt_btn.set_sensitive(init_has_cues);
    export_vtt_btn.set_sensitive(init_has_cues);
    wire_subtitle_export_button(
        &export_srt_btn,
        SubtitleFormat::Srt,
        Rc::clone(&session.doc),
        Rc::clone(&locale),
        export_status_lbl.clone(),
    );
    wire_subtitle_export_button(
        &export_vtt_btn,
        SubtitleFormat::Vtt,
        Rc::clone(&session.doc),
        Rc::clone(&locale),
        export_status_lbl.clone(),
    );
    export_row.append(&export_srt_btn);
    export_row.append(&export_vtt_btn);
    page.append(&export_row);
    page.append(&export_status_lbl);

    (
        page,
        CaptionsControls {
            info_box,
            style_buttons,
            anchor_buttons,
            inset_y_lbl,
            inset_y_scale,
            inset_x_scale,
            font_size_scale,
            bold_sw,
            bg_sw,
            opacity_scale,
            display_lang_lbl,
            revert_lang_btn,
            delete_tr_btn,
            export_srt_btn,
            export_vtt_btn,
        },
    )
}

/// Convert a 0..100 UI percentage slider into the canonical 0.0..1.0 scalar expected by
/// `openscreen_core::scene` (`backgroundBlur`, `motionBlurAmount`).
pub(crate) fn pct_to_unit_scalar(pct: f64) -> f64 {
    (pct / 100.0).clamp(0.0, 1.0)
}

/// Convert a canonical 0.0..1.0 document scalar into a 0..100 UI slider percentage,
/// transparently normalizing legacy pre-fix projects that stored `> 1.0` percentages.
pub(crate) fn unit_scalar_to_pct(raw: f64) -> f64 {
    if raw > 1.0 {
        raw.clamp(0.0, 100.0)
    } else {
        (raw * 100.0).clamp(0.0, 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_number_takes_a_comma_or_a_point() {
        assert_eq!(typed_number(" 1,125 "), Some(1.125));
        assert_eq!(typed_number("2.5"), Some(2.5));
        assert_eq!(typed_number("fast"), None);
    }
    use openscreen_core::document::{create_empty_document, AxcutZoomRegion, ZoomFocus};

    #[test]
    fn removing_one_of_two_dual_frames_extends_previous_layout_and_keeps_later_changes() {
        use openscreen_core::document::{AxcutClip, RegionOrigin};
        use openscreen_core::layout_regions::add_layout_change;

        let mut initial = create_empty_document("layout", "Layout", "2026-01-01T00:00:00Z");
        initial.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(18.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 18.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        let doc = add_layout_change(&initial, 2.0, LayoutPreset::DualFrame);
        let doc = add_layout_change(&doc, 6.0, LayoutPreset::CameraOnly);
        let doc = add_layout_change(&doc, 12.0, LayoutPreset::DualFrame);
        let original = doc.layout_regions.as_ref().unwrap();
        assert_eq!(original.len(), 4);
        let session = EditSession::new(
            Rc::new(RefCell::new(doc.clone())),
            Rc::new(RefCell::new(CommandHistory::new(10))),
            Rc::new(|| {}),
        );
        assert!(session.remove_layout_change(&original[1].id));
        let after = session.doc.borrow().layout_regions.clone().unwrap();
        assert_eq!(after[0].end_ms, 6000.0);
        assert_eq!(after[0].source_end_sec, Some(6.0));
        assert_eq!(after[1..], original[2..]);
        assert!(!session.remove_layout_change(&original[1].id));
        session
            .history
            .borrow_mut()
            .undo(&mut session.doc.borrow_mut());
        assert_eq!(*session.doc.borrow(), doc);
    }

    #[test]
    fn zoom_preset_change_and_reentrant_callback_never_panics_refcell() {
        let mut initial = create_empty_document("z_test", "Zoom Safety", "2026-01-01T00:00:00Z");
        initial.zoom_ranges.push(AxcutZoomRegion {
            id: "zoom_1".into(),
            start_ms: 0.0,
            end_ms: 2000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            depth: 2,
            focus: ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: None,
            rotation_preset: None,
            custom_scale: None,
            source: None,
            hide_cursor: None,
        });
        let doc = Rc::new(RefCell::new(initial));
        let history = Rc::new(RefCell::new(CommandHistory::new(20)));
        let callback_count = Rc::new(Cell::new(0usize));

        // Simulate `app.rs:307` (`doc_ref.borrow().clone()`) running inside `on_doc_changed`
        // AND re-entrantly reading history while a Zoom preset changes to 3.5× (depth = 5).
        let doc_for_cb = Rc::clone(&doc);
        let hist_for_cb = Rc::clone(&history);
        let count_for_cb = Rc::clone(&callback_count);
        let on_doc_changed: Rc<dyn Fn()> = Rc::new(move || {
            let snap = doc_for_cb.borrow().clone();
            let _can_undo = hist_for_cb.borrow().can_undo();
            assert!(!snap.zoom_ranges.is_empty());
            count_for_cb.set(count_for_cb.get() + 1);
        });

        let session = EditSession::new(Rc::clone(&doc), Rc::clone(&history), on_doc_changed);

        // Transition 1.5× -> 3.5× (depth 5), mimicking clicking `3.5×` toggle button
        assert!(session.commit("Zoom level", |d| {
            if let Some(z) = d.zoom_ranges.iter_mut().find(|z| z.id == "zoom_1") {
                z.depth = 5;
                z.custom_scale = None;
                true
            } else {
                false
            }
        }));
        assert_eq!(doc.borrow().zoom_ranges[0].depth, 5);
        assert_eq!(effective_zoom_scale(5, None), 3.5);
        assert_eq!(callback_count.get(), 1);
        assert!(history.borrow().can_undo());

        // Programmatic sync guard prevents re-entrant mutations during sibling toggle deactivation
        session.with_sync_guard(|| {
            assert!(!session.commit("Spurious re-entrant toggle", |d| {
                d.zoom_ranges[0].depth = 2;
                true
            }));
        });
        assert_eq!(doc.borrow().zoom_ranges[0].depth, 5);
        assert_eq!(callback_count.get(), 1);

        // Undo reverts 3.5× back to 1.5×
        assert!(history.borrow_mut().undo(&mut doc.borrow_mut()).is_some());
        assert_eq!(doc.borrow().zoom_ranges[0].depth, 2);
    }

    #[test]
    fn composition_edits_push_undo_history_and_revert_cleanly() {
        let doc = Rc::new(RefCell::new(create_empty_document(
            "comp_undo",
            "Composition Undo",
            "2026-01-01T00:00:00Z",
        )));
        let history = Rc::new(RefCell::new(CommandHistory::new(20)));
        let doc_cb = Rc::clone(&doc);
        let session = EditSession::new(
            Rc::clone(&doc),
            Rc::clone(&history),
            Rc::new(move || {
                let _ = doc_cb.borrow().clone();
            }),
        );

        assert!(session.commit("Change wallpaper", |d| {
            set_legacy_editor_field(
                d,
                "wallpaper",
                serde_json::json!("/wallpapers/wallpaper1.jpg"),
            );
            true
        }));
        assert!(session.commit_slider("Blur background", |d| {
            set_legacy_editor_field(
                d,
                "backgroundBlur",
                serde_json::json!(pct_to_unit_scalar(58.0)),
            );
            true
        }));
        assert!(session.commit("Change frame", |d| {
            set_legacy_editor_field(d, "frame", serde_json::json!("laptop"));
            true
        }));
        assert_eq!(
            doc.borrow().legacy_editor.as_ref().unwrap()["frame"],
            "laptop"
        );

        assert!(history.borrow_mut().undo(&mut doc.borrow_mut()).is_some());
        assert!(doc
            .borrow()
            .legacy_editor
            .as_ref()
            .unwrap()
            .get("frame")
            .is_none());
        assert!(history.borrow_mut().undo(&mut doc.borrow_mut()).is_some());
        assert!(doc
            .borrow()
            .legacy_editor
            .as_ref()
            .unwrap()
            .get("backgroundBlur")
            .is_none());
        assert!(history.borrow_mut().undo(&mut doc.borrow_mut()).is_some());
        assert!(doc.borrow().legacy_editor.is_none());
    }

    #[test]
    fn doc_has_cursor_detects_sidecar_and_legacy_telemetry() {
        let mut doc = create_empty_document("cur_det", "Cursor Detect", "2026-01-01T00:00:00Z");
        assert!(!doc_has_cursor(&doc));

        set_legacy_editor_field(&mut doc, "hasCursor", serde_json::json!(true));
        assert!(doc_has_cursor(&doc));
        remove_legacy_editor_field(&mut doc, "hasCursor");
        assert!(!doc_has_cursor(&doc));

        let tmp = std::env::temp_dir().join(format!(
            "openscreen_insp_cur_{}",
            openscreen_core::store::next_unique_id("t")
        ));
        let _ = std::fs::create_dir_all(&tmp);
        let vid = tmp.join("clip.mp4");
        let sidecar = tmp.join("clip.mp4.cursor.json");
        std::fs::write(&vid, b"stub").unwrap();
        std::fs::write(&sidecar, r#"{"samples":[{"timeMs":0,"cx":0.5,"cy":0.5}]}"#).unwrap();
        doc.assets.push(openscreen_core::document::AxcutAsset {
            id: "a1".into(),
            kind: openscreen_core::document::AssetKind::Video,
            label: "clip.mp4".into(),
            original_path: vid.to_string_lossy().into_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(5.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        assert!(doc_has_cursor(&doc));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn webcam_onnx_background_and_crop_pan_zoom_reset_roundtrip() {
        let mut doc = create_empty_document("cam_ops", "Camera Ops", "2026-01-01T00:00:00Z");
        assert_eq!(read_webcam_bg_mode(&doc), "none");
        assert!((read_webcam_blur_pct(&doc) - 50.0).abs() < 1e-6);

        set_legacy_editor_field(&mut doc, "webcamBackgroundMode", serde_json::json!("blur"));
        set_legacy_editor_field(&mut doc, "webcamBlurIntensity", serde_json::json!(0.75));
        assert_eq!(read_webcam_bg_mode(&doc), "blur");
        assert!((read_webcam_blur_pct(&doc) - 75.0).abs() < 1e-6);

        set_legacy_editor_field(
            &mut doc,
            "webcamBackgroundMode",
            serde_json::json!("custom"),
        );
        set_legacy_editor_field(&mut doc, "webcamWallpaper", serde_json::json!("#3b82f6"));
        assert_eq!(read_webcam_bg_mode(&doc), "custom");
        assert_eq!(read_webcam_wallpaper(&doc), "#3b82f6");

        let zoomed = zoom_webcam_crop(FULL_FRAME, 2.0);
        assert!((zoomed.width - 0.5).abs() < 1e-6);
        assert!((zoomed.x - 0.25).abs() < 1e-6);
        assert!(is_webcam_cropped(zoomed));

        let panned = pan_webcam_crop(zoomed, 0.2, -0.1, false);
        assert!((panned.x - 0.45).abs() < 1e-6);
        assert!((panned.y - 0.15).abs() < 1e-6);

        let resized = resize_webcam_crop_corner(panned, WebcamCropDragMode::Se, 0.1, 0.1, false);
        assert!((WEBCAM_MIN_CROP_SIZE..=1.0).contains(&resized.width));

        write_webcam_crop(&mut doc, panned);
        let reloaded = read_webcam_crop(&doc);
        assert!((reloaded.x - panned.x).abs() < 1e-6);
        assert!((reloaded.width - panned.width).abs() < 1e-6);

        write_webcam_crop(&mut doc, FULL_FRAME);
        assert!(!is_webcam_cropped(read_webcam_crop(&doc)));
    }

    #[test]
    fn cursor_types_override_syncs_cursor_as_arrow_and_legacy_fallback() {
        let mut doc = create_empty_document("cur_ty", "Cursor Types", "2026-01-01T00:00:00Z");
        let all_types = effective_cursor_types(&doc);
        assert!(all_types.iter().any(|t| t == "pointer"));
        assert!(all_types.iter().any(|t| t == "text"));

        // Legacy `cursorAlwaysArrow: true` reads as all types overridden
        set_legacy_editor_field(&mut doc, "cursorAlwaysArrow", serde_json::json!(true));
        assert_eq!(
            read_cursor_as_arrow(&doc, &all_types).len(),
            all_types.len()
        );

        // Restoring `pointer` switches to explicit `cursorAsArrow` and clears `cursorAlwaysArrow`
        assert!(set_cursor_type_as_arrow(
            &mut doc, "pointer", false, &all_types
        ));
        let after = read_cursor_as_arrow(&doc, &all_types);
        assert!(!after.iter().any(|t| t == "pointer"));
        assert!(after.iter().any(|t| t == "text"));
        assert_eq!(
            doc.legacy_editor
                .as_ref()
                .and_then(|v| v.get("cursorAlwaysArrow"))
                .and_then(|v| v.as_bool()),
            Some(false)
        );
    }

    #[test]
    fn caption_translation_batches_and_srt_vtt_export_work_end_to_end() {
        let mut doc = create_empty_document("cap_tr", "Captions Test", "2026-01-01T00:00:00Z");
        doc.assets.push(openscreen_core::document::AxcutAsset {
            id: "a1".into(),
            kind: openscreen_core::document::AssetKind::Video,
            label: "Demo".into(),
            original_path: "demo.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(6.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline
            .clips
            .push(openscreen_core::document::AxcutClip {
                id: "c1".into(),
                asset_id: "a1".into(),
                source_start_sec: 0.0,
                source_end_sec: Some(6.0),
                timeline_start_sec: 0.0,
                timeline_end_sec: 6.0,
                word_refs: Vec::new(),
                origin: openscreen_core::document::RegionOrigin::User,
                reason: "Main".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
        doc.transcripts.push(AxcutTranscript {
            asset_id: "a1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![openscreen_core::document::AxcutTranscriptSegment {
                id: "seg1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.5,
                end_sec: 2.5,
                text: "Hello world".into(),
                word_ids: vec!["w1".into(), "w2".into()],
            }],
            words: vec![
                openscreen_core::document::AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w1".into(),
                    segment_id: "seg1".into(),
                    start_sec: 0.5,
                    end_sec: 1.4,
                    text: "Hello".into(),
                    original_text: None,
                    source: None,
                },
                openscreen_core::document::AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w2".into(),
                    segment_id: "seg1".into(),
                    start_sec: 1.5,
                    end_sec: 2.5,
                    text: "world".into(),
                    original_text: None,
                    source: None,
                },
            ],
        });

        let (batches, already) = collect_untranslated_caption_batches(&doc, "fr");
        assert_eq!(already, 0);
        assert_eq!(batches.len(), 1);
        assert_eq!(
            batches[0].segments,
            vec![("seg1".to_string(), "Hello world".to_string())]
        );

        let mut translated = BTreeMap::new();
        translated.insert("seg1".to_string(), "Bonjour le monde".to_string());
        write_caption_translation(
            &mut doc,
            "fr",
            "Français",
            "a1",
            translated,
            Some("gpt-4o".into()),
        );

        let (batches2, already2) = collect_untranslated_caption_batches(&doc, "fr");
        assert!(batches2.is_empty());
        assert_eq!(already2, 1);

        let srt = format_subtitle_file(&doc, Some("fr"), SubtitleFormat::Srt);
        assert!(srt.contains("Bonjour le monde"));
        let vtt = format_subtitle_file(&doc, Some("fr"), SubtitleFormat::Vtt);
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("Bonjour le monde"));
    }

    #[test]
    fn blur_and_motion_blur_scalars_stay_canonical_zero_to_one() {
        assert!((pct_to_unit_scalar(0.0) - 0.0).abs() < 1e-9);
        assert!((pct_to_unit_scalar(50.0) - 0.5).abs() < 1e-9);
        assert!((pct_to_unit_scalar(100.0) - 1.0).abs() < 1e-9);
        assert!((pct_to_unit_scalar(140.0) - 1.0).abs() < 1e-9);
        assert!((pct_to_unit_scalar(-10.0) - 0.0).abs() < 1e-9);

        // Canonical 0..1 values convert back to 0..100% UI slider percentages.
        assert!((unit_scalar_to_pct(0.0) - 0.0).abs() < 1e-9);
        assert!((unit_scalar_to_pct(0.5) - 50.0).abs() < 1e-9);
        assert!((unit_scalar_to_pct(0.58) - 58.0).abs() < 1e-9);
        assert!((unit_scalar_to_pct(1.0) - 100.0).abs() < 1e-9);
        // Legacy pre-fix files (>1.0) still display cleanly without 100x blowup.
        assert!((unit_scalar_to_pct(50.0) - 50.0).abs() < 1e-9);

        let mut doc = create_empty_document("blur_unit", "Blur Unit", "2026-01-01T00:00:00Z");
        set_legacy_editor_field(
            &mut doc,
            "backgroundBlur",
            serde_json::json!(pct_to_unit_scalar(50.0)),
        );
        set_legacy_editor_field(
            &mut doc,
            "motionBlurAmount",
            serde_json::json!(pct_to_unit_scalar(40.0)),
        );
        let scene = openscreen_core::scene::build_scene_description(
            &doc,
            openscreen_core::scene::SceneOutput {
                width: 1280,
                height: 720,
                fps: Some(60.0),
            },
        );
        assert!((scene.effects.blur - 0.5).abs() < 1e-4);
        assert!((scene.effects.motion_blur - 0.4).abs() < 1e-4);
    }

    #[test]
    fn ssot_catalogs_and_style_math_match_shared_crates() {
        let cat_grads: Vec<&str> = openscreen_app::catalogs::GRADIENT_PRESETS
            .iter()
            .map(|g| g.css)
            .collect();
        assert_eq!(GRADIENT_PRESETS, cat_grads.as_slice());

        let cat_solids: Vec<&str> = openscreen_app::catalogs::SOLID_COLOR_PRESETS
            .iter()
            .map(|&(hex, _)| hex)
            .collect();
        assert_eq!(SOLID_COLOR_PRESETS, cat_solids.as_slice());

        assert_eq!(
            ASPECT_RATIO_PRESETS,
            openscreen_app::catalogs::FIXED_ASPECT_RATIO_PRESETS
        );
        assert_eq!(WALLPAPER_ORDER.len(), 18);
        assert_eq!(WALLPAPER_ORDER[0], 11);
        assert_eq!(ShadowLevelKind::None.intensity(), 0.0);
        assert_eq!(ShadowLevelKind::Light.intensity(), 0.3);
        assert_eq!(ShadowLevelKind::Medium.intensity(), 0.6);
        assert_eq!(ShadowLevelKind::Strong.intensity(), 0.9);
        assert_eq!(DEFAULT_STYLE_RANGES.screen_roundness_px_max, 64);
        assert_eq!(DEFAULT_STYLE_RANGES.screen_roundness_px_default, 40);
        assert_eq!(DEFAULT_STYLE_RANGES.cam_size_pct_min, 15);
        assert_eq!(DEFAULT_STYLE_RANGES.cam_size_pct_max, 60);
        assert_eq!(DEFAULT_STYLE_RANGES.cam_size_pct_default, 40);
        assert_eq!(WEBCAM_MIN_CROP_SIZE, 0.15);

        // Verify free-aspect resize allows independent width/height instead of forcing square.
        let free = resize_webcam_crop_corner(FULL_FRAME, WebcamCropDragMode::Se, -0.4, -0.1, false);
        assert!((free.width - 0.6).abs() < 1e-6);
        assert!((free.height - 0.9).abs() < 1e-6);

        // Verify no-webcam-notice and webcam crop preview state helpers react to camera_track presence.
        let mut cam_doc = create_empty_document("cam_chk", "Cam Check", "2026-01-01T00:00:00Z");
        assert!(!doc_has_camera_track(&cam_doc));
        assert_eq!(
            resolve_webcam_crop_preview_state(false, doc_has_camera_track(&cam_doc)),
            WebcamCropPreviewState::NoWebcam
        );
        cam_doc.assets.push(openscreen_core::document::AxcutAsset {
            id: "a_cam".into(),
            kind: openscreen_core::document::AssetKind::Video,
            label: "Screen+Cam".into(),
            original_path: "/tmp/screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(5.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: Some(openscreen_core::document::AxcutCameraTrack {
                source_path: "/tmp/camera.mp4".into(),
                offset_ms: 0,
                visible: true,
                ..Default::default()
            }),
        });
        cam_doc.timeline.clips.push(openscreen_core::document::AxcutClip {
            id: "c_cam".into(),
            asset_id: "a_cam".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(5.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 5.0,
            word_refs: Vec::new(),
            origin: openscreen_core::document::RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        assert!(doc_has_camera_track(&cam_doc));
        assert_eq!(
            resolve_webcam_crop_preview_state(false, doc_has_camera_track(&cam_doc)),
            WebcamCropPreviewState::Loading
        );
        assert_eq!(
            resolve_webcam_crop_preview_state(true, doc_has_camera_track(&cam_doc)),
            WebcamCropPreviewState::LiveFrame
        );

        // Verify webcam roundness defaults match `openscreen_core::scene` (no 100% desync).
        assert_eq!(default_webcam_roundness_for_shape("circle"), 1.0);
        assert_eq!(
            default_webcam_roundness_for_shape("square"),
            style_math::DEFAULT_WEBCAM_ROUNDNESS_SQUARE
        );
        assert_eq!(
            default_webcam_roundness_for_shape("rectangle"),
            style_math::DEFAULT_WEBCAM_ROUNDNESS_RECTANGLE
        );
        assert_eq!(
            default_webcam_roundness_for_shape("original"),
            style_math::DEFAULT_WEBCAM_ROUNDNESS_RECTANGLE
        );
    }
}
