//! Full Win32 application shell (`#[cfg(windows)]`):
//! - Editor window (`WS_OVERLAPPEDWINDOW`) with `DirectComposition` zero-copy presenter,
//!   HiDPI (`GetDpiForWindow`), dynamic `WM_SIZE` resize, Windows 11 dark titlebar (`DWM`),
//!   live mouse hover/drag, UI Automation (`uia.rs`), and `WM_IME_*` composition
//! - Click-through HUD (`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW`)
//!   with `SetWindowDisplayAffinity` (`WDA_EXCLUDEFROMCAPTURE` / `OPENSCREEN_DISABLE_CONTENT_PROTECTION=1`)
//! - System Tray (`Shell_NotifyIconW`) & Global Hotkey (`Ctrl+Shift+O` via `RegisterHotKey`)

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::Result;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, BOOL, COLORREF, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND,
    LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWCP_DONOTROUND, DWMWCP_ROUND,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateBitmap, CreateDIBSection, CreateFontW, CreateSolidBrush, DeleteObject,
    ScreenToClient, SetBkColor, SetTextColor, BITMAPINFO, BITMAPV5HEADER, BI_BITFIELDS,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS,
    FF_DONTCARE, FW_NORMAL, HBRUSH, HDC, OUT_DEFAULT_PRECIS,
};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows::Win32::UI::Controls::{SetWindowTheme, MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR, GCS_CURSORPOS,
    GCS_RESULTSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, RegisterHotKey, ReleaseCapture, SetCapture, TrackMouseEvent, UnregisterHotKey,
    HOT_KEY_MODIFIERS, MOD_CONTROL, MOD_SHIFT, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK, VK_CONTROL,
    VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_UP,
};
use windows::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, SHFileOperationW, ShellExecuteW,
    Shell_NotifyIconW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FO_DELETE, HDROP, NIF_ICON,
    NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, SHFILEOPSTRUCTW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowExW, GetClientRect, GetCursorPos,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowLongW, GetWindowPlacement, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, IsIconic, IsWindowVisible, IsZoomed, LoadCursorW,
    LoadIconW, LoadImageW, MoveWindow, MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SendMessageW, SetCursor,
    SetForegroundWindow, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowLongW, SetWindowPos,
    SetWindowTextW, ShowWindow,
    SystemParametersInfoW, TrackPopupMenu, TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, GWL_EXSTYLE, HICON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT,
    HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HTTRANSPARENT, ICONINFO, ICON_BIG, ICON_SMALL,
    IDC_ARROW, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE,
    IDC_SIZEWE, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, MA_NOACTIVATE, MF_SEPARATOR,
    MF_STRING, MSG, MWMO_INPUTAVAILABLE, NCCALCSIZE_PARAMS, PM_REMOVE, QS_ALLINPUT, SM_CXICON,
    SM_CXPADDEDBORDER, SM_CXSCREEN, SM_CXSIZEFRAME, SM_CXSMICON, SM_CYICON, SM_CYSCREEN,
    SM_CYSMICON, SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWMAXIMIZED,
    SW_SHOWNORMAL, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WINDOWPLACEMENT, WINDOW_STYLE, WM_APP, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE,
    WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_EXITSIZEMOVE,
    WM_GETOBJECT, WM_HOTKEY, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOVE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_PAINT,
    WM_QUIT, WM_RBUTTONUP, WM_SETCURSOR, WM_SETFONT, WM_SETICON, WM_SIZE, WM_VSCROLL, WNDCLASSEXW,
    WS_CAPTION, WS_CHILD,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
};

use openscreen_core::ai::{get_provider_definition, run_agent_loop, AgentLoopConfig};
use openscreen_core::ai_http::{HttpsSseTransport, HttpsTransportConfig};
use openscreen_core::audio_live::{
    first_kept_raw_start_sec, last_kept_raw_end_sec, next_kept_raw_start_for_doc,
};
use openscreen_core::commands::DocumentCommand;
use openscreen_core::document::{
    create_empty_document, AnnotationType, AssetKind, AudioTrackKind, AxcutAsset,
    AxcutAudioTrack, AxcutClip, AxcutDocument, AxcutRange, AxcutTranscript,
    AxcutTranscriptSegment, RegionOrigin, TranscriptSegmentKind,
};
use openscreen_core::secrets::{
    llm_secret_account, resolve_provider_api_key, SecretString,
};
use openscreen_core::store::next_unique_id;
use openscreen_core::stt::{normalize_whisper_inference, parse_backend, SttTiming, TcpWhisperTransport};

use crate::audio_wasapi::wasapi::MicMeterController;
use crate::audio_wasapi::{AtomicPlaybackClock, SharedAudioMixerState};
use crate::camera_preview::{
    CameraPreviewButton, CameraPreviewController, CameraStreamStatus, CameraTarget,
    FloatingCameraState, WebcamShmSession,
};
use crate::capture::{
    append_capture_to_document, capture_source_thumbnails, enumerate_capture_sources,
    enumerate_native_devices, is_valid_recorded_mp4, plan_auto_zooms_from_cursor_json,
    resolve_cursor_sampler_exe, resolve_wgc_capture_exe, unix_millis_now, utc_iso_now,
    CursorSamplerSession, SourceThumbnail, WgcCaptureConfig, WgcCaptureProcess, WgcStopResult,
};
use crate::perf_telemetry::PerfTelemetry;
use crate::settings_store::{
    default_app_config_dir, default_electron_user_data_dir, probe_local_tts_runtime,
    probe_stt_runtime, resolve_tts_api_key, save_persisted_settings,
    tts_secret_account, TTS_PROVIDER_SPECS,
};
use crate::theme::ThemeMode;
use crate::uia::WindowsAccessKitHost;
use crate::ui_model::{
    apply_crop_drag, apply_webcam_framing_drag, build_hud_uia_tree, clip_delete_badge_rect,
    clip_edit_badge_rect, compute_editor_layout, compute_playhead_x, hit_test_crop_handles,
    hit_test_edit_clip_trim, hit_test_editor_ui, load_document_any_version, pill_expanded_hit,
    pill_resize_edge_hit, raw_timeline_duration_sec, resolve_editor_cursor, resolve_hud_cursor,
    slider_action_for_state, scrub_sec_from_x,
    ActiveDialog, ActiveDrag, AppMenuAction, DropdownKind, DropdownOptionAction,
    EditClipCropField, EditClipTrimHandle, EditorPilotState,
    EditorWorkspaceMode, ExportPhase, HudHitAction, HudPilotState, HudPopoverAction, HudPopoverKind,
    PendingUnsavedAction, SettingsTab,
    HudSourceTab, InputFocusTarget, InspectorControlAction, InspectorFacet, MediaDeviceOption,
    NativeCursorKind,
    PanelControlKind, PillEdge, SttPhase, TimelinePillKind, TimelineToolKind, UiControlHit,
    WallpaperMotionKind, WindowCaptionAction,
};
use crate::vault::{open_native_vault, run_safestorage_migration_to_vault};
use crate::win_gpu::{DirectCompositionPresenter, ZeroCopyGpuPipeline};

const HOTKEY_TOGGLE_ID: i32 = 1;
const HOTKEY_CANCEL_COUNTDOWN_ID: i32 = 2;
const WM_TRAY_ICON: u32 = WM_APP + 101;
const WM_APP_CAPTURE_STOPPED: u32 = WM_APP + 102;
const WM_APP_DEVICES_READY: u32 = WM_APP + 103;
const WM_APP_THUMBS_READY: u32 = WM_APP + 104;
const WM_APP_SOURCES_READY: u32 = WM_APP + 105;
const TRAY_UID: u32 = 1;
const COUNTDOWN_W_DIP: f32 = 420.0;
const COUNTDOWN_H_DIP: f32 = 260.0;

/// Process-lifetime OS mutex guard implementing single-instance lock keyed on `settings_dir` (`DEF-6`).
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

pub(crate) fn settings_dir_instance_hash(settings_dir: &std::path::Path) -> usize {
    let norm = settings_dir
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in norm.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h as usize
}

fn single_instance_restore_msg() -> u32 {
    unsafe { RegisterWindowMessageW(w!("OpenScreenNative_RestoreInstance")) }
}

/// Acquire a per-`settings_dir` Windows single-instance mutex (`DEF-6`).
/// Returns `Some(guard)` for the primary instance, or posts the restore/focus message to
/// the existing instance and returns `None` when a duplicate process launches.
pub fn acquire_single_instance(settings_dir: &std::path::Path) -> Option<SingleInstanceGuard> {
    let hash = settings_dir_instance_hash(settings_dir);
    let mutex_name: Vec<u16> = format!("Local\\OpenScreenNative_{hash:016x}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe { CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) }.ok()?;
    let last_err = unsafe { GetLastError() };
    if last_err == ERROR_ALREADY_EXISTS {
        let restore_msg = single_instance_restore_msg();
        if restore_msg != 0 {
            let mut prev = HWND::default();
            while let Ok(found) = unsafe {
                FindWindowExW(
                    HWND::default(),
                    prev,
                    w!("OpenScreenNativeEditor"),
                    PCWSTR::null(),
                )
            } {
                if found.0.is_null() {
                    break;
                }
                unsafe {
                    let _ = PostMessageW(found, restore_msg, WPARAM(hash), LPARAM(0));
                }
                prev = found;
            }
        }
        unsafe {
            let _ = CloseHandle(handle);
        }
        return None;
    }
    Some(SingleInstanceGuard { handle })
}

pub fn apply_hud_content_protection(hwnd: HWND, protect: bool) -> Result<()> {
    let disabled_by_env = std::env::var("OPENSCREEN_DISABLE_CONTENT_PROTECTION")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let flag = if protect && !disabled_by_env {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        eprintln!("[content-protection] OFF for the HUD window");
        WDA_NONE
    };
    unsafe { SetWindowDisplayAffinity(hwnd, flag) }?;
    Ok(())
}

/// Sync Windows 11 DWM caption bar with OpenScreen Dark/Light theme.
pub fn apply_dwm_theme(hwnd: HWND, theme: ThemeMode) {
    let dark = BOOL::from(theme == ThemeMode::Dark);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const BOOL).cast(),
            std::mem::size_of::<BOOL>() as u32,
        );
    }
}

/// Dynamically flip `WS_EX_LAYERED | WS_EX_TRANSPARENT` on the `WS_EX_NOREDIRECTIONBITMAP` HUD
/// window so empty transparent reserve space passes clicks cleanly through to the desktop while
/// painted bar & popover surfaces accept real OS cursor hits.
pub fn set_hud_click_through(hwnd: HWND, click_through: bool) {
    let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) };
    let mask = (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) as i32;
    let next = if click_through {
        style | mask
    } else {
        style & !mask
    };
    if next != style {
        unsafe {
            SetWindowLongW(hwnd, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

fn format_hud_source_label(raw: &str) -> String {
    let base = raw.split(" · ").next().unwrap_or("Screen").trim();
    if base.is_empty() {
        return "Screen".into();
    }
    let count = base.chars().count();
    if count <= 14 {
        base.to_string()
    } else {
        let mut s: String = base.chars().take(13).collect();
        s.push('…');
        s
    }
}

pub(crate) const OFFICIAL_APP_ICON_PNG: &[u8] = include_bytes!("../../../public/openscreen.png");
pub(crate) const OFFICIAL_REC_TRAY_PNG: &[u8] = include_bytes!("../../../public/rec-button.png");

/// Decode PNG bytes and build a crisp 32-bit ARGB Win32 `HICON` (`size × size`, Lanczos3)
/// via a top-down `BITMAPV5HEADER` DIB section + 1-bit monochrome AND mask (`#248`).
pub(crate) fn create_hicon_from_png_bytes(png_bytes: &[u8], size: u32) -> Result<HICON> {
    let sz = size.clamp(16, 256);
    let img = image::load_from_memory(png_bytes)
        .map_err(|e| anyhow::anyhow!("decode icon png: {e}"))?
        .resize_exact(sz, sz, image::imageops::FilterType::Lanczos3)
        .to_rgba8();

    let mut header = BITMAPV5HEADER {
        bV5Size: std::mem::size_of::<BITMAPV5HEADER>() as u32,
        bV5Width: sz as i32,
        bV5Height: -(sz as i32), // top-down DIB
        bV5Planes: 1,
        bV5BitCount: 32,
        bV5Compression: BI_BITFIELDS,
        bV5RedMask: 0x00FF_0000,
        bV5GreenMask: 0x0000_FF00,
        bV5BlueMask: 0x0000_00FF,
        bV5AlphaMask: 0xFF00_0000,
        ..Default::default()
    };

    let mut bits_ptr: *mut c_void = std::ptr::null_mut();
    let color_bmp = unsafe {
        CreateDIBSection(
            HDC::default(),
            (&mut header as *mut BITMAPV5HEADER).cast::<BITMAPINFO>(),
            DIB_RGB_COLORS,
            &mut bits_ptr,
            None,
            0,
        )?
    };
    if bits_ptr.is_null() {
        unsafe {
            let _ = DeleteObject(color_bmp);
        }
        anyhow::bail!("CreateDIBSection returned null pixel buffer");
    }

    let pixel_count = (sz as usize) * (sz as usize);
    let dst = unsafe { std::slice::from_raw_parts_mut(bits_ptr.cast::<u8>(), pixel_count * 4) };
    // 1-bit AND mask rows must be WORD-aligned (multiple of 2 bytes).
    let mask_row_bytes = (sz as usize).div_ceil(16) * 2;
    let mut mask_bits = vec![0u8; mask_row_bytes * (sz as usize)];

    for y in 0..(sz as usize) {
        for x in 0..(sz as usize) {
            let px = img.get_pixel(x as u32, y as u32);
            let [r, g, b, a] = px.0;
            let off = (y * (sz as usize) + x) * 4;
            if a == 0 {
                dst[off] = 0;
                dst[off + 1] = 0;
                dst[off + 2] = 0;
                dst[off + 3] = 0;
                mask_bits[y * mask_row_bytes + (x / 8)] |= 1u8 << (7 - (x % 8));
            } else {
                dst[off] = b;
                dst[off + 1] = g;
                dst[off + 2] = r;
                dst[off + 3] = a;
            }
        }
    }

    unsafe {
        let mask_bmp = CreateBitmap(sz as i32, sz as i32, 1, 1, Some(mask_bits.as_ptr().cast()));
        let ii = ICONINFO {
            fIcon: BOOL::from(true),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let res = CreateIconIndirect(&ii);
        let _ = DeleteObject(color_bmp);
        let _ = DeleteObject(mask_bmp);
        let icon = res?;
        if icon.0.is_null() {
            anyhow::bail!("CreateIconIndirect returned null HICON");
        }
        Ok(icon)
    }
}

/// Load official OpenScreen `(ICON_BIG, ICON_SMALL)` from embedded PE resource ID `1`
/// (`icons/icons/win/icon.ico`), falling back to embedded `public/openscreen.png` (`#248`).
fn load_official_app_icons(hinstance: HINSTANCE) -> (HICON, HICON) {
    let big_w = unsafe { GetSystemMetrics(SM_CXICON) }.clamp(32, 256);
    let big_h = unsafe { GetSystemMetrics(SM_CYICON) }.clamp(32, 256);
    let sm_w = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 128);
    let sm_h = unsafe { GetSystemMetrics(SM_CYSMICON) }.clamp(16, 128);
    // Equivalent to Win32 `MAKEINTRESOURCEW(1)` without synthesizing a dangling pointer cast.
    let res_id = PCWSTR(std::ptr::without_provenance::<u16>(1));

    let big = unsafe {
        LoadImageW(hinstance, res_id, IMAGE_ICON, big_w, big_h, LR_DEFAULTCOLOR)
            .ok()
            .filter(|h| !h.0.is_null())
            .map(|h| HICON(h.0))
    }
    .or_else(|| create_hicon_from_png_bytes(OFFICIAL_APP_ICON_PNG, big_w as u32).ok())
    .unwrap_or_else(|| unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() });

    let small = unsafe {
        LoadImageW(hinstance, res_id, IMAGE_ICON, sm_w, sm_h, LR_DEFAULTCOLOR)
            .ok()
            .filter(|h| !h.0.is_null())
            .map(|h| HICON(h.0))
    }
    .or_else(|| create_hicon_from_png_bytes(OFFICIAL_APP_ICON_PNG, sm_w as u32).ok())
    .unwrap_or(big);

    (big, small)
}

fn apply_window_app_icons(hwnd: HWND, big: HICON, small: HICON) {
    unsafe {
        if !big.0.is_null() {
            let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(big.0 as isize));
        }
        if !small.0.is_null() {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                WPARAM(ICON_SMALL as usize),
                LPARAM(small.0 as isize),
            );
        }
    }
}

/// Create the official v2.5.0 system tray `HICON` (`public/openscreen.png` idle,
/// `public/rec-button.png` while recording) at DPI-exact `SM_CXSMICON` size (`#248`).
fn create_tray_icon(recording: bool) -> HICON {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64) as u32;
    let bytes = if recording {
        OFFICIAL_REC_TRAY_PNG
    } else {
        OFFICIAL_APP_ICON_PNG
    };
    create_hicon_from_png_bytes(bytes, size).unwrap_or_default()
}

fn register_tray_icon(hwnd: HWND, icon: HICON, tooltip: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY_ICON,
        hIcon: icon,
        ..Default::default()
    };
    let wide: Vec<u16> = tooltip.encode_utf16().take(127).collect();
    nid.szTip[..wide.len()].copy_from_slice(&wide);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn update_tray_icon(hwnd: HWND, icon: HICON, tooltip: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_ICON | NIF_TIP,
        hIcon: icon,
        ..Default::default()
    };
    let wide: Vec<u16> = tooltip.encode_utf16().take(127).collect();
    nid.szTip[..wide.len()].copy_from_slice(&wide);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn primary_work_area() -> (f32, f32, f32, f32) {
    let mut rc = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut rc as *mut RECT).cast()),
            Default::default(),
        )
    }
    .is_ok();
    if ok && rc.right > rc.left + 320 && rc.bottom > rc.top + 240 {
        (
            rc.left as f32,
            rc.top as f32,
            (rc.right - rc.left) as f32,
            (rc.bottom - rc.top) as f32,
        )
    } else {
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800) as f32;
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(600) as f32;
        (0.0, 0.0, sw, sh)
    }
}

fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn window_dpi(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi >= 96 {
        dpi as f32
    } else {
        96.0
    }
}

fn logical_coords(hwnd: HWND, lparam: LPARAM) -> (f32, f32) {
    let px = (lparam.0 & 0xffff) as i16 as f32;
    let py = ((lparam.0 >> 16) & 0xffff) as i16 as f32;
    let scale = window_dpi(hwnd) / 96.0;
    (px / scale, py / scale)
}

fn client_screen_origin(hwnd: HWND) -> (f32, f32) {
    let mut pt = POINT::default();
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
    }
    (pt.x as f32, pt.y as f32)
}

fn cursor_id_for(kind: NativeCursorKind) -> PCWSTR {
    match kind {
        NativeCursorKind::Arrow => IDC_ARROW,
        NativeCursorKind::Hand => IDC_HAND,
        NativeCursorKind::ResizeEw => IDC_SIZEWE,
        NativeCursorKind::ResizeNs => IDC_SIZENS,
        NativeCursorKind::ResizeNwse => IDC_SIZENWSE,
        NativeCursorKind::ResizeNesw => IDC_SIZENESW,
        NativeCursorKind::GrabMove => IDC_SIZEALL,
        NativeCursorKind::TextIbeam => IDC_IBEAM,
    }
}

fn apply_native_cursor(kind: NativeCursorKind) {
    unsafe {
        if let Ok(hcur) = LoadCursorW(None, cursor_id_for(kind)) {
            SetCursor(hcur);
        }
    }
}

#[derive(Default)]
struct ExportJobState {
    running: bool,
    phase: ExportPhase,
    progress_frames: u64,
    total_frames: u64,
    started_at: Option<Instant>,
    elapsed_sec: f64,
    video_duration_s: f64,
    output_bytes: u64,
    used_cpu_fallback: bool,
    cancelled: bool,
    last_output_path: Option<PathBuf>,
    finished_msg: Option<String>,
    error_msg: Option<String>,
}

#[derive(Default)]
struct SttJobState {
    running: bool,
    phase: SttPhase,
    progress_pct: f32,
    progress_label: String,
    backend_label: String,
    models_disk_bytes: Option<u64>,
    pending_transcript: Option<AxcutTranscript>,
    pending_status: Option<String>,
    pending_stt_status: Option<String>,
    pending_settings_status: Option<String>,
    pending_error: Option<String>,
    finished: bool,
}

#[derive(Default)]
struct AsyncAiJobState {
    running: bool,
    chat_running: bool,
    chat_stream_partial: String,
    chat_active_steps: Vec<String>,
    pending_status: Option<String>,
    pending_settings_status: Option<String>,
    pending_stt_status: Option<String>,
    pending_chat_replies: Vec<String>,
    pending_chat_history: Option<Vec<openscreen_core::ai::ChatMessage>>,
    pending_mutated_doc: Option<AxcutDocument>,
    pending_transcript: Option<AxcutTranscript>,
    pending_audio_track: Option<(AxcutAsset, AxcutAudioTrack)>,
    pending_caption_translation: Option<(String, String, BTreeMap<String, String>)>,
    pending_caption_translations: Vec<(String, String, BTreeMap<String, String>)>,
    pending_caption_error: Option<String>,
    caption_translating_done: bool,
    llm_test_done: bool,
    llm_models_done: bool,
    pending_llm_models: Option<Vec<String>>,
    pending_update_url: Option<String>,
    pending_update_version: Option<String>,
    pending_inserted_speech: Option<InsertedSpeechJobResult>,
    pending_inserted_speech_error: Option<String>,
    pending_elevenlabs_voices: Option<Result<Vec<crate::settings_store::TtsVoiceOption>, String>>,
    pending_elevenlabs_caps: Option<crate::settings_store::ElevenLabsKeyCapabilities>,
    pending_voice_clone: Option<Result<crate::settings_store::TtsVoiceOption, String>>,
    inserted_speech_progress: Option<String>,
    pending_auto_cloned_voice: Option<crate::settings_store::TtsVoiceOption>,
    pending_fal_cloned_voice: Option<(String, String)>,
    pending_reset_clone_done: Option<Result<String, String>>,
    pending_layout_avatar: Option<Result<LayoutAvatarJobResult, String>>,
    layout_avatar_progress: Option<String>,
}

struct LayoutAvatarJobResult {
    outcome: crate::avatar_store::GeneratedAvatarClipOutcome,
    placement: crate::transcript_ops::AvatarClipPlacement,
    target_clip_id: Option<String>,
    attach_audio: bool,
    script: String,
    language: String,
    /// When `Some`, produced by the per-clip multi-cue `AvatarScriptStudio` timeline pipeline.
    timeline_cues: Option<Vec<(f64, f64, String)>>,
    timeline_total_dur: f64,
}

enum InsertedSpeechJobResult {
    Splice {
        input: crate::transcript_ops::SpliceInsertedSpeechInput,
        completion_notice: Option<String>,
    },
    Replace {
        clip_id: String,
        text: String,
        provider: String,
        voice_id: String,
        mode: openscreen_core::document::InsertedSpeechMode,
        webcam_mode: openscreen_core::document::InsertedWebcamMode,
        clip_media_path: String,
        animated_webcam_path: Option<String>,
        duration_sec: f64,
        completion_notice: Option<String>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RecTargetMode {
    AddToCurrentProject,
    NewProject,
}

struct ActiveWgcCapture {
    process: WgcCaptureProcess,
    cursor_sampler: Option<CursorSamplerSession>,
    target_mode: RecTargetMode,
    launched_from_editor: bool,
    screen_path: PathBuf,
}

struct CompletedCaptureStop {
    stop_res: Result<WgcStopResult, String>,
    cursor_path: Option<PathBuf>,
    elapsed: f64,
    target_mode: RecTargetMode,
    launched_from_editor: bool,
}

type DeviceRefreshPayload = (Vec<MediaDeviceOption>, Vec<MediaDeviceOption>);

struct EditorWindowCtx {
    editor_hwnd: HWND,
    state: EditorPilotState,
    hud: HudPilotState,
    hud_hwnd: HWND,
    cam_preview_hwnd: HWND,
    cam_preview_presenter: DirectCompositionPresenter,
    cam_preview_uia: WindowsAccessKitHost,
    cam_preview: FloatingCameraState,
    cam_preview_needs_paint: bool,
    cam_preview_tracking_mouse: bool,
    countdown_hwnd: HWND,
    countdown_presenter: DirectCompositionPresenter,
    countdown_tick_started_at: Instant,
    app_icon_big: HICON,
    app_icon_small: HICON,
    tray_icon_idle: HICON,
    tray_icon_rec: HICON,
    audio: Arc<Mutex<SharedAudioMixerState>>,
    audio_clock: Arc<AtomicPlaybackClock>,
    gpu: ZeroCopyGpuPipeline,
    presenter: DirectCompositionPresenter,
    hud_presenter: DirectCompositionPresenter,
    uia: WindowsAccessKitHost,
    hud_uia: WindowsAccessKitHost,
    last_tick: Instant,
    last_uia_sync: Instant,
    uia_deferred: bool,
    needs_render: bool,
    hud_needs_paint: bool,
    hud_last_timer_paint: Instant,
    cached_layout: Option<(u32, u32, i32, crate::ui_model::EditorLayout)>,
    layout_dirty: bool,
    last_scrub_mouse_instant: Option<Instant>,
    last_auto_scrolled_word_id: Option<String>,
    last_user_inspector_scroll: Option<Instant>,
    telemetry: PerfTelemetry,
    export_job: Arc<Mutex<ExportJobState>>,
    stt_job: Arc<Mutex<SttJobState>>,
    ai_job: Arc<Mutex<AsyncAiJobState>>,
    current_cursor: NativeCursorKind,
    editor_tracking_mouse: bool,
    capture: Option<ActiveWgcCapture>,
    mcp_runtime: crate::mcp_runtime::McpRuntimeController,
    whisper_child: Option<std::process::Child>,
    chat_cancel: Arc<AtomicBool>,
    export_cancel: Arc<AtomicBool>,
    #[cfg(feature = "compositor-bridge")]
    export_ctrl: Option<openscreen_compositor::export_control::ExportControl>,
    stt_cancel: Arc<AtomicBool>,
    stt_queue: VecDeque<String>,
    tts_cancel: Arc<AtomicBool>,
    voiceover_rec: Option<crate::audio_wasapi::wasapi::VoiceoverRecorder>,
    voiceover_prev_mute_recording: Option<bool>,
    avatar_rec: Option<crate::audio_wasapi::wasapi::VoiceoverRecorder>,
    avatar_rec_started: Option<Instant>,
    avatar_best_frame: Option<crate::camera_preview::LiveCameraFrame>,
    rec_countdown_pending: Option<(RecTargetMode, bool, Instant)>,
    notes_hwnd: Option<HWND>,
    notes_edit_hwnd: Option<HWND>,
    mic_ctrl: MicMeterController,
    cam_ctrl: CameraPreviewController,
    last_desired_cam: Option<CameraTarget>,
    cam_shm: Option<WebcamShmSession>,
    last_cam_frame_seq: u64,
    device_refresh_running: Arc<AtomicBool>,
    device_refresh_out: Arc<Mutex<Option<DeviceRefreshPayload>>>,
    thumb_refresh_running: Arc<AtomicBool>,
    thumb_refresh_out: Arc<Mutex<Option<HashMap<String, SourceThumbnail>>>>,
    source_refresh_running: Arc<AtomicBool>,
    source_refresh_out: Arc<Mutex<Option<Vec<crate::ui_model::DisplaySourceOption>>>>,
    cam_sidebar_path: Option<String>,
    cam_sidebar_running: Arc<AtomicBool>,
    cam_sidebar_out: Arc<Mutex<Option<crate::bitmap_cache::WebcamSidebarAssets>>>,
    pending_stop_out: Arc<Mutex<Option<CompletedCaptureStop>>>,
    drag_undo_snapshot: Option<(&'static str, AxcutDocument)>,
    input_all_selected: bool,
    last_synth_word_click: Option<(String, f32, f32, Instant)>,
    last_text_dblclk: Option<(InputFocusTarget, Instant)>,
    last_caret_blink_phase: bool,
    restore_instance_msg: u32,
    settings_dir_hash: usize,
}

fn apply_enumerated_devices(
    state: &mut EditorPilotState,
    cams: Vec<MediaDeviceOption>,
    mics: Vec<MediaDeviceOption>,
) {
    let prev_cam_id = state
        .rec_cam_device_ids
        .get(state.rec_cam_device_idx)
        .filter(|s| !s.is_empty())
        .cloned()
        .or_else(|| state.rec_preferred_cam_id.clone());
    let prev_mic_id = state
        .rec_mic_device_ids
        .get(state.rec_mic_device_idx)
        .filter(|s| !s.is_empty())
        .cloned()
        .or_else(|| state.rec_preferred_mic_id.clone());
    state.rec_cam_devices = cams.iter().map(|c| c.name.clone()).collect();
    state.rec_cam_device_ids = cams.iter().map(|c| c.id.clone()).collect();
    state.rec_cam_device_clsids = cams.iter().map(|c| c.clsid.clone()).collect();
    state.rec_cam_device_idx = 0;
    if let Some(pid) = prev_cam_id {
        if let Some(pos) = state.rec_cam_device_ids.iter().position(|id| id == &pid) {
            state.rec_cam_device_idx = pos;
        }
    }
    state.rec_mic_devices = mics.iter().map(|m| m.name.clone()).collect();
    state.rec_mic_device_ids = mics.iter().map(|m| m.id.clone()).collect();
    // Default to index 0 ("Default (<Windows default mic>)") unless user explicitly chose a specific ID.
    state.rec_mic_device_idx = 0;
    if let Some(pid) = prev_mic_id {
        if let Some(pos) = state.rec_mic_device_ids.iter().position(|id| id == &pid) {
            state.rec_mic_device_idx = pos;
        }
    }
}

fn spawn_async_device_refresh(ctx: &EditorWindowCtx) {
    if ctx.device_refresh_running.swap(true, Ordering::AcqRel) {
        return;
    }
    let running = Arc::clone(&ctx.device_refresh_running);
    let out = Arc::clone(&ctx.device_refresh_out);
    let notify_hwnd = ctx.editor_hwnd.0 as isize;
    std::thread::spawn(move || {
        let res = enumerate_native_devices();
        if let Ok(mut g) = out.lock() {
            *g = Some(res);
        }
        running.store(false, Ordering::Release);
        unsafe {
            let _ = PostMessageW(
                HWND(notify_hwnd as *mut c_void),
                WM_APP_DEVICES_READY,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });
}

fn spawn_async_thumbnail_refresh(ctx: &EditorWindowCtx) {
    if ctx.thumb_refresh_running.swap(true, Ordering::AcqRel) {
        return;
    }
    let sources = ctx.state.rec_sources.clone();
    let running = Arc::clone(&ctx.thumb_refresh_running);
    let out = Arc::clone(&ctx.thumb_refresh_out);
    let notify_hwnd = ctx.editor_hwnd.0 as isize;
    std::thread::spawn(move || {
        let thumbs = capture_source_thumbnails(&sources);
        if let Ok(mut g) = out.lock() {
            *g = Some(thumbs);
        }
        running.store(false, Ordering::Release);
        unsafe {
            let _ = PostMessageW(
                HWND(notify_hwnd as *mut c_void),
                WM_APP_THUMBS_READY,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });
}

fn spawn_async_source_refresh(ctx: &EditorWindowCtx) {
    if ctx.source_refresh_running.swap(true, Ordering::AcqRel) {
        return;
    }
    let running = Arc::clone(&ctx.source_refresh_running);
    let out = Arc::clone(&ctx.source_refresh_out);
    let notify_hwnd = ctx.editor_hwnd.0 as isize;
    std::thread::spawn(move || {
        let sources = enumerate_capture_sources();
        if let Ok(mut g) = out.lock() {
            *g = Some(sources);
        }
        running.store(false, Ordering::Release);
        unsafe {
            let _ = PostMessageW(
                HWND(notify_hwnd as *mut c_void),
                WM_APP_SOURCES_READY,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });
}

fn reposition_floating_camera_preview(ctx: &mut EditorWindowCtx, resize_presenter: bool) {
    let scale = (window_dpi(ctx.hud_hwnd) / 96.0).max(1.0);
    let (wx, wy, ww, wh) = primary_work_area();
    let wa = (
        wx.round() as i32,
        wy.round() as i32,
        (wx + ww).round() as i32,
        (wy + wh).round() as i32,
    );
    let hud_bar_px = (
        (ctx.hud.bar_rect.x * scale).round() as i32,
        (ctx.hud.bar_rect.y * scale).round() as i32,
        ((ctx.hud.bar_rect.x + ctx.hud.bar_rect.width) * scale).round() as i32,
        ((ctx.hud.bar_rect.y + ctx.hud.bar_rect.height) * scale).round() as i32,
    );
    let (x, y, w, h) = ctx.cam_preview.compute_screen_bounds_px(hud_bar_px, wa, scale);
    unsafe {
        let _ = SetWindowPos(
            ctx.cam_preview_hwnd,
            None,
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    if resize_presenter
        && ((w as u32) != ctx.cam_preview_presenter.width
            || (h as u32) != ctx.cam_preview_presenter.height)
    {
        if let Err(err) = ctx
            .cam_preview_presenter
            .resize(&ctx.gpu, (w as u32).max(2), (h as u32).max(2))
        {
            eprintln!("[win_shell] cam_preview presenter resize failed: {err:#}");
        }
    }
    ctx.cam_preview_needs_paint = true;
}

fn sync_floating_camera_preview(ctx: &mut EditorWindowCtx) {
    let hud_vis = unsafe { IsWindowVisible(ctx.hud_hwnd) }.as_bool();
    let is_recording = ctx.capture.is_some() || ctx.hud.recording || ctx.hud.saving;
    let cam_on = ctx.hud.camera_enabled || (is_recording && ctx.state.rec_camera);
    let want_visible = cam_on && ctx.hud.camera_preview_visible && (hud_vis || is_recording);
    let currently_vis = unsafe { IsWindowVisible(ctx.cam_preview_hwnd) }.as_bool();
    ctx.cam_preview.visible = want_visible;
    if want_visible {
        if !currently_vis {
            reposition_floating_camera_preview(ctx, true);
            unsafe {
                let _ = ShowWindow(ctx.cam_preview_hwnd, SW_SHOW);
            }
            ctx.cam_preview_needs_paint = true;
        }
    } else if currently_vis {
        ctx.cam_preview.hovered = false;
        ctx.cam_preview.hover_btn = None;
        unsafe {
            let _ = ShowWindow(ctx.cam_preview_hwnd, SW_HIDE);
        }
    }
}

fn sync_live_camera_stream(ctx: &mut EditorWindowCtx) {
    // Non-blocking (< 0.01 ms) desired-state dispatch to the serialized background MF actor (`#231`).
    // During active capture, saving, or countdown, release the preview camera immediately.
    let editor_vis = unsafe { IsWindowVisible(ctx.editor_hwnd) }.as_bool();
    let hud_vis = unsafe { IsWindowVisible(ctx.hud_hwnd) }.as_bool();
    let hud_dev_open = hud_vis && matches!(ctx.hud.open_popover, HudPopoverKind::DeviceSettings);
    let avatar_studio_live = editor_vis
        && ctx.state.dialog == ActiveDialog::Settings
        && ctx.state.settings_tab == SettingsTab::Avatars
        && ctx.state.avatar_capture_recording;
    let want_stream = ctx.capture.is_none()
        && !ctx.hud.saving
        && ctx.rec_countdown_pending.is_none()
        && !ctx.state.rec_cam_devices.is_empty()
        && (ctx.cam_preview.visible
            || (editor_vis && ctx.state.mode == EditorWorkspaceMode::Rec && ctx.state.rec_camera)
            || hud_dev_open
            || avatar_studio_live);

    let desired = if want_stream {
        let cam_id = ctx
            .state
            .rec_cam_device_ids
            .get(ctx.state.rec_cam_device_idx)
            .cloned()
            .unwrap_or_default();
        let cam_name = ctx
            .state
            .rec_cam_devices
            .get(ctx.state.rec_cam_device_idx)
            .cloned()
            .unwrap_or_default();
        Some(CameraTarget {
            device_id: cam_id,
            device_name: cam_name,
        })
    } else {
        None
    };

    if desired != ctx.last_desired_cam {
        ctx.last_desired_cam = desired.clone();
        ctx.last_cam_frame_seq = 0;
        ctx.gpu.clear_live_camera_frame();
        ctx.cam_ctrl.set_desired(desired);
    }
}

fn position_countdown_window(ctx: &mut EditorWindowCtx) {
    let scale = (window_dpi(ctx.countdown_hwnd) / 96.0).max(1.0);
    let w = (COUNTDOWN_W_DIP * scale).round().max(64.0) as i32;
    let h = (COUNTDOWN_H_DIP * scale).round().max(64.0) as i32;
    let (cx, cy) = if let Some(src) = ctx.state.rec_sources.get(ctx.state.rec_source_idx) {
        if src.source_type != "window" && src.width > 0 && src.height > 0 {
            (src.x + (src.width as i32) / 2, src.y + (src.height as i32) / 2)
        } else {
            let (wx, wy, ww, wh) = primary_work_area();
            ((wx + ww * 0.5).round() as i32, (wy + wh * 0.5).round() as i32)
        }
    } else {
        let (wx, wy, ww, wh) = primary_work_area();
        ((wx + ww * 0.5).round() as i32, (wy + wh * 0.5).round() as i32)
    };
    unsafe {
        let _ = SetWindowPos(
            ctx.countdown_hwnd,
            None,
            cx - w / 2,
            cy - h / 2,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    if (w as u32) != ctx.countdown_presenter.width || (h as u32) != ctx.countdown_presenter.height
    {
        let _ = ctx
            .countdown_presenter
            .resize(&ctx.gpu, (w as u32).max(2), (h as u32).max(2));
    }
}

fn cancel_countdown(ctx: &mut EditorWindowCtx) {
    if ctx.rec_countdown_pending.take().is_some() {
        ctx.state.rec_countdown_remaining = None;
        unsafe {
            let _ = UnregisterHotKey(ctx.editor_hwnd, HOTKEY_CANCEL_COUNTDOWN_ID);
            let _ = ShowWindow(ctx.countdown_hwnd, SW_HIDE);
        }
        ctx.hud_needs_paint = true;
        ctx.needs_render = true;
    }
}

fn paint_hud_window(
    hud_hwnd: HWND,
    gpu: &ZeroCopyGpuPipeline,
    hud_presenter: &DirectCompositionPresenter,
    hud: &HudPilotState,
    cam_preview_png: Option<&[u8]>,
) {
    let dpi = window_dpi(hud_hwnd);
    if let Err(err) = gpu.render_hud_to_presenter(hud_presenter, hud, dpi, cam_preview_png) {
        eprintln!("[win_shell] render_hud_to_presenter failed: {err:#}");
    }
}

fn sync_hud_popover(ctx: &mut EditorWindowCtx) {
    ctx.hud.sync_popover_layout(
        &ctx.state.rec_sources,
        ctx.state.rec_source_idx,
        &ctx.state.rec_mic_devices,
        ctx.state.rec_mic_device_idx,
        &ctx.state.rec_cam_devices,
        ctx.state.rec_cam_device_idx,
    );
}

fn refresh_hardware_devices(state: &mut EditorPilotState) {
    state.rec_sources = enumerate_capture_sources();
    if state.rec_source_idx >= state.rec_sources.len() {
        state.rec_source_idx = 0;
    }
    let (cams, mics) = enumerate_native_devices();
    apply_enumerated_devices(state, cams, mics);
}

fn show_main_window(ctx: &mut EditorWindowCtx) {
    unsafe {
        let editor_vis = IsWindowVisible(ctx.editor_hwnd).as_bool();
        if ctx.capture.is_some() || !editor_vis {
            ctx.hud.visible = true;
            ctx.hud_needs_paint = true;
            let _ = ShowWindow(ctx.hud_hwnd, SW_SHOW);
            let _ = SetForegroundWindow(ctx.hud_hwnd);
        } else {
            if IsIconic(ctx.editor_hwnd).as_bool() {
                let _ = ShowWindow(ctx.editor_hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(ctx.editor_hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(ctx.editor_hwnd);
            ctx.needs_render = true;
        }
    }
}

fn show_tray_context_menu(ctx: &mut EditorWindowCtx) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let is_rec = ctx.capture.is_some();
        if is_rec {
            let _ = AppendMenuW(menu, MF_STRING, 101, w!("Stop Recording"));
            let paused = ctx.capture.as_ref().is_some_and(|c| c.process.is_paused());
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                102,
                if paused {
                    w!("Resume Recording")
                } else {
                    w!("Pause Recording")
                },
            );
            let _ = AppendMenuW(menu, MF_STRING, 103, w!("Cancel Recording"));
        } else {
            let _ = AppendMenuW(menu, MF_STRING, 201, w!("Open"));
            let _ = AppendMenuW(menu, MF_STRING, 202, w!("Open Studio"));
            if let Some(ref ver) = ctx.state.available_update_version {
                let lbl: Vec<u16> = format!("Update to v{ver}\0").encode_utf16().collect();
                let _ = AppendMenuW(menu, MF_STRING, 206, PCWSTR(lbl.as_ptr()));
            }
            let _ = AppendMenuW(menu, MF_STRING, 207, w!("Check for Updates"));
            let _ = AppendMenuW(menu, MF_STRING, 203, w!("About OpenScreen"));
            let _ = AppendMenuW(menu, MF_STRING, 204, w!("Save Diagnostics"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, 205, w!("Quit OpenScreen"));
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(ctx.editor_hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            ctx.editor_hwnd,
            None,
        )
        .0 as u32;
        let _ = DestroyMenu(menu);
        match cmd {
            101 => finish_wgc_recording(ctx.editor_hwnd, ctx),
            102 => execute_hud_action(ctx.hud_hwnd, ctx, HudHitAction::PauseResume),
            103 => cancel_wgc_recording(ctx.hud_hwnd, ctx),
            201 => show_main_window(ctx),
            202 => execute_hud_action(ctx.hud_hwnd, ctx, HudHitAction::OpenStudio),
            203 => {
                ctx.state.dialog = ActiveDialog::About;
                execute_hud_action(ctx.hud_hwnd, ctx, HudHitAction::OpenStudio);
            }
            204 => {
                let msg = write_diagnostics_bundle(&ctx.state);
                ctx.state.status_banner = Some(msg.clone());
                ctx.hud.status_notice = Some(msg);
                ctx.hud_needs_paint = true;
                ctx.needs_render = true;
            }
            205 => {
                if let Some(cap) = ctx.capture.take() {
                    if let Some(cs) = cap.cursor_sampler {
                        cs.cancel();
                    }
                    cap.process.cancel();
                }
                persist_editor_window_bounds(ctx.editor_hwnd, &ctx.state.settings_dir);
                PostQuitMessage(0);
            }
            206 => {
                if let Some(ref url) = ctx.state.available_update_url {
                    let _ = open_url_in_browser(ctx.editor_hwnd, url);
                }
            }
            207 => {
                spawn_update_check(ctx);
            }
            _ => {}
        }
    }
}

fn open_url_in_browser(hwnd: HWND, url: &str) -> bool {
    let w_url: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    let rc = unsafe {
        ShellExecuteW(
            hwnd,
            w!("open"),
            PCWSTR(w_url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (rc.0 as isize) > 32
}

fn move_path_to_recycle_bin(path: &std::path::Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let mut wide: Vec<u16> = path.to_string_lossy().encode_utf16().collect();
    wide.push(0);
    wide.push(0);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: HWND::default(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(wide.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT).0 as u16,
        fAnyOperationsAborted: BOOL(0),
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: PCWSTR::null(),
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc == 0 && !op.fAnyOperationsAborted.as_bool() {
        Ok(())
    } else {
        crate::recordings_store::move_to_trash(path).map_err(|e| format!("{e:#}"))
    }
}

/// Pre-flight reachability & >= 500 MiB free disk space check before recording (`F3-2`).
fn preflight_recording_dir(dir: &std::path::Path) -> Result<(), String> {
    const MIN_FREE_BYTES: u64 = 500 * 1024 * 1024;
    if let Err(err) = std::fs::create_dir_all(dir) {
        return Err(format!(
            "Can't reach the recordings folder ({}): {err}",
            dir.display()
        ));
    }
    let w_dir: Vec<u16> = dir
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut free_bytes_available = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(w_dir.as_ptr()),
            Some(&mut free_bytes_available),
            None,
            None,
        )
    };
    if ok.is_err() {
        return Err(format!(
            "Can't reach the recordings folder ({})",
            dir.display()
        ));
    }
    if free_bytes_available < MIN_FREE_BYTES {
        let mb = free_bytes_available / (1024 * 1024);
        return Err(format!(
            "Not enough disk space to start recording (only {mb} MB free; need at least 500 MB)"
        ));
    }
    Ok(())
}

fn persist_editor_window_bounds(hwnd: HWND, settings_dir: &std::path::Path) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return;
        }
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut wp).is_ok() {
            let r = wp.rcNormalPosition;
            let width = r.right - r.left;
            let height = r.bottom - r.top;
            if width >= 640 && height >= 480 {
                let bounds = crate::settings_store::EditorWindowBounds {
                    x: r.left,
                    y: r.top,
                    width,
                    height,
                    maximized: wp.showCmd == SW_SHOWMAXIMIZED.0 as u32 || IsZoomed(hwnd).as_bool(),
                };
                let _ = crate::settings_store::save_editor_window_bounds(settings_dir, &bounds);
            }
        }
    }
}

fn record_recent_project(state: &mut EditorPilotState, path: &std::path::Path) {
    let key = crate::recordings_store::normalize_path_key(path);
    state
        .recent_project_paths
        .retain(|p| crate::recordings_store::normalize_path_key(p) != key);
    state.recent_project_paths.insert(0, path.to_path_buf());
    state.recent_project_paths.truncate(20);
}

fn save_project_atomic(ctx: &mut EditorWindowCtx, save_as: bool) -> bool {
    let target = if save_as {
        let default_name = format!(
            "{}.openscreen",
            ctx.state
                .doc
                .project
                .title
                .chars()
                .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                    '_'
                } else {
                    c
                })
                .collect::<String>()
                .trim()
        );
        rfd::FileDialog::new()
            .set_file_name(default_name)
            .add_filter("OpenScreen Project", &["openscreen"])
            .save_file()
    } else {
        ctx.state.project_path.clone().or_else(|| {
            rfd::FileDialog::new()
                .add_filter("OpenScreen Project", &["openscreen"])
                .save_file()
        })
    };
    let Some(path) = target else {
        return false;
    };
    match serde_json::to_vec_pretty(&ctx.state.doc) {
        Ok(bytes) => match openscreen_core::store::write_file_atomic(&path, &bytes) {
            Ok(()) => {
                record_recent_project(&mut ctx.state, &path);
                ctx.state.project_path = Some(path);
                ctx.state.dirty = false;
                ctx.state.last_edit_instant = None;
                ctx.state.status_banner = Some("Project saved".into());
                true
            }
            Err(err) => {
                ctx.state.status_banner = Some(format!("Save failed: {err:#}"));
                false
            }
        },
        Err(err) => {
            ctx.state.status_banner = Some(format!("Serialize failed: {err:#}"));
            false
        }
    }
}

fn refresh_managed_recordings_state(ctx: &mut EditorWindowCtx) {
    let dir = ctx.state.effective_recordings_dir();
    let scan = crate::recordings_store::scan_managed_recordings(&dir, Some(&ctx.state.doc));
    let valid_paths: std::collections::HashSet<PathBuf> = scan
        .bundles
        .iter()
        .filter(|b| !b.in_open_project)
        .map(|b| b.primary_path.clone())
        .collect();
    ctx.state
        .managed_recordings_selected
        .retain(|p| valid_paths.contains(p));
    ctx.state.managed_recordings = scan.bundles;
    ctx.state.managed_recordings_corrupt = scan.corrupt_projects;
    ctx.state.managed_recordings_error = scan.error;
    ctx.state.managed_recordings_confirm_delete = false;
    ctx.state.refresh_recordings_entries();
}

fn refresh_open_projects_state(ctx: &mut EditorWindowCtx) {
    let dir = ctx.state.effective_recordings_dir();
    ctx.state.open_project_entries = crate::recordings_store::scan_open_projects(
        &dir,
        &ctx.state.recent_project_paths,
        ctx.state.project_path.as_deref(),
        Some(&ctx.state.doc),
    );
    ctx.state.open_project_search.clear();
    ctx.state.open_project_selected_idx = 0;
    ctx.state.open_project_confirm_delete_path = None;
    ctx.state.open_project_delete_recordings = false;
}

fn execute_pending_unsaved_action(
    hwnd: HWND,
    ctx: &mut EditorWindowCtx,
    action: PendingUnsavedAction,
) {
    match action {
        PendingUnsavedAction::Close => {
            persist_editor_window_bounds(hwnd, &ctx.state.settings_dir);
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
        PendingUnsavedAction::New => {
            ctx.state.new_project_title_draft = "Untitled Project".into();
            ctx.state.dialog = ActiveDialog::NewProject;
            ctx.state.focused_input = Some(InputFocusTarget::NewProjectTitle);
            ctx.input_all_selected = true;
            ctx.state.dialog_scroll_y = 0.0;
        }
        PendingUnsavedAction::Open(Some(path)) => {
            open_project_file_path(ctx, path);
        }
        PendingUnsavedAction::Open(None) => {
            refresh_open_projects_state(ctx);
            ctx.state.dialog = ActiveDialog::OpenProject;
            ctx.state.focused_input = Some(InputFocusTarget::OpenProjectSearch);
            ctx.state.dialog_scroll_y = 0.0;
        }
        PendingUnsavedAction::Record => {
            start_wgc_recording(hwnd, ctx, RecTargetMode::NewProject, true);
        }
    }
}

fn guard_or_run_destructive_action(
    hwnd: HWND,
    ctx: &mut EditorWindowCtx,
    action: PendingUnsavedAction,
) {
    if ctx.state.dirty || ctx.state.export_is_busy() {
        ctx.state.pending_unsaved_action = Some(action);
        ctx.state.dialog = ActiveDialog::UnsavedChanges;
        ctx.state.dialog_scroll_y = 0.0;
        ctx.layout_dirty = true;
        ctx.needs_render = true;
    } else {
        execute_pending_unsaved_action(hwnd, ctx, action);
    }
}

fn spawn_update_check(ctx: &mut EditorWindowCtx) {
    let ai_arc = Arc::clone(&ctx.ai_job);
    ctx.state.status_banner = Some("Checking for updates...".into());
    std::thread::spawn(move || {
        let current = crate::settings_store::APP_VERSION;
        let res = crate::settings_store::check_latest_github_release(current, None);
        if let Ok(mut j) = ai_arc.lock() {
            match res {
                Ok(info) if info.update_available => {
                    j.pending_update_url = Some(info.release_url);
                    j.pending_update_version = Some(info.latest_version.clone());
                    j.pending_status = Some(format!(
                        "Update available: v{} (current v{})",
                        info.latest_version, info.current_version
                    ));
                }
                Ok(info) => {
                    j.pending_status = Some(format!(
                        "You are up to date (v{})",
                        info.current_version
                    ));
                }
                Err(err) => {
                    j.pending_status = Some(format!("Update check failed: {err:#}"));
                }
            }
        }
    });
}

fn persist_editor_settings(state: &EditorPilotState) {
    if let Err(err) = save_persisted_settings(&state.settings_dir, &state.to_persisted_settings()) {
        eprintln!("[win_shell] save_persisted_settings failed: {err:#}");
    }
}

pub struct Win32PilotSession {
    pub editor_hwnd: HWND,
    pub hud_hwnd: HWND,
    ctx: Box<EditorWindowCtx>,
}

impl Win32PilotSession {
    pub fn create(
        mut state: EditorPilotState,
        audio: Arc<Mutex<SharedAudioMixerState>>,
        width: u32,
        height: u32,
        start_hud_only: bool,
        disable_content_protection: bool,
    ) -> Result<Self> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }

        let _ = crate::settings_store::ensure_onnx_runtime_env();
        state.onnx_ready = crate::settings_store::onnx_segmentation_ready();
        // Fast pure-Win32 display/window scan on startup; cameras & mics enumerate asynchronously
        // off the UI thread via native Media Foundation / DirectShow / WASAPI (`0` `ffmpeg.exe`).
        state.rec_sources = enumerate_capture_sources();
        if state.rec_source_idx >= state.rec_sources.len() {
            state.rec_source_idx = 0;
        }
        state.hydrate_settings(default_app_config_dir(), open_native_vault().as_ref());
        state.avatar_profile = crate::avatar_store::load_avatar_profile(&state.settings_dir);
        let projects_dir = state
            .project_path
            .as_ref()
            .and_then(|p| p.parent())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| default_app_config_dir()));
        let mut mcp_runtime = crate::mcp_runtime::McpRuntimeController::new(projects_dir);
        mcp_runtime.set_speech_runtime(
            state.settings_dir.clone(),
            Arc::new(crate::vault::credman::WindowsCredentialVault::new()),
        );
        let initial_mcp = state.to_persisted_settings().mcp_settings;
        state.mcp_status = mcp_runtime.apply_settings(&initial_mcp, &state.mcp_status.token);
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let editor_cls = w!("OpenScreenNativeEditor");
        let hud_cls = w!("OpenScreenNativeHud");
        let cam_cls = w!("OpenScreenNativeCamPreview");
        let cd_cls = w!("OpenScreenNativeCountdown");
        let (app_icon_big, app_icon_small) = load_official_app_icons(hinstance.into());
        let arrow_cursor = unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() };

        unsafe {
            let wc_ed = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
                lpfnWndProc: Some(editor_wnd_proc),
                hInstance: hinstance.into(),
                hIcon: app_icon_big,
                hIconSm: app_icon_small,
                hCursor: arrow_cursor,
                lpszClassName: editor_cls,
                ..Default::default()
            };
            RegisterClassExW(&wc_ed);

            let wc_hud = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(hud_wnd_proc),
                hInstance: hinstance.into(),
                hIcon: app_icon_big,
                hIconSm: app_icon_small,
                hCursor: arrow_cursor,
                lpszClassName: hud_cls,
                ..Default::default()
            };
            RegisterClassExW(&wc_hud);

            let wc_cam = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(cam_preview_wnd_proc),
                hInstance: hinstance.into(),
                hIcon: app_icon_big,
                hIconSm: app_icon_small,
                hCursor: arrow_cursor,
                lpszClassName: cam_cls,
                ..Default::default()
            };
            RegisterClassExW(&wc_cam);

            let wc_cd = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(countdown_wnd_proc),
                hInstance: hinstance.into(),
                hIcon: app_icon_big,
                hIconSm: app_icon_small,
                hCursor: arrow_cursor,
                lpszClassName: cd_cls,
                ..Default::default()
            };
            RegisterClassExW(&wc_cd);
        }

        let (init_x, init_y, init_w, init_h, init_max) =
            if let Some(b) = crate::settings_store::load_editor_window_bounds(&state.settings_dir) {
                let (wx, wy, ww, wh) = primary_work_area();
                let w_clamped = b.width.clamp(640, (ww as i32).max(1280));
                let h_clamped = b.height.clamp(480, (wh as i32).max(720));
                let x_clamped = b.x.clamp(wx as i32 - w_clamped + 120, (wx + ww) as i32 - 120);
                let y_clamped = b.y.clamp(wy as i32, (wy + wh) as i32 - 80);
                (x_clamped, y_clamped, w_clamped, h_clamped, b.maximized)
            } else {
                (60, 40, width as i32, height as i32, false)
            };
        state.window_maximized = init_max;
        let editor_hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                editor_cls,
                w!("OpenScreen"),
                WS_OVERLAPPEDWINDOW,
                init_x,
                init_y,
                init_w,
                init_h,
                None,
                None,
                hinstance,
                None,
            )?
        };
        unsafe {
            DragAcceptFiles(editor_hwnd, true);
        }
        apply_dwm_theme(editor_hwnd, state.theme);
        unsafe {
            let pref = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                editor_hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&pref as *const _) as *const c_void,
                std::mem::size_of_val(&pref) as u32,
            );
            let margins = MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 1,
                cyBottomHeight: 0,
            };
            let _ = DwmExtendFrameIntoClientArea(editor_hwnd, &margins);
        }

        let mut client_rect = RECT::default();
        unsafe {
            let _ = GetClientRect(editor_hwnd, &mut client_rect);
        }
        let client_w = (client_rect.right - client_rect.left).max(2) as u32;
        let client_h = (client_rect.bottom - client_rect.top).max(2) as u32;

        let init_scale = window_dpi(editor_hwnd) / 96.0;
        let (wx, wy, ww, wh) = primary_work_area();
        let mut hud = HudPilotState::bottom_centered_in_work_area(
            wx / init_scale,
            wy / init_scale,
            ww / init_scale,
            wh / init_scale,
            !disable_content_protection,
        );
        hud.active_locale = state.locale.clone();
        hud.locale_label = state
            .locale
            .split('-')
            .next()
            .unwrap_or("en")
            .to_ascii_uppercase();
        hud.source_chosen = state.rec_source_chosen;
        hud.system_audio_enabled = state.rec_system_audio;
        hud.mic_enabled = state.rec_mic;
        hud.camera_enabled = state.rec_camera;
        hud.editable_cursor = state.rec_editable_cursor;
        hud.countdown_sec = state.rec_countdown_sec;
        hud.camera_quality = state.rec_camera_quality.clone();
        sync_audio_settings_to_mixer(&state, &audio);
        if state.rec_source_chosen {
            if let Some(src) = state.rec_sources.get(state.rec_source_idx) {
                hud.source_label = format_hud_source_label(&src.label);
                hud.recompute_layout();
            }
        }
        let hud_px_x = (hud.bounds.x * init_scale).round() as i32;
        let hud_px_y = (hud.bounds.y * init_scale).round() as i32;
        let hud_px_w = (hud.bounds.width * init_scale).round().max(2.0) as i32;
        let hud_px_h = (hud.bounds.height * init_scale).round().max(2.0) as i32;
        let hud_hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                hud_cls,
                w!("OpenScreen HUD"),
                WS_POPUP,
                hud_px_x,
                hud_px_y,
                hud_px_w,
                hud_px_h,
                None,
                None,
                hinstance,
                None,
            )?
        };
        unsafe {
            let pref = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                hud_hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&pref as *const _) as *const c_void,
                std::mem::size_of_val(&pref) as u32,
            );
        }
        let _ = apply_hud_content_protection(hud_hwnd, hud.content_protection_enabled);

        let cam_preview = FloatingCameraState::default();
        let (cam_w_dip, cam_h_dip) = cam_preview.window_size_dip();
        let cam_px_w = (cam_w_dip * init_scale).round().max(32.0) as i32;
        let cam_px_h = (cam_h_dip * init_scale).round().max(32.0) as i32;
        let cam_preview_hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
                cam_cls,
                w!("OpenScreen Camera Preview"),
                WS_POPUP,
                0,
                0,
                cam_px_w,
                cam_px_h,
                None,
                None,
                hinstance,
                None,
            )?
        };
        unsafe {
            let pref = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                cam_preview_hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&pref as *const _) as *const c_void,
                std::mem::size_of_val(&pref) as u32,
            );
        }
        // Keep Floating Camera Preview excluded from screen recordings (`WDA_EXCLUDEFROMCAPTURE`,
        // honoring `OPENSCREEN_DISABLE_CONTENT_PROTECTION=1` for automated screenshots).
        let _ = apply_hud_content_protection(cam_preview_hwnd, hud.content_protection_enabled);

        let cd_px_w = (COUNTDOWN_W_DIP * init_scale).round().max(64.0) as i32;
        let cd_px_h = (COUNTDOWN_H_DIP * init_scale).round().max(64.0) as i32;
        let countdown_hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED
                    | WS_EX_NOREDIRECTIONBITMAP,
                cd_cls,
                w!("OpenScreen Countdown"),
                WS_POPUP,
                0,
                0,
                cd_px_w,
                cd_px_h,
                None,
                None,
                hinstance,
                None,
            )?
        };
        unsafe {
            let pref = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                countdown_hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&pref as *const _) as *const c_void,
                std::mem::size_of_val(&pref) as u32,
            );
        }

        apply_window_app_icons(editor_hwnd, app_icon_big, app_icon_small);
        apply_window_app_icons(hud_hwnd, app_icon_big, app_icon_small);
        apply_window_app_icons(cam_preview_hwnd, app_icon_big, app_icon_small);
        apply_window_app_icons(countdown_hwnd, app_icon_big, app_icon_small);

        let tray_icon_idle = create_tray_icon(false);
        let tray_icon_rec = create_tray_icon(true);

        let telemetry = PerfTelemetry::from_env();
        let audio_clock = audio
            .lock()
            .map(|g| Arc::clone(&g.atomic_clock))
            .unwrap_or_else(|_| Arc::new(AtomicPlaybackClock::new()));
        let gpu = ZeroCopyGpuPipeline::new()?;
        gpu.set_perf_telemetry(telemetry.clone());
        state.gpu_backend_label = if gpu.used_warp_fallback {
            "Direct3D 11 Software (WARP)".into()
        } else {
            "Direct3D 11 Hardware".into()
        };
        sync_audio_settings_to_mixer(&state, &audio);
        let presenter = gpu.attach_hwnd(editor_hwnd, client_w, client_h)?;
        let hud_presenter = gpu.attach_hwnd(hud_hwnd, hud_px_w as u32, hud_px_h as u32)?;
        let cam_preview_presenter =
            gpu.attach_hwnd(cam_preview_hwnd, cam_px_w as u32, cam_px_h as u32)?;
        let countdown_presenter =
            gpu.attach_hwnd(countdown_hwnd, cd_px_w as u32, cd_px_h as u32)?;
        let scale = window_dpi(editor_hwnd) / 96.0;
        let init_layout =
            compute_editor_layout(&state, client_w as f32 / scale, client_h as f32 / scale);
        let uia = WindowsAccessKitHost::new(
            editor_hwnd,
            &state,
            &init_layout,
            client_screen_origin(editor_hwnd),
            scale,
        );
        let hud_scale = window_dpi(hud_hwnd) / 96.0;
        let hud_uia = WindowsAccessKitHost::new_from_root(
            hud_hwnd,
            &build_hud_uia_tree(&hud),
            client_screen_origin(hud_hwnd),
            hud_scale,
        );
        let cam_preview_uia = WindowsAccessKitHost::new_from_root(
            cam_preview_hwnd,
            &cam_preview.build_uia_tree(),
            client_screen_origin(cam_preview_hwnd),
            hud_scale,
        );
        let settings_dir_hash = settings_dir_instance_hash(&state.settings_dir);
        let restore_instance_msg = single_instance_restore_msg();
        let mut ctx = Box::new(EditorWindowCtx {
            editor_hwnd,
            state,
            hud,
            hud_hwnd,
            cam_preview_hwnd,
            cam_preview_presenter,
            cam_preview_uia,
            cam_preview,
            cam_preview_needs_paint: false,
            cam_preview_tracking_mouse: false,
            countdown_hwnd,
            countdown_presenter,
            countdown_tick_started_at: Instant::now(),
            app_icon_big,
            app_icon_small,
            tray_icon_idle,
            tray_icon_rec,
            audio,
            audio_clock,
            gpu,
            presenter,
            hud_presenter,
            uia,
            hud_uia,
            last_tick: Instant::now(),
            last_uia_sync: Instant::now(),
            uia_deferred: false,
            needs_render: true,
            hud_needs_paint: true,
            hud_last_timer_paint: Instant::now(),
            cached_layout: Some((client_w, client_h, (scale * 960.0).round() as i32, init_layout)),
            layout_dirty: false,
            last_scrub_mouse_instant: None,
            last_auto_scrolled_word_id: None,
            last_user_inspector_scroll: None,
            telemetry,
            export_job: Arc::new(Mutex::new(ExportJobState::default())),
            stt_job: Arc::new(Mutex::new(SttJobState::default())),
            ai_job: Arc::new(Mutex::new(AsyncAiJobState::default())),
            current_cursor: NativeCursorKind::Arrow,
            editor_tracking_mouse: false,
            capture: None,
            mcp_runtime,
            whisper_child: None,
            chat_cancel: Arc::new(AtomicBool::new(false)),
            export_cancel: Arc::new(AtomicBool::new(false)),
            #[cfg(feature = "compositor-bridge")]
            export_ctrl: None,
            stt_cancel: Arc::new(AtomicBool::new(false)),
            stt_queue: VecDeque::new(),
            tts_cancel: Arc::new(AtomicBool::new(false)),
            voiceover_rec: None,
            voiceover_prev_mute_recording: None,
            avatar_rec: None,
            avatar_rec_started: None,
            avatar_best_frame: None,
            rec_countdown_pending: None,
            notes_hwnd: None,
            notes_edit_hwnd: None,
            mic_ctrl: MicMeterController::new()?,
            cam_ctrl: CameraPreviewController::new()?,
            last_desired_cam: None,
            cam_shm: None,
            last_cam_frame_seq: 0,
            device_refresh_running: Arc::new(AtomicBool::new(false)),
            device_refresh_out: Arc::new(Mutex::new(None)),
            thumb_refresh_running: Arc::new(AtomicBool::new(false)),
            thumb_refresh_out: Arc::new(Mutex::new(None)),
            source_refresh_running: Arc::new(AtomicBool::new(false)),
            source_refresh_out: Arc::new(Mutex::new(None)),
            cam_sidebar_path: None,
            cam_sidebar_running: Arc::new(AtomicBool::new(false)),
            cam_sidebar_out: Arc::new(Mutex::new(None)),
            pending_stop_out: Arc::new(Mutex::new(None)),
            drag_undo_snapshot: None,
            input_all_selected: false,
            last_synth_word_click: None,
            last_text_dblclk: None,
            last_caret_blink_phase: false,
            restore_instance_msg,
            settings_dir_hash,
        });

        unsafe {
            SetWindowLongPtrW(
                editor_hwnd,
                GWLP_USERDATA,
                (&*ctx as *const EditorWindowCtx) as isize,
            );
            SetWindowLongPtrW(
                hud_hwnd,
                GWLP_USERDATA,
                (&*ctx as *const EditorWindowCtx) as isize,
            );
            SetWindowLongPtrW(
                cam_preview_hwnd,
                GWLP_USERDATA,
                (&*ctx as *const EditorWindowCtx) as isize,
            );
            SetWindowLongPtrW(
                countdown_hwnd,
                GWLP_USERDATA,
                (&*ctx as *const EditorWindowCtx) as isize,
            );
            // Trigger initial WM_NCCALCSIZE after GWLP_USERDATA is set so the window starts frameless.
            let _ = SetWindowPos(
                editor_hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
            let mut post_rc = RECT::default();
            if GetClientRect(editor_hwnd, &mut post_rc).is_ok() {
                let nw = (post_rc.right - post_rc.left).max(2) as u32;
                let nh = (post_rc.bottom - post_rc.top).max(2) as u32;
                if nw != ctx.presenter.width || nh != ctx.presenter.height {
                    if let Err(err) = ctx.presenter.resize(&ctx.gpu, nw, nh) {
                        eprintln!("[win_shell] initial presenter resize failed: {err:#}");
                    }
                    let post_scale = window_dpi(editor_hwnd) / 96.0;
                    let post_layout = compute_editor_layout(
                        &ctx.state,
                        nw as f32 / post_scale,
                        nh as f32 / post_scale,
                    );
                    ctx.uia.sync_tree(
                        &ctx.state,
                        &post_layout,
                        client_screen_origin(editor_hwnd),
                        post_scale,
                    );
                }
            }
            paint_hud_window(hud_hwnd, &ctx.gpu, &ctx.hud_presenter, &ctx.hud, None);
            let _ = RegisterHotKey(editor_hwnd, HOTKEY_TOGGLE_ID, MOD_CONTROL | MOD_SHIFT, 0x4F);
            register_tray_icon(editor_hwnd, ctx.tray_icon_idle, "OpenScreen");
            // Round 15.5: Pre-fetch live ElevenLabs voices off-thread when configured so the user's
            // personal / Professional Voice Clone is ready immediately on first interaction.
            spawn_fetch_elevenlabs_voices(&mut ctx, false);
            if start_hud_only {
                let _ = ShowWindow(hud_hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hud_hwnd);
                let hud_scale = window_dpi(hud_hwnd) / 96.0;
                ctx.hud_uia.sync_root(
                    &build_hud_uia_tree(&ctx.hud),
                    client_screen_origin(hud_hwnd),
                    hud_scale,
                );
            } else {
                // Immediately prime the dedicated-device async video worker for `t = 0.0s` +
                // wallpaper so the opening stage frame displays live video without waiting for
                // Spacebar or scrubbing.
                if !ctx.state.doc.timeline.clips.is_empty() {
                    let init_scale = (window_dpi(editor_hwnd) / 96.0).max(1.0);
                    let init_lay = current_layout(&mut ctx, editor_hwnd);
                    ctx.gpu
                        .submit_async_video_target(&ctx.state, &init_lay, init_scale, true);
                    ctx.state.scene_dirty = false;
                }
                let _ = ShowWindow(
                    editor_hwnd,
                    if init_max { SW_SHOWMAXIMIZED } else { SW_SHOW },
                );
            }
        }
        // Kick off non-blocking native camera & microphone enumeration in background (<10 ms).
        spawn_async_device_refresh(&ctx);

        Ok(Self {
            editor_hwnd,
            hud_hwnd,
            ctx,
        })
    }

    pub fn pump_once(&mut self) -> Result<bool> {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return Ok(false);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // Real click-through & live OS hover polling on the transparent `906×694` HUD window:
        // empty reserve pixels stay `WS_EX_LAYERED | WS_EX_TRANSPARENT` so desktop clicks pass
        // right through; hovering the painted bar or open popover lifts click-through immediately!
        if unsafe { IsWindowVisible(self.hud_hwnd) }.as_bool() {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let mut cli = pt;
                unsafe {
                    let _ = ScreenToClient(self.hud_hwnd, &mut cli);
                }
                let scale = window_dpi(self.hud_hwnd) / 96.0;
                let lx = cli.x as f32 / scale;
                let ly = cli.y as f32 / scale;
                let interactive = self.ctx.hud.hit_test_interactive_local(lx, ly);
                set_hud_click_through(self.hud_hwnd, !interactive);
                let (next_hov, next_rect) = if interactive {
                    match self
                        .ctx
                        .hud
                        .hit_screen(self.ctx.hud.bounds.x + lx, self.ctx.hud.bounds.y + ly)
                    {
                        Some((a, r)) => (Some(a), Some(r)),
                        None => (None, None),
                    }
                } else {
                    (None, None)
                };
                if next_hov != self.ctx.hud.hover_action {
                    self.ctx.hud.hover_action = next_hov;
                    self.ctx.hud.hover_rect = next_rect;
                    self.ctx.hud_needs_paint = true;
                }
            }
        }
        // Poll background video export job progress/completion (`EXP-1..EXP-12`).
        let mut persist_after_export = false;
        if let Ok(mut job) = self.ctx.export_job.lock() {
            if job.cancelled {
                job.running = false;
                job.cancelled = false;
                job.phase = ExportPhase::Idle;
                job.finished_msg = None;
                job.error_msg = None;
                #[cfg(feature = "compositor-bridge")]
                {
                    self.ctx.export_ctrl = None;
                }
                self.ctx.state.export_running = false;
                self.ctx.state.export_cancel_pending = false;
                self.ctx.state.export_phase = ExportPhase::Idle;
                self.ctx.state.export_error_message = None;
                self.ctx.state.status_banner = Some("Export cancelled".into());
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            } else if let Some(err_msg) = job.error_msg.take() {
                job.running = false;
                job.phase = ExportPhase::Error;
                #[cfg(feature = "compositor-bridge")]
                {
                    self.ctx.export_ctrl = None;
                }
                self.ctx.state.export_running = false;
                self.ctx.state.export_cancel_pending = false;
                self.ctx.state.export_phase = ExportPhase::Error;
                self.ctx.state.export_error_message = Some(err_msg.clone());
                self.ctx.state.status_banner = Some(err_msg.clone());
                self.ctx.state.export_status_text = Some(err_msg);
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            } else if let Some(done_msg) = job.finished_msg.take() {
                job.running = false;
                job.phase = ExportPhase::Done;
                #[cfg(feature = "compositor-bridge")]
                {
                    self.ctx.export_ctrl = None;
                }
                self.ctx.state.export_running = false;
                self.ctx.state.export_cancel_pending = false;
                self.ctx.state.export_phase = ExportPhase::Done;
                self.ctx.state.export_error_message = None;
                self.ctx.state.export_elapsed_sec = job.elapsed_sec;
                self.ctx.state.export_video_duration_s = job.video_duration_s;
                self.ctx.state.export_output_bytes = job.output_bytes;
                self.ctx.state.export_used_cpu_compositor = job.used_cpu_fallback;
                if let Some(out_p) = job.last_output_path.take() {
                    self.ctx.state.export_last_output_path = Some(out_p);
                }
                self.ctx.state.successful_exports =
                    self.ctx.state.successful_exports.saturating_add(1);
                self.ctx.state.export_star_prompt_visible =
                    crate::settings_store::offers_star_prompt(
                        self.ctx.state.successful_exports,
                        self.ctx.state.star_prompt_dismissed,
                        self.ctx.capture.is_some(),
                    );
                persist_after_export = true;
                self.ctx.state.status_banner = Some(done_msg.clone());
                self.ctx.state.export_status_text = Some(done_msg);
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            } else if job.running {
                self.ctx.state.export_running = true;
                self.ctx.state.export_phase = job.phase;
                self.ctx.state.export_current_frame = job.progress_frames;
                if job.total_frames > 0 {
                    self.ctx.state.export_total_frames = job.total_frames;
                }
                self.ctx.state.export_elapsed_sec = job
                    .started_at
                    .map_or(0.0, |t| t.elapsed().as_secs_f64());
                self.ctx.state.export_used_cpu_compositor = job.used_cpu_fallback;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
        }
        if persist_after_export {
            persist_editor_settings(&self.ctx.state);
        }

        // Poll dedicated background STT job progress, transcripts & auto-transcribe queue (`STT-1..STT-8`).
        let mut stt_ready_for_next = false;
        if let Ok(mut stt) = self.ctx.stt_job.lock() {
            if (stt.running || stt.finished)
                && (self.ctx.state.stt_phase != stt.phase
                    || (self.ctx.state.stt_progress_pct - stt.progress_pct).abs() > 0.4
                    || self.ctx.state.stt_progress_label != stt.progress_label)
            {
                self.ctx.state.stt_phase = stt.phase;
                self.ctx.state.stt_progress_pct = stt.progress_pct;
                self.ctx.state.stt_progress_label = stt.progress_label.clone();
                self.ctx.state.stt_backend_label = stt.backend_label.clone();
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            if let Some(bytes) = stt.models_disk_bytes.take() {
                self.ctx.state.stt_models_disk_bytes = bytes;
                self.ctx.needs_render = true;
            }
            if let Some(msg) = stt.pending_stt_status.take() {
                self.ctx.state.stt_status = msg;
                self.ctx.needs_render = true;
            }
            if let Some(msg) = stt.pending_settings_status.take() {
                self.ctx.state.settings_status_line = msg;
                self.ctx.needs_render = true;
            }
            if let Some(msg) = stt.pending_status.take() {
                self.ctx.state.status_banner = Some(msg);
                self.ctx.needs_render = true;
            }
            if let Some(mut tr) = stt.pending_transcript.take() {
                let prev = self.ctx.state.doc.clone();
                if let Some(existing) = self
                    .ctx
                    .state
                    .doc
                    .transcripts
                    .iter()
                    .find(|t| t.asset_id == tr.asset_id)
                {
                    openscreen_core::stt::merge_preserved_word_edits(
                        existing,
                        &mut tr,
                    );
                }
                self.ctx
                    .state
                    .doc
                    .transcripts
                    .retain(|t| t.asset_id != tr.asset_id);
                self.ctx.state.doc.transcripts.push(tr.clone());
                self.ctx.state.doc.transcript = Some(tr);
                self.ctx.state.history.push_snapshot("Whisper STT Transcript", prev);
                self.ctx.state.dirty = true;
                self.ctx.state.scene_dirty = true;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            if stt.finished {
                stt.finished = false;
                stt.running = false;
                if let Some(err) = stt.pending_error.take() {
                    self.ctx.state.stt_phase = SttPhase::Error;
                    self.ctx.state.stt_status = err.clone();
                    self.ctx.state.stt_progress_label = err;
                } else {
                    self.ctx.state.stt_phase = SttPhase::Idle;
                    self.ctx.state.stt_progress_pct = 0.0;
                    self.ctx.state.stt_progress_label.clear();
                }
                stt_ready_for_next = true;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
        }
        if stt_ready_for_next && !self.ctx.stt_cancel.load(Ordering::Relaxed) {
            if let Some(next_aid) = self.ctx.stt_queue.pop_front() {
                spawn_stt_transcription(&mut self.ctx, Some(&next_aid), true);
            }
        }
        // Poll async LLM / STT / TTS / HeyGen background job outputs.
        if let Ok(mut ai) = self.ctx.ai_job.lock() {
            if self.ctx.state.chat_running != ai.chat_running
                || self.ctx.state.chat_stream_partial != ai.chat_stream_partial
                || self.ctx.state.chat_active_steps != ai.chat_active_steps
            {
                self.ctx.state.chat_running = ai.chat_running;
                self.ctx.state.chat_stream_partial = ai.chat_stream_partial.clone();
                self.ctx.state.chat_active_steps = ai.chat_active_steps.clone();
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            if ai.caption_translating_done {
                ai.caption_translating_done = false;
                self.ctx.state.caption_translating = false;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            if let Some(err) = ai.pending_caption_error.take() {
                self.ctx.state.caption_translate_error = Some(err);
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            if ai.llm_test_done {
                ai.llm_test_done = false;
                self.ctx.state.settings_testing_llm = false;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            if ai.llm_models_done {
                ai.llm_models_done = false;
                self.ctx.state.settings_loading_models = false;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            if let Some(msg) = ai.pending_status.take() {
                self.ctx.state.status_banner = Some(msg);
                self.ctx.needs_render = true;
            }
            if let Some(msg) = ai.pending_settings_status.take() {
                self.ctx.state.settings_status_line = msg;
                self.ctx.needs_render = true;
            }
            if let Some(msg) = ai.pending_stt_status.take() {
                self.ctx.state.stt_status = msg;
                self.ctx.needs_render = true;
            }
            if let Some(models) = ai.pending_llm_models.take() {
                self.ctx.state.available_llm_models = models;
                self.ctx.needs_render = true;
            }
            if let Some(url) = ai.pending_update_url.take() {
                self.ctx.state.available_update_url = Some(url);
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            if let Some(ver) = ai.pending_update_version.take() {
                self.ctx.state.available_update_version = Some(ver.clone());
                self.ctx.hud.available_update_version = Some(ver);
                self.ctx.hud.recompute_layout();
                self.ctx.hud_needs_paint = true;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            let mut got_chat_reply = false;
            for reply in ai.pending_chat_replies.drain(..) {
                self.ctx.state.chat_messages.push(reply);
                got_chat_reply = true;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            if got_chat_reply {
                // Auto-scroll chat feed cleanly to bottom on new messages (`F4-2`)
                self.ctx.state.chat_scroll_y = 100_000.0;
            }
            if let Some(hist) = ai.pending_chat_history.take() {
                self.ctx.state.chat_history = hist.clone();
                self.ctx.state.chat_sessions.active_session_mut().messages = hist;
                if let Err(err) = self.ctx.state.chat_sessions.save(&self.ctx.state.settings_dir) {
                    eprintln!("[win_shell] chat_sessions save failed: {err:#}");
                }
            }
            let mut tr_batches: Vec<(String, String, BTreeMap<String, String>)> =
                ai.pending_caption_translations.drain(..).collect();
            if let Some(single) = ai.pending_caption_translation.take() {
                tr_batches.push(single);
            }
            if !tr_batches.is_empty() {
                let prev = self.ctx.state.doc.clone();
                let mut last_lang = String::new();
                for (asset_id, lang_code, tr_map) in tr_batches {
                    openscreen_core::captions::write_caption_translation(
                        &mut self.ctx.state.doc,
                        &lang_code,
                        &lang_code.to_uppercase(),
                        &asset_id,
                        tr_map,
                        Some(self.ctx.state.model_id.clone()),
                    );
                    last_lang = lang_code;
                }
                if !last_lang.is_empty() {
                    self.ctx.state.caption_settings.language = Some(last_lang.clone());
                    openscreen_core::captions::write_caption_settings(
                        &mut self.ctx.state.doc,
                        &self.ctx.state.caption_settings,
                    );
                    self.ctx.state.caption_language = last_lang;
                }
                self.ctx.state.caption_translate_error = None;
                self.ctx.state.history.push_snapshot("Translate Captions", prev);
                self.ctx.state.dirty = true;
                self.ctx.state.scene_dirty = true;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            if let Some(mut next_doc) = ai.pending_mutated_doc.take() {
                let prev = self.ctx.state.doc.clone();
                if let Some(tr) = ai.pending_transcript.take() {
                    next_doc.transcripts.retain(|t| t.asset_id != tr.asset_id);
                    next_doc.transcripts.push(tr.clone());
                    next_doc.transcript = Some(tr);
                }
                self.ctx.state.chat_undo_batch_doc = Some(prev.clone());
                self.ctx.state.doc = next_doc;
                self.ctx.state.history.push_snapshot("AI Assistant Edit", prev);
                self.ctx.state.dirty = true;
                self.ctx.state.scene_dirty = true;
                self.ctx.needs_render = true;
            } else if let Some(tr) = ai.pending_transcript.take() {
                let prev = self.ctx.state.doc.clone();
                self.ctx.state.doc.transcripts.retain(|t| t.asset_id != tr.asset_id);
                self.ctx.state.doc.transcripts.push(tr.clone());
                self.ctx.state.doc.transcript = Some(tr);
                self.ctx.state.history.push_snapshot("Whisper STT Transcript", prev);
                self.ctx.state.dirty = true;
                self.ctx.state.scene_dirty = true;
                self.ctx.needs_render = true;
            }
            if let Some((asset, track)) = ai.pending_audio_track.take() {
                let prev = self.ctx.state.doc.clone();
                let track_id = track.id.clone();
                self.ctx.state.doc.assets.push(asset);
                self.ctx.state.doc.audio_tracks.push(track);
                self.ctx.state.history.push_snapshot("AI Speech (TTS)", prev);
                self.ctx.state.selected_id = Some(track_id);
                self.ctx.state.dirty = true;
                self.ctx.state.scene_dirty = true;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                spawn_decode_audio_for_doc_opts(&self.ctx.state.doc, &self.ctx.audio, false);
                sync_audio_settings_to_mixer(&self.ctx.state, &self.ctx.audio);
            }
            if let Some(progress) = ai.inserted_speech_progress.take() {
                if self.ctx.state.transcript_insert_busy
                    && ai.pending_inserted_speech_error.is_none()
                    && ai.pending_inserted_speech.is_none()
                {
                    self.ctx.state.transcript_insert_status = progress.clone();
                    self.ctx.state.status_banner = Some(progress);
                    self.ctx.layout_dirty = true;
                    self.ctx.needs_render = true;
                    self.ctx.uia_deferred = true;
                }
            }
            if let Some(err) = ai.pending_inserted_speech_error.take() {
                let _ = ai.inserted_speech_progress.take();
                self.ctx.state.transcript_insert_busy = false;
                self.ctx.state.updating_inserted_clip_id = None;
                self.ctx.state.transcript_insert_status.clear();
                self.ctx.state.inserted_clip_status.clear();
                self.ctx.state.transcript_insert_error = Some(err.clone());
                self.ctx.state.transcript_insert_notice = None;
                self.ctx.state.status_banner = Some(err);
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
            if let Some(cloned_voice) = ai.pending_auto_cloned_voice.take() {
                let vid = cloned_voice.voice_id.clone();
                self.ctx.state.set_cached_auto_cloned_voice_id(Some(&vid));
                self.ctx
                    .state
                    .elevenlabs_voices
                    .retain(|v| v.voice_id != vid);
                self.ctx.state.elevenlabs_voices.insert(0, cloned_voice);
                self.ctx.state.elevenlabs_voices_loaded = true;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
            if let Some((fal_model, cloned_ref)) = ai.pending_fal_cloned_voice.take() {
                match fal_model.as_str() {
                    "minimax-2.8-hd" => {
                        self.ctx.state.fal_minimax_voice_id = Some(cloned_ref);
                        persist_editor_settings(&self.ctx.state);
                    }
                    "qwen3-tts-1.7b" => {
                        self.ctx
                            .state
                            .set_cached_fal_qwen_embedding_url(Some(&cloned_ref));
                    }
                    "chatterbox-multilingual" => {
                        self.ctx
                            .state
                            .set_cached_fal_chatterbox_ref_url(Some(&cloned_ref));
                    }
                    _ => {}
                }
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
            if let Some(reset_res) = ai.pending_reset_clone_done.take() {
                let msg = match reset_res {
                    Ok(m) => m,
                    Err(e) => format!("Cleared local clone cache (remote delete note: {e})"),
                };
                self.ctx.state.voice_clone_status = msg.clone();
                self.ctx.state.settings_status_line = msg.clone();
                self.ctx.state.status_banner = Some(msg);
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
            if let Some(done) = ai.pending_inserted_speech.take() {
                self.ctx.state.transcript_insert_busy = false;
                self.ctx.state.updating_inserted_clip_id = None;
                self.ctx.state.transcript_insert_error = None;
                let prev = self.ctx.state.doc.clone();
                match done {
                    InsertedSpeechJobResult::Splice {
                        input,
                        completion_notice,
                    } => {
                        match crate::transcript_ops::splice_inserted_speech_clip(
                            &mut self.ctx.state.doc,
                            input,
                        ) {
                            Ok(outcome) => {
                                self.ctx
                                    .state
                                    .history
                                    .push_snapshot("Insert AI speech", prev);
                                self.ctx.state.transcript_insert_open = false;
                                self.ctx.state.transcript_insert_text.clear();
                                self.ctx.state.transcript_insert_status.clear();
                                self.ctx.state.transcript_insert_error = None;
                                if self.ctx.state.focused_input
                                    == Some(InputFocusTarget::TranscriptInsertText)
                                {
                                    self.ctx.state.focused_input = None;
                                }
                                self.ctx.state.dirty = true;
                                self.ctx.state.scene_dirty = true;
                                self.ctx
                                    .state
                                    .select_inserted_speech_clip(&outcome.clip_id);
                                self.ctx.state.timeline_sec = outcome.timeline_start_sec;
                                self.ctx.gpu.reset_compositor_session();
                                spawn_decode_audio_for_doc_opts(
                                    &self.ctx.state.doc,
                                    &self.ctx.audio,
                                    false,
                                );
                                sync_audio_settings_to_mixer(&self.ctx.state, &self.ctx.audio);
                                self.ctx.audio_clock.request_seek(outcome.timeline_start_sec);
                                if let Some(notice) = completion_notice {
                                    self.ctx.state.transcript_insert_notice = Some(notice.clone());
                                    self.ctx.state.status_banner = Some(notice);
                                } else {
                                    self.ctx.state.transcript_insert_notice = None;
                                    self.ctx.state.status_banner = Some(format!(
                                        "Inserted speech clip ({:.1}s)",
                                        outcome.duration_sec
                                    ));
                                }
                            }
                            Err(err) => {
                                let msg = format!("Insert speech failed: {err:#}");
                                self.ctx.state.transcript_insert_status.clear();
                                self.ctx.state.inserted_clip_status.clear();
                                self.ctx.state.transcript_insert_error = Some(msg.clone());
                                self.ctx.state.status_banner = Some(msg);
                            }
                        }
                    }
                    InsertedSpeechJobResult::Replace {
                        clip_id,
                        text,
                        provider,
                        voice_id,
                        mode,
                        webcam_mode,
                        clip_media_path,
                        animated_webcam_path,
                        duration_sec,
                        completion_notice,
                    } => {
                        match crate::transcript_ops::replace_inserted_speech_clip(
                            &mut self.ctx.state.doc,
                            &clip_id,
                            &text,
                            &provider,
                            &voice_id,
                            mode,
                            webcam_mode,
                            Some(&clip_media_path),
                            animated_webcam_path,
                            duration_sec,
                        ) {
                            Ok(outcome) => {
                                self.ctx
                                    .state
                                    .history
                                    .push_snapshot("Regenerate AI speech", prev);
                                self.ctx.state.dirty = true;
                                self.ctx.state.scene_dirty = true;
                                if self.ctx.state.focused_input
                                    == Some(InputFocusTarget::InsertedClipEditText)
                                {
                                    self.ctx.state.focused_input = None;
                                }
                                self.ctx.state.transcript_insert_error = None;
                                self.ctx.state.timeline_sec = outcome.timeline_start_sec;
                                self.ctx.gpu.reset_compositor_session();
                                spawn_decode_audio_for_doc_opts(
                                    &self.ctx.state.doc,
                                    &self.ctx.audio,
                                    false,
                                );
                                sync_audio_settings_to_mixer(&self.ctx.state, &self.ctx.audio);
                                self.ctx.audio_clock.request_seek(outcome.timeline_start_sec);
                                self.ctx.state.transcript_insert_status.clear();
                                self.ctx.state.inserted_clip_status.clear();
                                if let Some(notice) = completion_notice {
                                    self.ctx.state.transcript_insert_notice = Some(notice.clone());
                                    self.ctx.state.status_banner = Some(notice);
                                } else {
                                    self.ctx.state.transcript_insert_notice = None;
                                    self.ctx.state.status_banner = Some(format!(
                                        "Updated speech ({:.1}s)",
                                        outcome.duration_sec
                                    ));
                                }
                            }
                            Err(err) => {
                                let msg = format!("Regenerate speech failed: {err:#}");
                                self.ctx.state.transcript_insert_status.clear();
                                self.ctx.state.inserted_clip_status.clear();
                                self.ctx.state.transcript_insert_error = Some(msg.clone());
                                self.ctx.state.status_banner = Some(msg);
                            }
                        }
                    }
                }
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
            if let Some(prog) = ai.layout_avatar_progress.take() {
                if self.ctx.state.layout_avatar_busy {
                    let (stage_opt, clean_msg) = EditorPilotState::parse_avatar_gen_stage(&prog);
                    if let Some((step, total)) = stage_opt {
                        self.ctx.state.layout_avatar_step = step;
                        self.ctx.state.layout_avatar_total_steps = total;
                    }
                    self.ctx.state.layout_avatar_progress = clean_msg.to_owned();
                    self.ctx.layout_dirty = true;
                    self.ctx.needs_render = true;
                }
            }
            if let Some(av_res) = ai.pending_layout_avatar.take() {
                self.ctx.state.layout_avatar_busy = false;
                self.ctx.state.layout_avatar_started = None;
                self.ctx.state.layout_avatar_step = 0;
                self.ctx.state.layout_avatar_progress.clear();
                match av_res {
                    Ok(res) => {
                        let prev = self.ctx.state.doc.clone();
                        let (w, h) = match res.outcome.resolution.as_str() {
                            "480p" => (854, 480),
                            "1080p" => (1920, 1080),
                            _ => (1280, 720),
                        };
                        let video_str = res.outcome.video_path.to_string_lossy().into_owned();
                        let audio_str = res.outcome.audio_path.to_string_lossy().into_owned();
                        let attach_res = if let Some(ref tl_cues) = res.timeline_cues {
                            crate::transcript_ops::attach_generated_avatar_timeline_to_doc(
                                &mut self.ctx.state.doc,
                                &video_str,
                                &audio_str,
                                tl_cues,
                                res.timeline_total_dur.max(res.outcome.duration_sec),
                                w,
                                h,
                                &res.language,
                                res.target_clip_id.as_deref(),
                            )
                        } else {
                            let speech_dur = if res.outcome.speech_duration_sec > 0.1 {
                                res.outcome.speech_duration_sec
                            } else {
                                res.outcome.duration_sec
                            };
                            crate::transcript_ops::attach_generated_avatar_clip_to_doc(
                                &mut self.ctx.state.doc,
                                &video_str,
                                res.attach_audio.then_some(audio_str.as_str()),
                                &res.script,
                                speech_dur,
                                w,
                                h,
                                30.0,
                                &res.language,
                                res.placement,
                                res.target_clip_id.as_deref(),
                            )
                        };
                        match attach_res {
                            Ok(attached) => {
                                self.ctx
                                    .state
                                    .history
                                    .push_snapshot("Generate AI Avatar", prev);
                                self.ctx.state.sync_cached_fields_from_doc();
                                self.ctx.state.dirty = true;
                                self.ctx.state.scene_dirty = true;
                                self.ctx.state.layout_avatar_error.clear();
                                if res.attach_audio {
                                    self.ctx.state.layout_avatar_script.clear();
                                }
                                if self.ctx.state.focused_input
                                    == Some(InputFocusTarget::LayoutAvatarScript)
                                {
                                    self.ctx.state.focused_input = None;
                                }
                                self.ctx.state.timeline_sec = attached.timeline_start_sec;
                                self.ctx.gpu.reset_compositor_session();
                                self.ctx.cam_sidebar_path = None;
                                spawn_decode_audio_for_doc_opts(
                                    &self.ctx.state.doc,
                                    &self.ctx.audio,
                                    false,
                                );
                                sync_audio_settings_to_mixer(&self.ctx.state, &self.ctx.audio);
                                self.ctx.audio_clock.request_seek(attached.timeline_start_sec);
                                self.ctx.state.status_banner = Some(format!(
                                    "AI Avatar ready ({:.1}s · {})",
                                    attached.duration_sec, res.outcome.resolution
                                ));
                            }
                            Err(err) => {
                                let msg = format!("Attach avatar failed: {err:#}");
                                self.ctx.state.layout_avatar_error = msg.clone();
                                self.ctx.state.status_banner = Some(msg);
                            }
                        }
                    }
                    Err(err) => {
                        self.ctx.state.layout_avatar_error = err.clone();
                        self.ctx.state.status_banner = Some(err);
                    }
                }
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
            if let Some(voices_res) = ai.pending_elevenlabs_voices.take() {
                match voices_res {
                    Ok(voices) => {
                        self.ctx.state.apply_fetched_elevenlabs_voices(voices);
                        if let Some(dd) = self.ctx.state.open_dropdown.as_ref() {
                            if matches!(
                                dd.kind,
                                DropdownKind::SettingsTtsVoice
                                    | DropdownKind::TranscriptInsertVoice
                                    | DropdownKind::InsertedClipVoice
                            ) {
                                let (k, a) = (dd.kind, dd.anchor);
                                self.ctx.state.open_dropdown =
                                    self.ctx.state.build_dropdown_for_kind(k, a);
                            }
                        }
                    }
                    Err(err) => {
                        self.ctx.state.elevenlabs_voices_loading = false;
                        self.ctx.state.elevenlabs_voices_status = err;
                    }
                }
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
            if let Some(clone_res) = ai.pending_voice_clone.take() {
                self.ctx.state.voice_clone_busy = false;
                match clone_res {
                    Ok(voice_opt) => {
                        let lbl = voice_opt.display_label();
                        let vid = voice_opt.voice_id.clone();
                        self.ctx
                            .state
                            .elevenlabs_voices
                            .retain(|v| v.voice_id != vid);
                        self.ctx.state.elevenlabs_voices.insert(0, voice_opt);
                        self.ctx.state.elevenlabs_voices_loaded = true;
                        self.ctx.state.set_cached_auto_cloned_voice_id(Some(&vid));
                        self.ctx.state.tts_voice = vid.clone();
                        self.ctx.state.transcript_insert_provider = "elevenlabs".into();
                        self.ctx.state.transcript_insert_voice = vid.clone();
                        self.ctx.state.inserted_clip_edit_provider = "elevenlabs".into();
                        self.ctx.state.inserted_clip_edit_voice = vid;
                        if let Err(err) = save_persisted_settings(
                            &self.ctx.state.settings_dir,
                            &self.ctx.state.to_persisted_settings(),
                        ) {
                            eprintln!("[win_shell] save cloned voice settings failed: {err:#}");
                        }
                        let msg = format!("Cloned ElevenLabs voice ready: {lbl}");
                        self.ctx.state.voice_clone_status = msg.clone();
                        self.ctx.state.transcript_insert_status = msg.clone();
                        self.ctx.state.settings_status_line = msg.clone();
                        self.ctx.state.status_banner = Some(msg);
                    }
                    Err(err) => {
                        let msg = format!("Voice clone failed: {err}");
                        self.ctx.state.voice_clone_status = msg.clone();
                        self.ctx.state.transcript_insert_error = Some(msg.clone());
                        self.ctx.state.settings_status_line = msg.clone();
                        self.ctx.state.status_banner = Some(msg);
                    }
                }
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
            if let Some(caps) = ai.pending_elevenlabs_caps.take() {
                self.ctx.state.elevenlabs_key_caps_loading = false;
                self.ctx.state.elevenlabs_key_caps = Some(caps);
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
            if !ai.running && self.ctx.state.tts_running {
                self.ctx.state.tts_running = false;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
        }

        // Drain pending AccessKit UIA Invoke/Click actions cleanly on main UI thread.
        for pending in self.ctx.uia.drain_actions() {
            if let Some(hit) =
                map_uia_action_to_hit(&mut self.ctx, self.editor_hwnd, &pending.automation_id)
            {
                handle_ui_hit(self.editor_hwnd, &mut self.ctx, hit);
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
        }
        for pending in self.ctx.hud_uia.drain_actions() {
            if let Some(act) = map_hud_uia_action(&self.ctx.hud, &pending.automation_id) {
                execute_hud_action(self.hud_hwnd, &mut self.ctx, act);
            }
        }
        for pending in self.ctx.cam_preview_uia.drain_actions() {
            match pending.automation_id.as_str() {
                "cameraPreview.hide" => {
                    execute_cam_preview_button(&mut self.ctx, CameraPreviewButton::Hide);
                }
                "cameraPreview.smaller" => {
                    execute_cam_preview_button(&mut self.ctx, CameraPreviewButton::Smaller);
                }
                "cameraPreview.larger" => {
                    execute_cam_preview_button(&mut self.ctx, CameraPreviewButton::Larger);
                }
                _ => {}
            }
        }

        // Poll background async native device enumeration (zero UI stall, zero `ffmpeg.exe`).
        if let Some((cams, mics)) = self
            .ctx
            .device_refresh_out
            .lock()
            .ok()
            .and_then(|mut g| g.take())
        {
            apply_enumerated_devices(&mut self.ctx.state, cams, mics);
            if self.ctx.state.dialog == ActiveDialog::Settings
                && self.ctx.state.settings_tab == SettingsTab::Avatars
            {
                let state = &mut self.ctx.state;
                if let Some(menu) = &state.open_dropdown {
                    if matches!(menu.kind, DropdownKind::RecMicDevice | DropdownKind::RecCamDevice) {
                        state.open_dropdown = state.build_dropdown_for_kind(menu.kind, menu.anchor);
                    }
                }
                self.ctx.layout_dirty = true;
                self.ctx.uia_deferred = true;
            }
            sync_hud_popover(&mut self.ctx);
            self.ctx.hud_needs_paint = true;
            self.ctx.needs_render = true;
        }

        // Poll background live display/window thumbnails + app icons.
        if let Some(thumbs) = self
            .ctx
            .thumb_refresh_out
            .lock()
            .ok()
            .and_then(|mut g| g.take())
        {
            self.ctx.gpu.update_source_thumbnails(&thumbs);
            self.ctx.hud_needs_paint = true;
            self.ctx.needs_render = true;
        }

        // Poll background async display/window source enumeration (`#231`).
        if let Some(sources) = self
            .ctx
            .source_refresh_out
            .lock()
            .ok()
            .and_then(|mut g| g.take())
        {
            let prev_id = self
                .ctx
                .state
                .rec_sources
                .get(self.ctx.state.rec_source_idx)
                .map(|s| s.id.clone());
            self.ctx.state.rec_sources = sources;
            if let Some(pid) = prev_id {
                if let Some(pos) = self.ctx.state.rec_sources.iter().position(|s| s.id == pid) {
                    self.ctx.state.rec_source_idx = pos;
                } else if self.ctx.state.rec_source_idx >= self.ctx.state.rec_sources.len() {
                    self.ctx.state.rec_source_idx = 0;
                }
            } else if self.ctx.state.rec_source_idx >= self.ctx.state.rec_sources.len() {
                self.ctx.state.rec_source_idx = 0;
            }
            if self.ctx.state.dialog == ActiveDialog::RecordSourcePicker
                || matches!(self.ctx.hud.open_popover, HudPopoverKind::SourcePicker { .. })
            {
                spawn_async_thumbnail_refresh(&self.ctx);
            }
            sync_hud_popover(&mut self.ctx);
            self.ctx.layout_dirty = true;
            self.ctx.hud_needs_paint = true;
            self.ctx.needs_render = true;
        }

        // Poll background non-blocking `finish_wgc_recording` completion.
        if let Some(completed) = self
            .ctx
            .pending_stop_out
            .lock()
            .ok()
            .and_then(|mut g| g.take())
        {
            complete_wgc_recording_stop(self.editor_hwnd, &mut self.ctx, completed);
        }

        // Advance playback clock smoothly when playing & update floating countdown, mic meter & live camera.
        let now = Instant::now();
        if let Some((target_mode, from_editor, deadline)) = self.ctx.rec_countdown_pending {
            if now >= deadline {
                self.ctx.rec_countdown_pending = None;
                self.ctx.state.rec_countdown_remaining = None;
                unsafe {
                    let _ = UnregisterHotKey(self.editor_hwnd, HOTKEY_CANCEL_COUNTDOWN_ID);
                    let _ = ShowWindow(self.ctx.countdown_hwnd, SW_HIDE);
                }
                self.ctx.needs_render = true;
                start_wgc_recording_now(self.editor_hwnd, &mut self.ctx, target_mode, from_editor);
            } else {
                let rem_secs_f = deadline.saturating_duration_since(now).as_secs_f32();
                let rem = rem_secs_f.ceil().clamp(1.0, 9.0) as u8;
                if self.ctx.state.rec_countdown_remaining != Some(rem) {
                    self.ctx.state.rec_countdown_remaining = Some(rem);
                    self.ctx.countdown_tick_started_at = now;
                    self.ctx.needs_render = true;
                }
                let pop = (self.ctx.countdown_tick_started_at.elapsed().as_secs_f32() / 0.18)
                    .clamp(0.0, 1.0);
                let cd_dpi = window_dpi(self.ctx.countdown_hwnd);
                if let Err(err) = self.ctx.gpu.render_countdown_to_presenter(
                    &self.ctx.countdown_presenter,
                    rem,
                    pop,
                    cd_dpi,
                ) {
                    eprintln!("[win_shell] render_countdown_to_presenter failed: {err:#}");
                }
            }
        }
        let hud_vis = unsafe { IsWindowVisible(self.hud_hwnd) }.as_bool();
        let hud_dev_open = hud_vis
            && matches!(self.ctx.hud.open_popover, HudPopoverKind::DeviceSettings);
        let editor_vis = unsafe { IsWindowVisible(self.editor_hwnd) }.as_bool();

        // Persistent event-driven WASAPI VU meter bound to the exact SELECTED microphone device
        // (Rec stage, HUD Device Settings, AND Edit-mode floating Voiceover bar when armed!).
        let vo_armed_in_edit = editor_vis
            && self.ctx.state.mode == EditorWorkspaceMode::Edit
            && self.ctx.state.voiceover_bar_open
            && !self.ctx.state.voiceover_recording;
        let want_mic_meter = self.ctx.capture.is_none()
            && !self.ctx.hud.saving
            && ((editor_vis
                && self.ctx.state.mode == EditorWorkspaceMode::Rec
                && self.ctx.state.rec_mic)
                || vo_armed_in_edit
                || (hud_dev_open && !self.ctx.state.rec_mic_devices.is_empty()));
        if want_mic_meter {
            let selected_ep = self
                .ctx
                .state
                .rec_mic_device_ids
                .get(self.ctx.state.rec_mic_device_idx)
                .cloned()
                .unwrap_or_default();
            self.ctx.mic_ctrl.set_desired(Some(&selected_ep));
            let sampled_lvl = self.ctx.mic_ctrl.level();
            if (sampled_lvl - self.ctx.state.rec_mic_level).abs() > 0.01 {
                self.ctx.state.rec_mic_level = sampled_lvl;
                self.ctx.hud.mic_level = sampled_lvl;
                if editor_vis
                    && (self.ctx.state.mode == EditorWorkspaceMode::Rec || vo_armed_in_edit)
                {
                    self.ctx.needs_render = true;
                }
                if hud_dev_open {
                    self.ctx.hud_needs_paint = true;
                }
            }
        } else {
            self.ctx.mic_ctrl.set_desired(None);
            if !self.ctx.state.voiceover_recording && self.ctx.state.rec_mic_level > 0.0 {
                self.ctx.state.rec_mic_level = 0.0;
                self.ctx.hud.mic_level = 0.0;
            }
        }

        // Single-owner 30–60 FPS live camera preview stream (zero UI-thread blocking):
        // - While idle: persistent serialized background MF actor `CameraPreviewController`
        // - While recording: zero-disk-I/O `WebcamShmSession` fed by `wgc-capture.exe`
        sync_floating_camera_preview(&mut self.ctx);
        sync_live_camera_stream(&mut self.ctx);
        let now_starting = self.ctx.cam_shm.is_none()
            && self.ctx.cam_ctrl.status() == CameraStreamStatus::Starting;
        if now_starting != self.ctx.state.rec_camera_starting {
            self.ctx.state.rec_camera_starting = now_starting;
            if editor_vis && self.ctx.state.mode == EditorWorkspaceMode::Rec {
                self.ctx.needs_render = true;
            }
        }
        let active_cam_frame = if let Some(ref shm) = self.ctx.cam_shm {
            if shm.current_seq() != self.ctx.last_cam_frame_seq {
                shm.latest_frame()
            } else {
                None
            }
        } else if self.ctx.last_desired_cam.is_some()
            && self.ctx.cam_ctrl.current_seq() != self.ctx.last_cam_frame_seq
        {
            self.ctx.cam_ctrl.latest_frame()
        } else {
            None
        };
        if let Some(frame) = active_cam_frame {
            self.ctx.last_cam_frame_seq = frame.seq;
            self.ctx.cam_preview.has_live_frame = true;
            if self
                .ctx
                .cam_preview
                .update_aspect_from_frame(frame.width, frame.height)
                && self.ctx.cam_preview.visible
            {
                reposition_floating_camera_preview(&mut self.ctx, true);
            }
            self.ctx.gpu.update_live_camera_frame(&frame);
            if self.ctx.cam_preview.visible {
                self.ctx.cam_preview_needs_paint = true;
            }
            if hud_dev_open {
                self.ctx.hud_needs_paint = true;
            }
            if editor_vis && self.ctx.state.mode == EditorWorkspaceMode::Rec && self.ctx.state.rec_camera {
                self.ctx.needs_render = true;
            }
            if editor_vis
                && self.ctx.state.dialog == ActiveDialog::Settings
                && self.ctx.state.settings_tab == SettingsTab::Avatars
                && self.ctx.state.avatar_capture_recording
            {
                let elapsed = self
                    .ctx
                    .avatar_rec_started
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                // Grab a sharp settled frame around 0.8–4.0s (or first available frame).
                if self.ctx.avatar_best_frame.is_none() || (0.8..=4.0).contains(&elapsed) {
                    self.ctx.avatar_best_frame = Some(frame);
                }
                self.ctx.needs_render = true;
            }
        }
        // MCP live sync hook: reload avatar profile + invalidate cached portrait bitmap
        // immediately whenever an MCP client mutates the avatar (e.g. `configureAvatar`).
        let open_avatar_studio = self.ctx.mcp_runtime.take_open_avatar_studio_request();
        let avatar_changed = self.ctx.mcp_runtime.take_avatar_profile_changed();
        if open_avatar_studio || avatar_changed {
            if let Some(old_p) = self.ctx.state.avatar_profile.portrait_path.as_deref() {
                self.ctx.gpu.invalidate_file_bitmap(old_p);
            }
            self.ctx.state.avatar_profile =
                crate::avatar_store::load_avatar_profile(&self.ctx.state.settings_dir);
            if let Some(new_p) = self.ctx.state.avatar_profile.portrait_path.as_deref() {
                self.ctx.gpu.invalidate_file_bitmap(new_p);
            }
            if open_avatar_studio {
                spawn_async_device_refresh(&self.ctx);
                self.ctx.state.avatar_capture_error = false;
                self.ctx.state.dialog = ActiveDialog::Settings;
                self.ctx.state.settings_tab = SettingsTab::Avatars;
                self.ctx.state.dialog_scroll_y = 0.0;
                self.ctx.state.open_dropdown = None;
                self.ctx.state.avatar_status_msg =
                    "Ready to record — click Record Avatar (15s) or import a photo & voice."
                        .into();
                unsafe {
                    let _ = ShowWindow(self.editor_hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(self.editor_hwnd);
                }
            }
            self.ctx.layout_dirty = true;
            self.ctx.needs_render = true;
            self.ctx.uia_deferred = true;
        }
        // MCP live project reload: whenever an MCP tool (`generateAvatarClip`, `addTrim`, etc.)
        // mutates the currently open project in `ProjectStore`, refresh the live editor immediately.
        if let Some(pid) = self.ctx.mcp_runtime.take_mutated_project_id() {
            if self.ctx.state.doc.project.id == pid {
                let store =
                    openscreen_core::store::ProjectStore::new(self.ctx.mcp_runtime.projects_dir());
                if let Ok(updated_doc) = store.get_project(&pid) {
                    self.ctx.state.doc = updated_doc.clone();
                    self.ctx.state.sync_cached_fields_from_doc();
                    self.ctx.state.scene_dirty = true;
                    self.ctx.state.status_banner = Some("Updated via MCP".into());
                    self.ctx.gpu.reset_compositor_session();
                    spawn_decode_audio_for_doc(&updated_doc, &self.ctx.audio);
                    sync_audio_settings_to_mixer(&self.ctx.state, &self.ctx.audio);
                    self.ctx.layout_dirty = true;
                    self.ctx.needs_render = true;
                    self.ctx.uia_deferred = true;
                }
            }
        }
        // Smooth native 530ms caret blink repaint while any unified text box is focused
        if self
            .ctx
            .state
            .focused_input
            .is_some_and(EditorPilotState::is_unified_text_target)
        {
            let phase = (self.ctx.state.text_blink_epoch.elapsed().as_millis() / 530).is_multiple_of(2);
            if phase != self.ctx.last_caret_blink_phase {
                self.ctx.last_caret_blink_phase = phase;
                self.ctx.needs_render = true;
            }
        }
        // Avatar guided 15s capture timer + safety auto-cancel if modal/tab closed.
        if self.ctx.state.avatar_capture_recording || self.ctx.avatar_rec.is_some() {
            let still_on_avatar_tab = self.ctx.state.dialog == ActiveDialog::Settings
                && self.ctx.state.settings_tab == SettingsTab::Avatars;
            if !still_on_avatar_tab || !self.ctx.state.avatar_capture_recording {
                cancel_avatar_guided_capture(&mut self.ctx);
            } else if let Some(started) = self.ctx.avatar_rec_started {
                let elapsed = started.elapsed().as_secs_f32();
                if (elapsed - self.ctx.state.avatar_capture_elapsed_sec).abs() >= 0.1 {
                    self.ctx.state.avatar_capture_elapsed_sec = elapsed;
                    self.ctx.layout_dirty = true;
                    self.ctx.needs_render = true;
                }
                if elapsed >= crate::avatar_store::AVATAR_CAPTURE_TARGET_SEC
                    || self.ctx.avatar_rec.as_ref().is_some_and(|rec| rec.capture_ended())
                {
                    finish_avatar_guided_capture(&mut self.ctx);
                }
            }
        }
        // Ensure hover controls on the floating camera preview dismiss reliably even when the
        // cursor leaves directly across an `HTCAPTION` (non-client drag) region.
        if self.ctx.cam_preview.visible && self.ctx.cam_preview.hovered {
            let mut pt = POINT::default();
            let mut rc = RECT::default();
            let still_inside = unsafe { GetCursorPos(&mut pt) }.is_ok()
                && unsafe { GetWindowRect(self.ctx.cam_preview_hwnd, &mut rc) }.is_ok()
                && pt.x >= rc.left
                && pt.x < rc.right
                && pt.y >= rc.top
                && pt.y < rc.bottom;
            if !still_inside {
                self.ctx.cam_preview.hovered = false;
                self.ctx.cam_preview.hover_btn = None;
                self.ctx.cam_preview_needs_paint = true;
            }
        }
        if self.ctx.cam_preview.visible && self.ctx.cam_preview_needs_paint {
            let cam_dpi = window_dpi(self.ctx.cam_preview_hwnd);
            if let Err(err) = self.ctx.gpu.render_floating_camera_to_presenter(
                &self.ctx.cam_preview_presenter,
                &self.ctx.cam_preview,
                cam_dpi,
            ) {
                eprintln!("[win_shell] render_floating_camera_to_presenter failed: {err:#}");
            }
            let _ = self.ctx.cam_preview_uia.sync_root(
                &self.ctx.cam_preview.build_uia_tree(),
                client_screen_origin(self.ctx.cam_preview_hwnd),
                cam_dpi / 96.0,
            );
            self.ctx.cam_preview_needs_paint = false;
        }
        let dt = now
            .saturating_duration_since(self.ctx.last_tick)
            .as_secs_f64()
            .clamp(0.0, 0.1);
        self.ctx.last_tick = now;

        // Grab primary & per-asset waveform peaks non-blockingly when newly decoded (`AUD-4`).
        if let Ok(guard) = self.ctx.audio.try_lock() {
            if self.ctx.state.waveform_peaks.is_empty() {
                if let Some(ref peaks) = guard.waveform_peaks {
                    self.ctx.state.waveform_peaks = peaks.clone();
                    self.ctx.needs_render = true;
                }
            }
            for (aid, peaks) in &guard.asset_waveform_peaks {
                let needs_update = match self.ctx.state.asset_waveform_peaks.get(aid) {
                    Some(existing) => existing.len() != peaks.len(),
                    None => true,
                };
                if needs_update {
                    self.ctx
                        .state
                        .asset_waveform_peaks
                        .insert(aid.clone(), peaks.clone());
                    self.ctx.needs_render = true;
                }
            }
        }

        // Live Mic Voiceover take timer, VU level & auto-stop at timeline end (`AUD-3`).
        if self.ctx.state.voiceover_recording {
            if let Some(ref rec) = self.ctx.voiceover_rec {
                self.ctx.state.rec_mic_level = rec.level();
            }
            if !self.ctx.state.voiceover_paused && dt > 0.0 {
                self.ctx.state.voiceover_elapsed_sec += dt;
            }
            self.ctx.needs_render = true;
            let raw_dur = raw_timeline_duration_sec(&self.ctx.state.doc);
            if !self.ctx.state.voiceover_paused
                && raw_dur > 0.25
                && !self.ctx.state.doc.timeline.clips.is_empty()
                && self.ctx.state.timeline_sec >= raw_dur - 0.02
                && self.ctx.state.voiceover_elapsed_sec >= 0.25
            {
                stop_and_commit_voiceover_take(&mut self.ctx);
            }
        }

        // Single authoritative 1.000× master playback clock:
        // - When WASAPI render thread is active, it alone advances `clock.timeline_sec` at exact
        //   hardware sample rate and publishes hardware-padding-compensated heard time atomically.
        //   The UI thread NEVER adds `dt` on top of WASAPI and NEVER calls `seek()` during playback!
        // - Only when WASAPI is unavailable (headless/no audio endpoint) do we advance via wall `dt`.
        if self.ctx.state.playing {
            if self.ctx.audio_clock.is_wasapi_active() {
                let (heard_sec, still_playing) = self.ctx.audio_clock.read_heard_state();
                self.ctx.state.timeline_sec = heard_sec;
                if !still_playing {
                    self.ctx.state.playing = false;
                    self.ctx.needs_render = true;
                    self.ctx.uia_deferred = true;
                }
            } else if dt > 0.0 {
                if let Ok(mut guard) = self.ctx.audio.lock() {
                    guard.clock.playing = true;
                    let _ = guard.clock.advance(dt, &self.ctx.state.doc);
                    self.ctx.state.timeline_sec = guard.clock.timeline_sec;
                    self.ctx.state.playing = guard.clock.playing;
                    if !self.ctx.state.playing {
                        self.ctx.needs_render = true;
                        self.ctx.uia_deferred = true;
                    }
                }
            }
        }

        // F5-1: Debounced atomic autosave (1.2s after last edit when project has a saved path).
        if self.ctx.state.dirty && self.ctx.state.project_path.is_some() && !self.ctx.state.export_is_busy() {
            match self.ctx.state.last_edit_instant {
                None => {
                    self.ctx.state.last_edit_instant = Some(now);
                }
                Some(since) if now.saturating_duration_since(since).as_millis() >= 1200 => {
                    if let Some(path) = self.ctx.state.project_path.clone() {
                        if let Ok(bytes) = serde_json::to_vec_pretty(&self.ctx.state.doc) {
                            if openscreen_core::store::write_file_atomic(&path, &bytes).is_ok() {
                                self.ctx.state.dirty = false;
                                self.ctx.state.last_edit_instant = None;
                                self.ctx.needs_render = true;
                            }
                        }
                    }
                }
                _ => {}
            }
        } else if !self.ctx.state.dirty {
            self.ctx.state.last_edit_instant = None;
        }

        // Non-blocking 1-time off-UI-thread sidebar webcam preview & ONNX cutout (`#196`, `#200`).
        if let Ok(mut slot) = self.ctx.cam_sidebar_out.try_lock() {
            if let Some(assets) = slot.take() {
                self.ctx.gpu.set_webcam_sidebar_bitmaps(&assets);
                self.ctx.needs_render = true;
            }
        }
        let active_cam_src = self
            .ctx
            .state
            .active_camera_asset_index()
            .and_then(|idx| self.ctx.state.doc.assets.get(idx))
            .and_then(|a| {
                a.camera_track
                    .as_ref()
                    .filter(|c| c.visible && !c.source_path.trim().is_empty())
                    .map(|c| {
                        let sample_sec = a.duration_sec.map_or(1.0, |d| (d * 0.5).clamp(0.0, 1.0));
                        (c.source_path.clone(), sample_sec)
                    })
            })
            .or_else(|| {
                self.ctx.state.doc.assets.iter().find_map(|a| {
                    a.camera_track
                        .as_ref()
                        .filter(|c| c.visible && !c.source_path.trim().is_empty())
                        .map(|c| {
                            let sample_sec =
                                a.duration_sec.map_or(1.0, |d| (d * 0.5).clamp(0.0, 1.0));
                            (c.source_path.clone(), sample_sec)
                        })
                })
            });
        match active_cam_src {
            Some((cam_path, sample_sec)) => {
                if self.ctx.cam_sidebar_path.as_deref() != Some(cam_path.as_str())
                    && !self.ctx.cam_sidebar_running.swap(true, Ordering::AcqRel)
                {
                    self.ctx.cam_sidebar_path = Some(cam_path.clone());
                    let running = Arc::clone(&self.ctx.cam_sidebar_running);
                    let out = Arc::clone(&self.ctx.cam_sidebar_out);
                    std::thread::Builder::new()
                        .name("openscreen-cam-sidebar".into())
                        .spawn(move || {
                            let built =
                                crate::bitmap_cache::build_webcam_sidebar_assets(&cam_path, sample_sec);
                            if let Some(assets) = built {
                                if let Ok(mut g) = out.lock() {
                                    *g = Some(assets);
                                }
                            }
                            running.store(false, Ordering::Release);
                        })
                        .ok();
                }
            }
            None => {
                if self.ctx.cam_sidebar_path.take().is_some() {
                    self.ctx.gpu.clear_webcam_sidebar_bitmaps();
                }
            }
        }

        // Smooth 60fps animation tick for the engaging AI Avatar progress card (spinner, shimmer, timer).
        if self.ctx.state.layout_avatar_busy && self.ctx.state.facet == InspectorFacet::Layout {
            self.ctx.needs_render = true;
        }

        // F6-3: Preview playback inside Edit Clip modal (loops cleanly inside [source_start..source_end]).
        if self.ctx.state.dialog == ActiveDialog::EditClip && self.ctx.state.edit_clip_playing && dt > 0.0 {
            let step = dt.min(0.05);
            let lo = self.ctx.state.edit_clip_source_start_sec.max(0.0);
            let hi = self.ctx.state.edit_clip_source_end_sec.max(lo + 0.1);
            let next = self.ctx.state.edit_clip_playhead_sec + step;
            self.ctx.state.edit_clip_playhead_sec = if next >= hi { lo } else { next.clamp(lo, hi) };
            self.ctx.needs_render = true;
        }
        // Round 26: Preview playback inside per-clip Avatar Script Timeline modal.
        if self.ctx.state.dialog == ActiveDialog::AvatarScriptStudio
            && self.ctx.state.avatar_studio_playing
            && dt > 0.0
        {
            let step = dt.min(0.05);
            let max_cue_end = self
                .ctx
                .state
                .avatar_studio_cues
                .iter()
                .map(|c| c.estimated_end_sec())
                .fold(0.0_f64, f64::max);
            let hi = self
                .ctx
                .state
                .avatar_studio_clip_dur_sec
                .max(max_cue_end + 0.5)
                .max(1.0);
            let next = self.ctx.state.avatar_studio_playhead_sec + step;
            self.ctx.state.avatar_studio_playhead_sec =
                if next >= hi { 0.0 } else { next.clamp(0.0, hi) };
            self.ctx.needs_render = true;
        }

        // Poll armed global Editor hover tooltip (`400 ms` delay, zero spin-loop)
        if self.ctx.state.poll_hover_tooltip(Instant::now()) {
            self.ctx.needs_render = true;
        }

        if !self.ctx.state.playing
            && self.ctx.state.mode == EditorWorkspaceMode::Edit
            && self.ctx.state.wallpaper_motion != WallpaperMotionKind::None
            && self.ctx.state.dialog == ActiveDialog::None
        {
            self.ctx.state.wallpaper_anim_sec += dt;
            self.ctx.needs_render = true;
        }
        let dpi = window_dpi(self.editor_hwnd);
        if hud_vis {
            let mut unexpected_err: Option<String> = None;
            if let Some(cap) = &mut self.ctx.capture {
                if let Some(err_msg) = cap.process.has_exited_unexpectedly() {
                    unexpected_err = Some(err_msg);
                } else {
                    self.ctx.hud.elapsed_sec = cap.process.active_elapsed_sec();
                    if self.ctx.hud_last_timer_paint.elapsed().as_millis() >= 250 {
                        self.ctx.hud_needs_paint = true;
                        self.ctx.hud_last_timer_paint = Instant::now();
                    }
                }
            }
            if let Some(err_msg) = unexpected_err {
                if let Some(cap) = self.ctx.capture.take() {
                    if let Some(cs) = cap.cursor_sampler {
                        cs.cancel();
                    }
                }
                self.ctx.hud.recording = false;
                self.ctx.hud.saving = false;
                self.ctx.hud.paused = false;
                self.ctx.hud.elapsed_sec = 0.0;
                self.ctx.hud.status_notice = Some(err_msg);
                self.ctx.hud.recompute_layout();
                update_tray_icon(self.editor_hwnd, self.ctx.tray_icon_idle, "OpenScreen");
                self.ctx.hud_needs_paint = true;
            }
            if self.ctx.hud_needs_paint {
                paint_hud_window(
                    self.hud_hwnd,
                    &self.ctx.gpu,
                    &self.ctx.hud_presenter,
                    &self.ctx.hud,
                    self.ctx.state.rec_camera_preview_png.as_deref(),
                );
                let hud_scale = window_dpi(self.hud_hwnd) / 96.0;
                let _ = self.ctx.hud_uia.sync_root(
                    &build_hud_uia_tree(&self.ctx.hud),
                    client_screen_origin(self.hud_hwnd),
                    hud_scale,
                );
                self.ctx.hud_needs_paint = false;
            }
        }
        let has_new_video_frame = self.ctx.gpu.has_unrendered_video_frame();
        if unsafe { IsWindowVisible(self.editor_hwnd) }.as_bool()
            && (self.ctx.needs_render
                || self.ctx.state.playing
                || self.ctx.state.scene_dirty
                || has_new_video_frame)
        {
            if self.ctx.state.scene_dirty {
                self.ctx.layout_dirty = true;
            }
            // Align smoothly to DXGI's low-latency presentation slot (max 1 frame queued,
            // zero `Sleep(16)`!), then render coalesced UI + async video SRV in `< 1.5 ms`.
            let flh = self.ctx.presenter.frame_latency_handle;
            if !flh.is_invalid() && !flh.0.is_null() {
                unsafe {
                    let _ = WaitForSingleObject(flh, 16);
                }
            }
            let frame_t0 = Instant::now();
            // Auto-scroll active Transcript cue word into view with 56px margin while playing (`#230` Fix 3.10).
            if self.ctx.state.playing
                && self.ctx.state.mode == EditorWorkspaceMode::Edit
                && self.ctx.state.facet == InspectorFacet::Transcript
                && self.ctx.state.transcript_subtab == crate::ui_model::TranscriptSubtab::Transcript
                && self.ctx.state.active_drag.is_none()
                && self
                    .ctx
                    .last_user_inspector_scroll
                    .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(2500))
            {
                let cur_layout = ensure_cached_layout(&mut self.ctx, self.editor_hwnd).clone();
                if let Some((wid, wr)) = cur_layout.inspector_controls.iter().find_map(|c| {
                    if matches!(
                        c.visual,
                        crate::ui_model::ControlVisual::ProseWord {
                            active_playhead: true,
                            ..
                        }
                    ) {
                        if let InspectorControlAction::SelectTranscriptWord(ref wid, _) = c.action {
                            return Some((wid.clone(), c.rect));
                        }
                    }
                    None
                }) {
                    if self.ctx.last_auto_scrolled_word_id.as_deref() != Some(wid.as_str()) {
                        self.ctx.last_auto_scrolled_word_id = Some(wid);
                        let body = cur_layout.inspector_body_rect;
                        let margin = 56.0_f32.min(body.height * 0.35);
                        let max_scroll =
                            (cur_layout.inspector_content_height - body.height).max(0.0);
                        let mut delta = 0.0_f32;
                        if wr.y < body.y + margin {
                            delta = wr.y - (body.y + margin);
                        } else if wr.y + wr.height > body.y + body.height - margin {
                            delta = (wr.y + wr.height) - (body.y + body.height - margin);
                        }
                        if delta.abs() > 1.0 {
                            self.ctx.state.inspector_scroll_y =
                                (self.ctx.state.inspector_scroll_y + delta).clamp(0.0, max_scroll);
                            self.ctx.layout_dirty = true;
                        }
                    }
                }
            }
            let layout = ensure_cached_layout(&mut self.ctx, self.editor_hwnd).clone();
            if let Err(err) = self.ctx.gpu.render_to_presenter_with_layout(
                &self.ctx.presenter,
                &self.ctx.state,
                &layout,
                dpi,
            ) {
                eprintln!("[win_shell] render_to_presenter_with_layout error (recovered): {err:#}");
            }
            let frame_ms = frame_t0.elapsed().as_secs_f64() * 1000.0;
            let scrubbing = matches!(self.ctx.state.active_drag, Some(ActiveDrag::TimelineScrub));
            let m2p = self
                .ctx
                .last_scrub_mouse_instant
                .take()
                .map(|t| t.elapsed().as_secs_f64() * 1000.0);
            self.ctx.telemetry.record_ui_frame(
                frame_ms,
                self.ctx.state.playing,
                scrubbing,
                self.ctx.state.timeline_sec,
                m2p,
            );
            self.ctx.state.scene_dirty = false;
            self.ctx.needs_render = false;
            let force_uia = self.ctx.uia_deferred && self.ctx.state.active_drag.is_none();
            maybe_sync_editor_uia(&mut self.ctx, self.editor_hwnd, &layout, dpi, force_uia);
        } else if self.ctx.uia_deferred
            && self.ctx.state.active_drag.is_none()
            && unsafe { IsWindowVisible(self.editor_hwnd) }.as_bool()
        {
            let layout = ensure_cached_layout(&mut self.ctx, self.editor_hwnd).clone();
            maybe_sync_editor_uia(&mut self.ctx, self.editor_hwnd, &layout, dpi, true);
        }
        Ok(true)
    }

    pub fn run_event_loop(&mut self) -> Result<()> {
        while self.pump_once()? {
            let editor_vis = unsafe { IsWindowVisible(self.editor_hwnd) }.as_bool();
            let hud_vis = unsafe { IsWindowVisible(self.hud_hwnd) }.as_bool();
            let active_editor = editor_vis
                && (self.ctx.needs_render
                    || self.ctx.state.playing
                    || self.ctx.state.active_drag.is_some()
                    || self.ctx.state.scene_dirty
                    || self.ctx.gpu.has_unrendered_video_frame()
                    || (self.ctx.state.mode == EditorWorkspaceMode::Edit
                        && self.ctx.state.wallpaper_motion != WallpaperMotionKind::None
                        && self.ctx.state.dialog == ActiveDialog::None));

            let mut handles: [HANDLE; 2] = [HANDLE::default(); 2];
            let mut n_handles: usize = 0;
            let mut video_idx: Option<usize> = None;
            if let Some(vev) = self.ctx.gpu.video_ready_event() {
                video_idx = Some(n_handles);
                handles[n_handles] = vev;
                n_handles += 1;
            }
            if let Some(ref shm) = self.ctx.cam_shm {
                handles[n_handles] = shm.ready_event_handle();
                n_handles += 1;
            } else if self.ctx.last_desired_cam.is_some() {
                handles[n_handles] = self.ctx.cam_ctrl.ready_event_handle();
                n_handles += 1;
            }

            if active_editor {
                // Non-blocking check for any newly published video worker texture; VSync cadence
                // is governed cleanly by `WaitForSingleObject(frame_latency_handle, 16)` + `Present(1, 0)`.
                if let Some(vi) = video_idx {
                    let wr = unsafe { WaitForSingleObject(handles[vi], 0) };
                    if wr == WAIT_OBJECT_0 {
                        self.ctx.needs_render = true;
                    }
                }
            } else {
                // Idle or HUD-only: event-driven 0% CPU wait waking immediately on Win32 input,
                // background video worker completion, OR live 30–60 FPS camera frame arrival!
                let mut timeout_ms = if self.ctx.rec_countdown_pending.is_some()
                    || hud_vis
                    || self.ctx.capture.is_some()
                    || self.ctx.hud.saving
                {
                    16
                } else {
                    50
                };
                if let Some(tip_ms) = self.ctx.state.tooltip_remaining_delay_ms(Instant::now()) {
                    timeout_ms = timeout_ms.min(tip_ms.clamp(16, 400));
                }
                let wait_res = unsafe {
                    MsgWaitForMultipleObjectsEx(
                        if n_handles > 0 { Some(&handles[..n_handles]) } else { None },
                        timeout_ms,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    )
                };
                if let Some(vi) = video_idx {
                    if wait_res.0 == WAIT_OBJECT_0.0 + (vi as u32) {
                        self.ctx.needs_render = true;
                    }
                }
            }
        }
        Ok(())
    }
}

impl Drop for Win32PilotSession {
    fn drop(&mut self) {
        self.ctx.telemetry.flush_now();
        self.ctx.cam_ctrl.set_desired(None);
        self.ctx.mic_ctrl.set_desired(None);
        let _ = self.ctx.cam_shm.take();
        if let Some(cap) = self.ctx.capture.take() {
            if let Some(cs) = cap.cursor_sampler {
                cs.cancel();
            }
            cap.process.cancel();
        }
        save_notes_window_text(&self.ctx);
        if let Some(nh) = self.ctx.notes_hwnd.take() {
            unsafe {
                let _ = DestroyWindow(nh);
            }
        }
        let _ = self.ctx.voiceover_rec.take();
        self.ctx.mcp_runtime.stop();
        if let Some(mut child) = self.ctx.whisper_child.take() {
            let _ = child.kill();
        }
        unsafe {
            let _ = UnregisterHotKey(self.editor_hwnd, HOTKEY_TOGGLE_ID);
            let _ = UnregisterHotKey(self.editor_hwnd, HOTKEY_CANCEL_COUNTDOWN_ID);
            let _ = DestroyWindow(self.ctx.cam_preview_hwnd);
            let _ = DestroyWindow(self.ctx.countdown_hwnd);
            remove_tray_icon(self.editor_hwnd);
            if !self.ctx.tray_icon_idle.0.is_null() {
                let _ = DestroyIcon(self.ctx.tray_icon_idle);
            }
            if !self.ctx.tray_icon_rec.0.is_null() {
                let _ = DestroyIcon(self.ctx.tray_icon_rec);
            }
            if !self.ctx.app_icon_small.0.is_null()
                && self.ctx.app_icon_small.0 != self.ctx.app_icon_big.0
            {
                let _ = DestroyIcon(self.ctx.app_icon_small);
            }
            if !self.ctx.app_icon_big.0.is_null() {
                let _ = DestroyIcon(self.ctx.app_icon_big);
            }
        }
    }
}

fn ensure_cached_layout(
    ctx: &mut EditorWindowCtx,
    hwnd: HWND,
) -> &crate::ui_model::EditorLayout {
    let dpi = window_dpi(hwnd);
    let dpi_tenths = (dpi * 10.0).round() as i32;
    let w = ctx.presenter.width;
    let h = ctx.presenter.height;
    let need_recompute = ctx.layout_dirty
        || ctx
            .cached_layout
            .as_ref()
            .is_none_or(|(cw, ch, cd, _)| *cw != w || *ch != h || *cd != dpi_tenths);
    if need_recompute {
        let scale = (dpi / 96.0).max(1.0);
        let lay = compute_editor_layout(&ctx.state, w as f32 / scale, h as f32 / scale);
        ctx.cached_layout = Some((w, h, dpi_tenths, lay));
        ctx.layout_dirty = false;
    } else if let Some((_, _, _, ref mut lay)) = ctx.cached_layout {
        // Keep time-dependent layout fields live in O(1) without rebuilding the full layout!
        lay.playhead_x = compute_playhead_x(&ctx.state, lay.scrub_track, lay.rtl);
        if !ctx.state.doc.annotations.is_empty() {
            lay.overlays = openscreen_core::surface::project_overlays_at_time(
                &ctx.state.doc,
                ctx.state.timeline_sec,
                lay.viewport,
            );
        }
    }
    &ctx.cached_layout.as_ref().expect("cached layout").3
}

fn current_layout(ctx: &mut EditorWindowCtx, hwnd: HWND) -> crate::ui_model::EditorLayout {
    ensure_cached_layout(ctx, hwnd).clone()
}

fn maybe_sync_editor_uia(
    ctx: &mut EditorWindowCtx,
    hwnd: HWND,
    layout: &crate::ui_model::EditorLayout,
    dpi: f32,
    force: bool,
) {
    if !force && ctx.state.active_drag.is_some() {
        ctx.uia_deferred = true;
        return;
    }
    if !force && ctx.state.playing && ctx.last_uia_sync.elapsed().as_millis() < 250 {
        ctx.uia_deferred = true;
        return;
    }
    let synced = ctx
        .uia
        .sync_tree(&ctx.state, layout, client_screen_origin(hwnd), dpi / 96.0);
    if synced {
        ctx.telemetry
            .record_uia_sync(matches!(ctx.state.active_drag, Some(ActiveDrag::TimelineScrub)));
    }
    ctx.last_uia_sync = Instant::now();
    ctx.uia_deferred = false;
}

fn toggle_play_pause(ctx: &mut EditorWindowCtx) {
    if !ctx.state.playing {
        let start_kept = first_kept_raw_start_sec(&ctx.state.doc);
        let end_kept = last_kept_raw_end_sec(&ctx.state.doc).max(0.1);
        let target_start = if ctx.state.timeline_sec >= end_kept - 0.02 {
            Some(start_kept)
        } else {
            match next_kept_raw_start_for_doc(&ctx.state.doc, ctx.state.timeline_sec) {
                Some(next) if (next - ctx.state.timeline_sec).abs() > 1e-4 => Some(next),
                None => Some(start_kept),
                _ => None,
            }
        };
        if let Some(seek_to) = target_start {
            ctx.state.timeline_sec = seek_to;
            ctx.audio_clock.request_seek(seek_to);
            if !ctx.audio_clock.is_wasapi_active() {
                if let Ok(mut g) = ctx.audio.lock() {
                    g.clock.seek(seek_to, &ctx.state.doc);
                }
            }
        }
    }
    ctx.state.playing = !ctx.state.playing;
    ctx.audio_clock
        .set_playing(ctx.state.playing, ctx.state.timeline_sec);
    if !ctx.audio_clock.is_wasapi_active() {
        if let Ok(mut g) = ctx.audio.lock() {
            g.clock.playing = ctx.state.playing;
        }
    }
    ctx.layout_dirty = true;
    ctx.needs_render = true;
}

fn seek_timeline_lock_free(ctx: &mut EditorWindowCtx, sec: f64) {
    ctx.state.timeline_sec = sec;
    ctx.audio_clock.request_seek(sec);
    if !ctx.audio_clock.is_wasapi_active() {
        if let Ok(mut g) = ctx.audio.try_lock() {
            g.clock.seek(sec, &ctx.state.doc);
        }
    }
}

/// Unified drag completion used by `WM_LBUTTONUP`, `WM_CAPTURECHANGED`, `WM_CANCELMODE`,
/// and the `WM_MOUSEMOVE` (`MK_LBUTTON == 0`) safety guard so `active_drag` can NEVER
/// remain stuck and deferred post-scrub UIA (`timeline.scrub`) always syncs immediately.
fn finish_active_drag(ctx: &mut EditorWindowCtx, hwnd: HWND, release_capture: bool) {
    if let Some(drag) = ctx.state.active_drag.take() {
        if let ActiveDrag::MediaCardDrag {
            asset_id,
            cur_x,
            cur_y,
            ..
        } = drag
        {
            let layout = current_layout(ctx, hwnd);
            if layout.timeline_dock.contains(cur_x, cur_y) {
                if let Some(asset) =
                    ctx.state.doc.assets.iter().find(|a| a.id == asset_id).cloned()
                {
                    let prev = ctx.state.doc.clone();
                    let dur = asset.duration_sec.unwrap_or(6.0).max(0.5);
                    let start_sec = raw_timeline_duration_sec(&ctx.state.doc);
                    let new_id = next_unique_id("clip");
                    ctx.state.doc.timeline.clips.push(AxcutClip {
                        id: new_id,
                        asset_id: asset.id,
                        source_start_sec: 0.0,
                        source_end_sec: Some(dur),
                        timeline_start_sec: start_sec,
                        timeline_end_sec: start_sec + dur,
                        word_refs: Vec::new(),
                        origin: RegionOrigin::User,
                        reason: asset.label,
                        crop_region: None,
                        rotation: None,
                        inserted_speech: None,
                    });
                    ctx.state.history.push_snapshot("Add clip to timeline", prev);
                    ctx.state.dirty = true;
                    ctx.state.scene_dirty = true;
                    spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                }
            }
        } else if let ActiveDrag::ClipReorder {
            clip_id,
            orig_index,
            target_index,
            ..
        } = drag
        {
            let clip_count = ctx.state.doc.timeline.clips.len();
            if clip_count > 1 && target_index != orig_index && target_index != orig_index + 1 {
                let to_index = if target_index > orig_index {
                    (target_index - 1).min(clip_count - 1)
                } else {
                    target_index.min(clip_count - 1)
                };
                if to_index != orig_index {
                    if let Err(err) = ctx.state.apply_command(DocumentCommand::ReorderClip {
                        clip_id,
                        to_index,
                    }) {
                        eprintln!("[win_shell] ReorderClip failed: {err:#}");
                    } else {
                        ctx.gpu.reset_compositor_session();
                        spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                        sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                    }
                }
            }
        } else if let ActiveDrag::LayoutBoundary { orig_doc, .. } = drag {
            let orig = *orig_doc;
            if ctx.state.doc != orig {
                ctx.state.history.push_snapshot("Move layout boundary", orig);
                ctx.state.dirty = true;
                ctx.state.scene_dirty = true;
            }
        } else if let ActiveDrag::TranscriptProseSelect {
            anchor_word_id,
            anchor_word_sec,
            dragged,
            ..
        } = drag
        {
            // Deferred single-click seek: ONLY seek playhead on a collapsed click (`!dragged`)!
            if !dragged {
                seek_timeline_lock_free(ctx, anchor_word_sec);
                let lane = ctx.state.caption_settings.caption_lane.clone();
                let words = crate::transcript_ops::build_transcript_words(&ctx.state.doc, &lane);
                if let Some(w) = words.iter().find(|item| item.word_id == anchor_word_id) {
                    ctx.state.transcript_word_edit_draft = w.text.clone();
                }
            }
        } else if let ActiveDrag::InlineTextSelect { .. } = drag {
            if ctx.state.inline_sel_range().is_none() {
                ctx.state.inline_sel_anchor_char = None;
            }
        } else if let ActiveDrag::TextInputSelect(_) = drag {
            if ctx.state.text_sel_range().is_none() {
                ctx.state.text_sel_anchor_char = None;
            }
        } else if let Some((label, orig_doc)) = ctx.drag_undo_snapshot.take() {
            if ctx.state.doc != orig_doc {
                ctx.state.history.push_snapshot(label, orig_doc);
                if let Ok(mut g) = ctx.audio.lock() {
                    g.doc = ctx.state.doc.clone();
                }
            }
        }
        if release_capture {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        ctx.layout_dirty = true;
        ctx.uia_deferred = true;
        ctx.needs_render = true;
        // Immediately sync AccessKit UIA now that `active_drag` is `None` (0 syncs during scrub,
        // 1 exact sync right on drag release so post-scrub UIA queries see the final timestamp!).
        let dpi = window_dpi(hwnd);
        let layout = ensure_cached_layout(ctx, hwnd).clone();
        maybe_sync_editor_uia(ctx, hwnd, &layout, dpi, true);
    }
}

unsafe extern "system" fn editor_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut EditorWindowCtx;

    if !ptr.is_null() {
        let ctx = unsafe { &mut *ptr };
        if msg != 0 && msg == ctx.restore_instance_msg && wparam.0 == ctx.settings_dir_hash {
            unsafe {
                if IsWindowVisible(hwnd).as_bool() {
                    let _ = ShowWindow(
                        hwnd,
                        if IsIconic(hwnd).as_bool() {
                            SW_RESTORE
                        } else {
                            SW_SHOW
                        },
                    );
                    let _ = SetForegroundWindow(hwnd);
                } else {
                    ctx.hud.visible = true;
                    ctx.hud.recompute_layout();
                    let _ = ShowWindow(ctx.hud_hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(ctx.hud_hwnd);
                    ctx.hud_needs_paint = true;
                }
            }
            return LRESULT(0);
        }
        match msg {
            WM_NCCALCSIZE if wparam.0 != 0 && lparam.0 != 0 => {
                if unsafe { IsZoomed(hwnd) }.as_bool() {
                    let params = unsafe { &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS) };
                    let pad = unsafe {
                        GetSystemMetrics(SM_CXSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER)
                    };
                    params.rgrc[0].left += pad;
                    params.rgrc[0].top += pad;
                    params.rgrc[0].right -= pad;
                    params.rgrc[0].bottom -= pad;
                }
                return LRESULT(0);
            }
            WM_NCHITTEST => {
                let sx = (lparam.0 & 0xFFFF) as i16 as i32;
                let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                if !unsafe { IsZoomed(hwnd) }.as_bool() {
                    let mut wr = RECT::default();
                    if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
                        let border = ((6.0 * window_dpi(hwnd) / 96.0).round() as i32).max(5);
                        let left = sx >= wr.left && sx < wr.left + border;
                        let right = sx <= wr.right && sx >= wr.right - border;
                        let top = sy >= wr.top && sy < wr.top + border;
                        let bottom = sy <= wr.bottom && sy >= wr.bottom - border;
                        let edge = match (left, top, right, bottom) {
                            (true, true, _, _) => Some(HTTOPLEFT),
                            (_, true, true, _) => Some(HTTOPRIGHT),
                            (true, _, _, true) => Some(HTBOTTOMLEFT),
                            (_, _, true, true) => Some(HTBOTTOMRIGHT),
                            (true, _, _, _) => Some(HTLEFT),
                            (_, true, _, _) => Some(HTTOP),
                            (_, _, true, _) => Some(HTRIGHT),
                            (_, _, _, true) => Some(HTBOTTOM),
                            _ => None,
                        };
                        if let Some(hit_edge) = edge {
                            return LRESULT(hit_edge as isize);
                        }
                    }
                }
                let mut pt = POINT { x: sx, y: sy };
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut pt);
                }
                let scale = window_dpi(hwnd) / 96.0;
                let (lx, ly) = (pt.x as f32 / scale, pt.y as f32 / scale);
                let _ = ensure_cached_layout(ctx, hwnd);
                let layout = &ctx.cached_layout.as_ref().expect("layout").3;
                let tokens = ctx.state.tokens();
                let blocked_by_overlay = layout.dialog_panel.is_some_and(|r| r.contains(lx, ly))
                    || layout.app_menu_panel.is_some_and(|r| r.contains(lx, ly))
                    || layout.presets_menu_panel.is_some_and(|r| r.contains(lx, ly));
                let on_topbar_control = layout.chat_toggle_btn.contains(lx, ly)
                    || layout.brand_menu_btn.contains(lx, ly)
                    || layout.project_badge_rect.contains(lx, ly)
                    || layout.mode_switch_bg.contains(lx, ly)
                    || layout.undo_btn.contains(lx, ly)
                    || layout.redo_btn.contains(lx, ly)
                    || layout.presets_btn.contains(lx, ly)
                    || layout.export_btn.contains(lx, ly)
                    || layout.win_min_btn.contains(lx, ly)
                    || layout.win_max_btn.contains(lx, ly)
                    || layout.win_close_btn.contains(lx, ly);
                if ly >= 0.0
                    && ly < tokens.topbar_h
                    && !blocked_by_overlay
                    && !on_topbar_control
                    && hit_test_editor_ui(&ctx.state, layout, lx, ly).is_none()
                {
                    return LRESULT(HTCAPTION as isize);
                }
                return LRESULT(HTCLIENT as isize);
            }
            WM_GETOBJECT => {
                let layout = current_layout(ctx, hwnd);
                let scale = window_dpi(hwnd) / 96.0;
                if let Some(res) = ctx.uia.handle_wm_getobject(
                    wparam,
                    lparam,
                    &ctx.state,
                    &layout,
                    client_screen_origin(hwnd),
                    scale,
                ) {
                    if ctx.state.active_drag.is_none() {
                        ctx.uia_deferred = false;
                    }
                    return res;
                }
            }
            WM_CLOSE => {
                // CHK-1: Never silently drop unsaved changes or an active export on window close!
                guard_or_run_destructive_action(hwnd, ctx, PendingUnsavedAction::Close);
                return LRESULT(0);
            }
            WM_DROPFILES => {
                // F5-2: Native Win32 drag-and-drop for `.openscreen`, video, image, and audio files.
                let hdrop = HDROP(wparam.0 as *mut c_void);
                let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
                let mut dropped = Vec::with_capacity(count as usize);
                for i in 0..count {
                    let len = unsafe { DragQueryFileW(hdrop, i, None) };
                    if len > 0 {
                        let mut buf = vec![0u16; (len + 1) as usize];
                        let copied = unsafe { DragQueryFileW(hdrop, i, Some(&mut buf)) };
                        if copied > 0 {
                            dropped.push(PathBuf::from(String::from_utf16_lossy(&buf[..copied as usize])));
                        }
                    }
                }
                unsafe {
                    DragFinish(hdrop);
                }
                for path in dropped {
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if ext == "openscreen" {
                        guard_or_run_destructive_action(
                            hwnd,
                            ctx,
                            PendingUnsavedAction::Open(Some(path)),
                        );
                        break;
                    } else if matches!(
                        ext.as_str(),
                        "mp4"
                            | "mov"
                            | "webm"
                            | "mkv"
                            | "avi"
                            | "wav"
                            | "mp3"
                            | "m4a"
                            | "flac"
                            | "ogg"
                            | "aac"
                            | "png"
                            | "jpg"
                            | "jpeg"
                            | "webp"
                    ) {
                        import_media_file_path(ctx, path);
                    }
                }
                ctx.layout_dirty = true;
                ctx.needs_render = true;
                return LRESULT(0);
            }
            WM_MOVE => {
                persist_editor_window_bounds(hwnd, &ctx.state.settings_dir);
                let layout = current_layout(ctx, hwnd);
                let scale = window_dpi(hwnd) / 96.0;
                ctx.uia
                    .sync_tree(&ctx.state, &layout, client_screen_origin(hwnd), scale);
                return LRESULT(0);
            }
            WM_EXITSIZEMOVE => {
                persist_editor_window_bounds(hwnd, &ctx.state.settings_dir);
                return LRESULT(0);
            }
            WM_SIZE | WM_DPICHANGED => {
                ctx.state.window_maximized = unsafe { IsZoomed(hwnd) }.as_bool();
                persist_editor_window_bounds(hwnd, &ctx.state.settings_dir);
                let mut rc = RECT::default();
                unsafe {
                    let _ = GetClientRect(hwnd, &mut rc);
                }
                let w = (rc.right - rc.left).max(2) as u32;
                let h = (rc.bottom - rc.top).max(2) as u32;
                if w != ctx.presenter.width || h != ctx.presenter.height {
                    if let Err(err) = ctx.presenter.resize(&ctx.gpu, w, h) {
                        eprintln!("[win_shell] presenter resize failed: {err:#}");
                    }
                }
                ctx.layout_dirty = true;
                ctx.needs_render = true;
                let dpi = window_dpi(hwnd);
                let layout = ensure_cached_layout(ctx, hwnd).clone();
                match ctx
                    .gpu
                    .render_to_presenter_with_layout(&ctx.presenter, &ctx.state, &layout, dpi)
                {
                    Ok(()) => {
                        ctx.state.scene_dirty = false;
                        ctx.needs_render = false;
                        maybe_sync_editor_uia(ctx, hwnd, &layout, dpi, true);
                    }
                    Err(err) => {
                        eprintln!("[win_shell] render_to_presenter (WM_SIZE) failed: {err:#}");
                    }
                }
                return LRESULT(0);
            }
            WM_HOTKEY if wparam.0 as i32 == HOTKEY_TOGGLE_ID => {
                show_main_window(ctx);
                return LRESULT(0);
            }
            WM_HOTKEY if wparam.0 as i32 == HOTKEY_CANCEL_COUNTDOWN_ID => {
                cancel_countdown(ctx);
                return LRESULT(0);
            }
            WM_APP_CAPTURE_STOPPED
            | WM_APP_DEVICES_READY
            | WM_APP_THUMBS_READY
            | WM_APP_SOURCES_READY => {
                ctx.hud_needs_paint = true;
                ctx.needs_render = true;
                return LRESULT(0);
            }
            WM_TRAY_ICON => {
                let ev = (lparam.0 & 0xffff) as u32;
                if ev == WM_LBUTTONDOWN || ev == WM_LBUTTONDBLCLK {
                    show_main_window(ctx);
                } else if ev == WM_RBUTTONUP {
                    show_tray_context_menu(ctx);
                }
                return LRESULT(0);
            }
            WM_IME_STARTCOMPOSITION => {
                ctx.state.ime.start_composition();
                ctx.needs_render = true;
                return LRESULT(0);
            }
            WM_IME_COMPOSITION => {
                let himc = unsafe { ImmGetContext(hwnd) };
                if !himc.0.is_null() {
                    let flags = lparam.0 as u32;
                    if (flags & GCS_COMPSTR.0) != 0 {
                        let comp = read_imm_wide_string(himc, GCS_COMPSTR.0);
                        let cursor =
                            unsafe { ImmGetCompositionStringW(himc, GCS_CURSORPOS, None, 0) }
                                .max(0) as usize;
                        ctx.state.ime.update_composition(&comp, cursor);
                    }
                    if (flags & GCS_RESULTSTR.0) != 0 {
                        let committed = read_imm_wide_string(himc, GCS_RESULTSTR.0);
                        ctx.state.ime.commit_result(&committed);
                    }
                    unsafe {
                        let _ = ImmReleaseContext(hwnd, himc);
                    }
                }
                ctx.needs_render = true;
                return LRESULT(0);
            }
            WM_IME_ENDCOMPOSITION => {
                ctx.state.ime.end_composition();
                ctx.needs_render = true;
                return LRESULT(0);
            }
            WM_SETCURSOR if (lparam.0 & 0xffff) as u32 == HTCLIENT => {
                let mut pt = POINT::default();
                let kind = if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                    unsafe {
                        let _ = ScreenToClient(hwnd, &mut pt);
                    }
                    let scale = window_dpi(hwnd) / 96.0;
                    let (x, y) = (pt.x as f32 / scale, pt.y as f32 / scale);
                    let _ = ensure_cached_layout(ctx, hwnd);
                    let layout = &ctx.cached_layout.as_ref().expect("layout").3;
                    resolve_editor_cursor(&ctx.state, layout, x, y)
                } else {
                    ctx.current_cursor
                };
                if kind != ctx.current_cursor {
                    ctx.current_cursor = kind;
                }
                apply_native_cursor(kind);
                return LRESULT(1);
            }
            WM_CHAR => {
                ctx.layout_dirty = true;
                if let Some(ch) = char::from_u32(wparam.0 as u32) {
                    if ctx.state.open_dropdown.is_some() && (ch == '\r' || ch == '\n') {
                        return LRESULT(0);
                    }
                    // Unified native `<input>` / `<textarea>` typing (caret-aware, selection-replacing!)
                    if let Some(focus) = ctx
                        .state
                        .focused_input
                        .filter(|t| EditorPilotState::is_unified_text_target(*t))
                    {
                        if ch == '\x08' || ch == '\x7f' {
                            // Handled in `WM_KEYDOWN` (`VK_BACK`) so Ctrl+Backspace and plain Backspace never double-fire.
                            return LRESULT(0);
                        }
                        if ch == '\r' || ch == '\n' {
                            match focus {
                                InputFocusTarget::LayoutAvatarScript
                                | InputFocusTarget::AvatarStudioCueText => {
                                    // Handled in `WM_KEYDOWN` (`VK_RETURN`: newline; `Ctrl+Enter`: generate).
                                    return LRESULT(0);
                                }
                                InputFocusTarget::ChatInput => {
                                    let shift_held = unsafe {
                                        (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0
                                    };
                                    if shift_held {
                                        return LRESULT(0);
                                    }
                                    handle_ui_hit(hwnd, ctx, UiControlHit::SendChat);
                                    ctx.needs_render = true;
                                    ctx.uia_deferred = true;
                                    return LRESULT(0);
                                }
                                InputFocusTarget::SettingsApiKey => {
                                    handle_ui_hit(
                                        hwnd,
                                        ctx,
                                        UiControlHit::PanelControl(
                                            InspectorControlAction::SaveLlmApiKey,
                                        ),
                                    );
                                    ctx.needs_render = true;
                                    return LRESULT(0);
                                }
                                InputFocusTarget::SettingsTtsApiKey => {
                                    handle_ui_hit(
                                        hwnd,
                                        ctx,
                                        UiControlHit::PanelControl(
                                            InspectorControlAction::SaveTtsApiKey,
                                        ),
                                    );
                                    ctx.needs_render = true;
                                    return LRESULT(0);
                                }
                                InputFocusTarget::McpPortInput => {
                                    handle_ui_hit(
                                        hwnd,
                                        ctx,
                                        UiControlHit::PanelControl(
                                            InspectorControlAction::ApplyMcpPort,
                                        ),
                                    );
                                    ctx.needs_render = true;
                                    return LRESULT(0);
                                }
                                InputFocusTarget::PresetNameInput => {
                                    let act = match ctx.state.preset_inline_mode {
                                        crate::presets_store::PresetInlineMode::Rename(_) => {
                                            InspectorControlAction::PresetSubmitRename
                                        }
                                        _ => InspectorControlAction::PresetSubmitCreate,
                                    };
                                    handle_ui_hit(hwnd, ctx, UiControlHit::PanelControl(act));
                                    ctx.needs_render = true;
                                    return LRESULT(0);
                                }
                                InputFocusTarget::TranscriptWordEdit => {
                                    handle_ui_hit(
                                        hwnd,
                                        ctx,
                                        UiControlHit::PanelControl(
                                            InspectorControlAction::CommitEditSelectedWord,
                                        ),
                                    );
                                    ctx.needs_render = true;
                                    return LRESULT(0);
                                }
                                InputFocusTarget::NewProjectTitle => {
                                    ctx.state.focused_input = None;
                                    ctx.needs_render = true;
                                    return LRESULT(0);
                                }
                                InputFocusTarget::OpenProjectSearch => {
                                    let q = ctx.state.open_project_search.trim().to_ascii_lowercase();
                                    let picked = ctx
                                        .state
                                        .open_project_entries
                                        .iter()
                                        .filter(|p| {
                                            q.is_empty()
                                                || p.title.to_ascii_lowercase().contains(&q)
                                                || p.path
                                                    .to_string_lossy()
                                                    .to_ascii_lowercase()
                                                    .contains(&q)
                                        })
                                        .nth(ctx.state.open_project_selected_idx)
                                        .map(|p| p.path.clone());
                                    if let Some(path) = picked {
                                        open_project_file_path(ctx, path);
                                    }
                                    ctx.needs_render = true;
                                    return LRESULT(0);
                                }
                                InputFocusTarget::EditClipCropField(field) => {
                                    ctx.state.commit_edit_clip_crop_px_field(field);
                                    ctx.state.focused_input = None;
                                    ctx.needs_render = true;
                                    return LRESULT(0);
                                }
                                InputFocusTarget::ColorPickerHex => {
                                    ctx.state.apply_color_picker_hex_draft();
                                    ctx.state.focused_input = None;
                                    ctx.needs_render = true;
                                    return LRESULT(0);
                                }
                                _ => {
                                    ctx.state.focused_input = None;
                                    ctx.needs_render = true;
                                    return LRESULT(0);
                                }
                            }
                        }
                        if !ch.is_control() {
                            let mut s = [0u8; 4];
                            let inserted = ctx.state.text_insert_str(ch.encode_utf8(&mut s));
                            if inserted {
                                if matches!(
                                    focus,
                                    InputFocusTarget::SettingsModel
                                        | InputFocusTarget::SettingsBaseUrl
                                        | InputFocusTarget::SettingsTtsVoice
                                ) {
                                    persist_editor_settings(&ctx.state);
                                }
                                ctx.needs_render = true;
                                ctx.uia_deferred = true;
                            }
                            return LRESULT(0);
                        }
                        return LRESULT(0);
                    }
                    match ctx.state.focused_input {
                        Some(InputFocusTarget::ProjectTitle) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.doc.project.title.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.doc.project.title.pop();
                                }
                                ctx.state.dirty = true;
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                ctx.state.focused_input = None;
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.doc.project.title.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.doc.project.title.push(ch);
                                ctx.state.dirty = true;
                            }
                        }
                        Some(InputFocusTarget::MediaSearch) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.media_search_query.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.media_search_query.pop();
                                }
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.media_search_query.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.media_search_query.push(ch);
                            }
                        }
                        Some(InputFocusTarget::SettingsModel) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.model_id.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.model_id.pop();
                                }
                                persist_editor_settings(&ctx.state);
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                ctx.state.focused_input = None;
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.model_id.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.model_id.push(ch);
                                persist_editor_settings(&ctx.state);
                            }
                        }
                        Some(InputFocusTarget::SettingsBaseUrl) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.llm_base_url.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.llm_base_url.pop();
                                }
                                persist_editor_settings(&ctx.state);
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                ctx.state.focused_input = None;
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.llm_base_url.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.llm_base_url.push(ch);
                                persist_editor_settings(&ctx.state);
                            }
                        }
                        Some(InputFocusTarget::SettingsApiKey) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.settings_api_key_draft.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.settings_api_key_draft.pop();
                                }
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                handle_ui_hit(
                                    hwnd,
                                    ctx,
                                    UiControlHit::PanelControl(InspectorControlAction::SaveLlmApiKey),
                                );
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.settings_api_key_draft.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.settings_api_key_draft.push(ch);
                            }
                        }
                        Some(InputFocusTarget::SettingsTtsVoice) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.tts_voice.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.tts_voice.pop();
                                }
                                persist_editor_settings(&ctx.state);
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                ctx.state.focused_input = None;
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.tts_voice.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.tts_voice.push(ch);
                                persist_editor_settings(&ctx.state);
                            }
                        }
                        Some(InputFocusTarget::SettingsTtsApiKey) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.settings_tts_key_draft.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.settings_tts_key_draft.pop();
                                }
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                handle_ui_hit(
                                    hwnd,
                                    ctx,
                                    UiControlHit::PanelControl(InspectorControlAction::SaveTtsApiKey),
                                );
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.settings_tts_key_draft.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.settings_tts_key_draft.push(ch);
                            }
                        }
                        Some(InputFocusTarget::McpPortInput) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.mcp_port_draft.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.mcp_port_draft.pop();
                                }
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                handle_ui_hit(
                                    hwnd,
                                    ctx,
                                    UiControlHit::PanelControl(InspectorControlAction::ApplyMcpPort),
                                );
                            } else if ch.is_ascii_digit() {
                                if ctx.input_all_selected {
                                    ctx.state.mcp_port_draft.clear();
                                    ctx.input_all_selected = false;
                                }
                                if ctx.state.mcp_port_draft.len() < 5 {
                                    ctx.state.mcp_port_draft.push(ch);
                                }
                            }
                        }
                        Some(InputFocusTarget::PresetNameInput) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.preset_name_draft.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.preset_name_draft.pop();
                                }
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                let act = match ctx.state.preset_inline_mode {
                                    crate::presets_store::PresetInlineMode::Rename(_) => {
                                        InspectorControlAction::PresetSubmitRename
                                    }
                                    _ => InspectorControlAction::PresetSubmitCreate,
                                };
                                handle_ui_hit(hwnd, ctx, UiControlHit::PanelControl(act));
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.preset_name_draft.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.preset_name_draft.push(ch);
                            }
                        }
                        Some(InputFocusTarget::TranscriptWordEdit) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.transcript_word_edit_draft.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.transcript_word_edit_draft.pop();
                                }
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                handle_ui_hit(
                                    hwnd,
                                    ctx,
                                    UiControlHit::PanelControl(
                                        InspectorControlAction::CommitEditSelectedWord,
                                    ),
                                );
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.transcript_word_edit_draft.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.transcript_word_edit_draft.push(ch);
                            }
                        }
                        Some(InputFocusTarget::SttVocabulary) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.stt_vocabulary.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.stt_vocabulary.pop();
                                }
                                ctx.state.sync_stt_vocabulary_to_doc();
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                ctx.state.focused_input = None;
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.stt_vocabulary.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.stt_vocabulary.push(ch);
                                ctx.state.sync_stt_vocabulary_to_doc();
                            }
                        }
                        Some(InputFocusTarget::TtsScriptInput) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.tts_script_draft.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.tts_script_draft.pop();
                                }
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                ctx.state.focused_input = None;
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.tts_script_draft.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.tts_script_draft.push(ch);
                            }
                        }
                        Some(InputFocusTarget::LayoutAvatarScript) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.layout_avatar_script.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.layout_avatar_script.pop();
                                }
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                if !ctx.state.layout_avatar_script.trim().is_empty()
                                    && !ctx.state.layout_avatar_busy
                                {
                                    spawn_layout_avatar_job(ctx, false);
                                } else {
                                    ctx.state.focused_input = None;
                                }
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.layout_avatar_script.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.layout_avatar_script.push(ch);
                                ctx.state.layout_avatar_error.clear();
                            }
                        }
                        Some(InputFocusTarget::AvatarStudioCueText) => {}
                        Some(InputFocusTarget::TranscriptInsertText) => {
                            if ch == '\x08' {
                                ctx.input_all_selected = false;
                                if !ctx.state.inline_backspace() {
                                    ctx.state.apply_panel_action(
                                        InspectorControlAction::CloseTranscriptInsertCard,
                                    );
                                }
                                ctx.uia_deferred = true;
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                if ctx.state.transcript_insert_text.trim().is_empty() {
                                    ctx.state.apply_panel_action(
                                        InspectorControlAction::CloseTranscriptInsertCard,
                                    );
                                } else {
                                    spawn_inserted_speech_job(ctx, None);
                                }
                                ctx.uia_deferred = true;
                            } else if !ch.is_control() {
                                ctx.input_all_selected = false;
                                ctx.state.transcript_insert_error = None;
                                let mut utf8 = [0u8; 4];
                                ctx.state.inline_insert_str(ch.encode_utf8(&mut utf8));
                                ctx.uia_deferred = true;
                            }
                        }
                        Some(InputFocusTarget::InsertedClipEditText) => {
                            if ch == '\x08' {
                                ctx.input_all_selected = false;
                                if ctx.state.inserted_clip_edit_text.is_empty() {
                                    if let Some(cid) = ctx.state.selected_inserted_clip_id.clone() {
                                        handle_ui_hit(
                                            hwnd,
                                            ctx,
                                            UiControlHit::PanelControl(
                                                InspectorControlAction::DeleteInsertedSpeechClip(cid),
                                            ),
                                        );
                                    }
                                } else {
                                    let _ = ctx.state.inline_backspace();
                                }
                                ctx.uia_deferred = true;
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                if let Some(cid) = ctx.state.selected_inserted_clip_id.clone() {
                                    if ctx.state.inserted_clip_edit_text.trim().is_empty() {
                                        handle_ui_hit(
                                            hwnd,
                                            ctx,
                                            UiControlHit::PanelControl(
                                                InspectorControlAction::DeleteInsertedSpeechClip(cid),
                                            ),
                                        );
                                    } else {
                                        spawn_inserted_speech_job(ctx, Some(cid));
                                    }
                                }
                                ctx.uia_deferred = true;
                            } else if !ch.is_control() {
                                ctx.input_all_selected = false;
                                ctx.state.transcript_insert_error = None;
                                let mut utf8 = [0u8; 4];
                                ctx.state.inline_insert_str(ch.encode_utf8(&mut utf8));
                                ctx.uia_deferred = true;
                            }
                        }
                        Some(InputFocusTarget::EditClipCropField(field)) => {
                            let buf = match field {
                                EditClipCropField::X => &mut ctx.state.edit_clip_crop_x_draft,
                                EditClipCropField::Y => &mut ctx.state.edit_clip_crop_y_draft,
                                EditClipCropField::W => &mut ctx.state.edit_clip_crop_w_draft,
                                EditClipCropField::H => &mut ctx.state.edit_clip_crop_h_draft,
                            };
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    buf.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    buf.pop();
                                }
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                ctx.state.commit_edit_clip_crop_px_field(field);
                                ctx.state.focused_input = None;
                            } else if ch.is_ascii_digit() {
                                if ctx.input_all_selected {
                                    buf.clear();
                                    ctx.input_all_selected = false;
                                }
                                if buf.len() < 5 {
                                    buf.push(ch);
                                }
                            }
                        }
                        Some(InputFocusTarget::OpenProjectSearch) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.open_project_search.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.open_project_search.pop();
                                }
                                ctx.state.open_project_selected_idx = 0;
                            } else if ch == '\r' || ch == '\n' {
                                let q = ctx.state.open_project_search.trim().to_ascii_lowercase();
                                let picked = ctx
                                    .state
                                    .open_project_entries
                                    .iter()
                                    .filter(|p| {
                                        q.is_empty()
                                            || p.title.to_ascii_lowercase().contains(&q)
                                            || p.path.to_string_lossy().to_ascii_lowercase().contains(&q)
                                    })
                                    .nth(ctx.state.open_project_selected_idx)
                                    .map(|p| p.path.clone());
                                if let Some(path) = picked {
                                    open_project_file_path(ctx, path);
                                }
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.open_project_search.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.open_project_search.push(ch);
                                ctx.state.open_project_selected_idx = 0;
                            }
                        }
                        Some(InputFocusTarget::NewProjectTitle) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.new_project_title_draft.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.new_project_title_draft.pop();
                                }
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                ctx.state.focused_input = None;
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.new_project_title_draft.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.new_project_title_draft.push(ch);
                            }
                        }
                        Some(InputFocusTarget::ColorPickerHex) => {
                            if let Some(ref mut cp) = ctx.state.color_picker {
                                if ch == '\x08' {
                                    if ctx.input_all_selected {
                                        cp.hex_draft.clear();
                                        ctx.input_all_selected = false;
                                    } else {
                                        cp.hex_draft.pop();
                                    }
                                    ctx.state.apply_color_picker_hex_draft();
                                } else if ch == '\r' || ch == '\n' {
                                    ctx.input_all_selected = false;
                                    ctx.state.apply_color_picker_hex_draft();
                                    ctx.state.focused_input = None;
                                } else if ch == '#' || ch.is_ascii_hexdigit() {
                                    if ctx.input_all_selected {
                                        cp.hex_draft.clear();
                                        ctx.input_all_selected = false;
                                    }
                                    if cp.hex_draft.is_empty() && ch != '#' {
                                        cp.hex_draft.push('#');
                                    }
                                    if cp.hex_draft.len() < 7 {
                                        cp.hex_draft.push(ch.to_ascii_lowercase());
                                    }
                                    ctx.state.apply_color_picker_hex_draft();
                                }
                            }
                        }
                        Some(InputFocusTarget::ChatInput) => {
                            if ctx.input_all_selected && (ch == '\x08' || !ch.is_control()) {
                                ctx.state.ime.committed.clear();
                                ctx.input_all_selected = false;
                                if ch != '\x08' {
                                    ctx.state.ime.push_char(ch);
                                }
                            } else {
                                ctx.state.ime.push_char(ch);
                            }
                        }
                        None if ctx.state.transcript_caret_ready_for_inline_typing()
                            && !ch.is_control()
                            && ch != ' ' =>
                        {
                            // Pure Descript (`#295`, Round 19): pause playback and open an inline
                            // editable insertion span right at the transcript caret!
                            if ctx.state.playing {
                                toggle_play_pause(ctx);
                            }
                            ctx.state.begin_inline_transcript_insert(Some(ch));
                            ctx.input_all_selected = false;
                            spawn_fetch_elevenlabs_voices(ctx, false);
                            ctx.layout_dirty = true;
                            ctx.uia_deferred = true;
                        }
                        None if ctx.state.chat_open && ctx.state.dialog == ActiveDialog::None => {
                            if ctx.input_all_selected && (ch == '\x08' || !ch.is_control()) {
                                ctx.state.ime.committed.clear();
                                ctx.input_all_selected = false;
                                if ch != '\x08' {
                                    ctx.state.ime.push_char(ch);
                                }
                            } else {
                                ctx.state.ime.push_char(ch);
                            }
                        }
                        None => {}
                    }
                }
                ctx.needs_render = true;
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                ctx.layout_dirty = true;
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
                let vk = wparam.0 as u16;
                ctx.needs_render = true;
                if ctx.state.dialog == ActiveDialog::Shortcuts {
                    if let Some(cap_act) = ctx.state.capturing_shortcut {
                        if matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C) {
                            return LRESULT(0);
                        }
                        if vk == VK_ESCAPE.0 {
                            ctx.state.capturing_shortcut = None;
                            return LRESULT(0);
                        }
                        let binding = crate::shortcuts_store::ShortcutBinding { vk, ctrl, shift, alt };
                        if let Some(fixed_lbl) =
                            crate::shortcuts_store::fixed_shortcut_conflict_label(binding)
                        {
                            ctx.state.shortcut_conflict_error = Some(format!(
                                "Cannot bind {}: reserved by {fixed_lbl}",
                                binding.format_keycap()
                            ));
                            ctx.state.shortcut_pending_swap = None;
                            return LRESULT(0);
                        }
                        let draft = ctx
                            .state
                            .shortcuts_draft
                            .get_or_insert_with(|| ctx.state.shortcuts.clone());
                        if let Some(other) = draft.find_conflict(cap_act, binding) {
                            ctx.state.shortcut_conflict_error = None;
                            ctx.state.shortcut_pending_swap = Some((cap_act, other, binding));
                            ctx.state.capturing_shortcut = None;
                            return LRESULT(0);
                        }
                        draft.bindings.insert(cap_act, binding);
                        ctx.state.shortcut_conflict_error = None;
                        ctx.state.shortcut_pending_swap = None;
                        ctx.state.capturing_shortcut = None;
                        return LRESULT(0);
                    }
                }
                if ctx.state.dialog == ActiveDialog::OpenProject {
                    let q = ctx.state.open_project_search.trim().to_ascii_lowercase();
                    let filtered_paths: Vec<PathBuf> = ctx
                        .state
                        .open_project_entries
                        .iter()
                        .filter(|p| {
                            q.is_empty()
                                || p.title.to_ascii_lowercase().contains(&q)
                                || p.path.to_string_lossy().to_ascii_lowercase().contains(&q)
                        })
                        .map(|p| p.path.clone())
                        .collect();
                    if vk == VK_UP.0 {
                        ctx.state.open_project_selected_idx =
                            ctx.state.open_project_selected_idx.saturating_sub(1);
                        return LRESULT(0);
                    } else if vk == VK_DOWN.0 && !filtered_paths.is_empty() {
                        ctx.state.open_project_selected_idx =
                            (ctx.state.open_project_selected_idx + 1).min(filtered_paths.len() - 1);
                        return LRESULT(0);
                    } else if vk == VK_RETURN.0 && ctx.state.focused_input != Some(InputFocusTarget::OpenProjectSearch) {
                        if let Some(path) = filtered_paths.get(ctx.state.open_project_selected_idx).cloned() {
                            open_project_file_path(ctx, path);
                            return LRESULT(0);
                        }
                    }
                }
                if ctx.state.dialog == ActiveDialog::EditClip && ctx.state.focused_input.is_none() {
                    let step = if shift { 10.0_f32 } else { 1.0_f32 };
                    match vk {
                        x if x == VK_LEFT.0 => {
                            ctx.state.nudge_edit_clip_crop_px(-step, 0.0);
                            return LRESULT(0);
                        }
                        x if x == VK_RIGHT.0 => {
                            ctx.state.nudge_edit_clip_crop_px(step, 0.0);
                            return LRESULT(0);
                        }
                        x if x == VK_UP.0 => {
                            ctx.state.nudge_edit_clip_crop_px(0.0, -step);
                            return LRESULT(0);
                        }
                        x if x == VK_DOWN.0 => {
                            ctx.state.nudge_edit_clip_crop_px(0.0, step);
                            return LRESULT(0);
                        }
                        0x20 /* Space */ => {
                            ctx.state.edit_clip_playing = !ctx.state.edit_clip_playing;
                            return LRESULT(0);
                        }
                        _ => {}
                    }
                }
                if ctx.state.dialog == ActiveDialog::AvatarScriptStudio
                    && ctx.state.focused_input.is_none()
                    && vk == 0x20 /* Space */
                {
                    ctx.state.avatar_studio_playing = !ctx.state.avatar_studio_playing;
                    ctx.needs_render = true;
                    return LRESULT(0);
                }
                if ctx.state.open_dropdown.is_some() {
                    if vk == VK_ESCAPE.0 {
                        ctx.state.open_dropdown = None;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    } else if vk == VK_UP.0 {
                        if let Some(dd) = ctx.state.open_dropdown.as_mut() {
                            dd.move_selection(-1);
                        }
                        ctx.needs_render = true;
                        return LRESULT(0);
                    } else if vk == VK_DOWN.0 {
                        if let Some(dd) = ctx.state.open_dropdown.as_mut() {
                            dd.move_selection(1);
                        }
                        ctx.needs_render = true;
                        return LRESULT(0);
                    } else if vk == VK_RETURN.0 {
                        let act = ctx
                            .state
                            .open_dropdown
                            .as_ref()
                            .and_then(|dd| dd.active_action());
                        ctx.state.open_dropdown = None;
                        if let Some(action) = act {
                            execute_dropdown_action(hwnd, ctx, action);
                        }
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                }
                if let Some(
                    focus @ (InputFocusTarget::TranscriptInsertText
                    | InputFocusTarget::InsertedClipEditText),
                ) = ctx.state.focused_input
                {
                    let editing_existing = focus == InputFocusTarget::InsertedClipEditText;
                    if ctrl && !alt && vk == 0x41 /* Ctrl+A */ {
                        ctx.state.inline_select_all();
                        ctx.input_all_selected = false;
                        return LRESULT(0);
                    } else if ctrl && !alt && vk == 0x43 /* Ctrl+C */ {
                        if let Some(txt) = ctx.state.inline_selected_text() {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                let _ = cb.set_text(txt);
                            }
                        }
                        return LRESULT(0);
                    } else if ctrl && !alt && vk == 0x58 /* Ctrl+X */ {
                        if let Some(txt) = ctx.state.inline_selected_text() {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                let _ = cb.set_text(txt);
                            }
                            ctx.state.inline_delete_forward();
                            ctx.uia_deferred = true;
                        }
                        return LRESULT(0);
                    } else if ctrl && !alt && vk == 0x56 /* Ctrl+V */ {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            if let Ok(pasted) = cb.get_text() {
                                let clean = sanitize_inline_paste(&pasted);
                                if !clean.is_empty() {
                                    ctx.state.transcript_insert_error = None;
                                    ctx.state.inline_insert_str(&clean);
                                    ctx.uia_deferred = true;
                                }
                            }
                        }
                        return LRESULT(0);
                    } else if vk == VK_LEFT.0 {
                        if ctrl {
                            ctx.state.inline_move_word_left(shift);
                        } else if !shift {
                            if let Some((lo, _)) = ctx.state.inline_sel_range() {
                                ctx.state.inline_set_caret(lo, false);
                            } else if ctx.state.inline_caret_char == 0 {
                                if let Some(sec) =
                                    ctx.state.exit_inline_edit_to_adjacent_normal_word(-1)
                                {
                                    seek_timeline_lock_free(ctx, sec);
                                    ctx.uia_deferred = true;
                                }
                            } else {
                                ctx.state
                                    .inline_set_caret(ctx.state.inline_caret_char - 1, false);
                            }
                        } else {
                            ctx.state.inline_set_caret(
                                ctx.state.inline_caret_char.saturating_sub(1),
                                true,
                            );
                        }
                        return LRESULT(0);
                    } else if vk == VK_RIGHT.0 {
                        let char_len = ctx
                            .state
                            .inline_active_text()
                            .map(|s| s.chars().count())
                            .unwrap_or(0);
                        if ctrl {
                            ctx.state.inline_move_word_right(shift);
                        } else if !shift {
                            if let Some((_, hi)) = ctx.state.inline_sel_range() {
                                ctx.state.inline_set_caret(hi, false);
                            } else if ctx.state.inline_caret_char >= char_len {
                                if let Some(sec) =
                                    ctx.state.exit_inline_edit_to_adjacent_normal_word(1)
                                {
                                    seek_timeline_lock_free(ctx, sec);
                                    ctx.uia_deferred = true;
                                }
                            } else {
                                ctx.state
                                    .inline_set_caret(ctx.state.inline_caret_char + 1, false);
                            }
                        } else {
                            ctx.state
                                .inline_set_caret((ctx.state.inline_caret_char + 1).min(char_len), true);
                        }
                        return LRESULT(0);
                    } else if vk == VK_UP.0 || vk == VK_DOWN.0 {
                        let layout = current_layout(ctx, hwnd);
                        let segs = inline_draft_segments(&layout, editing_existing);
                        let char_len = ctx
                            .state
                            .inline_active_text()
                            .map(|s| s.chars().count())
                            .unwrap_or(0);
                        if !segs.is_empty() {
                            let caret = ctx.state.inline_caret_char.min(char_len);
                            let last_idx = segs.len() - 1;
                            let cur_si = segs
                                .iter()
                                .position(|(_, _, cs, ce)| caret >= *cs && caret < *ce)
                                .unwrap_or(last_idx);
                            let (cur_rect, cur_lbl, cur_cs, cur_ce) = segs[cur_si];
                            let col_x = estimate_inline_caret_x(
                                cur_lbl,
                                cur_rect,
                                caret.saturating_sub(cur_cs).min(cur_ce.saturating_sub(cur_cs)),
                            );
                            let target_char = if vk == VK_UP.0 {
                                if cur_si > 0 {
                                    let (tr, tl, tcs, _) = segs[cur_si - 1];
                                    crate::ui_model::hit_test_inline_char_in_segment(
                                        tl, tr, tcs, col_x,
                                    )
                                } else {
                                    0
                                }
                            } else if cur_si + 1 < segs.len() {
                                let (tr, tl, tcs, _) = segs[cur_si + 1];
                                crate::ui_model::hit_test_inline_char_in_segment(
                                    tl, tr, tcs, col_x,
                                )
                            } else {
                                char_len
                            };
                            ctx.state.inline_set_caret(target_char, shift);
                        }
                        return LRESULT(0);
                    } else if vk == VK_HOME.0 {
                        ctx.state.inline_set_caret(0, shift);
                        return LRESULT(0);
                    } else if vk == VK_END.0 {
                        let char_len = ctx
                            .state
                            .inline_active_text()
                            .map(|s| s.chars().count())
                            .unwrap_or(0);
                        ctx.state.inline_set_caret(char_len, shift);
                        return LRESULT(0);
                    } else if vk == VK_DELETE.0 {
                        ctx.state.inline_delete_forward();
                        ctx.uia_deferred = true;
                        return LRESULT(0);
                    }
                }
                // Unified native `<input>` / `<textarea>` keyboard navigation, selection & clipboard
                if let Some(focus) = ctx
                    .state
                    .focused_input
                    .filter(|t| EditorPilotState::is_unified_text_target(*t))
                {
                    let spec = EditorPilotState::text_input_spec(focus);
                    let persist_if_settings = |state: &EditorPilotState| {
                        if matches!(
                            focus,
                            InputFocusTarget::SettingsModel
                                | InputFocusTarget::SettingsBaseUrl
                                | InputFocusTarget::SettingsTtsVoice
                        ) {
                            persist_editor_settings(state);
                        }
                    };
                    if ctrl && !alt && vk == 0x41 /* Ctrl+A */ {
                        ctx.state.text_select_all();
                        ctx.input_all_selected = false;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    } else if ctrl && !alt && vk == 0x43 /* Ctrl+C */ {
                        if let Some(txt) = ctx.state.text_copy_slice() {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                let _ = cb.set_text(txt);
                            }
                        }
                        return LRESULT(0);
                    } else if ctrl && !alt && vk == 0x58 /* Ctrl+X */ {
                        if let Some(txt) = ctx.state.text_cut() {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                let _ = cb.set_text(txt);
                            }
                            persist_if_settings(&ctx.state);
                            ctx.layout_dirty = true;
                            ctx.needs_render = true;
                            ctx.uia_deferred = true;
                        }
                        return LRESULT(0);
                    } else if ctrl && !alt && vk == 0x56 /* Ctrl+V */ {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            if let Ok(pasted) = cb.get_text() {
                                if ctx.state.text_insert_str(&pasted) {
                                    persist_if_settings(&ctx.state);
                                    ctx.layout_dirty = true;
                                    ctx.needs_render = true;
                                    ctx.uia_deferred = true;
                                }
                            }
                        }
                        return LRESULT(0);
                    } else if vk == VK_LEFT.0 {
                        ctx.state.text_move_left(ctrl, shift);
                        ctx.needs_render = true;
                        return LRESULT(0);
                    } else if vk == VK_RIGHT.0 {
                        ctx.state.text_move_right(ctrl, shift);
                        ctx.needs_render = true;
                        return LRESULT(0);
                    } else if vk == VK_HOME.0 {
                        ctx.state.text_move_home(shift);
                        ctx.needs_render = true;
                        return LRESULT(0);
                    } else if vk == VK_END.0 {
                        ctx.state.text_move_end(shift);
                        ctx.needs_render = true;
                        return LRESULT(0);
                    } else if (vk == VK_UP.0 || vk == VK_DOWN.0) && spec.multiline {
                        let layout = current_layout(ctx, hwnd);
                        if let Some(geom) = crate::ui_model::find_editable_text_box_for_target(
                            &ctx.state, &layout, focus,
                        ) {
                            let buf = ctx.state.text_buffer_for(focus).unwrap_or_default();
                            let delta = if vk == VK_UP.0 { -1 } else { 1 };
                            let new_c = ctx.gpu.move_caret_vertical(
                                &buf,
                                &ctx.state.locale,
                                geom,
                                ctx.state.text_caret_clamped(),
                                delta,
                            );
                            ctx.state.text_set_caret(new_c, shift);
                            ctx.needs_render = true;
                        }
                        return LRESULT(0);
                    } else if vk == VK_BACK.0 {
                        if ctx.state.text_backspace(ctrl) {
                            persist_if_settings(&ctx.state);
                            ctx.layout_dirty = true;
                            ctx.needs_render = true;
                            ctx.uia_deferred = true;
                        }
                        return LRESULT(0);
                    } else if vk == VK_DELETE.0 {
                        if ctx.state.text_delete_forward(ctrl) {
                            persist_if_settings(&ctx.state);
                            ctx.layout_dirty = true;
                            ctx.needs_render = true;
                            ctx.uia_deferred = true;
                        }
                        return LRESULT(0);
                    } else if vk == VK_RETURN.0 && focus == InputFocusTarget::LayoutAvatarScript {
                        if ctrl {
                            if !ctx.state.layout_avatar_script.trim().is_empty()
                                && !ctx.state.layout_avatar_busy
                            {
                                spawn_layout_avatar_job(ctx, false);
                            }
                        } else {
                            ctx.state.text_insert_str("\n");
                        }
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        ctx.uia_deferred = true;
                        return LRESULT(0);
                    } else if vk == VK_RETURN.0 && focus == InputFocusTarget::AvatarStudioCueText {
                        if ctrl {
                            if !ctx.state.layout_avatar_busy {
                                spawn_layout_avatar_timeline_job(ctx);
                            }
                        } else {
                            ctx.state.text_insert_str("\n");
                        }
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        ctx.uia_deferred = true;
                        return LRESULT(0);
                    } else if vk == VK_RETURN.0 && focus == InputFocusTarget::ChatInput && shift {
                        ctx.state.text_insert_str("\n");
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        ctx.uia_deferred = true;
                        return LRESULT(0);
                    }
                }
                let text_editing_active = ctx.state.focused_input.is_some()
                    || (ctx.state.chat_open && ctx.state.dialog == ActiveDialog::None);
                if text_editing_active && ctrl && vk == 0x41 /* A select all */ {
                    ctx.input_all_selected = true;
                    return LRESULT(0);
                }
                if text_editing_active && ctrl && vk == 0x56 /* V paste into text field */ {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        if let Ok(pasted) = cb.get_text() {
                            let clean = pasted.trim();
                            let replace_all = ctx.input_all_selected;
                            ctx.input_all_selected = false;
                            match ctx.state.focused_input {
                                Some(InputFocusTarget::ProjectTitle) => {
                                    if replace_all {
                                        ctx.state.doc.project.title.clear();
                                    }
                                    ctx.state.doc.project.title.push_str(clean);
                                    ctx.state.dirty = true;
                                }
                                Some(InputFocusTarget::MediaSearch) => {
                                    if replace_all {
                                        ctx.state.media_search_query.clear();
                                    }
                                    ctx.state.media_search_query.push_str(clean);
                                }
                                Some(InputFocusTarget::SettingsModel) => {
                                    if replace_all {
                                        ctx.state.model_id.clear();
                                    }
                                    ctx.state.model_id.push_str(clean);
                                    persist_editor_settings(&ctx.state);
                                }
                                Some(InputFocusTarget::SettingsBaseUrl) => {
                                    if replace_all {
                                        ctx.state.llm_base_url.clear();
                                    }
                                    ctx.state.llm_base_url.push_str(clean);
                                    persist_editor_settings(&ctx.state);
                                }
                                Some(InputFocusTarget::SettingsApiKey) => {
                                    if replace_all {
                                        ctx.state.settings_api_key_draft.clear();
                                    }
                                    ctx.state.settings_api_key_draft.push_str(clean);
                                }
                                Some(InputFocusTarget::SettingsTtsVoice) => {
                                    if replace_all {
                                        ctx.state.tts_voice.clear();
                                    }
                                    ctx.state.tts_voice.push_str(clean);
                                    persist_editor_settings(&ctx.state);
                                }
                                Some(InputFocusTarget::SettingsTtsApiKey) => {
                                    if replace_all {
                                        ctx.state.settings_tts_key_draft.clear();
                                    }
                                    ctx.state.settings_tts_key_draft.push_str(clean);
                                }
                                Some(InputFocusTarget::McpPortInput) => {
                                    if replace_all {
                                        ctx.state.mcp_port_draft.clear();
                                    }
                                    let digits: String =
                                        clean.chars().filter(|c| c.is_ascii_digit()).collect();
                                    ctx.state.mcp_port_draft.push_str(&digits);
                                    ctx.state.mcp_port_draft.truncate(5);
                                }
                                Some(InputFocusTarget::PresetNameInput) => {
                                    if replace_all {
                                        ctx.state.preset_name_draft.clear();
                                    }
                                    ctx.state.preset_name_draft.push_str(clean);
                                }
                                Some(InputFocusTarget::TranscriptWordEdit) => {
                                    if replace_all {
                                        ctx.state.transcript_word_edit_draft.clear();
                                    }
                                    ctx.state.transcript_word_edit_draft.push_str(clean);
                                }
                                Some(InputFocusTarget::SttVocabulary) => {
                                    if replace_all {
                                        ctx.state.stt_vocabulary.clear();
                                    }
                                    ctx.state.stt_vocabulary.push_str(clean);
                                    ctx.state.sync_stt_vocabulary_to_doc();
                                }
                                Some(InputFocusTarget::TtsScriptInput) => {
                                    if replace_all {
                                        ctx.state.tts_script_draft.clear();
                                    }
                                    ctx.state.tts_script_draft.push_str(&pasted);
                                }
                                Some(InputFocusTarget::LayoutAvatarScript) => {
                                    if replace_all {
                                        ctx.state.layout_avatar_script.clear();
                                    }
                                    ctx.state.layout_avatar_script.push_str(&pasted);
                                    ctx.state.layout_avatar_error.clear();
                                }
                                Some(InputFocusTarget::AvatarStudioCueText) => {}
                                Some(InputFocusTarget::TranscriptInsertText) => {
                                    if replace_all {
                                        ctx.state.transcript_insert_text.clear();
                                    }
                                    ctx.state.transcript_insert_text.push_str(&pasted);
                                }
                                Some(InputFocusTarget::InsertedClipEditText) => {
                                    if replace_all {
                                        ctx.state.inserted_clip_edit_text.clear();
                                    }
                                    ctx.state.inserted_clip_edit_text.push_str(&pasted);
                                }
                                Some(InputFocusTarget::EditClipCropField(field)) => {
                                    let digits: String = clean.chars().filter(|c| c.is_ascii_digit()).take(5).collect();
                                    let buf = match field {
                                        EditClipCropField::X => &mut ctx.state.edit_clip_crop_x_draft,
                                        EditClipCropField::Y => &mut ctx.state.edit_clip_crop_y_draft,
                                        EditClipCropField::W => &mut ctx.state.edit_clip_crop_w_draft,
                                        EditClipCropField::H => &mut ctx.state.edit_clip_crop_h_draft,
                                    };
                                    if replace_all {
                                        buf.clear();
                                    }
                                    buf.push_str(&digits);
                                    ctx.state.commit_edit_clip_crop_px_field(field);
                                }
                                Some(InputFocusTarget::OpenProjectSearch) => {
                                    if replace_all {
                                        ctx.state.open_project_search.clear();
                                    }
                                    ctx.state.open_project_search.push_str(clean);
                                    ctx.state.open_project_selected_idx = 0;
                                }
                                Some(InputFocusTarget::NewProjectTitle) => {
                                    if replace_all {
                                        ctx.state.new_project_title_draft.clear();
                                    }
                                    ctx.state.new_project_title_draft.push_str(clean);
                                }
                                Some(InputFocusTarget::ColorPickerHex) => {
                                    if let Some(ref mut cp) = ctx.state.color_picker {
                                        let filtered: String = clean
                                            .chars()
                                            .filter(|c| *c == '#' || c.is_ascii_hexdigit())
                                            .map(|c| c.to_ascii_lowercase())
                                            .take(7)
                                            .collect();
                                        if replace_all {
                                            cp.hex_draft.clear();
                                        }
                                        if !filtered.is_empty()
                                            && !filtered.starts_with('#')
                                            && cp.hex_draft.is_empty()
                                        {
                                            cp.hex_draft.push('#');
                                        }
                                        cp.hex_draft.push_str(&filtered);
                                        cp.hex_draft.truncate(7);
                                        ctx.state.apply_color_picker_hex_draft();
                                    }
                                }
                                Some(InputFocusTarget::ChatInput) => {
                                    if replace_all {
                                        ctx.state.ime.committed.clear();
                                    }
                                    ctx.state.ime.committed.push_str(&pasted);
                                }
                                None if ctx.state.transcript_caret_ready_for_inline_typing() => {
                                    if ctx.state.playing {
                                        toggle_play_pause(ctx);
                                    }
                                    ctx.state.begin_inline_transcript_insert(None);
                                    let clean_paste = sanitize_inline_paste(&pasted);
                                    ctx.state.inline_insert_str(&clean_paste);
                                    spawn_fetch_elevenlabs_voices(ctx, false);
                                    ctx.layout_dirty = true;
                                    ctx.uia_deferred = true;
                                }
                                None if ctx.state.chat_open && ctx.state.dialog == ActiveDialog::None => {
                                    if replace_all {
                                        ctx.state.ime.committed.clear();
                                    }
                                    ctx.state.ime.committed.push_str(&pasted);
                                }
                                None => {}
                            }
                        }
                    }
                    return LRESULT(0);
                } else if text_editing_active && ctrl && vk == 0x43 /* C copy from text field */ {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let txt = match ctx.state.focused_input {
                            Some(InputFocusTarget::ProjectTitle) => ctx.state.doc.project.title.clone(),
                            Some(InputFocusTarget::MediaSearch) => ctx.state.media_search_query.clone(),
                            Some(InputFocusTarget::SettingsModel) => ctx.state.model_id.clone(),
                            Some(InputFocusTarget::SettingsBaseUrl) => ctx.state.llm_base_url.clone(),
                            Some(InputFocusTarget::SettingsTtsVoice) => ctx.state.tts_voice.clone(),
                            Some(InputFocusTarget::McpPortInput) => ctx.state.mcp_port_draft.clone(),
                            Some(InputFocusTarget::PresetNameInput) => {
                                ctx.state.preset_name_draft.clone()
                            }
                            Some(InputFocusTarget::TranscriptWordEdit) => {
                                ctx.state.transcript_word_edit_draft.clone()
                            }
                            Some(InputFocusTarget::SettingsApiKey)
                            | Some(InputFocusTarget::SettingsTtsApiKey) => String::new(),
                            Some(InputFocusTarget::SttVocabulary) => {
                                ctx.state.stt_vocabulary.clone()
                            }
                            Some(InputFocusTarget::TtsScriptInput) => {
                                ctx.state.tts_script_draft.clone()
                            }
                            Some(InputFocusTarget::LayoutAvatarScript) => {
                                ctx.state.layout_avatar_script.clone()
                            }
                            Some(InputFocusTarget::AvatarStudioCueText) => ctx
                                .state
                                .avatar_studio_selected_idx
                                .and_then(|i| ctx.state.avatar_studio_cues.get(i))
                                .map(|c| c.text.clone())
                                .unwrap_or_default(),
                            Some(InputFocusTarget::TranscriptInsertText) => {
                                ctx.state.transcript_insert_text.clone()
                            }
                            Some(InputFocusTarget::InsertedClipEditText) => {
                                ctx.state.inserted_clip_edit_text.clone()
                            }
                            Some(InputFocusTarget::EditClipCropField(field)) => match field {
                                EditClipCropField::X => ctx.state.edit_clip_crop_x_draft.clone(),
                                EditClipCropField::Y => ctx.state.edit_clip_crop_y_draft.clone(),
                                EditClipCropField::W => ctx.state.edit_clip_crop_w_draft.clone(),
                                EditClipCropField::H => ctx.state.edit_clip_crop_h_draft.clone(),
                            },
                            Some(InputFocusTarget::OpenProjectSearch) => {
                                ctx.state.open_project_search.clone()
                            }
                            Some(InputFocusTarget::NewProjectTitle) => {
                                ctx.state.new_project_title_draft.clone()
                            }
                            Some(InputFocusTarget::ColorPickerHex) => ctx
                                .state
                                .color_picker
                                .as_ref()
                                .map(|cp| cp.hex_draft.clone())
                                .unwrap_or_default(),
                            Some(InputFocusTarget::ChatInput) => ctx.state.ime.display_text(),
                            None if ctx.state.chat_open && ctx.state.dialog == ActiveDialog::None => {
                                ctx.state.ime.display_text()
                            }
                            None => String::new(),
                        };
                        if !txt.is_empty() {
                            let _ = cb.set_text(txt);
                        }
                    }
                    return LRESULT(0);
                }
                // Transcript hybrid text selection shortcuts (`Ctrl+A` select all, `Ctrl+C` clipboard copy — `#230` Fix 3.7).
                if !text_editing_active
                    && ctx.state.dialog == ActiveDialog::None
                    && ctx.state.mode == EditorWorkspaceMode::Edit
                    && ctx.state.facet == InspectorFacet::Transcript
                    && ctx.state.transcript_subtab == crate::ui_model::TranscriptSubtab::Transcript
                {
                    if ctrl && vk == 0x41 /* A */ {
                        if ctx.state.select_all_transcript_words() > 0 {
                            ctx.layout_dirty = true;
                            ctx.needs_render = true;
                            return LRESULT(0);
                        }
                    } else if ctrl
                        && vk == 0x43 /* C */
                        && (!ctx.state.transcript_prose_selected_ids.is_empty()
                            || ctx.state.selected_transcript_word_id.is_some())
                    {
                        let txt = ctx.state.selected_transcript_plain_text();
                        if !txt.is_empty() {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                let _ = cb.set_text(txt);
                            }
                            ctx.state.status_banner = Some("Copied transcript text".into());
                            ctx.needs_render = true;
                            return LRESULT(0);
                        }
                    }
                }
                // Power-user shortcut `Ctrl+I` in Transcript pane opens an empty inline insertion span
                // at the active caret (`#295`); bare typing opens it automatically via `WM_CHAR`.
                if !text_editing_active
                    && ctrl
                    && !alt
                    && !shift
                    && vk == 0x49 /* Ctrl+I */
                    && ctx.state.dialog == ActiveDialog::None
                    && ctx.state.facet == InspectorFacet::Transcript
                    && !ctx.state.doc.timeline.clips.is_empty()
                {
                    if ctx.state.playing {
                        toggle_play_pause(ctx);
                    }
                    ctx.state.begin_inline_transcript_insert(None);
                    spawn_fetch_elevenlabs_voices(ctx, false);
                    ctx.input_all_selected = false;
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                    return LRESULT(0);
                }
                // Pure Descript (`#295`): while the Transcript caret is active, prevent bare single-key
                // timeline shortcuts (`C`, `S`, `Z`, `V`, `A`, `I`, `M`, etc.) from hijacking typing so
                // Windows delivers the character (including Shift/AltGr/accents) cleanly to `WM_CHAR`.
                let block_transcript_single_key = ctx
                    .state
                    .should_block_single_key_shortcut_for_transcript(vk, ctrl, alt);
                // User-configurable shortcuts take precedence over hardcoded timeline bindings
                // whenever no text field, chat box, transcript typing caret, or modal dialog is active.
                if !text_editing_active
                    && !block_transcript_single_key
                    && ctx.state.dialog == ActiveDialog::None
                {
                    if let Some(matched) = ctx.state.shortcuts.match_keydown(vk, ctrl, shift, alt) {
                        use crate::shortcuts_store::ShortcutActionId;
                        match matched {
                            ShortcutActionId::ToggleRecording => {
                                if ctx.capture.is_some() {
                                    finish_wgc_recording(hwnd, ctx);
                                } else {
                                    start_wgc_recording(hwnd, ctx, RecTargetMode::AddToCurrentProject, true);
                                }
                                return LRESULT(0);
                            }
                            ShortcutActionId::AddZoom => {
                                handle_ui_hit(hwnd, ctx, UiControlHit::TimelineTool(TimelineToolKind::AddZoom));
                                return LRESULT(0);
                            }
                            ShortcutActionId::AddTrim => {
                                handle_ui_hit(hwnd, ctx, UiControlHit::TimelineTool(TimelineToolKind::AddTrim));
                                return LRESULT(0);
                            }
                            ShortcutActionId::AddSpeed => {
                                handle_ui_hit(hwnd, ctx, UiControlHit::TimelineTool(TimelineToolKind::AddSpeed));
                                return LRESULT(0);
                            }
                            ShortcutActionId::AddAnnotation => {
                                handle_ui_hit(hwnd, ctx, UiControlHit::TimelineTool(TimelineToolKind::AddAnnotation));
                                return LRESULT(0);
                            }
                            ShortcutActionId::AddAudio => {
                                import_audio_track_dialog(ctx);
                                return LRESULT(0);
                            }
                            ShortcutActionId::ChangeLayout => {
                                handle_ui_hit(hwnd, ctx, UiControlHit::TimelineTool(TimelineToolKind::ChangeLayout));
                                return LRESULT(0);
                            }
                            ShortcutActionId::RecordVoiceover => {
                                open_or_stop_voiceover_bar(ctx);
                                return LRESULT(0);
                            }
                            ShortcutActionId::Duplicate => {
                                let clips_before = ctx.state.doc.timeline.clips.len();
                                if ctx.state.duplicate_selected_region() {
                                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                                    if ctx.state.doc.timeline.clips.len() != clips_before {
                                        spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                                    }
                                    ctx.layout_dirty = true;
                                    ctx.needs_render = true;
                                }
                                return LRESULT(0);
                            }
                            ShortcutActionId::Copy => {
                                if ctx.state.copy_selected_region() {
                                    ctx.state.status_banner = Some("Copied selected item".into());
                                    ctx.needs_render = true;
                                }
                                return LRESULT(0);
                            }
                            ShortcutActionId::Paste => {
                                let clips_before = ctx.state.doc.timeline.clips.len();
                                if ctx.state.paste_copied_region() {
                                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                                    if ctx.state.doc.timeline.clips.len() != clips_before {
                                        spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                                    }
                                    ctx.layout_dirty = true;
                                    ctx.needs_render = true;
                                }
                                return LRESULT(0);
                            }
                            ShortcutActionId::PlayPause => {
                                toggle_play_pause(ctx);
                                return LRESULT(0);
                            }
                        }
                    }
                }
                if ctrl && !alt && vk == 0x53 /* S save / Ctrl+Shift+S save as */ {
                    let _ = save_project_atomic(ctx, shift);
                    return LRESULT(0);
                } else if ctrl && vk == 0x4F /* O open */ {
                    guard_or_run_destructive_action(hwnd, ctx, PendingUnsavedAction::Open(None));
                    return LRESULT(0);
                } else if ctrl && vk == 0x5A /* Z */ {
                    let clips_before = ctx.state.doc.timeline.clips.len();
                    let tracks_before = ctx.state.doc.audio_tracks.len();
                    let cam_before: Vec<(Option<String>, Option<String>)> = ctx
                        .state
                        .doc
                        .assets
                        .iter()
                        .map(|a| {
                            (
                                a.camera_track.as_ref().map(|c| c.source_path.clone()),
                                a.camera_track
                                    .as_ref()
                                    .and_then(|c| c.active_override_audio_path().map(ToOwned::to_owned)),
                            )
                        })
                        .collect();
                    if shift {
                        let _ = ctx.state.redo();
                    } else {
                        let _ = ctx.state.undo();
                    }
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                    let cam_after: Vec<(Option<String>, Option<String>)> = ctx
                        .state
                        .doc
                        .assets
                        .iter()
                        .map(|a| {
                            (
                                a.camera_track.as_ref().map(|c| c.source_path.clone()),
                                a.camera_track
                                    .as_ref()
                                    .and_then(|c| c.active_override_audio_path().map(ToOwned::to_owned)),
                            )
                        })
                        .collect();
                    if ctx.state.doc.timeline.clips.len() != clips_before
                        || ctx.state.doc.audio_tracks.len() != tracks_before
                        || cam_after != cam_before
                    {
                        ctx.gpu.reset_compositor_session();
                        ctx.cam_sidebar_path = None;
                        spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                    }
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                    return LRESULT(0);
                } else if ctrl && vk == 0x59 /* Y */ {
                    let clips_before = ctx.state.doc.timeline.clips.len();
                    let tracks_before = ctx.state.doc.audio_tracks.len();
                    let cam_before: Vec<(Option<String>, Option<String>)> = ctx
                        .state
                        .doc
                        .assets
                        .iter()
                        .map(|a| {
                            (
                                a.camera_track.as_ref().map(|c| c.source_path.clone()),
                                a.camera_track
                                    .as_ref()
                                    .and_then(|c| c.active_override_audio_path().map(ToOwned::to_owned)),
                            )
                        })
                        .collect();
                    let _ = ctx.state.redo();
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                    let cam_after: Vec<(Option<String>, Option<String>)> = ctx
                        .state
                        .doc
                        .assets
                        .iter()
                        .map(|a| {
                            (
                                a.camera_track.as_ref().map(|c| c.source_path.clone()),
                                a.camera_track
                                    .as_ref()
                                    .and_then(|c| c.active_override_audio_path().map(ToOwned::to_owned)),
                            )
                        })
                        .collect();
                    if ctx.state.doc.timeline.clips.len() != clips_before
                        || ctx.state.doc.audio_tracks.len() != tracks_before
                        || cam_after != cam_before
                    {
                        ctx.gpu.reset_compositor_session();
                        ctx.cam_sidebar_path = None;
                        spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                    }
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                    return LRESULT(0);
                } else if vk == VK_ESCAPE.0 {
                    let _ = ctx.state.dismiss_hover_tooltip(Instant::now(), false);
                    if let Some(ActiveDrag::LayoutBoundary { orig_doc, .. }) =
                        ctx.state.active_drag.take()
                    {
                        ctx.state.doc = *orig_doc;
                        ctx.state.sync_cached_fields_from_doc();
                        ctx.state.scene_dirty = true;
                        unsafe {
                            let _ = ReleaseCapture();
                        }
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                    if ctx.rec_countdown_pending.is_some() {
                        cancel_countdown(ctx);
                        return LRESULT(0);
                    }
                    if ctx.state.voiceover_recording {
                        cancel_voiceover_take(ctx);
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                    if ctx.state.voiceover_bar_open {
                        ctx.state.voiceover_bar_open = false;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                    if ctx.state.focused_input == Some(InputFocusTarget::InsertedClipEditText) {
                        if let Some(cid) = ctx.state.selected_inserted_clip_id.as_deref() {
                            if let Some(orig) = ctx
                                .state
                                .doc
                                .timeline
                                .clips
                                .iter()
                                .find(|c| c.id == cid)
                                .and_then(|c| c.inserted_speech.as_ref())
                                .map(|m| m.text.clone())
                            {
                                ctx.state.inserted_clip_edit_text = orig;
                            }
                        }
                        ctx.state.focused_input = None;
                        ctx.state.inline_caret_char = 0;
                        ctx.state.inline_sel_anchor_char = None;
                        ctx.input_all_selected = false;
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        ctx.uia_deferred = true;
                        return LRESULT(0);
                    }
                    if ctx.state.transcript_insert_open {
                        ctx.state
                            .apply_panel_action(InspectorControlAction::CloseTranscriptInsertCard);
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        ctx.uia_deferred = true;
                        return LRESULT(0);
                    }
                    if ctx.state.color_picker.is_some() {
                        ctx.state.commit_and_close_color_picker();
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                    if ctx.state.help_popover_open {
                        ctx.state.help_popover_open = false;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                    if ctx.state.auto_enhance_popover_open {
                        ctx.state.auto_enhance_popover_open = false;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                    if ctx.state.layout_change_popover_open {
                        ctx.state.layout_change_popover_open = false;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                    if ctx.state.audio_popover_open {
                        ctx.state.audio_popover_open = false;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                    if let Some(InputFocusTarget::EditClipCropField(field)) = ctx.state.focused_input {
                        ctx.state.commit_edit_clip_crop_px_field(field);
                        ctx.state.focused_input = None;
                        ctx.input_all_selected = false;
                    } else if ctx.state.focused_input == Some(InputFocusTarget::TranscriptWordEdit) {
                        ctx.state.focused_input = None;
                        ctx.input_all_selected = false;
                    } else if ctx.state.dialog == ActiveDialog::Export && ctx.state.export_is_busy() {
                        // Never close an in-flight export modal via Escape (`EXP-5`).
                        return LRESULT(0);
                    } else if ctx.state.dialog == ActiveDialog::UnsavedChanges {
                        ctx.state.pending_unsaved_action = None;
                        ctx.state.dialog = ActiveDialog::None;
                    } else if ctx.state.dialog == ActiveDialog::Shortcuts {
                        ctx.state.shortcuts_draft = None;
                        ctx.state.capturing_shortcut = None;
                        ctx.state.shortcut_conflict_error = None;
                        ctx.state.shortcut_pending_swap = None;
                        ctx.state.dialog = ActiveDialog::None;
                        ctx.state.dialog_scroll_y = 0.0;
                    } else if ctx.state.dialog != ActiveDialog::None {
                        if ctx.state.dialog == ActiveDialog::Export {
                            ctx.state.reset_export_modal_state();
                        }
                        if matches!(
                            ctx.state.dialog,
                            ActiveDialog::EditClip | ActiveDialog::AvatarScriptStudio
                        ) {
                            ctx.gpu.clear_edit_clip_preview();
                        }
                        ctx.state.edit_clip_playing = false;
                        ctx.state.avatar_studio_playing = false;
                        ctx.state.focused_input = None;
                        ctx.state.dialog = ActiveDialog::None;
                        ctx.state.dialog_scroll_y = 0.0;
                        ctx.state.settings_provider_detail_open = false;
                        ctx.state.capturing_shortcut = None;
                    } else if ctx.state.clip_picker_open {
                        ctx.state.clip_picker_open = false;
                    } else if ctx.state.app_menu_open {
                        ctx.state.app_menu_open = false;
                        ctx.state.app_menu_lang_open = false;
                    } else if ctx.state.presets_menu_open {
                        ctx.state.presets_menu_open = false;
                        ctx.state.preset_confirm_delete_id = None;
                    } else if ctx.state.selected_id.is_some() {
                        ctx.state.selected_id = None;
                    }
                    ctx.needs_render = true;
                    return LRESULT(0);
                } else if vk == VK_DELETE.0
                    && matches!(
                        ctx.state.focused_input,
                        Some(InputFocusTarget::TranscriptInsertText)
                            | Some(InputFocusTarget::InsertedClipEditText)
                    )
                {
                    return LRESULT(0);
                } else if (vk == VK_DELETE.0 || vk == VK_BACK.0) && ctx.state.focused_input.is_none() {
                    if let Some(scid) = ctx.state.selected_inserted_clip_id.clone() {
                        handle_ui_hit(
                            hwnd,
                            ctx,
                            UiControlHit::PanelControl(
                                InspectorControlAction::DeleteInsertedSpeechClip(scid),
                            ),
                        );
                        return LRESULT(0);
                    }
                    let clips_before = ctx.state.doc.timeline.clips.len();
                    let sel_layout_id = ctx.state.selected_id.as_deref().and_then(|sel| {
                        let runs = openscreen_core::layout_regions::layout_runs(&ctx.state.doc);
                        runs.iter()
                            .enumerate()
                            .find(|(idx, r)| *idx > 0 && r.ids.iter().any(|x| x == sel))
                            .map(|(_, r)| r.ids[0].clone())
                    });
                    if let Some(seg_id) = sel_layout_id {
                        ctx.state
                            .apply_panel_action(InspectorControlAction::RemoveLayoutChange(seg_id));
                    } else if ctx.state.facet == InspectorFacet::Transcript
                        && (!ctx.state.transcript_prose_selected_ids.is_empty()
                            || ctx.state.selected_transcript_word_id.is_some())
                    {
                        ctx.state.apply_panel_action(
                            InspectorControlAction::CutSelectedTranscriptWords {
                                backward: vk == VK_BACK.0,
                            },
                        );
                    } else {
                        ctx.state
                            .apply_panel_action(InspectorControlAction::DeleteSelectedRegion);
                    }
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                    if ctx.state.doc.timeline.clips.len() != clips_before {
                        if ctx.state.doc.timeline.clips.is_empty() {
                            ctx.gpu.reset_compositor_session();
                        }
                        spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                    }
                    ctx.audio_clock.request_seek(ctx.state.timeline_sec);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    return LRESULT(0);
                } else if vk == VK_LEFT.0 || vk == VK_RIGHT.0 {
                    // When a LayoutLane segment (`index > 0`) is selected, ArrowLeft/ArrowRight
                    // nudges its start boundary (`±0.1 s`, `±1.0 s` with Shift — matching `LayoutLane.tsx:62-70`).
                    if ctx.state.focused_input.is_none() {
                        if let Some(sel) = ctx.state.selected_id.clone() {
                            let runs = openscreen_core::layout_regions::layout_runs(&ctx.state.doc);
                            if let Some((_, run)) = runs
                                .iter()
                                .enumerate()
                                .find(|(idx, r)| *idx > 0 && r.ids.iter().any(|x| x == &sel))
                            {
                                let step = if shift { 1.0 } else { 0.1 };
                                let dir = if vk == VK_RIGHT.0 { 1.0 } else { -1.0 };
                                let prev = ctx.state.doc.clone();
                                let next = openscreen_core::layout_regions::move_layout_boundary(
                                    &ctx.state.doc,
                                    &run.ids[0],
                                    run.start + dir * step,
                                );
                                if next != prev {
                                    ctx.state.doc = next;
                                    ctx.state.history.push_snapshot("Move layout boundary", prev);
                                    ctx.state.dirty = true;
                                    ctx.state.scene_dirty = true;
                                    ctx.layout_dirty = true;
                                    ctx.needs_render = true;
                                }
                                return LRESULT(0);
                            }
                        } else if ctx.state.mode == EditorWorkspaceMode::Edit
                            && ctx.state.facet == InspectorFacet::Transcript
                            && ctx.state.transcript_subtab
                                == crate::ui_model::TranscriptSubtab::Transcript
                            && ctx.state.selected_transcript_word_id.is_some()
                        {
                            let dir = if vk == VK_RIGHT.0 { 1 } else { -1 };
                            if let Some(sec) = ctx.state.navigate_transcript_caret(dir, shift) {
                                if !shift {
                                    seek_timeline_lock_free(ctx, sec);
                                }
                                ctx.layout_dirty = true;
                                ctx.needs_render = true;
                                ctx.uia_deferred = true;
                                return LRESULT(0);
                            }
                        }
                    }
                    let delta = if vk == VK_RIGHT.0 { 0.2 } else { -0.2 };
                    let dur = raw_timeline_duration_sec(&ctx.state.doc).max(1.0);
                    let next = (ctx.state.timeline_sec + delta).clamp(0.0, dur);
                    seek_timeline_lock_free(ctx, next);
                    ctx.needs_render = true;
                    return LRESULT(0);
                }
            }
            WM_MOUSEMOVE => {
                if !ctx.editor_tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    ctx.editor_tracking_mouse = true;
                }
                // Safety guard: if a drag lost its `WM_LBUTTONUP` (e.g. external window capture
                // steal or synthesized mouse sequence) and `MK_LBUTTON` (`0x0001`) is no longer
                // held, finalize the drag immediately so `active_drag` never stays wedged.
                if ctx.state.active_drag.is_some() && (wparam.0 & 0x0001) == 0 {
                    finish_active_drag(ctx, hwnd, true);
                }
                let (x, y) = logical_coords(hwnd, lparam);
                ctx.state.hover_point = Some((x, y));
                let _ = ensure_cached_layout(ctx, hwnd);
                let (next_cur, next_tip) = {
                    let layout = &ctx.cached_layout.as_ref().expect("layout").3;
                    (
                        resolve_editor_cursor(&ctx.state, layout, x, y),
                        crate::ui_model::resolve_editor_tooltip(&ctx.state, layout, x, y),
                    )
                };
                if next_cur != ctx.current_cursor {
                    ctx.current_cursor = next_cur;
                    apply_native_cursor(next_cur);
                }
                if ctx.state.update_hover_tooltip(next_tip, Instant::now()) {
                    ctx.needs_render = true;
                }
                if ctx.state.open_dropdown.is_some() {
                    let (win_w, win_h) = {
                        let layout = &ctx.cached_layout.as_ref().expect("layout").3;
                        (layout.width, layout.height)
                    };
                    if let Some(dd) = ctx.state.open_dropdown.as_mut() {
                        let hit_idx = dd.hit_test(win_w, win_h, x, y);
                        if hit_idx != dd.hovered_idx {
                            dd.hovered_idx = hit_idx;
                            ctx.needs_render = true;
                        }
                    }
                    return LRESULT(0);
                }
                // Ultra-fast zero-allocation path for timeline scrubbing (0 clones, 0 layout rebuilds, 0 mutex locks!).
                if matches!(ctx.state.active_drag, Some(ActiveDrag::TimelineScrub)) {
                    let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                    let sec = {
                        let layout = &ctx.cached_layout.as_ref().expect("layout").3;
                        scrub_sec_from_x(&ctx.state, layout, x)
                    };
                    seek_timeline_lock_free(ctx, sec);
                    ctx.last_scrub_mouse_instant = Some(Instant::now());
                    if let Some((_, _, _, ref layout)) = ctx.cached_layout {
                        ctx.gpu
                            .submit_async_video_target(&ctx.state, layout, scale, false);
                    }
                    ctx.needs_render = true;
                    return LRESULT(0);
                }
                if let Some(drag) = ctx.state.active_drag.clone() {
                    let layout = ctx.cached_layout.as_ref().expect("layout").3.clone();
                    let dur = raw_timeline_duration_sec(&ctx.state.doc).max(1.0);
                    let vis_span = (dur / (ctx.state.timeline_zoom.max(1.0) as f64)).max(0.25);
                    let track_w = layout.scrub_track.width.max(1.0);
                    let dir = if layout.rtl { -1.0_f64 } else { 1.0_f64 };
                    match drag {
                        ActiveDrag::TimelineScrub => {}
                        ActiveDrag::TimelineNav {
                            mode,
                            anchor_x,
                            orig_zoom,
                            orig_scroll_x,
                        } => {
                            let orig_vis_span = (dur / (orig_zoom.max(1.0) as f64)).max(0.25);
                            let orig_end = (orig_scroll_x as f64 + orig_vis_span).min(dur);
                            let min_span = (dur / 12.0).max(0.25).min(dur);
                            let dx_sec = ((x - anchor_x) as f64 / track_w as f64) * dur * dir;
                            match mode {
                                crate::ui_model::TimelineNavDragMode::Pan => {
                                    let max_s = (dur - orig_vis_span).max(0.0);
                                    ctx.state.timeline_scroll_x =
                                        (orig_scroll_x as f64 + dx_sec).clamp(0.0, max_s) as f32;
                                }
                                crate::ui_model::TimelineNavDragMode::ResizeLeft => {
                                    let new_start = (orig_scroll_x as f64 + dx_sec)
                                        .clamp(0.0, (orig_end - min_span).max(0.0));
                                    let new_span = (orig_end - new_start).clamp(min_span, dur);
                                    ctx.state.timeline_zoom =
                                        (dur / new_span).clamp(1.0, 12.0) as f32;
                                    ctx.state.timeline_scroll_x = new_start as f32;
                                }
                                crate::ui_model::TimelineNavDragMode::ResizeRight => {
                                    let new_end = (orig_end + dx_sec)
                                        .clamp((orig_scroll_x as f64 + min_span).min(dur), dur);
                                    let new_span =
                                        (new_end - orig_scroll_x as f64).clamp(min_span, dur);
                                    ctx.state.timeline_zoom =
                                        (dur / new_span).clamp(1.0, 12.0) as f32;
                                    let max_s = (dur - new_span).max(0.0);
                                    ctx.state.timeline_scroll_x =
                                        (orig_scroll_x as f64).clamp(0.0, max_s) as f32;
                                }
                            }
                            ctx.layout_dirty = true;
                        }
                        ActiveDrag::LayoutBoundary {
                            ref segment_id,
                            ref orig_doc,
                            ..
                        } => {
                            let mut time = scrub_sec_from_x(&ctx.state, &layout, x);
                            let px_per_sec = track_w as f64 / vis_span.max(0.01);
                            // 6-screen-pixel snap to clip boundaries (matching `LayoutLane.tsx:92-94`)
                            for c in &orig_doc.timeline.clips {
                                for edge in [c.timeline_start_sec, c.timeline_end_sec] {
                                    if (edge - time).abs() * px_per_sec < 6.0 {
                                        time = edge;
                                        break;
                                    }
                                }
                            }
                            let next = openscreen_core::layout_regions::move_layout_boundary(
                                orig_doc,
                                segment_id,
                                time,
                            );
                            if next != ctx.state.doc {
                                ctx.state.doc = next;
                                ctx.state.scene_dirty = true;
                                ctx.layout_dirty = true;
                            }
                        }
                        ActiveDrag::Slider { index } => {
                            if let Some(ctrl) = layout.inspector_controls.get(index) {
                                if let Some(act) =
                                    slider_action_for_state(&ctx.state, ctrl.rect, x, &ctrl.action)
                                {
                                    ctx.state.apply_panel_action(act.clone());
                                    ctx.layout_dirty = true;
                                    if matches!(act, InspectorControlAction::SetOutputGain(_)) {
                                        if let Ok(mut g) = ctx.audio.try_lock() {
                                            g.output_gain_linear =
                                                (ctx.state.output_gain_pct / 100.0).clamp(0.0, 4.0);
                                        }
                                    }
                                }
                            }
                        }
                        ActiveDrag::DialogSlider { index } => {
                            if let Some(ctrl) = layout.dialog_controls.get(index) {
                                if let Some(act) =
                                    slider_action_for_state(&ctx.state, ctrl.rect, x, &ctrl.action)
                                {
                                    ctx.state.apply_panel_action(act);
                                    ctx.layout_dirty = true;
                                }
                            }
                        }
                        ActiveDrag::TimelinePillMove {
                            ref id,
                            kind,
                            anchor_x,
                            orig_start_sec,
                            orig_end_sec,
                        } => {
                            let dt = ((x - anchor_x) as f64 / track_w as f64) * vis_span * dir;
                            let span = (orig_end_sec - orig_start_sec).max(0.2);
                            let new_s = (orig_start_sec + dt).clamp(0.0, (dur - span).max(0.0));
                            apply_pill_span(&mut ctx.state, id, kind, new_s, new_s + span);
                            ctx.layout_dirty = true;
                        }
                        ActiveDrag::TimelinePillResizeLeft {
                            ref id,
                            kind,
                            orig_start_sec,
                            orig_end_sec,
                        } => {
                            let sec = scrub_sec_from_x(&ctx.state, &layout, x);
                            let _ = orig_start_sec;
                            let new_s = sec.clamp(0.0, (orig_end_sec - 0.2).max(0.0));
                            apply_pill_span(&mut ctx.state, id, kind, new_s, orig_end_sec);
                        }
                        ActiveDrag::TimelinePillResizeRight {
                            ref id,
                            kind,
                            orig_start_sec,
                            orig_end_sec,
                        } => {
                            let sec = scrub_sec_from_x(&ctx.state, &layout, x);
                            let _ = orig_end_sec;
                            let min_e = orig_start_sec + 0.2;
                            let new_e = sec.clamp(min_e, dur.max(min_e));
                            apply_pill_span(&mut ctx.state, id, kind, orig_start_sec, new_e);
                        }
                        ActiveDrag::TimelineAudioSlip {
                            ref id,
                            anchor_x,
                            orig_offset_ms,
                            duration_sec,
                        } => {
                            let dt_ms = (((x - anchor_x) as f64 / track_w as f64) * vis_span * dir * 1000.0).round() as i64;
                            if let Some(tr) = ctx.state.doc.audio_tracks.iter_mut().find(|a| a.id == *id) {
                                let span_ms = (tr.end_ms - tr.start_ms).max(0.0) as i64;
                                let max_off = ((duration_sec * 1000.0).round() as i64 - span_ms).max(0);
                                let next_off = (orig_offset_ms - dt_ms).clamp(0, max_off) as u64;
                                tr.offset_ms = next_off;
                                ctx.state.dirty = true;
                                ctx.state.scene_dirty = true;
                                ctx.layout_dirty = true;
                            }
                            sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                        }
                        ActiveDrag::EditClipCrop {
                            handle,
                            anchor_x,
                            anchor_y,
                            orig_crop,
                            preview_rect,
                        } => {
                            let dx = (x - anchor_x) / preview_rect.width.max(1.0);
                            let dy = (y - anchor_y) / preview_rect.height.max(1.0);
                            let pa = preview_rect.width / preview_rect.height.max(1.0);
                            let next = apply_crop_drag(
                                orig_crop,
                                handle,
                                dx,
                                dy,
                                ctx.state.edit_clip_crop_ratio,
                                pa,
                            );
                            ctx.state.edit_clip_crop_x = next[0];
                            ctx.state.edit_clip_crop_y = next[1];
                            ctx.state.edit_clip_crop_w = next[2];
                            ctx.state.edit_clip_crop_h = next[3];
                        }
                        ActiveDrag::EditClipTrim { handle, track_rect } => {
                            let orig = ctx.state.edit_clip_orig_dur_sec.max(0.5);
                            let frac = ((x - track_rect.x) / track_rect.width.max(1.0)).clamp(0.0, 1.0) as f64;
                            let sec = frac * orig;
                            match handle {
                                EditClipTrimHandle::Start => {
                                    ctx.state.apply_panel_action(InspectorControlAction::EditClipSetStart(sec));
                                    ctx.state.edit_clip_playhead_sec = ctx.state.edit_clip_source_start_sec;
                                }
                                EditClipTrimHandle::End => {
                                    ctx.state.apply_panel_action(InspectorControlAction::EditClipSetEnd(sec));
                                    ctx.state.edit_clip_playhead_sec = ctx.state.edit_clip_source_end_sec;
                                }
                                EditClipTrimHandle::Playhead => {
                                    ctx.state.apply_panel_action(InspectorControlAction::EditClipSetPlayhead(sec));
                                }
                            }
                            let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                            ctx.gpu
                                .submit_async_video_target(&ctx.state, &layout, scale, false);
                        }
                        ActiveDrag::AvatarStudioDrag {
                            cue_idx,
                            track_rect,
                            scale_dur_sec,
                            grab_offset_sec,
                        } => {
                            let scale_dur = scale_dur_sec.max(1.0);
                            let frac =
                                ((x - track_rect.x) / track_rect.width.max(1.0)).clamp(0.0, 1.0)
                                    as f64;
                            let ptr_sec = frac * scale_dur;
                            if let Some(ci) = cue_idx {
                                let desired = (ptr_sec - grab_offset_sec).max(0.0);
                                if let Some(new_idx) =
                                    ctx.state.avatar_studio_move_cue(ci, desired)
                                {
                                    ctx.state.active_drag = Some(ActiveDrag::AvatarStudioDrag {
                                        cue_idx: Some(new_idx),
                                        track_rect,
                                        scale_dur_sec,
                                        grab_offset_sec,
                                    });
                                    ctx.layout_dirty = true;
                                }
                            } else {
                                ctx.state.avatar_studio_playhead_sec = ptr_sec;
                            }
                            let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                            ctx.gpu
                                .submit_async_video_target(&ctx.state, &layout, scale, false);
                        }
                        ActiveDrag::WebcamFraming {
                            handle,
                            anchor_x,
                            anchor_y,
                            orig_size,
                            orig_pan,
                            box_rect,
                        } => {
                            let dx = (x - anchor_x) / box_rect.width.max(1.0);
                            let dy = (y - anchor_y) / box_rect.height.max(1.0);
                            let (next_size, next_pan) =
                                apply_webcam_framing_drag(orig_size, orig_pan, handle, dx, dy);
                            ctx.state.cam_crop_size = next_size;
                            ctx.state.cam_crop_pan_x = next_pan[0];
                            ctx.state.cam_crop_pan_y = next_pan[1];
                            ctx.state.sync_camera_to_doc();
                        }
                        ActiveDrag::ZoomFocus {
                            ref id,
                            viewport_rect,
                        } => {
                            let cx = ((x - viewport_rect.x) / viewport_rect.width.max(1.0))
                                .clamp(0.05, 0.95) as f64;
                            let cy = ((y - viewport_rect.y) / viewport_rect.height.max(1.0))
                                .clamp(0.05, 0.95) as f64;
                            if let Some(z) =
                                ctx.state.doc.zoom_ranges.iter_mut().find(|z| z.id == *id)
                            {
                                z.focus.cx = cx;
                                z.focus.cy = cy;
                                ctx.state.dirty = true;
                                ctx.state.scene_dirty = true;
                            }
                        }
                        ActiveDrag::MediaCardDrag {
                            ref asset_id,
                            anchor_x,
                            anchor_y,
                            ..
                        } => {
                            ctx.state.active_drag = Some(ActiveDrag::MediaCardDrag {
                                asset_id: asset_id.clone(),
                                anchor_x,
                                anchor_y,
                                cur_x: x,
                                cur_y: y,
                            });
                        }
                        ActiveDrag::TranscriptProseSelect {
                            ref anchor_word_id,
                            anchor_word_sec,
                            anchor_x,
                            anchor_y,
                            dragged,
                        } => {
                            if let Some((target_wid, _, _)) =
                                crate::ui_model::nearest_transcript_word(&layout, x, y)
                            {
                                let now_dragged = dragged
                                    || (x - anchor_x).hypot(y - anchor_y) > 4.0
                                    || target_wid != *anchor_word_id;
                                let ordered =
                                    crate::ui_model::ordered_transcript_word_ids(&layout);
                                if let (Some(i0), Some(i1)) = (
                                    ordered.iter().position(|w| w == anchor_word_id),
                                    ordered.iter().position(|w| w == &target_wid),
                                ) {
                                    let (lo, hi) = if i0 <= i1 { (i0, i1) } else { (i1, i0) };
                                    let next_sel = ordered[lo..=hi].to_vec();
                                    if next_sel != ctx.state.transcript_prose_selected_ids
                                        || ctx.state.selected_transcript_word_id.as_deref()
                                            != Some(target_wid.as_str())
                                    {
                                        ctx.state.transcript_prose_selected_ids = next_sel;
                                        ctx.state.selected_transcript_word_id =
                                            Some(target_wid.clone());
                                        ctx.layout_dirty = true;
                                    }
                                }
                                ctx.state.active_drag = Some(ActiveDrag::TranscriptProseSelect {
                                    anchor_word_id: anchor_word_id.clone(),
                                    anchor_word_sec,
                                    anchor_x,
                                    anchor_y,
                                    dragged: now_dragged,
                                });
                            }
                        }
                        ActiveDrag::InlineTextSelect { editing_existing } => {
                            let segs = inline_draft_segments(&layout, editing_existing);
                            if !segs.is_empty() {
                                let picked = segs
                                    .iter()
                                    .find(|(r, _, _, _)| r.contains(x, y))
                                    .or_else(|| {
                                        segs.iter().min_by(|(ra, _, _, _), (rb, _, _, _)| {
                                            let dya = (y - (ra.y + ra.height * 0.5)).abs();
                                            let dyb = (y - (rb.y + rb.height * 0.5)).abs();
                                            dya.total_cmp(&dyb)
                                        })
                                    });
                                if let Some(&(rect, lbl, cs, _)) = picked {
                                    let target_char =
                                        crate::ui_model::hit_test_inline_char_in_segment(
                                            lbl, rect, cs, x,
                                        );
                                    ctx.state.inline_set_caret(target_char, true);
                                    ctx.layout_dirty = true;
                                }
                            }
                        }
                        ActiveDrag::TextInputSelect(geom) => {
                            let spec = EditorPilotState::text_input_spec(geom.target);
                            let raw = ctx.state.text_buffer_for(geom.target).unwrap_or_default();
                            let disp = if spec.secret_mask {
                                "•".repeat(raw.chars().count())
                            } else {
                                raw
                            };
                            let cidx = ctx.gpu.hit_test_text_box(
                                &disp,
                                &ctx.state.locale,
                                geom,
                                x,
                                y,
                            );
                            ctx.state.text_set_caret(cidx, true);
                        }
                        ActiveDrag::ChatResize => {
                            let new_w = if layout.rtl { layout.width - x } else { x };
                            ctx.state.chat_panel_width = new_w.clamp(280.0, 560.0);
                            ctx.layout_dirty = true;
                        }
                        ActiveDrag::ColorPickerSv => {
                            if let Some(ref mut cp) = ctx.state.color_picker {
                                let g = cp.geometry(layout.width, layout.height, layout.rtl);
                                let sat =
                                    ((x - g.sv_rect.x) / g.sv_rect.width.max(1.0)).clamp(0.0, 1.0);
                                let val = (1.0 - (y - g.sv_rect.y) / g.sv_rect.height.max(1.0))
                                    .clamp(0.0, 1.0);
                                cp.set_sv(sat, val);
                                ctx.state.apply_color_picker_live();
                                ctx.layout_dirty = true;
                            }
                        }
                        ActiveDrag::ColorPickerHue => {
                            if let Some(ref mut cp) = ctx.state.color_picker {
                                let g = cp.geometry(layout.width, layout.height, layout.rtl);
                                let hue = ((x - g.hue_rect.x) / g.hue_rect.width.max(1.0))
                                    .clamp(0.0, 1.0)
                                    * 359.9;
                                cp.set_hue(hue);
                                ctx.state.apply_color_picker_live();
                                ctx.layout_dirty = true;
                            }
                        }
                        ActiveDrag::ClipReorder {
                            ref clip_id,
                            orig_index,
                            ..
                        } => {
                            let mut clip_pills: Vec<_> = layout
                                .pills
                                .iter()
                                .filter(|p| p.kind == TimelinePillKind::Clip)
                                .collect();
                            if layout.rtl {
                                clip_pills.sort_by(|a, b| {
                                    b.rect
                                        .x
                                        .partial_cmp(&a.rect.x)
                                        .unwrap_or(std::cmp::Ordering::Equal)
                                });
                            } else {
                                clip_pills.sort_by(|a, b| {
                                    a.rect
                                        .x
                                        .partial_cmp(&b.rect.x)
                                        .unwrap_or(std::cmp::Ordering::Equal)
                                });
                            }
                            let mut target_index = clip_pills.len();
                            for (i, cp) in clip_pills.iter().enumerate() {
                                let mid = cp.rect.x + cp.rect.width * 0.5;
                                let before = if layout.rtl { x > mid } else { x < mid };
                                if before {
                                    target_index = i;
                                    break;
                                }
                            }
                            ctx.state.active_drag = Some(ActiveDrag::ClipReorder {
                                clip_id: clip_id.clone(),
                                orig_index,
                                target_index,
                                cur_x: x,
                            });
                        }
                    }
                    ctx.needs_render = true;
                } else if ctx.state.mode == EditorWorkspaceMode::Edit
                    && ctx.state.facet == InspectorFacet::Transcript
                    && ctx.state.transcript_subtab == crate::ui_model::TranscriptSubtab::Transcript
                    && ctx
                        .cached_layout
                        .as_ref()
                        .is_some_and(|(_, _, _, l)| l.inspector_body_rect.contains(x, y))
                {
                    let hov_word = ctx.cached_layout.as_ref().and_then(|(_, _, _, l)| {
                        l.inspector_controls.iter().rev().find_map(|c| {
                            if c.rect.contains(x, y) {
                                match &c.action {
                                    InspectorControlAction::SelectTranscriptWord(wid, _)
                                    | InspectorControlAction::RestoreTrimmedWord(wid)
                                    | InspectorControlAction::RevertEditedWord(wid) => {
                                        Some(wid.clone())
                                    }
                                    _ => None,
                                }
                            } else {
                                None
                            }
                        })
                    });
                    if hov_word != ctx.state.transcript_hovered_word_id {
                        ctx.state.transcript_hovered_word_id = hov_word;
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                    }
                } else if ctx.state.transcript_hovered_word_id.is_some() {
                    ctx.state.transcript_hovered_word_id = None;
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                ctx.editor_tracking_mouse = false;
                ctx.state.hover_point = None;
                if ctx.state.dismiss_hover_tooltip(Instant::now(), false) {
                    ctx.needs_render = true;
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let _ = ctx.state.dismiss_hover_tooltip(Instant::now(), false);
                let delta_lines = (((wparam.0 >> 16) as u16) as i16) as f32 / 120.0;
                let low_flags = (wparam.0 & 0xffff) as u32;
                let mut pt = POINT {
                    x: (lparam.0 & 0xffff) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xffff) as i16 as i32,
                };
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut pt);
                }
                let scale = window_dpi(hwnd) / 96.0;
                let (x, y) = (pt.x as f32 / scale, pt.y as f32 / scale);
                let layout = ensure_cached_layout(ctx, hwnd).clone();
                if ctx.state.open_dropdown.is_some() {
                    let in_panel = ctx
                        .state
                        .open_dropdown
                        .as_ref()
                        .is_some_and(|dd| dd.panel_rect(layout.width, layout.height).contains(x, y));
                    if in_panel {
                        if let Some(dd) = ctx.state.open_dropdown.as_mut() {
                            dd.scroll_by(-delta_lines * 36.0);
                        }
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                    }
                    return LRESULT(0);
                }
                let mut mutated = false;
                if ctx.state.dialog != ActiveDialog::None
                    && layout.dialog_panel.is_some_and(|r| r.contains(x, y))
                {
                    if let Some(body_r) = layout.dialog_body_rect {
                        let max_scroll = (layout.dialog_content_height - body_r.height).max(0.0);
                        let next =
                            (ctx.state.dialog_scroll_y - delta_lines * 42.0).clamp(0.0, max_scroll);
                        if (next - ctx.state.dialog_scroll_y).abs() > 0.01 {
                            ctx.state.dialog_scroll_y = next;
                            mutated = true;
                        }
                    }
                } else if ctx.state.app_menu_open
                    && ctx.state.app_menu_lang_open
                    && layout.app_menu_panel.is_some_and(|r| r.contains(x, y))
                {
                    let next = (ctx.state.app_menu_lang_scroll - delta_lines * 2.0).clamp(0.0, 11.0);
                    if (next - ctx.state.app_menu_lang_scroll).abs() > 0.01 {
                        ctx.state.app_menu_lang_scroll = next;
                        mutated = true;
                    }
                } else if layout.chat_panel.is_some_and(|r| r.contains(x, y)) {
                    let max_scroll =
                        (layout.chat_content_height - layout.chat_messages_rect.height).max(0.0);
                    let next =
                        (ctx.state.chat_scroll_y - delta_lines * 42.0).clamp(0.0, max_scroll);
                    if (next - ctx.state.chat_scroll_y).abs() > 0.01 {
                        ctx.state.chat_scroll_y = next;
                        mutated = true;
                    }
                } else if layout.inspector.width > 0.0 && layout.inspector.contains(x, y) {
                    let max_scroll =
                        (layout.inspector_content_height - layout.inspector_body_rect.height).max(0.0);
                    let next =
                        (ctx.state.inspector_scroll_y - delta_lines * 36.0).clamp(0.0, max_scroll);
                    if (next - ctx.state.inspector_scroll_y).abs() > 0.01 {
                        ctx.state.inspector_scroll_y = next;
                        ctx.last_user_inspector_scroll = Some(Instant::now());
                        mutated = true;
                    }
                } else if layout.timeline_dock.contains(x, y) {
                    let ctrl_down = (low_flags & 0x0008) != 0 || unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                    let shift_down = (low_flags & 0x0004) != 0 || unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                    let dur = raw_timeline_duration_sec(&ctx.state.doc).max(1.0);
                    if ctrl_down {
                        let factor = if delta_lines > 0.0 { 1.15 } else { 1.0 / 1.15 };
                        ctx.state.timeline_zoom = (ctx.state.timeline_zoom * factor).clamp(1.0, 12.0);
                        let vis_span = dur / (ctx.state.timeline_zoom as f64);
                        let max_s = (dur - vis_span).max(0.0) as f32;
                        ctx.state.timeline_scroll_x = ctx.state.timeline_scroll_x.clamp(0.0, max_s);
                        mutated = true;
                    } else if shift_down || ctx.state.timeline_zoom > 1.01 {
                        let vis_span = dur / (ctx.state.timeline_zoom.max(1.0) as f64);
                        let max_s = (dur - vis_span).max(0.0) as f32;
                        ctx.state.timeline_scroll_x =
                            (ctx.state.timeline_scroll_x - delta_lines * 0.8).clamp(0.0, max_s);
                        mutated = true;
                    }
                }
                if mutated {
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    if let Some((hx, hy)) = ctx.state.hover_point {
                        let refreshed = ensure_cached_layout(ctx, hwnd).clone();
                        let next_cur = resolve_editor_cursor(&ctx.state, &refreshed, hx, hy);
                        if next_cur != ctx.current_cursor {
                            ctx.current_cursor = next_cur;
                            apply_native_cursor(next_cur);
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_VSCROLL => {
                let code = (wparam.0 & 0xffff) as u32;
                let layout = ensure_cached_layout(ctx, hwnd).clone();
                if layout.inspector.width > 0.0 {
                    let max_scroll =
                        (layout.inspector_content_height - layout.inspector_body_rect.height).max(0.0);
                    let step = match code {
                        0 /* SB_LINEUP */ => -36.0,
                        1 /* SB_LINEDOWN */ => 36.0,
                        2 /* SB_PAGEUP */ => -180.0,
                        3 /* SB_PAGEDOWN */ => 180.0,
                        _ => 0.0,
                    };
                    if step != 0.0 {
                        let next = (ctx.state.inspector_scroll_y + step).clamp(0.0, max_scroll);
                        if (next - ctx.state.inspector_scroll_y).abs() > 0.01 {
                            ctx.state.inspector_scroll_y = next;
                            ctx.last_user_inspector_scroll = Some(Instant::now());
                            ctx.layout_dirty = true;
                            ctx.needs_render = true;
                            if let Some((hx, hy)) = ctx.state.hover_point {
                                let refreshed = ensure_cached_layout(ctx, hwnd).clone();
                                let next_cur = resolve_editor_cursor(&ctx.state, &refreshed, hx, hy);
                                if next_cur != ctx.current_cursor {
                                    ctx.current_cursor = next_cur;
                                    apply_native_cursor(next_cur);
                                }
                            }
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                finish_active_drag(ctx, hwnd, true);
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                let _ = ctx.state.dismiss_hover_tooltip(Instant::now(), false);
                let (x, y) = logical_coords(hwnd, lparam);
                ctx.layout_dirty = true;
                let layout = current_layout(ctx, hwnd);
                if ctx.state.dialog == ActiveDialog::None {
                    ctx.state.app_menu_open = false;
                    ctx.state.app_menu_lang_open = false;
                    ctx.state.presets_menu_open = false;
                    ctx.state.clip_picker_open = false;
                    ctx.state.layout_change_popover_open = false;
                    if ctx.state.mode == EditorWorkspaceMode::Media {
                        if let Some((asset_id, _, _)) = layout
                            .media_cards
                            .iter()
                            .find(|(_, _, r)| r.contains(x, y))
                        {
                            ctx.state
                                .open_media_card_context_menu(asset_id.clone(), x, y);
                        } else {
                            ctx.state.open_dropdown = None;
                        }
                    } else if let Some(pill) = layout
                        .pills
                        .iter()
                        .rev()
                        .find(|p| pill_expanded_hit(p.rect, p.kind, x, y))
                    {
                        ctx.state
                            .open_timeline_context_menu(pill.id.clone(), pill.kind, x, y);
                    } else {
                        ctx.state.open_dropdown = None;
                    }
                    ctx.needs_render = true;
                }
                return LRESULT(0);
            }
            WM_CAPTURECHANGED => {
                finish_active_drag(ctx, hwnd, false);
                return LRESULT(0);
            }
            WM_CANCELMODE => {
                finish_active_drag(ctx, hwnd, true);
                return LRESULT(0);
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = logical_coords(hwnd, lparam);
                ctx.layout_dirty = true;
                let layout = current_layout(ctx, hwnd);
                // Double-click inside ANY unified `<input>` / `<textarea>` selects the clicked word!
                if let Some(geom) =
                    crate::ui_model::find_editable_text_box_at(&ctx.state, &layout, x, y)
                {
                    let spec = EditorPilotState::text_input_spec(geom.target);
                    let raw = ctx.state.text_buffer_for(geom.target).unwrap_or_default();
                    let disp = if spec.secret_mask {
                        "•".repeat(raw.chars().count())
                    } else {
                        raw
                    };
                    let cidx = ctx
                        .gpu
                        .hit_test_text_box(&disp, &ctx.state.locale, geom, x, y);
                    ctx.state.focus_text_input(geom.target, Some(cidx), false);
                    ctx.state.text_select_word_at(cidx);
                    ctx.last_text_dblclk = Some((geom.target, Instant::now()));
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                    return LRESULT(0);
                }
                // Round 26: Double-click an Idle gap on the Clip Avatar Timeline to insert a new speech cue!
                if ctx.state.dialog == ActiveDialog::AvatarScriptStudio {
                    if let Some(tr) = layout.avatar_studio_track_rect {
                        let lane_y = tr.y + 26.0;
                        let on_pill = layout
                            .avatar_studio_cue_rects
                            .iter()
                            .any(|(_, r)| r.contains(x, y));
                        if tr.contains(x, y) && y >= lane_y && !on_pill {
                            let frac =
                                ((x - tr.x) / tr.width.max(1.0)).clamp(0.0, 1.0) as f64;
                            let clicked_sec = frac * layout.avatar_studio_scale_dur_sec.max(1.0);
                            ctx.state.avatar_studio_add_cue(clicked_sec);
                            ctx.layout_dirty = true;
                            ctx.needs_render = true;
                            ctx.uia_deferred = true;
                            return LRESULT(0);
                        }
                    }
                }
                if ctx.state.mode == EditorWorkspaceMode::Edit
                    && ctx.state.dialog == ActiveDialog::None
                    && ctx.state.open_dropdown.is_none()
                    && !ctx.state.app_menu_open
                    && !ctx.state.presets_menu_open
                    && !ctx.state.audio_popover_open
                    && !ctx.state.auto_enhance_popover_open
                    && !ctx.state.layout_change_popover_open
                    && !ctx.state.clip_picker_open
                {
                    // 1. Transcript double-click:
                    //    - Inside active `InlineInsertDraft` -> selects the clicked word!
                    //    - On normal transcript word -> inline spelling edit (`TranscriptWordEdit`).
                    //    - On purple inserted word (even right after click-1 mini-bar shift) -> selects clicked word!
                    if ctx.state.facet == InspectorFacet::Transcript
                        && ctx.state.transcript_subtab == crate::ui_model::TranscriptSubtab::Transcript
                        && layout.inspector_body_rect.contains(x, y)
                    {
                        if let Some(ctrl) = layout.inspector_controls.iter().find(|c| {
                            c.rect.contains(x, y)
                                && matches!(
                                    c.visual,
                                    crate::ui_model::ControlVisual::InlineInsertDraft {
                                        busy: false,
                                        is_placeholder: false,
                                        ..
                                    }
                                )
                        }) {
                            if let crate::ui_model::ControlVisual::InlineInsertDraft {
                                char_start,
                                ..
                            } = ctrl.visual
                            {
                                let cidx = crate::ui_model::hit_test_inline_char_in_segment(
                                    &ctrl.label,
                                    ctrl.rect,
                                    char_start,
                                    x,
                                );
                                ctx.state.inline_select_word_at(cidx);
                                ctx.input_all_selected = false;
                                ctx.layout_dirty = true;
                                ctx.needs_render = true;
                                ctx.uia_deferred = true;
                                return LRESULT(0);
                            }
                        }
                        if let Some((scid, px, py, clicked_at)) = ctx.last_synth_word_click.take()
                        {
                            if clicked_at.elapsed() <= std::time::Duration::from_millis(650)
                                && (x - px).hypot(y - py) <= 8.0
                                && ctx.state.focused_input
                                    == Some(InputFocusTarget::InsertedClipEditText)
                                && ctx.state.selected_inserted_clip_id.as_deref()
                                    == Some(scid.as_str())
                            {
                                let cidx = ctx.state.inline_caret_char;
                                ctx.state.inline_select_word_at(cidx);
                                ctx.input_all_selected = false;
                                ctx.layout_dirty = true;
                                ctx.needs_render = true;
                                ctx.uia_deferred = true;
                                return LRESULT(0);
                            }
                        }
                        if let Some((idx, ctrl)) = layout
                            .inspector_controls
                            .iter()
                            .enumerate()
                            .find(|(_, c)| {
                                c.rect.contains(x, y)
                                    && matches!(
                                        c.action,
                                        InspectorControlAction::SelectTranscriptWord(_, _)
                                            | InspectorControlAction::SelectInsertedSpeechClip(_)
                                    )
                            })
                        {
                            match &ctrl.action {
                                InspectorControlAction::SelectTranscriptWord(wid, sec) => {
                                    ctx.state.apply_panel_action(
                                        InspectorControlAction::SelectTranscriptWord(
                                            wid.clone(),
                                            *sec,
                                        ),
                                    );
                                    ctx.state.apply_panel_action(
                                        InspectorControlAction::StartEditSelectedWord,
                                    );
                                    ctx.input_all_selected = true;
                                    ctx.layout_dirty = true;
                                    ctx.needs_render = true;
                                    ctx.uia_deferred = true;
                                    return LRESULT(0);
                                }
                                InspectorControlAction::SelectInsertedSpeechClip(scid) => {
                                    if ctx.state.playing {
                                        toggle_play_pause(ctx);
                                    }
                                    if ctx
                                        .state
                                        .click_inserted_speech_word_in_layout(&layout, scid, idx, x)
                                        .is_some()
                                    {
                                        let cidx = ctx.state.inline_caret_char;
                                        ctx.state.inline_select_word_at(cidx);
                                    }
                                    ctx.input_all_selected = false;
                                    ctx.layout_dirty = true;
                                    ctx.needs_render = true;
                                    ctx.uia_deferred = true;
                                    return LRESULT(0);
                                }
                                _ => {}
                            }
                        }
                    }
                    // 2. Timeline Clip pill double-click (outside delete badge) -> Open Edit Clip modal
                    //    (or Inserted Speech Inspector for atomic inserted-speech clips).
                    if let Some(pill) = layout.pills.iter().rev().find(|p| {
                        p.kind == TimelinePillKind::Clip
                            && pill_expanded_hit(p.rect, p.kind, x, y)
                            && !clip_edit_badge_rect(p.rect).is_some_and(|b| b.contains(x, y))
                            && !clip_delete_badge_rect(p.rect, p.selected || p.is_synth_speech)
                                .is_some_and(|b| b.contains(x, y))
                    }) {
                        if pill.is_synth_speech {
                            let _ = ctx.state.begin_inline_edit_inserted_clip(&pill.id);
                        } else {
                            handle_ui_hit(
                                hwnd,
                                ctx,
                                UiControlHit::OpenEditClip(Some(pill.id.clone())),
                            );
                        }
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                }
                // 3. Forward ALL other rapid second clicks (<500 ms) into normal click handling
                // so fast clicks on buttons, toggles, steppers, tabs, and swatches are NEVER swallowed!
                return handle_editor_lbuttondown(hwnd, ctx, lparam);
            }
            WM_LBUTTONDOWN => {
                return handle_editor_lbuttondown(hwnd, ctx, lparam);
            }
            WM_PAINT => {
                let dpi = window_dpi(hwnd);
                let layout = ensure_cached_layout(ctx, hwnd).clone();
                match ctx
                    .gpu
                    .render_to_presenter_with_layout(&ctx.presenter, &ctx.state, &layout, dpi)
                {
                    Ok(()) => {
                        ctx.state.scene_dirty = false;
                        ctx.needs_render = false;
                        let force_uia = ctx.uia_deferred && ctx.state.active_drag.is_none();
                        maybe_sync_editor_uia(ctx, hwnd, &layout, dpi, force_uia);
                    }
                    Err(err) => {
                        eprintln!("[win_shell] render_to_presenter (WM_PAINT) failed: {err:#}");
                    }
                }
            }
            WM_DESTROY => {
                // F3-1: Gracefully stop/cancel any live WGC recording + cursor sampler so wgc-capture never orphans.
                if let Some(cap) = ctx.capture.take() {
                    if let Some(cs) = cap.cursor_sampler {
                        cs.cancel();
                    }
                    cap.process.cancel();
                }
                persist_editor_window_bounds(hwnd, &ctx.state.settings_dir);
                save_notes_window_text(ctx);
                if let Some(nh) = ctx.notes_hwnd.take() {
                    unsafe {
                        let _ = DestroyWindow(nh);
                    }
                }
                let _ = ctx.voiceover_rec.take();
                ctx.mcp_runtime.stop();
                if let Some(mut child) = ctx.whisper_child.take() {
                    let _ = child.kill();
                }
                remove_tray_icon(hwnd);
                unsafe { PostQuitMessage(0) };
                return LRESULT(0);
            }
            _ => {}
        }
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn sanitize_inline_paste(raw: &str) -> String {
    raw.replace("\r\n", " ").replace(['\r', '\n', '\t'], " ")
}

fn inline_draft_segments(
    layout: &crate::ui_model::EditorLayout,
    editing_existing: bool,
) -> Vec<(crate::ui_model::RectF, &str, usize, usize)> {
    layout
        .inspector_controls
        .iter()
        .filter_map(|c| match c.visual {
            crate::ui_model::ControlVisual::InlineInsertDraft {
                busy: false,
                is_placeholder: false,
                editing_existing: ex,
                char_start,
                char_end,
                ..
            } if ex == editing_existing => Some((c.rect, c.label.as_str(), char_start, char_end)),
            _ => None,
        })
        .collect()
}

fn estimate_inline_caret_x(
    seg_text: &str,
    seg_rect: crate::ui_model::RectF,
    rel_char: usize,
) -> f32 {
    let chars: Vec<char> = seg_text.chars().collect();
    let pad = 4.0_f32.min(seg_rect.width * 0.12);
    let inner_x = seg_rect.x + pad;
    let inner_w = (seg_rect.width - pad * 2.0).max(1.0);
    if chars.is_empty() || rel_char == 0 {
        return inner_x;
    }
    let total_adv: f32 = chars
        .iter()
        .copied()
        .map(crate::ui_model::prose_char_advance)
        .sum::<f32>()
        .max(1.0);
    let pre_adv: f32 = chars
        .iter()
        .take(rel_char.min(chars.len()))
        .copied()
        .map(crate::ui_model::prose_char_advance)
        .sum();
    inner_x + (pre_adv / total_adv) * inner_w
}

fn spawn_refresh_llm_models(ctx: &mut EditorWindowCtx) {
    if ctx.state.settings_loading_models {
        return;
    }
    let vault = open_native_vault();
    let env_keys = get_provider_definition(&ctx.state.provider_id)
        .map(|d| d.env_keys)
        .unwrap_or(&[]);
    let draft_key = ctx.state.settings_api_key_draft.trim().to_string();
    let api_key = resolve_provider_api_key(vault.as_ref(), &ctx.state.provider_id, env_keys)
        .ok()
        .and_then(|(s, _)| s)
        .map(|s| s.expose().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| (!draft_key.is_empty()).then_some(draft_key));
    let provider_id = ctx.state.provider_id.clone();
    let base_override = (!ctx.state.llm_base_url.trim().is_empty())
        .then(|| ctx.state.llm_base_url.trim().to_string());
    let ai_arc = Arc::clone(&ctx.ai_job);
    ctx.state.settings_loading_models = true;
    ctx.state.settings_status_line = "Fetching models...".into();
    std::thread::spawn(move || {
        let models = crate::chat_store::list_provider_models(
            &provider_id,
            base_override.as_deref(),
            api_key.as_deref(),
        );
        let count = models.len();
        if let Ok(mut j) = ai_arc.lock() {
            j.llm_models_done = true;
            j.pending_llm_models = Some(models);
            j.pending_settings_status = Some(format!("Loaded {count} models for `{provider_id}`"));
        }
    });
}

fn handle_editor_lbuttondown(hwnd: HWND, ctx: &mut EditorWindowCtx, lparam: LPARAM) -> LRESULT {
    let _ = ctx.state.dismiss_hover_tooltip(Instant::now(), false);
    ctx.last_synth_word_click = None;
    let (x, y) = logical_coords(hwnd, lparam);
    ctx.layout_dirty = true;
    let layout = current_layout(ctx, hwnd);

    // Non-blocking dismiss for inspector `?` help popover: clicking outside closes it
    // and passes the click straight through to the underlying control.
    if ctx.state.help_popover_open {
        let help_r = crate::ui_model::inspector_help_popover_rect(layout.inspector);
        if !help_r.contains(x, y) && !layout.inspector_help_btn.contains(x, y) {
            ctx.state.help_popover_open = false;
        }
    }

    // Blur/commit any active text input when clicking outside of it (`Space`/`Delete` never stay trapped).
    if let Some(prev_focus) = ctx.state.focused_input {
        match prev_focus {
            InputFocusTarget::TranscriptWordEdit => {
                let on_editing_word = layout.inspector_body_rect.contains(x, y)
                    && layout.inspector_controls.iter().any(|c| {
                        c.rect.contains(x, y)
                            && matches!(
                                c.visual,
                                crate::ui_model::ControlVisual::ProseWord { editing: true, .. }
                            )
                    });
                if !on_editing_word {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::CommitEditSelectedWord);
                    ctx.state.focused_input = None;
                    ctx.input_all_selected = false;
                }
            }
            InputFocusTarget::EditClipCropField(field) => {
                let on_same_field = layout.dialog_controls.iter().any(|c| {
                    c.rect.contains(x, y)
                        && matches!(
                            c.action,
                            InspectorControlAction::FocusSettingsField(
                                InputFocusTarget::EditClipCropField(f)
                            ) if f == field
                        )
                });
                if !on_same_field {
                    ctx.state.commit_edit_clip_crop_px_field(field);
                    ctx.state.focused_input = None;
                    ctx.input_all_selected = false;
                }
            }
            _ => {
                // Keep focus only if this click is explicitly on a text input or SendChat
                // (note: `handle_ui_hit` will set the newly focused input right below).
                let hit_preview = hit_test_editor_ui(&ctx.state, &layout, x, y);
                let keeps_focus = matches!(
                    hit_preview,
                    Some(UiControlHit::FocusInput(_))
                        | Some(UiControlHit::SendChat)
                        | Some(UiControlHit::ColorPickerHit(
                            crate::ui_model::ColorPickerHitKind::HexInput
                        ))
                        | Some(UiControlHit::PanelControl(
                            InspectorControlAction::FocusSettingsField(_)
                        ))
                );
                if !keeps_focus {
                    ctx.state.focused_input = None;
                    ctx.input_all_selected = false;
                }
            }
        }
    }

    // Unified native `<input>` / `<textarea>` click-to-place caret, Shift+Click range select,
    // triple-click select-all, and drag-to-select with DirectWrite pixel-accurate hit-testing!
    if let Some(geom) = crate::ui_model::find_editable_text_box_at(&ctx.state, &layout, x, y) {
        let spec = EditorPilotState::text_input_spec(geom.target);
        let raw = ctx.state.text_buffer_for(geom.target).unwrap_or_default();
        let disp = if spec.secret_mask {
            "•".repeat(raw.chars().count())
        } else {
            raw
        };
        let cidx = ctx
            .gpu
            .hit_test_text_box(&disp, &ctx.state.locale, geom, x, y);
        let shift_down = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
        let is_triple = ctx.last_text_dblclk.is_some_and(|(t, at)| {
            t == geom.target && at.elapsed() <= std::time::Duration::from_millis(450)
        });
        if is_triple {
            ctx.state.focus_text_input(geom.target, None, true);
            ctx.last_text_dblclk = None;
        } else if shift_down && ctx.state.focused_input == Some(geom.target) {
            ctx.state.text_set_caret(cidx, true);
        } else {
            ctx.state.focus_text_input(geom.target, Some(cidx), false);
            ctx.state.active_drag = Some(ActiveDrag::TextInputSelect(geom));
            unsafe { SetCapture(hwnd) };
        }
        ctx.input_all_selected = false;
        ctx.needs_render = true;
        ctx.uia_deferred = true;
        return LRESULT(0);
    }
    ctx.last_text_dblclk = None;

    // Check if click starts a slider, dialog crop/trim/slider, framing drag, nav bar drag, pill drag/resize, or ruler drag.
    let mut started_direct_drag = false;
    let no_overlay_popover = !ctx.state.app_menu_open
        && !ctx.state.presets_menu_open
        && !ctx.state.audio_popover_open
        && !ctx.state.auto_enhance_popover_open
        && !ctx.state.layout_change_popover_open
        && !ctx.state.clip_picker_open
        && ctx.state.open_dropdown.is_none();

    if ctx.state.open_dropdown.is_some() {
        // Floating dropdown overlay intercepts clicks first (via `hit_test_editor_ui`).
    } else if ctx.state.color_picker.is_some() {
        let g = ctx
            .state
            .color_picker
            .as_ref()
            .expect("color_picker")
            .geometry(layout.width, layout.height, layout.rtl);
        if g.sv_rect.contains(x, y) {
            if let Some(ref mut cp) = ctx.state.color_picker {
                let sat = ((x - g.sv_rect.x) / g.sv_rect.width.max(1.0)).clamp(0.0, 1.0);
                let val = (1.0 - (y - g.sv_rect.y) / g.sv_rect.height.max(1.0)).clamp(0.0, 1.0);
                cp.set_sv(sat, val);
            }
            ctx.state.apply_color_picker_live();
            ctx.state.active_drag = Some(ActiveDrag::ColorPickerSv);
            unsafe { SetCapture(hwnd) };
            started_direct_drag = true;
        } else if g.hue_rect.contains(x, y) {
            if let Some(ref mut cp) = ctx.state.color_picker {
                let hue =
                    ((x - g.hue_rect.x) / g.hue_rect.width.max(1.0)).clamp(0.0, 1.0) * 359.9;
                cp.set_hue(hue);
            }
            ctx.state.apply_color_picker_live();
            ctx.state.active_drag = Some(ActiveDrag::ColorPickerHue);
            unsafe { SetCapture(hwnd) };
            started_direct_drag = true;
        }
    } else if ctx.state.dialog != ActiveDialog::None {
        if ctx.state.dialog == ActiveDialog::EditClip {
            if let (Some(pv_r), Some(crop_r)) =
                (layout.edit_clip_preview_rect, layout.edit_clip_crop_rect)
            {
                if let Some(handle) = hit_test_crop_handles(crop_r, x, y, false) {
                    ctx.state.active_drag = Some(ActiveDrag::EditClipCrop {
                        handle,
                        anchor_x: x,
                        anchor_y: y,
                        orig_crop: [
                            ctx.state.edit_clip_crop_x,
                            ctx.state.edit_clip_crop_y,
                            ctx.state.edit_clip_crop_w,
                            ctx.state.edit_clip_crop_h,
                        ],
                        preview_rect: pv_r,
                    });
                    unsafe { SetCapture(hwnd) };
                    started_direct_drag = true;
                }
            }
            if !started_direct_drag {
                if let Some(track_r) = layout.edit_clip_trim_track_rect {
                    let orig = ctx.state.edit_clip_orig_dur_sec.max(0.5);
                    if let Some(handle) = hit_test_edit_clip_trim(
                        track_r,
                        ctx.state.edit_clip_source_start_sec,
                        ctx.state.edit_clip_source_end_sec,
                        orig,
                        x,
                        y,
                    ) {
                        let frac =
                            ((x - track_r.x) / track_r.width.max(1.0)).clamp(0.0, 1.0) as f64;
                        let sec = frac * orig;
                        match handle {
                            EditClipTrimHandle::Start => {
                                ctx.state.apply_panel_action(
                                    InspectorControlAction::EditClipSetStart(sec),
                                );
                                ctx.state.edit_clip_playhead_sec =
                                    ctx.state.edit_clip_source_start_sec;
                            }
                            EditClipTrimHandle::End => {
                                ctx.state
                                    .apply_panel_action(InspectorControlAction::EditClipSetEnd(sec));
                                ctx.state.edit_clip_playhead_sec =
                                    ctx.state.edit_clip_source_end_sec;
                            }
                            EditClipTrimHandle::Playhead => {
                                ctx.state.apply_panel_action(
                                    InspectorControlAction::EditClipSetPlayhead(sec),
                                );
                            }
                        }
                        ctx.state.active_drag = Some(ActiveDrag::EditClipTrim {
                            handle,
                            track_rect: track_r,
                        });
                        unsafe { SetCapture(hwnd) };
                        started_direct_drag = true;
                    }
                }
            }
        }
        if !started_direct_drag && ctx.state.dialog == ActiveDialog::AvatarScriptStudio {
            if let Some(tr) = layout.avatar_studio_track_rect {
                let scale_dur = layout.avatar_studio_scale_dur_sec.max(1.0);
                if let Some(&(ci, _pr)) = layout
                    .avatar_studio_cue_rects
                    .iter()
                    .rev()
                    .find(|(_, r)| r.contains(x, y))
                {
                    ctx.state.avatar_studio_playing = false;
                    ctx.state
                        .apply_panel_action(InspectorControlAction::AvatarStudioSelectCue(ci));
                    let ptr_sec =
                        (((x - tr.x) / tr.width.max(1.0)).clamp(0.0, 1.0) as f64) * scale_dur;
                    let cue_start = ctx
                        .state
                        .avatar_studio_cues
                        .get(ci)
                        .map(|c| c.start_sec)
                        .unwrap_or(0.0);
                    ctx.state.active_drag = Some(ActiveDrag::AvatarStudioDrag {
                        cue_idx: Some(ci),
                        track_rect: tr,
                        scale_dur_sec: scale_dur,
                        grab_offset_sec: (ptr_sec - cue_start).max(0.0),
                    });
                    let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                    ctx.gpu
                        .submit_async_video_target(&ctx.state, &layout, scale, false);
                    unsafe { SetCapture(hwnd) };
                    started_direct_drag = true;
                } else if tr.contains(x, y) {
                    ctx.state.avatar_studio_playing = false;
                    let ptr_sec =
                        (((x - tr.x) / tr.width.max(1.0)).clamp(0.0, 1.0) as f64) * scale_dur;
                    ctx.state.avatar_studio_playhead_sec = ptr_sec;
                    ctx.state.focused_input = None;
                    ctx.state.active_drag = Some(ActiveDrag::AvatarStudioDrag {
                        cue_idx: None,
                        track_rect: tr,
                        scale_dur_sec: scale_dur,
                        grab_offset_sec: 0.0,
                    });
                    let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                    ctx.gpu
                        .submit_async_video_target(&ctx.state, &layout, scale, false);
                    unsafe { SetCapture(hwnd) };
                    started_direct_drag = true;
                }
            }
        }
        if !started_direct_drag {
            for (idx, ctrl) in layout.dialog_controls.iter().enumerate() {
                if ctrl.kind == PanelControlKind::Slider
                    && ctrl.rect.contains(x, y)
                    && !crate::ui_model::is_dialog_control_clipped(
                        &ctrl.id,
                        layout.dialog_body_rect,
                        x,
                        y,
                    )
                {
                    if let Some(updated) =
                        slider_action_for_state(&ctx.state, ctrl.rect, x, &ctrl.action)
                    {
                        ctx.state.apply_panel_action(updated);
                    }
                    ctx.state.active_drag = Some(ActiveDrag::DialogSlider { index: idx });
                    unsafe { SetCapture(hwnd) };
                    started_direct_drag = true;
                    break;
                }
            }
        }
    } else if no_overlay_popover {
        if layout.chat_resize_handle_rect.width > 0.0
            && layout.chat_resize_handle_rect.contains(x, y)
        {
            ctx.state.active_drag = Some(ActiveDrag::ChatResize);
            unsafe { SetCapture(hwnd) };
            started_direct_drag = true;
        }
        if !started_direct_drag && layout.inspector_body_rect.contains(x, y) {
            if let (Some(box_r), Some(crop_r)) = (
                layout.webcam_framing_box_rect,
                layout.webcam_framing_crop_rect,
            ) {
                if let Some(handle) = hit_test_crop_handles(crop_r, x, y, true) {
                    ctx.drag_undo_snapshot = Some(("Crop camera", ctx.state.doc.clone()));
                    ctx.state.active_drag = Some(ActiveDrag::WebcamFraming {
                        handle,
                        anchor_x: x,
                        anchor_y: y,
                        orig_size: ctx.state.cam_crop_size,
                        orig_pan: [ctx.state.cam_crop_pan_x, ctx.state.cam_crop_pan_y],
                        box_rect: box_r,
                    });
                    unsafe { SetCapture(hwnd) };
                    started_direct_drag = true;
                }
            }
        }
        if !started_direct_drag
            && layout.zoom_focus_box_rect.is_some()
            && hit_test_editor_ui(&ctx.state, &layout, x, y).is_none()
        {
            let vp_rect = crate::ui_model::RectF {
                x: layout.viewport.x,
                y: layout.viewport.y,
                width: layout.viewport.width,
                height: layout.viewport.height,
            };
            let in_focus = layout.zoom_focus_box_rect.is_some_and(|r| r.contains(x, y))
                || vp_rect.contains(x, y);
            if in_focus {
                if let Some(sel_id) = ctx.state.selected_id.clone() {
                    let prev_doc = ctx.state.doc.clone();
                    let cx = ((x - vp_rect.x) / vp_rect.width.max(1.0)).clamp(0.05, 0.95) as f64;
                    let cy = ((y - vp_rect.y) / vp_rect.height.max(1.0)).clamp(0.05, 0.95) as f64;
                    if let Some(z) =
                        ctx.state.doc.zoom_ranges.iter_mut().find(|z| z.id == sel_id)
                    {
                        z.focus.cx = cx;
                        z.focus.cy = cy;
                        ctx.drag_undo_snapshot = Some(("Move zoom focus", prev_doc));
                        ctx.state.dirty = true;
                        ctx.state.scene_dirty = true;
                        ctx.state.active_drag = Some(ActiveDrag::ZoomFocus {
                            id: sel_id,
                            viewport_rect: vp_rect,
                        });
                        unsafe { SetCapture(hwnd) };
                        started_direct_drag = true;
                    }
                }
            }
        }
        // Bottom timeline pan/zoom navigator bar (`nav_left_grip`, `nav_right_grip`, `nav_thumb_rect`, track groove)
        if !started_direct_drag {
            if let Some(thumb) = layout.nav_thumb_rect {
                let groove = crate::ui_model::RectF {
                    x: layout.scrub_track.x,
                    y: thumb.y - 3.0,
                    width: layout.scrub_track.width,
                    height: thumb.height + 6.0,
                };
                if layout.nav_left_grip.is_some_and(|g| g.contains(x, y)) {
                    let mode = if layout.rtl {
                        crate::ui_model::TimelineNavDragMode::ResizeRight
                    } else {
                        crate::ui_model::TimelineNavDragMode::ResizeLeft
                    };
                    ctx.state.active_drag = Some(ActiveDrag::TimelineNav {
                        mode,
                        anchor_x: x,
                        orig_zoom: ctx.state.timeline_zoom,
                        orig_scroll_x: ctx.state.timeline_scroll_x,
                    });
                    unsafe { SetCapture(hwnd) };
                    started_direct_drag = true;
                } else if layout.nav_right_grip.is_some_and(|g| g.contains(x, y)) {
                    let mode = if layout.rtl {
                        crate::ui_model::TimelineNavDragMode::ResizeLeft
                    } else {
                        crate::ui_model::TimelineNavDragMode::ResizeRight
                    };
                    ctx.state.active_drag = Some(ActiveDrag::TimelineNav {
                        mode,
                        anchor_x: x,
                        orig_zoom: ctx.state.timeline_zoom,
                        orig_scroll_x: ctx.state.timeline_scroll_x,
                    });
                    unsafe { SetCapture(hwnd) };
                    started_direct_drag = true;
                } else if thumb.contains(x, y) {
                    ctx.state.active_drag = Some(ActiveDrag::TimelineNav {
                        mode: crate::ui_model::TimelineNavDragMode::Pan,
                        anchor_x: x,
                        orig_zoom: ctx.state.timeline_zoom,
                        orig_scroll_x: ctx.state.timeline_scroll_x,
                    });
                    unsafe { SetCapture(hwnd) };
                    started_direct_drag = true;
                } else if groove.contains(x, y) {
                    let dur = raw_timeline_duration_sec(&ctx.state.doc).max(1.0);
                    let vis_span = (dur / (ctx.state.timeline_zoom.max(1.0) as f64)).max(0.25);
                    let max_s = (dur - vis_span).max(0.0);
                    let raw_frac = ((x - groove.x) / groove.width.max(1.0)).clamp(0.0, 1.0);
                    let frac = if layout.rtl { 1.0 - raw_frac } else { raw_frac } as f64;
                    let centered = (frac * dur - vis_span * 0.5).clamp(0.0, max_s) as f32;
                    ctx.state.timeline_scroll_x = centered;
                    ctx.state.active_drag = Some(ActiveDrag::TimelineNav {
                        mode: crate::ui_model::TimelineNavDragMode::Pan,
                        anchor_x: x,
                        orig_zoom: ctx.state.timeline_zoom,
                        orig_scroll_x: centered,
                    });
                    unsafe { SetCapture(hwnd) };
                    started_direct_drag = true;
                }
            }
        }
        if !started_direct_drag && layout.scrub_track.contains(x, y) {
            let sec = scrub_sec_from_x(&ctx.state, &layout, x);
            seek_timeline_lock_free(ctx, sec);
            ctx.last_scrub_mouse_instant = Some(Instant::now());
            ctx.state.focused_input = None;
            ctx.state.selected_transcript_word_id = None;
            ctx.state.transcript_prose_selected_ids.clear();
            ctx.state.active_drag = Some(ActiveDrag::TimelineScrub);
            let scale = (window_dpi(hwnd) / 96.0).max(1.0);
            ctx.gpu
                .submit_async_video_target(&ctx.state, &layout, scale, false);
            unsafe { SetCapture(hwnd) };
            started_direct_drag = true;
        } else if !started_direct_drag
            && ctx.state.mode == EditorWorkspaceMode::Media
            && !layout.media_detail_panel.is_some_and(|dp| dp.contains(x, y))
        {
            if let Some((asset_id, _, _)) = layout
                .media_cards
                .iter()
                .find(|(_, _, r)| r.contains(x, y))
            {
                ctx.state.media_selected_asset_id = Some(asset_id.clone());
                ctx.state.active_drag = Some(ActiveDrag::MediaCardDrag {
                    asset_id: asset_id.clone(),
                    anchor_x: x,
                    anchor_y: y,
                    cur_x: x,
                    cur_y: y,
                });
                unsafe { SetCapture(hwnd) };
                started_direct_drag = true;
                ctx.uia_deferred = true;
            }
        } else if !started_direct_drag {
            // LayoutLane draggable boundary handles take priority over pill hits
            if let Some((seg_id, orig_start_sec)) = layout.layout_segments.iter().find_map(|s| {
                s.boundary_handle
                    .filter(|bh| bh.contains(x, y))
                    .map(|_| (s.id.clone(), s.start_sec))
            }) {
                ctx.state.active_drag = Some(ActiveDrag::LayoutBoundary {
                    segment_id: seg_id,
                    orig_start_sec,
                    orig_doc: Box::new(ctx.state.doc.clone()),
                });
                unsafe { SetCapture(hwnd) };
                started_direct_drag = true;
            } else if let Some(pill) = layout
                .pills
                .iter()
                .rev()
                .find(|p| pill_expanded_hit(p.rect, p.kind, x, y))
            {
                let on_clip_badge = pill.kind == TimelinePillKind::Clip
                    && (clip_edit_badge_rect(pill.rect).is_some_and(|b| b.contains(x, y))
                        || clip_delete_badge_rect(pill.rect, pill.selected || pill.is_synth_speech)
                            .is_some_and(|b| b.contains(x, y)));
                if !on_clip_badge && pill.kind == TimelinePillKind::Clip {
                    if pill.is_synth_speech {
                        // Atomic inserted-speech clips are non-draggable so voice/text/layout
                        // can never slide out of sync — clicking selects & opens their inspector!
                        ctx.state.select_inserted_speech_clip(&pill.id);
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                    } else if ctx.state.doc.timeline.clips.len() > 1 {
                        if let Some(orig_index) = ctx
                            .state
                            .doc
                            .timeline
                            .clips
                            .iter()
                            .position(|c| c.id == pill.id)
                        {
                            ctx.state.selected_id = Some(pill.id.clone());
                            ctx.state.inspector_open = true;
                            ctx.state.active_drag = Some(ActiveDrag::ClipReorder {
                                clip_id: pill.id.clone(),
                                orig_index,
                                target_index: orig_index,
                                cur_x: x,
                            });
                            unsafe { SetCapture(hwnd) };
                        }
                    }
                } else if !on_clip_badge && pill.kind != TimelinePillKind::Clip {
                    if let Some((orig_s, orig_e)) =
                        lookup_pill_span(&ctx.state, &pill.id, pill.kind)
                    {
                        let edge_hit = pill_resize_edge_hit(pill.rect, pill.kind, x, y);
                        let drag = match edge_hit {
                            Some(PillEdge::Left) if !layout.rtl => {
                                ActiveDrag::TimelinePillResizeLeft {
                                    id: pill.id.clone(),
                                    kind: pill.kind,
                                    orig_start_sec: orig_s,
                                    orig_end_sec: orig_e,
                                }
                            }
                            Some(PillEdge::Left) => ActiveDrag::TimelinePillResizeRight {
                                id: pill.id.clone(),
                                kind: pill.kind,
                                orig_start_sec: orig_s,
                                orig_end_sec: orig_e,
                            },
                            Some(PillEdge::Right) if !layout.rtl => {
                                ActiveDrag::TimelinePillResizeRight {
                                    id: pill.id.clone(),
                                    kind: pill.kind,
                                    orig_start_sec: orig_s,
                                    orig_end_sec: orig_e,
                                }
                            }
                            Some(PillEdge::Right) => ActiveDrag::TimelinePillResizeLeft {
                                id: pill.id.clone(),
                                kind: pill.kind,
                                orig_start_sec: orig_s,
                                orig_end_sec: orig_e,
                            },
                            None => {
                                let alt_down = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
                                if pill.kind == TimelinePillKind::Audio && alt_down {
                                    if let Some(tr) = ctx
                                        .state
                                        .doc
                                        .audio_tracks
                                        .iter()
                                        .find(|a| a.id == pill.id)
                                    {
                                        ActiveDrag::TimelineAudioSlip {
                                            id: pill.id.clone(),
                                            anchor_x: x,
                                            orig_offset_ms: tr.offset_ms as i64,
                                            duration_sec: tr.duration_sec,
                                        }
                                    } else {
                                        ActiveDrag::TimelinePillMove {
                                            id: pill.id.clone(),
                                            kind: pill.kind,
                                            anchor_x: x,
                                            orig_start_sec: orig_s,
                                            orig_end_sec: orig_e,
                                        }
                                    }
                                } else {
                                    ActiveDrag::TimelinePillMove {
                                        id: pill.id.clone(),
                                        kind: pill.kind,
                                        anchor_x: x,
                                        orig_start_sec: orig_s,
                                        orig_end_sec: orig_e,
                                    }
                                }
                            }
                        };
                        ctx.drag_undo_snapshot =
                            Some(("Edit timeline region", ctx.state.doc.clone()));
                        ctx.state.active_drag = Some(drag);
                        unsafe { SetCapture(hwnd) };
                    }
                }
            } else {
                let in_scroll_area = ctx.state.mode == EditorWorkspaceMode::Rec
                    || layout.inspector_body_rect.contains(x, y);
                if in_scroll_area {
                    for (idx, ctrl) in layout.inspector_controls.iter().enumerate().rev() {
                        if !ctrl.rect.contains(x, y) {
                            continue;
                        }
                        if ctrl.kind == PanelControlKind::Slider {
                            ctx.drag_undo_snapshot =
                                Some(("Adjust setting", ctx.state.doc.clone()));
                            if let Some(updated) =
                                slider_action_for_state(&ctx.state, ctrl.rect, x, &ctrl.action)
                            {
                                ctx.state.apply_panel_action(updated.clone());
                                if matches!(updated, InspectorControlAction::SetOutputGain(_)) {
                                    if let Ok(mut g) = ctx.audio.try_lock() {
                                        g.output_gain_linear =
                                            (ctx.state.output_gain_pct / 100.0).clamp(0.0, 4.0);
                                    }
                                }
                            }
                            ctx.state.active_drag = Some(ActiveDrag::Slider { index: idx });
                            unsafe { SetCapture(hwnd) };
                            started_direct_drag = true;
                            break;
                        }
                        if layout.inspector_body_rect.contains(x, y)
                            && ctrl.action != InspectorControlAction::None
                        {
                            if let crate::ui_model::ControlVisual::InlineInsertDraft {
                                is_placeholder,
                                busy: false,
                                editing_existing,
                                char_start,
                                ..
                            } = ctrl.visual
                            {
                                let shift_down = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                                let target_focus = if editing_existing {
                                    InputFocusTarget::InsertedClipEditText
                                } else {
                                    InputFocusTarget::TranscriptInsertText
                                };
                                let was_same_focus = ctx.state.focused_input == Some(target_focus);
                                ctx.state.focused_input = Some(target_focus);
                                ctx.input_all_selected = false;
                                let char_idx = if is_placeholder {
                                    0
                                } else {
                                    crate::ui_model::hit_test_inline_char_in_segment(
                                        &ctrl.label,
                                        ctrl.rect,
                                        char_start,
                                        x,
                                    )
                                };
                                if shift_down && was_same_focus {
                                    ctx.state.inline_set_caret(char_idx, true);
                                } else {
                                    let max_len = ctx
                                        .state
                                        .inline_active_text()
                                        .map(|s| s.chars().count())
                                        .unwrap_or(0);
                                    let clamped = char_idx.min(max_len);
                                    ctx.state.inline_caret_char = clamped;
                                    ctx.state.inline_sel_anchor_char = Some(clamped);
                                }
                                ctx.state.active_drag =
                                    Some(ActiveDrag::InlineTextSelect { editing_existing });
                                unsafe { SetCapture(hwnd) };
                                ctx.uia_deferred = true;
                                started_direct_drag = true;
                                break;
                            }
                            if let InspectorControlAction::SelectInsertedSpeechClip(ref scid) =
                                ctrl.action
                            {
                                // 1-click natural editing directly inside ANY purple inserted passage (Round 19):
                                // pauses playback, shows the compact mini-bar, places the caret right at
                                // the clicked letter, and arms click-and-drag text selection immediately!
                                if ctx.state.playing {
                                    toggle_play_pause(ctx);
                                }
                                if let Some(tl_start) = ctx
                                    .state
                                    .click_inserted_speech_word_in_layout(&layout, scid, idx, x)
                                {
                                    seek_timeline_lock_free(ctx, tl_start);
                                    ctx.input_all_selected = false;
                                    ctx.state.active_drag = Some(ActiveDrag::InlineTextSelect {
                                        editing_existing: true,
                                    });
                                    unsafe { SetCapture(hwnd) };
                                    ctx.last_synth_word_click =
                                        Some((scid.clone(), x, y, Instant::now()));
                                }
                                ctx.uia_deferred = true;
                                started_direct_drag = true;
                                break;
                            }
                            if let InspectorControlAction::SelectTranscriptWord(ref wid, sec) =
                                ctrl.action
                            {
                                let shift_down = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                                // Left 35% of word places caret BEFORE word; right 65% places caret AFTER (`#295`).
                                let on_left = x < ctrl.rect.x + ctrl.rect.width * 0.35;
                                ctx.state.transcript_caret_on_left = on_left;
                                ctx.state.transcript_insert_side_after = !on_left;
                                ctx.state.selected_inserted_clip_id = None;
                                if matches!(
                                    ctx.state.focused_input,
                                    Some(InputFocusTarget::TranscriptInsertText)
                                        | Some(InputFocusTarget::InsertedClipEditText)
                                ) {
                                    ctx.state.focused_input = None;
                                }
                                let ordered =
                                    crate::ui_model::ordered_transcript_word_ids(&layout);
                                if shift_down {
                                    if let Some(anchor_id) = ctx
                                        .state
                                        .transcript_selection_anchor_id
                                        .clone()
                                        .or_else(|| ctx.state.selected_transcript_word_id.clone())
                                    {
                                        if let (Some(i0), Some(i1)) = (
                                            ordered.iter().position(|w| w == &anchor_id),
                                            ordered.iter().position(|w| w == wid),
                                        ) {
                                            let (lo, hi) =
                                                if i0 <= i1 { (i0, i1) } else { (i1, i0) };
                                            ctx.state.transcript_selection_anchor_id =
                                                Some(anchor_id);
                                            ctx.state.selected_transcript_word_id =
                                                Some(wid.clone());
                                            ctx.state.transcript_prose_selected_ids =
                                                ordered[lo..=hi].to_vec();
                                            started_direct_drag = true;
                                            break;
                                        }
                                    }
                                }
                                ctx.state.transcript_selection_anchor_id = Some(wid.clone());
                                ctx.state.selected_transcript_word_id = Some(wid.clone());
                                ctx.state.transcript_prose_selected_ids = vec![wid.clone()];
                                ctx.state.active_drag = Some(ActiveDrag::TranscriptProseSelect {
                                    anchor_word_id: wid.clone(),
                                    anchor_word_sec: sec,
                                    anchor_x: x,
                                    anchor_y: y,
                                    dragged: false,
                                });
                                unsafe { SetCapture(hwnd) };
                                started_direct_drag = true;
                            }
                            break;
                        }
                    }
                    // Gap-tolerant prose click/drag: clicking in inter-word gap or line margin
                    // inside a prose block starts selection on the nearest word (`#230` Fix 3.5).
                    if !started_direct_drag
                        && layout.inspector_body_rect.contains(x, y)
                        && layout
                            .transcript_prose_rects
                            .iter()
                            .any(|r| r.contains(x, y))
                        && !layout.inspector_controls.iter().any(|c| {
                            c.rect.contains(x, y)
                                && !matches!(
                                    c.visual,
                                    crate::ui_model::ControlVisual::ProseWord { synth: false, .. }
                                )
                                && c.action != InspectorControlAction::None
                        })
                    {
                        if let Some((wid, sec, on_left)) =
                            crate::ui_model::nearest_transcript_word(&layout, x, y)
                        {
                            let shift_down = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                            ctx.state.transcript_caret_on_left = on_left;
                            ctx.state.transcript_insert_side_after = !on_left;
                            ctx.state.selected_inserted_clip_id = None;
                            if matches!(
                                ctx.state.focused_input,
                                Some(InputFocusTarget::TranscriptInsertText)
                                    | Some(InputFocusTarget::InsertedClipEditText)
                            ) {
                                ctx.state.focused_input = None;
                            }
                            let ordered = crate::ui_model::ordered_transcript_word_ids(&layout);
                            if shift_down {
                                if let Some(anchor_id) = ctx
                                    .state
                                    .transcript_selection_anchor_id
                                    .clone()
                                    .or_else(|| ctx.state.selected_transcript_word_id.clone())
                                {
                                    if let (Some(i0), Some(i1)) = (
                                        ordered.iter().position(|w| w == &anchor_id),
                                        ordered.iter().position(|w| w == &wid),
                                    ) {
                                        let (lo, hi) = if i0 <= i1 { (i0, i1) } else { (i1, i0) };
                                        ctx.state.transcript_selection_anchor_id = Some(anchor_id);
                                        ctx.state.selected_transcript_word_id = Some(wid.clone());
                                        ctx.state.transcript_prose_selected_ids =
                                            ordered[lo..=hi].to_vec();
                                        started_direct_drag = true;
                                    }
                                }
                            }
                            if !started_direct_drag {
                                ctx.state.transcript_selection_anchor_id = Some(wid.clone());
                                ctx.state.selected_transcript_word_id = Some(wid.clone());
                                ctx.state.transcript_prose_selected_ids = vec![wid.clone()];
                                ctx.state.active_drag = Some(ActiveDrag::TranscriptProseSelect {
                                    anchor_word_id: wid,
                                    anchor_word_sec: sec,
                                    anchor_x: x,
                                    anchor_y: y,
                                    dragged: false,
                                });
                                unsafe { SetCapture(hwnd) };
                                started_direct_drag = true;
                            }
                        }
                    }
                }
            }
        }
    }

    if !started_direct_drag {
        if let Some(hit) = hit_test_editor_ui(&ctx.state, &layout, x, y) {
            handle_ui_hit(hwnd, ctx, hit);
        } else if ctx.state.dialog == ActiveDialog::None
            && no_overlay_popover
            && layout.timeline_dock.contains(x, y)
            && y >= layout.scrub_track.y
            && x >= layout.scrub_track.x
            && x <= layout.scrub_track.x + layout.scrub_track.width
        {
            let nav_top_y = layout
                .nav_thumb_rect
                .map(|r| r.y - 4.0)
                .unwrap_or(layout.timeline_dock.y + layout.timeline_dock.height);
            if y < nav_top_y {
                // Empty timeline lane click: clear selection & seek/scrub playhead (`#227`).
                ctx.state.selected_id = None;
                ctx.state.focused_input = None;
                ctx.state.selected_transcript_word_id = None;
                ctx.state.transcript_prose_selected_ids.clear();
                let sec = scrub_sec_from_x(&ctx.state, &layout, x);
                seek_timeline_lock_free(ctx, sec);
                ctx.last_scrub_mouse_instant = Some(Instant::now());
                ctx.state.active_drag = Some(ActiveDrag::TimelineScrub);
                let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                ctx.gpu
                    .submit_async_video_target(&ctx.state, &layout, scale, false);
                unsafe { SetCapture(hwnd) };
            }
        }
    }
    // Never block `WM_LBUTTONDOWN` inside a synchronous GPU/FFmpeg render —
    // mark dirty so the unified VSync event loop paints immediately after the message burst!
    ctx.layout_dirty = true;
    ctx.needs_render = true;
    LRESULT(0)
}

fn handle_ui_hit(hwnd: HWND, ctx: &mut EditorWindowCtx, hit: UiControlHit) {
    match hit {
        UiControlHit::FocusInput(target) => {
            ctx.state.focused_input = Some(target);
            ctx.input_all_selected = false;
        }
        UiControlHit::ToggleChatPanel => {
            ctx.state.chat_open = !ctx.state.chat_open;
            if ctx.state.chat_open {
                ctx.state.focused_input = Some(InputFocusTarget::ChatInput);
            } else {
                ctx.state.focused_input = None;
            }
            ctx.state.app_menu_open = false;
        }
        UiControlHit::CloseChatPanel => {
            ctx.state.chat_open = false;
            if ctx.state.focused_input == Some(InputFocusTarget::ChatInput) {
                ctx.state.focused_input = None;
                ctx.input_all_selected = false;
            }
        }
        UiControlHit::ToggleAppMenu => {
            ctx.state.app_menu_open = !ctx.state.app_menu_open;
            ctx.state.presets_menu_open = false;
            if !ctx.state.app_menu_open {
                ctx.state.app_menu_lang_open = false;
            }
        }
        UiControlHit::AppMenuItem(act) => {
            if !matches!(act, AppMenuAction::ToggleLanguageSubmenu) {
                ctx.state.app_menu_open = false;
                ctx.state.app_menu_lang_open = false;
            }
            match act {
                AppMenuAction::NewProject => {
                    guard_or_run_destructive_action(hwnd, ctx, PendingUnsavedAction::New);
                }
                AppMenuAction::OpenProject => {
                    guard_or_run_destructive_action(hwnd, ctx, PendingUnsavedAction::Open(None));
                }
                AppMenuAction::ManageRecordings => {
                    refresh_managed_recordings_state(ctx);
                    ctx.state.dialog = ActiveDialog::ManageRecordings;
                    ctx.state.dialog_scroll_y = 0.0;
                }
                AppMenuAction::SaveProject => {
                    save_project_atomic(ctx, false);
                }
                AppMenuAction::SaveProjectAs => {
                    save_project_atomic(ctx, true);
                }
                AppMenuAction::OpenShortcuts => {
                    ctx.state.shortcuts_draft = Some(ctx.state.shortcuts.clone());
                    ctx.state.shortcut_conflict_error = None;
                    ctx.state.shortcut_pending_swap = None;
                    ctx.state.capturing_shortcut = None;
                    ctx.state.dialog = ActiveDialog::Shortcuts;
                    ctx.state.dialog_scroll_y = 0.0;
                    ctx.state.clip_picker_open = false;
                }
                AppMenuAction::OpenSettings => {
                    ctx.state.dialog = ActiveDialog::Settings;
                    ctx.state.dialog_scroll_y = 0.0;
                    ctx.state.settings_provider_detail_open = false;
                    ctx.state.clip_picker_open = false;
                    spawn_fetch_elevenlabs_voices(ctx, false);
                    if ctx.state.settings_tab == SettingsTab::TtsHeygen {
                        spawn_probe_elevenlabs_caps(ctx, false);
                    }
                }
                AppMenuAction::ToggleNotes => {
                    toggle_notes_window(hwnd, ctx);
                }
                AppMenuAction::ToggleTheme => {
                    ctx.state.theme = match ctx.state.theme {
                        ThemeMode::Dark => ThemeMode::Light,
                        ThemeMode::Light => ThemeMode::Dark,
                    };
                    apply_dwm_theme(hwnd, ctx.state.theme);
                }
                AppMenuAction::ToggleLanguageSubmenu => {
                    ctx.state.app_menu_lang_open = !ctx.state.app_menu_lang_open;
                    ctx.state.app_menu_lang_scroll = 0.0;
                }
                AppMenuAction::SelectLocale(code) => {
                    ctx.state.set_locale(code);
                    ctx.state.app_menu_lang_open = false;
                    ctx.state.app_menu_open = false;
                }
                AppMenuAction::UpdateAvailable => {
                    let url = ctx
                        .state
                        .available_update_url
                        .as_deref()
                        .unwrap_or("https://github.com/getopenscreen/openscreen/releases/latest");
                    if open_url_in_browser(hwnd, url) {
                        ctx.state.status_banner = Some("Opened release download page".into());
                    } else {
                        ctx.state.status_banner = Some("Failed to open update URL".into());
                    }
                }
                AppMenuAction::CheckForUpdates => {
                    spawn_update_check(ctx);
                }
                AppMenuAction::ShowAbout => {
                    ctx.state.dialog = ActiveDialog::About;
                }
                AppMenuAction::SaveDiagnostics => {
                    let msg = write_diagnostics_bundle(&ctx.state);
                    ctx.state.status_banner = Some(msg);
                }
                AppMenuAction::StarOnGithub => {
                    if open_url_in_browser(hwnd, "https://github.com/getopenscreen/openscreen") {
                        ctx.state.status_banner = Some("Opened GitHub repository".into());
                    } else {
                        ctx.state.status_banner = Some("Failed to open browser URL".into());
                    }
                }
                AppMenuAction::OpenExport => {
                    ctx.state.dialog = ActiveDialog::Export;
                }
                AppMenuAction::CloseMenu => {}
            }
            ctx.uia_deferred = true;
        }
        UiControlHit::SetMode(m) => {
            ctx.state.commit_and_close_color_picker();
            ctx.state.mode = m;
            ctx.state.app_menu_open = false;
            if m == EditorWorkspaceMode::Rec {
                spawn_async_source_refresh(ctx);
                if ctx.state.rec_cam_devices.is_empty() || ctx.state.rec_mic_devices.is_empty() {
                    spawn_async_device_refresh(ctx);
                }
            } else {
                // Immediately signal background release (< 0.01 ms, zero UI stall!).
                ctx.mic_ctrl.set_desired(None);
            }
            sync_live_camera_stream(ctx);
            ctx.uia_deferred = true;
        }
        UiControlHit::Undo => {
            if ctx.state.undo().is_some() {
                ctx.gpu.reset_compositor_session();
                ctx.cam_sidebar_path = None;
                spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                ctx.uia_deferred = true;
            }
        }
        UiControlHit::Redo => {
            if ctx.state.redo().is_some() {
                ctx.gpu.reset_compositor_session();
                ctx.cam_sidebar_path = None;
                spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                ctx.uia_deferred = true;
            }
        }
        UiControlHit::DropdownOption(idx) => {
            let act = ctx
                .state
                .open_dropdown
                .as_ref()
                .and_then(|dd| dd.items.get(idx))
                .map(|item| item.action.clone());
            ctx.state.open_dropdown = None;
            if let Some(action) = act {
                execute_dropdown_action(hwnd, ctx, action);
            }
            ctx.layout_dirty = true;
            ctx.uia_deferred = true;
        }
        UiControlHit::DismissDropdown => {
            ctx.state.open_dropdown = None;
            ctx.layout_dirty = true;
            ctx.uia_deferred = true;
        }
        UiControlHit::ColorPickerHit(kind) => {
            match kind {
                crate::ui_model::ColorPickerHitKind::Preset(idx) => {
                    if let Some(&(hex_s, _)) = crate::ui_model::COLOR_FIELD_PRESETS.get(idx) {
                        if let Some(ref mut cp) = ctx.state.color_picker {
                            cp.set_from_hex(hex_s);
                        }
                        ctx.state.apply_color_picker_live();
                        ctx.state.commit_and_close_color_picker();
                    }
                }
                crate::ui_model::ColorPickerHitKind::HexInput => {
                    ctx.state.focused_input = Some(InputFocusTarget::ColorPickerHex);
                    ctx.input_all_selected = true;
                }
                crate::ui_model::ColorPickerHitKind::ToggleTwoStop => {
                    if let Some(ref mut cp) = ctx.state.color_picker {
                        cp.two_stop_mode = !cp.two_stop_mode;
                        if cp.two_stop_mode {
                            let auto_grad = crate::ui_model::one_color_gradient(&cp.stop1_hex);
                            if let Some((_, _, c2)) =
                                crate::ui_model::parse_css_gradient_stops_and_angle(&auto_grad)
                            {
                                cp.stop2_hex = format!("#{c2:06x}");
                            }
                        } else {
                            cp.select_active_stop(0);
                        }
                    }
                    ctx.state.apply_color_picker_live();
                }
                crate::ui_model::ColorPickerHitKind::SelectStop(stop) => {
                    if let Some(ref mut cp) = ctx.state.color_picker {
                        cp.select_active_stop(stop);
                    }
                }
                crate::ui_model::ColorPickerHitKind::CycleAngle => {
                    if let Some(ref mut cp) = ctx.state.color_picker {
                        let angles = [135.0_f32, 90.0, 180.0, 45.0, 0.0, 225.0, 270.0, 315.0];
                        let next_idx = angles
                            .iter()
                            .position(|a| (*a - cp.angle_deg).abs() < 5.0)
                            .map(|i| (i + 1) % angles.len())
                            .unwrap_or(0);
                        cp.angle_deg = angles[next_idx];
                    }
                    ctx.state.apply_color_picker_live();
                }
                crate::ui_model::ColorPickerHitKind::Dismiss => {
                    ctx.state.commit_and_close_color_picker();
                }
            }
            ctx.layout_dirty = true;
            ctx.uia_deferred = true;
        }
        UiControlHit::DismissAudioPopover => {
            ctx.state.audio_popover_open = false;
            ctx.layout_dirty = true;
            ctx.uia_deferred = true;
        }
        UiControlHit::DismissAutoEnhancePopover => {
            ctx.state.auto_enhance_popover_open = false;
            ctx.layout_dirty = true;
            ctx.uia_deferred = true;
        }
        UiControlHit::DismissLayoutPopover => {
            ctx.state.layout_change_popover_open = false;
            ctx.layout_dirty = true;
            ctx.uia_deferred = true;
        }
        UiControlHit::LayoutBoundaryHandle { .. } => {}
        UiControlHit::UpdateAvailableClick => {
            let url = ctx
                .state
                .available_update_url
                .as_deref()
                .unwrap_or("https://github.com/getopenscreen/openscreen/releases/latest");
            if open_url_in_browser(hwnd, url) {
                ctx.state.status_banner = Some("Opened release download page".into());
            } else {
                ctx.state.status_banner = Some("Failed to open update URL".into());
            }
        }
        UiControlHit::ChatModelPill => {
            let vault = open_native_vault();
            let env_keys = get_provider_definition(&ctx.state.provider_id)
                .map(|d| d.env_keys)
                .unwrap_or(&[]);
            let has_key = resolve_provider_api_key(vault.as_ref(), &ctx.state.provider_id, env_keys)
                .ok()
                .and_then(|(s, _)| s)
                .is_some_and(|s| !s.is_empty());
            let local_url = ctx.state.provider_id == "openai-compatible"
                && (ctx.state.llm_base_url.trim().starts_with("http://127.0.0.1")
                    || ctx.state.llm_base_url.trim().starts_with("http://localhost"));
            if !has_key && !local_url {
                ctx.state.dialog = ActiveDialog::Settings;
                ctx.state.settings_tab = SettingsTab::Llm;
                ctx.state.dialog_scroll_y = 0.0;
                ctx.state.settings_provider_detail_open = true;
            } else {
                let layout = current_layout(ctx, hwnd);
                let anchor = if layout.chat_model_pill_rect.width > 0.0 {
                    layout.chat_model_pill_rect
                } else {
                    layout.chat_input_rect
                };
                ctx.state.toggle_dropdown_for_kind(DropdownKind::LlmModel, anchor);
                ctx.uia_deferred = true;
            }
        }
        UiControlHit::TogglePresetsMenu => {
            ctx.state.presets_menu_open = !ctx.state.presets_menu_open;
            ctx.state.app_menu_open = false;
            ctx.state.open_dropdown = None;
            ctx.uia_deferred = true;
        }
        UiControlHit::ApplyPreset(idx) => {
            ctx.state.apply_panel_action(InspectorControlAction::ApplyStudioPreset(idx));
        }
        UiControlHit::ToggleTheme => {
            ctx.state.theme = match ctx.state.theme {
                ThemeMode::Dark => ThemeMode::Light,
                ThemeMode::Light => ThemeMode::Dark,
            };
            apply_dwm_theme(hwnd, ctx.state.theme);
        }
        UiControlHit::OpenLocaleDropdown => {
            ctx.state.app_menu_open = false;
            ctx.state.presets_menu_open = false;
            let layout = current_layout(ctx, hwnd);
            let anchor = if layout.locale_btn.width > 0.0 {
                layout.locale_btn
            } else {
                layout.brand_menu_btn
            };
            ctx.state
                .toggle_dropdown_for_kind(DropdownKind::Locale, anchor);
            ctx.uia_deferred = true;
        }
        UiControlHit::MediaTranscriptLangDropdown => {
            let layout = current_layout(ctx, hwnd);
            ctx.state.toggle_dropdown_for_kind(
                DropdownKind::MediaTranscriptLang,
                layout.media_stt_lang_btn,
            );
            ctx.uia_deferred = true;
        }
        UiControlHit::MediaRegenerateTranscript => {
            ctx.state.stt_language = ctx.state.media_transcript_lang.clone();
            let target_asset = ctx.state.media_selected_asset_id.clone();
            spawn_stt_transcription(ctx, target_asset.as_deref(), false);
        }
        UiControlHit::OpenDialog(dlg) => {
            if ctx.state.dialog == ActiveDialog::Export && ctx.state.export_is_busy() && dlg == ActiveDialog::None {
                return;
            }
            if dlg == ActiveDialog::Export && ctx.state.dialog != ActiveDialog::Export && !ctx.state.export_is_busy() {
                ctx.state.reset_export_modal_state();
                ctx.state.export_used_cpu_compositor = ctx.gpu.used_warp_fallback;
            }
            if dlg == ActiveDialog::Settings {
                let probe = probe_stt_runtime(&ctx.state.settings_dir);
                ctx.state.stt_status = probe.summary;
                ctx.state.stt_models_disk_bytes = probe.models_disk_bytes;
                // Smart contextual default tab when opening AI Settings from Chat/Audio/Transcript/Captions.
                if ctx.state.chat_open && ctx.state.focused_input == Some(InputFocusTarget::ChatInput) {
                    ctx.state.settings_tab = SettingsTab::Llm;
                } else if ctx.state.inspector_open {
                    match ctx.state.facet {
                        InspectorFacet::Audio => {
                            ctx.state.settings_tab = SettingsTab::TtsHeygen;
                        }
                        InspectorFacet::Transcript => {
                            if ctx.state.transcript_subtab == crate::ui_model::TranscriptSubtab::Captions {
                                ctx.state.settings_tab = SettingsTab::AudioStt;
                            } else if ctx.state.transcript_insert_open
                                || ctx.state.selected_inserted_clip_id.is_some()
                            {
                                ctx.state.settings_tab = SettingsTab::TtsHeygen;
                            }
                        }
                        _ => {}
                    }
                }
                if crate::settings_store::CLOUD_TTS_ELEVENLABS_ENABLED {
                    spawn_fetch_elevenlabs_voices(ctx, false);
                }
                ctx.state.avatar_profile =
                    crate::avatar_store::load_avatar_profile(&ctx.state.settings_dir);
                ctx.state.avatar_status_msg.clear();
                ctx.state.avatar_capture_error = false;
                if ctx.state.settings_tab == SettingsTab::Avatars {
                    spawn_async_device_refresh(ctx);
                }
            }
            ctx.state.dialog = dlg;
            ctx.state.dialog_scroll_y = 0.0;
            ctx.state.settings_provider_detail_open = false;
            ctx.state.clip_picker_open = false;
            ctx.state.audio_popover_open = false;
            ctx.state.app_menu_open = false;
            ctx.state.presets_menu_open = false;
            ctx.uia_deferred = true;
        }
        UiControlHit::WindowCaption(act) => match act {
            WindowCaptionAction::Minimize => {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                }
            }
            WindowCaptionAction::MaximizeToggle => {
                let zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
                unsafe {
                    let _ = ShowWindow(hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
                }
            }
            WindowCaptionAction::Close => {
                unsafe {
                    let _ = SendMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        },
        UiControlHit::SelectFacet(f) => {
            let had_selection = ctx.state.selected_id.take().is_some();
            ctx.state.commit_and_close_color_picker();
            ctx.state.help_popover_open = false;
            ctx.state.inspector_scroll_y = 0.0;
            if !had_selection && ctx.state.facet == f {
                ctx.state.inspector_open = !ctx.state.inspector_open;
            } else {
                ctx.state.facet = f;
                ctx.state.inspector_open = true;
            }
            if ctx.state.inspector_open
                && matches!(f, InspectorFacet::Transcript | InspectorFacet::Audio)
            {
                spawn_fetch_elevenlabs_voices(ctx, false);
            }
            ctx.uia_deferred = true;
        }
        UiControlHit::ToggleInspectorHelp => {
            ctx.state.help_popover_open = !ctx.state.help_popover_open;
        }
        UiControlHit::ToggleInspectorOpen => {
            ctx.state.inspector_open = !ctx.state.inspector_open;
            ctx.state.help_popover_open = false;
        }
        UiControlHit::PanelControl(act) => {
            match act {
                InspectorControlAction::UploadCustomWallpaper => {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Wallpaper Image", &["png", "jpg", "jpeg"])
                        .pick_file()
                    {
                        let s = path.to_string_lossy().into_owned();
                        ctx.state
                            .apply_panel_action(InspectorControlAction::SelectCustomWallpaper(s));
                    }
                }
                InspectorControlAction::DialogConfirmExport => {
                    if ctx.state.export_is_busy() {
                        return;
                    }
                    let fmt = ctx.state.export_format.clone();
                    let default_name = openscreen_core::export::sanitize_export_filename(
                        &ctx.state.doc.project.title,
                        &fmt,
                    );
                    ctx.state.export_phase = ExportPhase::Configuring;
                    ctx.state.export_error_message = None;
                    ctx.state.export_star_prompt_visible = false;
                    let target = ctx.state.default_export_out.clone().or_else(|| {
                        let filter_lbl = if fmt == "gif" { "Animated GIF" } else { "MP4 Video" };
                        rfd::FileDialog::new()
                            .add_filter(filter_lbl, &[fmt.as_str()])
                            .set_file_name(&default_name)
                            .save_file()
                    });
                    // Keep Export modal OPEN throughout (`EXP-1..EXP-12`).
                    let Some(out_path) = target else {
                        ctx.state.export_phase = ExportPhase::Idle;
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        return;
                    };
                    #[cfg(feature = "compositor-bridge")]
                    {
                        let (w, h) = if fmt == "gif" {
                            let (base_w, base_h) = openscreen_core::scene::compute_export_dimensions(
                                &ctx.state.doc,
                                "Source",
                                Some(&ctx.state.aspect_ratio),
                            );
                            let choices =
                                openscreen_core::export::compute_gif_size_choices(base_w, base_h);
                            let &(_, picked_w, picked_h) = choices
                                .iter()
                                .find(|&&(p, _, _)| p == ctx.state.export_gif_size)
                                .unwrap_or(&choices[2]);
                            (picked_w, picked_h)
                        } else {
                            openscreen_core::scene::compute_export_dimensions(
                                &ctx.state.doc,
                                &ctx.state.export_quality,
                                Some(&ctx.state.aspect_ratio),
                            )
                        };
                        let fps = ctx.state.export_fps;
                        let total_frames = openscreen_core::export::speed_adjusted_output_frame_count(
                            &ctx.state.doc,
                            fps as f64,
                        );
                        let quality = ctx.state.export_quality.clone();
                        let gif_loop = ctx.state.export_gif_loop;
                        let mute_recording = ctx.state.mute_recording;
                        let doc_clone = ctx.state.doc.clone();
                        let job_arc = Arc::clone(&ctx.export_job);
                        ctx.export_cancel.store(false, Ordering::Relaxed);
                        let cancel_flag = Arc::clone(&ctx.export_cancel);
                        let export_ctrl = crate::compositor_bridge::new_export_control();
                        ctx.export_ctrl = Some(export_ctrl.clone());

                        ctx.state.export_running = true;
                        ctx.state.export_cancel_pending = false;
                        ctx.state.export_phase = ExportPhase::Rendering;
                        ctx.state.export_current_frame = 0;
                        ctx.state.export_total_frames = total_frames;
                        ctx.state.export_elapsed_sec = 0.0;
                        if let Ok(mut job) = job_arc.lock() {
                            job.running = true;
                            job.phase = ExportPhase::Rendering;
                            job.progress_frames = 0;
                            job.total_frames = total_frames;
                            job.started_at = Some(Instant::now());
                            job.elapsed_sec = 0.0;
                            job.video_duration_s = 0.0;
                            job.output_bytes = 0;
                            job.used_cpu_fallback = ctx.gpu.used_warp_fallback;
                            job.cancelled = false;
                            job.last_output_path = None;
                            job.finished_msg = None;
                            job.error_msg = None;
                        }
                        ctx.state.status_banner = Some("Exporting…".into());
                        std::thread::spawn(move || {
                            let req = crate::compositor_bridge::NativeExportRequest {
                                doc: &doc_clone,
                                format: &fmt,
                                width: w,
                                height: h,
                                fps,
                                quality_tier: &quality,
                                gif_loop,
                                mute_recording,
                                out_path: &out_path,
                            };
                            let job_for_cb = Arc::clone(&job_arc);
                            let res = crate::compositor_bridge::export_project_native_cancellable(
                                req,
                                cancel_flag,
                                export_ctrl,
                                move |frames| {
                                    if let Ok(mut j) = job_for_cb.lock() {
                                        j.progress_frames = frames;
                                        if j.total_frames > 0 && frames >= j.total_frames {
                                            j.phase = ExportPhase::Writing;
                                        }
                                    }
                                },
                            );
                            if let Ok(mut j) = job_arc.lock() {
                                j.running = false;
                                match res {
                                    Ok(outcome) if outcome.cancelled => {
                                        j.cancelled = true;
                                        j.phase = ExportPhase::Idle;
                                    }
                                    Ok(outcome) => {
                                        let summary = format!(
                                            "Exported {} frames ({:.1}s @ {:.1} fps) in {:.1}s",
                                            outcome.frames,
                                            outcome.video_duration_s,
                                            outcome.fps,
                                            outcome.wall_s
                                        );
                                        j.phase = ExportPhase::Done;
                                        j.elapsed_sec = outcome.wall_s;
                                        j.video_duration_s = outcome.video_duration_s;
                                        j.output_bytes = outcome.output_bytes;
                                        j.used_cpu_fallback = outcome.used_cpu_fallback;
                                        j.last_output_path = Some(outcome.output_path);
                                        j.finished_msg = Some(summary);
                                    }
                                    Err(e) => {
                                        j.phase = ExportPhase::Error;
                                        j.error_msg = Some(format!("{e:#}"));
                                    }
                                }
                            }
                        });
                    }
                    #[cfg(not(feature = "compositor-bridge"))]
                    {
                        let _ = out_path;
                        ctx.state.apply_panel_action(act);
                    }
                }
                InspectorControlAction::CancelExport => {
                    ctx.export_cancel.store(true, Ordering::Relaxed);
                    #[cfg(feature = "compositor-bridge")]
                    if let Some(ref ctrl) = ctx.export_ctrl {
                        let _ = ctrl.cancel();
                    }
                    ctx.state.export_cancel_pending = true;
                    ctx.state.status_banner = Some("Cancelling export…".into());
                }
                InspectorControlAction::RevealExportFile => {
                    if let Some(path) = &ctx.state.export_last_output_path {
                        use std::os::windows::process::CommandExt;
                        let arg = format!("/select,{}", path.display());
                        let _ = std::process::Command::new("explorer.exe")
                            .arg(arg)
                            .creation_flags(0x0800_0000)
                            .spawn();
                    } else {
                        ctx.state.status_banner = Some("No recent export to reveal".into());
                    }
                }
                InspectorControlAction::OpenExportFile => {
                    if let Some(path) = &ctx.state.export_last_output_path {
                        let wide: Vec<u16> = path
                            .to_string_lossy()
                            .encode_utf16()
                            .chain(std::iter::once(0))
                            .collect();
                        unsafe {
                            let _ = ShellExecuteW(
                                hwnd,
                                w!("open"),
                                PCWSTR(wide.as_ptr()),
                                PCWSTR::null(),
                                PCWSTR::null(),
                                SW_SHOWNORMAL,
                            );
                        }
                    }
                }
                InspectorControlAction::ExportStarOnGithub => {
                    ctx.state.apply_panel_action(InspectorControlAction::ExportStarOnGithub);
                    persist_editor_settings(&ctx.state);
                    unsafe {
                        let _ = ShellExecuteW(
                            hwnd,
                            w!("open"),
                            w!("https://github.com/getopenscreen/openscreen"),
                            PCWSTR::null(),
                            PCWSTR::null(),
                            SW_SHOWNORMAL,
                        );
                    }
                }
                InspectorControlAction::DismissExportStarPrompt => {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::DismissExportStarPrompt);
                    persist_editor_settings(&ctx.state);
                }
                InspectorControlAction::CloseExportModal => {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::CloseExportModal);
                }
                InspectorControlAction::PresetRevealFolder => {
                    use std::os::windows::process::CommandExt;
                    let dir = crate::presets_store::StylePresetStore::new(&ctx.state.settings_dir)
                        .presets_dir();
                    if let Err(err) = std::fs::create_dir_all(&dir) {
                        eprintln!("[win_shell] create presets dir failed: {err}");
                    }
                    if let Err(err) = std::process::Command::new("explorer.exe")
                        .arg(&dir)
                        .creation_flags(0x0800_0000)
                        .spawn()
                    {
                        ctx.state.status_banner = Some(format!("Explorer failed: {err}"));
                    } else {
                        ctx.state.status_banner = Some(format!("Opened {}", dir.display()));
                    }
                }
                InspectorControlAction::ApplyMcpPort => {
                    match ctx.state.mcp_port_draft.trim().parse::<u16>() {
                        Ok(port) if port >= 1024 => {
                            ctx.state.mcp_status.port = port;
                            let persisted = ctx.state.to_persisted_settings();
                            ctx.state.mcp_status = ctx
                                .mcp_runtime
                                .apply_settings(&persisted.mcp_settings, &ctx.state.mcp_status.token);
                            persist_editor_settings(&ctx.state);
                            ctx.state.focused_input = None;
                            ctx.state.settings_status_line = format!("MCP port set to {port}");
                            ctx.state.status_banner = Some(ctx.state.mcp_status.url.clone());
                        }
                        _ => {
                            ctx.state.settings_status_line = "Enter a valid port (1024-65535)".into();
                        }
                    }
                }
                InspectorControlAction::RegenerateMcpToken => {
                    let vault = open_native_vault();
                    let tok = crate::mcp_runtime::regenerate_mcp_token(
                        vault.as_ref(),
                        &ctx.state.settings_dir,
                    );
                    let persisted = ctx.state.to_persisted_settings();
                    ctx.state.mcp_status = ctx.mcp_runtime.apply_settings(&persisted.mcp_settings, &tok);
                    ctx.state.settings_status_line = "Regenerated MCP bearer token".into();
                    ctx.state.status_banner = Some("Regenerated MCP bearer token".into());
                }
                InspectorControlAction::CopyMcpToken
                | InspectorControlAction::CopyMcpClaudeCmd
                | InspectorControlAction::CopyMcpCodexCmd => {
                    let text = match act {
                        InspectorControlAction::CopyMcpToken => ctx.state.mcp_status.token.clone(),
                        InspectorControlAction::CopyMcpClaudeCmd => {
                            crate::mcp_runtime::claude_code_command(
                                &ctx.state.mcp_status.url,
                                &ctx.state.mcp_status.token,
                            )
                        }
                        _ => crate::mcp_runtime::codex_command(&ctx.state.mcp_status.url),
                    };
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(text);
                        let msg = "Copied to clipboard".to_string();
                        ctx.state.settings_status_line = msg.clone();
                        ctx.state.status_banner = Some(msg);
                    }
                }
                InspectorControlAction::TranslateCaptions => {
                    if ctx.state.caption_translating {
                        return;
                    }
                    let vault = open_native_vault();
                    let env_keys = get_provider_definition(&ctx.state.provider_id)
                        .map(|d| d.env_keys)
                        .unwrap_or(&[]);
                    let api_key = resolve_provider_api_key(
                        vault.as_ref(),
                        &ctx.state.provider_id,
                        env_keys,
                    )
                    .ok()
                    .and_then(|(s, _)| s)
                    .unwrap_or_default();
                    let target_lang = ctx.state.caption_target_lang.clone();
                    // Collect untranslated speech segments across ALL timeline assets (`F1-4`).
                    let mut clip_batches: Vec<(String, Vec<(String, String)>)> = Vec::new();
                    let mut seen_assets = std::collections::HashSet::new();
                    let mut all_transcripts: Vec<&AxcutTranscript> = Vec::new();
                    for clip in &ctx.state.doc.timeline.clips {
                        if seen_assets.insert(clip.asset_id.clone()) {
                            if let Some(tr) = ctx
                                .state
                                .doc
                                .transcripts
                                .iter()
                                .find(|t| t.asset_id == clip.asset_id)
                            {
                                all_transcripts.push(tr);
                            }
                        }
                    }
                    if all_transcripts.is_empty() {
                        if let Some(tr) = ctx.state.doc.transcript.as_ref() {
                            all_transcripts.push(tr);
                        }
                    }
                    let all_existing_translations =
                        openscreen_core::captions::read_caption_translations(&ctx.state.doc);
                    let existing_lang_tr = all_existing_translations.get(&target_lang);
                    let mut already_done = 0usize;
                    for tr in all_transcripts {
                        let existing_map =
                            existing_lang_tr.and_then(|t| t.by_asset.get(&tr.asset_id));
                        let mut segs: Vec<(String, String)> = Vec::new();
                        if !tr.segments.is_empty() {
                            for s in &tr.segments {
                                if s.kind != TranscriptSegmentKind::Speech || s.text.trim().is_empty()
                                {
                                    continue;
                                }
                                let already = existing_map
                                    .and_then(|m| m.get(&s.id))
                                    .is_some_and(|v| !v.trim().is_empty());
                                if already {
                                    already_done += 1;
                                } else {
                                    segs.push((s.id.clone(), s.text.clone()));
                                }
                            }
                        } else if !tr.words.is_empty() {
                            let seg_id = tr
                                .words
                                .first()
                                .map(|w| w.segment_id.clone())
                                .unwrap_or_else(|| "seg_0".into());
                            let already = existing_map
                                .and_then(|m| m.get(&seg_id))
                                .is_some_and(|v| !v.trim().is_empty());
                            if already {
                                already_done += 1;
                            } else {
                                segs.push((
                                    seg_id,
                                    tr.words
                                        .iter()
                                        .map(|w| w.text.as_str())
                                        .collect::<Vec<_>>()
                                        .join(" "),
                                ));
                            }
                        }
                        if !segs.is_empty() {
                            clip_batches.push((tr.asset_id.clone(), segs));
                        }
                    }
                    if clip_batches.is_empty() {
                        if already_done > 0 {
                            ctx.state.caption_language = target_lang.clone();
                            ctx.state.caption_translate_error = None;
                            ctx.state.scene_dirty = true;
                            ctx.state.status_banner = Some(format!(
                                "All {already_done} segments already translated to {target_lang}"
                            ));
                        } else {
                            let msg = "No transcript segments to translate".to_string();
                            ctx.state.caption_translate_error = Some(msg.clone());
                            ctx.state.status_banner = Some(msg);
                        }
                    } else if api_key.is_empty() {
                        let msg = format!(
                            "Configure {} API key in Settings to translate",
                            ctx.state.provider_id
                        );
                        ctx.state.caption_translate_error = Some(msg.clone());
                        ctx.state.status_banner = Some(msg);
                    } else {
                        let ai_arc = Arc::clone(&ctx.ai_job);
                        if let Ok(mut j) = ai_arc.lock() {
                            j.running = true;
                            j.caption_translating_done = false;
                            j.pending_caption_error = None;
                        }
                        ctx.state.caption_translating = true;
                        ctx.state.caption_translate_error = None;
                        let provider_id = ctx.state.provider_id.clone();
                        let model = ctx.state.model_id.clone();
                        let base_override = (!ctx.state.llm_base_url.trim().is_empty())
                            .then(|| ctx.state.llm_base_url.trim().to_string());
                        ctx.state.status_banner =
                            Some(format!("Translating captions -> {target_lang}..."));
                        std::thread::spawn(move || {
                            let mut total_count = 0usize;
                            let mut batch_results = Vec::new();
                            let mut first_err: Option<String> = None;
                            for (aid, segs) in clip_batches {
                                match crate::transcript_ops::translate_segments_via_llm(
                                    &provider_id,
                                    &model,
                                    base_override.as_deref(),
                                    api_key.clone(),
                                    &target_lang,
                                    &segs,
                                ) {
                                    Ok(map) => {
                                        total_count += map.len();
                                        batch_results.push((aid, target_lang.clone(), map));
                                    }
                                    Err(e) => {
                                        first_err = Some(format!("Translate failed: {e:#}"));
                                        break;
                                    }
                                }
                            }
                            if let Ok(mut j) = ai_arc.lock() {
                                j.running = false;
                                j.caption_translating_done = true;
                                if !batch_results.is_empty() {
                                    j.pending_caption_translations.extend(batch_results);
                                }
                                if let Some(err) = first_err {
                                    j.pending_caption_error = Some(err.clone());
                                    j.pending_status = Some(err);
                                } else {
                                    j.pending_caption_error = None;
                                    j.pending_status = Some(format!(
                                        "Translated {total_count} segments ({target_lang})"
                                    ));
                                }
                            }
                        });
                    }
                }
                InspectorControlAction::ChatCancelTurn => {
                    ctx.chat_cancel.store(true, Ordering::Relaxed);
                    ctx.state.chat_running = false;
                    ctx.state.chat_stream_partial.clear();
                    ctx.state.chat_active_steps.clear();
                    if let Ok(mut j) = ctx.ai_job.lock() {
                        j.chat_running = false;
                        j.chat_stream_partial.clear();
                        j.chat_active_steps.clear();
                    }
                    ctx.state.chat_messages.push("Assistant: [Cancelled by user]".into());
                    ctx.state.status_banner = Some("Cancelled AI turn".into());
                }
                InspectorControlAction::RefreshLlmModels => {
                    spawn_refresh_llm_models(ctx);
                }
                InspectorControlAction::SaveLlmApiKey => {
                    let draft = ctx.state.settings_api_key_draft.trim().to_string();
                    if draft.is_empty() {
                        if ctx.state.settings_api_key_status != "Not set" {
                            let msg = format!(
                                "Saved settings for `{}` (using existing key)",
                                ctx.state.provider_id
                            );
                            ctx.state.settings_status_line = msg.clone();
                            ctx.state.status_banner = Some(msg);
                        } else {
                            let msg = "Type or paste an API key first".to_string();
                            ctx.state.settings_status_line = msg.clone();
                            ctx.state.status_banner = Some(msg);
                        }
                    } else {
                        let vault = open_native_vault();
                        let acct = llm_secret_account(&ctx.state.provider_id);
                        match vault.set_secret(&acct, &SecretString::new(draft)) {
                            Ok(()) => {
                                ctx.state.settings_api_key_draft.clear();
                                ctx.state.refresh_credential_statuses(vault.as_ref());
                                let msg = format!("Saved key for `{}` in Windows Vault", ctx.state.provider_id);
                                ctx.state.settings_status_line = msg.clone();
                                ctx.state.status_banner = Some(msg);
                            }
                            Err(e) => {
                                ctx.state.settings_status_line = format!("Vault write failed: {e:#}");
                            }
                        }
                    }
                    persist_editor_settings(&ctx.state);
                }
                InspectorControlAction::ClearLlmApiKey => {
                    let vault = open_native_vault();
                    if let Err(err) = vault.delete_secret(&llm_secret_account(&ctx.state.provider_id)) {
                        eprintln!("[win_shell] delete LLM secret failed: {err:#}");
                    }
                    if ctx.state.provider_id == "fal" {
                        let _ = vault.delete_secret("openscreen.tts.fal");
                    }
                    ctx.state.settings_api_key_draft.clear();
                    ctx.state.refresh_credential_statuses(vault.as_ref());
                    let msg = format!("Cleared key for `{}`", ctx.state.provider_id);
                    ctx.state.settings_status_line = msg.clone();
                    ctx.state.status_banner = Some(msg);
                }
                InspectorControlAction::TestLlmConnection => {
                    if ctx.state.settings_testing_llm {
                        return;
                    }
                    let vault = open_native_vault();
                    let env_keys = get_provider_definition(&ctx.state.provider_id)
                        .map(|d| d.env_keys)
                        .unwrap_or(&[]);
                    let draft_key = ctx.state.settings_api_key_draft.trim().to_string();
                    let api_key = resolve_provider_api_key(vault.as_ref(), &ctx.state.provider_id, env_keys)
                        .ok()
                        .and_then(|(s, _)| s)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| SecretString::new(draft_key));
                    let base_override = (!ctx.state.llm_base_url.trim().is_empty())
                        .then(|| ctx.state.llm_base_url.trim().to_string());
                    let local_url = ctx.state.provider_id == "openai-compatible"
                        && base_override
                            .as_deref()
                            .is_some_and(|u| u.starts_with("http://127.0.0.1") || u.starts_with("http://localhost"));
                    if api_key.is_empty() && !local_url {
                        let msg = format!(
                            "Missing API key for `{}` — click API Key, paste key, and Save",
                            ctx.state.provider_id
                        );
                        ctx.state.settings_status_line = msg.clone();
                        ctx.state.status_banner = Some(msg);
                    } else {
                        match HttpsTransportConfig::for_provider(
                            &ctx.state.provider_id,
                            api_key,
                            base_override.as_deref(),
                        ) {
                            Ok(cfg) => {
                                let ai_arc = Arc::clone(&ctx.ai_job);
                                if let Ok(mut j) = ai_arc.lock() {
                                    j.running = true;
                                    j.llm_test_done = false;
                                }
                                ctx.state.settings_testing_llm = true;
                                let provider_id = ctx.state.provider_id.clone();
                                let model_id = ctx.state.model_id.clone();
                                let doc_clone = ctx.state.doc.clone();
                                ctx.state.settings_status_line = format!("Testing `{provider_id}`...");
                                std::thread::spawn(move || {
                                    let mut transport = HttpsSseTransport::new(cfg);
                                    let loop_cfg = AgentLoopConfig {
                                        provider_id: provider_id.clone(),
                                        model: model_id,
                                        allow_agent_edits: false,
                                        reasoning_effort: None,
                                        max_turns: 1,
                                    };
                                    let res = run_agent_loop(&doc_clone, &[], "Reply OK.", &loop_cfg, &mut transport);
                                    if let Ok(mut j) = ai_arc.lock() {
                                        j.running = false;
                                        j.llm_test_done = true;
                                        let msg = match res {
                                            Ok(out) => {
                                                let snippet: String = out.answer.trim().chars().take(48).collect();
                                                format!("Connected `{provider_id}`: {snippet}")
                                            }
                                            Err(err) => format!("Connection failed: {err:#}"),
                                        };
                                        j.pending_settings_status = Some(msg.clone());
                                        j.pending_status = Some(msg);
                                    }
                                });
                            }
                            Err(err) => {
                                ctx.state.settings_status_line = format!("Config error: {err:#}");
                            }
                        }
                    }
                }
                InspectorControlAction::SaveTtsApiKey => {
                    let draft = ctx.state.settings_tts_key_draft.trim().to_string();
                    let (tts_id, label, _, _) = TTS_PROVIDER_SPECS
                        [ctx.state.tts_provider_idx % TTS_PROVIDER_SPECS.len()];
                    if draft.is_empty() {
                        ctx.state.settings_status_line = "Type or paste a TTS API key first".into();
                    } else {
                        let vault = open_native_vault();
                        match vault.set_secret(&tts_secret_account(tts_id), &SecretString::new(draft)) {
                            Ok(()) => {
                                ctx.state.settings_tts_key_draft.clear();
                                ctx.state.refresh_credential_statuses(vault.as_ref());
                                if tts_id == "elevenlabs"
                                    && crate::settings_store::CLOUD_TTS_ELEVENLABS_ENABLED
                                {
                                    ctx.state.elevenlabs_voices_loaded = false;
                                    ctx.state.elevenlabs_key_caps_probed = false;
                                    spawn_fetch_elevenlabs_voices(ctx, true);
                                    spawn_probe_elevenlabs_caps(ctx, true);
                                }
                                let msg = format!("Saved {label} key in Windows Vault");
                                ctx.state.settings_status_line = msg.clone();
                                ctx.state.status_banner = Some(msg);
                            }
                            Err(e) => {
                                ctx.state.settings_status_line = format!("Vault write failed: {e:#}");
                            }
                        }
                    }
                }
                InspectorControlAction::ClearTtsApiKey => {
                    let (tts_id, label, _, _) = TTS_PROVIDER_SPECS
                        [ctx.state.tts_provider_idx % TTS_PROVIDER_SPECS.len()];
                    let vault = open_native_vault();
                    if let Err(err) = vault.delete_secret(&tts_secret_account(tts_id)) {
                        eprintln!("[win_shell] delete TTS secret failed: {err:#}");
                    }
                    if tts_id == "fal" {
                        let _ = vault.delete_secret("openscreen.tts.fal");
                    }
                    ctx.state.settings_tts_key_draft.clear();
                    if tts_id == "elevenlabs" {
                        ctx.state.elevenlabs_key_caps = None;
                        ctx.state.elevenlabs_key_caps_loading = false;
                        ctx.state.elevenlabs_key_caps_probed = false;
                    }
                    ctx.state.refresh_credential_statuses(vault.as_ref());
                    ctx.state.settings_status_line = format!("Cleared {label} key");
                }
                InspectorControlAction::GenerateVoiceover => {
                    spawn_tts_synthesis(ctx);
                }
                InspectorControlAction::OpenVoiceSettings => {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::OpenVoiceSettings);
                    if crate::settings_store::CLOUD_TTS_ELEVENLABS_ENABLED {
                        spawn_fetch_elevenlabs_voices(ctx, false);
                        spawn_probe_elevenlabs_caps(ctx, false);
                    }
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::OpenElevenLabsSetupGuide => {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::OpenElevenLabsSetupGuide);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::OpenExternalUrl(url) => {
                    if url.starts_with("https://") {
                        let ok = open_url_in_browser(hwnd, url);
                        ctx.state.status_banner = Some(if ok {
                            if url.contains("fal.ai") {
                                "Opened fal.ai in your browser".into()
                            } else if url.contains("elevenlabs.io") {
                                "Opened ElevenLabs API Keys in your browser".into()
                            } else {
                                format!("Opened {url} in your browser")
                            }
                        } else {
                            format!("Open in browser: {url}")
                        });
                    }
                    ctx.needs_render = true;
                }
                InspectorControlAction::DialogSettingsTab(tab) => {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::DialogSettingsTab(tab));
                    if tab == SettingsTab::Avatars {
                        spawn_async_device_refresh(ctx);
                        ctx.state.avatar_capture_error = false;
                        ctx.state.avatar_profile =
                            crate::avatar_store::load_avatar_profile(&ctx.state.settings_dir);
                        ctx.state.avatar_status_msg.clear();
                    } else if ctx.state.avatar_capture_recording {
                        cancel_avatar_guided_capture(ctx);
                    }
                    if tab == SettingsTab::TtsHeygen
                        && crate::settings_store::CLOUD_TTS_ELEVENLABS_ENABLED
                    {
                        spawn_fetch_elevenlabs_voices(ctx, false);
                        spawn_probe_elevenlabs_caps(ctx, false);
                    }
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::OpenTranscriptInsertCard => {
                    if ctx.state.playing {
                        toggle_play_pause(ctx);
                    }
                    ctx.input_all_selected = false;
                    ctx.state
                        .apply_panel_action(InspectorControlAction::OpenTranscriptInsertCard);
                    if crate::settings_store::CLOUD_TTS_ELEVENLABS_ENABLED {
                        spawn_fetch_elevenlabs_voices(ctx, false);
                    }
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::BeginInlineEditInsertedClip(cid) => {
                    if ctx.state.playing {
                        toggle_play_pause(ctx);
                    }
                    ctx.input_all_selected = false;
                    ctx.state.begin_inline_edit_inserted_clip(&cid);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::RefreshElevenLabsVoices => {
                    if crate::settings_store::CLOUD_TTS_ELEVENLABS_ENABLED {
                        spawn_fetch_elevenlabs_voices(ctx, true);
                    }
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::CloneVoiceFromRecording => {
                    spawn_clone_voice_from_recording(ctx);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::ResetProjectVoiceClone => {
                    spawn_reset_project_voice_clone(ctx);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::SelectSettingsTtsVoice(_)
                | InspectorControlAction::SelectElevenLabsModel(_)
                | InspectorControlAction::SelectFalVoiceModel(_)
                | InspectorControlAction::SelectFalVideoModel(_)
                | InspectorControlAction::SelectFalVideoResolution(_)
                | InspectorControlAction::SelectFalLipsyncMode(_) => {
                    ctx.state.apply_panel_action(act);
                    if let Err(err) = save_persisted_settings(
                        &ctx.state.settings_dir,
                        &ctx.state.to_persisted_settings(),
                    ) {
                        eprintln!("[win_shell] save selected TTS settings failed: {err:#}");
                    }
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::SelectAvatarModel(_)
                | InspectorControlAction::SelectAvatarResolution(_) => {
                    ctx.state.apply_panel_action(act);
                    if let Err(err) = crate::avatar_store::save_avatar_profile(
                        &ctx.state.settings_dir,
                        &ctx.state.avatar_profile,
                    ) {
                        ctx.state.avatar_status_msg = format!("Save avatar settings failed: {err:#}");
                    }
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::AvatarStartGuidedCapture => {
                    start_avatar_guided_capture(ctx);
                }
                InspectorControlAction::AvatarStopGuidedCapture => {
                    finish_avatar_guided_capture(ctx);
                }
                InspectorControlAction::AvatarCancelGuidedCapture => {
                    cancel_avatar_guided_capture(ctx);
                }
                InspectorControlAction::AvatarImportPortrait => {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title("Choose avatar portrait image")
                        .add_filter("Image", &["png", "jpg", "jpeg", "webp"])
                        .pick_file()
                    {
                        if let Some(old) = ctx.state.avatar_profile.portrait_path.as_deref() {
                            ctx.gpu.invalidate_file_bitmap(old);
                        }
                        match crate::avatar_store::import_avatar_portrait(
                            &ctx.state.settings_dir,
                            &path,
                        ) {
                            Ok(prof) => {
                                if let Some(new_p) = prof.portrait_path.as_deref() {
                                    ctx.gpu.invalidate_file_bitmap(new_p);
                                }
                                ctx.state.avatar_profile = prof;
                                ctx.state.avatar_status_msg = "Portrait imported".into();
                                ctx.state.avatar_capture_error = false;
                            }
                            Err(err) => {
                                ctx.state.avatar_status_msg = format!("Import portrait failed: {err:#}");
                            }
                        }
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        ctx.uia_deferred = true;
                    }
                }
                InspectorControlAction::AvatarImportVoice => {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title("Choose voice sample (10–15s clear speech)")
                        .add_filter("Audio / Video", &["wav", "mp3", "m4a", "ogg", "flac", "mp4"])
                        .pick_file()
                    {
                        match crate::avatar_store::import_avatar_voice_sample(
                            &ctx.state.settings_dir,
                            &path,
                            None,
                        ) {
                            Ok(prof) => {
                                let d = prof.voice_duration_sec.unwrap_or(0.0);
                                ctx.state.avatar_profile = prof;
                                ctx.state.avatar_status_msg =
                                    format!("Voice sample imported ({d:.1}s)");
                                ctx.state.avatar_capture_error = false;
                            }
                            Err(err) => {
                                ctx.state.avatar_status_msg = format!("Import voice failed: {err:#}");
                            }
                        }
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        ctx.uia_deferred = true;
                    }
                }
                InspectorControlAction::AvatarClearProfile => {
                    if let Some(old) = ctx.state.avatar_profile.portrait_path.as_deref() {
                        ctx.gpu.invalidate_file_bitmap(old);
                    }
                    match crate::avatar_store::clear_avatar_profile(&ctx.state.settings_dir) {
                        Ok(prof) => {
                            ctx.state.avatar_profile = prof;
                            ctx.state.avatar_status_msg = "Personal avatar cleared".into();
                            ctx.state.avatar_capture_error = false;
                        }
                        Err(err) => {
                            ctx.state.avatar_status_msg = format!("Clear avatar failed: {err:#}");
                        }
                    }
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::OpenAvatarStudioSettings => {
                    spawn_async_device_refresh(ctx);
                    ctx.state.avatar_capture_error = false;
                    ctx.state.avatar_status_msg.clear();
                    ctx.state.avatar_profile =
                        crate::avatar_store::load_avatar_profile(&ctx.state.settings_dir);
                    ctx.state
                        .apply_panel_action(InspectorControlAction::OpenAvatarStudioSettings);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::SwitchClipCameraSource(_) => {
                    ctx.state.apply_panel_action(act);
                    ctx.gpu.reset_compositor_session();
                    ctx.cam_sidebar_path = None;
                    spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::GenerateLayoutAvatarFromAudio => {
                    spawn_layout_avatar_job(ctx, true);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::GenerateLayoutAvatarFromScript => {
                    spawn_layout_avatar_job(ctx, false);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::OpenAvatarScriptStudio => {
                    if ctx.state.playing {
                        toggle_play_pause(ctx);
                    }
                    ctx.state.avatar_profile =
                        crate::avatar_store::load_avatar_profile(&ctx.state.settings_dir);
                    ctx.state.open_avatar_script_studio();
                    ctx.gpu.clear_edit_clip_preview();
                    ctx.layout_dirty = true;
                    let layout = current_layout(ctx, hwnd);
                    let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                    ctx.gpu
                        .submit_async_video_target(&ctx.state, &layout, scale, false);
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::AvatarStudioGenerate => {
                    spawn_layout_avatar_timeline_job(ctx);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::DialogCancel => {
                    if matches!(
                        ctx.state.dialog,
                        ActiveDialog::EditClip | ActiveDialog::AvatarScriptStudio
                    ) {
                        ctx.gpu.clear_edit_clip_preview();
                    }
                    ctx.state.apply_panel_action(InspectorControlAction::DialogCancel);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::CancelLayoutAvatarGen => {
                    ctx.tts_cancel.store(true, Ordering::Relaxed);
                    ctx.state.layout_avatar_busy = false;
                    ctx.state.layout_avatar_started = None;
                    ctx.state.layout_avatar_step = 0;
                    ctx.state.layout_avatar_progress.clear();
                    ctx.state.status_banner = Some("Cancelled AI Avatar generation".into());
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::SubmitTranscriptInsert => {
                    spawn_inserted_speech_job(ctx, None);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::CancelTranscriptInsert => {
                    ctx.tts_cancel.store(true, Ordering::Relaxed);
                    ctx.state.transcript_insert_busy = false;
                    ctx.state.updating_inserted_clip_id = None;
                    ctx.state.transcript_insert_status.clear();
                    ctx.state.inserted_clip_status.clear();
                    ctx.state.status_banner = Some("Cancelled inserted speech generation".into());
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::RegenerateInsertedSpeechClip(cid) => {
                    spawn_inserted_speech_job(ctx, Some(cid));
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::DeleteInsertedSpeechClip(_) => {
                    ctx.state.apply_panel_action(act);
                    let max_t = raw_timeline_duration_sec(&ctx.state.doc).max(0.0);
                    ctx.state.timeline_sec = ctx.state.timeline_sec.clamp(0.0, max_t);
                    ctx.state.sync_legacy_speed_regions();
                    ctx.gpu.reset_compositor_session();
                    spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                    ctx.audio_clock.request_seek(ctx.state.timeline_sec);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::CancelTtsSynthesis => {
                    ctx.tts_cancel.store(true, Ordering::Relaxed);
                    ctx.state.tts_running = false;
                    ctx.state.status_banner = Some("Cancelled AI Speech generation".into());
                }
                InspectorControlAction::TranscribeActiveClip => {
                    let target_asset = if ctx.state.mode == EditorWorkspaceMode::Media {
                        ctx.state.media_selected_asset_id.clone()
                    } else {
                        None
                    };
                    spawn_stt_transcription(ctx, target_asset.as_deref(), false);
                }
                InspectorControlAction::CancelSttTranscription => {
                    ctx.stt_cancel.store(true, Ordering::Relaxed);
                    ctx.stt_queue.clear();
                    ctx.state.stt_phase = SttPhase::Idle;
                    ctx.state.stt_progress_pct = 0.0;
                    ctx.state.stt_progress_label.clear();
                    ctx.state.status_banner = Some("Cancelled transcription".into());
                }
                InspectorControlAction::OpenDropdown(kind) => {
                    if ctx.state.dialog == ActiveDialog::Settings
                        && ctx.state.settings_tab == SettingsTab::Avatars
                        && matches!(kind, DropdownKind::RecMicDevice | DropdownKind::RecCamDevice)
                    {
                        // A microphone may have just been connected after a failed take.
                        spawn_async_device_refresh(ctx);
                    }
                    if matches!(
                        kind,
                        DropdownKind::SettingsTtsVoice
                            | DropdownKind::TranscriptInsertVoice
                            | DropdownKind::InsertedClipVoice
                    ) && crate::settings_store::CLOUD_TTS_ELEVENLABS_ENABLED
                    {
                        spawn_fetch_elevenlabs_voices(ctx, false);
                    }
                    let layout = current_layout(ctx, hwnd);
                    let anchor = layout
                        .dialog_controls
                        .iter()
                        .chain(layout.inspector_controls.iter())
                        .chain(layout.presets_controls.iter())
                        .chain(layout.clip_picker_controls.iter())
                        .chain(layout.chat_controls.iter())
                        .find(|c| c.action == InspectorControlAction::OpenDropdown(kind))
                        .map(|c| c.rect)
                        .unwrap_or(crate::ui_model::RectF {
                            x: layout.width * 0.5 - 110.0,
                            y: layout.height * 0.35,
                            width: 220.0,
                            height: 30.0,
                        });
                    ctx.state.toggle_dropdown_for_kind(kind, anchor);
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::RunMigrationDryRun => {
                    run_vault_migration_into_ui(ctx, true);
                }
                InspectorControlAction::RunMigrationApply => {
                    run_vault_migration_into_ui(ctx, false);
                }
                InspectorControlAction::OpenColorPicker(target) => {
                    let layout = current_layout(ctx, hwnd);
                    let anchor = layout
                        .inspector_controls
                        .iter()
                        .find(|c| {
                            matches!(
                                c.action,
                                InspectorControlAction::OpenColorPicker(t) if t == target
                            )
                        })
                        .map(|c| c.rect)
                        .unwrap_or(crate::ui_model::RectF {
                            x: layout.inspector.x + layout.inspector.width - 58.0,
                            y: layout.inspector.y + 220.0,
                            width: 44.0,
                            height: 34.0,
                        });
                    ctx.state.open_color_picker(target, anchor);
                    ctx.layout_dirty = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::UploadCustomCamBg => {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Background Image", &["png", "jpg", "jpeg", "webp"])
                        .pick_file()
                    {
                        let s = path.to_string_lossy().into_owned();
                        ctx.state
                            .apply_panel_action(InspectorControlAction::SetCamCustomBg(s));
                        ctx.state.status_banner = Some("Updated camera custom background".into());
                    }
                }
                InspectorControlAction::RecordVoiceoverToggle => {
                    ctx.state.audio_popover_open = false;
                    open_or_stop_voiceover_bar(ctx);
                }
                InspectorControlAction::VoiceoverBarStart => {
                    start_voiceover_take(ctx);
                }
                InspectorControlAction::VoiceoverBarPauseResume => {
                    toggle_voiceover_pause(ctx);
                }
                InspectorControlAction::VoiceoverBarStop => {
                    stop_and_commit_voiceover_take(ctx);
                }
                InspectorControlAction::VoiceoverBarCancel => {
                    cancel_voiceover_take(ctx);
                }
                InspectorControlAction::VoiceoverBarImportFile
                | InspectorControlAction::ImportAudioTrack => {
                    ctx.state.audio_popover_open = false;
                    import_audio_track_dialog(ctx);
                }
                InspectorControlAction::SetAudioTrackGainDb(_)
                | InspectorControlAction::SetAudioTrackFadeInMs(_)
                | InspectorControlAction::SetAudioTrackFadeOutMs(_)
                | InspectorControlAction::ToggleAudioTrackMute
                | InspectorControlAction::ToggleAudioTrackLoop
                | InspectorControlAction::ResetSelectedAudioTrack => {
                    ctx.state.apply_panel_action(act);
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                }
                InspectorControlAction::ToggleNotesWindow => {
                    toggle_notes_window(hwnd, ctx);
                }
                InspectorControlAction::RecChangeFolder => {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        ctx.state.recordings_dir_override = Some(dir.clone());
                        ctx.state.refresh_recordings_entries();
                        if let Err(err) = save_persisted_settings(
                            &ctx.state.settings_dir,
                            &ctx.state.to_persisted_settings(),
                        ) {
                            eprintln!("[win_shell] save_persisted_settings failed: {err:#}");
                        }
                        ctx.state.status_banner = Some(format!("Folder: {}", dir.display()));
                    }
                }
                InspectorControlAction::RecResetFolder => {
                    ctx.state.recordings_dir_override = None;
                    ctx.state.refresh_recordings_entries();
                    if let Err(err) = save_persisted_settings(
                        &ctx.state.settings_dir,
                        &ctx.state.to_persisted_settings(),
                    ) {
                        eprintln!("[win_shell] save_persisted_settings failed: {err:#}");
                    }
                    ctx.state.status_banner = Some("Reset recordings folder to default".into());
                }
                InspectorControlAction::RecOpenFolder => {
                    use std::os::windows::process::CommandExt;
                    let dir = ctx.state.effective_recordings_dir();
                    if let Err(err) = std::fs::create_dir_all(&dir) {
                        eprintln!("[win_shell] create recordings dir failed: {err}");
                    }
                    if let Err(err) = std::process::Command::new("explorer.exe")
                        .arg(&dir)
                        .creation_flags(0x0800_0000)
                        .spawn()
                    {
                        ctx.state.status_banner = Some(format!("Explorer failed: {err}"));
                    }
                }
                InspectorControlAction::ManageRecRefresh => {
                    refresh_managed_recordings_state(ctx);
                }
                InspectorControlAction::ManageRecOpen(path) => {
                    if path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("openscreen"))
                    {
                        guard_or_run_destructive_action(
                            hwnd,
                            ctx,
                            PendingUnsavedAction::Open(Some(path)),
                        );
                    } else {
                        import_media_file_path(ctx, path);
                    }
                }
                InspectorControlAction::ManageRecReveal(path) => {
                    use std::os::windows::process::CommandExt;
                    let arg = format!("/select,{}", path.display());
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(arg)
                        .creation_flags(0x0800_0000)
                        .spawn();
                }
                InspectorControlAction::OpenRecordSourcePicker => {
                    ctx.state.dialog_scroll_y = 0.0;
                    ctx.state.apply_panel_action(InspectorControlAction::OpenRecordSourcePicker);
                    spawn_async_source_refresh(ctx);
                    spawn_async_thumbnail_refresh(ctx);
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::RefreshRecordSources => {
                    ctx.state.apply_panel_action(InspectorControlAction::RefreshRecordSources);
                    spawn_async_source_refresh(ctx);
                    spawn_async_thumbnail_refresh(ctx);
                }
                InspectorControlAction::SelectRecordSourceById(id) => {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::SelectRecordSourceById(id));
                    ctx.hud.source_chosen = ctx.state.rec_source_chosen;
                    if let Some(src) = ctx.state.rec_sources.get(ctx.state.rec_source_idx) {
                        ctx.hud.source_label = format_hud_source_label(&src.label);
                        ctx.hud.recompute_layout();
                        ctx.hud_needs_paint = true;
                    }
                }
                InspectorControlAction::ManageRecDelete(path) => {
                    let is_open = ctx
                        .state
                        .managed_recordings
                        .iter()
                        .find(|b| b.primary_path == path)
                        .is_some_and(|b| b.in_open_project);
                    if is_open {
                        ctx.state.status_banner =
                            Some("Cannot delete a recording used by the open project".into());
                    } else {
                        let sidecars = crate::recordings_store::collect_recording_sidecars(&path);
                        match move_path_to_recycle_bin(&path) {
                            Ok(()) => {
                                for sc in sidecars {
                                    let _ = move_path_to_recycle_bin(&sc);
                                }
                                refresh_managed_recordings_state(ctx);
                                ctx.state.status_banner =
                                    Some("Moved recording and sidecars to Recycle Bin".into());
                            }
                            Err(err) => {
                                ctx.state.status_banner = Some(format!("Delete failed: {err:#}"));
                            }
                        }
                    }
                }
                InspectorControlAction::ManageRecConfirmDelete => {
                    let selected: Vec<PathBuf> =
                        ctx.state.managed_recordings_selected.iter().cloned().collect();
                    let mut deleted = 0usize;
                    let mut failed = 0usize;
                    for primary in selected {
                        let Some(bundle) = ctx
                            .state
                            .managed_recordings
                            .iter()
                            .find(|b| b.primary_path == primary)
                            .cloned()
                        else {
                            continue;
                        };
                        if bundle.in_open_project {
                            continue;
                        }
                        if move_path_to_recycle_bin(&bundle.primary_path).is_ok() {
                            for sc in &bundle.sidecars {
                                let _ = move_path_to_recycle_bin(sc);
                            }
                            deleted += 1;
                        } else {
                            failed += 1;
                        }
                    }
                    ctx.state.managed_recordings_selected.clear();
                    ctx.state.managed_recordings_confirm_delete = false;
                    refresh_managed_recordings_state(ctx);
                    ctx.state.status_banner = Some(if failed > 0 {
                        format!("Moved {deleted} recording(s) to Recycle Bin ({failed} failed)")
                    } else {
                        format!("Moved {deleted} recording(s) to Recycle Bin")
                    });
                }
                InspectorControlAction::UnsavedDiscard => {
                    if ctx.state.export_is_busy() {
                        ctx.export_cancel.store(true, Ordering::Relaxed);
                        #[cfg(feature = "compositor-bridge")]
                        if let Some(ref ctrl) = ctx.export_ctrl {
                            let _ = ctrl.cancel();
                        }
                        ctx.state.export_running = false;
                        ctx.state.export_phase = ExportPhase::Idle;
                    }
                    let act = ctx.state.pending_unsaved_action.take();
                    ctx.state.dialog = ActiveDialog::None;
                    if let Some(a) = act {
                        execute_pending_unsaved_action(hwnd, ctx, a);
                    }
                }
                InspectorControlAction::UnsavedSaveContinue => {
                    if save_project_atomic(ctx, false) {
                        let act = ctx.state.pending_unsaved_action.take();
                        ctx.state.dialog = ActiveDialog::None;
                        if let Some(a) = act {
                            execute_pending_unsaved_action(hwnd, ctx, a);
                        }
                    }
                }
                InspectorControlAction::OpenProjectConfirm(path) => {
                    ctx.state.dialog = ActiveDialog::None;
                    ctx.state.focused_input = None;
                    open_project_file_path(ctx, path);
                }
                InspectorControlAction::OpenProjectBrowse => {
                    ctx.state.dialog = ActiveDialog::None;
                    ctx.state.focused_input = None;
                    open_project_from_dialog(ctx);
                }
                InspectorControlAction::OpenProjectConfirmDelete(path) => {
                    let entry = ctx
                        .state
                        .open_project_entries
                        .iter()
                        .find(|e| e.path == path)
                        .cloned();
                    if entry.as_ref().is_some_and(|e| e.is_currently_open) {
                        ctx.state.status_banner =
                            Some("Cannot delete the currently open project".into());
                    } else {
                        let del_recs = ctx.state.open_project_delete_recordings;
                        match move_path_to_recycle_bin(&path) {
                            Ok(()) => {
                                if let Some(ref e) = entry {
                                    if let Some(ref pid) = e.project_id {
                                        crate::recordings_store::delete_project_chat_file(
                                            &ctx.state.settings_dir,
                                            pid,
                                        );
                                    }
                                    if del_recs {
                                        for rec in &e.owned_recordings {
                                            let _ = move_path_to_recycle_bin(rec);
                                        }
                                    }
                                }
                                let key = crate::recordings_store::normalize_path_key(&path);
                                ctx.state.recent_project_paths.retain(|p| {
                                    crate::recordings_store::normalize_path_key(p) != key
                                });
                                refresh_open_projects_state(ctx);
                                refresh_managed_recordings_state(ctx);
                                ctx.state.status_banner =
                                    Some("Moved project to Recycle Bin".into());
                            }
                            Err(err) => {
                                ctx.state.status_banner =
                                    Some(format!("Failed to delete project: {err:#}"));
                            }
                        }
                    }
                }
                InspectorControlAction::NewProjectCreateMedia
                | InspectorControlAction::NewProjectCreateRecord => {
                    let is_media = matches!(act, InspectorControlAction::NewProjectCreateMedia);
                    let custom_title = ctx.state.new_project_title_draft.trim().to_string();
                    ctx.state.reset_to_new_project();
                    if !custom_title.is_empty() {
                        ctx.state.doc.project.title = custom_title;
                    }
                    ctx.state.dialog = ActiveDialog::None;
                    ctx.state.focused_input = None;
                    ctx.gpu.reset_compositor_session();
                    if let Ok(mut g) = ctx.audio.lock() {
                        g.doc = ctx.state.doc.clone();
                        g.asset_pcm.clear();
                        g.decoded_pcm = None;
                        g.waveform_peaks = None;
                        g.clock.mute_recording = false;
                        g.output_gain_linear = 1.0;
                        g.clock.seek(0.0, &ctx.state.doc);
                    }
                    ctx.audio_clock.set_playing(false, 0.0);
                    ctx.audio_clock.request_seek(0.0);
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                    if is_media {
                        ctx.state.mode = EditorWorkspaceMode::Media;
                        handle_ui_hit(hwnd, ctx, UiControlHit::MediaImport);
                    } else {
                        handle_ui_hit(hwnd, ctx, UiControlHit::SetMode(EditorWorkspaceMode::Rec));
                    }
                }
                InspectorControlAction::EditClipApply => {
                    ctx.state.apply_panel_action(InspectorControlAction::EditClipApply);
                    ctx.gpu.reset_compositor_session();
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                    ctx.audio_clock.request_seek(ctx.state.timeline_sec);
                }
                InspectorControlAction::ChatConfirmRevert => {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::ChatConfirmRevert);
                    ctx.gpu.reset_compositor_session();
                    spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                }
                InspectorControlAction::ChatCopyMessage(idx) => {
                    let text = ctx
                        .state
                        .chat_history
                        .get(idx)
                        .map(|m| m.content.clone())
                        .or_else(|| ctx.state.chat_messages.get(idx).cloned());
                    if let Some(t) = text {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            let _ = cb.set_text(t);
                            ctx.state.status_banner = Some("Copied message to clipboard".into());
                        }
                    }
                }
                InspectorControlAction::MediaAddToTimeline(asset_id) => {
                    execute_dropdown_action(
                        hwnd,
                        ctx,
                        DropdownOptionAction::ContextAddMediaToTimeline(asset_id),
                    );
                }
                InspectorControlAction::MediaRevealAsset(asset_id) => {
                    execute_dropdown_action(
                        hwnd,
                        ctx,
                        DropdownOptionAction::ContextRevealInExplorer(asset_id),
                    );
                }
                InspectorControlAction::MediaDeleteAsset(asset_id) => {
                    let used_in_video = ctx
                        .state
                        .doc
                        .timeline
                        .clips
                        .iter()
                        .any(|c| c.asset_id == asset_id);
                    let used_in_audio = ctx
                        .state
                        .doc
                        .audio_tracks
                        .iter()
                        .any(|t| t.asset_id == asset_id);
                    if used_in_video || used_in_audio {
                        ctx.state.status_banner = Some(
                            "Remove clips or audio tracks using this asset from the timeline first"
                                .into(),
                        );
                    } else {
                        let prev = ctx.state.doc.clone();
                        ctx.state.doc.assets.retain(|a| a.id != asset_id);
                        ctx.state.doc.transcripts.retain(|t| t.asset_id != asset_id);
                        if ctx
                            .state
                            .doc
                            .transcript
                            .as_ref()
                            .is_some_and(|t| t.asset_id == asset_id)
                        {
                            ctx.state.doc.transcript = ctx.state.doc.transcripts.first().cloned();
                        }
                        if ctx.state.media_selected_asset_id.as_deref() == Some(asset_id.as_str()) {
                            ctx.state.media_selected_asset_id = None;
                        }
                        ctx.state.history.push_snapshot("Remove media asset", prev);
                        ctx.state.dirty = true;
                        ctx.state.scene_dirty = true;
                        ctx.state.status_banner = Some("Removed media asset from project".into());
                    }
                }
                InspectorControlAction::ExportCaptionsSrt
                | InspectorControlAction::ExportCaptionsVtt => {
                    let is_srt = matches!(act, InspectorControlAction::ExportCaptionsSrt);
                    let fmt = if is_srt {
                        openscreen_core::captions::SubtitleFormat::Srt
                    } else {
                        openscreen_core::captions::SubtitleFormat::Vtt
                    };
                    let lang_opt = (ctx.state.caption_language != "Original"
                        && !ctx.state.caption_language.trim().is_empty())
                    .then_some(ctx.state.caption_language.as_str());
                    let content = openscreen_core::captions::format_subtitle_file(
                        &ctx.state.doc,
                        lang_opt,
                        fmt,
                    );
                    if content.trim().is_empty() || content.trim() == "WEBVTT" {
                        ctx.state.status_banner = Some("No captions to export".into());
                    } else {
                        let ext = if is_srt { "srt" } else { "vtt" };
                        let filter_name = if is_srt { "SubRip Subtitles" } else { "WebVTT Subtitles" };
                        let default_name = format!(
                            "{}.{ext}",
                            openscreen_core::export::sanitize_export_filename(
                                &ctx.state.doc.project.title,
                                ext
                            )
                            .trim_end_matches(&format!(".{ext}"))
                        );
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name(&default_name)
                            .add_filter(filter_name, &[ext])
                            .save_file()
                        {
                            match openscreen_core::store::write_file_atomic(
                                &path,
                                content.as_bytes(),
                            ) {
                                Ok(()) => {
                                    ctx.state.status_banner =
                                        Some(format!("Exported captions: {}", path.display()));
                                }
                                Err(err) => {
                                    ctx.state.status_banner =
                                        Some(format!("Caption export failed: {err:#}"));
                                }
                            }
                        }
                    }
                }
                InspectorControlAction::DownloadWhisperModel(idx) => {
                    if !ctx.stt_job.lock().is_ok_and(|s| s.running) {
                        ctx.stt_cancel.store(false, Ordering::Relaxed);
                        let cancel = Arc::clone(&ctx.stt_cancel);
                        let stt_arc = Arc::clone(&ctx.stt_job);
                        let config_dir = ctx.state.settings_dir.clone();
                        let (mname, _, _) = crate::settings_store::WHISPER_MODEL_SPECS
                            [idx % crate::settings_store::WHISPER_MODEL_SPECS.len()];
                        if let Ok(mut s) = stt_arc.lock() {
                            s.running = true;
                            s.finished = false;
                            s.phase = SttPhase::Downloading;
                            s.progress_pct = 0.0;
                            s.progress_label = format!("Downloading Whisper {mname}…");
                            s.pending_error = None;
                        }
                        ctx.state.stt_phase = SttPhase::Downloading;
                        ctx.state.stt_progress_pct = 0.0;
                        ctx.state.stt_progress_label = format!("Downloading Whisper {mname}…");
                        std::thread::spawn(move || {
                            let stt_cb = Arc::clone(&stt_arc);
                            let res = crate::settings_store::download_whisper_model_by_index(
                                &config_dir,
                                idx,
                                &cancel,
                                move |label, done, total| {
                                    let pct = if total > 0 {
                                        ((done as f64 / total as f64) * 100.0).clamp(0.0, 100.0)
                                            as f32
                                    } else {
                                        0.0
                                    };
                                    if let Ok(mut s) = stt_cb.lock() {
                                        s.phase = SttPhase::Downloading;
                                        s.progress_pct = pct;
                                        s.progress_label = format!("Downloading {label} ({pct:.0}%)");
                                    }
                                },
                            );
                            let probe = probe_stt_runtime(&config_dir);
                            if let Ok(mut s) = stt_arc.lock() {
                                s.running = false;
                                s.finished = true;
                                s.models_disk_bytes = Some(probe.models_disk_bytes);
                                s.pending_stt_status = Some(probe.summary);
                                match res {
                                    Ok(_) => {
                                        s.phase = SttPhase::Idle;
                                        s.progress_pct = 100.0;
                                        let msg = format!("Downloaded Whisper {mname} model");
                                        s.pending_settings_status = Some(msg.clone());
                                        s.pending_status = Some(msg);
                                    }
                                    Err(_) if cancel.load(Ordering::Relaxed) => {
                                        s.phase = SttPhase::Idle;
                                        s.pending_settings_status =
                                            Some("Model download cancelled".into());
                                    }
                                    Err(err) => {
                                        let msg = format!("Download failed: {err:#}");
                                        s.phase = SttPhase::Error;
                                        s.pending_error = Some(msg.clone());
                                        s.pending_settings_status = Some(msg);
                                    }
                                }
                            }
                        });
                    }
                }
                InspectorControlAction::DeleteWhisperModel(idx) => {
                    let (mname, _, _) = crate::settings_store::WHISPER_MODEL_SPECS
                        [idx % crate::settings_store::WHISPER_MODEL_SPECS.len()];
                    match crate::settings_store::delete_whisper_model_by_index(
                        &ctx.state.settings_dir,
                        idx,
                    ) {
                        Ok(freed) => {
                            let mb = (freed as f64) / (1024.0 * 1024.0);
                            let probe = probe_stt_runtime(&ctx.state.settings_dir);
                            ctx.state.stt_status = probe.summary;
                            ctx.state.stt_models_disk_bytes = probe.models_disk_bytes;
                            let msg = format!("Deleted Whisper {mname} ({mb:.0} MB freed)");
                            ctx.state.settings_status_line = msg.clone();
                            ctx.state.status_banner = Some(msg);
                        }
                        Err(err) => {
                            let msg = format!("Delete failed: {err:#}");
                            ctx.state.settings_status_line = msg.clone();
                            ctx.state.status_banner = Some(msg);
                        }
                    }
                }
                InspectorControlAction::AboutCopyInfo => {
                    let info = format!(
                        "OpenScreen v{}\nOS: Windows ({})\nGPU: {}\nLicense: MIT (OpenScreen Contributors)",
                        crate::settings_store::APP_VERSION,
                        std::env::consts::ARCH,
                        ctx.state.gpu_backend_label
                    );
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(info);
                        ctx.state.status_banner = Some("Copied system info to clipboard".into());
                    }
                }
                InspectorControlAction::AboutOpenUrl(url) => {
                    if open_url_in_browser(hwnd, url) {
                        ctx.state.status_banner = Some(format!("Opened {url}"));
                    } else {
                        ctx.state.status_banner = Some("Failed to open URL in browser".into());
                    }
                }
                InspectorControlAction::ToggleCursorClickSound
                | InspectorControlAction::SetCursorClickVolumeDb(_)
                | InspectorControlAction::ToggleCursorType(_) => {
                    ctx.state.apply_panel_action(act);
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                }
                InspectorControlAction::AutoEnhanceZooms => {
                    ctx.state.auto_enhance_popover_open = false;
                    let prev = ctx.state.doc.clone();
                    let mut added = 0usize;
                    let clips = ctx.state.doc.timeline.clips.clone();
                    for clip in &clips {
                        let Some(asset) = ctx
                            .state
                            .doc
                            .assets
                            .iter()
                            .find(|a| a.id == clip.asset_id)
                        else {
                            continue;
                        };
                        let cpath = PathBuf::from(format!("{}.cursor.json", asset.original_path));
                        if cpath.is_file() {
                            let dur_ms =
                                ((clip.timeline_end_sec - clip.timeline_start_sec).max(0.0))
                                    * 1000.0;
                            let planned = plan_auto_zooms_from_cursor_json(
                                &cpath,
                                dur_ms,
                                &clip.id,
                                clip.timeline_start_sec,
                                clip.source_start_sec,
                            );
                            for z in planned {
                                let overlaps = ctx
                                    .state
                                    .doc
                                    .zoom_ranges
                                    .iter()
                                    .any(|e| e.end_ms > z.start_ms && e.start_ms < z.end_ms);
                                if !overlaps {
                                    ctx.state.doc.zoom_ranges.push(z);
                                    added += 1;
                                }
                            }
                        }
                    }
                    if added == 0 {
                        let speech_spans: Vec<(f64, f64)> = ctx
                            .state
                            .doc
                            .transcript
                            .as_ref()
                            .map(|tr| {
                                tr.segments
                                    .iter()
                                    .filter(|s| {
                                        s.kind == TranscriptSegmentKind::Speech
                                            && s.end_sec > s.start_sec + 0.6
                                    })
                                    .map(|s| (s.start_sec, s.end_sec))
                                    .take(4)
                                    .collect()
                            })
                            .unwrap_or_default();
                        for (s0, s1) in speech_spans {
                            let start_ms = s0 * 1000.0;
                            let end_ms = (s1 * 1000.0).min(start_ms + 3000.0);
                            let overlaps = ctx
                                .state
                                .doc
                                .zoom_ranges
                                .iter()
                                .any(|z| z.end_ms > start_ms && z.start_ms < end_ms);
                            if !overlaps {
                                let clip_id = ctx
                                    .state
                                    .doc
                                    .timeline
                                    .clips
                                    .iter()
                                    .find(|c| {
                                        s0 >= c.timeline_start_sec - 0.01
                                            && s0 <= c.timeline_end_sec + 0.01
                                    })
                                    .or_else(|| ctx.state.active_clip_for_edit())
                                    .map(|c| c.id.clone());
                                if ctx
                                    .state
                                    .apply_command(DocumentCommand::AddZoomRegion {
                                        start_ms,
                                        end_ms,
                                        depth: 2,
                                        cx: 0.5,
                                        cy: 0.45,
                                        clip_id,
                                    })
                                    .is_ok()
                                {
                                    added += 1;
                                }
                            }
                        }
                    }
                    if added > 0 {
                        ctx.state.history.push_snapshot("Auto-Enhance Zooms", prev);
                        ctx.state.dirty = true;
                        ctx.state.scene_dirty = true;
                        ctx.state.status_banner =
                            Some(format!("Added {added} automatic zoom region(s)"));
                    } else {
                        ctx.state.status_banner = Some(
                            "No cursor clicks or speech segments available for auto-zoom".into(),
                        );
                    }
                }
                InspectorControlAction::AutoEnhanceSmartCuts => {
                    ctx.state.auto_enhance_popover_open = false;
                    let has_transcript = ctx
                        .state
                        .doc
                        .transcript
                        .as_ref()
                        .is_some_and(|t| !t.words.is_empty())
                        || ctx.state.doc.transcripts.iter().any(|t| !t.words.is_empty());
                    if !has_transcript {
                        ctx.state.status_banner =
                            Some("Transcribe a clip first to run Smart Cuts".into());
                    } else {
                        let vault = open_native_vault();
                        let env_keys = get_provider_definition(&ctx.state.provider_id)
                            .map(|d| d.env_keys)
                            .unwrap_or(&[]);
                        let has_key =
                            resolve_provider_api_key(vault.as_ref(), &ctx.state.provider_id, env_keys)
                                .ok()
                                .and_then(|(s, _)| s)
                                .is_some_and(|s| !s.is_empty());
                        let local_url = ctx.state.provider_id == "openai-compatible"
                            && (ctx.state.llm_base_url.trim().starts_with("http://127.0.0.1")
                                || ctx.state.llm_base_url.trim().starts_with("http://localhost"));
                        if !has_key && !local_url {
                            ctx.state.status_banner = Some(
                                "Configure an AI provider in Settings -> AI / LLM to run Smart Cuts"
                                    .into(),
                            );
                        } else {
                            ctx.state.chat_open = true;
                            ctx.state.focused_input = Some(InputFocusTarget::ChatInput);
                            ctx.state.ime.committed =
                                "Analyze the transcript and add smart trim cuts for dead air, filler words, and false starts."
                                    .into();
                            ctx.state.status_banner =
                                Some("Smart Cuts prompt ready in AI Chat — press Enter to run".into());
                        }
                    }
                }
                other => {
                    let is_mcp_runtime_change = matches!(
                        other,
                        InspectorControlAction::ToggleMcpServer
                            | InspectorControlAction::ToggleMcpAllowEdits
                    );
                    let is_setting_change = matches!(
                        other,
                        InspectorControlAction::SelectLlmProvider(_)
                            | InspectorControlAction::SettingsOpenProvider(_)
                            | InspectorControlAction::SelectLlmModel(_)
                            | InspectorControlAction::SelectReasoningEffort(_)
                            | InspectorControlAction::DialogToggleAgentEdits
                            | InspectorControlAction::SelectWhisperModel(_)
                            | InspectorControlAction::ToggleAutoTranscribe
                            | InspectorControlAction::SelectSttLanguage(_)
                            | InspectorControlAction::SelectMediaTranscriptLang(_)
                            | InspectorControlAction::ToggleVoiceEnhance
                            | InspectorControlAction::SelectTtsProvider(_)
                            | InspectorControlAction::ToggleTranscriptInsertAnimatePip
                            | InspectorControlAction::ToggleMuteRecording
                            | InspectorControlAction::ToggleMcpServer
                            | InspectorControlAction::ToggleMcpAllowEdits
                            | InspectorControlAction::RecToggleSystemAudio
                            | InspectorControlAction::RecToggleMic
                            | InspectorControlAction::RecToggleCamera
                            | InspectorControlAction::RecToggleEditableCursor
                            | InspectorControlAction::RecToggleAutoZoom
                            | InspectorControlAction::RecToggleHideIcons
                            | InspectorControlAction::SelectRecMicDevice(_)
                            | InspectorControlAction::SelectRecCamDevice(_)
                            | InspectorControlAction::RecToggleCountdown
                    );
                    let prev_t = ctx.state.timeline_sec;
                    let prev_clip_count = ctx.state.doc.timeline.clips.len();
                    if matches!(
                        other,
                        InspectorControlAction::FocusSettingsField(_)
                            | InspectorControlAction::PresetStartCreate
                            | InspectorControlAction::PresetStartRename(_)
                    ) {
                        ctx.input_all_selected = false;
                    }
                    ctx.state.apply_panel_action(other.clone());
                    ctx.uia_deferred = true;
                    if (ctx.state.timeline_sec - prev_t).abs() > 1e-4 || ctx.state.scene_dirty {
                        if let Ok(mut g) = ctx.audio.lock() {
                            g.doc = ctx.state.doc.clone();
                            g.clock.seek(ctx.state.timeline_sec, &ctx.state.doc);
                        }
                        ctx.audio_clock.request_seek(ctx.state.timeline_sec);
                    }
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                    if ctx.state.doc.timeline.clips.len() != prev_clip_count {
                        ctx.gpu.reset_compositor_session();
                        spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                    }
                    if is_mcp_runtime_change {
                        let persisted = ctx.state.to_persisted_settings();
                        ctx.state.mcp_status = ctx.mcp_runtime.apply_settings(
                            &persisted.mcp_settings,
                            &ctx.state.mcp_status.token,
                        );
                        if let Some(err) = &ctx.state.mcp_status.error {
                            ctx.state.settings_status_line = err.clone();
                        } else if ctx.state.mcp_status.running {
                            ctx.state.settings_status_line =
                                format!("MCP listening at {}", ctx.state.mcp_status.url);
                        } else {
                            ctx.state.settings_status_line = "MCP server stopped".into();
                        }
                    }
                    if matches!(other, InspectorControlAction::SelectRecCamDevice(_)) {
                        ctx.state.rec_camera_preview_png = None;
                        sync_live_camera_stream(ctx);
                    }
                    if matches!(
                        other,
                        InspectorControlAction::RecToggleSystemAudio
                            | InspectorControlAction::RecToggleMic
                            | InspectorControlAction::RecToggleCamera
                            | InspectorControlAction::RecToggleEditableCursor
                            | InspectorControlAction::RecToggleCountdown
                            | InspectorControlAction::SelectRecMicDevice(_)
                            | InspectorControlAction::SelectRecCamDevice(_)
                    ) {
                        ctx.hud.system_audio_enabled = ctx.state.rec_system_audio;
                        ctx.hud.mic_enabled = ctx.state.rec_mic;
                        ctx.hud.camera_enabled = ctx.state.rec_camera;
                        ctx.hud.editable_cursor = ctx.state.rec_editable_cursor;
                        ctx.hud.countdown_sec = ctx.state.rec_countdown_sec;
                        ctx.hud.recompute_layout();
                        sync_hud_popover(ctx);
                        ctx.hud_needs_paint = true;
                    }
                    if is_setting_change {
                        let vault = open_native_vault();
                        ctx.state.refresh_credential_statuses(vault.as_ref());
                        if let Err(err) = save_persisted_settings(
                            &ctx.state.settings_dir,
                            &ctx.state.to_persisted_settings(),
                        ) {
                            eprintln!("[win_shell] save_persisted_settings failed: {err:#}");
                        }
                        if matches!(other, InspectorControlAction::SettingsOpenProvider(_))
                            && ctx.state.provider_id == "fal"
                            && ctx.state.available_llm_models.len()
                                <= crate::settings_store::FAL_LLM_DEFAULT_MODELS.len().max(12)
                        {
                            spawn_refresh_llm_models(ctx);
                        }
                    }
                }
            }
            ctx.uia_deferred = true;
        }
        UiControlHit::MediaImport => {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter(
                    "Media",
                    &[
                        "mp4", "mov", "webm", "mkv", "avi", "wav", "mp3", "m4a", "flac", "ogg",
                        "png", "jpg", "jpeg", "webp",
                    ],
                )
                .pick_file()
            {
                import_media_file_path(ctx, path);
            }
        }
        UiControlHit::MediaSelectAsset(id) => {
            ctx.state.media_selected_asset_id = Some(id);
            ctx.uia_deferred = true;
        }
        UiControlHit::RecAddToCurrentProject => {
            start_wgc_recording(hwnd, ctx, RecTargetMode::AddToCurrentProject, true);
        }
        UiControlHit::RecNewRecording => {
            guard_or_run_destructive_action(hwnd, ctx, PendingUnsavedAction::Record);
        }
        UiControlHit::RecCancel => {
            cancel_countdown(ctx);
            ctx.state.mode = EditorWorkspaceMode::Edit;
        }
        UiControlHit::TimelineTool(tool) => {
            let t_ms = (ctx.state.timeline_sec * 1000.0).max(0.0);
            match tool {
                TimelineToolKind::AutoEnhance => {
                    ctx.state.auto_enhance_popover_open = !ctx.state.auto_enhance_popover_open;
                    ctx.state.audio_popover_open = false;
                    ctx.state.layout_change_popover_open = false;
                    ctx.state.clip_picker_open = false;
                    ctx.state.app_menu_open = false;
                    ctx.state.presets_menu_open = false;
                    ctx.uia_deferred = true;
                }
                TimelineToolKind::AddZoom => {
                    let t_sec = ctx.state.timeline_sec.max(0.0);
                    let total_ms = (raw_timeline_duration_sec(&ctx.state.doc).max(1.0) * 1000.0).max(t_ms + 400.0);
                    let end_ms = (t_ms + 2400.0).min(total_ms);
                    let clip_id = ctx
                        .state
                        .doc
                        .timeline
                        .clips
                        .iter()
                        .find(|c| t_sec >= c.timeline_start_sec - 0.01 && t_sec <= c.timeline_end_sec + 0.01)
                        .or_else(|| ctx.state.doc.timeline.clips.first())
                        .map(|c| c.id.clone());
                    match ctx.state.apply_command(DocumentCommand::AddZoomRegion {
                        start_ms: t_ms,
                        end_ms,
                        depth: 2,
                        cx: 0.5,
                        cy: 0.5,
                        clip_id,
                    }) {
                        Ok(outcome) => {
                            if let Some(new_id) = outcome.created_id {
                                ctx.state.selected_id = Some(new_id);
                                ctx.state.inspector_open = true;
                                ctx.state.inspector_scroll_y = 0.0;
                            }
                            if let Ok(mut g) = ctx.audio.lock() {
                                g.doc = ctx.state.doc.clone();
                            }
                        }
                        Err(err) => {
                            eprintln!("[win_shell] AddZoomRegion failed: {err:#}");
                        }
                    }
                }
                TimelineToolKind::AddTrim => {
                    let raw_start = ctx.state.timeline_sec;
                    let raw_end = raw_start + 1.2;
                    let (clip_id, asset_id, src_start, src_end) =
                        if let Some((cid, aid, ss, se)) = crate::ui_model::raw_span_to_clip_source_anchor(
                            &ctx.state.doc.timeline.clips,
                            raw_start,
                            raw_end,
                        ) {
                            (Some(cid), Some(aid), ss, se)
                        } else {
                            let active_clip = ctx.state.active_clip_for_edit().cloned();
                            (
                                active_clip.as_ref().map(|c| c.id.clone()),
                                active_clip
                                    .as_ref()
                                    .map(|c| c.asset_id.clone())
                                    .or_else(|| ctx.state.doc.assets.first().map(|a| a.id.clone())),
                                raw_start,
                                raw_end,
                            )
                        };
                    if let Err(err) = ctx.state.apply_command(DocumentCommand::TrimClip {
                        asset_id,
                        clip_id,
                        start_sec: src_start,
                        end_sec: src_end,
                        reason: Some("Trim".into()),
                    }) {
                        eprintln!("[win_shell] TrimClip failed: {err:#}");
                    }
                }
                TimelineToolKind::AddAnnotation => {
                    if let Err(err) = ctx.state.apply_command(DocumentCommand::AddAnnotation {
                        kind: AnnotationType::Text,
                        start_ms: t_ms,
                        end_ms: t_ms + 2000.0,
                        content: "Callout".into(),
                        x: 20.0,
                        y: 20.0,
                        width: 30.0,
                        height: 14.0,
                    }) {
                        eprintln!("[win_shell] AddAnnotation failed: {err:#}");
                    }
                }
                TimelineToolKind::AddSpeed => {
                    let prev = ctx.state.doc.clone();
                    ctx.state.doc.timeline.speed_ranges.push(AxcutRange {
                        start_sec: ctx.state.timeline_sec,
                        end_sec: ctx.state.timeline_sec + 1.5,
                        reason: "1.50×".into(),
                    });
                    ctx.state.sync_legacy_speed_regions();
                    ctx.state.history.push_snapshot("Add speed", prev);
                    ctx.state.dirty = true;
                    ctx.state.scene_dirty = true;
                }
                TimelineToolKind::AddAudio => {
                    ctx.state.audio_popover_open = !ctx.state.audio_popover_open;
                    ctx.state.auto_enhance_popover_open = false;
                    ctx.state.layout_change_popover_open = false;
                    ctx.state.clip_picker_open = false;
                    ctx.state.app_menu_open = false;
                    ctx.state.presets_menu_open = false;
                }
                TimelineToolKind::AutoFocusAll => {
                    if ctx.state.doc.zoom_ranges.is_empty() {
                        ctx.state.auto_focus_all = !ctx.state.auto_focus_all;
                        ctx.state.status_banner = Some("Add zoom regions to apply auto-focus".into());
                    } else {
                        let prev = ctx.state.doc.clone();
                        for z in &mut ctx.state.doc.zoom_ranges {
                            z.focus_mode = Some(openscreen_core::document::ZoomFocusMode::Auto);
                        }
                        ctx.state.auto_focus_all = true;
                        let count = ctx.state.doc.zoom_ranges.len();
                        ctx.state.history.push_snapshot("Auto-focus all zooms", prev);
                        ctx.state.dirty = true;
                        ctx.state.scene_dirty = true;
                        ctx.state.status_banner =
                            Some(format!("Auto-focus enabled on {count} zoom regions"));
                    }
                }
                TimelineToolKind::ChangeLayout => {
                    let t_sec = ctx.state.timeline_sec;
                    let over_clip = ctx.state.doc.timeline.clips.iter().any(|c| {
                        t_sec >= c.timeline_start_sec && t_sec <= c.timeline_end_sec + 0.05
                    });
                    if over_clip {
                        ctx.state.layout_change_popover_open =
                            !ctx.state.layout_change_popover_open;
                        ctx.state.audio_popover_open = false;
                        ctx.state.auto_enhance_popover_open = false;
                        ctx.state.clip_picker_open = false;
                        ctx.state.app_menu_open = false;
                        ctx.state.presets_menu_open = false;
                        ctx.uia_deferred = true;
                    } else {
                        ctx.state.layout_change_popover_open = false;
                    }
                }
                TimelineToolKind::ClearTimeline => {
                    let prev = ctx.state.doc.clone();
                    ctx.state.doc.zoom_ranges.clear();
                    ctx.state.doc.annotations.clear();
                    ctx.state.doc.timeline.speed_ranges.clear();
                    ctx.state.doc.timeline.trim_ranges.clear();
                    ctx.state.doc.timeline.mute_ranges.clear();
                    ctx.state.doc.layout_regions = None;
                    if let Some(obj) = ctx
                        .state
                        .doc
                        .legacy_editor
                        .as_mut()
                        .and_then(|v| v.as_object_mut())
                    {
                        obj.remove("cameraFullscreenRegions");
                    }
                    // Never wipe `doc.audio_tracks` on ClearTimeline (`AUD-4` parity with v2.5.0).
                    ctx.state.sync_legacy_speed_regions();
                    ctx.state.selected_id = None;
                    ctx.state.layout_change_popover_open = false;
                    ctx.state.history.push_snapshot("Clear timeline", prev);
                    ctx.state.dirty = true;
                    ctx.state.scene_dirty = true;
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                }
            }
        }
        UiControlHit::SendChat => {
            if ctx.state.chat_running {
                handle_ui_hit(
                    hwnd,
                    ctx,
                    UiControlHit::PanelControl(InspectorControlAction::ChatCancelTurn),
                );
                return;
            }
            let prompt = ctx.state.ime.display_text();
            if !prompt.trim().is_empty() {
                let env_keys = get_provider_definition(&ctx.state.provider_id)
                    .map(|d| d.env_keys)
                    .unwrap_or(&[]);
                let vault = open_native_vault();
                let api_key =
                    resolve_provider_api_key(vault.as_ref(), &ctx.state.provider_id, env_keys)
                        .ok()
                        .and_then(|(s, _)| s)
                        .unwrap_or_default();
                let base_override = (!ctx.state.llm_base_url.trim().is_empty())
                    .then(|| ctx.state.llm_base_url.trim().to_string());
                let local_url = ctx.state.provider_id == "openai-compatible"
                    && base_override
                        .as_deref()
                        .is_some_and(|u| u.starts_with("http://127.0.0.1") || u.starts_with("http://localhost"));

                if api_key.is_empty() && !local_url {
                    ctx.state.status_banner = Some(format!(
                        "No API key configured for `{}` — open Settings -> AI / LLM to connect",
                        ctx.state.provider_id
                    ));
                    return;
                }
                let cfg = match HttpsTransportConfig::for_provider(
                    &ctx.state.provider_id,
                    api_key,
                    base_override.as_deref(),
                ) {
                    Ok(c) => c,
                    Err(err) => {
                        ctx.state.status_banner = Some(format!("Provider config error: {err:#}"));
                        return;
                    }
                };

                ctx.state.ime.committed.clear();
                let hist_clone = ctx.state.chat_history.clone();
                let checkpoint_idx = ctx.state.chat_history.len();
                ctx.state
                    .chat_checkpoints
                    .push((checkpoint_idx, ctx.state.doc.clone()));
                ctx.state.chat_messages.push(format!("User: {prompt}"));
                let user_msg = openscreen_core::ai::ChatMessage {
                    id: next_unique_id("chat_u"),
                    role: openscreen_core::ai::ChatRole::User,
                    content: prompt.clone(),
                    created_at: utc_iso_now(),
                    tool_calls: Vec::new(),
                    tool_call_id: None,
                };
                ctx.state.chat_history.push(user_msg.clone());
                ctx.state.chat_sessions.active_session_mut().messages.push(user_msg);
                if let Err(err) = ctx.state.chat_sessions.save(&ctx.state.settings_dir) {
                    eprintln!("[win_shell] chat_sessions save failed: {err:#}");
                }
                ctx.state.chat_running = true;
                ctx.state.chat_stream_partial.clear();
                ctx.state.chat_active_steps = vec!["Thinking…".into()];
                ctx.state.chat_scroll_y = f32::MAX;

                let ai_arc = Arc::clone(&ctx.ai_job);
                ctx.chat_cancel.store(false, Ordering::Relaxed);
                let cancel_flag = Arc::clone(&ctx.chat_cancel);
                if let Ok(mut j) = ai_arc.lock() {
                    j.running = true;
                    j.chat_running = true;
                    j.chat_stream_partial.clear();
                    j.chat_active_steps = vec!["Thinking…".into()];
                }
                let provider_id = ctx.state.provider_id.clone();
                let model = ctx.state.model_id.clone();
                let allow_agent_edits = ctx.state.allow_agent_edits;
                let doc_clone = ctx.state.doc.clone();
                let prompt_owned = prompt.clone();
                std::thread::spawn(move || {
                    let mut transport = HttpsSseTransport::new(cfg);
                    let loop_cfg = AgentLoopConfig {
                        provider_id,
                        model,
                        allow_agent_edits,
                        reasoning_effort: None,
                        max_turns: 8,
                    };
                    let res = run_agent_loop(&doc_clone, &hist_clone, &prompt_owned, &loop_cfg, &mut transport);
                    if cancel_flag.load(Ordering::Relaxed) {
                        if let Ok(mut j) = ai_arc.lock() {
                            j.running = false;
                            j.chat_running = false;
                            j.chat_stream_partial.clear();
                            j.chat_active_steps.clear();
                        }
                        return;
                    }
                    if let Ok(mut j) = ai_arc.lock() {
                        j.running = false;
                        j.chat_running = false;
                        j.chat_stream_partial.clear();
                        j.chat_active_steps.clear();
                        match res {
                            Ok(out) => {
                                j.pending_chat_history = Some(out.final_history);
                                j.pending_chat_replies.push(format!("Assistant: {}", out.answer));
                                if out.mutated {
                                    j.pending_mutated_doc = Some(out.after);
                                }
                            }
                            Err(err) => {
                                j.pending_chat_replies.push(format!("Assistant error: {err:#}"));
                            }
                        }
                    }
                });
            }
        }
        UiControlHit::PlayPause => {
            toggle_play_pause(ctx);
        }
        UiControlHit::ScrubToSec(sec) => {
            seek_timeline_lock_free(ctx, sec);
            ctx.needs_render = true;
        }
        UiControlHit::OpenEditClip(clip_id) => {
            if clip_id.is_none() && ctx.state.doc.timeline.clips.len() > 1 {
                ctx.state.clip_picker_open = !ctx.state.clip_picker_open;
                ctx.state.app_menu_open = false;
                ctx.state.presets_menu_open = false;
            } else {
                ctx.state.clip_picker_open = false;
                ctx.gpu.clear_edit_clip_preview();
                ctx.state.open_edit_clip(clip_id.as_deref());
            }
        }
        UiControlHit::DeleteClip(clip_id) => {
            if ctx
                .state
                .apply_command(DocumentCommand::DeleteClip { clip_id: clip_id.clone() })
                .is_ok()
            {
                ctx.state.selected_id = None;
                if ctx.state.selected_inserted_clip_id.as_deref() == Some(clip_id.as_str()) {
                    ctx.state.selected_inserted_clip_id = None;
                }
                let max_t = raw_timeline_duration_sec(&ctx.state.doc).max(0.0);
                ctx.state.timeline_sec = ctx.state.timeline_sec.clamp(0.0, max_t);
                ctx.state.sync_legacy_speed_regions();
                ctx.gpu.reset_compositor_session();
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                ctx.audio_clock.request_seek(ctx.state.timeline_sec);
                ctx.layout_dirty = true;
                ctx.needs_render = true;
                ctx.uia_deferred = true;
            }
        }
        UiControlHit::TimelinePill { id, kind } => {
            if kind == TimelinePillKind::Clip
                && ctx
                    .state
                    .doc
                    .timeline
                    .clips
                    .iter()
                    .any(|c| c.id == id && c.is_synth_speech())
            {
                ctx.state.select_inserted_speech_clip(&id);
            } else {
                ctx.state.selected_id = Some(id);
                ctx.state.inspector_open = true;
            }
            ctx.uia_deferred = true;
        }
        UiControlHit::Overlay(id) => {
            ctx.state.selected_id = Some(id);
            ctx.state.inspector_open = true;
        }
    }
}

/// Dispatch an option chosen from the reusable floating `OpenDropdownState` overlay
/// (either via click or keyboard `Enter`).
fn execute_dropdown_action(
    hwnd: HWND,
    ctx: &mut EditorWindowCtx,
    action: DropdownOptionAction,
) {
    match action {
        DropdownOptionAction::SelectRecMicDevice(idx) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectRecMicDevice(idx)),
            );
        }
        DropdownOptionAction::SelectRecCamDevice(idx) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectRecCamDevice(idx)),
            );
        }
        DropdownOptionAction::SelectTtsProvider(idx) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectTtsProvider(idx)),
            );
        }
        DropdownOptionAction::SelectCaptionTargetLang(code) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectCaptionTargetLang(code)),
            );
        }
        DropdownOptionAction::SelectCaptionDisplayLang(lang) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectCaptionDisplayLang(lang)),
            );
        }
        DropdownOptionAction::SelectWhisperModel(idx) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectWhisperModel(idx)),
            );
        }
        DropdownOptionAction::SelectLocale(code) => {
            ctx.state.set_locale(&code);
            ctx.hud.active_locale = ctx.state.locale.clone();
            ctx.hud.recompute_layout();
            ctx.hud_needs_paint = true;
        }
        DropdownOptionAction::SelectLlmModel(model) => {
            ctx.state.focused_input = None;
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectLlmModel(model)),
            );
        }
        DropdownOptionAction::SelectReasoningEffort(effort) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectReasoningEffort(effort)),
            );
        }
        DropdownOptionAction::SelectMediaTranscriptLang(lang) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectMediaTranscriptLang(lang)),
            );
        }
        DropdownOptionAction::ContextDeleteItem(id) => {
            if ctx.state.doc.timeline.clips.iter().any(|c| c.id == id) {
                handle_ui_hit(hwnd, ctx, UiControlHit::DeleteClip(id));
            } else {
                ctx.state.selected_id = Some(id);
                ctx.state
                    .apply_panel_action(InspectorControlAction::DeleteSelectedRegion);
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                ctx.audio_clock.request_seek(ctx.state.timeline_sec);
            }
        }
        DropdownOptionAction::ContextDuplicateItem(id) => {
            ctx.state.selected_id = Some(id);
            if ctx.state.duplicate_selected_region() {
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
            }
        }
        DropdownOptionAction::ContextSplitClipAtPlayhead(id) => {
            if let Some(clip) = ctx.state.doc.timeline.clips.iter().find(|c| c.id == id).cloned() {
                let at = if ctx.state.timeline_sec > clip.timeline_start_sec + 0.05
                    && ctx.state.timeline_sec < clip.timeline_end_sec - 0.05
                {
                    ctx.state.timeline_sec
                } else {
                    (clip.timeline_start_sec + clip.timeline_end_sec) * 0.5
                };
                if let Err(err) = ctx.state.apply_command(DocumentCommand::SplitClip {
                    clip_id: id,
                    at_timeline_sec: at,
                }) {
                    eprintln!("[win_shell] ContextSplitClipAtPlayhead failed: {err:#}");
                } else {
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                }
            }
        }
        DropdownOptionAction::ContextEditClip(id) => {
            ctx.state.open_edit_clip(Some(&id));
        }
        DropdownOptionAction::ContextRevealInExplorer(asset_id) => {
            if let Some(asset) = ctx.state.doc.assets.iter().find(|a| a.id == asset_id) {
                let p = PathBuf::from(&asset.original_path);
                if p.exists() {
                    use std::os::windows::process::CommandExt;
                    let arg = format!("/select,{}", p.display());
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(arg)
                        .creation_flags(0x0800_0000)
                        .spawn();
                } else {
                    ctx.state.status_banner = Some("Media file not found on disk".into());
                }
            }
        }
        DropdownOptionAction::ContextAddMediaToTimeline(asset_id) => {
            if let Some(asset) = ctx
                .state
                .doc
                .assets
                .iter()
                .find(|a| a.id == asset_id)
                .cloned()
            {
                let prev = ctx.state.doc.clone();
                let dur = asset.duration_sec.unwrap_or(6.0).max(0.5);
                let start_sec = raw_timeline_duration_sec(&ctx.state.doc);
                let new_id = next_unique_id("clip");
                ctx.state.doc.timeline.clips.push(AxcutClip {
                    id: new_id,
                    asset_id: asset.id,
                    source_start_sec: 0.0,
                    source_end_sec: Some(dur),
                    timeline_start_sec: start_sec,
                    timeline_end_sec: start_sec + dur,
                    word_refs: Vec::new(),
                    origin: RegionOrigin::User,
                    reason: asset.label,
                    crop_region: None,
                    rotation: None,
                    inserted_speech: None,
                });
                ctx.state.history.push_snapshot("Add clip to timeline", prev);
                ctx.state.dirty = true;
                ctx.state.scene_dirty = true;
                ctx.state.mode = EditorWorkspaceMode::Edit;
                ctx.gpu.reset_compositor_session();
                spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                ctx.state.status_banner = Some("Added media clip to timeline".into());
            }
        }
        DropdownOptionAction::SelectTranscriptInsertProvider(pid) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectTranscriptInsertProvider(
                    pid,
                )),
            );
        }
        DropdownOptionAction::SelectTranscriptInsertVoice(vid) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectTranscriptInsertVoice(
                    vid,
                )),
            );
        }
        DropdownOptionAction::SelectInsertedClipProvider(pid) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectInsertedClipProvider(pid)),
            );
        }
        DropdownOptionAction::SelectInsertedClipVoice(vid) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectInsertedClipVoice(vid)),
            );
        }
        DropdownOptionAction::SelectSettingsTtsVoice(vid) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectSettingsTtsVoice(vid)),
            );
        }
        DropdownOptionAction::SelectElevenLabsModel(mid) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectElevenLabsModel(mid)),
            );
        }
        DropdownOptionAction::SelectFalVoiceModel(mid) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectFalVoiceModel(mid)),
            );
        }
        DropdownOptionAction::SelectFalVideoModel(mid) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectFalVideoModel(mid)),
            );
        }
        DropdownOptionAction::SelectFalAvatarModel(mid) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectAvatarModel(mid)),
            );
        }
    }
}

fn spawn_fetch_elevenlabs_voices(ctx: &mut EditorWindowCtx, force: bool) {
    if ctx.state.elevenlabs_voices_loading {
        return;
    }
    if !force && ctx.state.elevenlabs_voices_loaded {
        return;
    }
    let vault = open_native_vault();
    let Ok((Some(sec), _)) = resolve_tts_api_key(vault.as_ref(), "elevenlabs") else {
        return;
    };
    let api_key = sec.expose().to_owned();
    ctx.state.elevenlabs_voices_loading = true;
    let ai_arc = Arc::clone(&ctx.ai_job);
    std::thread::spawn(move || {
        let res = crate::settings_store::fetch_elevenlabs_voices(&api_key)
            .map_err(|e| format!("{e:#}"));
        if let Ok(mut j) = ai_arc.lock() {
            j.pending_elevenlabs_voices = Some(res);
        }
    });
}

fn spawn_probe_elevenlabs_caps(ctx: &mut EditorWindowCtx, force: bool) {
    if ctx.state.elevenlabs_key_caps_loading {
        return;
    }
    if !force && ctx.state.elevenlabs_key_caps_probed {
        return;
    }
    let vault = open_native_vault();
    let Ok((Some(sec), _)) = resolve_tts_api_key(vault.as_ref(), "elevenlabs") else {
        ctx.state.elevenlabs_key_caps = None;
        return;
    };
    let api_key = sec.expose().to_owned();
    ctx.state.elevenlabs_key_caps_loading = true;
    ctx.state.elevenlabs_key_caps_probed = true;
    let ai_arc = Arc::clone(&ctx.ai_job);
    std::thread::spawn(move || {
        let caps = crate::settings_store::probe_elevenlabs_key_capabilities(&api_key);
        if let Ok(mut j) = ai_arc.lock() {
            j.pending_elevenlabs_caps = Some(caps);
        }
    });
}

fn spawn_clone_voice_from_recording(ctx: &mut EditorWindowCtx) {
    if ctx.state.voice_clone_busy {
        return;
    }
    let vault = open_native_vault();
    let api_key = match resolve_tts_api_key(vault.as_ref(), "elevenlabs") {
        Ok((Some(sec), _)) => sec.expose().to_owned(),
        _ => {
            let msg = "Configure your ElevenLabs API key first (AI Settings → Voice & TTS)".to_owned();
            ctx.state.voice_clone_status = msg.clone();
            ctx.state.transcript_insert_error = Some(msg.clone());
            ctx.state.settings_status_line = msg.clone();
            ctx.state.status_banner = Some(msg);
            return;
        }
    };

    let source_path = ctx
        .state
        .doc
        .timeline
        .clips
        .iter()
        .find(|c| !c.is_synth_speech())
        .and_then(|c| ctx.state.doc.assets.iter().find(|a| a.id == c.asset_id))
        .or_else(|| {
            ctx.state
                .doc
                .assets
                .iter()
                .find(|a| std::path::Path::new(&a.original_path).is_file())
        })
        .map(|a| PathBuf::from(&a.original_path))
        .filter(|p| p.is_file());

    let Some(media_path) = source_path else {
        let msg = "No recording media file found on disk to clone voice from".to_owned();
        ctx.state.voice_clone_status = msg.clone();
        ctx.state.transcript_insert_error = Some(msg.clone());
        ctx.state.settings_status_line = msg.clone();
        ctx.state.status_banner = Some(msg);
        return;
    };

    let clone_name = {
        let title = ctx.state.doc.project.title.trim();
        if title.is_empty() {
            "OpenScreen — Recording".to_owned()
        } else {
            format!("OpenScreen — {title}")
        }
    };
    let first_speech_sec = crate::transcript_ops::build_transcript_words(&ctx.state.doc, "recording")
        .into_iter()
        .find(|w| !w.trimmed)
        .map(|w| w.start_sec)
        .unwrap_or(0.0);
    ctx.state.voice_clone_busy = true;
    let status = "Extracting 40s speech sample and cloning voice on ElevenLabs…".to_owned();
    ctx.state.voice_clone_status = status.clone();
    ctx.state.transcript_insert_status = status.clone();
    ctx.state.settings_status_line = status.clone();
    ctx.state.status_banner = Some(status);

    let ai_arc = Arc::clone(&ctx.ai_job);
    let config_dir = ctx.state.settings_dir.clone();
    std::thread::spawn(move || {
        let tmp_wav = config_dir
            .join("tts_cache")
            .join(format!("{}.wav", next_unique_id("voice_clone_sample")));
        let res = crate::settings_store::extract_voice_clone_sample_wav(
            &media_path,
            &tmp_wav,
            first_speech_sec,
            40.0,
        )
        .and_then(|_| {
            crate::settings_store::clone_elevenlabs_voice(&api_key, &clone_name, &tmp_wav)
        })
        .map_err(|e| format!("{e:#}"));
        let _ = std::fs::remove_file(&tmp_wav);
        if let Ok(mut j) = ai_arc.lock() {
            j.pending_voice_clone = Some(res);
        }
    });
}

fn spawn_reset_project_voice_clone(ctx: &mut EditorWindowCtx) {
    let active_tts_id = TTS_PROVIDER_SPECS
        [ctx.state.tts_provider_idx % TTS_PROVIDER_SPECS.len()]
        .0;
    if active_tts_id == "fal" || !crate::settings_store::CLOUD_TTS_ELEVENLABS_ENABLED {
        ctx.state.fal_minimax_voice_id = None;
        ctx.state.set_cached_fal_qwen_embedding_url(None);
        ctx.state.set_cached_fal_chatterbox_ref_url(None);
        ctx.state.set_cached_auto_cloned_voice_id(None);
        persist_editor_settings(&ctx.state);
        let msg = "Cleared cached fal.ai cloned voice".to_owned();
        ctx.state.voice_clone_status = msg.clone();
        ctx.state.settings_status_line = msg.clone();
        ctx.state.status_banner = Some(msg);
        return;
    }
    let Some(cached_id) = ctx.state.cached_auto_cloned_voice_id() else {
        ctx.state.status_banner = Some("No cached project voice clone to reset".into());
        return;
    };
    ctx.state.set_cached_auto_cloned_voice_id(None);
    ctx.state
        .elevenlabs_voices
        .retain(|v| v.voice_id != cached_id);
    if ctx.state.tts_voice == cached_id {
        ctx.state.tts_voice = crate::settings_store::DEFAULT_ELEVENLABS_VOICE_ID.into();
    }
    if ctx.state.inserted_clip_edit_voice == cached_id {
        ctx.state.inserted_clip_edit_voice =
            crate::settings_store::DEFAULT_ELEVENLABS_VOICE_ID.into();
    }
    ctx.state.status_banner = Some("Resetting project voice clone on ElevenLabs…".into());
    let vault = open_native_vault();
    let Ok((Some(sec), _)) = resolve_tts_api_key(vault.as_ref(), "elevenlabs") else {
        ctx.state.status_banner = Some("Cleared project voice clone cache".into());
        return;
    };
    let api_key = sec.expose().to_owned();
    let ai_arc = Arc::clone(&ctx.ai_job);
    std::thread::spawn(move || {
        let res = crate::settings_store::delete_elevenlabs_voice(&api_key, &cached_id)
            .map(|()| "Project voice clone reset and deleted from ElevenLabs".to_owned())
            .map_err(|e| format!("{e:#}"));
        if let Ok(mut j) = ai_arc.lock() {
            j.pending_reset_clone_done = Some(res);
        }
    });
}

fn run_vault_migration_into_ui(ctx: &mut EditorWindowCtx, dry_run: bool) {
    let vault = open_native_vault();
    let dir = default_electron_user_data_dir();
    match run_safestorage_migration_to_vault(&dir, None, vault.as_ref(), dry_run) {
        Ok(report) => {
            ctx.state.refresh_credential_statuses(vault.as_ref());
            let summary = format!(
                "{:?} ({}) · migrated: {} · skipped: {}",
                report.status,
                if dry_run { "dry-run" } else { "applied" },
                report.migrated_providers.len(),
                report.skipped_providers.len()
            );
            ctx.state.migration_status = summary.clone();
            ctx.state.settings_status_line = summary.clone();
            ctx.state.status_banner = Some(summary);
        }
        Err(err) => {
            let msg = format!("Migration error: {err:#}");
            ctx.state.migration_status = msg.clone();
            ctx.state.settings_status_line = msg;
        }
    }
}

fn spawn_inserted_speech_job(ctx: &mut EditorWindowCtx, regenerate_clip_id: Option<String>) {
    if ctx.state.transcript_insert_busy {
        return;
    }
    let active_settings_provider = TTS_PROVIDER_SPECS
        [ctx.state.tts_provider_idx % TTS_PROVIDER_SPECS.len()]
    .0
    .to_owned();
    let active_settings_voice = if ctx.state.tts_voice.trim().is_empty() {
        crate::settings_store::AUTO_CLONE_VOICE_ID.to_owned()
    } else {
        ctx.state.tts_voice.clone()
    };
    let (spoken_text, provider, voice, mut subtitle_only) = if regenerate_clip_id.is_some() {
        (
            ctx.state.inserted_clip_edit_text.trim().to_owned(),
            active_settings_provider,
            active_settings_voice,
            ctx.state.transcript_insert_subtitle_only,
        )
    } else {
        (
            ctx.state.transcript_insert_text.trim().to_owned(),
            active_settings_provider,
            active_settings_voice,
            ctx.state.transcript_insert_subtitle_only,
        )
    };
    if spoken_text.is_empty() {
        let msg = "Type text to insert first".to_owned();
        ctx.state.transcript_insert_error = Some(msg);
        return;
    }

    let is_local = matches!(provider.as_str(), "kokoro" | "piper");
    let mut no_key_subtitle_notice: Option<String> = None;
    let api_key = if subtitle_only {
        String::new()
    } else if is_local {
        let (ok, msg) = probe_local_tts_runtime(&provider);
        if !ok {
            ctx.state.transcript_insert_error = Some(msg.clone());
            ctx.state.status_banner = Some(msg);
            return;
        }
        String::new()
    } else {
        let vault = open_native_vault();
        match resolve_tts_api_key(vault.as_ref(), &provider) {
            Ok((Some(sec), _)) => sec.expose().to_owned(),
            _ => {
                // Pure Descript graceful fallback (`#295`): when no API key is configured,
                // immediately insert as a subtitle-only atomic freeze-frame clip + clean notice!
                subtitle_only = true;
                no_key_subtitle_notice = Some(if provider == "fal" {
                    "Inserted as subtitle clip — add a fal.ai key in AI Settings to generate voice"
                        .to_owned()
                } else {
                    format!(
                        "Inserted as subtitle clip — add a {provider} key in AI Settings to generate voice"
                    )
                });
                String::new()
            }
        }
    };

    // Resolve host clip geometry and cut source timestamp for freeze-frame MP4 construction.
    let caption_lane = ctx.state.caption_settings.caption_lane.clone();
    let anchor_word_id = ctx.state.transcript_insert_anchor_word_id.clone();
    let side = if ctx.state.transcript_insert_side_after {
        crate::transcript_ops::InsertSpeechSide::After
    } else {
        crate::transcript_ops::InsertSpeechSide::Before
    };

    let (host_asset_id, host_video_path, host_webcam_info, cut_source_sec, vid_w, vid_h, vid_fps) =
        if let Some(cid) = regenerate_clip_id.as_deref() {
            let meta = ctx
                .state
                .doc
                .timeline
                .clips
                .iter()
                .find(|c| c.id == cid)
                .and_then(|c| c.inserted_speech.as_ref());
            let parent_id = meta.map(|m| m.parent_source_asset_id.clone()).unwrap_or_default();
            let cut_sec = meta.map(|m| m.split_source_sec).unwrap_or(0.0);
            let parent_asset = ctx.state.doc.assets.iter().find(|a| a.id == parent_id);
            let path = parent_asset.map(|a| PathBuf::from(&a.original_path));
            let cam_info = parent_asset.and_then(|a| a.camera_track.as_ref()).and_then(|ct| {
                (ct.visible && !ct.source_path.trim().is_empty()).then(|| {
                    (
                        PathBuf::from(&ct.source_path),
                        ct.width.unwrap_or(1280),
                        ct.height.unwrap_or(720),
                    )
                })
            });
            let (w, h, fps) = parent_asset
                .and_then(|a| a.video.as_ref())
                .map(|v| (v.width.max(320), v.height.max(180), v.fps.clamp(15.0, 60.0)))
                .unwrap_or((1920, 1080, 30.0));
            (Some(parent_id), path, cam_info, cut_sec, w, h, fps)
        } else {
            let words = crate::transcript_ops::build_transcript_words(&ctx.state.doc, &caption_lane);
            let anchor = anchor_word_id
                .as_deref()
                .and_then(|wid| words.iter().find(|w| w.word_id == wid));
            let (aid, cut_sec) = if let Some(w) = anchor {
                let s = if ctx.state.transcript_insert_side_after {
                    w.end_sec
                } else {
                    w.start_sec
                };
                (Some(w.asset_id.clone()), s)
            } else if let Some(c) = ctx
                .state
                .doc
                .timeline
                .clips
                .iter()
                .rev()
                .find(|c| !c.is_synth_speech())
                .or_else(|| ctx.state.doc.timeline.clips.last())
            {
                (Some(c.asset_id.clone()), c.resolved_source_end_sec())
            } else {
                (None, 0.0)
            };
            let asset = aid
                .as_deref()
                .and_then(|id| ctx.state.doc.assets.iter().find(|a| a.id == id));
            let path = asset.map(|a| PathBuf::from(&a.original_path));
            let cam_info = asset.and_then(|a| a.camera_track.as_ref()).and_then(|ct| {
                (ct.visible && !ct.source_path.trim().is_empty()).then(|| {
                    (
                        PathBuf::from(&ct.source_path),
                        ct.width.unwrap_or(1280),
                        ct.height.unwrap_or(720),
                    )
                })
            });
            let (w, h, fps) = asset
                .and_then(|a| a.video.as_ref())
                .map(|v| (v.width.max(320), v.height.max(180), v.fps.clamp(15.0, 60.0)))
                .unwrap_or((1920, 1080, 30.0));
            (aid, path, cam_info, cut_sec, w, h, fps)
        };

    let fal_voice_model = ctx.state.fal_voice_model.clone();
    let fal_video_model = ctx.state.fal_video_model.clone();
    let fal_video_resolution = ctx.state.fal_video_resolution.clone();
    let fal_lipsync_mode = ctx.state.fal_lipsync_mode.clone();
    let cached_clone_id = if provider == "fal" {
        match fal_voice_model.as_str() {
            "minimax-2.8-hd" => ctx.state.fal_minimax_voice_id.clone(),
            "qwen3-tts-1.7b" => ctx.state.cached_fal_qwen_embedding_url(),
            "chatterbox-multilingual" => ctx.state.cached_fal_chatterbox_ref_url(),
            _ => None,
        }
    } else {
        ctx.state.cached_auto_cloned_voice_id()
    };
    let wants_auto_clone = !subtitle_only
        && ((provider == "fal"
            && crate::settings_store::fal_voice_model_uses_cloning(&fal_voice_model)
            && (voice.trim().is_empty() || voice == crate::settings_store::AUTO_CLONE_VOICE_ID))
            || (provider == "elevenlabs" && voice == crate::settings_store::AUTO_CLONE_VOICE_ID));
    let need_clone_now = wants_auto_clone && cached_clone_id.is_none();
    // Atomic voice + lip-sync SSOT: BOTH initial insertion AND regeneration generate voice + lip-sync
    // together in a single pass so voice and webcam lip movement can NEVER desynchronize!
    let wants_animate_pip = !subtitle_only
        && caption_lane != "voiceover"
        && matches!(provider.as_str(), "fal" | "elevenlabs")
        && ctx.state.transcript_insert_animate_pip
        && host_webcam_info.as_ref().is_some_and(|(p, _, _)| p.is_file());
    let total_steps: u8 = match (need_clone_now, wants_animate_pip) {
        (true, true) => 3,
        (true, false) | (false, true) => 2,
        (false, false) => 1,
    };

    let transcript_words =
        crate::transcript_ops::build_transcript_words(&ctx.state.doc, &caption_lane);
    let first_speech_sec = transcript_words
        .iter()
        .find(|w| !w.trimmed)
        .map(|w| w.start_sec)
        .unwrap_or(0.0);
    let reference_sample_text: String = transcript_words
        .iter()
        .filter(|w| !w.trimmed && w.start_sec <= first_speech_sec + 35.0)
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let project_title = {
        let t = ctx.state.doc.project.title.trim();
        if t.is_empty() {
            "Recording".to_owned()
        } else {
            t.to_owned()
        }
    };
    let el_model_id = ctx.state.elevenlabs_model_id.clone();

    ctx.tts_cancel.store(false, Ordering::Relaxed);
    let cancel_flag = Arc::clone(&ctx.tts_cancel);
    ctx.state.transcript_insert_busy = true;
    ctx.state.updating_inserted_clip_id = regenerate_clip_id.clone();
    ctx.state.transcript_insert_error = None;
    ctx.state.transcript_insert_notice = None;
    ctx.state.inserted_clip_status.clear();
    let status_msg = if subtitle_only {
        "Building subtitle-only clip…".to_owned()
    } else if need_clone_now {
        format!("Step 1/{total_steps} · Cloning speaker voice from recording…")
    } else if wants_animate_pip {
        "Step 1/2 · Generating speech…".to_owned()
    } else {
        format!("Generating {provider} speech…")
    };
    ctx.state.transcript_insert_status = status_msg.clone();
    ctx.state.status_banner = Some(status_msg);

    let ai_arc = Arc::clone(&ctx.ai_job);
    let config_dir = ctx.state.settings_dir.clone();
    let language = ctx.state.stt_language.clone();

    std::thread::spawn(move || {
        let push_progress = |msg: String| {
            if let Ok(mut j) = ai_arc.lock() {
                j.inserted_speech_progress = Some(msg);
            }
        };

        let mode = if subtitle_only {
            openscreen_core::document::InsertedSpeechMode::SubtitleOnly
        } else {
            openscreen_core::document::InsertedSpeechMode::Voice
        };

        // Step 1 (transparent single-pass Auto-Clone when selected and not yet cached)
        let mut effective_voice = voice.clone();
        if wants_auto_clone {
            if let Some(cid) = cached_clone_id {
                effective_voice = cid;
            } else if provider == "fal" {
                push_progress(format!(
                    "Step 1/{total_steps} · Cloning speaker voice from recording…"
                ));
                let Some(media_path) = host_video_path.as_deref().filter(|p| p.is_file()) else {
                    if let Ok(mut j) = ai_arc.lock() {
                        j.pending_inserted_speech_error = Some(
                            "Auto-clone needs a recording file on disk — check your project media."
                                .into(),
                        );
                    }
                    return;
                };
                let sample_wav = config_dir
                    .join("tts_cache")
                    .join(format!("{}.wav", next_unique_id("fal_clone_sample")));
                let ref_txt_opt = (!reference_sample_text.trim().is_empty())
                    .then_some(reference_sample_text.as_str());
                let clone_res = crate::settings_store::extract_voice_clone_sample_wav(
                    media_path,
                    &sample_wav,
                    first_speech_sec,
                    35.0,
                )
                .and_then(|_| {
                    crate::settings_store::fal_clone_voice_from_recording(
                        &api_key,
                        &fal_voice_model,
                        &sample_wav,
                        ref_txt_opt,
                        &cancel_flag,
                        &mut |p| push_progress(format!("Step 1/{total_steps} · {p}")),
                    )
                });
                let _ = std::fs::remove_file(&sample_wav);
                if cancel_flag.load(Ordering::Relaxed) {
                    return;
                }
                match clone_res {
                    Ok(cloned_ref) => {
                        effective_voice = cloned_ref.clone();
                        if let Ok(mut j) = ai_arc.lock() {
                            j.pending_fal_cloned_voice =
                                Some((fal_voice_model.clone(), cloned_ref));
                        }
                    }
                    Err(err) => {
                        if let Ok(mut j) = ai_arc.lock() {
                            j.pending_inserted_speech_error = Some(format!("{err:#}"));
                        }
                        return;
                    }
                }
            } else {
                push_progress(format!(
                    "Step 1/{total_steps} · Cloning speaker voice from recording…"
                ));
                let Some(media_path) = host_video_path.as_deref().filter(|p| p.is_file()) else {
                    if let Ok(mut j) = ai_arc.lock() {
                        j.pending_inserted_speech_error = Some(
                            "Auto-clone needs a recording file on disk — pick an existing ElevenLabs voice instead".into(),
                        );
                    }
                    return;
                };
                let sample_wav = config_dir
                    .join("tts_cache")
                    .join(format!("{}.wav", next_unique_id("auto_clone_sample")));
                let clone_name = format!("OpenScreen — {project_title}");
                let clone_res = crate::settings_store::extract_voice_clone_sample_wav(
                    media_path,
                    &sample_wav,
                    first_speech_sec,
                    40.0,
                )
                .and_then(|_| {
                    crate::settings_store::clone_elevenlabs_voice(
                        &api_key,
                        &clone_name,
                        &sample_wav,
                    )
                });
                let _ = std::fs::remove_file(&sample_wav);
                if cancel_flag.load(Ordering::Relaxed) {
                    return;
                }
                match clone_res {
                    Ok(cloned_opt) => {
                        effective_voice = cloned_opt.voice_id.clone();
                        if let Ok(mut j) = ai_arc.lock() {
                            j.pending_auto_cloned_voice = Some(cloned_opt);
                        }
                    }
                    Err(err) => {
                        if let Ok(mut j) = ai_arc.lock() {
                            j.pending_inserted_speech_error = Some(format!("{err:#}"));
                        }
                        return;
                    }
                }
            }
        }

        if cancel_flag.load(Ordering::Relaxed) {
            return;
        }

        // Step 2: Generate speech (or silent subtitle-only duration)
        let (audio_wav, dur_sec) = if subtitle_only {
            let est = ((spoken_text.split_whitespace().count() as f64) * 0.42).clamp(1.2, 12.0);
            (None, est)
        } else {
            let step_msg = if total_steps == 3 {
                "Step 2/3 · Generating speech with cloned voice…".to_owned()
            } else if total_steps == 2 && need_clone_now {
                "Step 2/2 · Generating speech with cloned voice…".to_owned()
            } else if total_steps == 2 {
                "Step 1/2 · Generating speech…".to_owned()
            } else if wants_auto_clone {
                "Generating speech with cloned voice…".to_owned()
            } else {
                format!("Generating {provider} speech…")
            };
            push_progress(step_msg);
            let chosen_model_id = if provider == "fal" {
                fal_voice_model.as_str()
            } else {
                el_model_id.as_str()
            };
            match crate::settings_store::synthesize_tts_take_with_options(
                &config_dir,
                &provider,
                &effective_voice,
                &spoken_text,
                &api_key,
                Some(chosen_model_id),
                Some(&language),
                &cancel_flag,
            ) {
                Ok(out) => (Some(out.file_path), out.duration_sec.max(0.35)),
                Err(err) => {
                    if let Ok(mut j) = ai_arc.lock() {
                        j.pending_inserted_speech_error = Some(format!("{err:#}"));
                    }
                    return;
                }
            }
        };

        if cancel_flag.load(Ordering::Relaxed) {
            return;
        }

        let clip_mp4 = config_dir
            .join("tts_cache")
            .join(format!("{}.mp4", next_unique_id("synth_clip")));
        if caption_lane != "voiceover" {
            if let Err(err) = crate::settings_store::build_freeze_frame_extension_clip(
                host_video_path.as_deref(),
                cut_source_sec,
                audio_wav.as_deref(),
                dur_sec,
                vid_w,
                vid_h,
                vid_fps,
                &clip_mp4,
            ) {
                if let Ok(mut j) = ai_arc.lock() {
                    j.pending_inserted_speech_error =
                        Some(format!("Failed to build speech video clip: {err:#}"));
                }
                return;
            }
        }

        if cancel_flag.load(Ordering::Relaxed) {
            return;
        }

        // Step 3 (optional single-pass PiP webcam lip-sync / avatar)
        let mut final_webcam_mode = openscreen_core::document::InsertedWebcamMode::HideWebcam;
        let mut final_animated_webcam_path: Option<String> = None;
        let mut completion_notice: Option<String> = no_key_subtitle_notice;

        if wants_animate_pip {
            if let Some((cam_path, cam_w, cam_h)) = host_webcam_info.as_ref() {
                push_progress(format!(
                    "Step {total_steps}/{total_steps} · Animating webcam lip-sync…"
                ));
                match crate::settings_store::generate_webcam_continuity_clip_with_options(
                    &config_dir,
                    &provider,
                    &api_key,
                    &spoken_text,
                    cam_path,
                    cut_source_sec,
                    audio_wav.as_deref(),
                    dur_sec,
                    *cam_w,
                    *cam_h,
                    vid_fps,
                    (provider == "fal").then_some(fal_video_model.as_str()),
                    (provider == "fal").then_some(fal_video_resolution.as_str()),
                    (provider == "fal").then_some(fal_lipsync_mode.as_str()),
                    &cancel_flag,
                ) {
                    Ok(crate::settings_store::ContinuityVideoOutcome::Ready {
                        webcam_mp4_path,
                        ..
                    }) => {
                        final_webcam_mode =
                            openscreen_core::document::InsertedWebcamMode::AnimatePip;
                        final_animated_webcam_path =
                            Some(webcam_mp4_path.to_string_lossy().into_owned());
                    }
                    Ok(crate::settings_store::ContinuityVideoOutcome::FallbackToHideWebcam {
                        reason,
                    }) => {
                        // Keep the generated voice cleanly with webcam hidden (`NoWebcam`)!
                        completion_notice = Some(reason);
                    }
                    Err(err) => {
                        if cancel_flag.load(Ordering::Relaxed) {
                            return;
                        }
                        completion_notice =
                            Some(format!("Webcam avatar skipped ({err:#}) — kept voice clip"));
                    }
                }
            }
        }

        if cancel_flag.load(Ordering::Relaxed) {
            return;
        }

        let clip_media_str = if caption_lane == "voiceover" {
            audio_wav
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            clip_mp4.to_string_lossy().into_owned()
        };
        let audio_path_str = audio_wav.as_ref().map(|p| p.to_string_lossy().into_owned());

        if let Ok(mut j) = ai_arc.lock() {
            if let Some(cid) = regenerate_clip_id {
                j.pending_inserted_speech = Some(InsertedSpeechJobResult::Replace {
                    clip_id: cid,
                    text: spoken_text,
                    provider,
                    voice_id: effective_voice,
                    mode,
                    webcam_mode: final_webcam_mode,
                    clip_media_path: clip_media_str,
                    animated_webcam_path: final_animated_webcam_path,
                    duration_sec: dur_sec,
                    completion_notice,
                });
            } else {
                j.pending_inserted_speech = Some(InsertedSpeechJobResult::Splice {
                    input: crate::transcript_ops::SpliceInsertedSpeechInput {
                        text: spoken_text,
                        provider,
                        voice_id: effective_voice,
                        mode,
                        webcam_mode: final_webcam_mode,
                        clip_media_path: clip_media_str,
                        audio_path: audio_path_str,
                        animated_webcam_path: final_animated_webcam_path,
                        duration_sec: dur_sec,
                        host_asset_id,
                        anchor_word_id,
                        side,
                        caption_lane,
                        language,
                    },
                    completion_notice,
                });
            }
        }
    });
}

fn spawn_tts_synthesis(ctx: &mut EditorWindowCtx) {
    if ctx.state.tts_running {
        return;
    }
    let (tts_id, label, _, is_local) =
        TTS_PROVIDER_SPECS[ctx.state.tts_provider_idx % TTS_PROVIDER_SPECS.len()];
    let vault = open_native_vault();
    let api_key = if is_local {
        let (ok, msg) = probe_local_tts_runtime(tts_id);
        if !ok {
            ctx.state.settings_status_line = msg.clone();
            ctx.state.status_banner = Some(msg);
            return;
        }
        String::new()
    } else {
        match resolve_tts_api_key(vault.as_ref(), tts_id) {
            Ok((Some(sec), _)) => sec.expose().to_string(),
            _ => {
                let msg = format!(
                    "Missing API key for {label} — configure in Settings -> Voice & TTS"
                );
                ctx.state.settings_status_line = msg.clone();
                ctx.state.status_banner = Some(msg);
                return;
            }
        }
    };

    let spoken_text = if !ctx.state.tts_script_draft.trim().is_empty() {
        ctx.state.tts_script_draft.trim().to_string()
    } else {
        ctx.state
            .doc
            .transcript
            .as_ref()
            .map(|tr| {
                tr.words
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if ctx.state.locale.starts_with("fr") {
                    "Bonjour depuis OpenScreen Studio.".to_string()
                } else {
                    "Hello from OpenScreen Studio.".to_string()
                }
            })
    };

    ctx.tts_cancel.store(false, Ordering::Relaxed);
    let cancel_flag = Arc::clone(&ctx.tts_cancel);
    ctx.state.tts_running = true;
    let ai_arc = Arc::clone(&ctx.ai_job);
    if let Ok(mut j) = ai_arc.lock() {
        j.running = true;
    }
    let config_dir = ctx.state.settings_dir.clone();
    let tts_id_owned = tts_id.to_string();
    let label_owned = label.to_string();
    let voice = if tts_id == "fal" {
        if ctx.state.fal_voice_model == "minimax-2.8-hd" {
            ctx.state.fal_minimax_voice_id.clone().unwrap_or_default()
        } else {
            String::new()
        }
    } else {
        ctx.state.tts_voice.clone()
    };
    let chosen_model_id = if tts_id == "fal" {
        ctx.state.fal_voice_model.clone()
    } else {
        ctx.state.elevenlabs_model_id.clone()
    };
    let stt_language = ctx.state.stt_language.clone();
    let start_sec = ctx.state.timeline_sec.max(0.0);
    let clip_id = ctx.state.active_clip_for_edit().map(|c| c.id.clone());
    ctx.state.settings_status_line = format!("Generating {label_owned} AI Speech…");
    ctx.state.status_banner = Some(format!("Generating {label_owned} AI Speech…"));

    std::thread::spawn(move || {
        let res = crate::settings_store::synthesize_tts_take_with_options(
            &config_dir,
            &tts_id_owned,
            &voice,
            &spoken_text,
            &api_key,
            Some(&chosen_model_id),
            Some(&stt_language),
            &cancel_flag,
        );
        if cancel_flag.load(Ordering::Relaxed) {
            if let Ok(mut j) = ai_arc.lock() {
                j.running = false;
            }
            return;
        }
        if let Ok(mut j) = ai_arc.lock() {
            j.running = false;
            match res {
                Ok(out) => {
                    let dur = out.duration_sec.max(0.5);
                    let asset_id = next_unique_id("tts_asset");
                    let track_id = next_unique_id("tts_track");
                    let path_str = out.file_path.to_string_lossy().into_owned();
                    let asset = AxcutAsset {
                        id: asset_id.clone(),
                        kind: AssetKind::Audio,
                        label: format!("AI Speech · {label_owned}"),
                        original_path: path_str,
                        proxy_path: None,
                        waveform_path: None,
                        duration_sec: Some(dur),
                        size_bytes: std::fs::metadata(&out.file_path).ok().map(|m| m.len()),
                        video: None,
                        audio: None,
                        transcription_failure: None,
                        camera_track: None,
                    };
                    let track = AxcutAudioTrack {
                        id: track_id.clone(),
                        track_id: Some(track_id),
                        start_ms: start_sec * 1000.0,
                        end_ms: (start_sec + dur) * 1000.0,
                        clip_id,
                        source_start_sec: Some(0.0),
                        source_end_sec: Some(dur),
                        asset_id,
                        kind: AudioTrackKind::Voiceover,
                        duration_sec: dur,
                        offset_ms: 0,
                        gain_db: 0.0,
                        loop_enabled: false,
                        fade_in_ms: 0,
                        fade_out_ms: 0,
                        end_overflow_ms: None,
                        muted: false,
                        label: format!("AI Speech · {label_owned}"),
                        origin: RegionOrigin::Agent,
                    };
                    j.pending_audio_track = Some((asset, track));
                    j.pending_settings_status = Some(out.summary.clone());
                    j.pending_status = Some(out.summary);
                }
                Err(err) => {
                    let msg = format!("{label_owned} AI Speech error: {err:#}");
                    j.pending_settings_status = Some(msg.clone());
                    j.pending_status = Some(msg);
                }
            }
        }
    });
}

fn encode_pcm16_wav_bytes(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32.saturating_add(data_bytes)).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let q = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }
    out
}

fn is_transcribable_media_asset(a: &AxcutAsset) -> bool {
    let p = a.original_path.to_ascii_lowercase();
    let ok_ext = p.ends_with(".wav")
        || p.ends_with(".mp3")
        || p.ends_with(".mp4")
        || p.ends_with(".mov")
        || p.ends_with(".webm")
        || p.ends_with(".mkv")
        || p.ends_with(".m4a")
        || p.ends_with(".ogg")
        || p.ends_with(".flac");
    ok_ext && std::path::Path::new(&a.original_path).is_file()
}

fn enqueue_auto_transcribe_asset(ctx: &mut EditorWindowCtx, asset_id: String) {
    if !ctx.state.auto_transcribe_import {
        return;
    }
    let already_has = ctx
        .state
        .doc
        .transcripts
        .iter()
        .any(|t| t.asset_id == asset_id && !t.words.is_empty());
    if already_has {
        return;
    }
    let eligible = ctx
        .state
        .doc
        .assets
        .iter()
        .find(|a| a.id == asset_id)
        .is_some_and(|a| a.transcription_failure.is_none() && is_transcribable_media_asset(a));
    if !eligible {
        return;
    }
    let busy = ctx.stt_job.lock().is_ok_and(|s| s.running);
    if busy {
        if !ctx.stt_queue.iter().any(|id| id == &asset_id) {
            ctx.stt_queue.push_back(asset_id);
        }
    } else {
        spawn_stt_transcription(ctx, Some(&asset_id), true);
    }
}

fn enqueue_auto_transcribe_for_doc(ctx: &mut EditorWindowCtx) {
    if !ctx.state.auto_transcribe_import {
        return;
    }
    let mut candidate_ids: Vec<String> = Vec::new();
    for clip in &ctx.state.doc.timeline.clips {
        if !candidate_ids.iter().any(|id| id == &clip.asset_id) {
            candidate_ids.push(clip.asset_id.clone());
        }
    }
    for tr in &ctx.state.doc.audio_tracks {
        if tr.kind == AudioTrackKind::Voiceover
            && !candidate_ids.iter().any(|id| id == &tr.asset_id)
        {
            candidate_ids.push(tr.asset_id.clone());
        }
    }
    for aid in candidate_ids {
        enqueue_auto_transcribe_asset(ctx, aid);
    }
}

/// 100% NON-BLOCKING Whisper STT pipeline (`STT-1..STT-8`):
/// Zero network probes, zero process spawns, zero file I/O on the UI thread!
fn spawn_stt_transcription(
    ctx: &mut EditorWindowCtx,
    target_asset_id: Option<&str>,
    is_auto: bool,
) {
    if ctx.stt_job.lock().is_ok_and(|s| s.running) {
        if let Some(aid) = target_asset_id {
            if !ctx.stt_queue.iter().any(|x| x == aid) {
                ctx.stt_queue.push_back(aid.to_string());
            }
        }
        return;
    }

    let resolved_asset = target_asset_id
        .and_then(|aid| ctx.state.doc.assets.iter().find(|a| a.id == aid))
        .filter(|a| is_transcribable_media_asset(a))
        .or_else(|| {
            ctx.state
                .active_clip_for_edit()
                .and_then(|c| ctx.state.doc.assets.iter().find(|a| a.id == c.asset_id))
                .filter(|a| is_transcribable_media_asset(a))
        })
        .or_else(|| ctx.state.doc.assets.iter().find(|a| is_transcribable_media_asset(a)))
        .cloned();

    let Some(target_asset) = resolved_asset else {
        if !is_auto {
            let msg = "No local media file on disk to transcribe".to_string();
            ctx.state.stt_status = msg.clone();
            ctx.state.settings_status_line = msg.clone();
            ctx.state.status_banner = Some(msg);
        }
        return;
    };

    let source_media = PathBuf::from(&target_asset.original_path);
    let dur_hint_opt = target_asset.duration_sec;
    let asset_id = target_asset.id;
    let config_dir = ctx.state.settings_dir.clone();
    let stt_lang = ctx.state.stt_language.clone();
    let vocab = ctx.state.stt_vocabulary.trim().to_string();
    let preferred_model = crate::settings_store::WHISPER_MODEL_SPECS
        .get(ctx.state.whisper_model_idx % crate::settings_store::WHISPER_MODEL_SPECS.len())
        .map(|(_, fname, _)| (*fname).to_string());

    ctx.stt_cancel.store(false, Ordering::Relaxed);
    let cancel = Arc::clone(&ctx.stt_cancel);
    let stt_arc = Arc::clone(&ctx.stt_job);
    if let Ok(mut s) = stt_arc.lock() {
        s.running = true;
        s.finished = false;
        s.phase = SttPhase::Starting;
        s.progress_pct = 2.0;
        s.progress_label = "Preparing Whisper…".into();
        s.backend_label.clear();
        s.pending_error = None;
    }
    ctx.state.stt_phase = SttPhase::Starting;
    ctx.state.stt_progress_pct = 2.0;
    ctx.state.stt_progress_label = "Preparing Whisper…".into();
    if !is_auto {
        ctx.state.status_banner = Some("Starting local Whisper transcription…".into());
    }

    std::thread::spawn(move || {
        let report_err = |msg: String| {
            if let Ok(mut s) = stt_arc.lock() {
                s.running = false;
                s.finished = true;
                if cancel.load(Ordering::Relaxed) {
                    s.phase = SttPhase::Idle;
                    s.pending_stt_status = Some("Transcription cancelled".into());
                } else if is_auto {
                    // Auto-transcription fails quietly without error toast spam (`STT-6`).
                    s.phase = SttPhase::Idle;
                    s.pending_stt_status = Some(msg);
                } else {
                    s.phase = SttPhase::Error;
                    s.pending_error = Some(msg.clone());
                    s.pending_stt_status = Some(msg.clone());
                    s.pending_settings_status = Some(msg.clone());
                    s.pending_status = Some(msg);
                }
            }
        };

        // 1. Ensure Whisper + Silero VAD models exist (auto-download with live progress if missing).
        let stt_dl_cb = Arc::clone(&stt_arc);
        if let Err(err) = crate::settings_store::ensure_stt_models_with_progress(
            &config_dir,
            &cancel,
            move |label, done, total| {
                let pct = if total > 0 {
                    ((done as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
                } else {
                    0.0
                };
                if let Ok(mut s) = stt_dl_cb.lock() {
                    s.phase = SttPhase::Downloading;
                    s.progress_pct = pct;
                    s.progress_label = format!("Downloading {label} ({pct:.0}%)");
                }
            },
        ) {
            report_err(format!("Whisper model download failed: {err:#}"));
            return;
        }
        if cancel.load(Ordering::Relaxed) {
            report_err("Cancelled".into());
            return;
        }

        let probe_after = probe_stt_runtime(&config_dir);
        if let Ok(mut s) = stt_arc.lock() {
            s.models_disk_bytes = Some(probe_after.models_disk_bytes);
            s.phase = SttPhase::Starting;
            s.progress_pct = 5.0;
            s.progress_label = "Extracting 16 kHz audio…".into();
        }

        // 2. Bounded 16 kHz mono PCM extraction (never allocates 230 MB blindly!).
        let pcm = match crate::audio_wasapi::extract_media_to_16khz_mono_pcm(
            &source_media,
            dur_hint_opt,
        ) {
            Ok(p) => p,
            Err(err) => {
                report_err(format!("Audio extraction failed: {err:#}"));
                return;
            }
        };
        if cancel.load(Ordering::Relaxed) {
            report_err("Cancelled".into());
            return;
        }

        if let Ok(mut s) = stt_arc.lock() {
            s.phase = SttPhase::Starting;
            s.progress_pct = 8.0;
            s.progress_label = "Starting Whisper server…".into();
        }

        // 3. Spawn managed `whisper-stt-server` on an ephemeral free port with automatic `--cpu` retry.
        let srv = match crate::transcript_ops::spawn_managed_whisper_server(
            &config_dir,
            preferred_model.as_deref(),
            &cancel,
        ) {
            Ok(s) => s,
            Err(err) => {
                report_err(format!("Whisper server failed: {err:#}"));
                return;
            }
        };
        let backend_lbl = if srv.cpu_fallback { "CPU" } else { "GPU" }.to_string();
        if let Ok(mut s) = stt_arc.lock() {
            s.phase = SttPhase::Transcribing;
            s.backend_label = backend_lbl.clone();
            s.progress_pct = 10.0;
            s.progress_label = "Transcribing…".into();
        }

        // 4. Chunked 90s inference with live progress + glossary + language pinning + cancellation.
        let total_sec = (pcm.len() as f64) / 16_000.0;
        let chunks = openscreen_core::stt::plan_audio_chunks(total_sec.max(0.1), 90.0);
        let n_chunks = chunks.len().max(1);
        let transport = TcpWhisperTransport::new("127.0.0.1", srv.port);
        let lang_opt = (!stt_lang.eq_ignore_ascii_case("auto")).then_some(stt_lang.as_str());
        let vocab_opt = (!vocab.is_empty()).then_some(vocab.as_str());

        let mut all_words: Vec<openscreen_core::document::AxcutWord> = Vec::new();
        let mut all_segments: Vec<AxcutTranscriptSegment> = Vec::new();
        let mut detected_lang: Option<String> = None;

        for (ci, chunk) in chunks.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                report_err("Cancelled".into());
                return;
            }
            let s_idx = ((chunk.start_sec * 16_000.0).floor() as usize).min(pcm.len());
            let e_idx = ((chunk.end_sec * 16_000.0).ceil() as usize).clamp(s_idx, pcm.len());
            let chunk_samples = &pcm[s_idx..e_idx];
            if chunk_samples.is_empty() {
                continue;
            }
            if let Ok(mut s) = stt_arc.lock() {
                let pct = 10.0 + ((ci as f32) / (n_chunks as f32)) * 86.0;
                s.phase = SttPhase::Transcribing;
                s.progress_pct = pct;
                s.progress_label = if n_chunks > 1 {
                    format!("Transcribing chunk {}/{n_chunks}…", ci + 1)
                } else {
                    "Transcribing…".into()
                };
            }
            let wav_bytes = encode_pcm16_wav_bytes(chunk_samples, 16_000);
            let raw = match openscreen_core::stt::SttTransport::infer(
                &transport,
                &wav_bytes,
                "chunk.wav",
                lang_opt,
                vocab_opt,
            ) {
                Ok(r) => r,
                Err(err) => {
                    report_err(format!("Whisper inference error: {err:#}"));
                    return;
                }
            };
            let norm = normalize_whisper_inference(
                source_media.clone(),
                parse_backend(Some(if srv.cpu_fallback { "cpu" } else { "vulkan" })),
                raw,
                None,
                Some(chunk.end_sec - chunk.start_sec),
                SttTiming::default(),
            );
            if detected_lang.is_none() {
                detected_lang = norm.detected_language.clone();
            }
            let offset = chunk.start_sec;
            for (si, seg) in norm.segments.iter().enumerate() {
                let seg_id = format!("seg_{ci}_{si}");
                let mut word_ids = Vec::with_capacity(seg.words.len());
                for (wi, w) in seg.words.iter().enumerate() {
                    let wid = format!("w_{ci}_{si}_{wi}");
                    word_ids.push(wid.clone());
                    all_words.push(openscreen_core::document::AxcutWord {
                        id: wid,
                        segment_id: seg_id.clone(),
                        text: w.text.clone(),
                        start_sec: w.start_sec + offset,
                        end_sec: w.end_sec + offset,
                        original_text: None,
                        source: Some(openscreen_core::document::WordSource::Asr),
                    });
                }
                all_segments.push(AxcutTranscriptSegment {
                    id: seg_id,
                    kind: TranscriptSegmentKind::Speech,
                    start_sec: seg.start_sec + offset,
                    end_sec: seg.end_sec + offset,
                    text: seg.text.clone(),
                    word_ids,
                });
            }
        }
        // `srv` drops cleanly here, terminating the ephemeral `whisper-stt-server` process.
        drop(srv);

        let count = all_words.len();
        if let Ok(mut s) = stt_arc.lock() {
            s.running = false;
            s.finished = true;
            s.phase = SttPhase::Idle;
            s.progress_pct = 100.0;
            s.pending_transcript = Some(AxcutTranscript {
                asset_id,
                language: detected_lang.unwrap_or(stt_lang),
                source_dsl_path: None,
                source_json_path: None,
                words: all_words,
                segments: all_segments,
            });
            let msg = format!("Transcribed {count} words ({backend_lbl})");
            s.pending_stt_status = Some(msg.clone());
            s.pending_settings_status = Some(msg.clone());
            if !is_auto {
                s.pending_status = Some(msg);
            }
        }
    });
}

fn map_uia_action_to_hit(
    ctx: &mut EditorWindowCtx,
    hwnd: HWND,
    automation_id: &str,
) -> Option<UiControlHit> {
    match automation_id {
        "topbar.chatToggle" => Some(UiControlHit::ToggleChatPanel),
        "topbar.brandMenu" => Some(UiControlHit::ToggleAppMenu),
        "topbar.mode.media" => Some(UiControlHit::SetMode(EditorWorkspaceMode::Media)),
        "topbar.mode.edit" => Some(UiControlHit::SetMode(EditorWorkspaceMode::Edit)),
        "topbar.mode.rec" => Some(UiControlHit::SetMode(EditorWorkspaceMode::Rec)),
        "topbar.undo" => Some(UiControlHit::Undo),
        "topbar.redo" => Some(UiControlHit::Redo),
        "topbar.presets" => Some(UiControlHit::TogglePresetsMenu),
        "topbar.theme" => Some(UiControlHit::ToggleTheme),
        "topbar.locale" => Some(UiControlHit::OpenLocaleDropdown),
        "topbar.settings" => Some(UiControlHit::OpenDialog(ActiveDialog::Settings)),
        "topbar.export" => Some(UiControlHit::OpenDialog(ActiveDialog::Export)),
        "rail.Effects" => Some(UiControlHit::SelectFacet(InspectorFacet::Effects)),
        "rail.Layout" => Some(UiControlHit::SelectFacet(InspectorFacet::Layout)),
        "rail.Audio" => Some(UiControlHit::SelectFacet(InspectorFacet::Audio)),
        "rail.Cursor" => Some(UiControlHit::SelectFacet(InspectorFacet::Cursor)),
        "rail.Transcript" => Some(UiControlHit::SelectFacet(InspectorFacet::Transcript)),
        "rail.editClip" => Some(UiControlHit::OpenEditClip(None)),
        "inspector.aiSettings" => Some(UiControlHit::PanelControl(
            InspectorControlAction::OpenVoiceSettings,
        )),
        "inspector.help" => Some(UiControlHit::ToggleInspectorHelp),
        "inspector.collapse" => Some(UiControlHit::ToggleInspectorOpen),
        "inspector.captionsBtn" => Some(UiControlHit::PanelControl(
            InspectorControlAction::SetTranscriptSubtab(crate::ui_model::TranscriptSubtab::Captions),
        )),
        "inspector.captionsClose" => Some(UiControlHit::PanelControl(
            InspectorControlAction::SetTranscriptSubtab(
                crate::ui_model::TranscriptSubtab::Transcript,
            ),
        )),
        "transport.playPause" => Some(UiControlHit::PlayPause),
        "rec.sourcePill" => Some(UiControlHit::PanelControl(
            InspectorControlAction::OpenRecordSourcePicker,
        )),
        "rec.cancel" => Some(UiControlHit::RecCancel),
        "rec.startRecording" => Some(UiControlHit::RecNewRecording),
        "rec.addToProject" => Some(UiControlHit::RecAddToCurrentProject),
        "media.search" => Some(UiControlHit::FocusInput(InputFocusTarget::MediaSearch)),
        "media.sttVocabulary" => Some(UiControlHit::FocusInput(InputFocusTarget::SttVocabulary)),
        "media.import" => Some(UiControlHit::MediaImport),
        "media.sttLang" => Some(UiControlHit::MediaTranscriptLangDropdown),
        "media.regenTranscript" => Some(UiControlHit::MediaRegenerateTranscript),
        "chat.compact" => Some(UiControlHit::PanelControl(InspectorControlAction::ChatSummarize)),
        "chat.settings" | "chat.setupProvider" => Some(UiControlHit::OpenDialog(ActiveDialog::Settings)),
        "chat.history" => Some(UiControlHit::PanelControl(InspectorControlAction::OpenChatHistory)),
        "chat.new" => Some(UiControlHit::PanelControl(InspectorControlAction::ChatNewConversation)),
        "chat.send" => Some(UiControlHit::SendChat),
        "chat.input" => Some(UiControlHit::FocusInput(InputFocusTarget::ChatInput)),
        _ => {
            if let Some(rest) = automation_id.strip_prefix("appmenu.") {
                let idx = rest.parse::<usize>().ok()?;
                let layout = current_layout(ctx, hwnd);
                layout
                    .app_menu_items
                    .get(idx)
                    .map(|(act, _, _, _)| UiControlHit::AppMenuItem(*act))
            } else if let Some(rest) = automation_id.strip_prefix("dropdown.") {
                let idx = rest.parse::<usize>().ok()?;
                Some(UiControlHit::DropdownOption(idx))
            } else if let Some(rest) = automation_id.strip_prefix("preset.") {
                let idx = rest.parse::<usize>().ok()?;
                Some(UiControlHit::ApplyPreset(idx))
            } else if let Some(rest) = automation_id.strip_prefix("ctrl.") {
                let layout = current_layout(ctx, hwnd);
                layout
                    .inspector_controls
                    .into_iter()
                    .chain(layout.dialog_controls)
                    .chain(layout.presets_controls)
                    .chain(layout.clip_picker_controls)
                    .chain(layout.audio_popover_controls)
                    .chain(layout.voiceover_bar_controls)
                    .chain(layout.chat_controls)
                    .find(|ctrl| ctrl.id == rest)
                    .map(|ctrl| UiControlHit::PanelControl(ctrl.action))
            } else if let Some(rest) = automation_id.strip_prefix("timeline.pill.") {
                let layout = current_layout(ctx, hwnd);
                layout
                    .pills
                    .into_iter()
                    .find(|pill| pill.id == rest)
                    .map(|pill| UiControlHit::TimelinePill {
                        id: pill.id,
                        kind: pill.kind,
                    })
            } else {
                None
            }
        }
    }
}

fn lookup_pill_span(state: &EditorPilotState, id: &str, kind: TimelinePillKind) -> Option<(f64, f64)> {
    match kind {
        TimelinePillKind::Clip => None,
        TimelinePillKind::Zoom => state
            .doc
            .zoom_ranges
            .iter()
            .find(|z| z.id == id)
            .map(|z| (z.start_ms / 1000.0, z.end_ms / 1000.0)),
        TimelinePillKind::Annotation => state
            .doc
            .annotations
            .iter()
            .find(|a| a.id == id)
            .map(|a| (a.start_ms / 1000.0, a.end_ms / 1000.0)),
        TimelinePillKind::Trim => state
            .doc
            .timeline
            .trim_ranges
            .iter()
            .find(|t| t.id == id)
            .map(|t| {
                openscreen_core::timeline::trim_to_timeline_span(t, &state.doc.timeline.clips)
                    .map_or((t.start_sec, t.end_sec), |iv| (iv.start_sec, iv.end_sec))
            }),
        TimelinePillKind::Speed => id
            .strip_prefix("speed_")
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|idx| state.doc.timeline.speed_ranges.get(idx))
            .map(|s| (s.start_sec, s.end_sec)),
        TimelinePillKind::Audio => state
            .doc
            .audio_tracks
            .iter()
            .find(|a| a.id == id)
            .map(|a| (a.start_ms / 1000.0, a.end_ms / 1000.0)),
        TimelinePillKind::Layout => None,
    }
}

fn apply_pill_span(
    state: &mut EditorPilotState,
    id: &str,
    kind: TimelinePillKind,
    start_sec: f64,
    end_sec: f64,
) {
    match kind {
        TimelinePillKind::Clip => {}
        TimelinePillKind::Zoom => {
            let anchor = crate::ui_model::raw_span_to_clip_source_anchor(
                &state.doc.timeline.clips,
                start_sec,
                end_sec,
            );
            if let Some(z) = state.doc.zoom_ranges.iter_mut().find(|z| z.id == id) {
                z.start_ms = start_sec * 1000.0;
                z.end_ms = end_sec * 1000.0;
                if let Some((cid, _, ss, se)) = anchor {
                    z.clip_id = Some(cid);
                    z.source_start_sec = Some(ss);
                    z.source_end_sec = Some(se);
                } else {
                    z.source_start_sec = Some(start_sec);
                    z.source_end_sec = Some(end_sec);
                }
                state.dirty = true;
                state.scene_dirty = true;
            }
        }
        TimelinePillKind::Annotation => {
            let anchor = crate::ui_model::raw_span_to_clip_source_anchor(
                &state.doc.timeline.clips,
                start_sec,
                end_sec,
            );
            if let Some(a) = state.doc.annotations.iter_mut().find(|a| a.id == id) {
                a.start_ms = start_sec * 1000.0;
                a.end_ms = end_sec * 1000.0;
                if let Some((cid, _, ss, se)) = anchor {
                    a.clip_id = Some(cid);
                    a.source_start_sec = Some(ss);
                    a.source_end_sec = Some(se);
                } else {
                    a.source_start_sec = Some(start_sec);
                    a.source_end_sec = Some(end_sec);
                }
                state.dirty = true;
                state.scene_dirty = true;
            }
        }
        TimelinePillKind::Trim => {
            let anchor = crate::ui_model::raw_span_to_clip_source_anchor(
                &state.doc.timeline.clips,
                start_sec,
                end_sec,
            );
            if let Some(t) = state.doc.timeline.trim_ranges.iter_mut().find(|t| t.id == id) {
                if let Some((cid, aid, ss, se)) = anchor {
                    t.clip_id = Some(cid);
                    t.asset_id = aid;
                    t.start_sec = ss;
                    t.end_sec = se;
                } else {
                    t.start_sec = start_sec;
                    t.end_sec = end_sec;
                }
                state.dirty = true;
                state.scene_dirty = true;
            }
        }
        TimelinePillKind::Speed => {
            if let Some(idx) = id.strip_prefix("speed_").and_then(|s| s.parse::<usize>().ok()) {
                if let Some(s) = state.doc.timeline.speed_ranges.get_mut(idx) {
                    s.start_sec = start_sec;
                    s.end_sec = end_sec;
                    state.dirty = true;
                    state.scene_dirty = true;
                }
            }
        }
        TimelinePillKind::Audio => {
            if let Some(a) = state.doc.audio_tracks.iter_mut().find(|a| a.id == id) {
                a.start_ms = start_sec * 1000.0;
                a.end_ms = end_sec * 1000.0;
                a.duration_sec = (end_sec - start_sec).max(0.1);
                state.dirty = true;
                state.scene_dirty = true;
            }
        }
        TimelinePillKind::Layout => {}
    }
}

fn start_wgc_recording(
    editor_hwnd: HWND,
    ctx: &mut EditorWindowCtx,
    target_mode: RecTargetMode,
    launched_from_editor: bool,
) {
    if ctx.capture.is_some() || ctx.rec_countdown_pending.is_some() || ctx.hud.saving {
        return;
    }
    // Never leave a stale Source Picker / modal dialog open across recording start (`DEF-7a`).
    ctx.state.dialog = ActiveDialog::None;
    ctx.state.open_dropdown = None;
    ctx.state.app_menu_open = false;
    ctx.state.presets_menu_open = false;
    ctx.uia_deferred = true;
    if let Err(msg) = preflight_recording_dir(&ctx.state.effective_recordings_dir()) {
        ctx.state.status_banner = Some(msg.clone());
        ctx.hud.status_notice = Some(msg);
        ctx.hud_needs_paint = true;
        ctx.needs_render = true;
        return;
    }
    if ctx.state.rec_countdown_sec > 0 {
        // Begin releasing preview camera + mic right at countdown start so `wgc-capture.exe`
        // starts in ~0 ms when the countdown reaches 0 (`#231`).
        ctx.last_desired_cam = None;
        ctx.cam_ctrl.set_desired(None);
        ctx.mic_ctrl.set_desired(None);
        let secs = ctx.state.rec_countdown_sec;
        let now = Instant::now();
        ctx.rec_countdown_pending = Some((
            target_mode,
            launched_from_editor,
            now + std::time::Duration::from_secs(secs as u64),
        ));
        ctx.state.rec_countdown_remaining = Some(secs);
        ctx.countdown_tick_started_at = now;
        position_countdown_window(ctx);
        let cd_dpi = window_dpi(ctx.countdown_hwnd);
        let _ = ctx
            .gpu
            .render_countdown_to_presenter(&ctx.countdown_presenter, secs, 0.0, cd_dpi);
        unsafe {
            let _ = RegisterHotKey(
                editor_hwnd,
                HOTKEY_CANCEL_COUNTDOWN_ID,
                HOT_KEY_MODIFIERS(0),
                VK_ESCAPE.0 as u32,
            );
            let _ = ShowWindow(ctx.countdown_hwnd, SW_SHOW);
        }
        ctx.needs_render = true;
        return;
    }
    start_wgc_recording_now(editor_hwnd, ctx, target_mode, launched_from_editor);
}

fn start_wgc_recording_now(
    editor_hwnd: HWND,
    ctx: &mut EditorWindowCtx,
    target_mode: RecTargetMode,
    launched_from_editor: bool,
) {
    if ctx.capture.is_some() {
        return;
    }
    ctx.state.dialog = ActiveDialog::None;
    ctx.state.open_dropdown = None;
    ctx.state.app_menu_open = false;
    ctx.state.presets_menu_open = false;
    let Some(exe) = resolve_wgc_capture_exe() else {
        let msg = "wgc-capture.exe not found next to openscreen-win.exe".to_string();
        ctx.state.status_banner = Some(msg.clone());
        ctx.hud.status_notice = Some(msg);
        ctx.hud_needs_paint = true;
        ctx.needs_render = true;
        return;
    };
    if ctx.state.rec_sources.is_empty() || ctx.state.rec_mic_devices.is_empty() {
        refresh_hardware_devices(&mut ctx.state);
    }
    // Single-owner handoff: cleanly release in-process MF camera reader and WASAPI mic meter
    // BEFORE spawning `wgc-capture.exe` so there is zero device-busy contention!
    ctx.last_desired_cam = None;
    let _ = ctx
        .cam_ctrl
        .wait_until_released(std::time::Duration::from_millis(1500));
    let _ = ctx
        .mic_ctrl
        .wait_until_released(std::time::Duration::from_millis(250));
    let rec_dir = ctx.state.effective_recordings_dir();
    if let Err(err) = std::fs::create_dir_all(&rec_dir) {
        eprintln!("[win_shell] failed creating recordings dir {}: {err}", rec_dir.display());
    }
    let recording_id = unix_millis_now() as i64;
    let take_id = format!("recording-{recording_id}");
    let out_path: PathBuf = rec_dir.join(format!("{take_id}.mp4"));

    let want_sys_audio = ctx.state.rec_system_audio;
    let want_mic = ctx.state.rec_mic;
    let want_cam = ctx.state.rec_camera;
    let editable_cursor = ctx.state.rec_editable_cursor;

    let cam_path = want_cam.then(|| rec_dir.join(format!("{take_id}-webcam.mp4")));
    let selected_src = ctx.state.rec_sources.get(ctx.state.rec_source_idx).cloned();
    let is_window = selected_src
        .as_ref()
        .is_some_and(|s| s.source_type == "window");
    let (src_type, src_id, display_id, window_handle, dx, dy, dw, dh, has_bounds) =
        if let Some(ref s) = selected_src {
            if is_window {
                (
                    "window".to_string(),
                    format!("window:{}:0", s.id),
                    0_i64,
                    Some(s.id.clone()),
                    s.x,
                    s.y,
                    s.width as i32,
                    s.height as i32,
                    false,
                )
            } else {
                (
                    "display".to_string(),
                    s.id.clone(),
                    s.display_id,
                    None,
                    s.x,
                    s.y,
                    s.width as i32,
                    s.height as i32,
                    s.width > 0 && s.height > 0,
                )
            }
        } else {
            (
                "display".to_string(),
                "screen:0:0".to_string(),
                0_i64,
                None,
                0,
                0,
                1920,
                1080,
                false,
            )
        };

    let mic_id = if want_mic {
        ctx.state
            .rec_mic_device_ids
            .get(ctx.state.rec_mic_device_idx)
            .cloned()
            .unwrap_or_default()
    } else {
        String::new()
    };
    // When `mic_id` is empty ("Default (<name>)"), leave `mic_name` empty too so
    // `wgc-capture.exe` opens Windows' default capture endpoint via `GetDefaultAudioEndpoint`.
    let mic_name = if want_mic && !mic_id.is_empty() {
        ctx.state
            .rec_mic_devices
            .get(ctx.state.rec_mic_device_idx)
            .cloned()
            .unwrap_or_default()
    } else {
        String::new()
    };
    let cam_name = if want_cam {
        ctx.state
            .rec_cam_devices
            .get(ctx.state.rec_cam_device_idx)
            .cloned()
            .unwrap_or_default()
    } else {
        String::new()
    };
    let cam_id = if want_cam {
        ctx.state
            .rec_cam_device_ids
            .get(ctx.state.rec_cam_device_idx)
            .cloned()
            .unwrap_or_default()
    } else {
        String::new()
    };
    let cam_clsid = if want_cam {
        ctx.state
            .rec_cam_device_clsids
            .get(ctx.state.rec_cam_device_idx)
            .cloned()
            .unwrap_or_default()
    } else {
        String::new()
    };
    let (cam_w, cam_h) = match ctx.hud.camera_quality.as_str() {
        "1080p" => (1920, 1080),
        "1440p" => (2560, 1440),
        _ => (3840, 2160),
    };

    // Create double-buffered shared-memory live webcam preview transport BEFORE spawning
    // `wgc-capture.exe` so the floating camera preview stays live at 30–60 FPS (zero disk I/O!).
    ctx.cam_shm = None;
    ctx.last_cam_frame_seq = 0;
    let (shm_name, shm_event_name) = if want_cam {
        match WebcamShmSession::create(recording_id) {
            Ok(session) => {
                let s = session.shm_name.clone();
                let e = session.event_name.clone();
                ctx.cam_shm = Some(session);
                (s, e)
            }
            Err(err) => {
                eprintln!("[win_shell] WebcamShmSession::create failed (non-fatal): {err:#}");
                (String::new(), String::new())
            }
        }
    } else {
        (String::new(), String::new())
    };

    // CRITICAL v2.5.0 parity: `captureCursor` is `false` when Editable Cursor is ON so OS cursor
    // is hidden in video and composited cleanly from `<screenPath>.cursor.json`!
    let cam_path_for_cleanup = cam_path.clone();
    let cfg = WgcCaptureConfig {
        schema_version: 2,
        recording_id,
        source_type: src_type,
        source_id: src_id,
        display_id,
        window_handle: window_handle.clone(),
        output_path: out_path.clone(),
        screen_path: out_path.clone(),
        webcam_path: cam_path,
        webcam_preview_path: None,
        webcam_preview_shm_name: shm_name,
        webcam_preview_event_name: shm_event_name,
        fps: 60,
        video_width: dw.max(0) as u32,
        video_height: dh.max(0) as u32,
        display_x: dx,
        display_y: dy,
        display_w: dw,
        display_h: dh,
        has_display_bounds: has_bounds,
        capture_system_audio: want_sys_audio,
        capture_mic: want_mic,
        microphone_device_id: mic_id,
        microphone_device_name: mic_name,
        microphone_gain: 1.0,
        capture_cursor: !editable_cursor,
        webcam_enabled: want_cam,
        webcam_device_id: cam_id,
        webcam_device_name: cam_name,
        webcam_direct_show_clsid: cam_clsid,
        webcam_width: cam_w,
        webcam_height: cam_h,
        webcam_fps: 30,
        hide_desktop_icons: !is_window && ctx.state.rec_hide_icons,
        prefer_software_encoder: false,
        software_encoder_adapters: String::new(),
    };

    // Spawn sibling `cursor-sampler.exe` before WGC when Editable Cursor is enabled
    let cursor_sampler = if editable_cursor {
        resolve_cursor_sampler_exe().and_then(|cs_exe| {
            match CursorSamplerSession::spawn(
                &cs_exe,
                (dx, dy, dw.max(1) as u32, dh.max(1) as u32),
                window_handle.as_deref(),
            ) {
                Ok(s) => Some(s),
                Err(err) => {
                    eprintln!("[win_shell] cursor-sampler launch failed (non-fatal): {err:#}");
                    None
                }
            }
        })
    } else {
        None
    };

    // Close any open HUD popover & hide Editor before starting capture so the recording is clean.
    ctx.hud.open_popover = HudPopoverKind::None;
    ctx.hud.status_notice = None;
    sync_hud_popover(ctx);
    unsafe {
        let _ = ShowWindow(editor_hwnd, SW_HIDE);
        let _ = ShowWindow(ctx.hud_hwnd, SW_SHOW);
    }

    match WgcCaptureProcess::spawn(&exe, cfg, &rec_dir) {
        Ok(proc) => {
            ctx.capture = Some(ActiveWgcCapture {
                process: proc,
                cursor_sampler,
                target_mode,
                launched_from_editor,
                screen_path: out_path,
            });
            ctx.hud.recording = true;
            ctx.hud.saving = false;
            ctx.hud.paused = false;
            ctx.hud.elapsed_sec = 0.0;
            ctx.hud.visible = true;
            ctx.hud.recompute_layout();
            sync_hud_popover(ctx);
            sync_floating_camera_preview(ctx);
            let tip = format!("Recording: {}", ctx.hud.source_label);
            update_tray_icon(editor_hwnd, ctx.tray_icon_rec, &tip);
            ctx.hud_needs_paint = true;
        }
        Err(err) => {
            ctx.cam_shm = None;
            if let Some(cs) = cursor_sampler {
                cs.cancel();
            }
            for orphan in [Some(&out_path), cam_path_for_cleanup.as_ref()]
                .into_iter()
                .flatten()
            {
                if std::fs::metadata(orphan).is_ok_and(|m| m.len() == 0) {
                    let _ = std::fs::remove_file(orphan);
                }
            }
            let msg = format!("Capture launch failed: {err:#}");
            eprintln!("[win_shell] {msg}");
            ctx.state.status_banner = Some(msg.clone());
            ctx.hud.status_notice = Some(msg);
            ctx.hud.recording = false;
            ctx.hud.saving = false;
            ctx.hud.recompute_layout();
            sync_floating_camera_preview(ctx);
            ctx.hud_needs_paint = true;
            if launched_from_editor {
                unsafe {
                    let _ = ShowWindow(ctx.hud_hwnd, SW_HIDE);
                    let _ = ShowWindow(editor_hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(editor_hwnd);
                }
                ctx.needs_render = true;
            }
        }
    }
}

/// Non-blocking async recording stop: immediately switches HUD to `"Saving"` and finalizes
/// `wgc-capture.exe` + `cursor-sampler.exe` on a worker thread so the Win32 UI pump stays 100% live!
fn finish_wgc_recording(editor_hwnd: HWND, ctx: &mut EditorWindowCtx) {
    let Some(cap) = ctx.capture.take() else {
        return;
    };
    let elapsed = cap.process.active_elapsed_sec().max(0.5);
    let pause_ranges = cap.process.pause_ranges_ms();
    let capture_started_epoch_ms = cap.process.recording_started_epoch_ms();

    ctx.hud.saving = true;
    ctx.hud.recompute_layout();
    ctx.hud_needs_paint = true;
    paint_hud_window(
        ctx.hud_hwnd,
        &ctx.gpu,
        &ctx.hud_presenter,
        &ctx.hud,
        ctx.state.rec_camera_preview_png.as_deref(),
    );

    let out_slot = Arc::clone(&ctx.pending_stop_out);
    let notify_hwnd = editor_hwnd.0 as isize;
    std::thread::Builder::new()
        .name("openscreen-capture-stop".to_string())
        .spawn(move || {
            let stop_res = cap.process.stop(None).map_err(|e| format!("{e:#}"));
            let cursor_path = if let Some(cs) = cap.cursor_sampler {
                let offset_ms = capture_started_epoch_ms.saturating_sub(cs.start_epoch_ms()) as f64;
                match cs.stop_and_write(&cap.screen_path, offset_ms, &pause_ranges) {
                    Ok(p) => Some(p),
                    Err(err) => {
                        eprintln!("[win_shell] cursor-sampler write failed: {err:#}");
                        None
                    }
                }
            } else {
                None
            };
            if let Ok(mut g) = out_slot.lock() {
                *g = Some(CompletedCaptureStop {
                    stop_res,
                    cursor_path,
                    elapsed,
                    target_mode: cap.target_mode,
                    launched_from_editor: cap.launched_from_editor,
                });
            }
            unsafe {
                let _ = PostMessageW(
                    HWND(notify_hwnd as *mut c_void),
                    WM_APP_CAPTURE_STOPPED,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        })
        .ok();
}

fn complete_wgc_recording_stop(
    editor_hwnd: HWND,
    ctx: &mut EditorWindowCtx,
    completed: CompletedCaptureStop,
) {
    // Release active-recording SHM bridge now that `wgc-capture.exe` has exited.
    ctx.cam_shm = None;
    ctx.last_cam_frame_seq = 0;
    ctx.state.dialog = ActiveDialog::None;
    ctx.state.open_dropdown = None;
    ctx.uia_deferred = true;

    ctx.hud.recording = false;
    ctx.hud.saving = false;
    ctx.hud.paused = false;
    ctx.hud.elapsed_sec = 0.0;
    ctx.hud.status_notice = None;
    ctx.hud.recompute_layout();
    update_tray_icon(editor_hwnd, ctx.tray_icon_idle, "OpenScreen");
    ctx.hud_needs_paint = true;

    match completed.stop_res {
        Ok(mut res) => {
            res.cursor_path = completed.cursor_path;
            // Discard corrupt/0-frame webcam recordings (e.g. inactive virtual camera leaving an
            // unfinalized MP4 with `moov atom not found`) before attaching `cameraTrack`.
            if let Some(ref cam_p) = res.webcam_path {
                if !is_valid_recorded_mp4(cam_p) {
                    eprintln!(
                        "[win_shell] discarding invalid/0-frame webcam file {}",
                        cam_p.display()
                    );
                    let _ = std::fs::remove_file(cam_p);
                    res.webcam_path = None;
                }
            }
            let rec_dir = ctx.state.effective_recordings_dir();
            let auto_zoom_on = ctx.state.rec_auto_zoom;
            if completed.target_mode == RecTargetMode::NewProject {
                let stem = res
                    .screen_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Recording")
                    .to_string();
                let mut new_doc = create_empty_document(
                    next_unique_id("proj"),
                    &stem,
                    utc_iso_now(),
                );
                let (_asset_id, clip_id) =
                    append_capture_to_document(&mut new_doc, &res, Some(completed.elapsed));
                if auto_zoom_on {
                    if let (Some(cpath), Some(clip)) =
                        (res.cursor_path.as_deref(), new_doc.timeline.clips.last())
                    {
                        let clip_dur_ms =
                            ((clip.timeline_end_sec - clip.timeline_start_sec).max(0.0)) * 1000.0;
                        let auto_zooms = plan_auto_zooms_from_cursor_json(
                            cpath,
                            clip_dur_ms,
                            &clip.id,
                            clip.timeline_start_sec,
                            clip.source_start_sec,
                        );
                        new_doc.zoom_ranges.extend(auto_zooms);
                    }
                }
                // Configure default v2.5.0 appearance (`aspectRatio: "auto"`) & enable webcam layer if captured.
                let mut legacy = serde_json::json!({
                    "wallpaper": "/wallpapers/wallpaper11.jpg",
                    "padding": 50,
                    "borderRadius": 12,
                    "shadowIntensity": 0.6,
                    "aspectRatio": "auto",
                    "cursorShow": true,
                    "cursorTheme": "default",
                    "recordingMuted": false,
                    "showWebcam": res.webcam_path.is_some(),
                });
                if res.webcam_path.is_some() {
                    if let Some(obj) = legacy.as_object_mut() {
                        obj.insert(
                            "webcamLayoutPreset".into(),
                            serde_json::json!("picture-in-picture"),
                        );
                    }
                }
                new_doc.legacy_editor = Some(legacy);

                // Persist real `.openscreen` project file into Recordings directory
                let proj_path = rec_dir.join(format!("{stem}.openscreen"));
                ctx.state.doc = new_doc;
                ctx.state.project_path = Some(proj_path.clone());
                ctx.state.history = openscreen_core::commands::CommandHistory::default();
                ctx.state.sync_cached_fields_from_doc();
                // Auto-apply default Style Preset for newly created recordings (`F8-1`).
                if let Some(def_id) =
                    crate::presets_store::StylePresetStore::new(&ctx.state.settings_dir)
                        .default_preset_id()
                {
                    if let Some(entry) = ctx
                        .state
                        .style_presets
                        .iter()
                        .find(|p| p.id == def_id)
                        .cloned()
                    {
                        ctx.state.apply_style_preset_entry(&entry);
                        ctx.state.history = openscreen_core::commands::CommandHistory::default();
                    }
                }
                if let Ok(json_bytes) = serde_json::to_vec_pretty(&ctx.state.doc) {
                    if let Err(err) =
                        openscreen_core::store::write_file_atomic(&proj_path, &json_bytes)
                    {
                        eprintln!("[win_shell] failed saving {}: {err:#}", proj_path.display());
                    }
                }
                record_recent_project(&mut ctx.state, &proj_path);
                ctx.state.selected_id = Some(clip_id);
                ctx.state.timeline_sec = 0.0;
                ctx.state.playing = false;
                ctx.state.waveform_peaks.clear();
                ctx.state.dirty = false;
            } else {
                let prev = ctx.state.doc.clone();
                let (_asset_id, clip_id) =
                    append_capture_to_document(&mut ctx.state.doc, &res, Some(completed.elapsed));
                if auto_zoom_on {
                    if let (Some(cpath), Some(clip)) = (
                        res.cursor_path.as_deref(),
                        ctx.state.doc.timeline.clips.last().cloned(),
                    ) {
                        let clip_dur_ms =
                            ((clip.timeline_end_sec - clip.timeline_start_sec).max(0.0)) * 1000.0;
                        let auto_zooms = plan_auto_zooms_from_cursor_json(
                            cpath,
                            clip_dur_ms,
                            &clip.id,
                            clip.timeline_start_sec,
                            clip.source_start_sec,
                        );
                        ctx.state.doc.zoom_ranges.extend(auto_zooms);
                    }
                }
                ctx.state.history.push_snapshot("Add recorded clip", prev);
                ctx.state.selected_id = Some(clip_id);
                ctx.state.dirty = true;
            }
            ctx.state.mode = EditorWorkspaceMode::Edit;
            ctx.state.scene_dirty = true;
            ctx.state.status_banner = Some(if res.salvaged_on_timeout {
                "Recording salvaged and opened in Studio".into()
            } else {
                "Recording saved and opened in Studio".into()
            });
            ctx.state.refresh_recordings_entries();
            ctx.gpu.reset_compositor_session();
            let reset_clk = matches!(completed.target_mode, RecTargetMode::NewProject);
            spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, reset_clk);
            sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);

            unsafe {
                let _ = ShowWindow(ctx.hud_hwnd, SW_HIDE);
                let _ = ShowWindow(ctx.cam_preview_hwnd, SW_HIDE);
                let _ = ShowWindow(editor_hwnd, SW_SHOW);
                let _ = SetForegroundWindow(editor_hwnd);
            }
            sync_floating_camera_preview(ctx);
            enqueue_auto_transcribe_for_doc(ctx);
            ctx.layout_dirty = true;
            ctx.needs_render = true;
        }
        Err(err) => {
            let msg = format!("Stop capture failed: {err}");
            eprintln!("[win_shell] {msg}");
            ctx.state.status_banner = Some(msg.clone());
            ctx.hud.status_notice = Some(msg);
            sync_floating_camera_preview(ctx);
            ctx.hud_needs_paint = true;
            if completed.launched_from_editor {
                unsafe {
                    let _ = ShowWindow(ctx.hud_hwnd, SW_HIDE);
                    let _ = ShowWindow(editor_hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(editor_hwnd);
                }
                ctx.needs_render = true;
            }
        }
    }
}

fn cancel_wgc_recording(hud_hwnd: HWND, ctx: &mut EditorWindowCtx) {
    if ctx.rec_countdown_pending.is_some() {
        cancel_countdown(ctx);
        return;
    }
    let Some(cap) = ctx.capture.take() else {
        return;
    };
    ctx.cam_shm = None;
    ctx.last_cam_frame_seq = 0;
    if let Some(cs) = cap.cursor_sampler {
        cs.cancel();
    }
    cap.process.cancel();
    ctx.hud.recording = false;
    ctx.hud.saving = false;
    ctx.hud.paused = false;
    ctx.hud.elapsed_sec = 0.0;
    ctx.hud.status_notice = None;
    ctx.hud.recompute_layout();
    update_tray_icon(ctx.editor_hwnd, ctx.tray_icon_idle, "OpenScreen");
    sync_floating_camera_preview(ctx);
    ctx.hud_needs_paint = true;
    // Return to Editor ONLY if recording was launched from Editor's Add-to-project flow;
    // otherwise stay cleanly on the Idle HUD bar (matching v2.5.0).
    if cap.launched_from_editor && cap.target_mode == RecTargetMode::AddToCurrentProject {
        unsafe {
            let _ = ShowWindow(hud_hwnd, SW_HIDE);
            let _ = ShowWindow(ctx.cam_preview_hwnd, SW_HIDE);
            let _ = ShowWindow(ctx.editor_hwnd, SW_SHOW);
            let _ = SetForegroundWindow(ctx.editor_hwnd);
        }
        sync_floating_camera_preview(ctx);
        ctx.needs_render = true;
    }
}

fn restart_wgc_recording(ctx: &mut EditorWindowCtx) {
    if ctx.hud.saving {
        return;
    }
    let Some(cap) = ctx.capture.take() else {
        return;
    };
    let target_mode = cap.target_mode;
    let launched_from_editor = cap.launched_from_editor;
    ctx.cam_shm = None;
    ctx.last_cam_frame_seq = 0;
    if let Some(cs) = cap.cursor_sampler {
        cs.cancel();
    }
    cap.process.cancel();
    ctx.hud.recording = false;
    ctx.hud.paused = false;
    ctx.hud.elapsed_sec = 0.0;
    start_wgc_recording(ctx.editor_hwnd, ctx, target_mode, launched_from_editor);
}

fn map_hud_uia_action(hud: &HudPilotState, automation_id: &str) -> Option<HudHitAction> {
    if let Some(item) = hud.popover_items.iter().find(|it| it.id == automation_id) {
        return Some(HudHitAction::PopoverItem(item.action.clone()));
    }
    match automation_id {
        "hud.drag" => Some(HudHitAction::DragBar),
        "hud.orientation" => Some(HudHitAction::ToggleLayout),
        "hud.source" => Some(HudHitAction::ToggleSourcePicker),
        "hud.sysAudio" => Some(HudHitAction::ToggleSysAudio),
        "hud.mic" => Some(HudHitAction::ToggleMic),
        "hud.camera" => Some(HudHitAction::ToggleCamera),
        "hud.cameraPreview" => Some(HudHitAction::ToggleCameraPreview),
        "hud.deviceSettings" => Some(HudHitAction::OpenDeviceSettings),
        "hud.cursor" => Some(HudHitAction::ToggleCursor),
        "hud.record" => Some(HudHitAction::ToggleRecord),
        "hud.pause" => Some(HudHitAction::PauseResume),
        "hud.restart" => Some(HudHitAction::RestartRecord),
        "hud.cancel" => Some(HudHitAction::CancelRecord),
        "hud.openStudio" => Some(if hud.recording {
            HudHitAction::PauseResume
        } else {
            HudHitAction::OpenStudio
        }),
        "hud.notes" => Some(HudHitAction::ToggleNotes),
        "hud.language" => Some(HudHitAction::ToggleLanguageMenu),
        "hud.hide" => Some(HudHitAction::HideHud),
        "hud.quit" => Some(HudHitAction::CloseHud),
        "hud.update" => Some(HudHitAction::UpdateAvailable),
        _ => None,
    }
}

fn execute_hud_action(hwnd: HWND, ctx: &mut EditorWindowCtx, act: HudHitAction) {
    if ctx.hud.is_action_locked(&act) {
        return;
    }
    match act {
        HudHitAction::DragBar => unsafe {
            let _ = ReleaseCapture();
            let _ = SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
        },
        HudHitAction::ToggleLayout => {
            ctx.hud.vertical_layout = !ctx.hud.vertical_layout;
            ctx.hud.recompute_layout();
            sync_hud_popover(ctx);
            ctx.hud_needs_paint = true;
        }
        HudHitAction::ToggleSourcePicker => {
            if matches!(ctx.hud.open_popover, HudPopoverKind::SourcePicker { .. }) {
                ctx.hud.open_popover = HudPopoverKind::None;
            } else {
                ctx.hud.popover_scroll_y = 0.0;
                ctx.hud.open_popover = HudPopoverKind::SourcePicker {
                    tab: HudSourceTab::Screens,
                    record_after_select: false,
                };
                spawn_async_source_refresh(ctx);
                spawn_async_thumbnail_refresh(ctx);
            }
            sync_hud_popover(ctx);
            ctx.hud_needs_paint = true;
        }
        HudHitAction::ToggleSysAudio => {
            ctx.hud.system_audio_enabled = !ctx.hud.system_audio_enabled;
            ctx.state.rec_system_audio = ctx.hud.system_audio_enabled;
            persist_editor_settings(&ctx.state);
            ctx.hud_needs_paint = true;
        }
        HudHitAction::ToggleMic => {
            ctx.hud.mic_enabled = !ctx.hud.mic_enabled;
            ctx.state.rec_mic = ctx.hud.mic_enabled;
            persist_editor_settings(&ctx.state);
            ctx.hud_needs_paint = true;
        }
        HudHitAction::ToggleCamera => {
            ctx.hud.camera_enabled = !ctx.hud.camera_enabled;
            ctx.state.rec_camera = ctx.hud.camera_enabled;
            persist_editor_settings(&ctx.state);
            if ctx.hud.camera_enabled && ctx.state.rec_cam_devices.is_empty() {
                spawn_async_device_refresh(ctx);
            }
            ctx.hud.recompute_layout();
            sync_hud_popover(ctx);
            sync_floating_camera_preview(ctx);
            sync_live_camera_stream(ctx);
            ctx.hud_needs_paint = true;
        }
        HudHitAction::ToggleCameraPreview => {
            ctx.hud.camera_preview_visible = !ctx.hud.camera_preview_visible;
            sync_floating_camera_preview(ctx);
            sync_live_camera_stream(ctx);
            ctx.hud_needs_paint = true;
        }
        HudHitAction::OpenDeviceSettings => {
            if matches!(ctx.hud.open_popover, HudPopoverKind::DeviceSettings) {
                ctx.hud.open_popover = HudPopoverKind::None;
            } else {
                spawn_async_device_refresh(ctx);
                ctx.hud.popover_scroll_y = 0.0;
                ctx.hud.open_popover = HudPopoverKind::DeviceSettings;
            }
            sync_hud_popover(ctx);
            sync_live_camera_stream(ctx);
            ctx.hud_needs_paint = true;
        }
        HudHitAction::ToggleCursor => {
            ctx.hud.editable_cursor = !ctx.hud.editable_cursor;
            ctx.state.rec_editable_cursor = ctx.hud.editable_cursor;
            persist_editor_settings(&ctx.state);
            ctx.hud_needs_paint = true;
        }
        HudHitAction::ToggleNotes => {
            toggle_notes_window(ctx.editor_hwnd, ctx);
            ctx.hud.notes_open = ctx.state.notes_window_open;
            ctx.hud_needs_paint = true;
        }
        HudHitAction::ToggleLanguageMenu => {
            if matches!(ctx.hud.open_popover, HudPopoverKind::LanguageMenu) {
                ctx.hud.open_popover = HudPopoverKind::None;
            } else {
                ctx.hud.popover_scroll_y = 0.0;
                ctx.hud.open_popover = HudPopoverKind::LanguageMenu;
            }
            sync_hud_popover(ctx);
            ctx.hud_needs_paint = true;
        }
        HudHitAction::HideHud => unsafe {
            ctx.hud.open_popover = HudPopoverKind::None;
            sync_hud_popover(ctx);
            ctx.hud.visible = false;
            let _ = ShowWindow(hwnd, SW_HIDE);
            sync_floating_camera_preview(ctx);
            sync_live_camera_stream(ctx);
        },
        HudHitAction::ToggleRecord => {
            if ctx.rec_countdown_pending.is_some() {
                cancel_countdown(ctx);
            } else if ctx.capture.is_some() {
                finish_wgc_recording(ctx.editor_hwnd, ctx);
            } else if !ctx.hud.source_chosen {
                // v2.5.0 parity: clicking Record with no source opens the Source Picker and
                // starts recording immediately once the user picks a screen or window!
                ctx.hud.popover_scroll_y = 0.0;
                ctx.hud.open_popover = HudPopoverKind::SourcePicker {
                    tab: HudSourceTab::Screens,
                    record_after_select: true,
                };
                spawn_async_source_refresh(ctx);
                spawn_async_thumbnail_refresh(ctx);
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
            } else {
                start_wgc_recording(ctx.editor_hwnd, ctx, RecTargetMode::NewProject, false);
            }
        }
        HudHitAction::PauseResume => {
            if let Some(cap) = &mut ctx.capture {
                let res = if cap.process.is_paused() {
                    cap.process.resume()
                } else {
                    cap.process.pause()
                };
                if let Err(err) = res {
                    eprintln!("[win_shell] capture pause/resume failed: {err:#}");
                } else {
                    ctx.hud.paused = cap.process.is_paused();
                    let tip = if ctx.hud.paused {
                        format!("Paused: {}", ctx.hud.source_label)
                    } else {
                        format!("Recording: {}", ctx.hud.source_label)
                    };
                    update_tray_icon(ctx.editor_hwnd, ctx.tray_icon_rec, &tip);
                    ctx.hud_needs_paint = true;
                }
            }
        }
        HudHitAction::RestartRecord => {
            restart_wgc_recording(ctx);
        }
        HudHitAction::CancelRecord => {
            cancel_wgc_recording(hwnd, ctx);
        }
        HudHitAction::UpdateAvailable => {
            let url = ctx
                .state
                .available_update_url
                .as_deref()
                .unwrap_or("https://github.com/getopenscreen/openscreen/releases/latest");
            let _ = open_url_in_browser(ctx.editor_hwnd, url);
        }
        HudHitAction::OpenStudio => unsafe {
            ctx.hud.open_popover = HudPopoverKind::None;
            sync_hud_popover(ctx);
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = ShowWindow(ctx.cam_preview_hwnd, SW_HIDE);
            let _ = ShowWindow(ctx.editor_hwnd, SW_SHOW);
            let _ = SetForegroundWindow(ctx.editor_hwnd);
            sync_floating_camera_preview(ctx);
            sync_live_camera_stream(ctx);
            ctx.layout_dirty = true;
            ctx.needs_render = true;
        },
        HudHitAction::CloseHud => unsafe {
            if !IsWindowVisible(ctx.editor_hwnd).as_bool() {
                if ctx.capture.is_some() || ctx.rec_countdown_pending.is_some() {
                    cancel_wgc_recording(hwnd, ctx);
                }
                persist_editor_window_bounds(ctx.editor_hwnd, &ctx.state.settings_dir);
                PostQuitMessage(0);
            } else {
                ctx.hud.open_popover = HudPopoverKind::None;
                sync_hud_popover(ctx);
                let _ = ShowWindow(hwnd, SW_HIDE);
                sync_floating_camera_preview(ctx);
                sync_live_camera_stream(ctx);
            }
        },
        HudHitAction::PopoverItem(pop_act) => match pop_act {
            HudPopoverAction::Close => {
                ctx.hud.open_popover = HudPopoverKind::None;
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
            }
            HudPopoverAction::SwitchSourceTab(tab) => {
                let rec_after = matches!(
                    ctx.hud.open_popover,
                    HudPopoverKind::SourcePicker { record_after_select: true, .. }
                );
                ctx.hud.popover_scroll_y = 0.0;
                ctx.hud.open_popover = HudPopoverKind::SourcePicker {
                    tab,
                    record_after_select: rec_after,
                };
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
            }
            HudPopoverAction::RefreshSources => {
                spawn_async_source_refresh(ctx);
                spawn_async_thumbnail_refresh(ctx);
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
            }
            HudPopoverAction::SelectSource(idx) => {
                let rec_after = matches!(
                    ctx.hud.open_popover,
                    HudPopoverKind::SourcePicker { record_after_select: true, .. }
                );
                if let Some(src) = ctx.state.rec_sources.get(idx) {
                    ctx.state.rec_source_idx = idx;
                    ctx.state.rec_source_chosen = true;
                    ctx.hud.source_chosen = true;
                    ctx.hud.source_label = format_hud_source_label(&src.label);
                    ctx.hud.recompute_layout();
                }
                ctx.hud.open_popover = HudPopoverKind::None;
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
                if rec_after {
                    start_wgc_recording(ctx.editor_hwnd, ctx, RecTargetMode::NewProject, false);
                }
            }
            HudPopoverAction::SelectMic(idx) => {
                if idx < ctx.state.rec_mic_devices.len() {
                    ctx.state.rec_mic_device_idx = idx;
                    ctx.state.rec_preferred_mic_id = ctx
                        .state
                        .rec_mic_device_ids
                        .get(idx)
                        .filter(|s| !s.is_empty())
                        .cloned();
                    persist_editor_settings(&ctx.state);
                    sync_hud_popover(ctx);
                    ctx.hud_needs_paint = true;
                }
            }
            HudPopoverAction::SelectCamera(idx) => {
                if idx < ctx.state.rec_cam_devices.len() {
                    ctx.state.rec_cam_device_idx = idx;
                    ctx.state.rec_preferred_cam_id = ctx
                        .state
                        .rec_cam_device_ids
                        .get(idx)
                        .filter(|s| !s.is_empty())
                        .cloned();
                    ctx.state.rec_camera_preview_png = None;
                    persist_editor_settings(&ctx.state);
                    sync_live_camera_stream(ctx);
                    sync_hud_popover(ctx);
                    ctx.hud_needs_paint = true;
                }
            }
            HudPopoverAction::SelectCameraQuality(q) => {
                let clean = crate::settings_store::sanitize_camera_quality(&q);
                ctx.hud.camera_quality = clean.clone();
                ctx.state.rec_camera_quality = clean;
                persist_editor_settings(&ctx.state);
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
            }
            HudPopoverAction::ToggleCountdown => {
                ctx.state
                    .apply_panel_action(InspectorControlAction::RecToggleCountdown);
                ctx.hud.countdown_sec = ctx.state.rec_countdown_sec;
                if let Err(err) = save_persisted_settings(
                    &ctx.state.settings_dir,
                    &ctx.state.to_persisted_settings(),
                ) {
                    eprintln!("[win_shell] save_persisted_settings failed: {err:#}");
                }
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
                ctx.needs_render = true;
            }
            HudPopoverAction::SelectLocale(code) => {
                ctx.state.set_locale(&code);
                ctx.hud.active_locale = code.clone();
                ctx.hud.locale_label = code
                    .split('-')
                    .next()
                    .unwrap_or("en")
                    .to_ascii_uppercase();
                ctx.hud.open_popover = HudPopoverKind::None;
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
                ctx.needs_render = true;
            }
        },
    }
}

unsafe extern "system" fn hud_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut EditorWindowCtx;
    if !ptr.is_null() {
        let ctx = unsafe { &mut *ptr };
        if msg != 0 && msg == ctx.restore_instance_msg && wparam.0 == ctx.settings_dir_hash {
            unsafe {
                if IsWindowVisible(hwnd).as_bool() {
                    let _ = ShowWindow(
                        hwnd,
                        if IsIconic(hwnd).as_bool() {
                            SW_RESTORE
                        } else {
                            SW_SHOW
                        },
                    );
                    let _ = SetForegroundWindow(hwnd);
                } else {
                    ctx.hud.visible = true;
                    ctx.hud.recompute_layout();
                    let _ = ShowWindow(ctx.hud_hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(ctx.hud_hwnd);
                    ctx.hud_needs_paint = true;
                }
            }
            return LRESULT(0);
        }
        match msg {
            WM_NCHITTEST => {
                let mut pt = POINT {
                    x: (lparam.0 & 0xffff) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xffff) as i16 as i32,
                };
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut pt);
                }
                let scale = window_dpi(hwnd) / 96.0;
                let lx = pt.x as f32 / scale;
                let ly = pt.y as f32 / scale;
                if ctx.hud.hit_test_interactive_local(lx, ly) {
                    return LRESULT(HTCLIENT as isize);
                }
                return LRESULT(HTTRANSPARENT as isize);
            }
            WM_GETOBJECT => {
                let hud_scale = window_dpi(hwnd) / 96.0;
                if let Some(res) = ctx.hud_uia.handle_wm_getobject_root(
                    wparam,
                    lparam,
                    &build_hud_uia_tree(&ctx.hud),
                    client_screen_origin(hwnd),
                    hud_scale,
                ) {
                    return res;
                }
            }
            WM_SETCURSOR if (lparam.0 & 0xffff) as u32 == HTCLIENT => {
                let mut pt = POINT::default();
                let kind = if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                    unsafe {
                        let _ = ScreenToClient(hwnd, &mut pt);
                    }
                    let scale = window_dpi(hwnd) / 96.0;
                    resolve_hud_cursor(&ctx.hud, pt.x as f32 / scale, pt.y as f32 / scale)
                } else {
                    NativeCursorKind::Arrow
                };
                apply_native_cursor(kind);
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                let (lx, ly) = logical_coords(hwnd, lparam);
                apply_native_cursor(resolve_hud_cursor(&ctx.hud, lx, ly));
                let (next_hov, next_rect) = match ctx
                    .hud
                    .hit_screen(ctx.hud.bounds.x + lx, ctx.hud.bounds.y + ly)
                {
                    Some((a, r)) => (Some(a), Some(r)),
                    None => (None, None),
                };
                if next_hov != ctx.hud.hover_action {
                    ctx.hud.hover_action = next_hov;
                    ctx.hud.hover_rect = next_rect;
                    ctx.hud_needs_paint = true;
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL if ctx.hud.open_popover != HudPopoverKind::None => {
                let delta = ((wparam.0 >> 16) as i16) as f32;
                ctx.hud.popover_scroll_y = (ctx.hud.popover_scroll_y - delta * 0.35).max(0.0);
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
                return LRESULT(0);
            }
            WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
                if ctx.rec_countdown_pending.is_some() {
                    cancel_countdown(ctx);
                    return LRESULT(0);
                }
                if ctx.hud.open_popover != HudPopoverKind::None {
                    ctx.hud.open_popover = HudPopoverKind::None;
                    sync_hud_popover(ctx);
                    ctx.hud_needs_paint = true;
                    return LRESULT(0);
                }
            }
            WM_KILLFOCUS if ctx.hud.open_popover != HudPopoverKind::None => {
                ctx.hud.open_popover = HudPopoverKind::None;
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
            }
            WM_PAINT => {
                paint_hud_window(
                    hwnd,
                    &ctx.gpu,
                    &ctx.hud_presenter,
                    &ctx.hud,
                    ctx.state.rec_camera_preview_png.as_deref(),
                );
                let hud_scale = window_dpi(hwnd) / 96.0;
                ctx.hud_uia.sync_root(
                    &build_hud_uia_tree(&ctx.hud),
                    client_screen_origin(hwnd),
                    hud_scale,
                );
                unsafe {
                    let _ = DefWindowProcW(hwnd, msg, wparam, lparam);
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let (lx, ly) = logical_coords(hwnd, lparam);
                if let Some(act) = ctx.hud.hit_local(lx, ly) {
                    execute_hud_action(hwnd, ctx, act);
                    return LRESULT(0);
                } else if ctx.hud.open_popover != HudPopoverKind::None {
                    ctx.hud.open_popover = HudPopoverKind::None;
                    sync_hud_popover(ctx);
                    ctx.hud_needs_paint = true;
                    return LRESULT(0);
                }
            }
            WM_MOVE => {
                let hud_scale = window_dpi(hwnd) / 96.0;
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
                    let dx = (rc.left as f32 / hud_scale) - ctx.hud.bounds.x;
                    let dy = (rc.top as f32 / hud_scale) - ctx.hud.bounds.y;
                    ctx.hud.translate_by(dx, dy);
                }
                if ctx.cam_preview.visible && ctx.cam_preview.custom_pos.is_none() {
                    reposition_floating_camera_preview(ctx, false);
                }
                ctx.hud_uia.sync_root(
                    &build_hud_uia_tree(&ctx.hud),
                    client_screen_origin(hwnd),
                    hud_scale,
                );
                return LRESULT(0);
            }
            _ => {}
        }
    }
    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    let _ = PCWSTR::null();
    let _ = std::ptr::null::<c_void>();
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn execute_cam_preview_button(ctx: &mut EditorWindowCtx, btn: CameraPreviewButton) {
    match btn {
        CameraPreviewButton::Hide => {
            ctx.hud.camera_preview_visible = false;
            sync_floating_camera_preview(ctx);
            sync_live_camera_stream(ctx);
            ctx.hud_needs_paint = true;
        }
        CameraPreviewButton::Smaller => {
            if ctx.cam_preview.step_smaller() {
                reposition_floating_camera_preview(ctx, true);
            }
        }
        CameraPreviewButton::Larger => {
            if ctx.cam_preview.step_larger() {
                reposition_floating_camera_preview(ctx, true);
            }
        }
    }
}

unsafe extern "system" fn cam_preview_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut EditorWindowCtx;
    if !ptr.is_null() {
        let ctx = unsafe { &mut *ptr };
        if msg != 0 && msg == ctx.restore_instance_msg && wparam.0 == ctx.settings_dir_hash {
            unsafe {
                if IsWindowVisible(hwnd).as_bool() {
                    let _ = ShowWindow(
                        hwnd,
                        if IsIconic(hwnd).as_bool() {
                            SW_RESTORE
                        } else {
                            SW_SHOW
                        },
                    );
                    let _ = SetForegroundWindow(hwnd);
                } else {
                    ctx.hud.visible = true;
                    ctx.hud.recompute_layout();
                    let _ = ShowWindow(ctx.hud_hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(ctx.hud_hwnd);
                    ctx.hud_needs_paint = true;
                }
            }
            return LRESULT(0);
        }
        match msg {
            WM_MOUSEACTIVATE => {
                return LRESULT(MA_NOACTIVATE as isize);
            }
            WM_NCHITTEST => {
                let mut pt = POINT {
                    x: (lparam.0 & 0xffff) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xffff) as i16 as i32,
                };
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut pt);
                }
                let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                let lx = pt.x as f32 / scale;
                let ly = pt.y as f32 / scale;
                let fr = ctx.cam_preview.frame_rect_local();
                if !fr.contains(lx, ly) {
                    return LRESULT(HTTRANSPARENT as isize);
                }
                // Hovering over the floating camera preview reveals `X` / `-` / `+` buttons!
                if !ctx.cam_preview.hovered {
                    ctx.cam_preview.hovered = true;
                    ctx.cam_preview_needs_paint = true;
                }
                let hit_btn = ctx.cam_preview.hit_test_button(lx, ly);
                if hit_btn != ctx.cam_preview.hover_btn {
                    ctx.cam_preview.hover_btn = hit_btn;
                    ctx.cam_preview_needs_paint = true;
                }
                if hit_btn.is_some() {
                    return LRESULT(HTCLIENT as isize);
                }
                // Everywhere else inside the frame drags natively via Win32 `HTCAPTION`!
                return LRESULT(HTCAPTION as isize);
            }
            WM_GETOBJECT => {
                let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                if let Some(res) = ctx.cam_preview_uia.handle_wm_getobject_root(
                    wparam,
                    lparam,
                    &ctx.cam_preview.build_uia_tree(),
                    client_screen_origin(hwnd),
                    scale,
                ) {
                    return res;
                }
            }
            WM_SETCURSOR => {
                let ht = (lparam.0 & 0xffff) as u32;
                let cur = if ht == HTCLIENT {
                    NativeCursorKind::Hand
                } else {
                    NativeCursorKind::GrabMove
                };
                apply_native_cursor(cur);
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                if !ctx.cam_preview_tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    ctx.cam_preview_tracking_mouse = true;
                }
                let (lx, ly) = logical_coords(hwnd, lparam);
                let next_btn = ctx.cam_preview.hit_test_button(lx, ly);
                if !ctx.cam_preview.hovered || next_btn != ctx.cam_preview.hover_btn {
                    ctx.cam_preview.hovered = true;
                    ctx.cam_preview.hover_btn = next_btn;
                    ctx.cam_preview_needs_paint = true;
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                ctx.cam_preview_tracking_mouse = false;
                let mut pt = POINT::default();
                let still_inside = if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                    let mut rc = RECT::default();
                    unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok()
                        && pt.x >= rc.left
                        && pt.x < rc.right
                        && pt.y >= rc.top
                        && pt.y < rc.bottom
                } else {
                    false
                };
                if !still_inside && (ctx.cam_preview.hovered || ctx.cam_preview.hover_btn.is_some())
                {
                    ctx.cam_preview.hovered = false;
                    ctx.cam_preview.hover_btn = None;
                    ctx.cam_preview_needs_paint = true;
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let (lx, ly) = logical_coords(hwnd, lparam);
                if let Some(btn) = ctx.cam_preview.hit_test_button(lx, ly) {
                    execute_cam_preview_button(ctx, btn);
                    return LRESULT(0);
                }
            }
            WM_EXITSIZEMOVE => {
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
                    ctx.cam_preview.custom_pos = Some((rc.left, rc.top));
                    let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                    let _ = ctx.cam_preview_uia.sync_root(
                        &ctx.cam_preview.build_uia_tree(),
                        client_screen_origin(hwnd),
                        scale,
                    );
                }
                return LRESULT(0);
            }
            WM_PAINT => {
                let dpi = window_dpi(hwnd);
                let _ = ctx.gpu.render_floating_camera_to_presenter(
                    &ctx.cam_preview_presenter,
                    &ctx.cam_preview,
                    dpi,
                );
                ctx.cam_preview_needs_paint = false;
                unsafe {
                    let _ = DefWindowProcW(hwnd, msg, wparam, lparam);
                }
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn countdown_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn read_imm_wide_string(himc: windows::Win32::UI::Input::Ime::HIMC, flag_val: u32) -> String {
    let flag = windows::Win32::UI::Input::Ime::IME_COMPOSITION_STRING(flag_val);
    let byte_len = unsafe { ImmGetCompositionStringW(himc, flag, None, 0) };
    if byte_len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (byte_len as usize) / 2];
    unsafe {
        ImmGetCompositionStringW(
            himc,
            flag,
            Some(buf.as_mut_ptr() as *mut c_void),
            byte_len as u32,
        );
    }
    String::from_utf16_lossy(&buf)
}

fn sync_audio_settings_to_mixer(
    state: &EditorPilotState,
    audio: &Arc<Mutex<SharedAudioMixerState>>,
) {
    if let Ok(mut g) = audio.lock() {
        g.doc = state.doc.clone();
        g.clock.mute_recording = state.mute_recording;
        g.output_gain_linear = state.output_gain_linear();
        g.voice_enhance_enabled = state.voice_enhance_enabled;
        g.sync_click_sound(
            state.cursor_visible && state.cursor_click_sound,
            state.cursor_click_volume_db,
        );
    }
}

fn spawn_decode_audio_for_doc_opts(
    doc: &AxcutDocument,
    audio: &Arc<Mutex<SharedAudioMixerState>>,
    reset_clock: bool,
) {
    crate::audio_wasapi::spawn_decode_audio_for_doc(doc, audio, reset_clock);
}

fn spawn_decode_audio_for_doc(doc: &AxcutDocument, audio: &Arc<Mutex<SharedAudioMixerState>>) {
    spawn_decode_audio_for_doc_opts(doc, audio, true);
}

fn open_project_from_dialog(ctx: &mut EditorWindowCtx) {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("OpenScreen Project", &["openscreen", "json"])
        .pick_file()
    else {
        return;
    };
    open_project_file_path(ctx, path);
}

fn open_project_file_path(ctx: &mut EditorWindowCtx, path: PathBuf) {
    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(err) => {
            ctx.state.status_banner = Some(format!("Open project failed: {err}"));
            return;
        }
    };
    let fallback_title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Opened Project");
    match load_document_any_version(&raw, fallback_title) {
        Ok(doc) => {
            let mut fresh = EditorPilotState::with_bundle(
                doc.clone(),
                ctx.state.theme,
                ctx.state.locale_bundle.clone(),
            );
            fresh.hydrate_settings(ctx.state.settings_dir.clone(), open_native_vault().as_ref());
            // Preserve live enumerated capture devices & recording toggles across project opens (A1-2).
            fresh.rec_sources = ctx.state.rec_sources.clone();
            fresh.rec_source_idx = ctx.state.rec_source_idx;
            fresh.rec_source_chosen = ctx.state.rec_source_chosen;
            fresh.rec_mic_devices = ctx.state.rec_mic_devices.clone();
            fresh.rec_mic_device_ids = ctx.state.rec_mic_device_ids.clone();
            fresh.rec_mic_device_idx = ctx.state.rec_mic_device_idx;
            fresh.rec_preferred_mic_id = ctx.state.rec_preferred_mic_id.clone();
            fresh.rec_cam_devices = ctx.state.rec_cam_devices.clone();
            fresh.rec_cam_device_ids = ctx.state.rec_cam_device_ids.clone();
            fresh.rec_cam_device_clsids = ctx.state.rec_cam_device_clsids.clone();
            fresh.rec_cam_device_idx = ctx.state.rec_cam_device_idx;
            fresh.rec_preferred_cam_id = ctx.state.rec_preferred_cam_id.clone();
            fresh.rec_mic = ctx.state.rec_mic;
            fresh.rec_system_audio = ctx.state.rec_system_audio;
            fresh.rec_camera = ctx.state.rec_camera;
            fresh.rec_countdown_sec = ctx.state.rec_countdown_sec;
            fresh.rec_auto_zoom = ctx.state.rec_auto_zoom;
            fresh.rec_hide_icons = ctx.state.rec_hide_icons;
            fresh.rec_editable_cursor = ctx.state.rec_editable_cursor;
            fresh.rec_camera_quality = ctx.state.rec_camera_quality.clone();
            fresh.recent_project_paths = ctx.state.recent_project_paths.clone();
            fresh.available_update_url = ctx.state.available_update_url.clone();
            fresh.available_update_version = ctx.state.available_update_version.clone();
            fresh.gpu_backend_label = ctx.state.gpu_backend_label.clone();
            fresh.onnx_ready = ctx.state.onnx_ready;
            record_recent_project(&mut fresh, &path);
            fresh.project_path = Some(path);
            fresh.scene_dirty = true;
            fresh.status_banner = Some(format!("Opened: {}", fresh.doc.project.title));
            ctx.state = fresh;
            ctx.gpu.reset_compositor_session();
            spawn_decode_audio_for_doc(&doc, &ctx.audio);
            sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
            enqueue_auto_transcribe_for_doc(ctx);
        }
        Err(err) => {
            ctx.state.status_banner = Some(format!("Invalid project file: {err:#}"));
        }
    }
}

fn import_media_file_path(ctx: &mut EditorWindowCtx, path: PathBuf) {
    let label = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("clip.mp4")
        .to_string();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_audio_only = matches!(ext.as_str(), "wav" | "mp3" | "m4a" | "flac" | "ogg" | "aac");
    let is_image = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp");
    let probed = if is_image {
        None
    } else {
        crate::capture::probe_media_metadata(&path)
    };
    let dur = probed
        .as_ref()
        .and_then(|p| p.duration_sec)
        .filter(|d| d.is_finite() && *d > 0.05)
        .unwrap_or(5.0);
    let video = if is_audio_only || is_image {
        None
    } else {
        probed
            .as_ref()
            .filter(|p| p.width > 0 && p.height > 0)
            .map(|p| openscreen_core::document::AxcutAssetVideo {
                codec: p.codec.clone(),
                width: p.width,
                height: p.height,
                fps: p.fps,
            })
    };
    let audio = if is_image {
        None
    } else if is_audio_only || probed.as_ref().is_some_and(|p| p.has_audio) {
        Some(openscreen_core::document::AxcutAssetAudio {
            codec: if ext == "wav" { "pcm" } else { "aac" }.into(),
            sample_rate: 48_000,
            channels: 2,
        })
    } else {
        None
    };

    let asset_id = next_unique_id("asset");
    let prev = ctx.state.doc.clone();
    ctx.state.doc.assets.push(AxcutAsset {
        id: asset_id.clone(),
        kind: if is_audio_only {
            AssetKind::Audio
        } else {
            AssetKind::Video
        },
        label: label.clone(),
        original_path: path.to_string_lossy().into_owned(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(dur),
        size_bytes: std::fs::metadata(&path).ok().map(|m| m.len()),
        video,
        audio,
        transcription_failure: None,
        camera_track: None,
    });
    if is_audio_only {
        let track_id = next_unique_id("aud_track");
        let start_ms = (ctx.state.timeline_sec.max(0.0)) * 1000.0;
        let clip_id = ctx.state.active_clip_for_edit().map(|c| c.id.clone());
        ctx.state
            .doc
            .audio_tracks
            .push(openscreen_core::document::AxcutAudioTrack {
                id: track_id.clone(),
                track_id: Some(track_id.clone()),
                start_ms,
                end_ms: start_ms + dur * 1000.0,
                clip_id,
                source_start_sec: Some(0.0),
                source_end_sec: Some(dur),
                asset_id: asset_id.clone(),
                kind: openscreen_core::document::AudioTrackKind::Music,
                duration_sec: dur,
                offset_ms: 0,
                gain_db: -18.0,
                loop_enabled: false,
                fade_in_ms: 1000,
                fade_out_ms: 1000,
                end_overflow_ms: None,
                muted: false,
                label: label.clone(),
                origin: RegionOrigin::User,
            });
        ctx.state.selected_id = Some(track_id);
        ctx.state.inspector_open = true;
    } else {
        let clip_id = next_unique_id("clip");
        let start_sec = raw_timeline_duration_sec(&ctx.state.doc);
        ctx.state.doc.timeline.clips.push(AxcutClip {
            id: clip_id.clone(),
            asset_id: asset_id.clone(),
            source_start_sec: 0.0,
            source_end_sec: Some(dur),
            timeline_start_sec: start_sec,
            timeline_end_sec: start_sec + dur,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: label.clone(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
        });
        ctx.state.selected_id = Some(clip_id);
    }
    ctx.state.history.push_snapshot(format!("Import {label}"), prev);
    ctx.state.dialog = ActiveDialog::None;
    ctx.state.mode = EditorWorkspaceMode::Edit;
    ctx.state.dirty = true;
    ctx.state.scene_dirty = true;
    ctx.state.status_banner = Some(format!("Imported {label}"));
    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
    spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
    if !is_audio_only && !is_image {
        enqueue_auto_transcribe_asset(ctx, asset_id);
    }
    ctx.layout_dirty = true;
    ctx.needs_render = true;
}

fn import_audio_track_dialog(ctx: &mut EditorWindowCtx) {
    if let Some(path) = rfd::FileDialog::new()
        .add_filter("Audio Files", &["mp3", "wav", "m4a", "aac", "ogg", "flac"])
        .pick_file()
    {
        ctx.state.voiceover_bar_open = false;
        import_media_file_path(ctx, path);
    }
}

fn open_or_stop_voiceover_bar(ctx: &mut EditorWindowCtx) {
    if ctx.state.voiceover_recording {
        stop_and_commit_voiceover_take(ctx);
    } else {
        ctx.state.voiceover_bar_open = !ctx.state.voiceover_bar_open;
        ctx.state.voiceover_paused = false;
        ctx.state.voiceover_elapsed_sec = 0.0;
        ctx.layout_dirty = true;
        ctx.needs_render = true;
    }
}

fn start_voiceover_take(ctx: &mut EditorWindowCtx) {
    if ctx.state.voiceover_recording {
        return;
    }
    if let Err(msg) = preflight_recording_dir(&ctx.state.effective_recordings_dir()) {
        ctx.state.status_banner = Some(msg);
        return;
    }
    // Release preview VU meter first so WASAPI capture opens cleanly without contention.
    let _ = ctx
        .mic_ctrl
        .wait_until_released(std::time::Duration::from_millis(250));
    let selected_mic_ep = ctx
        .state
        .rec_mic_device_ids
        .get(ctx.state.rec_mic_device_idx)
        .map(String::as_str);
    match crate::audio_wasapi::wasapi::VoiceoverRecorder::start(selected_mic_ep) {
        Ok(rec) => {
            ctx.voiceover_rec = Some(rec);
            ctx.state.voiceover_bar_open = true;
            ctx.state.voiceover_recording = true;
            ctx.state.voiceover_paused = false;
            ctx.state.voiceover_elapsed_sec = 0.0;
            ctx.state.voiceover_start_timeline_sec = ctx.state.timeline_sec.max(0.0);
            // Mute primary recording audio during live take so it never bleeds into the mic (`AUD-3`).
            if ctx.state.voiceover_mute_recording_during_take {
                ctx.voiceover_prev_mute_recording = Some(ctx.state.mute_recording);
                ctx.state.mute_recording = true;
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
            }
            // Start synced timeline playback so the speaker watches the video while narrating!
            if !ctx.state.playing && !ctx.state.doc.timeline.clips.is_empty() {
                toggle_play_pause(ctx);
            }
            ctx.state.status_banner = Some("Recording mic voiceover (Esc to cancel)…".into());
            ctx.layout_dirty = true;
            ctx.needs_render = true;
        }
        Err(err) => {
            ctx.state.status_banner = Some(format!("Mic capture failed: {err:#}"));
        }
    }
}

fn toggle_voiceover_pause(ctx: &mut EditorWindowCtx) {
    if !ctx.state.voiceover_recording {
        return;
    }
    let next_paused = !ctx.state.voiceover_paused;
    ctx.state.voiceover_paused = next_paused;
    if let Some(ref rec) = ctx.voiceover_rec {
        rec.set_paused(next_paused);
    }
    if (next_paused && ctx.state.playing)
        || (!next_paused && !ctx.state.playing && !ctx.state.doc.timeline.clips.is_empty())
    {
        toggle_play_pause(ctx);
    }
    ctx.layout_dirty = true;
    ctx.needs_render = true;
}

fn restore_voiceover_playback_and_mute(ctx: &mut EditorWindowCtx) {
    if ctx.state.playing {
        toggle_play_pause(ctx);
    }
    if let Some(prev_mute) = ctx.voiceover_prev_mute_recording.take() {
        ctx.state.mute_recording = prev_mute;
        sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
    }
    ctx.state.voiceover_recording = false;
    ctx.state.voiceover_paused = false;
    ctx.state.voiceover_elapsed_sec = 0.0;
    ctx.state.rec_mic_level = 0.0;
}

fn cancel_voiceover_take(ctx: &mut EditorWindowCtx) {
    if let Some(rec) = ctx.voiceover_rec.take() {
        rec.cancel();
    }
    restore_voiceover_playback_and_mute(ctx);
    ctx.state.voiceover_bar_open = false;
    ctx.state.status_banner = Some("Voiceover take cancelled".into());
    ctx.layout_dirty = true;
    ctx.needs_render = true;
}

fn start_avatar_guided_capture(ctx: &mut EditorWindowCtx) {
    if ctx.state.avatar_capture_recording {
        return;
    }
    ctx.state.dialog_scroll_y = 0.0;
    ctx.layout_dirty = true;
    ctx.needs_render = true;
    ctx.uia_deferred = true;
    let is_fr = ctx.state.locale.starts_with("fr");
    let Some(selected_mic_ep) = ctx
        .state
        .rec_mic_device_ids
        .get(ctx.state.rec_mic_device_idx)
    else {
        ctx.state.avatar_capture_error = true;
        ctx.state.avatar_status_msg = if is_fr {
            "Aucun micro détecté. Branchez un micro et sélectionnez-le."
        } else {
            "No microphone detected. Connect one and select the input."
        }
        .into();
        return;
    };
    if ctx.state.rec_cam_device_idx >= ctx.state.rec_cam_devices.len() {
        ctx.state.avatar_capture_error = true;
        ctx.state.avatar_status_msg = if is_fr {
            "Aucune caméra détectée. Branchez une caméra et sélectionnez-la."
        } else {
            "No camera detected. Connect a camera and select it."
        }
        .into();
        return;
    }
    // Release preview VU meter first so WASAPI capture opens cleanly without contention.
    let _ = ctx
        .mic_ctrl
        .wait_until_released(std::time::Duration::from_millis(250));
    match crate::audio_wasapi::wasapi::VoiceoverRecorder::start_avatar(selected_mic_ep) {
        Ok(rec) => {
            ctx.avatar_rec = Some(rec);
            ctx.state.avatar_capture_error = false;
            ctx.avatar_rec_started = Some(Instant::now());
            ctx.avatar_best_frame = None;
            ctx.state.avatar_capture_recording = true;
            ctx.state.avatar_capture_elapsed_sec = 0.0;
            ctx.state.avatar_status_msg = if is_fr {
                "Enregistrement en cours (15 s). Lisez le texte à voix haute…"
            } else {
                "Recording avatar (15s) — read the prompt aloud…"
            }
            .into();
        }
        Err(err) => {
            ctx.state.avatar_capture_error = true;
            ctx.state.avatar_status_msg = if is_fr {
                format!("Impossible de démarrer le micro. Essayez une autre entrée. ({err:#})")
            } else {
                format!("Microphone capture failed. Try another input. ({err:#})")
            };
        }
    }
}

fn cancel_avatar_guided_capture(ctx: &mut EditorWindowCtx) {
    if let Some(rec) = ctx.avatar_rec.take() {
        rec.cancel();
    }
    ctx.avatar_rec_started = None;
    ctx.avatar_best_frame = None;
    ctx.state.avatar_capture_recording = false;
    ctx.state.avatar_capture_elapsed_sec = 0.0;
    ctx.state.avatar_status_msg = "Avatar capture cancelled".into();
    ctx.state.avatar_capture_error = false;
    ctx.layout_dirty = true;
    ctx.needs_render = true;
    ctx.uia_deferred = true;
}

fn finish_avatar_guided_capture(ctx: &mut EditorWindowCtx) {
    let Some(rec) = ctx.avatar_rec.take() else {
        ctx.state.avatar_capture_recording = false;
        ctx.avatar_rec_started = None;
        return;
    };
    ctx.avatar_rec_started = None;
    ctx.state.avatar_capture_recording = false;
    ctx.state.avatar_capture_elapsed_sec = 0.0;

    let tmp_wav = crate::avatar_store::avatar_dir(&ctx.state.settings_dir).join("capture_tmp.wav");
    let _ = std::fs::create_dir_all(crate::avatar_store::avatar_dir(&ctx.state.settings_dir));
    ctx.state.avatar_capture_error = true;
    ctx.state.dialog_scroll_y = 0.0;
    if let Err(err) = save_guided_avatar(ctx, rec, &tmp_wav) {
        ctx.state.avatar_status_msg = format!("{err:#}");
    } else {
        ctx.state.avatar_capture_error = false;
    }
    let _ = std::fs::remove_file(&tmp_wav);
    ctx.avatar_best_frame = None;
    ctx.layout_dirty = true;
    ctx.needs_render = true;
    ctx.uia_deferred = true;
}

fn save_guided_avatar(
    ctx: &mut EditorWindowCtx,
    rec: crate::audio_wasapi::wasapi::VoiceoverRecorder,
    tmp_wav: &std::path::Path,
) -> anyhow::Result<()> {
    let dur = rec.stop_to_wav_localized(tmp_wav, &ctx.state.locale)?;
    if dur < 1.0 {
        if ctx.state.locale.starts_with("fr") {
            anyhow::bail!("Prise trop courte. Parlez pendant au moins une seconde.");
        }
        anyhow::bail!("Recording too short ({dur:.1}s). Speak for at least one second.");
    }
    let frame = ctx
        .avatar_best_frame
        .take()
        .or_else(|| ctx.cam_ctrl.latest_frame())
        .ok_or_else(|| {
            if ctx.state.locale.starts_with("fr") {
                anyhow::anyhow!(
                    "Aucune image reçue. Vérifiez les autorisations ou changez de caméra."
                )
            } else {
                anyhow::anyhow!(
                    "No camera frame received. Check camera access or choose another camera."
                )
            }
        })?;
    let png = crate::avatar_store::encode_bgra_to_png(frame.width, frame.height, &frame.bgra)?;
    let script = crate::avatar_store::avatar_capture_script_for_locale(&ctx.state.locale);
    let profile = crate::avatar_store::save_avatar_capture_bundle(
        &ctx.state.settings_dir,
        Some(&png),
        tmp_wav,
        script,
        None,
    )?;
    if let Some(path) = profile.portrait_path.as_deref() {
        ctx.gpu.invalidate_file_bitmap(path);
    }
    ctx.state.avatar_profile = profile;
    ctx.state.avatar_status_msg = if ctx.state.locale.starts_with("fr") {
        format!("Avatar enregistré avec portrait et échantillon vocal de {dur:.1} s.")
    } else {
        format!("My Avatar saved — portrait + {dur:.1}s voice ready")
    };
    Ok(())
}

fn spawn_layout_avatar_job(ctx: &mut EditorWindowCtx, from_clip_audio: bool) {
    if ctx.state.layout_avatar_busy {
        return;
    }
    ctx.state.avatar_profile = crate::avatar_store::load_avatar_profile(&ctx.state.settings_dir);
    if !ctx.state.avatar_profile.has_portrait() {
        ctx.state.layout_avatar_error =
            "My Avatar is not set yet — click ⚙ to record or import your portrait.".into();
        return;
    }
    let api_key = match resolve_tts_api_key(open_native_vault().as_ref(), "fal") {
        Ok((Some(sec), _)) => sec.expose().to_owned(),
        _ => {
            ctx.state.layout_avatar_error =
                "Missing fal.ai API key — add your key in AI Settings -> Voice & Lip-Sync.".into();
            return;
        }
    };

    // Resolve the clip under playhead (or selected / first non-synth clip) for overlay or clip audio.
    let active_clip = ctx
        .state
        .selected_id
        .as_deref()
        .and_then(|sid| ctx.state.doc.timeline.clips.iter().find(|c| c.id == sid))
        .or_else(|| {
            let t = ctx.state.timeline_sec;
            ctx.state
                .doc
                .timeline
                .clips
                .iter()
                .find(|c| !c.is_synth_speech() && t >= c.timeline_start_sec && t <= c.timeline_end_sec)
        })
        .or_else(|| ctx.state.doc.timeline.clips.iter().find(|c| !c.is_synth_speech()))
        .cloned();

    let config_dir = ctx.state.settings_dir.clone();
    let voice_model = ctx.state.fal_voice_model.clone();
    let lang = ctx.state.locale.clone();
    let ai_job = Arc::clone(&ctx.ai_job);
    let cancel = Arc::clone(&ctx.tts_cancel);
    cancel.store(false, Ordering::Relaxed);

    if from_clip_audio {
        let Some(clip) = active_clip else {
            ctx.state.layout_avatar_error =
                "Add or record a clip first to animate your avatar from its audio.".into();
            return;
        };
        let Some(asset) = ctx
            .state
            .doc
            .assets
            .iter()
            .find(|a| a.id == clip.asset_id)
            .cloned()
        else {
            ctx.state.layout_avatar_error = "Active clip source media not found.".into();
            return;
        };
        let src_path = PathBuf::from(&asset.original_path);
        let src_start = clip.source_start_sec;
        let src_dur = (clip.resolved_source_end_sec() - src_start).max(0.5);
        let target_cid = clip.id.clone();

        ctx.state.layout_avatar_busy = true;
        ctx.state.layout_avatar_from_script = false;
        ctx.state.layout_avatar_step = 1;
        ctx.state.layout_avatar_total_steps = 4;
        ctx.state.layout_avatar_started = Some(Instant::now());
        ctx.state.layout_avatar_error.clear();
        ctx.state.layout_avatar_progress = "Extracting clip audio…".into();

        std::thread::spawn(move || {
            let mut on_prog = |msg: &str| {
                if let Ok(mut j) = ai_job.lock() {
                    j.layout_avatar_progress = Some(msg.to_owned());
                }
            };
            let res = crate::avatar_store::generate_avatar_from_clip_audio(
                &config_dir,
                &api_key,
                &src_path,
                src_start,
                src_dur,
                None,
                None,
                None,
                &cancel,
                &mut on_prog,
            )
            .map(|outcome| LayoutAvatarJobResult {
                outcome,
                placement: crate::transcript_ops::AvatarClipPlacement::CameraOverlay,
                target_clip_id: Some(target_cid),
                attach_audio: false,
                script: String::new(),
                language: lang,
                timeline_cues: None,
                timeline_total_dur: 0.0,
            })
            .map_err(|e| format!("{e:#}"));
            if let Ok(mut j) = ai_job.lock() {
                j.pending_layout_avatar = Some(res);
            }
        });
    } else {
        let script = ctx.state.layout_avatar_script.trim().to_owned();
        if script.is_empty() {
            ctx.state.layout_avatar_error = "Enter a script for your avatar first.".into();
            return;
        }
        let Some(clip) = active_clip else {
            ctx.state.layout_avatar_error =
                "Add or record a clip first to attach an AI Avatar camera track.".into();
            return;
        };
        let placement = crate::transcript_ops::AvatarClipPlacement::CameraOverlay;
        let target_clip_dur = (clip.timeline_end_sec - clip.timeline_start_sec).max(0.5);
        let target_cid = Some(clip.id);

        ctx.state.layout_avatar_busy = true;
        ctx.state.layout_avatar_from_script = true;
        ctx.state.layout_avatar_step = 1;
        ctx.state.layout_avatar_total_steps = 5;
        ctx.state.layout_avatar_started = Some(Instant::now());
        ctx.state.layout_avatar_error.clear();
        ctx.state.layout_avatar_progress = "Cloning your voice…".into();

        std::thread::spawn(move || {
            let mut on_prog = |msg: &str| {
                if let Ok(mut j) = ai_job.lock() {
                    j.layout_avatar_progress = Some(msg.to_owned());
                }
            };
            let res = crate::avatar_store::generate_from_scratch_avatar_clip(
                &config_dir,
                &api_key,
                &crate::avatar_store::GenerateAvatarClipRequest {
                    script: script.clone(),
                    voice_model: Some(voice_model),
                    avatar_model: None,
                    resolution: None,
                    prompt: None,
                    language: Some(lang.clone()),
                    target_duration_sec: Some(target_clip_dur),
                },
                &cancel,
                &mut on_prog,
            )
            .map(|outcome| LayoutAvatarJobResult {
                outcome,
                placement,
                target_clip_id: target_cid,
                attach_audio: true,
                script,
                language: lang,
                timeline_cues: None,
                timeline_total_dur: 0.0,
            })
            .map_err(|e| format!("{e:#}"));
            if let Ok(mut j) = ai_job.lock() {
                j.pending_layout_avatar = Some(res);
            }
        });
    }
}

fn spawn_layout_avatar_timeline_job(ctx: &mut EditorWindowCtx) {
    if ctx.state.layout_avatar_busy {
        return;
    }
    ctx.state.avatar_profile = crate::avatar_store::load_avatar_profile(&ctx.state.settings_dir);
    if !ctx.state.avatar_profile.has_portrait() {
        ctx.state.avatar_studio_error =
            "My Avatar is not set yet — click ⚙ in Camera layout to record or import your portrait."
                .into();
        return;
    }
    let api_key = match resolve_tts_api_key(open_native_vault().as_ref(), "fal") {
        Ok((Some(sec), _)) => sec.expose().to_owned(),
        _ => {
            ctx.state.avatar_studio_error =
                "Missing fal.ai API key — add your key in AI Settings -> Voice & Lip-Sync.".into();
            return;
        }
    };
    let Some(target_cid) = ctx.state.avatar_studio_clip_id.clone() else {
        ctx.state.avatar_studio_error = "No target clip selected for Avatar Script Timeline.".into();
        return;
    };
    let mut cues: Vec<crate::avatar_store::AvatarTimelineCueInput> = ctx
        .state
        .avatar_studio_cues
        .iter()
        .filter(|c| !c.text.trim().is_empty())
        .map(|c| crate::avatar_store::AvatarTimelineCueInput {
            start_sec: c.start_sec.max(0.0),
            text: c.text.trim().to_owned(),
        })
        .collect();
    if cues.is_empty() {
        ctx.state.avatar_studio_error =
            "Write at least one speech cue before generating your avatar.".into();
        return;
    }
    cues.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));

    let clip_dur = ctx.state.avatar_studio_clip_dur_sec.max(1.0);
    let config_dir = ctx.state.settings_dir.clone();
    let voice_model = ctx.state.fal_voice_model.clone();
    let lang = ctx.state.locale.clone();
    let ai_job = Arc::clone(&ctx.ai_job);
    let cancel = Arc::clone(&ctx.tts_cancel);
    cancel.store(false, Ordering::Relaxed);

    // Close the studio modal cleanly to show the live 60fps Studio Progress Card in Camera layout!
    ctx.state.avatar_studio_playing = false;
    ctx.state.avatar_studio_error.clear();
    ctx.state.focused_input = None;
    ctx.state.dialog = ActiveDialog::None;
    ctx.gpu.clear_edit_clip_preview();

    ctx.state.layout_avatar_busy = true;
    ctx.state.layout_avatar_from_script = true;
    ctx.state.layout_avatar_step = 1;
    ctx.state.layout_avatar_total_steps = 5;
    ctx.state.layout_avatar_started = Some(Instant::now());
    ctx.state.layout_avatar_error.clear();
    ctx.state.layout_avatar_progress = "Cloning your voice…".into();

    std::thread::spawn(move || {
        let mut on_prog = |msg: &str| {
            if let Ok(mut j) = ai_job.lock() {
                j.layout_avatar_progress = Some(msg.to_owned());
            }
        };
        let res = crate::avatar_store::generate_avatar_timeline(
            &config_dir,
            &api_key,
            &crate::avatar_store::GenerateAvatarTimelineRequest {
                segments: cues,
                target_duration_sec: clip_dur,
                voice_model: Some(voice_model),
                avatar_model: None,
                resolution: None,
                prompt: None,
                language: Some(lang.clone()),
            },
            &cancel,
            &mut on_prog,
        )
        .map(|tl| {
            let cue_tuples: Vec<(f64, f64, String)> = tl
                .cues
                .iter()
                .map(|c| (c.start_sec, c.end_sec, c.text.clone()))
                .collect();
            let joined_script = tl
                .cues
                .iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let total_dur = tl.duration_sec;
            let outcome = crate::avatar_store::GeneratedAvatarClipOutcome {
                video_path: tl.video_path,
                audio_path: tl.audio_path,
                duration_sec: tl.duration_sec,
                speech_duration_sec: tl.duration_sec,
                avatar_model: tl.avatar_model,
                resolution: tl.resolution,
                voice_model: tl.voice_model,
                used_cloned_voice: tl.used_cloned_voice,
            };
            LayoutAvatarJobResult {
                outcome,
                placement: crate::transcript_ops::AvatarClipPlacement::CameraOverlay,
                target_clip_id: Some(target_cid),
                attach_audio: true,
                script: joined_script,
                language: lang,
                timeline_cues: Some(cue_tuples),
                timeline_total_dur: total_dur,
            }
        })
        .map_err(|e| format!("{e:#}"));
        if let Ok(mut j) = ai_job.lock() {
            j.pending_layout_avatar = Some(res);
        }
    });
}

fn stop_and_commit_voiceover_take(ctx: &mut EditorWindowCtx) {
    let Some(rec) = ctx.voiceover_rec.take() else {
        ctx.state.voiceover_recording = false;
        return;
    };
    let start_sec = ctx.state.voiceover_start_timeline_sec.max(0.0);
    restore_voiceover_playback_and_mute(ctx);
    ctx.state.voiceover_bar_open = false;
    let dir = ctx.state.effective_recordings_dir();
    let out_path = dir.join(format!("{}.wav", next_unique_id("voiceover")));
    match rec.stop_to_wav(&out_path) {
        Ok(dur) => {
            let dur = dur.max(0.1);
            let prev = ctx.state.doc.clone();
            let asset_id = next_unique_id("vo_asset");
            let track_id = next_unique_id("vo_track");
            let clip_id = ctx
                .state
                .doc
                .timeline
                .clips
                .iter()
                .find(|c| start_sec >= c.timeline_start_sec - 0.02 && start_sec <= c.timeline_end_sec + 0.02)
                .or_else(|| ctx.state.doc.timeline.clips.first())
                .map(|c| c.id.clone());
            ctx.state.doc.assets.push(AxcutAsset {
                id: asset_id.clone(),
                kind: AssetKind::Audio,
                label: "Mic voiceover".into(),
                original_path: out_path.to_string_lossy().into_owned(),
                proxy_path: None,
                waveform_path: None,
                duration_sec: Some(dur),
                size_bytes: std::fs::metadata(&out_path).ok().map(|m| m.len()),
                video: None,
                audio: Some(openscreen_core::document::AxcutAssetAudio {
                    codec: "pcm".into(),
                    sample_rate: 48_000,
                    channels: 1,
                }),
                transcription_failure: None,
                camera_track: None,
            });
            ctx.state.doc.audio_tracks.push(AxcutAudioTrack {
                id: track_id.clone(),
                track_id: Some(track_id.clone()),
                start_ms: start_sec * 1000.0,
                end_ms: (start_sec + dur) * 1000.0,
                clip_id,
                source_start_sec: Some(0.0),
                source_end_sec: Some(dur),
                asset_id: asset_id.clone(),
                kind: AudioTrackKind::Voiceover,
                duration_sec: dur,
                offset_ms: 0,
                gain_db: 0.0,
                loop_enabled: false,
                fade_in_ms: 0,
                fade_out_ms: 0,
                end_overflow_ms: None,
                muted: false,
                label: "Mic voiceover".into(),
                origin: RegionOrigin::User,
            });
            ctx.state.history.push_snapshot("Mic voiceover WAV", prev);
            ctx.state.selected_id = Some(track_id);
            ctx.state.inspector_open = true;
            ctx.state.dirty = true;
            ctx.state.scene_dirty = true;
            ctx.state.status_banner = Some(format!("Saved voiceover ({dur:.1}s WAV)"));
            spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
            sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
            enqueue_auto_transcribe_asset(ctx, asset_id);
            ctx.layout_dirty = true;
            ctx.needs_render = true;
        }
        Err(err) => {
            ctx.state.status_banner = Some(format!("Voiceover save failed: {err:#}"));
        }
    }
}

fn notes_file_path(settings_dir: &std::path::Path) -> PathBuf {
    settings_dir.join("notes.txt")
}

fn save_notes_window_text(ctx: &EditorWindowCtx) {
    if let Some(edit_h) = ctx.notes_edit_hwnd {
        unsafe {
            let len = GetWindowTextLengthW(edit_h);
            if len >= 0 {
                let mut buf = vec![0u16; (len as usize) + 1];
                let copied = GetWindowTextW(edit_h, &mut buf);
                let text = String::from_utf16_lossy(&buf[..copied.max(0) as usize]);
                if let Err(err) = std::fs::create_dir_all(&ctx.state.settings_dir) {
                    eprintln!("[win_shell] create settings dir for notes failed: {err}");
                }
                if let Err(err) = std::fs::write(notes_file_path(&ctx.state.settings_dir), text) {
                    eprintln!("[win_shell] write notes.txt failed: {err}");
                }
            }
        }
    }
}

static NOTES_DARK_BG_BRUSH: AtomicIsize = AtomicIsize::new(0);
static NOTES_UI_FONT: AtomicIsize = AtomicIsize::new(0);

fn notes_dark_brush() -> HBRUSH {
    let existing = NOTES_DARK_BG_BRUSH.load(Ordering::Acquire);
    if existing != 0 {
        return HBRUSH(existing as *mut c_void);
    }
    // COLORREF is 0x00BBGGRR: `#14171c` -> R=0x14, G=0x17, B=0x1c.
    let brush = unsafe { CreateSolidBrush(COLORREF(0x001c_1714)) };
    let ptr = brush.0 as isize;
    if NOTES_DARK_BG_BRUSH
        .compare_exchange(0, ptr, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        unsafe {
            let _ = DeleteObject(brush);
        }
        HBRUSH(NOTES_DARK_BG_BRUSH.load(Ordering::Acquire) as *mut c_void)
    } else {
        brush
    }
}

fn notes_ui_font() -> isize {
    let existing = NOTES_UI_FONT.load(Ordering::Acquire);
    if existing != 0 {
        return existing;
    }
    let font = unsafe {
        CreateFontW(
            -15,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Segoe UI"),
        )
    };
    let ptr = font.0 as isize;
    if NOTES_UI_FONT
        .compare_exchange(0, ptr, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        unsafe {
            let _ = DeleteObject(font);
        }
        NOTES_UI_FONT.load(Ordering::Acquire)
    } else {
        ptr
    }
}

fn toggle_notes_window(_editor_hwnd: HWND, ctx: &mut EditorWindowCtx) {
    if let Some(nh) = ctx.notes_hwnd {
        unsafe {
            if IsWindowVisible(nh).as_bool() {
                save_notes_window_text(ctx);
                let _ = ShowWindow(nh, SW_HIDE);
                ctx.state.notes_window_open = false;
            } else {
                let _ = ShowWindow(nh, SW_SHOW);
                let _ = SetForegroundWindow(nh);
                ctx.state.notes_window_open = true;
            }
        }
        return;
    }

    let cls = w!("OpenScreenNativeNotes");
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(notes_wnd_proc),
            hInstance: hinst.into(),
            hIcon: ctx.app_icon_big,
            hIconSm: ctx.app_icon_small,
            hbrBackground: notes_dark_brush(),
            lpszClassName: cls,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        let Ok(nh) = CreateWindowExW(
            WS_EX_TOPMOST,
            cls,
            w!("Speaker Notes"),
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME,
            120,
            120,
            340,
            260,
            None,
            None,
            hinst,
            None,
        ) else {
            return;
        };
        apply_dwm_theme(nh, ThemeMode::Dark);
        apply_window_app_icons(nh, ctx.app_icon_big, ctx.app_icon_small);
        let _ = apply_hud_content_protection(nh, ctx.hud.content_protection_enabled);
        let edit_style = WINDOW_STYLE(
            WS_CHILD.0
                | WS_VISIBLE.0
                | 0x0020_0000 /* WS_VSCROLL */
                | 0x0004 /* ES_MULTILINE */
                | 0x0040 /* ES_AUTOVSCROLL */
                | 0x1000, /* ES_WANTRETURN */
        );
        if let Ok(eh) = CreateWindowExW(
            Default::default(),
            w!("EDIT"),
            w!(""),
            edit_style,
            8,
            8,
            308,
            206,
            nh,
            None,
            hinst,
            None,
        ) {
            let _ = SetWindowTheme(eh, w!("DarkMode_Explorer"), PCWSTR::null());
            let _ = SendMessageW(eh, WM_SETFONT, WPARAM(notes_ui_font() as usize), LPARAM(1));
            SetWindowLongPtrW(nh, GWLP_USERDATA, eh.0 as isize);
            if let Ok(saved) = std::fs::read_to_string(notes_file_path(&ctx.state.settings_dir)) {
                let mut wide: Vec<u16> = saved.encode_utf16().collect();
                wide.push(0);
                let _ = SetWindowTextW(eh, PCWSTR(wide.as_ptr()));
            }
            ctx.notes_edit_hwnd = Some(eh);
        }
        ctx.notes_hwnd = Some(nh);
        ctx.state.notes_window_open = true;
        let _ = ShowWindow(nh, SW_SHOW);
    }
}

unsafe extern "system" fn notes_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut c_void);
            unsafe {
                // Dark surface `#14171c` + crisp light foreground `#e6e9ef` (BGR order).
                SetTextColor(hdc, COLORREF(0x00ef_e9e6));
                SetBkColor(hdc, COLORREF(0x001c_1714));
            }
            LRESULT(notes_dark_brush().0 as isize)
        }
        WM_SIZE => {
            let eh_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as isize;
            if eh_ptr != 0 {
                let mut rc = RECT::default();
                if unsafe { GetClientRect(hwnd, &mut rc) }.is_ok() {
                    let pad = 8;
                    let w = (rc.right - rc.left - pad * 2).max(1);
                    let h = (rc.bottom - rc.top - pad * 2).max(1);
                    let _ = unsafe {
                        MoveWindow(HWND(eh_ptr as *mut c_void), pad, pad, w, h, true)
                    };
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn write_diagnostics_bundle(state: &EditorPilotState) -> String {
    let default_name = format!(
        "openscreen-diagnostics-{}.zip",
        next_unique_id("diag")
    );
    let Some(out_path) = rfd::FileDialog::new()
        .set_file_name(&default_name)
        .add_filter("ZIP Archive", &["zip"])
        .save_file()
    else {
        return "Diagnostics export cancelled".into();
    };
    let zip_bytes = crate::recordings_store::build_diagnostics_zip_bytes(state);
    match openscreen_core::store::write_file_atomic(&out_path, &zip_bytes) {
        Ok(()) => {
            use std::os::windows::process::CommandExt;
            let arg = format!("/select,{}", out_path.display());
            let _ = std::process::Command::new("explorer.exe")
                .arg(arg)
                .creation_flags(0x0800_0000)
                .spawn();
            format!("Diagnostics saved: {}", out_path.display())
        }
        Err(err) => format!("Failed to write diagnostics ZIP: {err}"),
    }
}
