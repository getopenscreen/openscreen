//! Pure C-ABI facade (`openscreen_app.h`) exposing `openscreen-app` services to
//! macOS SwiftUI (`COpenScreenApp`) and other native shells.
//!
//! Ownership rules match `openscreen_core::ffi_abi`:
//! - Input string slices (`ptr`, `len`) are borrowed only for the duration of the call.
//! - Returned `OsOwnedStr` / `OsOwnedBytes` values MUST be freed via `os_str_free` /
//!   `os_bytes_free` (from `openscreen_core`).
//! - Opaque handles (`OsMcpRuntime*`) MUST be freed with `os_app_mcp_destroy`.

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::slice;
use std::sync::Arc;
use std::time::Duration;

use openscreen_core::ffi_abi::{OsDocument, OsOwnedBytes, OsOwnedStr, OsStatus, OsStatusCode};
use openscreen_core::scene::SceneDescription;
use openscreen_core::secrets::McpSettings;

use crate::acp_runtime::{
    detect_harnesses_for_app, fetch_registry_catalog, install_managed_opencode, load_acp_config,
    save_acp_config, AcpChatController, AcpConnectRequest, AcpHarnessConfig, AcpPromptRequest,
};
use crate::auto_zoom::plan_auto_zooms_from_cursor_str;
use crate::chat_store::{curated_models_for_provider, ChatSessionStore};
use crate::lucide_data::{icon_by_name, icon_shapes};
use crate::mcp_runtime::{
    AcpLiveMcpHandle, LiveApplyResult, LiveCaptureHost, LiveEditorHost, LiveEditorSnapshot,
    McpRuntimeController,
};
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

/// Validate and rebind one [`ShortcutActionId`] using PR #1809 global modifier / safe-swap
/// rules. Persists and returns `{"ok": true, "swapped": <action|null>, "map": <ShortcutMap>}`
/// or returns `{"ok": false, "error": <ShortcutRebindError>}`.
///
/// # Safety
/// All pointers must be valid UTF-8 / non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_shortcuts_validate_rebind_json(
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
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid arguments to os_app_shortcuts_validate_rebind_json",
        );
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
    match map.rebind_validated(action, binding) {
        Ok(swapped) => {
            if let Err(err) = map.save(Path::new(dir)) {
                return OsStatus::err(OsStatusCode::IoError, format!("{err:#}"));
            }
            write_json_out(
                &serde_json::json!({ "ok": true, "swapped": swapped, "map": map }),
                out_json,
            )
        }
        Err(err) => write_json_out(
            &serde_json::json!({ "ok": false, "error": err }),
            out_json,
        ),
    }
}

/// Compute macOS bottom-centered HUD bounds inside a screen's `visibleFrame` (PR #1820).
///
/// # Safety
/// `out_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_hud_default_bounds_macos_json(
    win_w: f32,
    win_h: f32,
    vis_x: f32,
    vis_y: f32,
    vis_w: f32,
    vis_h: f32,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let rect = crate::hud_bounds::hud_default_bounds_for_macos_visible_frame(
        win_w,
        win_h,
        crate::hud_bounds::DisplayWorkArea {
            x: vis_x,
            y: vis_y,
            width: vis_w,
            height: vis_h,
        },
        None,
    );
    write_json_out(&rect, out_json)
}

/// Evaluate the deterministic ~1.3s recording marquee ring animation sample at `elapsed_ms` (PR #1632).
///
/// # Safety
/// `out_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_marquee_ring_sample_json(
    elapsed_ms: u64,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let sample = crate::hud_bounds::marquee_ring_sweep_state(elapsed_ms);
    write_json_out(&sample, out_json)
}

/// Read `<video>.markers.json` beside `video_path` (PR #1575).
///
/// # Safety
/// `video_path_ptr` and `out_json` must be valid.
#[no_mangle]
pub unsafe extern "C" fn os_app_markers_read_json(
    video_path_ptr: *const c_char,
    video_path_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(path) = (unsafe { optional_utf8(video_path_ptr, video_path_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid video_path");
    };
    let entries = openscreen_core::markers::read_markers_sidecar(Path::new(path));
    write_json_out(&entries, out_json)
}

/// Write `<video>.markers.json` atomically beside `video_path` (PR #1575).
///
/// # Safety
/// `video_path_ptr` and `entries_json_ptr` must be valid UTF-8 slices.
#[no_mangle]
pub unsafe extern "C" fn os_app_markers_write_json(
    video_path_ptr: *const c_char,
    video_path_len: usize,
    entries_json_ptr: *const c_char,
    entries_json_len: usize,
) -> OsStatus {
    let (Some(path), Some(raw)) = (
        unsafe { optional_utf8(video_path_ptr, video_path_len) },
        unsafe { optional_utf8(entries_json_ptr, entries_json_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid args to os_app_markers_write_json");
    };
    let entries: Vec<openscreen_core::markers::SidecarMarkerEntry> =
        match serde_json::from_str(raw) {
            Ok(v) => v,
            Err(err) => {
                return OsStatus::err(OsStatusCode::ValidationError, format!("invalid markers JSON: {err}"))
            }
        };
    match openscreen_core::markers::write_markers_sidecar(Path::new(path), &entries) {
        Ok(_) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Project all markers of `doc` onto raw timeline seconds for ruler display (PR #1575).
///
/// # Safety
/// `doc` and `out_json` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_markers_project_json(
    doc: *const OsDocument,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null doc or out_json");
    }
    let projected = openscreen_core::markers::project_timeline_markers(unsafe { (*doc).doc() });
    write_json_out(&projected, out_json)
}

/// Sanitize a single keystroke press using SSOT privacy & shortcut rules (PR #1633).
/// Returns JSON `null` when filtered (secure input, paused, or bare password typing) or a
/// `KeystrokeEvent` JSON object when allowed.
///
/// # Safety
/// `out_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_keystroke_sanitize_json(
    t_ms: u64,
    raw_vk: u16,
    modifiers: u8,
    is_secure_input: bool,
    is_paused: bool,
    is_macos: bool,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let event = openscreen_core::keystrokes::sanitize_keystroke_event(
        t_ms,
        raw_vk,
        modifiers,
        is_secure_input,
        is_paused,
        is_macos,
    );
    write_json_out(&event, out_json)
}

/// Write a sanitized [`openscreen_core::keystrokes::KeystrokeTrack`] JSON sidecar `<video>.keys.json`.
///
/// # Safety
/// `video_path_ptr` and `track_json_ptr` must be valid UTF-8 slices.
#[no_mangle]
pub unsafe extern "C" fn os_app_keystrokes_write_json(
    video_path_ptr: *const c_char,
    video_path_len: usize,
    track_json_ptr: *const c_char,
    track_json_len: usize,
) -> OsStatus {
    let (Some(path), Some(raw)) = (
        unsafe { optional_utf8(video_path_ptr, video_path_len) },
        unsafe { optional_utf8(track_json_ptr, track_json_len) },
    ) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid args to os_app_keystrokes_write_json");
    };
    let track: openscreen_core::keystrokes::KeystrokeTrack = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid keystrokes JSON: {err}"))
        }
    };
    match openscreen_core::keystrokes::write_keystrokes_sidecar(Path::new(path), &track) {
        Ok(_) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Build localized non-focusable hotkey toast payload JSON (PR #1809).
///
/// # Safety
/// `kind_json_ptr` and `out_json` must be valid; `shortcut_ptr` and `locale_ptr` may be null/0.
#[no_mangle]
pub unsafe extern "C" fn os_app_hotkey_notice_json(
    kind_json_ptr: *const c_char,
    kind_json_len: usize,
    shortcut_ptr: *const c_char,
    shortcut_len: usize,
    locale_ptr: *const c_char,
    locale_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(kind_raw) = (unsafe { optional_utf8(kind_json_ptr, kind_json_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid kind_json");
    };
    let kind: crate::hud_bounds::HotkeyNoticeKind = match serde_json::from_str(kind_raw) {
        Ok(k) => k,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid notice kind: {err}"))
        }
    };
    let shortcut = unsafe { optional_utf8(shortcut_ptr, shortcut_len) };
    let locale = unsafe { optional_utf8(locale_ptr, locale_len) }.unwrap_or("en");
    let payload = crate::hud_bounds::build_hotkey_notice(kind, shortcut, locale);
    write_json_out(&payload, out_json)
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

pub type OsMcpSnapshotCb = Option<unsafe extern "C" fn(ctx: *mut c_void) -> *mut c_char>;
pub type OsMcpApplyCb = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        expected_revision: u64,
        next_doc_json: *const c_char,
        summary: *const c_char,
    ) -> *mut c_char,
>;
pub type OsMcpCaptureCb =
    Option<unsafe extern "C" fn(ctx: *mut c_void, op_json: *const c_char) -> *mut c_char>;
pub type OsMcpFreeStrCb = Option<unsafe extern "C" fn(ptr: *mut c_char)>;

const FFI_LIVE_HOST_TIMEOUT: Duration = Duration::from_secs(30);

struct FfiLiveEditorHost {
    ctx_addr: usize,
    snapshot_cb: unsafe extern "C" fn(ctx: *mut c_void) -> *mut c_char,
    apply_cb: unsafe extern "C" fn(
        ctx: *mut c_void,
        expected_revision: u64,
        next_doc_json: *const c_char,
        summary: *const c_char,
    ) -> *mut c_char,
    free_str_cb: unsafe extern "C" fn(ptr: *mut c_char),
}

unsafe impl Send for FfiLiveEditorHost {}
unsafe impl Sync for FfiLiveEditorHost {}

impl LiveEditorHost for FfiLiveEditorHost {
    fn snapshot(&self) -> Option<LiveEditorSnapshot> {
        let ctx_addr = self.ctx_addr;
        let snapshot_cb = self.snapshot_cb;
        let free_str_cb = self.free_str_cb;
        let (tx, rx) = std::sync::mpsc::sync_channel::<Option<String>>(1);
        let _ = std::thread::Builder::new()
            .name("openscreen-ffi-mcp-snapshot".into())
            .spawn(move || {
                let raw = unsafe {
                    let ptr = snapshot_cb(ctx_addr as *mut c_void);
                    if ptr.is_null() {
                        None
                    } else {
                        let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
                        free_str_cb(ptr);
                        Some(s)
                    }
                };
                let _ = tx.send(raw);
            });

        let raw = rx.recv_timeout(FFI_LIVE_HOST_TIMEOUT).ok().flatten()?;
        let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let project_id = val.get("projectId")?.as_str()?.trim().to_owned();
        if project_id.is_empty() {
            return None;
        }
        let revision = val.get("revision")?.as_u64()?;
        let doc_json = if let Some(s) = val.get("documentJson").and_then(serde_json::Value::as_str) {
            s.to_owned()
        } else {
            serde_json::to_string(val.get("document")?).ok()?
        };
        let document = openscreen_core::document::parse_document_file(&doc_json).ok()?;
        Some(LiveEditorSnapshot {
            project_id,
            revision,
            document,
        })
    }

    fn apply(
        &self,
        expected_revision: u64,
        next_doc: openscreen_core::document::AxcutDocument,
        summary: &str,
    ) -> LiveApplyResult {
        let Ok(doc_json) = serde_json::to_string(&next_doc) else {
            return LiveApplyResult::Failed("failed to serialize document".into());
        };
        let Ok(doc_cstr) = CString::new(doc_json) else {
            return LiveApplyResult::Failed("document JSON contained interior NUL".into());
        };
        let Ok(sum_cstr) = CString::new(summary.replace('\0', "")) else {
            return LiveApplyResult::Failed("invalid summary".into());
        };

        let ctx_addr = self.ctx_addr;
        let apply_cb = self.apply_cb;
        let free_str_cb = self.free_str_cb;
        let (tx, rx) = std::sync::mpsc::sync_channel::<Option<String>>(1);
        if std::thread::Builder::new()
            .name("openscreen-ffi-mcp-apply".into())
            .spawn(move || {
                let raw = unsafe {
                    let ptr = apply_cb(
                        ctx_addr as *mut c_void,
                        expected_revision,
                        doc_cstr.as_ptr(),
                        sum_cstr.as_ptr(),
                    );
                    if ptr.is_null() {
                        None
                    } else {
                        let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
                        free_str_cb(ptr);
                        Some(s)
                    }
                };
                let _ = tx.send(raw);
            })
            .is_err()
        {
            return LiveApplyResult::Failed("failed to spawn FFI apply thread".into());
        }

        match rx.recv_timeout(FFI_LIVE_HOST_TIMEOUT) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => LiveApplyResult::Timeout,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) | Ok(None) => {
                LiveApplyResult::NoEditor
            }
            Ok(Some(raw)) => {
                let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
                    return LiveApplyResult::Failed(format!("invalid FFI apply response: {raw}"));
                };
                match val.get("status").and_then(serde_json::Value::as_str) {
                    Some("applied") => LiveApplyResult::Applied {
                        new_revision: val
                            .get("newRevision")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(expected_revision.saturating_add(1)),
                    },
                    Some("stale_revision") => LiveApplyResult::StaleRevision {
                        current_revision: val
                            .get("currentRevision")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0),
                    },
                    Some("no_editor") => LiveApplyResult::NoEditor,
                    Some("timeout") => LiveApplyResult::Timeout,
                    Some("failed") => LiveApplyResult::Failed(
                        val.get("message")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("live editor apply failed")
                            .to_owned(),
                    ),
                    other => LiveApplyResult::Failed(format!("unknown FFI apply status: {other:?}")),
                }
            }
        }
    }
}

struct FfiLiveCaptureHost {
    ctx_addr: usize,
    capture_cb: unsafe extern "C" fn(ctx: *mut c_void, op_json: *const c_char) -> *mut c_char,
    free_str_cb: unsafe extern "C" fn(ptr: *mut c_char),
}

unsafe impl Send for FfiLiveCaptureHost {}
unsafe impl Sync for FfiLiveCaptureHost {}

impl FfiLiveCaptureHost {
    fn invoke(&self, payload: serde_json::Value, timeout: Duration) -> anyhow::Result<serde_json::Value> {
        let op_cstr = CString::new(serde_json::to_string(&payload)?)?;
        let ctx_addr = self.ctx_addr;
        let capture_cb = self.capture_cb;
        let free_str_cb = self.free_str_cb;
        let (tx, rx) = std::sync::mpsc::sync_channel::<Option<String>>(1);
        std::thread::Builder::new()
            .name("openscreen-ffi-mcp-capture".into())
            .spawn(move || {
                let raw = unsafe {
                    let ptr = capture_cb(ctx_addr as *mut c_void, op_cstr.as_ptr());
                    if ptr.is_null() {
                        None
                    } else {
                        let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
                        free_str_cb(ptr);
                        Some(s)
                    }
                };
                let _ = tx.send(raw);
            })?;
        let raw = rx
            .recv_timeout(timeout)
            .map_err(|_| anyhow::anyhow!("timed out waiting for native capture host"))?
            .ok_or_else(|| anyhow::anyhow!("native capture host returned null"))?;
        let val: serde_json::Value = serde_json::from_str(&raw)?;
        if let Some(err) = val.get("error").and_then(serde_json::Value::as_str) {
            anyhow::bail!("{err}");
        }
        Ok(val)
    }
}

impl LiveCaptureHost for FfiLiveCaptureHost {
    fn list_sources(&self) -> anyhow::Result<serde_json::Value> {
        self.invoke(serde_json::json!({ "op": "listSources" }), FFI_LIVE_HOST_TIMEOUT)
    }

    fn start_recording(&self, request: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
        self.invoke(
            serde_json::json!({ "op": "startRecording", "request": request }),
            FFI_LIVE_HOST_TIMEOUT,
        )
    }

    fn stop_recording(&self, title: Option<&str>) -> anyhow::Result<serde_json::Value> {
        self.invoke(
            serde_json::json!({ "op": "stopRecording", "title": title }),
            FFI_LIVE_HOST_TIMEOUT,
        )
    }

    fn wait_for_recording(&self, timeout_ms: u64) -> anyhow::Result<serde_json::Value> {
        let dur = Duration::from_millis(timeout_ms.saturating_add(5_000));
        self.invoke(
            serde_json::json!({ "op": "waitForRecording", "timeoutMs": timeout_ms }),
            dur,
        )
    }

    fn is_recording(&self) -> bool {
        self.invoke(serde_json::json!({ "op": "isRecording" }), Duration::from_secs(5))
            .ok()
            .and_then(|v| v.get("isRecording").and_then(serde_json::Value::as_bool))
            .unwrap_or(false)
    }
}

/// Register or clear C callbacks bridging [`OsMcpRuntime`] to a native live editor (and optional
/// capture host), such as SwiftUI `AppDocumentController` on macOS.
///
/// Passing `snapshot_cb == NULL` and `apply_cb == NULL` detaches the live editor cleanly.
///
/// # Safety
/// `rt` must be valid; any non-null callbacks and `ctx` must remain valid until detached via
/// another `os_app_mcp_set_live_host(rt, NULL, NULL, NULL, NULL, NULL)` or `os_app_mcp_destroy`.
#[no_mangle]
pub unsafe extern "C" fn os_app_mcp_set_live_host(
    rt: *mut OsMcpRuntime,
    ctx: *mut c_void,
    snapshot_cb: OsMcpSnapshotCb,
    apply_cb: OsMcpApplyCb,
    capture_cb: OsMcpCaptureCb,
    free_str_cb: OsMcpFreeStrCb,
) -> OsStatus {
    if rt.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null rt pointer in os_app_mcp_set_live_host",
        );
    }
    let ctrl = &mut unsafe { &mut *rt }.ctrl;
    match (snapshot_cb, apply_cb) {
        (Some(snap), Some(app)) => {
            let Some(free_cb) = free_str_cb else {
                return OsStatus::err(
                    OsStatusCode::InvalidArgument,
                    "free_str_cb is required when live callbacks are set",
                );
            };
            ctrl.set_live_editor(Some(Arc::new(FfiLiveEditorHost {
                ctx_addr: ctx as usize,
                snapshot_cb: snap,
                apply_cb: app,
                free_str_cb: free_cb,
            })));
        }
        (None, None) => {
            ctrl.set_live_editor(None);
        }
        _ => {
            return OsStatus::err(
                OsStatusCode::InvalidArgument,
                "snapshot_cb and apply_cb must either both be set or both be null",
            );
        }
    }

    match capture_cb {
        Some(cap) => {
            let Some(free_cb) = free_str_cb else {
                return OsStatus::err(
                    OsStatusCode::InvalidArgument,
                    "free_str_cb is required when capture_cb is set",
                );
            };
            ctrl.set_live_capture(Some(Arc::new(FfiLiveCaptureHost {
                ctx_addr: ctx as usize,
                capture_cb: cap,
                free_str_cb: free_cb,
            })));
        }
        None => {
            ctrl.set_live_capture(None);
        }
    }
    OsStatus::ok()
}

/// Start the local authenticated MCP app channel (`<config_dir>/mcp-app.json` + Unix socket /
/// Named Pipe) on `rt`.
///
/// # Safety
/// `rt` must be valid; `config_dir_ptr` may be null/0 to use the default config directory.
#[no_mangle]
pub unsafe extern "C" fn os_app_mcp_start_app_channel(
    rt: *mut OsMcpRuntime,
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
) -> OsStatus {
    if rt.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null rt pointer in os_app_mcp_start_app_channel",
        );
    }
    let dir = unsafe { optional_utf8(config_dir_ptr, config_dir_len) }
        .map(PathBuf::from)
        .unwrap_or_else(default_app_config_dir);
    match unsafe { &mut *rt }.ctrl.start_app_channel_in(dir) {
        Ok(()) => OsStatus::ok(),
        Err(err) => OsStatus::err(
            OsStatusCode::IoError,
            format!("failed to start MCP app channel: {err:#}"),
        ),
    }
}

/// Stop the local authenticated MCP app channel on `rt` and remove `mcp-app.json`.
///
/// # Safety
/// `rt` may be null (no-op).
#[no_mangle]
pub unsafe extern "C" fn os_app_mcp_stop_app_channel(rt: *mut OsMcpRuntime) {
    if !rt.is_null() {
        unsafe { &mut *rt }.ctrl.stop_app_channel();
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

// ── Unified ACP Chat Runtime (`os_app_acp_*`) ───────────────────────────────────────────

/// Opaque handle owning the cross-platform [`AcpChatController`] wired into an
/// [`OsMcpRuntime`]'s shared live editor/capture hosts and ephemeral Live MCP server.
pub struct OsAcpController {
    ctrl: std::sync::Mutex<AcpChatController>,
}

fn parse_scalar_or_object_id(raw: &str, keys: &[&str]) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{') {
        let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
        for k in keys {
            if let Some(s) = val.get(*k).and_then(serde_json::Value::as_str) {
                let t = s.trim();
                if !t.is_empty() {
                    return Some(t.to_owned());
                }
            }
        }
        return None;
    }
    if trimmed.starts_with('"') {
        if let Ok(s) = serde_json::from_str::<String>(trimmed) {
            let t = s.trim();
            if !t.is_empty() {
                return Some(t.to_owned());
            }
        }
        return None;
    }
    Some(trimmed.to_owned())
}

/// Detect installed ACP harnesses and sandbox status for `config_dir`, returning
/// [`crate::acp_runtime::AcpDetectionSnapshot`] JSON.
///
/// # Safety
/// `config_dir_ptr` may be null/0 (falls back to default config dir); `out_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_detect_harnesses_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    has_fal_key: bool,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_json in os_app_acp_detect_harnesses_json",
        );
    }
    let dir = unsafe { optional_utf8(config_dir_ptr, config_dir_len) }
        .map(PathBuf::from)
        .unwrap_or_else(default_app_config_dir);
    let snap = detect_harnesses_for_app(&dir, has_fal_key);
    write_json_out(&snap, out_json)
}

/// Load persisted [`AcpHarnessConfig`] JSON from `<config_dir>/acp-config.json`.
///
/// # Safety
/// `config_dir_ptr` may be null/0; `out_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_load_config_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_json in os_app_acp_load_config_json",
        );
    }
    let dir = unsafe { optional_utf8(config_dir_ptr, config_dir_len) }
        .map(PathBuf::from)
        .unwrap_or_else(default_app_config_dir);
    let cfg = load_acp_config(&dir);
    write_json_out(&cfg, out_json)
}

/// Atomically persist [`AcpHarnessConfig`] JSON into `<config_dir>/acp-config.json`.
///
/// # Safety
/// `json_ptr` must be valid UTF-8 for `json_len` bytes; `config_dir_ptr` may be null/0.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_save_config_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    json_ptr: *const c_char,
    json_len: usize,
) -> OsStatus {
    let Some(raw) = (unsafe { optional_utf8(json_ptr, json_len) }) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid config JSON in os_app_acp_save_config_json",
        );
    };
    let dir = unsafe { optional_utf8(config_dir_ptr, config_dir_len) }
        .map(PathBuf::from)
        .unwrap_or_else(default_app_config_dir);
    let cfg: AcpHarnessConfig = match serde_json::from_str(raw) {
        Ok(c) => c,
        Err(err) => {
            return OsStatus::err(
                OsStatusCode::ValidationError,
                format!("invalid AcpHarnessConfig JSON: {err}"),
            )
        }
    };
    match save_acp_config(&dir, &cfg) {
        Ok(()) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Opt-in fetch of the ACP Registry catalog JSON (`Vec<RegistryAgentSpec>`).
///
/// # Safety
/// `out_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_fetch_registry_json(out_json: *mut OsOwnedStr) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_json in os_app_acp_fetch_registry_json",
        );
    }
    match fetch_registry_catalog() {
        Ok(agents) => write_json_out(&agents, out_json),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Explicitly download, SHA-256 verify, and install managed OpenCode into
/// `<config_dir>/tools/opencode/`, returning the installed executable path.
///
/// # Safety
/// `config_dir_ptr` may be null/0; `out_path` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_install_opencode(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    out_path: *mut OsOwnedStr,
) -> OsStatus {
    if out_path.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_path in os_app_acp_install_opencode",
        );
    }
    let dir = unsafe { optional_utf8(config_dir_ptr, config_dir_len) }
        .map(PathBuf::from)
        .unwrap_or_else(default_app_config_dir);
    match install_managed_opencode(&dir) {
        Ok(path) => {
            unsafe { *out_path = OsOwnedStr::from_string(path.to_string_lossy().into_owned()) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Create an [`OsAcpController`] bound to `mcp_rt`'s shared live editor/capture hosts and
/// ephemeral Live MCP server. Passing null `mcp_rt` creates a standalone fallback handle.
///
/// # Safety
/// `mcp_rt` must be null or a valid pointer returned by [`os_app_mcp_create`];
/// `config_dir_ptr` may be null/0.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_create(
    mcp_rt: *mut OsMcpRuntime,
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
) -> *mut OsAcpController {
    let dir = unsafe { optional_utf8(config_dir_ptr, config_dir_len) }
        .map(PathBuf::from)
        .unwrap_or_else(default_app_config_dir);
    let live_mcp = if !mcp_rt.is_null() {
        unsafe { &*mcp_rt }.ctrl.acp_live_handle()
    } else {
        AcpLiveMcpHandle::standalone(dir.join("projects"), dir.clone())
    };
    Box::into_raw(Box::new(OsAcpController {
        ctrl: std::sync::Mutex::new(AcpChatController::new(dir, live_mcp)),
    }))
}

/// Disconnect and destroy an [`OsAcpController`] handle cleanly.
///
/// # Safety
/// `acp` must be null or a pointer returned by [`os_app_acp_create`].
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_destroy(acp: *mut OsAcpController) {
    if !acp.is_null() {
        drop(unsafe { Box::from_raw(acp) });
    }
}

/// Connect `acp` using an [`AcpConnectRequest`] JSON payload, auto-starting the ephemeral
/// Live MCP HTTP server and returning [`crate::acp_runtime::AcpConnectOutcome`] JSON.
///
/// # Safety
/// `acp`, `req_json_ptr`, and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_connect_json(
    acp: *mut OsAcpController,
    req_json_ptr: *const c_char,
    req_json_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if acp.is_null() || out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_app_acp_connect_json",
        );
    }
    let Some(raw) = (unsafe { optional_utf8(req_json_ptr, req_json_len) }) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid request JSON in os_app_acp_connect_json",
        );
    };
    let req: AcpConnectRequest = match serde_json::from_str(raw) {
        Ok(r) => r,
        Err(err) => {
            return OsStatus::err(
                OsStatusCode::ValidationError,
                format!("invalid AcpConnectRequest JSON: {err}"),
            )
        }
    };
    let mut guard = match unsafe { &*acp }.ctrl.lock() {
        Ok(g) => g,
        Err(_) => {
            return OsStatus::err(OsStatusCode::Internal, "ACP controller mutex poisoned");
        }
    };
    match guard.connect(req) {
        Ok(outcome) => write_json_out(&outcome, out_json),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Send a user prompt turn non-blockingly using an [`AcpPromptRequest`] JSON payload.
///
/// # Safety
/// `acp` and `req_json_ptr` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_prompt_json(
    acp: *mut OsAcpController,
    req_json_ptr: *const c_char,
    req_json_len: usize,
) -> OsStatus {
    if acp.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null acp pointer in os_app_acp_prompt_json",
        );
    }
    let Some(raw) = (unsafe { optional_utf8(req_json_ptr, req_json_len) }) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid prompt JSON in os_app_acp_prompt_json",
        );
    };
    let req: AcpPromptRequest = match serde_json::from_str(raw) {
        Ok(r) => r,
        Err(err) => {
            return OsStatus::err(
                OsStatusCode::ValidationError,
                format!("invalid AcpPromptRequest JSON: {err}"),
            )
        }
    };
    let mut guard = match unsafe { &*acp }.ctrl.lock() {
        Ok(g) => g,
        Err(_) => {
            return OsStatus::err(OsStatusCode::Internal, "ACP controller mutex poisoned");
        }
    };
    match guard.send_prompt(
        &req.text,
        req.project_context.as_ref(),
        req.resume_summary.as_deref(),
    ) {
        Ok(()) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Immediately send ACP `session/cancel` for any active prompt turn.
///
/// # Safety
/// `acp` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_cancel(acp: *mut OsAcpController) -> OsStatus {
    if acp.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null acp pointer in os_app_acp_cancel",
        );
    }
    let guard = match unsafe { &*acp }.ctrl.lock() {
        Ok(g) => g,
        Err(_) => {
            return OsStatus::err(OsStatusCode::Internal, "ACP controller mutex poisoned");
        }
    };
    match guard.cancel() {
        Ok(()) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Reply to a pending ACP `session/request_permission` prompt using a
/// [`openscreen_acp::PermissionResponse`] JSON payload.
///
/// # Safety
/// `acp` and `req_json_ptr` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_respond_permission_json(
    acp: *mut OsAcpController,
    req_json_ptr: *const c_char,
    req_json_len: usize,
) -> OsStatus {
    if acp.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null acp pointer in os_app_acp_respond_permission_json",
        );
    }
    let Some(raw) = (unsafe { optional_utf8(req_json_ptr, req_json_len) }) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid permission response JSON",
        );
    };
    let resp: openscreen_acp::PermissionResponse = match serde_json::from_str(raw) {
        Ok(r) => r,
        Err(err) => {
            return OsStatus::err(
                OsStatusCode::ValidationError,
                format!("invalid PermissionResponse JSON: {err}"),
            )
        }
    };
    let guard = match unsafe { &*acp }.ctrl.lock() {
        Ok(g) => g,
        Err(_) => {
            return OsStatus::err(OsStatusCode::Internal, "ACP controller mutex poisoned");
        }
    };
    match guard.respond_permission(&resp.request_id, resp.option_id.as_deref(), resp.allow) {
        Ok(()) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Switch the active model for the current ACP session (`session/set_model`).
/// Accepts a bare model id string, a JSON string, or `{ "modelId": "..." }`.
///
/// # Safety
/// `acp` and `model_ptr` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_set_model_json(
    acp: *mut OsAcpController,
    model_ptr: *const c_char,
    model_len: usize,
) -> OsStatus {
    if acp.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null acp pointer in os_app_acp_set_model_json",
        );
    }
    let Some(raw) = (unsafe { optional_utf8(model_ptr, model_len) }) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid model argument in os_app_acp_set_model_json",
        );
    };
    let Some(model_id) = parse_scalar_or_object_id(raw, &["modelId", "model_id", "id"]) else {
        return OsStatus::err(
            OsStatusCode::ValidationError,
            "missing modelId in os_app_acp_set_model_json",
        );
    };
    let guard = match unsafe { &*acp }.ctrl.lock() {
        Ok(g) => g,
        Err(_) => {
            return OsStatus::err(OsStatusCode::Internal, "ACP controller mutex poisoned");
        }
    };
    match guard.set_model(&model_id) {
        Ok(()) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Switch the active mode for the current ACP session (`session/set_mode`).
/// Accepts a bare mode id string, a JSON string, or `{ "modeId": "..." }`.
///
/// # Safety
/// `acp` and `mode_ptr` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_set_mode_json(
    acp: *mut OsAcpController,
    mode_ptr: *const c_char,
    mode_len: usize,
) -> OsStatus {
    if acp.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null acp pointer in os_app_acp_set_mode_json",
        );
    }
    let Some(raw) = (unsafe { optional_utf8(mode_ptr, mode_len) }) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid mode argument in os_app_acp_set_mode_json",
        );
    };
    let Some(mode_id) = parse_scalar_or_object_id(raw, &["modeId", "mode_id", "id"]) else {
        return OsStatus::err(
            OsStatusCode::ValidationError,
            "missing modeId in os_app_acp_set_mode_json",
        );
    };
    let guard = match unsafe { &*acp }.ctrl.lock() {
        Ok(g) => g,
        Err(_) => {
            return OsStatus::err(OsStatusCode::Internal, "ACP controller mutex poisoned");
        }
    };
    match guard.set_mode(&mode_id) {
        Ok(()) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Drain all queued normalized [`openscreen_acp::AcpEvent`] entries as a JSON array.
/// Non-blocking: if a background `connect` is currently in progress, returns `[]`.
///
/// # Safety
/// `acp` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_poll_events_json(
    acp: *mut OsAcpController,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if acp.is_null() || out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_app_acp_poll_events_json",
        );
    }
    match unsafe { &*acp }.ctrl.try_lock() {
        Ok(guard) => write_json_out(&guard.poll_events(), out_json),
        Err(std::sync::TryLockError::WouldBlock) => {
            let empty: Vec<openscreen_acp::AcpEvent> = Vec::new();
            write_json_out(&empty, out_json)
        }
        Err(std::sync::TryLockError::Poisoned(_)) => {
            OsStatus::err(OsStatusCode::Internal, "ACP controller mutex poisoned")
        }
    }
}

/// Disconnect the active ACP agent child process and stop its ephemeral Live MCP server.
///
/// # Safety
/// `acp` may be null (no-op).
#[no_mangle]
pub unsafe extern "C" fn os_app_acp_disconnect(acp: *mut OsAcpController) {
    if !acp.is_null() {
        if let Ok(mut guard) = unsafe { &*acp }.ctrl.lock() {
            guard.disconnect();
        }
    }
}

/// Non-blocking poll/trigger of pure-Rust AEC3 computation for `doc`.
/// Returns serialized [`crate::aec_cache::AecDocStatus`] JSON (`ready`, `computing`,
/// `anyApplicable`, `lastReport`, `lastError`).
///
/// # Safety
/// `doc` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_aec_poll_doc_json(
    doc: *const OsDocument,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_app_aec_poll_doc_json",
        );
    }
    let d = unsafe { &*doc }.doc();
    let status = crate::aec_cache::poll_aec_for_doc(d);
    write_json_out(&status, out_json)
}

/// Synchronous AEC3 barrier ensuring every applicable clip in `doc` has a fresh
/// `<stem>-voice-aec.wav` on disk before Whisper STT or export.
/// Returns serialized JSON array of `{ path, report }` objects in `out_json`.
///
/// # Safety
/// `doc` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_aec_ensure_doc_json(
    doc: *const OsDocument,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_app_aec_ensure_doc_json",
        );
    }
    let d = unsafe { &*doc }.doc();
    match crate::aec_cache::ensure_aec_ready_for_doc(d, || false) {
        Ok(reports) => {
            #[derive(serde::Serialize)]
            #[serde(rename_all = "camelCase")]
            struct AecReadyEntry {
                path: String,
                report: openscreen_core::audio_aec::AecReport,
            }
            let payload: Vec<AecReadyEntry> = reports
                .into_iter()
                .map(|(p, r)| AecReadyEntry {
                    path: p.to_string_lossy().into_owned(),
                    report: r,
                })
                .collect();
            write_json_out(&payload, out_json)
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

// ── Audio Silence Detection, Zoom-Aware Waveforms & File Actions (`#1721`, `#1715`, `#1817`) ──

/// Detect silent stretches purely from clip audio (no Whisper transcript required, `#1721`),
/// returning [`crate::silence_detect::AudioSilenceScanResult`] JSON.
///
/// # Safety
/// `doc` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_detect_audio_silences_json(
    doc: *const OsDocument,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_app_detect_audio_silences_json",
        );
    }
    let result = crate::silence_detect::detect_document_audio_silences(unsafe { &*doc }.doc());
    write_json_out(&result, out_json)
}

/// Compute zoom-aware clip (and optionally added-sound) waveforms for a timeline viewport (`#1715`),
/// returning a JSON array of [`openscreen_core::clip_wave::ClipWave`].
///
/// # Safety
/// `doc` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_clip_waves_viewport_json(
    doc: *const OsDocument,
    px_per_sec: f64,
    visible_start_sec: f64,
    visible_end_sec: f64,
    include_added: bool,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_app_clip_waves_viewport_json",
        );
    }
    let vp = openscreen_core::clip_wave::WaveViewport {
        px_per_sec,
        visible_start_sec,
        visible_end_sec,
    };
    let d = unsafe { &*doc }.doc();
    let waves = if include_added {
        crate::clip_wave::all_waves_for_viewport(d, vp)
    } else {
        crate::clip_wave::clip_waves_for_viewport(d, vp)
    };
    write_json_out(&waves, out_json)
}

/// Atomically copy a raw media file from `src` to `dst` without re-encoding (`#1817`).
///
/// # Safety
/// `src_ptr` and `dst_ptr` must be valid UTF-8 slices of the given lengths.
#[no_mangle]
pub unsafe extern "C" fn os_app_save_raw_copy(
    src_ptr: *const c_char,
    src_len: usize,
    dst_ptr: *const c_char,
    dst_len: usize,
) -> OsStatus {
    let (Some(src), Some(dst)) = (
        unsafe { optional_utf8(src_ptr, src_len) },
        unsafe { optional_utf8(dst_ptr, dst_len) },
    ) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid UTF-8 paths in os_app_save_raw_copy",
        );
    };
    match crate::file_actions::save_raw_copy(Path::new(src), Path::new(dst)) {
        Ok(_) => OsStatus::ok(),
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Return the newest primary recording path in `recordings_dir` (`NotFound` when empty, `#1817`).
///
/// # Safety
/// `recordings_dir_ptr` and `out_path` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_latest_recording_path(
    recordings_dir_ptr: *const c_char,
    recordings_dir_len: usize,
    out_path: *mut OsOwnedStr,
) -> OsStatus {
    if out_path.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_path in os_app_latest_recording_path",
        );
    }
    let Some(dir) = (unsafe { optional_utf8(recordings_dir_ptr, recordings_dir_len) }) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid recordings_dir in os_app_latest_recording_path",
        );
    };
    match crate::file_actions::latest_recording_path(Path::new(dir)) {
        Some(path) => {
            unsafe { *out_path = OsOwnedStr::from_string(path.to_string_lossy().into_owned()) };
            OsStatus::ok()
        }
        None => OsStatus::err(OsStatusCode::NotFound, "no recordings found"),
    }
}

// ── Zero-Server Sharing Engine (`os_app_share_*`) ───────────────────────────────────────

fn parse_vault_json_map(
    vault_json_ptr: *const c_char,
    vault_json_len: usize,
) -> Result<std::collections::BTreeMap<String, String>, OsStatus> {
    let Some(raw) = (unsafe { optional_utf8(vault_json_ptr, vault_json_len) }) else {
        return Ok(std::collections::BTreeMap::new());
    };
    serde_json::from_str::<std::collections::BTreeMap<String, String>>(raw).map_err(|err| {
        OsStatus::err(
            OsStatusCode::ValidationError,
            format!("invalid vault_json: {err}"),
        )
    })
}

fn secret_store_from_map(
    map: &std::collections::BTreeMap<String, String>,
) -> openscreen_core::secrets::InMemorySecretStore {
    use openscreen_core::secrets::{InMemorySecretStore, SecretStore, SecretString};
    let store = InMemorySecretStore::new();
    for (k, v) in map {
        if !v.is_empty() {
            let _ = store.set_secret(k, &SecretString::new(v));
        }
    }
    store
}

fn snapshot_secret_store(
    store: &dyn openscreen_core::secrets::SecretStore,
) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    if let Ok(keys) = store.list_accounts() {
        for k in keys {
            if let Ok(Some(sec)) = store.get_secret(&k) {
                let val = sec.expose();
                if !val.is_empty() {
                    out.insert(k, val.to_string());
                }
            }
        }
    }
    out
}

/// Return sharing capability & account connection status JSON for macOS/native shells:
/// `{ youtubeEnabled, oauthClientConfigured, driveConnected, youtubeConnected, googleConnected,
/// missingOAuthMessageEn, missingOAuthMessageFr }`.
///
/// # Safety
/// `config_dir_ptr` and `vault_json_ptr` may be null/0; `out_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_share_status_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    vault_json_ptr: *const c_char,
    vault_json_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_json in os_app_share_status_json",
        );
    }
    let cfg_dir = unsafe { optional_utf8(config_dir_ptr, config_dir_len) }
        .map(PathBuf::from)
        .unwrap_or_else(default_app_config_dir);
    let vault_map = match parse_vault_json_map(vault_json_ptr, vault_json_len) {
        Ok(m) => m,
        Err(st) => return st,
    };
    let store = secret_store_from_map(&vault_map);
    let drive_connected =
        crate::sharing::is_provider_connected(&store, crate::sharing::ShareProvider::GoogleDrive);
    let youtube_connected = crate::sharing::is_provider_connected(
        &store,
        crate::sharing::ShareProvider::YouTubeUnlisted,
    );

    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ShareStatusPayload {
        youtube_enabled: bool,
        oauth_client_configured: bool,
        drive_connected: bool,
        youtube_connected: bool,
        google_connected: bool,
        #[serde(rename = "missingOAuthMessageEn")]
        missing_oauth_message_en: String,
        #[serde(rename = "missingOAuthMessageFr")]
        missing_oauth_message_fr: String,
    }

    let payload = ShareStatusPayload {
        youtube_enabled: crate::sharing::is_youtube_share_enabled(),
        oauth_client_configured: crate::sharing::resolve_google_oauth_client(&cfg_dir).is_some(),
        drive_connected,
        youtube_connected,
        google_connected: drive_connected || youtube_connected,
        missing_oauth_message_en: crate::sharing::missing_google_oauth_client_message(
            &cfg_dir, false,
        ),
        missing_oauth_message_fr: crate::sharing::missing_google_oauth_client_message(
            &cfg_dir, true,
        ),
    };
    write_json_out(&payload, out_json)
}

/// Build a collision-free quick-export path under `exports_root` for Copy / Drive / YouTube.
///
/// # Safety
/// All pointers must be valid UTF-8 slices / non-null `out_path`.
#[no_mangle]
pub unsafe extern "C" fn os_app_share_default_quick_export_path(
    exports_root_ptr: *const c_char,
    exports_root_len: usize,
    title_ptr: *const c_char,
    title_len: usize,
    format_ptr: *const c_char,
    format_len: usize,
    out_path: *mut OsOwnedStr,
) -> OsStatus {
    if out_path.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_path in os_app_share_default_quick_export_path",
        );
    }
    let Some(root) = (unsafe { optional_utf8(exports_root_ptr, exports_root_len) }) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid exports_root in os_app_share_default_quick_export_path",
        );
    };
    let title = unsafe { optional_utf8(title_ptr, title_len) }.unwrap_or("OpenScreen Recording");
    let format = unsafe { optional_utf8(format_ptr, format_len) }.unwrap_or("mp4");
    let path = crate::sharing::default_quick_export_path(Path::new(root), title, format);
    unsafe { *out_path = OsOwnedStr::from_string(path.to_string_lossy().into_owned()) };
    OsStatus::ok()
}

/// Build a YouTube description with automatic chapters derived from `doc`'s timeline markers.
///
/// # Safety
/// `doc` and `out_desc` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_share_youtube_description(
    doc: *const OsDocument,
    out_desc: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_desc.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_app_share_youtube_description",
        );
    }
    let desc = crate::sharing::build_youtube_description(unsafe { &*doc }.doc());
    unsafe { *out_desc = OsOwnedStr::from_string(desc) };
    OsStatus::ok()
}

/// Validate a Google Desktop OAuth JSON file at `src_path`, atomically persist it into
/// `<config_dir>/google-oauth-client.json`, and return the validated `client_id`.
///
/// # Safety
/// `config_dir_ptr` may be null/0; `src_path_ptr` and `out_client_id` must be valid non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_share_import_oauth_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    src_path_ptr: *const c_char,
    src_path_len: usize,
    out_client_id: *mut OsOwnedStr,
) -> OsStatus {
    if out_client_id.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_client_id in os_app_share_import_oauth_json",
        );
    }
    let Some(src_path) = (unsafe { optional_utf8(src_path_ptr, src_path_len) }) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid src_path in os_app_share_import_oauth_json",
        );
    };
    let cfg_dir = unsafe { optional_utf8(config_dir_ptr, config_dir_len) }
        .map(PathBuf::from)
        .unwrap_or_else(default_app_config_dir);
    let raw = match std::fs::read_to_string(src_path) {
        Ok(s) => s,
        Err(err) => {
            return OsStatus::err(
                OsStatusCode::IoError,
                format!("Failed reading OAuth JSON file: {err}"),
            );
        }
    };
    let cfg = match crate::sharing::parse_google_oauth_client_json(&raw) {
        Ok(c) => c,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("{err:#}"));
        }
    };
    if let Err(err) = std::fs::create_dir_all(&cfg_dir) {
        return OsStatus::err(
            OsStatusCode::IoError,
            format!("Failed creating config directory: {err}"),
        );
    }
    let dst = cfg_dir.join(crate::sharing::GOOGLE_OAUTH_CLIENT_FILE);
    if let Err(err) = openscreen_core::store::write_file_atomic(&dst, raw.as_bytes()) {
        return OsStatus::err(OsStatusCode::IoError, format!("{err:#}"));
    }
    unsafe { *out_client_id = OsOwnedStr::from_string(cfg.client_id) };
    OsStatus::ok()
}

/// Load persisted share link history from `<config_dir>/share-history.json` as JSON.
///
/// # Safety
/// `config_dir_ptr` may be null/0; `out_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_share_history_json(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_json in os_app_share_history_json",
        );
    }
    let cfg_dir = unsafe { optional_utf8(config_dir_ptr, config_dir_len) }
        .map(PathBuf::from)
        .unwrap_or_else(default_app_config_dir);
    let entries = crate::sharing::load_share_history(&cfg_dir);
    write_json_out(&entries, out_json)
}

/// Best-effort remote revocation (`POST /revoke` using `ShareEndpoints::from_env()`) for all
/// unique tokens in `vault_json`, returning `{ revokedTokensCount, deletedVaultKeys }` so the
/// host (e.g. macOS Keychain) can purge every local sharing credential key.
///
/// # Safety
/// `vault_json_ptr` may be null/0; `out_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_app_share_revoke_json(
    vault_json_ptr: *const c_char,
    vault_json_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_json in os_app_share_revoke_json",
        );
    }
    let vault_map = match parse_vault_json_map(vault_json_ptr, vault_json_len) {
        Ok(m) => m,
        Err(st) => return st,
    };
    let store = secret_store_from_map(&vault_map);
    let unique_tokens = crate::sharing::take_revokable_google_tokens(&store);
    let endpoints = crate::sharing::ShareEndpoints::from_env();
    let _ = crate::sharing::disconnect_and_revoke_google_account(&store, &endpoints);

    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ShareRevokePayload {
        revoked_tokens_count: usize,
        deleted_vault_keys: Vec<String>,
    }

    let deleted_vault_keys: Vec<String> = crate::sharing::ALL_GOOGLE_SHARE_VAULT_KEYS
        .iter()
        .map(|k| (*k).to_string())
        .collect();
    write_json_out(
        &ShareRevokePayload {
            revoked_tokens_count: unique_tokens.len(),
            deleted_vault_keys,
        },
        out_json,
    )
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ShareJobSnapshot {
    phase: String,
    uploaded_bytes: u64,
    total_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    outcome: Option<crate::sharing::ShareOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    oauth_missing: Option<bool>,
    updated_vault: std::collections::BTreeMap<String, String>,
    deleted_vault_keys: Vec<String>,
}

/// Opaque async sharing upload job handle (`OsShareJob*` in `openscreen_app.h`).
pub struct OsShareJob {
    state: Arc<std::sync::Mutex<ShareJobSnapshot>>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
}

/// Start an asynchronous sharing upload job (`publish_export` with `ShareEndpoints::from_env()`
/// and `open_url_in_system_browser`). Tokens stay strictly in the host OS vault: pass current
/// vault entries via `vault_json`, and persist `updatedVault` / remove `deletedVaultKeys`
/// reported by [`os_app_share_job_poll_json`] once the job reaches `"done"` or `"error"`.
///
/// # Safety
/// `config_dir_ptr` and `vault_json_ptr` may be null/0; `req_json_ptr` and `out_job` must be
/// valid non-null pointers. Caller must free `*out_job` with [`os_app_share_job_destroy`].
#[no_mangle]
pub unsafe extern "C" fn os_app_share_job_start(
    config_dir_ptr: *const c_char,
    config_dir_len: usize,
    vault_json_ptr: *const c_char,
    vault_json_len: usize,
    req_json_ptr: *const c_char,
    req_json_len: usize,
    out_job: *mut *mut OsShareJob,
) -> OsStatus {
    if out_job.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_job in os_app_share_job_start",
        );
    }
    let Some(req_raw) = (unsafe { optional_utf8(req_json_ptr, req_json_len) }) else {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid req_json in os_app_share_job_start",
        );
    };
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ShareJobStartReq {
        provider: String,
        file_path: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        description: String,
    }
    let parsed_req: ShareJobStartReq = match serde_json::from_str(req_raw) {
        Ok(r) => r,
        Err(err) => {
            return OsStatus::err(
                OsStatusCode::ValidationError,
                format!("invalid share job request JSON: {err}"),
            );
        }
    };
    let Some(provider) = crate::sharing::ShareProvider::from_id(&parsed_req.provider) else {
        return OsStatus::err(
            OsStatusCode::ValidationError,
            format!("unknown share provider `{}`", parsed_req.provider),
        );
    };
    let cfg_dir = unsafe { optional_utf8(config_dir_ptr, config_dir_len) }
        .map(PathBuf::from)
        .unwrap_or_else(default_app_config_dir);
    let initial_vault = match parse_vault_json_map(vault_json_ptr, vault_json_len) {
        Ok(m) => m,
        Err(st) => return st,
    };

    let store = secret_store_from_map(&initial_vault);
    let initial_phase = if crate::sharing::is_provider_connected(&store, provider) {
        "initiating"
    } else {
        "authorizing"
    };
    let state = Arc::new(std::sync::Mutex::new(ShareJobSnapshot {
        phase: initial_phase.to_string(),
        uploaded_bytes: 0,
        total_bytes: 0,
        outcome: None,
        error: None,
        oauth_missing: None,
        updated_vault: std::collections::BTreeMap::new(),
        deleted_vault_keys: Vec::new(),
    }));
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));

    let share_req = crate::sharing::ShareRequest::for_file(
        provider,
        PathBuf::from(parsed_req.file_path),
        parsed_req.title,
        parsed_req.description,
    );

    let state_bg = Arc::clone(&state);
    let cancel_bg = Arc::clone(&cancel);
    std::thread::spawn(move || {
        if crate::sharing::resolve_google_oauth_client(&cfg_dir).is_none() {
            if let Ok(mut g) = state_bg.lock() {
                g.phase = "error".to_string();
                g.oauth_missing = Some(true);
                g.error = Some(crate::sharing::missing_google_oauth_client_message(
                    &cfg_dir, false,
                ));
            }
            return;
        }

        let endpoints = crate::sharing::ShareEndpoints::from_env();
        let res = crate::sharing::publish_export(
            &cfg_dir,
            &store,
            &share_req,
            &endpoints,
            crate::sharing::open_url_in_system_browser,
            &cancel_bg,
            |prog| {
                if let Ok(mut g) = state_bg.lock() {
                    match prog {
                        crate::sharing::ShareProgress::Authorizing => {
                            g.phase = "authorizing".to_string();
                        }
                        crate::sharing::ShareProgress::Initiating => {
                            g.phase = "initiating".to_string();
                        }
                        crate::sharing::ShareProgress::Uploading {
                            uploaded_bytes,
                            total_bytes,
                        } => {
                            g.phase = "uploading".to_string();
                            g.uploaded_bytes = uploaded_bytes;
                            g.total_bytes = total_bytes;
                        }
                        crate::sharing::ShareProgress::Finalizing => {
                            g.phase = "finalizing".to_string();
                        }
                    }
                }
            },
        );

        let final_vault = snapshot_secret_store(&store);
        let mut updated_vault = std::collections::BTreeMap::new();
        for (k, v) in &final_vault {
            if initial_vault.get(k) != Some(v) {
                updated_vault.insert(k.clone(), v.clone());
            }
        }
        let mut deleted_vault_keys: Vec<String> = initial_vault
            .keys()
            .filter(|k| !final_vault.contains_key(*k))
            .cloned()
            .collect();
        deleted_vault_keys.sort();

        if let Ok(mut g) = state_bg.lock() {
            g.updated_vault = updated_vault;
            g.deleted_vault_keys = deleted_vault_keys;
            match res {
                Ok(outcome) => {
                    g.phase = "done".to_string();
                    g.outcome = Some(outcome);
                }
                Err(err) => {
                    g.phase = "error".to_string();
                    g.error = Some(format!("{err:#}"));
                }
            }
        }
    });

    let job = Box::into_raw(Box::new(OsShareJob { state, cancel }));
    unsafe { *out_job = job };
    OsStatus::ok()
}

/// Poll the current state of an active or completed [`OsShareJob`] as JSON.
///
/// # Safety
/// `job` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_app_share_job_poll_json(
    job: *const OsShareJob,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if job.is_null() || out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_app_share_job_poll_json",
        );
    }
    let snapshot = match unsafe { &*job }.state.lock() {
        Ok(g) => g.clone(),
        Err(_) => {
            return OsStatus::err(OsStatusCode::Internal, "share job mutex poisoned");
        }
    };
    write_json_out(&snapshot, out_json)
}

/// Request cooperative cancellation of an in-flight [`OsShareJob`].
///
/// # Safety
/// `job` may be null (no-op).
#[no_mangle]
pub unsafe extern "C" fn os_app_share_job_cancel(job: *const OsShareJob) {
    if !job.is_null() {
        unsafe { &*job }
            .cancel
            .store(true, std::sync::atomic::Ordering::Release);
    }
}

/// Cancel and free an [`OsShareJob`] handle.
///
/// # Safety
/// `job` must be null or a pointer returned by [`os_app_share_job_start`].
#[no_mangle]
pub unsafe extern "C" fn os_app_share_job_destroy(job: *mut OsShareJob) {
    if !job.is_null() {
        let boxed = unsafe { Box::from_raw(job) };
        boxed
            .cancel
            .store(true, std::sync::atomic::Ordering::Release);
    }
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

    #[test]
    fn ffi_mcp_live_host_and_app_channel_roundtrip() {
        use std::sync::Mutex;
        use openscreen_core::document::{create_empty_document, AxcutClip, RegionOrigin};
        use openscreen_core::store::next_unique_id;

        struct MockSwiftController {
            doc: Mutex<(openscreen_core::document::AxcutDocument, u64)>,
        }

        unsafe extern "C" fn snap_cb(ctx: *mut c_void) -> *mut c_char {
            let ctrl = unsafe { &*(ctx as *const MockSwiftController) };
            let g = ctrl.doc.lock().unwrap();
            let payload = serde_json::json!({
                "projectId": g.0.project.id,
                "revision": g.1,
                "documentJson": serde_json::to_string(&g.0).unwrap()
            })
            .to_string();
            CString::new(payload).unwrap().into_raw()
        }

        unsafe extern "C" fn apply_cb(
            ctx: *mut c_void,
            expected_revision: u64,
            next_doc_json: *const c_char,
            _summary: *const c_char,
        ) -> *mut c_char {
            let ctrl = unsafe { &*(ctx as *const MockSwiftController) };
            let mut g = ctrl.doc.lock().unwrap();
            if g.1 != expected_revision {
                let payload = serde_json::json!({
                    "status": "stale_revision",
                    "currentRevision": g.1
                })
                .to_string();
                return CString::new(payload).unwrap().into_raw();
            }
            let raw = unsafe { CStr::from_ptr(next_doc_json) }.to_str().unwrap();
            let parsed = openscreen_core::document::parse_document_file(raw).unwrap();
            g.0 = parsed;
            g.1 += 1;
            let payload = serde_json::json!({
                "status": "applied",
                "newRevision": g.1
            })
            .to_string();
            CString::new(payload).unwrap().into_raw()
        }

        unsafe extern "C" fn free_cb(ptr: *mut c_char) {
            if !ptr.is_null() {
                drop(unsafe { CString::from_raw(ptr) });
            }
        }

        let dir = std::env::temp_dir().join(format!("os_ffi_live_mcp_{}", next_unique_id("t")));
        let proj_dir = dir.join("projects");
        std::fs::create_dir_all(&proj_dir).unwrap();

        let mut doc = create_empty_document("proj_swift_live", "Swift Live", "2026-12-26T00:00:00Z");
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
            sound: None,
        });
        let mock = Box::new(MockSwiftController {
            doc: Mutex::new((doc, 1)),
        });

        let proj_str = proj_dir.to_string_lossy().into_owned();
        let cfg_str = dir.to_string_lossy().into_owned();
        unsafe {
            let rt = os_app_mcp_create(proj_str.as_ptr() as *const c_char, proj_str.len());
            assert!(!rt.is_null());

            let st_host = os_app_mcp_set_live_host(
                rt,
                (&*mock as *const MockSwiftController) as *mut c_void,
                Some(snap_cb),
                Some(apply_cb),
                None,
                Some(free_cb),
            );
            assert_eq!(st_host.code, OsStatusCode::Ok);

            let st_ch = os_app_mcp_start_app_channel(
                rt,
                cfg_str.as_ptr() as *const c_char,
                cfg_str.len(),
            );
            assert_eq!(st_ch.code, OsStatusCode::Ok);

            // Connect over the real local app channel and mutate WITHOUT projectId or checkpoint!
            let mut client = crate::app_channel::AppChannelClient::connect_if_running(&dir)
                .expect("AppChannelClient must connect to FFI app channel");
            let resp_raw = client
                .forward_json_line(
                    &serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "method": "tools/call",
                        "params": {
                            "name": "addZoom",
                            "arguments": { "startMs": 500, "endMs": 2000, "depth": 3 }
                        }
                    })
                    .to_string(),
                )
                .unwrap()
                .unwrap();
            let resp: serde_json::Value = serde_json::from_str(&resp_raw).unwrap();
            assert_eq!(resp["result"]["isError"], false, "got {resp_raw}");
            {
                let g = mock.doc.lock().unwrap();
                assert_eq!(g.0.zoom_ranges.len(), 1);
                assert_eq!(g.1, 2);
            }
            drop(client);

            // Detach live host and stop app channel cleanly.
            let st_clear = os_app_mcp_set_live_host(rt, std::ptr::null_mut(), None, None, None, None);
            assert_eq!(st_clear.code, OsStatusCode::Ok);
            os_app_mcp_stop_app_channel(rt);
            assert!(!crate::app_channel::discovery_file_path(&dir).exists());
            os_app_mcp_destroy(rt);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ffi_share_status_import_description_revoke_and_async_job_roundtrip() {
        let _env_guard = crate::sharing::SHARE_ENV_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use openscreen_core::document::{
            create_empty_document, AssetKind, AxcutAsset, AxcutClip, RegionOrigin,
        };
        use openscreen_core::ffi_abi::{os_document_destroy, os_document_parse};
        use openscreen_core::markers::AxcutTimelineMarker;
        use openscreen_core::store::next_unique_id;

        let dir = std::env::temp_dir().join(format!("os_ffi_share_{}", next_unique_id("s")));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_str = dir.to_string_lossy().into_owned();

        unsafe {
            // 1) Status before OAuth JSON import
            let mut st_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_share_status_json(
                    cfg_str.as_ptr() as *const c_char,
                    cfg_str.len(),
                    std::ptr::null(),
                    0,
                    &mut st_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let st_val: serde_json::Value = serde_json::from_str(&take_owned_str(st_out)).unwrap();
            assert_eq!(st_val["googleConnected"], false);
            assert!(st_val["missingOAuthMessageEn"].is_string());
            assert!(st_val["missingOAuthMessageFr"].is_string());

            // 1b) Async job reports oauthMissing=true when OAuth client is absent
            let prev_cid = std::env::var_os("OPENSCREEN_GOOGLE_CLIENT_ID");
            std::env::remove_var("OPENSCREEN_GOOGLE_CLIENT_ID");
            if option_env!("OPENSCREEN_GOOGLE_CLIENT_ID").is_none() {
                let missing_req = serde_json::json!({
                    "provider": "google-drive",
                    "filePath": dir.join("missing.mp4").to_string_lossy(),
                    "title": "No OAuth",
                    "description": ""
                })
                .to_string();
                let mut miss_job: *mut OsShareJob = std::ptr::null_mut();
                assert_eq!(
                    os_app_share_job_start(
                        cfg_str.as_ptr() as *const c_char,
                        cfg_str.len(),
                        std::ptr::null(),
                        0,
                        missing_req.as_ptr() as *const c_char,
                        missing_req.len(),
                        &mut miss_job,
                    )
                    .code,
                    OsStatusCode::Ok
                );
                let miss_snap = loop {
                    let mut p = OsOwnedStr::empty();
                    assert_eq!(os_app_share_job_poll_json(miss_job, &mut p).code, OsStatusCode::Ok);
                    let v: serde_json::Value = serde_json::from_str(&take_owned_str(p)).unwrap();
                    if v["phase"] == "error" || v["phase"] == "done" {
                        break v;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                };
                assert_eq!(miss_snap["phase"], "error");
                assert_eq!(miss_snap["oauthMissing"], true);
                os_app_share_job_destroy(miss_job);
            }
            if let Some(v) = prev_cid {
                std::env::set_var("OPENSCREEN_GOOGLE_CLIENT_ID", v);
            }

            // 2) Default quick export path
            let title = "My Demo";
            let fmt = "mp4";
            let mut qp_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_share_default_quick_export_path(
                    cfg_str.as_ptr() as *const c_char,
                    cfg_str.len(),
                    title.as_ptr() as *const c_char,
                    title.len(),
                    fmt.as_ptr() as *const c_char,
                    fmt.len(),
                    &mut qp_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let qp = take_owned_str(qp_out);
            assert!(qp.ends_with(".mp4"), "qp={qp}");

            // 3) YouTube chapter description from OsDocument
            let mut doc = create_empty_document("p_sh", "Share Doc", "2026-12-31T00:00:00Z");
            doc.assets.push(AxcutAsset {
                id: "a1".into(),
                kind: AssetKind::Video,
                label: "take.mp4".into(),
                original_path: "take.mp4".into(),
                proxy_path: None,
                waveform_path: None,
                duration_sec: Some(30.0),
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
                source_end_sec: Some(30.0),
                timeline_start_sec: 0.0,
                timeline_end_sec: 30.0,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: "take".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
            doc.markers.push(AxcutTimelineMarker {
                id: "m1".into(),
                asset_id: "a1".into(),
                t_ms: 12_000.0,
                label: Some("Feature".into()),
                color: None,
            });
            let doc_json = serde_json::to_string(&doc).unwrap();
            let mut doc_ptr: *mut OsDocument = std::ptr::null_mut();
            assert_eq!(
                os_document_parse(
                    doc_json.as_ptr() as *const c_char,
                    doc_json.len(),
                    &mut doc_ptr
                )
                .code,
                OsStatusCode::Ok
            );
            let mut desc_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_share_youtube_description(doc_ptr, &mut desc_out).code,
                OsStatusCode::Ok
            );
            let desc = take_owned_str(desc_out);
            assert!(desc.contains("0:00 Intro") && desc.contains("0:12 Feature"), "desc={desc}");
            os_document_destroy(doc_ptr);

            // 4) Import OAuth JSON
            let src_oauth = dir.join("downloaded-client.json");
            std::fs::write(
                &src_oauth,
                r#"{"installed":{"client_id":"ffi-cid.apps.googleusercontent.com","client_secret":"ffi-sec"}}"#,
            )
            .unwrap();
            let src_str = src_oauth.to_string_lossy().into_owned();
            let mut cid_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_share_import_oauth_json(
                    cfg_str.as_ptr() as *const c_char,
                    cfg_str.len(),
                    src_str.as_ptr() as *const c_char,
                    src_str.len(),
                    &mut cid_out,
                )
                .code,
                OsStatusCode::Ok
            );
            assert_eq!(take_owned_str(cid_out), "ffi-cid.apps.googleusercontent.com");

            // 5) Status with Drive connected in vault_json (isolated from YouTube)
            let vault_json = serde_json::json!({
                crate::sharing::VAULT_GOOGLE_DRIVE_ACCESS_TOKEN: "acc-drive-ffi",
                crate::sharing::VAULT_GOOGLE_DRIVE_REFRESH_TOKEN: "ref-drive-ffi",
                crate::sharing::VAULT_GOOGLE_DRIVE_EXPIRES_AT: "9999999999",
                crate::sharing::VAULT_GOOGLE_DRIVE_SCOPES: crate::sharing::GOOGLE_DRIVE_SCOPE,
            })
            .to_string();
            let mut st2_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_share_status_json(
                    cfg_str.as_ptr() as *const c_char,
                    cfg_str.len(),
                    vault_json.as_ptr() as *const c_char,
                    vault_json.len(),
                    &mut st2_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let st2: serde_json::Value = serde_json::from_str(&take_owned_str(st2_out)).unwrap();
            assert_eq!(st2["oauthClientConfigured"], true);
            assert_eq!(st2["driveConnected"], true);
            assert_eq!(st2["youtubeConnected"], false);
            assert_eq!(st2["googleConnected"], true);

            // 6) Async job end-to-end against loopback mock server + history + revoke
            let server = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = server.local_addr().unwrap().port();
            let base = format!("http://127.0.0.1:{port}");
            let base_srv = base.clone();
            let srv = std::thread::spawn(move || {
                for _ in 0..4 {
                    let Ok((mut stream, _)) = server.accept() else {
                        break;
                    };
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut req = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let hdr_end = loop {
                        let n = stream.read(&mut tmp).unwrap_or(0);
                        if n == 0 {
                            break req.len();
                        }
                        req.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&req[..hdr_end]).to_string();
                    let clen: usize = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse().ok())?
                        })
                        .unwrap_or(0);
                    while req.len() < hdr_end + clen {
                        let n = stream.read(&mut tmp).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        req.extend_from_slice(&tmp[..n]);
                    }
                    let first = head.lines().next().unwrap_or("");
                    let resp = if first.starts_with("POST /upload/drive") {
                        format!(
                            "HTTP/1.1 200 OK\r\nLocation: {base_srv}/put/ffi-drv\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                    } else if first.starts_with("PUT /put/ffi-drv") {
                        let b = r#"{"id":"drv_ffi_1","webViewLink":"https://drive.google.com/file/d/drv_ffi_1/view"}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                            b.len()
                        )
                    } else if first.starts_with("POST /drive/files/drv_ffi_1/permissions") {
                        let b = r#"{"id":"anyone"}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                            b.len()
                        )
                    } else if first.starts_with("POST /revoke") {
                        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    };
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
            });

            let prev_ep = std::env::var_os("OPENSCREEN_SHARE_LOOPBACK_BASE_URL");
            std::env::set_var("OPENSCREEN_SHARE_LOOPBACK_BASE_URL", &base);

            let vid = dir.join("demo.mp4");
            std::fs::write(&vid, vec![0x7au8; 2048]).unwrap();
            let job_req = serde_json::json!({
                "provider": "google-drive",
                "filePath": vid.to_string_lossy(),
                "title": "FFI Demo",
                "description": ""
            })
            .to_string();
            let mut job_ptr: *mut OsShareJob = std::ptr::null_mut();
            assert_eq!(
                os_app_share_job_start(
                    cfg_str.as_ptr() as *const c_char,
                    cfg_str.len(),
                    vault_json.as_ptr() as *const c_char,
                    vault_json.len(),
                    job_req.as_ptr() as *const c_char,
                    job_req.len(),
                    &mut job_ptr,
                )
                .code,
                OsStatusCode::Ok
            );
            assert!(!job_ptr.is_null());

            let final_snap = loop {
                let mut poll_out = OsOwnedStr::empty();
                assert_eq!(
                    os_app_share_job_poll_json(job_ptr, &mut poll_out).code,
                    OsStatusCode::Ok
                );
                let v: serde_json::Value =
                    serde_json::from_str(&take_owned_str(poll_out)).unwrap();
                let ph = v["phase"].as_str().unwrap_or("");
                if ph == "done" || ph == "error" {
                    break v;
                }
                std::thread::sleep(Duration::from_millis(15));
            };
            assert_eq!(final_snap["phase"], "done", "snap={final_snap}");
            assert_eq!(
                final_snap["outcome"]["url"],
                "https://drive.google.com/file/d/drv_ffi_1/view"
            );
            os_app_share_job_cancel(job_ptr);
            os_app_share_job_destroy(job_ptr);

            // 7) History contains the uploaded link
            let mut hist_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_share_history_json(
                    cfg_str.as_ptr() as *const c_char,
                    cfg_str.len(),
                    &mut hist_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let hist: serde_json::Value = serde_json::from_str(&take_owned_str(hist_out)).unwrap();
            assert_eq!(hist.as_array().unwrap().len(), 1);
            assert_eq!(hist[0]["remoteId"], "drv_ffi_1");

            // 8) Revoke returns all canonical keys to delete from host Keychain
            let mut rev_out = OsOwnedStr::empty();
            assert_eq!(
                os_app_share_revoke_json(
                    vault_json.as_ptr() as *const c_char,
                    vault_json.len(),
                    &mut rev_out,
                )
                .code,
                OsStatusCode::Ok
            );
            let rev: serde_json::Value = serde_json::from_str(&take_owned_str(rev_out)).unwrap();
            assert_eq!(rev["revokedTokensCount"], 1);
            assert_eq!(rev["deletedVaultKeys"].as_array().unwrap().len(), 12);

            match prev_ep {
                Some(v) => std::env::set_var("OPENSCREEN_SHARE_LOOPBACK_BASE_URL", v),
                None => std::env::remove_var("OPENSCREEN_SHARE_LOOPBACK_BASE_URL"),
            }
            let _ = srv.join();
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
