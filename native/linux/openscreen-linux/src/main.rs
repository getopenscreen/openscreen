//! Binary entry point for `openscreen-linux` (`com.getopenscreen.OpenScreen`).
//!
//! Startup behavior matching v2.5.0 & Windows Round 8:
//! - Default (no args): launches the **floating HUD recording bar**.
//! - `--hud`: forces floating HUD launch.
//! - `--editor`: opens Studio directly (loads most recent real project or empty workspace).
//! - `--project <path>` or positional `<file.openscreen>`: opens that project in Studio.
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
use openscreen_app::settings_store::default_app_config_dir;
use openscreen_core::document::{
    create_empty_document, parse_document_file, AssetKind, AxcutAsset, AxcutClip, AxcutDocument,
    RegionOrigin,
};
use openscreen_core::store::{now_iso8601, ProjectStore};

use openscreen_linux::capture::create_and_save_project_from_recording;
use openscreen_linux::desktop::{
    bind_global_shortcuts_portal, default_openscreen_shortcuts, start_status_notifier_item,
    TrayAction, TrayState,
};
use openscreen_linux::i18n::LocaleCatalog;
use openscreen_linux::theme::{apply_adwaita_theme, ThemeMode, ThemeTokensGtkExt};
use openscreen_linux::widgets::app::OpenScreenAppWindow;
use openscreen_linux::widgets::hud::{HudOptions, HudWindowWidget};

#[derive(Debug, Clone, PartialEq, Eq)]
struct LaunchArgs {
    force_hud: bool,
    force_editor: bool,
    demo_mode: bool,
    perf_bench: bool,
    project_path: Option<PathBuf>,
}

fn parse_launch_args(args: &[String]) -> LaunchArgs {
    let mut force_hud = false;
    let mut force_editor = false;
    let mut demo_mode = false;
    let mut perf_bench = false;
    let mut project_path: Option<PathBuf> = None;

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--hud" => force_hud = true,
            "--editor" => force_editor = true,
            "--demo" => demo_mode = true,
            "--perf-bench" => perf_bench = true,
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
        project_path,
    }
}

fn should_start_hud(parsed: &LaunchArgs) -> bool {
    if parsed.force_hud {
        return true;
    }
    if parsed.force_editor || parsed.demo_mode || parsed.perf_bench || parsed.project_path.is_some()
    {
        return false;
    }
    // Default no-arg startup opens the floating HUD recording bar.
    true
}

fn default_projects_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir)
        .join("openscreen")
}

fn load_most_recent_real_project(projects_root: &Path) -> Option<AxcutDocument> {
    let store = ProjectStore::new(projects_root.to_path_buf());
    let list = store.list_projects().ok()?;
    let latest = list.first()?;
    store.get_project(&latest.id).ok()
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
    });
    doc
}

fn main() -> glib::ExitCode {
    let raw_args: Vec<String> = std::env::args().collect();
    let launch = parse_launch_args(&raw_args);
    let start_hud = should_start_hud(&launch);

    let app = adw::Application::builder()
        .application_id("com.getopenscreen.OpenScreen")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();

    app.connect_activate(move |app| {
        // Apply v4.css Dark theme CSS immediately so HUD & Editor share identical styling
        let tokens = apply_adwaita_theme(ThemeMode::Dark);
        let css = gtk4::CssProvider::new();
        css.load_from_string(&tokens.to_gtk_css());
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &css,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let projects_root = default_projects_dir();
        let config_dir = default_app_config_dir();
        let initial_doc = if let Some(path) = launch.project_path.as_deref() {
            std::fs::read_to_string(path)
                .ok()
                .and_then(|raw| parse_document_file(&raw).ok())
        } else if launch.demo_mode {
            Some(create_opt_in_demo_document())
        } else {
            load_most_recent_real_project(&projects_root)
        };

        // Shared slots between HUD, Editor, Tray, and Global Shortcuts
        let editor_slot: Rc<RefCell<Option<Rc<OpenScreenAppWindow>>>> = Rc::new(RefCell::new(None));
        let hud_slot: Rc<RefCell<Option<Rc<HudWindowWidget>>>> = Rc::new(RefCell::new(None));
        let tray_state = Arc::new(Mutex::new(TrayState::default()));

        // Start StatusNotifierItem D-Bus tray + GlobalShortcuts portal on background threads
        let (tray_tx, tray_rx) = mpsc::channel::<TrayAction>();
        {
            let ts = Arc::clone(&tray_state);
            let tx = tray_tx.clone();
            std::thread::spawn(move || {
                let _conn = pollster::block_on(start_status_notifier_item(ts, tx));
                loop {
                    std::thread::sleep(Duration::from_secs(60));
                }
            });
        }
        let (shortcut_tx, shortcut_rx) = mpsc::channel::<String>();
        {
            std::thread::spawn(move || {
                let specs = default_openscreen_shortcuts();
                let _ = pollster::block_on(bind_global_shortcuts_portal(&specs, move |id| {
                    let _ = shortcut_tx.send(id);
                }));
            });
        }

        // Helper to show or build Studio window
        let open_studio: Rc<dyn Fn(Option<AxcutDocument>)> = {
            let app_ref = app.clone();
            let ed_slot = Rc::clone(&editor_slot);
            let h_slot = Rc::clone(&hud_slot);
            let root_ref = projects_root.clone();
            Rc::new(move |override_doc: Option<AxcutDocument>| {
                if let Some(existing) = ed_slot.borrow().as_ref() {
                    if let Some(new_doc) = override_doc {
                        *existing.doc.borrow_mut() = new_doc;
                        (existing.on_doc_changed)();
                    }
                    existing.window.present();
                    return;
                }
                let doc_to_use = override_doc.or_else(|| load_most_recent_real_project(&root_ref));
                let h_slot_for_rec = Rc::clone(&h_slot);
                let win = OpenScreenAppWindow::build_with_hud_launcher(
                    &app_ref,
                    doc_to_use,
                    root_ref.clone(),
                    Rc::new(move |append_to_current| {
                        if let Some(hud) = h_slot_for_rec.borrow().as_ref() {
                            hud.set_add_to_current_project(append_to_current);
                            hud.restore_wayland_safe();
                        }
                    }),
                );
                win.window.present();
                *ed_slot.borrow_mut() = Some(win);
            })
        };

        // Construct floating HUD widget (always available for Record mode & default startup)
        let hud = Rc::new(HudWindowWidget::build(
            app,
            &LocaleCatalog::load_default("en"),
            HudOptions {
                config_dir,
                add_to_current_project: false,
                on_open_studio: {
                    let open_fn = Rc::clone(&open_studio);
                    let init = initial_doc.clone();
                    Rc::new(move || open_fn(init.clone()))
                },
                on_toggle_record: {
                    let ts = Arc::clone(&tray_state);
                    Rc::new(move |recording| {
                        let mut guard = ts.lock().expect("tray state");
                        guard.recording = recording;
                        guard.title = if recording {
                            "Recording: Screen".to_string()
                        } else {
                            "OpenScreen".to_string()
                        };
                    })
                },
                on_recording_finished: {
                    let ed_slot = Rc::clone(&editor_slot);
                    let open_fn = Rc::clone(&open_studio);
                    let root_ref = projects_root.clone();
                    Rc::new(move |rec, add_to_current| {
                        if add_to_current {
                            if let Some(ed) = ed_slot.borrow().as_ref() {
                                ed.append_finished_recording(&rec);
                                return;
                            }
                        }
                        let store = ProjectStore::new(root_ref.clone());
                        if let Ok((saved_doc, _path)) =
                            create_and_save_project_from_recording(&store, &rec)
                        {
                            open_fn(Some(saved_doc));
                        }
                    })
                },
                on_locale_changed: Rc::new(|_| {}),
                on_quit: {
                    let app_ref = app.clone();
                    Rc::new(move || app_ref.quit())
                },
            },
        ));
        *hud_slot.borrow_mut() = Some(Rc::clone(&hud));

        // Poll Tray & GlobalShortcuts notifications cleanly on GTK main loop
        {
            let ed_slot = Rc::clone(&editor_slot);
            let h_slot = Rc::clone(&hud_slot);
            glib::timeout_add_local(Duration::from_millis(100), move || {
                while let Ok(act) = tray_rx.try_recv() {
                    match act {
                        TrayAction::Activate | TrayAction::ContextMenu(_, _) => {
                            if let Some(ed) = ed_slot.borrow().as_ref() {
                                if ed.window.is_visible() {
                                    ed.window.present();
                                    continue;
                                }
                            }
                            if let Some(h) = h_slot.borrow().as_ref() {
                                h.restore_wayland_safe();
                            }
                        }
                        TrayAction::StopRecording => {
                            if let Some(h) = h_slot.borrow().as_ref() {
                                h.record_btn.emit_clicked();
                            }
                        }
                    }
                }
                while let Ok(sc_id) = shortcut_rx.try_recv() {
                    match sc_id.as_str() {
                        "open-app" => {
                            if let Some(ed) = ed_slot.borrow().as_ref() {
                                if ed.window.is_visible() {
                                    ed.window.present();
                                    continue;
                                }
                            }
                            if let Some(h) = h_slot.borrow().as_ref() {
                                h.restore_wayland_safe();
                            }
                        }
                        "toggle-record" => {
                            if let Some(h) = h_slot.borrow().as_ref() {
                                h.record_btn.emit_clicked();
                            }
                        }
                        _ => {}
                    }
                }
                glib::ControlFlow::Continue
            });
        }

        if start_hud {
            hud.window.present();
        } else {
            open_studio(initial_doc.clone());
            if launch.perf_bench {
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

    app.run_with_args(&[] as &[&str])
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(proj.project_path, Some(PathBuf::from("/tmp/test.openscreen")));

        let forced_hud = parse_launch_args(&["openscreen-linux".into(), "--hud".into()]);
        assert!(should_start_hud(&forced_hud));
    }
}
