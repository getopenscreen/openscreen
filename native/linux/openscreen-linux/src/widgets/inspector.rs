//! `FloatingInspector` matching v2.5.0 / V3 right panel + 6-icon rail:
//! 1. Composition (`Effects`): Image / Gradient / Color `GtkStack`, Animation, Blur, Format,
//!    Recording fill, Frame + Light/Dark theme, Shadow, Padding, Roundness, Motion blur (all undoable)
//! 2. Camera (`Layout`): 5 layout presets, Mirror, Shrink on zoom, Shadow, Camera shape
//!    (`Square`/`Original`, Roundness, 9-anchor Position), Size, Real decoded Webcam crop
//! 3. Audio (`Audio`): Output level, Mute recording, Reset audio (resets both level & mute)
//! 4. Cursor (`Cursor`): Show cursor, Auto-hide, Cursor style sprites, 3D cursor, Size,
//!    Smoothing, Motion blur, Click bounce, Click impact, Always arrow, Auto-zoom
//! 5. Transcript (`TranscriptPaneWidget`)
//! 6. Captions: Enable captions, Style presets, 6-anchor Position + insets, Customize
//!    (font size, bold, color, plate), Language & Translate
//! + Full Region Selection Inspectors (`Zoom`, `Speed`, `Trim`, `Annotation`, `Clip`, `AudioTrack`, `LayoutRegion`)
//!   with zero `RefCell` borrow-across-callback hazards.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::settings_store::{PersistedNativeSettings, CURSOR_THEME_IDS};
use openscreen_core::captions::{
    apply_named_caption_style, read_caption_settings, write_caption_settings,
};
use openscreen_core::commands::CommandHistory;
use openscreen_core::document::{
    AnnotationType, ArrowDirection, AxcutClipCropRegion, AxcutDocument, BlurData, BlurShape,
    BlurType, FigureData, LayoutPreset, Rotation3DPreset, TextAnimationKind, ZoomFocusMode,
};
use openscreen_core::scene::effective_zoom_scale;
use openscreen_core::timeline::pills;

use crate::ai_client::resolve_provider_auth;
use crate::gpu_surface::{
    paint_linear_gradient, parse_hex_rgb, parse_linear_gradient_spec, resolve_wallpaper_path,
};
use crate::i18n::{LocaleCatalog, LocaleRegistry};
use crate::icons::{cursor_sprite_image, lucide_image};
use crate::secrets_linux::LinuxSecretServiceStore;
use crate::ui_state::{
    display_crop, extract_transcript_words, is_recording_muted, remove_legacy_editor_field,
    set_clip_crop_region, set_legacy_editor_field, InspectorFacet, TimelineSelection, FULL_FRAME,
};
use crate::video_player::DecodedFrame;
use crate::widgets::timeline::{Tool, ToolCallback};
use crate::widgets::transcript::TranscriptPaneWidget;

const GRADIENT_PRESETS: &[&str] = &[
    "linear-gradient(135deg, #0f172a, #1e3a8a)",
    "linear-gradient(135deg, #10b981, #06b6d4)",
    "linear-gradient(135deg, #6366f1, #ec4899)",
    "linear-gradient(135deg, #f97316, #ef4444)",
    "linear-gradient(135deg, #f59e0b, #ec4899)",
    "linear-gradient(135deg, #0ea5e9, #6366f1)",
    "linear-gradient(135deg, #14b8a6, #3b82f6)",
    "linear-gradient(135deg, #a855f7, #3b82f6)",
    "linear-gradient(135deg, #18181b, #3f3f46)",
    "linear-gradient(135deg, #fb7185, #fb923c)",
    "linear-gradient(135deg, #22c55e, #eab308)",
    "linear-gradient(135deg, #312e81, #7c3aed)",
];

const SOLID_COLOR_PRESETS: &[&str] = &[
    "#0f172a", "#18181b", "#1e293b", "#334155", "#64748b", "#cbd5e1", "#f8fafc", "#ffffff",
    "#ef4444", "#f97316", "#eab308", "#10b981", "#06b6d4", "#3b82f6", "#6366f1", "#ec4899",
];

const ANNOTATION_COLORS: &[&str] = &[
    "#ffffff", "#000000", "#ef4444", "#f97316", "#eab308", "#10b981", "#3b82f6", "#a855f7",
];

const CAPTION_TEXT_COLORS: &[&str] = &[
    "#ffffff", "#fde047", "#111111", "#10b981", "#38bdf8", "#f472b6",
];

const CAPTION_TRANSLATE_TARGETS: &[(&str, &str)] = &[
    ("", "Original (transcript)"),
    ("en", "English"),
    ("fr", "Français"),
    ("es", "Español"),
    ("de", "Deutsch"),
    ("it", "Italiano"),
    ("pt-BR", "Português (Brasil)"),
    ("ja-JP", "日本語"),
    ("ko-KR", "한국어"),
    ("zh-CN", "简体中文"),
    ("ar", "العربية"),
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
            last_slider_undo: Rc::new(RefCell::new(None)),
        }
    }

    fn commit(&self, label: &str, mutate: impl FnOnce(&mut AxcutDocument) -> bool) -> bool {
        if self.syncing.get() {
            return false;
        }
        let before = self.doc.borrow().clone();
        let mut next = before.clone();
        if !mutate(&mut next) || next == before {
            return false;
        }
        {
            *self.doc.borrow_mut() = next;
            self.history.borrow_mut().push_snapshot(label, before);
            *self.last_slider_undo.borrow_mut() = None;
        }
        (self.on_doc_changed)();
        true
    }

    fn commit_slider(&self, label: &str, mutate: impl FnOnce(&mut AxcutDocument) -> bool) -> bool {
        if self.syncing.get() {
            return false;
        }
        let before = self.doc.borrow().clone();
        let mut next = before.clone();
        if !mutate(&mut next) || next == before {
            return false;
        }
        {
            let now = Instant::now();
            let coalesce = self.last_slider_undo.borrow().as_ref().is_some_and(|(l, t)| {
                l == label && now.duration_since(*t) < Duration::from_millis(550)
            });
            *self.doc.borrow_mut() = next;
            if !coalesce {
                self.history.borrow_mut().push_snapshot(label, before);
            }
            *self.last_slider_undo.borrow_mut() = Some((label.to_string(), now));
        }
        (self.on_doc_changed)();
        true
    }

    fn with_sync_guard(&self, f: impl FnOnce()) {
        let prev = self.syncing.replace(true);
        f();
        self.syncing.set(prev);
    }
}

struct EffectsControls {
    tab_img: gtk4::ToggleButton,
    tab_grad: gtk4::ToggleButton,
    tab_col: gtk4::ToggleButton,
    bg_stack: gtk4::Stack,
    bg_motion_blur_box: gtk4::Box,
    wallpaper_buttons: Vec<(String, gtk4::Button)>,
    gradient_buttons: Vec<(String, gtk4::Button)>,
    color_buttons: Vec<(String, gtk4::Button)>,
    anim_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    blur_scale: gtk4::Scale,
    format_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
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
}

struct LayoutControls {
    preset_name_lbl: gtk4::Label,
    preset_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    mirror_sw: gtk4::Switch,
    shrink_sw: gtk4::Switch,
    shadow_buttons: Vec<(f64, gtk4::ToggleButton)>,
    shape_square: gtk4::ToggleButton,
    shape_original: gtk4::ToggleButton,
    roundness_scale: gtk4::Scale,
    anchor_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    size_scale: gtk4::Scale,
    crop_box: gtk4::DrawingArea,
    no_webcam_text: Rc<RefCell<String>>,
}

struct AudioControls {
    gain_scale: gtk4::Scale,
    mute_sw: gtk4::Switch,
}

struct CursorControls {
    show_sw: gtk4::Switch,
    auto_hide_sw: gtk4::Switch,
    always_arrow_sw: gtk4::Switch,
    model3d_sw: gtk4::Switch,
    impact_sw: gtk4::Switch,
    theme_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    bounce_buttons: Vec<(f64, gtk4::ToggleButton)>,
    size_scale: gtk4::Scale,
    smooth_scale: gtk4::Scale,
    blur_scale: gtk4::Scale,
}

struct CaptionsControls {
    info_box: gtk4::Box,
    style_buttons: Vec<(&'static str, gtk4::ToggleButton)>,
    anchor_buttons: Vec<(&'static str, &'static str, gtk4::ToggleButton)>,
    inset_y_scale: gtk4::Scale,
    inset_x_scale: gtk4::Scale,
    font_size_scale: gtk4::Scale,
    bold_sw: gtk4::Switch,
    bg_sw: gtk4::Switch,
    opacity_scale: gtk4::Scale,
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
    effects_controls: EffectsControls,
    layout_controls: LayoutControls,
    audio_controls: AudioControls,
    cursor_controls: CursorControls,
    captions_controls: CaptionsControls,
    pub facet_buttons: Vec<(InspectorFacet, gtk4::ToggleButton)>,
    pub active_facet: Rc<RefCell<InspectorFacet>>,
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
        } = deps;

        let session = EditSession::new(Rc::clone(&doc), Rc::clone(&history), Rc::clone(&on_doc_changed));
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
        body_box.set_hexpand(false);
        body_box.set_vexpand(true);
        body_box.set_margin_top(12);
        body_box.set_margin_bottom(12);
        body_box.set_margin_start(12);
        body_box.set_margin_end(12);

        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);
        stack.set_hexpand(false);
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
        let (audio_page, audio_controls) =
            build_audio_page(&catalog_snap, &locale_reg, session.clone(), Rc::clone(&on_toggle_mute));
        stack.add_named(&wrap_scroll(&audio_page), Some(InspectorFacet::Audio.id()));

        // Facet 4: Cursor + Auto-zoom
        let (cursor_page, cursor_controls) =
            build_cursor_page(&catalog_snap, &locale_reg, session.clone(), on_tool);
        stack.add_named(&wrap_scroll(&cursor_page), Some(InspectorFacet::Cursor.id()));

        // Facet 5: Transcript V3
        stack.add_named(&transcript_pane.root, Some(InspectorFacet::Transcript.id()));

        // Facet 6: Captions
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
        stack.add_named(&wrap_scroll(&captions_page), Some(InspectorFacet::Captions.id()));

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

        // Right-edge 6-facet vertical rail (icon 6 = CC / Captions!)
        let rail = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        rail.add_css_class("openscreen-rail");
        rail.set_size_request(52, 262);
        rail.set_valign(gtk4::Align::Start);
        let active_facet = Rc::new(RefCell::new(InspectorFacet::Effects));
        let mut facet_buttons = Vec::new();
        let mut first_btn: Option<gtk4::ToggleButton> = None;

        for facet in InspectorFacet::ALL {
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
            {
                let stack_ref = stack.clone();
                let card_ref = card_frame.clone();
                let af_ref = Rc::clone(&active_facet);
                let cb = Rc::clone(&on_facet_selected);
                btn.connect_toggled(move |b| {
                    if b.is_active() {
                        *af_ref.borrow_mut() = facet;
                        stack_ref.set_visible_child_name(facet.id());
                        card_ref.set_width_request(if facet == InspectorFacet::Transcript {
                            456
                        } else {
                            316
                        });
                        cb(facet);
                    }
                });
            }
            rail.append(&btn);
            facet_buttons.push((facet, btn));
        }

        root.append(&card_frame);
        root.append(&rail);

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
            effects_controls,
            layout_controls,
            audio_controls,
            cursor_controls,
            captions_controls,
            facet_buttons,
            active_facet,
            active_selection: Rc::new(RefCell::new(None)),
            session,
            locale,
            locale_reg,
            on_clear_selection,
            on_open_edit_clip,
        };
        let initial_doc = widget.session.doc.borrow().clone();
        widget.sync_from_doc(&initial_doc);
        widget
    }

    pub fn apply_locale(&self, catalog: &LocaleCatalog) {
        self.locale_reg.apply(catalog);
        self.transcript_pane.apply_locale();
        let doc = self.session.doc.borrow().clone();
        let preset = read_camera_preset(&doc);
        self.layout_controls
            .preset_name_lbl
            .set_text(&camera_preset_label(catalog, &preset));
        *self.layout_controls.no_webcam_text.borrow_mut() =
            catalog.t_or("settings.layout.noWebcam", "No webcam");
        self.layout_controls.crop_box.queue_draw();
        let cur_sel = self.active_selection.borrow().clone();
        if cur_sel.is_some() {
            self.show_selection(cur_sel.as_ref());
        }
    }

    pub fn queue_webcam_crop_redraw(&self) {
        self.layout_controls.crop_box.queue_draw();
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
            self.sync_effects_controls(doc);
            self.sync_layout_controls(doc);
            self.sync_audio_controls(doc);
            self.sync_cursor_controls(doc);
            self.sync_captions_controls(doc);
        });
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

        // Sync background tab only when wallpaper kind clearly disagrees with visible stack
        let is_color = wp.starts_with('#');
        let is_grad = wp.starts_with("linear-gradient")
            || le.and_then(|m| m.get("wallpaperGradient")).is_some();
        if is_color && !self.effects_controls.tab_col.is_active() {
            self.effects_controls.tab_col.set_active(true);
            self.effects_controls.bg_stack.set_visible_child_name("color");
            self.effects_controls.bg_motion_blur_box.set_visible(false);
        } else if is_grad && !is_color && !self.effects_controls.tab_grad.is_active() {
            self.effects_controls.tab_grad.set_active(true);
            self.effects_controls.bg_stack.set_visible_child_name("gradient");
            self.effects_controls.bg_motion_blur_box.set_visible(true);
        } else if !is_color && !is_grad && !self.effects_controls.tab_img.is_active() {
            self.effects_controls.tab_img.set_active(true);
            self.effects_controls.bg_stack.set_visible_child_name("image");
            self.effects_controls.bg_motion_blur_box.set_visible(true);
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
            .unwrap_or(0.0)
            .clamp(0.0, 100.0);
        if (self.effects_controls.blur_scale.value() - blur).abs() > 0.25 {
            self.effects_controls.blur_scale.set_value(blur);
        }

        let fmt = le
            .and_then(|m| m.get("aspectRatio"))
            .and_then(|v| v.as_str())
            .unwrap_or("auto");
        for &(val, ref btn) in &self.effects_controls.format_buttons {
            if val == fmt && !btn.is_active() {
                btn.set_active(true);
            }
        }
        let show_rec_fill = !matches!(fmt, "auto" | "native");
        self.effects_controls.recording_box.set_visible(show_rec_fill);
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
            .unwrap_or(0.5);
        for &(val, ref btn) in &self.effects_controls.shadow_buttons {
            if (shadow - val).abs() < 0.12 && !btn.is_active() {
                btn.set_active(true);
            }
        }

        let pad = le
            .and_then(|m| m.get("padding"))
            .and_then(|v| v.as_f64())
            .unwrap_or(45.0)
            .clamp(0.0, 100.0);
        if (self.effects_controls.pad_scale.value() - pad).abs() > 0.25 {
            self.effects_controls.pad_scale.set_value(pad);
        }
        let rad = le
            .and_then(|m| m.get("borderRadius"))
            .and_then(|v| v.as_f64())
            .unwrap_or(12.0)
            .clamp(0.0, 48.0);
        if (self.effects_controls.rad_scale.value() - rad).abs() > 0.25 {
            self.effects_controls.rad_scale.set_value(rad);
        }
        let mb = le
            .and_then(|m| m.get("motionBlurAmount"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .clamp(0.0, 100.0);
        if (self.effects_controls.mb_scale.value() - mb).abs() > 0.25 {
            self.effects_controls.mb_scale.set_value(mb);
        }
    }

    fn sync_layout_controls(&self, doc: &AxcutDocument) {
        let le = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
        let preset = read_camera_preset(doc);
        let cat = self.locale.borrow();
        self.layout_controls
            .preset_name_lbl
            .set_text(&camera_preset_label(&cat, &preset));
        drop(cat);
        for &(val, ref btn) in &self.layout_controls.preset_buttons {
            if val == preset && !btn.is_active() {
                btn.set_active(true);
            }
        }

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
            .unwrap_or(0.5);
        for &(val, ref btn) in &self.layout_controls.shadow_buttons {
            if (wsh - val).abs() < 0.12 && !btn.is_active() {
                btn.set_active(true);
            }
        }
        let shape = le
            .and_then(|m| m.get("webcamMaskShape"))
            .and_then(|v| v.as_str())
            .unwrap_or("square");
        if shape == "original" {
            if !self.layout_controls.shape_original.is_active() {
                self.layout_controls.shape_original.set_active(true);
            }
        } else if !self.layout_controls.shape_square.is_active() {
            self.layout_controls.shape_square.set_active(true);
        }
        let round = le
            .and_then(|m| m.get("webcamRoundness"))
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0)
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
        }
        let size = le
            .and_then(|m| m.get("webcamSizePreset"))
            .and_then(|v| v.as_f64())
            .unwrap_or(24.0)
            .clamp(10.0, 50.0);
        if (self.layout_controls.size_scale.value() - size).abs() > 0.25 {
            self.layout_controls.size_scale.set_value(size);
        }
        self.layout_controls.crop_box.queue_draw();
    }

    fn sync_audio_controls(&self, doc: &AxcutDocument) {
        let muted = is_recording_muted(doc);
        if self.audio_controls.mute_sw.is_active() != muted {
            self.audio_controls.mute_sw.set_active(muted);
        }
        let le = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
        let db = le
            .and_then(|m| m.get("audioGainDb").or_else(|| m.get("outputGainDb")))
            .and_then(|v| v.as_f64())
            .or_else(|| {
                le.and_then(|m| m.get("audioOutputLevel"))
                    .and_then(|v| v.as_f64())
                    .map(|lvl| (lvl - 100.0) / 4.0)
            })
            .unwrap_or(0.0)
            .clamp(-24.0, 24.0);
        if (self.audio_controls.gain_scale.value() - db).abs() > 0.25 {
            self.audio_controls.gain_scale.set_value(db);
        }
    }

    pub fn sync_cursor_controls(&self, doc: &AxcutDocument) {
        let le = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
        let show = le
            .and_then(|m| m.get("cursorShow"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let auto_hide = le
            .and_then(|m| m.get("cursorAutoHide"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let always_arrow = le
            .and_then(|m| m.get("cursorAlwaysArrow"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let model3d = le
            .and_then(|m| m.get("cursorModel3d").or_else(|| m.get("cursor3d")))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let impact = le
            .and_then(|m| m.get("cursorClickImpact"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let theme = le
            .and_then(|m| m.get("cursorTheme"))
            .and_then(|v| v.as_str())
            .unwrap_or("default");
        let size = le
            .and_then(|m| m.get("cursorSize"))
            .and_then(|v| v.as_f64())
            .unwrap_or(3.6)
            .clamp(1.5, 6.0);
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
        if self.cursor_controls.auto_hide_sw.is_active() != auto_hide {
            self.cursor_controls.auto_hide_sw.set_active(auto_hide);
        }
        if self.cursor_controls.always_arrow_sw.is_active() != always_arrow {
            self.cursor_controls.always_arrow_sw.set_active(always_arrow);
        }
        if self.cursor_controls.model3d_sw.is_active() != model3d {
            self.cursor_controls.model3d_sw.set_active(model3d);
        }
        if self.cursor_controls.impact_sw.is_active() != impact {
            self.cursor_controls.impact_sw.set_active(impact);
        }
        let norm_theme = CURSOR_THEME_IDS
            .iter()
            .find(|(id, _)| *id == theme)
            .map(|(id, _)| *id)
            .unwrap_or("default");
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
        if (self.captions_controls.inset_y_scale.value() - cs.inset_y as f64).abs() > 0.25 {
            self.captions_controls.inset_y_scale.set_value(cs.inset_y as f64);
        }
        if (self.captions_controls.inset_x_scale.value() - cs.inset_x as f64).abs() > 0.25 {
            self.captions_controls.inset_x_scale.set_value(cs.inset_x as f64);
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
    }

    fn set_selection_header(&self, icon: VectorIcon, fallback_icon: &str, title: &str) {
        while let Some(ch) = self.selection_icon_box.first_child() {
            self.selection_icon_box.remove(&ch);
        }
        self.selection_icon_box
            .append(&lucide_image(icon, 16, "#8b95a3", fallback_icon));
        self.selection_label.set_text(title);
    }

    pub fn show_selection(&self, selection: Option<&TimelineSelection>) {
        *self.active_selection.borrow_mut() = selection.cloned();
        while let Some(ch) = self.selection_body.first_child() {
            self.selection_body.remove(&ch);
        }
        if *self.active_facet.borrow() == InspectorFacet::Transcript {
            self.stack.set_visible_child_name(InspectorFacet::Transcript.id());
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
            }
            self.stack.set_visible_child_name("selection");
        } else {
            let facet = *self.active_facet.borrow();
            self.stack.set_visible_child_name(facet.id());
        }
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
            if fr { "Ouvrir l'éditeur de clip…" } else { "Open Edit Clip…" },
        ));
        open_modal_btn.add_css_class("openscreen-export-btn");
        {
            let cb = Rc::clone(&self.on_open_edit_clip);
            let cid = clip_id.to_string();
            open_modal_btn.connect_clicked(move |_| cb(cid.clone()));
        }
        self.selection_body.append(&open_modal_btn);

        let turn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let label = gtk4::Label::new(Some(&cat.t_or("editor.editClipDialog.rotation", "Rotation")));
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
                AxcutClipCropRegion { x, y, width, height }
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
                sess.commit("Crop clip", |d| set_clip_crop_region(d, &cid, region, turned_now));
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
        let (cur_depth, cur_custom, cur_rot, cur_fm, cur_hide) = {
            let d = self.session.doc.borrow();
            d.zoom_ranges
                .iter()
                .find(|z| z.id == zoom_id)
                .map(|z| {
                    (
                        z.depth,
                        z.custom_scale,
                        z.rotation_preset,
                        z.focus_mode.unwrap_or(ZoomFocusMode::Manual),
                        z.hide_cursor.unwrap_or(false),
                    )
                })
                .unwrap_or((2, None, None, ZoomFocusMode::Manual, false))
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

        let cam3d_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let mut first_3d: Option<gtk4::ToggleButton> = None;
        for (icon, rot_opt, rot_lbl) in [
            (VectorIcon::Monitor, None, cat.t_or("settings.zoom.camera.off", "Off")),
            (
                VectorIcon::CircleDotDashed,
                Some(Rotation3DPreset::Orbit),
                cat.t_or("settings.zoom.camera.preset.orbit", "Orbit"),
            ),
            (
                VectorIcon::AppWindow,
                Some(Rotation3DPreset::Left),
                cat.t_or("settings.zoom.camera.preset.left", "Left"),
            ),
            (
                VectorIcon::Laptop,
                Some(Rotation3DPreset::Right),
                cat.t_or("settings.zoom.camera.preset.right", "Right"),
            ),
        ] {
            let b = gtk4::ToggleButton::new();
            b.add_css_class("openscreen-seg-btn");
            b.set_hexpand(true);
            b.set_tooltip_text(Some(&rot_lbl));
            b.set_child(Some(&lucide_image(
                icon,
                16,
                "#cbd5e1",
                "video-display-symbolic",
            )));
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
            b.connect_toggled(move |btn| {
                if !btn.is_active() {
                    return;
                }
                status_lbl.set_text(&lbl_owned);
                sess.commit("3D camera preset", |d| {
                    if let Some(z) = d.zoom_ranges.iter_mut().find(|z| z.id == zid) {
                        z.rotation_preset = rot_opt;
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
        let fm_lbl =
            gtk4::Label::new(Some(&cat.t_or("settings.zoom.focusMode.title", "Focus mode")));
        fm_lbl.add_css_class("heading");
        fm_lbl.set_xalign(0.0);
        self.selection_body.append(&fm_lbl);
        let fm_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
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

        let del_btn = gtk4::Button::with_label(
            &cat.t_or("settings.speed.deleteRegion", "Delete speed"),
        );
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
            (AnnotationType::Text, "text", "settings.annotation.typeText", "Text"),
            (AnnotationType::Figure, "arrow", "settings.annotation.typeArrow", "Arrow"),
            (AnnotationType::Blur, "blur", "settings.annotation.typeBlur", "Blur"),
            (AnnotationType::Image, "image", "settings.annotation.typeImage", "Image"),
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

        // Font size presets: 24 / 32 / 48 / 72
        let fs_lbl = gtk4::Label::new(Some(&cat.t_or("settings.annotation.size", "Size")));
        fs_lbl.add_css_class("heading");
        fs_lbl.set_xalign(0.0);
        text_page.append(&fs_lbl);
        let fs_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let mut first_fs: Option<gtk4::ToggleButton> = None;
        for sz in [24.0_f64, 32.0, 48.0, 72.0] {
            let b = gtk4::ToggleButton::with_label(&format!("{sz:.0}"));
            b.add_css_class("openscreen-seg-btn");
            b.set_hexpand(true);
            if let Some(f) = &first_fs {
                b.set_group(Some(f));
            } else {
                first_fs = Some(b.clone());
            }
            if (ann.style.font_size - sz).abs() < 4.0 {
                b.set_active(true);
            }
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            b.connect_toggled(move |btn| {
                if !btn.is_active() {
                    return;
                }
                sess.commit("Annotation font size", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        a.style.font_size = sz;
                        true
                    } else {
                        false
                    }
                });
            });
            fs_row.append(&b);
        }
        text_page.append(&fs_row);

        // Text color swatches
        let col_lbl =
            gtk4::Label::new(Some(&cat.t_or("settings.annotation.textColor", "Text color")));
        col_lbl.add_css_class("heading");
        col_lbl.set_xalign(0.0);
        text_page.append(&col_lbl);
        let col_row = build_color_swatch_row(ANNOTATION_COLORS, &ann.style.color, {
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
        let plate_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let mut first_pl: Option<gtk4::ToggleButton> = None;
        for (key, fb, val) in [
            ("settings.textPlate.none", "None", "transparent"),
            ("settings.textPlate.dark", "Dark", "rgba(0,0,0,0.78)"),
            ("settings.textPlate.light", "Light", "rgba(255,255,255,0.92)"),
        ] {
            let b = gtk4::ToggleButton::with_label(&cat.t_or(key, fb));
            b.add_css_class("openscreen-seg-btn");
            b.set_hexpand(true);
            if let Some(f) = &first_pl {
                b.set_group(Some(f));
            } else {
                first_pl = Some(b.clone());
            }
            let matches_plate = match val {
                "transparent" => {
                    ann.style.background_color == "transparent"
                        || ann.style.background_color.is_empty()
                }
                "rgba(255,255,255,0.92)" => ann.style.background_color.contains("255"),
                _ => {
                    ann.style.background_color != "transparent"
                        && !ann.style.background_color.is_empty()
                        && !ann.style.background_color.contains("255")
                }
            };
            if matches_plate {
                b.set_active(true);
            }
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            b.connect_toggled(move |btn| {
                if !btn.is_active() {
                    return;
                }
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
        }
        text_page.append(&plate_row);

        // Text animation dropdown
        let tanim_lbl = gtk4::Label::new(Some(
            &cat.t_or("settings.textAnimation.title", "Text animation"),
        ));
        tanim_lbl.add_css_class("heading");
        tanim_lbl.set_xalign(0.0);
        text_page.append(&tanim_lbl);
        let anim_specs: &[(TextAnimationKind, &str, &str)] = &[
            (TextAnimationKind::None, "settings.textAnimation.none", "None"),
            (TextAnimationKind::Fade, "settings.textAnimation.fade", "Fade"),
            (TextAnimationKind::Rise, "settings.textAnimation.rise", "Rise"),
            (TextAnimationKind::Pop, "settings.textAnimation.pop", "Pop"),
            (TextAnimationKind::SlideLeft, "settings.textAnimation.slideLeft", "Slide left"),
            (TextAnimationKind::Typewriter, "settings.textAnimation.typewriter", "Typewriter"),
            (TextAnimationKind::Pulse, "settings.textAnimation.pulse", "Pulse"),
        ];
        let anim_names: Vec<String> = anim_specs
            .iter()
            .map(|&(_, k, fb)| cat.t_or(k, fb))
            .collect();
        let anim_refs: Vec<&str> = anim_names.iter().map(String::as_str).collect();
        let anim_dd = gtk4::DropDown::from_strings(&anim_refs);
        let cur_anim = ann.style.text_animation.unwrap_or(TextAnimationKind::None);
        if let Some(pos) = anim_specs.iter().position(|&(k, _, _)| k == cur_anim) {
            anim_dd.set_selected(pos as u32);
        }
        {
            let sess = self.session.clone();
            let aid = ann_id.to_string();
            anim_dd.connect_selected_notify(move |dd| {
                let kind = anim_specs
                    .get(dd.selected() as usize)
                    .map(|&(k, _, _)| k)
                    .unwrap_or(TextAnimationKind::None);
                sess.commit("Annotation text animation", |d| {
                    if let Some(a) = d.annotations.iter_mut().find(|a| a.id == aid) {
                        a.style.text_animation = Some(kind);
                        true
                    } else {
                        false
                    }
                });
            });
        }
        text_page.append(&anim_dd);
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
        dir_grid.set_column_spacing(4);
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
        arrow_page.append(&build_color_swatch_row(ANNOTATION_COLORS, &fig.color, {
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

        let (sw_row, sw_scale) =
            make_labeled_scale_unit("Thickness", 2.0, 16.0, fig.stroke_width.clamp(2.0, 16.0), "px");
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
        let bt_lbl = gtk4::Label::new(Some(
            &cat.t_or("settings.annotation.blurType", "Blur type"),
        ));
        bt_lbl.add_css_class("heading");
        bt_lbl.set_xalign(0.0);
        blur_page.append(&bt_lbl);
        let bt_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let b_smooth = gtk4::ToggleButton::with_label(
            &cat.t_or("settings.annotation.blurTypeBlur", "Smooth"),
        );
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
        let b_oval = gtk4::ToggleButton::with_label(
            &cat.t_or("settings.annotation.blurShapeOval", "Oval"),
        );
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
        type_stack.add_named(&blur_page, Some("blur"));

        // --- Sub-panel 4: Image ---
        let img_page = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        let img_entry = gtk4::Entry::new();
        img_entry.set_placeholder_text(Some("Image path…"));
        img_entry.set_text(ann.image_content.as_deref().unwrap_or(""));
        let browse_btn = gtk4::Button::with_label(
            &cat.t_or("settings.annotation.uploadImage", "Upload image"),
        );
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
            &cat.t_or("settings.audio.outputGain", "Volume"),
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

        let del_btn = gtk4::Button::with_label(
            &cat.t_or("settings.audioTrack.remove", "Remove track"),
        );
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

    fn populate_layout_region_controls(&self, cat: &LocaleCatalog, region_id: &str) {
        let cur_preset = self
            .session
            .doc
            .borrow()
            .layout_regions
            .as_ref()
            .and_then(|v| v.iter().find(|r| r.id == region_id))
            .map(|r| r.preset)
            .unwrap_or(LayoutPreset::PictureInPicture);

        let p_row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let mut first: Option<gtk4::ToggleButton> = None;
        for (preset, val) in [
            (LayoutPreset::PictureInPicture, "picture-in-picture"),
            (LayoutPreset::DualFrame, "dual-frame"),
            (LayoutPreset::VerticalStack, "vertical-stack"),
            (LayoutPreset::CameraOnly, "camera-only"),
            (LayoutPreset::NoWebcam, "no-webcam"),
        ] {
            let b = gtk4::ToggleButton::with_label(&camera_preset_label(cat, val));
            b.add_css_class("openscreen-seg-btn");
            if let Some(f) = &first {
                b.set_group(Some(f));
            } else {
                first = Some(b.clone());
            }
            if cur_preset == preset {
                b.set_active(true);
            }
            let sess = self.session.clone();
            let rid = region_id.to_string();
            b.connect_toggled(move |btn| {
                if !btn.is_active() {
                    return;
                }
                sess.commit("Change layout region", |d| {
                    if let Some(r) = d
                        .layout_regions
                        .as_mut()
                        .and_then(|v| v.iter_mut().find(|r| r.id == rid))
                    {
                        r.preset = preset;
                        true
                    } else {
                        false
                    }
                });
            });
            p_row.append(&b);
        }
        self.selection_body.append(&p_row);

        let del_btn = gtk4::Button::with_label(
            &cat.t_or("timeline.layouts.removeChange", "Remove layout change"),
        );
        del_btn.add_css_class("openscreen-danger-btn");
        {
            let sess = self.session.clone();
            let rid = region_id.to_string();
            let clear_cb = Rc::clone(&self.on_clear_selection);
            del_btn.connect_clicked(move |_| {
                if sess.commit("Remove layout region", |d| {
                    if let Some(regions) = d.layout_regions.as_mut() {
                        let before = regions.len();
                        pills::remove_region_pill(regions, &rid);
                        regions.len() < before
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
}

fn parse_speed_multiplier(reason: &str) -> f64 {
    let cleaned = reason
        .trim()
        .trim_end_matches('×')
        .trim_end_matches('x')
        .trim();
    cleaned.parse::<f64>().unwrap_or(1.5).clamp(0.25, 16.0)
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
        "picture-in-picture".to_string()
    } else {
        "no-webcam".to_string()
    }
}

fn camera_preset_label(cat: &LocaleCatalog, preset: &str) -> String {
    match preset {
        "dual-frame" => cat.t_or("settings.layout.dualFrame", "Dual frame"),
        "vertical-stack" => cat.t_or("settings.layout.verticalStack", "Vertical stack"),
        "camera-only" => cat.t_or("timeline.layouts.camera-only", "Camera only"),
        "no-webcam" => cat.t_or("settings.layout.noWebcam", "No webcam"),
        _ => cat.t_or("settings.layout.pictureInPicture", "Picture in picture"),
    }
}

fn wrap_scroll(child: &impl IsA<gtk4::Widget>) -> gtk4::ScrolledWindow {
    let sc = gtk4::ScrolledWindow::new();
    sc.set_vexpand(true);
    sc.set_hexpand(false);
    sc.set_min_content_width(288);
    sc.set_max_content_width(292);
    sc.set_propagate_natural_width(false);
    sc.set_hscrollbar_policy(gtk4::PolicyType::Never);
    sc.set_child(Some(child));
    sc
}

/// Prevent scroll-wheel scrolling over the inspector panel from accidentally mutating `GtkScale`
/// slider values (`P1-1` / `P2-7`), forwarding wheel scroll smoothly to the parent `ScrolledWindow`.
fn disable_scale_scroll(scale: &gtk4::Scale) {
    let ctrl = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
    ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = scale.downgrade();
    ctrl.connect_scroll(move |_, _dx, dy| {
        if let Some(sc) = weak.upgrade() {
            if let Some(anc) = sc.ancestor(gtk4::ScrolledWindow::static_type()) {
                if let Ok(sw) = anc.downcast::<gtk4::ScrolledWindow>() {
                    let vadj = sw.vadjustment();
                    let next = (vadj.value() + dy * 38.0)
                        .clamp(vadj.lower(), (vadj.upper() - vadj.page_size()).max(vadj.lower()));
                    vadj.set_value(next);
                }
            }
        }
        gtk4::glib::Propagation::Stop
    });
    scale.add_controller(ctrl);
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
    hdr.append(&lucide_image(
        VectorIcon::HelpCircle,
        15,
        "#64748b",
        "help-about-symbolic",
    ));
    hdr.append(&lucide_image(
        VectorIcon::ChevronRight,
        15,
        "#64748b",
        "go-next-symbolic",
    ));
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
    let (row, scale, lbl) = make_labeled_scale_unit_with_label(&cat.t_or(key, fallback), min, max, initial, unit);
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

fn build_color_swatch_row(
    colors: &[&'static str],
    active: &str,
    on_pick: Rc<dyn Fn(String)>,
) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let buttons: Rc<RefCell<Vec<(&'static str, gtk4::Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for &hex in colors {
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-swatch");
        if hex.eq_ignore_ascii_case(active) {
            btn.add_css_class("openscreen-swatch-active");
        }
        btn.set_size_request(26, 22);
        btn.set_hexpand(true);
        let area = gtk4::DrawingArea::new();
        area.set_content_width(22);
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
    swatch_grid.set_hexpand(false);
    swatch_grid.set_width_request(284);

    let upload_tile = gtk4::Button::new();
    upload_tile.add_css_class("openscreen-wallpaper-thumb");
    upload_tile.set_size_request(30, 20);
    upload_tile.set_tooltip_text(Some(
        &cat.t_or("settings.background.uploadCustom", "Upload image"),
    ));
    reg.bind_tooltip(&upload_tile, "settings.background.uploadCustom", "Upload image");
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
    for idx in 1..=18usize {
        let wp_spec = format!("/wallpapers/wallpaper{idx}.jpg");
        let thumb_spec = format!("/wallpapers/thumbs/wallpaper{idx}.jpg");
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-wallpaper-thumb");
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
        let col = (idx % 8) as i32;
        let row = (idx / 8) as i32;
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
        grad_btns_rc.borrow_mut().push((spec.to_string(), btn.clone()));
        gradient_buttons.push((spec.to_string(), btn));
    }
    grad_page.append(&grad_grid);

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

    let cg_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let g_c1 = gtk4::Entry::new();
    g_c1.set_text("#10b981");
    g_c1.set_width_chars(7);
    let g_c2 = gtk4::Entry::new();
    g_c2.set_text("#3b82f6");
    g_c2.set_width_chars(7);
    let g_apply = gtk4::Button::with_label(&cat.t_or("editor.editClipDialog.apply", "Apply"));
    g_apply.add_css_class("openscreen-seg-btn");
    reg.bind_button(&g_apply, "editor.editClipDialog.apply", "Apply");
    {
        let sess = session.clone();
        let e1 = g_c1.clone();
        let e2 = g_c2.clone();
        g_apply.connect_clicked(move |_| {
            let s1 = e1.text().trim().to_string();
            let s2 = e2.text().trim().to_string();
            if parse_hex_rgb(&s1).is_some() && parse_hex_rgb(&s2).is_some() {
                let css = format!("linear-gradient(135deg, {s1}, {s2})");
                sess.commit("Custom gradient", |d| {
                    remove_legacy_editor_field(d, "wallpaperGradient");
                    set_legacy_editor_field(d, "wallpaper", serde_json::json!(css));
                    true
                });
            }
        });
    }
    cg_row.append(&g_c1);
    cg_row.append(&g_c2);
    cg_row.append(&g_apply);
    grad_page.append(&cg_row);
    bg_stack.add_named(&grad_page, Some("gradient"));

    // --- Tab 3: Solid Color swatches + custom hex entry ---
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
    if active_wp.starts_with('#') {
        custom_col_entry.set_text(&active_wp);
    } else {
        custom_col_entry.set_text("#0f172a");
    }
    for (idx, &hex) in SOLID_COLOR_PRESETS.iter().enumerate() {
        let btn = gtk4::Button::new();
        btn.add_css_class("openscreen-swatch");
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
        btn.connect_clicked(move |_| {
            ce.set_text(hex);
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
        col_btns_rc.borrow_mut().push((hex.to_string(), btn.clone()));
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
        let apply_hex = Rc::new(move || {
            let mut raw = ce.text().trim().to_string();
            if !raw.starts_with('#') && (raw.len() == 6 || raw.len() == 3) {
                raw.insert(0, '#');
            }
            if parse_hex_rgb(&raw).is_some() {
                sess.commit("Custom background color", |d| {
                    remove_legacy_editor_field(d, "wallpaperGradient");
                    set_legacy_editor_field(d, "wallpaper", serde_json::json!(raw));
                    true
                });
            }
        });
        let a1 = Rc::clone(&apply_hex);
        cc_apply.connect_clicked(move |_| a1());
        let a2 = Rc::clone(&apply_hex);
        custom_col_entry.connect_activate(move |_| a2());
    }
    cc_row.append(&custom_col_entry);
    cc_row.append(&cc_apply);
    col_page.append(&cc_row);
    bg_stack.add_named(&col_page, Some("color"));
    bg_stack.set_visible_child_name("image");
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
            let val = s.value();
            sess.commit_slider("Blur background", |d| {
                set_legacy_editor_field(d, "backgroundBlur", serde_json::json!(val));
                true
            });
        });
    }
    bg_motion_blur_box.append(&blur_row);
    page.append(&bg_motion_blur_box);

    // Wire Image | Gradient | Color tabs to `bg_stack` & `bg_motion_blur_box`!
    {
        let st = bg_stack.clone();
        let mb = bg_motion_blur_box.clone();
        tab_img.connect_toggled(move |b| {
            if b.is_active() {
                st.set_visible_child_name("image");
                mb.set_visible(true);
            }
        });
    }
    {
        let st = bg_stack.clone();
        let mb = bg_motion_blur_box.clone();
        let sess = session.clone();
        tab_grad.connect_toggled(move |b| {
            if b.is_active() {
                st.set_visible_child_name("gradient");
                mb.set_visible(true);
                // If current wallpaper isn't a gradient, apply default gradient immediately
                let is_grad = sess
                    .doc
                    .borrow()
                    .legacy_editor
                    .as_ref()
                    .and_then(|v| v.get("wallpaper"))
                    .and_then(|v| v.as_str())
                    .is_some_and(|w| w.starts_with("linear-gradient"));
                if !is_grad {
                    sess.commit("Select gradient background", |d| {
                        remove_legacy_editor_field(d, "wallpaperGradient");
                        set_legacy_editor_field(d, "wallpaper", serde_json::json!(GRADIENT_PRESETS[0]));
                        true
                    });
                }
            }
        });
    }
    {
        let st = bg_stack.clone();
        let mb = bg_motion_blur_box.clone();
        let sess = session.clone();
        tab_col.connect_toggled(move |b| {
            if b.is_active() {
                st.set_visible_child_name("color");
                mb.set_visible(false);
                let is_col = sess
                    .doc
                    .borrow()
                    .legacy_editor
                    .as_ref()
                    .and_then(|v| v.get("wallpaper"))
                    .and_then(|v| v.as_str())
                    .is_some_and(|w| w.starts_with('#'));
                if !is_col {
                    sess.commit("Select solid color background", |d| {
                        remove_legacy_editor_field(d, "wallpaperGradient");
                        set_legacy_editor_field(d, "wallpaper", serde_json::json!(SOLID_COLOR_PRESETS[0]));
                        true
                    });
                }
            }
        });
    }

    // Format (Auto | 16:9 | 9:16 | 1:1 | 4:3 | 4:5 | Original) & Recording (Whole | Follow cursor)
    let fmt_lbl = gtk4::Label::new(Some(&cat.t_or("settings.effects.format", "Format")));
    fmt_lbl.add_css_class("heading");
    fmt_lbl.set_xalign(0.0);
    reg.bind_label(&fmt_lbl, "settings.effects.format", "Format");
    page.append(&fmt_lbl);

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
    for (idx, (val, key, fb)) in [
        ("auto", Some("settings.effects.formatAuto"), "Auto"),
        ("16:9", None, "16:9"),
        ("9:16", None, "9:16"),
        ("1:1", None, "1:1"),
        ("4:3", None, "4:3"),
        ("4:5", None, "4:5"),
        ("native", Some("settings.effects.formatOriginal"), "Original"),
    ]
    .into_iter()
    .enumerate()
    {
        let text = key.map(|k| cat.t_or(k, fb)).unwrap_or_else(|| fb.to_string());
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
        let rb = recording_box.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            rb.set_visible(!matches!(val, "auto" | "native"));
            sess.commit("Change format", |d| {
                set_legacy_editor_field(d, "aspectRatio", serde_json::json!(val));
                true
            });
        });
        fmt_grid.attach(&b, (idx % 4) as i32, (idx / 4) as i32, 1, 1);
        format_buttons.push((val, b));
    }
    page.append(&fmt_grid);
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
        (VectorIcon::SquareDashed, "none", "settings.effects.windowNone", "None"),
        (VectorIcon::AppWindow, "window", "settings.effects.frameWindow", "Window"),
        (VectorIcon::Laptop, "laptop", "settings.effects.frameLaptop", "Laptop"),
        (VectorIcon::Smartphone, "phone", "settings.effects.framePhone", "Phone"),
        (VectorIcon::Monitor, "monitor", "settings.effects.frameScreen", "Screen"),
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
                set_legacy_editor_field(d, "frameStyle", serde_json::json!(val));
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
        ("settings.effects.shadowNone", "None", 0.0),
        ("settings.effects.shadowLight", "Light", 0.25),
        ("settings.effects.shadowMedium", "Medium", 0.5),
        ("settings.effects.shadowStrong", "Strong", 0.85),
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
        0.0,
        100.0,
        45.0,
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
        0.0,
        48.0,
        12.0,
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
            let v = s.value();
            sess.commit_slider("Motion blur", |d| {
                set_legacy_editor_field(d, "motionBlurAmount", serde_json::json!(v));
                true
            });
        });
    }
    page.append(&mb_row);

    (
        page,
        EffectsControls {
            tab_img,
            tab_grad,
            tab_col,
            bg_stack,
            bg_motion_blur_box,
            wallpaper_buttons,
            gradient_buttons,
            color_buttons,
            anim_buttons,
            blur_scale,
            format_buttons,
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
        },
    )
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

    let preset_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let p_l = gtk4::Label::new(Some(&cat.t_or("settings.layout.preset", "Preset")));
    p_l.add_css_class("heading");
    reg.bind_label(&p_l, "settings.layout.preset", "Preset");
    let init_preset = read_camera_preset(&session.doc.borrow());
    let preset_name_lbl = gtk4::Label::new(Some(&camera_preset_label(cat, &init_preset)));
    preset_name_lbl.add_css_class("openscreen-muted");
    preset_hdr.append(&p_l);
    preset_hdr.append(&preset_name_lbl);
    page.append(&preset_hdr);

    let ev_lbl = gtk4::Label::new(Some(&cat.t_or("timeline.layouts.wholeVideo", "Entire video")));
    ev_lbl.add_css_class("caption");
    ev_lbl.add_css_class("openscreen-muted");
    ev_lbl.set_xalign(0.0);
    reg.bind_label(&ev_lbl, "timeline.layouts.wholeVideo", "Entire video");
    page.append(&ev_lbl);

    let preset_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let mut first_p: Option<gtk4::ToggleButton> = None;
    let mut preset_buttons = Vec::new();
    for (icon, val) in [
        (VectorIcon::Monitor, "picture-in-picture"),
        (VectorIcon::PanelsTopLeft, "dual-frame"),
        (VectorIcon::FoldVertical, "vertical-stack"),
        (VectorIcon::Camera, "camera-only"),
        (VectorIcon::CameraOff, "no-webcam"),
    ] {
        let b = gtk4::ToggleButton::new();
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        b.set_tooltip_text(Some(&camera_preset_label(cat, val)));
        b.set_child(Some(&lucide_image(icon, 16, "#10b981", "camera-web-symbolic")));
        if let Some(f) = &first_p {
            b.set_group(Some(f));
        } else {
            first_p = Some(b.clone());
        }
        if val == init_preset {
            b.set_active(true);
        }
        let sess = session.clone();
        let lbl_ref = preset_name_lbl.clone();
        let loc_ref = Rc::clone(&locale);
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            lbl_ref.set_text(&camera_preset_label(&loc_ref.borrow(), val));
            sess.commit("Change camera layout", |d| {
                set_legacy_editor_field(d, "webcamLayoutPreset", serde_json::json!(val));
                set_legacy_editor_field(d, "showWebcam", serde_json::json!(val != "no-webcam"));
                true
            });
        });
        preset_row.append(&b);
        preset_buttons.push((val, b));
    }
    page.append(&preset_row);

    let ws_lbl = gtk4::Label::new(Some(
        &cat.t_or("timeline.layouts.sharedSettings", "Webcam settings · entire video"),
    ));
    ws_lbl.add_css_class("caption");
    ws_lbl.add_css_class("heading");
    ws_lbl.set_xalign(0.0);
    reg.bind_label(
        &ws_lbl,
        "timeline.layouts.sharedSettings",
        "Webcam settings · entire video",
    );
    page.append(&ws_lbl);

    let mirror_sw = gtk4::Switch::new();
    let mirror_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mirror_lbl =
        gtk4::Label::new(Some(&cat.t_or("settings.layout.mirrorWebcam", "Mirror webcam")));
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
    page.append(&mirror_row);

    let shrink_sw = gtk4::Switch::new();
    shrink_sw.set_active(true);
    let shrink_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let shrink_lbl =
        gtk4::Label::new(Some(&cat.t_or("settings.layout.reactiveWebcam", "Shrink on zoom")));
    shrink_lbl.set_hexpand(true);
    shrink_lbl.set_xalign(0.0);
    reg.bind_label(&shrink_lbl, "settings.layout.reactiveWebcam", "Shrink on zoom");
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
    page.append(&shrink_row);

    let sh_lbl = gtk4::Label::new(Some(&cat.t_or("settings.effects.shadow", "Shadow")));
    sh_lbl.add_css_class("heading");
    sh_lbl.set_xalign(0.0);
    reg.bind_label(&sh_lbl, "settings.effects.shadow", "Shadow");
    page.append(&sh_lbl);
    let sh_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let mut first_ws: Option<gtk4::ToggleButton> = None;
    let mut shadow_buttons = Vec::new();
    for (i, (key, fb, val)) in [
        ("settings.effects.shadowNone", "None", 0.0),
        ("settings.effects.shadowLight", "Light", 0.25),
        ("settings.effects.shadowMedium", "Medium", 0.5),
        ("settings.effects.shadowStrong", "Strong", 0.85),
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
    page.append(&sh_row);

    // Camera shape: Square / Original + Roundness slider + 9-anchor Position grid
    let shape_lbl =
        gtk4::Label::new(Some(&cat.t_or("settings.layout.webcamShape", "Camera shape")));
    shape_lbl.add_css_class("heading");
    shape_lbl.set_xalign(0.0);
    reg.bind_label(&shape_lbl, "settings.layout.webcamShape", "Camera shape");
    page.append(&shape_lbl);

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
    reg.bind_toggle(&shape_original, "settings.layout.shapes.original", "Original");
    for (btn, val) in [(&shape_square, "square"), (&shape_original, "original")] {
        let sess = session.clone();
        btn.connect_toggled(move |b| {
            if !b.is_active() {
                return;
            }
            sess.commit("Camera shape", |d| {
                set_legacy_editor_field(d, "webcamMaskShape", serde_json::json!(val));
                true
            });
        });
    }
    shape_row.append(&shape_square);
    shape_row.append(&shape_original);
    page.append(&shape_row);

    let (round_row, roundness_scale) = make_labeled_scale_loc(
        "settings.effects.roundness",
        "Roundness",
        cat,
        reg,
        0.0,
        100.0,
        100.0,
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
    page.append(&round_row);

    let pos_lbl =
        gtk4::Label::new(Some(&cat.t_or("settings.layout.webcamPosition", "Position")));
    pos_lbl.add_css_class("heading");
    pos_lbl.set_xalign(0.0);
    reg.bind_label(&pos_lbl, "settings.layout.webcamPosition", "Position");
    page.append(&pos_lbl);

    let anchor_grid = gtk4::Grid::new();
    anchor_grid.set_row_spacing(4);
    anchor_grid.set_column_spacing(4);
    anchor_grid.set_column_homogeneous(true);
    let mut first_anc: Option<gtk4::ToggleButton> = None;
    let mut anchor_buttons = Vec::new();
    for (idx, (val, glyph, tip_key, tip_fb)) in [
        ("top-left", "↖", "settings.layout.anchors.topLeft", "Top left"),
        ("top", "↑", "settings.layout.anchors.top", "Top"),
        ("top-right", "↗", "settings.layout.anchors.topRight", "Top right"),
        ("left", "←", "settings.layout.anchors.left", "Left"),
        ("center", "•", "settings.layout.webcamPosition", "Center"),
        ("right", "→", "settings.layout.anchors.right", "Right"),
        ("bottom-left", "↙", "settings.layout.anchors.bottomLeft", "Bottom left"),
        ("bottom", "↓", "settings.layout.anchors.bottom", "Bottom"),
        ("bottom-right", "↘", "settings.layout.anchors.bottomRight", "Bottom right"),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::with_label(glyph);
        b.add_css_class("openscreen-seg-btn");
        b.set_tooltip_text(Some(&cat.t_or(tip_key, tip_fb)));
        reg.bind_tooltip(&b, tip_key, tip_fb);
        if let Some(f) = &first_anc {
            b.set_group(Some(f));
        } else {
            first_anc = Some(b.clone());
        }
        if val == "bottom-right" {
            b.set_active(true);
        }
        let sess = session.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            sess.commit("Camera position", |d| {
                set_legacy_editor_field(d, "webcamAnchor", serde_json::json!(val));
                true
            });
        });
        anchor_grid.attach(&b, (idx % 3) as i32, (idx / 3) as i32, 1, 1);
        anchor_buttons.push((val, b));
    }
    page.append(&anchor_grid);

    let (size_row, size_scale) = make_labeled_scale_loc(
        "settings.layout.webcamSize",
        "Camera size",
        cat,
        reg,
        10.0,
        50.0,
        24.0,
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
    page.append(&size_row);

    // Note: Per `manual-e2e-checklist.md:1026`, `Camera background` (`Cutout`/`Blur`/`Custom`)
    // is omitted on the live Cairo preview stage until live per-frame ONNX segmentation is wired
    // so zero inert buttons are shown; any persisted `webcamBackgroundMode` stays untouched.

    // Real decoded Webcam crop widget (interactive pan crop over real webcam frame!)
    let crop_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.layout.webcamFraming", "Webcam crop"),
    ));
    crop_lbl.add_css_class("heading");
    crop_lbl.set_xalign(0.0);
    reg.bind_label(&crop_lbl, "settings.layout.webcamFraming", "Webcam crop");
    page.append(&crop_lbl);

    let crop_box = gtk4::DrawingArea::new();
    crop_box.set_content_height(116);
    let no_webcam_text = Rc::new(RefCell::new(
        cat.t_or("settings.layout.noWebcam", "No webcam"),
    ));
    {
        let cam_ref = Rc::clone(&latest_webcam);
        let doc_ref = Rc::clone(&session.doc);
        let no_webcam_ref = Rc::clone(&no_webcam_text);
        crop_box.set_draw_func(move |_area, cr, w, h| {
            let wf = w as f64;
            let hf = h as f64;
            cr.set_source_rgb(0.09, 0.11, 0.15);
            cr.rectangle(0.0, 0.0, wf, hf);
            let _ = cr.fill();

            let (mirrored, cx, cy, cw, ch) = {
                let d = doc_ref.borrow();
                let le = d.legacy_editor.as_ref();
                let mir = le
                    .and_then(|v| v.get("webcamMirrored"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let cr_obj = le.and_then(|v| v.get("webcamCropRegion")).and_then(|v| v.as_object());
                let x = cr_obj.and_then(|m| m.get("x")).and_then(|v| v.as_f64()).unwrap_or(0.0);
                let y = cr_obj.and_then(|m| m.get("y")).and_then(|v| v.as_f64()).unwrap_or(0.0);
                let rw = cr_obj.and_then(|m| m.get("width")).and_then(|v| v.as_f64()).unwrap_or(1.0);
                let rh = cr_obj.and_then(|m| m.get("height")).and_then(|v| v.as_f64()).unwrap_or(1.0);
                (mir, x, y, rw, rh)
            };

            if let Some(cf) = cam_ref.borrow().as_ref() {
                let fw = cf.width as i32;
                let fh = cf.height as i32;
                if let Ok(surf) = gtk4::cairo::ImageSurface::create_for_data(
                    (*cf.bgra).clone(),
                    gtk4::cairo::Format::ARgb32,
                    fw,
                    fh,
                    fw * 4,
                ) {
                    let s = (wf / fw.max(1) as f64).min(hf / fh.max(1) as f64);
                    let dw = fw as f64 * s;
                    let dh = fh as f64 * s;
                    let ox = (wf - dw) * 0.5;
                    let oy = (hf - dh) * 0.5;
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

                    // Crop frame outline over real webcam frame
                    let rx = ox + cx * dw;
                    let ry = oy + cy * dh;
                    let rw = cw * dw;
                    let rh = ch * dh;
                    cr.set_source_rgba(0.06, 0.72, 0.50, 0.95);
                    cr.set_line_width(2.0);
                    cr.rectangle(rx + 1.0, ry + 1.0, (rw - 2.0).max(8.0), (rh - 2.0).max(8.0));
                    let _ = cr.stroke();
                }
            } else {
                cr.set_source_rgba(0.55, 0.60, 0.68, 0.85);
                cr.set_font_size(11.5);
                let txt = no_webcam_ref.borrow();
                let tx = cr
                    .text_extents(&txt)
                    .map(|ext| ((wf - ext.width()) * 0.5).max(8.0))
                    .unwrap_or(12.0);
                cr.move_to(tx, hf * 0.5 + 4.0);
                let _ = cr.show_text(&txt);
                cr.set_source_rgba(0.35, 0.40, 0.48, 0.45);
                cr.set_line_width(1.0);
                cr.rectangle(1.0, 1.0, wf - 2.0, hf - 2.0);
                let _ = cr.stroke();
            }
        });
    }
    page.append(&crop_box);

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
    page.append(&crop_hint);

    (
        page,
        LayoutControls {
            preset_name_lbl,
            preset_buttons,
            mirror_sw,
            shrink_sw,
            shadow_buttons,
            shape_square,
            shape_original,
            roundness_scale,
            anchor_buttons,
            size_scale,
            crop_box,
            no_webcam_text,
        },
    )
}

/// Facet 3: Audio (`Output level`, `Mute recording`, `Reset audio` — no extra `Voice enhance`!).
fn build_audio_page(
    cat: &LocaleCatalog,
    reg: &LocaleRegistry,
    session: EditSession,
    on_toggle_mute: Rc<dyn Fn()>,
) -> (gtk4::Box, AudioControls) {
    let page = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    page.append(&make_facet_header(
        VectorIcon::AudioLines,
        "settings.audio.title",
        "Audio",
        cat,
        reg,
    ));
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let (gain_row, gain_scale) = make_labeled_scale_loc(
        "settings.audio.outputGain",
        "Output level",
        cat,
        reg,
        -24.0,
        24.0,
        0.0,
        ".0 dB",
    );
    {
        let sess = session.clone();
        gain_scale.connect_value_changed(move |s| {
            let db = s.value();
            sess.commit_slider("Output level", |d| {
                set_legacy_editor_field(d, "audioGainDb", serde_json::json!(db));
                set_legacy_editor_field(d, "audioOutputLevel", serde_json::json!(100.0 + db * 4.0));
                true
            });
        });
    }
    page.append(&gain_row);

    let mute_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mute_lbl = gtk4::Label::new(Some(
        &cat.t_or("settings.audio.muteRecording", "Mute recording"),
    ));
    mute_lbl.add_css_class("heading");
    mute_lbl.set_hexpand(true);
    mute_lbl.set_xalign(0.0);
    reg.bind_label(&mute_lbl, "settings.audio.muteRecording", "Mute recording");
    let mute_sw = gtk4::Switch::new();
    mute_sw.set_active(is_recording_muted(&session.doc.borrow()));
    {
        let cb = Rc::clone(&on_toggle_mute);
        let sess = session.clone();
        mute_sw.connect_state_set(move |_sw, requested| {
            if sess.syncing.get() {
                return gtk4::glib::Propagation::Proceed;
            }
            let current = is_recording_muted(&sess.doc.borrow());
            if requested != current {
                cb();
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    mute_row.append(&mute_lbl);
    mute_row.append(&mute_sw);
    page.append(&mute_row);

    let reset_btn = gtk4::Button::with_label(&cat.t_or("settings.audio.reset", "Reset audio"));
    reset_btn.add_css_class("openscreen-seg-btn");
    reset_btn.set_halign(gtk4::Align::Start);
    reg.bind_button(&reset_btn, "settings.audio.reset", "Reset audio");
    {
        let sc = gain_scale.clone();
        let sw = mute_sw.clone();
        let sess = session.clone();
        let toggle_mute = Rc::clone(&on_toggle_mute);
        reset_btn.connect_clicked(move |_| {
            sc.set_value(0.0);
            sess.commit("Reset audio", |d| {
                set_legacy_editor_field(d, "audioGainDb", serde_json::json!(0.0));
                set_legacy_editor_field(d, "audioOutputLevel", serde_json::json!(100.0));
                true
            });
            if is_recording_muted(&sess.doc.borrow()) {
                toggle_mute();
            }
            sw.set_active(false);
        });
    }
    page.append(&reset_btn);

    (page, AudioControls { gain_scale, mute_sw })
}

fn build_cursor_page(
    cat: &LocaleCatalog,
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

    let (init_show, init_ah, init_arrow, init_theme, init_3d, init_size, init_smooth, init_blur, init_bounce, init_impact) = {
        let d = session.doc.borrow();
        let le = d.legacy_editor.as_ref().and_then(|v| v.as_object());
        (
            le.and_then(|m| m.get("cursorShow")).and_then(|v| v.as_bool()).unwrap_or(true),
            le.and_then(|m| m.get("cursorAutoHide")).and_then(|v| v.as_bool()).unwrap_or(false),
            le.and_then(|m| m.get("cursorAlwaysArrow")).and_then(|v| v.as_bool()).unwrap_or(false),
            le.and_then(|m| m.get("cursorTheme")).and_then(|v| v.as_str()).unwrap_or("default").to_string(),
            le.and_then(|m| m.get("cursorModel3d").or_else(|| m.get("cursor3d"))).and_then(|v| v.as_bool()).unwrap_or(false),
            le.and_then(|m| m.get("cursorSize")).and_then(|v| v.as_f64()).unwrap_or(3.6).clamp(1.5, 6.0),
            le.and_then(|m| m.get("cursorSmoothing")).and_then(|v| v.as_f64()).unwrap_or(0.3).clamp(0.0, 1.0),
            le.and_then(|m| m.get("cursorMotionBlur")).and_then(|v| v.as_f64()).unwrap_or(0.35).clamp(0.0, 1.0),
            le.and_then(|m| m.get("cursorClickBounce"))
                .and_then(|v| v.as_f64().or_else(|| v.as_bool().map(|b| if b { 1.0 } else { 0.0 })))
                .unwrap_or(1.0),
            le.and_then(|m| m.get("cursorClickImpact")).and_then(|v| v.as_bool()).unwrap_or(false),
        )
    };
    let active_theme = CURSOR_THEME_IDS
        .iter()
        .find(|(id, _)| *id == init_theme.as_str())
        .map(|(id, _)| *id)
        .unwrap_or("default");

    let make_cursor_switch = |key: &'static str, fb: &'static str, init: bool, field: &'static str| {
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

    let (show_row, show_sw) = make_cursor_switch("settings.cursor.show", "Show cursor", init_show, "cursorShow");
    page.append(&show_row);

    let (ah_row, ah_sw) = make_cursor_switch("settings.cursor.autoHide", "Auto-hide when inactive", init_ah, "cursorAutoHide");
    page.append(&ah_row);

    let (aa_row, always_arrow_sw) = make_cursor_switch("settings.cursor.typeArrow", "Always arrow", init_arrow, "cursorAlwaysArrow");
    page.append(&aa_row);

    let cs_lbl = gtk4::Label::new(Some(&cat.t_or("settings.cursor.theme", "Cursor style")));
    cs_lbl.add_css_class("heading");
    cs_lbl.set_xalign(0.0);
    reg.bind_label(&cs_lbl, "settings.cursor.theme", "Cursor style");
    page.append(&cs_lbl);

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
            b.set_child(Some(&lucide_image(
                VectorIcon::MousePointer2,
                18,
                "#ffffff",
                "input-mouse-symbolic",
            )));
        }
        b.set_tooltip_text(Some(lbl));
        if let Some(f) = &first_ct {
            b.set_group(Some(f));
        } else {
            first_ct = Some(b.clone());
        }
        if id == active_theme {
            b.set_active(true);
        }
        let sess = session.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            sess.commit("Cursor style", |d| {
                set_legacy_editor_field(d, "cursorTheme", serde_json::json!(id));
                true
            });
        });
        theme_grid.attach(&b, (idx % 5) as i32, (idx / 5) as i32, 1, 1);
        theme_buttons.push((id, b));
    }
    page.append(&theme_grid);

    let (c3_row, c3_sw) = make_cursor_switch("settings.cursor.model3d", "3D cursor", init_3d, "cursorModel3d");
    page.append(&c3_row);

    let (size_row, size_scale) = make_labeled_scale_decimal_loc(
        "settings.cursor.size",
        "Size",
        cat,
        reg,
        1.5,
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
    page.append(&size_row);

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
    page.append(&smooth_row);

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
    page.append(&blur_row);

    let bounce_lbl =
        gtk4::Label::new(Some(&cat.t_or("settings.cursor.clickBounce", "Click bounce")));
    bounce_lbl.add_css_class("heading");
    bounce_lbl.set_xalign(0.0);
    reg.bind_label(&bounce_lbl, "settings.cursor.clickBounce", "Click bounce");
    page.append(&bounce_lbl);
    let bounce_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bounce_row.set_homogeneous(true);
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
    page.append(&bounce_row);

    let (impact_row, impact_sw) = make_cursor_switch("settings.cursor.clickImpact", "Click impact", init_impact, "cursorClickImpact");
    page.append(&impact_row);

    let auto_zoom_btn = gtk4::Button::with_label(
        &cat.t_or("timeline.toolbar.automaticZooms", "Generate Auto-Zoom from Cursor"),
    );
    auto_zoom_btn.add_css_class("openscreen-seg-btn");
    reg.bind_button(
        &auto_zoom_btn,
        "timeline.toolbar.automaticZooms",
        "Generate Auto-Zoom from Cursor",
    );
    auto_zoom_btn.connect_clicked(move |_| on_tool(Tool::AutoZoom, 0.));
    page.append(&auto_zoom_btn);

    (
        page,
        CursorControls {
            show_sw,
            auto_hide_sw: ah_sw,
            always_arrow_sw,
            model3d_sw: c3_sw,
            impact_sw,
            theme_buttons,
            bounce_buttons,
            size_scale,
            smooth_scale,
            blur_scale,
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
    settings: Rc<RefCell<PersistedNativeSettings>>,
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
    let enable_lbl =
        gtk4::Label::new(Some(&cat.t_or("settings.captions.show", "Show captions")));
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

    let pos_grid = gtk4::Grid::new();
    pos_grid.set_row_spacing(4);
    pos_grid.set_column_spacing(4);
    pos_grid.set_column_homogeneous(true);
    let mut first_ca: Option<gtk4::ToggleButton> = None;
    let mut anchor_buttons = Vec::new();
    for (idx, (av, ah, glyph)) in [
        ("top", "left", "↖"),
        ("top", "center", "↑"),
        ("top", "right", "↗"),
        ("bottom", "left", "↙"),
        ("bottom", "center", "↓"),
        ("bottom", "right", "↘"),
    ]
    .into_iter()
    .enumerate()
    {
        let b = gtk4::ToggleButton::with_label(glyph);
        b.add_css_class("openscreen-seg-btn");
        if let Some(f) = &first_ca {
            b.set_group(Some(f));
        } else {
            first_ca = Some(b.clone());
        }
        if av == "bottom" && ah == "center" {
            b.set_active(true);
        }
        let sess = session.clone();
        b.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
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

    let (iy_row, inset_y_scale) = make_labeled_scale_loc(
        "settings.captions.distanceFromBottom",
        "Distance from bottom",
        cat,
        reg,
        0.0,
        50.0,
        4.0,
        "%",
    );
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
    let bg_lbl =
        gtk4::Label::new(Some(&cat.t_or("settings.captions.showBackground", "Show background")));
    bg_lbl.set_hexpand(true);
    bg_lbl.set_xalign(0.0);
    reg.bind_label(&bg_lbl, "settings.captions.showBackground", "Show background");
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

    // Language dropdown + Translate action (honestly prompts AI provider setup if none configured)
    page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let lang_lbl = gtk4::Label::new(Some(&cat.t_or("settings.captions.language", "Language")));
    lang_lbl.add_css_class("heading");
    lang_lbl.set_xalign(0.0);
    reg.bind_label(&lang_lbl, "settings.captions.language", "Language");
    page.append(&lang_lbl);

    let lang_names: Vec<&str> = CAPTION_TRANSLATE_TARGETS
        .iter()
        .map(|&(_, label)| label)
        .collect();
    let lang_dd = gtk4::DropDown::from_strings(&lang_names);
    let tr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    lang_dd.set_hexpand(true);
    let tr_btn = gtk4::Button::with_label(&cat.t_or("settings.captions.translate", "Translate"));
    tr_btn.add_css_class("openscreen-seg-btn");
    reg.bind_button(&tr_btn, "settings.captions.translate", "Translate");
    tr_row.append(&lang_dd);
    tr_row.append(&tr_btn);
    page.append(&tr_row);

    let tr_status = gtk4::Label::new(None);
    tr_status.add_css_class("caption");
    tr_status.add_css_class("openscreen-muted");
    tr_status.set_wrap(true);
    tr_status.set_xalign(0.0);
    tr_status.set_visible(false);
    let tr_setup_btn =
        gtk4::Button::with_label(&cat.t_or("editor.providerSettings.title", "AI settings"));
    tr_setup_btn.add_css_class("openscreen-seg-btn");
    tr_setup_btn.set_visible(false);
    reg.bind_button(&tr_setup_btn, "editor.providerSettings.title", "AI settings");
    {
        let open_prefs = Rc::clone(&on_open_preferences);
        tr_setup_btn.connect_clicked(move |_| open_prefs());
    }
    {
        let dd_ref = lang_dd.clone();
        let st_ref = tr_status.clone();
        let setup_ref = tr_setup_btn.clone();
        let v_ref = Rc::clone(&vault);
        let s_ref = Rc::clone(&settings);
        let sess = session.clone();
        let loc_ref = Rc::clone(&locale);
        tr_btn.connect_clicked(move |_| {
            let idx = dd_ref.selected() as usize;
            let (code, label) = CAPTION_TRANSLATE_TARGETS
                .get(idx)
                .copied()
                .unwrap_or(("", "Original"));
            if code.is_empty() {
                sess.commit("Caption language", |d| {
                    let mut cs = read_caption_settings(d);
                    cs.language = None;
                    write_caption_settings(d, &cs);
                    true
                });
                st_ref.set_visible(false);
                setup_ref.set_visible(false);
                return;
            }
            let pid = s_ref.borrow().llm_config.provider.clone();
            let model = s_ref.borrow().llm_config.model.clone();
            let base = s_ref.borrow().llm_config.base_url.clone();
            let has_auth = resolve_provider_auth(
                v_ref.as_ref(),
                &pid,
                Some(model.as_str()),
                base.as_deref(),
            )
            .is_ok();
            let fr = loc_ref.borrow().locale.starts_with("fr");
            if !has_auth {
                st_ref.set_text(if fr {
                    "Configurez un fournisseur IA dans Paramètres IA pour traduire les sous-titres."
                } else {
                    "Configure an AI provider in AI Settings to translate captions."
                });
                st_ref.set_visible(true);
                setup_ref.set_visible(true);
            } else {
                sess.commit("Caption language", |d| {
                    let mut cs = read_caption_settings(d);
                    cs.language = Some(code.to_string());
                    write_caption_settings(d, &cs);
                    true
                });
                st_ref.set_text(&if fr {
                    format!("Langue cible définie sur {label}.")
                } else {
                    format!("Caption target language set to {label}.")
                });
                st_ref.set_visible(true);
                setup_ref.set_visible(false);
            }
        });
    }
    page.append(&tr_status);
    page.append(&tr_setup_btn);

    (
        page,
        CaptionsControls {
            info_box,
            style_buttons,
            anchor_buttons,
            inset_y_scale,
            inset_x_scale,
            font_size_scale,
            bold_sw,
            bg_sw,
            opacity_scale,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{create_empty_document, AxcutZoomRegion, ZoomFocus};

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
            set_legacy_editor_field(d, "wallpaper", serde_json::json!("/wallpapers/wallpaper1.jpg"));
            true
        }));
        assert!(session.commit_slider("Blur background", |d| {
            set_legacy_editor_field(d, "backgroundBlur", serde_json::json!(58.0));
            true
        }));
        assert!(session.commit("Change frame", |d| {
            set_legacy_editor_field(d, "frame", serde_json::json!("laptop"));
            true
        }));
        assert_eq!(doc.borrow().legacy_editor.as_ref().unwrap()["frame"], "laptop");

        assert!(history.borrow_mut().undo(&mut doc.borrow_mut()).is_some());
        assert!(doc.borrow().legacy_editor.as_ref().unwrap().get("frame").is_none());
        assert!(history.borrow_mut().undo(&mut doc.borrow_mut()).is_some());
        assert!(doc.borrow().legacy_editor.as_ref().unwrap().get("backgroundBlur").is_none());
        assert!(history.borrow_mut().undo(&mut doc.borrow_mut()).is_some());
        assert!(doc.borrow().legacy_editor.is_none());
    }
}
