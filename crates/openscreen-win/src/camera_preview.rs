//! Native Windows live camera preview engine (Media Foundation `IMFSourceReader` +
//! `IMFDXGIDeviceManager`), zero-disk-I/O shared-memory active-recording bridge matching
//! `wgc-capture.exe`, and floating camera preview window state/layout (v2.5.0 parity).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::ui_model::{RectF, UiAutomationNode, UiaRole};

// ── Shared-Memory Live Webcam Preview Contract (exact match with wgc-capture) ──

pub const WEBCAM_SHM_MAGIC: u32 = 0x4D43_534F; // "OSCM"
pub const WEBCAM_SHM_VERSION: u32 = 1;
pub const WEBCAM_SHM_FORMAT_BGRA8: u32 = 1;
pub const WEBCAM_SHM_MAX_WIDTH: u32 = 640;
pub const WEBCAM_SHM_MAX_HEIGHT: u32 = 360;
pub const WEBCAM_SHM_SLOT_BYTES: usize = 640 * 360 * 4; // 921_600
pub const WEBCAM_SHM_HEADER_BYTES: usize = 128;
pub const WEBCAM_SHM_SLOT0_OFFSET: usize = 128;
pub const WEBCAM_SHM_SLOT1_OFFSET: usize = 128 + WEBCAM_SHM_SLOT_BYTES; // 921_728
pub const WEBCAM_SHM_TOTAL_BYTES: usize = 128 + 2 * WEBCAM_SHM_SLOT_BYTES; // 1_843_328

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct WebcamPreviewSlotMeta {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: u32,
    pub timestamp_us: u64,
    pub seq: u64,
}

#[repr(C)]
pub struct WebcamPreviewShmHeader {
    pub magic: u32,
    pub version: u32,
    pub active_slot: u32,
    pub format: u32,
    pub seq: AtomicU64,
    pub timestamp_us: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub slot_bytes: u32,
    pub slot0_offset: u32,
    pub slot1_offset: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub slots: [WebcamPreviewSlotMeta; 2],
}

const _: () = assert!(std::mem::size_of::<WebcamPreviewSlotMeta>() == 32);
const _: () = assert!(std::mem::size_of::<WebcamPreviewShmHeader>() == WEBCAM_SHM_HEADER_BYTES);

/// Latest unmirrored top-down BGRA8 live camera frame shared across all 3 preview surfaces
/// (Floating Camera Preview `HWND`, Editor `RecStage`, and HUD `DeviceSettings`).
#[derive(Clone, Debug, Default)]
pub struct LiveCameraFrame {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Tear-free read of the active slot from a mapped `WebcamPreviewShmHeader` buffer.
/// Returns `Some((new_seq, LiveCameraFrame))` when a newer valid frame was read cleanly.
///
/// # Safety
/// `base` must point to at least `WEBCAM_SHM_TOTAL_BYTES` readable bytes aligned to 8 bytes.
pub unsafe fn try_read_shm_frame(
    base: *const u8,
    last_seq: u64,
) -> Option<(u64, LiveCameraFrame)> {
    if base.is_null() {
        return None;
    }
    let header = &*(base as *const WebcamPreviewShmHeader);
    if header.magic != WEBCAM_SHM_MAGIC || header.version != WEBCAM_SHM_VERSION {
        return None;
    }
    let slot_bytes = header.slot_bytes as usize;
    let slot0_off = header.slot0_offset as usize;
    let slot1_off = header.slot1_offset as usize;
    if slot_bytes == 0
        || slot0_off < WEBCAM_SHM_HEADER_BYTES
        || slot1_off < WEBCAM_SHM_HEADER_BYTES
        || slot0_off.saturating_add(slot_bytes) > WEBCAM_SHM_TOTAL_BYTES
        || slot1_off.saturating_add(slot_bytes) > WEBCAM_SHM_TOTAL_BYTES
    {
        return None;
    }

    for _ in 0..3 {
        let seq1 = header.seq.load(Ordering::Acquire);
        if seq1 == 0 || seq1 == last_seq {
            return None;
        }
        let slot = ((seq1 - 1) & 1) as usize;
        let meta = std::ptr::read_volatile(&header.slots[slot]);
        if meta.width == 0
            || meta.width > WEBCAM_SHM_MAX_WIDTH
            || meta.height == 0
            || meta.height > WEBCAM_SHM_MAX_HEIGHT
            || meta.format != WEBCAM_SHM_FORMAT_BGRA8
        {
            return None;
        }
        let min_stride = meta.width.checked_mul(4)?;
        if meta.stride < min_stride {
            return None;
        }
        let total_src = (meta.stride as usize).checked_mul(meta.height as usize)?;
        if total_src > slot_bytes {
            return None;
        }
        let src_off = if slot == 0 { slot0_off } else { slot1_off };
        let dst_row_bytes = (meta.width as usize) * 4;
        let mut bgra = vec![0_u8; dst_row_bytes * (meta.height as usize)];
        let src_ptr = base.add(src_off);
        if meta.stride as usize == dst_row_bytes {
            std::ptr::copy_nonoverlapping(src_ptr, bgra.as_mut_ptr(), dst_row_bytes * (meta.height as usize));
        } else {
            for y in 0..(meta.height as usize) {
                std::ptr::copy_nonoverlapping(
                    src_ptr.add(y * (meta.stride as usize)),
                    bgra.as_mut_ptr().add(y * dst_row_bytes),
                    dst_row_bytes,
                );
            }
        }
        // Guarantee opaque alpha (255) for premultiplied DirectComposition / D2D blits.
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }

        std::sync::atomic::fence(Ordering::Acquire);
        let seq2 = header.seq.load(Ordering::Acquire);
        if seq2 == seq1 {
            return Some((
                seq1,
                LiveCameraFrame {
                    seq: seq1,
                    width: meta.width,
                    height: meta.height,
                    bgra,
                },
            ));
        }
    }
    None
}

// ── Floating Camera Preview Window State & Layout (exact v2.5.0 parity) ──────

pub const CAMERA_PREVIEW_SIZES: [f32; 3] = [160.0, 224.0, 320.0];
pub const CAMERA_PREVIEW_FRAME_PADDING: f32 = 8.0;
pub const CAMERA_PREVIEW_GAP_ABOVE_HUD: f32 = 12.0;
pub const CAMERA_PREVIEW_WORKAREA_MARGIN: f32 = 12.0;
pub const CAMERA_PREVIEW_RADIUS: f32 = 12.0;
pub const CAMERA_PREVIEW_BTN_SIZE: f32 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraPreviewButton {
    Hide,
    Smaller,
    Larger,
}

#[derive(Debug, Clone)]
pub struct FloatingCameraState {
    pub size_index: usize,
    pub aspect_ratio: f32,
    pub custom_pos: Option<(i32, i32)>,
    pub hovered: bool,
    pub hover_btn: Option<CameraPreviewButton>,
    pub visible: bool,
    pub has_live_frame: bool,
    pub mirror_x: bool,
    pub last_rendered_seq: u64,
}

impl Default for FloatingCameraState {
    fn default() -> Self {
        Self {
            size_index: 1, // 224px default matching v2.5.0
            aspect_ratio: 16.0 / 9.0,
            custom_pos: None,
            hovered: false,
            hover_btn: None,
            visible: false,
            has_live_frame: false,
            mirror_x: true,
            last_rendered_seq: 0,
        }
    }
}

impl FloatingCameraState {
    pub fn inner_width(&self) -> f32 {
        CAMERA_PREVIEW_SIZES[self.size_index.min(CAMERA_PREVIEW_SIZES.len() - 1)]
    }

    pub fn update_aspect_from_frame(&mut self, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 {
            return false;
        }
        let next = (width as f32 / height as f32).clamp(0.5, 2.5);
        if (next - self.aspect_ratio).abs() > 0.03 {
            self.aspect_ratio = next;
            true
        } else {
            false
        }
    }

    pub fn window_size_dip(&self) -> (f32, f32) {
        let inner_w = self.inner_width();
        let inner_h = (inner_w / self.aspect_ratio.clamp(0.5, 2.5)).round().max(64.0);
        (
            inner_w + CAMERA_PREVIEW_FRAME_PADDING * 2.0,
            inner_h + CAMERA_PREVIEW_FRAME_PADDING * 2.0,
        )
    }

    pub fn step_smaller(&mut self) -> bool {
        if self.size_index > 0 {
            self.size_index -= 1;
            true
        } else {
            false
        }
    }

    pub fn step_larger(&mut self) -> bool {
        if self.size_index + 1 < CAMERA_PREVIEW_SIZES.len() {
            self.size_index += 1;
            true
        } else {
            false
        }
    }

    pub fn frame_rect_local(&self) -> RectF {
        let (ww, wh) = self.window_size_dip();
        let p = CAMERA_PREVIEW_FRAME_PADDING;
        RectF {
            x: p,
            y: p,
            width: (ww - p * 2.0).max(2.0),
            height: (wh - p * 2.0).max(2.0),
        }
    }

    pub fn hide_btn_rect_local(&self) -> RectF {
        let fr = self.frame_rect_local();
        let s = CAMERA_PREVIEW_BTN_SIZE;
        RectF {
            x: fr.x + fr.width - 8.0 - s,
            y: fr.y + 8.0,
            width: s,
            height: s,
        }
    }

    pub fn smaller_btn_rect_local(&self) -> RectF {
        let fr = self.frame_rect_local();
        let s = CAMERA_PREVIEW_BTN_SIZE;
        let gap = 4.0;
        let group_w = s * 2.0 + gap;
        RectF {
            x: fr.x + (fr.width - group_w) * 0.5,
            y: fr.y + fr.height - 8.0 - s,
            width: s,
            height: s,
        }
    }

    pub fn larger_btn_rect_local(&self) -> RectF {
        let sm = self.smaller_btn_rect_local();
        RectF {
            x: sm.x + CAMERA_PREVIEW_BTN_SIZE + 4.0,
            y: sm.y,
            width: CAMERA_PREVIEW_BTN_SIZE,
            height: CAMERA_PREVIEW_BTN_SIZE,
        }
    }

    pub fn hit_test_button(&self, lx: f32, ly: f32) -> Option<CameraPreviewButton> {
        if self.hide_btn_rect_local().contains(lx, ly) {
            return Some(CameraPreviewButton::Hide);
        }
        if self.smaller_btn_rect_local().contains(lx, ly) {
            return Some(CameraPreviewButton::Smaller);
        }
        if self.larger_btn_rect_local().contains(lx, ly) {
            return Some(CameraPreviewButton::Larger);
        }
        None
    }

    /// Compute outer screen bounds `(x, y, w, h)` in physical pixels matching `electron/cameraPreview.ts`:
    /// right-aligned with the HUD bar, `12 DIP` above the HUD bar's top edge, clamped to `work_area`.
    pub fn compute_screen_bounds_px(
        &self,
        hud_bar_screen_px: (i32, i32, i32, i32), // (left, top, right, bottom)
        work_area_px: (i32, i32, i32, i32),      // (left, top, right, bottom)
        scale: f32,
    ) -> (i32, i32, i32, i32) {
        let (wd, hd) = self.window_size_dip();
        let w = (wd * scale).round().max(32.0) as i32;
        let h = (hd * scale).round().max(32.0) as i32;
        let pad = (CAMERA_PREVIEW_FRAME_PADDING * scale).round() as i32;
        let gap = (CAMERA_PREVIEW_GAP_ABOVE_HUD * scale).round() as i32;
        let margin = (CAMERA_PREVIEW_WORKAREA_MARGIN * scale).round() as i32;

        let (wa_l, wa_t, wa_r, wa_b) = work_area_px;
        let (raw_x, raw_y) = if let Some((cx, cy)) = self.custom_pos {
            (cx, cy)
        } else {
            let (_hl, ht, hr, _hb) = hud_bar_screen_px;
            // Right-align inner preview edge with HUD bar's right edge, 12px above HUD top edge.
            let x = hr - w + pad;
            let y = ht - h - gap + pad;
            (x, y)
        };

        let min_x = wa_l + margin - pad;
        let max_x = (wa_r - margin - w + pad).max(min_x);
        let min_y = wa_t + margin - pad;
        let max_y = (wa_b - margin - h + pad).max(min_y);
        (raw_x.clamp(min_x, max_x), raw_y.clamp(min_y, max_y), w, h)
    }

    pub fn build_uia_tree(&self) -> UiAutomationNode {
        let (ww, wh) = self.window_size_dip();
        UiAutomationNode {
            automation_id: "cameraPreview.root".into(),
            role: UiaRole::Window,
            name: "Camera Preview".into(),
            locale: "en".into(),
            rtl: false,
            bounds: RectF {
                x: 0.0,
                y: 0.0,
                width: ww,
                height: wh,
            },
            value: Some(format!("{}px", self.inner_width() as i32)),
            children: vec![
                UiAutomationNode {
                    automation_id: "cameraPreview.hide".into(),
                    role: UiaRole::Button,
                    name: "Hide camera preview".into(),
                    locale: "en".into(),
                    rtl: false,
                    bounds: self.hide_btn_rect_local(),
                    value: None,
                    children: Vec::new(),
                },
                UiAutomationNode {
                    automation_id: "cameraPreview.smaller".into(),
                    role: UiaRole::Button,
                    name: "Smaller preview".into(),
                    locale: "en".into(),
                    rtl: false,
                    bounds: self.smaller_btn_rect_local(),
                    value: Some((self.size_index > 0).to_string()),
                    children: Vec::new(),
                },
                UiAutomationNode {
                    automation_id: "cameraPreview.larger".into(),
                    role: UiaRole::Button,
                    name: "Larger preview".into(),
                    locale: "en".into(),
                    rtl: false,
                    bounds: self.larger_btn_rect_local(),
                    value: Some((self.size_index + 1 < CAMERA_PREVIEW_SIZES.len()).to_string()),
                    children: Vec::new(),
                },
            ],
        }
    }
}

#[inline]
fn compute_preview_target_size(src_w: u32, src_h: u32) -> (u32, u32) {
    if src_w <= WEBCAM_SHM_MAX_WIDTH && src_h <= WEBCAM_SHM_MAX_HEIGHT {
        (src_w, src_h)
    } else {
        let sx = WEBCAM_SHM_MAX_WIDTH as f32 / src_w as f32;
        let sy = WEBCAM_SHM_MAX_HEIGHT as f32 / src_h as f32;
        let s = sx.min(sy);
        (
            ((src_w as f32 * s).round() as u32).clamp(2, WEBCAM_SHM_MAX_WIDTH),
            ((src_h as f32 * s).round() as u32).clamp(2, WEBCAM_SHM_MAX_HEIGHT),
        )
    }
}

/// Convert raw top-down or bottom-up RGB32/BGRX bytes into aspect-preserving top-down BGRA8
/// (alpha forced to `255`), downscaling only when exceeding `640×360`.
pub fn normalize_rgb32_to_preview_bgra(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    src_stride: i32,
) -> Option<(u32, u32, Vec<u8>)> {
    if src_w == 0 || src_h == 0 || src_stride == 0 {
        return None;
    }
    let abs_stride = src_stride.unsigned_abs() as usize;
    let min_row = (src_w as usize).checked_mul(4)?;
    if abs_stride < min_row {
        return None;
    }
    let needed = abs_stride.checked_mul(src_h as usize)?;
    if src.len() < needed {
        return None;
    }
    let bottom_up = src_stride < 0;

    // Fit inside 640x360 without upscaling.
    let (dst_w, dst_h) = compute_preview_target_size(src_w, src_h);

    let dst_row_bytes = (dst_w as usize) * 4;
    let mut out = vec![0_u8; dst_row_bytes * (dst_h as usize)];

    if dst_w == src_w && dst_h == src_h {
        for y in 0..(dst_h as usize) {
            let sy = if bottom_up {
                (src_h as usize) - 1 - y
            } else {
                y
            };
            let srow = &src[sy * abs_stride..sy * abs_stride + dst_row_bytes];
            let drow = &mut out[y * dst_row_bytes..(y + 1) * dst_row_bytes];
            drow.copy_from_slice(srow);
            for px in drow.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
    } else {
        for dy in 0..(dst_h as usize) {
            let sy_top = ((dy * (src_h as usize)) / (dst_h as usize)).min(src_h as usize - 1);
            let sy = if bottom_up {
                (src_h as usize) - 1 - sy_top
            } else {
                sy_top
            };
            let srow = &src[sy * abs_stride..sy * abs_stride + min_row];
            let drow = &mut out[dy * dst_row_bytes..(dy + 1) * dst_row_bytes];
            for dx in 0..(dst_w as usize) {
                let sx = ((dx * (src_w as usize)) / (dst_w as usize)).min(src_w as usize - 1);
                let si = sx * 4;
                let di = dx * 4;
                drow[di] = srow[si];
                drow[di + 1] = srow[si + 1];
                drow[di + 2] = srow[si + 2];
                drow[di + 3] = 255;
            }
        }
    }

    Some((dst_w, dst_h, out))
}

#[inline]
fn yuv_to_bgra(y: u8, u: u8, v: u8) -> [u8; 4] {
    let c = (y as i32) - 16;
    let d = (u as i32) - 128;
    let e = (v as i32) - 128;
    let r = ((298 * c + 409 * e + 128) >> 8).clamp(0, 255) as u8;
    let g = ((298 * c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8;
    let b = ((298 * c + 516 * d + 128) >> 8).clamp(0, 255) as u8;
    [b, g, r, 255]
}

/// Convert an NV12 frame (Y plane of `y_stride * uv_plane_rows` followed by interleaved UV plane of
/// `y_stride * (src_h / 2)`) directly into an aspect-preserving `<= 640×360` top-down BGRA8 preview.
pub fn normalize_nv12_to_preview_bgra(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    y_stride: usize,
    uv_plane_rows: usize,
) -> Option<(u32, u32, Vec<u8>)> {
    if src_w < 2 || src_h < 2 || y_stride < (src_w as usize) || uv_plane_rows < (src_h as usize) {
        return None;
    }
    let uv_off = y_stride.checked_mul(uv_plane_rows)?;
    let uv_h = (src_h as usize) / 2;
    let needed = uv_off.checked_add(y_stride.checked_mul(uv_h)?)?;
    if src.len() < needed {
        return None;
    }
    let (dst_w, dst_h) = compute_preview_target_size(src_w, src_h);
    let dst_row_bytes = (dst_w as usize) * 4;
    let mut out = vec![0_u8; dst_row_bytes * (dst_h as usize)];
    for dy in 0..(dst_h as usize) {
        let sy = ((dy * (src_h as usize)) / (dst_h as usize)).min(src_h as usize - 1);
        let y_row = sy * y_stride;
        let uv_row = uv_off + (sy / 2) * y_stride;
        let drow = &mut out[dy * dst_row_bytes..(dy + 1) * dst_row_bytes];
        for dx in 0..(dst_w as usize) {
            let sx = ((dx * (src_w as usize)) / (dst_w as usize)).min(src_w as usize - 1);
            let y_val = src[y_row + sx];
            let uv_idx = uv_row + (sx & !1);
            let u_val = src[uv_idx];
            let v_val = src[uv_idx + 1];
            let di = dx * 4;
            drow[di..di + 4].copy_from_slice(&yuv_to_bgra(y_val, u_val, v_val));
        }
    }
    Some((dst_w, dst_h, out))
}

/// Convert a packed YUY2 (`Y0 U Y1 V`) frame directly into an aspect-preserving `<= 640×360`
/// top-down BGRA8 preview.
pub fn normalize_yuy2_to_preview_bgra(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    stride: i32,
) -> Option<(u32, u32, Vec<u8>)> {
    if src_w < 2 || src_h < 2 {
        return None;
    }
    let abs_stride = stride.unsigned_abs() as usize;
    let min_row = (src_w as usize) * 2;
    if abs_stride < min_row || src.len() < abs_stride.saturating_mul(src_h as usize) {
        return None;
    }
    let (dst_w, dst_h) = compute_preview_target_size(src_w, src_h);
    let dst_row_bytes = (dst_w as usize) * 4;
    let mut out = vec![0_u8; dst_row_bytes * (dst_h as usize)];
    for dy in 0..(dst_h as usize) {
        let sy = ((dy * (src_h as usize)) / (dst_h as usize)).min(src_h as usize - 1);
        let srow = &src[sy * abs_stride..sy * abs_stride + min_row];
        let drow = &mut out[dy * dst_row_bytes..(dy + 1) * dst_row_bytes];
        for dx in 0..(dst_w as usize) {
            let sx = ((dx * (src_w as usize)) / (dst_w as usize)).min(src_w as usize - 1);
            let pair = (sx / 2) * 4;
            let y_val = if (sx & 1) == 0 { srow[pair] } else { srow[pair + 2] };
            let u_val = srow[pair + 1];
            let v_val = srow[pair + 3];
            let di = dx * 4;
            drow[di..di + 4].copy_from_slice(&yuv_to_bgra(y_val, u_val, v_val));
        }
    }
    Some((dst_w, dst_h, out))
}

// Device enumeration supplies a symbolic link, or the friendly name when
// there is no link. A second camera can have exactly the same friendly name.
#[cfg(any(windows, test))]
fn matches_preview_device(id: &str, name: &str, link: &str, friendly: &str) -> bool {
    if id.is_empty() || id.eq_ignore_ascii_case(name) {
        return !name.is_empty() && name.eq_ignore_ascii_case(friendly);
    }
    id.eq_ignore_ascii_case(link)
}

#[cfg(windows)]
mod win_impl {
    use std::ffi::c_void;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use anyhow::{bail, Context, Result};
    use windows::core::{Interface, GUID, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
        D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8X8_UNORM, DXGI_FORMAT_NV12,
    };
    use windows::Win32::Media::MediaFoundation::{
        IMF2DBuffer, IMFActivate, IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager,
        IMFMediaBuffer, IMFMediaSource, IMFSourceReader, MFCreateAttributes,
        MFCreateDXGIDeviceManager, MFCreateMediaType, MFCreateSourceReaderFromMediaSource,
        MFEnumDeviceSources, MFShutdown, MFStartup, MFMediaType_Video, MFVideoFormat_ARGB32,
        MFVideoFormat_I420, MFVideoFormat_IYUV, MFVideoFormat_NV12, MFVideoFormat_RGB24,
        MFVideoFormat_RGB32, MFVideoFormat_UYVY, MFVideoFormat_YUY2, MFVideoFormat_YV12,
        MFSTARTUP_NOSOCKET, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_LOW_LATENCY,
        MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
        MF_READWRITE_DISABLE_CONVERTERS, MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_D3D_MANAGER,
        MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
        MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_VERSION,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ,
        MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
    };
    use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

    use super::*;

    fn wide_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    #[derive(Clone, Copy)]
    struct SendHandle(isize);
    impl SendHandle {
        fn as_handle(self) -> HANDLE {
            HANDLE(self.0 as *mut c_void)
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum NegotiatedFormat {
        Rgb32,
        Nv12,
        Yuy2,
    }

    struct OpenedMfReader {
        source: IMFMediaSource,
        reader: IMFSourceReader,
        format: NegotiatedFormat,
        frame_w: u32,
        frame_h: u32,
        default_stride: i32,
        d3d_device: Option<ID3D11Device>,
        d3d_context: Option<ID3D11DeviceContext>,
        _dxgi_mgr: Option<IMFDXGIDeviceManager>,
        mode_label: &'static str,
    }

    unsafe fn mf_get_string(attrs: &IMFAttributes, key: &GUID) -> Option<String> {
        let len = attrs.GetStringLength(key).ok()? as usize;
        if len == 0 {
            return None;
        }
        let mut buf = vec![0_u16; len + 1];
        let mut out_len = 0_u32;
        attrs.GetString(key, &mut buf, Some(&mut out_len)).ok()?;
        let take = (out_len as usize).min(len);
        Some(String::from_utf16_lossy(&buf[..take]).trim().to_string())
    }

    unsafe fn create_mf_d3d_device() -> Option<(ID3D11Device, ID3D11DeviceContext)> {
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let mut dev = None;
        let mut ctx = None;
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            None,
            flags,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )
        .ok()?;
        let dev = dev?;
        let ctx = ctx?;
        if let Ok(mt) = dev.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
        if let Ok(mt) = ctx.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
        Some((dev, ctx))
    }

    fn is_uncompressed_mf_subtype(sub: &GUID) -> bool {
        *sub == MFVideoFormat_NV12
            || *sub == MFVideoFormat_YUY2
            || *sub == MFVideoFormat_RGB32
            || *sub == MFVideoFormat_RGB24
            || *sub == MFVideoFormat_ARGB32
            || *sub == MFVideoFormat_UYVY
            || *sub == MFVideoFormat_YV12
            || *sub == MFVideoFormat_I420
            || *sub == MFVideoFormat_IYUV
    }

    /// Best-effort native camera format selection matching `webcam_capture.cpp`:
    /// target ~1280×720@30 (smooth live preview, minimal USB bandwidth) and fall back to <=1080p.
    unsafe fn select_best_native_preview_format(reader: &IMFSourceReader) {
        let stream_idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let mut best: Option<(i64, windows::Win32::Media::MediaFoundation::IMFMediaType)> = None;
        for idx in 0..128_u32 {
            let Ok(mt) = reader.GetNativeMediaType(stream_idx, idx) else {
                break;
            };
            let Ok(packed_sz) = mt.GetUINT64(&MF_MT_FRAME_SIZE) else {
                continue;
            };
            let w = (packed_sz >> 32) as u32;
            let h = (packed_sz & 0xffff_ffff) as u32;
            if w < 320 || h < 180 || w > 1920 || h > 1080 {
                continue;
            }
            let fps = mt
                .GetUINT64(&MF_MT_FRAME_RATE)
                .ok()
                .map(|r| {
                    let num = (r >> 32) as u32;
                    let den = (r & 0xffff_ffff) as u32;
                    num.saturating_add(den / 2).checked_div(den).unwrap_or(0)
                })
                .unwrap_or(0);
            let uncompressed = mt
                .GetGUID(&MF_MT_SUBTYPE)
                .ok()
                .is_some_and(|g| is_uncompressed_mf_subtype(&g));

            // Prefer >= 640×360, close to 1280×720, ~30fps, and uncompressed over MJPG.
            let target_w_dist = ((w as i64) - 1280).abs();
            let target_h_dist = ((h as i64) - 720).abs();
            let fps_bonus: i64 = if (24..=60).contains(&fps) { 5000 } else { 0 };
            let uncomp_bonus: i64 = if uncompressed { 2000 } else { 0 };
            let score = 20_000 + fps_bonus + uncomp_bonus - target_w_dist - target_h_dist;
            if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
                best = Some((score, mt));
            }
        }
        if let Some((_, mt)) = best {
            let _ = reader.SetCurrentMediaType(stream_idx, None, &mt);
        }
    }

    /// Activate a BRAND NEW `IMFMediaSource` from `activate` and open an `IMFSourceReader` in one
    /// of three progressively simpler modes:
    /// 1. `dxgi-avp`: `MF_SOURCE_READER_D3D_MANAGER` + `MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING`
    /// 2. `cpu-vp`: `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING` (proven universal CPU converter)
    /// 3. `cpu-raw`: bare `MF_READWRITE_DISABLE_CONVERTERS=0` (fallback for drivers rejecting VP MFT)
    ///
    /// CRITICAL: NEVER reuse an `IMFMediaSource` across attempts — Media Foundation shuts down the
    /// source on reader failure, so reusing it produces `MF_E_SHUTDOWN (0xC00D3E85)`!
    unsafe fn open_mf_reader_fresh(
        activate: &IMFActivate,
        mode: u8,
    ) -> Result<OpenedMfReader> {
        let mode_label = match mode {
            0 => "dxgi-avp",
            1 => "cpu-vp",
            _ => "cpu-raw",
        };
        let source: IMFMediaSource = activate
            .ActivateObject()
            .with_context(|| format!("ActivateObject({mode_label})"))?;

        let init_res: Result<OpenedMfReader> = (|| {
            let mut ra = None;
            MFCreateAttributes(&mut ra, 4)
                .with_context(|| format!("MFCreateAttributes({mode_label})"))?;
            let ra = ra.context("MFCreateAttributes returned None")?;

            let mut d3d_device = None;
            let mut d3d_context = None;
            let mut dxgi_mgr = None;

            if mode == 0 {
                let (dev, ctx) = create_mf_d3d_device()
                    .context("D3D11CreateDevice(webcam-preview) unavailable")?;
                let mut reset_token = 0_u32;
                let mut mgr = None;
                MFCreateDXGIDeviceManager(&mut reset_token, &mut mgr)
                    .context("MFCreateDXGIDeviceManager")?;
                let mgr = mgr.context("MFCreateDXGIDeviceManager returned None")?;
                mgr.ResetDevice(&dev, reset_token)
                    .context("IMFDXGIDeviceManager::ResetDevice")?;
                ra.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &mgr)
                    .context("SetUnknown(MF_SOURCE_READER_D3D_MANAGER)")?;
                ra.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)
                    .context("SetUINT32(ENABLE_ADVANCED_VIDEO_PROCESSING)")?;
                d3d_device = Some(dev);
                d3d_context = Some(ctx);
                dxgi_mgr = Some(mgr);
            } else if mode == 1 {
                ra.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                    .context("SetUINT32(ENABLE_VIDEO_PROCESSING)")?;
            }
            let _ = ra.SetUINT32(&MF_READWRITE_DISABLE_CONVERTERS, 0);
            let _ = ra.SetUINT32(&MF_LOW_LATENCY, 1);

            let reader = MFCreateSourceReaderFromMediaSource(&source, &ra)
                .with_context(|| format!("MFCreateSourceReaderFromMediaSource({mode_label})"))?;

            select_best_native_preview_format(&reader);

            let stream_idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let candidates: &[(GUID, NegotiatedFormat)] = if mode == 0 {
                &[
                    (MFVideoFormat_RGB32, NegotiatedFormat::Rgb32),
                    (MFVideoFormat_NV12, NegotiatedFormat::Nv12),
                ]
            } else {
                &[
                    (MFVideoFormat_RGB32, NegotiatedFormat::Rgb32),
                    (MFVideoFormat_NV12, NegotiatedFormat::Nv12),
                    (MFVideoFormat_YUY2, NegotiatedFormat::Yuy2),
                ]
            };

            let mut negotiated: Option<NegotiatedFormat> = None;
            let mut last_err: Option<anyhow::Error> = None;
            for &(guid, fmt) in candidates {
                let target_mt = MFCreateMediaType().context("MFCreateMediaType")?;
                target_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                target_mt.SetGUID(&MF_MT_SUBTYPE, &guid)?;
                match reader.SetCurrentMediaType(stream_idx, None, &target_mt) {
                    Ok(()) => {
                        negotiated = Some(fmt);
                        break;
                    }
                    Err(e) => {
                        last_err = Some(anyhow::Error::new(e));
                    }
                }
            }
            let format = match negotiated {
                Some(f) => f,
                None => {
                    let detail = last_err
                        .map(|e| format!("{e:#}"))
                        .unwrap_or_else(|| "no format accepted".into());
                    bail!("SetCurrentMediaType({mode_label}) rejected RGB32/NV12/YUY2: {detail}");
                }
            };

            let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
            let _ = reader.SetStreamSelection(stream_idx, true);

            let cur_mt = reader
                .GetCurrentMediaType(stream_idx)
                .with_context(|| format!("GetCurrentMediaType({mode_label})"))?;
            let packed_size = cur_mt
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .with_context(|| format!("GetUINT64(MF_MT_FRAME_SIZE, {mode_label})"))?;
            let frame_w = (packed_size >> 32) as u32;
            let frame_h = (packed_size & 0xffff_ffff) as u32;
            let fallback_stride = match format {
                NegotiatedFormat::Rgb32 => (frame_w * 4) as i32,
                NegotiatedFormat::Nv12 => frame_w as i32,
                NegotiatedFormat::Yuy2 => (frame_w * 2) as i32,
            };
            let default_stride = cur_mt
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map(|v| v as i32)
                .unwrap_or(fallback_stride);

            Ok(OpenedMfReader {
                source: source.clone(),
                reader,
                format,
                frame_w,
                frame_h,
                default_stride,
                d3d_device,
                d3d_context,
                _dxgi_mgr: dxgi_mgr,
                mode_label,
            })
        })();

        if init_res.is_err() {
            let _ = source.Shutdown();
        }
        init_res
    }

    unsafe fn decode_dxgi_buffer(
        dxgi_buf: &IMFDXGIBuffer,
        d3d_dev: &ID3D11Device,
        d3d_ctx: &ID3D11DeviceContext,
        staging_cache: &mut Option<(ID3D11Texture2D, u32, u32, DXGI_FORMAT)>,
        frame_w: u32,
        frame_h: u32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let mut tex_ptr: *mut c_void = std::ptr::null_mut();
        dxgi_buf
            .GetResource(&ID3D11Texture2D::IID, &mut tex_ptr)
            .ok()?;
        if tex_ptr.is_null() {
            return None;
        }
        let src_tex = ID3D11Texture2D::from_raw(tex_ptr);
        let subres = dxgi_buf.GetSubresourceIndex().unwrap_or(0);
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        src_tex.GetDesc(&mut desc);

        let is_bgra = desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
            || desc.Format == DXGI_FORMAT_B8G8R8X8_UNORM;
        let is_nv12 = desc.Format == DXGI_FORMAT_NV12;
        if !is_bgra && !is_nv12 {
            return None;
        }

        let need_new = staging_cache.as_ref().is_none_or(|(_, cw, ch, cf)| {
            *cw != desc.Width || *ch != desc.Height || *cf != desc.Format
        });
        if need_new {
            let st_desc = D3D11_TEXTURE2D_DESC {
                Width: desc.Width,
                Height: desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut st = None;
            d3d_dev.CreateTexture2D(&st_desc, None, Some(&mut st)).ok()?;
            *staging_cache = Some((st?, desc.Width, desc.Height, desc.Format));
        }

        let (st_tex, st_w, st_h, _) = staging_cache.as_ref()?;
        d3d_ctx.CopySubresourceRegion(st_tex, 0, 0, 0, 0, &src_tex, subres, None);

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        d3d_ctx
            .Map(st_tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .ok()?;
        let out = if !mapped.pData.is_null() {
            let eff_w = frame_w.min(*st_w);
            let eff_h = frame_h.min(*st_h);
            let pitch = mapped.RowPitch as usize;
            if is_bgra {
                let bytes = pitch.saturating_mul(*st_h as usize);
                let slice = std::slice::from_raw_parts(mapped.pData as *const u8, bytes);
                normalize_rgb32_to_preview_bgra(slice, eff_w, eff_h, pitch as i32)
            } else {
                // DXGI_FORMAT_NV12 maps Y plane of `pitch * st_h` followed by UV plane of `pitch * (st_h / 2)`.
                let total_rows = (*st_h as usize) + ((*st_h as usize) / 2);
                let bytes = pitch.saturating_mul(total_rows);
                let slice = std::slice::from_raw_parts(mapped.pData as *const u8, bytes);
                normalize_nv12_to_preview_bgra(slice, eff_w, eff_h, pitch, *st_h as usize)
            }
        } else {
            None
        };
        d3d_ctx.Unmap(st_tex, 0);
        out
    }

    unsafe fn decode_cpu_buffer(
        buf: &IMFMediaBuffer,
        format: NegotiatedFormat,
        frame_w: u32,
        frame_h: u32,
        default_stride: i32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        if let Ok(buf2d) = buf.cast::<IMF2DBuffer>() {
            let mut scan0: *mut u8 = std::ptr::null_mut();
            let mut pitch: i32 = 0;
            if buf2d.Lock2D(&mut scan0, &mut pitch).is_ok() {
                let out = if !scan0.is_null() && frame_w > 0 && frame_h > 0 {
                    let abs_pitch = pitch.unsigned_abs() as usize;
                    match format {
                        NegotiatedFormat::Rgb32 => {
                            let bytes_len = abs_pitch.saturating_mul(frame_h as usize);
                            if pitch >= 0 {
                                let slice = std::slice::from_raw_parts(scan0, bytes_len);
                                normalize_rgb32_to_preview_bgra(slice, frame_w, frame_h, pitch)
                            } else {
                                let base = scan0.sub(abs_pitch * (frame_h as usize - 1));
                                let slice = std::slice::from_raw_parts(base, bytes_len);
                                normalize_rgb32_to_preview_bgra(slice, frame_w, frame_h, pitch)
                            }
                        }
                        NegotiatedFormat::Nv12 => {
                            let total_rows = (frame_h as usize) + (frame_h as usize) / 2;
                            let bytes_len = abs_pitch.saturating_mul(total_rows);
                            let slice = std::slice::from_raw_parts(scan0, bytes_len);
                            normalize_nv12_to_preview_bgra(
                                slice,
                                frame_w,
                                frame_h,
                                abs_pitch,
                                frame_h as usize,
                            )
                        }
                        NegotiatedFormat::Yuy2 => {
                            let bytes_len = abs_pitch.saturating_mul(frame_h as usize);
                            let slice = std::slice::from_raw_parts(scan0, bytes_len);
                            normalize_yuy2_to_preview_bgra(slice, frame_w, frame_h, pitch)
                        }
                    }
                } else {
                    None
                };
                let _ = buf2d.Unlock2D();
                return out;
            }
        }

        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut cur_len = 0_u32;
        if buf.Lock(&mut ptr, None, Some(&mut cur_len)).is_ok() {
            let out = if !ptr.is_null() && cur_len > 0 {
                let slice = std::slice::from_raw_parts(ptr, cur_len as usize);
                match format {
                    NegotiatedFormat::Rgb32 => {
                        normalize_rgb32_to_preview_bgra(slice, frame_w, frame_h, default_stride)
                    }
                    NegotiatedFormat::Nv12 => normalize_nv12_to_preview_bgra(
                        slice,
                        frame_w,
                        frame_h,
                        default_stride.unsigned_abs().max(frame_w) as usize,
                        frame_h as usize,
                    ),
                    NegotiatedFormat::Yuy2 => {
                        normalize_yuy2_to_preview_bgra(slice, frame_w, frame_h, default_stride)
                    }
                }
            } else {
                None
            };
            let _ = buf.Unlock();
            return out;
        }
        None
    }

    /// Persistent background Media Foundation live camera stream (`30–60 FPS`, zero `ffmpeg.exe`).
    /// Must be dropped/stopped via `stop_and_release()` before spawning `wgc-capture.exe` so
    /// the recorder owns the camera cleanly with zero lock contention.
    pub struct LiveCameraEngine {
        device_key: String,
        stop: Arc<AtomicBool>,
        latest: Arc<Mutex<LiveCameraFrame>>,
        seq: Arc<AtomicU64>,
        ready_event: SendHandle,
        join: Option<JoinHandle<()>>,
    }

    impl LiveCameraEngine {
        pub fn start(device_id: &str, device_name: &str) -> Result<Self> {
            let ev = unsafe { CreateEventW(None, false, false, None)? };
            let ready_event = SendHandle(ev.0 as isize);
            let stop = Arc::new(AtomicBool::new(false));
            let latest = Arc::new(Mutex::new(LiveCameraFrame::default()));
            let seq = Arc::new(AtomicU64::new(0));

            let key = format!("{device_id}|{device_name}");
            let want_id = device_id.trim().to_string();
            let want_name = device_name.trim().to_string();
            let stop_bg = Arc::clone(&stop);
            let latest_bg = Arc::clone(&latest);
            let seq_bg = Arc::clone(&seq);

            let join = std::thread::Builder::new()
                .name("openscreen-mf-cam-preview".to_string())
                .spawn(move || {
                    Self::reader_thread(
                        &want_id,
                        &want_name,
                        &stop_bg,
                        &latest_bg,
                        &seq_bg,
                        ready_event,
                    );
                })?;

            Ok(Self {
                device_key: key,
                stop,
                latest,
                seq,
                ready_event,
                join: Some(join),
            })
        }

        pub fn matches_device(&self, device_id: &str, device_name: &str) -> bool {
            let key = format!("{device_id}|{device_name}");
            self.device_key == key
        }

        pub fn ready_event_handle(&self) -> HANDLE {
            self.ready_event.as_handle()
        }

        pub fn current_seq(&self) -> u64 {
            self.seq.load(Ordering::Acquire)
        }

        pub fn latest_frame(&self) -> Option<LiveCameraFrame> {
            let g = self.latest.lock().ok()?;
            if g.seq == 0 || g.width == 0 || g.height == 0 || g.bgra.is_empty() {
                None
            } else {
                Some(g.clone())
            }
        }

        pub fn stop_and_release(mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }

        fn reader_thread(
            want_id: &str,
            want_name: &str,
            stop: &AtomicBool,
            latest: &Mutex<LiveCameraFrame>,
            seq: &AtomicU64,
            ready_event: SendHandle,
        ) {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let mf_ok = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok();
                if mf_ok {
                    if let Err(err) = Self::run_capture_loop(
                        &CameraTarget {
                            device_id: want_id.into(),
                            device_name: want_name.into(),
                            directshow_clsid: String::new(),
                        },
                        stop,
                        latest,
                        seq,
                        ready_event,
                        None,
                    ) {
                        eprintln!("[camera_preview] MF live preview ended: {err:#}");
                    }
                    let _ = MFShutdown();
                }
                CoUninitialize();
            }
        }

        unsafe fn run_capture_loop(
            target: &CameraTarget,
            stop: &AtomicBool,
            latest: &Mutex<LiveCameraFrame>,
            seq: &AtomicU64,
            ready_event: SendHandle,
            status_out: Option<&std::sync::atomic::AtomicU8>,
        ) -> Result<()> {
            let mut enum_attrs = None;
            MFCreateAttributes(&mut enum_attrs, 1).context("MFCreateAttributes(vidcap)")?;
            let enum_attrs = enum_attrs.context("MFCreateAttributes(vidcap) None")?;
            enum_attrs
                .SetGUID(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
                )
                .context("SetGUID(VIDCAP)")?;

            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let mut activates_ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut count = 0_u32;
            MFEnumDeviceSources(&enum_attrs, &mut activates_ptr, &mut count)
                .context("MFEnumDeviceSources")?;
            if count == 0 || activates_ptr.is_null() {
                CoTaskMemFree(Some(activates_ptr.cast()));
                return target.preview_directshow(stop, latest, seq, ready_event, status_out);
            }
            if stop.load(Ordering::Acquire) {
                let slice = std::slice::from_raw_parts_mut(activates_ptr, count as usize);
                for item in slice.iter_mut() {
                    let _ = item.take();
                }
                CoTaskMemFree(Some(activates_ptr.cast()));
                return Ok(());
            }

            let slice = std::slice::from_raw_parts_mut(activates_ptr, count as usize);
            let mut chosen_idx: Option<usize> = None;
            let mut chosen_friendly = String::new();

            for (idx, opt_act) in slice.iter().enumerate() {
                let Some(act) = opt_act.as_ref() else {
                    continue;
                };
                let Ok(attrs) = act.cast::<IMFAttributes>() else {
                    continue;
                };
                let sym = mf_get_string(
                    &attrs,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                )
                .unwrap_or_default();
                let friendly = mf_get_string(&attrs, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)
                    .unwrap_or_default();
                if matches_preview_device(&target.device_id, &target.device_name, &sym, &friendly) {
                    chosen_idx = Some(idx);
                    chosen_friendly = friendly;
                    break;
                }
            }
            let chosen_activate = chosen_idx.and_then(|i| slice[i].take());
            for item in slice.iter_mut() {
                let _ = item.take();
            }
            CoTaskMemFree(Some(activates_ptr.cast()));

            let Some(activate) = chosen_activate else {
                return target.preview_directshow(stop, latest, seq, ready_event, status_out);
            };

            // Try DXGI Advanced Video Processing -> CPU Video Processing -> Bare CPU, activating a
            // BRAND NEW `IMFMediaSource` on every attempt so a rejected attempt never poisons the next
            // with `MF_E_SHUTDOWN (0xC00D3E85)`. Check `stop` between every attempt so rapid
            // `Record -> Edit` aborts opening immediately (`#231`).
            let mut opened: Option<OpenedMfReader> = None;
            let mut attempt_errors: Vec<String> = Vec::new();
            for mode in [0_u8, 1_u8, 2_u8] {
                if stop.load(Ordering::Acquire) {
                    return Ok(());
                }
                match open_mf_reader_fresh(&activate, mode) {
                    Ok(o) => {
                        if stop.load(Ordering::Acquire) {
                            let _ = o.source.Shutdown();
                            return Ok(());
                        }
                        opened = Some(o);
                        break;
                    }
                    Err(err) => {
                        attempt_errors.push(format!("{err:#}"));
                    }
                }
            }
            let mut opened = match opened {
                Some(o) => o,
                None => {
                    bail!(
                        "camera \"{chosen_friendly}\" failed all MF reader modes: {}",
                        attempt_errors.join(" | ")
                    );
                }
            };
            eprintln!(
                "[camera_preview] opened \"{chosen_friendly}\" ({}x{} {:?} via {})",
                opened.frame_w, opened.frame_h, opened.format, opened.mode_label
            );

            let stream_idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let mut staging_cache: Option<(ID3D11Texture2D, u32, u32, DXGI_FORMAT)> = None;
            let mut consecutive_errs = 0_u32;
            let mut last_pub = Instant::now() - Duration::from_secs(1);

            while !stop.load(Ordering::Acquire) {
                let mut stream_flags = 0_u32;
                let mut sample = None;
                let read_res = opened.reader.ReadSample(
                    stream_idx,
                    0,
                    None,
                    Some(&mut stream_flags),
                    None,
                    Some(&mut sample),
                );
                if let Err(err) = read_res {
                    consecutive_errs += 1;
                    if consecutive_errs > 15 {
                        eprintln!(
                            "[camera_preview] ReadSample(\"{chosen_friendly}\") aborted after {consecutive_errs} errors: {err:#}"
                        );
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(16));
                    continue;
                }
                consecutive_errs = 0;

                // MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED = 0x20
                if (stream_flags & 0x20) != 0 {
                    if let Ok(mt) = opened.reader.GetCurrentMediaType(stream_idx) {
                        if let Ok(sz) = mt.GetUINT64(&MF_MT_FRAME_SIZE) {
                            opened.frame_w = (sz >> 32) as u32;
                            opened.frame_h = (sz & 0xffff_ffff) as u32;
                        }
                        if let Ok(st) = mt.GetUINT32(&MF_MT_DEFAULT_STRIDE) {
                            opened.default_stride = st as i32;
                        }
                        if let Ok(sub) = mt.GetGUID(&MF_MT_SUBTYPE) {
                            if sub == MFVideoFormat_RGB32 {
                                opened.format = NegotiatedFormat::Rgb32;
                            } else if sub == MFVideoFormat_NV12 {
                                opened.format = NegotiatedFormat::Nv12;
                            } else if sub == MFVideoFormat_YUY2 {
                                opened.format = NegotiatedFormat::Yuy2;
                            }
                        }
                    }
                }
                // MF_SOURCE_READERF_ENDOFSTREAM = 0x02, MF_SOURCE_READERF_ERROR = 0x01
                if (stream_flags & 0x03) != 0 {
                    break;
                }

                let Some(sample) = sample else {
                    std::thread::sleep(Duration::from_millis(4));
                    continue;
                };
                if stop.load(Ordering::Acquire) {
                    break;
                }

                // Cap UI preview upload cadence smoothly at <= 60 Hz even on high-speed cameras.
                if last_pub.elapsed() < Duration::from_millis(14) {
                    continue;
                }

                let buf = match sample.GetBufferByIndex(0) {
                    Ok(b) => b,
                    Err(_) => match sample.ConvertToContiguousBuffer() {
                        Ok(b) => b,
                        Err(_) => continue,
                    },
                };

                let mut normalized = None;
                if let (Some(ref d3d_dev), Some(ref d3d_ctx)) =
                    (&opened.d3d_device, &opened.d3d_context)
                {
                    if let Ok(dxgi_buf) = buf.cast::<IMFDXGIBuffer>() {
                        normalized = decode_dxgi_buffer(
                            &dxgi_buf,
                            d3d_dev,
                            d3d_ctx,
                            &mut staging_cache,
                            opened.frame_w,
                            opened.frame_h,
                        );
                    }
                }
                if normalized.is_none() {
                    normalized = decode_cpu_buffer(
                        &buf,
                        opened.format,
                        opened.frame_w,
                        opened.frame_h,
                        opened.default_stride,
                    );
                }

                if let Some((dw, dh, bgra)) = normalized {
                    let next_seq = seq.fetch_add(1, Ordering::AcqRel) + 1;
                    if let Ok(mut g) = latest.lock() {
                        g.seq = next_seq;
                        g.width = dw;
                        g.height = dh;
                        g.bgra = bgra;
                    }
                    if let Some(st_u8) = status_out {
                        st_u8.store(CameraStreamStatus::Streaming as u8, Ordering::Release);
                    }
                    last_pub = Instant::now();
                    let _ = SetEvent(ready_event.as_handle());
                }
            }

            drop(staging_cache);
            let _ = opened.source.Shutdown();
            Ok(())
        }
    }

    impl Drop for LiveCameraEngine {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
            unsafe {
                let _ = CloseHandle(self.ready_event.as_handle());
            }
        }
    }

    /// Active-recording Shared-Memory live webcam preview reader matching `wgc-capture.exe`.
    /// Owns the named Win32 section + event for the lifetime of the recording so `wgc-capture.exe`
    /// publishes every webcam frame (`30–60 FPS`, zero disk I/O) straight into the floating preview!
    pub struct WebcamShmSession {
        pub shm_name: String,
        pub event_name: String,
        stop: Arc<AtomicBool>,
        latest: Arc<Mutex<LiveCameraFrame>>,
        seq: Arc<AtomicU64>,
        ui_ready_event: SendHandle,
        shm_event: SendHandle,
        mapping: SendHandle,
        join: Option<JoinHandle<()>>,
    }

    impl WebcamShmSession {
        pub fn create(recording_id: i64) -> Result<Self> {
            let pid = std::process::id();
            let shm_name = format!("Local\\openscreen-cam-shm-{pid}-{recording_id}");
            let event_name = format!("Local\\openscreen-cam-evt-{pid}-{recording_id}");
            let shm_w = wide_z(&shm_name);
            let evt_w = wide_z(&event_name);

            let mapping = unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    None,
                    PAGE_READWRITE,
                    0,
                    WEBCAM_SHM_TOTAL_BYTES as u32,
                    PCWSTR(shm_w.as_ptr()),
                )?
            };
            if mapping.is_invalid() || mapping.0.is_null() {
                bail!("CreateFileMappingW({shm_name}) returned invalid handle");
            }
            let shm_evt = unsafe { CreateEventW(None, false, false, PCWSTR(evt_w.as_ptr()))? };
            let ui_evt = unsafe { CreateEventW(None, false, false, None)? };

            let view = unsafe {
                MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, WEBCAM_SHM_TOTAL_BYTES)
            };
            if view.Value.is_null() {
                unsafe {
                    let _ = CloseHandle(ui_evt);
                    let _ = CloseHandle(shm_evt);
                    let _ = CloseHandle(mapping);
                }
                bail!("MapViewOfFile({shm_name}) failed");
            }

            let stop = Arc::new(AtomicBool::new(false));
            let latest = Arc::new(Mutex::new(LiveCameraFrame::default()));
            let seq = Arc::new(AtomicU64::new(0));
            let ui_ready_event = SendHandle(ui_evt.0 as isize);
            let shm_event = SendHandle(shm_evt.0 as isize);
            let mapping_send = SendHandle(mapping.0 as isize);

            let stop_bg = Arc::clone(&stop);
            let latest_bg = Arc::clone(&latest);
            let seq_bg = Arc::clone(&seq);
            let view_addr = view.Value as usize;

            let join = std::thread::Builder::new()
                .name("openscreen-cam-shm-reader".to_string())
                .spawn(move || {
                    let mut last_seq = 0_u64;
                    let base = view_addr as *const u8;
                    while !stop_bg.load(Ordering::Acquire) {
                        let wr = unsafe { WaitForSingleObject(shm_event.as_handle(), 50) };
                        if stop_bg.load(Ordering::Acquire) {
                            break;
                        }
                        if wr == WAIT_OBJECT_0 || last_seq == 0 {
                            if let Some((new_seq, frame)) =
                                unsafe { try_read_shm_frame(base, last_seq) }
                            {
                                last_seq = new_seq;
                                if let Ok(mut g) = latest_bg.lock() {
                                    *g = frame;
                                }
                                seq_bg.store(new_seq, Ordering::Release);
                                unsafe {
                                    let _ = SetEvent(ui_ready_event.as_handle());
                                }
                            }
                        }
                    }
                    unsafe {
                        let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                            Value: view_addr as *mut c_void,
                        });
                    }
                })?;

            Ok(Self {
                shm_name,
                event_name,
                stop,
                latest,
                seq,
                ui_ready_event,
                shm_event,
                mapping: mapping_send,
                join: Some(join),
            })
        }

        pub fn ready_event_handle(&self) -> HANDLE {
            self.ui_ready_event.as_handle()
        }

        pub fn current_seq(&self) -> u64 {
            self.seq.load(Ordering::Acquire)
        }

        pub fn latest_frame(&self) -> Option<LiveCameraFrame> {
            let g = self.latest.lock().ok()?;
            if g.seq == 0 || g.width == 0 || g.height == 0 || g.bgra.is_empty() {
                None
            } else {
                Some(g.clone())
            }
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct CameraTarget {
        pub device_id: String,
        pub device_name: String,
        pub directshow_clsid: String,
    }

    impl CameraTarget {
        // Run only on the camera actor. OBS is a DirectShow filter on Windows
        // and can be absent from the Media Foundation device list entirely.
        fn preview_directshow(
            &self,
            stop: &AtomicBool,
            latest: &Mutex<LiveCameraFrame>,
            seq: &AtomicU64,
            ready_event: SendHandle,
            status: Option<&std::sync::atomic::AtomicU8>,
        ) -> Result<()> {
            use std::os::windows::process::CommandExt;
            use std::process::{Command, Stdio};

            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            if self.directshow_clsid.is_empty() {
                bail!("Selected camera is unavailable: {}", self.device_name);
            }
            let helper = crate::capture::resolve_wgc_capture_exe().context("missing wgc-capture")?;
            // Recording sessions use positive epoch timestamps.
            let shm = WebcamShmSession::create(-1)?;
            let mut child = Command::new(helper)
                .arg("--preview-directshow")
                .arg(&self.device_name)
                .arg(&self.directshow_clsid)
                .arg(&shm.shm_name)
                .arg(&shm.event_name)
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .stdin(Stdio::piped())
                .spawn()?;
            let mut last = 0;
            while !stop.load(Ordering::Acquire) {
                if let Some(exit) = child.try_wait()? {
                    bail!("DirectShow preview exited: {exit}");
                }
                if unsafe { WaitForSingleObject(shm.ready_event_handle(), 40) } != WAIT_OBJECT_0 {
                    continue;
                }
                let Some(mut frame) = shm.latest_frame() else {
                    continue;
                };
                if frame.seq == last || stop.load(Ordering::Acquire) {
                    continue;
                }
                if last == 0 {
                    eprintln!("[camera_preview] opened {:?} via DirectShow", self.device_name);
                }
                last = frame.seq;
                frame.seq = seq.fetch_add(1, Ordering::AcqRel) + 1;
                if let Ok(mut g) = latest.lock() {
                    *g = frame;
                }
                if let Some(s) = status {
                    s.store(CameraStreamStatus::Streaming as u8, Ordering::Release);
                }
                unsafe {
                    let _ = SetEvent(ready_event.as_handle());
                }
            }
            drop(child.stdin.take());
            let deadline = Instant::now() + Duration::from_millis(250);
            while child.try_wait()?.is_none() {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    child.wait()?;
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[repr(u8)]
    pub enum CameraStreamStatus {
        Idle = 0,
        Starting = 1,
        Streaming = 2,
        Failed = 3,
    }

    impl CameraStreamStatus {
        fn from_u8(v: u8) -> Self {
            match v {
                1 => Self::Starting,
                2 => Self::Streaming,
                3 => Self::Failed,
                _ => Self::Idle,
            }
        }
    }

    struct CameraActorState {
        desired: Option<CameraTarget>,
        in_flight: bool,
        shutdown: bool,
        exited: bool,
    }

    struct CameraControllerInner {
        mu: Mutex<CameraActorState>,
        cv: std::sync::Condvar,
        abort_current: AtomicBool,
        status: std::sync::atomic::AtomicU8,
        latest: Mutex<LiveCameraFrame>,
        seq: AtomicU64,
        ready_event: SendHandle,
    }

    /// Persistent serialized background Media Foundation camera controller (`#231`).
    /// `set_desired` returns in `< 0.01 ms` (NEVER joins on the Win32 UI thread!), eliminates
    /// UVC sharing races on rapid `Edit <-> Record <-> Media` switches, keeps COM+MF alive once,
    /// and exposes `wait_until_released(timeout)` exclusively for `wgc-capture.exe` handoff.
    pub struct CameraPreviewController {
        inner: Arc<CameraControllerInner>,
        _join: Option<JoinHandle<()>>,
    }

    impl CameraPreviewController {
        pub fn new() -> Result<Self> {
            let ev = unsafe { CreateEventW(None, false, false, None)? };
            let ready_event = SendHandle(ev.0 as isize);
            let inner = Arc::new(CameraControllerInner {
                mu: Mutex::new(CameraActorState {
                    desired: None,
                    in_flight: false,
                    shutdown: false,
                    exited: false,
                }),
                cv: std::sync::Condvar::new(),
                abort_current: AtomicBool::new(false),
                status: std::sync::atomic::AtomicU8::new(CameraStreamStatus::Idle as u8),
                latest: Mutex::new(LiveCameraFrame::default()),
                seq: AtomicU64::new(0),
                ready_event,
            });
            let bg = Arc::clone(&inner);
            let join = std::thread::Builder::new()
                .name("openscreen-mf-cam-actor".to_string())
                .spawn(move || Self::actor_loop(bg))?;
            Ok(Self {
                inner,
                _join: Some(join),
            })
        }

        /// Non-blocking (`< 0.01 ms`): set desired camera target (`Some` = stream, `None` = release).
        pub fn set_desired(&self, target: Option<CameraTarget>) {
            let Ok(mut st) = self.inner.mu.lock() else {
                return;
            };
            if st.desired == target {
                return;
            }
            st.desired = target.clone();
            self.inner.abort_current.store(true, Ordering::Release);
            if target.is_some() {
                self.inner
                    .status
                    .store(CameraStreamStatus::Starting as u8, Ordering::Release);
            } else {
                self.inner
                    .status
                    .store(CameraStreamStatus::Idle as u8, Ordering::Release);
            }
            if let Ok(mut f) = self.inner.latest.try_lock() {
                f.width = 0;
                f.height = 0;
                f.bgra.clear();
            }
            self.inner.cv.notify_all();
        }

        pub fn status(&self) -> CameraStreamStatus {
            CameraStreamStatus::from_u8(self.inner.status.load(Ordering::Acquire))
        }

        pub fn current_seq(&self) -> u64 {
            self.inner.seq.load(Ordering::Acquire)
        }

        pub fn ready_event_handle(&self) -> HANDLE {
            self.inner.ready_event.as_handle()
        }

        pub fn latest_frame(&self) -> Option<LiveCameraFrame> {
            let g = self.inner.latest.try_lock().ok()?;
            if g.seq == 0 || g.width == 0 || g.height == 0 || g.bgra.is_empty() {
                None
            } else {
                Some(g.clone())
            }
        }

        /// Exclusively for `wgc-capture.exe` handoff: requests release and waits up to `timeout`
        /// until the background actor confirms `IMFMediaSource::Shutdown()` completed.
        pub fn wait_until_released(&self, timeout: Duration) -> bool {
            self.set_desired(None);
            let deadline = Instant::now() + timeout;
            let Ok(mut st) = self.inner.mu.lock() else {
                return true;
            };
            while st.in_flight {
                let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                    return false;
                };
                if rem.is_zero() {
                    return false;
                }
                let Ok((next_st, wr)) = self.inner.cv.wait_timeout(st, rem) else {
                    return false;
                };
                st = next_st;
                if wr.timed_out() && st.in_flight {
                    return false;
                }
            }
            true
        }

        fn actor_loop(inner: Arc<CameraControllerInner>) {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let mf_ok = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok();
                let mut last_failed: Option<(CameraTarget, Instant)> = None;

                loop {
                    let target = {
                        let Ok(mut st) = inner.mu.lock() else {
                            break;
                        };
                        loop {
                            if st.shutdown {
                                st.in_flight = false;
                                st.exited = true;
                                inner.cv.notify_all();
                                if mf_ok {
                                    let _ = MFShutdown();
                                }
                                CoUninitialize();
                                return;
                            }
                            if let Some(want) = st.desired.clone() {
                                // 2.5 s retry backoff for the same failing device
                                if let Some((ref ft, at)) = last_failed {
                                    if ft == &want && at.elapsed() < Duration::from_millis(2500) {
                                        let rem = Duration::from_millis(2500)
                                            .saturating_sub(at.elapsed())
                                            .max(Duration::from_millis(20));
                                        let Ok((next_st, _)) = inner.cv.wait_timeout(st, rem) else {
                                            break None;
                                        };
                                        st = next_st;
                                        continue;
                                    }
                                }
                                st.in_flight = true;
                                inner.abort_current.store(false, Ordering::Release);
                                inner
                                    .status
                                    .store(CameraStreamStatus::Starting as u8, Ordering::Release);
                                break Some(want);
                            }
                            if st.in_flight {
                                st.in_flight = false;
                                inner.cv.notify_all();
                            }
                            inner
                                .status
                                .store(CameraStreamStatus::Idle as u8, Ordering::Release);
                            let Ok(next_st) = inner.cv.wait(st) else {
                                break None;
                            };
                            st = next_st;
                        }
                    };

                    let Some(target) = target else {
                        break;
                    };

                    if mf_ok {
                        let seq_before = inner.seq.load(Ordering::Acquire);
                        let res = LiveCameraEngine::run_capture_loop(
                            &target,
                            &inner.abort_current,
                            &inner.latest,
                            &inner.seq,
                            inner.ready_event,
                            Some(&inner.status),
                        );
                        let aborted = inner.abort_current.load(Ordering::Acquire);
                        match res {
                            Ok(()) => {
                                if !aborted && inner.seq.load(Ordering::Acquire) == seq_before {
                                    last_failed = Some((target, Instant::now()));
                                    inner
                                        .status
                                        .store(CameraStreamStatus::Failed as u8, Ordering::Release);
                                } else {
                                    last_failed = None;
                                }
                            }
                            Err(err) => {
                                if !aborted {
                                    eprintln!("[camera_preview] actor stream ended: {err:#}");
                                    last_failed = Some((target, Instant::now()));
                                    inner
                                        .status
                                        .store(CameraStreamStatus::Failed as u8, Ordering::Release);
                                }
                            }
                        }
                    }

                    if let Ok(mut st) = inner.mu.lock() {
                        st.in_flight = false;
                        if st.desired.is_none() {
                            inner
                                .status
                                .store(CameraStreamStatus::Idle as u8, Ordering::Release);
                        }
                        inner.cv.notify_all();
                    }
                }

                if mf_ok {
                    let _ = MFShutdown();
                }
                CoUninitialize();
            }
        }
    }

    impl Drop for CameraPreviewController {
        fn drop(&mut self) {
            if let Ok(mut st) = self.inner.mu.lock() {
                st.desired = None;
                st.shutdown = true;
                self.inner.abort_current.store(true, Ordering::Release);
                self.inner.cv.notify_all();
                let deadline = Instant::now() + Duration::from_millis(400);
                while !st.exited {
                    let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                        break;
                    };
                    if rem.is_zero() {
                        break;
                    }
                    let Ok((next_st, wr)) = self.inner.cv.wait_timeout(st, rem) else {
                        break;
                    };
                    st = next_st;
                    if wr.timed_out() {
                        break;
                    }
                }
            }
            unsafe {
                let _ = CloseHandle(self.inner.ready_event.as_handle());
            }
        }
    }

    impl Drop for WebcamShmSession {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            unsafe {
                let _ = SetEvent(self.shm_event.as_handle());
            }
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
            unsafe {
                let _ = CloseHandle(self.ui_ready_event.as_handle());
                let _ = CloseHandle(self.shm_event.as_handle());
                let _ = CloseHandle(self.mapping.as_handle());
            }
        }
    }
}

#[cfg(windows)]
pub use win_impl::{
    CameraPreviewController, CameraStreamStatus, CameraTarget, LiveCameraEngine, WebcamShmSession,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_never_substitutes_another_camera() {
        let obs = "OBS Virtual Camera";
        assert!(!matches_preview_device(obs, obs, "usb#001", "Logitech StreamCam"));
        assert!(!matches_preview_device("usb#01", "Camera", "usb#012", "Camera"));
        assert!(!matches_preview_device("", "", "usb#001", "Camera"));
        assert!(matches_preview_device("usb#01", "Camera", "USB#01", "Camera"));
        assert!(matches_preview_device(obs, obs, "virtual", "obs virtual camera"));
    }

    #[test]
    fn shm_header_contract_matches_cpp_layout_and_reads_double_buffered_frames() {
        assert_eq!(std::mem::size_of::<WebcamPreviewSlotMeta>(), 32);
        assert_eq!(std::mem::size_of::<WebcamPreviewShmHeader>(), 128);
        assert_eq!(WEBCAM_SHM_SLOT0_OFFSET, 128);
        assert_eq!(WEBCAM_SHM_SLOT1_OFFSET, 921_728);
        assert_eq!(WEBCAM_SHM_TOTAL_BYTES, 1_843_328);

        // Allocate aligned 1.84 MB shared-memory backing buffer & simulate C++ writer.
        let mut backing = vec![0_u64; WEBCAM_SHM_TOTAL_BYTES / 8];
        let base = backing.as_mut_ptr() as *mut u8;
        unsafe {
            let hdr = &mut *(base as *mut WebcamPreviewShmHeader);
            hdr.magic = WEBCAM_SHM_MAGIC;
            hdr.version = WEBCAM_SHM_VERSION;
            hdr.format = WEBCAM_SHM_FORMAT_BGRA8;
            hdr.slot_bytes = WEBCAM_SHM_SLOT_BYTES as u32;
            hdr.slot0_offset = WEBCAM_SHM_SLOT0_OFFSET as u32;
            hdr.slot1_offset = WEBCAM_SHM_SLOT1_OFFSET as u32;
            hdr.max_width = WEBCAM_SHM_MAX_WIDTH;
            hdr.max_height = WEBCAM_SHM_MAX_HEIGHT;

            // Seq 0 -> no frame yet
            assert!(try_read_shm_frame(base, 0).is_none());

            // Publish frame 1 into slot 0 (4x2 BGRA blue)
            let w = 4_u32;
            let h = 2_u32;
            let stride = w * 4;
            let slot0 = std::slice::from_raw_parts_mut(base.add(WEBCAM_SHM_SLOT0_OFFSET), (stride * h) as usize);
            for px in slot0.as_chunks_mut::<4>().0 {
                px.copy_from_slice(&[200, 100, 50, 0]);
            }
            hdr.slots[0] = WebcamPreviewSlotMeta {
                width: w,
                height: h,
                stride,
                format: WEBCAM_SHM_FORMAT_BGRA8,
                timestamp_us: 1000,
                seq: 1,
            };
            hdr.active_slot = 0;
            hdr.width = w;
            hdr.height = h;
            hdr.stride = stride;
            hdr.timestamp_us = 1000;
            hdr.seq.store(1, Ordering::Release);

            let (seq1, f1) = try_read_shm_frame(base, 0).expect("read slot 0 frame");
            assert_eq!(seq1, 1);
            assert_eq!((f1.width, f1.height), (4, 2));
            assert_eq!(&f1.bgra[0..4], &[200, 100, 50, 255]); // alpha forced opaque!

            // Duplicate read at same seq returns None
            assert!(try_read_shm_frame(base, 1).is_none());

            // Publish frame 2 into slot 1 (8x4 BGRA green)
            let w2 = 8_u32;
            let h2 = 4_u32;
            let stride2 = w2 * 4;
            let slot1 = std::slice::from_raw_parts_mut(base.add(WEBCAM_SHM_SLOT1_OFFSET), (stride2 * h2) as usize);
            for px in slot1.as_chunks_mut::<4>().0 {
                px.copy_from_slice(&[10, 240, 20, 255]);
            }
            hdr.slots[1] = WebcamPreviewSlotMeta {
                width: w2,
                height: h2,
                stride: stride2,
                format: WEBCAM_SHM_FORMAT_BGRA8,
                timestamp_us: 2000,
                seq: 2,
            };
            hdr.active_slot = 1;
            hdr.seq.store(2, Ordering::Release);

            let (seq2, f2) = try_read_shm_frame(base, 1).expect("read slot 1 frame");
            assert_eq!(seq2, 2);
            assert_eq!((f2.width, f2.height), (8, 4));
            assert_eq!(&f2.bgra[0..4], &[10, 240, 20, 255]);
        }
    }

    #[test]
    fn floating_camera_state_sizes_anchoring_and_buttons_match_v250() {
        let mut cam = FloatingCameraState::default();
        assert_eq!(cam.inner_width(), 224.0);
        assert!(cam.step_smaller());
        assert_eq!(cam.inner_width(), 160.0);
        assert!(!cam.step_smaller());
        assert!(cam.step_larger());
        assert!(cam.step_larger());
        assert_eq!(cam.inner_width(), 320.0);
        assert!(!cam.step_larger());

        // Anchored right-aligned 12px above HUD bar & clamped to work area
        cam.size_index = 1; // 224px -> 240x142 outer at 16:9
        let (x, y, w, h) = cam.compute_screen_bounds_px((600, 960, 1320, 1012), (0, 0, 1920, 1040), 1.0);
        assert_eq!(w, 240);
        assert_eq!(h, 142);
        assert_eq!(x + w - 8, 1320); // inner right aligns with HUD right
        assert_eq!(y + h - 8, 960 - 12); // inner bottom is 12px above HUD top

        // Button hit-tests
        let hb = cam.hide_btn_rect_local();
        assert_eq!(
            cam.hit_test_button(hb.x + 14.0, hb.y + 14.0),
            Some(CameraPreviewButton::Hide)
        );
        let sb = cam.smaller_btn_rect_local();
        assert_eq!(
            cam.hit_test_button(sb.x + 14.0, sb.y + 14.0),
            Some(CameraPreviewButton::Smaller)
        );
        let lb = cam.larger_btn_rect_local();
        assert_eq!(
            cam.hit_test_button(lb.x + 14.0, lb.y + 14.0),
            Some(CameraPreviewButton::Larger)
        );
    }

    #[test]
    fn rgb32_normalization_handles_negative_stride_and_downscales_aspect_preserving() {
        // 1280x720 bottom-up RGB32 -> downscales to 640x360 top-down BGRA8
        let src_w = 1280_u32;
        let src_h = 720_u32;
        let stride = (src_w * 4) as usize;
        let mut src = vec![0_u8; stride * (src_h as usize)];
        // Bottom row in memory = top visual row when stride < 0
        let last_row = (src_h as usize - 1) * stride;
        for px in src[last_row..last_row + stride].as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[11, 22, 33, 0]);
        }
        let (dw, dh, out) =
            normalize_rgb32_to_preview_bgra(&src, src_w, src_h, -(stride as i32)).unwrap();
        assert_eq!((dw, dh), (640, 360));
        assert_eq!(&out[0..4], &[11, 22, 33, 255]);
    }

    #[test]
    fn nv12_and_yuy2_normalization_produce_valid_opaque_bgra8_preview() {
        // NV12 white (Y=235, U=128, V=128) at 1280x720 -> 640x360 BGRA white
        let w = 1280_u32;
        let h = 720_u32;
        let y_bytes = (w * h) as usize;
        let uv_bytes = (w * (h / 2)) as usize;
        let mut nv12 = vec![235_u8; y_bytes + uv_bytes];
        for b in &mut nv12[y_bytes..] {
            *b = 128;
        }
        let (dw, dh, out) =
            normalize_nv12_to_preview_bgra(&nv12, w, h, w as usize, h as usize).unwrap();
        assert_eq!((dw, dh), (640, 360));
        assert_eq!(out.len(), (dw * dh * 4) as usize);
        assert!(out[0] >= 250 && out[1] >= 250 && out[2] >= 250 && out[3] == 255);

        // YUY2 mid-gray (Y=128, U=128, V=128) at 16x8 -> 16x8 BGRA gray
        let mut yuy2 = Vec::with_capacity(16 * 8 * 2);
        for _ in 0..(16 * 8 / 2) {
            yuy2.extend_from_slice(&[128, 128, 128, 128]);
        }
        let (yw, yh, yout) = normalize_yuy2_to_preview_bgra(&yuy2, 16, 8, 32).unwrap();
        assert_eq!((yw, yh), (16, 8));
        assert!((yout[0] as i32 - 130).abs() <= 4 && yout[3] == 255);
    }

    #[cfg(windows)]
    #[test]
    fn live_camera_engine_streams_real_frames_on_physical_camera_when_present() {
        let (cams, _) = crate::capture::enumerate_native_devices();
        let Some(phys) = cams
            .iter()
            .find(|c| !crate::capture::is_virtual_camera_name(&c.name))
        else {
            // Headless / CI machines without a physical camera skip gracefully.
            return;
        };
        let eng = LiveCameraEngine::start(&phys.id, &phys.name)
            .expect("LiveCameraEngine::start on physical camera");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
        while std::time::Instant::now() < deadline && eng.current_seq() < 2 {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let seq = eng.current_seq();
        let frame = eng.latest_frame();
        eng.stop_and_release();
        let frame = frame.unwrap_or_else(|| {
            panic!(
                "physical camera \"{}\" produced 0 live MF frames (seq={seq})",
                phys.name
            )
        });
        assert!(frame.width > 0 && frame.height > 0);
        assert_eq!(frame.bgra.len(), (frame.width as usize) * (frame.height as usize) * 4);
    }
}
