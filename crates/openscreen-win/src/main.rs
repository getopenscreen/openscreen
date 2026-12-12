//! Native Windows desktop application (`openscreen-win.exe`).
//!
//! Usage:
//! - `openscreen-win` — launches the Win32 + DirectComposition + Direct2D + DirectWrite + WASAPI editor
//! - `openscreen-win --smoke-offscreen [--theme dark|light] [--locale ar]` — runs the GPU/UIA/Audio
//!   offscreen verification pass and prints JSON diagnostics without opening a GUI window.

use std::path::PathBuf;
use std::process::ExitCode;

use openscreen_core::document::{create_empty_document, AxcutDocument};
use openscreen_core::store::ProjectStore;
use openscreen_win::theme::{LocaleBundle, ThemeMode};
use openscreen_win::ui_model::{build_uia_tree, compute_editor_layout, EditorPilotState};

fn parse_args() -> (bool, Option<PathBuf>, Option<PathBuf>, ThemeMode, String) {
    let mut smoke_offscreen = false;
    let mut projects_dir: Option<PathBuf> = None;
    let mut locales_dir: Option<PathBuf> = None;
    let mut theme = ThemeMode::Dark;
    let mut locale = "en".to_string();

    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--smoke-offscreen" => smoke_offscreen = true,
            "--projects-dir" => projects_dir = it.next().map(PathBuf::from),
            "--locales-dir" => locales_dir = it.next().map(PathBuf::from),
            "--theme" => {
                if let Some(t) = it.next() {
                    theme = if t.eq_ignore_ascii_case("light") {
                        ThemeMode::Light
                    } else {
                        ThemeMode::Dark
                    };
                }
            }
            "--locale" => {
                if let Some(l) = it.next() {
                    locale = l;
                }
            }
            _ => {}
        }
    }
    (smoke_offscreen, projects_dir, locales_dir, theme, locale)
}

fn load_initial_document(projects_dir: Option<&PathBuf>) -> AxcutDocument {
    if let Some(dir) = projects_dir {
        let store = ProjectStore::new(dir);
        if let Ok(list) = store.list_projects() {
            if let Some(first) = list.first() {
                if let Ok(doc) = store.get_project(&first.id) {
                    return doc;
                }
            }
        }
    }
    create_empty_document("win_native_demo", "OpenScreen Native", "2026-12-12T00:00:00Z")
}

#[cfg(windows)]
fn run_windows_app() -> anyhow::Result<()> {
    use std::sync::{Arc, Mutex};
    use openscreen_win::audio_wasapi::{wasapi::WasapiOutputEngine, SharedAudioMixerState};
    use openscreen_win::win_gpu::ZeroCopyGpuPipeline;
    use openscreen_win::win_shell::Win32PilotSession;

    let (smoke_offscreen, projects_dir, locales_dir, theme, locale) = parse_args();
    let doc = load_initial_document(projects_dir.as_ref());
    if let Some(loc_dir) = locales_dir {
        let _bundle = LocaleBundle::load_from_dir(&loc_dir, &locale);
    }

    let state = EditorPilotState::new(doc.clone(), theme, locale.clone());

    if smoke_offscreen {
        let gpu = ZeroCopyGpuPipeline::new()?;
        let summary = gpu.run_offscreen_smoke(&state)?;
        let layout = compute_editor_layout(&state, 1280.0, 720.0);
        let uia = build_uia_tree(&state, &layout);
        println!(
            "{}",
            serde_json::json!({
                "mode": "smoke-offscreen",
                "width": summary.width,
                "height": summary.height,
                "zeroCopyValid": summary.zero_copy_valid,
                "usedWarpFallback": summary.used_warp_fallback,
                "uiaRoot": uia.automation_id,
                "locale": locale,
            })
        );
        return Ok(());
    }

    let audio_state = Arc::new(Mutex::new(SharedAudioMixerState::new(doc, 48_000)));
    let _wasapi = WasapiOutputEngine::start(Arc::clone(&audio_state)).ok();
    let mut session = Win32PilotSession::create(state, audio_state, 1280, 720)?;
    session.run_event_loop()
}

#[cfg(not(windows))]
fn run_windows_app() -> anyhow::Result<()> {
    let (_smoke, projects_dir, locales_dir, theme, locale) = parse_args();
    let doc = load_initial_document(projects_dir.as_ref());
    if let Some(loc_dir) = locales_dir {
        let _bundle = LocaleBundle::load_from_dir(&loc_dir, &locale);
    }
    let state = EditorPilotState::new(doc, theme, locale);
    let layout = compute_editor_layout(&state, 1280.0, 720.0);
    let uia = build_uia_tree(&state, &layout);
    eprintln!(
        "openscreen-win: Win32/D3D11 UI is Windows-only (UIA contract `{}` ready).",
        uia.automation_id
    );
    Ok(())
}

fn main() -> ExitCode {
    match run_windows_app() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("openscreen-win error: {err:#}");
            ExitCode::FAILURE
        }
    }
}
