//! Native Windows desktop application (`openscreen-win.exe`).
//!
//! Usage:
//! - `openscreen-win [project.openscreen]` — launches the Win32 + DirectComposition + Direct2D + DirectWrite + WASAPI editor
//! - `openscreen-win --hud` — launches in click-through HUD recording bar mode (`Ctrl+Shift+O` / tray opens Editor)
//! - `openscreen-win --smoke-offscreen [--theme dark|light] [--locale ar]` — runs the GPU/UIA/Audio
//!   offscreen verification pass and prints JSON diagnostics without opening a GUI window.

use std::path::PathBuf;
use std::process::ExitCode;

use openscreen_core::document::{create_empty_document, parse_document_file, AxcutDocument};
use openscreen_core::store::ProjectStore;
use openscreen_win::theme::{LocaleBundle, ThemeMode};
use openscreen_win::ui_model::{build_uia_tree, compute_editor_layout, EditorPilotState};

struct CliArgs {
    smoke_offscreen: bool,
    start_hud_only: bool,
    project_file: Option<PathBuf>,
    projects_dir: Option<PathBuf>,
    locales_dir: Option<PathBuf>,
    theme: ThemeMode,
    locale: String,
}

fn parse_args() -> CliArgs {
    let mut smoke_offscreen = false;
    let mut start_hud_only = false;
    let mut project_file: Option<PathBuf> = None;
    let mut projects_dir: Option<PathBuf> = None;
    let mut locales_dir: Option<PathBuf> = None;
    let mut theme = ThemeMode::Dark;
    let mut locale = "en".to_string();

    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--smoke-offscreen" => smoke_offscreen = true,
            "--hud" => start_hud_only = true,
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
            other if !other.starts_with('-') && project_file.is_none() => {
                project_file = Some(PathBuf::from(other));
            }
            _ => {}
        }
    }
    CliArgs {
        smoke_offscreen,
        start_hud_only,
        project_file,
        projects_dir,
        locales_dir,
        theme,
        locale,
    }
}

fn load_initial_document(
    project_file: Option<&PathBuf>,
    projects_dir: Option<&PathBuf>,
) -> AxcutDocument {
    if let Some(file) = project_file {
        if let Ok(raw) = std::fs::read_to_string(file) {
            if let Ok(doc) = parse_document_file(&raw) {
                return doc;
            }
        }
    }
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

fn resolve_locale_bundle(locales_dir: Option<&PathBuf>, locale: &str) -> LocaleBundle {
    if let Some(dir) = locales_dir {
        if dir.is_dir() {
            return LocaleBundle::load_from_dir(dir, locale);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let packaged = dir.join("locales");
            if packaged.is_dir() {
                return LocaleBundle::load_from_dir(&packaged, locale);
            }
        }
    }
    let repo_locales = PathBuf::from("src/i18n/locales");
    if repo_locales.is_dir() {
        return LocaleBundle::load_from_dir(&repo_locales, locale);
    }
    LocaleBundle {
        locale: locale.to_string(),
        rtl: openscreen_win::theme::is_rtl_locale(locale),
        strings: Default::default(),
    }
}

#[cfg(windows)]
fn run_windows_app() -> anyhow::Result<()> {
    use std::sync::{Arc, Mutex};
    use openscreen_win::audio_wasapi::{wasapi::WasapiOutputEngine, SharedAudioMixerState};
    use openscreen_win::win_gpu::ZeroCopyGpuPipeline;
    use openscreen_win::win_shell::Win32PilotSession;

    let args = parse_args();
    let doc = load_initial_document(args.project_file.as_ref(), args.projects_dir.as_ref());
    let bundle = resolve_locale_bundle(args.locales_dir.as_ref(), &args.locale);

    let state = EditorPilotState::new(doc.clone(), args.theme, args.locale.clone());

    if args.smoke_offscreen {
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
                "locale": args.locale,
                "localeStringsCount": bundle.strings.len(),
            })
        );
        return Ok(());
    }

    let audio_state = Arc::new(Mutex::new(SharedAudioMixerState::new(doc, 48_000)));
    let _wasapi = WasapiOutputEngine::start(Arc::clone(&audio_state)).ok();
    let mut session =
        Win32PilotSession::create(state, audio_state, 1280, 720, args.start_hud_only)?;
    session.run_event_loop()
}

#[cfg(not(windows))]
fn run_windows_app() -> anyhow::Result<()> {
    let args = parse_args();
    let doc = load_initial_document(args.project_file.as_ref(), args.projects_dir.as_ref());
    let _bundle = resolve_locale_bundle(args.locales_dir.as_ref(), &args.locale);
    let state = EditorPilotState::new(doc, args.theme, args.locale);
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
