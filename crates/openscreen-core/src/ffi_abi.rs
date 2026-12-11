//! Pure C-ABI surface (`cbindgen`-ready) for macOS Swift / external native consumers.
//!
//! Ownership rules:
//! - Input string slices (`ptr`, `len`) are borrowed only for the duration of the call.
//! - Returned `OsOwnedStr` / `OsOwnedBytes` values MUST be released by calling
//!   [`os_str_free`] / [`os_bytes_free`].
//! - Opaque handles (`OsEngine*`, `OsDocument*`) MUST be released with their matching
//!   `*_destroy` entrypoint.

use std::ffi::{c_char, c_void};
use std::path::PathBuf;
use std::ptr;
use std::slice;

use crate::ai::PROVIDER_DEFINITIONS;
use crate::audio_live::resolve_audio_mix;
use crate::document::{parse_document_file, AxcutDocument};
use crate::scene::{build_scene_description, SceneOutput};
use crate::secrets::{
    migrate_electron_safestorage, InMemorySecretStore, NativeSafeStorageDecryptor,
    SafeStorageHandoffPayload,
};
use crate::store::ProjectStore;
use crate::stt::model_manifest_json;
use crate::surface::{compute_preview_viewport, validate_zero_copy_surface};
use crate::timeline::{resolve_native_position, resolve_playback_segments};

static CORE_VERSION_CSTR: &[u8] = b"0.3.0-phase4\0";

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsGpuBackend {
    D3D11 = 1,
    Metal = 2,
    VulkanDmabuf = 3,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OsGpuSurfaceDesc {
    pub backend: OsGpuBackend,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
    /// Platform surface handle:
    /// - Windows: `IDXGISwapChain1*` or `HWND`
    /// - macOS: `CAMetalLayer*`
    /// - Linux: DMA-BUF fd (`intptr_t`) or `VkSurfaceKHR`
    pub native_handle: *mut c_void,
    /// Optional shared GPU device pointer (`ID3D11Device*` / `MTLDevice*` / `VkDevice`).
    pub device_handle: *mut c_void,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsStatusCode {
    Ok = 0,
    InvalidArgument = 1,
    SchemaMismatch = 2,
    ValidationError = 3,
    IoError = 4,
    NotFound = 5,
    Internal = 6,
}

#[repr(C)]
#[derive(Debug)]
pub struct OsOwnedStr {
    pub ptr: *mut c_char,
    pub len: usize,
    pub cap: usize,
}

impl OsOwnedStr {
    pub fn empty() -> Self {
        Self {
            ptr: ptr::null_mut(),
            len: 0,
            cap: 0,
        }
    }

    pub fn from_string(s: String) -> Self {
        let mut bytes = s.into_bytes();
        let len = bytes.len();
        let cap = bytes.capacity();
        let ptr = bytes.as_mut_ptr() as *mut c_char;
        std::mem::forget(bytes);
        Self { ptr, len, cap }
    }
}

#[repr(C)]
#[derive(Debug)]
pub struct OsOwnedBytes {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl OsOwnedBytes {
    pub fn empty() -> Self {
        Self {
            ptr: ptr::null_mut(),
            len: 0,
            cap: 0,
        }
    }
}

#[repr(C)]
#[derive(Debug)]
pub struct OsStatus {
    pub code: OsStatusCode,
    pub message: OsOwnedStr,
}

impl OsStatus {
    fn ok() -> Self {
        Self {
            code: OsStatusCode::Ok,
            message: OsOwnedStr::empty(),
        }
    }

    fn err(code: OsStatusCode, msg: impl Into<String>) -> Self {
        Self {
            code,
            message: OsOwnedStr::from_string(msg.into()),
        }
    }
}

/// Opaque engine handle (lifecycle anchor for future capture/STT/AI/compositor services).
pub struct OsEngine {
    _marker: u8,
}

/// Opaque parsed `AxcutDocument` v9 handle.
pub struct OsDocument {
    doc: AxcutDocument,
}

#[no_mangle]
pub extern "C" fn os_core_version() -> *const c_char {
    CORE_VERSION_CSTR.as_ptr() as *const c_char
}

#[no_mangle]
pub extern "C" fn os_engine_create() -> *mut OsEngine {
    Box::into_raw(Box::new(OsEngine { _marker: 0 }))
}

/// # Safety
/// `engine` must be null or a valid pointer previously returned by [`os_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn os_engine_destroy(engine: *mut OsEngine) {
    if !engine.is_null() {
        drop(unsafe { Box::from_raw(engine) });
    }
}

/// # Safety
/// `s` must be an [`OsOwnedStr`] previously returned by `openscreen-core` and not yet freed.
#[no_mangle]
pub unsafe extern "C" fn os_str_free(s: OsOwnedStr) {
    if !s.ptr.is_null() && s.cap > 0 {
        drop(unsafe { Vec::from_raw_parts(s.ptr as *mut u8, s.len, s.cap) });
    }
}

/// # Safety
/// `b` must be an [`OsOwnedBytes`] previously returned by `openscreen-core` and not yet freed.
#[no_mangle]
pub unsafe extern "C" fn os_bytes_free(b: OsOwnedBytes) {
    if !b.ptr.is_null() && b.cap > 0 {
        drop(unsafe { Vec::from_raw_parts(b.ptr, b.len, b.cap) });
    }
}

/// Parse and forward-migrate an `.openscreen` JSON payload into an [`OsDocument`].
///
/// # Safety
/// - `json_ptr` must be valid for `json_len` UTF-8 bytes.
/// - `out_doc` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_document_parse(
    json_ptr: *const c_char,
    json_len: usize,
    out_doc: *mut *mut OsDocument,
) -> OsStatus {
    if json_ptr.is_null() || out_doc.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer passed to os_document_parse");
    }
    let bytes = unsafe { slice::from_raw_parts(json_ptr as *const u8, json_len) };
    let Ok(json_str) = std::str::from_utf8(bytes) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "document JSON is not valid UTF-8");
    };
    match parse_document_file(json_str) {
        Ok(doc) => {
            unsafe { *out_doc = Box::into_raw(Box::new(OsDocument { doc })) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::ValidationError, format!("{err:#}")),
    }
}

/// # Safety
/// `doc` must be null or a valid pointer returned by [`os_document_parse`].
#[no_mangle]
pub unsafe extern "C" fn os_document_destroy(doc: *mut OsDocument) {
    if !doc.is_null() {
        drop(unsafe { Box::from_raw(doc) });
    }
}

/// Serialize an [`OsDocument`] back to canonical v9 JSON.
///
/// # Safety
/// `doc` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_document_to_json(
    doc: *const OsDocument,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer passed to os_document_to_json");
    }
    let handle = unsafe { &*doc };
    match serde_json::to_string(&handle.doc) {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Build the `SceneDescription` JSON from an [`OsDocument`] for a target output size.
///
/// # Safety
/// `doc` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_document_build_scene_json(
    doc: *const OsDocument,
    width: u32,
    height: u32,
    fps: f64,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_json.is_null() || width == 0 || height == 0 {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid arguments to os_document_build_scene_json",
        );
    }
    let handle = unsafe { &*doc };
    let scene = build_scene_description(
        &handle.doc,
        SceneOutput {
            width,
            height,
            fps: if fps > 0.0 && fps.is_finite() {
                Some(fps)
            } else {
                None
            },
        },
    );
    match serde_json::to_string(&scene) {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Resolve a RAW timeline playhead (`raw_sec`) to `(clip_index, source_time_sec)`.
///
/// # Safety
/// `doc`, `out_clip_index`, and `out_source_sec` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_document_resolve_native_position(
    doc: *const OsDocument,
    raw_sec: f64,
    out_clip_index: *mut i32,
    out_source_sec: *mut f64,
) -> OsStatus {
    if doc.is_null() || out_clip_index.is_null() || out_source_sec.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer passed to os_document_resolve_native_position",
        );
    }
    let handle = unsafe { &*doc };
    let visible = resolve_playback_segments(&handle.doc.timeline.clips, &handle.doc.timeline.trim_ranges);
    match resolve_native_position(raw_sec, &visible, &handle.doc.timeline.clips) {
        Some(pos) => {
            unsafe {
                *out_clip_index = pos.clip_index as i32;
                *out_source_sec = pos.source_time_sec;
            }
            OsStatus::ok()
        }
        None => OsStatus::err(OsStatusCode::NotFound, "no playable segments in document"),
    }
}

/// Opaque `.openscreen` project repository handle for Swift/C consumers.
pub struct OsStore {
    store: ProjectStore,
}

unsafe fn slice_to_utf8<'a>(ptr: *const c_char, len: usize) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    let bytes = unsafe { slice::from_raw_parts(ptr as *const u8, len) };
    std::str::from_utf8(bytes).ok()
}

/// Open a persistent [`OsStore`] rooted at `projects_dir`.
///
/// # Safety
/// - `dir_ptr` must be valid for `dir_len` UTF-8 bytes.
/// - `out_store` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_store_open(
    dir_ptr: *const c_char,
    dir_len: usize,
    out_store: *mut *mut OsStore,
) -> OsStatus {
    if out_store.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_store");
    }
    let Some(dir) = (unsafe { slice_to_utf8(dir_ptr, dir_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid UTF-8 projects directory");
    };
    let store = ProjectStore::new(PathBuf::from(dir));
    unsafe { *out_store = Box::into_raw(Box::new(OsStore { store })) };
    OsStatus::ok()
}

/// # Safety
/// `store` must be null or a valid pointer returned by [`os_store_open`].
#[no_mangle]
pub unsafe extern "C" fn os_store_destroy(store: *mut OsStore) {
    if !store.is_null() {
        drop(unsafe { Box::from_raw(store) });
    }
}

/// Return all project summaries sorted descending by `updatedAt` as a JSON array.
///
/// # Safety
/// `store` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_store_list_projects_json(
    store: *const OsStore,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if store.is_null() || out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer passed to os_store_list_projects_json");
    }
    let handle = unsafe { &*store };
    match handle.store.list_projects().and_then(|list| Ok(serde_json::to_string(&list)?)) {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Create a new `.openscreen` project on disk and return an [`OsDocument`] handle.
///
/// # Safety
/// `store`, `title_ptr`, and `out_doc` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn os_store_create_project(
    store: *const OsStore,
    title_ptr: *const c_char,
    title_len: usize,
    out_doc: *mut *mut OsDocument,
) -> OsStatus {
    if store.is_null() || out_doc.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer passed to os_store_create_project");
    }
    let title = unsafe { slice_to_utf8(title_ptr, title_len) }.unwrap_or("Untitled Project");
    let handle = unsafe { &*store };
    match handle.store.create_project(title) {
        Ok(doc) => {
            unsafe { *out_doc = Box::into_raw(Box::new(OsDocument { doc })) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Load a project by ID from an [`OsStore`].
///
/// # Safety
/// `store`, `id_ptr`, and `out_doc` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn os_store_load_project(
    store: *const OsStore,
    id_ptr: *const c_char,
    id_len: usize,
    out_doc: *mut *mut OsDocument,
) -> OsStatus {
    if store.is_null() || out_doc.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer passed to os_store_load_project");
    }
    let Some(id) = (unsafe { slice_to_utf8(id_ptr, id_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid UTF-8 project id");
    };
    let handle = unsafe { &*store };
    match handle.store.get_project(id) {
        Ok(doc) => {
            unsafe { *out_doc = Box::into_raw(Box::new(OsDocument { doc })) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::NotFound, format!("{err:#}")),
    }
}

/// Atomically save an [`OsDocument`] into an [`OsStore`].
///
/// # Safety
/// `store` and `doc` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_store_save_document(
    store: *const OsStore,
    doc: *mut OsDocument,
) -> OsStatus {
    if store.is_null() || doc.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer passed to os_store_save_document");
    }
    let store_handle = unsafe { &*store };
    let doc_handle = unsafe { &mut *doc };
    match store_handle.store.save_project(doc_handle.doc.clone()) {
        Ok(saved) => {
            doc_handle.doc = saved;
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Create an in-memory checkpoint for `doc` inside `store` and return its summary JSON.
///
/// # Safety
/// `store`, `doc`, and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_store_checkpoint_create_json(
    store: *const OsStore,
    doc: *const OsDocument,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if store.is_null() || doc.is_null() || out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer passed to os_store_checkpoint_create_json",
        );
    }
    let store_handle = unsafe { &*store };
    let doc_handle = unsafe { &*doc };
    match store_handle
        .store
        .create_checkpoint(&doc_handle.doc, None)
        .and_then(|summary| Ok(serde_json::to_string(&summary)?))
    {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Return the pinned STT + CTC aligner model manifest JSON.
///
/// # Safety
/// `out_json` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_stt_model_manifest_json(out_json: *mut OsOwnedStr) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    match model_manifest_json() {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Return the static multi-provider LLM registry metadata JSON.
///
/// # Safety
/// `out_json` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_ai_providers_json(out_json: *mut OsOwnedStr) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    match serde_json::to_string_pretty(PROVIDER_DEFINITIONS) {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Inspect and optionally dry-run migrate legacy Electron `safeStorage` files (`user_data_dir`)
/// or an optional handoff JSON payload, returning a [`MigrationReport`] JSON.
///
/// # Safety
/// - `user_data_ptr` must be valid for `user_data_len` UTF-8 bytes.
/// - `handoff_ptr` may be null if `handoff_len == 0`.
/// - `out_report_json` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_migrate_safestorage_json(
    user_data_ptr: *const c_char,
    user_data_len: usize,
    handoff_ptr: *const c_char,
    handoff_len: usize,
    dry_run: bool,
    out_report_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_report_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_report_json");
    }
    let Some(dir) = (unsafe { slice_to_utf8(user_data_ptr, user_data_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid UTF-8 user_data_dir");
    };
    let handoff: Option<SafeStorageHandoffPayload> = if !handoff_ptr.is_null() && handoff_len > 0 {
        let Some(h_str) = (unsafe { slice_to_utf8(handoff_ptr, handoff_len) }) else {
            return OsStatus::err(OsStatusCode::InvalidArgument, "invalid UTF-8 handoff JSON");
        };
        match serde_json::from_str(h_str) {
            Ok(parsed) => Some(parsed),
            Err(err) => {
                return OsStatus::err(
                    OsStatusCode::ValidationError,
                    format!("invalid handoff JSON: {err}"),
                )
            }
        }
    } else {
        None
    };

    let vault = InMemorySecretStore::new();
    match migrate_electron_safestorage(
        &PathBuf::from(dir),
        handoff.as_ref(),
        &NativeSafeStorageDecryptor,
        &vault,
        dry_run,
    )
    .and_then(|rep| Ok(serde_json::to_string_pretty(&rep)?))
    {
        Ok(json) => {
            unsafe { *out_report_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// C-ABI viewport rectangle returned by [`os_surface_compute_viewport`].
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OsViewportRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

/// Resolve the real-time [`AudioMixerPlan`] JSON at `timeline_sec` for a parsed [`OsDocument`].
///
/// # Safety
/// `doc` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_audio_resolve_mix_json(
    doc: *const OsDocument,
    timeline_sec: f64,
    mute_recording: bool,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_json.is_null() || !timeline_sec.is_finite() || timeline_sec < 0.0 {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid arguments to os_audio_resolve_mix_json",
        );
    }
    let handle = unsafe { &*doc };
    let plan = resolve_audio_mix(&handle.doc, timeline_sec, mute_recording);
    match serde_json::to_string(&plan) {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Compute aspect-preserving letterboxed viewport coordinates for a native preview container.
///
/// # Safety
/// `out_rect` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_surface_compute_viewport(
    container_w: f32,
    container_h: f32,
    scene_w: f32,
    scene_h: f32,
    padding_px: f32,
    out_rect: *mut OsViewportRect,
) -> OsStatus {
    if out_rect.is_null() || !container_w.is_finite() || !container_h.is_finite() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "invalid arguments to os_surface_compute_viewport",
        );
    }
    let vp = compute_preview_viewport(container_w, container_h, scene_w, scene_h, padding_px);
    unsafe {
        *out_rect = OsViewportRect {
            x: vp.x,
            y: vp.y,
            width: vp.width,
            height: vp.height,
            scale: vp.scale,
        };
    }
    OsStatus::ok()
}

/// Validate a zero-copy GPU surface descriptor before binding a platform swapchain/`CAMetalLayer`.
///
/// # Safety
/// `desc` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_surface_validate_zero_copy(desc: *const OsGpuSurfaceDesc) -> OsStatus {
    if desc.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null surface descriptor");
    }
    let surface = unsafe { &*desc };
    match validate_zero_copy_surface(surface) {
        Ok(()) => OsStatus::ok(),
        Err(msg) => OsStatus::err(OsStatusCode::ValidationError, msg),
    }
}
