//! Pure C-ABI surface (`cbindgen`-ready) for macOS Swift / external native consumers.
//!
//! Ownership rules:
//! - Input string slices (`ptr`, `len`) are borrowed only for the duration of the call.
//! - Returned `OsOwnedStr` / `OsOwnedBytes` values MUST be released by calling
//!   [`os_str_free`] / [`os_bytes_free`].
//! - Opaque handles (`OsEngine*`, `OsDocument*`) MUST be released with their matching
//!   `*_destroy` entrypoint.

use std::ffi::{c_char, c_void};
use std::ptr;
use std::slice;

use crate::document::{parse_document_file, AxcutDocument};
use crate::scene::{build_scene_description, SceneOutput};
use crate::timeline::{resolve_native_position, resolve_playback_segments};

static CORE_VERSION_CSTR: &[u8] = b"0.1.0-phase0\0";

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
