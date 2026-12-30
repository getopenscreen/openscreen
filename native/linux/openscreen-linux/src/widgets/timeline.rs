//! Multi-track `V4Timeline` matching v2.5.0 (`02_editor_dark.png`):
//! - Top toolbar: Left editing tools (Auto-enhance menu, Add Trim [scissors], Add Annotation,
//!   Add Audio [Import], Add Speed, Add Zoom, Auto-focus, Change Layout,
//!   Split Clip, Clear Timeline [eraser], Mute) | Center circular Play/Pause + timecode |
//!   Right interactive Zoom controls (`-` / slider / `+` / scale / Fit)
//! - Scrollable multi-lane `GtkDrawingArea` with rounded track pills, labels, ruler ticks, and
//!   `#6c55ff` playhead supporting `1.0×..=12.0×` zoom and `Ctrl+Scroll` / `Shift+Scroll`
//! - Interactive bottom Navigator bar (`DrawingArea` + `GestureDrag`) to pan & resize viewport zoom.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_core::audio_live::{transport_clock_readout, TransportClockMode};
use openscreen_core::clip_wave::WaveViewport;
use openscreen_core::commands::DocumentCommand;
use openscreen_core::document::AxcutDocument;
use openscreen_core::level_lane::{LevelDrag, LevelEdit, LevelSound, LevelStretch, LevelTarget};
use openscreen_core::markers::{project_timeline_markers, ProjectedTimelineMarker};

use crate::i18n::{LocaleCatalog, LocaleRegistry};
use crate::icons::{lucide_image, svg_to_texture};
use crate::theme::{
    apply_interactive_cursors, mark_custom_cursor, set_interactive_cursor, RgbaColorGtkExt,
    ThemeTokens,
};
use crate::ui_state::{
    timeline_span_duration_sec, TimelinePill, TimelineSelection, TimelineTrackLane, V4TimelineModel,
};

mod edit;
mod speech;
mod tools;
mod volume;
pub use edit::TimelineEdit;
pub(super) use tools::attach_audio;
pub use tools::{tool_callback, tool_callback_with_context, Tool, ToolCallback};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarkerKeyAction {
    Delete,
    Escape,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MarkerKeyOutcome {
    Remove(String),
    Deselect,
    Ignored,
}

/// Resolve keyboard actions on a selected timeline marker without holding `marker_sel`'s
/// `Ref` across `marker_sel.replace(None)` (binding inside `if let Some(id) =
/// marker_sel.borrow().clone()` keeps the temporary `Ref` alive for the whole `if let`
/// block in Rust 2021 and panics with `RefCell already borrowed`).
fn handle_selected_marker_key(
    marker_sel: &RefCell<Option<String>>,
    action: MarkerKeyAction,
) -> MarkerKeyOutcome {
    let marker_id = marker_sel.borrow().clone();
    let Some(marker_id) = marker_id else {
        return MarkerKeyOutcome::Ignored;
    };
    match action {
        MarkerKeyAction::Delete => {
            marker_sel.replace(None);
            MarkerKeyOutcome::Remove(marker_id)
        }
        MarkerKeyAction::Escape => {
            marker_sel.replace(None);
            MarkerKeyOutcome::Deselect
        }
        MarkerKeyAction::Other => MarkerKeyOutcome::Ignored,
    }
}

const ZOOM_MIN: f64 = 1.0;
const ZOOM_MAX: f64 = 12.0;
const NAV_MARGIN_X: f64 = 20.0;

thread_local! {
    static ACTIVE_TIMELINE_LOCALE: RefCell<String> = const { RefCell::new(String::new()) };
    static TIMELINE_FIT_BUTTONS: RefCell<Vec<gtk4::glib::WeakRef<gtk4::Button>>> =
        const { RefCell::new(Vec::new()) };
}

/// The texts painted on the timeline, read once per language.
fn catalog() -> Rc<LocaleCatalog> {
    thread_local! {
        static READ: RefCell<Option<(String, Rc<LocaleCatalog>)>> = const { RefCell::new(None) };
    }
    let locale = ACTIVE_TIMELINE_LOCALE.with(|l| l.borrow().clone());
    let resolved = if locale.is_empty() {
        LocaleCatalog::from_system_language().locale
    } else {
        locale
    };
    READ.with_borrow_mut(|read| {
        if read.as_ref().is_none_or(|(of, _)| *of != resolved) {
            *read = Some((resolved.clone(), Rc::new(LocaleCatalog::load_default(&resolved))));
        }
        read.as_ref().map_or_else(
            || Rc::new(LocaleCatalog::load_default(&resolved)),
            |(_, c)| Rc::clone(c),
        )
    })
}

/// Build a Pango layout on `cr` with HarfBuzz BiDi shaping and multi-script font fallback
/// (replaces Cairo's toy `select_font_face` + `show_text`, which rendered Latin/symbol tofu
/// and reversed/disconnected Persian glyphs under `LANG=fa_IR.UTF-8`).
pub(super) fn pango_layout(
    cr: &gtk4::cairo::Context,
    family: &str,
    size_px: f64,
    bold: bool,
    text: &str,
) -> gtk4::pango::Layout {
    let layout = pangocairo::functions::create_layout(cr);
    let mut desc = gtk4::pango::FontDescription::new();
    desc.set_family(family);
    desc.set_absolute_size(size_px * f64::from(gtk4::pango::SCALE));
    desc.set_weight(if bold {
        gtk4::pango::Weight::Bold
    } else {
        gtk4::pango::Weight::Normal
    });
    layout.set_font_description(Some(&desc));
    layout.set_text(text);
    layout
}

/// Paint shaped Pango text with its top-left corner at `pos`.
pub(super) fn draw_pango_text_top_left(
    cr: &gtk4::cairo::Context,
    family: &str,
    size_px: f64,
    bold: bool,
    pos: (f64, f64),
    text: &str,
) {
    let layout = pango_layout(cr, family, size_px, bold, text);
    cr.move_to(pos.0, pos.1);
    pangocairo::functions::show_layout(cr, &layout);
}

/// Paint shaped Pango text vertically centered on `pos.1`, starting at `pos.0`.
pub(super) fn draw_pango_text_vcenter(
    cr: &gtk4::cairo::Context,
    family: &str,
    size_px: f64,
    bold: bool,
    pos: (f64, f64),
    text: &str,
) {
    let layout = pango_layout(cr, family, size_px, bold, text);
    let (_, h) = layout.pixel_size();
    cr.move_to(pos.0, pos.1 - f64::from(h) * 0.5);
    pangocairo::functions::show_layout(cr, &layout);
}

fn fit_button_strings(locale: &str) -> (&'static str, &'static str) {
    let lower = locale.to_ascii_lowercase();
    if lower.starts_with("fr") {
        ("Ajuster", "Ajuster toute la timeline à la vue")
    } else if lower.starts_with("fa") {
        ("تنظیم", "تنظیم کل خط زمان در نما")
    } else {
        ("Fit", "Fit entire timeline to view")
    }
}

pub(super) fn sync_locale_from_catalog(catalog: &LocaleCatalog) {
    let (label, tip) = fit_button_strings(&catalog.locale);
    ACTIVE_TIMELINE_LOCALE.with(|loc| {
        *loc.borrow_mut() = catalog.locale.clone();
    });
    let live: Vec<gtk4::Button> = TIMELINE_FIT_BUTTONS.with(|slot| {
        let mut list = slot.borrow_mut();
        let mut out = Vec::new();
        list.retain(|weak| match weak.upgrade() {
            Some(btn) => {
                out.push(btn);
                true
            }
            None => false,
        });
        out
    });
    for btn in live {
        btn.set_label(label);
        btn.set_tooltip_text(Some(tip));
    }
}

/// Returns the second half.
pub type OnSplitAt = Rc<dyn Fn(Option<&str>, f64) -> Option<String>>;

pub struct TimelineCallbacks {
    pub on_tool: ToolCallback,
    pub on_edit: Rc<dyn Fn(TimelineEdit)>,
    pub on_edit_clip: Rc<dyn Fn(String)>,
    pub on_seek: Rc<dyn Fn(f64)>,
    pub on_scrub_state: Rc<dyn Fn(bool)>,
    pub on_select: Rc<dyn Fn(Option<TimelineSelection>)>,
    pub on_toggle_play: Rc<dyn Fn()>,
    pub on_toggle_mute: Rc<dyn Fn()>,
    /// Splits the selected sound, or the clip under the playhead. Returns the second half.
    pub on_split_at: OnSplitAt,
    pub on_add_trim: Rc<dyn Fn(f64)>,
    pub on_add_zoom: Rc<dyn Fn(f64)>,
    pub on_add_annotation: Rc<dyn Fn(f64)>,
    pub on_open_audio: Rc<dyn Fn()>,
    pub initial_transport_clock: TransportClockMode,
    pub on_toggle_transport_clock: Rc<dyn Fn(TransportClockMode)>,
    pub on_toast: Rc<dyn Fn(&str)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavDragMode {
    Pan,
    ResizeLeft,
    ResizeRight,
}

#[derive(Clone, Copy, Debug)]
struct NavDragState {
    mode: NavDragMode,
    start_view_start: f64,
    start_view_end: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TimelineDragMode {
    Idle,
    PlayheadScrub,
    PillEdit,
    Level,
    /// A button of the bar above a selected stretch.
    LevelBar,
    Ignored,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TimelinePressTarget {
    OpenClipEditor(String),
    DeleteClip(String),
    SelectMarker {
        id: String,
        raw_sec: f64,
    },
    SelectPill {
        selection: TimelineSelection,
        clip_id: Option<String>,
        pill: TimelinePill,
    },
    ScrubPlayhead(f64),
}

impl TimelinePressTarget {
    /// Regions that touch share a pill: select the one under the pointer.
    fn at(self, doc: &AxcutDocument, sec: f64) -> Self {
        match self {
            Self::SelectPill { selection, clip_id, pill } => Self::SelectPill {
                selection: selection.at(doc, sec),
                clip_id,
                pill,
            },
            other => other,
        }
    }
}

/// Cache key for `V4TimelineModel` excluding `timeline_sec` so playhead motion and mouse hover
/// reuse the fitted multi-track layout in O(1) without rebuilding pills or re-fitting lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimelineModelCacheKey {
    pub doc_rev: u64,
    pub structural_sig: u64,
    pub width_px: i32,
    pub height_px: i32,
    pub rtl: bool,
    pub zoom_milli: i64,
}

fn doc_structural_sig(doc: &AxcutDocument) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, v: u64| {
        *h ^= v;
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    mix(&mut h, doc.timeline.clips.len() as u64);
    mix(&mut h, doc.zoom_ranges.len() as u64);
    mix(&mut h, doc.timeline.trim_ranges.len() as u64);
    mix(&mut h, doc.timeline.speed_ranges.len() as u64);
    mix(&mut h, doc.annotations.len() as u64);
    mix(&mut h, doc.audio_tracks.len() as u64);
    mix(
        &mut h,
        doc.layout_regions.as_ref().map_or(0, Vec::len) as u64,
    );
    mix(&mut h, doc.markers.len() as u64);
    for m in &doc.markers {
        mix(&mut h, m.t_ms.to_bits());
        for b in m.id.as_bytes() {
            mix(&mut h, u64::from(*b));
        }
    }
    mix(&mut h, timeline_span_duration_sec(doc).to_bits());
    for byte in doc.project.updated_at.as_bytes() {
        mix(&mut h, u64::from(*byte));
    }
    h
}

/// Cached fitted `V4TimelineModel` keyed by document revision + zoom + viewport dimensions.
#[derive(Debug)]
pub struct TimelineModelCache {
    key: Option<TimelineModelCacheKey>,
    model: Option<V4TimelineModel>,
    waves: openscreen_app::clip_wave::ClipWaves,
    hits: u64,
    misses: u64,
    /// Left side and width of the part on screen, which holds the lines and their speakers.
    pub shown: (f64, f64),
    lanes_shown: (f64, f64),
}

impl Default for TimelineModelCache {
    fn default() -> Self {
        Self {
            key: None,
            model: None,
            waves: openscreen_app::clip_wave::ClipWaves::with_added_sounds(),
            hits: 0,
            misses: 0,
            shown: (0., 0.),
            lanes_shown: (0., 0.),
        }
    }
}

impl TimelineModelCache {
    pub fn get_or_build(
        &mut self,
        doc: &AxcutDocument,
        doc_rev: u64,
        timeline_sec: f64,
        size: (f64, f64),
        rtl: bool,
        zoom: f64,
    ) -> (TimelineModelCacheKey, &V4TimelineModel) {
        let (width, height) = size;
        let key = TimelineModelCacheKey {
            doc_rev,
            structural_sig: doc_structural_sig(doc),
            width_px: width.round() as i32,
            height_px: height.round() as i32,
            rtl,
            zoom_milli: (zoom * 1000.0).round() as i64,
        };
        if self.key != Some(key) {
            self.model = None;
            self.key = Some(key);
        }
        let mut hit = true;
        let model = self.model.get_or_insert_with(|| {
            hit = false;
            let mut built = V4TimelineModel::build(doc, timeline_sec, width, rtl, zoom);
            built.waves = self.waves.shown();
            fit_lanes(&mut built, height);
            built
        });
        if !hit || self.lanes_shown != self.shown {
            model.levels = volume::lanes(doc, model, self.shown);
            self.lanes_shown = self.shown;
        }
        if hit {
            self.hits += 1;
            model.timeline_sec = timeline_sec.clamp(0.0, model.duration_sec);
        } else {
            self.misses += 1;
        }
        (key, model)
    }

    pub fn invalidate(&mut self) {
        self.key = None;
        self.model = None;
    }

    pub fn stats(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StaticBackdropKey {
    model_key: TimelineModelCacheKey,
    is_light: bool,
    scale_factor: i32,
    shown_x_px: i32,
    shown_w_px: i32,
}

struct StaticTimelineBackdrop {
    key: StaticBackdropKey,
    surface: gtk4::cairo::ImageSurface,
}

pub struct V4TimelineWidget {
    pub root: gtk4::Box,
    pub timeline_scroll: gtk4::ScrolledWindow,
    pub drawing_area: gtk4::DrawingArea,
    pub navigator_area: gtk4::DrawingArea,
    pub timecode_btn: gtk4::Button,
    pub timecode_label: gtk4::Label,
    pub clock_output_badge: gtk4::Label,
    pub transport_clock: Rc<Cell<TransportClockMode>>,
    pub play_btn: gtk4::Button,
    pub mute_btn: gtk4::ToggleButton,
    /// The level line being dragged. Emptied, the line stays as it was.
    pub level_drag: Rc<RefCell<Option<LevelDrag>>>,
    /// The selected part of a level line.
    pub level_stretch: Rc<RefCell<Option<LevelStretch>>>,
    /// Selected timeline ruler marker ID (`tl.markers`, PR #1575).
    pub selected_marker: Rc<RefCell<Option<String>>>,
    pub auto_enhance_btn: gtk4::MenuButton,
    pub auto_zoom_item: gtk4::Button,
    pub cut_silences_item: gtk4::Button,
    pub smart_cuts_item: gtk4::Button,
    cut_silences_title_lbl: gtk4::Label,
    cut_silences_sub_lbl: gtk4::Label,
    pub add_audio_btn: gtk4::Button,
    pub split_btn: gtk4::Button,
    pub trim_btn: gtk4::Button,
    pub zoom_btn: gtk4::Button,
    pub annotate_btn: gtk4::Button,
    pub clear_timeline_btn: gtk4::Button,
    focus_btn: gtk4::Button,
    pub zoom_out_btn: gtk4::Button,
    pub zoom_scale: gtk4::Scale,
    pub zoom_in_btn: gtk4::Button,
    pub zoom_fit_btn: gtk4::Button,
    pub zoom_label: gtk4::Label,
    pub zoom_level: Rc<Cell<f64>>,
    transport: gtk4::CenterBox,
    left_tools: gtk4::Box,
    center_box: gtk4::Box,
    zoom_controls: gtk4::Box,
    scroll_frac: Rc<Cell<f64>>,
    apply_viewport: Rc<dyn Fn(f64, Option<f64>)>,
    doc: Rc<RefCell<AxcutDocument>>,
    timeline_sec: Rc<RefCell<f64>>,
    doc_rev: Rc<Cell<u64>>,
    model_cache: Rc<RefCell<TimelineModelCache>>,
    backdrop_cache: Rc<RefCell<Option<StaticTimelineBackdrop>>>,
    last_timecode: Rc<RefCell<(String, TransportClockMode, String)>>,
    locale_reg: LocaleRegistry,
}

impl V4TimelineWidget {
    pub fn new(
        doc: Rc<RefCell<AxcutDocument>>,
        timeline_sec: Rc<RefCell<f64>>,
        rtl: Rc<RefCell<bool>>,
        tokens: Rc<RefCell<ThemeTokens>>,
        callbacks: TimelineCallbacks,
    ) -> Self {
        let on_edit_clip = callbacks.on_edit_clip;
        let on_seek = callbacks.on_seek;
        let on_scrub_state = callbacks.on_scrub_state;
        let clip_selection = Rc::new(RefCell::new(None::<String>));
        let sound_selection = Rc::new(RefCell::new(None::<String>));
        let selected_marker = Rc::new(RefCell::new(None::<String>));
        let on_select: Rc<dyn Fn(Option<TimelineSelection>)> = {
            let sound = Rc::clone(&sound_selection);
            let marker_sel = Rc::clone(&selected_marker);
            Rc::new(move |selection| {
                sound.replace(match &selection {
                    Some(TimelineSelection::AudioTrack(id)) => Some(id.clone()),
                    _ => None,
                });
                marker_sel.replace(match &selection {
                    Some(TimelineSelection::Marker(id)) => Some(id.clone()),
                    _ => None,
                });
                (callbacks.on_select)(selection);
            })
        };
        let on_toggle_play = callbacks.on_toggle_play;
        let on_toggle_mute = callbacks.on_toggle_mute;
        // Cut a clip or an added sound in two. The second half ends up selected.
        let split: Rc<dyn Fn(Option<String>)> = {
            let (doc, sec) = (Rc::clone(&doc), Rc::clone(&timeline_sec));
            let (clip, select) = (Rc::clone(&clip_selection), Rc::clone(&on_select));
            Rc::new(move |id| {
                let at = *sec.borrow();
                let Some(id) = (callbacks.on_split_at)(id.as_deref(), at) else {
                    return;
                };
                let sound = doc.borrow().audio_tracks.iter().any(|t| t.id == id);
                clip.replace((!sound).then(|| id.clone()));
                select(Some(if sound {
                    TimelineSelection::AudioTrack(id)
                } else {
                    TimelineSelection::Clip(id)
                }));
            })
        };
        let on_add_trim = callbacks.on_add_trim;
        let on_add_zoom = callbacks.on_add_zoom;
        let on_add_annotation = callbacks.on_add_annotation;
        let on_open_audio = callbacks.on_open_audio;
        let initial_transport_clock = callbacks.initial_transport_clock;
        let on_toggle_transport_clock = callbacks.on_toggle_transport_clock;
        let on_toast = callbacks.on_toast;

        // Chronological time ALWAYS runs left-to-right (`0:00 -> duration`) even in RTL locales
        // (`I18N-RTL-FA`, matching macOS `.environment(\.layoutDirection, .leftToRight)`).
        let _ = rtl;
        let locale_reg = LocaleRegistry::new();
        let init_cat = catalog();

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("openscreen-timeline");
        root.set_height_request(200);
        root.set_direction(gtk4::TextDirection::Ltr);

        // Transport & editing toolbar matching 02_editor_dark.png (exact 50px height)
        let transport = gtk4::CenterBox::new();
        transport.set_height_request(50);
        transport.add_css_class("openscreen-timeline-toolbar");
        transport.set_margin_start(14);
        transport.set_margin_end(14);
        transport.set_direction(gtk4::TextDirection::Ltr);

        let left_tools = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        left_tools.set_valign(gtk4::Align::Center);
        left_tools.set_direction(gtk4::TextDirection::Ltr);

        let make_tool_btn =
            |icon: VectorIcon, fallback: &str, tip_key: &'static str, tip_fallback: &'static str| {
                let b = gtk4::Button::new();
                b.add_css_class("openscreen-timeline-btn");
                b.set_child(Some(&lucide_image(icon, 16, "#8b95a3", fallback)));
                b.set_tooltip_text(Some(&init_cat.t_or(tip_key, tip_fallback)));
                locale_reg.bind_tooltip(&b, tip_key, tip_fallback);
                set_interactive_cursor(&b);
                b
            };

        let make_menu_item = |icon: VectorIcon,
                              fallback: &str,
                              title_key: &'static str,
                              title_fallback: &'static str,
                              sub_key: &'static str,
                              sub_fallback: &'static str|
         -> gtk4::Button {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
            row.set_margin_top(4);
            row.set_margin_bottom(4);
            row.set_margin_start(4);
            row.set_margin_end(4);
            row.append(&lucide_image(icon, 15, "#8b95a3", fallback));
            let text_col = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
            let title_lbl = gtk4::Label::new(Some(&init_cat.t_or(title_key, title_fallback)));
            title_lbl.set_xalign(0.0);
            title_lbl.add_css_class("heading");
            locale_reg.bind_label(&title_lbl, title_key, title_fallback);
            let sub_lbl = gtk4::Label::new(Some(&init_cat.t_or(sub_key, sub_fallback)));
            sub_lbl.set_xalign(0.0);
            sub_lbl.add_css_class("caption");
            sub_lbl.add_css_class("openscreen-muted");
            locale_reg.bind_label(&sub_lbl, sub_key, sub_fallback);
            text_col.append(&title_lbl);
            text_col.append(&sub_lbl);
            row.append(&text_col);

            let btn = gtk4::Button::new();
            btn.add_css_class("flat");
            btn.set_child(Some(&row));
            set_interactive_cursor(&btn);
            btn
        };

        // 1. Auto-enhance MenuButton/Popover (`tl.auto_enhance_menu`: Auto-zoom + Smart cuts)
        let auto_enhance_btn = gtk4::MenuButton::new();
        auto_enhance_btn.add_css_class("flat");
        auto_enhance_btn.add_css_class("openscreen-timeline-btn");
        set_interactive_cursor(&auto_enhance_btn);
        auto_enhance_btn.set_child(Some(&lucide_image(
            VectorIcon::Wand2,
            16,
            "#8b95a3",
            "tools-wizard-symbolic",
        )));
        auto_enhance_btn.set_tooltip_text(Some(
            &init_cat.t_or("timeline.toolbar.autoEnhance", "Auto-enhance"),
        ));
        locale_reg.bind_tooltip(
            &auto_enhance_btn,
            "timeline.toolbar.autoEnhance",
            "Auto-enhance",
        );
        let auto_enhance_popover = gtk4::Popover::new();
        let auto_enhance_list = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        auto_enhance_list.set_margin_top(8);
        auto_enhance_list.set_margin_bottom(8);
        auto_enhance_list.set_margin_start(8);
        auto_enhance_list.set_margin_end(8);
        auto_enhance_list.set_width_request(242);
        let ae_hdr = gtk4::Label::new(Some(
            &init_cat.t_or("timeline.toolbar.autoEnhance", "Auto-enhance"),
        ));
        ae_hdr.add_css_class("caption");
        ae_hdr.add_css_class("openscreen-muted");
        ae_hdr.set_xalign(0.0);
        ae_hdr.set_margin_start(4);
        locale_reg.bind_label(&ae_hdr, "timeline.toolbar.autoEnhance", "Auto-enhance");
        auto_enhance_list.append(&ae_hdr);

        let auto_zoom_item = make_menu_item(
            VectorIcon::ZoomIn,
            "zoom-in-symbolic",
            "timeline.toolbar.automaticZooms",
            "Automatic zooms",
            "timeline.toolbar.automaticZoomsHint",
            "From recorded clicks",
        );
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let dispatch = Rc::clone(&callbacks.on_tool);
            let pop = auto_enhance_popover.downgrade();
            auto_zoom_item.connect_clicked(move |_| {
                if let Some(p) = pop.upgrade() {
                    p.popdown();
                }
                dispatch(Tool::AutoZoom, *sec_ref.borrow());
            });
        }
        let smart_cuts_item = make_menu_item(
            VectorIcon::Scissors,
            "edit-cut-symbolic",
            "timeline.toolbar.smartZoomsAndCuts",
            "Smart cuts",
            "timeline.toolbar.smartZoomsAndCutsHint",
            "With AI",
        );
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let dispatch = Rc::clone(&callbacks.on_tool);
            let pop = auto_enhance_popover.downgrade();
            smart_cuts_item.connect_clicked(move |_| {
                if let Some(p) = pop.upgrade() {
                    p.popdown();
                }
                dispatch(Tool::SmartCuts, *sec_ref.borrow());
            });
        }

        // #1721: Pure-audio "Cut silences" (works WITHOUT Whisper transcript!)
        let cut_silences_title_lbl = gtk4::Label::new(Some(
            &init_cat.t_or("timeline.toolbar.cutSilences", "Cut silences"),
        ));
        cut_silences_title_lbl.set_xalign(0.0);
        cut_silences_title_lbl.add_css_class("heading");
        let cut_silences_sub_lbl = gtk4::Label::new(Some(
            &init_cat.t_or("timeline.toolbar.cutSilencesHint", "From recorded audio"),
        ));
        cut_silences_sub_lbl.set_xalign(0.0);
        cut_silences_sub_lbl.add_css_class("caption");
        cut_silences_sub_lbl.add_css_class("openscreen-muted");
        let cut_silences_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        cut_silences_row.set_margin_top(4);
        cut_silences_row.set_margin_bottom(4);
        cut_silences_row.set_margin_start(4);
        cut_silences_row.set_margin_end(4);
        cut_silences_row.append(&lucide_image(
            VectorIcon::VolumeX,
            15,
            "#8b95a3",
            "audio-volume-muted-symbolic",
        ));
        let cut_silences_col = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
        cut_silences_col.append(&cut_silences_title_lbl);
        cut_silences_col.append(&cut_silences_sub_lbl);
        cut_silences_row.append(&cut_silences_col);
        let cut_silences_item = gtk4::Button::new();
        cut_silences_item.add_css_class("flat");
        cut_silences_item.set_widget_name("timeline-cut-audio-silences");
        cut_silences_item.set_child(Some(&cut_silences_row));
        set_interactive_cursor(&cut_silences_item);
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let dispatch = Rc::clone(&callbacks.on_tool);
            let pop = auto_enhance_popover.downgrade();
            cut_silences_item.connect_clicked(move |_| {
                if let Some(p) = pop.upgrade() {
                    p.popdown();
                }
                dispatch(Tool::CutAudioSilences, *sec_ref.borrow());
            });
        }

        auto_enhance_list.append(&auto_zoom_item);
        auto_enhance_list.append(&cut_silences_item);
        auto_enhance_list.append(&smart_cuts_item);
        auto_enhance_popover.set_child(Some(&auto_enhance_list));
        auto_enhance_btn.set_popover(Some(&auto_enhance_popover));

        // 2. Add Trim button (`tl.add_trim` — Scissors icon -> Add Trim, NOT Split!)
        let trim_btn = make_tool_btn(
            VectorIcon::Scissors,
            "edit-cut-symbolic",
            "timeline.buttons.addTrim",
            "Add trim cut (T)",
        );
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_add_trim);
            trim_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        let annotate_btn = make_tool_btn(
            VectorIcon::MessageSquare,
            "insert-text-symbolic",
            "timeline.buttons.addAnnotation",
            "Add annotation (A)",
        );
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_add_annotation);
            annotate_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        // 3. Add Audio button (directly triggers audio file import)
        let add_audio_btn = make_tool_btn(
            VectorIcon::AudioLines,
            "audio-x-generic-symbolic",
            "timeline.audio.importFile",
            "Import audio file",
        );
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let dispatch = Rc::clone(&callbacks.on_tool);
            add_audio_btn.connect_clicked(move |_| {
                dispatch(Tool::Audio, *sec_ref.borrow());
            });
        }

        let speed_btn = make_tool_btn(
            VectorIcon::Clock,
            "preferences-system-time-symbolic",
            "timeline.buttons.addSpeed",
            "Add speed (S)",
        );

        let zoom_btn = make_tool_btn(
            VectorIcon::ZoomIn,
            "zoom-in-symbolic",
            "timeline.buttons.addZoom",
            "Add zoom region (Z)",
        );
        {
            let sec_ref = Rc::clone(&timeline_sec);
            let cb = Rc::clone(&on_add_zoom);
            zoom_btn.connect_clicked(move |_| cb(*sec_ref.borrow()));
        }

        let focus_btn = make_tool_btn(
            VectorIcon::Crosshair,
            "find-location-symbolic",
            "timeline.buttons.autoFocusAll",
            "Auto-focus all zooms",
        );
        let layout_btn = make_tool_btn(
            VectorIcon::PanelsTopLeft,
            "view-grid-symbolic",
            "timeline.buttons.addCameraFullscreen",
            "Change layout here (C)",
        );

        // Dedicated Split Clip button (custom split-halves + blade SVG matching Windows/macOS/v2.5)
        let split_btn = make_tool_btn(
            VectorIcon::SlidersVertical,
            "view-dual-symbolic",
            "timeline.toolbar.splitAtPlayhead",
            "Split clip at playhead",
        );
        split_btn.set_child(Some(&split_clip_image(16, "#8b95a3")));
        {
            let split = Rc::clone(&split);
            let sound = Rc::clone(&sound_selection);
            split_btn.connect_clicked(move |_| {
                let selected = sound.borrow().clone();
                split(selected);
            });
        }

        // 4. Clear Timeline button (`tl.clear_timeline` — Eraser icon + confirmation + Undo!)
        let clear_timeline_btn = make_tool_btn(
            VectorIcon::Eraser,
            "edit-clear-all-symbolic",
            "timeline.buttons.clearTimeline",
            "Clear timeline — remove all zooms, trims, speeds, annotations and layout changes",
        );
        clear_timeline_btn.set_sensitive(tools::has_clearable_timeline_regions(&doc.borrow()));

        for (button, tool) in [
            (&speed_btn, Tool::Speed),
            (&focus_btn, Tool::AutoFocus),
            (&layout_btn, Tool::Layout),
            (&clear_timeline_btn, Tool::ClearTimeline),
        ] {
            let sec_ref = Rc::clone(&timeline_sec);
            let dispatch = Rc::clone(&callbacks.on_tool);
            button.connect_clicked(move |_| {
                let sec = *sec_ref.borrow();
                dispatch(tool, sec);
            });
        }

        let mute_btn = gtk4::ToggleButton::new();
        mute_btn.add_css_class("openscreen-timeline-btn");
        set_interactive_cursor(&mute_btn);
        mute_btn.set_child(Some(&lucide_image(
            VectorIcon::VolumeX,
            15,
            "#8b95a3",
            "audio-volume-muted-symbolic",
        )));
        mute_btn.set_tooltip_text(Some(
            &init_cat.t_or("settings.audio.muteRecording", "Mute recording"),
        ));
        locale_reg.bind_tooltip(&mute_btn, "settings.audio.muteRecording", "Mute recording");
        mute_btn.set_visible(false);
        {
            let cb = Rc::clone(&on_toggle_mute);
            mute_btn.connect_clicked(move |_| cb());
        }

        let level_help_label = gtk4::Label::new(None);
        level_help_label.add_css_class("caption");
        level_help_label.add_css_class("openscreen-muted");
        level_help_label.set_wrap(true);
        level_help_label.set_lines(3);
        level_help_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        level_help_label.set_justify(gtk4::Justification::Center);
        level_help_label.set_can_target(false);
        level_help_label.set_visible(false);

        let sep1 = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        sep1.add_css_class("openscreen-hud-divider");
        let sep2 = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        sep2.add_css_class("openscreen-hud-divider");

        left_tools.append(&auto_enhance_btn);
        left_tools.append(&sep1);
        left_tools.append(&trim_btn);
        left_tools.append(&annotate_btn);
        left_tools.append(&add_audio_btn);
        left_tools.append(&speed_btn);
        left_tools.append(&zoom_btn);
        left_tools.append(&focus_btn);
        left_tools.append(&layout_btn);
        left_tools.append(&split_btn);
        left_tools.append(&sep2);
        left_tools.append(&clear_timeline_btn);
        left_tools.append(&mute_btn);
        transport.set_start_widget(Some(&left_tools));

        // Center: circular Play/Pause + clickable Timecode / Output duration toggle (#1806)
        let center_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        center_box.set_valign(gtk4::Align::Center);
        center_box.set_direction(gtk4::TextDirection::Ltr);
        let play_btn = gtk4::Button::new();
        play_btn.add_css_class("openscreen-play-circle");
        set_interactive_cursor(&play_btn);
        play_btn.set_child(Some(&lucide_image(
            VectorIcon::Play,
            15,
            "#0a0d12",
            "media-playback-start-symbolic",
        )));
        play_btn.set_tooltip_text(Some(
            &init_cat.t_or("shortcuts.actions.playPause", "Play / Pause (Space)"),
        ));
        locale_reg.bind_tooltip(
            &play_btn,
            "shortcuts.actions.playPause",
            "Play / Pause (Space)",
        );
        {
            let cb = Rc::clone(&on_toggle_play);
            play_btn.connect_clicked(move |_| cb());
        }
        let transport_clock = Rc::new(Cell::new(initial_transport_clock));
        let (init_tc_text, init_tc_tip) =
            format_transport_clock_display(&doc.borrow(), 0.0, initial_transport_clock, &init_cat);
        let timecode_label = gtk4::Label::new(Some(&init_tc_text));
        timecode_label.add_css_class("monospace");
        timecode_label.add_css_class("openscreen-timecode");
        timecode_label.set_direction(gtk4::TextDirection::Ltr);
        timecode_label
            .pango_context()
            .set_base_dir(gtk4::pango::Direction::Ltr);

        let clock_output_badge = gtk4::Label::new(Some(
            &init_cat.t_or("editor.transport.output", "Output"),
        ));
        clock_output_badge.add_css_class("caption");
        clock_output_badge.add_css_class("openscreen-badge-accent");
        clock_output_badge.set_visible(initial_transport_clock.is_output());

        let timecode_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        timecode_box.set_valign(gtk4::Align::Center);
        timecode_box.set_direction(gtk4::TextDirection::Ltr);
        timecode_box.append(&timecode_label);
        timecode_box.append(&clock_output_badge);

        let timecode_btn = gtk4::Button::new();
        timecode_btn.set_widget_name("timeline-transport-clock");
        timecode_btn.add_css_class("flat");
        timecode_btn.add_css_class("openscreen-timecode-btn");
        timecode_btn.set_direction(gtk4::TextDirection::Ltr);
        timecode_btn.set_focus_on_click(false);
        timecode_btn.set_tooltip_text(Some(&init_tc_tip));
        timecode_btn.set_child(Some(&timecode_box));
        set_interactive_cursor(&timecode_btn);

        let last_timecode = Rc::new(RefCell::new((
            init_tc_text,
            initial_transport_clock,
            init_tc_tip,
        )));
        {
            let clock_ref = Rc::clone(&transport_clock);
            let doc_ref = Rc::clone(&doc);
            let sec_ref = Rc::clone(&timeline_sec);
            let lbl_ref = timecode_label.clone();
            let badge_ref = clock_output_badge.clone();
            let last_tc = Rc::clone(&last_timecode);
            let persist_cb = Rc::clone(&on_toggle_transport_clock);
            timecode_btn.connect_clicked(move |btn| {
                let next_mode = clock_ref.get().toggled();
                clock_ref.set(next_mode);
                let cat = catalog();
                let (next_text, next_tip) = format_transport_clock_display(
                    &doc_ref.borrow(),
                    *sec_ref.borrow(),
                    next_mode,
                    &cat,
                );
                lbl_ref.set_text(&next_text);
                badge_ref.set_visible(next_mode.is_output());
                btn.set_tooltip_text(Some(&next_tip));
                *last_tc.borrow_mut() = (next_text, next_mode, next_tip);
                persist_cb(next_mode);
            });
        }
        center_box.append(&play_btn);
        center_box.append(&timecode_btn);
        transport.set_center_widget(Some(&center_box));

        // 5. Right: Interactive timeline zoom controls (`-` / slider / `+` / scale / Fit)
        let zoom_controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        zoom_controls.set_valign(gtk4::Align::Center);
        zoom_controls.set_direction(gtk4::TextDirection::Ltr);

        let zoom_out_btn = make_tool_btn(
            VectorIcon::Minus,
            "zoom-out-symbolic",
            "common.actions.zoomOut",
            "Zoom out timeline (Ctrl+Scroll)",
        );
        let zoom_scale =
            gtk4::Scale::with_range(gtk4::Orientation::Horizontal, ZOOM_MIN, ZOOM_MAX, 0.1);
        zoom_scale.set_value(ZOOM_MIN);
        zoom_scale.set_draw_value(false);
        zoom_scale.set_width_request(92);
        zoom_scale.set_direction(gtk4::TextDirection::Ltr);
        zoom_scale.set_tooltip_text(Some(
            &init_cat.t_or("timeline.labels.zoomTip", "Timeline zoom (1× – 12×)"),
        ));
        locale_reg.bind_tooltip(
            &zoom_scale,
            "timeline.labels.zoomTip",
            "Timeline zoom (1× – 12×)",
        );
        set_interactive_cursor(&zoom_scale);
        let zoom_in_btn = make_tool_btn(
            VectorIcon::Plus,
            "zoom-in-symbolic",
            "common.actions.zoomIn",
            "Zoom in timeline (Ctrl+Scroll)",
        );
        let zoom_label = gtk4::Label::new(Some("1.0×"));
        zoom_label.add_css_class("caption");
        zoom_label.add_css_class("monospace");
        zoom_label.add_css_class("openscreen-muted");
        zoom_label.set_width_chars(5);
        zoom_label.set_direction(gtk4::TextDirection::Ltr);
        zoom_label
            .pango_context()
            .set_base_dir(gtk4::pango::Direction::Ltr);
        let init_locale = ACTIVE_TIMELINE_LOCALE.with(|loc| {
            let cur = loc.borrow();
            if cur.is_empty() {
                LocaleCatalog::from_system_language().locale
            } else {
                cur.clone()
            }
        });
        let (fit_label, fit_tip) = fit_button_strings(&init_locale);
        let zoom_fit_btn = gtk4::Button::with_label(fit_label);
        zoom_fit_btn.add_css_class("openscreen-seg-btn");
        set_interactive_cursor(&zoom_fit_btn);
        zoom_fit_btn.set_tooltip_text(Some(fit_tip));
        TIMELINE_FIT_BUTTONS.with(|slot| {
            slot.borrow_mut().push(zoom_fit_btn.downgrade());
        });

        zoom_controls.append(&zoom_out_btn);
        zoom_controls.append(&zoom_scale);
        zoom_controls.append(&zoom_in_btn);
        zoom_controls.append(&zoom_label);
        zoom_controls.append(&zoom_fit_btn);
        transport.set_end_widget(Some(&zoom_controls));

        // Over the toolbar, so that its sentences never move the buttons.
        let toolbar = gtk4::Overlay::new();
        toolbar.set_child(Some(&transport));
        toolbar.add_overlay(&level_help_label);
        root.append(&toolbar);

        // Stateful zoom & viewport scroll tracking
        let zoom_level = Rc::new(Cell::new(ZOOM_MIN));
        let scroll_frac = Rc::new(Cell::new(0.0_f64));
        let viewport_width = Rc::new(Cell::new(800.0_f64));
        let syncing_zoom = Rc::new(Cell::new(false));
        let syncing_scroll = Rc::new(Cell::new(false));

        let drawing_area = gtk4::DrawingArea::new();
        drawing_area.set_hexpand(true);
        drawing_area.set_vexpand(true);
        drawing_area.set_content_height(230);
        drawing_area.set_focusable(true);
        drawing_area.set_has_tooltip(true);
        drawing_area.set_direction(gtk4::TextDirection::Ltr);
        mark_custom_cursor(&drawing_area);

        let timeline_scroll = gtk4::ScrolledWindow::new();
        timeline_scroll.set_hexpand(true);
        timeline_scroll.set_vexpand(true);
        timeline_scroll.set_min_content_width(240);
        timeline_scroll.set_propagate_natural_width(false);
        timeline_scroll.set_hscrollbar_policy(gtk4::PolicyType::External);
        timeline_scroll.set_vscrollbar_policy(gtk4::PolicyType::Never);
        timeline_scroll.set_direction(gtk4::TextDirection::Ltr);
        timeline_scroll.set_child(Some(&drawing_area));

        let navigator_area = gtk4::DrawingArea::new();
        navigator_area.set_hexpand(true);
        navigator_area.set_vexpand(false);
        navigator_area.set_content_height(24);
        navigator_area.set_margin_top(2);
        navigator_area.set_margin_bottom(2);
        navigator_area.set_direction(gtk4::TextDirection::Ltr);
        navigator_area.set_tooltip_text(Some(&init_cat.t_or(
            "timeline.labels.panTip",
            "Drag thumb to pan · Drag edges to zoom · Double-click to fit",
        )));
        locale_reg.bind_tooltip(
            &navigator_area,
            "timeline.labels.panTip",
            "Drag thumb to pan · Drag edges to zoom · Double-click to fit",
        );
        mark_custom_cursor(&navigator_area);

        let apply_viewport: Rc<dyn Fn(f64, Option<f64>)> = {
            let zoom_ref = Rc::clone(&zoom_level);
            let scroll_ref = Rc::clone(&scroll_frac);
            let vp_ref = Rc::clone(&viewport_width);
            let sync_z = Rc::clone(&syncing_zoom);
            let sync_s = Rc::clone(&syncing_scroll);
            let area_ref = drawing_area.clone();
            let nav_ref = navigator_area.clone();
            let sc_ref = timeline_scroll.clone();
            let scale_ref = zoom_scale.clone();
            let lbl_ref = zoom_label.clone();
            Rc::new(move |target_zoom: f64, explicit_start: Option<f64>| {
                let old_zoom = zoom_ref.get().clamp(ZOOM_MIN, ZOOM_MAX);
                let (next_zoom, next_start) = compute_zoom_viewport(
                    old_zoom,
                    scroll_ref.get(),
                    target_zoom,
                    explicit_start,
                );
                zoom_ref.set(next_zoom);
                scroll_ref.set(next_start);

                sync_z.set(true);
                scale_ref.set_value(next_zoom);
                sync_z.set(false);
                lbl_ref.set_text(&format!("{next_zoom:.1}×"));

                let vp = vp_ref.get().max(320.0);
                let content_w = (vp * next_zoom).round().max(vp) as i32;
                if area_ref.content_width() != content_w {
                    area_ref.set_content_width(content_w);
                }

                let hadj = sc_ref.hadjustment();
                let target_upper = f64::from(content_w).max(hadj.upper());
                let max_px = (target_upper - hadj.page_size()).max(0.0);
                sync_s.set(true);
                hadj.set_value((next_start * target_upper).clamp(0.0, max_px));
                sync_s.set(false);

                let sc_idle = sc_ref.clone();
                let scroll_idle = Rc::clone(&scroll_ref);
                let sync_idle = Rc::clone(&sync_s);
                let nav_idle = nav_ref.clone();
                gtk4::glib::idle_add_local_once(move || {
                    let adj = sc_idle.hadjustment();
                    let upper = adj.upper().max(1.0);
                    let max_v = (upper - adj.page_size()).max(0.0);
                    let target_px = (scroll_idle.get() * upper).clamp(0.0, max_v);
                    sync_idle.set(true);
                    adj.set_value(target_px);
                    sync_idle.set(false);
                    nav_idle.queue_draw();
                });

                area_ref.queue_draw();
                nav_ref.queue_draw();
            })
        };

        // Wire `-`, `+`, `Fit`, and zoom slider
        {
            let zoom_ref = Rc::clone(&zoom_level);
            let apply_vp = Rc::clone(&apply_viewport);
            zoom_out_btn.connect_clicked(move |_| {
                apply_vp(zoom_ref.get() / 1.25, None);
            });
        }
        {
            let zoom_ref = Rc::clone(&zoom_level);
            let apply_vp = Rc::clone(&apply_viewport);
            zoom_in_btn.connect_clicked(move |_| {
                apply_vp(zoom_ref.get() * 1.25, None);
            });
        }
        {
            let apply_vp = Rc::clone(&apply_viewport);
            zoom_fit_btn.connect_clicked(move |_| {
                apply_vp(ZOOM_MIN, Some(0.0));
            });
        }
        {
            let sync_z = Rc::clone(&syncing_zoom);
            let apply_vp = Rc::clone(&apply_viewport);
            zoom_scale.connect_value_changed(move |sc| {
                if sync_z.get() {
                    return;
                }
                apply_vp(sc.value(), None);
            });
        }

        // Sync viewport width on resize of the fixed-width bottom navigator bar
        {
            let vp_ref = Rc::clone(&viewport_width);
            let zoom_ref = Rc::clone(&zoom_level);
            let scroll_ref = Rc::clone(&scroll_frac);
            let sync_s = Rc::clone(&syncing_scroll);
            let area_ref = drawing_area.clone();
            let sc_ref = timeline_scroll.clone();
            let tr_ref = transport.clone();
            let lt_ref = left_tools.clone();
            let cb_ref = center_box.clone();
            let zc_ref = zoom_controls.clone();
            let zs_ref = zoom_scale.clone();
            let zl_ref = zoom_label.clone();
            navigator_area.connect_resize(move |nav, width, _height| {
                let compact = width > 0 && width < 1040;
                zs_ref.set_width_request(if compact { 60 } else { 92 });
                zl_ref.set_visible(!compact);
                tr_ref.set_margin_start(if compact { 6 } else { 14 });
                tr_ref.set_margin_end(if compact { 6 } else { 14 });
                lt_ref.set_spacing(if compact { 1 } else { 2 });
                cb_ref.set_spacing(if compact { 6 } else { 12 });
                zc_ref.set_spacing(if compact { 2 } else { 4 });

                let vp = f64::from(width.max(320));
                if (vp_ref.get() - vp).abs() < 0.5 {
                    return;
                }
                vp_ref.set(vp);
                let content_w = (vp * zoom_ref.get().clamp(ZOOM_MIN, ZOOM_MAX))
                    .round()
                    .max(vp) as i32;
                if area_ref.content_width() != content_w {
                    area_ref.set_content_width(content_w);
                }
                let hadj = sc_ref.hadjustment();
                let upper = hadj.upper().max(f64::from(content_w));
                let max_v = (upper - hadj.page_size()).max(0.0);
                sync_s.set(true);
                hadj.set_value((scroll_ref.get() * upper).clamp(0.0, max_v));
                sync_s.set(false);
                nav.queue_draw();
            });
        }

        // Keep navigator bar synced when timeline scrolls horizontally
        {
            let zoom_ref = Rc::clone(&zoom_level);
            let scroll_ref = Rc::clone(&scroll_frac);
            let sync_s = Rc::clone(&syncing_scroll);
            let nav_ref = navigator_area.clone();
            let area_ref = drawing_area.clone();
            timeline_scroll
                .hadjustment()
                .connect_value_changed(move |adj| {
                    area_ref.queue_draw();
                    if sync_s.get() {
                        return;
                    }
                    let upper = adj.upper().max(1.0);
                    let max_v = (upper - adj.page_size()).max(0.0);
                    if max_v > 0.5 {
                        let max_start = (1.0 - 1.0 / zoom_ref.get().max(ZOOM_MIN)).max(0.0);
                        scroll_ref.set((adj.value() / upper).clamp(0.0, max_start));
                    } else {
                        scroll_ref.set(0.0);
                    }
                    nav_ref.queue_draw();
                });
        }

        // Ctrl+Scroll zooms the timeline; Shift+Scroll / horizontal wheel pans the viewport
        {
            let scroll_ctrl =
                gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
            scroll_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let zoom_ref = Rc::clone(&zoom_level);
            let scroll_ref = Rc::clone(&scroll_frac);
            let sync_s = Rc::clone(&syncing_scroll);
            let apply_vp = Rc::clone(&apply_viewport);
            let sc_ref = timeline_scroll.clone();
            let nav_ref = navigator_area.clone();
            scroll_ctrl.connect_scroll(move |ctrl, dx, dy| {
                let mods = ctrl.current_event_state();
                if mods.contains(gtk4::gdk::ModifierType::CONTROL_MASK) {
                    let delta = if dy.abs() > 0.001 { dy } else { dx };
                    if delta.abs() > 0.001 {
                        let factor = if delta < 0.0 { 1.18 } else { 1.0 / 1.18 };
                        apply_vp(zoom_ref.get() * factor, None);
                    }
                    return gtk4::glib::Propagation::Stop;
                }
                if mods.contains(gtk4::gdk::ModifierType::SHIFT_MASK) || dx.abs() > 0.001 {
                    let delta = if dx.abs() > 0.001 { dx } else { dy };
                    let hadj = sc_ref.hadjustment();
                    let upper = hadj.upper().max(1.0);
                    let max_v = (upper - hadj.page_size()).max(0.0);
                    if max_v > 0.5 {
                        let next_px = (hadj.value() + delta * 56.0).clamp(0.0, max_v);
                        let max_start = (1.0 - 1.0 / zoom_ref.get().max(ZOOM_MIN)).max(0.0);
                        scroll_ref.set((next_px / upper).clamp(0.0, max_start));
                        sync_s.set(true);
                        hadj.set_value(next_px);
                        sync_s.set(false);
                        nav_ref.queue_draw();
                    }
                    return gtk4::glib::Propagation::Stop;
                }
                gtk4::glib::Propagation::Proceed
            });
            timeline_scroll.add_controller(scroll_ctrl);
        }

        let movement = Rc::new(RefCell::new(None::<edit::Drag>));
        let drag_mode = Rc::new(Cell::new(TimelineDragMode::Idle));
        let last_hover = Rc::new(Cell::new(None::<(f64, f64)>));
        let last_area_cursor = Rc::new(Cell::new("default"));
        let doc_rev = Rc::new(Cell::new(0u64));
        let model_cache = Rc::new(RefCell::new(TimelineModelCache::default()));
        let backdrop_cache: Rc<RefCell<Option<StaticTimelineBackdrop>>> =
            Rc::new(RefCell::new(None));

        let level_drag = Rc::new(RefCell::new(None::<LevelDrag>));
        let level_stretch = Rc::new(RefCell::new(None::<LevelStretch>));
        let level_menu_target = Rc::new(RefCell::new(None::<LevelTarget>));

        let apply_area_cursor: Rc<dyn Fn(&'static str)> = {
            let cur_slot = Rc::clone(&last_area_cursor);
            let area_c = drawing_area.clone();
            Rc::new(move |name: &'static str| {
                if cur_slot.get() != name {
                    cur_slot.set(name);
                    area_c.set_cursor_from_name(Some(name));
                }
            })
        };

        let sync_level_help: Rc<dyn Fn()> = {
            let doc_ref = Rc::clone(&doc);
            let cache_ref = Rc::clone(&model_cache);
            let level_ref = Rc::clone(&level_drag);
            let stretch_ref = Rc::clone(&level_stretch);
            let menu_ref = Rc::clone(&level_menu_target);
            let hover_ref = Rc::clone(&last_hover);
            let mode_ref = Rc::clone(&drag_mode);
            let (help_lbl, toolbar) = (level_help_label.clone(), toolbar.clone());
            let taken = [left_tools.clone(), center_box.clone(), zoom_controls.clone()];
            Rc::new(move || {
                let text = if matches!(
                    mode_ref.get(),
                    TimelineDragMode::PlayheadScrub | TimelineDragMode::PillEdit
                ) {
                    None
                } else {
                    let catalog = catalog();
                    cache_ref.borrow().model.as_ref().and_then(|model| {
                        volume::help(
                            &doc_ref.borrow(),
                            model,
                            level_ref.borrow().as_ref(),
                            stretch_ref.borrow().as_ref(),
                            hover_ref.get(),
                            menu_ref.borrow().is_some(),
                            &catalog,
                        )
                    })
                };
                // The widest free part of the toolbar.
                let ends: Vec<_> = taken.iter().filter_map(|w| w.compute_bounds(&toolbar)).collect();
                let gap = ends.windows(2)
                    .map(|w| (w[0].x() + w[0].width() + 14., w[1].x() - 14.))
                    .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
                    .filter(|(start, end)| end - start >= 80.);
                let (Some(text), Some((start, end))) = (text, gap) else {
                    help_lbl.set_visible(false);
                    return;
                };
                if help_lbl.text() != text {
                    help_lbl.set_text(&text);
                }
                help_lbl.set_margin_start(start as i32);
                help_lbl.set_margin_end((toolbar.width() - end as i32).max(0));
                help_lbl.set_visible(true);
            })
        };

        let sync_hover_cursor: Rc<dyn Fn()> = {
            let hover_ref = Rc::clone(&last_hover);
            let doc_ref = Rc::clone(&doc);
            let rev_ref = Rc::clone(&doc_rev);
            let cache_ref = Rc::clone(&model_cache);
            let sec_ref = Rc::clone(&timeline_sec);
            let zoom_ref = Rc::clone(&zoom_level);
            let stretch_ref = Rc::clone(&level_stretch);
            let menu_ref = Rc::clone(&level_menu_target);
            let shown_ref = timeline_scroll.hadjustment();
            let area_ref = drawing_area.clone();
            let set_cur = Rc::clone(&apply_area_cursor);
            Rc::new(move || {
                let Some((hx, hy)) = hover_ref.get() else {
                    set_cur("default");
                    return;
                };
                let width = f64::from(area_ref.width().max(1));
                let height = f64::from(area_ref.height().max(1));
                let doc_b = doc_ref.borrow();
                let mut cache = cache_ref.borrow_mut();
                let (_, model) = cache.get_or_build(
                    &doc_b,
                    rev_ref.get(),
                    *sec_ref.borrow(),
                    (width, height),
                    false,
                    zoom_ref.get(),
                );
                let view = (shown_ref.value(), shown_ref.page_size());
                let catalog = catalog();
                let stretch_b = stretch_ref.borrow();
                let on_bar = volume::stretch_bar(
                    model,
                    stretch_b.as_ref(),
                    view,
                    false,
                    menu_ref.borrow().is_some(),
                    &catalog,
                )
                .iter()
                .any(|b| {
                    hx >= b.rect.x
                        && hx <= b.rect.x + b.rect.width
                        && hy >= b.rect.y
                        && hy <= b.rect.y + b.rect.height
                });
                if on_bar {
                    set_cur("pointer");
                } else {
                    set_cur(timeline_hover_cursor_name_with(
                        model,
                        stretch_b.as_ref(),
                        width,
                        hx,
                        hy,
                    ));
                }
            })
        };

        {
            let (doc, cache, backdrop) = (
                Rc::clone(&doc),
                Rc::clone(&model_cache),
                Rc::clone(&backdrop_cache),
            );
            let hadj_ref = timeline_scroll.hadjustment();
            let area = drawing_area.downgrade();
            gtk4::glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
                let Some(area) = area.upgrade() else {
                    return gtk4::glib::ControlFlow::Break;
                };
                if let (Ok(doc), Ok(mut cache)) = (doc.try_borrow(), cache.try_borrow_mut()) {
                    let canvas_w = f64::from(area.width().max(area.content_width()).max(320));
                    let viewport = compute_wave_viewport(
                        timeline_span_duration_sec(&doc),
                        canvas_w,
                        hadj_ref.value(),
                        hadj_ref.page_size(),
                        false,
                    );
                    if cache.waves.poll_viewport(&doc, viewport) {
                        cache.invalidate();
                        backdrop.replace(None);
                        area.queue_draw();
                    }
                }
                gtk4::glib::ControlFlow::Continue
            });
        }

        {
            let doc_ref = Rc::clone(&doc);
            let rev_ref = Rc::clone(&doc_rev);
            let cache_ref = Rc::clone(&model_cache);
            let bg_cache_ref = Rc::clone(&backdrop_cache);
            let sec_ref = Rc::clone(&timeline_sec);
            let tok_ref = Rc::clone(&tokens);
            let zoom_ref = Rc::clone(&zoom_level);
            let movement = Rc::clone(&movement);
            let level_ref = Rc::clone(&level_drag);
            let stretch_ref = Rc::clone(&level_stretch);
            let menu_ref = Rc::clone(&level_menu_target);
            let hover_ref = Rc::clone(&last_hover);
            let marker_sel_ref = Rc::clone(&selected_marker);
            let shown_ref = timeline_scroll.hadjustment();
            drawing_area.set_draw_func(move |area, cr, width, height| {
                let w = width as f64;
                let h = height as f64;
                let tok = *tok_ref.borrow();
                let is_light = tok.bg.r > 0.5;
                let scale = area.scale_factor().max(1);
                let doc_b = doc_ref.borrow();
                let mut cache = cache_ref.borrow_mut();
                let view = (shown_ref.value(), shown_ref.page_size());
                cache.shown = view;
                let (model_key, model) = cache.get_or_build(
                    &doc_b,
                    rev_ref.get(),
                    *sec_ref.borrow(),
                    (w, h),
                    false,
                    zoom_ref.get(),
                );

                // Blit cached static lanes/ruler/pills at HiDPI resolution so playhead movement
                // only paints the 1.6px playhead needle (<0.2ms) instead of rebuilding all lanes!
                // While actively dragging a level line, render live so the curve follows the line.
                let drag_b = level_ref.borrow();
                let px_w = width.saturating_mul(scale);
                let px_h = height.saturating_mul(scale);
                let can_cache_surface =
                    drag_b.is_none() && px_w > 0 && px_h > 0 && px_w <= 8192 && px_h <= 2048;
                if can_cache_surface {
                    let bg_key = StaticBackdropKey {
                        model_key,
                        is_light,
                        scale_factor: scale,
                        shown_x_px: view.0.round() as i32,
                        shown_w_px: view.1.round() as i32,
                    };
                    let mut bg_slot = bg_cache_ref.borrow_mut();
                    let need_rebuild = bg_slot.as_ref().is_none_or(|b| b.key != bg_key);
                    if need_rebuild {
                        if let Ok(surf) = gtk4::cairo::ImageSurface::create(
                            gtk4::cairo::Format::ARgb32,
                            px_w,
                            px_h,
                        ) {
                            surf.set_device_scale(f64::from(scale), f64::from(scale));
                            if let Ok(bg_cr) = gtk4::cairo::Context::new(&surf) {
                                draw_timeline_static_lanes_fitted(&bg_cr, w, h, model, &tok, None);
                                drop(bg_cr);
                                *bg_slot = Some(StaticTimelineBackdrop {
                                    key: bg_key,
                                    surface: surf,
                                });
                            }
                        }
                    }
                    if let Some(bg) = bg_slot.as_ref() {
                        let _ = cr.set_source_surface(&bg.surface, 0.0, 0.0);
                        let _ = cr.paint();
                    } else {
                        draw_timeline_static_lanes_fitted(cr, w, h, model, &tok, drag_b.as_ref());
                    }
                } else {
                    draw_timeline_static_lanes_fitted(cr, w, h, model, &tok, drag_b.as_ref());
                }

                let pointer = hover_ref.get().filter(|_| movement.borrow().is_none());
                let drag_active = drag_b.is_some() || movement.borrow().is_some();
                for pill in &model.pills {
                    if pill.lane == TimelineTrackLane::Clip {
                        volume::draw_clip_strip(cr, pill, pointer, drag_active);
                    }
                }
                let catalog = catalog();
                volume::draw(
                    cr,
                    model,
                    drag_b.as_ref(),
                    stretch_ref.borrow().as_ref(),
                    menu_ref.borrow().as_ref(),
                    pointer,
                    view,
                    &catalog,
                );
                draw_timeline_markers(
                    cr,
                    w,
                    h,
                    model,
                    marker_sel_ref.borrow().as_deref(),
                    pointer,
                );
                draw_timeline_playhead(cr, w, h, model, &tok);
                if let Some(drag) = movement.borrow().as_ref() {
                    drag.draw(model, cr, w, is_light);
                }
            });
        }

        // Primary click & drag anywhere on empty timeline (ruler, playhead, or empty track lane)
        // immediately seeks & scrubs playhead; clips, pills, resize handles & clip pencil badge
        // keep their dedicated selection/reorder/resize/modal behaviors.
        let click = gtk4::GestureClick::new();
        click.set_button(1);
        let drag = gtk4::GestureDrag::new();
        drag.set_button(1);
        let drag_start_x = Rc::new(RefCell::new(0.0_f64));
        // A press on a curve or on the bar of its selected part belongs to them.
        // The strip above moves the clip.
        let press_level: Rc<dyn Fn(f64, f64, bool) -> bool> = {
            let doc_ref = Rc::clone(&doc);
            let cache_ref = Rc::clone(&model_cache);
            let level_ref = Rc::clone(&level_drag);
            let stretch_ref = Rc::clone(&level_stretch);
            let menu_ref = Rc::clone(&level_menu_target);
            let mode_ref = Rc::clone(&drag_mode);
            let selected = Rc::clone(&clip_selection);
            let select_cb = Rc::clone(&on_select);
            let open_audio_cb = Rc::clone(&on_open_audio);
            let edit_cb = Rc::clone(&callbacks.on_edit);
            let shown_ref = timeline_scroll.hadjustment();
            let area_ref = drawing_area.clone();
            let help_cb = Rc::clone(&sync_level_help);
            Rc::new(move |x, y, alt_down| {
                // 1. Check the floating Mute / Lower / Restore bar above a selected stretch.
                let bar_hit = {
                    let stretch_b = stretch_ref.borrow();
                    let catalog = catalog();
                    let view = (shown_ref.value(), shown_ref.page_size());
                    cache_ref.borrow().model.as_ref().and_then(|model| {
                        let bar = volume::stretch_bar(
                            model,
                            stretch_b.as_ref(),
                            view,
                            false,
                            menu_ref.borrow().is_some(),
                            &catalog,
                        );
                        let button = bar.into_iter().find(|b| {
                            x >= b.rect.x
                                && x <= b.rect.x + b.rect.width
                                && y >= b.rect.y
                                && y <= b.rect.y + b.rect.height
                        })?;
                        let lane = stretch_b
                            .as_ref()
                            .and_then(|s| model.levels.iter().find(|l| l.target == s.target))
                            .cloned();
                        Some((button, lane))
                    })
                };
                if let Some((button, lane)) = bar_hit {
                    if button.enabled {
                        if let Some(lane) = lane {
                            let cmd = lane.edited(button.edit).command(&doc_ref.borrow());
                            if !matches!(button.edit, LevelEdit::LowerStretch { .. }) {
                                stretch_ref.replace(None);
                            }
                            edit_cb(TimelineEdit::Command(Box::new(cmd)));
                        }
                    }
                    mode_ref.set(TimelineDragMode::LevelBar);
                    area_ref.queue_draw();
                    help_cb();
                    return true;
                }

                // 2. Otherwise dismiss any previous stretch selection and test the curve lanes.
                let prev_stretch = stretch_ref.take();
                if prev_stretch.is_some() {
                    area_ref.queue_draw();
                }
                let lane = cache_ref
                    .borrow()
                    .model
                    .as_ref()
                    .and_then(|m| volume::lane_at(m, x, y))
                    .filter(|l| !(alt_down && l.sound == LevelSound::Added))
                    .cloned();
                let Some(level) = lane.and_then(|lane| {
                    LevelDrag::press(lane, prev_stretch.as_ref(), x, y)
                }) else {
                    help_cb();
                    return false;
                };
                let (clip, selection, is_clip) = match &level.lane.target {
                    LevelTarget::Clip { clip_id, .. } => (
                        Some(clip_id.clone()),
                        TimelineSelection::Clip(clip_id.clone()),
                        true,
                    ),
                    LevelTarget::Track { track_id } => {
                        (None, TimelineSelection::AudioTrack(track_id.clone()), false)
                    }
                };
                stretch_ref.replace(level.stretch.clone());
                level_ref.replace(Some(level));
                mode_ref.set(TimelineDragMode::Level);
                selected.replace(clip);
                select_cb(Some(selection));
                if is_clip {
                    open_audio_cb();
                }
                area_ref.queue_draw();
                help_cb();
                true
            })
        };
        {
            let press_level = Rc::clone(&press_level);
            let doc_ref = Rc::clone(&doc);
            let rev_ref = Rc::clone(&doc_rev);
            let cache_ref = Rc::clone(&model_cache);
            let sec_ref = Rc::clone(&timeline_sec);
            let zoom_ref = Rc::clone(&zoom_level);
            let area_ref = drawing_area.clone();
            let nav_ref = navigator_area.clone();
            let seek_cb = Rc::clone(&on_seek);
            let scrub_cb = Rc::clone(&on_scrub_state);
            let select_cb = Rc::clone(&on_select);
            let edit_clip_cb = Rc::clone(&on_edit_clip);
            let on_edit_click = Rc::clone(&callbacks.on_edit);
            let selected = Rc::clone(&clip_selection);
            let movement_ref = Rc::clone(&movement);
            let mode_ref = Rc::clone(&drag_mode);
            let sx_ref = Rc::clone(&drag_start_x);
            let set_cur = Rc::clone(&apply_area_cursor);
            click.connect_pressed(move |gesture, n_press, x, y| {
                area_ref.grab_focus();
                *sx_ref.borrow_mut() = x;
                let alt_down = gesture
                    .current_event_state()
                    .contains(gtk4::gdk::ModifierType::ALT_MASK);
                // The drag gesture may have taken this same press already: once is enough,
                // or a button of the bar would act twice.
                let taken = matches!(
                    mode_ref.get(),
                    TimelineDragMode::Level | TimelineDragMode::LevelBar
                );
                if taken || press_level(x, y, alt_down) {
                    movement_ref.replace(None);
                    return;
                }
                let width = f64::from(area_ref.width().max(1));
                let height = f64::from(area_ref.height().max(1));
                let target = {
                    let doc_b = doc_ref.borrow();
                    let mut cache = cache_ref.borrow_mut();
                    let (_, model) = cache.get_or_build(
                        &doc_b,
                        rev_ref.get(),
                        *sec_ref.borrow(),
                        (width, height),
                        false,
                        zoom_ref.get(),
                    );
                    classify_timeline_press(model, width, n_press, x, y)
                        .at(&doc_b, model.sec_from_x(x, width))
                };
                match target {
                    TimelinePressTarget::OpenClipEditor(cid) => {
                        selected.replace(Some(cid.clone()));
                        movement_ref.replace(None);
                        mode_ref.set(TimelineDragMode::Ignored);
                        select_cb(Some(TimelineSelection::Clip(cid.clone())));
                        edit_clip_cb(cid);
                        area_ref.queue_draw();
                        nav_ref.queue_draw();
                    }
                    TimelinePressTarget::DeleteClip(cid) => {
                        selected.replace(None);
                        movement_ref.replace(None);
                        mode_ref.set(TimelineDragMode::Ignored);
                        select_cb(None);
                        on_edit_click(TimelineEdit::Delete(cid));
                        area_ref.queue_draw();
                        nav_ref.queue_draw();
                    }
                    TimelinePressTarget::SelectMarker { id, raw_sec } => {
                        selected.replace(None);
                        movement_ref.replace(None);
                        mode_ref.set(TimelineDragMode::Ignored);
                        *sec_ref.borrow_mut() = raw_sec;
                        seek_cb(raw_sec);
                        select_cb(Some(TimelineSelection::Marker(id)));
                        area_ref.queue_draw();
                        nav_ref.queue_draw();
                    }
                    TimelinePressTarget::SelectPill {
                        selection,
                        clip_id,
                        pill,
                    } => {
                        selected.replace(clip_id);
                        let drag_state = edit::Drag::new(&pill, x);
                        let cur = if drag_state.as_ref().is_some_and(edit::Drag::is_resize) {
                            "ew-resize"
                        } else {
                            "pointer"
                        };
                        movement_ref.replace(drag_state);
                        mode_ref.set(TimelineDragMode::PillEdit);
                        set_cur(cur);
                        select_cb(Some(selection));
                        area_ref.queue_draw();
                        nav_ref.queue_draw();
                    }
                    TimelinePressTarget::ScrubPlayhead(next_sec) => {
                        selected.replace(None);
                        movement_ref.replace(None);
                        mode_ref.set(TimelineDragMode::PlayheadScrub);
                        scrub_cb(true);
                        *sec_ref.borrow_mut() = next_sec;
                        area_ref.queue_draw();
                        set_cur("ew-resize");
                        seek_cb(next_sec);
                        select_cb(None);
                    }
                }
            });
        }

        let key = gtk4::EventControllerKey::new();
        {
            let selected = Rc::clone(&clip_selection);
            let marker_sel = Rc::clone(&selected_marker);
            let select_cb = Rc::clone(&on_select);
            let edit = Rc::clone(&callbacks.on_edit);
            let area_key = drawing_area.clone();
            key.connect_key_pressed(move |_, key, _, mods| {
                use gtk4::{gdk, glib::Propagation};
                let marker_action = match key {
                    gdk::Key::Delete | gdk::Key::KP_Delete | gdk::Key::BackSpace => {
                        MarkerKeyAction::Delete
                    }
                    gdk::Key::Escape => MarkerKeyAction::Escape,
                    _ => MarkerKeyAction::Other,
                };
                match handle_selected_marker_key(&marker_sel, marker_action) {
                    MarkerKeyOutcome::Remove(marker_id) => {
                        select_cb(None);
                        edit(TimelineEdit::Command(Box::new(
                            DocumentCommand::RemoveTimelineMarker { id: marker_id },
                        )));
                        area_key.queue_draw();
                        return Propagation::Stop;
                    }
                    MarkerKeyOutcome::Deselect => {
                        select_cb(None);
                        area_key.queue_draw();
                        return Propagation::Stop;
                    }
                    MarkerKeyOutcome::Ignored => {}
                }
                let Some(id) = selected.borrow().clone() else {
                    return Propagation::Proceed;
                };
                match key {
                    gdk::Key::Delete | gdk::Key::KP_Delete => {
                        selected.replace(None);
                        edit(TimelineEdit::Delete(id));
                    }
                    gdk::Key::d | gdk::Key::D if mods.contains(gdk::ModifierType::CONTROL_MASK) => {
                        edit(TimelineEdit::Duplicate(id));
                    }
                    _ => return Propagation::Proceed,
                }
                Propagation::Stop
            });
        }
        drawing_area.add_controller(key);

        let context = gtk4::GestureClick::new();
        context.set_button(3);
        {
            let area = drawing_area.clone();
            let edit = Rc::clone(&callbacks.on_edit);
            let edit_clip_ctx = Rc::clone(&on_edit_clip);
            let seek_ctx = Rc::clone(&on_seek);
            let select_ctx = Rc::clone(&on_select);
            let toast_ctx = Rc::clone(&on_toast);
            let doc = Rc::clone(&doc);
            let rev_ref = Rc::clone(&doc_rev);
            let cache_ref = Rc::clone(&model_cache);
            let sec_ref = Rc::clone(&timeline_sec);
            let rtl = Rc::clone(&rtl);
            let zoom_ref = Rc::clone(&zoom_level);
            let stretch_ref = Rc::clone(&level_stretch);
            let menu_ref = Rc::clone(&level_menu_target);
            let marker_sel_ctx = Rc::clone(&selected_marker);
            let shown_ref = timeline_scroll.hadjustment();
            context.connect_pressed(move |_, _, x, y| {
                let width = f64::from(area.width().max(1));
                let height = f64::from(area.height().max(1));
                let (marker_hit, lane, hit) = {
                    let doc_b = doc.borrow();
                    let mut cache = cache_ref.borrow_mut();
                    cache.shown = (shown_ref.value(), shown_ref.page_size());
                    let (_, model) = cache.get_or_build(
                        &doc_b,
                        rev_ref.get(),
                        *sec_ref.borrow(),
                        (width, height),
                        *rtl.borrow(),
                        zoom_ref.get(),
                    );
                    let marker_hit = hit_test_timeline_marker(model, width, x, y).cloned();
                    let lane = volume::lane_at(model, x, y).cloned();
                    let hit = model
                        .hit_test_pill(x, y)
                        .filter(|p| matches!(p.lane, TimelineTrackLane::Clip | TimelineTrackLane::AudioTrack))
                        .map(|p| {
                            (
                                p.id.clone(),
                                p.lane == TimelineTrackLane::Clip,
                                is_in_clip_grip_strip(p, y),
                            )
                        });
                    (marker_hit, lane, hit)
                };
                if let Some(marker) = marker_hit {
                    marker_sel_ctx.replace(Some(marker.id.clone()));
                    select_ctx(Some(TimelineSelection::Marker(marker.id.clone())));
                    let menu = gtk4::Popover::new();
                    crate::theme::set_default_cursor(&menu);
                    menu.set_parent(&area);
                    menu.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                    let buttons = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                    let fr = ACTIVE_TIMELINE_LOCALE.with(|l| l.borrow().to_ascii_lowercase().starts_with("fr"));
                    let jump_btn = gtk4::Button::with_label(&if fr {
                        format!("Aller au repère ({})", marker.formatted_time)
                    } else {
                        format!("Jump to marker ({})", marker.formatted_time)
                    });
                    jump_btn.add_css_class("flat");
                    set_interactive_cursor(&jump_btn);
                    {
                        let raw_sec = marker.raw_sec;
                        let sec_r = Rc::clone(&sec_ref);
                        let seek_r = Rc::clone(&seek_ctx);
                        let weak = menu.downgrade();
                        jump_btn.connect_clicked(move |_| {
                            if let Some(m) = weak.upgrade() {
                                m.popdown();
                            }
                            *sec_r.borrow_mut() = raw_sec;
                            seek_r(raw_sec);
                        });
                    }
                    let del_btn = gtk4::Button::with_label(if fr {
                        "Supprimer le repère   Del"
                    } else {
                        "Delete marker   Del"
                    });
                    del_btn.add_css_class("flat");
                    set_interactive_cursor(&del_btn);
                    {
                        let mid = marker.id.clone();
                        let edit_r = Rc::clone(&edit);
                        let sel_r = Rc::clone(&select_ctx);
                        let msel_r = Rc::clone(&marker_sel_ctx);
                        let weak = menu.downgrade();
                        del_btn.connect_clicked(move |_| {
                            if let Some(m) = weak.upgrade() {
                                m.popdown();
                            }
                            msel_r.replace(None);
                            sel_r(None);
                            edit_r(TimelineEdit::Command(Box::new(
                                DocumentCommand::RemoveTimelineMarker { id: mid.clone() },
                            )));
                        });
                    }
                    buttons.append(&jump_btn);
                    buttons.append(&del_btn);
                    menu.set_child(Some(&buttons));
                    menu.connect_closed(|m| m.unparent());
                    menu.popup();
                    return;
                }
                // CRITICAL (J5): Volume curve right-click ALWAYS opens the Volume menu first!
                if lane.is_some_and(|lane| {
                    volume::menu(&area, lane, (x, y), &doc, &stretch_ref, &menu_ref, &edit)
                }) {
                    return;
                }
                let Some((clip_id, is_clip, in_grip_strip)) = hit else {
                    return;
                };
                let at = *sec_ref.borrow();
                let can_split = openscreen_core::commands::split_target(&doc.borrow(), Some(&clip_id), at)
                    == Some(clip_id.as_str());
                if !is_clip && !can_split {
                    return;
                }
                let cat = catalog();
                let menu = gtk4::Popover::new();
                crate::theme::set_default_cursor(&menu);
                menu.set_parent(&area);
                menu.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                let buttons = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                if is_clip {
                    let edit_btn = gtk4::Button::with_label(&cat.t_or("editor.editClipDialog.title", "Edit clip"));
                    edit_btn.add_css_class("flat");
                    set_interactive_cursor(&edit_btn);
                    let id = clip_id.clone();
                    let cb = Rc::clone(&edit_clip_ctx);
                    let weak = menu.downgrade();
                    edit_btn.connect_clicked(move |_| {
                        if let Some(menu) = weak.upgrade() {
                            menu.popdown();
                        }
                        cb(id.clone());
                    });
                    buttons.append(&edit_btn);
                }
                if can_split {
                    let title = cat.t_or("timeline.toolbar.splitAtPlayhead", "Split at playhead");
                    let b = gtk4::Button::with_label(&title);
                    b.add_css_class("flat");
                    set_interactive_cursor(&b);
                    let id = clip_id.clone();
                    let split = Rc::clone(&split);
                    let weak = menu.downgrade();
                    b.connect_clicked(move |_| {
                        if let Some(menu) = weak.upgrade() {
                            menu.popdown();
                        }
                        split(Some(id.clone()));
                    });
                    buttons.append(&b);
                }
                for (title, keys, duplicate) in [
                    (cat.t_or("common.actions.duplicate", "Duplicate"), "Ctrl+D", true),
                    (cat.t_or("common.actions.delete", "Delete"), "Del", false),
                ].into_iter().filter(|_| is_clip) {
                    let b = gtk4::Button::with_label(&format!("{title}   {keys}"));
                    b.add_css_class("flat");
                    set_interactive_cursor(&b);
                    let id = clip_id.clone();
                    let edit = Rc::clone(&edit);
                    let weak = menu.downgrade();
                    b.connect_clicked(move |_| {
                        if let Some(menu) = weak.upgrade() {
                            menu.popdown();
                        }
                        edit(if duplicate {
                            TimelineEdit::Duplicate(id.clone())
                        } else {
                            TimelineEdit::Delete(id.clone())
                        });
                    });
                    buttons.append(&b);
                }

                // #1817: File actions ONLY in the clip header/grip strip context menu (NEVER in volume curve zone).
                if is_clip && in_grip_strip {
                    let clip_paths = {
                        let d = doc.borrow();
                        d.timeline.clips.iter().find(|c| c.id == clip_id).and_then(|clip| {
                            let asset = d.assets.iter().find(|a| a.id == clip.asset_id)?;
                            let orig = openscreen_app::settings_store::resolve_bundled_asset_path(
                                &asset.original_path,
                            );
                            let cam = openscreen_core::scene::clip_camera(asset, clip)
                                .map(|c| c.path.to_owned())
                                .or_else(|| {
                                    asset
                                        .camera_track
                                        .as_ref()
                                        .map(|c| c.source_path.clone())
                                })
                                .filter(|s| !s.trim().is_empty())
                                .map(|p| {
                                    openscreen_app::settings_store::resolve_bundled_asset_path(&p)
                                });
                            (!orig.trim().is_empty()).then_some((orig, cam))
                        })
                    };
                    if let Some((orig_path, cam_path)) = clip_paths {
                        buttons.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

                        let reveal_btn = gtk4::Button::with_label(
                            &cat.t_or("editor.contextMenu.showInFolder", "Show in Folder"),
                        );
                        reveal_btn.add_css_class("flat");
                        set_interactive_cursor(&reveal_btn);
                        {
                            let p = PathBuf::from(&orig_path);
                            let fail_msg = cat.t_or(
                                "editor.contextMenu.revealFailed",
                                "Could not show the file",
                            );
                            let toast_c = Rc::clone(&toast_ctx);
                            let weak = menu.downgrade();
                            reveal_btn.connect_clicked(move |_| {
                                if let Some(menu) = weak.upgrade() {
                                    menu.popdown();
                                }
                                let p_run = p.clone();
                                let fail_c = fail_msg.clone();
                                let toast_done = Rc::clone(&toast_c);
                                gtk4::glib::spawn_future_local(async move {
                                    let res = gtk4::gio::spawn_blocking(move || {
                                        openscreen_app::file_actions::reveal_in_folder(&p_run)
                                    })
                                    .await;
                                    if !matches!(res, Ok(Ok(()))) {
                                        toast_done(&fail_c);
                                    }
                                });
                            });
                        }
                        buttons.append(&reveal_btn);

                        if let Some(cam_file) = cam_path {
                            let cam_btn = gtk4::Button::with_label(&cat.t_or(
                                "editor.contextMenu.showWebcamInFolder",
                                "Show webcam file in folder",
                            ));
                            cam_btn.add_css_class("flat");
                            set_interactive_cursor(&cam_btn);
                            let p = PathBuf::from(&cam_file);
                            let fail_msg = cat.t_or(
                                "editor.contextMenu.revealFailed",
                                "Could not show the file",
                            );
                            let toast_c = Rc::clone(&toast_ctx);
                            let weak = menu.downgrade();
                            cam_btn.connect_clicked(move |_| {
                                if let Some(menu) = weak.upgrade() {
                                    menu.popdown();
                                }
                                let p_run = p.clone();
                                let fail_c = fail_msg.clone();
                                let toast_done = Rc::clone(&toast_c);
                                gtk4::glib::spawn_future_local(async move {
                                    let res = gtk4::gio::spawn_blocking(move || {
                                        openscreen_app::file_actions::reveal_in_folder(&p_run)
                                    })
                                    .await;
                                    if !matches!(res, Ok(Ok(()))) {
                                        toast_done(&fail_c);
                                    }
                                });
                            });
                            buttons.append(&cam_btn);
                        }

                        let copy_btn = gtk4::Button::with_label(
                            &cat.t_or("editor.contextMenu.copyFilePath", "Copy file path"),
                        );
                        copy_btn.add_css_class("flat");
                        set_interactive_cursor(&copy_btn);
                        {
                            let p = orig_path.clone();
                            let ok_msg =
                                cat.t_or("editor.contextMenu.pathCopied", "Path copied");
                            let err_msg = cat.t_or(
                                "editor.contextMenu.copyFailed",
                                "Could not copy the path",
                            );
                            let toast_c = Rc::clone(&toast_ctx);
                            let weak = menu.downgrade();
                            copy_btn.connect_clicked(move |_| {
                                if let Some(menu) = weak.upgrade() {
                                    menu.popdown();
                                }
                                if let Some(display) = gtk4::gdk::Display::default() {
                                    display.clipboard().set_text(&p);
                                    toast_c(&ok_msg);
                                } else {
                                    toast_c(&err_msg);
                                }
                            });
                        }
                        buttons.append(&copy_btn);

                        let save_copy_btn = gtk4::Button::with_label(&cat.t_or(
                            "editor.contextMenu.saveRawCopy",
                            "Save a copy of the original…",
                        ));
                        save_copy_btn.add_css_class("flat");
                        set_interactive_cursor(&save_copy_btn);
                        {
                            let src = PathBuf::from(&orig_path);
                            let dlg_title = cat.t_or(
                                "dialogs.fileDialogs.saveRawCopy",
                                "Save a copy of the original",
                            );
                            let ok_msg =
                                cat.t_or("editor.contextMenu.rawCopySaved", "Copy saved");
                            let err_msg = cat.t_or(
                                "editor.contextMenu.rawCopyFailed",
                                "Could not save the copy",
                            );
                            let toast_c = Rc::clone(&toast_ctx);
                            let area_w = area.downgrade();
                            let weak = menu.downgrade();
                            save_copy_btn.connect_clicked(move |_| {
                                if let Some(menu) = weak.upgrade() {
                                    menu.popdown();
                                }
                                let initial_name =
                                    openscreen_app::file_actions::suggested_raw_copy_filename(&src);
                                let saver = gtk4::FileDialog::builder()
                                    .title(&dlg_title)
                                    .initial_name(&initial_name)
                                    .build();
                                let parent = area_w
                                    .upgrade()
                                    .and_then(|a| a.root())
                                    .and_then(|r| r.downcast::<gtk4::Window>().ok());
                                let src_c = src.clone();
                                let ok_c = ok_msg.clone();
                                let err_c = err_msg.clone();
                                let toast_done = Rc::clone(&toast_c);
                                saver.save(
                                    parent.as_ref(),
                                    gtk4::gio::Cancellable::NONE,
                                    move |res| {
                                        let Ok(file) = res else { return };
                                        let Some(dst) = file.path() else { return };
                                        let src_run = src_c.clone();
                                        let ok_run = ok_c.clone();
                                        let err_run = err_c.clone();
                                        let toast_run = Rc::clone(&toast_done);
                                        gtk4::glib::spawn_future_local(async move {
                                            let copy_res = gtk4::gio::spawn_blocking(move || {
                                                openscreen_app::file_actions::save_raw_copy(
                                                    &src_run, &dst,
                                                )
                                            })
                                            .await;
                                            match copy_res {
                                                Ok(Ok(_)) => toast_run(&ok_run),
                                                Ok(Err(e)) => toast_run(&format!("{err_run}: {e}")),
                                                Err(_) => toast_run(&err_run),
                                            }
                                        });
                                    },
                                );
                            });
                        }
                        buttons.append(&save_copy_btn);
                    }
                }
                menu.set_child(Some(&buttons));
                menu.connect_closed(|menu| menu.unparent());
                menu.popup();
            });
        }
        drawing_area.add_controller(context);

        // Drag gesture for continuous 60+ FPS playhead scrubbing & pill resize/reorder
        {
            let sx = Rc::clone(&drag_start_x);
            let scrub_cb = Rc::clone(&on_scrub_state);
            let seek_cb = Rc::clone(&on_seek);
            let select_cb = Rc::clone(&on_select);
            let movement_ref = Rc::clone(&movement);
            let mode_ref = Rc::clone(&drag_mode);
            let selected = Rc::clone(&clip_selection);
            let doc = Rc::clone(&doc);
            let rev_ref = Rc::clone(&doc_rev);
            let cache_ref = Rc::clone(&model_cache);
            let sec_ref = Rc::clone(&timeline_sec);
            let rtl = Rc::clone(&rtl);
            let zoom_ref = Rc::clone(&zoom_level);
            let area = drawing_area.clone();
            let set_cur = Rc::clone(&apply_area_cursor);
            drag.connect_drag_begin(move |g, start_x, start_y| {
                *sx.borrow_mut() = start_x;
                if matches!(
                    mode_ref.get(),
                    TimelineDragMode::Ignored | TimelineDragMode::LevelBar
                ) {
                    return;
                }
                // Claim the grouped click+drag pair so ScrolledWindow/Paned never steal scrubs.
                g.set_state(gtk4::EventSequenceState::Claimed);
                let alt_down = g
                    .current_event_state()
                    .contains(gtk4::gdk::ModifierType::ALT_MASK);
                if mode_ref.get() == TimelineDragMode::Idle && !press_level(start_x, start_y, alt_down) {
                    let width = f64::from(area.width().max(1));
                    let height = f64::from(area.height().max(1));
                    let target = {
                        let doc_b = doc.borrow();
                        let mut cache = cache_ref.borrow_mut();
                        let (_, model) = cache.get_or_build(
                            &doc_b,
                            rev_ref.get(),
                            *sec_ref.borrow(),
                            (width, height),
                            *rtl.borrow(),
                            zoom_ref.get(),
                        );
                        classify_timeline_press(model, width, 1, start_x, start_y)
                            .at(&doc_b, model.sec_from_x(start_x, width))
                    };
                    match target {
                        TimelinePressTarget::OpenClipEditor(_)
                        | TimelinePressTarget::DeleteClip(_)
                        | TimelinePressTarget::SelectMarker { .. } => {
                            movement_ref.replace(None);
                            mode_ref.set(TimelineDragMode::Ignored);
                            return;
                        }
                        TimelinePressTarget::SelectPill {
                            selection,
                            clip_id,
                            pill,
                        } => {
                            selected.replace(clip_id);
                            movement_ref.replace(edit::Drag::new(&pill, start_x));
                            mode_ref.set(TimelineDragMode::PillEdit);
                            select_cb(Some(selection));
                        }
                        TimelinePressTarget::ScrubPlayhead(next_sec) => {
                            selected.replace(None);
                            movement_ref.replace(None);
                            mode_ref.set(TimelineDragMode::PlayheadScrub);
                            scrub_cb(true);
                            *sec_ref.borrow_mut() = next_sec;
                            area.queue_draw();
                            seek_cb(next_sec);
                            select_cb(None);
                        }
                    }
                }
                match mode_ref.get() {
                    TimelineDragMode::PlayheadScrub => set_cur("ew-resize"),
                    TimelineDragMode::PillEdit => {
                        let is_resize =
                            movement_ref.borrow().as_ref().is_some_and(edit::Drag::is_resize);
                        set_cur(if is_resize { "ew-resize" } else { "pointer" });
                    }
                    TimelineDragMode::Level => {}
                    TimelineDragMode::Idle | TimelineDragMode::Ignored | TimelineDragMode::LevelBar => {}
                }
            });
        }
        {
            let level_ref = Rc::clone(&level_drag);
            let stretch_ref = Rc::clone(&level_stretch);
            let help_cb = Rc::clone(&sync_level_help);
            let hover_ref = Rc::clone(&last_hover);
            let sx = Rc::clone(&drag_start_x);
            let doc_ref = Rc::clone(&doc);
            let sec_ref = Rc::clone(&timeline_sec);
            let area_ref = drawing_area.clone();
            let seek_cb = Rc::clone(&on_seek);
            let movement_ref = Rc::clone(&movement);
            let mode_ref = Rc::clone(&drag_mode);
            let set_cur = Rc::clone(&apply_area_cursor);
            drag.connect_drag_update(move |g, offset_x, offset_y| {
                match mode_ref.get() {
                    TimelineDragMode::Level => {
                        let Some((x, y)) = g.start_point() else { return };
                        let at = (x + offset_x, y + offset_y);
                        if let Some(level) = level_ref.borrow_mut().as_mut() {
                            level.moved(at.0, at.1);
                            stretch_ref.replace(level.stretch.clone());
                            set_cur(volume::cursor(level.hint().map_or(level.spot, |h| h.spot)));
                        }
                        hover_ref.set(Some(at));
                        help_cb();
                        area_ref.queue_draw();
                    }
                    TimelineDragMode::PillEdit => {
                        let mut dragging_body = false;
                        if let Some(target) = movement_ref.borrow_mut().as_mut() {
                            target.delta = offset_x;
                            dragging_body = !target.is_resize() && offset_x.abs() >= 3.0;
                            area_ref.queue_draw();
                        }
                        if dragging_body {
                            set_cur("grabbing");
                        }
                    }
                    TimelineDragMode::PlayheadScrub => {
                        let width = f64::from(area_ref.width().max(1));
                        let cur_x = *sx.borrow() + offset_x;
                        let next_sec = {
                            let d = doc_ref.borrow();
                            timeline_sec_from_x(
                                timeline_span_duration_sec(&d),
                                false,
                                cur_x,
                                width,
                            )
                        };
                        if (*sec_ref.borrow() - next_sec).abs() < 1e-6 {
                            return;
                        }
                        *sec_ref.borrow_mut() = next_sec;
                        // Queue the playhead repaint immediately on every pointer motion event
                        // so needle tracking stays 1:1 with the cursor before async seek handoff.
                        area_ref.queue_draw();
                        seek_cb(next_sec);
                    }
                    TimelineDragMode::Idle | TimelineDragMode::Ignored | TimelineDragMode::LevelBar => {}
                }
            });
        }
        {
            let scrub_cb = Rc::clone(&on_scrub_state);
            let doc = Rc::clone(&doc);
            let rev_ref = Rc::clone(&doc_rev);
            let cache_ref = Rc::clone(&model_cache);
            let sec_ref = Rc::clone(&timeline_sec);
            let rtl = Rc::clone(&rtl);
            let zoom_ref = Rc::clone(&zoom_level);
            let area = drawing_area.clone();
            let on_edit = callbacks.on_edit;
            let movement_ref = Rc::clone(&movement);
            let mode_ref = Rc::clone(&drag_mode);
            let restore_cur = Rc::clone(&sync_hover_cursor);
            let level_ref = Rc::clone(&level_drag);
            let help_cb = Rc::clone(&sync_level_help);
            drag.connect_drag_end(move |_g, ox, _oy| {
                let finished = mode_ref.replace(TimelineDragMode::Idle);
                if finished == TimelineDragMode::PlayheadScrub {
                    scrub_cb(false);
                }
                if let Some(level) = level_ref.take() {
                    let command = level.release(&doc.borrow());
                    if let Some(command) = command {
                        on_edit(TimelineEdit::Command(Box::new(command)));
                    }
                    area.queue_draw();
                }
                if finished == TimelineDragMode::PillEdit {
                    if let Some(mut action) = movement_ref.take() {
                        let width = f64::from(area.width().max(1));
                        let height = f64::from(area.height().max(1));
                        let op = {
                            let doc_b = doc.borrow();
                            let mut cache = cache_ref.borrow_mut();
                            let (_, model) = cache.get_or_build(
                                &doc_b,
                                rev_ref.get(),
                                *sec_ref.borrow(),
                                (width, height),
                                *rtl.borrow(),
                                zoom_ref.get(),
                            );
                            action.delta = ox;
                            action.apply(model, width)
                        };
                        if let Some(op) = op {
                            on_edit(op);
                        }
                        area.queue_draw();
                    }
                } else {
                    movement_ref.replace(None);
                }
                restore_cur();
                help_cb();
            });
        }
        {
            let scrub_cb = Rc::clone(&on_scrub_state);
            let area = drawing_area.clone();
            let movement_ref = Rc::clone(&movement);
            let mode_ref = Rc::clone(&drag_mode);
            let restore_cur = Rc::clone(&sync_hover_cursor);
            let level_ref = Rc::clone(&level_drag);
            let stretch_ref = Rc::clone(&level_stretch);
            let help_cb = Rc::clone(&sync_level_help);
            drag.connect_cancel(move |_g, _seq| {
                level_ref.replace(None);
                stretch_ref.replace(None);
                let cancelled = mode_ref.replace(TimelineDragMode::Idle);
                movement_ref.replace(None);
                if cancelled == TimelineDragMode::PlayheadScrub {
                    scrub_cb(false);
                }
                restore_cur();
                help_cb();
                area.queue_draw();
            });
        }
        drawing_area.add_controller(click.clone());
        drawing_area.add_controller(drag.clone());
        drag.group_with(&click);

        // Hover cursor consistency on timeline canvas:
        // pill resize edges -> ew-resize, clips/pills/playhead cap -> pointer, empty area -> default
        {
            let motion = gtk4::EventControllerMotion::new();
            {
                let hover_ref = Rc::clone(&last_hover);
                let mode_ref = Rc::clone(&drag_mode);
                let sync_cur = Rc::clone(&sync_hover_cursor);
                let help_cb = Rc::clone(&sync_level_help);
                let area_ref = drawing_area.clone();
                motion.connect_motion(move |_ctrl, x, y| {
                    hover_ref.set(Some((x, y)));
                    area_ref.queue_draw();
                    if matches!(mode_ref.get(), TimelineDragMode::Idle | TimelineDragMode::Ignored | TimelineDragMode::LevelBar) {
                        sync_cur();
                        help_cb();
                    }
                });
            }
            {
                let hover_ref = Rc::clone(&last_hover);
                let mode_ref = Rc::clone(&drag_mode);
                let set_cur = Rc::clone(&apply_area_cursor);
                let help_cb = Rc::clone(&sync_level_help);
                let area_ref = drawing_area.clone();
                motion.connect_leave(move |_ctrl| {
                    hover_ref.set(None);
                    area_ref.queue_draw();
                    help_cb();
                    if matches!(mode_ref.get(), TimelineDragMode::Idle | TimelineDragMode::Ignored | TimelineDragMode::LevelBar) {
                        set_cur("default");
                    }
                });
            }
            drawing_area.add_controller(motion);
        }

        // Dynamic hover tooltips on clip Edit (pencil) / Delete (trash) badges, resize edges & playhead
        {
            let doc_ref = Rc::clone(&doc);
            let rev_ref = Rc::clone(&doc_rev);
            let cache_ref = Rc::clone(&model_cache);
            let sec_ref = Rc::clone(&timeline_sec);
            let zoom_ref = Rc::clone(&zoom_level);
            drawing_area.connect_query_tooltip(move |area, x, y, _, tip| {
                let width = f64::from(area.width().max(1));
                let height = f64::from(area.height().max(1));
                let doc_b = doc_ref.borrow();
                let mut cache = cache_ref.borrow_mut();
                let (_, model) = cache.get_or_build(
                    &doc_b,
                    rev_ref.get(),
                    *sec_ref.borrow(),
                    (width, height),
                    false,
                    zoom_ref.get(),
                );
                let fr = ACTIVE_TIMELINE_LOCALE.with(|loc| {
                    loc.borrow().to_ascii_lowercase().starts_with("fr")
                });
                let xf = f64::from(x);
                let yf = f64::from(y);
                if let Some(marker) = hit_test_timeline_marker(model, width, xf, yf) {
                    let text = match marker.label.as_deref() {
                        Some(lbl) if !lbl.is_empty() => {
                            if fr {
                                format!("Repère · {} — {lbl}", marker.formatted_time)
                            } else {
                                format!("Marker · {} — {lbl}", marker.formatted_time)
                            }
                        }
                        _ => {
                            if fr {
                                format!("Repère · {}", marker.formatted_time)
                            } else {
                                format!("Marker · {}", marker.formatted_time)
                            }
                        }
                    };
                    tip.set_text(Some(&text));
                    return true;
                }
                if volume::lane_at(model, xf, yf).is_some_and(|l| l.spot(xf, yf).is_some()) {
                    return false;
                }
                if let Some(pill) = model.hit_test_pill(xf, yf) {
                    if clip_trash_badge_hit(pill, xf, yf) {
                        tip.set_text(Some(if fr { "Supprimer le clip" } else { "Delete clip" }));
                        return true;
                    }
                    if clip_pencil_badge_hit(pill, xf, yf) {
                        tip.set_text(Some(if fr { "Modifier le clip" } else { "Edit clip" }));
                        return true;
                    }
                    if edit::is_resizable_edge_in_model(model, pill, xf) {
                        tip.set_text(Some(if fr {
                            "Glisser pour ajuster la durée"
                        } else {
                            "Drag to trim duration"
                        }));
                        return true;
                    }
                } else {
                    let px = model.playhead_x(width);
                    if yf <= 18.0 && (xf - px).abs() <= 8.0 {
                        tip.set_text(Some(if fr {
                            "Glisser pour parcourir"
                        } else {
                            "Drag to scrub"
                        }));
                        return true;
                    }
                }
                false
            });
        }

        // Interactive bottom Navigator bar (`DrawingArea` + `GestureDrag` + double-click Fit)
        {
            let doc_ref = Rc::clone(&doc);
            let sec_ref = Rc::clone(&timeline_sec);
            let tok_ref = Rc::clone(&tokens);
            let zoom_ref = Rc::clone(&zoom_level);
            let scroll_ref = Rc::clone(&scroll_frac);
            navigator_area.set_draw_func(move |_area, cr, width, height| {
                draw_navigator_cairo(
                    cr,
                    f64::from(width),
                    f64::from(height),
                    &doc_ref.borrow(),
                    *sec_ref.borrow(),
                    false,
                    zoom_ref.get(),
                    scroll_ref.get(),
                    &tok_ref.borrow(),
                );
            });
        }
        {
            let nav_drag = gtk4::GestureDrag::new();
            nav_drag.set_button(1);
            let nav_click = gtk4::GestureClick::new();
            nav_click.set_button(1);
            let drag_state: Rc<Cell<Option<NavDragState>>> = Rc::new(Cell::new(None));
            let nav_hover_x: Rc<Cell<Option<f64>>> = Rc::new(Cell::new(None));
            let nav_last_cur: Rc<Cell<&'static str>> = Rc::new(Cell::new("default"));
            let apply_nav_cursor: Rc<dyn Fn(&'static str)> = {
                let slot = Rc::clone(&nav_last_cur);
                let nav_c = navigator_area.clone();
                Rc::new(move |name: &'static str| {
                    if slot.get() != name {
                        slot.set(name);
                        nav_c.set_cursor_from_name(Some(name));
                    }
                })
            };
            let sync_nav_cursor: Rc<dyn Fn()> = {
                let hx_ref = Rc::clone(&nav_hover_x);
                let zoom_ref = Rc::clone(&zoom_level);
                let scroll_ref = Rc::clone(&scroll_frac);
                let nav_ref = navigator_area.clone();
                let set_cur = Rc::clone(&apply_nav_cursor);
                Rc::new(move || {
                    let Some(hx) = hx_ref.get() else {
                        set_cur("default");
                        return;
                    };
                    let width = f64::from(nav_ref.width().max(1));
                    set_cur(nav_hover_cursor_name(
                        width,
                        zoom_ref.get(),
                        scroll_ref.get(),
                        hx,
                    ));
                })
            };
            {
                let state_ref = Rc::clone(&drag_state);
                let zoom_ref = Rc::clone(&zoom_level);
                let scroll_ref = Rc::clone(&scroll_frac);
                let apply_vp = Rc::clone(&apply_viewport);
                let nav_ref = navigator_area.clone();
                let set_cur = Rc::clone(&apply_nav_cursor);
                nav_drag.connect_drag_begin(move |g, start_x, _start_y| {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    let width = f64::from(nav_ref.width().max(1));
                    let usable_w = (width - NAV_MARGIN_X * 2.0).max(120.0);
                    let zoom = zoom_ref.get().clamp(ZOOM_MIN, ZOOM_MAX);
                    let span = 1.0 / zoom;
                    let start = scroll_ref.get().clamp(0.0, (1.0 - span).max(0.0));
                    let end = (start + span).min(1.0);
                    let (thumb_x, thumb_w) = nav_thumb_rect(usable_w, zoom, start);
                    let edge = 10.0_f64.min(thumb_w * 0.3);

                    let mode = if start_x >= thumb_x - 6.0 && start_x <= thumb_x + edge {
                        NavDragMode::ResizeLeft
                    } else if start_x >= thumb_x + thumb_w - edge
                        && start_x <= thumb_x + thumb_w + 6.0
                    {
                        NavDragMode::ResizeRight
                    } else if start_x > thumb_x + edge && start_x < thumb_x + thumb_w - edge {
                        NavDragMode::Pan
                    } else {
                        // Click outside thumb jumps viewport centered on click, then pans.
                        let click_frac = ((start_x - NAV_MARGIN_X) / usable_w).clamp(0.0, 1.0);
                        let jumped = (click_frac - span * 0.5).clamp(0.0, (1.0 - span).max(0.0));
                        apply_vp(zoom, Some(jumped));
                        state_ref.set(Some(NavDragState {
                            mode: NavDragMode::Pan,
                            start_view_start: jumped,
                            start_view_end: (jumped + span).min(1.0),
                        }));
                        set_cur("grabbing");
                        return;
                    };

                    state_ref.set(Some(NavDragState {
                        mode,
                        start_view_start: start,
                        start_view_end: end,
                    }));
                    set_cur(match mode {
                        NavDragMode::Pan => "grabbing",
                        NavDragMode::ResizeLeft | NavDragMode::ResizeRight => "ew-resize",
                    });
                });
            }
            {
                let state_ref = Rc::clone(&drag_state);
                let apply_vp = Rc::clone(&apply_viewport);
                let nav_ref = navigator_area.clone();
                nav_drag.connect_drag_update(move |_g, offset_x, _offset_y| {
                    let Some(st) = state_ref.get() else {
                        return;
                    };
                    let width = f64::from(nav_ref.width().max(1));
                    let usable_w = (width - NAV_MARGIN_X * 2.0).max(120.0);
                    let df = offset_x / usable_w;
                    let (next_zoom, next_start) = apply_navigator_drag(st, df);
                    apply_vp(next_zoom, Some(next_start));
                });
            }
            {
                let state_ref = Rc::clone(&drag_state);
                let restore_cur = Rc::clone(&sync_nav_cursor);
                nav_drag.connect_drag_end(move |_g, _ox, _oy| {
                    state_ref.set(None);
                    restore_cur();
                });
            }
            {
                let state_ref = Rc::clone(&drag_state);
                let restore_cur = Rc::clone(&sync_nav_cursor);
                nav_drag.connect_cancel(move |_g, _seq| {
                    state_ref.set(None);
                    restore_cur();
                });
            }
            {
                let apply_vp = Rc::clone(&apply_viewport);
                nav_click.connect_pressed(move |_g, n_press, _x, _y| {
                    if n_press == 2 {
                        apply_vp(ZOOM_MIN, Some(0.0));
                    }
                });
            }
            navigator_area.add_controller(nav_drag.clone());
            navigator_area.add_controller(nav_click.clone());
            nav_drag.group_with(&nav_click);

            let nav_motion = gtk4::EventControllerMotion::new();
            {
                let hx_ref = Rc::clone(&nav_hover_x);
                let state_ref = Rc::clone(&drag_state);
                let sync_cur = Rc::clone(&sync_nav_cursor);
                nav_motion.connect_motion(move |_ctrl, x, _y| {
                    hx_ref.set(Some(x));
                    if state_ref.get().is_none() {
                        sync_cur();
                    }
                });
            }
            {
                let hx_ref = Rc::clone(&nav_hover_x);
                let state_ref = Rc::clone(&drag_state);
                let set_cur = Rc::clone(&apply_nav_cursor);
                nav_motion.connect_leave(move |_ctrl| {
                    hx_ref.set(None);
                    if state_ref.get().is_none() {
                        set_cur("default");
                    }
                });
            }
            navigator_area.add_controller(nav_motion);
        }

        root.append(&timeline_scroll);
        root.append(&navigator_area);
        apply_interactive_cursors(&root);

        Self {
            root,
            timeline_scroll,
            drawing_area,
            navigator_area,
            timecode_btn,
            timecode_label,
            clock_output_badge,
            transport_clock,
            play_btn,
            mute_btn,
            level_drag,
            level_stretch,
            selected_marker,
            auto_enhance_btn,
            auto_zoom_item,
            cut_silences_item,
            smart_cuts_item,
            cut_silences_title_lbl,
            cut_silences_sub_lbl,
            add_audio_btn,
            split_btn,
            trim_btn,
            zoom_btn,
            annotate_btn,
            clear_timeline_btn,
            focus_btn,
            zoom_out_btn,
            zoom_scale,
            zoom_in_btn,
            zoom_fit_btn,
            zoom_label,
            zoom_level,
            transport,
            left_tools,
            center_box,
            zoom_controls,
            scroll_frac,
            apply_viewport,
            doc,
            timeline_sec,
            doc_rev,
            model_cache,
            backdrop_cache,
            last_timecode,
            locale_reg,
        }
    }

    /// Return all projected ruler markers (`tl.markers`, PR #1575) for the current document.
    pub fn projected_markers(&self) -> Vec<ProjectedTimelineMarker> {
        project_timeline_markers(&self.doc.borrow())
    }

    /// Invalidate cached `V4TimelineModel` and static track-lane surface (on document/theme changes).
    pub fn invalidate_cache(&self) {
        self.doc_rev.set(self.doc_rev.get().wrapping_add(1));
        self.model_cache.borrow_mut().invalidate();
        *self.backdrop_cache.borrow_mut() = None;
    }

    pub fn set_compact(&self, compact: bool) {
        self.zoom_scale.set_width_request(if compact { 60 } else { 92 });
        self.zoom_label.set_visible(!compact);
        self.transport.set_margin_start(if compact { 6 } else { 14 });
        self.transport.set_margin_end(if compact { 6 } else { 14 });
        self.left_tools.set_spacing(if compact { 1 } else { 2 });
        self.center_box.set_spacing(if compact { 6 } else { 12 });
        self.zoom_controls.set_spacing(if compact { 2 } else { 4 });
    }

    pub fn zoom_level(&self) -> f64 {
        self.zoom_level.get()
    }

    pub fn set_zoom_level(&self, zoom: f64) {
        (self.apply_viewport)(zoom, None);
    }

    pub fn scroll_fraction(&self) -> f64 {
        self.scroll_frac.get()
    }

    pub fn apply_locale(&self, catalog: &LocaleCatalog) {
        sync_locale_from_catalog(catalog);
        // Chronological timeline & transport clock remain strictly LTR across RTL locales (`I18N-RTL-FA`).
        self.root.set_direction(gtk4::TextDirection::Ltr);
        self.transport.set_direction(gtk4::TextDirection::Ltr);
        self.timeline_scroll.set_direction(gtk4::TextDirection::Ltr);
        self.drawing_area.set_direction(gtk4::TextDirection::Ltr);
        self.navigator_area.set_direction(gtk4::TextDirection::Ltr);
        self.timecode_btn.set_direction(gtk4::TextDirection::Ltr);
        self.timecode_label.set_direction(gtk4::TextDirection::Ltr);
        self.timecode_label
            .pango_context()
            .set_base_dir(gtk4::pango::Direction::Ltr);
        self.locale_reg.apply(catalog);
        let (label, tip) = fit_button_strings(&catalog.locale);
        self.zoom_fit_btn.set_label(label);
        self.zoom_fit_btn.set_tooltip_text(Some(tip));
        self.clock_output_badge
            .set_text(&catalog.t_or("editor.transport.output", "Output"));
        self.cut_silences_title_lbl
            .set_text(&catalog.t_or("timeline.toolbar.cutSilences", "Cut silences"));
        self.cut_silences_sub_lbl
            .set_text(&catalog.t_or("timeline.toolbar.cutSilencesHint", "From recorded audio"));
        self.last_timecode.borrow_mut().2.clear();
        self.update_timecode_if_changed(&self.doc.borrow(), *self.timeline_sec.borrow());
        *self.backdrop_cache.borrow_mut() = None;
        self.drawing_area.queue_draw();
        self.navigator_area.queue_draw();
    }

    pub fn set_play_button_icon(&self, playing: bool, dark: bool) {
        let fg = if dark { "#0a0d12" } else { "#ffffff" };
        self.play_btn.set_child(Some(&lucide_image(
            if playing {
                VectorIcon::Pause
            } else {
                VectorIcon::Play
            },
            15,
            fg,
            if playing {
                "media-playback-pause-symbolic"
            } else {
                "media-playback-start-symbolic"
            },
        )));
    }

    fn update_timecode_if_changed(&self, doc: &AxcutDocument, sec: f64) {
        let mode = self.transport_clock.get();
        let cat = catalog();
        let (next_text, next_tip) = format_transport_clock_display(doc, sec, mode, &cat);
        let mut prev = self.last_timecode.borrow_mut();
        if prev.0 != next_text || prev.1 != mode || prev.2 != next_tip {
            self.timecode_label.set_text(&next_text);
            self.clock_output_badge.set_visible(mode.is_output());
            self.timecode_btn.set_tooltip_text(Some(&next_tip));
            *prev = (next_text, mode, next_tip);
        }
    }

    pub fn refresh(&self, sec: f64, playing: bool) {
        self.invalidate_cache();
        let doc = self.doc.borrow();
        self.update_timecode_if_changed(&doc, sec);
        self.clear_timeline_btn
            .set_sensitive(tools::has_clearable_timeline_regions(&doc));
        if doc.auto_focus_all() {
            self.focus_btn.add_css_class("active");
        } else {
            self.focus_btn.remove_css_class("active");
        }
        drop(doc);
        let dark = libadwaita::StyleManager::default().is_dark();
        self.set_play_button_icon(playing, dark);
        self.drawing_area.queue_draw();
        self.navigator_area.queue_draw();
    }

    /// Lightweight playhead-only redraw used during live 60fps playback / scrub without touching buttons
    /// or invalidating the cached `V4TimelineModel` / static track-lane surface.
    pub fn refresh_playhead_fast(&self, sec: f64) {
        self.drawing_area.queue_draw();
        self.update_timecode_if_changed(&self.doc.borrow(), sec);
        self.navigator_area.queue_draw();
    }
}

fn timeline_sec_from_x(duration_sec: f64, rtl: bool, x: f64, width_px: f64) -> f64 {
    let margin_x = 20.0;
    let usable_w = (width_px - margin_x * 2.0).max(120.0);
    let raw_frac = ((x - margin_x) / usable_w).clamp(0.0, 1.0);
    let frac = if rtl { 1.0 - raw_frac } else { raw_frac };
    frac * duration_sec.max(1.0)
}

fn clip_strip_button(pill: &TimelinePill, from_end: f64) -> (f64, f64, f64, f64) {
    let size = openscreen_core::level_lane::clip_grip(pill.height);
    (
        pill.x + pill.width - 5.0 - (size + 4.0) * from_end - size,
        pill.y,
        size,
        size,
    )
}

pub(super) fn clip_pencil_badge_rect(pill: &TimelinePill) -> Option<(f64, f64, f64, f64)> {
    if pill.lane == TimelineTrackLane::Clip && pill.width > 40.0 {
        let from_end = if pill.width >= 76.0 { 1.0 } else { 0.0 };
        Some(clip_strip_button(pill, from_end))
    } else {
        None
    }
}

pub(super) fn clip_trash_badge_rect(pill: &TimelinePill) -> Option<(f64, f64, f64, f64)> {
    if pill.lane == TimelineTrackLane::Clip && pill.width >= 76.0 {
        Some(clip_strip_button(pill, 0.0))
    } else {
        None
    }
}

pub fn clip_pencil_badge_hit(pill: &TimelinePill, x: f64, y: f64) -> bool {
    let Some((rx, ry, rw, rh)) = clip_pencil_badge_rect(pill) else {
        return false;
    };
    (rx..=rx + rw).contains(&x) && (ry..=ry + rh).contains(&y)
}

pub fn clip_trash_badge_center(pill: &TimelinePill) -> Option<(f64, f64, f64)> {
    let (rx, ry, rw, rh) = clip_trash_badge_rect(pill)?;
    Some((rx + rw * 0.5, ry + rh * 0.5, rw * 0.5))
}

pub fn clip_trash_badge_hit(pill: &TimelinePill, x: f64, y: f64) -> bool {
    let Some((rx, ry, rw, rh)) = clip_trash_badge_rect(pill) else {
        return false;
    };
    (rx..=rx + rw).contains(&x) && (ry..=ry + rh).contains(&y)
}

/// Hit-test a projected timeline ruler marker flag (`tl.markers`, PR #1575).
pub fn hit_test_timeline_marker(
    model: &V4TimelineModel,
    width: f64,
    x: f64,
    y: f64,
) -> Option<&ProjectedTimelineMarker> {
    if !(0.0..=34.0).contains(&y) || model.markers.is_empty() {
        return None;
    }
    model
        .markers
        .iter()
        .filter_map(|m| {
            let mx = model.marker_x(m.raw_sec, width);
            let dx = (x - mx).abs();
            (dx <= 9.0).then_some((dx, m))
        })
        .min_by(|(da, _), (db, _)| da.total_cmp(db))
        .map(|(_, m)| m)
}

pub fn classify_timeline_press(
    model: &V4TimelineModel,
    width: f64,
    n_press: i32,
    x: f64,
    y: f64,
) -> TimelinePressTarget {
    if let Some(marker) = hit_test_timeline_marker(model, width, x, y) {
        return TimelinePressTarget::SelectMarker {
            id: marker.id.clone(),
            raw_sec: marker.raw_sec,
        };
    }
    if let Some(pill) = model.hit_test_pill(x, y) {
        let selection = match pill.lane {
            TimelineTrackLane::Clip => {
                if clip_trash_badge_hit(pill, x, y) {
                    return TimelinePressTarget::DeleteClip(pill.id.clone());
                }
                if n_press >= 2 || clip_pencil_badge_hit(pill, x, y) {
                    return TimelinePressTarget::OpenClipEditor(pill.id.clone());
                }
                TimelineSelection::Clip(pill.id.clone())
            }
            TimelineTrackLane::Zoom => TimelineSelection::Zoom(pill.id.clone()),
            TimelineTrackLane::Trim => TimelineSelection::Trim(pill.id.clone()),
            TimelineTrackLane::Speed => TimelineSelection::Speed(
                pill.id
                    .trim_start_matches("speed_")
                    .parse()
                    .unwrap_or_default(),
            ),
            TimelineTrackLane::Annotation => TimelineSelection::Annotation(pill.id.clone()),
            TimelineTrackLane::AudioTrack => TimelineSelection::AudioTrack(pill.id.clone()),
            TimelineTrackLane::Layout => TimelineSelection::LayoutRegion(pill.id.clone()),
            TimelineTrackLane::ShaderEffect => TimelineSelection::ShaderEffect(pill.id.clone()),
        };
        let clip_id = (pill.lane == TimelineTrackLane::Clip).then(|| pill.id.clone());
        TimelinePressTarget::SelectPill {
            selection,
            clip_id,
            pill: pill.clone(),
        }
    } else {
        TimelinePressTarget::ScrubPlayhead(model.sec_from_x(x, width))
    }
}

pub fn timeline_hover_cursor_name(
    model: &V4TimelineModel,
    width: f64,
    x: f64,
    y: f64,
) -> &'static str {
    timeline_hover_cursor_name_with(model, None, width, x, y)
}

fn timeline_hover_cursor_name_with(
    model: &V4TimelineModel,
    stretch: Option<&LevelStretch>,
    width: f64,
    x: f64,
    y: f64,
) -> &'static str {
    if hit_test_timeline_marker(model, width, x, y).is_some() {
        return "pointer";
    }
    if let Some(spot) = volume::lane_at(model, x, y).and_then(|l| l.spot_with(stretch, x, y)) {
        volume::cursor(spot)
    } else if let Some(pill) = model.hit_test_pill(x, y) {
        if edit::is_resizable_edge_in_model(model, pill, x) {
            "ew-resize"
        } else {
            "pointer"
        }
    } else {
        let px = model.playhead_x(width);
        if y <= 18.0 && (x - px).abs() <= 8.0 {
            "pointer"
        } else {
            "default"
        }
    }
}

pub fn nav_hover_cursor_name(width: f64, zoom: f64, scroll_frac: f64, x: f64) -> &'static str {
    let usable_w = (width - NAV_MARGIN_X * 2.0).max(120.0);
    let z = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    let span = 1.0 / z;
    let start = scroll_frac.clamp(0.0, (1.0 - span).max(0.0));
    let (thumb_x, thumb_w) = nav_thumb_rect(usable_w, z, start);
    let edge = 10.0_f64.min(thumb_w * 0.3);
    if (x >= thumb_x - 6.0 && x <= thumb_x + edge)
        || (x >= thumb_x + thumb_w - edge && x <= thumb_x + thumb_w + 6.0)
    {
        "ew-resize"
    } else if x >= NAV_MARGIN_X && x <= NAV_MARGIN_X + usable_w {
        "pointer"
    } else {
        "default"
    }
}

fn compute_zoom_viewport(
    old_zoom: f64,
    old_start: f64,
    target_zoom: f64,
    explicit_start: Option<f64>,
) -> (f64, f64) {
    let old_z = old_zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    let next_z = target_zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    let next_span = 1.0 / next_z;
    let max_start = (1.0 - next_span).max(0.0);
    let next_start = match explicit_start {
        Some(s) => s.clamp(0.0, max_start),
        None => {
            let old_span = 1.0 / old_z;
            let center = (old_start + old_span * 0.5).clamp(0.0, 1.0);
            (center - next_span * 0.5).clamp(0.0, max_start)
        }
    };
    (next_z, next_start)
}

fn apply_navigator_drag(state: NavDragState, df: f64) -> (f64, f64) {
    let min_span = 1.0 / ZOOM_MAX;
    match state.mode {
        NavDragMode::Pan => {
            let span = (state.start_view_end - state.start_view_start).clamp(min_span, 1.0);
            let next_start = (state.start_view_start + df).clamp(0.0, (1.0 - span).max(0.0));
            let zoom = (1.0 / span).clamp(ZOOM_MIN, ZOOM_MAX);
            (zoom, next_start)
        }
        NavDragMode::ResizeLeft => {
            let next_start = (state.start_view_start + df)
                .clamp(0.0, (state.start_view_end - min_span).max(0.0));
            let next_span = (state.start_view_end - next_start).clamp(min_span, 1.0);
            let next_zoom = (1.0 / next_span).clamp(ZOOM_MIN, ZOOM_MAX);
            (next_zoom, next_start)
        }
        NavDragMode::ResizeRight => {
            let next_end = (state.start_view_end + df)
                .clamp((state.start_view_start + min_span).min(1.0), 1.0);
            let next_span = (next_end - state.start_view_start).clamp(min_span, 1.0);
            let next_zoom = (1.0 / next_span).clamp(ZOOM_MIN, ZOOM_MAX);
            (next_zoom, state.start_view_start.clamp(0.0, (1.0 - next_span).max(0.0)))
        }
    }
}

fn nav_thumb_rect(usable_w: f64, zoom: f64, scroll_frac: f64) -> (f64, f64) {
    let z = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    let span = 1.0 / z;
    let start = scroll_frac.clamp(0.0, (1.0 - span).max(0.0));
    let thumb_w = (span * usable_w).clamp(24.0, usable_w);
    let thumb_x = if span >= 0.999 {
        NAV_MARGIN_X
    } else {
        (NAV_MARGIN_X + start * (usable_w - thumb_w) / (1.0 - span))
            .clamp(NAV_MARGIN_X, NAV_MARGIN_X + usable_w - thumb_w)
    };
    (thumb_x, thumb_w)
}

#[allow(clippy::too_many_arguments)]
fn draw_navigator_cairo(
    cr: &gtk4::cairo::Context,
    width: f64,
    height: f64,
    doc: &AxcutDocument,
    timeline_sec: f64,
    rtl: bool,
    zoom: f64,
    scroll_frac: f64,
    tok: &ThemeTokens,
) {
    let is_light = tok.bg.r > 0.5;
    if is_light {
        cr.set_source_rgba(0.965, 0.972, 0.984, 1.0);
    } else {
        cr.set_source_rgba(0.055, 0.066, 0.092, 1.0);
    }
    cr.rectangle(0.0, 0.0, width, height);
    let _ = cr.fill();

    let (rr, rg, rb, ra) = tok.shell_rule.to_cairo_tuple();
    cr.set_source_rgba(rr, rg, rb, ra);
    cr.set_line_width(1.0);
    cr.move_to(0.0, 0.5);
    cr.line_to(width, 0.5);
    let _ = cr.stroke();

    let usable_w = (width - NAV_MARGIN_X * 2.0).max(120.0);
    let trough_y = 4.0;
    let trough_h = (height - 8.0).max(10.0);
    if is_light {
        cr.set_source_rgba(0.89, 0.91, 0.94, 0.95);
    } else {
        cr.set_source_rgba(0.11, 0.13, 0.17, 0.95);
    }
    rounded_rect_path(cr, NAV_MARGIN_X, trough_y, usable_w, trough_h, 4.0);
    let _ = cr.fill();

    // Minimap indicators for clips, zooms, and trims
    let dur = timeline_span_duration_sec(doc).max(1.0);
    let to_nav_x = |sec: f64| -> f64 {
        let f = (sec / dur).clamp(0.0, 1.0);
        let mapped = if rtl { 1.0 - f } else { f };
        NAV_MARGIN_X + mapped * usable_w
    };
    for clip in &doc.timeline.clips {
        let x1 = to_nav_x(clip.timeline_start_sec);
        let x2 = to_nav_x(clip.timeline_end_sec);
        let left = x1.min(x2);
        let w = (x1 - x2).abs().max(2.0);
        crate::theme::set_brand_source(cr, 0.28);
        cr.rectangle(left, trough_y + trough_h - 4.0, w, 3.0);
        let _ = cr.fill();
    }
    for z in &doc.zoom_ranges {
        let x1 = to_nav_x(z.start_ms / 1000.0);
        let x2 = to_nav_x(z.end_ms / 1000.0);
        let left = x1.min(x2);
        let w = (x1 - x2).abs().max(2.0);
        cr.set_source_rgba(0.35, 0.58, 0.98, 0.45);
        cr.rectangle(left, trough_y + 2.0, w, 3.0);
        let _ = cr.fill();
    }
    for tr in &doc.timeline.trim_ranges {
        let x1 = to_nav_x(tr.start_sec);
        let x2 = to_nav_x(tr.end_sec);
        let left = x1.min(x2);
        let w = (x1 - x2).abs().max(2.0);
        cr.set_source_rgba(0.95, 0.42, 0.42, 0.50);
        cr.rectangle(left, trough_y + 6.0, w, 3.0);
        let _ = cr.fill();
    }
    for m in project_timeline_markers(doc) {
        let mx = to_nav_x(m.raw_sec);
        cr.set_source_rgba(0.961, 0.620, 0.043, 0.85);
        cr.rectangle(mx - 1.0, trough_y + 1.0, 2.0, trough_h - 2.0);
        let _ = cr.fill();
    }

    // Interactive lilac viewport thumb with left/right resize grips
    let (thumb_x, thumb_w) = nav_thumb_rect(usable_w, zoom, scroll_frac);

    let sg = gtk4::cairo::LinearGradient::new(thumb_x, trough_y, thumb_x, trough_y + trough_h);
    sg.add_color_stop_rgba(0.0, 0.553, 0.545, 0.761, 0.88);
    sg.add_color_stop_rgba(1.0, 0.439, 0.408, 0.690, 0.88);
    let _ = cr.set_source(&sg);
    rounded_rect_path(cr, thumb_x, trough_y, thumb_w, trough_h, 4.0);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(0.84, 0.82, 0.98, 0.55);
    cr.set_line_width(1.0);
    let _ = cr.stroke();

    // Left & right resize grip ticks inside thumb
    if thumb_w >= 26.0 {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.72);
        cr.set_line_width(1.4);
        for gx in [thumb_x + 5.0, thumb_x + thumb_w - 5.0] {
            cr.move_to(gx, trough_y + 3.5);
            cr.line_to(gx, trough_y + trough_h - 3.5);
            let _ = cr.stroke();
        }
    }

    // Playhead indicator tick on navigator bar
    let px = to_nav_x(timeline_sec);
    let (pr, pg, pb, pa) = tok.playhead.to_cairo_tuple();
    cr.set_source_rgba(pr, pg, pb, pa);
    cr.set_line_width(1.8);
    cr.move_to(px, trough_y - 1.0);
    cr.line_to(px, trough_y + trough_h + 1.0);
    let _ = cr.stroke();
}

// Keep Cairo drawing and pointer hit testing in the same lane coordinates.
// Only reduce gaps and lane heights. Ruler glyphs stay at native resolution.
fn lane_count(model: &V4TimelineModel) -> u32 {
    let has_layout = model
        .pills
        .iter()
        .any(|p| p.lane == TimelineTrackLane::Layout);
    let has_fx = model
        .pills
        .iter()
        .any(|p| p.lane == TimelineTrackLane::ShaderEffect);
    5 + u32::from(has_layout) + u32::from(has_fx)
}

struct LaneLayout {
    top: f64,
    step: f64,
    pill_h: f64,
    /// Height the audio lane gets on top of `step`, in volume mode.
    audio_extra: f64,
    clip_y: f64,
    clip_h: f64,
}

impl LaneLayout {
    fn lane(&self, lane: f64) -> (f64, f64) {
        let extra = |on: bool| if on { self.audio_extra } else { 0. };
        (self.top + lane * self.step + extra(lane > 4.), self.step + extra(lane == 4.))
    }
}

// Compute crisp vertical geometry for lanes + clip track with reserved bottom margin
// so the navigator bar below never overlaps or clips the bottom of clip pills.
fn lane_layout_metrics(model: &V4TimelineModel, height: f64) -> LaneLayout {
    let scale = ((height - 172.) / (318. - 172.)).clamp(0., 1.);
    let count = f64::from(lane_count(model));
    let top = 36. + 20. * scale;
    let bottom_pad = 10. + 4. * scale;
    let clip_gap = 6. + 4. * scale;
    let inner_h = (height - top - bottom_pad).max(60.);
    // The curves need room, so the clips and the added sounds are taller than the other lanes.
    let clip_h = (62. + 20. * scale).min(inner_h * 0.45);
    let avail_lanes = (inner_h - clip_gap - clip_h).max(count * 8.);
    let audio = (30. + 10. * scale).min(avail_lanes * 0.4);
    let step = ((avail_lanes - audio) / (count - 1.)).min(30.);
    let audio_extra = (audio - step).max(0.);
    LaneLayout {
        top,
        step,
        pill_h: (step - (3.5 + 2.5 * scale)).clamp(7.0, 22.0),
        audio_extra,
        clip_y: top + step * count + audio_extra + clip_gap,
        clip_h,
    }
}

pub fn fit_lanes(model: &mut V4TimelineModel, height: f64) -> (f64, f64) {
    let has_layout = model
        .pills
        .iter()
        .any(|p| p.lane == TimelineTrackLane::Layout);
    let layout = lane_layout_metrics(model, height);
    let lane_pad = ((layout.step - layout.pill_h) * 0.5).max(1.0);
    for pill in &mut model.pills {
        if pill.lane == TimelineTrackLane::Clip {
            pill.y = layout.clip_y;
            pill.height = layout.clip_h;
        } else {
            let lane = if pill.lane == TimelineTrackLane::ShaderEffect && !has_layout {
                5.0
            } else {
                match pill.lane {
                    TimelineTrackLane::Annotation => 0.0,
                    TimelineTrackLane::Speed => 1.0,
                    TimelineTrackLane::Trim => 2.0,
                    TimelineTrackLane::Zoom => 3.0,
                    TimelineTrackLane::AudioTrack => 4.0,
                    TimelineTrackLane::Layout => 5.0,
                    TimelineTrackLane::ShaderEffect => 6.0,
                    TimelineTrackLane::Clip => 0.0,
                }
            };
            let (y, step) = layout.lane(lane);
            pill.y = y + lane_pad;
            pill.height = layout.pill_h + step - layout.step;
        }
    }
    (layout.top, layout.step)
}

pub fn draw_timeline_cairo(
    cr: &gtk4::cairo::Context,
    width: f64,
    height: f64,
    model: &V4TimelineModel,
    tok: &ThemeTokens,
) {
    let mut fitted = model.clone();
    fit_lanes(&mut fitted, height);
    draw_timeline_static_lanes_fitted(cr, width, height, &fitted, tok, None);
    for pill in &fitted.pills {
        if pill.lane == TimelineTrackLane::Clip {
            volume::draw_clip_strip(cr, pill, None, false);
        }
    }
    draw_timeline_markers(cr, width, height, &fitted, None, None);
    draw_timeline_playhead(cr, width, height, &fitted, tok);
}

fn draw_timeline_static_lanes_fitted(
    cr: &gtk4::cairo::Context,
    width: f64,
    height: f64,
    model: &V4TimelineModel,
    tok: &ThemeTokens,
    drag: Option<&LevelDrag>,
) {
    let is_light = tok.bg.r > 0.5;
    let (br, bg, bb, ba) = if is_light {
        (0.98, 0.985, 0.992, 1.0)
    } else {
        (0.062, 0.074, 0.102, 1.0)
    };
    cr.set_source_rgba(br, bg, bb, ba);
    cr.rectangle(0.0, 0.0, width, height);
    let _ = cr.fill();

    // Subtle top rule separating toolbar & ruler
    let (rr, rg, rb, ra) = tok.shell_rule.to_cairo_tuple();
    cr.set_source_rgba(rr, rg, rb, ra);
    cr.set_line_width(1.0);
    cr.move_to(0.0, 0.5);
    cr.line_to(width, 0.5);
    let _ = cr.stroke();

    // Ruler ticks (scales cleanly when zoomed from 1x to 12x)
    let (mr, mg, mb, ma) = tok.muted.to_cairo_tuple();
    let margin_x = 20.0;
    let usable_w = (width - margin_x * 2.0).max(120.0);
    let target_ticks = ((usable_w / 84.0).floor() as usize).clamp(4, 160);
    let major_ticks = if usable_w > 1400.0 {
        target_ticks
    } else {
        (model.duration_sec.round() as usize).clamp(4, target_ticks.max(4))
    };
    let minor_per_major = 5usize;

    cr.set_line_width(1.0);
    for i in 0..=major_ticks {
        let frac = i as f64 / major_ticks as f64;
        let tx = margin_x + frac * usable_w;
        cr.set_source_rgba(mr, mg, mb, ma * 0.45);
        cr.move_to(tx, 10.0);
        cr.line_to(tx, 18.0);
        let _ = cr.stroke();

        // 4 interior minor ticks between major i and i+1
        if i < major_ticks {
            cr.set_source_rgba(mr, mg, mb, ma * 0.24);
            for m_idx in 1..minor_per_major {
                let mf = (i as f64 + m_idx as f64 / minor_per_major as f64) / major_ticks as f64;
                let mx = margin_x + mf * usable_w;
                cr.move_to(mx, 10.0);
                cr.line_to(mx, 14.0);
                let _ = cr.stroke();
            }
        }
    }

    // Ruler timestamp labels (`0:00` .. `0:12`, or tenth-second precision when zoomed in)
    cr.set_source_rgba(mr, mg, mb, ma * 0.80);
    let sub_second = (model.duration_sec / major_ticks as f64) < 0.9;
    for i in 0..=major_ticks {
        let frac = i as f64 / major_ticks as f64;
        let tx = margin_x + frac * usable_w;
        let sec = (if model.rtl { 1.0 - frac } else { frac }) * model.duration_sec;
        let lbl = if sub_second {
            format_timecode(sec)
        } else {
            let total = sec.max(0.0).round() as u64;
            format!("{}:{:02}", total / 60, total % 60)
        };
        let lx = if i == 0 {
            (tx - 10.0).max(4.0)
        } else if i == major_ticks {
            (tx - 28.0).min(width - 34.0)
        } else {
            tx - 14.0
        };
        draw_pango_text_vcenter(cr, "Monospace", 10.5, false, (lx, 28.0), &lbl);
    }

    // Subtle track lane strips behind Annotations / Speed / Trim / Zoom / Audio
    let layout = lane_layout_metrics(model, height);
    for lane in 0..lane_count(model) {
        let (ly, step) = layout.lane(f64::from(lane));
        if is_light {
            cr.set_source_rgba(0.945, 0.955, 0.972, 1.0);
        } else {
            cr.set_source_rgba(0.088, 0.102, 0.138, 0.85);
        }
        rounded_rect_path(cr, margin_x, ly - 1.0, usable_w, step - 2.0, 6.0);
        let _ = cr.fill();
    }

    // Empty audio prompt centered in audio lane when no external audio tracks exist
    let has_audio_pill = model
        .pills
        .iter()
        .any(|p| p.lane == TimelineTrackLane::AudioTrack);
    if !has_audio_pill {
        cr.set_source_rgba(mr, mg, mb, ma * 0.72);
        let prompt = catalog().t_or("settings.audio.title", "Audio");
        let audio_layout = pango_layout(cr, "Sans", 11.5, false, &prompt);
        let (pw, ph) = audio_layout.pixel_size();
        let (lane4_y, lane4_h) = layout.lane(4.);
        cr.move_to(
            (width - f64::from(pw)) * 0.5,
            lane4_y + (lane4_h - f64::from(ph)) * 0.5,
        );
        pangocairo::functions::show_layout(cr, &audio_layout);
    }

    // Track lanes with gradient pills, icons & crisp labels
    for pill in &model.pills {
        if pill.lane == TimelineTrackLane::Zoom {
            // Soft feathered blue ramp tails on left & right of Zoom pill
            let tail = (pill.x - margin_x).clamp(0.0, 88.0);
            if tail > 4.0 {
                let lg = gtk4::cairo::LinearGradient::new(pill.x - tail, 0.0, pill.x, 0.0);
                lg.add_color_stop_rgba(0.0, 0.23, 0.51, 0.96, 0.0);
                lg.add_color_stop_rgba(1.0, 0.23, 0.51, 0.96, 0.18);
                let _ = cr.set_source(&lg);
                cr.rectangle(pill.x - tail, pill.y + 4.0, tail, pill.height - 8.0);
                let _ = cr.fill();
            }
            let rtail = ((width - margin_x) - (pill.x + pill.width)).clamp(0.0, 88.0);
            if rtail > 4.0 {
                let rg = gtk4::cairo::LinearGradient::new(
                    pill.x + pill.width,
                    0.0,
                    pill.x + pill.width + rtail,
                    0.0,
                );
                rg.add_color_stop_rgba(0.0, 0.23, 0.51, 0.96, 0.18);
                rg.add_color_stop_rgba(1.0, 0.23, 0.51, 0.96, 0.0);
                let _ = cr.set_source(&rg);
                cr.rectangle(pill.x + pill.width, pill.y + 4.0, rtail, pill.height - 8.0);
                let _ = cr.fill();
            }
        }

        let radius = pill_corner_radius(pill.lane, pill.width, pill.height);
        rounded_rect_path(cr, pill.x, pill.y, pill.width, pill.height, radius);

        if pill.lane == TimelineTrackLane::Clip {
            let g = gtk4::cairo::LinearGradient::new(pill.x, pill.y, pill.x, pill.y + pill.height);
            let (top, bottom, edge) = if pill.inserted {
                ((0.75, 0.52, 0.99), (0.49, 0.23, 0.93), (0.85, 0.71, 1.0))
            } else {
                let (top, bottom) = pill_lane_colors(pill.lane, is_light);
                (top, bottom, top)
            };
            g.add_color_stop_rgb(0.0, top.0, top.1, top.2);
            g.add_color_stop_rgb(1.0, bottom.0, bottom.1, bottom.2);
            let _ = cr.set_source(&g);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(edge.0, edge.1, edge.2, 0.55);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
            let wave = model.waves.iter().find(|w| w.clip_id == pill.id);
            volume::waves(cr, pill, wave, model, drag);
            let grip_h = openscreen_core::level_lane::clip_grip(pill.height);
            let voice_y = model
                .levels
                .iter()
                .find(|l| {
                    volume::pill_of(&l.target) == (pill.id.as_str(), pill.lane)
                        && l.sound != LevelSound::System
                })
                .map_or((pill.y + grip_h, (pill.height - grip_h).max(4.)), |l| {
                    (l.rect.y, l.rect.height)
                });
            speech::paint(cr, pill, voice_y, &model.speech, model.rtl);
            continue;
        }

        let (c_top, c_bot) = pill_lane_colors(pill.lane, is_light);
        let g = gtk4::cairo::LinearGradient::new(pill.x, pill.y, pill.x, pill.y + pill.height);
        g.add_color_stop_rgb(0.0, c_top.0, c_top.1, c_top.2);
        g.add_color_stop_rgb(1.0, c_bot.0, c_bot.1, c_bot.2);
        let _ = cr.set_source(&g);
        if pill.lane == TimelineTrackLane::Layout {
            let _ = cr.fill_preserve();
            crate::theme::set_brand_source(cr, if is_light { 0.45 } else { 0.28 });
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        } else {
            let _ = cr.fill();
        }

        // Crisp pure-Cairo lane icon on the left of each pill matching v2.5
        let cy = pill.y + pill.height * 0.5;
        // Audio track icon swaps between the music note and the hover/muted speaker in `volume::draw`.
        let is_audio = pill.lane == TimelineTrackLane::AudioTrack;
        if is_audio {
            let wave = model.waves.iter().find(|w| w.clip_id == pill.id);
            volume::waves(cr, pill, wave, model, drag);
        }
        let show_icon = pill.width >= 20.0 && pill.height >= 9.0 && !is_audio;
        let icon_fg = if pill.lane == TimelineTrackLane::Layout && !is_light {
            (0.86, 0.96, 0.92, 0.92)
        } else {
            (0.06, 0.08, 0.11, 0.90)
        };
        if show_icon {
            let ix = pill.x + 10.0;
            let _ = cr.save();
            cr.set_source_rgba(icon_fg.0, icon_fg.1, icon_fg.2, icon_fg.3);
            cr.set_line_width(1.25);
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            cr.set_line_join(gtk4::cairo::LineJoin::Round);
            match pill.lane {
                TimelineTrackLane::Annotation => {
                    // Message/note square glyph
                    rounded_rect_path(cr, ix - 4.0, cy - 3.6, 8.0, 6.0, 1.2);
                    let _ = cr.stroke();
                    cr.move_to(ix - 2.0, cy + 2.4);
                    cr.line_to(ix - 3.4, cy + 4.0);
                    cr.line_to(ix - 0.3, cy + 2.4);
                    let _ = cr.stroke();
                }
                TimelineTrackLane::Speed => {
                    // Clock glyph
                    cr.arc(ix, cy, 4.0, 0.0, std::f64::consts::TAU);
                    let _ = cr.stroke();
                    cr.move_to(ix, cy);
                    cr.line_to(ix, cy - 2.3);
                    cr.move_to(ix, cy);
                    cr.line_to(ix + 2.0, cy + 1.0);
                    let _ = cr.stroke();
                }
                TimelineTrackLane::Trim => {
                    // Scissors glyph
                    cr.arc(ix - 2.6, cy - 2.1, 1.4, 0.0, std::f64::consts::TAU);
                    let _ = cr.stroke();
                    cr.arc(ix - 2.6, cy + 2.1, 1.4, 0.0, std::f64::consts::TAU);
                    let _ = cr.stroke();
                    cr.move_to(ix - 1.3, cy - 1.3);
                    cr.line_to(ix + 3.8, cy + 2.4);
                    cr.move_to(ix - 1.3, cy + 1.3);
                    cr.line_to(ix + 3.8, cy - 2.4);
                    let _ = cr.stroke();
                }
                TimelineTrackLane::Zoom => {
                    // Magnifying glass glyph
                    cr.arc(ix - 0.9, cy - 0.9, 3.0, 0.0, std::f64::consts::TAU);
                    let _ = cr.stroke();
                    cr.move_to(ix + 1.3, cy + 1.3);
                    cr.line_to(ix + 3.8, cy + 3.8);
                    let _ = cr.stroke();
                }
                TimelineTrackLane::AudioTrack => {
                    // Eighth music note glyph
                    cr.arc(ix - 2.0, cy + 2.4, 1.6, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                    cr.move_to(ix - 0.5, cy + 2.4);
                    cr.line_to(ix - 0.5, cy - 3.4);
                    cr.line_to(ix + 3.2, cy - 4.2);
                    cr.line_to(ix + 3.2, cy + 1.4);
                    let _ = cr.stroke();
                    cr.arc(ix + 1.7, cy + 1.4, 1.5, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                }
                TimelineTrackLane::Layout => {
                    // Mini layout screen badge matching all 8 first-class tiles (`#1627`)
                    match pill.label.as_str() {
                        "camera-only" | "Camera only" => {
                            crate::theme::set_brand_source(cr, 0.95);
                            rounded_rect_path(cr, ix - 4.5, cy - 3.4, 9.0, 6.8, 1.5);
                            let _ = cr.fill();
                        }
                        "dual-frame" | "Dual frame" => {
                            cr.set_source_rgba(0.32, 0.88, 0.67, 0.78);
                            rounded_rect_path(cr, ix - 4.5, cy - 3.4, 9.0, 6.8, 1.5);
                            let _ = cr.stroke();
                            cr.rectangle(ix + 0.3, cy - 2.4, 3.4, 4.8);
                            let _ = cr.fill();
                        }
                        "vertical-stack" | "Vertical stack" => {
                            cr.set_source_rgba(0.32, 0.88, 0.67, 0.78);
                            rounded_rect_path(cr, ix - 4.5, cy - 3.4, 9.0, 6.8, 1.5);
                            let _ = cr.stroke();
                            cr.rectangle(ix - 3.5, cy + 0.4, 7.0, 2.2);
                            let _ = cr.fill();
                        }
                        "no-webcam" | "No webcam" => {
                            cr.set_source_rgba(0.32, 0.88, 0.67, 0.55);
                            rounded_rect_path(cr, ix - 4.5, cy - 3.4, 9.0, 6.8, 1.5);
                            let _ = cr.stroke();
                        }
                        other => {
                            cr.set_source_rgba(0.32, 0.88, 0.67, 0.78);
                            rounded_rect_path(cr, ix - 4.5, cy - 3.4, 9.0, 6.8, 1.5);
                            let _ = cr.stroke();
                            let (dx, dy) = match other {
                                "pip-bottom-left" => (-3.3, 0.2),
                                "pip-top-left" => (-3.3, -2.4),
                                "pip-top-right" => (0.5, -2.4),
                                _ => (0.5, 0.2), // pip-bottom-right / default PiP
                            };
                            cr.rectangle(ix + dx, cy + dy, 2.8, 2.2);
                            let _ = cr.fill();
                        }
                    }
                }
                TimelineTrackLane::ShaderEffect | TimelineTrackLane::Clip => {}
            }
            let _ = cr.restore();
        }

        if pill.width > 34.0 {
            if pill.lane == TimelineTrackLane::Layout && !is_light {
                cr.set_source_rgba(0.86, 0.96, 0.92, 0.95);
            } else {
                cr.set_source_rgba(0.06, 0.08, 0.11, 0.94);
            }
            let font_px = if is_audio {
                11.0
            } else {
                (pill.height * 0.68).clamp(8.5, 11.0)
            };
            let text_left = pill.x + if is_audio { 28. } else if show_icon { 19. } else { 10. };
            let _ = cr.save();
            cr.rectangle(
                text_left,
                pill.y,
                (pill.x + pill.width - text_left - 5.0).max(0.0),
                pill.height,
            );
            cr.clip();
            let display_label = if pill.lane == TimelineTrackLane::Layout {
                let cat = catalog();
                match pill.label.as_str() {
                    "pip-bottom-right" => cat.t_or("timeline.layouts.pip-bottom-right", "PiP · Bottom right"),
                    "pip-bottom-left" => cat.t_or("timeline.layouts.pip-bottom-left", "PiP · Bottom left"),
                    "pip-top-left" => cat.t_or("timeline.layouts.pip-top-left", "PiP · Top left"),
                    "pip-top-right" => cat.t_or("timeline.layouts.pip-top-right", "PiP · Top right"),
                    "picture-in-picture" | "Picture in picture" => cat.t_or("timeline.layouts.picture-in-picture", "Picture in picture"),
                    "dual-frame" | "Dual frame" => cat.t_or("timeline.layouts.dual-frame", "Side by side"),
                    "vertical-stack" | "Vertical stack" => cat.t_or("timeline.layouts.vertical-stack", "Top / bottom"),
                    "camera-only" | "Camera only" => cat.t_or("timeline.layouts.camera-only", "Camera only"),
                    "no-webcam" | "No webcam" => cat.t_or("timeline.layouts.no-webcam", "Screen only"),
                    _ => pill.label.clone(),
                }
            } else {
                pill.label.clone()
            };
            if is_audio {
                let top = model
                    .levels
                    .iter()
                    .find(|l| volume::pill_of(&l.target) == (pill.id.as_str(), pill.lane))
                    .map_or(pill.y, |l| l.rect.y);
                draw_pango_text_top_left(
                    cr,
                    "Sans",
                    font_px,
                    true,
                    (text_left, top + 1.0),
                    &display_label,
                );
            } else {
                draw_pango_text_vcenter(cr, "Sans", font_px, true, (text_left, cy), &display_label);
            }
            let _ = cr.restore();
        }
    }
}

fn draw_timeline_markers(
    cr: &gtk4::cairo::Context,
    width: f64,
    height: f64,
    model: &V4TimelineModel,
    selected_marker_id: Option<&str>,
    pointer: Option<(f64, f64)>,
) {
    if model.markers.is_empty() {
        return;
    }
    let hovered_id = pointer
        .and_then(|(px, py)| hit_test_timeline_marker(model, width, px, py))
        .map(|m| m.id.as_str());

    for m in &model.markers {
        let mx = model.marker_x(m.raw_sec, width);
        let is_selected = selected_marker_id == Some(m.id.as_str());
        let is_hovered = hovered_id == Some(m.id.as_str());

        // Full-height subtle hairline down the timeline lanes (PR #1575)
        let _ = cr.save();
        cr.set_source_rgba(
            0.961,
            0.620,
            0.043,
            if is_selected {
                0.85
            } else if is_hovered {
                0.65
            } else {
                0.42
            },
        );
        cr.set_line_width(if is_selected { 1.8 } else { 1.2 });
        if !is_selected {
            cr.set_dash(&[4.0, 3.0], 0.0);
        }
        cr.move_to(mx, 18.0);
        cr.line_to(mx, height - 4.0);
        let _ = cr.stroke();
        cr.set_dash(&[], 0.0);

        // Crisp clickable ruler bookmark/flag badge (`tl.markers`)
        let half_w = 5.5;
        let top_y = 3.0;
        let notch_y = 14.0;
        let tip_y = 18.0;
        cr.new_sub_path();
        cr.move_to(mx - half_w, top_y);
        cr.line_to(mx + half_w, top_y);
        cr.line_to(mx + half_w, notch_y);
        cr.line_to(mx, tip_y);
        cr.line_to(mx - half_w, notch_y);
        cr.close_path();

        if is_selected {
            cr.set_source_rgba(0.984, 0.749, 0.141, 1.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.92);
            cr.set_line_width(1.4);
            let _ = cr.stroke();
        } else {
            cr.set_source_rgba(
                0.961,
                0.620,
                0.043,
                if is_hovered { 1.0 } else { 0.92 },
            );
            let _ = cr.fill_preserve();
            cr.set_source_rgba(0.10, 0.08, 0.04, 0.65);
            cr.set_line_width(0.9);
            let _ = cr.stroke();
        }
        let _ = cr.restore();
    }
}

fn draw_timeline_playhead(
    cr: &gtk4::cairo::Context,
    width: f64,
    height: f64,
    model: &V4TimelineModel,
    tok: &ThemeTokens,
) {
    // Playhead (#6c55ff) with rounded top cap handle
    let px = model.playhead_x(width);
    let (pr, pg, pb, pa) = tok.playhead.to_cairo_tuple();
    cr.set_source_rgba(pr, pg, pb, pa);
    rounded_rect_path(cr, px - 6.0, 2.0, 12.0, 14.0, 4.0);
    let _ = cr.fill();
    cr.set_line_width(1.6);
    cr.move_to(px, 14.0);
    cr.line_to(px, height - 4.0);
    let _ = cr.stroke();
}

/// Exact Split-clip-at-playhead icon (two rounded clip halves + vertical blade divider),
/// matching Windows `gpu_timeline.rs:225-248` and macOS `V4TimelineView`.
fn split_clip_image(size_px: i32, color_hex: &str) -> gtk4::Image {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size_px}" height="{size_px}" viewBox="0 0 24 24" fill="none" stroke="{color_hex}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
<rect x="3" y="6.5" width="6.5" height="11" rx="2"/>
<rect x="14.5" y="6.5" width="6.5" height="11" rx="2"/>
<line x1="12" y1="3.5" x2="12" y2="20.5"/>
</svg>"#
    );
    let img = if let Some(tex) = svg_to_texture(&svg) {
        gtk4::Image::from_paintable(Some(&tex))
    } else {
        gtk4::Image::from_icon_name("view-dual-symbolic")
    };
    img.set_pixel_size(size_px);
    img.set_size_request(size_px, size_px);
    img.set_halign(gtk4::Align::Center);
    img.set_valign(gtk4::Align::Center);
    img
}

pub(super) fn pill_corner_radius(lane: TimelineTrackLane, width: f64, height: f64) -> f64 {
    if lane == TimelineTrackLane::Clip {
        10.0_f64.min(height * 0.45).min(width * 0.45)
    } else {
        6.0_f64.min(height * 0.45).min(width * 0.45)
    }
}

pub(super) fn pill_lane_colors(
    lane: TimelineTrackLane,
    is_light: bool,
) -> ((f64, f64, f64), (f64, f64, f64)) {
    match lane {
        TimelineTrackLane::Annotation => ((0.992, 0.824, 0.471), (0.984, 0.757, 0.200)),
        TimelineTrackLane::Speed => ((1.000, 0.690, 0.471), (0.984, 0.580, 0.255)),
        TimelineTrackLane::Trim => ((0.996, 0.596, 0.584), (0.976, 0.455, 0.455)),
        TimelineTrackLane::Zoom => ((0.439, 0.647, 0.988), (0.247, 0.518, 0.965)),
        // v2.5 pink/magenta audio bed pill
        TimelineTrackLane::AudioTrack => ((0.957, 0.447, 0.714), (0.925, 0.282, 0.600)),
        // v2.5 subtle dark-teal/emerald layout track segments
        TimelineTrackLane::Layout => {
            if is_light {
                ((0.835, 0.933, 0.910), (0.765, 0.898, 0.867))
            } else {
                ((0.125, 0.255, 0.240), (0.105, 0.215, 0.204))
            }
        }
        TimelineTrackLane::ShaderEffect => ((0.70, 0.42, 0.96), (0.55, 0.28, 0.85)),
        TimelineTrackLane::Clip => {
            use crate::theme::{RgbaColorGtkExt, ThemeMode, BRAND};
            let mode = if is_light {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            };
            let (r, g, b, _) = mode.clip_highlight().to_cairo_tuple();
            let (br, bg, bb, _) = BRAND.to_cairo_tuple();
            ((r, g, b), (br, bg, bb))
        }
    }
}

pub(super) fn rounded_rect_path(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let deg = std::f64::consts::PI / 180.0;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -90.0 * deg, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, 90.0 * deg);
    cr.arc(x + r, y + h - r, r, 90.0 * deg, 180.0 * deg);
    cr.arc(x + r, y + r, r, 180.0 * deg, 270.0 * deg);
    cr.close_path();
}

/// Render a `V4TimelineModel` into a `gtk4::Snapshot` using `append_cairo` (verified under Xvfb).
pub fn snapshot_timeline(
    model: &V4TimelineModel,
    tok: &ThemeTokens,
    width: f32,
    height: f32,
) -> gtk4::Snapshot {
    let snapshot = gtk4::Snapshot::new();
    let bounds = gtk4::graphene::Rect::new(0.0, 0.0, width, height);
    let cr = snapshot.append_cairo(&bounds);
    draw_timeline_cairo(&cr, width as f64, height as f64, model, tok);
    snapshot
}

/// True when `y` lies inside the top header/grip strip of a clip card (and strictly above the
/// J5 volume curve lanes). Clip file context-menu actions are scoped exclusively to this zone (#1817).
pub fn is_in_clip_grip_strip(pill: &TimelinePill, y: f64) -> bool {
    pill.lane == TimelineTrackLane::Clip
        && y >= pill.y
        && y < pill.y + openscreen_core::level_lane::clip_grip(pill.height)
}

/// Compute the live [`WaveViewport`] matching the current timeline zoom & horizontal scroll (#1715).
pub fn compute_wave_viewport(
    duration_sec: f64,
    canvas_width_px: f64,
    view_left_px: f64,
    view_width_px: f64,
    rtl: bool,
) -> WaveViewport {
    let dur = duration_sec.max(1.0);
    let margin_x = 20.0;
    let usable_w = (canvas_width_px - margin_x * 2.0).max(120.0);
    let px_per_sec = usable_w / dur;
    if !view_width_px.is_finite() || view_width_px <= 1.0 {
        return WaveViewport {
            px_per_sec,
            visible_start_sec: 0.0,
            visible_end_sec: dur,
        };
    }
    let frac_left = ((view_left_px - margin_x) / usable_w).clamp(0.0, 1.0);
    let frac_right = ((view_left_px + view_width_px - margin_x) / usable_w).clamp(0.0, 1.0);
    let (visible_start_sec, visible_end_sec) = if rtl {
        ((1.0 - frac_right) * dur, (1.0 - frac_left) * dur)
    } else {
        (frac_left * dur, frac_right * dur)
    };
    WaveViewport {
        px_per_sec,
        visible_start_sec,
        visible_end_sec,
    }
}

/// Format the clickable timeline header timecode + localized hover tooltip for `mode` (#1806).
pub fn format_transport_clock_display(
    doc: &AxcutDocument,
    raw_sec: f64,
    mode: TransportClockMode,
    cat: &LocaleCatalog,
) -> (String, String) {
    let readout = transport_clock_readout(doc, raw_sec, mode);
    let text = format!(
        "{} / {}",
        format_timecode(readout.shown_current_sec),
        format_timecode(readout.shown_total_sec)
    );
    let tooltip = match mode {
        TransportClockMode::Timeline => cat
            .t_or(
                "editor.transport.outputClockHint",
                "In the exported video: {{position}} / {{length}}. Click to show this time instead",
            )
            .replace("{{position}}", &format_timecode(readout.output_current_sec))
            .replace("{{length}}", &format_timecode(readout.output_total_sec)),
        TransportClockMode::Output => cat.t_or(
            "editor.transport.timelineClockHint",
            "Time in the exported video, after cuts and speed changes. Click to show timeline time",
        ),
    };
    (text, tooltip)
}

#[cfg(test)]
fn playback_label(doc: &AxcutDocument, raw_sec: f64) -> String {
    let readout = transport_clock_readout(doc, raw_sec, TransportClockMode::Output);
    format!(
        "{} / {}",
        format_timecode(readout.shown_current_sec),
        format_timecode(readout.shown_total_sec)
    )
}

fn format_timecode(sec: f64) -> String {
    let s = sec.max(0.0);
    let mins = (s / 60.0).floor() as u64;
    let rem = s - (mins as f64) * 60.0;
    format!("{mins}:{rem:04.1}")
}

#[cfg(test)]
mod zoom_navigator_tests {
    use super::*;

    #[test]
    fn zoom_viewport_clamps_and_preserves_center_and_navigator_drags() {
        let (z, start) = compute_zoom_viewport(1.0, 0.0, 4.0, None);
        assert!((z - 4.0).abs() < 1e-6);
        assert!((start - 0.375).abs() < 1e-6, "center 0.5 with span 0.25 starts at 0.375");

        let (z_max, _) = compute_zoom_viewport(4.0, 0.375, 50.0, None);
        assert!((z_max - ZOOM_MAX).abs() < 1e-6);

        let (z_fit, s_fit) = compute_zoom_viewport(4.0, 0.375, 0.2, Some(0.0));
        assert!((z_fit - ZOOM_MIN).abs() < 1e-6);
        assert!(s_fit.abs() < 1e-6);

        // Navigator pan shifts viewport cleanly within [0, 1 - span]
        let pan_state = NavDragState {
            mode: NavDragMode::Pan,
            start_view_start: 0.25,
            start_view_end: 0.50,
        };
        let (pz, ps) = apply_navigator_drag(pan_state, 0.40);
        assert!((pz - 4.0).abs() < 1e-6);
        assert!((ps - 0.65).abs() < 1e-6);

        // Navigator left edge drag shrinks span -> increases zoom
        let left_state = NavDragState {
            mode: NavDragMode::ResizeLeft,
            start_view_start: 0.0,
            start_view_end: 0.50,
        };
        let (lz, ls) = apply_navigator_drag(left_state, 0.25);
        assert!((lz - 4.0).abs() < 1e-6);
        assert!((ls - 0.25).abs() < 1e-6);

        // Navigator right edge drag widens span -> decreases zoom
        let right_state = NavDragState {
            mode: NavDragMode::ResizeRight,
            start_view_start: 0.25,
            start_view_end: 0.50,
        };
        let (rz, rs) = apply_navigator_drag(right_state, 0.25);
        assert!((rz - 2.0).abs() < 1e-6);
        assert!((rs - 0.25).abs() < 1e-6);

        assert_eq!(fit_button_strings("en").0, "Fit");
        assert_eq!(fit_button_strings("fr").0, "Ajuster");
        assert_eq!(fit_button_strings("fr-FR").0, "Ajuster");
    }

    #[test]
    fn empty_timeline_press_scrubs_while_clips_pills_and_cursors_stay_consistent() {
        use openscreen_core::document::{
            create_empty_document, AxcutClip, AxcutZoomRegion, RegionOrigin, ZoomFocus,
        };

        let mut doc = create_empty_document("scrub_test", "Scrub", "2026-01-01T00:00:00Z");
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "test".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "z1".into(),
            start_ms: 3000.0,
            end_ms: 6000.0,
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

        let width = 1040.0;
        let height = 220.0;
        let mut model = V4TimelineModel::build(&doc, 2.0, width, false, 1.0);
        let (top, step) = fit_lanes(&mut model, height);

        // 1. Ruler & playhead cap press -> ScrubPlayhead (clamped to [0, duration])
        assert_eq!(
            classify_timeline_press(&model, width, 1, 520.0, 12.0),
            TimelinePressTarget::ScrubPlayhead(5.0)
        );
        assert_eq!(
            classify_timeline_press(&model, width, 1, 0.0, 12.0),
            TimelinePressTarget::ScrubPlayhead(0.0)
        );
        assert_eq!(
            classify_timeline_press(&model, width, 1, width, 12.0),
            TimelinePressTarget::ScrubPlayhead(10.0)
        );

        // 2. Empty background on EVERY track lane (annotations, speed, trim, zoom empty part, audio)
        //    immediately classifies as ScrubPlayhead and uses default arrow cursor.
        for lane_idx in 0..5 {
            let ly = top + f64::from(lane_idx) * step + step * 0.5;
            let lx = 120.0; // t = 1.0s (outside z1 [3..6])
            match classify_timeline_press(&model, width, 1, lx, ly) {
                TimelinePressTarget::ScrubPlayhead(sec) => assert!((sec - 1.0).abs() < 1e-6),
                other => panic!("expected ScrubPlayhead on empty lane {lane_idx}, got {other:?}"),
            }
            assert_eq!(timeline_hover_cursor_name(&model, width, lx, ly), "default");
        }

        // 3. Zoom pill body selects pill ("pointer"); resize edge shows "ew-resize".
        let z_pill = model
            .pills
            .iter()
            .find(|p| p.id == "z1")
            .expect("z1 pill")
            .clone();
        let z_mid_x = z_pill.x + z_pill.width * 0.5;
        let z_mid_y = z_pill.y + z_pill.height * 0.5;
        assert!(matches!(
            classify_timeline_press(&model, width, 1, z_mid_x, z_mid_y),
            TimelinePressTarget::SelectPill {
                selection: TimelineSelection::Zoom(ref id),
                ..
            } if id == "z1"
        ));
        assert_eq!(
            timeline_hover_cursor_name(&model, width, z_mid_x, z_mid_y),
            "pointer"
        );
        assert_eq!(
            timeline_hover_cursor_name(&model, width, z_pill.x + 2.0, z_mid_y),
            "ew-resize"
        );
        assert_eq!(
            timeline_hover_cursor_name(&model, width, z_pill.x + z_pill.width - 2.0, z_mid_y),
            "ew-resize"
        );

        // 4. Clip strip selects clip ("pointer"); strip pencil & trash badges and double-click work.
        let c_pill = model
            .pills
            .iter()
            .find(|p| p.id == "c1")
            .expect("c1 pill")
            .clone();
        let c_body_x = c_pill.x + c_pill.width * 0.5;
        let c_strip_y = c_pill.y + 4.0;
        assert!(matches!(
            classify_timeline_press(&model, width, 1, c_body_x, c_strip_y),
            TimelinePressTarget::SelectPill {
                selection: TimelineSelection::Clip(ref id),
                clip_id: Some(ref cid),
                ..
            } if id == "c1" && cid == "c1"
        ));
        assert_eq!(
            timeline_hover_cursor_name(&model, width, c_body_x, c_strip_y),
            "pointer"
        );
        let (px, py, pw, ph) = clip_pencil_badge_rect(&c_pill).expect("clip pencil badge");
        assert_eq!(
            classify_timeline_press(&model, width, 1, px + pw * 0.5, py + ph * 0.5),
            TimelinePressTarget::OpenClipEditor("c1".into())
        );
        assert_eq!(
            classify_timeline_press(&model, width, 2, c_body_x, c_strip_y),
            TimelinePressTarget::OpenClipEditor("c1".into())
        );
        let (tcx, tcy, _) = clip_trash_badge_center(&c_pill).expect("clip trash badge");
        assert_eq!(
            classify_timeline_press(&model, width, 1, tcx, tcy),
            TimelinePressTarget::DeleteClip("c1".into())
        );
        assert_eq!(
            timeline_hover_cursor_name(&model, width, tcx, tcy),
            "pointer"
        );

        // 5. Playhead cap hover -> pointer; navigator resize grips -> ew-resize; RTL math matches model.
        let ph_x = model.playhead_x(width);
        assert_eq!(
            timeline_hover_cursor_name(&model, width, ph_x, 8.0),
            "pointer"
        );
        assert_eq!(nav_hover_cursor_name(width, 2.0, 0.25, 270.0), "ew-resize");
        assert_eq!(nav_hover_cursor_name(width, 2.0, 0.25, 520.0), "pointer");
        assert_eq!(nav_hover_cursor_name(width, 2.0, 0.25, 4.0), "default");
        assert!((timeline_sec_from_x(10.0, false, 520.0, width) - 5.0).abs() < 1e-6);
        assert!((timeline_sec_from_x(10.0, true, 120.0, width) - 9.0).abs() < 1e-6);
    }

    #[test]
    fn timeline_model_cache_hits_on_playhead_motion_and_invalidates_on_doc_zoom_width() {
        use openscreen_core::document::{create_empty_document, AxcutClip, RegionOrigin};

        let mut doc = create_empty_document("cache_tl", "Cache TL", "2026-01-01T00:00:00Z");
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(12.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 12.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let mut cache = TimelineModelCache::default();
        // Initial build -> miss #1.
        let (k1, m1) = cache.get_or_build(&doc, 1, 0.5, (1000.0, 220.0), false, 1.0);
        assert!((m1.timeline_sec - 0.5).abs() < 1e-6);
        assert_eq!(cache.stats(), (0, 1));

        // Playhead scrubs & hover queries -> cache HITs without rebuilding V4TimelineModel!
        for step in 1..=20 {
            let t = f64::from(step) * 0.4;
            let (k, m) = cache.get_or_build(&doc, 1, t, (1000.0, 220.0), false, 1.0);
            assert_eq!(k, k1);
            assert!((m.timeline_sec - t).abs() < 1e-6);
        }
        assert_eq!(cache.stats(), (20, 1));

        // Changing zoom invalidates cache (miss #2).
        let (k_zoom, _) = cache.get_or_build(&doc, 1, 2.0, (1000.0, 220.0), false, 2.5);
        assert_ne!(k_zoom, k1);
        assert_eq!(cache.stats(), (20, 2));

        // Changing viewport width invalidates cache (miss #3).
        let (k_width, _) = cache.get_or_build(&doc, 1, 2.0, (1400.0, 220.0), false, 2.5);
        assert_ne!(k_width, k_zoom);
        assert_eq!(cache.stats(), (20, 3));

        // Bumping doc revision invalidates cache (miss #4).
        let (k_rev, _) = cache.get_or_build(&doc, 2, 2.0, (1400.0, 220.0), false, 2.5);
        assert_ne!(k_rev, k_width);
        assert_eq!(cache.stats(), (20, 4));

        // Explicit invalidate forces rebuild even with identical key (miss #5).
        cache.invalidate();
        let _ = cache.get_or_build(&doc, 2, 2.0, (1400.0, 220.0), false, 2.5);
        assert_eq!(cache.stats(), (20, 5));
    }

    #[test]
    fn volume_context_menu_rebuilds_invalidated_cache_and_leaves_clip_top_strip_to_clip_menu() {
        use openscreen_core::document::{create_empty_document, AxcutClip, RegionOrigin};
        use openscreen_core::level_lane::clip_grip;

        let mut doc = create_empty_document("vol_ctx", "Vol Ctx", "2026-01-01T00:00:00Z");
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(12.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 12.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let mut cache = TimelineModelCache::default();
        let _ = cache.get_or_build(&doc, 1, 0.0, (1200.0, 220.0), false, 1.0);
        // Simulate zoom, resize, Chat panel toggle, or edit invalidating the cache before next draw.
        cache.invalidate();
        assert!(cache.model.is_none());

        // Right-click handler rebuilds via `get_or_build` with live viewport `shown`.
        cache.shown = (0.0, 960.0);
        let (_, model) = cache.get_or_build(&doc, 1, 0.0, (960.0, 220.0), false, 1.0);
        assert!(!model.levels.is_empty(), "get_or_build must populate model.levels");

        let pill = model
            .pills
            .iter()
            .find(|p| p.id == "c1" && p.lane == TimelineTrackLane::Clip)
            .expect("clip pill");
        let grip = clip_grip(pill.height);
        let mid_x = pill.x + pill.width * 0.5;
        let strip_y = pill.y + (grip * 0.4).max(2.0);
        let vol_y = pill.y + grip + (pill.height - grip) * 0.5;

        // Top grip strip must NOT hit the volume lane, leaving the Clip context menu.
        assert!(volume::lane_at(model, mid_x, strip_y).is_none());
        assert_eq!(model.hit_test_pill(mid_x, strip_y).map(|p| p.id.as_str()), Some("c1"));

        // Volume curve zone MUST hit the volume lane and return non-empty volume menu entries.
        let lane = volume::lane_at(model, mid_x, vol_y).expect("volume lane in curve zone");
        let entries = lane.menu(mid_x, vol_y);
        assert!(
            entries.iter().any(|e| matches!(e, LevelEdit::SelectStretch { .. })),
            "expected SelectStretch in volume menu, got {entries:?}"
        );
        assert!(
            entries.iter().any(|e| matches!(e, LevelEdit::AddPoint { .. })),
            "expected AddPoint in volume menu, got {entries:?}"
        );

        // Zoomed & scrolled viewport updates `model.levels` to the visible horizontal slice.
        cache.shown = (600.0, 900.0);
        let (_, zoomed) = cache.get_or_build(&doc, 1, 0.0, (2400.0, 220.0), false, 3.0);
        let z_pill = zoomed
            .pills
            .iter()
            .find(|p| p.id == "c1" && p.lane == TimelineTrackLane::Clip)
            .expect("zoomed clip pill");
        let z_grip = clip_grip(z_pill.height);
        let z_x = 1000.0;
        let z_strip_y = z_pill.y + 3.0;
        let z_vol_y = z_pill.y + z_grip + (z_pill.height - z_grip) * 0.5;
        assert!(volume::lane_at(zoomed, z_x, z_strip_y).is_none());
        let z_lane = volume::lane_at(zoomed, z_x, z_vol_y).expect("zoomed volume lane");
        assert!(z_lane.rect.x >= 600.0 && z_lane.rect.x + z_lane.rect.width <= 1500.0);
        assert!(!z_lane.menu(z_x, z_vol_y).is_empty());
    }

    #[test]
    fn ruler_markers_project_hit_test_select_and_remove_with_undo_redo() {
        use openscreen_core::commands::CommandHistory;
        use openscreen_core::document::{create_empty_document, AxcutClip, RegionOrigin};
        use openscreen_core::markers::AxcutTimelineMarker;

        let mut doc = create_empty_document("mkr_tl", "Markers", "2026-12-28T00:00:00Z");
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "take".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.markers.push(AxcutTimelineMarker {
            id: "m1".into(),
            asset_id: "a1".into(),
            t_ms: 4_000.0,
            label: Some("Retake".into()),
            color: None,
        });

        let width = 800.0;
        let model = V4TimelineModel::build(&doc, 0.0, width, false, 1.0);
        assert_eq!(model.markers.len(), 1);
        let mx = model.marker_x(4.0, width);
        assert_eq!(
            hit_test_timeline_marker(&model, width, mx, 10.0).map(|m| m.id.as_str()),
            Some("m1")
        );
        assert_eq!(
            classify_timeline_press(&model, width, 1, mx, 10.0),
            TimelinePressTarget::SelectMarker {
                id: "m1".into(),
                raw_sec: 4.0,
            }
        );
        assert_eq!(timeline_hover_cursor_name(&model, width, mx, 10.0), "pointer");

        // Remove marker via TimelineEdit::Command(RemoveTimelineMarker) with full Undo/Redo
        let mut hist = CommandHistory::new(10);
        TimelineEdit::Command(Box::new(DocumentCommand::RemoveTimelineMarker {
            id: "m1".into(),
        }))
        .apply(&mut doc, &mut hist)
        .unwrap();
        assert!(doc.markers.is_empty());
        assert!(V4TimelineModel::build(&doc, 0.0, width, false, 1.0)
            .markers
            .is_empty());

        assert!(hist.undo(&mut doc).is_some());
        assert_eq!(doc.markers.len(), 1);
        assert!(hist.redo(&mut doc).is_some());
        assert!(doc.markers.is_empty());
    }

    #[test]
    fn selected_marker_delete_and_escape_never_double_borrow_refcell() {
        let marker_sel = RefCell::new(Some("m1".to_string()));
        assert_eq!(
            handle_selected_marker_key(&marker_sel, MarkerKeyAction::Other),
            MarkerKeyOutcome::Ignored
        );
        assert_eq!(marker_sel.borrow().as_deref(), Some("m1"));

        // Regression for RC16 P0 crash: Delete/BackSpace must clear `marker_sel` without
        // panicking with `RefCell already borrowed`.
        assert_eq!(
            handle_selected_marker_key(&marker_sel, MarkerKeyAction::Delete),
            MarkerKeyOutcome::Remove("m1".to_string())
        );
        assert_eq!(*marker_sel.borrow(), None);

        // Escape must also deselect without double-borrowing `marker_sel`.
        marker_sel.replace(Some("m2".to_string()));
        assert_eq!(
            handle_selected_marker_key(&marker_sel, MarkerKeyAction::Escape),
            MarkerKeyOutcome::Deselect
        );
        assert_eq!(*marker_sel.borrow(), None);

        // Empty selection is a clean no-op.
        assert_eq!(
            handle_selected_marker_key(&marker_sel, MarkerKeyAction::Delete),
            MarkerKeyOutcome::Ignored
        );
    }

    #[test]
    fn timeline_pango_shapes_persian_and_latin_symbols_and_localizes_audio_and_output() {
        let fa = LocaleCatalog::load_default("fa");
        sync_locale_from_catalog(&fa);
        let cat = catalog();
        assert_eq!(cat.t_or("editor.transport.output", "Output"), "خروجی");
        assert_eq!(cat.t_or("settings.audio.title", "Audio"), "صدا");

        let surf =
            gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, 320, 80).unwrap();
        let cr = gtk4::cairo::Context::new(&surf).unwrap();
        for sample in ["کنار هم", "صدا", "OpenScreen ISO Audit", "1.50×", "PiP · Bottom right"] {
            let layout = pango_layout(&cr, "Sans", 11.0, true, sample);
            let (w, h) = layout.pixel_size();
            assert!(w > 0 && h > 0, "Pango layout must measure non-zero for `{sample}`");
            draw_pango_text_vcenter(&cr, "Sans", 11.0, true, (8.0, 40.0), sample);
        }

        // Restore English locale for subsequent tests in the same process.
        let en = LocaleCatalog::load_default("en");
        sync_locale_from_catalog(&en);
    }
}
