#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! Native Windows desktop application (`openscreen-win.exe`).
//!
//! Usage:
//! - `openscreen-win` (no args) — starts in the floating click-through HUD recording bar (matching v2.5.0)
//! - `openscreen-win [--project] <project.openscreen>` — opens that project directly in the Studio Editor
//! - `--transcript` — open the editor with the Transcript inspector selected
//! - `openscreen-win --editor` — opens the Studio Editor directly on the most recent real project or empty workspace
//! - `openscreen-win --hud` — explicitly launches in floating HUD recording bar mode
//! - `openscreen-win --smoke-offscreen [--theme dark|light] [--locale ar]` — runs the GPU/UIA/Audio
//!   offscreen verification pass and prints JSON diagnostics without opening a GUI window.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use openscreen_core::document::{create_empty_document, AxcutDocument};
use openscreen_core::store::{next_unique_id, ProjectStore};
use openscreen_win::capture::utc_iso_now;
use openscreen_win::recordings_store::default_recordings_dir;
use openscreen_win::settings_store::default_app_config_dir;
use openscreen_win::theme::{resolve_locale_bundle, ThemeMode};
use openscreen_win::ui_model::{
    build_uia_tree, compute_editor_layout, create_demo_project_document,
    load_document_any_version, EditorPilotState,
};

struct CliArgs {
    smoke_offscreen: bool,
    start_hud_only: bool,
    transcript: bool,
    demo_mode: bool,
    disable_content_protection: bool,
    project_file: Option<PathBuf>,
    projects_dir: Option<PathBuf>,
    locales_dir: Option<PathBuf>,
    export_out: Option<PathBuf>,
    theme: ThemeMode,
    locale: String,
}

fn parse_args() -> CliArgs {
    let mut smoke_offscreen = false;
    let mut explicit_hud = false;
    let mut explicit_editor = false;
    let mut transcript = false;
    let mut demo_mode = false;
    let mut disable_content_protection = false;
    let mut project_file: Option<PathBuf> = None;
    let mut projects_dir: Option<PathBuf> = None;
    let mut locales_dir: Option<PathBuf> = None;
    let mut export_out: Option<PathBuf> = None;
    let mut theme = ThemeMode::Dark;
    let mut locale = "en".to_string();

    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--smoke-offscreen" => smoke_offscreen = true,
            "--hud" => explicit_hud = true,
            "--editor" => explicit_editor = true,
            "--transcript" => {
                explicit_editor = true;
                transcript = true;
            }
            "--demo" => demo_mode = true,
            "--disable-content-protection" => disable_content_protection = true,
            "--project" => project_file = it.next().map(PathBuf::from),
            "--projects-dir" => projects_dir = it.next().map(PathBuf::from),
            "--locales-dir" => locales_dir = it.next().map(PathBuf::from),
            "--export-out" => export_out = it.next().map(PathBuf::from),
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

    // Default v2.5.0 startup parity: launch directly in the floating HUD recording bar
    // unless a project file, `--editor`, `--demo`, or `--smoke-offscreen` was requested.
    let start_hud_only = explicit_hud
        || !(explicit_editor || project_file.is_some() || demo_mode || smoke_offscreen);

    CliArgs {
        smoke_offscreen,
        start_hud_only,
        transcript,
        demo_mode,
        disable_content_protection,
        project_file,
        projects_dir,
        locales_dir,
        export_out,
        theme,
        locale,
    }
}

/// Find the most recently modified real `.openscreen` project file in `dir` whose primary video exists.
fn load_most_recent_real_project(dir: &Path) -> Option<(AxcutDocument, PathBuf)> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let is_proj = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("openscreen"));
        if !is_proj {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        candidates.push((mtime, p));
    }
    candidates.sort_by_key(|b| std::cmp::Reverse(b.0));
    for (_, path) in candidates {
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let fallback_title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Opened Project");
        let Ok(doc) = load_document_any_version(&raw, fallback_title) else {
            continue;
        };
        // Only auto-reopen real projects whose referenced media still exists on disk.
        let has_real_asset = doc.assets.iter().any(|a| {
            let trimmed = a.original_path.trim();
            !trimmed.is_empty() && Path::new(trimmed).is_file()
        });
        if has_real_asset {
            return Some((doc, path));
        }
    }
    None
}

fn load_initial_document(
    project_file: Option<&PathBuf>,
    projects_dir: Option<&PathBuf>,
    demo_mode: bool,
) -> (AxcutDocument, Option<PathBuf>) {
    if let Some(file) = project_file {
        if let Ok(raw) = std::fs::read_to_string(file) {
            let fallback_title = file
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Opened Project");
            match load_document_any_version(&raw, fallback_title) {
                Ok(doc) => return (doc, Some(file.clone())),
                Err(err) => {
                    eprintln!("[openscreen-win] failed to load {}: {err:#}", file.display());
                }
            }
        }
    }
    if let Some(dir) = projects_dir {
        let store = ProjectStore::new(dir);
        if let Ok(list) = store.list_projects() {
            if let Some(first) = list.first() {
                if let Ok(doc) = store.get_project(&first.id) {
                    return (doc, None);
                }
            }
        }
        if let Some((doc, path)) = load_most_recent_real_project(dir) {
            return (doc, Some(path));
        }
    }
    if demo_mode {
        return (create_demo_project_document(), None);
    }
    // Check default recordings directory for the most recent real recording project;
    // otherwise open a clean empty workspace (NEVER a fake hardcoded demo project).
    let rec_dir = default_recordings_dir(&default_app_config_dir());
    if let Some((doc, path)) = load_most_recent_real_project(&rec_dir) {
        return (doc, Some(path));
    }
    (
        create_empty_document(next_unique_id("proj"), "Untitled Project", utc_iso_now()),
        None,
    )
}

#[cfg(windows)]
fn run_windows_app() -> anyhow::Result<()> {
    use openscreen_win::audio_wasapi::{wasapi::WasapiOutputEngine, SharedAudioMixerState};
    use openscreen_win::win_gpu::ZeroCopyGpuPipeline;
    use openscreen_win::win_shell::Win32PilotSession;
    use std::sync::{Arc, Mutex};

    let _ = openscreen_win::settings_store::ensure_onnx_runtime_env();
    let args = parse_args();
    let _single_instance = if !args.smoke_offscreen {
        match openscreen_win::win_shell::acquire_single_instance(
            &default_app_config_dir(),
            args.project_file.as_deref(),
        ) {
            Some(guard) => Some(guard),
            None => {
                eprintln!("[single-instance] Existing OpenScreen instance focused; exiting.");
                return Ok(());
            }
        }
    } else {
        None
    };
    let (doc, resolved_project_path) = load_initial_document(
        args.project_file.as_ref(),
        args.projects_dir.as_ref(),
        args.demo_mode || args.smoke_offscreen,
    );
    let bundle = resolve_locale_bundle(args.locales_dir.as_deref(), &args.locale);
    let loaded_strings = bundle.strings.len();

    let mut state = EditorPilotState::with_bundle(doc.clone(), args.theme, bundle);
    state.project_path = resolved_project_path;
    state.projects_dir_override = args.projects_dir.clone();
    state.default_export_out = args.export_out.clone();
    if args.transcript {
        state.mode = openscreen_win::ui_model::EditorWorkspaceMode::Edit;
        state.inspector_open = true;
        state.facet = openscreen_win::ui_model::InspectorFacet::Transcript;
        state.transcript_subtab = openscreen_win::ui_model::TranscriptSubtab::Transcript;
        state.selected_id = None;
    }

    if args.smoke_offscreen {
        // Re-attach to an interactive parent console in release GUI builds so CLI diagnostics stay visible.
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        extern "system" {
            fn AttachConsole(dw_process_id: u32) -> i32;
        }
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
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
                "localeStringsCount": loaded_strings,
            })
        );
        return Ok(());
    }

    let audio_state = Arc::new(Mutex::new(SharedAudioMixerState::new(doc.clone(), 48_000)));
    if let Ok(mut guard) = audio_state.lock() {
        guard.clock.mute_recording = state.mute_recording;
        guard.output_gain_linear = state.output_gain_linear();
    }
    openscreen_win::audio_wasapi::spawn_decode_audio_for_doc(&doc, &audio_state, true);
    let _wasapi = match WasapiOutputEngine::start(Arc::clone(&audio_state)) {
        Ok(eng) => Some(eng),
        Err(err) => {
            eprintln!("[audio] WasapiOutputEngine::start failed (falling back to wall clock): {err:#}");
            None
        }
    };
    let mut session = Win32PilotSession::create(
        state,
        audio_state,
        1440,
        900,
        args.start_hud_only,
        args.disable_content_protection,
    )?;
    session.run_event_loop()
}

#[cfg(not(windows))]
fn run_windows_app() -> anyhow::Result<()> {
    let _ = openscreen_win::settings_store::ensure_onnx_runtime_env();
    let args = parse_args();
    let (doc, _) = load_initial_document(
        args.project_file.as_ref(),
        args.projects_dir.as_ref(),
        args.demo_mode || args.smoke_offscreen,
    );
    let bundle = resolve_locale_bundle(args.locales_dir.as_deref(), &args.locale);
    let state = EditorPilotState::with_bundle(doc, args.theme, bundle);
    let layout = compute_editor_layout(&state, 1440.0, 900.0);
    let uia = build_uia_tree(&state, &layout);
    eprintln!(
        "openscreen-win: Win32/D3D11 UI is Windows-only (UIA contract `{}` ready).",
        uia.automation_id
    );
    Ok(())
}

fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        let bt = std::backtrace::Backtrace::force_capture();
        let entry = format!(
            "[{}] PANIC at {loc}: {payload}\n{bt}\n---\n",
            utc_iso_now()
        );
        eprintln!("{entry}");
        let log_dir = default_app_config_dir().join("logs");
        if std::fs::create_dir_all(&log_dir).is_ok() {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_dir.join("native-panic.log"))
            {
                let _ = f.write_all(entry.as_bytes());
            }
        }
        prev(info);
    }));
}

fn main() -> ExitCode {
    // The portable Windows distribution keeps the bundled fonts beside the executable.
    // Configure the compositor before the first worker or graphics device starts.
    if std::env::var_os("OPENSCREEN_FONTS_DIR").is_none() {
        if let Some(dir) = std::env::current_exe().ok().and_then(|exe| {
            exe.parent().map(|root| root.join("public").join("fonts"))
        }).filter(|dir| dir.is_dir()) {
            std::env::set_var("OPENSCREEN_FONTS_DIR", dir);
        }
    }
    install_panic_hook();
    match run_windows_app() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("openscreen-win error: {err:#}");
            ExitCode::FAILURE
        }
    }
}
