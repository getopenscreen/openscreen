//! Pure C-ABI facade (`openscreen_app.h`) exposing `openscreen-app` services to
//! macOS SwiftUI (`COpenScreenApp`) and other native shells.
//!
//! Ownership rules match `openscreen_core::ffi_abi`:
//! - Input string slices (`ptr`, `len`) are borrowed only for the duration of the call.
//! - Returned `OsOwnedStr` / `OsOwnedBytes` values MUST be freed via `os_str_free` /
//!   `os_bytes_free` (from `openscreen_core`).
//! - Opaque handles (`OsMcpRuntime*`) MUST be freed with `os_app_mcp_destroy`.

use std::ffi::c_char;
use std::path::{Path, PathBuf};
use std::slice;

use openscreen_core::ffi_abi::{OsDocument, OsOwnedBytes, OsOwnedStr, OsStatus, OsStatusCode};
use openscreen_core::scene::SceneDescription;
use openscreen_core::secrets::McpSettings;

use crate::auto_zoom::plan_auto_zooms_from_cursor_str;
use crate::chat_store::{curated_models_for_provider, ChatSessionStore};
use crate::lucide_data::{icon_by_name, icon_shapes};
use crate::mcp_runtime::McpRuntimeController;
use crate::presets_store::{StylePresetAppearance, StylePresetStore};
use crate::recordings_store::{
    build_diagnostics_zip_from_snapshot, default_recordings_dir, delete_project_chat_file,
    low_recording_space_mib, scan_managed_recordings, scan_open_projects, scan_recordings_dir,
    DiagnosticsSnapshot,
};
use crate::scene_assets::resolve_scene_assets_in_place;
use crate::settings_store::{
    default_app_config_dir, load_persisted_settings, probe_stt_runtime,
    resolve_bundled_asset_path, resolve_cursor_sprite_entries, save_persisted_settings,
    PersistedNativeSettings, ResolvedCursorSprite, CURSOR_THEME_IDS,
};
use crate::shortcuts_store::{ShortcutActionId, ShortcutBinding, ShortcutMap};
use crate::style_types::STUDIO_PRESETS;
use crate::theme::{
    design_profile_for, parse_design_platform, resolve_locale_bundle, AccessibilityPrefs,
    ThemeMode, ThemeTokens, SUPPORTED_LOCALES,
};
use crate::transcript_ops::{
    build_transcript_words, cut_fillers, cut_silences, revert_word_text, set_word_text,
    toggle_trim_span,
};

static APP_VERSION_CSTR: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();

unsafe fn slice_to_utf8<'a>(ptr: *const c_char, len: usize) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    let bytes = unsafe { slice::from_raw_parts(ptr as *const u8, len) };
    std::str::from_utf8(bytes).ok()
}

unsafe fn optional_utf8<'a>(ptr: *const c_char, len: usize) -> Option<&'a str> {
    if ptr.is_null() || len == 0 {
        return None;
    }
    unsafe { slice_to_utf8(ptr, len) }.filter(|s| !s.is_empty())
}

fn write_json_out<T: serde::Serialize>(val: &T, out_json: *mut OsOwnedStr) -> OsStatus {
    match serde_json::to_string(val) {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Return static NUL-terminated version string for `openscreen-app`.
#[no_mangle]
pub extern "C" fn os_app_version() -> *const c_char {
    APP_VERSION_CSTR.as_ptr() as *const c_char
}

/// Return the default OS configuration directory for OpenScreen.
///
/// # Safety
/// `out_path` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_app_default_config_dir(out_path: *mut OsOwnedStr) -> OsStatus {
    if out_path.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_path");
    }
    let dir = default_app_config_dir();
    unsafe { *out_path = OsOwnedStr::from_string(dir.to_string_lossy().into_owned()) };
    OsStatus::ok()
}

/// Return the default OS recordings directory (`~/Movies/OpenScreen` on macOS,
/// `Videos/OpenScreen` on Windows/Linux).
///
/// # Safety
/// `config_dir_ptr` may be null if `config_dir_len == 0`; `out_path` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_default_recordings_dir(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    out_path: *mut OsOwnedStr,
) -> OsStatus {
    if out_path.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_path");
    }
    let cfg = unsafe { optional_utf8(config_dir_ptr, config_dir_len) }
        .map(PathBuf::from)
        .unwrap_or_else(default_app_config_dir);
    let rec = default_recordings_dir(&cfg);
    unsafe { *out_path = OsOwnedStr::from_string(rec.to_string_lossy().into_owned()) };
    OsStatus::ok()
}

/// Return `v4.css` Dark or Light [`ThemeTokens`] JSON.
///
/// # Safety
/// `out_json` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_app_theme_tokens_json(
    dark_mode: bool,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let mode = if dark_mode {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    write_json_out(&ThemeTokens::for_mode(mode), out_json)
}

/// Return the native OS [`crate::theme::DesignProfile`] JSON for `platform` (`"macos"`,
/// `"windows"`, or `"linux"`), dark/light mode, and OS accessibility flags
/// (`reduce_transparency`, `high_contrast`).
///
/// # Safety
/// `platform_ptr` must be valid for `platform_len` UTF-8 bytes; `out_json` must be a valid
/// non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_app_design_profile_json(
    platform_ptr: *const c_char,
    platform_len: usize,
    dark_mode: bool,
    reduce_transparency: bool,
    high_contrast: bool,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(platform_raw) = (unsafe { optional_utf8(platform_ptr, platform_len) }) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "missing or invalid platform",
        );
    };
    let Some(platform) = parse_design_platform(platform_raw) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            format!("unknown platform: {platform_raw}"),
        );
    };
    let profile = design_profile_for(
        platform,
        dark_mode,
        AccessibilityPrefs {
            reduce_transparency,
            high_contrast,
        },
    );
    write_json_out(&profile, out_json)
}

/// Return the JSON array of 18 supported locale codes.
///
/// # Safety
/// `out_json` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_app_supported_locales_json(out_json: *mut OsOwnedStr) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    write_json_out(&SUPPORTED_LOCALES, out_json)
}

/// Load a [`LocaleBundle`] with English fallback and return it as JSON.
///
/// # Safety
/// `locales_dir_ptr` may be null/0 for auto-discovery; `locale_ptr` and `out_json` must be valid.
#[no_mangle]
pub unsafe extern "C" fn os_app_locale_bundle_json(
    locales_dir_ptr: *const c_char,
    locales_dir_len: usize,
    locale_ptr: *const c_char,
    locale_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let locale = unsafe { optional_utf8(locale_ptr, locale_len) }.unwrap_or("en");
    let dir = unsafe { optional_utf8(locales_dir_ptr, locales_dir_len) }.map(Path::new);
    let bundle = resolve_locale_bundle(dir, locale);
    write_json_out(&bundle, out_json)
}

/// Return the canonical Lucide 24x24 [`SvgShape`] array JSON for a kebab-case icon name.
///
/// # Safety
/// `icon_name_ptr` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_lucide_icon_shapes_json(
    icon_name_ptr: *const c_char,
    icon_name_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(name) = (unsafe { optional_utf8(icon_name_ptr, icon_name_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "missing icon name");
    };
    let Some(icon) = icon_by_name(name) else {
        return OsStatus::err(OsStatusCode::NotFound, format!("unknown icon: {name}"));
    };
    write_json_out(&icon_shapes(icon), out_json)
}

/// Return built-in curated [`STUDIO_PRESETS`] JSON.
///
/// # Safety
/// `out_json` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_app_studio_presets_json(out_json: *mut OsOwnedStr) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    write_json_out(&STUDIO_PRESETS, out_json)
}

// ── Style Presets CRUD ──────────────────────────────────────────────────────────────────

/// List all built-in and user style presets from `config_dir` as JSON.
///
/// # Safety
/// `config_dir_ptr` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_presets_list_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(dir) = (unsafe { optional_utf8(config_dir_ptr, config_dir_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid config_dir");
    };
    let store = StylePresetStore::new(dir);
    write_json_out(&store.list(), out_json)
}

/// Create a user style preset in `config_dir` and return the created entry JSON.
///
/// # Safety
/// All pointers must be valid UTF-8 / non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_presets_create_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    name_ptr: *const c_char,
    name_len: usize,
    appearance_json_ptr: *const c_char,
    appearance_json_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let (Some(dir), Some(name), Some(app_raw)) = (
        unsafe { optional_utf8(config_dir_ptr, config_dir_len) },
        unsafe { optional_utf8(name_ptr, name_len) },
        unsafe { optional_utf8(appearance_json_ptr, appearance_json_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_presets_create_json");
    };
    let appearance: StylePresetAppearance = match serde_json::from_str(app_raw) {
        Ok(a) => a,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid appearance JSON: {err}"))
        }
    };
    let store = StylePresetStore::new(dir);
    match store.create(name, appearance) {
        Ok(entry) => write_json_out(&entry, out_json),
        Err(err) => OsStatus::err(OsStatusCode::ValidationError, format!("{err:#}")),
    }
}

/// Rename an existing user style preset and return the updated entry JSON.
///
/// # Safety
/// All pointers must be valid UTF-8 / non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_presets_rename_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    id_ptr: *const c_char,
    id_len: usize,
    new_name_ptr: *const c_char,
    new_name_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let (Some(dir), Some(id), Some(new_name)) = (
        unsafe { optional_utf8(config_dir_ptr, config_dir_len) },
        unsafe { optional_utf8(id_ptr, id_len) },
        unsafe { optional_utf8(new_name_ptr, new_name_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_presets_rename_json");
    };
    let store = StylePresetStore::new(dir);
    match store.rename(id, new_name) {
        Ok(entry) => write_json_out(&entry, out_json),
        Err(err) => OsStatus::err(OsStatusCode::ValidationError, format!("{err:#}")),
    }
}

/// Update an existing user style preset's appearance and return the updated entry JSON.
///
/// # Safety
/// All pointers must be valid UTF-8 / non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_presets_update_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    id_ptr: *const c_char,
    id_len: usize,
    appearance_json_ptr: *const c_char,
    appearance_json_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let (Some(dir), Some(id), Some(app_raw)) = (
        unsafe { optional_utf8(config_dir_ptr, config_dir_len) },
        unsafe { optional_utf8(id_ptr, id_len) },
        unsafe { optional_utf8(appearance_json_ptr, appearance_json_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_presets_update_json");
    };
    let appearance: StylePresetAppearance = match serde_json::from_str(app_raw) {
        Ok(a) => a,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid appearance JSON: {err}"))
        }
    };
    let store = StylePresetStore::new(dir);
    match store.update(id, appearance) {
        Ok(entry) => write_json_out(&entry, out_json),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Delete a user style preset by id.
///
/// # Safety
/// `config_dir_ptr` and `id_ptr` must be valid UTF-8 slices.
#[no_mangle]
pub unsafe extern "C" fn os_app_presets_delete(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    id_ptr: *const c_char,
    id_len: usize,
) -> OsStatus {
    let (Some(dir), Some(id)) = (
        unsafe { optional_utf8(config_dir_ptr, config_dir_len) },
        unsafe { optional_utf8(id_ptr, id_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_presets_delete");
    };
    let store = StylePresetStore::new(dir);
    match store.delete(id) {
        Ok(()) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Mark a preset id as default for new recordings (pass null/0 id to clear).
///
/// # Safety
/// `config_dir_ptr` must be valid UTF-8; `id_ptr` may be null if `id_len == 0`.
#[no_mangle]
pub unsafe extern "C" fn os_app_presets_set_default(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    id_ptr: *const c_char,
    id_len: usize,
) -> OsStatus {
    let Some(dir) = (unsafe { optional_utf8(config_dir_ptr, config_dir_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid config_dir");
    };
    let id = unsafe { optional_utf8(id_ptr, id_len) };
    let store = StylePresetStore::new(dir);
    match store.set_default_for_new(id) {
        Ok(()) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

// ── Shortcuts ───────────────────────────────────────────────────────────────────────────

/// Load keyboard shortcuts from `config_dir` (running migrations automatically) as JSON.
///
/// # Safety
/// `config_dir_ptr` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_shortcuts_load_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(dir) = (unsafe { optional_utf8(config_dir_ptr, config_dir_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid config_dir");
    };
    let map = ShortcutMap::load(Path::new(dir));
    write_json_out(&map, out_json)
}

/// Save a [`ShortcutMap`] JSON payload to `config_dir`.
///
/// # Safety
/// `config_dir_ptr` and `shortcuts_json_ptr` must be valid UTF-8 slices.
#[no_mangle]
pub unsafe extern "C" fn os_app_shortcuts_save_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    shortcuts_json_ptr: *const c_char,
    shortcuts_json_len: usize,
) -> OsStatus {
    let (Some(dir), Some(raw)) = (
        unsafe { optional_utf8(config_dir_ptr, config_dir_len) },
        unsafe { optional_utf8(shortcuts_json_ptr, shortcuts_json_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_shortcuts_save_json");
    };
    let map: ShortcutMap = match serde_json::from_str(raw) {
        Ok(m) => m,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid shortcuts JSON: {err}"))
        }
    };
    match map.save(Path::new(dir)) {
        Ok(()) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Rebind one [`ShortcutActionId`] (JSON string, e.g. `"addZoom"`) to a [`ShortcutBinding`] JSON,
/// persist to `config_dir`, and return the updated [`ShortcutMap`] JSON.
///
/// # Safety
/// All pointers must be valid UTF-8 / non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_shortcuts_rebind_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    action_json_ptr: *const c_char,
    action_json_len: usize,
    binding_json_ptr: *const c_char,
    binding_json_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let (Some(dir), Some(action_raw), Some(binding_raw)) = (
        unsafe { optional_utf8(config_dir_ptr, config_dir_len) },
        unsafe { optional_utf8(action_json_ptr, action_json_len) },
        unsafe { optional_utf8(binding_json_ptr, binding_json_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_shortcuts_rebind_json");
    };
    let action: ShortcutActionId = match serde_json::from_str(action_raw) {
        Ok(a) => a,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid action JSON: {err}"))
        }
    };
    let binding: ShortcutBinding = match serde_json::from_str(binding_raw) {
        Ok(b) => b,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid binding JSON: {err}"))
        }
    };
    let mut map = ShortcutMap::load(Path::new(dir));
    map.rebind(action, binding);
    if let Err(err) = map.save(Path::new(dir)) {
        return OsStatus::err(OsStatusCode::IoError, format!("{err:#}"));
    }
    write_json_out(&map, out_json)
}

/// Reset shortcuts in `config_dir` back to canonical defaults and return the JSON.
///
/// # Safety
/// `config_dir_ptr` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_shortcuts_reset_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(dir) = (unsafe { optional_utf8(config_dir_ptr, config_dir_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid config_dir");
    };
    let map = ShortcutMap::default_bindings();
    if let Err(err) = map.save(Path::new(dir)) {
        return OsStatus::err(OsStatusCode::IoError, format!("{err:#}"));
    }
    write_json_out(&map, out_json)
}

// ── Persisted Settings & Probes ─────────────────────────────────────────────────────────

/// Load [`PersistedNativeSettings`] JSON from `config_dir`.
///
/// # Safety
/// `config_dir_ptr` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_settings_load_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(dir) = (unsafe { optional_utf8(config_dir_ptr, config_dir_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid config_dir");
    };
    let settings = load_persisted_settings(Path::new(dir));
    write_json_out(&settings, out_json)
}

/// Save [`PersistedNativeSettings`] JSON to `config_dir`.
///
/// # Safety
/// `config_dir_ptr` and `settings_json_ptr` must be valid UTF-8 slices.
#[no_mangle]
pub unsafe extern "C" fn os_app_settings_save_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    settings_json_ptr: *const c_char,
    settings_json_len: usize,
) -> OsStatus {
    let (Some(dir), Some(raw)) = (
        unsafe { optional_utf8(config_dir_ptr, config_dir_len) },
        unsafe { optional_utf8(settings_json_ptr, settings_json_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_settings_save_json");
    };
    let settings: PersistedNativeSettings = match serde_json::from_str(raw) {
        Ok(s) => s,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid settings JSON: {err}"))
        }
    };
    match save_persisted_settings(Path::new(dir), &settings) {
        Ok(()) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Probe local Whisper STT runtime availability under `models_dir`, returning JSON.
///
/// # Safety
/// `models_dir_ptr` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_probe_stt_json(
    models_dir_ptr: *const c_char,
    models_dir_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(dir) = (unsafe { optional_utf8(models_dir_ptr, models_dir_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid models_dir");
    };
    write_json_out(&probe_stt_runtime(Path::new(dir)), out_json)
}

/// Return curated model names for an LLM provider id as a JSON array.
///
/// # Safety
/// `provider_ptr` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_curated_models_json(
    provider_ptr: *const c_char,
    provider_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let provider = unsafe { optional_utf8(provider_ptr, provider_len) }.unwrap_or("google");
    write_json_out(&curated_models_for_provider(provider), out_json)
}

// ── Chat Sessions & Compaction ──────────────────────────────────────────────────────────

/// Load the [`ChatSessionStore`] JSON of one project from `config_dir`.
///
/// # Safety
/// `config_dir_ptr` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_chat_load_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    project_id_ptr: *const c_char,
    project_id_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let (Some(dir), Some(project_id)) = (
        unsafe { optional_utf8(config_dir_ptr, config_dir_len) },
        unsafe { optional_utf8(project_id_ptr, project_id_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_chat_load_json");
    };
    let store = ChatSessionStore::load(Path::new(dir), project_id);
    write_json_out(&store, out_json)
}

/// Save a [`ChatSessionStore`] JSON payload to `config_dir`.
///
/// # Safety
/// `config_dir_ptr` and `store_json_ptr` must be valid UTF-8 slices.
#[no_mangle]
pub unsafe extern "C" fn os_app_chat_save_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    project_id_ptr: *const c_char,
    project_id_len: usize,
    store_json_ptr: *const c_char,
    store_json_len: usize,
) -> OsStatus {
    let (Some(dir), Some(project_id), Some(raw)) = (
        unsafe { optional_utf8(config_dir_ptr, config_dir_len) },
        unsafe { optional_utf8(project_id_ptr, project_id_len) },
        unsafe { optional_utf8(store_json_ptr, store_json_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_chat_save_json");
    };
    let store: ChatSessionStore = match serde_json::from_str(raw) {
        Ok(s) => s,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid chat store JSON: {err}"))
        }
    };
    match store.with_project(project_id).save(Path::new(dir)) {
        Ok(()) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Compact the active session inside a [`ChatSessionStore`] JSON payload, returning
/// `{ reduced, beforeTokens, afterTokens, store }`.
///
/// # Safety
/// `store_json_ptr` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_chat_compact_json(
    store_json_ptr: *const c_char,
    store_json_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(raw) = (unsafe { optional_utf8(store_json_ptr, store_json_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid store_json");
    };
    let mut store: ChatSessionStore = match serde_json::from_str(raw) {
        Ok(s) => s,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid chat store JSON: {err}"))
        }
    };
    let (reduced, before_tokens, after_tokens) = store.compact_active_session();
    let payload = serde_json::json!({
        "reduced": reduced,
        "beforeTokens": before_tokens,
        "afterTokens": after_tokens,
        "store": store,
    });
    write_json_out(&payload, out_json)
}

// ── Timeline Clipboard ──────────────────────────────────────────────────────────────────

/// Copy one timeline item. Paste it back with the `pasteRegion` document command.
///
/// # Safety
/// `doc`, `id_ptr` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_copy_region_json(
    doc: *const OsDocument,
    id_ptr: *const c_char,
    id_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer in os_app_copy_region_json");
    }
    let id = unsafe { optional_utf8(id_ptr, id_len) }.unwrap_or_default();
    match openscreen_core::region_clipboard::copy(unsafe { &*doc }.doc(), id) {
        Some((region, _)) => write_json_out(&region, out_json),
        None => OsStatus::err(OsStatusCode::NotFound, "timeline item not found"),
    }
}

// ── Transcript Operations ───────────────────────────────────────────────────────────────

/// Build the continuous transcript word list for `doc` (`lane` = `"recording"` or `"voiceover"`).
///
/// # Safety
/// `doc` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_transcript_words_json(
    doc: *const OsDocument,
    lane_ptr: *const c_char,
    lane_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer in os_app_transcript_words_json");
    }
    let lane = unsafe { optional_utf8(lane_ptr, lane_len) }.unwrap_or("recording");
    let words = build_transcript_words(unsafe { &*doc }.doc(), lane);
    write_json_out(&words, out_json)
}

/// Edit a single transcript word's text inline in `doc`.
///
/// # Safety
/// `doc` and all UTF-8 slices must be valid.
#[no_mangle]
pub unsafe extern "C" fn os_app_transcript_set_word(
    doc: *mut OsDocument,
    asset_id_ptr: *const c_char,
    asset_id_len: usize,
    word_id_ptr: *const c_char,
    word_id_len: usize,
    text_ptr: *const c_char,
    text_len: usize,
) -> OsStatus {
    if doc.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null doc");
    }
    let (Some(asset_id), Some(word_id), Some(text)) = (
        unsafe { optional_utf8(asset_id_ptr, asset_id_len) },
        unsafe { optional_utf8(word_id_ptr, word_id_len) },
        unsafe { optional_utf8(text_ptr, text_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_transcript_set_word");
    };
    if set_word_text(unsafe { &mut *doc }.doc_mut(), asset_id, word_id, text) {
        OsStatus::ok()
    } else {
        OsStatus::err(OsStatusCode::NotFound, "word not found or unchanged")
    }
}

/// Revert an edited transcript word back to its original ASR text.
///
/// # Safety
/// `doc`, `asset_id_ptr`, and `word_id_ptr` must be valid.
#[no_mangle]
pub unsafe extern "C" fn os_app_transcript_revert_word(
    doc: *mut OsDocument,
    asset_id_ptr: *const c_char,
    asset_id_len: usize,
    word_id_ptr: *const c_char,
    word_id_len: usize,
) -> OsStatus {
    if doc.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null doc");
    }
    let (Some(asset_id), Some(word_id)) = (
        unsafe { optional_utf8(asset_id_ptr, asset_id_len) },
        unsafe { optional_utf8(word_id_ptr, word_id_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_transcript_revert_word");
    };
    if revert_word_text(unsafe { &mut *doc }.doc_mut(), asset_id, word_id) {
        OsStatus::ok()
    } else {
        OsStatus::err(OsStatusCode::NotFound, "word not found or not edited")
    }
}

/// Toggle a non-destructive trim range covering `[start_sec, end_sec]` for `asset_id`.
///
/// # Safety
/// `doc` and `asset_id_ptr` must be valid; `reason_ptr` may be null/0.
#[no_mangle]
pub unsafe extern "C" fn os_app_transcript_toggle_trim_span(
    doc: *mut OsDocument,
    asset_id_ptr: *const c_char,
    asset_id_len: usize,
    start_sec: f64,
    end_sec: f64,
    reason_ptr: *const c_char,
    reason_len: usize,
) -> OsStatus {
    if doc.is_null() || !start_sec.is_finite() || !end_sec.is_finite() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_transcript_toggle_trim_span");
    }
    let Some(asset_id) = (unsafe { optional_utf8(asset_id_ptr, asset_id_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "missing asset_id");
    };
    let reason = unsafe { optional_utf8(reason_ptr, reason_len) }.unwrap_or("Transcript cut");
    if toggle_trim_span(unsafe { &mut *doc }.doc_mut(), asset_id, start_sec, end_sec, reason) {
        OsStatus::ok()
    } else {
        OsStatus::err(OsStatusCode::ValidationError, "trim span too short")
    }
}

/// Auto-cut untrimmed filler words in `doc` and write the number of added trims to `out_added`.
///
/// # Safety
/// `doc` and `out_added` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_transcript_cut_fillers(
    doc: *mut OsDocument,
    out_added: *mut usize,
) -> OsStatus {
    if doc.is_null() || out_added.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer in os_app_transcript_cut_fillers");
    }
    let added = cut_fillers(unsafe { &mut *doc }.doc_mut());
    unsafe { *out_added = added };
    OsStatus::ok()
}

/// Auto-cut speech silence gaps `>= min_gap_sec` in `doc` and write count to `out_added`.
///
/// # Safety
/// `doc` and `out_added` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_transcript_cut_silences(
    doc: *mut OsDocument,
    min_gap_sec: f64,
    out_added: *mut usize,
) -> OsStatus {
    if doc.is_null() || out_added.is_null() || !min_gap_sec.is_finite() || min_gap_sec <= 0.0 {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_transcript_cut_silences");
    }
    let added = cut_silences(unsafe { &mut *doc }.doc_mut(), min_gap_sec);
    unsafe { *out_added = added };
    OsStatus::ok()
}

// ── MCP Loopback Runtime ────────────────────────────────────────────────────────────────

/// Opaque handle owning the in-process loopback HTTP/JSON-RPC MCP server thread.
pub struct OsMcpRuntime {
    ctrl: McpRuntimeController,
}

/// Create an [`OsMcpRuntime`] handle serving projects from `projects_dir`.
///
/// # Safety
/// `projects_dir_ptr` must be valid for `projects_dir_len` UTF-8 bytes (or null/0 for empty path).
#[no_mangle]
pub unsafe extern "C" fn os_app_mcp_create(
    projects_dir_ptr: *const c_char,
    projects_dir_len: usize,
) -> *mut OsMcpRuntime {
    let dir = unsafe { optional_utf8(projects_dir_ptr, projects_dir_len) }
        .map(PathBuf::from)
        .unwrap_or_else(|| default_app_config_dir().join("projects"));
    Box::into_raw(Box::new(OsMcpRuntime {
        ctrl: McpRuntimeController::new(dir),
    }))
}

/// Stop and destroy an [`OsMcpRuntime`] handle.
///
/// # Safety
/// `rt` must be null or a pointer returned by [`os_app_mcp_create`].
#[no_mangle]
pub unsafe extern "C" fn os_app_mcp_destroy(rt: *mut OsMcpRuntime) {
    if !rt.is_null() {
        drop(unsafe { Box::from_raw(rt) });
    }
}

/// Apply [`McpSettings`] JSON and bearer token onto `rt`, starting or stopping the loopback server.
///
/// # Safety
/// `rt`, `settings_json_ptr`, and `out_status_json` must be valid; `token_ptr` may be null/0.
#[no_mangle]
pub unsafe extern "C" fn os_app_mcp_apply_json(
    rt: *mut OsMcpRuntime,
    settings_json_ptr: *const c_char,
    settings_json_len: usize,
    token_ptr: *const c_char,
    token_len: usize,
    out_status_json: *mut OsOwnedStr,
) -> OsStatus {
    if rt.is_null() || out_status_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer in os_app_mcp_apply_json");
    }
    let Some(raw) = (unsafe { optional_utf8(settings_json_ptr, settings_json_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid settings JSON");
    };
    let settings: McpSettings = match serde_json::from_str(raw) {
        Ok(s) => s,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid McpSettings JSON: {err}"))
        }
    };
    let token = unsafe { optional_utf8(token_ptr, token_len) }.unwrap_or("");
    let status = unsafe { &mut *rt }.ctrl.apply_settings(&settings, token);
    write_json_out(&status, out_status_json)
}

/// Return current [`McpRuntimeStatus`] JSON for `rt`.
///
/// # Safety
/// `rt` and `out_status_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_mcp_status_json(
    rt: *const OsMcpRuntime,
    out_status_json: *mut OsOwnedStr,
) -> OsStatus {
    if rt.is_null() || out_status_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer in os_app_mcp_status_json");
    }
    write_json_out(unsafe { &*rt }.ctrl.status(), out_status_json)
}

/// Stop the loopback MCP HTTP server without freeing the handle.
///
/// # Safety
/// `rt` may be null (no-op).
#[no_mangle]
pub unsafe extern "C" fn os_app_mcp_stop(rt: *mut OsMcpRuntime) {
    if !rt.is_null() {
        unsafe { &mut *rt }.ctrl.stop();
    }
}

// ── Recordings, Diagnostics, Scene Assets, Auto-Zoom ────────────────────────────────────

/// Scan `dir` for `.openscreen` projects and recorded media clips (newest first), returning JSON.
///
/// # Safety
/// `dir_ptr` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_recordings_scan_json(
    dir_ptr: *const c_char,
    dir_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(dir) = (unsafe { optional_utf8(dir_ptr, dir_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid recordings dir");
    };
    write_json_out(&scan_recordings_dir(Path::new(dir)), out_json)
}

/// Recordings in `recordings_dir` with their sidecars and the projects that use them, as JSON.
///
/// # Safety
/// The string pointers must be valid for their lengths, `open_doc` null or a live document, and
/// `out_json` a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_app_managed_recordings_json(
    recordings_dir_ptr: *const c_char,
    recordings_dir_len: usize,
    projects_dir_ptr: *const c_char,
    projects_dir_len: usize,
    open_doc: *const OsDocument,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let (Some(recordings), Some(projects)) = (
        unsafe { optional_utf8(recordings_dir_ptr, recordings_dir_len) },
        unsafe { optional_utf8(projects_dir_ptr, projects_dir_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid recordings or projects dir");
    };
    let doc = unsafe { open_doc.as_ref() }.map(OsDocument::doc);
    write_json_out(
        &scan_managed_recordings(Path::new(recordings), Path::new(projects), &[], doc),
        out_json,
    )
}

/// Saved projects, each with the recordings only it uses, as JSON. `open_path` may be null.
///
/// # Safety
/// Same as [`os_app_managed_recordings_json`].
#[no_mangle]
pub unsafe extern "C" fn os_app_open_projects_json(
    recordings_dir_ptr: *const c_char,
    recordings_dir_len: usize,
    projects_dir_ptr: *const c_char,
    projects_dir_len: usize,
    open_path_ptr: *const c_char,
    open_path_len: usize,
    open_doc: *const OsDocument,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let (Some(recordings), Some(projects)) = (
        unsafe { optional_utf8(recordings_dir_ptr, recordings_dir_len) },
        unsafe { optional_utf8(projects_dir_ptr, projects_dir_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid recordings or projects dir");
    };
    let open_path = unsafe { optional_utf8(open_path_ptr, open_path_len) }.map(Path::new);
    let doc = unsafe { open_doc.as_ref() }.map(OsDocument::doc);
    write_json_out(
        &scan_open_projects(Path::new(recordings), Path::new(projects), &[], open_path, doc),
        out_json,
    )
}

/// Remove the saved chat of a deleted project.
///
/// # Safety
/// Both pointers must be valid for their lengths.
#[no_mangle]
pub unsafe extern "C" fn os_app_delete_project_chat(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    project_id_ptr: *const c_char,
    project_id_len: usize,
) -> OsStatus {
    let (Some(config_dir), Some(project_id)) = (
        unsafe { optional_utf8(config_dir_ptr, config_dir_len) },
        unsafe { optional_utf8(project_id_ptr, project_id_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid config dir or project id");
    };
    delete_project_chat_file(Path::new(config_dir), project_id);
    OsStatus::ok()
}

/// Free MiB when `free_bytes` is too little to start a recording, otherwise -1.
#[no_mangle]
pub extern "C" fn os_app_low_recording_space_mib(free_bytes: u64) -> i64 {
    low_recording_space_mib(free_bytes).map_or(-1, |mib| mib as i64)
}

/// Build an uncompressed diagnostics `.zip` archive from a [`DiagnosticsSnapshot`] JSON payload.
///
/// # Safety
/// `snapshot_json_ptr` and `out_zip_bytes` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_diagnostics_zip(
    snapshot_json_ptr: *const c_char,
    snapshot_json_len: usize,
    out_zip_bytes: *mut OsOwnedBytes,
) -> OsStatus {
    if out_zip_bytes.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_zip_bytes");
    }
    let Some(raw) = (unsafe { optional_utf8(snapshot_json_ptr, snapshot_json_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid snapshot JSON");
    };
    let snap: DiagnosticsSnapshot = match serde_json::from_str(raw) {
        Ok(s) => s,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid DiagnosticsSnapshot JSON: {err}"))
        }
    };
    let bytes = build_diagnostics_zip_from_snapshot(&snap);
    unsafe { *out_zip_bytes = OsOwnedBytes::from_vec(bytes) };
    OsStatus::ok()
}

/// Resolve wallpaper, clip, cursor sprite, and selfie-segmentation ONNX asset paths
/// inside a [`SceneDescription`] JSON payload.
///
/// # Safety
/// `scene_json_ptr` and `out_scene_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_resolve_scene_assets_json(
    scene_json_ptr: *const c_char,
    scene_json_len: usize,
    out_scene_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_scene_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_scene_json");
    }
    let Some(raw) = (unsafe { optional_utf8(scene_json_ptr, scene_json_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid scene JSON");
    };
    let mut scene: SceneDescription = match serde_json::from_str(raw) {
        Ok(s) => s,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid SceneDescription JSON: {err}"))
        }
    };
    resolve_scene_assets_in_place(&mut scene);
    write_json_out(&scene, out_scene_json)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CursorThemeCatalogEntry {
    id: &'static str,
    label: &'static str,
    sprites: Vec<ResolvedCursorSprite>,
}

/// Return the canonical cursor theme catalog (`CURSOR_THEME_IDS`) with resolved bundled
/// PNG sprite paths and hotspot coordinates as JSON.
///
/// # Safety
/// `out_json` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_app_cursor_themes_json(out_json: *mut OsOwnedStr) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let catalog: Vec<CursorThemeCatalogEntry> = CURSOR_THEME_IDS
        .iter()
        .map(|&(id, label)| CursorThemeCatalogEntry {
            id,
            label,
            sprites: resolve_cursor_sprite_entries(id),
        })
        .collect();
    write_json_out(&catalog, out_json)
}

/// Resolve a bundled asset path (e.g. `"cursors/default/arrow.png"`, `"trayTemplate.png"`)
/// against the packaged app bundle or development checkout.
///
/// # Safety
/// `rel_ptr` and `out_path` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_resolve_bundled_asset(
    rel_ptr: *const c_char,
    rel_len: usize,
    out_path: *mut OsOwnedStr,
) -> OsStatus {
    if out_path.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_path");
    }
    let Some(rel) = (unsafe { optional_utf8(rel_ptr, rel_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "missing relative asset path");
    };
    let resolved = resolve_bundled_asset_path(rel);
    unsafe { *out_path = OsOwnedStr::from_string(resolved) };
    OsStatus::ok()
}

/// Plan deterministic click-clustered auto-zoom regions from a raw `.cursor.json` payload,
/// returning a JSON array of [`AxcutZoomRegion`].
///
/// # Safety
/// `cursor_json_ptr`, `clip_id_ptr`, and `out_zooms_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_plan_auto_zooms_json(
    cursor_json_ptr: *const c_char,
    cursor_json_len: usize,
    clip_duration_ms: f64,
    clip_id_ptr: *const c_char,
    clip_id_len: usize,
    clip_timeline_start_sec: f64,
    clip_source_start_sec: f64,
    out_zooms_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_zooms_json.is_null() || !clip_duration_ms.is_finite() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid arguments to os_app_plan_auto_zooms_json");
    }
    let (Some(raw), Some(clip_id)) = (
        unsafe { optional_utf8(cursor_json_ptr, cursor_json_len) },
        unsafe { optional_utf8(clip_id_ptr, clip_id_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "missing cursor JSON or clip_id");
    };
    let zooms = plan_auto_zooms_from_cursor_str(
        raw,
        clip_duration_ms,
        clip_id,
        clip_timeline_start_sec,
        clip_source_start_sec,
    );
    write_json_out(&zooms, out_zooms_json)
}

/// Export the one-shot startup UI catalogs JSON snapshot (`WALLPAPER_ORDER`, 16 gradients,
/// 16 solid colors, 16 ColorField swatches, 7 aspect presets, shadow levels, ranges, captions,
/// and fal.ai media model lists).
///
/// # Safety
/// `out_json` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_app_ui_catalogs_json(out_json: *mut OsOwnedStr) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    write_json_out(&crate::catalogs::ui_catalogs_snapshot(), out_json)
}

/// Export the canonical default [`ShortcutMap`] JSON.
///
/// # Safety
/// `out_json` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_app_shortcuts_defaults_json(out_json: *mut OsOwnedStr) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    write_json_out(&ShortcutMap::default_bindings(), out_json)
}

/// Check whether `binding_json` collides with a non-rebindable fixed editor shortcut.
/// Writes a JSON string label when conflicting, or JSON `"null"` when free.
///
/// # Safety
/// `binding_json_ptr` must be valid for `binding_json_len` UTF-8 bytes and `out_label` non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_shortcuts_fixed_conflict_json(
    binding_json_ptr: *const c_char,
    binding_json_len: usize,
    out_label: *mut OsOwnedStr,
) -> OsStatus {
    if out_label.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_label");
    }
    let Some(raw) = (unsafe { optional_utf8(binding_json_ptr, binding_json_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid UTF-8 binding JSON");
    };
    let binding: ShortcutBinding = match serde_json::from_str(raw) {
        Ok(b) => b,
        Err(err) => {
            return OsStatus::err(
                OsStatusCode::ValidationError,
                format!("invalid ShortcutBinding JSON: {err}"),
            )
        }
    };
    let label = ShortcutMap::fixed_conflict_label(binding);
    write_json_out(&label, out_label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::ffi_abi::{os_bytes_free, os_str_free};

    #[test]
    fn app_version_matches_the_native_package() {
        // SAFETY: os_app_version returns a static NUL-terminated string.
        let version = unsafe { std::ffi::CStr::from_ptr(os_app_version()) };
        assert_eq!(version.to_str().unwrap(), env!("CARGO_PKG_VERSION"));
    }

    unsafe fn take_owned_str(s: OsOwnedStr) -> String {
        let out = std::str::from_utf8(slice::from_raw_parts(s.ptr as *const u8, s.len))
            .unwrap()
            .to_string();
        os_str_free(s);
        out
    }

    #[test]
    fn ffi_theme_icons_presets_shortcuts_autozoom_and_diagnostics_roundtrip() {
        let tmp = std::env::temp_dir().join(format!(
            "openscreen_app_ffi_{}",
            openscreen_core::store::next_unique_id("ffi")
        ));
        let tmp_str = tmp.to_string_lossy().to_string();

        unsafe {
            // Theme tokens
            let mut out = OsOwnedStr::empty();
            assert_eq!(os_app_theme_tokens_json(true, &mut out).code, OsStatusCode::Ok);
            let theme_json = take_owned_str(out);
            assert!(theme_json.contains("\"mode\":\"dark\""));
            assert!(theme_json.contains("\"audioPill\":"));
            assert!(theme_json.contains("\"layoutPill\":"));
            assert!(theme_json.contains("\"aiViolet\":"));

            // Lucide icon lookup
            let icon = "sparkles";
            let mut icon_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_lucide_icon_shapes_json(
                    icon.as_ptr() as *const c_char,
                    icon.len(),
                    &mut icon_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let icon_json = take_owned_str(icon_out);
            assert!(icon_json.contains("path"));

            // Shortcuts load + rebind
            let mut sc_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_shortcuts_load_json(
                    tmp_str.as_ptr() as *const c_char,
                    tmp_str.len(),
                    &mut sc_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let sc_json = take_owned_str(sc_out);
            assert!(sc_json.contains("\"addZoom\""));

            // Presets list
            let mut pr_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_presets_list_json(
                    tmp_str.as_ptr() as *const c_char,
                    tmp_str.len(),
                    &mut pr_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let pr_json = take_owned_str(pr_out);
            assert!(pr_json.contains("builtin_openscreen"));

            // Auto-zoom planner
            let cursor = r#"{"samples":[{"timeMs":4200,"cx":0.4,"cy":0.5,"visible":true,"interactionType":"click"},{"timeMs":4300,"cx":0.4,"cy":0.5,"visible":true,"interactionType":"mouseup"}]}"#;
            let clip_id = "c1";
            let mut z_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_plan_auto_zooms_json(
                    cursor.as_ptr() as *const c_char,
                    cursor.len(),
                    10_000.0,
                    clip_id.as_ptr() as *const c_char,
                    clip_id.len(),
                    0.0,
                    0.0,
                    &mut z_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let z_json = take_owned_str(z_out);
            assert!(z_json.contains("\"clipId\":\"c1\""));

            // Diagnostics ZIP
            let snap = serde_json::to_string(&DiagnosticsSnapshot {
                app_version: "2.5.0-macos".into(),
                project_title: "FFI Demo".into(),
                ..Default::default()
            })
            .unwrap();
            let mut zip_bytes = OsOwnedBytes::empty();
            assert_eq!(
                os_app_diagnostics_zip(
                    snap.as_ptr() as *const c_char,
                    snap.len(),
                    &mut zip_bytes,
                )
                .code,
                OsStatusCode::Ok
            );
            let slice_zip = slice::from_raw_parts(zip_bytes.ptr, zip_bytes.len);
            assert!(slice_zip.starts_with(b"PK\x03\x04"));
            os_bytes_free(zip_bytes);

            // Canonical cursor theme catalog + bundled asset resolution
            let mut ct_out = OsOwnedStr::empty();
            assert_eq!(os_app_cursor_themes_json(&mut ct_out).code, OsStatusCode::Ok);
            let ct_json = take_owned_str(ct_out);
            assert!(ct_json.contains("\"id\":\"studio-ink\""));
            assert!(ct_json.contains("\"id\":\"glass-lens\""));
            assert!(ct_json.contains("arrow.png"));

            let rel = "cursors/default/arrow.png";
            let mut asset_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_resolve_bundled_asset(
                    rel.as_ptr() as *const c_char,
                    rel.len(),
                    &mut asset_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let resolved_asset = take_owned_str(asset_out);
            assert!(Path::new(&resolved_asset).is_file(), "missing {resolved_asset}");

            // MCP runtime create / apply / stop / destroy
            let proj_dir = tmp.join("projects").to_string_lossy().to_string();
            let rt = os_app_mcp_create(proj_dir.as_ptr() as *const c_char, proj_dir.len());
            let mcp_cfg = r#"{"enabled":true,"port":0,"allowEdits":false}"#;
            let tok = "testtoken0123456789";
            let mut mcp_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_mcp_apply_json(
                    rt,
                    mcp_cfg.as_ptr() as *const c_char,
                    mcp_cfg.len(),
                    tok.as_ptr() as *const c_char,
                    tok.len(),
                    &mut mcp_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let mcp_json = take_owned_str(mcp_out);
            assert!(mcp_json.contains("\"running\":true"));
            os_app_mcp_stop(rt);
            os_app_mcp_destroy(rt);
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn ffi_design_profile_json_roundtrip_and_error_guards() {
        use crate::theme::{DesignPlatform, DesignProfile, InkPolarity};

        unsafe {
            // macOS dark normal
            let plat = "macos";
            let mut out = OsOwnedStr::empty();
            assert_eq!(
                os_app_design_profile_json(
                    plat.as_ptr() as *const c_char,
                    plat.len(),
                    true,
                    false,
                    false,
                    &mut out,
                )
                .code,
                OsStatusCode::Ok
            );
            let json = take_owned_str(out);
            let profile: DesignProfile = serde_json::from_str(&json).expect("valid DesignProfile");
            assert_eq!(profile.platform, DesignPlatform::Macos);
            assert!(profile.dark_mode);
            assert!(profile.chrome_uses_os_material);
            assert_eq!(profile.preferred_window_backdrop, "hudWindow");
            assert_eq!(profile.smoked_pill.ink_polarity, InkPolarity::LightOnDark);
            assert!(!profile.smoked_pill.opaque_fallback);

            // Windows light with reduce_transparency -> opaque fallback
            let win = "windows";
            let mut win_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_design_profile_json(
                    win.as_ptr() as *const c_char,
                    win.len(),
                    false,
                    true,
                    false,
                    &mut win_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let win_json = take_owned_str(win_out);
            let win_profile: DesignProfile =
                serde_json::from_str(&win_json).expect("valid Windows DesignProfile");
            assert_eq!(win_profile.platform, DesignPlatform::Windows);
            assert!(!win_profile.dark_mode);
            assert!(win_profile.smoked_pill.opaque_fallback);
            assert_eq!(win_profile.smoked_pill.fill_top_alpha, 1.0);
            assert_eq!(
                win_profile.smoked_pill.ink_polarity,
                InkPolarity::OpaqueDarkInk
            );
            assert_eq!(win_profile.preferred_window_backdrop, "solid");

            // Linux dark normal
            let lin = "linux";
            let mut lin_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_design_profile_json(
                    lin.as_ptr() as *const c_char,
                    lin.len(),
                    true,
                    false,
                    false,
                    &mut lin_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let lin_json = take_owned_str(lin_out);
            let lin_profile: DesignProfile =
                serde_json::from_str(&lin_json).expect("valid Linux DesignProfile");
            assert_eq!(lin_profile.platform, DesignPlatform::Linux);
            assert!(!lin_profile.chrome_uses_os_material);
            assert_eq!(lin_profile.preferred_window_backdrop, "tonal");

            // Error guards: null out_json, null platform, unknown platform
            assert_eq!(
                os_app_design_profile_json(
                    plat.as_ptr() as *const c_char,
                    plat.len(),
                    true,
                    false,
                    false,
                    std::ptr::null_mut(),
                )
                .code,
                OsStatusCode::InvalidArgument
            );
            let mut err_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_design_profile_json(std::ptr::null(), 0, true, false, false, &mut err_out)
                    .code,
                OsStatusCode::InvalidArgument
            );
            let bad = "solaris";
            assert_eq!(
                os_app_design_profile_json(
                    bad.as_ptr() as *const c_char,
                    bad.len(),
                    true,
                    false,
                    false,
                    &mut err_out,
                )
                .code,
                OsStatusCode::InvalidArgument
            );
        }
    }

    #[test]
    fn resolve_scene_assets_for_document_applies_cursor_always_arrow_and_sprites() {
        let mut doc = openscreen_core::document::create_empty_document(
            "ffi_doc",
            "FFI Scene Assets",
            "2026-12-19T00:00:00Z",
        );
        doc.legacy_editor = Some(serde_json::json!({
            "cursorTheme": "studio-ink",
            "cursorAlwaysArrow": true
        }));
        let mut scene = openscreen_core::scene::build_scene_description(
            &doc,
            openscreen_core::scene::SceneOutput {
                width: 1280,
                height: 720,
                fps: Some(60.0),
            },
        );
        crate::scene_assets::resolve_scene_assets_for_document(&doc, &mut scene);
        let arrow = scene.cursor.cursor_sprites.get("arrow").expect("arrow sprite");
        assert!(Path::new(&arrow.path).is_file(), "missing {}", arrow.path);
        assert!(arrow.sculpt.is_some());
        assert!(
            scene.cursor.cursor_sprites.values().all(|s| s == arrow),
            "cursorAlwaysArrow must map every cursor state to the arrow sprite"
        );
    }

    #[test]
    fn ffi_ui_catalogs_and_shortcuts_exports_work() {
        unsafe {
            let mut cat_out = OsOwnedStr::empty();
            assert_eq!(os_app_ui_catalogs_json(&mut cat_out).code, OsStatusCode::Ok);
            let cat_json = take_owned_str(cat_out);
            let cat: serde_json::Value = serde_json::from_str(&cat_json).unwrap();
            assert_eq!(cat["wallpaperOrder"].as_array().unwrap().len(), 18);
            assert_eq!(cat["gradients"].as_array().unwrap().len(), 16);
            assert_eq!(cat["solidColors"].as_array().unwrap().len(), 16);
            assert_eq!(cat["falLipSyncModels"].as_array().unwrap().len(), 3);

            let mut sc_out = OsOwnedStr::empty();
            assert_eq!(os_app_shortcuts_defaults_json(&mut sc_out).code, OsStatusCode::Ok);
            let sc_json = take_owned_str(sc_out);
            let sc: ShortcutMap = serde_json::from_str(&sc_json).unwrap();
            assert_eq!(
                sc.binding_for(ShortcutActionId::AddZoom).vk,
                b'Z' as u16
            );

            let undo_binding = serde_json::json!({
                "vk": 0x5A,
                "ctrl": true,
                "shift": false,
                "alt": false
            })
            .to_string();
            let mut lbl_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_shortcuts_fixed_conflict_json(
                    undo_binding.as_ptr() as *const c_char,
                    undo_binding.len(),
                    &mut lbl_out
                )
                .code,
                OsStatusCode::Ok
            );
            let lbl = take_owned_str(lbl_out);
            assert!(lbl.contains("Undo"));

            let free_binding = serde_json::json!({
                "vk": 0x4B,
                "ctrl": false,
                "shift": true,
                "alt": true
            })
            .to_string();
            let mut none_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_shortcuts_fixed_conflict_json(
                    free_binding.as_ptr() as *const c_char,
                    free_binding.len(),
                    &mut none_out
                )
                .code,
                OsStatusCode::Ok
            );
            let none_lbl = take_owned_str(none_out);
            assert_eq!(none_lbl, "null");
        }
    }
}
