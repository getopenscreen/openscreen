//! Full GTK4 + Libadwaita Editor Shell (`adw::ApplicationWindow`) matching v2.5.0 parity:
//! - Top `HeaderBarWidget` (Chat toggle, Wordmark menu, Title + Saved dot, `[Media | Edit | Record]`,
//!   Undo/Redo, Style Presets CRUD, AI Settings, Mint Export)
//! - Mode Stack: `Media` view (asset cards + Import), `Edit` view (Chat | Stage | Inspector + Timeline),
//!   `Record` view (preview + settings + T-001 "Add to current project" launching floating HUD)
//! - Live `McpRuntimeController`, `ShortcutMap` keyboard dispatcher, `PersistedNativeSettings`,
//!   Recordings Manager & Diagnostics ZIP.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use adw::prelude::*;
use gtk4::gdk;
use libadwaita as adw;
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
use crate::i18n::{apply_gtk_locale_direction, LocaleCatalog};
use crate::secrets_linux::{LinuxPreferencesBundle, LinuxSecretServiceStore};
use crate::theme::{apply_adwaita_theme, ThemeMode, ThemeTokens, ThemeTokensGtkExt};
use crate::ui_state::{
    add_text_annotation_with_history, add_trim_with_history, add_zoom_with_history,
    apply_style_preset_to_doc, extract_style_preset_from_doc, split_clip_with_history,
    toggle_mute_recording_with_history, EditorMode, ExportDialogState, TimelineSelection,
};
use crate::video_player::{resolve_media_source_at, AsyncVideoDecodeWorker};
use crate::widgets::chat_panel::ChatStripPanelWidget;
use crate::widgets::dialogs::{
    build_ai_settings_dialog, build_export_dialog, build_recordings_manager_dialog,
    build_shortcuts_dialog, gdk_key_to_keycode,
};
use crate::widgets::header_bar::{HeaderBarCallbacks, HeaderBarWidget};
use crate::widgets::inspector::FloatingInspectorWidget;
use crate::widgets::timeline::{TimelineCallbacks, V4TimelineWidget};
use crate::widgets::transcript::TranscriptPaneWidget;

pub type OnLaunchHudFromEditor = Rc<dyn Fn(bool)>;

pub struct OpenScreenAppWindow {
    pub window: adw::ApplicationWindow,
    pub doc: Rc<RefCell<AxcutDocument>>,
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
        Self::build_with_hud_launcher(app, initial_doc, projects_root, Rc::new(|_| {}))
    }

    pub fn build_with_hud_launcher(
        app: &adw::Application,
        initial_doc: Option<AxcutDocument>,
        projects_root: PathBuf,
        on_launch_hud: OnLaunchHudFromEditor,
    ) -> Rc<Self> {
        let doc = Rc::new(RefCell::new(initial_doc.unwrap_or_else(|| {
            create_empty_document(next_unique_id("proj"), "Untitled Project", now_iso8601())
        })));
        let theme_mode = ThemeMode::Dark;
        let tokens = Rc::new(RefCell::new(apply_adwaita_theme(theme_mode)));
        let catalog = Rc::new(RefCell::new(LocaleCatalog::load_default("en")));
        apply_gtk_locale_direction(&catalog.borrow());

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
        let mcp_runtime = Rc::new(RefCell::new(McpRuntimeController::new(projects_root.clone())));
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
        let header_slot: Rc<RefCell<Option<Rc<HeaderBarWidget>>>> = Rc::new(RefCell::new(None));
        let chat_slot: Rc<RefCell<Option<Rc<ChatStripPanelWidget>>>> = Rc::new(RefCell::new(None));
        let media_grid_slot: Rc<RefCell<Option<gtk4::FlowBox>>> = Rc::new(RefCell::new(None));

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
                // Lock-free atomic seek into single master clock (zero mutex stalls)
                aud_ref.request_seek(sec);
                if let Some((_src, src_sec)) = resolve_media_source_at(&doc_ref.borrow(), sec) {
                    vid_ref.request_source_time(src_sec, is_scrub);
                }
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
                    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
                    card.add_css_class("openscreen-card");
                    card.set_width_request(220);
                    let title = gtk4::Label::new(Some(&asset.label));
                    title.add_css_class("heading");
                    title.set_xalign(0.0);
                    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    let dur_str = asset
                        .duration_sec
                        .map(|d| format!("{:.1}s", d))
                        .unwrap_or_else(|| "—".to_string());
                    let size_str = asset
                        .size_bytes
                        .map(format_bytes_human)
                        .unwrap_or_else(|| "—".to_string());
                    let meta = gtk4::Label::new(Some(&format!("{dur_str} · {size_str}")));
                    meta.add_css_class("caption");
                    meta.add_css_class("openscreen-muted");
                    meta.set_xalign(0.0);
                    card.append(&title);
                    card.append(&meta);
                    flow.insert(&card, -1);
                }
            })
        };

        let on_doc_changed: Rc<dyn Fn()> = {
            let dirty_ref = Rc::clone(&dirty_flag);
            let hdr_slot = Rc::clone(&header_slot);
            let cat_ref = Rc::clone(&catalog);
            let tl_slot = Rc::clone(&timeline_slot);
            let stg_slot = Rc::clone(&stage_slot);
            let insp_slot = Rc::clone(&inspector_slot);
            let hist_ref = Rc::clone(&history);
            let sec_ref = Rc::clone(&timeline_sec);
            let aud_ref = Rc::clone(&audio_worker);
            let vid_ref = Rc::clone(&video_worker);
            let doc_ref = Rc::clone(&doc);
            let seek_ref = Rc::clone(&on_seek);
            let media_rebuild = Rc::clone(&rebuild_media_grid);
            let perf_ref = perf.clone();
            let scrub_ref = Rc::clone(&scrubbing);
            Rc::new(move || {
                *dirty_ref.borrow_mut() = true;
                let doc_snap = doc_ref.borrow().clone();
                let cur_sec = *sec_ref.borrow();
                aud_ref.update_document(&doc_snap);
                vid_ref.sync_document(&doc_snap, cur_sec);
                if let Some(h) = hdr_slot.borrow().as_ref() {
                    h.title_label.set_text(&doc_snap.project.title);
                    h.apply_locale(&cat_ref.borrow(), true);
                    let hist = hist_ref.borrow();
                    h.set_undo_redo_state(hist.can_undo(), hist.can_redo());
                }
                if let Some(t) = tl_slot.borrow().as_ref() {
                    let (_, playing) = aud_ref.read_heard_state();
                    t.refresh(cur_sec, playing);
                }
                if let Some(s) = stg_slot.borrow().as_ref() {
                    s.overlay_canvas.queue_draw();
                }
                if !*scrub_ref.borrow() {
                    perf_ref.record_a11y_sync(false);
                    if let Some(i) = insp_slot.borrow().as_ref() {
                        i.transcript_pane
                            .refresh(&doc_ref, &cat_ref.borrow(), &seek_ref);
                    }
                    media_rebuild();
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

        let do_save: Rc<dyn Fn()> = {
            let store_ref = Rc::clone(&store);
            let doc_ref = Rc::clone(&doc);
            let dirty_ref = Rc::clone(&dirty_flag);
            let hdr_slot = Rc::clone(&header_slot);
            let cat_ref = Rc::clone(&catalog);
            Rc::new(move || {
                if let Ok(saved) = store_ref.save_project(doc_ref.borrow().clone()) {
                    *doc_ref.borrow_mut() = saved;
                    *dirty_ref.borrow_mut() = false;
                    if let Some(h) = hdr_slot.borrow().as_ref() {
                        h.apply_locale(&cat_ref.borrow(), false);
                    }
                }
            })
        };

        let transcript_pane = TranscriptPaneWidget::new(
            Rc::clone(&doc),
            Rc::clone(&history),
            Rc::clone(&catalog),
            config_dir.clone(),
            Rc::clone(&on_seek),
            Rc::clone(&on_doc_changed),
        );

        let inspector = Rc::new(FloatingInspectorWidget::new(
            &catalog.borrow(),
            Rc::clone(&doc),
            Rc::clone(&vault),
            Rc::clone(&settings),
            config_dir.clone(),
            transcript_pane,
            Rc::new(|_facet| {}),
            {
                let insp_slot = Rc::clone(&inspector_slot);
                Rc::new(move || {
                    if let Some(i) = insp_slot.borrow().as_ref() {
                        i.show_selection(None);
                    }
                })
            },
            Rc::clone(&on_doc_changed),
            Rc::clone(&do_toggle_mute),
        ));
        *inspector_slot.borrow_mut() = Some(Rc::clone(&inspector));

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

        let timeline = Rc::new(V4TimelineWidget::new(
            Rc::clone(&doc),
            Rc::clone(&timeline_sec),
            Rc::clone(&rtl_flag),
            Rc::clone(&tokens),
            TimelineCallbacks {
                on_seek: Rc::clone(&on_seek),
                on_scrub_state: {
                    let sc_ref = Rc::clone(&scrubbing);
                    let aud_ref = Rc::clone(&audio_worker);
                    let sec_ref = Rc::clone(&timeline_sec);
                    Rc::new(move |is_scrubbing| {
                        *sc_ref.borrow_mut() = is_scrubbing;
                        if is_scrubbing {
                            // Pause audio clock smoothly while user drags playhead
                            let (_, was_playing) = aud_ref.read_heard_state();
                            if was_playing {
                                aud_ref.set_playing(false, *sec_ref.borrow());
                            }
                        }
                    })
                },
                on_select: {
                    let insp_slot = Rc::clone(&inspector_slot);
                    Rc::new(move |sel| {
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
        ));
        *chat_slot.borrow_mut() = Some(Rc::clone(&chat));

        // Mode Stack: Edit | Media | Record
        let mode_stack = gtk4::Stack::new();
        mode_stack.set_vexpand(true);
        mode_stack.set_hexpand(true);

        // Mode 1: Edit workspace (Chat | Stage | Inspector) + V4Timeline
        let edit_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let main_hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        main_hbox.set_vexpand(true);
        main_hbox.append(&chat.root);
        main_hbox.append(&stage.root);
        main_hbox.append(&inspector.root);
        edit_vbox.append(&main_hbox);
        edit_vbox.append(&timeline.root);
        mode_stack.add_named(&edit_vbox, Some("edit"));

        // Mode 2: Media workspace (07_mode_media.png)
        let media_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
        media_vbox.set_margin_top(20);
        media_vbox.set_margin_bottom(20);
        media_vbox.set_margin_start(32);
        media_vbox.set_margin_end(32);
        let search_entry = gtk4::SearchEntry::new();
        search_entry.set_placeholder_text(Some("Search media…"));
        media_vbox.append(&search_entry);

        let media_flow = gtk4::FlowBox::new();
        media_flow.set_selection_mode(gtk4::SelectionMode::None);
        media_flow.set_row_spacing(10);
        media_flow.set_column_spacing(10);
        media_flow.set_vexpand(true);
        *media_grid_slot.borrow_mut() = Some(media_flow.clone());
        rebuild_media_grid();
        media_vbox.append(&media_flow);

        let import_btn = gtk4::Button::with_label("+ Import media");
        import_btn.add_css_class("openscreen-card");
        {
            let win_ref = window.clone();
            let doc_ref = Rc::clone(&doc);
            let ch = Rc::clone(&on_doc_changed);
            import_btn.connect_clicked(move |_| {
                let chooser = gtk4::FileDialog::builder()
                    .title("Import Media File")
                    .build();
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
            });
        }
        media_vbox.append(&import_btn);
        mode_stack.add_named(&media_vbox, Some("media"));

        // Mode 3: Record workspace (08_mode_record.png) with T-001 "Add to current project" toggle!
        let rec_root = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
        rec_root.set_margin_top(24);
        rec_root.set_margin_bottom(24);
        rec_root.set_margin_start(32);
        rec_root.set_margin_end(32);
        let rec_hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 20);
        rec_hbox.set_vexpand(true);

        let rec_preview_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        rec_preview_card.add_css_class("openscreen-panel");
        rec_preview_card.set_hexpand(true);
        rec_preview_card.set_valign(gtk4::Align::Center);
        rec_preview_card.set_halign(gtk4::Align::Center);
        rec_preview_card.set_size_request(560, 320);
        let rec_hint_title = gtk4::Label::new(Some("Choose what to record"));
        rec_hint_title.add_css_class("title-3");
        let rec_hint_sub = gtk4::Label::new(Some(
            "ScreenCast portal opens on start. Turn on the camera in HUD for live preview.",
        ));
        rec_hint_sub.add_css_class("openscreen-muted");
        rec_preview_card.append(&rec_hint_title);
        rec_preview_card.append(&rec_hint_sub);

        let rec_side = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        rec_side.add_css_class("openscreen-panel");
        rec_side.set_width_request(320);
        rec_side.set_margin_top(6);
        rec_side.set_margin_bottom(6);
        let rec_side_inner = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        rec_side_inner.set_margin_top(14);
        rec_side_inner.set_margin_bottom(14);
        rec_side_inner.set_margin_start(14);
        rec_side_inner.set_margin_end(14);

        let add_to_proj_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let add_to_proj_lbl = gtk4::Label::new(Some("Add to current project"));
        add_to_proj_lbl.set_hexpand(true);
        add_to_proj_lbl.set_xalign(0.0);
        let add_to_proj_sw = gtk4::Switch::new();
        add_to_proj_sw.set_active(true);
        add_to_proj_row.append(&add_to_proj_lbl);
        add_to_proj_row.append(&add_to_proj_sw);
        rec_side_inner.append(&add_to_proj_row);

        let folder_lbl = gtk4::Label::new(Some(&format!(
            "Recordings folder: {}",
            default_recordings_dir(&config_dir).display()
        )));
        folder_lbl.add_css_class("caption");
        folder_lbl.add_css_class("openscreen-muted");
        folder_lbl.set_wrap(true);
        folder_lbl.set_xalign(0.0);
        rec_side_inner.append(&folder_lbl);
        rec_side.append(&rec_side_inner);

        rec_hbox.append(&rec_preview_card);
        rec_hbox.append(&rec_side);
        rec_root.append(&rec_hbox);

        let rec_footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        rec_footer.set_halign(gtk4::Align::Center);
        let rec_cancel_btn = gtk4::Button::with_label("Cancel");
        let rec_start_btn = gtk4::Button::with_label("● Start recording");
        rec_start_btn.add_css_class("openscreen-export-btn");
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
                let append = sw_ref.is_active();
                win_ref.set_visible(false);
                launch_cb(append);
            });
        }
        rec_footer.append(&rec_cancel_btn);
        rec_footer.append(&rec_start_btn);
        rec_root.append(&rec_footer);
        mode_stack.add_named(&rec_root, Some("rec"));
        mode_stack.set_visible_child_name("edit");

        let make_diag_snapshot = {
            let doc_ref = Rc::clone(&doc);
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
                    capture_helper_found: discover_pipewire_helper().map(|p| p.display().to_string()),
                    ffmpeg_found: resolve_ffmpeg_executable().map(|p| p.display().to_string()),
                    mcp_running: m.running,
                    mcp_port: m.port,
                    mcp_token_present: !m.token.is_empty(),
                    recordings_dir: default_recordings_dir(&cfg_dir).display().to_string(),
                    settings_dir: cfg_dir.display().to_string(),
                    llm_provider: s.llm_config.provider.clone(),
                    model_id: s.llm_config.model.clone(),
                    allow_agent_edits: s.llm_config.allow_agent_edits.unwrap_or(true),
                    tts_provider_idx: 0,
                    tts_voice: s.tts_audio_config.tts_voice.clone(),
                    stt_language: s.tts_audio_config.stt_language.clone(),
                    rec_countdown_sec: s.rec_countdown_sec,
                    project_title: d.project.title.clone(),
                    project_path: None,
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
                    captions_enabled: d
                        .legacy_editor
                        .as_ref()
                        .and_then(|v| v.get("captionsEnabled"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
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
                    Rc::new(move |mode| {
                        let next = ThemeTokens::for_mode(mode);
                        *tok_ref.borrow_mut() = next;
                        css_ref.load_from_string(&next.to_gtk_css());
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
                    Rc::new(move |code| {
                        let next = LocaleCatalog::load_default(&code);
                        *rtl_ref.borrow_mut() = next.rtl;
                        *cat_ref.borrow_mut() = next.clone();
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
                on_new_project: {
                    let doc_ref = Rc::clone(&doc);
                    let ch = Rc::clone(&on_doc_changed);
                    Rc::new(move || {
                        *doc_ref.borrow_mut() = create_empty_document(
                            next_unique_id("proj"),
                            "Untitled Project",
                            now_iso8601(),
                        );
                        ch();
                    })
                },
                on_open_project: {
                    let win_ref = window.clone();
                    let doc_ref = Rc::clone(&doc);
                    let ch = Rc::clone(&on_doc_changed);
                    Rc::new(move || {
                        let chooser = gtk4::FileDialog::builder()
                            .title("Open OpenScreen Project")
                            .build();
                        let d_ref = Rc::clone(&doc_ref);
                        let ch_cb = Rc::clone(&ch);
                        chooser.open(Some(&win_ref), gtk4::gio::Cancellable::NONE, move |res| {
                            if let Ok(file) = res {
                                if let Some(path) = file.path() {
                                    if let Ok(raw) = std::fs::read_to_string(&path) {
                                        if let Ok(parsed) = parse_document_file(&raw) {
                                            *d_ref.borrow_mut() = parsed;
                                            ch_cb();
                                        }
                                    }
                                }
                            }
                        });
                    })
                },
                on_open_recordings: {
                    let win_ref = window.clone();
                    let cfg_dir = config_dir.clone();
                    let doc_ref = Rc::clone(&doc);
                    let ch = Rc::clone(&on_doc_changed);
                    let diag_fn = Rc::clone(&make_diag_snapshot);
                    Rc::new(move || {
                        let d_ref = Rc::clone(&doc_ref);
                        let ch_cb = Rc::clone(&ch);
                        let dlg = build_recordings_manager_dialog(
                            cfg_dir.clone(),
                            Rc::new(move |path| {
                                if path.extension().and_then(|e| e.to_str()) == Some("openscreen") {
                                    if let Ok(raw) = std::fs::read_to_string(&path) {
                                        if let Ok(parsed) = parse_document_file(&raw) {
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
                    let win_ref = window.clone();
                    let doc_ref = Rc::clone(&doc);
                    let exp_ref = Rc::clone(&export_state);
                    let cat_ref = Rc::clone(&catalog);
                    Rc::new(move || {
                        let dlg = build_export_dialog(
                            Rc::clone(&doc_ref),
                            Rc::clone(&exp_ref),
                            &cat_ref.borrow(),
                        );
                        dlg.present(Some(&win_ref));
                    })
                },
                on_open_preferences: {
                    let win_ref = window.clone();
                    let v_ref = Rc::clone(&vault);
                    let s_ref = Rc::clone(&settings);
                    let b_ref = Rc::clone(&legacy_bundle);
                    let mcp_ref = Rc::clone(&mcp_runtime);
                    let dir_ref = config_dir.clone();
                    let cat_ref = Rc::clone(&catalog);
                    Rc::new(move || {
                        let dlg = build_ai_settings_dialog(
                            Rc::clone(&v_ref),
                            Rc::clone(&s_ref),
                            Rc::clone(&b_ref),
                            Rc::clone(&mcp_ref),
                            dir_ref.clone(),
                            &cat_ref.borrow(),
                        );
                        dlg.present(Some(&win_ref));
                    })
                },
                on_open_shortcuts: {
                    let win_ref = window.clone();
                    let sc_ref = Rc::clone(&shortcuts);
                    let dir_ref = config_dir.clone();
                    Rc::new(move || {
                        let dlg = build_shortcuts_dialog(Rc::clone(&sc_ref), dir_ref.clone());
                        dlg.present(Some(&win_ref));
                    })
                },
                on_apply_preset: {
                    let doc_ref = Rc::clone(&doc);
                    let ch = Rc::clone(&on_doc_changed);
                    Rc::new(move |style| {
                        apply_style_preset_to_doc(&mut doc_ref.borrow_mut(), &style);
                        ch();
                    })
                },
                get_current_style: {
                    let doc_ref = Rc::clone(&doc);
                    Rc::new(move || extract_style_preset_from_doc(&doc_ref.borrow()))
                },
            },
        ));
        *header_slot.borrow_mut() = Some(Rc::clone(&header));

        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header.bar);
        toolbar_view.set_content(Some(&mode_stack));
        window.set_content(Some(&toolbar_view));

        // Keyboard shortcuts dispatcher (`ShortcutMap` + Fixed Ctrl+Z/Ctrl+Shift+Z/Ctrl+S)
        let key_ctrl = gtk4::EventControllerKey::new();
        {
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
                if ctrl_down && (keyval == gdk::Key::z || keyval == gdk::Key::Z) {
                    if shift_down {
                        redo_cb();
                    } else {
                        undo_cb();
                    }
                    return gtk4::glib::Propagation::Stop;
                }
                if ctrl_down && (keyval == gdk::Key::s || keyval == gdk::Key::S) {
                    save_cb();
                    return gtk4::glib::Propagation::Stop;
                }
                if let Some(kc) = gdk_key_to_keycode(keyval) {
                    if let Some(action) =
                        sc_ref.borrow().match_key_code(kc, ctrl_down, shift_down, alt_down)
                    {
                        let t = *sec_ref.borrow();
                        match action {
                            ShortcutActionId::PlayPause => play_cb(),
                            ShortcutActionId::AddZoom => zoom_cb(t),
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

        // High-refresh (~70 Hz) frame pump bridging `AtomicPlaybackClock` ->
        // `AsyncVideoDecodeWorker` -> `InteractivePreviewStage` + `V4Timeline` + `PerfTelemetry`.
        // ZERO a11y / inspector / transcript rebuilds during playback or scrubbing!
        {
            let aud_ref = Rc::clone(&audio_worker);
            let vid_ref = Rc::clone(&video_worker);
            let doc_ref = Rc::clone(&doc);
            let stg_ref = Rc::clone(&stage);
            let tl_ref = Rc::clone(&timeline);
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

                // Detect playing -> stopped (e.g. clean EOF hold) and sync Play/Pause icon once
                {
                    let mut prev_p = last_playing.borrow_mut();
                    if *prev_p != playing {
                        *prev_p = playing;
                        tl_ref.refresh(cur_sec, playing);
                    }
                }

                if playing || is_scrubbing {
                    if let Some((_src, src_sec)) =
                        resolve_media_source_at(&doc_ref.borrow(), cur_sec)
                    {
                        vid_ref.request_source_time(src_sec, is_scrubbing);
                    }
                    stg_ref.set_timeline_sec(cur_sec);
                    tl_ref.refresh_playhead_fast(cur_sec);
                }

                let (frame, cam, cur) = vid_ref.latest_snapshot();
                let frame_updated = stg_ref.update_decoded_frames(frame, cam, cur);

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
            on_doc_changed,
            on_seek,
            on_toggle_play: do_toggle_play,
        })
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
        });

        let win = OpenScreenAppWindow::build(&app, Some(doc.clone()), projects_root.clone());
        assert_eq!(win.inspector.facet_buttons.len(), InspectorFacet::ALL.len());

        // Exercise interactive timeline buttons + Undo/Redo under Xvfb
        win.timeline.zoom_btn.emit_clicked();
        assert_eq!(win.doc.borrow().zoom_ranges.len(), 1);
        win.header.undo_btn.emit_clicked();
        assert_eq!(win.doc.borrow().zoom_ranges.len(), 0);
        win.header.redo_btn.emit_clicked();
        assert_eq!(win.doc.borrow().zoom_ranges.len(), 1);

        // Verify Edit Clip selection shows crop controls
        win.inspector
            .show_selection(Some(&TimelineSelection::Clip("c1".into())));
        assert_eq!(win.inspector.selection_label.text(), "Edit Clip");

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
