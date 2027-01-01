//! Native Libadwaita Dialogs matching V3 cross-OS parity:
//! - Unified 6-Tab **Settings** dialog (`ACP Harness` | `MCP` | `Transcription` | `Voice, Lip-Sync & Translation` | `Sharing` | `Hotkeys`):
//!   - **MCP**: Enable, Allow edits, Port + Apply, Reveal/Copy/Regenerate token, Copy Claude & Codex snippets.
//!   - **Chat AI (ACP)**: OpenCode featured card (`Use my fal.ai key` + opt-in `Install OpenCode`),
//!     Claude Code, Codex, Antigravity, DeepSeek Harness, Custom ACP (command + args), opt-in
//!     `Browse ACP Registry`, Flatpak/Snap sandbox warning + Live MCP HTTP snippet copy, `Check again`,
//!     and `Allow OpenScreen edits` toggle.
//!   - **Transcription**: Auto-transcribe switch, full Whisper Model Manager (`tiny`, `base`, `small`,
//!     `medium`, `large-v3-turbo`) with installed state & disk size, background Download + live progress
//!     + Cancel, Activate, Delete, 102-language Whisper dropdown, Custom Vocabulary input, runtime probe.
//!   - **Voice & Lip-Sync**: inline 10 s video/voice reference capture, `fal.ai` key Save/Clear,
//!     Voice model, Lip-Sync video model, Resolution (`480p`/`720p`/`1080p`), Sync Mode
//!     (`Bounce`/`Loop`/`Cut off`), and Reset Cloned Voice.
//!   - **Sharing**: Linked Google Drive / YouTube (Unlisted) status, Linux Secret Service privacy note,
//!     Unlink & remote revoke (`disconnect_and_revoke_google_account`), Google permissions link, and
//!     optional Google OAuth Desktop JSON importer.
//!   - **Hotkeys**: Global recording hotkeys & editor shortcuts with conflict detection and Reset.
//! - **Export & Share Dialog** (Option C v5): MP4 & GIF configuration, smart `ExportRenderFingerprint`
//!   cache banner, 1-row direct footer (`Cancel` | `Copy (Ctrl+V)`, `Google Drive`, feature-gated
//!   `YouTube (Unlisted)`, `Export MP4/GIF`), and unified centered floating progress/result overlay.
//! - **Edit Clip Dialog** with multi-clip switcher, interactive crop frame drag, aspect ratio presets,
//!   instant `0°`/`180°` preview flip, live preview **Play / Pause** playback & scrubber, trim In/Out
//!   controls, and Undo history.
//! - **Keyboard Shortcuts** dialog backed by `ShortcutMap` with draft Cancel/Save, fixed-shortcut
//!   guard, configurable conflict **Swap** banner, per-row Reset button, and full `FIXED_SHORTCUTS`.
//! - **Manage Recordings & Diagnostics ZIP** dialog backed by `scan_managed_recordings` with Change /
//!   Reset / Open folder, Refresh, Select Unused, Select All, and Trash confirmation dialog.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk4::gdk;
use libadwaita as adw;
use openscreen_acp::RegistryAgentSpec;
use openscreen_app::acp_runtime::{
    detect_harnesses_for_app, fetch_registry_catalog, install_managed_opencode, load_acp_config,
    save_acp_config, AcpDetectionSnapshot,
};
use openscreen_app::avatar_store;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::mcp_runtime::{
    claude_code_command, codex_command, load_or_create_mcp_token, mask_token, regenerate_mcp_token,
    McpRuntimeController,
};
use openscreen_app::recordings_store::{
    build_diagnostics_zip_from_snapshot, default_recordings_dir, format_bytes_human,
    scan_managed_recordings, DiagnosticsSnapshot, ManagedRecordingBundle,
};
use openscreen_app::settings_store::{
    self, default_app_config_dir, default_stt_models_dir, delete_whisper_model_by_index,
    download_whisper_model_by_index, load_persisted_settings, offers_star_prompt,
    probe_stt_runtime, save_persisted_settings, tts_secret_account, PersistedNativeSettings,
    FAL_LIPSYNC_MODES, FAL_VIDEO_MODELS, FAL_VIDEO_RESOLUTIONS, FAL_VOICE_MODELS,
};
use openscreen_app::sharing::{
    build_youtube_description, default_quick_export_path, disconnect_and_revoke_google_account,
    disconnect_google_account, is_provider_connected, is_youtube_share_enabled,
    missing_google_oauth_client_message, open_url_in_system_browser,
    parse_google_oauth_client_json, publish_export, resolve_google_oauth_client, ExportDestination,
    GoogleOAuthClientConfig, ShareEndpoints, ShareOutcome, ShareProgress, ShareProvider,
    ShareRequest, ALL_GOOGLE_SHARE_VAULT_KEYS, GOOGLE_OAUTH_CLIENT_FILE,
};
use openscreen_app::shortcuts_store::{
    KeyCode, ShortcutActionId, ShortcutBinding, ShortcutMap, ShortcutRebindError, FIXED_SHORTCUTS,
};
use openscreen_core::commands::CommandHistory;
use openscreen_core::document::{AxcutClipCropRegion, AxcutDocument};
use openscreen_core::keystrokes::keystrokes_sidecar_path;
use openscreen_core::markers::markers_sidecar_path;
use openscreen_core::secrets::{InMemorySecretStore, SecretStore, SecretString};
use openscreen_core::stt::{
    resolve_model_paths, WhisperCatalogEntry, SILERO_VAD_MODEL, WHISPER_DOWNLOAD_CATALOG,
    WHISPER_LANGUAGES, WHISPER_MODEL,
};

use crate::acp_ui::{
    build_live_mcp_http_snippet, build_sandbox_warning_text, format_custom_args,
    harness_display_label, map_harness_entry_to_view_model, parse_custom_args, HarnessBadgeKind,
};
use crate::ai_client::has_fal_api_key;

use crate::audio::LiveAudioWorker;
use crate::capture::resolve_effective_recordings_dir;
use crate::desktop::{notify_global_shortcuts_updated, set_global_shortcuts_suspended};
use crate::exporter::{
    dimensions_for, execute_native_export_with_stats, gif_dimensions_for, ExportFormat,
    ExportSessionGuard,
};
use crate::gpu_surface::paint_clip_frame;
use crate::i18n::LocaleCatalog;
use crate::icons::lucide_image;

#[derive(Debug, Clone, Copy, PartialEq)]
enum TrimGrip {
    Start,
    End,
}

/// The edge of the kept range within reach of `x`, the nearest one when both are.
fn trim_grip_at(x: f64, start: f64, end: f64) -> Option<TrimGrip> {
    let (to_start, to_end) = ((x - start).abs(), (x - end).abs());
    if to_start.min(to_end) > 8.0 {
        None
    } else if to_start < to_end {
        Some(TrimGrip::Start)
    } else {
        Some(TrimGrip::End)
    }
}
use crate::secrets_linux::{LinuxPreferencesBundle, LinuxSecretServiceStore};
use crate::theme::{apply_interactive_cursors, build_help_popover_button, mark_custom_cursor};
use crate::ui_state::{
    apply_clip_edit_with_history, display_crop, remove_legacy_editor_field,
    set_legacy_editor_field, ExportDialogState, UiExportQuality, UiGifSize, UiVideoCodec,
    FULL_FRAME,
};
use crate::video_player::{AsyncVideoDecodeWorker, DecodedFrame};
use crate::widgets::project_dialogs::move_to_trash;

type VoidCallback = Rc<dyn Fn()>;
type RebuildSlot = Rc<RefCell<Option<VoidCallback>>>;

/// Keep out-of-order frame callbacks from moving the bar backwards.
/// Only the worker's successful completion can report 100%.
fn render_progress_pct(previous: u8, frames: u64, total: u64) -> u8 {
    let calculated = frames.saturating_mul(100) / total.max(1);
    previous.max(calculated.min(99) as u8)
}

const OPENSCREEN_REPO_URL: &str = "https://github.com/getopenscreen/openscreen";

/// `HH:MM:SS` duration formatter matching v2.5 `ExportDialog.tsx:73-79`.
pub fn format_hms(total_seconds: f64) -> String {
    let s = if total_seconds.is_finite() {
        total_seconds.max(0.0).round() as u64
    } else {
        0
    };
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    format!("{h:02}:{m:02}:{sec:02}")
}

fn format_export_recap(
    video_duration_s: f64,
    wall_s: f64,
    of_phrase: &str,
) -> String {
    format!(
        "{} {of_phrase} {}",
        format_hms(video_duration_s),
        format_hms(wall_s)
    )
}

fn format_export_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn format_export_recap_with_size(
    video_duration_s: f64,
    wall_s: f64,
    file_size_bytes: Option<u64>,
    of_phrase: &str,
) -> String {
    let base = format_export_recap(video_duration_s, wall_s, of_phrase);
    match file_size_bytes.filter(|&sz| sz > 0) {
        Some(sz) => format!("{base} · {}", format_export_file_size(sz)),
        None => base,
    }
}

fn open_path_with_xdg(path: &Path) {
    let _ = Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn open_external_url_xdg(url: &str) {
    let _ = Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Reveal an exported file inside its containing folder via the shared SSOT helper (`#1817`).
fn reveal_file_in_folder(path: &Path) {
    let target = path.to_path_buf();
    std::thread::spawn(move || {
        let _ = openscreen_app::file_actions::reveal_in_folder(&target);
    });
}

fn record_successful_export_and_check_star_prompt(config_dir: &Path) -> bool {
    let mut settings = load_persisted_settings(config_dir);
    settings.successful_exports = settings.successful_exports.saturating_add(1);
    let _ = save_persisted_settings(config_dir, &settings);
    offers_star_prompt(settings.successful_exports, settings.star_prompt_dismissed, false)
}

fn dismiss_star_prompt(config_dir: &Path) {
    let mut settings = load_persisted_settings(config_dir);
    settings.star_prompt_dismissed = true;
    let _ = save_persisted_settings(config_dir, &settings);
}

fn copy_to_clipboard(text: &str) -> bool {
    if let Some(display) = gdk::Display::default() {
        display.clipboard().set_text(text);
        true
    } else {
        false
    }
}

/// Copy a local video/GIF file onto the Linux OS clipboard (`text/uri-list` +
/// `x-special/gnome-copied-files`) so users can paste it directly (`Ctrl+V`) into
/// Slack, Discord, Mail, GitHub, Nautilus, Dolphin, etc.
pub fn copy_file_to_clipboard(path: &Path) -> bool {
    let Some(display) = gdk::Display::default() else {
        return false;
    };
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let uri = gtk4::gio::File::for_path(&abs).uri();
    let uri_list = format!("{uri}\r\n");
    let gnome_files = format!("copy\n{uri}");
    let p_uri = gdk::ContentProvider::for_bytes(
        "text/uri-list",
        &gtk4::glib::Bytes::from_owned(uri_list.into_bytes()),
    );
    let p_gnome = gdk::ContentProvider::for_bytes(
        "x-special/gnome-copied-files",
        &gtk4::glib::Bytes::from_owned(gnome_files.into_bytes()),
    );
    let union = gdk::ContentProvider::new_union(&[p_uri, p_gnome]);
    display.clipboard().set_content(Some(&union)).is_ok()
}

fn open_external_url_with_fallback(anchor: Option<&gtk4::Window>, url: &str) {
    let url_fb = url.to_string();
    gtk4::UriLauncher::new(url).launch(anchor, gtk4::gio::Cancellable::NONE, move |res| {
        if res.is_err() {
            open_external_url_xdg(&url_fb);
        }
    });
}

fn default_quick_exports_root(config_dir: &Path) -> PathBuf {
    default_recordings_dir(config_dir).join("Exports")
}

/// Validate a user-chosen Google Cloud Desktop OAuth JSON file via
/// `parse_google_oauth_client_json` and write it atomically to `<config_dir>/google-oauth-client.json`.
pub fn import_google_oauth_client_json_file(
    config_dir: &Path,
    src_path: &Path,
) -> anyhow::Result<GoogleOAuthClientConfig> {
    let raw = std::fs::read_to_string(src_path)?;
    let parsed = parse_google_oauth_client_json(&raw)?;
    std::fs::create_dir_all(config_dir)?;
    let dest = config_dir.join(GOOGLE_OAUTH_CLIENT_FILE);
    openscreen_core::store::write_file_atomic(&dest, raw.as_bytes())?;
    Ok(parsed)
}

/// Purge all local Google sharing vault keys immediately on the calling thread and best-effort
/// revoke every unique token remotely (`POST /revoke`) via `disconnect_and_revoke_google_account`
/// on a background thread so the GTK main loop never blocks on network I/O.
pub fn unlink_and_revoke_google_account_async(
    vault: &dyn SecretStore,
) -> (anyhow::Result<()>, std::thread::JoinHandle<()>) {
    unlink_and_revoke_google_account_with_endpoints_async(vault, ShareEndpoints::from_env())
}

fn unlink_and_revoke_google_account_with_endpoints_async(
    vault: &dyn SecretStore,
    endpoints: ShareEndpoints,
) -> (anyhow::Result<()>, std::thread::JoinHandle<()>) {
    let revoke_snapshot = InMemorySecretStore::new();
    for key in ALL_GOOGLE_SHARE_VAULT_KEYS {
        if let Ok(Some(val)) = vault.get_secret(key) {
            let _ = revoke_snapshot.set_secret(key, &val);
        }
    }
    let disconnect_res = disconnect_google_account(vault);
    let handle = std::thread::spawn(move || {
        let _ = disconnect_and_revoke_google_account(&revoke_snapshot, &endpoints);
    });
    (disconnect_res, handle)
}

fn attach_escape_to_close(widget: &impl IsA<gtk4::Widget>, dialog: &adw::Dialog) {
    let key_ctrl = gtk4::EventControllerKey::new();
    let d_weak = dialog.downgrade();
    key_ctrl.connect_key_pressed(move |_, keyval, _, _| {
        if keyval == gdk::Key::Escape {
            if let Some(d) = d_weak.upgrade() {
                d.close();
            }
            return gtk4::glib::Propagation::Stop;
        }
        gtk4::glib::Propagation::Proceed
    });
    widget.add_controller(key_ctrl);
}

// =============================================================================
// Whisper Model Catalog (5 canonical models: tiny, base, small, medium, large-v3-turbo)
// =============================================================================

/// Canonical 5-model Whisper catalog sourced directly from `openscreen_core::stt`.
pub const LINUX_WHISPER_MODELS: &[WhisperCatalogEntry] = WHISPER_DOWNLOAD_CATALOG;

/// Canonical DTW-safe Whisper model (`Small`) downloaded when enabling automatic transcription
/// before any local Whisper model is installed (#1733).
pub fn canonical_default_whisper_entry() -> WhisperCatalogEntry {
    LINUX_WHISPER_MODELS
        .iter()
        .find(|e| e.dtw_compatible)
        .or_else(|| LINUX_WHISPER_MODELS.iter().find(|e| e.id == "small"))
        .copied()
        .unwrap_or(LINUX_WHISPER_MODELS[0])
}

fn find_installed_silero_vad(config_dir: &Path) -> Option<(PathBuf, u64)> {
    let primary = resolve_model_paths(&default_stt_models_dir(config_dir)).vad_path;
    if primary.is_file() {
        let bytes = std::fs::metadata(&primary).map(|m| m.len()).unwrap_or(0);
        return Some((primary, bytes));
    }
    for dir in whisper_search_dirs(config_dir) {
        let cand = dir.join(SILERO_VAD_MODEL.file);
        if cand.is_file() {
            let bytes = std::fs::metadata(&cand).map(|m| m.len()).unwrap_or(0);
            return Some((cand, bytes));
        }
    }
    None
}

fn whisper_search_dirs(config_dir: &Path) -> [PathBuf; 3] {
    let stt_root = default_stt_models_dir(config_dir);
    [
        stt_root.join(WHISPER_MODEL.cache_dir),
        stt_root,
        config_dir.join("models"),
    ]
}

/// Locate an installed Whisper model file matching `entry` and return `(path, disk_bytes)`.
pub fn find_installed_whisper_model(
    config_dir: &Path,
    entry: &WhisperCatalogEntry,
) -> Option<(PathBuf, u64)> {
    for dir in whisper_search_dirs(config_dir) {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in rd.flatten() {
            let path = item.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let low = name.to_ascii_lowercase();
            if low.starts_with(entry.filename_prefix)
                && low.ends_with(".bin")
                && !low.contains("silero")
            {
                let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                return Some((path, bytes));
            }
        }
    }
    None
}

fn is_active_whisper_entry(configured_model: &str, entry: &WhisperCatalogEntry) -> bool {
    let norm = configured_model.trim();
    norm.eq_ignore_ascii_case(entry.id) || norm.eq_ignore_ascii_case(entry.display_name)
}

fn stream_download_file_with_curl(
    url: &str,
    dest: &Path,
    expected_bytes: u64,
    cancel: &AtomicBool,
    label: &str,
    on_progress: &mut dyn FnMut(&str, u64, u64),
) -> anyhow::Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = dest.with_extension("bin.partial");
    let _ = std::fs::remove_file(&part);
    on_progress(label, 0, expected_bytes.max(1));

    let mut child = Command::new("curl")
        .args(["-fSL", "--connect-timeout", "15", "-o"])
        .arg(&part)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| anyhow::anyhow!("Failed to launch curl for model download: {e}"))?;

    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&part);
            anyhow::bail!("Model download cancelled");
        }
        if let Ok(meta) = std::fs::metadata(&part) {
            on_progress(label, meta.len(), expected_bytes.max(meta.len()).max(1));
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                let _ = std::fs::remove_file(&part);
                anyhow::bail!("curl model download failed with {status}");
            }
            let final_sz = std::fs::metadata(&part)
                .map(|m| m.len())
                .unwrap_or(expected_bytes);
            std::fs::rename(&part, dest)?;
            on_progress(label, final_sz, final_sz.max(1));
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// Download any of the 5 catalog Whisper models (delegating `tiny..medium` to
/// `settings_store::download_whisper_model_by_index` and streaming `large-v3-turbo` directly).
pub fn download_whisper_catalog_model(
    config_dir: &Path,
    entry: &WhisperCatalogEntry,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(&str, u64, u64),
) -> anyhow::Result<PathBuf> {
    if let Some(idx) = entry.shared_index {
        return download_whisper_model_by_index(config_dir, idx, cancel, on_progress);
    }
    let stt_root = default_stt_models_dir(config_dir);
    let dest = stt_root
        .join(WHISPER_MODEL.cache_dir)
        .join(entry.target_filename);
    if !dest.is_file() {
        stream_download_file_with_curl(
            entry.download_url,
            &dest,
            entry.approximate_bytes,
            cancel,
            entry.id,
            &mut on_progress,
        )?;
    }
    let vad_dest = stt_root
        .join(SILERO_VAD_MODEL.cache_dir)
        .join(SILERO_VAD_MODEL.file);
    if !vad_dest.is_file() {
        let _ = stream_download_file_with_curl(
            SILERO_VAD_MODEL.url,
            &vad_dest,
            SILERO_VAD_MODEL.approximate_bytes,
            cancel,
            SILERO_VAD_MODEL.id,
            &mut on_progress,
        );
    }
    Ok(dest)
}

/// Delete any installed Whisper model file(s) matching `entry` and return freed disk bytes.
pub fn delete_whisper_catalog_model(
    config_dir: &Path,
    entry: &WhisperCatalogEntry,
) -> anyhow::Result<u64> {
    if let Some(idx) = entry.shared_index {
        return delete_whisper_model_by_index(config_dir, idx);
    }
    let mut freed = 0u64;
    for dir in whisper_search_dirs(config_dir) {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in rd.flatten() {
            let path = item.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let low = name.to_ascii_lowercase();
            if low.starts_with(entry.filename_prefix)
                && (low.ends_with(".bin") || low.ends_with(".bin.partial"))
            {
                if let Ok(meta) = std::fs::metadata(&path) {
                    freed = freed.saturating_add(meta.len());
                }
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    Ok(freed)
}

const STT_VOCABULARY_FILE: &str = "stt-vocabulary.txt";

/// Load custom STT vocabulary from the open document (`project.vocabulary` / legacy `sttVocabulary`)
/// with fallback to `<config_dir>/stt-vocabulary.txt`.
pub fn load_custom_vocabulary(doc: &AxcutDocument, config_dir: &Path) -> String {
    if let Some(v) = doc
        .project
        .vocabulary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return v.to_string();
    }
    if let Some(v) = doc
        .legacy_editor
        .as_ref()
        .and_then(|m| m.get("sttVocabulary"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return v.to_string();
    }
    std::fs::read_to_string(config_dir.join(STT_VOCABULARY_FILE))
        .ok()
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Persist custom STT vocabulary to `doc.project.vocabulary`, `legacy_editor["sttVocabulary"]`,
/// and `<config_dir>/stt-vocabulary.txt`.
pub fn save_custom_vocabulary(doc: &mut AxcutDocument, config_dir: &Path, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        doc.project.vocabulary = None;
        remove_legacy_editor_field(doc, "sttVocabulary");
    } else {
        doc.project.vocabulary = Some(trimmed.to_string());
        set_legacy_editor_field(doc, "sttVocabulary", serde_json::json!(trimmed));
    }
    let _ = std::fs::create_dir_all(config_dir);
    let vocab_path = config_dir.join(STT_VOCABULARY_FILE);
    if trimmed.is_empty() {
        let _ = std::fs::remove_file(vocab_path);
    } else {
        let _ = std::fs::write(vocab_path, trimmed.as_bytes());
    }
}

// =============================================================================
// Export Dialog (`dlg.export.mp4_options`, `dlg.export.gif_options`, `dlg.export.post_actions`)
// =============================================================================

/// Optional lifecycle callback invoked with `true` when an export starts and `false`
/// when it finishes, cancels, or errors (`EXP-P0-1` live preview pause).
pub type ExportActiveCallback = Rc<dyn Fn(bool)>;

/// Optional callback invoked when the user toggles the opt-in "Made with OpenScreen" end credit
/// (`#1702`) so live preview updates without mutating the open project document.
pub type ExportCreditChangedCallback = Rc<dyn Fn(bool)>;

/// Dependencies for the unified Option C v5 **Export & Share** dialog
/// (`dlg.export.mp4_options`, `dlg.export.gif_options`, `dlg.export.made_with_credit`,
/// `dlg.export.post_actions`, `dlg.export.copy_video`, `dlg.export.share_destinations`).
pub struct ExportDialogDeps {
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub export_state: Rc<RefCell<ExportDialogState>>,
    pub vault: Rc<LinuxSecretServiceStore>,
    pub on_export_active: Option<ExportActiveCallback>,
    pub on_export_credit_changed: Option<ExportCreditChangedCallback>,
    pub config_dir: PathBuf,
}

/// Build the Export & Share dialog (`MP4` & `GIF` options, smart `ExportRenderFingerprint` cache,
/// direct footer actions `Copy (Ctrl+V)`, `Google Drive`, feature-gated `YouTube (Unlisted)`,
/// `Export MP4/GIF`, and unified floating progress/result overlay).
pub fn build_export_dialog(
    doc: Rc<RefCell<AxcutDocument>>,
    export_state: Rc<RefCell<ExportDialogState>>,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    build_export_dialog_with_options(
        doc,
        export_state,
        catalog,
        None,
        None,
        default_app_config_dir(),
    )
}

/// Build the Export & Share dialog with an optional live-preview pause hook (`EXP-P0-1`).
pub fn build_export_dialog_with_export_hook(
    doc: Rc<RefCell<AxcutDocument>>,
    export_state: Rc<RefCell<ExportDialogState>>,
    catalog: &LocaleCatalog,
    on_export_active: Option<ExportActiveCallback>,
) -> adw::Dialog {
    build_export_dialog_with_options(
        doc,
        export_state,
        catalog,
        on_export_active,
        None,
        default_app_config_dir(),
    )
}

/// Build the Export & Share dialog with live-preview hooks and explicit settings `config_dir`.
pub fn build_export_dialog_with_options(
    doc: Rc<RefCell<AxcutDocument>>,
    export_state: Rc<RefCell<ExportDialogState>>,
    catalog: &LocaleCatalog,
    on_export_active: Option<ExportActiveCallback>,
    on_export_credit_changed: Option<ExportCreditChangedCallback>,
    config_dir: PathBuf,
) -> adw::Dialog {
    let vault = Rc::new(LinuxSecretServiceStore::new(
        "openscreen",
        config_dir.join("secrets.fallback.json"),
    ));
    build_export_dialog_with_sharing(
        ExportDialogDeps {
            doc,
            export_state,
            vault,
            on_export_active,
            on_export_credit_changed,
            config_dir,
        },
        catalog,
    )
}

/// Build the full Option C v5 Export & Share dialog wired to a shared `LinuxSecretServiceStore`.
pub fn build_export_dialog_with_sharing(
    deps: ExportDialogDeps,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    let doc = deps.doc;
    let export_state = deps.export_state;
    let vault = deps.vault;
    let on_export_active = deps.on_export_active;
    let on_export_credit_changed = deps.on_export_credit_changed;
    let config_dir = deps.config_dir;

    let fr = catalog.locale.starts_with("fr");
    let dialog = adw::Dialog::new();
    let dialog_title = if fr {
        "Exporter et partager"
    } else {
        "Export & Share"
    };
    dialog.set_title(dialog_title);
    dialog.set_content_width(780);
    dialog.set_content_height(612);

    let root_overlay = gtk4::Overlay::new();

    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    // `adw::Dialog` already renders the modal card frame; avoid a nested `.openscreen-modal-card` double border.
    content.set_margin_top(20);
    content.set_margin_bottom(18);
    content.set_margin_start(22);
    content.set_margin_end(22);

    // Header row: Export & Share + subtitle + close X
    let hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let hdr_text = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    hdr_text.set_hexpand(true);
    let title_lbl = gtk4::Label::new(Some(dialog_title));
    title_lbl.add_css_class("title-2");
    title_lbl.set_xalign(0.0);
    let sub_lbl = gtk4::Label::new(Some(if fr {
        "Enregistrez localement, copiez dans le presse-papiers ou partagez directement"
    } else {
        "Save locally, copy to clipboard, or share directly from your computer"
    }));
    sub_lbl.add_css_class("openscreen-muted");
    sub_lbl.set_xalign(0.0);
    hdr_text.append(&title_lbl);
    hdr_text.append(&sub_lbl);
    let close_btn = gtk4::Button::new();
    close_btn.add_css_class("flat");
    close_btn.set_valign(gtk4::Align::Start);
    close_btn.set_tooltip_text(Some(&catalog.t_or("common.actions.close", "Close")));
    close_btn.set_child(Some(&lucide_image(
        VectorIcon::Close,
        16,
        "#8b95a3",
        "window-close-symbolic",
    )));
    {
        let d_ref = dialog.clone();
        close_btn.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    hdr_row.append(&hdr_text);
    hdr_row.append(&close_btn);
    content.append(&hdr_row);

    // Scrollable configuration body between pinned header & pinned 1-row action footer.
    let body_scroll = gtk4::ScrolledWindow::new();
    body_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
    body_scroll.set_vscrollbar_policy(gtk4::PolicyType::Automatic);
    body_scroll.set_propagate_natural_height(false);
    body_scroll.set_min_content_height(0);
    body_scroll.set_vexpand(true);
    let body_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    body_box.set_margin_end(4);
    body_box.set_margin_bottom(6);
    body_scroll.set_child(Some(&body_box));
    content.append(&body_scroll);

    // Format row: [MP4 | GIF] with high-contrast icons visible on both Dark & Light themes
    let fmt_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let mp4_btn = gtk4::ToggleButton::new();
    mp4_btn.add_css_class("openscreen-seg-btn");
    mp4_btn.set_hexpand(true);
    mp4_btn.set_height_request(44);
    let mp4_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    mp4_box.set_halign(gtk4::Align::Center);
    mp4_box.append(&lucide_image(
        VectorIcon::Film,
        16,
        crate::theme::BRAND_HEX,
        "video-x-generic-symbolic",
    ));
    mp4_box.append(&gtk4::Label::new(Some(
        &catalog.t_or("settings.exportFormat.mp4", "MP4"),
    )));
    mp4_btn.set_child(Some(&mp4_box));

    let gif_btn = gtk4::ToggleButton::new();
    gif_btn.add_css_class("openscreen-seg-btn");
    gif_btn.set_hexpand(true);
    gif_btn.set_height_request(44);
    gif_btn.set_group(Some(&mp4_btn));
    let gif_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    gif_box.set_halign(gtk4::Align::Center);
    gif_box.append(&lucide_image(
        VectorIcon::Image,
        16,
        crate::theme::BRAND_HEX,
        "image-x-generic-symbolic",
    ));
    gif_box.append(&gtk4::Label::new(Some(
        &catalog.t_or("settings.exportFormat.gif", "GIF"),
    )));
    gif_btn.set_child(Some(&gif_box));
    if export_state.borrow().format == ExportFormat::Gif {
        gif_btn.set_active(true);
    } else {
        mp4_btn.set_active(true);
    }
    fmt_row.append(&mp4_btn);
    fmt_row.append(&gif_btn);
    body_box.append(&fmt_row);

    // Format-specific controls stack ("mp4" vs "gif")
    let options_stack = gtk4::Stack::new();
    options_stack.set_vhomogeneous(false);

    let make_option_card = |title: &str, dim: &str| {
        let b = gtk4::ToggleButton::new();
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        b.set_height_request(54);
        let vb = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        vb.set_halign(gtk4::Align::Center);
        vb.set_valign(gtk4::Align::Center);
        let t = gtk4::Label::new(Some(title));
        t.add_css_class("heading");
        let d = gtk4::Label::new(Some(dim));
        d.add_css_class("caption");
        d.add_css_class("openscreen-muted");
        vb.append(&t);
        vb.append(&d);
        b.set_child(Some(&vb));
        b
    };

    // --- MP4 Options Page ---
    let mp4_page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let qual_lbl = gtk4::Label::new(Some(
        &catalog.t_or("editor.exportDialog.quality", "Quality"),
    ));
    qual_lbl.add_css_class("heading");
    qual_lbl.set_xalign(0.0);
    mp4_page.append(&qual_lbl);

    let qual_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let mp4_dims = |quality| {
        let (w, h) = dimensions_for(&doc.borrow(), quality);
        format!("{w} × {h}")
    };
    let q720 = make_option_card(
        &catalog.t_or("settings.exportQuality.low", "720p"),
        &mp4_dims(UiExportQuality::P720),
    );
    let q1080 = make_option_card(
        &catalog.t_or("settings.exportQuality.medium", "1080p"),
        &mp4_dims(UiExportQuality::P1080),
    );
    let qsrc = make_option_card(
        &catalog.t_or("settings.exportQuality.high", "Source"),
        &mp4_dims(UiExportQuality::Source),
    );
    q1080.set_group(Some(&q720));
    qsrc.set_group(Some(&q720));
    match export_state.borrow().quality {
        UiExportQuality::P720 => q720.set_active(true),
        UiExportQuality::Source => qsrc.set_active(true),
        UiExportQuality::P1080 => q1080.set_active(true),
    }
    qual_row.append(&q720);
    qual_row.append(&q1080);
    qual_row.append(&qsrc);
    mp4_page.append(&qual_row);

    let fps_lbl = gtk4::Label::new(Some(
        &catalog.t_or("editor.exportDialog.frameRate", "Frame rate"),
    ));
    fps_lbl.add_css_class("heading");
    fps_lbl.set_xalign(0.0);
    mp4_page.append(&fps_lbl);

    let fps_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let f24 = gtk4::ToggleButton::with_label("24");
    let f30 = gtk4::ToggleButton::with_label("30");
    let f60 = gtk4::ToggleButton::with_label("60");
    for b in [&f24, &f30, &f60] {
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        b.set_height_request(36);
    }
    f30.set_group(Some(&f24));
    f60.set_group(Some(&f24));
    match export_state.borrow().fps {
        24 => f24.set_active(true),
        30 => f30.set_active(true),
        _ => f60.set_active(true),
    }
    fps_row.append(&f24);
    fps_row.append(&f30);
    fps_row.append(&f60);
    mp4_page.append(&fps_row);

    let hevc_available = crate::exporter::hevc_export_supported();
    let codec_h264 = gtk4::ToggleButton::with_label("H.264");
    let codec_hevc = gtk4::ToggleButton::with_label("HEVC (H.265)");
    for b in [&codec_h264, &codec_hevc] {
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        b.set_height_request(34);
    }
    codec_hevc.set_group(Some(&codec_h264));
    if hevc_available && export_state.borrow().codec == UiVideoCodec::Hevc {
        codec_hevc.set_active(true);
    } else {
        codec_h264.set_active(true);
    }
    if hevc_available {
        let codec_lbl = gtk4::Label::new(Some(&catalog.t_or(
            "editor.exportDialog.codec",
            if fr { "Codec vidéo" } else { "Video codec" },
        )));
        codec_lbl.add_css_class("heading");
        codec_lbl.set_xalign(0.0);
        mp4_page.append(&codec_lbl);
        let codec_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        codec_row.append(&codec_h264);
        codec_row.append(&codec_hevc);
        mp4_page.append(&codec_row);
    }
    options_stack.add_named(&mp4_page, Some("mp4"));

    // --- GIF Options Page (`Frame rate`: 15/20/25/30, `Size`: Small/Medium/Large/Original, `Loop GIF`) ---
    let gif_page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let gif_fps_lbl = gtk4::Label::new(Some(
        &catalog.t_or("settings.gifSettings.frameRate", "GIF frame rate"),
    ));
    gif_fps_lbl.add_css_class("heading");
    gif_fps_lbl.set_xalign(0.0);
    gif_page.append(&gif_fps_lbl);

    let gif_fps_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let gf15 = gtk4::ToggleButton::with_label("15");
    let gf20 = gtk4::ToggleButton::with_label("20");
    let gf25 = gtk4::ToggleButton::with_label("25");
    let gf30 = gtk4::ToggleButton::with_label("30");
    for b in [&gf15, &gf20, &gf25, &gf30] {
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        b.set_height_request(36);
    }
    gf20.set_group(Some(&gf15));
    gf25.set_group(Some(&gf15));
    gf30.set_group(Some(&gf15));
    match export_state.borrow().gif_fps {
        15 => gf15.set_active(true),
        25 => gf25.set_active(true),
        30 => gf30.set_active(true),
        _ => gf20.set_active(true),
    }
    gif_fps_row.append(&gf15);
    gif_fps_row.append(&gf20);
    gif_fps_row.append(&gf25);
    gif_fps_row.append(&gf30);
    gif_page.append(&gif_fps_row);

    let gif_size_lbl =
        gtk4::Label::new(Some(&catalog.t_or("settings.gifSettings.size", "GIF size")));
    gif_size_lbl.add_css_class("heading");
    gif_size_lbl.set_xalign(0.0);
    gif_page.append(&gif_size_lbl);

    let gif_dims = |sz| {
        let (w, h) = gif_dimensions_for(&doc.borrow(), sz);
        format!("{w} × {h}")
    };
    let gif_size_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let gs_small = make_option_card(
        if fr { "Petit" } else { "Small" },
        &gif_dims(UiGifSize::Small),
    );
    let gs_med = make_option_card(
        if fr { "Moyen" } else { "Medium" },
        &gif_dims(UiGifSize::Medium),
    );
    let gs_large = make_option_card(
        if fr { "Grand" } else { "Large" },
        &gif_dims(UiGifSize::Large),
    );
    let gs_orig = make_option_card(
        &catalog.t_or("settings.effects.formatOriginal", "Original"),
        &gif_dims(UiGifSize::Original),
    );
    gs_med.set_group(Some(&gs_small));
    gs_large.set_group(Some(&gs_small));
    gs_orig.set_group(Some(&gs_small));
    match export_state.borrow().gif_size {
        UiGifSize::Small => gs_small.set_active(true),
        UiGifSize::Medium => gs_med.set_active(true),
        UiGifSize::Large => gs_large.set_active(true),
        UiGifSize::Original => gs_orig.set_active(true),
    }
    gif_size_row.append(&gs_small);
    gif_size_row.append(&gs_med);
    gif_size_row.append(&gs_large);
    gif_size_row.append(&gs_orig);
    gif_page.append(&gif_size_row);

    let loop_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let loop_lbl = gtk4::Label::new(Some(
        &catalog.t_or("editor.exportDialog.loopGif", "Loop GIF"),
    ));
    loop_lbl.add_css_class("heading");
    loop_lbl.set_hexpand(true);
    loop_lbl.set_xalign(0.0);
    let gif_loop_sw = gtk4::Switch::new();
    gif_loop_sw.set_active(export_state.borrow().gif_loop);
    loop_row.append(&loop_lbl);
    loop_row.append(&gif_loop_sw);
    gif_page.append(&loop_row);
    options_stack.add_named(&gif_page, Some("gif"));

    options_stack.set_visible_child_name(if gif_btn.is_active() { "gif" } else { "mp4" });
    body_box.append(&options_stack);

    // Opt-in "Made with OpenScreen" end credit (`dlg.export.made_with_credit`, `#1702`):
    // OFF by default, persisted to `PersistedNativeSettings.export_credit`, never saved into the project file.
    let credit_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let credit_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.exportDialog.madeWithCredit",
        "“Made with OpenScreen” credit",
    )));
    credit_lbl.add_css_class("heading");
    credit_lbl.set_hexpand(true);
    credit_lbl.set_xalign(0.0);
    let made_with_credit_sw = gtk4::Switch::new();
    made_with_credit_sw.set_widget_name("export-made-with-credit-switch");
    made_with_credit_sw.set_valign(gtk4::Align::Center);
    made_with_credit_sw.set_active(export_state.borrow().export_credit);
    credit_row.append(&credit_lbl);
    credit_row.append(&made_with_credit_sw);
    body_box.append(&credit_row);

    // Smart `ExportRenderFingerprint` cache banner (visible whenever the previous rendered file
    // on disk still matches the active document and every export setting — live-invalidated on change).
    let smart_cache_banner = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    smart_cache_banner.set_widget_name("export-smart-cache-banner");
    smart_cache_banner.add_css_class("openscreen-card-active");
    smart_cache_banner.set_visible(false);
    smart_cache_banner.append(&lucide_image(
        VectorIcon::Check,
        15,
        crate::theme::BRAND_HEX,
        "emblem-ok-symbolic",
    ));
    let smart_cache_lbl = gtk4::Label::new(None);
    smart_cache_lbl.add_css_class("caption");
    smart_cache_lbl.set_xalign(0.0);
    smart_cache_lbl.set_wrap(true);
    smart_cache_lbl.set_hexpand(true);
    smart_cache_banner.append(&smart_cache_lbl);
    body_box.append(&smart_cache_banner);

    content.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // Direct 1-row footer (`dlg.export.share_destinations`):
    // Left: `Cancel`
    // Right: `[ Copy (Ctrl+V) ] [ Google Drive ] [ YouTube (Unlisted)? ] [ Export MP4/GIF ]`
    let footer_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let cancel_label_str = catalog.t_or("editor.exportDialog.cancel", "Cancel");
    let done_close_label_str =
        catalog.t_or("common.actions.done", if fr { "Terminé" } else { "Done" });
    let close_err_label_str =
        catalog.t_or("common.actions.close", if fr { "Fermer" } else { "Close" });
    let mp4_cta = catalog.t_or("editor.exportDialog.exportMp4", "Export MP4");
    let gif_cta = catalog.t_or("editor.exportDialog.exportGif", "Export GIF");

    let cancel_btn = gtk4::Button::with_label(&cancel_label_str);
    cancel_btn.add_css_class("openscreen-seg-btn");
    footer_row.append(&cancel_btn);

    let footer_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    footer_spacer.set_hexpand(true);
    footer_row.append(&footer_spacer);

    let copy_action_btn = gtk4::Button::with_label(if fr {
        "Copier (Ctrl+V)"
    } else {
        "Copy (Ctrl+V)"
    });
    copy_action_btn.set_widget_name("export-copy-action-btn");
    copy_action_btn.add_css_class("openscreen-seg-btn");
    copy_action_btn.set_tooltip_text(Some(if fr {
        "Rendre et copier le fichier vidéo dans le presse-papiers (Ctrl+V)"
    } else {
        "Render and copy the video file onto the clipboard (Ctrl+V)"
    }));
    footer_row.append(&copy_action_btn);

    let drive_action_btn = gtk4::Button::with_label("Google Drive");
    drive_action_btn.set_widget_name("export-drive-action-btn");
    drive_action_btn.add_css_class("openscreen-seg-btn");
    drive_action_btn.set_tooltip_text(Some(if fr {
        "Partager un MP4 directement vers votre Google Drive et copier le lien"
    } else {
        "Upload an MP4 directly to your Google Drive and copy the share link"
    }));
    footer_row.append(&drive_action_btn);

    let youtube_action_btn = gtk4::Button::with_label(if fr {
        "YouTube (Non répertorié)"
    } else {
        "YouTube (Unlisted)"
    });
    youtube_action_btn.set_widget_name("export-youtube-action-btn");
    youtube_action_btn.add_css_class("openscreen-seg-btn");
    youtube_action_btn.set_tooltip_text(Some(if fr {
        "Publier un MP4 en Non répertorié sur YouTube avec chapitres automatiques"
    } else {
        "Upload an Unlisted MP4 to YouTube with automatic timeline chapters"
    }));
    youtube_action_btn.set_visible(is_youtube_share_enabled() && !gif_btn.is_active());
    footer_row.append(&youtube_action_btn);

    let export_action_btn = gtk4::Button::new();
    export_action_btn.set_widget_name("export-local-action-btn");
    export_action_btn.add_css_class("openscreen-export-btn");
    let exp_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    exp_box.append(&lucide_image(
        VectorIcon::Download,
        15,
        "#0a0d12",
        "document-save-symbolic",
    ));
    let format_label = gtk4::Label::new(Some(if gif_btn.is_active() {
        &gif_cta
    } else {
        &mp4_cta
    }));
    exp_box.append(&format_label);
    export_action_btn.set_child(Some(&exp_box));
    footer_row.append(&export_action_btn);

    content.append(&footer_row);
    root_overlay.set_child(Some(&content));

    // =========================================================================
    // Unified Centered Floating Progress & Result Overlay (`gtk4::Overlay`)
    // Covers Rendering (Phase 1/2), Upload (Phase 2/2), Error, and focused single result cards
    // uniformly for ALL 4 actions (`Export MP4/GIF`, `Copy (Ctrl+V)`, `Google Drive`, `YouTube`).
    // =========================================================================
    let overlay_scrim = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    overlay_scrim.set_widget_name("export-overlay-scrim");
    overlay_scrim.add_css_class("openscreen-modal-scrim");
    overlay_scrim.set_hexpand(true);
    overlay_scrim.set_vexpand(true);
    overlay_scrim.set_visible(false);

    let overlay_center = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    overlay_center.set_halign(gtk4::Align::Center);
    overlay_center.set_valign(gtk4::Align::Center);
    overlay_center.set_hexpand(true);
    overlay_center.set_vexpand(true);
    overlay_center.set_margin_start(20);
    overlay_center.set_margin_end(20);

    let overlay_card = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    overlay_card.set_widget_name("export-overlay-card");
    overlay_card.add_css_class("openscreen-modal-card");
    overlay_card.set_width_request(620);

    let overlay_inner = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    overlay_inner.set_margin_top(18);
    overlay_inner.set_margin_bottom(16);
    overlay_inner.set_margin_start(20);
    overlay_inner.set_margin_end(20);

    let overlay_hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let overlay_title_lbl = gtk4::Label::new(Some(dialog_title));
    overlay_title_lbl.add_css_class("title-3");
    overlay_title_lbl.set_xalign(0.0);
    overlay_title_lbl.set_hexpand(true);
    let overlay_close_btn = gtk4::Button::new();
    overlay_close_btn.add_css_class("flat");
    overlay_close_btn.set_valign(gtk4::Align::Start);
    overlay_close_btn.set_tooltip_text(Some(&catalog.t_or("common.actions.close", "Close")));
    overlay_close_btn.set_child(Some(&lucide_image(
        VectorIcon::Close,
        16,
        "#8b95a3",
        "window-close-symbolic",
    )));
    overlay_hdr_row.append(&overlay_title_lbl);
    overlay_hdr_row.append(&overlay_close_btn);
    overlay_inner.append(&overlay_hdr_row);

    let overlay_stack = gtk4::Stack::new();
    overlay_stack.set_vhomogeneous(false);

    // --- Overlay View 1: Live Progress (Phase 1/2 Rendering & Phase 2/2 Authorizing / Uploading) ---
    let progress_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    progress_card.add_css_class("openscreen-card");
    let phase_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let phase_status_lbl = gtk4::Label::new(Some(if fr {
        "Préparation de l'export…"
    } else {
        "Preparing export…"
    }));
    phase_status_lbl.add_css_class("heading");
    phase_status_lbl.set_xalign(0.0);
    phase_status_lbl.set_hexpand(true);
    let phase_pct_lbl = gtk4::Label::new(Some("0%"));
    phase_pct_lbl.add_css_class("caption");
    phase_pct_lbl.add_css_class("monospace");
    phase_pct_lbl.add_css_class("openscreen-muted");
    phase_pct_lbl.set_xalign(1.0);
    phase_hdr.append(&phase_status_lbl);
    phase_hdr.append(&phase_pct_lbl);

    let overlay_progress = gtk4::ProgressBar::new();
    overlay_progress.add_css_class("openscreen-export-progress");
    overlay_progress.set_fraction(0.0);
    overlay_progress.set_hexpand(true);

    let phase_detail_lbl = gtk4::Label::new(None);
    phase_detail_lbl.add_css_class("caption");
    phase_detail_lbl.add_css_class("openscreen-muted");
    phase_detail_lbl.set_xalign(0.0);
    phase_detail_lbl.set_wrap(true);

    progress_card.append(&phase_hdr);
    progress_card.append(&overlay_progress);
    progress_card.append(&phase_detail_lbl);
    overlay_stack.add_named(&progress_card, Some("progress"));

    // --- Overlay View 2: Error (Render Error or Share Upload Error + Retry / Import OAuth JSON) ---
    let error_card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    error_card.add_css_class("openscreen-card-danger");
    let err_title_lbl = gtk4::Label::new(Some(if fr {
        "L'export a échoué"
    } else {
        "Export failed"
    }));
    err_title_lbl.add_css_class("heading");
    err_title_lbl.set_xalign(0.0);
    let err_msg_lbl = gtk4::Label::new(None);
    err_msg_lbl.add_css_class("caption");
    err_msg_lbl.set_xalign(0.0);
    err_msg_lbl.set_wrap(true);
    err_msg_lbl.set_selectable(true);

    let err_actions_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let retry_share_btn = gtk4::Button::with_label(if fr { "Réessayer" } else { "Retry" });
    retry_share_btn.add_css_class("openscreen-export-btn");
    retry_share_btn.set_visible(false);
    let import_oauth_btn = gtk4::Button::with_label(if fr {
        "Importer JSON OAuth…"
    } else {
        "Import OAuth JSON…"
    });
    import_oauth_btn.add_css_class("openscreen-seg-btn");
    import_oauth_btn.set_visible(false);
    err_actions_row.append(&retry_share_btn);
    err_actions_row.append(&import_oauth_btn);

    error_card.append(&err_title_lbl);
    error_card.append(&err_msg_lbl);
    error_card.append(&err_actions_row);
    overlay_stack.add_named(&error_card, Some("error"));

    // Shared mutable state for active overlay result actions
    let last_exported_path: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
    let last_shared_url: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let active_share_target: Rc<RefCell<Option<(ShareProvider, PathBuf)>>> =
        Rc::new(RefCell::new(None));

    // --- Overlay View 3a: Drive / YouTube Result Card ---
    let share_done_card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    share_done_card.add_css_class("openscreen-export-done-card");
    let share_done_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    share_done_hdr.append(&lucide_image(
        VectorIcon::Check,
        16,
        crate::theme::BRAND_HEX,
        "emblem-ok-symbolic",
    ));
    let share_done_title = gtk4::Label::new(Some(if fr {
        "✓ Lien copié dans le presse-papiers"
    } else {
        "✓ Link copied to clipboard"
    }));
    share_done_title.add_css_class("heading");
    share_done_title.set_xalign(0.0);
    share_done_title.set_hexpand(true);
    let share_meta_lbl = gtk4::Label::new(None);
    share_meta_lbl.add_css_class("caption");
    share_meta_lbl.add_css_class("openscreen-muted");
    share_meta_lbl.set_xalign(1.0);
    share_done_hdr.append(&share_done_title);
    share_done_hdr.append(&share_meta_lbl);
    share_done_card.append(&share_done_hdr);

    let share_url_lbl = gtk4::Label::new(None);
    share_url_lbl.set_widget_name("export-share-url-label");
    share_url_lbl.add_css_class("caption");
    share_url_lbl.add_css_class("monospace");
    share_url_lbl.set_xalign(0.0);
    share_url_lbl.set_wrap(true);
    share_url_lbl.set_selectable(true);
    share_done_card.append(&share_url_lbl);

    let share_actions_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let copy_link_default = if fr { "Copier le lien" } else { "Copy link" };
    let copy_link_copied = if fr {
        "✓ Lien copié !"
    } else {
        "✓ Link copied!"
    };
    let copy_link_btn = gtk4::Button::with_label(copy_link_default);
    copy_link_btn.set_widget_name("export-copy-link-btn");
    copy_link_btn.add_css_class("openscreen-seg-btn");
    {
        let url_ref = Rc::clone(&last_shared_url);
        let btn_w = copy_link_btn.downgrade();
        copy_link_btn.connect_clicked(move |_| {
            if let Some(ref url) = *url_ref.borrow() {
                if copy_to_clipboard(url) {
                    if let Some(b) = btn_w.upgrade() {
                        b.set_label(copy_link_copied);
                    }
                    let btn_reset = btn_w.clone();
                    gtk4::glib::timeout_add_local_once(Duration::from_millis(1800), move || {
                        if let Some(b) = btn_reset.upgrade() {
                            b.set_label(copy_link_default);
                        }
                    });
                }
            }
        });
    }

    let open_link_btn = gtk4::Button::with_label(if fr {
        "Ouvrir le lien"
    } else {
        "Open link"
    });
    open_link_btn.set_widget_name("export-open-link-btn");
    open_link_btn.add_css_class("openscreen-export-btn");
    {
        let url_ref = Rc::clone(&last_shared_url);
        open_link_btn.connect_clicked(move |btn| {
            if let Some(ref url) = *url_ref.borrow() {
                let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
                open_external_url_with_fallback(parent.as_ref(), url);
            }
        });
    }
    share_actions_row.append(&copy_link_btn);
    share_actions_row.append(&open_link_btn);
    share_done_card.append(&share_actions_row);
    overlay_stack.add_named(&share_done_card, Some("result_share"));

    // --- Overlay View 3b: Copy (Ctrl+V) Result Card ---
    let copy_done_card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    copy_done_card.add_css_class("openscreen-export-done-card");
    let copy_done_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    copy_done_hdr.append(&lucide_image(
        VectorIcon::Check,
        16,
        crate::theme::BRAND_HEX,
        "emblem-ok-symbolic",
    ));
    let copy_done_title = gtk4::Label::new(Some(if fr {
        "Vidéo copiée dans le presse-papiers"
    } else {
        "Video copied to clipboard"
    }));
    copy_done_title.add_css_class("heading");
    copy_done_title.set_xalign(0.0);
    copy_done_title.set_hexpand(true);
    let copy_meta_lbl = gtk4::Label::new(None);
    copy_meta_lbl.add_css_class("caption");
    copy_meta_lbl.add_css_class("openscreen-muted");
    copy_meta_lbl.set_xalign(1.0);
    copy_done_hdr.append(&copy_done_title);
    copy_done_hdr.append(&copy_meta_lbl);
    copy_done_card.append(&copy_done_hdr);

    let copy_done_sub = gtk4::Label::new(Some(if fr {
        "Prêt à coller (Ctrl+V) dans Slack, Discord, Mail, GitHub…"
    } else {
        "Ready to paste (Ctrl+V) into Slack, Discord, Mail, GitHub…"
    }));
    copy_done_sub.add_css_class("caption");
    copy_done_sub.set_xalign(0.0);
    copy_done_sub.set_wrap(true);
    copy_done_card.append(&copy_done_sub);

    let copy_done_path_lbl = gtk4::Label::new(None);
    copy_done_path_lbl.add_css_class("caption");
    copy_done_path_lbl.add_css_class("monospace");
    copy_done_path_lbl.add_css_class("openscreen-muted");
    copy_done_path_lbl.set_xalign(0.0);
    copy_done_path_lbl.set_wrap(true);
    copy_done_path_lbl.set_selectable(true);
    copy_done_card.append(&copy_done_path_lbl);

    let copy_done_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let copy_again_default = if fr {
        "Copier à nouveau (Ctrl+V)"
    } else {
        "Copy again (Ctrl+V)"
    };
    let copy_again_copied = if fr {
        "✓ Copié ! (Ctrl+V)"
    } else {
        "✓ Copied! (Ctrl+V)"
    };
    let copy_again_btn = gtk4::Button::with_label(copy_again_default);
    copy_again_btn.set_widget_name("export-copy-again-btn");
    copy_again_btn.add_css_class("openscreen-export-btn");
    {
        let lp = Rc::clone(&last_exported_path);
        let btn_w = copy_again_btn.downgrade();
        let title_w = copy_done_title.downgrade();
        let sub_w = copy_done_sub.downgrade();
        copy_again_btn.connect_clicked(move |_| {
            if let Some(ref p) = *lp.borrow() {
                if copy_file_to_clipboard(p) {
                    if let Some(t) = title_w.upgrade() {
                        t.set_text(if fr {
                            "Vidéo copiée dans le presse-papiers"
                        } else {
                            "Video copied to clipboard"
                        });
                    }
                    if let Some(s) = sub_w.upgrade() {
                        s.set_text(if fr {
                            "Prêt à coller (Ctrl+V) dans Slack, Discord, Mail, GitHub…"
                        } else {
                            "Ready to paste (Ctrl+V) into Slack, Discord, Mail, GitHub…"
                        });
                    }
                    if let Some(b) = btn_w.upgrade() {
                        b.set_label(copy_again_copied);
                    }
                    let btn_reset = btn_w.clone();
                    gtk4::glib::timeout_add_local_once(Duration::from_millis(1800), move || {
                        if let Some(b) = btn_reset.upgrade() {
                            b.set_label(copy_again_default);
                        }
                    });
                }
            }
        });
    }

    let copy_reveal_btn = gtk4::Button::with_label(&catalog.t_or(
        "editor.exportDialog.showInFolder",
        if fr {
            "Afficher dans le dossier"
        } else {
            "Show in folder"
        },
    ));
    copy_reveal_btn.add_css_class("openscreen-seg-btn");
    {
        let lp = Rc::clone(&last_exported_path);
        copy_reveal_btn.connect_clicked(move |_| {
            if let Some(ref p) = *lp.borrow() {
                reveal_file_in_folder(p);
            }
        });
    }
    copy_done_actions.append(&copy_again_btn);
    copy_done_actions.append(&copy_reveal_btn);
    copy_done_card.append(&copy_done_actions);
    overlay_stack.add_named(&copy_done_card, Some("result_copy"));

    // --- Overlay View 3c: Local Export MP4/GIF Result Card (`dlg.export.post_actions` + `dlg.export.copy_video`) ---
    let local_done_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let local_done_card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    local_done_card.add_css_class("openscreen-export-done-card");

    let local_done_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    local_done_hdr.append(&lucide_image(
        VectorIcon::Check,
        16,
        crate::theme::BRAND_HEX,
        "emblem-ok-symbolic",
    ));
    let local_done_title_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.exportDialog.exportedVideo",
        if fr {
            "Vidéo exportée"
        } else {
            "Video exported"
        },
    )));
    local_done_title_lbl.add_css_class("heading");
    local_done_title_lbl.set_xalign(0.0);
    local_done_title_lbl.set_hexpand(true);
    let local_done_recap_lbl = gtk4::Label::new(None);
    local_done_recap_lbl.add_css_class("caption");
    local_done_recap_lbl.add_css_class("openscreen-muted");
    local_done_recap_lbl.set_xalign(1.0);
    local_done_hdr.append(&local_done_title_lbl);
    local_done_hdr.append(&local_done_recap_lbl);
    local_done_card.append(&local_done_hdr);

    let local_done_path_lbl = gtk4::Label::new(None);
    local_done_path_lbl.add_css_class("caption");
    local_done_path_lbl.add_css_class("monospace");
    local_done_path_lbl.add_css_class("openscreen-muted");
    local_done_path_lbl.set_xalign(0.0);
    local_done_path_lbl.set_wrap(true);
    local_done_path_lbl.set_selectable(true);
    local_done_card.append(&local_done_path_lbl);

    let local_actions_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);

    let copy_video_default = if fr {
        "Copier la vidéo (Ctrl+V)"
    } else {
        "Copy video (Ctrl+V)"
    };
    let copy_video_copied = if fr {
        "Vidéo copiée ✓"
    } else {
        "Video copied ✓"
    };
    let copy_video_btn = gtk4::Button::new();
    copy_video_btn.set_widget_name("export-copy-video-btn");
    copy_video_btn.add_css_class("openscreen-export-btn");
    copy_video_btn.set_tooltip_text(Some(copy_video_default));
    let copy_video_lbl = gtk4::Label::new(Some(copy_video_default));
    let copy_video_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    copy_video_box.append(&lucide_image(
        VectorIcon::Film,
        14,
        "#0a0d12",
        "edit-copy-symbolic",
    ));
    copy_video_box.append(&copy_video_lbl);
    copy_video_btn.set_child(Some(&copy_video_box));
    {
        let lp = Rc::clone(&last_exported_path);
        let lbl_w = copy_video_lbl.downgrade();
        copy_video_btn.connect_clicked(move |_| {
            if let Some(ref p) = *lp.borrow() {
                if copy_file_to_clipboard(p) {
                    if let Some(l) = lbl_w.upgrade() {
                        l.set_text(copy_video_copied);
                    }
                    let lbl_reset = lbl_w.clone();
                    gtk4::glib::timeout_add_local_once(Duration::from_millis(1800), move || {
                        if let Some(l) = lbl_reset.upgrade() {
                            l.set_text(copy_video_default);
                        }
                    });
                }
            }
        });
    }

    let reveal_btn = gtk4::Button::new();
    reveal_btn.add_css_class("openscreen-seg-btn");
    let rev_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    rev_box.append(&lucide_image(
        VectorIcon::FolderOpen,
        14,
        crate::theme::BRAND_HEX,
        "folder-open-symbolic",
    ));
    rev_box.append(&gtk4::Label::new(Some(if fr {
        "Dossier"
    } else {
        "Reveal in folder"
    })));
    reveal_btn.set_child(Some(&rev_box));
    {
        let lp = Rc::clone(&last_exported_path);
        reveal_btn.connect_clicked(move |_| {
            if let Some(ref p) = *lp.borrow() {
                reveal_file_in_folder(p);
            }
        });
    }

    let copy_path_label_default = catalog.t_or(
        "editor.contextMenu.copyFilePath",
        if fr {
            "Copier le chemin"
        } else {
            "Copy file path"
        },
    );
    let copy_path_label_copied = catalog.t_or(
        "editor.contextMenu.pathCopied",
        if fr {
            "Chemin copié"
        } else {
            "Path copied"
        },
    );
    let copy_path_btn = gtk4::Button::new();
    copy_path_btn.set_widget_name("export-copy-path-btn");
    copy_path_btn.add_css_class("openscreen-seg-btn");
    copy_path_btn.set_tooltip_text(Some(&copy_path_label_default));
    let copy_path_lbl = gtk4::Label::new(Some(&copy_path_label_default));
    let copy_path_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    copy_path_box.append(&lucide_image(
        VectorIcon::FileText,
        14,
        crate::theme::BRAND_HEX,
        "edit-copy-symbolic",
    ));
    copy_path_box.append(&copy_path_lbl);
    copy_path_btn.set_child(Some(&copy_path_box));
    {
        let lp = Rc::clone(&last_exported_path);
        let lbl_w = copy_path_lbl.downgrade();
        let def_s = copy_path_label_default.clone();
        let copied_s = copy_path_label_copied.clone();
        copy_path_btn.connect_clicked(move |_| {
            if let Some(ref p) = *lp.borrow() {
                if copy_to_clipboard(&p.to_string_lossy()) {
                    if let Some(l) = lbl_w.upgrade() {
                        l.set_text(&copied_s);
                    }
                    let lbl_reset = lbl_w.clone();
                    let def_reset = def_s.clone();
                    gtk4::glib::timeout_add_local_once(Duration::from_millis(1800), move || {
                        if let Some(l) = lbl_reset.upgrade() {
                            l.set_text(&def_reset);
                        }
                    });
                }
            }
        });
    }

    let open_file_btn = gtk4::Button::new();
    open_file_btn.add_css_class("openscreen-seg-btn");
    let open_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    open_box.append(&lucide_image(
        VectorIcon::Play,
        14,
        crate::theme::BRAND_HEX,
        "media-playback-start-symbolic",
    ));
    open_box.append(&gtk4::Label::new(Some(&catalog.t_or(
        "common.actions.open",
        if fr { "Ouvrir" } else { "Open" },
    ))));
    open_file_btn.set_child(Some(&open_box));
    {
        let lp = Rc::clone(&last_exported_path);
        open_file_btn.connect_clicked(move |_| {
            if let Some(ref p) = *lp.borrow() {
                open_path_with_xdg(p);
            }
        });
    }

    local_actions_row.append(&copy_video_btn);
    local_actions_row.append(&reveal_btn);
    local_actions_row.append(&copy_path_btn);
    local_actions_row.append(&open_file_btn);
    local_done_card.append(&local_actions_row);
    local_done_wrap.append(&local_done_card);

    // First-export GitHub Star prompt (`electron/star-prompt.ts`)
    let star_prompt_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    star_prompt_box.add_css_class("openscreen-star-prompt-card");
    star_prompt_box.set_visible(false);

    let star_prompt_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.exportDialog.starPrompt",
        if fr {
            "OpenScreen est gratuit et sous licence MIT. Une étoile sur GitHub aide d'autres personnes à le découvrir."
        } else {
            "OpenScreen is free and MIT licensed. A star on GitHub helps other people find it."
        },
    )));
    star_prompt_lbl.add_css_class("caption");
    star_prompt_lbl.set_xalign(0.0);
    star_prompt_lbl.set_wrap(true);
    star_prompt_box.append(&star_prompt_lbl);

    let star_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let star_github_btn = gtk4::Button::new();
    star_github_btn.add_css_class("openscreen-seg-btn");
    let star_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    star_inner.append(&lucide_image(
        VectorIcon::Star,
        14,
        "#f59e0b",
        "starred-symbolic",
    ));
    star_inner.append(&gtk4::Label::new(Some(&catalog.t_or(
        "common.actions.starOnGithub",
        if fr {
            "Mettre une étoile sur GitHub"
        } else {
            "Star on GitHub"
        },
    ))));
    star_github_btn.set_child(Some(&star_inner));
    {
        let box_ref = star_prompt_box.clone();
        let cfg_ref = config_dir.clone();
        star_github_btn.connect_clicked(move |_| {
            open_external_url_xdg(OPENSCREEN_REPO_URL);
            dismiss_star_prompt(&cfg_ref);
            box_ref.set_visible(false);
        });
    }

    let star_no_thanks_btn = gtk4::Button::with_label(&catalog.t_or(
        "editor.exportDialog.starPromptNoThanks",
        if fr { "Non merci" } else { "No thanks" },
    ));
    star_no_thanks_btn.add_css_class("flat");
    {
        let box_ref = star_prompt_box.clone();
        let cfg_ref = config_dir.clone();
        star_no_thanks_btn.connect_clicked(move |_| {
            dismiss_star_prompt(&cfg_ref);
            box_ref.set_visible(false);
        });
    }
    star_actions.append(&star_github_btn);
    star_actions.append(&star_no_thanks_btn);
    star_prompt_box.append(&star_actions);
    local_done_wrap.append(&star_prompt_box);
    overlay_stack.add_named(&local_done_wrap, Some("result_local"));

    overlay_inner.append(&overlay_stack);

    // Floating overlay footer: right-aligned `Cancel` (while busy) OR `Done` / `Close` (when finished)
    let overlay_footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    overlay_footer.set_halign(gtk4::Align::End);
    let overlay_cancel_btn = gtk4::Button::with_label(&cancel_label_str);
    overlay_cancel_btn.add_css_class("openscreen-seg-btn");
    overlay_cancel_btn.set_visible(false);
    let overlay_done_btn = gtk4::Button::with_label(&done_close_label_str);
    overlay_done_btn.add_css_class("openscreen-export-btn");
    overlay_done_btn.set_visible(false);
    overlay_footer.append(&overlay_cancel_btn);
    overlay_footer.append(&overlay_done_btn);
    overlay_inner.append(&overlay_footer);

    overlay_card.append(&overlay_inner);
    overlay_center.append(&overlay_card);
    overlay_scrim.append(&overlay_center);
    root_overlay.add_overlay(&overlay_scrim);

    // =========================================================================
    // Smart-cache sync & live control bindings
    // =========================================================================
    let export_busy = Rc::new(Cell::new(false));
    let share_busy = Rc::new(Cell::new(false));
    let export_cancel = Arc::new(AtomicBool::new(false));
    let share_cancel = Arc::new(AtomicBool::new(false));

    let sync_state_from_widgets: VoidCallback = {
        let st_ref = Rc::clone(&export_state);
        let gif_r = gif_btn.clone();
        let hevc_r = codec_hevc.clone();
        let q720_r = q720.clone();
        let qsrc_r = qsrc.clone();
        let f24_r = f24.clone();
        let f30_r = f30.clone();
        let gf15_r = gf15.clone();
        let gf25_r = gf25.clone();
        let gf30_r = gf30.clone();
        let gs_s = gs_small.clone();
        let gs_l = gs_large.clone();
        let gs_o = gs_orig.clone();
        let gl_sw = gif_loop_sw.clone();
        let cr_sw = made_with_credit_sw.clone();
        Rc::new(move || {
            let mut st = st_ref.borrow_mut();
            st.format = if gif_r.is_active() {
                ExportFormat::Gif
            } else {
                ExportFormat::Mp4
            };
            st.codec = if hevc_available && hevc_r.is_active() {
                UiVideoCodec::Hevc
            } else {
                UiVideoCodec::H264
            };
            st.quality = if q720_r.is_active() {
                UiExportQuality::P720
            } else if qsrc_r.is_active() {
                UiExportQuality::Source
            } else {
                UiExportQuality::P1080
            };
            st.fps = if f24_r.is_active() {
                24
            } else if f30_r.is_active() {
                30
            } else {
                60
            };
            st.gif_fps = if gf15_r.is_active() {
                15
            } else if gf25_r.is_active() {
                25
            } else if gf30_r.is_active() {
                30
            } else {
                20
            };
            st.gif_size = if gs_s.is_active() {
                UiGifSize::Small
            } else if gs_l.is_active() {
                UiGifSize::Large
            } else if gs_o.is_active() {
                UiGifSize::Original
            } else {
                UiGifSize::Medium
            };
            st.gif_loop = gl_sw.is_active();
            st.export_credit = cr_sw.is_active();
        })
    };

    let refresh_smart_cache: VoidCallback = {
        let sync_fn = Rc::clone(&sync_state_from_widgets);
        let st_ref = Rc::clone(&export_state);
        let doc_ref = Rc::clone(&doc);
        let stack_ref = options_stack.clone();
        let gif_r = gif_btn.clone();
        let yt_btn = youtube_action_btn.clone();
        let fl = format_label.clone();
        let mp4_s = mp4_cta.clone();
        let gif_s = gif_cta.clone();
        let banner = smart_cache_banner.clone();
        let banner_lbl = smart_cache_lbl.clone();
        Rc::new(move || {
            sync_fn();
            let is_gif = gif_r.is_active();
            stack_ref.set_visible_child_name(if is_gif { "gif" } else { "mp4" });
            yt_btn.set_visible(is_youtube_share_enabled() && !is_gif);
            fl.set_text(if is_gif { &gif_s } else { &mp4_s });

            let d = doc_ref.borrow();
            let st = st_ref.borrow();
            let can_reuse = st.can_reuse_render(&d);
            if can_reuse {
                let badge = st.current_render_fingerprint(&d).summary_badge(fr);
                banner_lbl.set_text(&if fr {
                    format!(
                        "Rendu identique prêt ({badge}) — partage instantané sans ré-encoder"
                    )
                } else {
                    format!(
                        "Matching render already ready ({badge}) — skips re-rendering"
                    )
                });
            }
            banner.set_visible(can_reuse);
        })
    };

    // Wire live smart-cache invalidation onto every configuration control
    for toggle in [
        &mp4_btn,
        &gif_btn,
        &q720,
        &q1080,
        &qsrc,
        &f24,
        &f30,
        &f60,
        &codec_h264,
        &codec_hevc,
        &gf15,
        &gf20,
        &gf25,
        &gf30,
        &gs_small,
        &gs_med,
        &gs_large,
        &gs_orig,
    ] {
        let refresh = Rc::clone(&refresh_smart_cache);
        toggle.connect_toggled(move |b| {
            if b.is_active() {
                refresh();
            }
        });
    }
    {
        let refresh = Rc::clone(&refresh_smart_cache);
        gif_loop_sw.connect_active_notify(move |_| refresh());
    }
    {
        let st_c = Rc::clone(&export_state);
        let cfg_c = config_dir.clone();
        let cb_c = on_export_credit_changed.clone();
        let refresh = Rc::clone(&refresh_smart_cache);
        made_with_credit_sw.connect_active_notify(move |sw| {
            let active = sw.is_active();
            st_c.borrow_mut().export_credit = active;
            let mut persisted = load_persisted_settings(&cfg_c);
            persisted.export_credit = active;
            let _ = save_persisted_settings(&cfg_c, &persisted);
            if let Some(ref cb) = cb_c {
                cb(active);
            }
            refresh();
        });
    }
    refresh_smart_cache();

    // =========================================================================
    // Floating overlay helpers: Dismiss, Copy Done, Local Done, Error, Share Upload, Render
    // =========================================================================
    let hide_overlay: VoidCallback = {
        let scrim = overlay_scrim.clone();
        let refresh = Rc::clone(&refresh_smart_cache);
        let exp_b = Rc::clone(&export_busy);
        let sh_b = Rc::clone(&share_busy);
        Rc::new(move || {
            if exp_b.get() || sh_b.get() {
                return;
            }
            scrim.set_visible(false);
            refresh();
        })
    };
    {
        let hide = Rc::clone(&hide_overlay);
        overlay_close_btn.connect_clicked(move |_| hide());
    }
    {
        let hide = Rc::clone(&hide_overlay);
        overlay_done_btn.connect_clicked(move |_| hide());
    }
    {
        let ec = Arc::clone(&export_cancel);
        let sc = Arc::clone(&share_cancel);
        let status_l = phase_status_lbl.clone();
        overlay_cancel_btn.connect_clicked(move |_| {
            ec.store(true, Ordering::Release);
            sc.store(true, Ordering::Release);
            status_l.set_text(if fr { "Annulation…" } else { "Cancelling…" });
        });
    }

    type ErrorOverlayCallback = Rc<dyn Fn(&str, &str, bool, bool)>;
    let show_error_overlay: ErrorOverlayCallback = {
        let scrim = overlay_scrim.clone();
        let stack = overlay_stack.clone();
        let ov_title = overlay_title_lbl.clone();
        let ov_close = overlay_close_btn.clone();
        let ov_cancel = overlay_cancel_btn.clone();
        let ov_done = overlay_done_btn.clone();
        let e_title = err_title_lbl.clone();
        let e_msg = err_msg_lbl.clone();
        let retry_b = retry_share_btn.clone();
        let import_b = import_oauth_btn.clone();
        let close_lbl = close_err_label_str.clone();
        Rc::new(move |heading: &str, msg: &str, show_retry: bool, show_import: bool| {
            ov_title.set_text(heading);
            e_title.set_text(heading);
            e_msg.set_text(msg);
            retry_b.set_visible(show_retry);
            import_b.set_visible(show_import);
            ov_close.set_visible(true);
            ov_cancel.set_visible(false);
            ov_done.set_label(&close_lbl);
            ov_done.remove_css_class("openscreen-export-btn");
            ov_done.add_css_class("openscreen-seg-btn");
            ov_done.set_visible(true);
            stack.set_visible_child_name("error");
            scrim.set_visible(true);
        })
    };

    let show_copy_done_overlay: Rc<dyn Fn(PathBuf, f64)> = {
        let scrim = overlay_scrim.clone();
        let stack = overlay_stack.clone();
        let ov_title = overlay_title_lbl.clone();
        let ov_close = overlay_close_btn.clone();
        let ov_cancel = overlay_cancel_btn.clone();
        let ov_done = overlay_done_btn.clone();
        let copy_title_l = copy_done_title.clone();
        let copy_sub_l = copy_done_sub.clone();
        let meta_l = copy_meta_lbl.clone();
        let path_l = copy_done_path_lbl.clone();
        let lp_ref = Rc::clone(&last_exported_path);
        let saved_to_prefix = catalog.t_or(
            "editor.exportDialog.savedTo",
            if fr { "Enregistré dans" } else { "Saved to" },
        );
        let done_lbl = done_close_label_str.clone();
        Rc::new(move |path: PathBuf, video_duration_s: f64| {
            let copied_ok = copy_file_to_clipboard(&path);
            *lp_ref.borrow_mut() = Some(path.clone());
            if copied_ok {
                copy_title_l.set_text(if fr {
                    "Vidéo copiée dans le presse-papiers"
                } else {
                    "Video copied to clipboard"
                });
                copy_sub_l.set_text(if fr {
                    "Prêt à coller (Ctrl+V) dans Slack, Discord, Mail, GitHub…"
                } else {
                    "Ready to paste (Ctrl+V) into Slack, Discord, Mail, GitHub…"
                });
            } else {
                copy_title_l.set_text(if fr {
                    "Copie dans le presse-papiers impossible"
                } else {
                    "Clipboard copy failed"
                });
                copy_sub_l.set_text(if fr {
                    "Fichier prêt, mais le presse-papiers n'est pas disponible — cliquez sur Copier à nouveau."
                } else {
                    "File is ready, but the clipboard is unavailable — click Copy again."
                });
            }
            let file_size = std::fs::metadata(&path).ok().map(|m| m.len());
            let hms = format_hms(video_duration_s);
            let meta = match file_size.filter(|&sz| sz > 0) {
                Some(sz) => format!("{hms} · {}", format_export_file_size(sz)),
                None => hms,
            };
            ov_title.set_text(if fr {
                "Copier (Ctrl+V)"
            } else {
                "Copy (Ctrl+V)"
            });
            meta_l.set_text(&meta);
            path_l.set_text(&format!("{saved_to_prefix} {}", path.display()));
            ov_close.set_visible(true);
            ov_cancel.set_visible(false);
            ov_done.set_label(&done_lbl);
            ov_done.remove_css_class("openscreen-seg-btn");
            ov_done.add_css_class("openscreen-export-btn");
            ov_done.set_visible(true);
            stack.set_visible_child_name("result_copy");
            scrim.set_visible(true);
        })
    };

    let show_local_done_overlay: Rc<dyn Fn(PathBuf, bool, f64, f64)> = {
        let scrim = overlay_scrim.clone();
        let stack = overlay_stack.clone();
        let ov_title = overlay_title_lbl.clone();
        let ov_close = overlay_close_btn.clone();
        let ov_cancel = overlay_cancel_btn.clone();
        let ov_done = overlay_done_btn.clone();
        let title_l = local_done_title_lbl.clone();
        let recap_l = local_done_recap_lbl.clone();
        let path_l = local_done_path_lbl.clone();
        let star_b = star_prompt_box.clone();
        let cfg_r = config_dir.clone();
        let lp_ref = Rc::clone(&last_exported_path);
        let saved_to_prefix = catalog.t_or(
            "editor.exportDialog.savedTo",
            if fr { "Enregistré dans" } else { "Saved to" },
        );
        let exported_of_phrase = catalog.t_or(
            "editor.exportDialog.exportedVideoOf",
            if fr {
                "de vidéo exportée en"
            } else {
                "of video exported in"
            },
        );
        let exported_video_str = catalog.t_or(
            "editor.exportDialog.exportedVideo",
            if fr {
                "Vidéo exportée"
            } else {
                "Video exported"
            },
        );
        let exported_gif_str = catalog.t_or(
            "editor.exportDialog.exportedGif",
            if fr { "GIF exporté" } else { "GIF exported" },
        );
        let done_lbl = done_close_label_str.clone();
        Rc::new(move |path: PathBuf, is_gif: bool, video_duration_s: f64, wall_s: f64| {
            *lp_ref.borrow_mut() = Some(path.clone());
            let file_size = std::fs::metadata(&path).ok().map(|m| m.len());
            let recap = format_export_recap_with_size(
                video_duration_s,
                wall_s,
                file_size,
                &exported_of_phrase,
            );
            let done_heading = if is_gif {
                exported_gif_str.as_str()
            } else {
                exported_video_str.as_str()
            };
            ov_title.set_text(done_heading);
            title_l.set_text(done_heading);
            recap_l.set_text(&recap);
            path_l.set_text(&format!("{saved_to_prefix} {}", path.display()));
            star_b.set_visible(record_successful_export_and_check_star_prompt(&cfg_r));
            ov_close.set_visible(true);
            ov_cancel.set_visible(false);
            ov_done.set_label(&done_lbl);
            ov_done.remove_css_class("openscreen-seg-btn");
            ov_done.add_css_class("openscreen-export-btn");
            ov_done.set_visible(true);
            stack.set_visible_child_name("result_local");
            scrim.set_visible(true);
        })
    };

    let start_share_upload: Rc<dyn Fn(ShareProvider, PathBuf)> = {
        let doc_ref = Rc::clone(&doc);
        let vault_ref = Rc::clone(&vault);
        let cfg_ref = config_dir.clone();
        let scrim = overlay_scrim.clone();
        let stack = overlay_stack.clone();
        let ov_title = overlay_title_lbl.clone();
        let ov_close = overlay_close_btn.clone();
        let ov_cancel = overlay_cancel_btn.clone();
        let ov_done = overlay_done_btn.clone();
        let prog_bar = overlay_progress.clone();
        let prog_status = phase_status_lbl.clone();
        let prog_pct = phase_pct_lbl.clone();
        let prog_detail = phase_detail_lbl.clone();
        let url_lbl = share_url_lbl.clone();
        let meta_lbl = share_meta_lbl.clone();
        let last_url_ref = Rc::clone(&last_shared_url);
        let target_ref = Rc::clone(&active_share_target);
        let sh_busy = Rc::clone(&share_busy);
        let sh_cancel = Arc::clone(&share_cancel);
        let show_err = Rc::clone(&show_error_overlay);
        let refresh = Rc::clone(&refresh_smart_cache);
        let done_lbl = done_close_label_str.clone();
        let dlg_weak = dialog.downgrade();

        Rc::new(move |provider: ShareProvider, file_path: PathBuf| {
            *target_ref.borrow_mut() = Some((provider, file_path.clone()));
            let prov_name = provider.display_name(fr);

            if resolve_google_oauth_client(&cfg_ref).is_none() {
                let heading = if fr {
                    format!("Configuration OAuth requise pour {prov_name}")
                } else {
                    format!("Google OAuth setup required for {prov_name}")
                };
                let msg = missing_google_oauth_client_message(&cfg_ref, fr);
                show_err(&heading, &msg, true, true);
                return;
            }

            sh_cancel.store(false, Ordering::Release);
            sh_busy.set(true);
            ov_title.set_text(prov_name);
            ov_close.set_visible(false);
            ov_cancel.set_visible(true);
            ov_done.set_visible(false);
            prog_bar.set_fraction(0.15);
            prog_pct.set_text("…");
            prog_status.set_text(&if fr {
                format!("Étape 2/2 · Connexion à {prov_name}…")
            } else {
                format!("Step 2/2 · Connecting to {prov_name}…")
            });
            prog_detail.set_text(if fr {
                "Envoi direct depuis votre ordinateur — aucun serveur OpenScreen"
            } else {
                "Uploading directly from your computer — zero OpenScreen server"
            });
            stack.set_visible_child_name("progress");
            scrim.set_visible(true);

            let (title, description) = {
                let d = doc_ref.borrow();
                let desc = if provider == ShareProvider::YouTubeUnlisted {
                    build_youtube_description(&d)
                } else {
                    String::new()
                };
                (d.project.title.clone(), desc)
            };
            let req = ShareRequest::for_file(provider, file_path, title, description);
            let worker_vault = (*vault_ref).clone();
            let cfg_w = cfg_ref.clone();
            let cancel_w = Arc::clone(&sh_cancel);

            enum ShareMsg {
                Progress(ShareProgress),
                Finished(anyhow::Result<ShareOutcome>),
            }

            let (tx, rx) = mpsc::channel::<ShareMsg>();
            std::thread::spawn(move || {
                let tx_p = tx.clone();
                let endpoints = ShareEndpoints::from_env();
                let res = publish_export(
                    &cfg_w,
                    &worker_vault,
                    &req,
                    &endpoints,
                    open_url_in_system_browser,
                    &cancel_w,
                    move |prog| {
                        let _ = tx_p.send(ShareMsg::Progress(prog));
                    },
                );
                let _ = tx.send(ShareMsg::Finished(res));
            });

            let scrim_p = scrim.clone();
            let stack_p = stack.clone();
            let ov_title_p = ov_title.clone();
            let ov_close_p = ov_close.clone();
            let ov_cancel_p = ov_cancel.clone();
            let ov_done_p = ov_done.clone();
            let prog_bar_p = prog_bar.clone();
            let prog_status_p = prog_status.clone();
            let prog_pct_p = prog_pct.clone();
            let prog_detail_p = prog_detail.clone();
            let url_lbl_p = url_lbl.clone();
            let meta_lbl_p = meta_lbl.clone();
            let last_url_p = Rc::clone(&last_url_ref);
            let sh_busy_p = Rc::clone(&sh_busy);
            let sh_cancel_p = Arc::clone(&sh_cancel);
            let show_err_p = Rc::clone(&show_err);
            let refresh_p = Rc::clone(&refresh);
            let cfg_p = cfg_ref.clone();
            let done_lbl_p = done_lbl.clone();
            let dw = dlg_weak.clone();

            gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
                if dw.upgrade().is_none() {
                    sh_cancel_p.store(true, Ordering::Release);
                    sh_busy_p.set(false);
                    return gtk4::glib::ControlFlow::Break;
                }
                loop {
                    match rx.try_recv() {
                        Ok(ShareMsg::Progress(ShareProgress::Authorizing)) => {
                            prog_bar_p.set_fraction(0.20);
                            prog_pct_p.set_text("…");
                            prog_status_p.set_text(&if fr {
                                format!("Étape 2/2 · Autorisez {prov_name} dans votre navigateur…")
                            } else {
                                format!("Step 2/2 · Sign in to {prov_name} in your browser…")
                            });
                        }
                        Ok(ShareMsg::Progress(ShareProgress::Initiating)) => {
                            prog_bar_p.set_fraction(0.25);
                            prog_pct_p.set_text("…");
                            prog_status_p.set_text(&if fr {
                                format!("Étape 2/2 · Préparation de l'envoi vers {prov_name}…")
                            } else {
                                format!("Step 2/2 · Preparing upload to {prov_name}…")
                            });
                        }
                        Ok(ShareMsg::Progress(ShareProgress::Uploading {
                            uploaded_bytes,
                            total_bytes,
                        })) => {
                            let frac = (uploaded_bytes as f64 / total_bytes.max(1) as f64)
                                .clamp(0.0, 0.99);
                            let pct = (frac * 100.0).round() as u8;
                            prog_bar_p.set_fraction(frac);
                            prog_pct_p.set_text(&format!("{pct}%"));
                            prog_status_p.set_text(&if fr {
                                format!("Étape 2/2 · Envoi vers {prov_name}…")
                            } else {
                                format!("Step 2/2 · Uploading to {prov_name}…")
                            });
                            prog_detail_p.set_text(&format!(
                                "{} / {}",
                                format_export_file_size(uploaded_bytes),
                                format_export_file_size(total_bytes)
                            ));
                        }
                        Ok(ShareMsg::Progress(ShareProgress::Finalizing)) => {
                            prog_bar_p.set_fraction(0.99);
                            prog_pct_p.set_text("99%");
                            prog_status_p.set_text(&if fr {
                                "Étape 2/2 · Création du lien partageable…".to_string()
                            } else {
                                "Step 2/2 · Creating shareable link…".to_string()
                            });
                        }
                        Ok(ShareMsg::Finished(Ok(outcome))) => {
                            sh_busy_p.set(false);
                            let _ = copy_to_clipboard(&outcome.url);
                            *last_url_p.borrow_mut() = Some(outcome.url.clone());
                            ov_title_p.set_text(prov_name);
                            url_lbl_p.set_text(&outcome.url);
                            meta_lbl_p.set_text(&format_export_file_size(outcome.bytes));
                            ov_close_p.set_visible(true);
                            ov_cancel_p.set_visible(false);
                            ov_done_p.set_label(&done_lbl_p);
                            ov_done_p.remove_css_class("openscreen-seg-btn");
                            ov_done_p.add_css_class("openscreen-export-btn");
                            ov_done_p.set_visible(true);
                            stack_p.set_visible_child_name("result_share");
                            return gtk4::glib::ControlFlow::Break;
                        }
                        Ok(ShareMsg::Finished(Err(err))) => {
                            sh_busy_p.set(false);
                            if sh_cancel_p.load(Ordering::Acquire) {
                                scrim_p.set_visible(false);
                                refresh_p();
                            } else {
                                let heading = if fr {
                                    format!("Impossible d'envoyer vers {prov_name}")
                                } else {
                                    format!("Couldn't upload to {prov_name}")
                                };
                                let missing_oauth = resolve_google_oauth_client(&cfg_p).is_none();
                                show_err_p(&heading, &format!("{err:#}"), true, missing_oauth);
                            }
                            return gtk4::glib::ControlFlow::Break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            sh_busy_p.set(false);
                            scrim_p.set_visible(false);
                            refresh_p();
                            return gtk4::glib::ControlFlow::Break;
                        }
                    }
                }
                gtk4::glib::ControlFlow::Continue
            });
        })
    };

    // Wire `Retry` and `Import OAuth JSON…` inside the floating error overlay
    {
        let target_ref = Rc::clone(&active_share_target);
        let start_share = Rc::clone(&start_share_upload);
        retry_share_btn.connect_clicked(move |_| {
            let target = target_ref.borrow().clone();
            if let Some((provider, path)) = target {
                start_share(provider, path);
            }
        });
    }
    {
        let cfg_ref = config_dir.clone();
        let target_ref = Rc::clone(&active_share_target);
        let start_share = Rc::clone(&start_share_upload);
        let e_msg = err_msg_lbl.clone();
        import_oauth_btn.connect_clicked(move |btn| {
            let filter = gtk4::FileFilter::new();
            filter.set_name(Some("Google OAuth JSON"));
            filter.add_pattern("*.json");
            let chooser = gtk4::FileDialog::builder()
                .title(if fr {
                    "Sélectionner le fichier JSON OAuth Desktop Google Cloud"
                } else {
                    "Select Google Cloud Desktop OAuth JSON file"
                })
                .default_filter(&filter)
                .build();
            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            let cfg_c = cfg_ref.clone();
            let target_c = Rc::clone(&target_ref);
            let start_c = Rc::clone(&start_share);
            let msg_c = e_msg.clone();
            chooser.open(parent.as_ref(), gtk4::gio::Cancellable::NONE, move |res| {
                let Some(picked) = res.ok().and_then(|f| f.path()) else {
                    return;
                };
                match import_google_oauth_client_json_file(&cfg_c, &picked) {
                    Ok(_) => {
                        let target = target_c.borrow().clone();
                        if let Some((provider, path)) = target {
                            start_c(provider, path);
                        }
                    }
                    Err(err) => {
                        msg_c.set_text(&if fr {
                            format!("JSON OAuth invalide : {err:#}")
                        } else {
                            format!("Invalid Google OAuth JSON: {err:#}")
                        });
                    }
                }
            });
        });
    }

    let start_render_for_destination: Rc<dyn Fn(ExportDestination, PathBuf)> = {
        let st_ref = Rc::clone(&export_state);
        let doc_ref = Rc::clone(&doc);
        let sync_fn = Rc::clone(&sync_state_from_widgets);
        let scrim = overlay_scrim.clone();
        let stack = overlay_stack.clone();
        let ov_title = overlay_title_lbl.clone();
        let ov_close = overlay_close_btn.clone();
        let ov_cancel = overlay_cancel_btn.clone();
        let ov_done = overlay_done_btn.clone();
        let prog_bar = overlay_progress.clone();
        let prog_status = phase_status_lbl.clone();
        let prog_pct = phase_pct_lbl.clone();
        let prog_detail = phase_detail_lbl.clone();
        let exp_busy = Rc::clone(&export_busy);
        let exp_cancel = Arc::clone(&export_cancel);
        let export_hook = on_export_active.clone();
        let show_err = Rc::clone(&show_error_overlay);
        let show_copy = Rc::clone(&show_copy_done_overlay);
        let show_local = Rc::clone(&show_local_done_overlay);
        let start_share = Rc::clone(&start_share_upload);
        let refresh = Rc::clone(&refresh_smart_cache);
        let failed_prefix = catalog.t_or("editor.exportDialog.exportFailed", "Export failed");
        let dlg_weak = dialog.downgrade();

        Rc::new(move |dest: ExportDestination, out_path: PathBuf| {
            sync_fn();
            let (plan, fingerprint, snapshot, config, is_gif) = {
                let d = doc_ref.borrow();
                let mut st = st_ref.borrow_mut();
                st.output_path = out_path.to_string_lossy().to_string();
                st.exporting = true;
                st.progress_pct = 0;
                let fp = st.current_render_fingerprint(&d);
                let is_gif_now = st.format == ExportFormat::Gif;
                let plan_res = st.build_core_export_plan(&d);
                (plan_res, fp, d.clone(), st.clone(), is_gif_now)
            };

            let plan = match plan {
                Ok(p) => p,
                Err(err) => {
                    st_ref.borrow_mut().exporting = false;
                    show_err(&failed_prefix, &format!("{err:#}"), false, false);
                    return;
                }
            };

            exp_cancel.store(false, Ordering::Release);
            exp_busy.set(true);
            let step_prefix = if dest.share_provider().is_some() {
                if fr { "Étape 1/2 · " } else { "Step 1/2 · " }
            } else {
                ""
            };
            ov_title.set_text(dest.title(fr));
            ov_close.set_visible(false);
            ov_cancel.set_visible(true);
            ov_done.set_visible(false);
            prog_bar.set_fraction(0.0);
            prog_pct.set_text("0%");
            prog_status.set_text(&format!(
                "{step_prefix}{}",
                if fr {
                    "Préparation de l'export…"
                } else {
                    "Preparing export…"
                }
            ));
            prog_detail.set_text(&format!(
                "{}×{} @ {}fps ({} clips)",
                plan.scene.output.width,
                plan.scene.output.height,
                plan.scene.output.fps.unwrap_or(60.0),
                plan.scene.clips.len()
            ));
            stack.set_visible_child_name("progress");
            scrim.set_visible(true);

            // EXP-P0-1: Pause live preview clock & decode worker before starting GPU export.
            let mut export_guard = Some(ExportSessionGuard::begin());
            if let Some(ref hook) = export_hook {
                hook(true);
            }

            enum ExportMsg {
                Progress(u8),
                Finished(anyhow::Result<openscreen_app::native_export::NativeExportOutcome>),
            }

            let (tx, rx) = mpsc::channel::<ExportMsg>();
            let worker_cancel = Arc::clone(&exp_cancel);
            std::thread::spawn(move || {
                let tx_prog = tx.clone();
                let mut last_sent = 0;
                let res = execute_native_export_with_stats(
                    &snapshot,
                    &config,
                    worker_cancel,
                    move |frames| {
                        let pct = render_progress_pct(last_sent, frames, plan.total_frames);
                        if pct > last_sent {
                            last_sent = pct;
                            let _ = tx_prog.send(ExportMsg::Progress(pct));
                        }
                    },
                );
                let _ = tx.send(ExportMsg::Finished(res));
            });

            let st_poll = Rc::clone(&st_ref);
            let scrim_p = scrim.clone();
            let prog_bar_p = prog_bar.clone();
            let prog_status_p = prog_status.clone();
            let prog_pct_p = prog_pct.clone();
            let exp_busy_p = Rc::clone(&exp_busy);
            let exp_cancel_p = Arc::clone(&exp_cancel);
            let hook_poll = export_hook.clone();
            let show_err_p = Rc::clone(&show_err);
            let show_copy_p = Rc::clone(&show_copy);
            let show_local_p = Rc::clone(&show_local);
            let start_share_p = Rc::clone(&start_share);
            let refresh_p = Rc::clone(&refresh);
            let failed_c = failed_prefix.clone();
            let out_path_c = out_path.clone();
            let dw = dlg_weak.clone();

            gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
                if dw.upgrade().is_none() {
                    exp_cancel_p.store(true, Ordering::Release);
                    exp_busy_p.set(false);
                    export_guard.take();
                    if let Some(ref hook) = hook_poll {
                        hook(false);
                    }
                    return gtk4::glib::ControlFlow::Break;
                }
                loop {
                    match rx.try_recv() {
                        Ok(ExportMsg::Progress(pct)) => {
                            st_poll.borrow_mut().progress_pct = pct;
                            prog_bar_p.set_fraction(pct as f64 / 100.0);
                            prog_pct_p.set_text(&format!("{pct}%"));
                            prog_status_p.set_text(&format!(
                                "{step_prefix}{}",
                                if is_gif {
                                    if fr { "Rendu du GIF…" } else { "Rendering GIF…" }
                                } else if fr {
                                    "Rendu de la vidéo…"
                                } else {
                                    "Rendering video…"
                                }
                            ));
                        }
                        Ok(ExportMsg::Finished(Ok(outcome))) => {
                            st_poll.borrow_mut().exporting = false;
                            exp_busy_p.set(false);
                            export_guard.take();
                            if let Some(ref hook) = hook_poll {
                                hook(false);
                            }
                            if !outcome.cancelled {
                                st_poll.borrow_mut().record_completed_render(
                                    fingerprint.clone(),
                                    out_path_c.clone(),
                                    outcome.video_duration_s,
                                    outcome.wall_s,
                                );
                            }
                            if outcome.cancelled || exp_cancel_p.load(Ordering::Acquire) {
                                scrim_p.set_visible(false);
                                refresh_p();
                            } else {
                                st_poll.borrow_mut().progress_pct = 100;
                                match dest {
                                    ExportDestination::LocalFile => {
                                        show_local_p(
                                            out_path_c.clone(),
                                            is_gif,
                                            outcome.video_duration_s,
                                            outcome.wall_s,
                                        );
                                    }
                                    ExportDestination::CopyClipboard => {
                                        show_copy_p(out_path_c.clone(), outcome.video_duration_s);
                                    }
                                    ExportDestination::GoogleDrive => {
                                        start_share_p(ShareProvider::GoogleDrive, out_path_c.clone());
                                    }
                                    ExportDestination::YouTubeUnlisted => {
                                        start_share_p(
                                            ShareProvider::YouTubeUnlisted,
                                            out_path_c.clone(),
                                        );
                                    }
                                }
                            }
                            return gtk4::glib::ControlFlow::Break;
                        }
                        Ok(ExportMsg::Finished(Err(err))) => {
                            st_poll.borrow_mut().exporting = false;
                            exp_busy_p.set(false);
                            export_guard.take();
                            if let Some(ref hook) = hook_poll {
                                hook(false);
                            }
                            if exp_cancel_p.load(Ordering::Acquire) {
                                scrim_p.set_visible(false);
                                refresh_p();
                            } else {
                                show_err_p(&failed_c, &format!("{err:#}"), false, false);
                            }
                            return gtk4::glib::ControlFlow::Break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            st_poll.borrow_mut().exporting = false;
                            exp_busy_p.set(false);
                            export_guard.take();
                            if let Some(ref hook) = hook_poll {
                                hook(false);
                            }
                            scrim_p.set_visible(false);
                            refresh_p();
                            return gtk4::glib::ControlFlow::Break;
                        }
                    }
                }
                gtk4::glib::ControlFlow::Continue
            });
        })
    };

    // Unified destination trigger used by all 4 footer buttons
    let trigger_destination: Rc<dyn Fn(ExportDestination, Option<gtk4::Window>)> = {
        let doc_ref = Rc::clone(&doc);
        let st_ref = Rc::clone(&export_state);
        let cfg_ref = config_dir.clone();
        let mp4_r = mp4_btn.clone();
        let gif_r = gif_btn.clone();
        let exp_busy = Rc::clone(&export_busy);
        let sh_busy = Rc::clone(&share_busy);
        let refresh = Rc::clone(&refresh_smart_cache);
        let start_render = Rc::clone(&start_render_for_destination);
        let show_copy = Rc::clone(&show_copy_done_overlay);
        let start_share = Rc::clone(&start_share_upload);
        let save_title_mp4 = catalog.t_or("dialogs.fileDialogs.saveVideo", "Save Exported Video");
        let save_title_gif = catalog.t_or("dialogs.fileDialogs.saveGif", "Save Exported GIF");

        Rc::new(move |dest: ExportDestination, parent: Option<gtk4::Window>| {
            if exp_busy.get() || sh_busy.get() {
                return;
            }
            if dest.requires_mp4() && gif_r.is_active() {
                mp4_r.set_active(true);
            }
            refresh();

            let is_gif = gif_r.is_active();
            let ext = if is_gif { "gif" } else { "mp4" };

            if dest == ExportDestination::LocalFile {
                let initial_name = openscreen_core::export::sanitize_export_filename(
                    &doc_ref.borrow().project.title,
                    ext,
                );
                let filter = gtk4::FileFilter::new();
                if is_gif {
                    filter.set_name(Some("GIF"));
                    filter.add_pattern("*.gif");
                } else {
                    filter.set_name(Some("MP4"));
                    filter.add_pattern("*.mp4");
                }
                let saver = gtk4::FileDialog::builder()
                    .title(if is_gif {
                        &save_title_gif
                    } else {
                        &save_title_mp4
                    })
                    .initial_name(&initial_name)
                    .default_filter(&filter)
                    .build();
                let render_cb = Rc::clone(&start_render);
                saver.save(parent.as_ref(), gtk4::gio::Cancellable::NONE, move |res| {
                    if let Some(p) = res.ok().and_then(|f| f.path()) {
                        let final_p = if p.extension().is_none() {
                            p.with_extension(ext)
                        } else {
                            p
                        };
                        render_cb(ExportDestination::LocalFile, final_p);
                    }
                });
                return;
            }

            // Quick-export destinations (Copy / Google Drive / YouTube) reuse matching cached
            // render automatically or write directly under `<exports_root>` (zero file chooser).
            let cached_hit = {
                let d = doc_ref.borrow();
                let st = st_ref.borrow();
                if st.can_reuse_render(&d) {
                    st.last_render_path
                        .clone()
                        .map(|p| (p, st.last_render_video_duration_ms as f64 / 1000.0))
                } else {
                    None
                }
            };

            if let Some((cached_path, cached_dur_s)) = cached_hit {
                match dest {
                    ExportDestination::CopyClipboard => show_copy(cached_path, cached_dur_s),
                    ExportDestination::GoogleDrive => {
                        start_share(ShareProvider::GoogleDrive, cached_path);
                    }
                    ExportDestination::YouTubeUnlisted => {
                        start_share(ShareProvider::YouTubeUnlisted, cached_path);
                    }
                    ExportDestination::LocalFile => {}
                }
                return;
            }

            let exports_root = default_quick_exports_root(&cfg_ref);
            let title = doc_ref.borrow().project.title.clone();
            let out_path = default_quick_export_path(&exports_root, &title, ext);
            start_render(dest, out_path);
        })
    };

    {
        let trig = Rc::clone(&trigger_destination);
        copy_action_btn.connect_clicked(move |btn| {
            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            trig(ExportDestination::CopyClipboard, parent);
        });
    }
    {
        let trig = Rc::clone(&trigger_destination);
        drive_action_btn.connect_clicked(move |btn| {
            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            trig(ExportDestination::GoogleDrive, parent);
        });
    }
    {
        let trig = Rc::clone(&trigger_destination);
        youtube_action_btn.connect_clicked(move |btn| {
            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            trig(ExportDestination::YouTubeUnlisted, parent);
        });
    }
    {
        let trig = Rc::clone(&trigger_destination);
        export_action_btn.connect_clicked(move |btn| {
            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            trig(ExportDestination::LocalFile, parent);
        });
    }

    // Dialog-level close & Escape handling:
    // - While floating overlay is shown: Escape cancels active work OR hides ONLY the overlay.
    // - When floating overlay is hidden: Cancel / Escape closes the Export & Share modal.
    {
        let ec = Arc::clone(&export_cancel);
        let sc = Arc::clone(&share_cancel);
        dialog.connect_closed(move |_| {
            ec.store(true, Ordering::Release);
            sc.store(true, Ordering::Release);
        });
    }
    {
        let ec = Arc::clone(&export_cancel);
        let sc = Arc::clone(&share_cancel);
        let d_ref = dialog.clone();
        cancel_btn.connect_clicked(move |_| {
            ec.store(true, Ordering::Release);
            sc.store(true, Ordering::Release);
            d_ref.close();
        });
    }
    {
        let ec = Arc::clone(&export_cancel);
        let sc = Arc::clone(&share_cancel);
        let exp_b = Rc::clone(&export_busy);
        let sh_b = Rc::clone(&share_busy);
        let scrim = overlay_scrim.clone();
        let status_l = phase_status_lbl.clone();
        let hide = Rc::clone(&hide_overlay);
        let d_weak = dialog.downgrade();
        let esc = gtk4::EventControllerKey::new();
        esc.set_propagation_phase(gtk4::PropagationPhase::Capture);
        esc.connect_key_pressed(move |_, keyval, _, _| {
            if keyval == gdk::Key::Escape {
                if scrim.get_visible() {
                    if exp_b.get() || sh_b.get() {
                        ec.store(true, Ordering::Release);
                        sc.store(true, Ordering::Release);
                        status_l.set_text(if fr { "Annulation…" } else { "Cancelling…" });
                    } else {
                        hide();
                    }
                    return gtk4::glib::Propagation::Stop;
                }
                ec.store(true, Ordering::Release);
                sc.store(true, Ordering::Release);
                if let Some(d) = d_weak.upgrade() {
                    d.close();
                }
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
        dialog.add_controller(esc);
    }

    apply_interactive_cursors(&root_overlay);
    dialog.set_child(Some(&root_overlay));
    dialog
}

// =============================================================================
// Edit Clip Dialog (`dlg.edit_clip.full`: Play/Pause + preview playback + crop + trim + multi-clip)
// =============================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum CropDragMode {
    None,
    Move,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

fn classify_crop_drag_mode(
    vp: (f64, f64, f64, f64),
    r: AxcutClipCropRegion,
    x: f64,
    y: f64,
) -> CropDragMode {
    let rx = vp.0 + r.x * vp.2;
    let ry = vp.1 + r.y * vp.3;
    let rw = r.width * vp.2;
    let rh = r.height * vp.3;
    let tol = 18.0;
    let near_l = (x - rx).abs() <= tol;
    let near_r = (x - (rx + rw)).abs() <= tol;
    let near_t = (y - ry).abs() <= tol;
    let near_b = (y - (ry + rh)).abs() <= tol;
    let inside = (rx..=rx + rw).contains(&x) && (ry..=ry + rh).contains(&y);
    match (near_l, near_r, near_t, near_b, inside) {
        (true, _, true, _, _) => CropDragMode::TopLeft,
        (_, true, true, _, _) => CropDragMode::TopRight,
        (true, _, _, true, _) => CropDragMode::BottomLeft,
        (_, true, _, true, _) => CropDragMode::BottomRight,
        (true, _, _, _, _) => CropDragMode::Left,
        (_, true, _, _, _) => CropDragMode::Right,
        (_, _, true, _, _) => CropDragMode::Top,
        (_, _, _, true, _) => CropDragMode::Bottom,
        (_, _, _, _, true) => CropDragMode::Move,
        _ => CropDragMode::None,
    }
}

fn crop_drag_cursor_name(mode: CropDragMode, dragging: bool) -> &'static str {
    match mode {
        CropDragMode::TopLeft | CropDragMode::BottomRight => "nwse-resize",
        CropDragMode::TopRight | CropDragMode::BottomLeft => "nesw-resize",
        CropDragMode::Left | CropDragMode::Right => "ew-resize",
        CropDragMode::Top | CropDragMode::Bottom => "ns-resize",
        CropDragMode::Move => {
            if dragging {
                "grabbing"
            } else {
                "grab"
            }
        }
        CropDragMode::None => "default",
    }
}

fn compute_ratio_crop(source_w: f64, source_h: f64, target_ratio: f64) -> AxcutClipCropRegion {
    let src_aspect = (source_w / source_h.max(1.0)).max(0.05);
    let (cw, ch) = if src_aspect > target_ratio {
        ((target_ratio / src_aspect).clamp(0.08, 1.0), 1.0)
    } else {
        (1.0, (src_aspect / target_ratio).clamp(0.08, 1.0))
    };
    AxcutClipCropRegion {
        x: (1.0 - cw) * 0.5,
        y: (1.0 - ch) * 0.5,
        width: cw,
        height: ch,
    }
}

/// Build an untrimmed single-clip preview document covering `0..orig_dur` of `clip_id`
/// so `AsyncVideoDecodeWorker` can preview any source frame inside the Edit Clip modal.
fn build_single_clip_preview_doc(
    doc: &AxcutDocument,
    clip_id: &str,
    orig_dur: f64,
) -> Option<AxcutDocument> {
    let clip = doc.timeline.clips.iter().find(|c| c.id == clip_id)?;
    let mut single = doc.clone();
    single.timeline.trim_ranges.clear();
    single.timeline.speed_ranges.clear();
    let mut full_clip = clip.clone();
    full_clip.source_start_sec = 0.0;
    full_clip.source_end_sec = Some(orig_dur.max(0.2));
    full_clip.timeline_start_sec = 0.0;
    full_clip.timeline_end_sec = orig_dur.max(0.2);
    single.timeline.clips = vec![full_clip];
    Some(single)
}

/// Dependencies for the Edit Clip modal (`dlg.edit_clip.full`).
pub struct EditClipDialogDeps {
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub history: Rc<RefCell<CommandHistory>>,
    pub clip_id: String,
    pub preview_frame: Option<DecodedFrame>,
    pub crop_override: Option<(f64, f64, f64, f64, f64, f64)>,
    pub video_worker: Option<Rc<AsyncVideoDecodeWorker>>,
    pub audio_worker: Option<Rc<LiveAudioWorker>>,
    pub on_doc_changed: Rc<dyn Fn()>,
}

/// Centered Edit Clip modal with multi-clip picker, live preview + Play/Pause playback & scrubber,
/// draggable crop frame, Ratio presets, immediate `0°`/`180°` flip, Trim in/out controls, Reset,
/// Cancel, and Undoable Apply.
pub fn build_edit_clip_dialog(deps: EditClipDialogDeps, catalog: &LocaleCatalog) -> adw::Dialog {
    let doc = deps.doc;
    let history = deps.history;
    let clip_id = deps.clip_id;
    let video_worker = deps.video_worker;
    let audio_worker = deps.audio_worker;
    let on_doc_changed = deps.on_doc_changed;

    let fr = catalog.locale.starts_with("fr");
    let dialog = adw::Dialog::new();
    let title_str = catalog.t_or("editor.editClipDialog.title", "Edit clip");
    dialog.set_title(&title_str);
    dialog.set_content_width(740);
    dialog.set_content_height(560);

    let read_clip_meta = |d: &AxcutDocument, cid: &str| {
        let clip = d.timeline.clips.iter().find(|c| c.id == cid);
        let asset = clip.and_then(|c| d.assets.iter().find(|a| a.id == c.asset_id));
        let dimensions = asset
            .and_then(|a| a.video.as_ref())
            .filter(|v| v.width > 0 && v.height > 0)
            .map(|v| (v.width as f64, v.height as f64))
            .unwrap_or((1920.0, 1080.0));
        let orig_dur = asset
            .and_then(|a| a.duration_sec)
            .or_else(|| clip.and_then(|c| c.source_end_sec))
            .unwrap_or(12.0)
            .max(0.2);
        let clip_start = clip
            .map(|c| c.source_start_sec)
            .unwrap_or(0.0)
            .clamp(0.0, orig_dur);
        let clip_end = clip
            .and_then(|c| c.source_end_sec)
            .unwrap_or(orig_dur)
            .clamp((clip_start + 0.1).min(orig_dur), orig_dur);
        (
            asset
                .map(|a| a.label.clone())
                .unwrap_or_else(|| "screen.mp4".to_string()),
            orig_dur,
            clip_start,
            clip_end,
            clip.map(display_crop).unwrap_or(FULL_FRAME),
            clip.is_some_and(|c| c.rotation == Some(180)),
            dimensions,
        )
    };

    let (asset_label, orig_dur, clip_start, clip_end, cur_crop, was_turned, dimensions) =
        read_clip_meta(&doc.borrow(), &clip_id);

    let active_clip_id = Rc::new(RefCell::new(clip_id.clone()));
    let dims_state = Rc::new(Cell::new(dimensions));
    let orig_dur_state = Rc::new(Cell::new(orig_dur));
    let turned = Rc::new(Cell::new(was_turned));
    let (init_cx, init_cy, init_cw, init_ch, init_ts, init_te) = deps.crop_override.unwrap_or((
        cur_crop.x,
        cur_crop.y,
        cur_crop.width,
        cur_crop.height,
        clip_start,
        clip_end,
    ));
    let crop_state = Rc::new(Cell::new(AxcutClipCropRegion {
        x: init_cx,
        y: init_cy,
        width: init_cw,
        height: init_ch,
    }));
    let trim_state = Rc::new(Cell::new((init_ts, init_te)));
    let locked_ratio: Rc<Cell<Option<f64>>> = Rc::new(Cell::new(None));
    let syncing = Rc::new(Cell::new(false));
    let preview_frame_state: Rc<RefCell<Option<DecodedFrame>>> =
        Rc::new(RefCell::new(deps.preview_frame));
    let clip_playing = Rc::new(Cell::new(false));
    let clip_playhead = Rc::new(Cell::new(init_ts));
    let preview_doc_cache: Rc<RefCell<Option<AxcutDocument>>> = Rc::new(RefCell::new(
        build_single_clip_preview_doc(&doc.borrow(), &clip_id, orig_dur),
    ));

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    root.set_margin_top(18);
    root.set_margin_bottom(16);
    root.set_margin_start(22);
    root.set_margin_end(22);

    // Header
    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let h_txt = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    h_txt.set_hexpand(true);
    let t_lbl = gtk4::Label::new(Some(&title_str));
    t_lbl.add_css_class("title-2");
    t_lbl.set_xalign(0.0);
    let s_lbl = gtk4::Label::new(Some(&asset_label));
    s_lbl.add_css_class("caption");
    s_lbl.add_css_class("openscreen-muted");
    s_lbl.set_xalign(0.0);
    h_txt.append(&t_lbl);
    h_txt.append(&s_lbl);
    let close_b = gtk4::Button::new();
    close_b.add_css_class("flat");
    close_b.set_valign(gtk4::Align::Start);
    close_b.set_tooltip_text(Some(&catalog.t_or("common.actions.close", "Close")));
    close_b.set_child(Some(&lucide_image(
        VectorIcon::Close,
        16,
        "#8b95a3",
        "window-close-symbolic",
    )));
    {
        let d_ref = dialog.clone();
        close_b.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    hdr.append(&h_txt);
    hdr.append(&close_b);
    root.append(&hdr);

    // Scrollable body between fixed header and pinned footer so 720p screens never clip bottom controls
    let body_scroll = gtk4::ScrolledWindow::new();
    body_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
    body_scroll.set_vscrollbar_policy(gtk4::PolicyType::Automatic);
    body_scroll.set_propagate_natural_height(true);
    body_scroll.set_min_content_height(0);
    body_scroll.set_vexpand(true);
    let body_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    body_box.set_vexpand(true);
    body_scroll.set_child(Some(&body_box));
    root.append(&body_scroll);

    // Multi-clip picker strip (when project has multiple clips)
    let clip_list: Vec<(String, String)> = doc
        .borrow()
        .timeline
        .clips
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.clone(), format!("Clip {}", i + 1)))
        .collect();
    let clip_picker_buttons: Rc<RefCell<Vec<(String, gtk4::ToggleButton)>>> =
        Rc::new(RefCell::new(Vec::new()));
    if clip_list.len() > 1 {
        let clip_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let mut first_c: Option<gtk4::ToggleButton> = None;
        for (cid, clbl) in &clip_list {
            let b = gtk4::ToggleButton::with_label(clbl);
            b.add_css_class("openscreen-seg-btn");
            if let Some(f) = &first_c {
                b.set_group(Some(f));
            } else {
                first_c = Some(b.clone());
            }
            if *cid == clip_id {
                b.set_active(true);
            }
            clip_picker_buttons
                .borrow_mut()
                .push((cid.clone(), b.clone()));
            clip_row.append(&b);
        }
        body_box.append(&clip_row);
    }

    // Video preview canvas with white L-shaped crop handles + dim exterior mask + live drag
    let crop_canvas = gtk4::DrawingArea::new();
    crop_canvas.set_content_height(if clip_list.len() > 1 { 218 } else { 244 });
    crop_canvas.set_hexpand(true);
    mark_custom_cursor(&crop_canvas);
    crop_canvas.set_cursor_from_name(Some("default"));
    fn viewport_rect(wf: f64, hf: f64, (sw, sh): (f64, f64)) -> (f64, f64, f64, f64) {
        let aspect = (sw / sh.max(1.0)).max(0.1);
        let (vw, vh) = if wf / hf.max(1.0) > aspect {
            (hf * aspect, hf)
        } else {
            (wf, wf / aspect)
        };
        ((wf - vw) * 0.5, (hf - vh) * 0.5, vw, vh)
    }
    {
        let frame_rc = Rc::clone(&preview_frame_state);
        let cs_ref = Rc::clone(&crop_state);
        let rotation = Rc::clone(&turned);
        let ds_ref = Rc::clone(&dims_state);
        crop_canvas.set_draw_func(move |_area, cr, w, h| {
            let wf = w as f64;
            let hf = h as f64;
            let (sw, sh) = ds_ref.get();
            let aspect = (sw / sh.max(1.0)).max(0.1);
            let (vx, vy, vw, vh) = viewport_rect(wf, hf, (sw, sh));

            if let Some(frame) = frame_rc.borrow().as_ref() {
                paint_clip_frame(
                    cr,
                    frame,
                    (vx, vy, vw, vh),
                    aspect,
                    FULL_FRAME,
                    rotation.get(),
                );
            } else {
                cr.set_source_rgb(0.08, 0.10, 0.14);
                cr.rectangle(vx, vy, vw, vh);
                let _ = cr.fill();
            }

            let AxcutClipCropRegion {
                x: cx,
                y: cy,
                width: cw,
                height: ch,
            } = cs_ref.get();
            let rx = vx + cx * vw;
            let ry = vy + cy * vh;
            let rw = cw * vw;
            let rh = ch * vh;

            // Dimmed exterior outside crop rect
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.58);
            cr.rectangle(vx, vy, vw, (ry - vy).max(0.0));
            cr.rectangle(vx, ry + rh, vw, (vy + vh - (ry + rh)).max(0.0));
            cr.rectangle(vx, ry, (rx - vx).max(0.0), rh);
            cr.rectangle(rx + rw, ry, (vx + vw - (rx + rw)).max(0.0), rh);
            let _ = cr.fill();

            // Crisp white crop border + corner/edge handles
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.5);
            cr.rectangle(rx, ry, rw, rh);
            let _ = cr.stroke();
            cr.set_line_width(3.5);
            let arm = 16.0_f64.min(rw * 0.35).min(rh * 0.35);
            for (hx, hy, dx, dy) in [
                (rx, ry, arm, arm),
                (rx + rw, ry, -arm, arm),
                (rx, ry + rh, arm, -arm),
                (rx + rw, ry + rh, -arm, -arm),
            ] {
                cr.move_to(hx, hy + dy);
                cr.line_to(hx, hy);
                cr.line_to(hx + dx, hy);
                let _ = cr.stroke();
            }
            cr.move_to(rx + rw * 0.5 - 12.0, ry);
            cr.line_to(rx + rw * 0.5 + 12.0, ry);
            cr.move_to(rx + rw * 0.5 - 12.0, ry + rh);
            cr.line_to(rx + rw * 0.5 + 12.0, ry + rh);
            cr.move_to(rx, ry + rh * 0.5 - 12.0);
            cr.line_to(rx, ry + rh * 0.5 + 12.0);
            cr.move_to(rx + rw, ry + rh * 0.5 - 12.0);
            cr.line_to(rx + rw, ry + rh * 0.5 + 12.0);
            let _ = cr.stroke();
        });
    }
    body_box.append(&crop_canvas);

    let fmt_t = |s: f64| {
        let mins = (s / 60.0).floor() as u64;
        let rem = (s - (mins as f64) * 60.0).max(0.0);
        format!("{mins}:{rem:04.1}")
    };

    // Preview Transport Row: [Play / Pause] + current playhead timecode + duration stats
    let transport_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
    let play_btn = gtk4::Button::new();
    play_btn.add_css_class("openscreen-seg-btn");
    play_btn.set_tooltip_text(Some(if fr {
        "Lecture / Pause de l'aperçu (Espace)"
    } else {
        "Play / Pause clip preview (Space)"
    }));
    let play_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let play_icon_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    play_icon_box.append(&lucide_image(
        VectorIcon::Play,
        14,
        crate::theme::BRAND_HEX,
        "media-playback-start-symbolic",
    ));
    let play_lbl = gtk4::Label::new(Some(if fr { "Lire" } else { "Play" }));
    play_inner.append(&play_icon_box);
    play_inner.append(&play_lbl);
    play_btn.set_child(Some(&play_inner));

    let playhead_lbl = gtk4::Label::new(Some(&format!("{} / {}", fmt_t(init_ts), fmt_t(orig_dur))));
    playhead_lbl.add_css_class("caption");
    playhead_lbl.add_css_class("monospace");
    playhead_lbl.set_hexpand(true);
    playhead_lbl.set_xalign(0.0);

    let make_stat = |val: String, cap: &str| {
        let vb = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let v = gtk4::Label::new(Some(&val));
        v.add_css_class("heading");
        v.set_xalign(0.0);
        let c = gtk4::Label::new(Some(cap));
        c.add_css_class("caption");
        c.add_css_class("openscreen-muted");
        c.set_xalign(0.0);
        vb.append(&v);
        vb.append(&c);
        (vb, v)
    };
    let (ts0, te0) = trim_state.get();
    let (orig_box, orig_val_lbl) = make_stat(
        fmt_t(orig_dur),
        &catalog.t_or(
            "editor.editClipDialog.originalDuration",
            "Original duration",
        ),
    );
    let (range_box, range_val_lbl) = make_stat(
        format!("{}–{}", fmt_t(ts0), fmt_t(te0)),
        &catalog.t_or("editor.editClipDialog.trimRange", "Trim range"),
    );
    let (final_box, final_val_lbl) = make_stat(
        fmt_t((te0 - ts0).max(0.0)),
        &catalog.t_or("editor.editClipDialog.duration", "Final duration"),
    );
    transport_row.append(&play_btn);
    transport_row.append(&playhead_lbl);
    transport_row.append(&orig_box);
    transport_row.append(&range_box);
    transport_row.append(&final_box);
    body_box.append(&transport_row);

    // Trim range visual bar with live playhead marker & interactive scrub
    let trim_bar = gtk4::DrawingArea::new();
    trim_bar.set_content_height(46);
    trim_bar.set_hexpand(true);
    mark_custom_cursor(&trim_bar);
    trim_bar.set_cursor_from_name(Some("ew-resize"));
    trim_bar.set_tooltip_text(Some(if fr {
        "Cliquer ou glisser pour parcourir l'aperçu du clip"
    } else {
        "Click or drag to scrub clip preview"
    }));
    {
        let ts_ref = Rc::clone(&trim_state);
        let dur_ref = Rc::clone(&orig_dur_state);
        let ph_ref = Rc::clone(&clip_playhead);
        trim_bar.set_draw_func(move |_area, cr, w, h| {
            let wf = w as f64;
            let orig = dur_ref.get().max(0.1);
            let (s, e) = ts_ref.get();
            cr.set_source_rgba(0.55, 0.60, 0.68, 0.85);
            cr.set_font_size(10.5);
            cr.move_to(0.0, 12.0);
            let _ = cr.show_text("0:00.0");
            let mins = (orig / 60.0).floor() as u64;
            let rem = orig - (mins as f64) * 60.0;
            let end_lbl = format!("{mins}:{rem:04.1}");
            cr.move_to((wf - 40.0).max(40.0), 12.0);
            let _ = cr.show_text(&end_lbl);

            let bar_y = 18.0;
            let bar_h = (h as f64 - 22.0).max(20.0);
            cr.set_source_rgb(0.14, 0.16, 0.21);
            cr.rectangle(0.0, bar_y, wf, bar_h);
            let _ = cr.fill();

            let x0 = (s / orig).clamp(0.0, 1.0) * wf;
            let x1 = (e / orig).clamp(0.0, 1.0) * wf;
            let g = gtk4::cairo::LinearGradient::new(x0, bar_y, x1, bar_y);
            crate::theme::set_clip_gradient(&g);
            let _ = cr.set_source(&g);
            cr.rectangle(x0, bar_y, (x1 - x0).max(12.0), bar_h);
            let _ = cr.fill();

            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(2.5);
            cr.move_to(x0 + 1.5, bar_y);
            cr.line_to(x0 + 1.5, bar_y + bar_h);
            cr.move_to(x1 - 1.5, bar_y);
            cr.line_to(x1 - 1.5, bar_y + bar_h);
            let _ = cr.stroke();

            // Live playhead indicator
            let ph_x = (ph_ref.get() / orig).clamp(0.0, 1.0) * wf;
            cr.set_source_rgb(0.98, 0.45, 0.22);
            cr.set_line_width(2.0);
            cr.move_to(ph_x, bar_y - 3.0);
            cr.line_to(ph_x, bar_y + bar_h + 2.0);
            let _ = cr.stroke();
        });
    }
    body_box.append(&trim_bar);

    let set_play_visual = {
        let icon_b = play_icon_box.clone();
        let lbl_b = play_lbl.clone();
        Rc::new(move |is_playing: bool| {
            while let Some(ch) = icon_b.first_child() {
                icon_b.remove(&ch);
            }
            if is_playing {
                icon_b.append(&lucide_image(
                    VectorIcon::Pause,
                    14,
                    crate::theme::BRAND_HEX,
                    "media-playback-pause-symbolic",
                ));
                lbl_b.set_text("Pause");
            } else {
                icon_b.append(&lucide_image(
                    VectorIcon::Play,
                    14,
                    crate::theme::BRAND_HEX,
                    "media-playback-start-symbolic",
                ));
                lbl_b.set_text(if fr { "Lire" } else { "Play" });
            }
        })
    };

    let request_preview_frame = {
        let vid_opt = video_worker.clone();
        let pdoc_ref = Rc::clone(&preview_doc_cache);
        let frame_rc = Rc::clone(&preview_frame_state);
        let canvas = crop_canvas.clone();
        let tb = trim_bar.clone();
        let ph_l = playhead_lbl.clone();
        let dur_ref = Rc::clone(&orig_dur_state);
        let dlg_weak = dialog.downgrade();
        Rc::new(move |sec: f64, scrubbing: bool| {
            if let Some(ref vid) = vid_opt {
                if let Some(ref pdoc) = *pdoc_ref.borrow() {
                    let prev_seq = frame_rc.borrow().as_ref().map(|f| f.seq);
                    vid.request_timeline_time(pdoc, sec, scrubbing);
                    let mut got_new = false;
                    if let (Some(frame), _, _) = vid.latest_snapshot() {
                        got_new = Some(frame.seq) != prev_seq;
                        *frame_rc.borrow_mut() = Some(frame);
                    }
                    // Async decode may still be in flight (especially right after opening from
                    // SSOT Vulkan preview where `stage.latest_frame` is `None`, or switching clips).
                    // Poll briefly until the decoded frame arrives or the dialog closes.
                    if !got_new || scrubbing {
                        let vid_later = Rc::clone(vid);
                        let frame_later = Rc::clone(&frame_rc);
                        let canvas_later = canvas.downgrade();
                        let dlg_poll = dlg_weak.clone();
                        let attempts = Rc::new(Cell::new(0_u8));
                        gtk4::glib::timeout_add_local(Duration::from_millis(50), move || {
                            if dlg_poll.upgrade().is_none() {
                                return gtk4::glib::ControlFlow::Break;
                            }
                            let n = attempts.get().saturating_add(1);
                            attempts.set(n);
                            if let (Some(frame), _, _) = vid_later.latest_snapshot() {
                                let changed =
                                    frame_later.borrow().as_ref().map(|f| f.seq) != Some(frame.seq);
                                *frame_later.borrow_mut() = Some(frame);
                                if changed {
                                    if let Some(cv) = canvas_later.upgrade() {
                                        cv.queue_draw();
                                    }
                                    return gtk4::glib::ControlFlow::Break;
                                }
                            }
                            if n >= 60 {
                                gtk4::glib::ControlFlow::Break
                            } else {
                                gtk4::glib::ControlFlow::Continue
                            }
                        });
                    }
                }
            }
            ph_l.set_text(&format!("{} / {}", fmt_t(sec), fmt_t(dur_ref.get())));
            canvas.queue_draw();
            tb.queue_draw();
        })
    };

    // Seed initial clip frame immediately when opened from SSOT Vulkan preview (where
    // `stage.latest_frame` is `None` because the raw video worker stays paused).
    if video_worker.is_some() {
        request_preview_frame(init_ts, false);
    }

    let stop_clip_playback = {
        let playing_ref = Rc::clone(&clip_playing);
        let aud_opt = audio_worker.clone();
        let set_vis = Rc::clone(&set_play_visual);
        Rc::new(move || {
            if playing_ref.replace(false) {
                if let Some(ref aud) = aud_opt {
                    let (t, _) = aud.read_heard_state();
                    aud.set_playing(false, t);
                }
                set_vis(false);
            }
        })
    };

    let toggle_clip_play: Rc<dyn Fn()> = {
        let playing_ref = Rc::clone(&clip_playing);
        let ph_ref = Rc::clone(&clip_playhead);
        let ts_ref = Rc::clone(&trim_state);
        let aud_opt = audio_worker.clone();
        let doc_ref = Rc::clone(&doc);
        let acid_ref = Rc::clone(&active_clip_id);
        let set_vis = Rc::clone(&set_play_visual);
        let req_frame = Rc::clone(&request_preview_frame);
        let d_weak = dialog.downgrade();

        Rc::new(move || {
            let next = !playing_ref.get();
            if !next {
                playing_ref.set(false);
                if let Some(ref aud) = aud_opt {
                    let (t, _) = aud.read_heard_state();
                    aud.set_playing(false, t);
                }
                set_vis(false);
                return;
            }

            let (ts, te) = ts_ref.get();
            let mut start_ph = ph_ref.get();
            if start_ph < ts || start_ph >= te - 0.05 {
                start_ph = ts;
                ph_ref.set(start_ph);
            }
            playing_ref.set(true);
            set_vis(true);
            req_frame(start_ph, false);

            if let Some(ref aud) = aud_opt {
                let cid = acid_ref.borrow().clone();
                let tl_t = doc_ref
                    .borrow()
                    .timeline
                    .clips
                    .iter()
                    .find(|c| c.id == cid)
                    .map(|c| {
                        (c.timeline_start_sec + (start_ph - c.source_start_sec).max(0.0))
                            .clamp(c.timeline_start_sec, c.timeline_end_sec)
                    })
                    .unwrap_or(0.0);
                aud.set_playing(true, tl_t);
            }

            let play_t = Rc::clone(&playing_ref);
            let ph_t = Rc::clone(&ph_ref);
            let ts_t = Rc::clone(&ts_ref);
            let aud_t = aud_opt.clone();
            let vis_t = Rc::clone(&set_vis);
            let req_t = Rc::clone(&req_frame);
            let dw = d_weak.clone();
            let last_tick = Rc::new(Cell::new(Instant::now()));

            gtk4::glib::timeout_add_local(Duration::from_millis(33), move || {
                if !play_t.get() || dw.upgrade().is_none() {
                    return gtk4::glib::ControlFlow::Break;
                }
                let now = Instant::now();
                let dt = now.duration_since(last_tick.replace(now)).as_secs_f64();
                let (_, te_cur) = ts_t.get();
                let next_ph = ph_t.get() + dt;
                if next_ph >= te_cur {
                    ph_t.set(te_cur);
                    play_t.set(false);
                    if let Some(ref aud) = aud_t {
                        let (t, _) = aud.read_heard_state();
                        aud.set_playing(false, t);
                    }
                    vis_t(false);
                    req_t(te_cur, false);
                    return gtk4::glib::ControlFlow::Break;
                }
                ph_t.set(next_ph);
                req_t(next_ph, false);
                gtk4::glib::ControlFlow::Continue
            });
        })
    };

    {
        let toggle_cb = Rc::clone(&toggle_clip_play);
        play_btn.connect_clicked(move |_| toggle_cb());
    }

    let trim_start_spin = gtk4::SpinButton::with_range(0.0, (orig_dur - 0.1).max(0.0), 0.1);
    trim_start_spin.set_digits(1);
    trim_start_spin.set_value(ts0);
    let trim_end_spin = gtk4::SpinButton::with_range(0.1, orig_dur.max(0.2), 0.1);
    trim_end_spin.set_digits(1);
    trim_end_spin.set_value(te0);

    // Click & drag on trim_bar moves the edge under the pointer, or scrubs the preview.
    {
        let grip = Rc::new(Cell::new(None));
        let grip_under = {
            let (tb, ts, dur) = (trim_bar.clone(), Rc::clone(&trim_state), Rc::clone(&orig_dur_state));
            Rc::new(move |x: f64| {
                let px = tb.width().max(1) as f64 / dur.get().max(0.1);
                let (s, e) = ts.get();
                trim_grip_at(x, s * px, e * px)
            })
        };
        {
            let (tb, under) = (trim_bar.clone(), Rc::clone(&grip_under));
            let motion = gtk4::EventControllerMotion::new();
            motion.connect_motion(move |_, x, _| {
                tb.set_cursor_from_name(under(x).map(|_| "ew-resize"));
            });
            trim_bar.add_controller(motion);
        }
        let click = gtk4::GestureClick::new();
        click.set_button(1);
        let drag = gtk4::GestureDrag::new();
        drag.set_button(1);
        let drag_x0 = Rc::new(Cell::new(0.0_f64));
        {
            let dur_ref = Rc::clone(&orig_dur_state);
            let ph_ref = Rc::clone(&clip_playhead);
            let req_frame = Rc::clone(&request_preview_frame);
            let stop_cb = Rc::clone(&stop_clip_playback);
            let tb_c = trim_bar.clone();
            let x0_c = Rc::clone(&drag_x0);
            let grip = Rc::clone(&grip);
            click.connect_pressed(move |_, _, x, _| {
                stop_cb();
                x0_c.set(x);
                grip.set(grip_under(x));
                if grip.get().is_some() {
                    return;
                }
                let wf = tb_c.width().max(1) as f64;
                let orig = dur_ref.get().max(0.1);
                let sec = (x / wf).clamp(0.0, 1.0) * orig;
                ph_ref.set(sec);
                req_frame(sec, true);
            });
        }
        {
            let stop_cb = Rc::clone(&stop_clip_playback);
            let x0_b = Rc::clone(&drag_x0);
            drag.connect_drag_begin(move |g, x, _| {
                g.set_state(gtk4::EventSequenceState::Claimed);
                stop_cb();
                x0_b.set(x);
            });
        }
        {
            let dur_ref = Rc::clone(&orig_dur_state);
            let ph_ref = Rc::clone(&clip_playhead);
            let req_frame = Rc::clone(&request_preview_frame);
            let tb_u = trim_bar.clone();
            let x0_u = Rc::clone(&drag_x0);
            let trim = Rc::clone(&trim_state);
            let (start_sp, end_sp) = (trim_start_spin.clone(), trim_end_spin.clone());
            drag.connect_drag_update(move |_, ox, _| {
                let wf = tb_u.width().max(1) as f64;
                let orig = dur_ref.get().max(0.1);
                let sec = ((x0_u.get() + ox) / wf).clamp(0.0, 1.0) * orig;
                let (s, e) = trim.get();
                // The number fields own the trim: they move the preview and the labels.
                match grip.get() {
                    Some(TrimGrip::Start) => return start_sp.set_value(sec.min(e - 0.1)),
                    Some(TrimGrip::End) => return end_sp.set_value(sec.max(s + 0.1)),
                    None => {}
                }
                ph_ref.set(sec);
                req_frame(sec, true);
            });
        }
        trim_bar.add_controller(click.clone());
        trim_bar.add_controller(drag.clone());
        drag.group_with(&click);
    }

    // Cleanup playback & restore main document video worker when dialog closes
    {
        let stop_cb = Rc::clone(&stop_clip_playback);
        let vid_opt = video_worker.clone();
        let doc_ref = Rc::clone(&doc);
        dialog.connect_closed(move |_| {
            stop_cb();
            if let Some(ref vid) = vid_opt {
                vid.sync_document(&doc_ref.borrow(), 0.0);
            }
        });
    }

    // Escape closes dialog; Space toggles Play/Pause when not typing in an Entry/SpinButton
    {
        let d_weak = dialog.downgrade();
        let toggle_cb = Rc::clone(&toggle_clip_play);
        let key_ctrl = gtk4::EventControllerKey::new();
        key_ctrl.connect_key_pressed(move |ctrl, keyval, _, _| {
            if keyval == gdk::Key::Escape {
                if let Some(d) = d_weak.upgrade() {
                    d.close();
                }
                return gtk4::glib::Propagation::Stop;
            }
            if keyval == gdk::Key::space {
                let typing = ctrl
                    .widget()
                    .and_then(|w| w.root())
                    .and_then(|r| r.downcast::<gtk4::Window>().ok())
                    .and_then(|win| gtk4::prelude::GtkWindowExt::focus(&win))
                    .is_some_and(|f| {
                        f.is::<gtk4::Text>() || f.is::<gtk4::Entry>() || f.is::<gtk4::SpinButton>()
                    });
                if !typing {
                    toggle_cb();
                    return gtk4::glib::Propagation::Stop;
                }
            }
            gtk4::glib::Propagation::Proceed
        });
        root.add_controller(key_ctrl);
    }

    // Trim In / Out numeric controls
    let trim_ctrl_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    let start_lbl = gtk4::Label::new(Some(if fr { "Début (s)" } else { "In (s)" }));
    start_lbl.add_css_class("caption");
    let end_lbl = gtk4::Label::new(Some(if fr { "Fin (s)" } else { "Out (s)" }));
    end_lbl.add_css_class("caption");
    trim_ctrl_row.append(&start_lbl);
    trim_ctrl_row.append(&trim_start_spin);
    trim_ctrl_row.append(&end_lbl);
    trim_ctrl_row.append(&trim_end_spin);
    body_box.append(&trim_ctrl_row);

    let update_trim_ui = {
        let ts_ref = Rc::clone(&trim_state);
        let dur_ref = Rc::clone(&orig_dur_state);
        let orig_l = orig_val_lbl.clone();
        let range_l = range_val_lbl.clone();
        let final_l = final_val_lbl.clone();
        let tb_ref = trim_bar.clone();
        Rc::new(move || {
            let (s, e) = ts_ref.get();
            orig_l.set_text(&fmt_t(dur_ref.get()));
            range_l.set_text(&format!("{}–{}", fmt_t(s), fmt_t(e)));
            final_l.set_text(&fmt_t((e - s).max(0.0)));
            tb_ref.queue_draw();
        })
    };
    {
        let ts_ref = Rc::clone(&trim_state);
        let end_sp = trim_end_spin.clone();
        let sync_ref = Rc::clone(&syncing);
        let upd = Rc::clone(&update_trim_ui);
        let ph_ref = Rc::clone(&clip_playhead);
        let req_frame = Rc::clone(&request_preview_frame);
        trim_start_spin.connect_value_changed(move |sp| {
            if sync_ref.get() {
                return;
            }
            let (_, e) = ts_ref.get();
            let s = sp.value().clamp(0.0, (e - 0.1).max(0.0));
            ts_ref.set((s, e.max(s + 0.1)));
            if end_sp.value() < s + 0.1 {
                let prev = sync_ref.replace(true);
                end_sp.set_value(s + 0.1);
                sync_ref.set(prev);
            }
            ph_ref.set(s);
            req_frame(s, true);
            upd();
        });
    }
    {
        let ts_ref = Rc::clone(&trim_state);
        let start_sp = trim_start_spin.clone();
        let dur_ref = Rc::clone(&orig_dur_state);
        let sync_ref = Rc::clone(&syncing);
        let upd = Rc::clone(&update_trim_ui);
        let ph_ref = Rc::clone(&clip_playhead);
        let req_frame = Rc::clone(&request_preview_frame);
        trim_end_spin.connect_value_changed(move |sp| {
            if sync_ref.get() {
                return;
            }
            let (s, _) = ts_ref.get();
            let e = sp.value().clamp(s + 0.1, dur_ref.get().max(0.2));
            ts_ref.set((s.clamp(0.0, (e - 0.1).max(0.0)), e));
            if start_sp.value() > e - 0.1 {
                let prev = sync_ref.replace(true);
                start_sp.set_value((e - 0.1).max(0.0));
                sync_ref.set(prev);
            }
            ph_ref.set(e);
            req_frame(e, true);
            upd();
        });
    }

    // Ratio + Rotation row
    let rr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let r_lbl = gtk4::Label::new(Some(&catalog.t_or("settings.crop.ratio", "Ratio")));
    r_lbl.add_css_class("heading");
    rr_row.append(&r_lbl);
    let ratio_specs: &[(&str, Option<f64>)] = &[
        ("Free", None),
        ("16:9", Some(16.0 / 9.0)),
        ("9:16", Some(9.0 / 16.0)),
        ("1:1", Some(1.0)),
        ("4:3", Some(4.0 / 3.0)),
        ("4:5", Some(4.0 / 5.0)),
        ("16:10", Some(16.0 / 10.0)),
        ("10:16", Some(10.0 / 16.0)),
    ];
    let free_label = catalog.t_or("settings.crop.free", "Free");
    let mut ratio_buttons: Vec<(Option<f64>, gtk4::ToggleButton)> = Vec::new();
    let mut first_r: Option<gtk4::ToggleButton> = None;
    for (idx, &(lbl, ratio)) in ratio_specs.iter().enumerate() {
        let disp = if idx == 0 { free_label.as_str() } else { lbl };
        let b = gtk4::ToggleButton::with_label(disp);
        b.add_css_class("openscreen-seg-btn");
        if let Some(f) = &first_r {
            b.set_group(Some(f));
        } else {
            first_r = Some(b.clone());
        }
        if idx == 0 {
            b.set_active(true);
        }
        rr_row.append(&b);
        ratio_buttons.push((ratio, b));
    }

    let rot_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let rot_lbl = gtk4::Label::new(Some(
        &catalog.t_or("editor.editClipDialog.rotation", "Rotation"),
    ));
    rot_lbl.add_css_class("heading");
    rot_row.append(&rot_lbl);
    let rot0 = gtk4::ToggleButton::with_label("0°");
    rot0.add_css_class("openscreen-seg-btn");
    rot0.set_active(!was_turned);
    let rot180 = gtk4::ToggleButton::with_label("180°");
    rot180.add_css_class("openscreen-seg-btn");
    rot180.set_group(Some(&rot0));
    rot180.set_active(was_turned);
    rot_row.append(&rot0);
    rot_row.append(&rot180);
    body_box.append(&rr_row);
    body_box.append(&rot_row);

    // X / Y / Width / Height numeric inputs in display pixels
    let xy_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    xy_row.set_homogeneous(true);
    let make_num = |lbl: &str, val: i32| {
        let b = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let l = gtk4::Label::new(Some(lbl));
        l.add_css_class("caption");
        let e = gtk4::Entry::new();
        e.set_text(&val.to_string());
        e.set_width_chars(5);
        e.set_hexpand(true);
        b.append(&l);
        b.append(&e);
        (b, e)
    };
    let (sw0, sh0) = dims_state.get();
    let (bx, ex) = make_num(
        &catalog.t_or("settings.crop.x", "X (px)"),
        (init_cx * sw0).round() as i32,
    );
    let (by, ey) = make_num(
        &catalog.t_or("settings.crop.y", "Y (px)"),
        (init_cy * sh0).round() as i32,
    );
    let (bw, ew) = make_num(
        &catalog.t_or("settings.crop.width", "Width (px)"),
        (init_cw * sw0).round() as i32,
    );
    let (bh, eh) = make_num(
        &catalog.t_or("settings.crop.height", "Height (px)"),
        (init_ch * sh0).round() as i32,
    );
    xy_row.append(&bx);
    xy_row.append(&by);
    xy_row.append(&bw);
    xy_row.append(&bh);
    body_box.append(&xy_row);

    let fields = [ex, ey, ew, eh];
    let show_crop: Rc<dyn Fn(AxcutClipCropRegion)> = {
        let state = Rc::clone(&crop_state);
        let ds_ref = Rc::clone(&dims_state);
        let sync_ref = Rc::clone(&syncing);
        let canvas = crop_canvas.clone();
        let flds = fields.clone();
        Rc::new(move |r: AxcutClipCropRegion| {
            let clamped = AxcutClipCropRegion {
                x: r.x.clamp(0.0, 0.95),
                y: r.y.clamp(0.0, 0.95),
                width: r.width.clamp(0.05, 1.0 - r.x.clamp(0.0, 0.95)),
                height: r.height.clamp(0.05, 1.0 - r.y.clamp(0.0, 0.95)),
            };
            let (sw, sh) = ds_ref.get();
            let pixels = [
                clamped.x * sw,
                clamped.y * sh,
                clamped.width * sw,
                clamped.height * sh,
            ];
            let prev = sync_ref.replace(true);
            for (field, px) in flds.iter().zip(pixels) {
                field.set_text(&format!("{px:.0}"));
            }
            sync_ref.set(prev);
            state.set(clamped);
            canvas.queue_draw();
        })
    };

    // Wire numeric entries
    for (i, entry) in fields.iter().enumerate() {
        let state = Rc::clone(&crop_state);
        let ds_ref = Rc::clone(&dims_state);
        let sync_ref = Rc::clone(&syncing);
        let canvas = crop_canvas.clone();
        entry.connect_changed(move |field| {
            if sync_ref.get() {
                return;
            }
            let Ok(px) = field.text().parse::<f64>() else {
                return;
            };
            let (sw, sh) = ds_ref.get();
            let size = if i % 2 == 0 { sw } else { sh }.max(1.0);
            let mut r = state.get();
            let value = (px / size).clamp(0.0, 1.0);
            match i {
                0 => r.x = value.min(1.0 - r.width),
                1 => r.y = value.min(1.0 - r.height),
                2 => r.width = value.clamp(0.05, 1.0 - r.x),
                _ => r.height = value.clamp(0.05, 1.0 - r.y),
            }
            state.set(r);
            canvas.queue_draw();
        });
    }

    // Wire interactive drag + dynamic resize/grab hover cursor on crop_canvas
    {
        let drag = gtk4::GestureDrag::new();
        let drag_mode = Rc::new(Cell::new(CropDragMode::None));
        let start_crop = Rc::new(Cell::new(FULL_FRAME));
        let start_vp = Rc::new(Cell::new((0.0_f64, 0.0_f64, 1.0_f64, 1.0_f64)));
        let last_crop_cur = Rc::new(Cell::new("default"));
        let apply_crop_cur: Rc<dyn Fn(&'static str)> = {
            let slot = Rc::clone(&last_crop_cur);
            let cv = crop_canvas.clone();
            Rc::new(move |name: &'static str| {
                if slot.replace(name) != name {
                    cv.set_cursor_from_name(Some(name));
                }
            })
        };

        let cs_b = Rc::clone(&crop_state);
        let ds_b = Rc::clone(&dims_state);
        let dm_b = Rc::clone(&drag_mode);
        let sc_b = Rc::clone(&start_crop);
        let vp_b = Rc::clone(&start_vp);
        let area_b = crop_canvas.clone();
        let cur_b = Rc::clone(&apply_crop_cur);
        drag.connect_drag_begin(move |_, x, y| {
            let vp = viewport_rect(area_b.width() as f64, area_b.height() as f64, ds_b.get());
            vp_b.set(vp);
            let r = cs_b.get();
            sc_b.set(r);
            let mode = classify_crop_drag_mode(vp, r, x, y);
            dm_b.set(mode);
            cur_b(crop_drag_cursor_name(mode, true));
        });

        let dm_u = Rc::clone(&drag_mode);
        let sc_u = Rc::clone(&start_crop);
        let vp_u = Rc::clone(&start_vp);
        let show_u = Rc::clone(&show_crop);
        drag.connect_drag_update(move |_, ox, oy| {
            let mode = dm_u.get();
            if mode == CropDragMode::None {
                return;
            }
            let (_, _, vw, vh) = vp_u.get();
            let dx = ox / vw.max(1.0);
            let dy = oy / vh.max(1.0);
            let s = sc_u.get();
            let mut next = s;
            let min_s = 0.08;
            match mode {
                CropDragMode::Move => {
                    next.x = (s.x + dx).clamp(0.0, 1.0 - s.width);
                    next.y = (s.y + dy).clamp(0.0, 1.0 - s.height);
                }
                CropDragMode::Left => {
                    let nx = (s.x + dx).clamp(0.0, s.x + s.width - min_s);
                    next.width = s.x + s.width - nx;
                    next.x = nx;
                }
                CropDragMode::Right => {
                    next.width = (s.width + dx).clamp(min_s, 1.0 - s.x);
                }
                CropDragMode::Top => {
                    let ny = (s.y + dy).clamp(0.0, s.y + s.height - min_s);
                    next.height = s.y + s.height - ny;
                    next.y = ny;
                }
                CropDragMode::Bottom => {
                    next.height = (s.height + dy).clamp(min_s, 1.0 - s.y);
                }
                CropDragMode::TopLeft => {
                    let nx = (s.x + dx).clamp(0.0, s.x + s.width - min_s);
                    let ny = (s.y + dy).clamp(0.0, s.y + s.height - min_s);
                    next.width = s.x + s.width - nx;
                    next.height = s.y + s.height - ny;
                    next.x = nx;
                    next.y = ny;
                }
                CropDragMode::TopRight => {
                    let ny = (s.y + dy).clamp(0.0, s.y + s.height - min_s);
                    next.width = (s.width + dx).clamp(min_s, 1.0 - s.x);
                    next.height = s.y + s.height - ny;
                    next.y = ny;
                }
                CropDragMode::BottomLeft => {
                    let nx = (s.x + dx).clamp(0.0, s.x + s.width - min_s);
                    next.width = s.x + s.width - nx;
                    next.x = nx;
                    next.height = (s.height + dy).clamp(min_s, 1.0 - s.y);
                }
                CropDragMode::BottomRight => {
                    next.width = (s.width + dx).clamp(min_s, 1.0 - s.x);
                    next.height = (s.height + dy).clamp(min_s, 1.0 - s.y);
                }
                CropDragMode::None => {}
            }
            show_u(next);
        });
        {
            let dm_e = Rc::clone(&drag_mode);
            let cur_e = Rc::clone(&apply_crop_cur);
            drag.connect_drag_end(move |_, _, _| {
                dm_e.set(CropDragMode::None);
                cur_e("default");
            });
        }
        {
            let dm_c = Rc::clone(&drag_mode);
            let cur_c = Rc::clone(&apply_crop_cur);
            drag.connect_cancel(move |_, _| {
                dm_c.set(CropDragMode::None);
                cur_c("default");
            });
        }
        crop_canvas.add_controller(drag);

        let motion = gtk4::EventControllerMotion::new();
        {
            let cs_m = Rc::clone(&crop_state);
            let ds_m = Rc::clone(&dims_state);
            let dm_m = Rc::clone(&drag_mode);
            let area_m = crop_canvas.clone();
            let cur_m = Rc::clone(&apply_crop_cur);
            motion.connect_motion(move |_, x, y| {
                if dm_m.get() != CropDragMode::None {
                    return;
                }
                let vp = viewport_rect(area_m.width() as f64, area_m.height() as f64, ds_m.get());
                let mode = classify_crop_drag_mode(vp, cs_m.get(), x, y);
                cur_m(crop_drag_cursor_name(mode, false));
            });
        }
        {
            let dm_l = Rc::clone(&drag_mode);
            let cur_l = Rc::clone(&apply_crop_cur);
            motion.connect_leave(move |_| {
                if dm_l.get() == CropDragMode::None {
                    cur_l("default");
                }
            });
        }
        crop_canvas.add_controller(motion);
    }

    // Wire Ratio preset toggles
    for (ratio, btn) in &ratio_buttons {
        let ratio = *ratio;
        let lr = Rc::clone(&locked_ratio);
        let ds_ref = Rc::clone(&dims_state);
        let show = Rc::clone(&show_crop);
        let sync_ref = Rc::clone(&syncing);
        btn.connect_toggled(move |b| {
            if !b.is_active() || sync_ref.get() {
                return;
            }
            lr.set(ratio);
            if let Some(target) = ratio {
                let (sw, sh) = ds_ref.get();
                show(compute_ratio_crop(sw, sh, target));
            }
        });
    }

    // Wire 0° / 180° rotation toggles (immediately refreshes preview!)
    {
        let state = Rc::clone(&crop_state);
        let turned_ref = Rc::clone(&turned);
        let show = Rc::clone(&show_crop);
        let sync_ref = Rc::clone(&syncing);
        rot180.connect_toggled(move |b| {
            if sync_ref.get() {
                return;
            }
            let is_180 = b.is_active();
            if turned_ref.get() != is_180 {
                turned_ref.set(is_180);
                show(state.get().rotated(180));
            }
        });
    }

    // Wire multi-clip selector buttons
    for (cid, btn) in clip_picker_buttons.borrow().iter() {
        let cid = cid.clone();
        let doc_ref = Rc::clone(&doc);
        let acid = Rc::clone(&active_clip_id);
        let ds_ref = Rc::clone(&dims_state);
        let dur_ref = Rc::clone(&orig_dur_state);
        let ts_ref = Rc::clone(&trim_state);
        let turned_ref = Rc::clone(&turned);
        let sync_ref = Rc::clone(&syncing);
        let show = Rc::clone(&show_crop);
        let upd_trim = Rc::clone(&update_trim_ui);
        let pdoc_ref = Rc::clone(&preview_doc_cache);
        let ph_ref = Rc::clone(&clip_playhead);
        let stop_cb = Rc::clone(&stop_clip_playback);
        let req_frame = Rc::clone(&request_preview_frame);
        let s_lbl_ref = s_lbl.clone();
        let rot0_r = rot0.clone();
        let rot180_r = rot180.clone();
        let start_sp = trim_start_spin.clone();
        let end_sp = trim_end_spin.clone();
        btn.connect_toggled(move |b| {
            if !b.is_active() {
                return;
            }
            stop_cb();
            *acid.borrow_mut() = cid.clone();
            let (lbl, odur, cs, ce, crop, is_turn, dims) = read_clip_meta(&doc_ref.borrow(), &cid);
            *pdoc_ref.borrow_mut() = build_single_clip_preview_doc(&doc_ref.borrow(), &cid, odur);
            s_lbl_ref.set_text(&lbl);
            ds_ref.set(dims);
            dur_ref.set(odur);
            ts_ref.set((cs, ce));
            ph_ref.set(cs);
            turned_ref.set(is_turn);
            let prev = sync_ref.replace(true);
            rot0_r.set_active(!is_turn);
            rot180_r.set_active(is_turn);
            start_sp.set_range(0.0, (odur - 0.1).max(0.0));
            end_sp.set_range(0.1, odur.max(0.2));
            start_sp.set_value(cs);
            end_sp.set_value(ce);
            sync_ref.set(prev);
            show(crop);
            upd_trim();
            req_frame(cs, false);
        });
    }

    // Footer: [Reset] ... [Cancel] [Apply]
    let foot = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let reset_b = gtk4::Button::with_label(&catalog.t_or("editor.editClipDialog.reset", "Reset"));
    reset_b.add_css_class("openscreen-seg-btn");
    let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let cancel_b = gtk4::Button::with_label(&catalog.t_or("common.actions.cancel", "Cancel"));
    cancel_b.add_css_class("openscreen-seg-btn");
    let apply_b = gtk4::Button::with_label(&catalog.t_or("editor.editClipDialog.apply", "Apply"));
    apply_b.add_css_class("openscreen-export-btn");

    {
        let d_ref = dialog.clone();
        cancel_b.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    {
        let turned_ref = Rc::clone(&turned);
        let sync_ref = Rc::clone(&syncing);
        let dur_ref = Rc::clone(&orig_dur_state);
        let ts_ref = Rc::clone(&trim_state);
        let lr_ref = Rc::clone(&locked_ratio);
        let show = Rc::clone(&show_crop);
        let upd_trim = Rc::clone(&update_trim_ui);
        let ph_ref = Rc::clone(&clip_playhead);
        let req_frame = Rc::clone(&request_preview_frame);
        let start_sp = trim_start_spin.clone();
        let end_sp = trim_end_spin.clone();
        let first_ratio_btn = ratio_buttons.first().map(|(_, b)| b.clone());
        reset_b.connect_clicked(move |_| {
            let odur = dur_ref.get();
            turned_ref.set(false);
            lr_ref.set(None);
            ts_ref.set((0.0, odur));
            ph_ref.set(0.0);
            let prev = sync_ref.replace(true);
            rot0.set_active(true);
            if let Some(fb) = &first_ratio_btn {
                fb.set_active(true);
            }
            start_sp.set_value(0.0);
            end_sp.set_value(odur);
            sync_ref.set(prev);
            show(FULL_FRAME);
            upd_trim();
            req_frame(0.0, false);
        });
    }
    {
        let d_ref = dialog.clone();
        let doc_ref = Rc::clone(&doc);
        let hist_ref = Rc::clone(&history);
        let acid = Rc::clone(&active_clip_id);
        let cs_ref = Rc::clone(&crop_state);
        let turned_ref = Rc::clone(&turned);
        let ts_ref = Rc::clone(&trim_state);
        apply_b.connect_clicked(move |_| {
            let cid = acid.borrow().clone();
            let (ts, te) = ts_ref.get();
            let changed = {
                let mut h = hist_ref.borrow_mut();
                let mut d = doc_ref.borrow_mut();
                apply_clip_edit_with_history(
                    &mut h,
                    &mut d,
                    &cid,
                    cs_ref.get(),
                    turned_ref.get(),
                    Some((ts, te)),
                )
            };
            if changed {
                on_doc_changed();
            }
            d_ref.close();
        });
    }

    foot.append(&reset_b);
    foot.append(&spacer);
    foot.append(&cancel_b);
    foot.append(&apply_b);
    root.append(&foot);

    apply_interactive_cursors(&root);
    dialog.set_child(Some(&root));
    dialog
}

// =============================================================================
// Unified 6-Tab Settings Dialog (`dlg.settings.{acp_harness,mcp,stt,voice,sharing,hotkeys}`)
// =============================================================================

/// Initial tab opened in the 6-Tab Settings dialog (`ACP Harness` | `MCP` | `Transcription` |
/// `Voice, Lip-Sync & Translation` | `Sharing` | `Hotkeys`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AiSettingsTab {
    Mcp,
    #[default]
    Chat,
    Transcription,
    Voice,
    Sharing,
    Hotkeys,
}

/// Dependencies for the Settings dialog (`dlg.settings.{mcp,acp_harness,stt,voice,sharing,hotkeys}`).
pub struct AiSettingsDialogDeps {
    pub vault: Rc<LinuxSecretServiceStore>,
    pub settings: Rc<RefCell<PersistedNativeSettings>>,
    pub legacy_bundle: Rc<RefCell<LinuxPreferencesBundle>>,
    pub mcp_runtime: Rc<RefCell<McpRuntimeController>>,
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub shortcuts: Rc<RefCell<ShortcutMap>>,
    pub config_dir: PathBuf,
    pub on_doc_changed: Rc<dyn Fn()>,
    pub on_ai_settings_changed: Rc<dyn Fn()>,
    pub initial_tab: AiSettingsTab,
}

/// Unified Settings Dialog (`ACP Harness` | `MCP` | `Transcription` | `Voice, Lip-Sync & Translation` | `Sharing` | `Hotkeys`).
pub fn build_ai_settings_dialog(
    deps: AiSettingsDialogDeps,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    let vault = deps.vault;
    let settings = deps.settings;
    let _legacy_bundle = deps.legacy_bundle;
    let mcp_runtime = deps.mcp_runtime;
    let doc = deps.doc;
    let shortcuts = deps.shortcuts;
    let config_dir = deps.config_dir;
    let on_doc_changed = deps.on_doc_changed;
    let on_ai_settings_changed = deps.on_ai_settings_changed;
    let initial_tab = deps.initial_tab;

    let fr = catalog.locale.starts_with("fr");
    let dialog = adw::Dialog::new();
    let dlg_title = if fr { "Paramètres" } else { "Settings" };
    dialog.set_title(dlg_title);
    dialog.set_content_width(820);
    dialog.set_content_height(560);

    let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    outer.set_margin_top(18);
    outer.set_margin_bottom(18);
    outer.set_margin_start(22);
    outer.set_margin_end(22);
    attach_escape_to_close(&outer, &dialog);

    // Fixed non-scrolling header
    let hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let hdr_txt = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    hdr_txt.set_hexpand(true);
    let title_lbl = gtk4::Label::new(Some(dlg_title));
    title_lbl.add_css_class("title-2");
    title_lbl.set_xalign(0.0);
    let sub_lbl = gtk4::Label::new(Some(if fr {
        "Agents IA, transcription, voix, partage et raccourcis. Vos identifiants restent enregistrés localement sur cet ordinateur."
    } else {
        "AI harnesses, transcription, voice, sharing, and hotkeys. Credentials stay stored locally on this computer."
    }));
    sub_lbl.add_css_class("openscreen-muted");
    sub_lbl.set_wrap(true);
    sub_lbl.set_xalign(0.0);
    hdr_txt.append(&title_lbl);
    hdr_txt.append(&sub_lbl);
    let close_ai = gtk4::Button::new();
    close_ai.add_css_class("flat");
    close_ai.set_valign(gtk4::Align::Start);
    close_ai.set_tooltip_text(Some(&catalog.t_or("common.actions.close", "Close")));
    close_ai.set_child(Some(&lucide_image(
        VectorIcon::Close,
        16,
        "#8b95a3",
        "window-close-symbolic",
    )));
    {
        let d_ref = dialog.clone();
        close_ai.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    hdr_row.append(&hdr_txt);
    hdr_row.append(&close_ai);
    outer.append(&hdr_row);

    // Canonical 6-tab bar: ACP Harness | MCP | Transcription | Voice, Lip-Sync & Translation | Sharing | Hotkeys
    let tabs_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    tabs_bar.add_css_class("openscreen-mode-pill");
    let tab_chat = gtk4::ToggleButton::with_label(if fr { "Agent ACP" } else { "ACP Harness" });
    let tab_mcp = gtk4::ToggleButton::with_label("MCP");
    let tab_trans = gtk4::ToggleButton::with_label(
        &catalog.t_or("editor.transcriptionSettings.title", "Transcription"),
    );
    let tab_voice = gtk4::ToggleButton::with_label(if fr {
        "Voix, Lip-Sync & Traduction"
    } else {
        "Voice, Lip-Sync & Translation"
    });
    let tab_sharing = gtk4::ToggleButton::with_label(if fr { "Partage" } else { "Sharing" });
    let tab_hotkeys = gtk4::ToggleButton::with_label(&catalog.t_or(
        "editor.providerSettings.hotkeysTab",
        if fr { "Raccourcis" } else { "Hotkeys" },
    ));
    for b in [
        &tab_chat,
        &tab_mcp,
        &tab_trans,
        &tab_voice,
        &tab_sharing,
        &tab_hotkeys,
    ] {
        b.set_hexpand(true);
    }
    tab_mcp.set_group(Some(&tab_chat));
    tab_trans.set_group(Some(&tab_chat));
    tab_voice.set_group(Some(&tab_chat));
    tab_sharing.set_group(Some(&tab_chat));
    tab_hotkeys.set_group(Some(&tab_chat));
    match initial_tab {
        AiSettingsTab::Mcp => tab_mcp.set_active(true),
        AiSettingsTab::Chat => tab_chat.set_active(true),
        AiSettingsTab::Transcription => tab_trans.set_active(true),
        AiSettingsTab::Voice => tab_voice.set_active(true),
        AiSettingsTab::Sharing => tab_sharing.set_active(true),
        AiSettingsTab::Hotkeys => tab_hotkeys.set_active(true),
    }
    tabs_bar.append(&tab_chat);
    tabs_bar.append(&tab_mcp);
    tabs_bar.append(&tab_trans);
    tabs_bar.append(&tab_voice);
    tabs_bar.append(&tab_sharing);
    tabs_bar.append(&tab_hotkeys);
    outer.append(&tabs_bar);

    let tab_stack = gtk4::Stack::new();
    tab_stack.set_vexpand(true);
    tab_stack.set_vhomogeneous(false);

    let wrap_tab = |child: &gtk4::Box| {
        child.set_margin_top(6);
        child.set_margin_bottom(14);
        child.set_margin_end(4);
        let sc = gtk4::ScrolledWindow::new();
        sc.set_vexpand(true);
        sc.set_min_content_height(0);
        sc.set_propagate_natural_height(false);
        sc.set_hscrollbar_policy(gtk4::PolicyType::Never);
        sc.set_vscrollbar_policy(gtk4::PolicyType::Automatic);
        sc.set_child(Some(child));
        sc
    };

    // =========================================================================
    // TAB 1: MCP Server (`dlg.settings.mcp`)
    // =========================================================================
    let mcp_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    let mcp_hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mcp_hdr = gtk4::Label::new(Some(&catalog.t_or("editor.mcpServer.title", "MCP server")));
    mcp_hdr.add_css_class("title-4");
    mcp_hdr.set_xalign(0.0);
    mcp_hdr.set_hexpand(true);
    let cur_mcp = mcp_runtime.borrow().status().clone();
    let status_running = catalog.t_or("editor.mcpServer.statusRunning", "Running");
    let status_off = catalog.t_or("editor.mcpServer.statusOff", "Off");
    let mcp_badge = gtk4::Label::new(Some(if cur_mcp.running {
        &status_running
    } else {
        &status_off
    }));
    mcp_badge.add_css_class(if cur_mcp.running {
        "openscreen-badge-accent"
    } else {
        "openscreen-badge-muted"
    });
    mcp_hdr_row.append(&mcp_hdr);
    mcp_hdr_row.append(&mcp_badge);
    mcp_box.append(&mcp_hdr_row);

    let mcp_desc = gtk4::Label::new(Some(&catalog.t_or(
        "editor.mcpServer.description",
        "Let MCP clients you run yourself, such as Claude Code or Codex, use the AI editing tools on any of your projects.",
    )));
    mcp_desc.add_css_class("caption");
    mcp_desc.add_css_class("openscreen-muted");
    mcp_desc.set_wrap(true);
    mcp_desc.set_xalign(0.0);
    mcp_box.append(&mcp_desc);

    let mcp_en_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mcp_en_lbl = gtk4::Label::new(Some(
        &catalog.t_or("editor.mcpServer.enable", "Enable MCP server"),
    ));
    mcp_en_lbl.set_hexpand(true);
    mcp_en_lbl.set_xalign(0.0);
    let mcp_en_sw = gtk4::Switch::new();
    mcp_en_sw.set_active(settings.borrow().mcp_settings.enabled);
    mcp_en_row.append(&mcp_en_lbl);
    mcp_en_row.append(&mcp_en_sw);

    let mcp_edits_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mcp_edits_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.mcpServer.allowEdits",
        "Allow MCP clients to edit your projects, record and export",
    )));
    mcp_edits_lbl.set_hexpand(true);
    mcp_edits_lbl.set_wrap(true);
    mcp_edits_lbl.set_xalign(0.0);
    let mcp_edits_sw = gtk4::Switch::new();
    mcp_edits_sw.set_active(settings.borrow().mcp_settings.allow_edits);
    mcp_edits_row.append(&mcp_edits_lbl);
    mcp_edits_row.append(&mcp_edits_sw);

    // Port input + Apply button
    let mcp_port_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mcp_port_lbl = gtk4::Label::new(Some(if fr { "Port local" } else { "Local port" }));
    mcp_port_lbl.set_hexpand(true);
    mcp_port_lbl.set_xalign(0.0);
    let mcp_port_spin = gtk4::SpinButton::with_range(1024.0, 65535.0, 1.0);
    mcp_port_spin.set_digits(0);
    mcp_port_spin.set_numeric(true);
    mcp_port_spin.set_value(f64::from(settings.borrow().mcp_settings.port));
    let mcp_port_apply_btn = gtk4::Button::with_label(if fr { "Appliquer" } else { "Apply" });
    mcp_port_apply_btn.add_css_class("openscreen-seg-btn");
    mcp_port_row.append(&mcp_port_lbl);
    mcp_port_row.append(&mcp_port_spin);
    mcp_port_row.append(&mcp_port_apply_btn);

    let mcp_card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    mcp_card.add_css_class("openscreen-card");

    let token_revealed = Rc::new(Cell::new(false));
    let resolve_active_mcp_token = {
        let rt_ref = Rc::clone(&mcp_runtime);
        let v_ref = Rc::clone(&vault);
        let dir_ref = config_dir.clone();
        Rc::new(move || {
            let st_tok = rt_ref.borrow().status().token.clone();
            if st_tok.is_empty() {
                load_or_create_mcp_token(v_ref.as_ref(), &dir_ref)
            } else {
                st_tok
            }
        })
    };
    let resolve_active_mcp_url = {
        let rt_ref = Rc::clone(&mcp_runtime);
        let s_ref = Rc::clone(&settings);
        Rc::new(move || {
            let st = rt_ref.borrow().status().clone();
            if st.running {
                st.url
            } else {
                format!("http://127.0.0.1:{}/mcp", s_ref.borrow().mcp_settings.port)
            }
        })
    };

    let init_tok = resolve_active_mcp_token();
    let init_url = resolve_active_mcp_url();

    let mcp_info_lbl = gtk4::Label::new(Some(&format!(
        "Endpoint: {init_url} · Token: {}",
        mask_token(&init_tok)
    )));
    mcp_info_lbl.add_css_class("caption");
    mcp_info_lbl.add_css_class("monospace");
    mcp_info_lbl.set_xalign(0.0);
    mcp_info_lbl.set_wrap(true);
    mcp_info_lbl.set_selectable(true);

    // Bearer token action buttons: [Reveal / Hide] [Copy token] [Regenerate token]
    let tok_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let reveal_tok_btn = gtk4::ToggleButton::with_label(if fr { "Afficher" } else { "Reveal" });
    reveal_tok_btn.add_css_class("openscreen-seg-btn");
    let copy_tok_btn = gtk4::Button::with_label(if fr { "Copier le jeton" } else { "Copy token" });
    copy_tok_btn.add_css_class("openscreen-seg-btn");
    let regen_tok_btn =
        gtk4::Button::with_label(&catalog.t_or("editor.mcpServer.regenerate", "Regenerate token"));
    regen_tok_btn.add_css_class("openscreen-seg-btn");
    tok_actions.append(&reveal_tok_btn);
    tok_actions.append(&copy_tok_btn);
    tok_actions.append(&regen_tok_btn);

    let mcp_cmds_lbl = gtk4::Label::new(Some(&format!(
        "{}\n{}",
        claude_code_command(&init_url, mask_token(&init_tok)),
        codex_command(&init_url)
    )));
    mcp_cmds_lbl.add_css_class("caption");
    mcp_cmds_lbl.add_css_class("monospace");
    mcp_cmds_lbl.add_css_class("openscreen-muted");
    mcp_cmds_lbl.set_wrap(true);
    mcp_cmds_lbl.set_selectable(true);
    mcp_cmds_lbl.set_xalign(0.0);

    // Copy Claude / Copy Codex config snippet buttons
    let snippet_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let copy_claude_btn = gtk4::Button::with_label(if fr {
        "Copier config Claude"
    } else {
        "Copy Claude config"
    });
    copy_claude_btn.add_css_class("openscreen-seg-btn");
    let copy_codex_btn = gtk4::Button::with_label(if fr {
        "Copier config Codex"
    } else {
        "Copy Codex config"
    });
    copy_codex_btn.add_css_class("openscreen-seg-btn");
    snippet_actions.append(&copy_claude_btn);
    snippet_actions.append(&copy_codex_btn);

    let mcp_feedback_lbl = gtk4::Label::new(None);
    mcp_feedback_lbl.add_css_class("caption");
    mcp_feedback_lbl.add_css_class("openscreen-muted");
    mcp_feedback_lbl.set_xalign(0.0);

    let refresh_mcp_labels = {
        let rt_ref = Rc::clone(&mcp_runtime);
        let tok_fn = Rc::clone(&resolve_active_mcp_token);
        let url_fn = Rc::clone(&resolve_active_mcp_url);
        let rev_ref = Rc::clone(&token_revealed);
        let badge_ref = mcp_badge.clone();
        let info_ref = mcp_info_lbl.clone();
        let cmds_ref = mcp_cmds_lbl.clone();
        let st_run = status_running.clone();
        let st_off = status_off.clone();
        Rc::new(move || {
            let st = rt_ref.borrow().status().clone();
            let tok = tok_fn();
            let url = url_fn();
            let shown_tok: &str = if rev_ref.get() {
                &tok
            } else {
                mask_token(&tok)
            };
            badge_ref.set_text(if st.running { &st_run } else { &st_off });
            badge_ref.remove_css_class("openscreen-badge-accent");
            badge_ref.remove_css_class("openscreen-badge-muted");
            badge_ref.add_css_class(if st.running {
                "openscreen-badge-accent"
            } else {
                "openscreen-badge-muted"
            });
            let err_suffix = st
                .error
                .as_deref()
                .map(|e| format!(" ({e})"))
                .unwrap_or_default();
            info_ref.set_text(&format!("Endpoint: {url} · Token: {shown_tok}{err_suffix}"));
            cmds_ref.set_text(&format!(
                "{}\n{}",
                claude_code_command(&url, shown_tok),
                codex_command(&url)
            ));
        })
    };

    let apply_mcp = {
        let rt_ref = Rc::clone(&mcp_runtime);
        let s_ref = Rc::clone(&settings);
        let v_ref = Rc::clone(&vault);
        let dir_ref = config_dir.clone();
        let refresh_l = Rc::clone(&refresh_mcp_labels);
        Rc::new(move || {
            let mcp_cfg = s_ref.borrow().mcp_settings.clone();
            let _ = save_persisted_settings(&dir_ref, &s_ref.borrow());
            let token = load_or_create_mcp_token(v_ref.as_ref(), &dir_ref);
            let _ = rt_ref.borrow_mut().apply_settings(&mcp_cfg, &token);
            refresh_l();
        })
    };
    {
        let s_ref = Rc::clone(&settings);
        let ap = Rc::clone(&apply_mcp);
        mcp_en_sw.connect_active_notify(move |sw| {
            s_ref.borrow_mut().mcp_settings.enabled = sw.is_active();
            ap();
        });
    }
    {
        let s_ref = Rc::clone(&settings);
        let ap = Rc::clone(&apply_mcp);
        mcp_edits_sw.connect_active_notify(move |sw| {
            s_ref.borrow_mut().mcp_settings.allow_edits = sw.is_active();
            ap();
        });
    }
    {
        let s_ref = Rc::clone(&settings);
        let spin_ref = mcp_port_spin.clone();
        let fb_ref = mcp_feedback_lbl.clone();
        let ap = Rc::clone(&apply_mcp);
        mcp_port_apply_btn.connect_clicked(move |_| {
            let port = spin_ref.value().round().clamp(1024.0, 65535.0) as u16;
            s_ref.borrow_mut().mcp_settings.port = port;
            ap();
            fb_ref.set_text(&if fr {
                format!("Port MCP mis à jour : {port}.")
            } else {
                format!("Applied MCP port {port}.")
            });
        });
    }
    {
        let rev_ref = Rc::clone(&token_revealed);
        let refresh_l = Rc::clone(&refresh_mcp_labels);
        reveal_tok_btn.connect_toggled(move |btn| {
            let shown = btn.is_active();
            rev_ref.set(shown);
            btn.set_label(match (shown, fr) {
                (true, true) => "Masquer",
                (false, true) => "Afficher",
                (true, false) => "Hide",
                (false, false) => "Reveal",
            });
            refresh_l();
        });
    }
    {
        let tok_fn = Rc::clone(&resolve_active_mcp_token);
        let fb_ref = mcp_feedback_lbl.clone();
        copy_tok_btn.connect_clicked(move |_| {
            let tok = tok_fn();
            if copy_to_clipboard(&tok) {
                fb_ref.set_text(if fr {
                    "Jeton Bearer copié dans le presse-papiers."
                } else {
                    "Copied bearer token to clipboard."
                });
            }
        });
    }
    {
        let v_ref = Rc::clone(&vault);
        let dir_ref = config_dir.clone();
        let fb_ref = mcp_feedback_lbl.clone();
        let ap = Rc::clone(&apply_mcp);
        regen_tok_btn.connect_clicked(move |_| {
            let _ = regenerate_mcp_token(v_ref.as_ref(), &dir_ref);
            ap();
            fb_ref.set_text(if fr {
                "Nouveau jeton Bearer généré."
            } else {
                "Regenerated MCP bearer token."
            });
        });
    }
    {
        let tok_fn = Rc::clone(&resolve_active_mcp_token);
        let url_fn = Rc::clone(&resolve_active_mcp_url);
        let fb_ref = mcp_feedback_lbl.clone();
        copy_claude_btn.connect_clicked(move |_| {
            let cmd = claude_code_command(&url_fn(), &tok_fn());
            if copy_to_clipboard(&cmd) {
                fb_ref.set_text(if fr {
                    "Commande Claude Code copiée."
                } else {
                    "Copied Claude Code MCP command to clipboard."
                });
            }
        });
    }
    {
        let url_fn = Rc::clone(&resolve_active_mcp_url);
        let fb_ref = mcp_feedback_lbl.clone();
        copy_codex_btn.connect_clicked(move |_| {
            let cmd = codex_command(&url_fn());
            if copy_to_clipboard(&cmd) {
                fb_ref.set_text(if fr {
                    "Commande Codex copiée."
                } else {
                    "Copied Codex MCP command to clipboard."
                });
            }
        });
    }

    mcp_card.append(&mcp_info_lbl);
    mcp_card.append(&tok_actions);
    mcp_card.append(&mcp_cmds_lbl);
    mcp_card.append(&snippet_actions);
    mcp_card.append(&mcp_feedback_lbl);
    mcp_box.append(&mcp_en_row);
    mcp_box.append(&mcp_edits_row);
    mcp_box.append(&mcp_port_row);
    mcp_box.append(&mcp_card);
    tab_stack.add_named(&wrap_tab(&mcp_box), Some("mcp"));

    // =========================================================================
    // TAB 2: ACP Harness Settings (`dlg.settings.chat_ai`)
    // =========================================================================
    let chat_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    chat_box.set_widget_name("settings-acp-harness");

    let acp_hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let acp_hdr = gtk4::Label::new(Some(if fr {
        "Agents de codage IA (ACP)"
    } else {
        "ACP Coding Agents"
    }));
    acp_hdr.add_css_class("title-4");
    acp_hdr.set_xalign(0.0);
    acp_hdr.set_hexpand(true);

    let acp_check_btn = gtk4::Button::new();
    acp_check_btn.add_css_class("openscreen-seg-btn");
    let acp_chk_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    acp_chk_box.append(&lucide_image(
        VectorIcon::RefreshCw,
        14,
        crate::theme::BRAND_HEX,
        "view-refresh-symbolic",
    ));
    acp_chk_box.append(&gtk4::Label::new(Some(if fr {
        "Vérifier à nouveau"
    } else {
        "Check again"
    })));
    acp_check_btn.set_child(Some(&acp_chk_box));
    acp_check_btn.set_tooltip_text(Some(if fr {
        "Re-détecter les agents ACP sur ce système"
    } else {
        "Re-detect installed ACP harnesses on this system"
    }));

    let acp_registry_btn = gtk4::Button::with_label(if fr {
        "Parcourir le registre ACP"
    } else {
        "Browse ACP Registry"
    });
    acp_registry_btn.add_css_class("openscreen-seg-btn");

    acp_hdr_row.append(&acp_hdr);
    acp_hdr_row.append(&acp_check_btn);
    acp_hdr_row.append(&acp_registry_btn);
    chat_box.append(&acp_hdr_row);

    let acp_desc = gtk4::Label::new(Some(if fr {
        "Choisissez l'agent ACP utilisé par le panneau Chat. OpenScreen y connecte automatiquement son serveur Live MCP."
    } else {
        "Choose the ACP harness powering OpenScreen Chat. OpenScreen attaches its Live MCP tools automatically."
    }));
    acp_desc.add_css_class("caption");
    acp_desc.add_css_class("openscreen-muted");
    acp_desc.set_wrap(true);
    acp_desc.set_xalign(0.0);
    chat_box.append(&acp_desc);

    let acp_edits_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let acp_edits_lbl = gtk4::Label::new(Some(if fr {
        "Autoriser l'agent ACP à modifier le projet OpenScreen"
    } else {
        "Allow OpenScreen edits"
    }));
    acp_edits_lbl.set_hexpand(true);
    acp_edits_lbl.set_xalign(0.0);
    acp_edits_lbl.set_wrap(true);
    let acp_edits_sw = gtk4::Switch::new();
    acp_edits_sw.set_active(load_acp_config(&config_dir).allow_openscreen_edits);
    {
        let dir_ref = config_dir.clone();
        let on_changed = Rc::clone(&on_ai_settings_changed);
        acp_edits_sw.connect_active_notify(move |sw| {
            let mut cfg = load_acp_config(&dir_ref);
            cfg.allow_openscreen_edits = sw.is_active();
            let _ = save_acp_config(&dir_ref, &cfg);
            on_changed();
        });
    }
    acp_edits_row.append(&acp_edits_lbl);
    acp_edits_row.append(&acp_edits_sw);
    chat_box.append(&acp_edits_row);

    let acp_status_lbl = gtk4::Label::new(None);
    acp_status_lbl.add_css_class("caption");
    acp_status_lbl.add_css_class("openscreen-muted");
    acp_status_lbl.set_xalign(0.0);
    acp_status_lbl.set_wrap(true);
    acp_status_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    chat_box.append(&acp_status_lbl);

    let acp_sandbox_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    acp_sandbox_box.set_visible(false);
    chat_box.append(&acp_sandbox_box);

    let acp_cards_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    chat_box.append(&acp_cards_box);

    let acp_registry_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    acp_registry_box.set_visible(false);
    chat_box.append(&acp_registry_box);

    let acp_detection: Rc<RefCell<AcpDetectionSnapshot>> = Rc::new(RefCell::new(
        detect_harnesses_for_app(&config_dir, has_fal_api_key(vault.as_ref())),
    ));
    let acp_registry_items: Rc<RefCell<Vec<RegistryAgentSpec>>> = Rc::new(RefCell::new(Vec::new()));
    let acp_installing = Rc::new(Cell::new(false));
    let acp_fetching_reg = Rc::new(Cell::new(false));
    let rebuild_acp_slot: RebuildSlot = Rc::new(RefCell::new(None));

    let rebuild_acp_cards: Rc<dyn Fn()> = {
        let vault_ref = Rc::clone(&vault);
        let dir_ref = config_dir.clone();
        let det_ref = Rc::clone(&acp_detection);
        let sb_box = acp_sandbox_box.clone();
        let cards_b = acp_cards_box.clone();
        let st_lbl = acp_status_lbl.clone();
        let inst_flag = Rc::clone(&acp_installing);
        let on_changed = Rc::clone(&on_ai_settings_changed);
        let tok_fn = Rc::clone(&resolve_active_mcp_token);
        let url_fn = Rc::clone(&resolve_active_mcp_url);
        let tab_v_btn = tab_voice.clone();
        let self_slot = Rc::clone(&rebuild_acp_slot);
        let d_weak = dialog.downgrade();

        Rc::new(move || {
            while let Some(ch) = sb_box.first_child() {
                sb_box.remove(&ch);
            }
            while let Some(ch) = cards_b.first_child() {
                cards_b.remove(&ch);
            }
            let cfg = load_acp_config(&dir_ref);
            let snap = det_ref.borrow().clone();

            if let Some(warn_text) = build_sandbox_warning_text(snap.sandbox_kind, fr) {
                let sb_card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
                sb_card.add_css_class("openscreen-card-warn");
                let sb_hdr = gtk4::Label::new(Some(&if fr {
                    format!("⚠ Confinement {}", snap.sandbox_kind.label())
                } else {
                    format!("⚠ {} Sandbox Confinement", snap.sandbox_kind.label())
                }));
                sb_hdr.add_css_class("heading");
                sb_hdr.set_xalign(0.0);
                let sb_body = gtk4::Label::new(Some(&warn_text));
                sb_body.add_css_class("caption");
                sb_body.set_xalign(0.0);
                sb_body.set_wrap(true);
                let copy_mcp = gtk4::Button::with_label(if fr {
                    "Copier la config Live MCP HTTP"
                } else {
                    "Copy Live MCP HTTP config"
                });
                copy_mcp.add_css_class("openscreen-seg-btn");
                {
                    let tf = Rc::clone(&tok_fn);
                    let uf = Rc::clone(&url_fn);
                    let sl = st_lbl.clone();
                    copy_mcp.connect_clicked(move |_| {
                        let snippet = build_live_mcp_http_snippet(&uf(), &tf());
                        if copy_to_clipboard(&snippet) {
                            sl.set_text(if fr {
                                "Configuration Live MCP HTTP copiée."
                            } else {
                                "Copied Live MCP HTTP snippet to clipboard."
                            });
                        }
                    });
                }
                sb_card.append(&sb_hdr);
                sb_card.append(&sb_body);
                sb_card.append(&copy_mcp);
                sb_box.append(&sb_card);
                sb_box.set_visible(true);
            } else {
                sb_box.set_visible(false);
            }

            let has_fal = has_fal_api_key(vault_ref.as_ref());

            for entry in &snap.harnesses {
                let vm = map_harness_entry_to_view_model(entry, snap.sandbox_kind, fr);
                let is_active = cfg.harness_id.as_deref() == Some(vm.id.as_str());

                let card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
                if is_active {
                    card.add_css_class("openscreen-card-active");
                } else if vm.featured {
                    card.add_css_class("openscreen-card-featured");
                } else {
                    card.add_css_class("openscreen-card");
                }

                let top_r = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                let name_l = gtk4::Label::new(Some(&vm.label));
                name_l.add_css_class("heading");
                name_l.set_xalign(0.0);
                name_l.set_hexpand(true);
                top_r.append(&name_l);

                if vm.zero_node_badge {
                    let zn = gtk4::Label::new(Some(if fr {
                        "Sans Node.js"
                    } else {
                        "Zero Node.js"
                    }));
                    zn.add_css_class("openscreen-badge-ai");
                    top_r.append(&zn);
                }
                if is_active {
                    let act = gtk4::Label::new(Some(if fr { "✓ Sélectionné" } else { "✓ Active" }));
                    act.add_css_class("openscreen-badge-accent");
                    top_r.append(&act);
                }
                let st_badge = gtk4::Label::new(Some(&vm.badge_label));
                st_badge.add_css_class(vm.badge_css_class);
                top_r.append(&st_badge);
                card.append(&top_r);

                let tag_l = gtk4::Label::new(Some(&vm.tagline));
                tag_l.add_css_class("caption");
                tag_l.add_css_class("openscreen-muted");
                tag_l.set_xalign(0.0);
                tag_l.set_wrap(true);
                card.append(&tag_l);

                if let Some(detail) = &vm.detail_text {
                    let dl = gtk4::Label::new(Some(detail));
                    dl.add_css_class("caption");
                    dl.add_css_class("openscreen-muted");
                    dl.set_xalign(0.0);
                    dl.set_wrap(true);
                    dl.set_selectable(true);
                    card.append(&dl);
                }

                if let Some(hint) = &vm.install_hint {
                    let hl = gtk4::Label::new(Some(hint));
                    hl.add_css_class("caption");
                    hl.add_css_class("monospace");
                    hl.set_xalign(0.0);
                    hl.set_wrap(true);
                    hl.set_selectable(true);
                    card.append(&hl);
                }

                if vm.supports_fal_option {
                    let fal_r = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                    let fal_l = gtk4::Label::new(Some(if fr {
                        "Utiliser ma clé fal.ai avec OpenCode"
                    } else {
                        "Use my fal.ai key with OpenCode"
                    }));
                    fal_l.add_css_class("caption");
                    fal_l.set_hexpand(true);
                    fal_l.set_xalign(0.0);

                    let fal_pill = gtk4::Label::new(Some(match (has_fal, fr) {
                        (true, true) => "Clé fal.ai configurée",
                        (true, false) => "fal.ai key configured",
                        (false, true) => "Clé fal.ai absente",
                        (false, false) => "fal.ai key missing",
                    }));
                    fal_pill.add_css_class(if has_fal {
                        "openscreen-badge-accent"
                    } else {
                        "openscreen-badge-muted"
                    });

                    let fal_sw = gtk4::Switch::new();
                    fal_sw.set_active(cfg.use_fal_with_opencode);
                    {
                        let dc = dir_ref.clone();
                        let ch = Rc::clone(&on_changed);
                        fal_sw.connect_active_notify(move |sw| {
                            let mut next = load_acp_config(&dc);
                            next.use_fal_with_opencode = sw.is_active();
                            let _ = save_acp_config(&dc, &next);
                            ch();
                        });
                    }
                    fal_r.append(&fal_l);
                    fal_r.append(&fal_pill);
                    fal_r.append(&fal_sw);
                    card.append(&fal_r);

                    if !has_fal {
                        let go_voice = gtk4::Button::with_label(if fr {
                            "Ouvrir Voix & Lip-Sync pour ajouter la clé fal.ai"
                        } else {
                            "Open Voice & Lip-Sync to add fal.ai key"
                        });
                        go_voice.add_css_class("flat");
                        go_voice.set_halign(gtk4::Align::Start);
                        {
                            let tv = tab_v_btn.clone();
                            go_voice.connect_clicked(move |_| tv.set_active(true));
                        }
                        card.append(&go_voice);
                    }
                }

                if vm.id == "custom" {
                    let cmd_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                    let cmd_e = gtk4::Entry::new();
                    cmd_e.set_hexpand(true);
                    cmd_e.set_placeholder_text(Some(if fr {
                        "Commande ACP (ex. /usr/local/bin/mon-agent)"
                    } else {
                        "ACP command or absolute path"
                    }));
                    if let Some(c) = &cfg.custom_command {
                        cmd_e.set_text(c);
                    }
                    let args_e = gtk4::Entry::new();
                    args_e.set_hexpand(true);
                    args_e.set_placeholder_text(Some(if fr {
                        "Arguments (ex. acp --stdio)"
                    } else {
                        "Arguments (e.g. acp --stdio)"
                    }));
                    if !cfg.custom_args.is_empty() {
                        args_e.set_text(&format_custom_args(&cfg.custom_args));
                    }
                    let save_c = gtk4::Button::with_label(if fr { "Enregistrer" } else { "Save" });
                    save_c.add_css_class("openscreen-seg-btn");
                    {
                        let dc = dir_ref.clone();
                        let vr = Rc::clone(&vault_ref);
                        let dr = Rc::clone(&det_ref);
                        let ce = cmd_e.clone();
                        let ae = args_e.clone();
                        let ch = Rc::clone(&on_changed);
                        let sl = st_lbl.clone();
                        let slot = Rc::clone(&self_slot);
                        save_c.connect_clicked(move |_| {
                            let mut next = load_acp_config(&dc);
                            let ct = ce.text().trim().to_string();
                            next.custom_command = (!ct.is_empty()).then_some(ct);
                            next.custom_args = parse_custom_args(&ae.text());
                            let _ = save_acp_config(&dc, &next);
                            *dr.borrow_mut() =
                                detect_harnesses_for_app(&dc, has_fal_api_key(vr.as_ref()));
                            sl.set_text(if fr {
                                "Commande Custom ACP enregistrée."
                            } else {
                                "Saved Custom ACP command."
                            });
                            ch();
                            if let Some(f) = slot.borrow().clone() {
                                f();
                            }
                        });
                    }
                    cmd_row.append(&cmd_e);
                    cmd_row.append(&args_e);
                    cmd_row.append(&save_c);
                    card.append(&cmd_row);
                }

                if vm.badge_kind == HarnessBadgeKind::NotInstalled
                    && !vm.install_commands.is_empty()
                    && vm.id != "custom"
                {
                    let il = gtk4::Label::new(Some(&vm.install_commands.join("\n")));
                    il.add_css_class("caption");
                    il.add_css_class("monospace");
                    il.add_css_class("openscreen-muted");
                    il.set_xalign(0.0);
                    il.set_wrap(true);
                    il.set_selectable(true);
                    card.append(&il);
                }

                let act_r = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                if vm.can_connect {
                    let sel_btn = gtk4::Button::with_label(if is_active {
                        if fr { "Actif" } else { "Active" }
                    } else if fr {
                        "Utiliser cet agent"
                    } else {
                        "Use this harness"
                    });
                    sel_btn.add_css_class(if is_active {
                        "openscreen-seg-btn"
                    } else {
                        "openscreen-export-btn"
                    });
                    {
                        let dc = dir_ref.clone();
                        let hid = vm.id.clone();
                        let sl = st_lbl.clone();
                        let ch = Rc::clone(&on_changed);
                        let slot = Rc::clone(&self_slot);
                        sel_btn.connect_clicked(move |_| {
                            let mut next = load_acp_config(&dc);
                            next.harness_id = Some(hid.clone());
                            let _ = save_acp_config(&dc, &next);
                            sl.set_text(&if fr {
                                format!("{} sélectionné pour le Chat ACP.", harness_display_label(&hid))
                            } else {
                                format!("Selected {} for ACP Chat.", harness_display_label(&hid))
                            });
                            ch();
                            if let Some(f) = slot.borrow().clone() {
                                f();
                            }
                        });
                    }
                    act_r.append(&sel_btn);
                }

                if vm.supports_managed_install && vm.badge_kind == HarnessBadgeKind::NotInstalled {
                    let inst_btn = gtk4::Button::with_label(if inst_flag.get() {
                        if fr { "Installation…" } else { "Installing…" }
                    } else if fr {
                        "Installer OpenCode"
                    } else {
                        "Install OpenCode"
                    });
                    inst_btn.add_css_class("openscreen-export-btn");
                    inst_btn.set_sensitive(!inst_flag.get());
                    {
                        let dc = dir_ref.clone();
                        let vr = Rc::clone(&vault_ref);
                        let dr = Rc::clone(&det_ref);
                        let fl = Rc::clone(&inst_flag);
                        let sl = st_lbl.clone();
                        let ch = Rc::clone(&on_changed);
                        let slot = Rc::clone(&self_slot);
                        let dw = d_weak.clone();
                        inst_btn.connect_clicked(move |_| {
                            if fl.get() {
                                return;
                            }
                            fl.set(true);
                            sl.set_text(if fr {
                                "Téléchargement et vérification SHA-256 d'OpenCode…"
                            } else {
                                "Downloading & verifying OpenCode (SHA-256)…"
                            });
                            if let Some(f) = slot.borrow().clone() {
                                f();
                            }
                            let dir_w = dc.clone();
                            let (tx, rx) = mpsc::channel::<Result<PathBuf, String>>();
                            std::thread::spawn(move || {
                                let res =
                                    install_managed_opencode(&dir_w).map_err(|e| format!("{e:#}"));
                                let _ = tx.send(res);
                            });
                            let dc_p = dc.clone();
                            let vr_p = Rc::clone(&vr);
                            let dr_p = Rc::clone(&dr);
                            let fl_p = Rc::clone(&fl);
                            let sl_p = sl.clone();
                            let ch_p = Rc::clone(&ch);
                            let slot_p = Rc::clone(&slot);
                            let dw_p = dw.clone();
                            gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
                                if dw_p.upgrade().is_none() {
                                    return gtk4::glib::ControlFlow::Break;
                                }
                                match rx.try_recv() {
                                    Ok(Ok(path)) => {
                                        fl_p.set(false);
                                        let mut next = load_acp_config(&dc_p);
                                        next.managed_opencode_path =
                                            Some(path.to_string_lossy().into_owned());
                                        let _ = save_acp_config(&dc_p, &next);
                                        *dr_p.borrow_mut() = detect_harnesses_for_app(
                                            &dc_p,
                                            has_fal_api_key(vr_p.as_ref()),
                                        );
                                        sl_p.set_text(if fr {
                                            "✓ OpenCode installé et vérifié."
                                        } else {
                                            "✓ OpenCode installed and SHA-256 verified."
                                        });
                                        ch_p();
                                        if let Some(f) = slot_p.borrow().clone() {
                                            f();
                                        }
                                        gtk4::glib::ControlFlow::Break
                                    }
                                    Ok(Err(err)) => {
                                        fl_p.set(false);
                                        sl_p.set_text(&err);
                                        if let Some(f) = slot_p.borrow().clone() {
                                            f();
                                        }
                                        gtk4::glib::ControlFlow::Break
                                    }
                                    Err(mpsc::TryRecvError::Empty) => {
                                        gtk4::glib::ControlFlow::Continue
                                    }
                                    Err(mpsc::TryRecvError::Disconnected) => {
                                        fl_p.set(false);
                                        gtk4::glib::ControlFlow::Break
                                    }
                                }
                            });
                        });
                    }
                    act_r.append(&inst_btn);
                }

                if let Some(cmd_copy) = vm.copyable_command {
                    let cp_btn = gtk4::Button::with_label(if fr {
                        "Copier la commande"
                    } else {
                        "Copy command"
                    });
                    cp_btn.add_css_class("openscreen-seg-btn");
                    {
                        let sl = st_lbl.clone();
                        cp_btn.connect_clicked(move |_| {
                            if copy_to_clipboard(&cmd_copy) {
                                sl.set_text(if fr {
                                    "Commande copiée."
                                } else {
                                    "Copied command to clipboard."
                                });
                            }
                        });
                    }
                    act_r.append(&cp_btn);
                }

                if vm.suggest_external_mcp_http {
                    let mcp_btn = gtk4::Button::with_label(if fr {
                        "Copier Live MCP HTTP"
                    } else {
                        "Copy Live MCP HTTP"
                    });
                    mcp_btn.add_css_class("openscreen-seg-btn");
                    {
                        let tf = Rc::clone(&tok_fn);
                        let uf = Rc::clone(&url_fn);
                        let sl = st_lbl.clone();
                        mcp_btn.connect_clicked(move |_| {
                            let snippet = build_live_mcp_http_snippet(&uf(), &tf());
                            if copy_to_clipboard(&snippet) {
                                sl.set_text(if fr {
                                    "Configuration Live MCP HTTP copiée."
                                } else {
                                    "Copied Live MCP HTTP snippet."
                                });
                            }
                        });
                    }
                    act_r.append(&mcp_btn);
                }

                if act_r.first_child().is_some() {
                    card.append(&act_r);
                }
                cards_b.append(&card);
            }
            apply_interactive_cursors(&sb_box);
            apply_interactive_cursors(&cards_b);
        })
    };
    *rebuild_acp_slot.borrow_mut() = Some(Rc::clone(&rebuild_acp_cards));
    rebuild_acp_cards();

    // Wire `Check again` in ACP Settings tab (worker thread)
    {
        let dir_ref = config_dir.clone();
        let vault_ref = Rc::clone(&vault);
        let det_ref = Rc::clone(&acp_detection);
        let btn_ref = acp_check_btn.clone();
        let st_ref = acp_status_lbl.clone();
        let reb = Rc::clone(&rebuild_acp_cards);
        let d_weak = dialog.downgrade();
        acp_check_btn.connect_clicked(move |_| {
            btn_ref.set_sensitive(false);
            st_ref.set_text(if fr {
                "Détection des agents ACP…"
            } else {
                "Detecting ACP harnesses…"
            });
            let dir_w = dir_ref.clone();
            let fal_ok = has_fal_api_key(vault_ref.as_ref());
            let (tx, rx) = mpsc::channel::<AcpDetectionSnapshot>();
            std::thread::spawn(move || {
                let _ = tx.send(detect_harnesses_for_app(&dir_w, fal_ok));
            });
            let det_p = Rc::clone(&det_ref);
            let btn_p = btn_ref.clone();
            let st_p = st_ref.clone();
            let reb_p = Rc::clone(&reb);
            let dw = d_weak.clone();
            gtk4::glib::timeout_add_local(Duration::from_millis(60), move || {
                if dw.upgrade().is_none() {
                    return gtk4::glib::ControlFlow::Break;
                }
                match rx.try_recv() {
                    Ok(snap) => {
                        *det_p.borrow_mut() = snap;
                        btn_p.set_sensitive(true);
                        st_p.set_text(if fr {
                            "Détection ACP actualisée."
                        } else {
                            "ACP harness detection refreshed."
                        });
                        reb_p();
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        btn_p.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                }
            });
        });
    }

    // Wire opt-in `Browse ACP Registry` button (worker thread)
    {
        let reg_box = acp_registry_box.clone();
        let reg_items = Rc::clone(&acp_registry_items);
        let busy = Rc::clone(&acp_fetching_reg);
        let btn_ref = acp_registry_btn.clone();
        let st_ref = acp_status_lbl.clone();
        let dir_ref = config_dir.clone();
        let vault_ref = Rc::clone(&vault);
        let det_ref = Rc::clone(&acp_detection);
        let on_changed = Rc::clone(&on_ai_settings_changed);
        let reb = Rc::clone(&rebuild_acp_cards);
        let d_weak = dialog.downgrade();
        acp_registry_btn.connect_clicked(move |_| {
            if busy.get() {
                return;
            }
            busy.set(true);
            btn_ref.set_sensitive(false);
            st_ref.set_text(if fr {
                "Chargement du registre ACP…"
            } else {
                "Fetching ACP Registry catalog…"
            });
            let (tx, rx) = mpsc::channel::<Result<Vec<RegistryAgentSpec>, String>>();
            std::thread::spawn(move || {
                let _ = tx.send(fetch_registry_catalog().map_err(|e| format!("{e:#}")));
            });
            let rb = reg_box.clone();
            let ri = Rc::clone(&reg_items);
            let bz = Rc::clone(&busy);
            let bp = btn_ref.clone();
            let sp = st_ref.clone();
            let dc = dir_ref.clone();
            let vr = Rc::clone(&vault_ref);
            let dr = Rc::clone(&det_ref);
            let ch = Rc::clone(&on_changed);
            let rp = Rc::clone(&reb);
            let dw = d_weak.clone();
            gtk4::glib::timeout_add_local(Duration::from_millis(60), move || {
                if dw.upgrade().is_none() {
                    return gtk4::glib::ControlFlow::Break;
                }
                match rx.try_recv() {
                    Ok(Ok(specs)) => {
                        bz.set(false);
                        bp.set_sensitive(true);
                        let count = specs.len();
                        *ri.borrow_mut() = specs.clone();
                        while let Some(c) = rb.first_child() {
                            rb.remove(&c);
                        }
                        let hdr = gtk4::Label::new(Some(&if fr {
                            format!("Registre ACP ({count} agents)")
                        } else {
                            format!("ACP Registry ({count} agents)")
                        }));
                        hdr.add_css_class("heading");
                        hdr.set_xalign(0.0);
                        rb.append(&hdr);
                        for spec in specs.iter().take(24) {
                            let rcard = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                            rcard.add_css_class("openscreen-card");
                            let info = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                            info.set_hexpand(true);
                            let nl = gtk4::Label::new(Some(&spec.name));
                            nl.add_css_class("heading");
                            nl.set_xalign(0.0);
                            let cl = gtk4::Label::new(Some(&format!(
                                "{} {}",
                                spec.command,
                                format_custom_args(&spec.args)
                            )));
                            cl.add_css_class("caption");
                            cl.add_css_class("monospace");
                            cl.add_css_class("openscreen-muted");
                            cl.set_xalign(0.0);
                            cl.set_wrap(true);
                            info.append(&nl);
                            info.append(&cl);
                            let use_b = gtk4::Button::with_label(if fr {
                                "Utiliser"
                            } else {
                                "Use as Custom"
                            });
                            use_b.add_css_class("openscreen-seg-btn");
                            use_b.set_valign(gtk4::Align::Center);
                            {
                                let d2 = dc.clone();
                                let v2 = Rc::clone(&vr);
                                let det2 = Rc::clone(&dr);
                                let ch2 = Rc::clone(&ch);
                                let r2 = Rc::clone(&rp);
                                let s2 = sp.clone();
                                let cmd2 = spec.command.clone();
                                let args2 = spec.args.clone();
                                let nm2 = spec.name.clone();
                                use_b.connect_clicked(move |_| {
                                    let mut next = load_acp_config(&d2);
                                    next.custom_command = Some(cmd2.clone());
                                    next.custom_args = args2.clone();
                                    let _ = save_acp_config(&d2, &next);
                                    *det2.borrow_mut() = detect_harnesses_for_app(
                                        &d2,
                                        has_fal_api_key(v2.as_ref()),
                                    );
                                    s2.set_text(&if fr {
                                        format!("{nm2} enregistré dans Custom ACP.")
                                    } else {
                                        format!("Saved {nm2} to Custom ACP.")
                                    });
                                    ch2();
                                    r2();
                                });
                            }
                            rcard.append(&info);
                            rcard.append(&use_b);
                            rb.append(&rcard);
                        }
                        rb.set_visible(!specs.is_empty());
                        apply_interactive_cursors(&rb);
                        sp.set_text(&if fr {
                            format!("{count} agents ACP chargés.")
                        } else {
                            format!("Loaded {count} ACP Registry agents.")
                        });
                        gtk4::glib::ControlFlow::Break
                    }
                    Ok(Err(err)) => {
                        bz.set(false);
                        bp.set_sensitive(true);
                        sp.set_text(&err);
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        bz.set(false);
                        bp.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                }
            });
        });
    }

    let refresh_provider_cards: Rc<dyn Fn()> = {
        let dir_ref = config_dir.clone();
        let vault_ref = Rc::clone(&vault);
        let det_ref = Rc::clone(&acp_detection);
        let reb = Rc::clone(&rebuild_acp_cards);
        Rc::new(move || {
            *det_ref.borrow_mut() =
                detect_harnesses_for_app(&dir_ref, has_fal_api_key(vault_ref.as_ref()));
            reb();
        })
    };

    tab_stack.add_named(&wrap_tab(&chat_box), Some("chat"));

    // =========================================================================
    // TAB 3: Transcription (`dlg.settings.stt` - P0 Whisper Model Manager)
    // =========================================================================
    let trans_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    let tr_hdr = gtk4::Label::new(Some(
        &catalog.t_or("editor.transcriptionSettings.title", "Transcription"),
    ));
    tr_hdr.add_css_class("title-4");
    tr_hdr.set_xalign(0.0);
    trans_box.append(&tr_hdr);

    let tr_hint = gtk4::Label::new(Some(&catalog.t_or(
        "settings.transcript.whisperHint",
        "Transcription runs Whisper locally on your computer.",
    )));
    tr_hint.add_css_class("caption");
    tr_hint.add_css_class("openscreen-muted");
    tr_hint.set_wrap(true);
    tr_hint.set_xalign(0.0);
    trans_box.append(&tr_hint);

    let auto_tr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let auto_tr_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.transcriptionSettings.auto",
        "Transcribe new media automatically",
    )));
    auto_tr_lbl.set_hexpand(true);
    auto_tr_lbl.set_xalign(0.0);
    let auto_tr_sw = gtk4::Switch::new();
    let syncing_auto_tr = Rc::new(Cell::new(false));
    auto_tr_sw.set_active(settings.borrow().tts_audio_config.auto_transcribe_import);
    auto_tr_row.append(&auto_tr_lbl);
    auto_tr_row.append(&auto_tr_sw);
    trans_box.append(&auto_tr_row);

    // Whisper Model Manager card (tiny / base / small / medium / large-v3-turbo)
    let models_hdr = gtk4::Label::new(Some(if fr {
        "Modèles Whisper locaux"
    } else {
        "Local Whisper models"
    }));
    models_hdr.add_css_class("heading");
    models_hdr.set_xalign(0.0);
    trans_box.append(&models_hdr);

    let models_list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    trans_box.append(&models_list_box);

    // Live download progress bar + Cancel button
    let dl_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    dl_row.set_visible(false);
    let dl_progress = gtk4::ProgressBar::new();
    dl_progress.set_hexpand(true);
    dl_progress.set_show_text(true);
    let dl_cancel_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.cancel", "Cancel"));
    dl_cancel_btn.add_css_class("openscreen-seg-btn");
    dl_row.append(&dl_progress);
    dl_row.append(&dl_cancel_btn);
    trans_box.append(&dl_row);

    let stt_action_status = gtk4::Label::new(None);
    stt_action_status.add_css_class("caption");
    stt_action_status.add_css_class("openscreen-muted");
    stt_action_status.set_wrap(true);
    stt_action_status.set_xalign(0.0);
    trans_box.append(&stt_action_status);

    let stt_probe_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    stt_probe_card.add_css_class("openscreen-card");
    let stt_probe_lbl = gtk4::Label::new(None);
    stt_probe_lbl.add_css_class("caption");
    stt_probe_lbl.add_css_class("openscreen-muted");
    stt_probe_lbl.set_xalign(0.0);
    stt_probe_lbl.set_wrap(true);
    stt_probe_card.append(&stt_probe_lbl);

    let stt_dl_cancel = Arc::new(AtomicBool::new(false));
    let stt_dl_busy = Rc::new(Cell::new(false));
    {
        let c_flag = Arc::clone(&stt_dl_cancel);
        dl_cancel_btn.connect_clicked(move |_| c_flag.store(true, Ordering::Relaxed));
    }
    {
        let c_flag = Arc::clone(&stt_dl_cancel);
        dialog.connect_closed(move |_| c_flag.store(true, Ordering::Relaxed));
    }

    let rebuild_whisper_slot: RebuildSlot = Rc::new(RefCell::new(None));
    let start_whisper_download: Rc<dyn Fn(WhisperCatalogEntry)> = {
        let dir_c = config_dir.clone();
        let s_c = Rc::clone(&settings);
        let busy_c = Rc::clone(&stt_dl_busy);
        let cancel_c = Arc::clone(&stt_dl_cancel);
        let dl_r_c = dl_row.clone();
        let dl_p_c = dl_progress.clone();
        let st_c = stt_action_status.clone();
        let slot = Rc::clone(&rebuild_whisper_slot);
        let dw = dialog.downgrade();
        let sw_c = auto_tr_sw.clone();
        let sync_c = Rc::clone(&syncing_auto_tr);
        Rc::new(move |entry_copy: WhisperCatalogEntry| {
            if busy_c.get() {
                return;
            }
            busy_c.set(true);
            cancel_c.store(false, Ordering::Relaxed);
            dl_r_c.set_visible(true);
            dl_p_c.set_fraction(0.0);
            dl_p_c.set_text(Some(&format!(
                "Downloading Whisper {}…",
                entry_copy.display_name
            )));
            if let Some(f) = slot.borrow().clone() {
                f();
            }

            enum DlMsg {
                Progress(String, u64, u64),
                Done(anyhow::Result<PathBuf>),
            }
            let (tx, rx) = mpsc::channel::<DlMsg>();
            let dir_w = dir_c.clone();
            let cancel_w = Arc::clone(&cancel_c);
            std::thread::spawn(move || {
                let tx_p = tx.clone();
                let res = download_whisper_catalog_model(
                    &dir_w,
                    &entry_copy,
                    &cancel_w,
                    move |lbl, done, total| {
                        let _ = tx_p.send(DlMsg::Progress(lbl.to_string(), done, total));
                    },
                );
                let _ = tx.send(DlMsg::Done(res));
            });

            let busy_p = Rc::clone(&busy_c);
            let cancel_p = Arc::clone(&cancel_c);
            let dl_r_p = dl_r_c.clone();
            let dl_p_p = dl_p_c.clone();
            let st_p = st_c.clone();
            let s_p = Rc::clone(&s_c);
            let dir_p = dir_c.clone();
            let slot_p = Rc::clone(&slot);
            let dw_p = dw.clone();
            let sw_p = sw_c.clone();
            let sync_p = Rc::clone(&sync_c);
            gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
                if dw_p.upgrade().is_none() {
                    return gtk4::glib::ControlFlow::Break;
                }
                while let Ok(msg) = rx.try_recv() {
                    match msg {
                        DlMsg::Progress(lbl, done, total) => {
                            let frac = if total > 0 {
                                (done as f64 / total as f64).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            dl_p_p.set_fraction(frac);
                            dl_p_p.set_text(Some(&format!(
                                "{lbl} · {:.0}% ({} / {})",
                                frac * 100.0,
                                format_bytes_human(done),
                                format_bytes_human(total)
                            )));
                        }
                        DlMsg::Done(res) => {
                            busy_p.set(false);
                            dl_r_p.set_visible(false);
                            match res {
                                Ok(_) => {
                                    {
                                        let mut s = s_p.borrow_mut();
                                        s.tts_audio_config.whisper_model =
                                            entry_copy.display_name.to_string();
                                        s.tts_audio_config.auto_transcribe_import = true;
                                        let _ = save_persisted_settings(&dir_p, &s);
                                    }
                                    sync_p.set(true);
                                    sw_p.set_active(true);
                                    sync_p.set(false);
                                    st_p.set_text(&if fr {
                                        format!(
                                            "✓ Modèle Whisper {} téléchargé et activé.",
                                            entry_copy.display_name
                                        )
                                    } else {
                                        format!(
                                            "✓ Downloaded and activated Whisper {}.",
                                            entry_copy.display_name
                                        )
                                    });
                                }
                                Err(_) if cancel_p.load(Ordering::Relaxed) => {
                                    st_p.set_text(if fr {
                                        "Téléchargement annulé."
                                    } else {
                                        "Model download cancelled."
                                    });
                                }
                                Err(err) => {
                                    st_p.set_text(&format!("Download failed: {err:#}"));
                                }
                            }
                            if let Some(f) = slot_p.borrow().clone() {
                                f();
                            }
                            return gtk4::glib::ControlFlow::Break;
                        }
                    }
                }
                gtk4::glib::ControlFlow::Continue
            });
        })
    };

    {
        let s_ref = Rc::clone(&settings);
        let dir_ref = config_dir.clone();
        let sync_ref = Rc::clone(&syncing_auto_tr);
        let start_dl = Rc::clone(&start_whisper_download);
        let cat_clone = catalog.clone();
        let dlg_weak = dialog.downgrade();
        auto_tr_sw.connect_active_notify(move |sw| {
            if sync_ref.get() {
                return;
            }
            let turning_on = sw.is_active();
            let configured_model = s_ref.borrow().tts_audio_config.whisper_model.clone();
            let model_missing =
                crate::stt_client::needs_whisper_model_download(&dir_ref, Some(&configured_model));
            match crate::stt_client::decide_settings_auto_transcribe_toggle(
                turning_on,
                model_missing,
            ) {
                crate::stt_client::SettingsAutoTranscribeAction::KeepDisabled => {
                    let mut s = s_ref.borrow_mut();
                    s.tts_audio_config.auto_transcribe_import = false;
                    let _ = save_persisted_settings(&dir_ref, &s);
                }
                crate::stt_client::SettingsAutoTranscribeAction::EnableNoDownload => {
                    let mut s = s_ref.borrow_mut();
                    s.tts_audio_config.auto_transcribe_import = true;
                    let _ = save_persisted_settings(&dir_ref, &s);
                }
                crate::stt_client::SettingsAutoTranscribeAction::PromptThenEnableAndDownload => {
                    let confirm_dlg = build_whisper_download_opt_in_dialog(&cat_clone, false);
                    let s_c = Rc::clone(&s_ref);
                    let dir_c = dir_ref.clone();
                    let sync_c = Rc::clone(&sync_ref);
                    let sw_c = sw.clone();
                    let dl_c = Rc::clone(&start_dl);
                    confirm_dlg.connect_response(None, move |_, resp| {
                        if crate::stt_client::WhisperDownloadChoice::from_response(resp)
                            == crate::stt_client::WhisperDownloadChoice::Download
                        {
                            {
                                let mut s = s_c.borrow_mut();
                                s.tts_audio_config.auto_transcribe_import = true;
                                let _ = save_persisted_settings(&dir_c, &s);
                            }
                            dl_c(canonical_default_whisper_entry());
                        } else {
                            sync_c.set(true);
                            sw_c.set_active(false);
                            sync_c.set(false);
                            let mut s = s_c.borrow_mut();
                            s.tts_audio_config.auto_transcribe_import = false;
                            let _ = save_persisted_settings(&dir_c, &s);
                        }
                    });
                    if let Some(parent_dlg) = dlg_weak.upgrade() {
                        confirm_dlg.present(Some(&parent_dlg));
                    } else {
                        confirm_dlg.present(Some(sw));
                    }
                }
            }
        });
    }

    let rebuild_whisper_models: Rc<dyn Fn()> = {
        let list_b = models_list_box.clone();
        let probe_l = stt_probe_lbl.clone();
        let status_l = stt_action_status.clone();
        let dl_r = dl_row.clone();
        let dl_p = dl_progress.clone();
        let busy_ref = Rc::clone(&stt_dl_busy);
        let cancel_ref = Arc::clone(&stt_dl_cancel);
        let s_ref = Rc::clone(&settings);
        let dir_ref = config_dir.clone();
        let self_slot = Rc::clone(&rebuild_whisper_slot);
        let d_weak = dialog.downgrade();
        let start_dl_ref = Rc::clone(&start_whisper_download);
        let sw_ref = auto_tr_sw.clone();
        let sync_ref = Rc::clone(&syncing_auto_tr);

        Rc::new(move || {
            while let Some(ch) = list_b.first_child() {
                list_b.remove(&ch);
            }
            let active_model = s_ref.borrow().tts_audio_config.whisper_model.clone();
            let is_busy = busy_ref.get();

            for entry in LINUX_WHISPER_MODELS {
                let installed = find_installed_whisper_model(&dir_ref, entry);
                let is_active = is_active_whisper_entry(&active_model, entry);

                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                row.add_css_class(if is_active {
                    "openscreen-card-active"
                } else {
                    "openscreen-card"
                });

                let info = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                info.set_hexpand(true);
                let title_l =
                    gtk4::Label::new(Some(&format!("{} ({})", entry.display_name, entry.id)));
                title_l.add_css_class("heading");
                title_l.set_xalign(0.0);

                let meta_txt = match &installed {
                    Some((_, bytes)) => {
                        if fr {
                            format!("✓ Installé · {} sur le disque", format_bytes_human(*bytes))
                        } else {
                            format!("✓ Installed · {} on disk", format_bytes_human(*bytes))
                        }
                    }
                    None => {
                        if fr {
                            format!("Non installé · ~{}", entry.size_label)
                        } else {
                            format!("Not installed · ~{}", entry.size_label)
                        }
                    }
                };
                let meta_l = gtk4::Label::new(Some(&meta_txt));
                meta_l.add_css_class("caption");
                meta_l.add_css_class("openscreen-muted");
                meta_l.set_xalign(0.0);
                info.append(&title_l);
                info.append(&meta_l);
                row.append(&info);

                if installed.is_some() && is_active {
                    let active_badge = gtk4::Label::new(Some(if fr { "Actif" } else { "Active" }));
                    active_badge.add_css_class("openscreen-badge-accent");
                    active_badge.set_valign(gtk4::Align::Center);
                    row.append(&active_badge);
                } else if installed.is_some() {
                    let activate_btn =
                        gtk4::Button::with_label(if fr { "Activer" } else { "Activate" });
                    activate_btn.add_css_class("openscreen-seg-btn");
                    activate_btn.set_valign(gtk4::Align::Center);
                    activate_btn.set_sensitive(!is_busy);
                    {
                        let s_c = Rc::clone(&s_ref);
                        let dir_c = dir_ref.clone();
                        let st_c = status_l.clone();
                        let slot = Rc::clone(&self_slot);
                        let model_name = entry.display_name;
                        activate_btn.connect_clicked(move |_| {
                            {
                                let mut s = s_c.borrow_mut();
                                s.tts_audio_config.whisper_model = model_name.to_string();
                                let _ = save_persisted_settings(&dir_c, &s);
                            }
                            st_c.set_text(&if fr {
                                format!("Modèle actif : Whisper {model_name}.")
                            } else {
                                format!("Activated Whisper {model_name} model.")
                            });
                            if let Some(f) = slot.borrow().clone() {
                                f();
                            }
                        });
                    }
                    row.append(&activate_btn);
                }

                if installed.is_some() {
                    let del_btn = gtk4::Button::with_label(if fr { "Supprimer" } else { "Delete" });
                    del_btn.add_css_class("openscreen-danger-btn");
                    del_btn.set_valign(gtk4::Align::Center);
                    del_btn.set_sensitive(!is_busy);
                    {
                        let dir_c = dir_ref.clone();
                        let s_c = Rc::clone(&s_ref);
                        let sw_c = sw_ref.clone();
                        let sync_c = Rc::clone(&sync_ref);
                        let st_c = status_l.clone();
                        let slot = Rc::clone(&self_slot);
                        let entry_copy = *entry;
                        del_btn.connect_clicked(move |_| {
                            match delete_whisper_catalog_model(&dir_c, &entry_copy) {
                                Ok(freed) => {
                                    let disabled = {
                                        let mut s = s_c.borrow_mut();
                                        crate::stt_client::disable_auto_transcribe_if_models_missing(
                                            &dir_c, &mut s,
                                        )
                                    };
                                    if disabled {
                                        sync_c.set(true);
                                        sw_c.set_active(false);
                                        sync_c.set(false);
                                    }
                                    st_c.set_text(&if fr {
                                        format!(
                                            "Modèle Whisper {} supprimé ({} libérés).",
                                            entry_copy.display_name,
                                            format_bytes_human(freed)
                                        )
                                    } else {
                                        format!(
                                            "Deleted Whisper {} ({} freed).",
                                            entry_copy.display_name,
                                            format_bytes_human(freed)
                                        )
                                    });
                                }
                                Err(err) => st_c.set_text(&format!("Delete failed: {err:#}")),
                            }
                            if let Some(f) = slot.borrow().clone() {
                                f();
                            }
                        });
                    }
                    row.append(&del_btn);
                } else {
                    let dl_btn =
                        gtk4::Button::with_label(if fr { "Télécharger" } else { "Download" });
                    dl_btn.add_css_class("openscreen-seg-btn");
                    dl_btn.set_valign(gtk4::Align::Center);
                    dl_btn.set_sensitive(!is_busy);
                    {
                        let start_dl = Rc::clone(&start_dl_ref);
                        let entry_copy = *entry;
                        dl_btn.connect_clicked(move |_| {
                            start_dl(entry_copy);
                        });
                    }
                    row.append(&dl_btn);
                }

                list_b.append(&row);
            }

            // Silero VAD row (`openscreen_core::stt::SILERO_VAD_MODEL`)
            {
                let vad_installed = find_installed_silero_vad(&dir_ref);
                let vad_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                vad_row.add_css_class("openscreen-card");

                let vad_info = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                vad_info.set_hexpand(true);
                let vad_title = gtk4::Label::new(Some(&format!(
                    "Silero VAD ({})",
                    SILERO_VAD_MODEL.id
                )));
                vad_title.add_css_class("heading");
                vad_title.set_xalign(0.0);

                let vad_meta_txt = match &vad_installed {
                    Some((_, bytes)) => {
                        if fr {
                            format!(
                                "✓ Installé · {} sur le disque · Détection de voix",
                                format_bytes_human(*bytes)
                            )
                        } else {
                            format!(
                                "✓ Installed · {} on disk · Voice activity detection",
                                format_bytes_human(*bytes)
                            )
                        }
                    }
                    None => {
                        if fr {
                            format!(
                                "Non installé · ~{}",
                                format_bytes_human(SILERO_VAD_MODEL.approximate_bytes)
                            )
                        } else {
                            format!(
                                "Not installed · ~{}",
                                format_bytes_human(SILERO_VAD_MODEL.approximate_bytes)
                            )
                        }
                    }
                };
                let vad_meta = gtk4::Label::new(Some(&vad_meta_txt));
                vad_meta.add_css_class("caption");
                vad_meta.add_css_class("openscreen-muted");
                vad_meta.set_xalign(0.0);
                vad_info.append(&vad_title);
                vad_info.append(&vad_meta);
                vad_row.append(&vad_info);

                if let Some((vad_path, _)) = vad_installed {
                    let del_vad = gtk4::Button::with_label(if fr { "Supprimer" } else { "Delete" });
                    del_vad.add_css_class("openscreen-danger-btn");
                    del_vad.set_valign(gtk4::Align::Center);
                    del_vad.set_sensitive(!is_busy);
                    {
                        let st_c = status_l.clone();
                        let slot = Rc::clone(&self_slot);
                        del_vad.connect_clicked(move |_| {
                            let freed = std::fs::metadata(&vad_path).map(|m| m.len()).unwrap_or(0);
                            match std::fs::remove_file(&vad_path) {
                                Ok(()) => st_c.set_text(&if fr {
                                    format!(
                                        "Silero VAD supprimé ({} libérés).",
                                        format_bytes_human(freed)
                                    )
                                } else {
                                    format!(
                                        "Deleted Silero VAD ({} freed).",
                                        format_bytes_human(freed)
                                    )
                                }),
                                Err(err) => st_c.set_text(&format!("Delete failed: {err}")),
                            }
                            if let Some(f) = slot.borrow().clone() {
                                f();
                            }
                        });
                    }
                    vad_row.append(&del_vad);
                } else {
                    let dl_vad = gtk4::Button::with_label(if fr { "Télécharger" } else { "Download" });
                    dl_vad.add_css_class("openscreen-seg-btn");
                    dl_vad.set_valign(gtk4::Align::Center);
                    dl_vad.set_sensitive(!is_busy);
                    {
                        let dir_c = dir_ref.clone();
                        let busy_c = Rc::clone(&busy_ref);
                        let cancel_c = Arc::clone(&cancel_ref);
                        let dl_r_c = dl_r.clone();
                        let dl_p_c = dl_p.clone();
                        let st_c = status_l.clone();
                        let slot = Rc::clone(&self_slot);
                        let dw = d_weak.clone();
                        dl_vad.connect_clicked(move |_| {
                            if busy_c.get() {
                                return;
                            }
                            busy_c.set(true);
                            cancel_c.store(false, Ordering::Relaxed);
                            dl_r_c.set_visible(true);
                            dl_p_c.set_fraction(0.0);
                            dl_p_c.set_text(Some("Downloading Silero VAD…"));
                            if let Some(f) = slot.borrow().clone() {
                                f();
                            }
                            let (tx, rx) = mpsc::channel::<(Option<u64>, Option<anyhow::Result<()>>)>();
                            let dest = resolve_model_paths(&default_stt_models_dir(&dir_c)).vad_path;
                            let cancel_w = Arc::clone(&cancel_c);
                            std::thread::spawn(move || {
                                let tx_p = tx.clone();
                                let res = stream_download_file_with_curl(
                                    SILERO_VAD_MODEL.url,
                                    &dest,
                                    SILERO_VAD_MODEL.approximate_bytes,
                                    &cancel_w,
                                    SILERO_VAD_MODEL.id,
                                    &mut |_lbl, done, _total| {
                                        let _ = tx_p.send((Some(done), None));
                                    },
                                );
                                let _ = tx.send((None, Some(res)));
                            });
                            let busy_p = Rc::clone(&busy_c);
                            let dl_r_p = dl_r_c.clone();
                            let dl_p_p = dl_p_c.clone();
                            let st_p = st_c.clone();
                            let slot_p = Rc::clone(&slot);
                            let dw_p = dw.clone();
                            gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
                                if dw_p.upgrade().is_none() {
                                    return gtk4::glib::ControlFlow::Break;
                                }
                                while let Ok((prog, done_res)) = rx.try_recv() {
                                    if let Some(done) = prog {
                                        let frac = (done as f64
                                            / SILERO_VAD_MODEL.approximate_bytes.max(1) as f64)
                                            .clamp(0.0, 1.0);
                                        dl_p_p.set_fraction(frac);
                                        dl_p_p.set_text(Some(&format!(
                                            "Silero VAD · {:.0}%",
                                            frac * 100.0
                                        )));
                                    }
                                    if let Some(res) = done_res {
                                        busy_p.set(false);
                                        dl_r_p.set_visible(false);
                                        match res {
                                            Ok(()) => st_p.set_text(if fr {
                                                "✓ Silero VAD installé."
                                            } else {
                                                "✓ Silero VAD installed."
                                            }),
                                            Err(err) => st_p.set_text(&format!(
                                                "Download failed: {err:#}"
                                            )),
                                        }
                                        if let Some(f) = slot_p.borrow().clone() {
                                            f();
                                        }
                                        return gtk4::glib::ControlFlow::Break;
                                    }
                                }
                                gtk4::glib::ControlFlow::Continue
                            });
                        });
                    }
                    vad_row.append(&dl_vad);
                }
                list_b.append(&vad_row);
            }
            apply_interactive_cursors(&list_b);

            let stt_probe = probe_stt_runtime(&dir_ref);
            let disk_str = if stt_probe.models_disk_bytes > 0 {
                format!(" · {}", format_bytes_human(stt_probe.models_disk_bytes))
            } else {
                String::new()
            };
            probe_l.set_text(&format!("Whisper runtime: {}{disk_str}", stt_probe.summary));
        })
    };
    *rebuild_whisper_slot.borrow_mut() = Some(Rc::clone(&rebuild_whisper_models));
    rebuild_whisper_models();

    // Default Language dropdown (full 102-language Whisper catalog)
    let stt_lang_lbl = gtk4::Label::new(Some(if fr {
        "Langue de transcription par défaut"
    } else {
        "Default transcription language"
    }));
    stt_lang_lbl.add_css_class("heading");
    stt_lang_lbl.set_xalign(0.0);
    trans_box.append(&stt_lang_lbl);

    let lang_display_strings: Vec<String> = WHISPER_LANGUAGES
        .iter()
        .map(|&(code, name)| {
            if code == "auto" {
                name.to_string()
            } else {
                format!("{name} ({code})")
            }
        })
        .collect();
    let lang_refs: Vec<&str> = lang_display_strings.iter().map(String::as_str).collect();
    let stt_lang_dd = gtk4::DropDown::from_strings(&lang_refs);
    let cur_lang = settings.borrow().tts_audio_config.stt_language.clone();
    if let Some(pos) = WHISPER_LANGUAGES
        .iter()
        .position(|&(c, _)| c.eq_ignore_ascii_case(&cur_lang))
    {
        stt_lang_dd.set_selected(pos as u32);
    }
    {
        let s_ref = Rc::clone(&settings);
        let dir_ref = config_dir.clone();
        stt_lang_dd.connect_selected_notify(move |dd| {
            if let Some(&(code, _)) = WHISPER_LANGUAGES.get(dd.selected() as usize) {
                let mut s = s_ref.borrow_mut();
                s.tts_audio_config.stt_language = code.to_string();
                let _ = save_persisted_settings(&dir_ref, &s);
            }
        });
    }
    trans_box.append(&stt_lang_dd);

    // Custom Vocabulary input (Names & terms)
    let vocab_lbl = gtk4::Label::new(Some(if fr {
        "Vocabulaire personnalisé (noms propres, acronymes)"
    } else {
        "Custom vocabulary (names, acronyms, terms)"
    }));
    vocab_lbl.add_css_class("heading");
    vocab_lbl.set_xalign(0.0);
    trans_box.append(&vocab_lbl);

    let vocab_entry = gtk4::Entry::new();
    vocab_entry.set_placeholder_text(Some(if fr {
        "OpenScreen, PipeWire, Wayland…"
    } else {
        "Comma-separated names, acronyms, product terms…"
    }));
    vocab_entry.set_text(&load_custom_vocabulary(&doc.borrow(), &config_dir));
    {
        let doc_ref = Rc::clone(&doc);
        let dir_ref = config_dir.clone();
        let ch_cb = Rc::clone(&on_doc_changed);
        vocab_entry.connect_changed(move |entry| {
            save_custom_vocabulary(&mut doc_ref.borrow_mut(), &dir_ref, &entry.text());
            ch_cb();
        });
    }
    trans_box.append(&vocab_entry);
    trans_box.append(&stt_probe_card);
    tab_stack.add_named(&wrap_tab(&trans_box), Some("transcription"));

    // =========================================================================
    // TAB 4: Voice & Lip-Sync (`dlg.settings.voice`)
    // =========================================================================
    let voice_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let voice_hdr = gtk4::Label::new(Some(if fr {
        "Voix, synchronisation labiale & traduction · fal.ai"
    } else {
        "Voice, Lip-Sync & Translation · fal.ai"
    }));
    voice_hdr.add_css_class("title-4");
    voice_hdr.set_xalign(0.0);
    voice_box.append(&voice_hdr);

    let voice_desc = gtk4::Label::new(Some(if fr {
        "La synchronisation labiale utilise d'abord la caméra du clip, puis votre vidéo de référence si le clip n'a pas de caméra."
    } else {
        "Lip-sync uses the clip's camera first, then your reference video if the clip has no camera."
    }));
    voice_desc.add_css_class("caption");
    voice_desc.add_css_class("openscreen-muted");
    voice_desc.set_wrap(true);
    voice_desc.set_xalign(0.0);
    voice_box.append(&voice_desc);

    // Inline 10s My video reference card at top (matches Windows voice_reference.rs)
    let reference_card = super::transcript::setup::build_inline_reference_card(
        &dialog,
        config_dir.clone(),
        &catalog.locale,
    );
    voice_box.append(&reference_card);

    let fal_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    fal_card.add_css_class("openscreen-card");

    let fal_key_lbl = gtk4::Label::new(Some(if fr {
        "Clé API fal.ai"
    } else {
        "fal.ai API key"
    }));
    fal_key_lbl.add_css_class("heading");
    fal_key_lbl.set_xalign(0.0);
    let fal_key_entry = gtk4::PasswordEntry::new();
    fal_key_entry.set_show_peek_icon(true);
    let fal_present = matches!(
        settings_store::resolve_tts_api_key(vault.as_ref(), "fal"),
        Ok((Some(_), _))
    );
    fal_key_entry.set_placeholder_text(Some(match (fal_present, fr) {
        (true, true) => "Clé fal.ai configurée · saisir pour modifier",
        (false, true) => "Saisir votre clé API fal.ai…",
        (true, false) => "fal.ai key stored · type to replace",
        (false, false) => "Paste your fal.ai API key…",
    }));
    let fal_shared_note = gtk4::Label::new(Some(if fr {
        "Partagée avec OpenCode (ACP) et la traduction des sous-titres. La génération voix & synchro labiale demande toujours confirmation avant de se lancer."
    } else {
        "Shared with OpenCode (ACP) and caption translation. Voice & lip-sync generation always asks for confirmation before running."
    }));
    fal_shared_note.add_css_class("caption");
    fal_shared_note.add_css_class("openscreen-muted");
    fal_shared_note.set_wrap(true);
    fal_shared_note.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    fal_shared_note.set_xalign(0.0);
    fal_shared_note.set_visible(fal_present);
    fal_card.append(&fal_key_lbl);
    fal_card.append(&fal_key_entry);
    fal_card.append(&fal_shared_note);

    let sync_fal_voice_ui: VoidCallback = {
        let v_ref = Rc::clone(&vault);
        let key_ref = fal_key_entry.clone();
        let note_ref = fal_shared_note.clone();
        Rc::new(move || {
            let present = matches!(
                settings_store::resolve_tts_api_key(v_ref.as_ref(), "fal"),
                Ok((Some(_), _))
            );
            key_ref.set_placeholder_text(Some(match (present, fr) {
                (true, true) => "Clé fal.ai configurée · saisir pour modifier",
                (false, true) => "Saisir votre clé API fal.ai…",
                (true, false) => "fal.ai key stored · type to replace",
                (false, false) => "Paste your fal.ai API key…",
            }));
            note_ref.set_visible(present);
        })
    };

    let cur_audio = settings.borrow().tts_audio_config.clone();

    // Voice model dropdown
    let vm_lbl = gtk4::Label::new(Some(if fr { "Modèle vocal" } else { "Voice model" }));
    vm_lbl.add_css_class("heading");
    vm_lbl.set_xalign(0.0);
    let vm_labels: Vec<&str> = FAL_VOICE_MODELS.iter().map(|&(_, l)| l).collect();
    let vm_dd = gtk4::DropDown::from_strings(&vm_labels);
    let vm_idx = FAL_VOICE_MODELS
        .iter()
        .position(|&(id, _)| id == cur_audio.fal_voice_model)
        .unwrap_or(0);
    vm_dd.set_selected(vm_idx as u32);
    fal_card.append(&vm_lbl);
    fal_card.append(&vm_dd);

    // Lip-Sync video model dropdown
    let vidm_lbl = gtk4::Label::new(Some(if fr {
        "Modèle vidéo Lip-Sync"
    } else {
        "Lip-Sync video model"
    }));
    vidm_lbl.add_css_class("heading");
    vidm_lbl.set_xalign(0.0);
    let vidm_labels: Vec<&str> = FAL_VIDEO_MODELS.iter().map(|&(_, l)| l).collect();
    let vidm_dd = gtk4::DropDown::from_strings(&vidm_labels);
    let vidm_idx = FAL_VIDEO_MODELS
        .iter()
        .position(|&(id, _)| id == cur_audio.fal_video_model)
        .unwrap_or(0);
    vidm_dd.set_selected(vidm_idx as u32);
    fal_card.append(&vidm_lbl);
    fal_card.append(&vidm_dd);

    // Resolution segmented buttons: 480p | 720p | 1080p
    let res_lbl = gtk4::Label::new(Some(if fr { "Résolution" } else { "Resolution" }));
    res_lbl.add_css_class("heading");
    res_lbl.set_xalign(0.0);
    fal_card.append(&res_lbl);
    let res_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let mut res_buttons: Vec<(&'static str, gtk4::ToggleButton)> = Vec::new();
    let mut first_res: Option<gtk4::ToggleButton> = None;
    for &res in FAL_VIDEO_RESOLUTIONS {
        let b = gtk4::ToggleButton::with_label(res);
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        if let Some(f) = &first_res {
            b.set_group(Some(f));
        } else {
            first_res = Some(b.clone());
        }
        if cur_audio.fal_video_resolution.eq_ignore_ascii_case(res) {
            b.set_active(true);
        }
        res_row.append(&b);
        res_buttons.push((res, b));
    }
    fal_card.append(&res_row);

    // Sync Mode segmented buttons: Bounce | Loop | Cut off + interactive `?` help popover
    let sm_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let sm_lbl = gtk4::Label::new(Some(if fr {
        "Mode de synchronisation"
    } else {
        "Sync mode"
    }));
    sm_lbl.add_css_class("heading");
    sm_lbl.set_xalign(0.0);
    sm_lbl.set_hexpand(true);
    let sm_help = build_help_popover_button(
        if fr {
            "Aide sur le mode de synchronisation labiale"
        } else {
            "Sync mode help"
        },
        if fr {
            "Mode de synchronisation"
        } else {
            "Lip-Sync Mode"
        },
        if fr {
            "Définit le comportement lorsque l'audio généré est plus long que l'extrait vidéo de référence : Rebond (aller-retour fluide), Boucle (reprend au début) ou Couper (arrête à la fin du clip)."
        } else {
            "Controls what happens when generated speech is longer than the reference video: Bounce (plays smoothly forward and reverse), Loop (restarts from the beginning), or Cut off (stops at clip end)."
        },
    );
    sm_hdr.append(&sm_lbl);
    sm_hdr.append(&sm_help.button);
    fal_card.append(&sm_hdr);
    let sm_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let mut sm_buttons: Vec<(&'static str, gtk4::ToggleButton)> = Vec::new();
    let mut first_sm: Option<gtk4::ToggleButton> = None;
    for &(id, lbl) in FAL_LIPSYNC_MODES {
        let b = gtk4::ToggleButton::with_label(lbl);
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        if let Some(f) = &first_sm {
            b.set_group(Some(f));
        } else {
            first_sm = Some(b.clone());
        }
        if cur_audio.fal_lipsync_mode == id {
            b.set_active(true);
        }
        sm_row.append(&b);
        sm_buttons.push((id, b));
    }
    fal_card.append(&sm_row);

    // Save + Clear fal.ai Key + Reset Cloned Voice action row
    let fal_save_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let fal_save_btn =
        gtk4::Button::with_label(&catalog.t_or("editor.providerSettings.save", "Save"));
    fal_save_btn.add_css_class("openscreen-export-btn");

    let fal_clear_key_btn = gtk4::Button::with_label(if fr {
        "Effacer la clé fal.ai"
    } else {
        "Clear fal.ai Key"
    });
    fal_clear_key_btn.add_css_class("openscreen-danger-btn");

    let reset_clone_btn = gtk4::Button::with_label(if fr {
        "Réinitialiser la voix clonée"
    } else {
        "Reset Cloned Voice"
    });
    reset_clone_btn.add_css_class("openscreen-seg-btn");

    let fal_status_lbl = gtk4::Label::new(None);
    fal_status_lbl.add_css_class("caption");
    fal_status_lbl.add_css_class("openscreen-muted");
    fal_status_lbl.set_wrap(true);
    fal_status_lbl.set_xalign(0.0);

    fal_save_row.append(&fal_save_btn);
    fal_save_row.append(&fal_clear_key_btn);
    fal_save_row.append(&reset_clone_btn);
    fal_card.append(&fal_save_row);
    fal_card.append(&fal_status_lbl);
    voice_box.append(&fal_card);

    // Wire Save fal.ai Voice & Lip-Sync settings
    {
        let v_ref = Rc::clone(&vault);
        let s_ref = Rc::clone(&settings);
        let dir_ref = config_dir.clone();
        let refresh_cards = Rc::clone(&refresh_provider_cards);
        let sync_voice = Rc::clone(&sync_fal_voice_ui);
        let on_changed = Rc::clone(&on_ai_settings_changed);
        let key_ref = fal_key_entry.clone();
        let vm_ref = vm_dd.clone();
        let vidm_ref = vidm_dd.clone();
        let st_ref = fal_status_lbl.clone();
        fal_save_btn.connect_clicked(move |_| {
            let key_txt = key_ref.text().trim().to_string();
            if !key_txt.is_empty() {
                let _ = v_ref.set_secret(&tts_secret_account("fal"), &SecretString::new(key_txt));
                key_ref.set_text("");
            }
            let sel_res = res_buttons
                .iter()
                .find(|(_, b)| b.is_active())
                .map(|&(r, _)| r)
                .unwrap_or("720p");
            let sel_mode = sm_buttons
                .iter()
                .find(|(_, b)| b.is_active())
                .map(|&(m, _)| m)
                .unwrap_or("bounce");
            {
                let mut s = s_ref.borrow_mut();
                s.tts_audio_config.fal_voice_model = FAL_VOICE_MODELS
                    .get(vm_ref.selected() as usize)
                    .map(|&(id, _)| id)
                    .unwrap_or("minimax-2.8-hd")
                    .to_string();
                s.tts_audio_config.fal_video_model = FAL_VIDEO_MODELS
                    .get(vidm_ref.selected() as usize)
                    .map(|&(id, _)| id)
                    .unwrap_or("sync-lipsync-v2")
                    .to_string();
                s.tts_audio_config.fal_video_resolution = sel_res.to_string();
                s.tts_audio_config.fal_lipsync_mode = sel_mode.to_string();
                let _ = save_persisted_settings(&dir_ref, &s);
            }
            refresh_cards();
            sync_voice();
            on_changed();
            st_ref.set_text(if fr {
                "Réglages fal.ai enregistrés."
            } else {
                "Saved fal.ai Voice & Lip-Sync settings."
            });
        });
    }

    // Wire Clear fal.ai Key button
    {
        let v_ref = Rc::clone(&vault);
        let refresh_cards = Rc::clone(&refresh_provider_cards);
        let sync_voice = Rc::clone(&sync_fal_voice_ui);
        let on_changed = Rc::clone(&on_ai_settings_changed);
        let key_ref = fal_key_entry.clone();
        let st_ref = fal_status_lbl.clone();
        fal_clear_key_btn.connect_clicked(move |_| {
            let _ = v_ref.delete_secret(&tts_secret_account("fal"));
            let _ = v_ref.delete_secret("openscreen.tts.fal");
            key_ref.set_text("");
            refresh_cards();
            sync_voice();
            on_changed();
            st_ref.set_text(if fr {
                "Clé API fal.ai effacée."
            } else {
                "Cleared fal.ai API key."
            });
        });
    }

    // Wire Reset Cloned Voice button (clears persisted settings, avatar profile cache & doc cache)
    {
        let s_ref = Rc::clone(&settings);
        let doc_ref = Rc::clone(&doc);
        let dir_ref = config_dir.clone();
        let ch_cb = on_doc_changed;
        let st_ref = fal_status_lbl;
        reset_clone_btn.connect_clicked(move |_| {
            {
                let mut s = s_ref.borrow_mut();
                s.tts_audio_config.fal_minimax_voice_id = None;
                let _ = save_persisted_settings(&dir_ref, &s);
            }
            let mut prof = avatar_store::load_avatar_profile(&dir_ref);
            prof.clear_voice_clone_caches();
            let _ = avatar_store::save_avatar_profile(&dir_ref, &prof);
            {
                let mut d = doc_ref.borrow_mut();
                remove_legacy_editor_field(&mut d, "falQwenSpeakerEmbeddingUrl");
                remove_legacy_editor_field(&mut d, "falChatterboxRefAudioUrl");
                remove_legacy_editor_field(&mut d, "autoClonedVoiceId");
            }
            ch_cb();
            st_ref.set_text(if fr {
                "Cache de voix clonée réinitialisé."
            } else {
                "Cleared cached cloned voice state."
            });
        });
    }

    tab_stack.add_named(&wrap_tab(&voice_box), Some("voice"));

    // =========================================================================
    // TAB 5: Sharing (`dlg.settings.sharing` — Google Drive / YouTube OAuth in Linux Secret Service)
    // =========================================================================
    let sharing_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    sharing_box.set_widget_name("settings-sharing-tab");

    let sharing_hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let sharing_hdr = gtk4::Label::new(Some(if fr {
        "Compte Google (Drive & YouTube)"
    } else {
        "Google Account (Drive & YouTube)"
    }));
    sharing_hdr.add_css_class("title-4");
    sharing_hdr.set_xalign(0.0);
    sharing_hdr.set_hexpand(true);
    let sharing_badge = gtk4::Label::new(None);
    sharing_hdr_row.append(&sharing_hdr);
    sharing_hdr_row.append(&sharing_badge);
    sharing_box.append(&sharing_hdr_row);

    let sharing_status_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    let sharing_card_title = gtk4::Label::new(None);
    sharing_card_title.add_css_class("heading");
    sharing_card_title.set_xalign(0.0);
    sharing_card_title.set_wrap(true);
    let sharing_services_lbl = gtk4::Label::new(None);
    sharing_services_lbl.add_css_class("caption");
    sharing_services_lbl.set_xalign(0.0);
    sharing_services_lbl.set_wrap(true);
    let sharing_privacy_lbl = gtk4::Label::new(None);
    sharing_privacy_lbl.add_css_class("caption");
    sharing_privacy_lbl.add_css_class("openscreen-muted");
    sharing_privacy_lbl.set_xalign(0.0);
    sharing_privacy_lbl.set_wrap(true);
    sharing_status_card.append(&sharing_card_title);
    sharing_status_card.append(&sharing_services_lbl);
    sharing_status_card.append(&sharing_privacy_lbl);
    sharing_box.append(&sharing_status_card);

    let sharing_actions_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let sharing_unlink_btn = gtk4::Button::with_label(if fr {
        "Dissocier Google d'OpenScreen"
    } else {
        "Unlink Google from OpenScreen"
    });
    sharing_unlink_btn.set_widget_name("settings-sharing-unlink-btn");
    sharing_unlink_btn.add_css_class("openscreen-danger-btn");

    let sharing_perms_btn = gtk4::Button::with_label(if fr {
        "Accès Google ↗"
    } else {
        "Google permissions ↗"
    });
    sharing_perms_btn.add_css_class("openscreen-seg-btn");
    sharing_perms_btn.connect_clicked(|btn| {
        let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
        open_external_url_with_fallback(
            parent.as_ref(),
            "https://myaccount.google.com/permissions",
        );
    });
    sharing_actions_row.append(&sharing_unlink_btn);
    sharing_actions_row.append(&sharing_perms_btn);
    sharing_box.append(&sharing_actions_row);

    // Optional Google OAuth Desktop JSON setup card (shown only when no OAuth client is configured)
    let sharing_oauth_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    sharing_oauth_card.add_css_class("openscreen-card-warn");
    let sharing_oauth_title = gtk4::Label::new(Some(if fr {
        "Client OAuth Desktop Google non configuré"
    } else {
        "Google Desktop OAuth client not configured"
    }));
    sharing_oauth_title.add_css_class("heading");
    sharing_oauth_title.set_xalign(0.0);
    let sharing_oauth_hint =
        gtk4::Label::new(Some(&missing_google_oauth_client_message(&config_dir, fr)));
    sharing_oauth_hint.add_css_class("caption");
    sharing_oauth_hint.add_css_class("openscreen-muted");
    sharing_oauth_hint.set_xalign(0.0);
    sharing_oauth_hint.set_wrap(true);
    let sharing_import_oauth_btn = gtk4::Button::with_label(if fr {
        "Importer le JSON OAuth Google…"
    } else {
        "Import Google OAuth JSON…"
    });
    sharing_import_oauth_btn.set_widget_name("settings-sharing-import-oauth-btn");
    sharing_import_oauth_btn.add_css_class("openscreen-seg-btn");
    sharing_import_oauth_btn.set_halign(gtk4::Align::Start);
    sharing_oauth_card.append(&sharing_oauth_title);
    sharing_oauth_card.append(&sharing_oauth_hint);
    sharing_oauth_card.append(&sharing_import_oauth_btn);
    sharing_box.append(&sharing_oauth_card);

    let sharing_feedback_lbl = gtk4::Label::new(None);
    sharing_feedback_lbl.add_css_class("caption");
    sharing_feedback_lbl.add_css_class("openscreen-muted");
    sharing_feedback_lbl.set_xalign(0.0);
    sharing_feedback_lbl.set_wrap(true);
    sharing_box.append(&sharing_feedback_lbl);

    let refresh_sharing_ui: VoidCallback = {
        let v_ref = Rc::clone(&vault);
        let dir_ref = config_dir.clone();
        let hdr_l = sharing_hdr.clone();
        let badge_l = sharing_badge.clone();
        let card_b = sharing_status_card.clone();
        let title_l = sharing_card_title.clone();
        let svc_l = sharing_services_lbl.clone();
        let priv_l = sharing_privacy_lbl.clone();
        let unlink_b = sharing_unlink_btn.clone();
        let oauth_c = sharing_oauth_card.clone();
        Rc::new(move || {
            let drive_connected = is_provider_connected(v_ref.as_ref(), ShareProvider::GoogleDrive);
            let yt_connected =
                is_provider_connected(v_ref.as_ref(), ShareProvider::YouTubeUnlisted);
            let show_yt = is_youtube_share_enabled() || yt_connected;
            let connected = drive_connected || yt_connected;

            hdr_l.set_text(if show_yt {
                if fr {
                    "Compte Google (Drive & YouTube)"
                } else {
                    "Google Account (Drive & YouTube)"
                }
            } else if fr {
                "Compte Google (Drive)"
            } else {
                "Google Account (Drive)"
            });

            badge_l.remove_css_class("openscreen-badge-accent");
            badge_l.remove_css_class("openscreen-badge-muted");
            card_b.remove_css_class("openscreen-card-active");
            card_b.remove_css_class("openscreen-card");

            if connected {
                badge_l.set_text(if fr { "Lié ✓" } else { "Linked ✓" });
                badge_l.add_css_class("openscreen-badge-accent");
                card_b.add_css_class("openscreen-card-active");

                let mut linked_names = Vec::new();
                if drive_connected {
                    linked_names.push("Google Drive");
                }
                if yt_connected {
                    linked_names.push(if fr {
                        "YouTube (Non répertorié)"
                    } else {
                        "YouTube (Unlisted)"
                    });
                }
                title_l.set_text(&if fr {
                    format!("Lié pour : {}", linked_names.join(" · "))
                } else {
                    format!("Linked for: {}", linked_names.join(" · "))
                });

                let mut status_parts = vec![if drive_connected {
                    if fr {
                        "Google Drive : Connecté ✓"
                    } else {
                        "Google Drive: Connected ✓"
                    }
                } else if fr {
                    "Google Drive : Non lié"
                } else {
                    "Google Drive: Not linked"
                }];
                if show_yt {
                    status_parts.push(if yt_connected {
                        if fr {
                            "YouTube (Non répertorié) : Connecté ✓"
                        } else {
                            "YouTube (Unlisted): Connected ✓"
                        }
                    } else if fr {
                        "YouTube (Non répertorié) : Non lié"
                    } else {
                        "YouTube (Unlisted): Not linked"
                    });
                }
                svc_l.set_text(&status_parts.join("   ·   "));
                svc_l.set_visible(true);

                priv_l.set_text(if fr {
                    "Les jetons OAuth sont stockés dans Linux Secret Service (avec un fichier local protégé 0600 si Secret Service est indisponible — aucun serveur OpenScreen). Dissocier supprime immédiatement les jetons locaux et demande la révocation chez Google sans vous déconnecter du navigateur."
                } else {
                    "OAuth tokens are stored in Linux Secret Service (falling back to a user-only local file when Secret Service is unavailable — zero OpenScreen servers). Unlinking removes local tokens immediately and requests revocation without signing you out of Google in your browser."
                });
            } else {
                badge_l.set_text(if fr { "Non lié" } else { "Not linked" });
                badge_l.add_css_class("openscreen-badge-muted");
                card_b.add_css_class("openscreen-card");
                title_l.set_text(if fr {
                    "Aucun compte Google lié"
                } else {
                    "No Google account linked"
                });
                if show_yt {
                    svc_l.set_text(if fr {
                        "Google Drive : Non lié   ·   YouTube (Non répertorié) : Non lié"
                    } else {
                        "Google Drive: Not linked   ·   YouTube (Unlisted): Not linked"
                    });
                    svc_l.set_visible(true);
                } else {
                    svc_l.set_visible(false);
                }
                priv_l.set_text(if fr {
                    "La connexion s'effectue automatiquement la première fois que vous partagez depuis Exporter et partager. Les jetons OAuth utilisent Linux Secret Service (ou un fichier local protégé 0600 si Secret Service est indisponible — aucun serveur OpenScreen)."
                } else {
                    "Sign-in happens automatically the first time you share from Export & Share. OAuth tokens use Linux Secret Service (falling back to a user-only local file when Secret Service is unavailable — zero OpenScreen servers)."
                });
            }

            unlink_b.set_visible(connected);
            oauth_c.set_visible(resolve_google_oauth_client(&dir_ref).is_none());
        })
    };
    refresh_sharing_ui();

    {
        let v_ref = Rc::clone(&vault);
        let refresh = Rc::clone(&refresh_sharing_ui);
        let fb_l = sharing_feedback_lbl.clone();
        sharing_unlink_btn.connect_clicked(move |_| {
            let (disconnect_res, _handle) = unlink_and_revoke_google_account_async(v_ref.as_ref());
            refresh();
            match disconnect_res {
                Ok(()) => fb_l.set_text(if fr {
                    "Compte Google dissocié localement d'OpenScreen ; révocation distante demandée."
                } else {
                    "Google account unlinked locally from OpenScreen; remote revocation requested."
                }),
                Err(err) => fb_l.set_text(&if fr {
                    format!("Impossible de supprimer certains identifiants locaux : {err:#}")
                } else {
                    format!("Could not clear some local credentials: {err:#}")
                }),
            }
        });
    }
    {
        let dir_ref = config_dir.clone();
        let refresh = Rc::clone(&refresh_sharing_ui);
        let fb_l = sharing_feedback_lbl.clone();
        sharing_import_oauth_btn.connect_clicked(move |btn| {
            let filter = gtk4::FileFilter::new();
            filter.set_name(Some("Google OAuth JSON"));
            filter.add_pattern("*.json");
            let chooser = gtk4::FileDialog::builder()
                .title(if fr {
                    "Sélectionner le fichier JSON OAuth Desktop Google Cloud"
                } else {
                    "Select Google Cloud Desktop OAuth JSON file"
                })
                .default_filter(&filter)
                .build();
            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            let dir_c = dir_ref.clone();
            let refresh_c = Rc::clone(&refresh);
            let fb_c = fb_l.clone();
            chooser.open(parent.as_ref(), gtk4::gio::Cancellable::NONE, move |res| {
                let Some(picked) = res.ok().and_then(|f| f.path()) else {
                    return;
                };
                match import_google_oauth_client_json_file(&dir_c, &picked) {
                    Ok(_) => {
                        refresh_c();
                        fb_c.set_text(if fr {
                            "✓ Client OAuth Google importé avec succès."
                        } else {
                            "✓ Imported Google OAuth Desktop client JSON."
                        });
                    }
                    Err(err) => {
                        fb_c.set_text(&if fr {
                            format!("JSON OAuth invalide : {err:#}")
                        } else {
                            format!("Invalid Google OAuth JSON: {err:#}")
                        });
                    }
                }
            });
        });
    }

    tab_stack.add_named(&wrap_tab(&sharing_box), Some("sharing"));

    // =========================================================================
    // TAB 6: Hotkeys (`dlg.settings.hotkeys`, PR #1809)
    // =========================================================================
    let hotkeys_panel = build_shortcuts_editor_panel(shortcuts, config_dir, &dialog, catalog, true);
    hotkeys_panel.root.set_widget_name("dlg.settings.hotkeys");
    tab_stack.add_named(&hotkeys_panel.root, Some("hotkeys"));

    tab_stack.set_visible_child_name(match initial_tab {
        AiSettingsTab::Mcp => "mcp",
        AiSettingsTab::Chat => "chat",
        AiSettingsTab::Transcription => "transcription",
        AiSettingsTab::Voice => "voice",
        AiSettingsTab::Sharing => "sharing",
        AiSettingsTab::Hotkeys => "hotkeys",
    });

    for (tab_btn, name) in [
        (&tab_mcp, "mcp"),
        (&tab_chat, "chat"),
        (&tab_trans, "transcription"),
        (&tab_voice, "voice"),
        (&tab_sharing, "sharing"),
        (&tab_hotkeys, "hotkeys"),
    ] {
        let st = tab_stack.clone();
        let cancel_cap = Rc::clone(&hotkeys_panel.cancel_capture);
        let refresh_sh = Rc::clone(&refresh_sharing_ui);
        tab_btn.connect_toggled(move |b| {
            if b.is_active() {
                if name != "hotkeys" {
                    cancel_cap();
                }
                if name == "sharing" {
                    refresh_sh();
                }
                st.set_visible_child_name(name);
            }
        });
    }

    outer.append(&tab_stack);
    apply_interactive_cursors(&outer);
    dialog.set_child(Some(&outer));
    dialog
}

// =============================================================================
// Shared Shortcuts & Global Hotkeys Editor (`dlg.settings.hotkeys` & `dlg.shortcuts.full`)
// =============================================================================

fn is_modifier_keyval(keyval: gdk::Key) -> bool {
    matches!(
        keyval,
        gdk::Key::Control_L
            | gdk::Key::Control_R
            | gdk::Key::Shift_L
            | gdk::Key::Shift_R
            | gdk::Key::Alt_L
            | gdk::Key::Alt_R
            | gdk::Key::Super_L
            | gdk::Key::Super_R
            | gdk::Key::Meta_L
            | gdk::Key::Meta_R
            | gdk::Key::ISO_Level3_Shift
            | gdk::Key::Caps_Lock
    )
}

struct ShortcutsEditorHandle {
    root: gtk4::Box,
    cancel_capture: Rc<dyn Fn()>,
}

fn build_shortcuts_editor_panel(
    shortcuts: Rc<RefCell<ShortcutMap>>,
    config_dir: PathBuf,
    dialog: &adw::Dialog,
    catalog: &LocaleCatalog,
    instant_apply: bool,
) -> ShortcutsEditorHandle {
    let fr = catalog.locale.starts_with("fr");
    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    root.set_vexpand(true);
    if instant_apply {
        root.set_margin_top(6);
    }

    // Validation / conflict error banner (modifierless global, unsafe swap, or fixed shortcut)
    let err_banner = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    err_banner.add_css_class("openscreen-card");
    err_banner.set_visible(false);
    let err_lbl = gtk4::Label::new(None);
    err_lbl.add_css_class("caption");
    err_lbl.set_wrap(true);
    err_lbl.set_xalign(0.0);
    err_lbl.set_hexpand(true);
    err_banner.append(&err_lbl);
    root.append(&err_banner);

    // Conflict Swap banner (when a newly pressed combo collides safely with another action)
    let swap_banner = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    swap_banner.add_css_class("openscreen-card");
    swap_banner.set_visible(false);
    let swap_lbl = gtk4::Label::new(None);
    swap_lbl.add_css_class("caption");
    swap_lbl.set_wrap(true);
    swap_lbl.set_xalign(0.0);
    swap_lbl.set_hexpand(true);
    let swap_ok_btn = gtk4::Button::with_label(if fr { "Échanger" } else { "Swap" });
    swap_ok_btn.add_css_class("openscreen-export-btn");
    let swap_no_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.cancel", "Cancel"));
    swap_no_btn.add_css_class("openscreen-seg-btn");
    swap_banner.append(&swap_lbl);
    swap_banner.append(&swap_ok_btn);
    swap_banner.append(&swap_no_btn);
    root.append(&swap_banner);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_min_content_height(0);
    scroll.set_propagate_natural_height(false);
    scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
    scroll.set_vscrollbar_policy(gtk4::PolicyType::Automatic);
    let rows_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    rows_box.set_margin_end(4);
    scroll.set_child(Some(&rows_box));
    root.append(&scroll);

    let capturing: Rc<RefCell<Option<(ShortcutActionId, gtk4::Button)>>> =
        Rc::new(RefCell::new(None));
    let pending_swap: Rc<RefCell<Option<(ShortcutActionId, ShortcutActionId, ShortcutBinding)>>> =
        Rc::new(RefCell::new(None));
    let draft = Rc::new(RefCell::new(shortcuts.borrow().clone()));
    let row_widgets: Rc<RefCell<Vec<(ShortcutActionId, gtk4::Button, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));

    let status_lbl = gtk4::Label::new(None);
    status_lbl.add_css_class("caption");
    status_lbl.add_css_class("openscreen-muted");
    status_lbl.set_xalign(0.0);
    status_lbl.set_hexpand(true);

    let refresh_rows: Rc<dyn Fn()> = {
        let draft_ref = Rc::clone(&draft);
        let widgets_ref = Rc::clone(&row_widgets);
        Rc::new(move || {
            let d = draft_ref.borrow();
            for (act, cap_btn, reset_row_btn) in widgets_ref.borrow().iter() {
                cap_btn.set_label(&d.binding_for(*act).format_keycap());
                reset_row_btn.set_visible(d.is_modified(*act));
            }
        })
    };

    let commit_draft: Rc<dyn Fn()> = {
        let sc_ref = Rc::clone(&shortcuts);
        let draft_ref = Rc::clone(&draft);
        let dir_ref = config_dir.clone();
        let st_ref = status_lbl.clone();
        Rc::new(move || {
            let updated = draft_ref.borrow().clone();
            let _ = updated.save(&dir_ref);
            *sc_ref.borrow_mut() = updated.clone();
            notify_global_shortcuts_updated(&updated);
            st_ref.set_text(if fr {
                "Raccourcis enregistrés et appliqués."
            } else {
                "Saved — global hotkeys updated."
            });
        })
    };

    let cancel_capture: Rc<dyn Fn()> = {
        let cap_ref = Rc::clone(&capturing);
        let ref_rows = Rc::clone(&refresh_rows);
        Rc::new(move || {
            let was_capturing = cap_ref.try_borrow_mut().ok().and_then(|mut g| g.take()).is_some();
            if was_capturing {
                set_global_shortcuts_suspended(false);
                ref_rows();
            }
        })
    };

    let append_action_rows = |actions: &[ShortcutActionId]| {
        for &action in actions {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            let lbl = gtk4::Label::new(Some(action.label()));
            lbl.set_xalign(0.0);
            lbl.set_hexpand(true);

            let key_str = draft.borrow().binding_for(action).format_keycap();
            let cap_btn = gtk4::Button::with_label(&key_str);
            cap_btn.add_css_class("openscreen-keycap");
            {
                let cap_ref = Rc::clone(&capturing);
                let b_ref = cap_btn.clone();
                let err_b = err_banner.clone();
                let sw_b = swap_banner.clone();
                let pend = Rc::clone(&pending_swap);
                let ref_rows = Rc::clone(&refresh_rows);
                cap_btn.connect_clicked(move |_| {
                    ref_rows();
                    err_b.set_visible(false);
                    sw_b.set_visible(false);
                    *pend.borrow_mut() = None;
                    b_ref.set_label(if fr { "Appuyez…" } else { "Press keys…" });
                    set_global_shortcuts_suspended(true);
                    *cap_ref.borrow_mut() = Some((action, b_ref.clone()));
                });
            }

            // Per-row Reset button (visible whenever binding differs from canonical default)
            let row_reset_btn = gtk4::Button::new();
            row_reset_btn.add_css_class("flat");
            row_reset_btn.set_tooltip_text(Some(if fr {
                "Réinitialiser ce raccourci"
            } else {
                "Reset shortcut to default"
            }));
            row_reset_btn.set_child(Some(&lucide_image(
                VectorIcon::RotateCcw,
                13,
                "#8b95a3",
                "edit-undo-symbolic",
            )));
            row_reset_btn.set_visible(draft.borrow().is_modified(action));
            {
                let draft_ref = Rc::clone(&draft);
                let cap_ref = Rc::clone(&capturing);
                let pend = Rc::clone(&pending_swap);
                let err_b = err_banner.clone();
                let sw_b = swap_banner.clone();
                let ref_rows = Rc::clone(&refresh_rows);
                let commit = Rc::clone(&commit_draft);
                row_reset_btn.connect_clicked(move |_| {
                    if cap_ref.borrow_mut().take().is_some() {
                        set_global_shortcuts_suspended(false);
                    }
                    *pend.borrow_mut() = None;
                    err_b.set_visible(false);
                    sw_b.set_visible(false);
                    draft_ref.borrow_mut().reset_action(action);
                    ref_rows();
                    if instant_apply {
                        commit();
                    }
                });
            }

            row_widgets
                .borrow_mut()
                .push((action, cap_btn.clone(), row_reset_btn.clone()));
            row.append(&lbl);
            row.append(&cap_btn);
            row.append(&row_reset_btn);
            rows_box.append(&row);
        }
    };

    // Section 1: Recording & Global Hotkeys (`ShortcutActionId::global_actions()`)
    let global_hdr = gtk4::Label::new(Some(if fr {
        "Enregistrement et raccourcis globaux"
    } else {
        "Recording & Global"
    }));
    global_hdr.add_css_class("heading");
    global_hdr.set_xalign(0.0);
    rows_box.append(&global_hdr);

    let global_hint = gtk4::Label::new(Some(if fr {
        "Les raccourcis globaux fonctionnent en arrière-plan et requièrent Ctrl, Alt, Shift ou F1–F12."
    } else {
        "Global hotkeys work even when OpenScreen is in the background. Require Ctrl, Alt, Shift, or F1–F12."
    }));
    global_hint.add_css_class("caption");
    global_hint.add_css_class("openscreen-muted");
    global_hint.set_wrap(true);
    global_hint.set_xalign(0.0);
    global_hint.set_margin_bottom(4);
    rows_box.append(&global_hint);
    append_action_rows(ShortcutActionId::global_actions());

    // Section 2: Editor shortcuts (`ShortcutActionId::editor_actions()`)
    let editor_hdr = gtk4::Label::new(Some(if fr { "Éditeur" } else { "Editor" }));
    editor_hdr.add_css_class("heading");
    editor_hdr.set_xalign(0.0);
    editor_hdr.set_margin_top(10);
    rows_box.append(&editor_hdr);
    append_action_rows(ShortcutActionId::editor_actions());

    // Section 3: Fixed shortcuts (`FIXED_SHORTCUTS`)
    let fixed_hdr = gtk4::Label::new(Some(if fr { "Fixes" } else { "Fixed" }));
    fixed_hdr.add_css_class("heading");
    fixed_hdr.set_xalign(0.0);
    fixed_hdr.set_margin_top(10);
    rows_box.append(&fixed_hdr);
    for &(name, cap) in FIXED_SHORTCUTS {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let l = gtk4::Label::new(Some(name));
        l.set_xalign(0.0);
        l.set_hexpand(true);
        let k = gtk4::Label::new(Some(cap));
        k.add_css_class("openscreen-keycap");
        row.append(&l);
        row.append(&k);
        rows_box.append(&row);
    }

    // Swap banner button handlers
    {
        let draft_ref = Rc::clone(&draft);
        let pend = Rc::clone(&pending_swap);
        let sw_b = swap_banner.clone();
        let ref_rows = Rc::clone(&refresh_rows);
        let commit = Rc::clone(&commit_draft);
        swap_ok_btn.connect_clicked(move |_| {
            let pending = pend.borrow_mut().take();
            if let Some((action, _other, binding)) = pending {
                if draft_ref
                    .borrow_mut()
                    .rebind_validated(action, binding)
                    .is_ok()
                {
                    ref_rows();
                    if instant_apply {
                        commit();
                    }
                }
            }
            sw_b.set_visible(false);
        });
    }
    {
        let pend = Rc::clone(&pending_swap);
        let sw_b = swap_banner.clone();
        let ref_rows = Rc::clone(&refresh_rows);
        swap_no_btn.connect_clicked(move |_| {
            *pend.borrow_mut() = None;
            sw_b.set_visible(false);
            ref_rows();
        });
    }

    // Always unsuspend global hotkeys when the hosting dialog closes
    {
        let cap_ref = Rc::clone(&capturing);
        dialog.connect_closed(move |_| {
            if let Ok(mut guard) = cap_ref.try_borrow_mut() {
                if guard.take().is_some() {
                    set_global_shortcuts_suspended(false);
                }
            }
        });
    }

    // Capture-phase key controller on the dialog so key capture intercepts Escape & combos cleanly
    let key_ctrl = gtk4::EventControllerKey::new();
    key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let cap_ref = Rc::clone(&capturing);
        let draft_ref = Rc::clone(&draft);
        let pend = Rc::clone(&pending_swap);
        let err_b = err_banner.clone();
        let err_l = err_lbl.clone();
        let sw_b = swap_banner.clone();
        let sw_l = swap_lbl.clone();
        let ref_rows = Rc::clone(&refresh_rows);
        let commit = Rc::clone(&commit_draft);
        let d_weak = dialog.downgrade();
        key_ctrl.connect_key_pressed(move |_ctrl, keyval, _keycode, state| {
            if cap_ref.borrow().is_some() {
                // Hold modifiers while waiting for the non-modifier key (e.g. Shift+Alt+R).
                if is_modifier_keyval(keyval) {
                    return gtk4::glib::Propagation::Stop;
                }
                let Some((action, btn)) = cap_ref.borrow_mut().take() else {
                    return gtk4::glib::Propagation::Stop;
                };
                set_global_shortcuts_suspended(false);
                if keyval != gdk::Key::Escape {
                    if let Some(kc) = gdk_key_to_keycode(keyval) {
                        let binding = ShortcutBinding::from_key_code(
                            kc,
                            state.contains(gdk::ModifierType::CONTROL_MASK),
                            state.contains(gdk::ModifierType::SHIFT_MASK),
                            state.contains(gdk::ModifierType::ALT_MASK),
                        );
                        // Drop the immutable borrow of `draft_ref` BEFORE matching so `Ok(None)`
                        // can call `draft_ref.borrow_mut()` without panicking (`BorrowMutError`).
                        let validation = draft_ref.borrow().validate_rebind(action, binding);
                        match validation {
                            Err(ShortcutRebindError::ModifierRequiredForGlobal) => {
                                err_l.set_text(if fr {
                                    "⚠ Les raccourcis globaux nécessitent Ctrl, Alt ou Shift (ou F1–F12)."
                                } else {
                                    "⚠ Global hotkeys require a modifier (Ctrl, Alt, or Shift) or a function key (F1–F12)."
                                });
                                err_b.set_visible(true);
                                sw_b.set_visible(false);
                                *pend.borrow_mut() = None;
                                btn.set_label(
                                    &draft_ref.borrow().binding_for(action).format_keycap(),
                                );
                                return gtk4::glib::Propagation::Stop;
                            }
                            Err(ShortcutRebindError::UnsafeGlobalSwap { conflicting_action }) => {
                                err_l.set_text(&if fr {
                                    format!(
                                        "⚠ Échange impossible : {} est un raccourci global et nécessite un modificateur.",
                                        conflicting_action.label()
                                    )
                                } else {
                                    format!(
                                        "⚠ Cannot swap: {} is a global hotkey and requires a modifier or function key.",
                                        conflicting_action.label()
                                    )
                                });
                                err_b.set_visible(true);
                                sw_b.set_visible(false);
                                *pend.borrow_mut() = None;
                                btn.set_label(
                                    &draft_ref.borrow().binding_for(action).format_keycap(),
                                );
                                return gtk4::glib::Propagation::Stop;
                            }
                            Err(ShortcutRebindError::FixedConflict { label }) => {
                                err_l.set_text(&if fr {
                                    format!(
                                        "⚠ {} est réservé par le raccourci fixe {label}.",
                                        binding.format_keycap()
                                    )
                                } else {
                                    format!(
                                        "⚠ {} is reserved by fixed shortcut {label}.",
                                        binding.format_keycap()
                                    )
                                });
                                err_b.set_visible(true);
                                sw_b.set_visible(false);
                                *pend.borrow_mut() = None;
                                btn.set_label(
                                    &draft_ref.borrow().binding_for(action).format_keycap(),
                                );
                                return gtk4::glib::Propagation::Stop;
                            }
                            Ok(Some(other)) => {
                                err_b.set_visible(false);
                                sw_l.set_text(&if fr {
                                    format!(
                                        "⚠ {} est déjà utilisé par {}",
                                        binding.format_keycap(),
                                        other.label()
                                    )
                                } else {
                                    format!(
                                        "⚠ {} is already used by {}",
                                        binding.format_keycap(),
                                        other.label()
                                    )
                                });
                                sw_b.set_visible(true);
                                *pend.borrow_mut() = Some((action, other, binding));
                                btn.set_label(
                                    &draft_ref.borrow().binding_for(action).format_keycap(),
                                );
                                return gtk4::glib::Propagation::Stop;
                            }
                            Ok(None) => {
                                err_b.set_visible(false);
                                sw_b.set_visible(false);
                                *pend.borrow_mut() = None;
                                let _ = draft_ref.borrow_mut().rebind_validated(action, binding);
                                ref_rows();
                                if instant_apply {
                                    commit();
                                }
                                return gtk4::glib::Propagation::Stop;
                            }
                        }
                    }
                }
                btn.set_label(&draft_ref.borrow().binding_for(action).format_keycap());
                return gtk4::glib::Propagation::Stop;
            }
            if !instant_apply && keyval == gdk::Key::Escape {
                if let Some(d) = d_weak.upgrade() {
                    d.close();
                }
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    dialog.add_controller(key_ctrl);

    // Footer
    let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let reset_btn = gtk4::Button::with_label(
        &catalog.t_or("common.actions.resetToDefault", "Reset to defaults"),
    );
    reset_btn.add_css_class("flat");
    {
        let draft_ref = Rc::clone(&draft);
        let cap_ref = Rc::clone(&capturing);
        let pend = Rc::clone(&pending_swap);
        let err_b = err_banner;
        let sw_b = swap_banner;
        let ref_rows = Rc::clone(&refresh_rows);
        let commit = Rc::clone(&commit_draft);
        reset_btn.connect_clicked(move |_| {
            if cap_ref.borrow_mut().take().is_some() {
                set_global_shortcuts_suspended(false);
            }
            *pend.borrow_mut() = None;
            err_b.set_visible(false);
            sw_b.set_visible(false);
            *draft_ref.borrow_mut() = ShortcutMap::default();
            ref_rows();
            if instant_apply {
                commit();
            }
        });
    }

    footer.append(&reset_btn);
    if instant_apply {
        footer.append(&status_lbl);
    } else {
        let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        let cancel_btn =
            gtk4::Button::with_label(&catalog.t_or("common.actions.cancel", "Cancel"));
        let save_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.save", "Save"));
        save_btn.add_css_class("openscreen-export-btn");
        {
            let cancel_cap = Rc::clone(&cancel_capture);
            let dlg = dialog.clone();
            cancel_btn.connect_clicked(move |_| {
                cancel_cap();
                dlg.close();
            });
        }
        {
            let cancel_cap = Rc::clone(&cancel_capture);
            let commit = Rc::clone(&commit_draft);
            let dlg = dialog.clone();
            save_btn.connect_clicked(move |_| {
                cancel_cap();
                commit();
                dlg.close();
            });
        }
        footer.append(&spacer);
        footer.append(&cancel_btn);
        footer.append(&save_btn);
    }
    root.append(&footer);

    ShortcutsEditorHandle {
        root,
        cancel_capture,
    }
}

// =============================================================================
// Keyboard Shortcuts Dialog (`dlg.shortcuts.full`)
// =============================================================================

/// Keyboard Shortcuts Dialog backed directly by `openscreen_app::shortcuts_store::ShortcutMap`
/// grouped into Recording & Global, Editor, and Fixed shortcuts with validated rebind/swap,
/// global-hotkey suspension during capture, per-row Reset, and draft Cancel/Save.
pub fn build_shortcuts_dialog(
    shortcuts: Rc<RefCell<ShortcutMap>>,
    config_dir: PathBuf,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    let dialog = adw::Dialog::new();
    let title = catalog.t_or("shortcuts.title", "Keyboard Shortcuts");
    dialog.set_title(&title);
    dialog.set_content_width(520);
    dialog.set_content_height(600);

    let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    outer.set_margin_top(18);
    outer.set_margin_bottom(18);
    outer.set_margin_start(20);
    outer.set_margin_end(20);

    let sc_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    sc_hdr.append(&lucide_image(
        VectorIcon::Keyboard,
        16,
        crate::theme::BRAND_HEX,
        "preferences-desktop-keyboard-shortcuts-symbolic",
    ));
    let sc_title = gtk4::Label::new(Some(&title));
    sc_title.add_css_class("heading");
    sc_title.set_xalign(0.0);
    sc_title.set_hexpand(true);
    let close_sc = gtk4::Button::new();
    close_sc.add_css_class("flat");
    close_sc.set_tooltip_text(Some(&catalog.t_or("common.actions.close", "Close")));
    close_sc.set_child(Some(&lucide_image(
        VectorIcon::Close,
        15,
        "#8b95a3",
        "window-close-symbolic",
    )));
    {
        let d_ref = dialog.clone();
        close_sc.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    sc_hdr.append(&sc_title);
    sc_hdr.append(&close_sc);
    outer.append(&sc_hdr);

    let panel = build_shortcuts_editor_panel(shortcuts, config_dir, &dialog, catalog, false);
    outer.append(&panel.root);

    apply_interactive_cursors(&outer);
    dialog.set_child(Some(&outer));
    dialog
}

// =============================================================================
// Manage Recordings & Diagnostics ZIP Dialog (`dlg.recordings.full`)
// =============================================================================

/// Dependencies for the Manage Recordings dialog (`dlg.recordings.full`).
pub struct RecordingsDialogDeps {
    pub projects_root: PathBuf,
    pub config_dir: PathBuf,
    pub settings: Rc<RefCell<PersistedNativeSettings>>,
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub on_open_recording: Rc<dyn Fn(PathBuf)>,
    pub diag_snapshot: DiagnosticsSnapshot,
}

/// Recordings Manager & Diagnostics ZIP Dialog backed by `scan_managed_recordings` with:
/// Change Folder, Reset Folder, Open Folder, Refresh, Select Unused, Select All,
/// and Delete confirmation dialog.
pub fn build_recordings_manager_dialog(
    deps: RecordingsDialogDeps,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    let fr = catalog.locale.starts_with("fr");
    let dialog = adw::Dialog::new();
    dialog.set_title(&catalog.t_or("editor.recordingsDialog.title", "Manage recordings"));
    dialog.set_content_width(680);
    dialog.set_content_height(560);

    let toolbar_view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_back_button(false);
    toolbar_view.add_top_bar(&header);

    let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    outer.set_margin_top(14);
    outer.set_margin_bottom(14);
    outer.set_margin_start(16);
    outer.set_margin_end(16);
    attach_escape_to_close(&outer, &dialog);

    let resolve_dir = {
        let cfg = deps.config_dir.clone();
        let s_ref = Rc::clone(&deps.settings);
        Rc::new(move || {
            let s = s_ref.borrow();
            resolve_effective_recordings_dir(
                &cfg,
                s.recordings_dir
                    .as_deref()
                    .or(s.recording_prefs.recordings_dir.as_deref()),
            )
        })
    };

    // Folder toolbar: path label + Change Folder + Reset Folder + Open Folder + Refresh
    let folder_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let dir_lbl = gtk4::Label::new(None);
    dir_lbl.add_css_class("caption");
    dir_lbl.add_css_class("openscreen-muted");
    dir_lbl.set_hexpand(true);
    dir_lbl.set_xalign(0.0);
    dir_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);

    let change_dir_btn = gtk4::Button::with_label(if fr { "Changer" } else { "Change Folder" });
    change_dir_btn.add_css_class("openscreen-seg-btn");
    let reset_dir_btn = gtk4::Button::with_label(if fr { "Défaut" } else { "Reset" });
    reset_dir_btn.add_css_class("openscreen-seg-btn");
    let open_dir_btn = gtk4::Button::with_label(if fr { "Ouvrir" } else { "Open Folder" });
    open_dir_btn.add_css_class("openscreen-seg-btn");
    let refresh_btn = gtk4::Button::with_label(if fr { "Actualiser" } else { "Refresh" });
    refresh_btn.add_css_class("openscreen-seg-btn");

    folder_row.append(&dir_lbl);
    folder_row.append(&change_dir_btn);
    folder_row.append(&reset_dir_btn);
    folder_row.append(&open_dir_btn);
    folder_row.append(&refresh_btn);
    outer.append(&folder_row);

    // Selection toolbar: Select Unused | Select All | stats summary
    let sel_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let sel_unused_btn = gtk4::Button::with_label(if fr {
        "Sélectionner inutilisés"
    } else {
        "Select Unused"
    });
    sel_unused_btn.add_css_class("openscreen-seg-btn");
    let sel_all_btn = gtk4::Button::with_label(if fr {
        "Tout sélectionner"
    } else {
        "Select All"
    });
    sel_all_btn.add_css_class("openscreen-seg-btn");
    let stats_lbl = gtk4::Label::new(None);
    stats_lbl.add_css_class("caption");
    stats_lbl.add_css_class("openscreen-muted");
    stats_lbl.set_hexpand(true);
    stats_lbl.set_xalign(1.0);
    sel_row.append(&sel_unused_btn);
    sel_row.append(&sel_all_btn);
    sel_row.append(&stats_lbl);
    outer.append(&sel_row);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_min_content_height(0);
    scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
    let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    scroll.set_child(Some(&list_box));
    outer.append(&scroll);

    // Footer: [Delete Selected] ... [Save Diagnostics] [Close]
    let footer_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let delete_sel_btn = gtk4::Button::with_label(if fr {
        "Supprimer la sélection"
    } else {
        "Delete Selected"
    });
    delete_sel_btn.add_css_class("openscreen-danger-btn");
    delete_sel_btn.set_sensitive(false);

    let f_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    f_spacer.set_hexpand(true);

    let diag_btn = gtk4::Button::with_label(
        &catalog.t_or("common.actions.saveDiagnostics", "Save Diagnostics"),
    );
    diag_btn.add_css_class("openscreen-seg-btn");
    let close_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.close", "Close"));
    close_btn.add_css_class("openscreen-seg-btn");
    {
        let d_ref = dialog.clone();
        close_btn.connect_clicked(move |_| {
            d_ref.close();
        });
    }

    footer_row.append(&delete_sel_btn);
    footer_row.append(&f_spacer);
    footer_row.append(&diag_btn);
    footer_row.append(&close_btn);
    outer.append(&footer_row);

    let status_lbl = gtk4::Label::new(None);
    status_lbl.add_css_class("caption");
    status_lbl.add_css_class("openscreen-muted");
    status_lbl.set_wrap(true);
    status_lbl.set_xalign(0.0);
    outer.append(&status_lbl);

    let bundles_state: Rc<RefCell<Vec<ManagedRecordingBundle>>> = Rc::new(RefCell::new(Vec::new()));
    let selected_paths: Rc<RefCell<HashSet<PathBuf>>> = Rc::new(RefCell::new(HashSet::new()));
    let folder_prefix = catalog.t_or("editor.rec.recordingsFolder", "Folder");
    let open_txt = catalog.t_or("common.actions.open", "Open");
    let empty_txt = catalog.t_or("editor.recordingsDialog.empty", "No recordings found yet.");

    let update_selection_summary = {
        let bundles_ref = Rc::clone(&bundles_state);
        let sel_ref = Rc::clone(&selected_paths);
        let st_lbl = stats_lbl.clone();
        let del_b = delete_sel_btn.clone();
        Rc::new(move || {
            let bundles = bundles_ref.borrow();
            let sel = sel_ref.borrow();
            let total_bytes: u64 = bundles.iter().map(|b| b.total_size_bytes).sum();
            let sel_count = bundles
                .iter()
                .filter(|b| sel.contains(&b.primary_path))
                .count();
            let sel_bytes: u64 = bundles
                .iter()
                .filter(|b| sel.contains(&b.primary_path))
                .map(|b| b.total_size_bytes)
                .sum();
            let mut txt = format!(
                "{} {} · {}",
                bundles.len(),
                if fr { "enregistrements" } else { "recordings" },
                format_bytes_human(total_bytes)
            );
            if sel_count > 0 {
                txt.push_str(&format!(
                    " · {sel_count} {} ({})",
                    if fr { "sélectionné(s)" } else { "selected" },
                    format_bytes_human(sel_bytes)
                ));
            }
            st_lbl.set_text(&txt);
            del_b.set_sensitive(sel_count > 0);
            del_b.set_label(&if sel_count > 0 {
                if fr {
                    format!("Supprimer {sel_count} ({})", format_bytes_human(sel_bytes))
                } else {
                    format!("Delete {sel_count} ({})", format_bytes_human(sel_bytes))
                }
            } else if fr {
                "Supprimer la sélection".to_string()
            } else {
                "Delete Selected".to_string()
            });
        })
    };

    let rebuild_slot: RebuildSlot = Rc::new(RefCell::new(None));

    // Shared Delete Confirmation helper (uses GTK4 `AlertDialog::choose`)
    let confirm_trash_bundles = {
        let sel_ref = Rc::clone(&selected_paths);
        let st_l = status_lbl.clone();
        let slot = Rc::clone(&rebuild_slot);
        Rc::new(
            move |parent_widget: &gtk4::Widget, targets: Vec<ManagedRecordingBundle>| {
                if targets.is_empty() {
                    return;
                }
                let count = targets.len();
                let sidecar_count: usize = targets.iter().map(|b| b.sidecars.len()).sum();
                let total_bytes: u64 = targets.iter().map(|b| b.total_size_bytes).sum();
                let msg = if fr {
                    format!(
                        "Déplacer {count} enregistrement(s) ({}) vers la corbeille ?",
                        format_bytes_human(total_bytes)
                    )
                } else {
                    format!(
                        "Move {count} recording(s) ({}) to Trash?",
                        format_bytes_human(total_bytes)
                    )
                };
                let mut users: Vec<_> = targets.iter().flat_map(|b| b.used_by.clone()).collect();
                users.sort();
                users.dedup();
                let mut detail = if sidecar_count > 0 {
                    if fr {
                        format!("Inclut {sidecar_count} fichier(s) associés (webcam / curseur).")
                    } else {
                        format!("Includes {sidecar_count} associated sidecar file(s) (webcam / cursor).")
                    }
                } else if fr {
                    "Les fichiers seront déplacés vers la corbeille système.".to_string()
                } else {
                    "Files will be moved to the system Trash.".to_string()
                };
                if !users.is_empty() {
                    detail.push_str(&format!(
                        "\n{} {}",
                        if fr { "Utilisé par" } else { "Used by" },
                        users.join(", ")
                    ));
                }
                let confirm = gtk4::AlertDialog::builder()
                    .message(&msg)
                    .detail(&detail)
                    .cancel_button(0)
                    .default_button(0)
                    .build();
                confirm.set_buttons(if fr {
                    &["Annuler", "Déplacer vers la corbeille"]
                } else {
                    &["Cancel", "Move to Trash"]
                });
                let owner = parent_widget
                    .root()
                    .and_then(|r| r.downcast::<gtk4::Window>().ok());
                let sel_c = Rc::clone(&sel_ref);
                let st_c = st_l.clone();
                let slot_c = Rc::clone(&slot);
                confirm.choose(
                    owner.as_ref(),
                    gtk4::gio::Cancellable::NONE,
                    move |result| {
                        if !matches!(result, Ok(1)) {
                            return;
                        }
                        let mut moved = 0usize;
                        let mut first_err: Option<String> = None;
                        for b in &targets {
                            let mut trash_paths: Vec<PathBuf> =
                                Vec::with_capacity(b.sidecars.len() + 3);
                            trash_paths.push(b.primary_path.clone());
                            trash_paths.extend(b.sidecars.iter().cloned());
                            for extra in [
                                markers_sidecar_path(&b.primary_path),
                                keystrokes_sidecar_path(&b.primary_path),
                            ] {
                                if extra.exists() && !trash_paths.contains(&extra) {
                                    trash_paths.push(extra);
                                }
                            }
                            match move_to_trash(trash_paths.iter()) {
                                Ok(()) => {
                                    moved += 1;
                                    sel_c.borrow_mut().remove(&b.primary_path);
                                }
                                Err(err) => {
                                    if first_err.is_none() {
                                        first_err = Some(err.to_string());
                                    }
                                }
                            }
                        }
                        if let Some(err) = first_err {
                            st_c.set_text(&format!(
                                "Moved {moved}/{count} to Trash (error: {err})"
                            ));
                        } else {
                            st_c.set_text(&if fr {
                                format!("{moved} enregistrement(s) déplacé(s) vers la corbeille.")
                            } else {
                                format!("Moved {moved} recording(s) to Trash.")
                            });
                        }
                        if let Some(f) = slot_c.borrow().clone() {
                            f();
                        }
                    },
                );
            },
        )
    };

    let rebuild_list: Rc<dyn Fn()> = {
        let dir_fn = Rc::clone(&resolve_dir);
        let projects_root = deps.projects_root.clone();
        let dir_l = dir_lbl.clone();
        let lb = list_box.clone();
        let doc_ref = Rc::clone(&deps.doc);
        let bundles_ref = Rc::clone(&bundles_state);
        let sel_ref = Rc::clone(&selected_paths);
        let upd_sum = Rc::clone(&update_selection_summary);
        let on_open = Rc::clone(&deps.on_open_recording);
        let confirm_del = Rc::clone(&confirm_trash_bundles);
        let dlg_ref = dialog.clone();
        let f_prefix = folder_prefix.clone();
        let o_txt = open_txt.clone();
        let e_txt = empty_txt.clone();

        Rc::new(move || {
            let rec_dir = dir_fn();
            dir_l.set_text(&format!("{f_prefix}: {}", rec_dir.display()));
            let scan = scan_managed_recordings(
                &rec_dir,
                &projects_root,
                &[],
                Some(&doc_ref.borrow()),
            );
            let valid_paths: HashSet<PathBuf> = scan
                .bundles
                .iter()
                .filter(|b| !b.in_open_project)
                .map(|b| b.primary_path.clone())
                .collect();
            sel_ref.borrow_mut().retain(|p| valid_paths.contains(p));
            *bundles_ref.borrow_mut() = scan.bundles.clone();

            while let Some(ch) = lb.first_child() {
                lb.remove(&ch);
            }
            if let Some(ref err_msg) = scan.error {
                let el = gtk4::Label::new(Some(err_msg));
                el.add_css_class("caption");
                el.set_xalign(0.0);
                el.set_wrap(true);
                lb.append(&el);
            }
            if !scan.corrupt_projects.is_empty() {
                let cl = gtk4::Label::new(Some(&format!(
                    "⚠ {} unreadable project file(s) skipped: {}",
                    scan.corrupt_projects.len(),
                    scan.corrupt_projects.join(", ")
                )));
                cl.add_css_class("caption");
                cl.add_css_class("openscreen-muted");
                cl.set_xalign(0.0);
                cl.set_wrap(true);
                lb.append(&cl);
            }
            if scan.bundles.is_empty() {
                let empty = gtk4::Label::new(Some(&e_txt));
                empty.add_css_class("openscreen-muted");
                empty.set_margin_top(20);
                lb.append(&empty);
            } else {
                for bundle in scan.bundles {
                    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                    row.add_css_class("openscreen-card");

                    let chk = gtk4::CheckButton::new();
                    chk.set_active(sel_ref.borrow().contains(&bundle.primary_path));
                    chk.set_sensitive(!bundle.in_open_project);
                    if bundle.in_open_project {
                        chk.set_tooltip_text(Some(if fr {
                            "Utilisé dans le projet ouvert"
                        } else {
                            "Used in the currently open project"
                        }));
                    } else {
                        let p = bundle.primary_path.clone();
                        let s_ref = Rc::clone(&sel_ref);
                        let sum_cb = Rc::clone(&upd_sum);
                        chk.connect_toggled(move |c| {
                            if c.is_active() {
                                s_ref.borrow_mut().insert(p.clone());
                            } else {
                                s_ref.borrow_mut().remove(&p);
                            }
                            sum_cb();
                        });
                    }
                    row.append(&chk);

                    let info = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                    info.set_hexpand(true);
                    let name_l = gtk4::Label::new(Some(&bundle.name));
                    name_l.add_css_class("heading");
                    name_l.set_xalign(0.0);
                    name_l.set_ellipsize(gtk4::pango::EllipsizeMode::End);

                    let mut meta_parts = vec![format_bytes_human(bundle.total_size_bytes)];
                    if !bundle.sidecars.is_empty() {
                        meta_parts.push(format!("+{} sidecar", bundle.sidecars.len()));
                    }
                    if bundle.in_open_project {
                        meta_parts.push(
                            if fr {
                                "Projet ouvert"
                            } else {
                                "In open project"
                            }
                            .to_string(),
                        );
                    } else if !bundle.used_by.is_empty() {
                        meta_parts.push(format!(
                            "{} {}",
                            if fr { "Utilisé par" } else { "Used by" },
                            bundle.used_by.join(", ")
                        ));
                    } else {
                        meta_parts.push(if fr { "Inutilisé" } else { "Unused" }.to_string());
                    }
                    let meta_l = gtk4::Label::new(Some(&meta_parts.join(" · ")));
                    meta_l.add_css_class("caption");
                    meta_l.add_css_class("openscreen-muted");
                    meta_l.set_xalign(0.0);
                    meta_l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    info.append(&name_l);
                    info.append(&meta_l);
                    row.append(&info);

                    let open_b = gtk4::Button::with_label(&o_txt);
                    open_b.add_css_class("openscreen-seg-btn");
                    {
                        let p = bundle.primary_path.clone();
                        let cb = Rc::clone(&on_open);
                        let dlg = dlg_ref.clone();
                        open_b.connect_clicked(move |_| {
                            dlg.close();
                            cb(p.clone());
                        });
                    }
                    row.append(&open_b);

                    let rev_b = gtk4::Button::with_label(if fr { "Afficher" } else { "Reveal" });
                    rev_b.add_css_class("openscreen-seg-btn");
                    {
                        let p = bundle.primary_path.clone();
                        rev_b.connect_clicked(move |_| {
                            let target = p
                                .parent()
                                .filter(|d| !d.as_os_str().is_empty())
                                .unwrap_or(&p);
                            open_path_with_xdg(target);
                        });
                    }
                    row.append(&rev_b);

                    let trash_b = gtk4::Button::from_icon_name("user-trash-symbolic");
                    trash_b.add_css_class("flat");
                    trash_b.set_tooltip_text(Some(if fr {
                        "Supprimer l'enregistrement"
                    } else {
                        "Delete recording"
                    }));
                    trash_b.set_sensitive(!bundle.in_open_project);
                    {
                        let target_bundle = bundle.clone();
                        let conf = Rc::clone(&confirm_del);
                        trash_b.connect_clicked(move |btn| {
                            conf(
                                btn.upcast_ref::<gtk4::Widget>(),
                                vec![target_bundle.clone()],
                            );
                        });
                    }
                    row.append(&trash_b);

                    lb.append(&row);
                }
            }
            apply_interactive_cursors(&lb);
            upd_sum();
        })
    };
    *rebuild_slot.borrow_mut() = Some(Rc::clone(&rebuild_list));
    rebuild_list();

    // Wire Change Folder
    {
        let s_ref = Rc::clone(&deps.settings);
        let cfg_dir = deps.config_dir.clone();
        let rb = Rc::clone(&rebuild_list);
        let st_l = status_lbl.clone();
        let folder_title = catalog.t_or("editor.rec.recordingsFolder", "Recordings folder");
        change_dir_btn.connect_clicked(move |btn| {
            let chooser = gtk4::FileDialog::builder().title(&folder_title).build();
            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            let s_c = Rc::clone(&s_ref);
            let cfg_c = cfg_dir.clone();
            let rb_c = Rc::clone(&rb);
            let st_c = st_l.clone();
            chooser.select_folder(parent.as_ref(), gtk4::gio::Cancellable::NONE, move |res| {
                if let Some(path) = res.ok().and_then(|f| f.path()) {
                    let path_str = path.to_string_lossy().to_string();
                    {
                        let mut s = s_c.borrow_mut();
                        s.recordings_dir = Some(path_str.clone());
                        s.recording_prefs.recordings_dir = Some(path_str.clone());
                        let _ = save_persisted_settings(&cfg_c, &s);
                    }
                    st_c.set_text(&if fr {
                        format!("Dossier des enregistrements : {path_str}")
                    } else {
                        format!("Recordings folder changed to {path_str}")
                    });
                    rb_c();
                }
            });
        });
    }

    // Wire Reset Folder
    {
        let s_ref = Rc::clone(&deps.settings);
        let cfg_dir = deps.config_dir.clone();
        let rb = Rc::clone(&rebuild_list);
        let st_l = status_lbl.clone();
        reset_dir_btn.connect_clicked(move |_| {
            {
                let mut s = s_ref.borrow_mut();
                s.recordings_dir = None;
                s.recording_prefs.recordings_dir = None;
                let _ = save_persisted_settings(&cfg_dir, &s);
            }
            st_l.set_text(if fr {
                "Dossier des enregistrements réinitialisé par défaut."
            } else {
                "Reset recordings folder to default."
            });
            rb();
        });
    }

    // Wire Open Folder
    {
        let dir_fn = Rc::clone(&resolve_dir);
        open_dir_btn.connect_clicked(move |_| {
            let dir = dir_fn();
            let _ = std::fs::create_dir_all(&dir);
            open_path_with_xdg(&dir);
        });
    }

    // Wire Refresh
    {
        let rb = Rc::clone(&rebuild_list);
        let st_l = status_lbl.clone();
        refresh_btn.connect_clicked(move |_| {
            rb();
            st_l.set_text(if fr {
                "Liste des enregistrements actualisée."
            } else {
                "Refreshed recordings folder."
            });
        });
    }

    // Wire Select Unused
    {
        let bundles_ref = Rc::clone(&bundles_state);
        let sel_ref = Rc::clone(&selected_paths);
        let rb = Rc::clone(&rebuild_list);
        sel_unused_btn.connect_clicked(move |_| {
            {
                let mut sel = sel_ref.borrow_mut();
                sel.clear();
                for b in bundles_ref.borrow().iter() {
                    if !b.in_open_project && b.used_by.is_empty() {
                        sel.insert(b.primary_path.clone());
                    }
                }
            }
            rb();
        });
    }

    // Wire Select All (toggle all deletable bundles)
    {
        let bundles_ref = Rc::clone(&bundles_state);
        let sel_ref = Rc::clone(&selected_paths);
        let rb = Rc::clone(&rebuild_list);
        sel_all_btn.connect_clicked(move |_| {
            {
                let deletable: Vec<PathBuf> = bundles_ref
                    .borrow()
                    .iter()
                    .filter(|b| !b.in_open_project)
                    .map(|b| b.primary_path.clone())
                    .collect();
                let mut sel = sel_ref.borrow_mut();
                let all_selected =
                    !deletable.is_empty() && deletable.iter().all(|p| sel.contains(p));
                sel.clear();
                if !all_selected {
                    for p in deletable {
                        sel.insert(p);
                    }
                }
            }
            rb();
        });
    }

    // Wire Delete Selected -> confirmation dialog
    {
        let bundles_ref = Rc::clone(&bundles_state);
        let sel_ref = Rc::clone(&selected_paths);
        let conf = Rc::clone(&confirm_trash_bundles);
        delete_sel_btn.connect_clicked(move |btn| {
            let sel = sel_ref.borrow();
            let targets: Vec<ManagedRecordingBundle> = bundles_ref
                .borrow()
                .iter()
                .filter(|b| !b.in_open_project && sel.contains(&b.primary_path))
                .cloned()
                .collect();
            drop(sel);
            conf(btn.upcast_ref::<gtk4::Widget>(), targets);
        });
    }

    // Wire Save Diagnostics
    {
        let cfg_dir = deps.config_dir;
        let st_ref = status_lbl;
        let snap = deps.diag_snapshot;
        diag_btn.connect_clicked(move |_| {
            let bytes = build_diagnostics_zip_from_snapshot(&snap);
            let out_path = cfg_dir.join("openscreen-linux-diagnostics.zip");
            let _ = std::fs::create_dir_all(&cfg_dir);
            match std::fs::write(&out_path, &bytes) {
                Ok(()) => st_ref.set_text(&format!(
                    "Saved diagnostics ZIP ({} bytes) → {}",
                    bytes.len(),
                    out_path.display()
                )),
                Err(e) => st_ref.set_text(&format!("Diagnostics save error: {e}")),
            }
        });
    }

    apply_interactive_cursors(&outer);
    toolbar_view.set_content(Some(&outer));
    dialog.set_child(Some(&toolbar_view));
    dialog
}

/// Convert a GDK keyval into `openscreen_app::shortcuts_store::KeyCode`.
pub fn gdk_key_to_keycode(keyval: gdk::Key) -> Option<KeyCode> {
    if keyval == gdk::Key::space {
        return Some(KeyCode::Space);
    }
    if keyval == gdk::Key::Left {
        return Some(KeyCode::Left);
    }
    if keyval == gdk::Key::Right {
        return Some(KeyCode::Right);
    }
    if keyval == gdk::Key::Up {
        return Some(KeyCode::Up);
    }
    if keyval == gdk::Key::Down {
        return Some(KeyCode::Down);
    }
    if keyval == gdk::Key::BackSpace {
        return Some(KeyCode::Backspace);
    }
    if keyval == gdk::Key::Delete {
        return Some(KeyCode::Delete);
    }
    if keyval == gdk::Key::Return || keyval == gdk::Key::KP_Enter {
        return Some(KeyCode::Enter);
    }
    if keyval == gdk::Key::Escape {
        return Some(KeyCode::Escape);
    }
    if keyval == gdk::Key::F1 {
        return Some(KeyCode::Function(1));
    }
    if keyval == gdk::Key::F2 {
        return Some(KeyCode::Function(2));
    }
    if keyval == gdk::Key::F3 {
        return Some(KeyCode::Function(3));
    }
    if keyval == gdk::Key::F4 {
        return Some(KeyCode::Function(4));
    }
    if keyval == gdk::Key::F5 {
        return Some(KeyCode::Function(5));
    }
    if keyval == gdk::Key::F6 {
        return Some(KeyCode::Function(6));
    }
    if keyval == gdk::Key::F7 {
        return Some(KeyCode::Function(7));
    }
    if keyval == gdk::Key::F8 {
        return Some(KeyCode::Function(8));
    }
    if keyval == gdk::Key::F9 {
        return Some(KeyCode::Function(9));
    }
    if keyval == gdk::Key::F10 {
        return Some(KeyCode::Function(10));
    }
    if keyval == gdk::Key::F11 {
        return Some(KeyCode::Function(11));
    }
    if keyval == gdk::Key::F12 {
        return Some(KeyCode::Function(12));
    }
    if let Some(ch) = keyval.to_unicode().filter(|c| c.is_ascii_alphanumeric()) {
        return Some(KeyCode::Char(ch.to_ascii_uppercase()));
    }
    None
}

/// Build the explicit opt-in Libadwaita confirmation dialog shown before first-time local
/// transcription downloads the ~266 MB Whisper Small + Silero VAD models (#1733).
pub fn build_whisper_download_opt_in_dialog(
    catalog: &LocaleCatalog,
    allow_disable_auto: bool,
) -> adw::AlertDialog {
    let heading = catalog.t("dialogs.sttDownload.title");
    let body = catalog.t("dialogs.sttDownload.body");
    let confirm = catalog.t("dialogs.sttDownload.confirm");
    let dlg = adw::AlertDialog::new(Some(&heading), Some(&body));
    if allow_disable_auto {
        let not_now = catalog.t("dialogs.sttDownload.notNow");
        let disable_auto = catalog.t("dialogs.sttDownload.disableAuto");
        dlg.add_responses(&[
            ("cancel", &not_now),
            ("disable", &disable_auto),
            ("download", &confirm),
        ]);
    } else {
        let cancel = catalog.t("common.actions.cancel");
        dlg.add_responses(&[("cancel", &cancel), ("download", &confirm)]);
    }
    dlg.set_response_appearance("download", adw::ResponseAppearance::Suggested);
    dlg.set_default_response(Some("download"));
    dlg.set_close_response("cancel");
    dlg
}

#[cfg(test)]
mod tests {
    use super::{
        compute_ratio_crop, delete_whisper_catalog_model, find_installed_whisper_model,
        load_custom_vocabulary, render_progress_pct, save_custom_vocabulary, LINUX_WHISPER_MODELS,
    };
    use openscreen_app::settings_store::default_stt_models_dir;
    use openscreen_core::document::create_empty_document;
    use openscreen_core::store::next_unique_id;

    #[test]
    fn export_progress_starts_at_zero_and_waits_for_success_before_100() {
        let mut pct = 0;
        for (frame, expected) in [
            (0, 0),
            (2, 1),
            (90, 50),
            (89, 50),
            (179, 99),
            (180, 99),
            (181, 99),
        ] {
            pct = render_progress_pct(pct, frame, 180);
            assert_eq!(pct, expected, "frame {frame}");
        }
    }

    #[test]
    fn ratio_crop_preserves_target_aspect_inside_source_frame() {
        let r_1_1 = compute_ratio_crop(1920.0, 1080.0, 1.0);
        let eff = (r_1_1.width * 1920.0) / (r_1_1.height * 1080.0);
        assert!((eff - 1.0).abs() < 1e-3);
        assert!((r_1_1.x + r_1_1.width * 0.5 - 0.5).abs() < 1e-6);

        let r_9_16 = compute_ratio_crop(1920.0, 1080.0, 9.0 / 16.0);
        let eff_v = (r_9_16.width * 1920.0) / (r_9_16.height * 1080.0);
        assert!((eff_v - 9.0 / 16.0).abs() < 1e-3);
    }

    #[test]
    fn whisper_catalog_covers_all_five_models_detects_install_and_deletes() {
        assert_eq!(LINUX_WHISPER_MODELS.len(), 5);
        let ids: Vec<&str> = LINUX_WHISPER_MODELS.iter().map(|m| m.id).collect();
        assert_eq!(
            ids,
            vec!["tiny", "base", "small", "medium", "large-v3-turbo"]
        );

        let cfg = std::env::temp_dir().join(format!("os_stt_cat_{}", next_unique_id("w")));
        let ggml_dir = default_stt_models_dir(&cfg).join("whisper-ggml");
        std::fs::create_dir_all(&ggml_dir).unwrap();

        let turbo = &LINUX_WHISPER_MODELS[4];
        assert!(find_installed_whisper_model(&cfg, turbo).is_none());
        let file = ggml_dir.join(turbo.target_filename);
        std::fs::write(&file, vec![42u8; 4096]).unwrap();

        let (found_path, bytes) = find_installed_whisper_model(&cfg, turbo).unwrap();
        assert_eq!(found_path, file);
        assert_eq!(bytes, 4096);

        let freed = delete_whisper_catalog_model(&cfg, turbo).unwrap();
        assert_eq!(freed, 4096);
        assert!(find_installed_whisper_model(&cfg, turbo).is_none());

        let _ = std::fs::remove_dir_all(&cfg);
    }

    #[test]
    fn custom_vocabulary_round_trips_to_document_and_disk() {
        let cfg = std::env::temp_dir().join(format!("os_vocab_{}", next_unique_id("v")));
        let mut doc = create_empty_document("v1", "Vocab Test", "2026-01-01T00:00:00Z");
        save_custom_vocabulary(&mut doc, &cfg, "OpenScreen, PipeWire, Wayland");
        assert_eq!(
            doc.project.vocabulary.as_deref(),
            Some("OpenScreen, PipeWire, Wayland")
        );
        assert_eq!(
            load_custom_vocabulary(&doc, &cfg),
            "OpenScreen, PipeWire, Wayland"
        );
        let fresh_doc = create_empty_document("v2", "Fresh", "2026-01-01T00:00:00Z");
        assert_eq!(
            load_custom_vocabulary(&fresh_doc, &cfg),
            "OpenScreen, PipeWire, Wayland"
        );
        save_custom_vocabulary(&mut doc, &cfg, "   ");
        assert_eq!(doc.project.vocabulary, None);
        assert_eq!(load_custom_vocabulary(&doc, &cfg), "");
        let _ = std::fs::remove_dir_all(&cfg);
    }

    #[test]
    fn the_nearest_trim_edge_is_grabbed_and_the_middle_still_scrubs() {
        use super::{trim_grip_at, TrimGrip};
        assert_eq!(trim_grip_at(5.0, 0.0, 200.0), Some(TrimGrip::Start));
        assert_eq!(trim_grip_at(195.0, 0.0, 200.0), Some(TrimGrip::End));
        assert_eq!(trim_grip_at(100.0, 0.0, 200.0), None);
        assert_eq!(trim_grip_at(107.0, 100.0, 110.0), Some(TrimGrip::End));
    }

    #[test]
    fn export_recap_hms_and_first_export_star_prompt_lifecycle() {
        use super::{
            dismiss_star_prompt, format_export_recap, format_hms,
            record_successful_export_and_check_star_prompt,
        };
        assert_eq!(format_hms(0.0), "00:00:00");
        assert_eq!(format_hms(12.4), "00:00:12");
        assert_eq!(format_hms(3661.0), "01:01:01");
        assert_eq!(format_hms(f64::NAN), "00:00:00");
        assert_eq!(
            format_export_recap(12.0, 3.0, "of video exported in"),
            "00:00:12 of video exported in 00:00:03"
        );

        let cfg = std::env::temp_dir().join(format!("os_star_{}", next_unique_id("s")));
        // First successful export triggers the prompt exactly once.
        assert!(record_successful_export_and_check_star_prompt(&cfg));
        // Second successful export does NOT re-trigger even without explicit dismissal.
        assert!(!record_successful_export_and_check_star_prompt(&cfg));
        // Explicit dismissal stays persisted.
        let cfg2 = std::env::temp_dir().join(format!("os_star_d_{}", next_unique_id("s")));
        dismiss_star_prompt(&cfg2);
        assert!(!record_successful_export_and_check_star_prompt(&cfg2));
        let _ = std::fs::remove_dir_all(&cfg);
        let _ = std::fs::remove_dir_all(&cfg2);
    }

    #[test]
    fn acp_harness_settings_config_and_fal_key_sharing_roundtrip() {
        use super::{has_fal_api_key, tts_secret_account};
        use openscreen_app::acp_runtime::{
            detect_harnesses_for_app, load_acp_config, save_acp_config, AcpHarnessConfig,
        };
        use openscreen_core::secrets::{InMemorySecretStore, SecretStore, SecretString};

        let cfg_dir = std::env::temp_dir().join(format!("os_linux_acp_dlg_{}", next_unique_id("a")));
        let vault = InMemorySecretStore::new();
        assert_eq!(load_acp_config(&cfg_dir).harness_id, None);

        vault
            .set_secret(&tts_secret_account("fal"), &SecretString::new("fal-linux-key-1234"))
            .unwrap();
        assert!(has_fal_api_key(&vault));

        let acp_cfg = AcpHarnessConfig {
            harness_id: Some("opencode".into()),
            use_fal_with_opencode: true,
            allow_openscreen_edits: true,
            ..Default::default()
        };
        save_acp_config(&cfg_dir, &acp_cfg).unwrap();
        let reloaded = load_acp_config(&cfg_dir);
        assert_eq!(reloaded.harness_id.as_deref(), Some("opencode"));
        assert!(reloaded.use_fal_with_opencode);
        assert!(reloaded.allow_openscreen_edits);

        let snap = detect_harnesses_for_app(&cfg_dir, has_fal_api_key(&vault));
        assert!(snap.has_fal_key);
        assert!(snap.harnesses.iter().any(|h| h.id == "opencode"));
        assert!(snap.harnesses.iter().any(|h| h.id == "claude-code"));
        assert!(snap.harnesses.iter().any(|h| h.id == "custom"));

        let _ = std::fs::remove_dir_all(&cfg_dir);
    }

    #[test]
    fn import_google_oauth_json_and_unlink_purge_vault_atomically() {
        use super::{
            import_google_oauth_client_json_file,
            unlink_and_revoke_google_account_with_endpoints_async,
        };
        use openscreen_app::sharing::{
            is_provider_connected, resolve_google_oauth_client, save_provider_tokens,
            GoogleOAuthTokens, ShareEndpoints, ShareProvider, GOOGLE_DRIVE_SCOPE,
        };
        use openscreen_core::secrets::InMemorySecretStore;
        use std::collections::BTreeSet;
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let dir = std::env::temp_dir().join(format!("os_linux_share_{}", next_unique_id("sh")));
        let cfg_dir = dir.join("config");
        std::fs::create_dir_all(&dir).unwrap();

        let bad_json = dir.join("bad.json");
        std::fs::write(&bad_json, r#"{"not_oauth": true}"#).unwrap();
        assert!(import_google_oauth_client_json_file(&cfg_dir, &bad_json).is_err());

        let good_json = dir.join("client.json");
        std::fs::write(
            &good_json,
            r#"{"installed":{"client_id":"12345.apps.googleusercontent.com","client_secret":"sec-xyz"}}"#,
        )
        .unwrap();
        let parsed = import_google_oauth_client_json_file(&cfg_dir, &good_json).unwrap();
        assert_eq!(parsed.client_id, "12345.apps.googleusercontent.com");
        assert_eq!(parsed.client_secret.as_deref(), Some("sec-xyz"));
        assert!(resolve_google_oauth_client(&cfg_dir).is_some());

        let vault = InMemorySecretStore::new();
        let mut scopes = BTreeSet::new();
        scopes.insert(GOOGLE_DRIVE_SCOPE.to_string());
        save_provider_tokens(
            &vault,
            ShareProvider::GoogleDrive,
            &GoogleOAuthTokens {
                access_token: "acc-drive".to_string(),
                refresh_token: Some("ref-drive".to_string()),
                expires_at_epoch_sec: 4_000_000_000,
                scopes,
            },
        )
        .unwrap();
        assert!(is_provider_connected(&vault, ShareProvider::GoogleDrive));

        // Local loopback mock server verifies remote `POST /revoke` fires off the main thread
        // without touching the public network.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let mut req = Vec::new();
            let mut chunk = [0u8; 2048];
            let header_end = loop {
                match stream.read(&mut chunk) {
                    Ok(0) => break req.len(),
                    Ok(n) => {
                        req.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    }
                    Err(_) => break req.len(),
                }
            };
            let head = String::from_utf8_lossy(&req[..header_end]).into_owned();
            let content_len: usize = head
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        v.trim().parse().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            while req.len() < header_end.saturating_add(content_len) {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => req.extend_from_slice(&chunk[..n]),
                }
            }
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            String::from_utf8_lossy(&req).into_owned()
        });
        let endpoints =
            ShareEndpoints::from_loopback_base_url(&format!("http://127.0.0.1:{port}")).unwrap();

        // Unlink purges local vault synchronously BEFORE the background revoke thread completes.
        let (disconnect_res, handle) =
            unlink_and_revoke_google_account_with_endpoints_async(&vault, endpoints);
        disconnect_res.unwrap();
        assert!(!is_provider_connected(&vault, ShareProvider::GoogleDrive));
        let _ = handle.join();
        let req_raw = server.join().unwrap();
        assert!(
            req_raw.starts_with("POST /revoke ") && req_raw.contains("token=ref-drive"),
            "Expected background POST /revoke with refresh token, got: {req_raw}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
