//! Binary entry point for `openscreen-linux` (`com.getopenscreen.OpenScreen`).
//!
//! Startup behavior matching v2.5.0 & Windows Round 8:
//! - Default (no args): launches the **floating HUD recording bar**.
//! - `--hud`: forces floating HUD launch.
//! - `--editor`: opens Studio directly (loads most recent real project or empty workspace).
//! - `--project <path>` or positional `<file.openscreen>`: opens that project in Studio.
//! - Positional video file: imports the clip into a new unsaved Studio project.
//! - `--demo`: opt-in demo project ONLY (ZERO hardcoded demo fallback in normal runs).
//! - Starts `org.kde.StatusNotifierItem` tray & `org.freedesktop.portal.GlobalShortcuts`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use adw::prelude::*;
use gtk4::gdk;
use gtk4::glib;
use libadwaita as adw;
use openscreen_app::hud_bounds::HotkeyNoticeKind;
use openscreen_app::recordings_store::{build_diagnostics_zip_from_snapshot, DiagnosticsSnapshot};
use openscreen_app::settings_store::{
    default_app_config_dir, load_persisted_settings, onnx_segmentation_ready,
    resolve_ffmpeg_executable, save_persisted_settings,
};
use openscreen_app::shortcuts_store::{ShortcutActionId, ShortcutMap};
use openscreen_core::document::{
    create_empty_document, parse_document_file, AssetKind, AxcutAsset, AxcutClip, AxcutDocument,
    RegionOrigin,
};
use openscreen_core::store::{next_unique_id, now_iso8601, ProjectStore};

use openscreen_linux::capture::{
    append_recording_to_document, create_and_save_project_from_recording, discover_pipewire_helper,
    probe_video_metadata, resolve_effective_recordings_dir, FinishedRecording,
};
use openscreen_linux::desktop::{
    bind_global_shortcuts_with_fallback, cleanup_gnome_custom_shortcut,
    current_global_shortcuts_map, emit_tray_layout_updated, notify_global_shortcuts_updated,
    shortcut_action_from_portal_id, shortcut_specs_from_map, start_status_notifier_item,
    HotkeyStatusToastOverlay, TrayAction, TrayState,
};
use openscreen_linux::i18n::LocaleCatalog;
use openscreen_linux::theme::{apply_adwaita_theme, ThemeMode, ThemeTokensGtkExt};
use openscreen_linux::widgets::app::OpenScreenAppWindow;
use openscreen_linux::widgets::header_bar::{
    present_about_dialog, present_update_check_dialog, take_updated_app,
    trigger_linux_update_install,
};
use openscreen_linux::widgets::hud::{HudOptions, HudWindowWidget};

#[derive(Debug, Clone, PartialEq, Eq)]
struct LaunchArgs {
    force_hud: bool,
    force_editor: bool,
    demo_mode: bool,
    perf_bench: bool,
    capture_screens_dir: Option<PathBuf>,
    project_path: Option<PathBuf>,
}

fn parse_launch_args(args: &[String]) -> LaunchArgs {
    let mut force_hud = false;
    let mut force_editor = false;
    let mut demo_mode = false;
    let mut perf_bench = false;
    let mut capture_screens_dir: Option<PathBuf> = None;
    let mut project_path: Option<PathBuf> = None;

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--hud" => force_hud = true,
            "--editor" => force_editor = true,
            "--demo" => demo_mode = true,
            "--perf-bench" => perf_bench = true,
            "--capture-screens" => {
                if let Some(p) = args.get(i + 1) {
                    capture_screens_dir = Some(PathBuf::from(p));
                    i += 1;
                }
            }
            "--project" => {
                if let Some(p) = args.get(i + 1) {
                    project_path = Some(PathBuf::from(p));
                    i += 1;
                }
            }
            other if !other.starts_with("--") && project_path.is_none() => {
                project_path = Some(PathBuf::from(other));
            }
            _ => {}
        }
        i += 1;
    }

    LaunchArgs {
        force_hud,
        force_editor,
        demo_mode,
        perf_bench,
        capture_screens_dir,
        project_path,
    }
}

fn should_start_hud(parsed: &LaunchArgs) -> bool {
    if parsed.force_hud {
        return true;
    }
    if parsed.force_editor
        || parsed.demo_mode
        || parsed.perf_bench
        || parsed.capture_screens_dir.is_some()
        || parsed.project_path.is_some()
    {
        return false;
    }
    // Default no-arg startup opens the floating HUD recording bar.
    true
}

fn snapshot_paintable_to_png(
    widget: &impl IsA<gtk4::Widget>,
    paintable: &gtk4::WidgetPaintable,
    path: &Path,
) -> bool {
    let w = widget.width().max(1);
    let h = widget.height().max(1);
    let snapshot = gtk4::Snapshot::new();
    paintable.snapshot(&snapshot, w as f64, h as f64);
    let Some(node) = snapshot.to_node() else {
        eprintln!(
            "[capture] {}: to_node() was None ({w}x{h}, paintable={}x{})",
            path.display(),
            paintable.intrinsic_width(),
            paintable.intrinsic_height()
        );
        return false;
    };
    let Some(native) = widget.native() else {
        eprintln!("[capture] {}: native() was None", path.display());
        return false;
    };
    let Some(renderer) = native.renderer() else {
        eprintln!("[capture] {}: renderer() was None", path.display());
        return false;
    };
    let bounds = gtk4::graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
    let tex = renderer.render_texture(&node, Some(&bounds));
    match tex.save_to_png(path) {
        Ok(()) => true,
        Err(err) => {
            eprintln!("[capture] {}: save_to_png failed: {err}", path.display());
            false
        }
    }
}

fn snapshot_widget_to_png(widget: &impl IsA<gtk4::Widget>, path: &Path) -> bool {
    let paintable = gtk4::WidgetPaintable::new(Some(widget));
    snapshot_paintable_to_png(widget, &paintable, path)
}

fn default_projects_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir)
        .join("openscreen")
}

/// The project last worked on, with its file so that autosave applies to it.
fn load_most_recent_real_project(projects_root: &Path) -> Option<(AxcutDocument, PathBuf)> {
    let store = ProjectStore::new(projects_root.to_path_buf());
    let list = store.list_projects().ok()?;
    let latest = list.first()?;
    let doc = store.get_project(&latest.id).ok()?;
    Some((doc, store.project_path(&latest.id).ok()?))
}

fn open_launch_file(path: &Path) -> Option<(AxcutDocument, Option<PathBuf>)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi"
    ) {
        let path = path.canonicalize().ok()?;
        let meta = probe_video_metadata(&path)?;
        let title = path.file_stem()?.to_string_lossy();
        let mut doc = create_empty_document(next_unique_id("proj"), title.as_ref(), now_iso8601());
        let rec = FinishedRecording::from_import(path, Some(meta));
        append_recording_to_document(&mut doc, &rec);
        // Saving this document must never overwrite the source video.
        return Some((doc, None));
    }
    let raw = std::fs::read_to_string(path).ok()?;
    Some((parse_document_file(&raw).ok()?, Some(path.to_path_buf())))
}

fn create_opt_in_demo_document() -> AxcutDocument {
    let mut doc = create_empty_document("demo_linux", "Linux Demo (Opt-In)", now_iso8601());
    doc.assets.push(AxcutAsset {
        id: "demo_a1".into(),
        kind: AssetKind::Video,
        label: "demo_screen.mp4".into(),
        original_path: "demo_screen.mp4".into(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(12.0),
        size_bytes: None,
        video: None,
        audio: None,
        transcription_failure: None,
        camera_track: None,
    });
    doc.timeline.clips.push(AxcutClip {
        id: "demo_c1".into(),
        asset_id: "demo_a1".into(),
        source_start_sec: 0.0,
        source_end_sec: Some(12.0),
        timeline_start_sec: 0.0,
        timeline_end_sec: 12.0,
        word_refs: Vec::new(),
        origin: RegionOrigin::System,
        reason: "Demo Clip".into(),
        crop_region: None,
        rotation: None,
        inserted_speech: None,
        sound: None,
    });
    doc
}

fn main() -> glib::ExitCode {
    let raw_args: Vec<String> = std::env::args().collect();
    if matches!(
        raw_args.get(1).map(String::as_str),
        Some("--version" | "-V")
    ) {
        println!("OpenScreen {}", env!("CARGO_PKG_VERSION"));
        return glib::ExitCode::SUCCESS;
    }
    // Resolve the packaged segmentation runtime before starting GTK threads.
    if std::env::var_os("ORT_DYLIB_PATH").is_none() {
        if let Ok(exe) = std::env::current_exe() {
            let library = exe.with_file_name("libonnxruntime.so");
            if library.is_file() {
                std::env::set_var("ORT_DYLIB_PATH", library);
            }
        }
    }
    let launch = parse_launch_args(&raw_args);
    let start_hud = should_start_hud(&launch);

    // One app at a time, like Windows and macOS. Benchmarks and screenshots run on their own.
    let standalone = launch.perf_bench || launch.capture_screens_dir.is_some();
    let app = adw::Application::builder()
        .application_id("com.getopenscreen.OpenScreen")
        .flags(if standalone {
            gtk4::gio::ApplicationFlags::NON_UNIQUE
        } else {
            gtk4::gio::ApplicationFlags::HANDLES_OPEN
        })
        .build();
    if let Err(err) = app.register(gtk4::gio::Cancellable::NONE) {
        eprintln!("[single-instance] {err}; starting without it.");
        app.set_flags(gtk4::gio::ApplicationFlags::NON_UNIQUE);
    }
    if app.is_remote() {
        // The running app comes to the front and opens the file, if there is one.
        let mut forwarded = vec![raw_args[0].clone()];
        if let Some(path) = &launch.project_path {
            let path = std::path::absolute(path).unwrap_or_else(|_| path.clone());
            forwarded.push(path.display().to_string());
        }
        eprintln!("[single-instance] OpenScreen is already running; exiting.");
        return app.run_with_args(&forwarded);
    }

    // Set once the app is up: what a later launch does, with the file it was given.
    type OnRelaunch = Rc<dyn Fn(Option<PathBuf>)>;
    let on_relaunch: Rc<RefCell<Option<OnRelaunch>>> = Rc::new(RefCell::new(None));
    {
        let on_relaunch = Rc::clone(&on_relaunch);
        app.connect_open(move |_, files, _| {
            let relaunch = on_relaunch.borrow().clone();
            if let Some(relaunch) = relaunch {
                relaunch(files.first().and_then(|f| f.path()));
            }
        });
    }

    app.connect_activate(move |app| {
        let relaunch = on_relaunch.borrow().clone();
        if let Some(relaunch) = relaunch {
            relaunch(None);
            return;
        }
        let projects_root = default_projects_dir();
        let config_dir = default_app_config_dir();
        let editor_config_dir = projects_root.join("config");
        let init_settings = load_persisted_settings(&config_dir);
        let editor_settings = load_persisted_settings(&editor_config_dir);
        let initial_theme = match editor_settings
            .recording_prefs
            .ui_theme
            .as_deref()
            .or(init_settings.recording_prefs.ui_theme.as_deref())
            .map(str::trim)
        {
            Some(t) if t.eq_ignore_ascii_case("light") => ThemeMode::Light,
            _ => ThemeMode::Dark,
        };
        let initial_catalog = match editor_settings
            .recording_prefs
            .ui_locale
            .as_deref()
            .or(init_settings.recording_prefs.ui_locale.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(saved) => LocaleCatalog::load_default(saved),
            None => LocaleCatalog::from_system_language(),
        };
        openscreen_linux::i18n::apply_gtk_locale_direction(&initial_catalog);

        // Apply persisted v4.css theme CSS immediately so HUD & Editor share identical styling
        let tokens = apply_adwaita_theme(initial_theme);
        let css = gtk4::CssProvider::new();
        css.load_from_string(&tokens.to_gtk_css());
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &css,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let (initial_doc, initial_path) = if let Some(path) = launch.project_path.as_deref() {
            let Some((doc, project_path)) = open_launch_file(path) else {
                eprintln!("Could not open {}", path.display());
                app.quit();
                return;
            };
            (Some(doc), project_path)
        } else if launch.demo_mode {
            (Some(create_opt_in_demo_document()), None)
        } else {
            // `open_studio` loads the latest project when it is needed, not a copy from startup.
            (None, None)
        };

        // Shared slots between HUD, Editor, Tray, and Global Shortcuts
        let editor_slot: Rc<RefCell<Option<Rc<OpenScreenAppWindow>>>> = Rc::new(RefCell::new(None));
        let hud_slot: Rc<RefCell<Option<Rc<HudWindowWidget>>>> = Rc::new(RefCell::new(None));
        let install_channel = openscreen_app::updater::probe_install_channel();
        let init_rec_dir = resolve_effective_recordings_dir(
            &config_dir,
            init_settings
                .recordings_dir
                .as_deref()
                .or(init_settings.recording_prefs.recordings_dir.as_deref()),
        );
        let tray_state = Arc::new(Mutex::new(TrayState {
            managed_channel: install_channel.platform_owns_updates(),
            latest_recording_path: openscreen_app::file_actions::latest_recording_path(
                &init_rec_dir,
            ),
            ..TrayState::default()
        }));

        // Start StatusNotifierItem + com.canonical.dbusmenu D-Bus tray & GlobalShortcuts portal
        let (tray_tx, tray_rx) = mpsc::channel::<TrayAction>();
        {
            let ts = Arc::clone(&tray_state);
            let tx = tray_tx.clone();
            std::thread::spawn(move || {
                let Ok(conn) = pollster::block_on(start_status_notifier_item(Arc::clone(&ts), tx))
                else {
                    return;
                };
                let mut last_rev = ts.lock().expect("tray state").menu_revision;
                loop {
                    std::thread::sleep(Duration::from_millis(250));
                    let (rev, recording) = {
                        let guard = ts.lock().expect("tray state");
                        (guard.menu_revision, guard.recording)
                    };
                    if rev != last_rev {
                        last_rev = rev;
                        let _ = pollster::block_on(emit_tray_layout_updated(&conn, rev, recording));
                    }
                }
            });
        }
        app.connect_shutdown(|_| {
            cleanup_gnome_custom_shortcut();
        });
        let initial_shortcuts = ShortcutMap::load(&config_dir);
        notify_global_shortcuts_updated(&initial_shortcuts);
        let initial_shortcut_specs = shortcut_specs_from_map(&initial_shortcuts);
        let hotkey_toast = Rc::new(HotkeyStatusToastOverlay::new(app));
        let (shortcut_tx, shortcut_rx) = mpsc::channel::<String>();
        {
            std::thread::spawn(move || {
                let _ = pollster::block_on(bind_global_shortcuts_with_fallback(
                    &initial_shortcut_specs,
                    move |id| {
                        let _ = shortcut_tx.send(id);
                    },
                ));
            });
        }

        // Helper to show or build Studio window
        let open_studio: Rc<dyn Fn(Option<AxcutDocument>, Option<PathBuf>)> = {
            let app_ref = app.clone();
            let ed_slot = Rc::clone(&editor_slot);
            let h_slot = Rc::clone(&hud_slot);
            let root_ref = projects_root.clone();
            Rc::new(
                move |override_doc: Option<AxcutDocument>, project_path: Option<PathBuf>| {
                    let open_editor = ed_slot.borrow().clone().filter(|ed| ed.is_open());
                    if let Some(existing) = open_editor {
                        if let Some(new_doc) = override_doc {
                            existing.open_document(new_doc, project_path);
                        }
                        existing.window.present();
                        return;
                    }
                    let (doc_to_use, project_path) = match override_doc {
                        Some(doc) => (Some(doc), project_path),
                        None => load_most_recent_real_project(&root_ref).unzip(),
                    };
                    let h_slot_for_rec = Rc::clone(&h_slot);
                    let h_slot_for_stop = Rc::clone(&h_slot);
                    let h_slot_for_quit = Rc::clone(&h_slot);
                    let app_for_rec_quit = app_ref.clone();
                    let win = OpenScreenAppWindow::build_with_project_path(
                        &app_ref,
                        doc_to_use,
                        project_path,
                        root_ref.clone(),
                        Rc::new(move |options| {
                            if let Some(hud) = h_slot_for_rec.borrow().as_ref() {
                                hud.launch_from_record_options(&options);
                            }
                        }),
                    );
                    win.attach_mcp_capture_stop(Rc::new(move || {
                        if let Some(hud) = h_slot_for_stop.borrow().as_ref() {
                            if hud.policy.borrow().recording {
                                hud.record_btn.emit_clicked();
                            }
                        }
                    }));
                    win.attach_recording_quit_guard(Rc::new(move |parent, close_editor| {
                        let Some(hud) = h_slot_for_quit.borrow().clone() else {
                            return false;
                        };
                        if !hud.is_recording_active() {
                            return false;
                        }
                        let hud_close = Rc::clone(&hud);
                        let app_q = app_for_rec_quit.clone();
                        hud.guard_recording_quit(
                            Some(parent),
                            Rc::new(move || {
                                hud_close.close_without_prompt();
                                close_editor();
                                app_q.quit();
                            }),
                        );
                        true
                    }));
                    if let Some(hud) = h_slot.borrow().as_ref() {
                        let hud_locale = hud.current_locale();
                        if hud_locale != win.catalog.borrow().locale {
                            let next = LocaleCatalog::load_default(&hud_locale);
                            openscreen_linux::i18n::apply_gtk_locale_direction(&next);
                            win.apply_locale(&next);
                        }
                    }
                    win.window.present();
                    *ed_slot.borrow_mut() = Some(win);
                },
            )
        };

        // Construct floating HUD widget (always available for Record mode & default startup)
        let hud_config_dir = config_dir.clone();
        let hud = Rc::new(HudWindowWidget::build(
            app,
            &initial_catalog,
            HudOptions {
                config_dir: hud_config_dir,
                add_to_current_project: false,
                on_open_studio: {
                    let open_fn = Rc::clone(&open_studio);
                    let ed_slot_studio = Rc::clone(&editor_slot);
                    let init = initial_doc.clone();
                    let init_path = initial_path.clone();
                    Rc::new(move || {
                        if ed_slot_studio.borrow().is_some() {
                            open_fn(None, None);
                        } else {
                            open_fn(init.clone(), init_path.clone());
                        }
                    })
                },
                on_toggle_record: {
                    let ts = Arc::clone(&tray_state);
                    let ed_slot_rec = Rc::clone(&editor_slot);
                    Rc::new(move |recording| {
                        ts.lock().expect("tray state").set_recording(recording);
                        if let Some(ed) = ed_slot_rec.borrow().as_ref() {
                            ed.notify_mcp_recording_state(recording);
                        }
                    })
                },
                on_recording_finished: {
                    let ed_slot = Rc::clone(&editor_slot);
                    let h_slot = Rc::clone(&hud_slot);
                    let open_fn = Rc::clone(&open_studio);
                    let root_ref = projects_root.clone();
                    let ts_rec = Arc::clone(&tray_state);
                    let cfg_rec = config_dir.clone();
                    Rc::new(move |rec, add_to_current| {
                        {
                            let s = load_persisted_settings(&cfg_rec);
                            let rec_dir = resolve_effective_recordings_dir(
                                &cfg_rec,
                                s.recordings_dir
                                    .as_deref()
                                    .or(s.recording_prefs.recordings_dir.as_deref()),
                            );
                            let latest =
                                openscreen_app::file_actions::latest_recording_path(&rec_dir)
                                    .or_else(|| rec.screen_path.is_file().then(|| rec.screen_path.clone()));
                            ts_rec
                                .lock()
                                .expect("tray state")
                                .set_latest_recording_path(latest);
                        }
                        let quitting = h_slot
                            .borrow()
                            .as_ref()
                            .is_some_and(|h| h.is_saving_before_quit());
                        if add_to_current {
                            if let Some(ed) = ed_slot.borrow().as_ref() {
                                if quitting {
                                    ed.append_finished_recording_for_quit(&rec);
                                } else {
                                    ed.append_finished_recording(&rec);
                                }
                                let pid = ed.doc.borrow().project.id.clone();
                                let zooms = ed.doc.borrow().zoom_ranges.len();
                                ed.notify_mcp_recording_finished(&pid, &rec, zooms);
                                return;
                            }
                        }
                        let pending_title = ed_slot
                            .borrow()
                            .as_ref()
                            .and_then(|ed| ed.take_mcp_pending_recording_title());
                        let store = ProjectStore::new(root_ref.clone());
                        if let Ok((mut saved_doc, saved_path)) =
                            create_and_save_project_from_recording(&store, &rec)
                        {
                            if let Some(title) = pending_title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                                saved_doc.project.title = title.to_owned();
                                if let Ok(updated) = store.save_project(saved_doc.clone()) {
                                    saved_doc = updated;
                                }
                            }
                            let pid = saved_doc.project.id.clone();
                            let zooms = saved_doc.zoom_ranges.len();
                            if let Some(ed) = ed_slot.borrow().as_ref() {
                                ed.notify_mcp_recording_finished(&pid, &rec, zooms);
                            }
                            if !quitting {
                                open_fn(Some(saved_doc), Some(saved_path));
                            }
                        }
                    })
                },
                on_locale_changed: {
                    let ed_slot = Rc::clone(&editor_slot);
                    let hud_cfg = config_dir.clone();
                    let ed_cfg = editor_config_dir.clone();
                    Rc::new(move |code| {
                        let next = LocaleCatalog::load_default(&code);
                        for dir in [&hud_cfg, &ed_cfg] {
                            let mut s = load_persisted_settings(dir);
                            s.recording_prefs.ui_locale = Some(next.locale.clone());
                            let _ = save_persisted_settings(dir, &s);
                        }
                        openscreen_linux::i18n::apply_gtk_locale_direction(&next);
                        if let Some(ed) = ed_slot.borrow().as_ref() {
                            ed.settings.borrow_mut().recording_prefs.ui_locale =
                                Some(next.locale.clone());
                            ed.apply_locale(&next);
                        }
                    })
                },
                on_update_ready: {
                    let ts = Arc::clone(&tray_state);
                    Rc::new(move |prepared| {
                        ts.lock()
                            .expect("tray state")
                            .set_update_version(Some(prepared.version));
                    })
                },
                on_quit: {
                    let app_ref = app.clone();
                    let ed_slot = Rc::clone(&editor_slot);
                    let toast_quit = Rc::clone(&hotkey_toast);
                    Rc::new(move |close_hud| {
                        let app_quit = app_ref.clone();
                        let toast_inner = Rc::clone(&toast_quit);
                        let quit = Rc::new(move || {
                            toast_inner.close();
                            close_hud();
                            app_quit.quit();
                        });
                        let editor = ed_slot.borrow().clone().filter(|ed| ed.is_open());
                        match editor {
                            Some(ed) => ed.guard_unsaved_changes(quit),
                            None => quit(),
                        }
                    })
                },
            },
        ));
        *hud_slot.borrow_mut() = Some(Rc::clone(&hud));

        // Poll Tray & GlobalShortcuts notifications cleanly on GTK main loop
        {
            let ed_slot = Rc::clone(&editor_slot);
            let h_slot = Rc::clone(&hud_slot);
            let toast_poll = Rc::clone(&hotkey_toast);
            let app_ref = app.clone();
            let cfg_dir = config_dir;
            let ts_poll = Arc::clone(&tray_state);
            let mut latest_refresh_ticks: u32 = 0;
            glib::timeout_add_local(Duration::from_millis(100), move || {
                // Keep tray update state synced if editor header bar discovered an update first.
                if let Some(ed) = ed_slot.borrow().as_ref() {
                    if let Some(prep) = ed.header.prepared_update.borrow().as_ref() {
                        ts_poll
                            .lock()
                            .expect("tray state")
                            .set_update_version(Some(prep.version.clone()));
                    }
                }
                latest_refresh_ticks = latest_refresh_ticks.wrapping_add(1);
                if latest_refresh_ticks.is_multiple_of(30) {
                    let s = load_persisted_settings(&cfg_dir);
                    let rec_dir = resolve_effective_recordings_dir(
                        &cfg_dir,
                        s.recordings_dir
                            .as_deref()
                            .or(s.recording_prefs.recordings_dir.as_deref()),
                    );
                    let latest = openscreen_app::file_actions::latest_recording_path(&rec_dir);
                    ts_poll
                        .lock()
                        .expect("tray state")
                        .set_latest_recording_path(latest);
                }
                while let Ok(act) = tray_rx.try_recv() {
                    let ed_opt = ed_slot.borrow().clone().filter(|ed| ed.is_open());
                    let hud_opt = h_slot.borrow().clone();
                    match act {
                        TrayAction::Activate | TrayAction::Open | TrayAction::ContextMenu(_, _) => {
                            if let Some(ed) = ed_opt {
                                ed.window.present();
                            } else if let Some(h) = hud_opt {
                                h.restore_wayland_safe_on_cursor_display();
                            }
                        }
                        TrayAction::OpenRecordingsFolder => {
                            let s = load_persisted_settings(&cfg_dir);
                            let rec_dir = resolve_effective_recordings_dir(
                                &cfg_dir,
                                s.recordings_dir
                                    .as_deref()
                                    .or(s.recording_prefs.recordings_dir.as_deref()),
                            );
                            std::thread::spawn(move || {
                                let _ = std::fs::create_dir_all(&rec_dir);
                                let _ = openscreen_app::file_actions::reveal_in_folder(&rec_dir);
                            });
                        }
                        TrayAction::RevealLatestRecording => {
                            let latest = ts_poll
                                .lock()
                                .expect("tray state")
                                .latest_recording_path
                                .clone()
                                .or_else(|| {
                                    let s = load_persisted_settings(&cfg_dir);
                                    let rec_dir = resolve_effective_recordings_dir(
                                        &cfg_dir,
                                        s.recordings_dir.as_deref().or(s
                                            .recording_prefs
                                            .recordings_dir
                                            .as_deref()),
                                    );
                                    openscreen_app::file_actions::latest_recording_path(&rec_dir)
                                });
                            if let Some(target) = latest {
                                std::thread::spawn(move || {
                                    let _ = openscreen_app::file_actions::reveal_in_folder(&target);
                                });
                            }
                        }
                        TrayAction::StopRecording => {
                            if let Some(h) = hud_opt {
                                let is_recording = h.policy.borrow().recording;
                                if is_recording {
                                    h.record_btn.emit_clicked();
                                }
                            }
                        }
                        TrayAction::UpdateNow => {
                            let prepared = hud_opt
                                .as_ref()
                                .and_then(|h| h.prepared_update.borrow().clone())
                                .or_else(|| {
                                    ed_opt
                                        .as_ref()
                                        .and_then(|ed| ed.header.prepared_update.borrow().clone())
                                });
                            if let Some(ed) = ed_opt {
                                ed.window.present();
                                let cat = ed.catalog.borrow().clone();
                                if let Some(prep) = prepared {
                                    trigger_linux_update_install(
                                        &ed.window,
                                        &cat,
                                        install_channel,
                                        &prep,
                                    );
                                } else if !install_channel.platform_owns_updates() {
                                    present_update_check_dialog(&ed.window, &cat, install_channel);
                                }
                            } else if let Some(h) = hud_opt {
                                h.restore_wayland_safe();
                                let cat = LocaleCatalog::load_default(&h.current_locale());
                                if let Some(prep) = prepared {
                                    trigger_linux_update_install(
                                        &h.window,
                                        &cat,
                                        install_channel,
                                        &prep,
                                    );
                                } else if !install_channel.platform_owns_updates() {
                                    present_update_check_dialog(&h.window, &cat, install_channel);
                                }
                            }
                        }
                        TrayAction::CheckUpdates => {
                            if install_channel.platform_owns_updates() {
                                continue;
                            }
                            if let Some(ed) = ed_opt {
                                ed.window.present();
                                let cat = ed.catalog.borrow().clone();
                                present_update_check_dialog(&ed.window, &cat, install_channel);
                            } else if let Some(h) = hud_opt {
                                h.restore_wayland_safe();
                                let cat = LocaleCatalog::load_default(&h.current_locale());
                                present_update_check_dialog(&h.window, &cat, install_channel);
                            }
                        }
                        TrayAction::About => {
                            if let Some(ed) = ed_opt {
                                ed.window.present();
                                let cat = ed.catalog.borrow().clone();
                                let ed_diag = Rc::clone(&ed);
                                present_about_dialog(
                                    &ed.window,
                                    &cat,
                                    Some(Rc::new(move || ed_diag.save_diagnostics())),
                                );
                            } else if let Some(h) = hud_opt {
                                h.restore_wayland_safe();
                                let cat = LocaleCatalog::load_default(&h.current_locale());
                                let cfg_diag = cfg_dir.clone();
                                let hud_notice = h.status_notice.clone();
                                present_about_dialog(
                                    &h.window,
                                    &cat,
                                    Some(Rc::new(move || {
                                        let s = load_persisted_settings(&cfg_diag);
                                        let acp_cfg = openscreen_app::acp_runtime::load_acp_config(&cfg_diag);
                                        let snap = DiagnosticsSnapshot {
                                            app_version: env!("CARGO_PKG_VERSION").to_string(),
                                            onnx_ready: onnx_segmentation_ready(),
                                            capture_helper_found: discover_pipewire_helper()
                                                .map(|p| p.display().to_string()),
                                            ffmpeg_found: resolve_ffmpeg_executable()
                                                .map(|p| p.display().to_string()),
                                            mcp_running: false,
                                            mcp_port: s.mcp_settings.port,
                                            mcp_token_present: false,
                                            recordings_dir: resolve_effective_recordings_dir(
                                                &cfg_diag,
                                                s.recordings_dir
                                                    .as_deref()
                                                    .or(s.recording_prefs.recordings_dir.as_deref()),
                                            )
                                            .display()
                                            .to_string(),
                                            settings_dir: cfg_diag.display().to_string(),
                                            llm_provider: acp_cfg
                                                .harness_id
                                                .unwrap_or_else(|| "acp:unconfigured".to_string()),
                                            model_id: acp_cfg.model_id.unwrap_or_default(),
                                            allow_agent_edits: acp_cfg.allow_openscreen_edits,
                                            tts_provider_idx: 5,
                                            tts_voice: s.tts_audio_config.tts_voice.clone(),
                                            stt_language: s.tts_audio_config.stt_language.clone(),
                                            rec_countdown_sec: s.rec_countdown_sec,
                                            project_title: "HUD".to_string(),
                                            project_path: None,
                                            clips: 0,
                                            assets: 0,
                                            zoom_ranges: 0,
                                            annotations: 0,
                                            audio_tracks: 0,
                                            wallpaper: String::new(),
                                            captions_enabled: false,
                                            commit_sha: None,
                                            gpu_backend: Some("GTK4 / VAAPI".to_string()),
                                        };
                                        let bytes = build_diagnostics_zip_from_snapshot(&snap);
                                        let _ = std::fs::create_dir_all(&cfg_diag);
                                        let out_zip = cfg_diag.join("openscreen-linux-diagnostics.zip");
                                        let _ = std::fs::write(&out_zip, bytes);
                                        hud_notice.set_text(&format!(
                                            "Diagnostics saved: {}",
                                            out_zip.display()
                                        ));
                                    })),
                                );
                            }
                        }
                        TrayAction::SaveDiagnostics => {
                            if let Some(ed) = ed_opt {
                                ed.save_diagnostics();
                            } else {
                                let s = load_persisted_settings(&cfg_dir);
                                let acp_cfg = openscreen_app::acp_runtime::load_acp_config(&cfg_dir);
                                let snap = DiagnosticsSnapshot {
                                    app_version: env!("CARGO_PKG_VERSION").to_string(),
                                    onnx_ready: onnx_segmentation_ready(),
                                    capture_helper_found: discover_pipewire_helper()
                                        .map(|p| p.display().to_string()),
                                    ffmpeg_found: resolve_ffmpeg_executable()
                                        .map(|p| p.display().to_string()),
                                    mcp_running: false,
                                    mcp_port: s.mcp_settings.port,
                                    mcp_token_present: false,
                                    recordings_dir: resolve_effective_recordings_dir(
                                        &cfg_dir,
                                        s.recordings_dir
                                            .as_deref()
                                            .or(s.recording_prefs.recordings_dir.as_deref()),
                                    )
                                    .display()
                                    .to_string(),
                                    settings_dir: cfg_dir.display().to_string(),
                                    llm_provider: acp_cfg
                                        .harness_id
                                        .unwrap_or_else(|| "acp:unconfigured".to_string()),
                                    model_id: acp_cfg.model_id.unwrap_or_default(),
                                    allow_agent_edits: acp_cfg.allow_openscreen_edits,
                                    tts_provider_idx: 5,
                                    tts_voice: s.tts_audio_config.tts_voice.clone(),
                                    stt_language: s.tts_audio_config.stt_language.clone(),
                                    rec_countdown_sec: s.rec_countdown_sec,
                                    project_title: "HUD".to_string(),
                                    project_path: None,
                                    clips: 0,
                                    assets: 0,
                                    zoom_ranges: 0,
                                    annotations: 0,
                                    audio_tracks: 0,
                                    wallpaper: String::new(),
                                    captions_enabled: false,
                                    commit_sha: None,
                                    gpu_backend: Some("GTK4 / VAAPI".to_string()),
                                };
                                let bytes = build_diagnostics_zip_from_snapshot(&snap);
                                let _ = std::fs::create_dir_all(&cfg_dir);
                                let out_zip = cfg_dir.join("openscreen-linux-diagnostics.zip");
                                let _ = std::fs::write(&out_zip, bytes);
                                if let Some(h) = hud_opt {
                                    h.status_notice.set_text(&format!(
                                        "Diagnostics saved: {}",
                                        out_zip.display()
                                    ));
                                    h.status_notice.set_visible(true);
                                    h.restore_wayland_safe();
                                }
                            }
                        }
                        TrayAction::Quit => {
                            if let Some(h) = hud_opt {
                                let parent = ed_opt
                                    .as_ref()
                                    .filter(|ed| ed.window.is_visible())
                                    .map(|ed| ed.window.upcast_ref::<gtk4::Widget>());
                                h.request_quit_with_parent(parent);
                            } else {
                                let app_quit = app_ref.clone();
                                let quit = Rc::new(move || app_quit.quit());
                                match ed_opt {
                                    Some(ed) => ed.guard_unsaved_changes(quit),
                                    None => quit(),
                                }
                            }
                        }
                    }
                }
                while let Ok(sc_id) = shortcut_rx.try_recv() {
                    let active_map = current_global_shortcuts_map();
                    let locale = h_slot
                        .borrow()
                        .as_ref()
                        .map(|h| h.current_locale())
                        .unwrap_or_else(|| "en".to_string());
                    match shortcut_action_from_portal_id(&sc_id) {
                        Some(ShortcutActionId::ToggleRecording) => {
                            let cap = active_map
                                .binding_for(ShortcutActionId::ToggleRecording)
                                .format_keycap();
                            if let Some(ed) = ed_slot.borrow().as_ref() {
                                if ed.window.is_visible() {
                                    ed.window.present();
                                    continue;
                                }
                            }
                            if let Some(h) = h_slot.borrow().as_ref() {
                                h.restore_wayland_safe_on_cursor_display();
                                toast_poll.show_notice(
                                    HotkeyNoticeKind::ToggleHud,
                                    Some(&cap),
                                    &locale,
                                );
                            }
                        }
                        Some(ShortcutActionId::StartRecording) => {
                            let cap = active_map
                                .binding_for(ShortcutActionId::StartRecording)
                                .format_keycap();
                            if let Some(h) = h_slot.borrow().as_ref() {
                                if h.start_recording_now() {
                                    toast_poll.show_notice(
                                        HotkeyNoticeKind::Started,
                                        Some(&cap),
                                        &locale,
                                    );
                                }
                            }
                        }
                        Some(ShortcutActionId::PauseResumeRecording) => {
                            let cap = active_map
                                .binding_for(ShortcutActionId::PauseResumeRecording)
                                .format_keycap();
                            if let Some(h) = h_slot.borrow().as_ref() {
                                match h.toggle_pause_recording() {
                                    Some(true) => toast_poll.show_notice(
                                        HotkeyNoticeKind::Paused,
                                        Some(&cap),
                                        &locale,
                                    ),
                                    Some(false) => toast_poll.show_notice(
                                        HotkeyNoticeKind::Resumed,
                                        Some(&cap),
                                        &locale,
                                    ),
                                    None => {}
                                }
                            }
                        }
                        Some(ShortcutActionId::StopRecording) => {
                            let cap = active_map
                                .binding_for(ShortcutActionId::StopRecording)
                                .format_keycap();
                            if let Some(h) = h_slot.borrow().as_ref() {
                                if h.stop_recording_now() {
                                    toast_poll.show_notice(
                                        HotkeyNoticeKind::Stopped,
                                        Some(&cap),
                                        &locale,
                                    );
                                }
                            }
                        }
                        Some(ShortcutActionId::AddMarker) => {
                            let cap = active_map
                                .binding_for(ShortcutActionId::AddMarker)
                                .format_keycap();
                            if let Some(h) = h_slot.borrow().as_ref() {
                                if let Some(count) = h.add_live_marker() {
                                    toast_poll.show_notice(
                                        HotkeyNoticeKind::MarkerAdded { count },
                                        Some(&cap),
                                        &locale,
                                    );
                                }
                            }
                        }
                        _ => {}
                    }
                }
                glib::ControlFlow::Continue
            });
        }

        {
            let ed_slot = Rc::clone(&editor_slot);
            let hud = Rc::clone(&hud);
            let open_studio = Rc::clone(&open_studio);
            *on_relaunch.borrow_mut() = Some(Rc::new(move |file| {
                let editor = ed_slot.borrow().clone().filter(|ed| ed.is_open());
                if let Some(file) = file {
                    let Some((doc, path)) = open_launch_file(&file) else {
                        eprintln!("Could not open {}", file.display());
                        if let Some(ed) = editor {
                            ed.show_project_open_error(&file.display().to_string());
                        }
                        return;
                    };
                    let open_fn = Rc::clone(&open_studio);
                    let hud = Rc::clone(&hud);
                    let open = Rc::new(move || {
                        if !hud.policy.borrow().recording {
                            hud.window.set_visible(false);
                        }
                        open_fn(Some(doc.clone()), path.clone());
                    });
                    match editor {
                        Some(ed) => ed.guard_unsaved_changes(open),
                        None => open(),
                    }
                    return;
                }
                match editor.filter(|ed| ed.window.is_visible()) {
                    Some(ed) => ed.window.present(),
                    None => hud.restore_wayland_safe_on_cursor_display(),
                }
            }));
        }

        if start_hud {
            hud.present_on_cursor_display();
        } else {
            open_studio(initial_doc.clone(), initial_path);
            if let Some(out_dir) = launch.capture_screens_dir.clone() {
                // Disable GTK/Adwaita modal fade-in animations so 18..22 capture at 100% opacity
                if let Some(gtk_settings) = gtk4::Settings::default() {
                    gtk_settings.set_gtk_enable_animations(false);
                }
                let _ = std::fs::create_dir_all(&out_dir);
                if let Some(ed) = editor_slot.borrow().clone() {
                    let hud_ref = Rc::clone(&hud);
                    let ed_paintable = gtk4::WidgetPaintable::new(Some(&ed.window));
                    let app_quit = app.clone();
                    let step = Rc::new(RefCell::new(0u32));
                    hud_ref.window.present();
                    glib::timeout_add_local(Duration::from_millis(320), move || {
                        let mut s = step.borrow_mut();
                        let cur = *s;
                        *s += 1;
                        match cur {
                            0 => {
                                // Wait for VAAPI first frame decode & layout
                                ed.seek_to(0.0);
                            }
                            1 => {
                                let _ = snapshot_widget_to_png(
                                    &hud_ref.window,
                                    &out_dir.join("01_hud.png"),
                                );
                                hud_ref.window.set_visible(false);
                                ed.window.present();
                            }
                            2 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("02_editor_dark.png"),
                                );
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("09_inspector_composition_top.png"),
                                );
                                // 04_presets_menu (Dark theme + Presets menu)
                                ed.show_presets_overlay(true);
                            }
                            3 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("04_presets_menu.png"),
                                );
                                ed.show_presets_overlay(false);
                                // Switch to Light theme for 05_editor_light & 03_wordmark_menu
                                ed.header.theme_btn.emit_clicked();
                            }
                            4 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("05_editor_light.png"),
                                );
                                ed.show_wordmark_overlay(true);
                            }
                            5 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("03_wordmark_menu.png"),
                                );
                                ed.show_wordmark_overlay(false);
                                // Back to Dark + open Chat strip
                                ed.header.theme_btn.emit_clicked();
                                ed.header.chat_toggle_btn.set_active(true);
                            }
                            6 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("06_chat_panel.png"),
                                );
                                ed.header.chat_toggle_btn.set_active(false);
                                ed.header.mode_media_btn.set_active(true);
                            }
                            7 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("07_mode_media.png"),
                                );
                                ed.header.mode_rec_btn.set_active(true);
                            }
                            8 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("08_mode_record.png"),
                                );
                                ed.header.mode_edit_btn.set_active(true);
                                ed.inspector.facet_buttons[0].1.set_active(true);
                                ed.inspector.scroll_effects_to(1.0);
                            }
                            9 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("10_inspector_composition_bottom.png"),
                                );
                                ed.inspector.scroll_effects_to(0.0);
                                ed.inspector.facet_buttons[1].1.set_active(true);
                                ed.inspector.scroll_layout_to(0.0);
                            }
                            10 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("11_inspector_camera_top.png"),
                                );
                                ed.inspector.scroll_layout_to(1.0);
                            }
                            11 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("12_inspector_camera_cutout_bottom.png"),
                                );
                                ed.inspector.scroll_layout_to(0.0);
                                ed.inspector.facet_buttons[2].1.set_active(true);
                            }
                            12 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("13_inspector_audio.png"),
                                );
                                ed.inspector.facet_buttons[3].1.set_active(true);
                            }
                            13 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("14_inspector_cursor.png"),
                                );
                                ed.inspector.facet_buttons[4].1.set_active(true);
                            }
                            14 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("15_inspector_transcript.png"),
                                );
                                if let Some((_, btn)) = ed.inspector.facet_buttons.get(5) {
                                    btn.set_active(true);
                                }
                            }
                            15 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("16_inspector_captions.png"),
                                );
                                let zoom_id = ed
                                    .doc
                                    .borrow()
                                    .zoom_ranges
                                    .first()
                                    .map(|z| z.id.clone())
                                    .unwrap_or_else(|| "zoom_1".to_string());
                                ed.stage.set_selected_overlay(Some(zoom_id.clone()));
                                ed.inspector.show_selection(Some(
                                    &openscreen_linux::ui_state::TimelineSelection::Zoom(zoom_id),
                                ));
                            }
                            16 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("17_selection_zoom.png"),
                                );
                                ed.stage.set_selected_overlay(None);
                                ed.inspector.show_selection(None);
                                let clip_id = ed
                                    .doc
                                    .borrow()
                                    .timeline
                                    .clips
                                    .first()
                                    .map(|c| c.id.clone())
                                    .unwrap_or_else(|| "clip_1".to_string());
                                ed.open_edit_clip_modal(clip_id, None);
                            }
                            17 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("18_edit_clip_open.png"),
                                );
                                let clip_id = ed
                                    .doc
                                    .borrow()
                                    .timeline
                                    .clips
                                    .first()
                                    .map(|c| c.id.clone())
                                    .unwrap_or_else(|| "clip_1".to_string());
                                // Dragged crop matching 19_edit_clip_dragged.png: X=267, Y=150, W=1653, H=930, Trim=1.0..6.0
                                ed.open_edit_clip_modal(
                                    clip_id,
                                    Some((
                                        267.0 / 1920.0,
                                        150.0 / 1080.0,
                                        1653.0 / 1920.0,
                                        930.0 / 1080.0,
                                        1.0,
                                        6.0,
                                    )),
                                );
                            }
                            18 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("19_edit_clip_dragged.png"),
                                );
                                ed.close_active_dialog();
                                ed.header.export_btn.emit_clicked();
                            }
                            19 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("20_dialog_export.png"),
                                );
                                ed.close_active_dialog();
                                ed.header.prefs_btn.emit_clicked();
                            }
                            20 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("21_dialog_ai_settings.png"),
                                );
                                ed.close_active_dialog();
                                ed.open_shortcuts_modal();
                            }
                            21 => {
                                let _ = snapshot_paintable_to_png(
                                    &ed.window,
                                    &ed_paintable,
                                    &out_dir.join("22_dialog_shortcuts.png"),
                                );
                                ed.close_active_dialog();
                                app_quit.quit();
                                return glib::ControlFlow::Break;
                            }
                            _ => {
                                app_quit.quit();
                                return glib::ControlFlow::Break;
                            }
                        }
                        glib::ControlFlow::Continue
                    });
                }
            } else if launch.perf_bench {
                if let Some(ed) = editor_slot.borrow().clone() {
                    let app_quit = app.clone();
                    let step = Rc::new(RefCell::new(0u32));
                    let started = std::time::Instant::now();
                    glib::timeout_add_local(Duration::from_millis(12), move || {
                        let elapsed = started.elapsed().as_secs_f64();
                        let mut phase = step.borrow_mut();
                        if *phase == 0 && elapsed >= 0.4 {
                            // Phase 1: 2.5s real-time 1.00x playback
                            ed.seek_to(0.0);
                            ed.toggle_playback();
                            *phase = 1;
                        } else if *phase == 1 && elapsed >= 3.0 {
                            // Phase 2: pause and perform 2.0s rapid 80Hz scrubbing across timeline
                            ed.toggle_playback();
                            ed.set_scrubbing(true);
                            *phase = 2;
                        } else if *phase == 2 && elapsed < 5.0 {
                            let frac = ((elapsed - 3.0) / 2.0).clamp(0.0, 1.0);
                            ed.seek_to(frac * 11.0);
                        } else if *phase == 2 && elapsed >= 5.0 {
                            ed.set_scrubbing(false);
                            ed.flush_perf();
                            app_quit.quit();
                            return glib::ControlFlow::Break;
                        }
                        glib::ControlFlow::Continue
                    });
                }
            }
        }
    });

    let code = app.run_with_args(&[] as &[&str]);
    if let Some(updated) = take_updated_app() {
        if let Err(err) = std::process::Command::new(&updated).spawn() {
            eprintln!("[updates] Could not start {}: {err}", updated.display());
        }
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positional_mp4_is_an_import_not_a_project_save_target() {
        let path = std::env::temp_dir().join(format!("{}.MP4", next_unique_id("cli")));
        assert!(open_launch_file(&path).is_none());
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=s=160x90:d=2",
                "-c:v",
                "mpeg4",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let launch = parse_launch_args(&["openscreen-linux".into(), path.display().to_string()]);
        assert!(!should_start_hud(&launch));
        let (doc, target) = open_launch_file(launch.project_path.as_deref().unwrap()).unwrap();
        assert!(target.is_none());
        assert_eq!(doc.timeline.clips.len(), 1);
        assert_eq!(doc.timeline.clips[0].timeline_end_sec, 2.0);
        assert_eq!(
            doc.assets[0].original_path,
            path.canonicalize().unwrap().display().to_string()
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn latest_project_comes_with_the_file_it_is_saved_in() {
        let dir = std::env::temp_dir().join(next_unique_id("openscreen_latest_project"));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(load_most_recent_real_project(&dir).is_none());

        let file = dir.join("my-demo.openscreen");
        let doc = create_empty_document("proj_named", "Named", now_iso8601());
        std::fs::write(&file, serde_json::to_string(&doc).unwrap()).unwrap();
        let (loaded, path) = load_most_recent_real_project(&dir).unwrap();
        assert_eq!(loaded.project.id, "proj_named");
        assert_eq!(path, file);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cli_startup_defaults_to_hud_with_no_demo_fallback() {
        let no_args = parse_launch_args(&["openscreen-linux".into()]);
        assert!(should_start_hud(&no_args));
        assert!(!no_args.demo_mode);

        let editor = parse_launch_args(&["openscreen-linux".into(), "--editor".into()]);
        assert!(!should_start_hud(&editor));

        let proj = parse_launch_args(&[
            "openscreen-linux".into(),
            "--project".into(),
            "/tmp/test.openscreen".into(),
        ]);
        assert!(!should_start_hud(&proj));
        assert_eq!(
            proj.project_path,
            Some(PathBuf::from("/tmp/test.openscreen"))
        );

        let forced_hud = parse_launch_args(&["openscreen-linux".into(), "--hud".into()]);
        assert!(should_start_hud(&forced_hud));
    }
}
