//! Binary entry point for `openscreen-linux` (`com.getopenscreen.OpenScreen`).

use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use libadwaita as adw;
use openscreen_core::document::parse_document_file;

use openscreen_linux::widgets::app::OpenScreenAppWindow;
use openscreen_linux::widgets::hud::HudWindowWidget;

fn default_projects_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir)
        .join("openscreen")
}

fn main() -> gtk4::glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let show_hud = args.iter().any(|a| a == "--hud");
    let project_arg = args.iter().skip(1).find(|a| !a.starts_with("--")).cloned();

    let app = adw::Application::builder()
        .application_id("com.getopenscreen.OpenScreen")
        .build();

    app.connect_activate(move |app| {
        let initial_doc = project_arg
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|raw| parse_document_file(&raw).ok());

        let projects_root = default_projects_dir();
        if show_hud {
            let app_clone = app.clone();
            let root_clone = projects_root.clone();
            let doc_clone = initial_doc.clone();
            let hud = HudWindowWidget::new(
                app,
                &openscreen_linux::i18n::LocaleCatalog::load_default("en"),
                Rc::new(move || {
                    let win = OpenScreenAppWindow::build(
                        &app_clone,
                        doc_clone.clone(),
                        root_clone.clone(),
                    );
                    win.window.present();
                }),
                Rc::new(|_recording| {}),
            );
            hud.window.present();
        } else {
            let win = OpenScreenAppWindow::build(app, initial_doc.clone(), projects_root);
            win.window.present();
        }
    });

    app.run_with_args(&[] as &[&str])
}
