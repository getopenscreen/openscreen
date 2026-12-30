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

use crate::audio_live::{resolve_audio_mix, AtomicPlaybackClock};
use crate::commands::{apply_command_raw, CommandHistory, CommandOutcome, DocumentCommand};
use crate::document::{parse_document_file, validate_document, AxcutDocument};
use crate::export::{build_export_plan, ExportConfig};
use crate::perf_telemetry::PerfTelemetry;
use crate::scene::{build_scene_description, SceneOutput};
use crate::secrets::{
    migrate_electron_safestorage, InMemorySecretStore, NativeSafeStorageDecryptor,
    SafeStorageHandoffPayload,
};
use crate::store::ProjectStore;
use crate::stt::{
    model_manifest_json, normalize_whisper_inference, parse_backend, SttTiming, SttTransport,
    TcpWhisperTransport,
};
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

    pub fn from_vec(mut bytes: Vec<u8>) -> Self {
        let len = bytes.len();
        let cap = bytes.capacity();
        let ptr = bytes.as_mut_ptr();
        std::mem::forget(bytes);
        Self { ptr, len, cap }
    }
}

#[repr(C)]
#[derive(Debug)]
pub struct OsStatus {
    pub code: OsStatusCode,
    pub message: OsOwnedStr,
}

impl OsStatus {
    pub fn ok() -> Self {
        Self {
            code: OsStatusCode::Ok,
            message: OsOwnedStr::empty(),
        }
    }

    pub fn err(code: OsStatusCode, msg: impl Into<String>) -> Self {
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

impl OsDocument {
    pub fn from_doc(doc: AxcutDocument) -> Self {
        Self { doc }
    }

    pub fn doc(&self) -> &AxcutDocument {
        &self.doc
    }

    pub fn doc_mut(&mut self) -> &mut AxcutDocument {
        &mut self.doc
    }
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

/// Opaque Undo/Redo [`CommandHistory`] handle for Swift/C consumers.
pub struct OsHistory {
    history: CommandHistory,
}

impl OsHistory {
    pub fn inner(&self) -> &CommandHistory {
        &self.history
    }

    pub fn inner_mut(&mut self) -> &mut CommandHistory {
        &mut self.history
    }
}

#[no_mangle]
pub extern "C" fn os_history_create() -> *mut OsHistory {
    Box::into_raw(Box::new(OsHistory {
        history: CommandHistory::default(),
    }))
}

/// # Safety
/// `history` must be null or a pointer previously returned by [`os_history_create`].
#[no_mangle]
pub unsafe extern "C" fn os_history_destroy(history: *mut OsHistory) {
    if !history.is_null() {
        drop(unsafe { Box::from_raw(history) });
    }
}

/// Apply a [`DocumentCommand`] JSON onto `doc` (optionally recording Undo/Redo in `history`).
///
/// # Safety
/// - `doc`, `cmd_json_ptr`, and `out_result_json` must be valid non-null pointers.
/// - `history` may be null if Undo/Redo tracking is not requested.
#[no_mangle]
pub unsafe extern "C" fn os_command_apply_json(
    doc: *mut OsDocument,
    history: *mut OsHistory,
    cmd_json_ptr: *const c_char,
    cmd_json_len: usize,
    out_result_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_result_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer in os_command_apply_json");
    }
    let Some(cmd_str) = (unsafe { slice_to_utf8(cmd_json_ptr, cmd_json_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid UTF-8 command JSON");
    };
    let cmd: DocumentCommand = match serde_json::from_str(cmd_str) {
        Ok(c) => c,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid command JSON: {err}"))
        }
    };

    let doc_handle = unsafe { &mut *doc };
    let outcome_res = if history.is_null() {
        let mut next = doc_handle.doc.clone();
        apply_command_raw(&mut next, cmd).and_then(|(label, created_id)| {
            validate_document(&next)?;
            doc_handle.doc = next;
            Ok(CommandOutcome {
                label,
                created_id,
                can_undo: false,
                can_redo: false,
            })
        })
    } else {
        let hist_handle = unsafe { &mut *history };
        hist_handle.history.apply(&mut doc_handle.doc, cmd)
    };

    match outcome_res.and_then(|o| Ok(serde_json::to_string(&o)?)) {
        Ok(json) => {
            unsafe { *out_result_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::ValidationError, format!("{err:#}")),
    }
}

/// Undo the latest command recorded in `history`, restoring `doc`.
///
/// # Safety
/// `doc`, `history`, and `out_label` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_undo(
    doc: *mut OsDocument,
    history: *mut OsHistory,
    out_label: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || history.is_null() || out_label.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer in os_undo");
    }
    let doc_handle = unsafe { &mut *doc };
    let hist_handle = unsafe { &mut *history };
    match hist_handle.history.undo(&mut doc_handle.doc) {
        Some(label) => {
            unsafe { *out_label = OsOwnedStr::from_string(label) };
            OsStatus::ok()
        }
        None => OsStatus::err(OsStatusCode::NotFound, "nothing to undo"),
    }
}

/// Redo the last undone command recorded in `history`, updating `doc`.
///
/// # Safety
/// `doc`, `history`, and `out_label` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_redo(
    doc: *mut OsDocument,
    history: *mut OsHistory,
    out_label: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || history.is_null() || out_label.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer in os_redo");
    }
    let doc_handle = unsafe { &mut *doc };
    let hist_handle = unsafe { &mut *history };
    match hist_handle.history.redo(&mut doc_handle.doc) {
        Some(label) => {
            unsafe { *out_label = OsOwnedStr::from_string(label) };
            OsStatus::ok()
        }
        None => OsStatus::err(OsStatusCode::NotFound, "nothing to redo"),
    }
}

/// Execute STT transcription against a running loopback `whisper-stt-server` (`/inference`),
/// returning aligned [`SttTranscribeResponse`] JSON.
///
/// # Safety
/// `req_json_ptr` and `out_result_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_stt_transcribe_json(
    req_json_ptr: *const c_char,
    req_json_len: usize,
    out_result_json: *mut OsOwnedStr,
) -> OsStatus {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct SttReq {
        wav_path: PathBuf,
        #[serde(default = "default_host")]
        host: String,
        port: u16,
        #[serde(default)]
        language: Option<String>,
        #[serde(default)]
        prompt: Option<String>,
        #[serde(default)]
        backend: Option<String>,
        #[serde(default)]
        duration_sec: Option<f64>,
    }
    fn default_host() -> String {
        "127.0.0.1".to_string()
    }

    if out_result_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_result_json");
    }
    let Some(req_str) = (unsafe { slice_to_utf8(req_json_ptr, req_json_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid UTF-8 STT request JSON");
    };
    let req: SttReq = match serde_json::from_str(req_str) {
        Ok(r) => r,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid STT request JSON: {err}"))
        }
    };
    let wav_bytes = match std::fs::read(&req.wav_path) {
        Ok(b) => b,
        Err(err) => {
            return OsStatus::err(OsStatusCode::IoError, format!("failed to read WAV: {err}"))
        }
    };
    let fname = req
        .wav_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("audio.wav");
    let client = TcpWhisperTransport::new(req.host, req.port);
    match client.infer(&wav_bytes, fname, req.language.as_deref(), req.prompt.as_deref()) {
        Ok(raw) => {
            let normalized = normalize_whisper_inference(
                req.wav_path,
                parse_backend(req.backend.as_deref()),
                raw,
                None,
                req.duration_sec,
                SttTiming::default(),
            );
            match serde_json::to_string(&normalized) {
                Ok(json) => {
                    unsafe { *out_result_json = OsOwnedStr::from_string(json) };
                    OsStatus::ok()
                }
                Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
            }
        }
        Err(err) => OsStatus::err(OsStatusCode::IoError, format!("{err:#}")),
    }
}

/// Compile an [`ExportPlan`] JSON from `doc` and an [`ExportConfig`] JSON payload.
///
/// # Safety
/// `doc`, `cfg_json_ptr`, and `out_plan_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_export_plan_json(
    doc: *const OsDocument,
    cfg_json_ptr: *const c_char,
    cfg_json_len: usize,
    out_plan_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_plan_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer in os_export_plan_json");
    }
    let Some(cfg_str) = (unsafe { slice_to_utf8(cfg_json_ptr, cfg_json_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid UTF-8 ExportConfig JSON");
    };
    let cfg: ExportConfig = match serde_json::from_str(cfg_str) {
        Ok(c) => c,
        Err(err) => {
            return OsStatus::err(OsStatusCode::ValidationError, format!("invalid ExportConfig JSON: {err}"))
        }
    };
    let handle = unsafe { &*doc };
    match build_export_plan(&handle.doc, &cfg).and_then(|p| Ok(serde_json::to_string(&p)?)) {
        Ok(json) => {
            unsafe { *out_plan_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::ValidationError, format!("{err:#}")),
    }
}

/// Opaque opt-in performance telemetry handle (`OPENSCREEN_PERF_LOG`).
pub struct OsPerfTelemetry {
    telemetry: PerfTelemetry,
}

/// Create an [`OsPerfTelemetry`] handle configured from `OPENSCREEN_PERF_LOG`.
#[no_mangle]
pub extern "C" fn os_perf_create_from_env() -> *mut OsPerfTelemetry {
    Box::into_raw(Box::new(OsPerfTelemetry {
        telemetry: PerfTelemetry::from_env(),
    }))
}

/// Create an enabled [`OsPerfTelemetry`] handle writing JSON summaries to `path`.
///
/// # Safety
/// `path_ptr` must be valid for `path_len` UTF-8 bytes (or null/0 to create a disabled handle).
#[no_mangle]
pub unsafe extern "C" fn os_perf_create_with_path(
    path_ptr: *const c_char,
    path_len: usize,
) -> *mut OsPerfTelemetry {
    let telemetry = if !path_ptr.is_null() && path_len > 0 {
        match unsafe { slice_to_utf8(path_ptr, path_len) } {
            Some(p) if !p.is_empty() => PerfTelemetry::with_path(PathBuf::from(p)),
            _ => PerfTelemetry::disabled(),
        }
    } else {
        PerfTelemetry::disabled()
    };
    Box::into_raw(Box::new(OsPerfTelemetry { telemetry }))
}

/// # Safety
/// `perf` must be null or a valid pointer previously returned by `os_perf_create_*`.
#[no_mangle]
pub unsafe extern "C" fn os_perf_destroy(perf: *mut OsPerfTelemetry) {
    if !perf.is_null() {
        drop(unsafe { Box::from_raw(perf) });
    }
}

/// Return `true` when telemetry is active.
///
/// # Safety
/// `perf` may be null (returns `false`).
#[no_mangle]
pub unsafe extern "C" fn os_perf_is_enabled(perf: *const OsPerfTelemetry) -> bool {
    if perf.is_null() {
        return false;
    }
    unsafe { &*perf }.telemetry.is_enabled()
}

/// Record a presented UI frame sample. Pass negative/NaN `mouse_to_present_ms` when unavailable.
///
/// # Safety
/// `perf` may be null (no-op).
#[no_mangle]
pub unsafe extern "C" fn os_perf_record_ui_frame(
    perf: *const OsPerfTelemetry,
    frame_ms: f64,
    playing: bool,
    scrubbing: bool,
    timeline_sec: f64,
    mouse_to_present_ms: f64,
) {
    if perf.is_null() {
        return;
    }
    let m2p = if mouse_to_present_ms.is_finite() && mouse_to_present_ms >= 0.0 {
        Some(mouse_to_present_ms)
    } else {
        None
    };
    unsafe { &*perf }
        .telemetry
        .record_ui_frame(frame_ms, playing, scrubbing, timeline_sec, m2p);
}

/// Record an accessibility tree sync (UIA / VoiceOver / AT-SPI).
///
/// # Safety
/// `perf` may be null (no-op).
#[no_mangle]
pub unsafe extern "C" fn os_perf_record_a11y_sync(
    perf: *const OsPerfTelemetry,
    during_scrub: bool,
) {
    if perf.is_null() {
        return;
    }
    unsafe { &*perf }.telemetry.record_a11y_sync(during_scrub);
}

/// Record a video decode sample. `is_hw`: `-1` = unknown, `0` = software, `1` = hardware.
///
/// # Safety
/// `perf` may be null (no-op); `backend_ptr` may be null if `backend_len == 0`.
#[no_mangle]
pub unsafe extern "C" fn os_perf_record_video_decode(
    perf: *const OsPerfTelemetry,
    decode_ms: f64,
    cache_hit: bool,
    keyframe_preview: bool,
    is_hw: i8,
    backend_ptr: *const c_char,
    backend_len: usize,
) {
    if perf.is_null() {
        return;
    }
    let hw = match is_hw {
        v if v > 0 => Some(true),
        0 => Some(false),
        _ => None,
    };
    let backend = if !backend_ptr.is_null() && backend_len > 0 {
        unsafe { slice_to_utf8(backend_ptr, backend_len) }
    } else {
        None
    };
    unsafe { &*perf }.telemetry.record_video_decode_with_backend(
        decode_ms,
        cache_hit,
        keyframe_preview,
        hw,
        backend,
    );
}

/// Immediately flush the telemetry JSON summary to disk.
///
/// # Safety
/// `perf` may be null (no-op).
#[no_mangle]
pub unsafe extern "C" fn os_perf_flush(perf: *const OsPerfTelemetry) {
    if perf.is_null() {
        return;
    }
    unsafe { &*perf }.telemetry.flush_now();
}

/// Serialize the current telemetry summary report to JSON without waiting for periodic flush.
///
/// # Safety
/// `perf` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_perf_report_json(
    perf: *const OsPerfTelemetry,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if perf.is_null() || out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer in os_perf_report_json");
    }
    let Some(report) = unsafe { &*perf }.telemetry.snapshot_report() else {
        return OsStatus::err(OsStatusCode::NotFound, "telemetry is disabled");
    };
    match serde_json::to_string(&report) {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Opaque lock-free playback clock handle bridging UI and native audio threads.
pub struct OsPlaybackClock {
    clock: AtomicPlaybackClock,
}

#[no_mangle]
pub extern "C" fn os_clock_create() -> *mut OsPlaybackClock {
    Box::into_raw(Box::new(OsPlaybackClock {
        clock: AtomicPlaybackClock::new(),
    }))
}

/// # Safety
/// `clock` must be null or a valid pointer previously returned by [`os_clock_create`].
#[no_mangle]
pub unsafe extern "C" fn os_clock_destroy(clock: *mut OsPlaybackClock) {
    if !clock.is_null() {
        drop(unsafe { Box::from_raw(clock) });
    }
}

/// # Safety
/// `clock` may be null (no-op).
#[no_mangle]
pub unsafe extern "C" fn os_clock_set_audio_active(clock: *const OsPlaybackClock, active: bool) {
    if !clock.is_null() {
        unsafe { &*clock }.clock.set_audio_active(active);
    }
}

/// # Safety
/// `clock` may be null (returns `false`).
#[no_mangle]
pub unsafe extern "C" fn os_clock_is_audio_active(clock: *const OsPlaybackClock) -> bool {
    if clock.is_null() {
        return false;
    }
    unsafe { &*clock }.clock.is_audio_active()
}

/// # Safety
/// `clock` may be null (no-op).
#[no_mangle]
pub unsafe extern "C" fn os_clock_request_seek(clock: *const OsPlaybackClock, sec: f64) {
    if !clock.is_null() {
        unsafe { &*clock }.clock.request_seek(sec);
    }
}

/// # Safety
/// `clock` may be null (no-op).
#[no_mangle]
pub unsafe extern "C" fn os_clock_set_playing(
    clock: *const OsPlaybackClock,
    playing: bool,
    current_sec: f64,
) {
    if !clock.is_null() {
        unsafe { &*clock }.clock.set_playing(playing, current_sec);
    }
}

/// # Safety
/// `clock` may be null (no-op).
#[no_mangle]
pub unsafe extern "C" fn os_clock_publish_audio_state(
    clock: *const OsPlaybackClock,
    heard_sec: f64,
    written_sec: f64,
    effective_rate: f64,
    playing: bool,
) {
    if !clock.is_null() {
        unsafe { &*clock }
            .clock
            .publish_audio_state(heard_sec, written_sec, effective_rate, playing);
    }
}

/// # Safety
/// `clock`, `out_heard_sec`, and `out_playing` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_clock_read_heard_state(
    clock: *const OsPlaybackClock,
    out_heard_sec: *mut f64,
    out_playing: *mut bool,
) -> OsStatus {
    if clock.is_null() || out_heard_sec.is_null() || out_playing.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_clock_read_heard_state",
        );
    }
    let (heard, playing) = unsafe { &*clock }.clock.read_heard_state();
    unsafe {
        *out_heard_sec = heard;
        *out_playing = playing;
    }
    OsStatus::ok()
}

/// Export canonical Studio Voice Enhance DSP constants (`VOICE_ENHANCE_HPF_HZ`, `VOICE_ENHANCE_BOOST`).
///
/// # Safety
/// Either pointer may be null (skipped) or a valid writable `f32` pointer.
#[no_mangle]
pub unsafe extern "C" fn os_audio_voice_enhance_constants(
    out_hpf_hz: *mut f32,
    out_boost: *mut f32,
) {
    if !out_hpf_hz.is_null() {
        unsafe { *out_hpf_hz = crate::audio_dsp::VOICE_ENHANCE_HPF_HZ };
    }
    if !out_boost.is_null() {
        unsafe { *out_boost = crate::audio_dsp::VOICE_ENHANCE_BOOST };
    }
}

/// Opaque handle owning a stateful DeepFilterNet3 + Studio Vocal Clarity processor.
pub struct OsVoiceEnhanceHandle(crate::audio_dsp::VoiceEnhanceDsp);

/// Allocate a new neural Voice Enhance processor for `sample_rate_hz`.
#[no_mangle]
pub extern "C" fn os_voice_enhance_create(sample_rate_hz: f32) -> *mut OsVoiceEnhanceHandle {
    Box::into_raw(Box::new(OsVoiceEnhanceHandle(
        crate::audio_dsp::VoiceEnhanceDsp::new(sample_rate_hz),
    )))
}

/// Pre-initialize the neural model weights for `channels` (1 or 2) off the real-time thread.
///
/// # Safety
/// `handle` must be null or a valid pointer returned by `os_voice_enhance_create`.
#[no_mangle]
pub unsafe extern "C" fn os_voice_enhance_warm_up(
    handle: *mut OsVoiceEnhanceHandle,
    channels: u32,
) {
    if let Some(h) = unsafe { handle.as_mut() } {
        if channels <= 1 {
            h.0.warm_up_mono();
        } else {
            h.0.warm_up_stereo();
        }
    }
}

/// Reset filter, compressor, resampler, and ring-buffer state.
///
/// # Safety
/// `handle` must be null or a valid pointer returned by `os_voice_enhance_create`.
#[no_mangle]
pub unsafe extern "C" fn os_voice_enhance_reset(handle: *mut OsVoiceEnhanceHandle) {
    if let Some(h) = unsafe { handle.as_mut() } {
        h.0.reset();
    }
}

/// Process `sample_count` mono `f32` samples in place.
///
/// # Safety
/// `handle` must be valid and `samples` must be valid for `sample_count` writable `f32`s.
#[no_mangle]
pub unsafe extern "C" fn os_voice_enhance_process_mono(
    handle: *mut OsVoiceEnhanceHandle,
    samples: *mut f32,
    sample_count: usize,
) {
    if let Some(h) = unsafe { handle.as_mut() } {
        if !samples.is_null() && sample_count > 0 {
            let slice = unsafe { std::slice::from_raw_parts_mut(samples, sample_count) };
            h.0.process_mono(slice);
        }
    }
}

/// Process `sample_count` interleaved stereo `f32` samples in place.
///
/// # Safety
/// `handle` must be valid and `samples` must be valid for `sample_count` writable `f32`s.
#[no_mangle]
pub unsafe extern "C" fn os_voice_enhance_process_interleaved_stereo(
    handle: *mut OsVoiceEnhanceHandle,
    samples: *mut f32,
    sample_count: usize,
) {
    if let Some(h) = unsafe { handle.as_mut() } {
        if !samples.is_null() && sample_count > 0 {
            let slice = unsafe { std::slice::from_raw_parts_mut(samples, sample_count) };
            h.0.process_interleaved_stereo(slice);
        }
    }
}

/// Process `frame_count` planar stereo frames `(left, right)` in place.
///
/// # Safety
/// `handle` must be valid and `left`/`right` must each be valid for `frame_count` writable `f32`s.
#[no_mangle]
pub unsafe extern "C" fn os_voice_enhance_process_planar_stereo(
    handle: *mut OsVoiceEnhanceHandle,
    left: *mut f32,
    right: *mut f32,
    frame_count: usize,
) {
    if let Some(h) = unsafe { handle.as_mut() } {
        if !left.is_null() && !right.is_null() && frame_count > 0 {
            let l = unsafe { std::slice::from_raw_parts_mut(left, frame_count) };
            let r = unsafe { std::slice::from_raw_parts_mut(right, frame_count) };
            h.0.process_planar_stereo(l, r);
        }
    }
}

/// Destroy a handle returned by `os_voice_enhance_create`.
///
/// # Safety
/// `handle` must be null or a unique pointer returned by `os_voice_enhance_create`.
#[no_mangle]
pub unsafe extern "C" fn os_voice_enhance_destroy(handle: *mut OsVoiceEnhanceHandle) {
    if !handle.is_null() {
        drop(unsafe { Box::from_raw(handle) });
    }
}

/// Downmix `frame_count` planar stereo frames `(left, right)` in place to balanced mono
/// (`m = 0.5 * (L + R)` into both channels, `Issue #1868`).
///
/// # Safety
/// `left` and `right` must each be valid for `frame_count` writable `f32`s.
#[no_mangle]
pub unsafe extern "C" fn os_audio_mix_planar_stereo_to_mono(
    left: *mut f32,
    right: *mut f32,
    frame_count: usize,
) {
    if !left.is_null() && !right.is_null() && frame_count > 0 {
        let l = unsafe { std::slice::from_raw_parts_mut(left, frame_count) };
        let r = unsafe { std::slice::from_raw_parts_mut(right, frame_count) };
        crate::audio_dsp::mix_planar_stereo_slices_to_mono(l, r);
    }
}

/// Downmix `sample_count` interleaved stereo `f32` samples `[L0, R0, ...]` in place to
/// balanced mono (`m = 0.5 * (L + R)`, `Issue #1868`).
///
/// # Safety
/// `samples` must be valid for `sample_count` writable `f32`s.
#[no_mangle]
pub unsafe extern "C" fn os_audio_mix_interleaved_stereo_to_mono(
    samples: *mut f32,
    sample_count: usize,
) {
    if !samples.is_null() && sample_count >= 2 {
        let slice = unsafe { std::slice::from_raw_parts_mut(samples, sample_count) };
        crate::audio_dsp::mix_interleaved_stereo_to_mono(slice);
    }
}

/// Returns `true` when `doc` has Mix Stereo → Mono (`legacyEditor.mixToMono`) enabled.
///
/// # Safety
/// `doc` must be null or a valid `OsDocument` pointer.
#[no_mangle]
pub unsafe extern "C" fn os_document_mix_to_mono(doc: *const OsDocument) -> bool {
    let Some(doc) = (unsafe { doc.as_ref() }) else {
        return false;
    };
    doc.doc.mix_to_mono()
}

/// Export the resolved loudness preset and LUFS target of `doc` as JSON
/// (`{"loudnessPreset":"podcast","loudnessTargetLufs":-16.0}`).
///
/// # Safety
/// `doc` must be a valid `OsDocument` pointer and `out_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_document_loudness_preset_json(
    doc: *const OsDocument,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(doc) = (unsafe { doc.as_ref() }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null doc");
    };
    let preset = doc.doc.loudness_preset();
    let payload = serde_json::json!({
        "loudnessPreset": preset.as_str(),
        "loudnessTargetLufs": preset.target_lufs(),
    });
    match serde_json::to_string(&payload) {
        Ok(s) => {
            unsafe { *out_json = OsOwnedStr::from_string(s) };
            OsStatus::ok()
        }
        Err(e) => OsStatus::err(OsStatusCode::Internal, e.to_string()),
    }
}

/// Compute the canonical v2.5 single-color gradient CSS string (`oneColorGradient`).
///
/// # Safety
/// `hex_ptr` must be valid for `hex_len` UTF-8 bytes and `out_css` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_style_one_color_gradient(
    hex_ptr: *const c_char,
    hex_len: usize,
    out_css: *mut OsOwnedStr,
) -> OsStatus {
    if out_css.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_css");
    }
    let Some(hex) = (unsafe { slice_to_utf8(hex_ptr, hex_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid UTF-8 hex color");
    };
    let css = crate::style_math::one_color_gradient(hex);
    unsafe { *out_css = OsOwnedStr::from_string(css) };
    OsStatus::ok()
}

/// Extract the lowercase `#rrggbb` seed color from a CSS `linear-gradient(...)` string.
/// Returns `OsStatusCode::NotFound` if `css` is not a valid linear gradient.
///
/// # Safety
/// `css_ptr` must be valid for `css_len` UTF-8 bytes and `out_hex` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_style_gradient_seed_color(
    css_ptr: *const c_char,
    css_len: usize,
    out_hex: *mut OsOwnedStr,
) -> OsStatus {
    if out_hex.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_hex");
    }
    let Some(css) = (unsafe { slice_to_utf8(css_ptr, css_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid UTF-8 gradient CSS");
    };
    match crate::style_math::gradient_seed_color(css) {
        Some(hex) => {
            unsafe { *out_hex = OsOwnedStr::from_string(hex) };
            OsStatus::ok()
        }
        None => OsStatus::err(OsStatusCode::NotFound, "not a linear-gradient CSS string"),
    }
}

/// Parse a CSS `linear-gradient(...)` string into JSON `{ angleDeg, startRgb, endRgb }`.
/// Returns `OsStatusCode::NotFound` if `css` is not a valid linear gradient.
///
/// # Safety
/// `css_ptr` must be valid for `css_len` UTF-8 bytes and `out_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_style_parse_gradient_json(
    css_ptr: *const c_char,
    css_len: usize,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null out_json");
    }
    let Some(css) = (unsafe { slice_to_utf8(css_ptr, css_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid UTF-8 gradient CSS");
    };
    let Some(parsed) = crate::style_math::parse_css_gradient_stops_and_angle(css) else {
        return OsStatus::err(OsStatusCode::NotFound, "not a linear-gradient CSS string");
    };
    match serde_json::to_string(&parsed) {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Compute output-format metadata JSON `{ nativeFormats, autoDims, formatFillAvailability, isAutoAvailable }`.
///
/// # Safety
/// `doc` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_document_output_format_info_json(
    doc: *const OsDocument,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_document_output_format_info_json",
        );
    }
    let info = crate::style_math::output_format_info(&unsafe { &*doc }.doc);
    match serde_json::to_string(&info) {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Resolve updated `webcamRoundness` when switching mask shape (preserves user-tuned values).
///
/// # Safety
/// `old_shape_ptr` and `new_shape_ptr` must be valid UTF-8 slices of the given lengths.
#[no_mangle]
pub unsafe extern "C" fn os_style_resolve_webcam_roundness(
    old_shape_ptr: *const c_char,
    old_shape_len: usize,
    new_shape_ptr: *const c_char,
    new_shape_len: usize,
    current: f64,
) -> f64 {
    let old_shape = unsafe { slice_to_utf8(old_shape_ptr, old_shape_len) }.unwrap_or("square");
    let new_shape = unsafe { slice_to_utf8(new_shape_ptr, new_shape_len) }.unwrap_or("square");
    crate::style_math::resolve_webcam_roundness_for_shape(old_shape, new_shape, current)
}

/// Place, size (percent of the box the annotation is measured against) and letters of an annotation.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OsAnnotationGeometry {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub font_size: f64,
}

/// What is really drawn of annotation `id`, for its selection frame: letters and plate, arrow or
/// image. `aspect` is the width over the height of the box the annotation is measured against.
///
/// # Safety
/// `doc` and `out` must be valid non-null pointers, and `id_ptr` valid for `id_len` UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn os_annotation_drawn_rect(
    doc: *const OsDocument,
    id_ptr: *const c_char,
    id_len: usize,
    aspect: f64,
    out: *mut OsAnnotationGeometry,
) -> OsStatus {
    if doc.is_null() || out.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer in os_annotation_drawn_rect");
    }
    let d = &unsafe { &*doc }.doc;
    let id = unsafe { slice_to_utf8(id_ptr, id_len) };
    let Some(ann) = d.annotations.iter().find(|a| Some(a.id.as_str()) == id) else {
        return OsStatus::err(OsStatusCode::NotFound, "no such annotation");
    };
    let frame_aspect = crate::scene::resolve_document_aspect_ratio(d, None);
    let placed = crate::annotation_space::placed(ann, frame_aspect);
    let [x, y, width, height] = crate::annotation_space::drawn_rect(&placed, aspect, frame_aspect);
    unsafe {
        *out = OsAnnotationGeometry { x, y, width, height, font_size: ann.style.font_size };
    }
    OsStatus::ok()
}

/// Where a gesture takes annotation `id`, `start` being its geometry when the gesture began. The
/// document is not changed. See `crate::annotation_space::drag` for `handle_*`, `dx` and `dy`.
///
/// # Safety
/// `doc`, `start` and `out` must be valid non-null pointers, and `id_ptr` valid for `id_len` UTF-8
/// bytes.
#[no_mangle]
pub unsafe extern "C" fn os_annotation_drag(
    doc: *const OsDocument,
    id_ptr: *const c_char,
    id_len: usize,
    start: *const OsAnnotationGeometry,
    handle_x: i8,
    handle_y: i8,
    dx: f64,
    dy: f64,
    aspect: f64,
    out: *mut OsAnnotationGeometry,
) -> OsStatus {
    if doc.is_null() || start.is_null() || out.is_null() {
        return OsStatus::err(OsStatusCode::InvalidArgument, "null pointer in os_annotation_drag");
    }
    let id = unsafe { slice_to_utf8(id_ptr, id_len) };
    let annotations = &unsafe { &*doc }.doc.annotations;
    let Some(ann) = annotations.iter().find(|a| Some(a.id.as_str()) == id) else {
        return OsStatus::err(OsStatusCode::NotFound, "no such annotation");
    };
    let from = unsafe { *start };
    let mut ann = ann.clone();
    ann.position = crate::document::Point2D { x: from.x, y: from.y };
    ann.size = crate::document::Size2D { width: from.width, height: from.height };
    ann.style.font_size = from.font_size;
    let to = crate::annotation_space::drag(
        &ann,
        [handle_x.signum(), handle_y.signum()],
        [dx, dy],
        aspect,
    );
    unsafe {
        *out = OsAnnotationGeometry {
            x: to.position.x,
            y: to.position.y,
            width: to.size.width,
            height: to.size.height,
            font_size: to.style.font_size,
        };
    }
    OsStatus::ok()
}

/// Project canonical coalesced timeline pills (`1ms` SSOT epsilon) as JSON:
/// `{ zooms, annotations, layouts, trims, speeds, coalesceEpsilonSec }`.
///
/// # Safety
/// `doc` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_document_timeline_pills_json(
    doc: *const OsDocument,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct RegionPillDto {
        start: f64,
        end: f64,
        ids: Vec<String>,
        identity: String,
    }
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct LayoutPillDto {
        start: f64,
        end: f64,
        ids: Vec<String>,
        identity: String,
        preset: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pip_anchor: Option<String>,
    }
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct TrimPillDto {
        start: f64,
        end: f64,
        ids: Vec<String>,
    }
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct SpeedPillDto {
        start: f64,
        end: f64,
        ids: Vec<String>,
        identity: String,
    }
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct TimelinePillsDto {
        zooms: Vec<RegionPillDto>,
        annotations: Vec<RegionPillDto>,
        layouts: Vec<LayoutPillDto>,
        trims: Vec<TrimPillDto>,
        speeds: Vec<SpeedPillDto>,
        coalesce_epsilon_sec: f64,
    }

    if doc.is_null() || out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_document_timeline_pills_json",
        );
    }
    let d = &unsafe { &*doc }.doc;
    let layouts = if d.layout_regions.as_ref().is_none_or(Vec::is_empty) {
        Vec::new()
    } else {
        crate::layout_regions::layout_runs(d)
            .into_iter()
            .map(|p| LayoutPillDto {
                start: p.start,
                end: p.end,
                ids: p.ids,
                identity: p.identity,
                preset: p.member.preset.as_str().to_owned(),
                pip_anchor: p.member.pip_anchor.map(|a| a.as_str().to_owned()),
            })
            .collect()
    };
    let payload = TimelinePillsDto {
        zooms: crate::timeline::pills::region_pills(&d.zoom_ranges)
            .into_iter()
            .map(|p| RegionPillDto {
                start: p.start,
                end: p.end,
                ids: p.ids,
                identity: p.identity,
            })
            .collect(),
        annotations: crate::timeline::pills::region_pills(&d.annotations)
            .into_iter()
            .map(|p| RegionPillDto {
                start: p.start,
                end: p.end,
                ids: p.ids,
                identity: p.identity,
            })
            .collect(),
        layouts,
        trims: crate::timeline::pills::trim_pills(d)
            .into_iter()
            .map(|p| TrimPillDto {
                start: p.start,
                end: p.end,
                ids: p.ids,
            })
            .collect(),
        speeds: crate::timeline::pills::speed_pills(&d.timeline.speed_ranges)
            .into_iter()
            .map(|p| SpeedPillDto {
                start: p.start,
                end: p.end,
                ids: p.ids,
                identity: p.identity,
            })
            .collect(),
        coalesce_epsilon_sec: crate::timeline::DEFAULT_COALESCE_EPSILON_SEC,
    };
    match serde_json::to_string(&payload) {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Run pure-Rust WebRTC AEC3 on `voice_wav` against `system_wav`, writing 48 kHz mono PCM16 to
/// `out_wav` atomically and returning the serialized `AecReport` JSON in `out_report_json`.
///
/// # Safety
/// Path slices must be valid UTF-8 for their respective lengths; `out_report_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_audio_process_echo_cancellation(
    voice_ptr: *const c_char,
    voice_len: usize,
    system_ptr: *const c_char,
    system_len: usize,
    out_ptr: *const c_char,
    out_len: usize,
    out_report_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_report_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_report_json in os_audio_process_echo_cancellation",
        );
    }
    let Some(voice) = (unsafe { slice_to_utf8(voice_ptr, voice_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid voice path UTF-8");
    };
    let Some(system) = (unsafe { slice_to_utf8(system_ptr, system_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid system path UTF-8");
    };
    let Some(out) = (unsafe { slice_to_utf8(out_ptr, out_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid output path UTF-8");
    };
    match crate::audio_aec::process_echo_cancellation(
        std::path::Path::new(voice),
        std::path::Path::new(system),
        std::path::Path::new(out),
    ) {
        Ok(report) => match serde_json::to_string(&report) {
            Ok(json) => {
                unsafe { *out_report_json = OsOwnedStr::from_string(json) };
                OsStatus::ok()
            }
            Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
        },
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Returns `true` if any clip in `doc` has both a `-voice.wav` and a `-system.wav` AEC reference.
///
/// # Safety
/// `doc` must be null or a valid pointer returned by `os_document_*`.
#[no_mangle]
pub unsafe extern "C" fn os_document_has_aec_reference(doc: *const OsDocument) -> bool {
    let Some(d) = (unsafe { doc.as_ref() }) else {
        return false;
    };
    crate::take_sounds::doc_has_aec_reference(&d.doc)
}

/// Compute raw and exported timeline clock readouts as JSON (`#1806`).
///
/// # Safety
/// `doc` and `out_json` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_document_transport_clock_json(
    doc: *const OsDocument,
    raw_sec: f64,
    output_mode: bool,
    out_json: *mut OsOwnedStr,
) -> OsStatus {
    if doc.is_null() || out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_document_transport_clock_json",
        );
    }
    let mode = if output_mode {
        crate::audio_live::TransportClockMode::Output
    } else {
        crate::audio_live::TransportClockMode::Timeline
    };
    let readout = crate::audio_live::transport_clock_readout(&unsafe { &*doc }.doc, raw_sec, mode);
    match serde_json::to_string(&readout) {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Return the number of remaining uncut `[silence]` pills in the document transcript (`#1807`).
///
/// # Safety
/// `doc` may be null (returns `0`) or a valid [`OsDocument`] pointer.
#[no_mangle]
pub unsafe extern "C" fn os_document_transcript_silence_count(doc: *const OsDocument) -> usize {
    if doc.is_null() {
        return 0;
    }
    crate::transcript_ops::count_transcript_silences(&unsafe { &*doc }.doc)
}

/// Clone `doc` with the optional "Made with OpenScreen" end-credit annotation appended (`#1702`).
/// Caller must free `*out_doc` with [`os_document_destroy`].
///
/// # Safety
/// `doc` and `out_doc` must be valid non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn os_document_clone_with_made_with_credit(
    doc: *const OsDocument,
    out_doc: *mut *mut OsDocument,
) -> OsStatus {
    if doc.is_null() || out_doc.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null pointer in os_document_clone_with_made_with_credit",
        );
    }
    let cloned = crate::export::with_made_with_credit(&unsafe { &*doc }.doc);
    unsafe { *out_doc = Box::into_raw(Box::new(OsDocument { doc: cloned })) };
    OsStatus::ok()
}

/// Return the prefilled X share intent URL for exports rendered with the OpenScreen credit (`#1702`).
///
/// # Safety
/// `out_url` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_export_made_with_share_url(out_url: *mut OsOwnedStr) -> OsStatus {
    if out_url.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_url in os_export_made_with_share_url",
        );
    }
    unsafe { *out_url = OsOwnedStr::from_string(crate::export::made_with_share_url()) };
    OsStatus::ok()
}

/// Serialize the canonical built-in LUT presets catalog as JSON (`#1869`).
///
/// # Safety
/// `out_json` must be a valid non-null pointer.
#[no_mangle]
pub unsafe extern "C" fn os_lut_list_builtins_json(out_json: *mut OsOwnedStr) -> OsStatus {
    if out_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_json in os_lut_list_builtins_json",
        );
    }
    match serde_json::to_string(crate::lut::BUILTIN_LUT_PRESETS) {
        Ok(json) => {
            unsafe { *out_json = OsOwnedStr::from_string(json) };
            OsStatus::ok()
        }
        Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
    }
}

/// Validate an Adobe `.cube` LUT file on disk and return its summary JSON (`#1869`).
///
/// # Safety
/// `path_ptr` must be valid for `path_len` UTF-8 bytes and `out_summary_json` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn os_lut_validate_cube_file(
    path_ptr: *const c_char,
    path_len: usize,
    out_summary_json: *mut OsOwnedStr,
) -> OsStatus {
    if out_summary_json.is_null() {
        return OsStatus::err(
            OsStatusCode::InvalidArgument,
            "null out_summary_json in os_lut_validate_cube_file",
        );
    }
    let Some(path_str) = (unsafe { slice_to_utf8(path_ptr, path_len) }) else {
        return OsStatus::err(OsStatusCode::InvalidArgument, "invalid UTF-8 LUT file path");
    };
    match crate::lut::validate_cube_file(std::path::Path::new(path_str)) {
        Ok(summary) => match serde_json::to_string(&summary) {
            Ok(json) => {
                unsafe { *out_summary_json = OsOwnedStr::from_string(json) };
                OsStatus::ok()
            }
            Err(err) => OsStatus::err(OsStatusCode::Internal, format!("{err:#}")),
        },
        Err(err) => OsStatus::err(OsStatusCode::ValidationError, format!("{err:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perf_and_clock_ffi_roundtrip() {
        let tmp = std::env::temp_dir().join(format!(
            "openscreen-core-ffi-perf-{}.json",
            std::process::id()
        ));
        let path_str = tmp.to_string_lossy().to_string();
        unsafe {
            let perf = os_perf_create_with_path(path_str.as_ptr() as *const c_char, path_str.len());
            assert!(os_perf_is_enabled(perf));
            os_perf_record_ui_frame(perf, 4.0, true, false, 1.25, 2.5);
            os_perf_record_a11y_sync(perf, false);
            let backend = "videotoolbox";
            os_perf_record_video_decode(
                perf,
                1.8,
                false,
                true,
                1,
                backend.as_ptr() as *const c_char,
                backend.len(),
            );
            let mut out = OsOwnedStr::empty();
            let status = os_perf_report_json(perf, &mut out);
            assert_eq!(status.code, OsStatusCode::Ok);
            let s = std::str::from_utf8(slice::from_raw_parts(out.ptr as *const u8, out.len))
                .unwrap()
                .to_string();
            assert!(s.contains("\"videotoolbox\""));
            assert!(s.contains("\"a11y_syncs_total\":1"));
            os_str_free(out);
            os_perf_flush(perf);
            os_perf_destroy(perf);
        }
        let _ = std::fs::remove_file(&tmp);

        unsafe {
            let clk = os_clock_create();
            assert!(!os_clock_is_audio_active(clk));
            os_clock_set_audio_active(clk, true);
            assert!(os_clock_is_audio_active(clk));
            os_clock_set_playing(clk, true, 2.0);
            let mut heard = 0.0;
            let mut playing = false;
            let st = os_clock_read_heard_state(clk, &mut heard, &mut playing);
            assert_eq!(st.code, OsStatusCode::Ok);
            assert!(playing);
            assert!((2.0..=2.07).contains(&heard));
            os_clock_destroy(clk);
        }
    }

    #[test]
    fn ssot_audio_style_and_pills_ffi_exports_work() {
        unsafe {
            let mut hpf = 0.0_f32;
            let mut boost = 0.0_f32;
            os_audio_voice_enhance_constants(&mut hpf, &mut boost);
            assert_eq!(hpf, 85.0);
            assert_eq!(boost, 1.496);

            let hex = "#000000";
            let mut css = OsOwnedStr::empty();
            assert_eq!(
                os_style_one_color_gradient(hex.as_ptr() as *const c_char, hex.len(), &mut css).code,
                OsStatusCode::Ok
            );
            let css_s = std::str::from_utf8(slice::from_raw_parts(css.ptr as *const u8, css.len))
                .unwrap()
                .to_string();
            assert_eq!(css_s, "linear-gradient(135deg, #595959, #787878)");
            os_str_free(css);

            let mut seed = OsOwnedStr::empty();
            assert_eq!(
                os_style_gradient_seed_color(css_s.as_ptr() as *const c_char, css_s.len(), &mut seed)
                    .code,
                OsStatusCode::Ok
            );
            let seed_s =
                std::str::from_utf8(slice::from_raw_parts(seed.ptr as *const u8, seed.len))
                    .unwrap()
                    .to_string();
            assert_eq!(seed_s, "#595959");
            os_str_free(seed);

            let mut parsed = OsOwnedStr::empty();
            assert_eq!(
                os_style_parse_gradient_json(
                    css_s.as_ptr() as *const c_char,
                    css_s.len(),
                    &mut parsed
                )
                .code,
                OsStatusCode::Ok
            );
            let parsed_s =
                std::str::from_utf8(slice::from_raw_parts(parsed.ptr as *const u8, parsed.len))
                    .unwrap()
                    .to_string();
            assert!(parsed_s.contains("\"angleDeg\":135.0"));
            os_str_free(parsed);

            let old = "square";
            let new = "rectangle";
            let r = os_style_resolve_webcam_roundness(
                old.as_ptr() as *const c_char,
                old.len(),
                new.as_ptr() as *const c_char,
                new.len(),
                0.7,
            );
            assert_eq!(r, 0.4);

            let empty_doc =
                crate::document::create_empty_document("ffi_p", "Pills", "2026-12-20T00:00:00Z");
            let doc_json = serde_json::to_string(&empty_doc).unwrap();
            let mut doc_ptr: *mut OsDocument = std::ptr::null_mut();
            assert_eq!(
                os_document_parse(doc_json.as_ptr() as *const c_char, doc_json.len(), &mut doc_ptr)
                    .code,
                OsStatusCode::Ok
            );
            let mut fmt_out = OsOwnedStr::empty();
            assert_eq!(
                os_document_output_format_info_json(doc_ptr, &mut fmt_out).code,
                OsStatusCode::Ok
            );
            let fmt_s =
                std::str::from_utf8(slice::from_raw_parts(fmt_out.ptr as *const u8, fmt_out.len))
                    .unwrap()
                    .to_string();
            assert!(fmt_s.contains("\"formatFillAvailability\":\"none\""));
            os_str_free(fmt_out);

            let mut pills_out = OsOwnedStr::empty();
            assert_eq!(
                os_document_timeline_pills_json(doc_ptr, &mut pills_out).code,
                OsStatusCode::Ok
            );
            let pills_s =
                std::str::from_utf8(slice::from_raw_parts(pills_out.ptr as *const u8, pills_out.len))
                    .unwrap()
                    .to_string();
            assert!(pills_s.contains("\"coalesceEpsilonSec\":0.001"));
            os_str_free(pills_out);

            // Mix-to-Mono & Loudness Preset C-ABI verification (#1868, #1853)
            assert!(!os_document_mix_to_mono(doc_ptr));
            let mut lufs_out = OsOwnedStr::empty();
            assert_eq!(
                os_document_loudness_preset_json(doc_ptr, &mut lufs_out).code,
                OsStatusCode::Ok
            );
            let lufs_s =
                std::str::from_utf8(slice::from_raw_parts(lufs_out.ptr as *const u8, lufs_out.len))
                    .unwrap()
                    .to_string();
            assert!(lufs_s.contains("\"loudnessPreset\":\"podcast\""));
            assert!(lufs_s.contains("-16.0"));
            os_str_free(lufs_out);

            let mut left = [0.0_f32, 0.0, 0.0];
            let mut right = [0.8_f32, -0.4, 0.2];
            os_audio_mix_planar_stereo_to_mono(left.as_mut_ptr(), right.as_mut_ptr(), 3);
            assert_eq!(left, [0.4, -0.2, 0.1]);
            assert_eq!(right, [0.4, -0.2, 0.1]);

            let mut inter = [0.0_f32, 0.6, -0.8, 0.0];
            os_audio_mix_interleaved_stereo_to_mono(inter.as_mut_ptr(), 4);
            assert_eq!(inter, [0.3, 0.3, -0.4, -0.4]);

            os_document_destroy(doc_ptr);
        }
    }

    #[test]
    fn lut_ffi_exports_list_builtins_and_validate_cube_files() {
        let valid_path = std::env::temp_dir().join(format!(
            "openscreen-core-ffi-lut-valid-{}.cube",
            std::process::id()
        ));
        let invalid_path = std::env::temp_dir().join(format!(
            "openscreen-core-ffi-lut-invalid-{}.cube",
            std::process::id()
        ));
        let valid_cube = "\
            TITLE \"FFI Valid Cube\"\n\
            LUT_3D_SIZE 2\n\
            0 0 0\n1 0 0\n0 1 0\n1 1 0\n\
            0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
        std::fs::write(&valid_path, valid_cube).unwrap();
        std::fs::write(&invalid_path, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();

        unsafe {
            let mut builtins = OsOwnedStr::empty();
            assert_eq!(os_lut_list_builtins_json(&mut builtins).code, OsStatusCode::Ok);
            let builtins_s = std::str::from_utf8(slice::from_raw_parts(
                builtins.ptr as *const u8,
                builtins.len,
            ))
            .unwrap()
            .to_string();
            assert!(builtins_s.contains("\"crisp-studio\""));
            assert!(builtins_s.contains("\"clean-bw\""));
            os_str_free(builtins);

            let valid_s = valid_path.to_string_lossy().to_string();
            let mut summary = OsOwnedStr::empty();
            let st_ok = os_lut_validate_cube_file(
                valid_s.as_ptr() as *const c_char,
                valid_s.len(),
                &mut summary,
            );
            assert_eq!(st_ok.code, OsStatusCode::Ok);
            let sum_s = std::str::from_utf8(slice::from_raw_parts(
                summary.ptr as *const u8,
                summary.len,
            ))
            .unwrap()
            .to_string();
            assert!(sum_s.contains("\"title\":\"FFI Valid Cube\""));
            assert!(sum_s.contains("\"sourceSize\":2"));
            assert!(sum_s.contains("\"packedSize\":2"));
            os_str_free(summary);

            let invalid_s = invalid_path.to_string_lossy().to_string();
            let mut err_summary = OsOwnedStr::empty();
            let st_err = os_lut_validate_cube_file(
                invalid_s.as_ptr() as *const c_char,
                invalid_s.len(),
                &mut err_summary,
            );
            assert_eq!(st_err.code, OsStatusCode::ValidationError);
            os_str_free(st_err.message);
        }

        let _ = std::fs::remove_file(&valid_path);
        let _ = std::fs::remove_file(&invalid_path);
    }
}
