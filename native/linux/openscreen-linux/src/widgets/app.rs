//! Full GTK4 + Libadwaita Editor Shell (`adw::ApplicationWindow`) matching v2.5.0 / V3 parity:
//! - Top `HeaderBarWidget` (Chat toggle, Wordmark menu, Click-to-rename Title + Saved dot,
//!   `[Media | Edit | Record]`, Undo/Redo, Style Presets CRUD, Mint Export)
//! - Mode Stack: `Media` view (asset cards + Import), `Edit` view (Chat | Stage/Empty-State |
//!   Inspector + Timeline), `Record` view (preview + settings + T-001 "Add to current project")
//! - Live `McpRuntimeController`, `ShortcutMap` keyboard dispatcher (guarded against text input focus),
//!   `PersistedNativeSettings`, Recordings Manager & Diagnostics ZIP, and full dynamic localization.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use adw::prelude::*;
use gtk4::gdk;
use libadwaita as adw;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::mcp_runtime::{load_or_create_mcp_token, McpRuntimeController};
use openscreen_app::recordings_store::{
    build_diagnostics_zip_from_snapshot, default_recordings_dir, format_bytes_human,
    DiagnosticsSnapshot,
};
use openscreen_app::settings_store::{
    load_persisted_settings, onnx_segmentation_ready, resolve_ffmpeg_executable,
    PersistedNativeSettings,
};
use openscreen_app::shortcuts_store::{ShortcutActionId, ShortcutMap};
use openscreen_core::commands::CommandHistory;
use openscreen_core::document::{create_empty_document, parse_document_file, AxcutDocument};
use openscreen_core::perf_telemetry::PerfTelemetry;
use openscreen_core::store::{next_unique_id, now_iso8601, ProjectStore};

use crate::audio::LiveAudioWorker;
use crate::capture::{
    append_recording_to_document, discover_pipewire_helper, probe_video_metadata, FinishedRecording,
};
use crate::gpu_surface::InteractivePreviewStage;
use crate::i18n::{apply_gtk_locale_direction, LocaleCatalog, LocaleRegistry};
use crate::icons::{brand_logo_image, lucide_image};
use crate::secrets_linux::{LinuxPreferencesBundle, LinuxSecretServiceStore};
use crate::theme::{apply_adwaita_theme, ThemeMode, ThemeTokens, ThemeTokensGtkExt};
use crate::ui_state::{
    add_text_annotation_with_history, add_trim_with_history, add_zoom_with_history,
    apply_style_preset_to_doc, extract_style_preset_from_doc, rename_project_with_history,
    save_document_to_path, split_clip_with_history, timeline_span_duration_sec,
    toggle_mute_recording_with_history, EditorMode, ExportDialogState, TimelineSelection,
};
use crate::video_player::AsyncVideoDecodeWorker;
use crate::widgets::chat_panel::ChatStripPanelWidget;
use crate::widgets::dialogs::{
    build_ai_settings_dialog, build_edit_clip_dialog, build_export_dialog,
    build_recordings_manager_dialog, build_shortcuts_dialog, gdk_key_to_keycode,
};
use crate::widgets::header_bar::{HeaderBarCallbacks, HeaderBarWidget};
use crate::widgets::inspector::{FloatingInspectorWidget, InspectorDeps};
use crate::widgets::timeline::{
    tool_callback, TimelineCallbacks, TimelineEdit, Tool, V4TimelineWidget,
};
use crate::widgets::transcript::TranscriptPaneWidget;

mod media;

#[derive(Debug, Clone, Copy)]
pub struct RecordOptions {
    pub append: bool,
    pub system_audio: bool,
    pub microphone: bool,
    pub camera: bool,
    pub editable_cursor: bool,
    pub auto_zoom: bool,
}

pub type OnLaunchHudFromEditor = Rc<dyn Fn(RecordOptions)>;

struct ReentrancyGuard(Rc<Cell<bool>>);
impl Drop for ReentrancyGuard {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

fn is_text_input_focused(window: &adw::ApplicationWindow) -> bool {
    let Some(focus) = gtk4::prelude::GtkWindowExt::focus(window) else {
        return false;
    };
    focus.is::<gtk4::Text>()
        || focus.is::<gtk4::Entry>()
        || focus.is::<gtk4::TextView>()
        || focus.is::<gtk4::PasswordEntry>()
        || focus.is::<gtk4::SpinButton>()
        || focus.is::<gtk4::SearchEntry>()
        || focus.is::<gtk4::Editable>()
}

pub struct OpenScreenAppWindow {
    pub window: adw::ApplicationWindow,
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub history: Rc<RefCell<CommandHistory>>,
    pub opened_project_path: Rc<RefCell<Option<PathBuf>>>,
    pub catalog: Rc<RefCell<LocaleCatalog>>,
    pub tokens: Rc<RefCell<ThemeTokens>>,
    pub header: Rc<HeaderBarWidget>,
    pub stage: Rc<InteractivePreviewStage>,
    pub timeline: Rc<V4TimelineWidget>,
    pub inspector: Rc<FloatingInspectorWidget>,
    pub chat: Rc<ChatStripPanelWidget>,
    pub mode_stack: gtk4::Stack,
    pub shortcuts: Rc<RefCell<ShortcutMap>>,
    pub settings: Rc<RefCell<PersistedNativeSettings>>,
    pub mcp_runtime: Rc<RefCell<McpRuntimeController>>,
    pub audio_worker: Rc<LiveAudioWorker>,
    pub video_worker: Rc<AsyncVideoDecodeWorker>,
    pub perf: PerfTelemetry,
    pub scrubbing: Rc<RefCell<bool>>,
    pub timeline_sec: Rc<RefCell<f64>>,
    pub css_provider: gtk4::CssProvider,
    pub active_dialog: Rc<RefCell<Option<adw::Dialog>>>,
    pub modal_scrim: gtk4::Box,
    pub wordmark_overlay_card: gtk4::Box,
    pub presets_overlay_card: gtk4::Box,
    pub config_dir: PathBuf,
    pub on_doc_changed: Rc<dyn Fn()>,
    pub on_seek: Rc<dyn Fn(f64)>,
    pub on_toggle_play: Rc<dyn Fn()>,
}

impl OpenScreenAppWindow {
    pub fn build(
        app: &adw::Application,
        initial_doc: Option<AxcutDocument>,
        projects_root: PathBuf,
    ) -> Rc<Self> {
        Self::build_with_project_path(app, initial_doc, None, projects_root, Rc::new(|_| {}))
    }

    pub fn build_with_hud_launcher(
        app: &adw::Application,
        initial_doc: Option<AxcutDocument>,
        projects_root: PathBuf,
        on_launch_hud: OnLaunchHudFromEditor,
    ) -> Rc<Self> {
        Self::build_with_project_path(app, initial_doc, None, projects_root, on_launch_hud)
    }

    pub fn build_with_project_path(
        app: &adw::Application,
        initial_doc: Option<AxcutDocument>,
        initial_project_path: Option<PathBuf>,
        projects_root: PathBuf,
        on_launch_hud: OnLaunchHudFromEditor,
    ) -> Rc<Self> {
        let doc = Rc::new(RefCell::new(initial_doc.unwrap_or_else(|| {
            create_empty_document(next_unique_id("proj"), "Untitled Project", now_iso8601())
        })));
        openscreen_app::media_probe::prepare_document(&mut doc.borrow_mut());
        let opened_project_path = Rc::new(RefCell::new(initial_project_path));

        let theme_mode = ThemeMode::Dark;
        let tokens = Rc::new(RefCell::new(apply_adwaita_theme(theme_mode)));
        let catalog = Rc::new(RefCell::new(LocaleCatalog::from_system_language()));
        apply_gtk_locale_direction(&catalog.borrow());
        let app_locale_reg = Rc::new(LocaleRegistry::new());

        let css_provider = gtk4::CssProvider::new();
        css_provider.load_from_string(&tokens.borrow().to_gtk_css());
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &css_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("OpenScreen")
            .default_width(1438)
            .default_height(898)
            .build();
        window.add_css_class("openscreen-root");

        let config_dir = projects_root.join("config");
        let vault = Rc::new(LinuxSecretServiceStore::open_default());
        let legacy_bundle = Rc::new(RefCell::new(LinuxPreferencesBundle::load_from_dir(
            &config_dir,
        )));
        let settings = Rc::new(RefCell::new(load_persisted_settings(&config_dir)));
        let shortcuts = Rc::new(RefCell::new(ShortcutMap::load(&config_dir)));
        let mcp_runtime = Rc::new(RefCell::new(McpRuntimeController::new(
            projects_root.clone(),
        )));
        if settings.borrow().mcp_settings.enabled {
            let mcp_cfg = settings.borrow().mcp_settings.clone();
            let token = load_or_create_mcp_token(vault.as_ref(), &config_dir);
            let _ = mcp_runtime.borrow_mut().apply_settings(&mcp_cfg, &token);
        }

        let export_state = Rc::new(RefCell::new(ExportDialogState::default()));
        let store = Rc::new(ProjectStore::new(projects_root.clone()));
        let timeline_sec = Rc::new(RefCell::new(0.0_f64));
        let scrubbing = Rc::new(RefCell::new(false));
        let last_scrub_input: Rc<RefCell<Option<Instant>>> = Rc::new(RefCell::new(None));
        let rtl_flag = Rc::new(RefCell::new(catalog.borrow().rtl));
        let dirty_flag = Rc::new(RefCell::new(false));
        let history = Rc::new(RefCell::new(CommandHistory::new(50)));
        let perf = PerfTelemetry::from_env();
        let use_real_audio = !cfg!(test) && std::env::var("OPENSCREEN_HEADLESS_AUDIO").is_err();
        let audio_worker = Rc::new(LiveAudioWorker::spawn(doc.borrow().clone(), use_real_audio));
        let video_worker = Rc::new(AsyncVideoDecodeWorker::spawn(perf.clone()));
        video_worker.sync_document(&doc.borrow(), 0.0);

        let timeline_slot: Rc<RefCell<Option<Rc<V4TimelineWidget>>>> = Rc::new(RefCell::new(None));
        let inspector_slot: Rc<RefCell<Option<Rc<FloatingInspectorWidget>>>> =
            Rc::new(RefCell::new(None));
        let stage_slot: Rc<RefCell<Option<Rc<InteractivePreviewStage>>>> =
            Rc::new(RefCell::new(None));
        let stage_stack_slot: Rc<RefCell<Option<gtk4::Stack>>> = Rc::new(RefCell::new(None));
        let header_slot: Rc<RefCell<Option<Rc<HeaderBarWidget>>>> = Rc::new(RefCell::new(None));
        let chat_slot: Rc<RefCell<Option<Rc<ChatStripPanelWidget>>>> = Rc::new(RefCell::new(None));
        let media_grid_slot: Rc<RefCell<Option<gtk4::FlowBox>>> = Rc::new(RefCell::new(None));
        let active_dialog: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
        let modal_scrim = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        modal_scrim.add_css_class("openscreen-modal-scrim");
        modal_scrim.set_hexpand(true);
        modal_scrim.set_vexpand(true);
        modal_scrim.set_visible(false);

        let on_seek: Rc<dyn Fn(f64)> = {
            let sec_ref = Rc::clone(&timeline_sec);
            let scrub_ref = Rc::clone(&scrubbing);
            let stg_slot = Rc::clone(&stage_slot);
            let tl_slot = Rc::clone(&timeline_slot);
            let aud_ref = Rc::clone(&audio_worker);
            let vid_ref = Rc::clone(&video_worker);
            let doc_ref = Rc::clone(&doc);
            let perf_ref = perf.clone();
            Rc::new(move |sec: f64| {
                let t0 = Instant::now();
                let is_scrub = *scrub_ref.borrow();
                *sec_ref.borrow_mut() = sec;
                aud_ref.request_seek(sec);
                vid_ref.request_timeline_time(&doc_ref.borrow(), sec, is_scrub);
                if let Some(s) = stg_slot.borrow().as_ref() {
                    let (frame, cam, cur) = vid_ref.latest_snapshot();
                    s.update_decoded_frames(frame, cam, cur);
                    s.set_timeline_sec(sec);
                }
                if let Some(t) = tl_slot.borrow().as_ref() {
                    t.refresh_playhead_fast(sec);
                }
                if is_scrub {
                    let ms = t0.elapsed().as_secs_f64() * 1000.0;
                    perf_ref.record_ui_frame(ms, false, true, sec, Some(ms));
                }
            })
        };

        let rebuild_media_grid = {
            let doc_ref = Rc::clone(&doc);
            let grid_slot = Rc::clone(&media_grid_slot);
            Rc::new(move || {
                let Some(flow) = grid_slot.borrow().clone() else {
                    return;
                };
                while let Some(ch) = flow.first_child() {
                    flow.remove(&ch);
                }
                for asset in &doc_ref.borrow().assets {
                    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                    card.add_css_class("openscreen-panel");
                    card.set_width_request(288);
                    let thumb = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                    thumb.add_css_class("openscreen-media-thumb");
                    let film_icon = lucide_image(
                        VectorIcon::Film,
                        28,
                        "#ffffff",
                        "video-x-generic-symbolic",
                    );
                    film_icon.set_valign(gtk4::Align::Center);
                    film_icon.set_halign(gtk4::Align::Center);
                    film_icon.set_vexpand(true);
                    thumb.append(&film_icon);
                    card.append(&thumb);

                    let info = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                    info.set_margin_top(10);
                    info.set_margin_bottom(10);
                    info.set_margin_start(12);
                    info.set_margin_end(12);
                    let title = gtk4::Label::new(Some(&asset.label));
                    title.add_css_class("heading");
                    title.set_xalign(0.0);
                    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    let dur_str = asset
                        .duration_sec
                        .map(|d| format!("0:{:04.1}", d))
                        .unwrap_or_else(|| "0:12.0".to_string());
                    let size_str = asset
                        .size_bytes
                        .map(format_bytes_human)
                        .unwrap_or_else(|| "4 MB".to_string());
                    let meta_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                    let dur_lbl = gtk4::Label::new(Some(&dur_str));
                    dur_lbl.add_css_class("caption");
                    dur_lbl.add_css_class("openscreen-muted");
                    dur_lbl.set_hexpand(true);
                    dur_lbl.set_xalign(0.0);
                    let size_lbl = gtk4::Label::new(Some(&size_str));
                    size_lbl.add_css_class("caption");
                    size_lbl.add_css_class("openscreen-muted");
                    let dot = gtk4::Label::new(None);
                    dot.add_css_class("openscreen-saved-dot");
                    dot.set_valign(gtk4::Align::Center);
                    meta_row.append(&dur_lbl);
                    meta_row.append(&size_lbl);
                    meta_row.append(&dot);
                    info.append(&title);
                    info.append(&meta_row);
                    card.append(&info);
                    media::bind_card(&card, &asset.id);
                    flow.insert(&card, -1);
                }
            })
        };

        let arrange_canvas = gtk4::DrawingArea::new();
        let in_doc_changed = Rc::new(Cell::new(false));
        let on_doc_changed: Rc<dyn Fn()> = {
            let reentrancy = Rc::clone(&in_doc_changed);
            let arrange = arrange_canvas.downgrade();
            let dirty_ref = Rc::clone(&dirty_flag);
            let hdr_slot = Rc::clone(&header_slot);
            let cat_ref = Rc::clone(&catalog);
            let tl_slot = Rc::clone(&timeline_slot);
            let stg_slot = Rc::clone(&stage_slot);
            let stg_stack_slot = Rc::clone(&stage_stack_slot);
            let insp_slot = Rc::clone(&inspector_slot);
            let hist_ref = Rc::clone(&history);
            let sec_ref = Rc::clone(&timeline_sec);
            let aud_ref = Rc::clone(&audio_worker);
            let vid_ref = Rc::clone(&video_worker);
            let doc_ref = Rc::clone(&doc);
            let media_rebuild = Rc::clone(&rebuild_media_grid);
            let perf_ref = perf.clone();
            let scrub_ref = Rc::clone(&scrubbing);
            Rc::new(move || {
                if reentrancy.replace(true) {
                    return;
                }
                let _guard = ReentrancyGuard(Rc::clone(&reentrancy));

                *dirty_ref.borrow_mut() = true;
                let doc_snap = doc_ref.borrow().clone();
                let is_empty = doc_snap.timeline.clips.is_empty();
                let cur_sec = *sec_ref.borrow();
                aud_ref.update_document(&doc_snap);
                if is_empty {
                    vid_ref.clear();
                } else {
                    vid_ref.sync_document(&doc_snap, cur_sec);
                }
                if let Some(h) = hdr_slot.borrow().as_ref() {
                    h.title_label.set_text(&doc_snap.project.title);
                    h.export_btn.set_sensitive(!is_empty);
                    h.apply_locale(&cat_ref.borrow(), true);
                    let hist = hist_ref.borrow();
                    h.set_undo_redo_state(hist.can_undo(), hist.can_redo());
                }
                if let Some(st) = stg_stack_slot.borrow().as_ref() {
                    st.set_visible_child_name(if is_empty { "empty" } else { "stage" });
                }
                if let Some(t) = tl_slot.borrow().as_ref() {
                    let (_, playing) = aud_ref.read_heard_state();
                    t.refresh(cur_sec, playing);
                }
                if let Some(s) = stg_slot.borrow().as_ref() {
                    if is_empty {
                        s.clear_frames();
                    }
                    s.refresh_document(&doc_snap);
                    s.overlay_canvas.queue_draw();
                }
                if !*scrub_ref.borrow() {
                    perf_ref.record_a11y_sync(false);
                    if let Some(i) = insp_slot.borrow().as_ref() {
                        i.sync_from_doc(&doc_snap);
                        i.transcript_pane.refresh();
                    }
                    media_rebuild();
                    if let Some(canvas) = arrange.upgrade() {
                        canvas.queue_draw();
                    }
                }
            })
        };

        let do_undo: Rc<dyn Fn()> = {
            let hist_ref = Rc::clone(&history);
            let doc_ref = Rc::clone(&doc);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move || {
                let applied = hist_ref
                    .borrow_mut()
                    .undo(&mut doc_ref.borrow_mut())
                    .is_some();
                if applied {
                    changed_cb();
                }
            })
        };

        let do_redo: Rc<dyn Fn()> = {
            let hist_ref = Rc::clone(&history);
            let doc_ref = Rc::clone(&doc);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move || {
                let applied = hist_ref
                    .borrow_mut()
                    .redo(&mut doc_ref.borrow_mut())
                    .is_some();
                if applied {
                    changed_cb();
                }
            })
        };

        let do_toggle_mute: Rc<dyn Fn()> = {
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move || {
                if toggle_mute_recording_with_history(
                    &mut hist_ref.borrow_mut(),
                    &mut doc_ref.borrow_mut(),
                )
                .is_ok()
                {
                    changed_cb();
                }
            })
        };

        let do_toggle_play: Rc<dyn Fn()> = {
            let aud_ref = Rc::clone(&audio_worker);
            let tl_slot = Rc::clone(&timeline_slot);
            let sec_ref = Rc::clone(&timeline_sec);
            Rc::new(move || {
                let (cur_t, was_playing) = aud_ref.read_heard_state();
                let next_play = !was_playing;
                let base_t = if was_playing { cur_t } else { *sec_ref.borrow() };
                aud_ref.set_playing(next_play, base_t);
                if let Some(t) = tl_slot.borrow().as_ref() {
                    t.refresh(base_t, next_play);
                }
            })
        };

        let do_add_trim: Rc<dyn Fn(f64)> = {
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move |sec| {
                if add_trim_with_history(
                    &mut hist_ref.borrow_mut(),
                    &mut doc_ref.borrow_mut(),
                    sec,
                    sec + 1.5,
                )
                .is_ok()
                {
                    changed_cb();
                }
            })
        };

        let do_add_zoom: Rc<dyn Fn(f64)> = {
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move |sec| {
                if add_zoom_with_history(
                    &mut hist_ref.borrow_mut(),
                    &mut doc_ref.borrow_mut(),
                    sec,
                    sec + 2.0,
                    2,
                    0.5,
                    0.5,
                )
                .is_ok()
                {
                    changed_cb();
                }
            })
        };

        let do_add_annotation: Rc<dyn Fn(f64)> = {
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move |sec| {
                if add_text_annotation_with_history(
                    &mut hist_ref.borrow_mut(),
                    &mut doc_ref.borrow_mut(),
                    sec,
                    sec + 3.0,
                    "Callout",
                    25.0,
                    20.0,
                )
                .is_ok()
                {
                    changed_cb();
                }
            })
        };

        let do_split_at: Rc<dyn Fn(f64)> = {
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move |sec| {
                if matches!(
                    split_clip_with_history(
                        &mut hist_ref.borrow_mut(),
                        &mut doc_ref.borrow_mut(),
                        sec,
                    ),
                    Ok(Some(_))
                ) {
                    changed_cb();
                }
            })
        };

        // Save back to the opened `.openscreen` file path when present (`P1-8`),
        // falling back to `ProjectStore` (`XDG_DATA_HOME/openscreen/<id>.openscreen`) for new projects.
        let do_save: Rc<dyn Fn()> = {
            let store_ref = Rc::clone(&store);
            let doc_ref = Rc::clone(&doc);
            let path_ref = Rc::clone(&opened_project_path);
            let dirty_ref = Rc::clone(&dirty_flag);
            let hdr_slot = Rc::clone(&header_slot);
            let cat_ref = Rc::clone(&catalog);
            Rc::new(move || {
                let mut snapshot = doc_ref.borrow().clone();
                let opened = path_ref.borrow().clone();
                let saved_doc = if let Some(ref target_path) = opened {
                    save_document_to_path(&mut snapshot, target_path)
                        .ok()
                        .map(|()| snapshot)
                } else {
                    store_ref.save_project(snapshot).ok()
                };
                if let Some(saved) = saved_doc {
                    *doc_ref.borrow_mut() = saved;
                    *dirty_ref.borrow_mut() = false;
                    if let Some(h) = hdr_slot.borrow().as_ref() {
                        h.apply_locale(&cat_ref.borrow(), false);
                    }
                }
            })
        };

        let do_open_project: Rc<dyn Fn()> = {
            let win_ref = window.clone();
            let doc_ref = Rc::clone(&doc);
            let path_ref = Rc::clone(&opened_project_path);
            let hist_ref = Rc::clone(&history);
            let sec_ref = Rc::clone(&timeline_sec);
            let aud_ref = Rc::clone(&audio_worker);
            let insp_slot = Rc::clone(&inspector_slot);
            let hdr_slot = Rc::clone(&header_slot);
            let dirty_ref = Rc::clone(&dirty_flag);
            let cat_ref = Rc::clone(&catalog);
            let ch = Rc::clone(&on_doc_changed);
            Rc::new(move || {
                let title = cat_ref
                    .borrow()
                    .t_or("dialogs.fileDialogs.openProject", "Open OpenScreen Project");
                let chooser = gtk4::FileDialog::builder().title(&title).build();
                let d_ref = Rc::clone(&doc_ref);
                let p_ref = Rc::clone(&path_ref);
                let h_ref = Rc::clone(&hist_ref);
                let s_ref = Rc::clone(&sec_ref);
                let a_ref = Rc::clone(&aud_ref);
                let i_slot = Rc::clone(&insp_slot);
                let hd_slot = Rc::clone(&hdr_slot);
                let dr_ref = Rc::clone(&dirty_ref);
                let ct_ref = Rc::clone(&cat_ref);
                let ch_cb = Rc::clone(&ch);
                chooser.open(Some(&win_ref), gtk4::gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res {
                        if let Some(path) = file.path() {
                            if let Ok(raw) = std::fs::read_to_string(&path) {
                                if let Ok(mut parsed) = parse_document_file(&raw) {
                                    openscreen_app::media_probe::prepare_document(&mut parsed);
                                    a_ref.set_playing(false, 0.0);
                                    *s_ref.borrow_mut() = 0.0;
                                    *h_ref.borrow_mut() = CommandHistory::new(50);
                                    *p_ref.borrow_mut() = Some(path);
                                    *d_ref.borrow_mut() = parsed;
                                    if let Some(i) = i_slot.borrow().as_ref() {
                                        i.show_selection(None);
                                    }
                                    ch_cb();
                                    *dr_ref.borrow_mut() = false;
                                    if let Some(h) = hd_slot.borrow().as_ref() {
                                        h.apply_locale(&ct_ref.borrow(), false);
                                    }
                                }
                            }
                        }
                    }
                });
            })
        };

        let do_import_video: Rc<dyn Fn()> = {
            let win_ref = window.clone();
            let doc_ref = Rc::clone(&doc);
            let cat_ref = Rc::clone(&catalog);
            let ch = Rc::clone(&on_doc_changed);
            Rc::new(move || {
                let title = cat_ref.borrow().t_or(
                    "dialogs.fileDialogs.selectVideoOrImage",
                    "Import Media File",
                );
                let chooser = gtk4::FileDialog::builder().title(&title).build();
                let d_ref = Rc::clone(&doc_ref);
                let ch_cb = Rc::clone(&ch);
                chooser.open(Some(&win_ref), gtk4::gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res {
                        if let Some(path) = file.path() {
                            let meta = probe_video_metadata(&path);
                            let dur = meta.map(|m| m.duration_sec).unwrap_or(5.0).max(0.5);
                            let rec = FinishedRecording {
                                screen_path: path,
                                webcam_path: None,
                                cursor_sidecar_path: None,
                                duration_sec: dur,
                                width: meta.map(|m| m.width).unwrap_or(1920),
                                height: meta.map(|m| m.height).unwrap_or(1080),
                                fps: meta.map(|m| m.fps).unwrap_or(30.0),
                                source_label: "Imported".to_string(),
                                auto_zoom: false,
                            };
                            append_recording_to_document(&mut d_ref.borrow_mut(), &rec);
                            ch_cb();
                        }
                    }
                });
            })
        };

        let open_preferences: Rc<dyn Fn()> = {
            let win_ref = window.clone();
            let v_ref = Rc::clone(&vault);
            let s_ref = Rc::clone(&settings);
            let b_ref = Rc::clone(&legacy_bundle);
            let mcp_ref = Rc::clone(&mcp_runtime);
            let dir_ref = config_dir.clone();
            let cat_ref = Rc::clone(&catalog);
            let ad_ref = Rc::clone(&active_dialog);
            Rc::new(move || {
                if let Some(prev) = ad_ref.borrow_mut().take() {
                    prev.close();
                }
                let dlg = build_ai_settings_dialog(
                    Rc::clone(&v_ref),
                    Rc::clone(&s_ref),
                    Rc::clone(&b_ref),
                    Rc::clone(&mcp_ref),
                    dir_ref.clone(),
                    &cat_ref.borrow(),
                );
                dlg.present(Some(&win_ref));
                *ad_ref.borrow_mut() = Some(dlg);
            })
        };

        let open_edit_clip: Rc<dyn Fn(String)> = {
            let win_ref = window.clone();
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let stg_slot = Rc::clone(&stage_slot);
            let cat_ref = Rc::clone(&catalog);
            let ad_ref = Rc::clone(&active_dialog);
            let ch = Rc::clone(&on_doc_changed);
            Rc::new(move |clip_id: String| {
                if let Some(prev) = ad_ref.borrow_mut().take() {
                    prev.close();
                }
                let frame = stg_slot
                    .borrow()
                    .as_ref()
                    .and_then(|s| s.latest_frame.borrow().clone());
                let dlg = build_edit_clip_dialog(
                    Rc::clone(&doc_ref),
                    Rc::clone(&hist_ref),
                    clip_id,
                    frame,
                    None,
                    &cat_ref.borrow(),
                    Rc::clone(&ch),
                );
                dlg.present(Some(&win_ref));
                *ad_ref.borrow_mut() = Some(dlg);
            })
        };

        let voice_settings = {
            let win_ref = window.clone();
            let vault = Rc::clone(&vault);
            let settings = Rc::clone(&settings);
            let config = config_dir.clone();
            let locale = Rc::clone(&catalog);
            Rc::new(move || {
                super::transcript::setup::present(
                    &win_ref,
                    Rc::clone(&vault),
                    Rc::clone(&settings),
                    config.clone(),
                    &locale.borrow().locale,
                );
            })
        };
        let transcript_pane = TranscriptPaneWidget::new(
            Rc::clone(&doc),
            Rc::clone(&history),
            Rc::clone(&catalog),
            config_dir.clone(),
            Rc::clone(&on_seek),
            Rc::clone(&on_doc_changed),
            Rc::clone(&vault),
            Rc::clone(&audio_worker),
            voice_settings,
        );

        let on_timeline_edit: Rc<dyn Fn(TimelineEdit)> = {
            let doc = Rc::clone(&doc);
            let history = Rc::clone(&history);
            let changed = Rc::clone(&on_doc_changed);
            let parent = window.clone();
            Rc::new(move |edit: TimelineEdit| {
                let outcome = edit.apply(&mut doc.borrow_mut(), &mut history.borrow_mut());
                if let Err(err) = outcome {
                    let dlg = adw::Dialog::new();
                    dlg.set_title("OpenScreen");
                    dlg.set_content_width(360);
                    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
                    card.add_css_class("openscreen-modal-card");
                    card.set_margin_top(18);
                    card.set_margin_bottom(18);
                    card.set_margin_start(20);
                    card.set_margin_end(20);
                    let lbl = gtk4::Label::new(Some(&err.to_string()));
                    lbl.set_wrap(true);
                    lbl.set_xalign(0.0);
                    let ok = gtk4::Button::with_label("OK");
                    ok.add_css_class("openscreen-seg-btn");
                    ok.set_halign(gtk4::Align::End);
                    let d = dlg.clone();
                    ok.connect_clicked(move |_| {
                        d.close();
                    });
                    card.append(&lbl);
                    card.append(&ok);
                    dlg.set_child(Some(&card));
                    dlg.present(Some(&parent));
                } else {
                    changed();
                }
            })
        };
        let on_tool = tool_callback(&window, Rc::clone(&on_timeline_edit));

        let stage = Rc::new(InteractivePreviewStage::new(
            Rc::clone(&doc),
            Rc::clone(&tokens),
            {
                let insp_slot = Rc::clone(&inspector_slot);
                Rc::new(move |hit_id| {
                    if let Some(i) = insp_slot.borrow().as_ref() {
                        let sel = hit_id.map(TimelineSelection::Annotation);
                        i.show_selection(sel.as_ref());
                    }
                })
            },
            {
                let changed_cb = Rc::clone(&on_doc_changed);
                Rc::new(move |completed| {
                    if completed {
                        changed_cb();
                    }
                })
            },
        ));
        *stage_slot.borrow_mut() = Some(Rc::clone(&stage));

        let inspector = Rc::new(FloatingInspectorWidget::new(InspectorDeps {
            locale: Rc::clone(&catalog),
            doc: Rc::clone(&doc),
            history: Rc::clone(&history),
            settings: Rc::clone(&settings),
            vault: Rc::clone(&vault),
            latest_webcam: Rc::clone(&stage.latest_webcam),
            on_tool: Rc::clone(&on_tool),
            transcript_pane,
            on_facet_selected: Rc::new(|_facet| {}),
            on_clear_selection: {
                let insp_slot = Rc::clone(&inspector_slot);
                Rc::new(move || {
                    if let Some(i) = insp_slot.borrow().as_ref() {
                        i.show_selection(None);
                    }
                })
            },
            on_open_edit_clip: Rc::clone(&open_edit_clip),
            on_open_preferences: Rc::clone(&open_preferences),
            on_doc_changed: Rc::clone(&on_doc_changed),
            on_toggle_mute: Rc::clone(&do_toggle_mute),
        }));
        *inspector_slot.borrow_mut() = Some(Rc::clone(&inspector));

        let timeline = Rc::new(V4TimelineWidget::new(
            Rc::clone(&doc),
            Rc::clone(&timeline_sec),
            Rc::clone(&rtl_flag),
            Rc::clone(&tokens),
            TimelineCallbacks {
                on_edit: on_timeline_edit,
                on_edit_clip: Rc::clone(&open_edit_clip),
                on_tool: Rc::clone(&on_tool),
                on_seek: Rc::clone(&on_seek),
                on_scrub_state: {
                    let sc_ref = Rc::clone(&scrubbing);
                    let aud_ref = Rc::clone(&audio_worker);
                    let sec_ref = Rc::clone(&timeline_sec);
                    Rc::new(move |is_scrubbing| {
                        *sc_ref.borrow_mut() = is_scrubbing;
                        if is_scrubbing {
                            let (_, was_playing) = aud_ref.read_heard_state();
                            if was_playing {
                                aud_ref.set_playing(false, *sec_ref.borrow());
                            }
                        }
                    })
                },
                on_select: {
                    let insp_slot = Rc::clone(&inspector_slot);
                    let stg_slot = Rc::clone(&stage_slot);
                    Rc::new(move |sel| {
                        if let Some(s) = stg_slot.borrow().as_ref() {
                            let overlay_id = match &sel {
                                Some(TimelineSelection::Zoom(id))
                                | Some(TimelineSelection::Annotation(id)) => Some(id.clone()),
                                _ => None,
                            };
                            s.set_selected_overlay(overlay_id);
                        }
                        if let Some(i) = insp_slot.borrow().as_ref() {
                            i.show_selection(sel.as_ref());
                        }
                    })
                },
                on_toggle_play: Rc::clone(&do_toggle_play),
                on_toggle_mute: Rc::clone(&do_toggle_mute),
                on_split_at: Rc::clone(&do_split_at),
                on_add_trim: Rc::clone(&do_add_trim),
                on_add_zoom: Rc::clone(&do_add_zoom),
                on_add_annotation: Rc::clone(&do_add_annotation),
            },
        ));
        *timeline_slot.borrow_mut() = Some(Rc::clone(&timeline));

        let chat = Rc::new(ChatStripPanelWidget::new(
            Rc::clone(&doc),
            Rc::clone(&catalog),
            Rc::clone(&vault),
            Rc::clone(&settings),
            config_dir.clone(),
            Rc::clone(&on_doc_changed),
            Rc::clone(&open_preferences),
        ));
        *chat_slot.borrow_mut() = Some(Rc::clone(&chat));

        // Mode Stack: Edit | Media | Record
        let mode_stack = gtk4::Stack::new();
        mode_stack.set_vhomogeneous(false);
        mode_stack.set_vexpand(true);
        mode_stack.set_hexpand(true);

        // Clean v2.5.0 Empty State CTA (`P1-7`) shown whenever `doc.timeline.clips.is_empty()`
        let cat_init = catalog.borrow().clone();
        let empty_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        empty_wrap.set_hexpand(true);
        empty_wrap.set_vexpand(true);
        let empty_card = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
        empty_card.set_valign(gtk4::Align::Center);
        empty_card.set_halign(gtk4::Align::Center);
        empty_card.set_vexpand(true);
        empty_card.set_margin_start(28);
        empty_card.set_margin_end(28);

        let empty_logo = brand_logo_image(44);
        empty_logo.set_halign(gtk4::Align::Center);
        empty_card.append(&empty_logo);

        let empty_title =
            gtk4::Label::new(Some(&cat_init.t_or("editor.emptyState.title", "No project open")));
        empty_title.add_css_class("title-2");
        empty_title.set_halign(gtk4::Align::Center);
        app_locale_reg.bind_label(&empty_title, "editor.emptyState.title", "No project open");
        empty_card.append(&empty_title);

        let empty_desc = gtk4::Label::new(Some(&cat_init.t_or(
            "editor.emptyState.description",
            "Start a new project or open an existing one.",
        )));
        empty_desc.add_css_class("openscreen-muted");
        empty_desc.set_wrap(true);
        empty_desc.set_justify(gtk4::Justification::Center);
        app_locale_reg.bind_label(
            &empty_desc,
            "editor.emptyState.description",
            "Start a new project or open an existing one.",
        );
        empty_card.append(&empty_desc);

        let empty_btns = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        empty_btns.set_halign(gtk4::Align::Center);
        empty_btns.set_margin_top(6);

        let empty_rec_btn = gtk4::Button::with_label(&cat_init.t_or(
            "editor.emptyState.recordButton",
            "Record your screen",
        ));
        empty_rec_btn.add_css_class("openscreen-export-btn");
        empty_rec_btn.set_height_request(38);
        app_locale_reg.bind_button(
            &empty_rec_btn,
            "editor.emptyState.recordButton",
            "Record your screen",
        );
        {
            let hdr_slot = Rc::clone(&header_slot);
            empty_rec_btn.connect_clicked(move |_| {
                if let Some(h) = hdr_slot.borrow().as_ref() {
                    h.mode_rec_btn.set_active(true);
                }
            });
        }

        let empty_import_btn = gtk4::Button::with_label(&cat_init.t_or(
            "editor.emptyState.importVideoButton",
            "Import a video",
        ));
        empty_import_btn.add_css_class("openscreen-seg-btn");
        empty_import_btn.set_height_request(38);
        app_locale_reg.bind_button(
            &empty_import_btn,
            "editor.emptyState.importVideoButton",
            "Import a video",
        );
        {
            let imp = Rc::clone(&do_import_video);
            empty_import_btn.connect_clicked(move |_| imp());
        }

        let empty_open_btn = gtk4::Button::with_label(&cat_init.t_or(
            "editor.emptyState.loadProjectButton",
            "Open project",
        ));
        empty_open_btn.add_css_class("openscreen-seg-btn");
        empty_open_btn.set_height_request(38);
        app_locale_reg.bind_button(
            &empty_open_btn,
            "editor.emptyState.loadProjectButton",
            "Open project",
        );
        {
            let opn = Rc::clone(&do_open_project);
            empty_open_btn.connect_clicked(move |_| opn());
        }

        empty_btns.append(&empty_rec_btn);
        empty_btns.append(&empty_import_btn);
        empty_btns.append(&empty_open_btn);
        empty_card.append(&empty_btns);

        let empty_fmt = gtk4::Label::new(Some(&cat_init.t_or(
            "editor.emptyState.supportedFormats",
            "Supported: MP4, MOV, WebM, MKV, AVI, M4V, WMV",
        )));
        empty_fmt.add_css_class("caption");
        empty_fmt.add_css_class("openscreen-muted");
        empty_fmt.set_margin_top(4);
        app_locale_reg.bind_label(
            &empty_fmt,
            "editor.emptyState.supportedFormats",
            "Supported: MP4, MOV, WebM, MKV, AVI, M4V, WMV",
        );
        empty_card.append(&empty_fmt);
        empty_wrap.append(&empty_card);

        let stage_stack = gtk4::Stack::new();
        stage_stack.set_hexpand(true);
        stage_stack.set_vexpand(true);
        stage_stack.set_width_request(240);
        stage_stack.add_named(&stage.root, Some("stage"));
        stage_stack.add_named(&empty_wrap, Some("empty"));
        stage_stack.set_visible_child_name(if doc.borrow().timeline.clips.is_empty() {
            "empty"
        } else {
            "stage"
        });
        *stage_stack_slot.borrow_mut() = Some(stage_stack.clone());

        // Mode 1: Edit workspace (Chat | Stage/Empty | Inspector) + V4Timeline
        let edit_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let main_hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        main_hbox.set_vexpand(true);
        main_hbox.append(&chat.root);
        let workspace = gtk4::Paned::new(gtk4::Orientation::Horizontal);
        workspace.set_hexpand(true);
        workspace.set_start_child(Some(&stage_stack));
        workspace.set_end_child(Some(&inspector.root));
        workspace.set_shrink_start_child(false);
        workspace.set_shrink_end_child(false);
        workspace.set_resize_end_child(false);
        main_hbox.append(&workspace);
        let split = gtk4::Paned::new(gtk4::Orientation::Vertical);
        split.set_start_child(Some(&main_hbox));
        split.set_end_child(Some(&timeline.root));
        split.set_shrink_start_child(false);
        split.set_shrink_end_child(false);
        split.set_resize_end_child(false);
        split.set_position(448);
        edit_vbox.append(&split);
        mode_stack.add_named(&edit_vbox, Some("edit"));

        // Mode 2: Media workspace (localized!)
        let media_outer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        media_outer.set_vexpand(true);
        media_outer.set_hexpand(true);
        let media_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 18);
        media_vbox.set_vexpand(true);
        media_vbox.set_halign(gtk4::Align::Center);
        media_vbox.set_width_request(900);
        media_vbox.set_margin_top(28);
        media_vbox.set_margin_bottom(16);

        let search_entry = gtk4::SearchEntry::new();
        search_entry.set_placeholder_text(Some(
            &cat_init.t_or("editor.mediaStage.searchPlaceholder", "Search media..."),
        ));
        {
            let sw = search_entry.downgrade();
            app_locale_reg.bind_custom(move |c| {
                if let Some(e) = sw.upgrade() {
                    e.set_placeholder_text(Some(
                        &c.t_or("editor.mediaStage.searchPlaceholder", "Search media..."),
                    ));
                }
            });
        }
        search_entry.set_height_request(40);
        media_vbox.append(&search_entry);

        let media_flow = gtk4::FlowBox::new();
        media_flow.set_selection_mode(gtk4::SelectionMode::None);
        media_flow.set_row_spacing(14);
        media_flow.set_column_spacing(14);
        media_flow.set_max_children_per_line(3);
        media_flow.set_valign(gtk4::Align::Start);
        let query = Rc::new(RefCell::new(String::new()));
        let query_ref = Rc::clone(&query);
        let doc_ref = Rc::clone(&doc);
        media_flow.set_filter_func(move |child| {
            doc_ref
                .borrow()
                .assets
                .get(child.index() as usize)
                .is_some_and(|asset| {
                    asset
                        .label
                        .to_lowercase()
                        .contains(query_ref.borrow().as_str())
                })
        });
        let grid = media_flow.clone();
        search_entry.connect_search_changed(move |entry| {
            *query.borrow_mut() = entry.text().trim().to_lowercase();
            grid.invalidate_filter();
        });
        *media_grid_slot.borrow_mut() = Some(media_flow.clone());
        rebuild_media_grid();
        let media_scroll = gtk4::ScrolledWindow::new();
        media_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        media_scroll.set_vexpand(true);
        media_scroll.set_child(Some(&media_flow));
        media_vbox.append(&media_scroll);

        let drag_hint = gtk4::Label::new(Some(&format!(
            "↓ {}",
            cat_init.t_or(
                "editor.mediaStage.dragHint",
                "Drag a clip onto the timeline below to add it"
            )
        )));
        drag_hint.add_css_class("caption");
        drag_hint.add_css_class("openscreen-muted");
        drag_hint.set_halign(gtk4::Align::Center);
        {
            let dw = drag_hint.downgrade();
            app_locale_reg.bind_custom(move |c| {
                if let Some(l) = dw.upgrade() {
                    l.set_text(&format!(
                        "↓ {}",
                        c.t_or(
                            "editor.mediaStage.dragHint",
                            "Drag a clip onto the timeline below to add it"
                        )
                    ));
                }
            });
        }
        media_vbox.append(&drag_hint);

        let import_btn = gtk4::Button::with_label(&format!(
            "+  {}",
            cat_init.t_or("editor.mediaStage.importMedia", "Import media")
        ));
        import_btn.add_css_class("openscreen-dashed-btn");
        {
            let bw = import_btn.downgrade();
            app_locale_reg.bind_custom(move |c| {
                if let Some(b) = bw.upgrade() {
                    b.set_label(&format!(
                        "+  {}",
                        c.t_or("editor.mediaStage.importMedia", "Import media")
                    ));
                }
            });
        }
        {
            let imp = Rc::clone(&do_import_video);
            import_btn.connect_clicked(move |_| imp());
        }
        media_vbox.append(&import_btn);
        media_outer.append(&media_vbox);

        // Bottom 188px "Arrange clips" timeline strip
        let arrange_strip = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        arrange_strip.add_css_class("openscreen-timeline");
        arrange_strip.set_height_request(188);
        arrange_strip.set_vexpand(false);
        arrange_strip.set_valign(gtk4::Align::End);
        let arr_title = gtk4::Label::new(Some(if cat_init.locale.starts_with("fr") {
            "Organiser les clips"
        } else {
            "Arrange clips"
        }));
        arr_title.add_css_class("heading");
        arr_title.set_margin_top(12);
        {
            let aw = arr_title.downgrade();
            app_locale_reg.bind_custom(move |c| {
                if let Some(l) = aw.upgrade() {
                    l.set_text(if c.locale.starts_with("fr") {
                        "Organiser les clips"
                    } else {
                        "Arrange clips"
                    });
                }
            });
        }
        let arr_sub = gtk4::Label::new(Some(if cat_init.locale.starts_with("fr") {
            "Glissez les clips ci-dessous pour réordonner ou déposez-en de nouveaux"
        } else {
            "Drag clips below to reorder or drop new ones in"
        }));
        arr_sub.add_css_class("caption");
        arr_sub.add_css_class("openscreen-muted");
        arr_sub.set_margin_bottom(6);
        {
            let sw = arr_sub.downgrade();
            app_locale_reg.bind_custom(move |c| {
                if let Some(l) = sw.upgrade() {
                    l.set_text(if c.locale.starts_with("fr") {
                        "Glissez les clips ci-dessous pour réordonner ou déposez-en de nouveaux"
                    } else {
                        "Drag clips below to reorder or drop new ones in"
                    });
                }
            });
        }
        arrange_strip.append(&arr_title);
        arrange_strip.append(&arr_sub);

        arrange_canvas.set_hexpand(true);
        arrange_canvas.set_vexpand(false);
        arrange_canvas.set_content_height(136);
        {
            let doc_ref = Rc::clone(&doc);
            arrange_canvas.set_draw_func(move |_area, cr, w, h| {
                let wf = w as f64;
                let hf = h as f64;
                cr.set_source_rgb(0.062, 0.074, 0.102);
                cr.rectangle(0.0, 0.0, wf, hf);
                let _ = cr.fill();

                let d = doc_ref.borrow();
                let dur = timeline_span_duration_sec(&d).max(1.0);
                let margin = media::MARGIN;
                let usable = media::usable_width(wf);
                let ticks = (dur.round() as usize).clamp(4, 24);
                cr.set_line_width(1.0);
                cr.set_font_size(10.5);
                for i in 0..=ticks {
                    let frac = i as f64 / ticks as f64;
                    let tx = margin + frac * usable;
                    cr.set_source_rgba(0.55, 0.60, 0.68, 0.45);
                    cr.move_to(tx, 8.0);
                    cr.line_to(tx, 16.0);
                    let _ = cr.stroke();
                    cr.set_source_rgba(0.55, 0.60, 0.68, 0.80);
                    let sec = (frac * dur).round() as u64;
                    let lx = if i == 0 {
                        6.0
                    } else if i == ticks {
                        wf - 30.0
                    } else {
                        tx - 12.0
                    };
                    cr.move_to(lx, 30.0);
                    let _ = cr.show_text(&format!("{}:{:02}", sec / 60, sec % 60));
                }

                for c in &d.timeline.clips {
                    let x0 = margin + (c.timeline_start_sec / dur).clamp(0.0, 1.0) * usable + 3.0;
                    let x1 = margin + (c.timeline_end_sec / dur).clamp(0.0, 1.0) * usable - 3.0;
                    let cw = (x1 - x0).max(20.0);
                    let cy = media::TOP;
                    let ch = media::HEIGHT;
                    let deg = std::f64::consts::PI / 180.0;
                    let r = 10.0;
                    cr.new_sub_path();
                    cr.arc(x0 + cw - r, cy + r, r, -90.0 * deg, 0.0);
                    cr.arc(x0 + cw - r, cy + ch - r, r, 0.0, 90.0 * deg);
                    cr.arc(x0 + r, cy + ch - r, r, 90.0 * deg, 180.0 * deg);
                    cr.arc(x0 + r, cy + r, r, 180.0 * deg, 270.0 * deg);
                    cr.close_path();
                    let g = gtk4::cairo::LinearGradient::new(x0, cy, x0, cy + ch);
                    g.add_color_stop_rgb(0.0, 0.36, 0.84, 0.60);
                    g.add_color_stop_rgb(1.0, 0.16, 0.69, 0.48);
                    let _ = cr.set_source(&g);
                    let _ = cr.fill();

                    cr.set_source_rgba(0.07, 0.10, 0.14, 0.82);
                    cr.arc(x0 + 24.0, cy + 24.0, 13.0, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                    cr.set_source_rgba(0.04, 0.07, 0.10, 0.92);
                    cr.set_font_size(12.0);
                    let cdur = (c.timeline_end_sec - c.timeline_start_sec).max(0.0);
                    cr.move_to(x0 + 44.0, cy + 28.0);
                    let _ = cr.show_text(&format!("0:{cdur:04.1}"));
                }
            });
        }
        media::bind_strip(
            &arrange_canvas,
            &window,
            Rc::clone(&doc),
            Rc::clone(&history),
            Rc::clone(&on_doc_changed),
        );
        arrange_strip.append(&arrange_canvas);
        media_outer.append(&arrange_strip);
        mode_stack.add_named(&media_outer, Some("media"));

        // Mode 3: Record workspace — fully dynamically localized via `app_locale_reg` (`P1-5`)!
        // On Linux, always communicates that the system portal/picker asks what to share.
        let source_hint_init = cat_init.t_or(
            "editor.rec.systemPicker",
            "Your system will ask what to share",
        );

        let rec_root = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
        rec_root.set_margin_top(22);
        rec_root.set_margin_bottom(22);
        rec_root.set_margin_start(32);
        rec_root.set_margin_end(24);
        let rec_hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 24);
        rec_hbox.set_vexpand(true);

        // Left preview card
        let rec_preview_overlay = gtk4::Overlay::new();
        rec_preview_overlay.set_hexpand(true);
        rec_preview_overlay.set_vexpand(true);
        let rec_preview_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        rec_preview_card.add_css_class("openscreen-panel");
        rec_preview_card.set_vexpand(true);
        rec_preview_card.set_hexpand(true);

        let rec_center_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        rec_center_box.set_valign(gtk4::Align::Center);
        rec_center_box.set_halign(gtk4::Align::Center);
        rec_center_box.set_vexpand(true);
        rec_center_box.append(&lucide_image(
            VectorIcon::MonitorSmartphone,
            26,
            "#8b95a3",
            "video-display-symbolic",
        ));
        let rec_hint_title = gtk4::Label::new(Some(&source_hint_init));
        rec_hint_title.add_css_class("heading");
        app_locale_reg.bind_label(
            &rec_hint_title,
            "editor.rec.systemPicker",
            "Your system will ask what to share",
        );
        let rec_hint_sub = gtk4::Label::new(Some(&cat_init.t_or(
            "editor.rec.startRecordingHint",
            "Opens the recording widget and closes this editor window.",
        )));
        rec_hint_sub.set_wrap(true);
        rec_hint_sub.set_max_width_chars(44);
        rec_hint_sub.set_justify(gtk4::Justification::Center);
        rec_hint_sub.add_css_class("caption");
        rec_hint_sub.add_css_class("openscreen-muted");
        app_locale_reg.bind_label(
            &rec_hint_sub,
            "editor.rec.startRecordingHint",
            "Opens the recording widget and closes this editor window.",
        );
        rec_center_box.append(&rec_hint_title);
        rec_center_box.append(&rec_hint_sub);
        rec_preview_card.append(&rec_center_box);

        let rec_badge = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        rec_badge.add_css_class("openscreen-rec-badge");
        rec_badge.set_halign(gtk4::Align::Start);
        rec_badge.set_valign(gtk4::Align::Start);
        rec_badge.set_margin_top(16);
        rec_badge.set_margin_start(16);
        rec_badge.append(&lucide_image(
            VectorIcon::RecordDot,
            10,
            "#f87171",
            "media-record-symbolic",
        ));
        let rec_badge_lbl = gtk4::Label::new(Some(&source_hint_init));
        app_locale_reg.bind_label(
            &rec_badge_lbl,
            "editor.rec.systemPicker",
            "Your system will ask what to share",
        );
        rec_badge.append(&rec_badge_lbl);

        let rec_card_overlay = gtk4::Overlay::new();
        rec_card_overlay.set_child(Some(&rec_preview_card));
        rec_card_overlay.add_overlay(&rec_badge);
        let rec_aspect = gtk4::AspectFrame::new(0.5, 0.5, 16. / 9., false);
        rec_aspect.set_child(Some(&rec_card_overlay));
        rec_preview_overlay.set_child(Some(&rec_aspect));

        // Right 332px settings panel
        let rec_side = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        rec_side.add_css_class("openscreen-panel");
        rec_side.set_width_request(332);
        rec_side.set_hexpand(false);
        rec_side.set_valign(gtk4::Align::Fill);

        let rec_side_inner = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        rec_side_inner.set_margin_top(16);
        rec_side_inner.set_margin_bottom(16);
        rec_side_inner.set_margin_start(16);
        rec_side_inner.set_margin_end(16);

        let add_rec_row = |parent: &gtk4::Box,
                           icon: VectorIcon,
                           key: &'static str,
                           fallback: &'static str,
                           right: &gtk4::Widget| {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
            row.set_height_request(44);
            row.append(&lucide_image(icon, 16, "#8b95a3", "emblem-system-symbolic"));
            let lbl = gtk4::Label::new(Some(&cat_init.t_or(key, fallback)));
            lbl.add_css_class("heading");
            lbl.set_wrap(true);
            lbl.set_max_width_chars(24);
            lbl.set_hexpand(true);
            lbl.set_xalign(0.0);
            app_locale_reg.bind_label(&lbl, key, fallback);
            row.append(&lbl);
            row.append(right);
            parent.append(&row);
            parent.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        };

        let source = gtk4::Label::new(Some(&source_hint_init));
        source.set_wrap(true);
        source.set_width_chars(14);
        source.set_max_width_chars(22);
        app_locale_reg.bind_label(
            &source,
            "editor.rec.systemPicker",
            "Your system will ask what to share",
        );
        add_rec_row(
            &rec_side_inner,
            VectorIcon::MonitorSmartphone,
            "editor.rec.source",
            "Source",
            source.upcast_ref(),
        );

        let make_on_off = |initial_on: bool| {
            let b = gtk4::ToggleButton::with_label(&if initial_on {
                cat_init.t_or("editor.rec.on", "On")
            } else {
                cat_init.t_or("editor.rec.off", "Off")
            });
            b.add_css_class("openscreen-rec-toggle");
            b.set_active(initial_on);
            b.set_valign(gtk4::Align::Center);
            {
                let cat_c = Rc::clone(&catalog);
                b.connect_toggled(move |btn| {
                    let c = cat_c.borrow();
                    btn.set_label(&if btn.is_active() {
                        c.t_or("editor.rec.on", "On")
                    } else {
                        c.t_or("editor.rec.off", "Off")
                    });
                });
            }
            {
                let bw = b.downgrade();
                app_locale_reg.bind_custom(move |c| {
                    if let Some(btn) = bw.upgrade() {
                        btn.set_label(&if btn.is_active() {
                            c.t_or("editor.rec.on", "On")
                        } else {
                            c.t_or("editor.rec.off", "Off")
                        });
                    }
                });
            }
            b
        };

        let system_audio = make_on_off(false);
        let microphone = make_on_off(false);
        let camera = make_on_off(false);
        let editable_cursor = make_on_off(true);
        let auto_zoom = make_on_off(true);
        if crate::webcam::enumerate_v4l2_devices().is_empty() {
            camera.set_sensitive(false);
            camera.set_tooltip_text(Some(
                &cat_init.t_or("editor.rec.noCameraFound", "No camera found"),
            ));
            app_locale_reg.bind_tooltip(&camera, "editor.rec.noCameraFound", "No camera found");
        }
        for (icon, key, fallback, toggle) in [
            (
                VectorIcon::VolumeX,
                "editor.rec.systemAudio",
                "System audio",
                &system_audio,
            ),
            (
                VectorIcon::MicOff,
                "editor.rec.microphone",
                "Microphone",
                &microphone,
            ),
            (
                VectorIcon::CameraOff,
                "editor.rec.camera",
                "Camera",
                &camera,
            ),
            (
                VectorIcon::MousePointer2,
                "editor.rec.editableCursor",
                "Editable cursor",
                &editable_cursor,
            ),
            (
                VectorIcon::ZoomIn,
                "editor.rec.autoZoom",
                "Auto-zoom after recording",
                &auto_zoom,
            ),
        ] {
            add_rec_row(&rec_side_inner, icon, key, fallback, toggle.upcast_ref());
        }

        let folder_name = default_recordings_dir(&config_dir)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "recordings".to_string());
        let folder = gtk4::Label::new(Some(&folder_name));
        folder.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        folder.set_max_width_chars(16);
        folder.set_tooltip_text(Some(
            &default_recordings_dir(&config_dir).display().to_string(),
        ));
        add_rec_row(
            &rec_side_inner,
            VectorIcon::FolderOpen,
            "editor.rec.recordingsFolder",
            "Recordings folder",
            folder.upcast_ref(),
        );

        let add_to_proj_sw = make_on_off(true);
        let add_to_proj_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        add_to_proj_row.set_height_request(40);
        add_to_proj_row.append(&lucide_image(
            VectorIcon::Plus,
            16,
            "#8b95a3",
            "list-add-symbolic",
        ));
        let add_to_proj_lbl = gtk4::Label::new(Some(if cat_init.locale.starts_with("fr") {
            "Ajouter au projet actuel"
        } else {
            "Add to current project"
        }));
        add_to_proj_lbl.set_wrap(true);
        add_to_proj_lbl.add_css_class("heading");
        add_to_proj_lbl.set_hexpand(true);
        add_to_proj_lbl.set_xalign(0.0);
        {
            let lw = add_to_proj_lbl.downgrade();
            app_locale_reg.bind_custom(move |c| {
                if let Some(l) = lw.upgrade() {
                    l.set_text(if c.locale.starts_with("fr") {
                        "Ajouter au projet actuel"
                    } else {
                        "Add to current project"
                    });
                }
            });
        }
        add_to_proj_row.append(&add_to_proj_lbl);
        add_to_proj_row.append(&add_to_proj_sw);
        rec_side_inner.append(&add_to_proj_row);
        let options_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&rec_side_inner)
            .build();
        rec_side.append(&options_scroll);

        rec_hbox.append(&rec_preview_overlay);
        rec_hbox.append(&rec_side);
        rec_root.append(&rec_hbox);

        let rec_footer_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        rec_footer_wrap.set_halign(gtk4::Align::Center);
        let rec_footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        rec_footer.set_halign(gtk4::Align::Center);
        let rec_cancel_btn =
            gtk4::Button::with_label(&cat_init.t_or("editor.rec.cancel", "Cancel"));
        rec_cancel_btn.add_css_class("openscreen-seg-btn");
        rec_cancel_btn.set_height_request(40);
        app_locale_reg.bind_button(&rec_cancel_btn, "editor.rec.cancel", "Cancel");

        let rec_start_btn = gtk4::Button::with_label(&format!(
            "●  {}",
            cat_init.t_or("editor.rec.startRecording", "Start recording")
        ));
        rec_start_btn.add_css_class("openscreen-export-btn");
        rec_start_btn.set_height_request(40);
        {
            let bw = rec_start_btn.downgrade();
            app_locale_reg.bind_custom(move |c| {
                if let Some(b) = bw.upgrade() {
                    b.set_label(&format!(
                        "●  {}",
                        c.t_or("editor.rec.startRecording", "Start recording")
                    ));
                }
            });
        }
        {
            let hdr_slot = Rc::clone(&header_slot);
            rec_cancel_btn.connect_clicked(move |_| {
                if let Some(h) = hdr_slot.borrow().as_ref() {
                    h.mode_edit_btn.set_active(true);
                }
            });
        }
        {
            let launch_cb = Rc::clone(&on_launch_hud);
            let sw_ref = add_to_proj_sw.clone();
            let win_ref = window.clone();
            rec_start_btn.connect_clicked(move |_| {
                win_ref.set_visible(false);
                launch_cb(RecordOptions {
                    append: sw_ref.is_active(),
                    system_audio: system_audio.is_active(),
                    microphone: microphone.is_active(),
                    camera: camera.is_active(),
                    editable_cursor: editable_cursor.is_active(),
                    auto_zoom: auto_zoom.is_active(),
                });
            });
        }
        rec_footer.append(&rec_cancel_btn);
        rec_footer.append(&rec_start_btn);
        rec_footer_wrap.append(&rec_footer);
        rec_root.append(&rec_footer_wrap);
        mode_stack.add_named(&rec_root, Some("rec"));
        mode_stack.set_visible_child_name("edit");

        let make_diag_snapshot = {
            let doc_ref = Rc::clone(&doc);
            let path_ref = Rc::clone(&opened_project_path);
            let cfg_dir = config_dir.clone();
            let mcp_ref = Rc::clone(&mcp_runtime);
            let s_ref = Rc::clone(&settings);
            Rc::new(move || {
                let d = doc_ref.borrow();
                let m = mcp_ref.borrow().status().clone();
                let s = s_ref.borrow();
                DiagnosticsSnapshot {
                    app_version: env!("CARGO_PKG_VERSION").to_string(),
                    onnx_ready: onnx_segmentation_ready(),
                    capture_helper_found: discover_pipewire_helper()
                        .map(|p| p.display().to_string()),
                    ffmpeg_found: resolve_ffmpeg_executable().map(|p| p.display().to_string()),
                    mcp_running: m.running,
                    mcp_port: m.port,
                    mcp_token_present: !m.token.is_empty(),
                    recordings_dir: default_recordings_dir(&cfg_dir).display().to_string(),
                    settings_dir: cfg_dir.display().to_string(),
                    llm_provider: s.llm_config.provider.clone(),
                    model_id: s.llm_config.model.clone(),
                    allow_agent_edits: s.llm_config.allow_agent_edits.unwrap_or(true),
                    tts_provider_idx: 5,
                    tts_voice: s.tts_audio_config.tts_voice.clone(),
                    stt_language: s.tts_audio_config.stt_language.clone(),
                    rec_countdown_sec: s.rec_countdown_sec,
                    project_title: d.project.title.clone(),
                    project_path: path_ref.borrow().as_ref().map(|p| p.display().to_string()),
                    clips: d.timeline.clips.len(),
                    assets: d.assets.len(),
                    zoom_ranges: d.zoom_ranges.len(),
                    annotations: d.annotations.len(),
                    audio_tracks: d.audio_tracks.len(),
                    wallpaper: d
                        .legacy_editor
                        .as_ref()
                        .and_then(|v| v.get("wallpaper"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    captions_enabled: openscreen_core::captions::read_caption_settings(&d).enabled,
                }
            })
        };

        let title_str = doc.borrow().project.title.clone();
        let header = Rc::new(HeaderBarWidget::new(
            &title_str,
            theme_mode,
            &catalog.borrow(),
            config_dir.clone(),
            HeaderBarCallbacks {
                on_mode_change: {
                    let ms = mode_stack.clone();
                    Rc::new(move |mode| {
                        ms.set_visible_child_name(match mode {
                            EditorMode::Media => "media",
                            EditorMode::Edit => "edit",
                            EditorMode::Rec => "rec",
                        });
                    })
                },
                on_theme_toggle: {
                    let tok_ref = Rc::clone(&tokens);
                    let css_ref = css_provider.clone();
                    let stg_ref = Rc::clone(&stage);
                    let tl_ref = Rc::clone(&timeline);
                    let aud_ref = Rc::clone(&audio_worker);
                    Rc::new(move |mode| {
                        let next = ThemeTokens::for_mode(mode);
                        *tok_ref.borrow_mut() = next;
                        css_ref.load_from_string(&next.to_gtk_css());
                        tl_ref.set_play_button_icon(
                            aud_ref.read_heard_state().1,
                            mode == ThemeMode::Dark,
                        );
                        stg_ref.overlay_canvas.queue_draw();
                        tl_ref.drawing_area.queue_draw();
                    })
                },
                on_locale_change: {
                    let cat_ref = Rc::clone(&catalog);
                    let rtl_ref = Rc::clone(&rtl_flag);
                    let hdr_slot = Rc::clone(&header_slot);
                    let ch_slot = Rc::clone(&chat_slot);
                    let dirty_ref = Rc::clone(&dirty_flag);
                    let tl_slot = Rc::clone(&timeline_slot);
                    let insp_slot = Rc::clone(&inspector_slot);
                    let reg_ref = Rc::clone(&app_locale_reg);
                    Rc::new(move |code| {
                        let next = LocaleCatalog::load_default(&code);
                        *rtl_ref.borrow_mut() = next.rtl;
                        *cat_ref.borrow_mut() = next.clone();
                        reg_ref.apply(&next);
                        if let Some(i) = insp_slot.borrow().as_ref() {
                            i.apply_locale(&next);
                        }
                        if let Some(h) = hdr_slot.borrow().as_ref() {
                            h.apply_locale(&next, *dirty_ref.borrow());
                        }
                        if let Some(c) = ch_slot.borrow().as_ref() {
                            c.refresh(&next);
                        }
                        if let Some(t) = tl_slot.borrow().as_ref() {
                            t.drawing_area.queue_draw();
                        }
                    })
                },
                on_toggle_chat: {
                    let ch_slot = Rc::clone(&chat_slot);
                    Rc::new(move |open| {
                        if let Some(c) = ch_slot.borrow().as_ref() {
                            c.root.set_visible(open);
                        }
                    })
                },
                on_rename_project: {
                    let doc_ref = Rc::clone(&doc);
                    let hist_ref = Rc::clone(&history);
                    let ch = Rc::clone(&on_doc_changed);
                    Rc::new(move |new_title: String| {
                        let renamed = {
                            let mut h = hist_ref.borrow_mut();
                            let mut d = doc_ref.borrow_mut();
                            rename_project_with_history(&mut h, &mut d, &new_title)
                        };
                        if renamed {
                            ch();
                        }
                    })
                },
                on_new_project: {
                    let doc_ref = Rc::clone(&doc);
                    let path_ref = Rc::clone(&opened_project_path);
                    let hist_ref = Rc::clone(&history);
                    let sec_ref = Rc::clone(&timeline_sec);
                    let aud_ref = Rc::clone(&audio_worker);
                    let vid_ref = Rc::clone(&video_worker);
                    let stg_slot = Rc::clone(&stage_slot);
                    let insp_slot = Rc::clone(&inspector_slot);
                    let hdr_slot = Rc::clone(&header_slot);
                    let dirty_ref = Rc::clone(&dirty_flag);
                    let cat_ref = Rc::clone(&catalog);
                    let ch = Rc::clone(&on_doc_changed);
                    Rc::new(move || {
                        aud_ref.set_playing(false, 0.0);
                        *sec_ref.borrow_mut() = 0.0;
                        *path_ref.borrow_mut() = None;
                        *hist_ref.borrow_mut() = CommandHistory::new(50);
                        vid_ref.clear();
                        if let Some(s) = stg_slot.borrow().as_ref() {
                            s.clear_frames();
                        }
                        if let Some(i) = insp_slot.borrow().as_ref() {
                            i.show_selection(None);
                        }
                        let untitled = cat_ref
                            .borrow()
                            .t_or("editor.newProjectDialog.defaultTitle", "Untitled Project");
                        *doc_ref.borrow_mut() = create_empty_document(
                            next_unique_id("proj"),
                            untitled,
                            now_iso8601(),
                        );
                        ch();
                        *dirty_ref.borrow_mut() = false;
                        if let Some(h) = hdr_slot.borrow().as_ref() {
                            h.apply_locale(&cat_ref.borrow(), false);
                        }
                    })
                },
                on_open_project: Rc::clone(&do_open_project),
                on_open_recordings: {
                    let win_ref = window.clone();
                    let cfg_dir = config_dir.clone();
                    let doc_ref = Rc::clone(&doc);
                    let path_ref = Rc::clone(&opened_project_path);
                    let hist_ref = Rc::clone(&history);
                    let sec_ref = Rc::clone(&timeline_sec);
                    let cat_ref = Rc::clone(&catalog);
                    let ch = Rc::clone(&on_doc_changed);
                    let diag_fn = Rc::clone(&make_diag_snapshot);
                    Rc::new(move || {
                        let d_ref = Rc::clone(&doc_ref);
                        let p_ref = Rc::clone(&path_ref);
                        let h_ref = Rc::clone(&hist_ref);
                        let s_ref = Rc::clone(&sec_ref);
                        let ch_cb = Rc::clone(&ch);
                        let dlg = build_recordings_manager_dialog(
                            cfg_dir.clone(),
                            Rc::new(move |path| {
                                if path.extension().and_then(|e| e.to_str()) == Some("openscreen") {
                                    if let Ok(raw) = std::fs::read_to_string(&path) {
                                        if let Ok(mut parsed) = parse_document_file(&raw) {
                                            openscreen_app::media_probe::prepare_document(
                                                &mut parsed,
                                            );
                                            *s_ref.borrow_mut() = 0.0;
                                            *h_ref.borrow_mut() = CommandHistory::new(50);
                                            *p_ref.borrow_mut() = Some(path);
                                            *d_ref.borrow_mut() = parsed;
                                            ch_cb();
                                            return;
                                        }
                                    }
                                }
                                let meta = probe_video_metadata(&path);
                                let rec = FinishedRecording {
                                    screen_path: path,
                                    webcam_path: None,
                                    cursor_sidecar_path: None,
                                    duration_sec: meta.map(|m| m.duration_sec).unwrap_or(5.0).max(0.5),
                                    width: meta.map(|m| m.width).unwrap_or(1920),
                                    height: meta.map(|m| m.height).unwrap_or(1080),
                                    fps: meta.map(|m| m.fps).unwrap_or(30.0),
                                    source_label: "Recording".to_string(),
                                    auto_zoom: false,
                                };
                                append_recording_to_document(&mut d_ref.borrow_mut(), &rec);
                                ch_cb();
                            }),
                            diag_fn(),
                            &cat_ref.borrow(),
                        );
                        dlg.present(Some(&win_ref));
                    })
                },
                on_save: Rc::clone(&do_save),
                on_save_diagnostics: {
                    let cfg_dir = config_dir.clone();
                    let diag_fn = Rc::clone(&make_diag_snapshot);
                    Rc::new(move || {
                        let bytes = build_diagnostics_zip_from_snapshot(&diag_fn());
                        let _ = std::fs::create_dir_all(&cfg_dir);
                        let _ = std::fs::write(
                            cfg_dir.join("openscreen-linux-diagnostics.zip"),
                            bytes,
                        );
                    })
                },
                on_undo: Rc::clone(&do_undo),
                on_redo: Rc::clone(&do_redo),
                on_export: {
                    let doc_ref = Rc::clone(&doc);
                    let exp_ref = Rc::clone(&export_state);
                    let cat_ref = Rc::clone(&catalog);
                    let ad_ref = Rc::clone(&active_dialog);
                    let parent = window.clone();
                    Rc::new(move || {
                        if doc_ref.borrow().timeline.clips.is_empty() {
                            return;
                        }
                        if let Some(prev) = ad_ref.borrow_mut().take() {
                            prev.close();
                        }
                        let dlg = build_export_dialog(
                            Rc::clone(&doc_ref),
                            Rc::clone(&exp_ref),
                            &cat_ref.borrow(),
                        );
                        dlg.present(Some(&parent));
                        *ad_ref.borrow_mut() = Some(dlg);
                    })
                },
                on_open_preferences: Rc::clone(&open_preferences),
                on_open_shortcuts: {
                    let win_ref = window.clone();
                    let sc_ref = Rc::clone(&shortcuts);
                    let dir_ref = config_dir.clone();
                    let cat_ref = Rc::clone(&catalog);
                    let ad_ref = Rc::clone(&active_dialog);
                    Rc::new(move || {
                        if let Some(prev) = ad_ref.borrow_mut().take() {
                            prev.close();
                        }
                        let dlg = build_shortcuts_dialog(
                            Rc::clone(&sc_ref),
                            dir_ref.clone(),
                            &cat_ref.borrow(),
                        );
                        dlg.present(Some(&win_ref));
                        *ad_ref.borrow_mut() = Some(dlg);
                    })
                },
                on_apply_preset: {
                    let doc_ref = Rc::clone(&doc);
                    let hist_ref = Rc::clone(&history);
                    let ch = Rc::clone(&on_doc_changed);
                    Rc::new(move |style| {
                        {
                            let before = doc_ref.borrow().clone();
                            apply_style_preset_to_doc(&mut doc_ref.borrow_mut(), &style);
                            hist_ref.borrow_mut().push_snapshot("Apply preset", before);
                        }
                        ch();
                    })
                },
                get_current_style: {
                    let doc_ref = Rc::clone(&doc);
                    Rc::new(move || extract_style_preset_from_doc(&doc_ref.borrow()))
                },
            },
        ));
        header
            .export_btn
            .set_sensitive(!doc.borrow().timeline.clips.is_empty());
        *header_slot.borrow_mut() = Some(Rc::clone(&header));

        let root_overlay = gtk4::Overlay::new();
        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header.bar);
        toolbar_view.set_content(Some(&mode_stack));
        root_overlay.set_child(Some(&toolbar_view));

        let wordmark_overlay_card = build_wordmark_overlay_card();
        root_overlay.add_overlay(&wordmark_overlay_card);

        let presets_overlay_card = build_presets_overlay_card();
        root_overlay.add_overlay(&presets_overlay_card);
        root_overlay.add_overlay(&modal_scrim);

        window.set_content(Some(&root_overlay));

        // Keyboard shortcuts dispatcher (`ShortcutMap` + Fixed Ctrl+Z/Ctrl+Shift+Z/Ctrl+S)
        // Guarded so typing inside inline title rename, search, or text entries is NEVER hijacked!
        let key_ctrl = gtk4::EventControllerKey::new();
        {
            let win_ref = window.clone();
            let undo_cb = Rc::clone(&do_undo);
            let redo_cb = Rc::clone(&do_redo);
            let save_cb = Rc::clone(&do_save);
            let play_cb = Rc::clone(&do_toggle_play);
            let zoom_cb = Rc::clone(&do_add_zoom);
            let trim_cb = Rc::clone(&do_add_trim);
            let ann_cb = Rc::clone(&do_add_annotation);
            let sec_ref = Rc::clone(&timeline_sec);
            let sc_ref = Rc::clone(&shortcuts);
            key_ctrl.connect_key_pressed(move |_ctrl, keyval, _keycode, state| {
                let ctrl_down = state.contains(gdk::ModifierType::CONTROL_MASK);
                let shift_down = state.contains(gdk::ModifierType::SHIFT_MASK);
                let alt_down = state.contains(gdk::ModifierType::ALT_MASK);
                if ctrl_down && (keyval == gdk::Key::s || keyval == gdk::Key::S) {
                    save_cb();
                    return gtk4::glib::Propagation::Stop;
                }
                // Let text inputs own normal typing, Space, Backspace, and their own Ctrl+Z
                if is_text_input_focused(&win_ref) {
                    return gtk4::glib::Propagation::Proceed;
                }
                if ctrl_down && (keyval == gdk::Key::z || keyval == gdk::Key::Z) {
                    if shift_down {
                        redo_cb();
                    } else {
                        undo_cb();
                    }
                    return gtk4::glib::Propagation::Stop;
                }
                if let Some(kc) = gdk_key_to_keycode(keyval) {
                    if let Some(action) =
                        sc_ref
                            .borrow()
                            .match_key_code(kc, ctrl_down, shift_down, alt_down)
                    {
                        let t = *sec_ref.borrow();
                        match action {
                            ShortcutActionId::PlayPause => play_cb(),
                            ShortcutActionId::AddZoom => zoom_cb(t),
                            ShortcutActionId::AddAudio => on_tool(Tool::Audio, t),
                            ShortcutActionId::AddSpeed => on_tool(Tool::Speed, t),
                            ShortcutActionId::ChangeLayout => on_tool(Tool::Layout, t),
                            ShortcutActionId::AddTrim => trim_cb(t),
                            ShortcutActionId::AddAnnotation => ann_cb(t),
                            _ => return gtk4::glib::Propagation::Proceed,
                        }
                        return gtk4::glib::Propagation::Stop;
                    }
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        window.add_controller(key_ctrl);

        // High-refresh (~70 Hz) frame pump
        {
            let aud_ref = Rc::clone(&audio_worker);
            let vid_ref = Rc::clone(&video_worker);
            let doc_ref = Rc::clone(&doc);
            let stg_ref = Rc::clone(&stage);
            let tl_ref = Rc::clone(&timeline);
            let insp_ref = Rc::clone(&inspector);
            let sec_ref = Rc::clone(&timeline_sec);
            let scrub_ref = Rc::clone(&scrubbing);
            let scrub_ts = Rc::clone(&last_scrub_input);
            let perf_ref = perf.clone();
            let last_playing = Rc::new(RefCell::new(false));
            let win_weak = window.downgrade();

            gtk4::glib::timeout_add_local(std::time::Duration::from_millis(10), move || {
                if win_weak.upgrade().is_none() {
                    return gtk4::glib::ControlFlow::Break;
                }
                let tick_start = Instant::now();
                let is_scrubbing = *scrub_ref.borrow();
                let (heard_sec, playing) = aud_ref.read_heard_state();
                let cur_sec = if playing && !is_scrubbing {
                    *sec_ref.borrow_mut() = heard_sec;
                    heard_sec
                } else {
                    *sec_ref.borrow()
                };

                {
                    let mut prev_p = last_playing.borrow_mut();
                    if *prev_p != playing {
                        *prev_p = playing;
                        tl_ref.refresh(cur_sec, playing);
                    }
                }

                if playing || is_scrubbing {
                    vid_ref.request_timeline_time(&doc_ref.borrow(), cur_sec, is_scrubbing);
                    stg_ref.set_timeline_sec(cur_sec);
                    insp_ref.transcript_pane.follow_playback(cur_sec);
                    tl_ref.refresh_playhead_fast(cur_sec);
                }

                let (frame, cam, cur) = vid_ref.latest_snapshot();
                let frame_updated = stg_ref.update_decoded_frames(frame, cam, cur);
                if frame_updated {
                    insp_ref.queue_webcam_crop_redraw();
                }

                if playing || frame_updated {
                    let frame_ms = tick_start.elapsed().as_secs_f64() * 1000.0;
                    let m2p = scrub_ts
                        .borrow_mut()
                        .take()
                        .map(|t0| t0.elapsed().as_secs_f64() * 1000.0);
                    perf_ref.record_ui_frame(frame_ms, playing, is_scrubbing, cur_sec, m2p);
                }

                gtk4::glib::ControlFlow::Continue
            });
        }

        // Flush `OPENSCREEN_PERF_LOG` cleanly when window closes
        {
            let perf_close = perf.clone();
            window.connect_close_request(move |_| {
                perf_close.flush_now();
                gtk4::glib::Propagation::Proceed
            });
        }

        Rc::new(Self {
            window,
            doc,
            history,
            opened_project_path,
            catalog,
            tokens,
            header,
            stage,
            timeline,
            inspector,
            chat,
            mode_stack,
            shortcuts,
            settings,
            mcp_runtime,
            audio_worker,
            video_worker,
            perf,
            scrubbing,
            timeline_sec,
            css_provider,
            active_dialog,
            modal_scrim,
            wordmark_overlay_card,
            presets_overlay_card,
            config_dir,
            on_doc_changed,
            on_seek,
            on_toggle_play: do_toggle_play,
        })
    }

    pub fn close_active_dialog(&self) {
        if let Some(dlg) = self.active_dialog.borrow_mut().take() {
            dlg.close();
        }
        while let Some(ch) = self.modal_scrim.first_child() {
            self.modal_scrim.remove(&ch);
        }
        self.modal_scrim.set_visible(false);
    }

    pub fn open_edit_clip_modal(
        &self,
        clip_id: String,
        crop_override: Option<(f64, f64, f64, f64, f64, f64)>,
    ) {
        self.close_active_dialog();
        let frame = self.stage.latest_frame.borrow().clone();
        let dlg = build_edit_clip_dialog(
            Rc::clone(&self.doc),
            Rc::clone(&self.history),
            clip_id,
            frame,
            crop_override,
            &self.catalog.borrow(),
            Rc::clone(&self.on_doc_changed),
        );
        dlg.present(Some(&self.window));
        *self.active_dialog.borrow_mut() = Some(dlg);
    }

    pub fn open_shortcuts_modal(&self) {
        self.close_active_dialog();
        let dlg = build_shortcuts_dialog(
            Rc::clone(&self.shortcuts),
            self.config_dir.clone(),
            &self.catalog.borrow(),
        );
        dlg.present(Some(&self.window));
        *self.active_dialog.borrow_mut() = Some(dlg);
    }

    pub fn show_wordmark_overlay(&self, visible: bool) {
        self.wordmark_overlay_card.set_visible(visible);
    }

    pub fn show_presets_overlay(&self, visible: bool) {
        self.presets_overlay_card.set_visible(visible);
    }

    /// **T-001**: Append a finished recording onto this open Studio window's timeline and refresh UI.
    pub fn append_finished_recording(&self, rec: &FinishedRecording) {
        append_recording_to_document(&mut self.doc.borrow_mut(), rec);
        (self.on_doc_changed)();
        self.header.mode_edit_btn.set_active(true);
        self.window.present();
    }

    pub fn set_scrubbing(&self, active: bool) {
        *self.scrubbing.borrow_mut() = active;
    }

    pub fn seek_to(&self, sec: f64) {
        (self.on_seek)(sec);
    }

    pub fn toggle_playback(&self) {
        (self.on_toggle_play)();
    }

    pub fn flush_perf(&self) {
        self.perf.flush_now();
    }
}

fn build_wordmark_overlay_card() -> gtk4::Box {
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    card.add_css_class("openscreen-modal-card");
    card.set_halign(gtk4::Align::Start);
    card.set_valign(gtk4::Align::Start);
    card.set_margin_start(78);
    card.set_margin_top(52);
    card.set_width_request(234);
    card.set_visible(false);

    let inner = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    inner.set_margin_top(10);
    inner.set_margin_bottom(10);
    inner.set_margin_start(12);
    inner.set_margin_end(12);

    let add_item = |box_: &gtk4::Box, icon: VectorIcon, text: &str, trailing: Option<&str>| {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        row.set_height_request(28);
        row.append(&lucide_image(icon, 15, "#64748b", "document-open-symbolic"));
        let l = gtk4::Label::new(Some(text));
        l.set_xalign(0.0);
        l.set_hexpand(true);
        row.append(&l);
        if let Some(tr) = trailing {
            let tl = gtk4::Label::new(Some(tr));
            tl.add_css_class("caption");
            tl.add_css_class("openscreen-muted");
            row.append(&tl);
        }
        box_.append(&row);
    };

    add_item(&inner, VectorIcon::FolderPlus, "New project", None);
    add_item(&inner, VectorIcon::FolderOpen, "Open project", None);
    add_item(&inner, VectorIcon::HardDrive, "Manage recordings", None);
    add_item(&inner, VectorIcon::Save, "Save project", None);
    inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    add_item(&inner, VectorIcon::Keyboard, "Keyboard Shortcuts", None);
    add_item(&inner, VectorIcon::Sparkles, "AI settings", None);
    add_item(&inner, VectorIcon::Moon, "Switch to dark theme", None);
    add_item(
        &inner,
        VectorIcon::Languages,
        "Change language",
        Some("English ▾"),
    );
    inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    add_item(&inner, VectorIcon::RefreshCw, "Check for Updates", None);
    add_item(
        &inner,
        VectorIcon::Info,
        "About OpenScreen",
        Some(env!("CARGO_PKG_VERSION")),
    );
    add_item(&inner, VectorIcon::LifeBuoy, "Save Diagnostics", None);
    add_item(&inner, VectorIcon::Star, "Star on GitHub", None);

    card.append(&inner);
    card
}

fn build_presets_overlay_card() -> gtk4::Box {
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    card.add_css_class("openscreen-modal-card");
    card.set_halign(gtk4::Align::End);
    card.set_valign(gtk4::Align::Start);
    card.set_margin_end(264);
    card.set_margin_top(52);
    card.set_width_request(214);
    card.set_visible(false);

    let inner = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    inner.set_margin_top(10);
    inner.set_margin_bottom(10);
    inner.set_margin_start(12);
    inner.set_margin_end(12);

    let hdr = gtk4::Label::new(Some("Style presets"));
    hdr.add_css_class("caption");
    hdr.add_css_class("openscreen-muted");
    hdr.set_xalign(0.0);
    inner.append(&hdr);

    let r0 = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let n0 = gtk4::Label::new(Some("OpenScreen"));
    n0.add_css_class("heading");
    n0.set_hexpand(true);
    n0.set_xalign(0.0);
    let b0 = gtk4::Label::new(Some("Built-in"));
    b0.add_css_class("caption");
    b0.add_css_class("openscreen-muted");
    r0.append(&n0);
    r0.append(&b0);
    inner.append(&r0);

    inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let create_lbl = gtk4::Label::new(Some("Create new preset..."));
    create_lbl.add_css_class("heading");
    create_lbl.set_xalign(0.0);
    inner.append(&create_lbl);

    card.append(&inner);
    card
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_state::{InspectorFacet, V4TimelineModel};
    use crate::widgets::hud::HudWindowWidget;
    use crate::widgets::timeline::snapshot_timeline;
    use openscreen_core::document::{AssetKind, AxcutAsset, AxcutClip, RegionOrigin};
    use openscreen_core::store::next_unique_id;

    #[test]
    fn gtk4_libadwaita_widgets_construct_and_render_under_xvfb() {
        if gtk4::init().is_err() || adw::init().is_err() {
            return;
        }
        let app = adw::Application::builder()
            .application_id("com.getopenscreen.OpenScreen.Test")
            .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
            .build();
        let _ = app.register(gtk4::gio::Cancellable::NONE);
        let projects_root =
            std::env::temp_dir().join(format!("os_gtk_test_{}", next_unique_id("g")));
        let mut doc = create_empty_document("gtk_smoke", "GTK Smoke", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(8.0),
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
            source_end_sec: Some(8.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 8.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
        });

        let win = OpenScreenAppWindow::build(&app, Some(doc.clone()), projects_root.clone());
        assert_eq!(win.inspector.facet_buttons.len(), InspectorFacet::ALL.len());
        assert!(win.header.export_btn.is_sensitive());

        // Exercise interactive timeline buttons + Undo/Redo under Xvfb
        win.timeline.zoom_btn.emit_clicked();
        assert_eq!(win.doc.borrow().zoom_ranges.len(), 1);
        let zoom_id = win.doc.borrow().zoom_ranges[0].id.clone();
        win.inspector
            .show_selection(Some(&TimelineSelection::Zoom(zoom_id)));
        win.header.undo_btn.emit_clicked();
        assert_eq!(win.doc.borrow().zoom_ranges.len(), 0);
        win.header.redo_btn.emit_clicked();
        assert_eq!(win.doc.borrow().zoom_ranges.len(), 1);

        // Verify Edit Clip selection shows crop controls
        win.inspector
            .show_selection(Some(&TimelineSelection::Clip("c1".into())));
        assert_eq!(win.inspector.selection_label.text(), "Edit clip");

        // Verify Empty project disables Export button
        let empty_win = OpenScreenAppWindow::build(&app, None, projects_root.clone());
        assert!(!empty_win.header.export_btn.is_sensitive());

        // Verify Snapshot rendering of V4Timeline
        let tl_model = V4TimelineModel::build(&doc, 2.0, 800.0, false, 1.0);
        let tok = ThemeTokens::dark();
        let snapshot = snapshot_timeline(&tl_model, &tok, 800.0, 210.0);
        assert!(snapshot.to_node().is_some());

        // Verify Wayland-safe HUD + H/V layout toggle + 1x1 camera reduction
        let hud = HudWindowWidget::new(
            &app,
            &LocaleCatalog::load_default("en"),
            Rc::new(|| {}),
            Rc::new(|_| {}),
        );
        assert!(!hud.is_vertical());
        hud.orient_btn.emit_clicked();
        assert!(hud.is_vertical());
        hud.camera_toggle_btn.set_active(true);
        assert_eq!(hud.policy.borrow().camera_preview_dimensions(), (240, 180));
        hud.hide_btn.emit_clicked();
        assert_eq!(hud.policy.borrow().camera_preview_dimensions(), (1, 1));
        assert!(!hud.window.is_visible());

        let _ = std::fs::remove_dir_all(&projects_root);
    }
}
