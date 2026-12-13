//! Full Win32 application shell (`#[cfg(windows)]`):
//! - Editor window (`WS_OVERLAPPEDWINDOW`) with `DirectComposition` zero-copy presenter,
//!   HiDPI (`GetDpiForWindow`), dynamic `WM_SIZE` resize, Windows 11 dark titlebar (`DWM`),
//!   live mouse hover/drag, UI Automation (`uia.rs`), and `WM_IME_*` composition
//! - Click-through HUD (`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW`)
//!   with `SetWindowDisplayAffinity` (`WDA_EXCLUDEFROMCAPTURE` / `OPENSCREEN_DISABLE_CONTENT_PROTECTION=1`)
//! - System Tray (`Shell_NotifyIconW`) & Global Hotkey (`Ctrl+Shift+O` via `RegisterHotKey`)

use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::Result;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    BOOL, COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWCP_DONOTROUND, DWMWCP_ROUND,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateBitmap, CreateFontW, CreateSolidBrush, DeleteObject, ScreenToClient,
    SetBkColor, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, FF_DONTCARE, FW_NORMAL, HBRUSH, HDC, OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::WaitForSingleObject;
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
    VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    IsIconic, IsWindowVisible, IsZoomed, LoadCursorW, LoadIconW, MoveWindow,
    MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SendMessageW, SetCursor, SetForegroundWindow, SetWindowDisplayAffinity, SetWindowLongPtrW,
    SetWindowLongW, SetWindowPos, SetWindowTextW, ShowWindow, SystemParametersInfoW,
    TrackPopupMenu, TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA,
    GWL_EXSTYLE, HICON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT,
    HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HTTRANSPARENT, ICONINFO, IDC_ARROW, IDC_HAND, IDC_IBEAM,
    IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDI_APPLICATION,
    MA_NOACTIVATE, MF_SEPARATOR, MF_STRING, MSG, MWMO_INPUTAVAILABLE, NCCALCSIZE_PARAMS, PM_REMOVE,
    QS_ALLINPUT, SM_CXPADDEDBORDER, SM_CXSCREEN, SM_CXSIZEFRAME, SM_CYSCREEN, SPI_GETWORKAREA,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE,
    SW_MINIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_STYLE, WM_APP, WM_CANCELMODE, WM_CAPTURECHANGED,
    WM_CHAR, WM_CLOSE, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED,
    WM_EXITSIZEMOVE, WM_GETOBJECT, WM_HOTKEY, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION,
    WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOVE, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCCALCSIZE, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_PAINT, WM_QUIT, WM_RBUTTONUP, WM_SETCURSOR,
    WM_SETFONT, WM_SIZE, WM_VSCROLL, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
};

use openscreen_core::ai::{get_provider_definition, run_agent_loop, AgentLoopConfig};
use openscreen_core::ai_http::{HttpsSseTransport, HttpsTransportConfig};
use openscreen_core::audio_live::edited_timeline_duration_sec;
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

use crate::audio_wasapi::wasapi::SelectedMicMeter;
use crate::audio_wasapi::{AtomicPlaybackClock, SharedAudioMixerState};
use crate::camera_preview::{
    CameraPreviewButton, FloatingCameraState, LiveCameraEngine, WebcamShmSession,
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
    probe_stt_runtime, resolve_tts_api_key, save_persisted_settings, synthesize_tts_take,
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
    EditClipTrimHandle, EditorPilotState,
    EditorWorkspaceMode, HudHitAction, HudPilotState, HudPopoverAction, HudPopoverKind,
    HudSourceTab, InputFocusTarget, InspectorControlAction, InspectorFacet, MediaDeviceOption,
    NativeCursorKind,
    PanelControlKind, PillEdge, TimelinePillKind, TimelineToolKind, UiControlHit,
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
const TRAY_UID: u32 = 1;
const COUNTDOWN_W_DIP: f32 = 420.0;
const COUNTDOWN_H_DIP: f32 = 260.0;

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

/// Create a crisp 16×16 Win32 `HICON` (emerald mark idle, bright red dot while recording)
/// so the system tray icon is always visibly rendered in the notification area.
fn create_tray_icon(recording: bool) -> HICON {
    let size = 16i32;
    let mut bgra = vec![0u8; (size * size * 4) as usize];
    let (r, g, b) = if recording {
        (0xf8u8, 0x71u8, 0x71u8)
    } else {
        (0x10u8, 0xb9u8, 0x81u8)
    };
    let cx = 7.5_f32;
    let cy = 7.5_f32;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let off = ((y * size + x) * 4) as usize;
            if dist <= 6.8 {
                let inner = !recording && dist <= 2.6;
                let (pr, pg, pb) = if inner { (0x08, 0x09, 0x0d) } else { (r, g, b) };
                let a = if dist > 6.0 {
                    ((6.8 - dist) / 0.8 * 255.0).clamp(0.0, 255.0) as u8
                } else {
                    255u8
                };
                bgra[off] = pb;
                bgra[off + 1] = pg;
                bgra[off + 2] = pr;
                bgra[off + 3] = a;
            }
        }
    }
    let mask_bytes = vec![0u8; ((size * size) / 8) as usize];
    unsafe {
        let color_bmp = CreateBitmap(size, size, 1, 32, Some(bgra.as_ptr().cast()));
        let mask_bmp = CreateBitmap(size, size, 1, 1, Some(mask_bytes.as_ptr().cast()));
        let ii = ICONINFO {
            fIcon: BOOL::from(true),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let icon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(color_bmp);
        let _ = DeleteObject(mask_bmp);
        icon
    }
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
    progress_frames: u64,
    last_output_path: Option<PathBuf>,
    finished_msg: Option<String>,
}

#[derive(Default)]
struct AsyncAiJobState {
    running: bool,
    pending_status: Option<String>,
    pending_settings_status: Option<String>,
    pending_stt_status: Option<String>,
    pending_chat_replies: Vec<String>,
    pending_chat_history: Option<Vec<openscreen_core::ai::ChatMessage>>,
    pending_mutated_doc: Option<AxcutDocument>,
    pending_transcript: Option<AxcutTranscript>,
    pending_audio_track: Option<(AxcutAsset, AxcutAudioTrack)>,
    pending_caption_translation: Option<(String, String, BTreeMap<String, String>)>,
    pending_llm_models: Option<Vec<String>>,
    pending_update_url: Option<String>,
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
    telemetry: PerfTelemetry,
    export_job: Arc<Mutex<ExportJobState>>,
    ai_job: Arc<Mutex<AsyncAiJobState>>,
    current_cursor: NativeCursorKind,
    capture: Option<ActiveWgcCapture>,
    mcp_runtime: crate::mcp_runtime::McpRuntimeController,
    whisper_child: Option<std::process::Child>,
    chat_cancel: Arc<AtomicBool>,
    export_cancel: Arc<AtomicBool>,
    voiceover_rec: Option<crate::audio_wasapi::wasapi::VoiceoverRecorder>,
    rec_countdown_pending: Option<(RecTargetMode, bool, Instant)>,
    notes_hwnd: Option<HWND>,
    notes_edit_hwnd: Option<HWND>,
    mic_meter: Option<SelectedMicMeter>,
    mic_start_failed_ep: Option<(String, Instant)>,
    live_cam: Option<LiveCameraEngine>,
    cam_start_failed_key: Option<(String, String, Instant)>,
    cam_shm: Option<WebcamShmSession>,
    last_cam_frame_seq: u64,
    device_refresh_running: Arc<AtomicBool>,
    device_refresh_out: Arc<Mutex<Option<DeviceRefreshPayload>>>,
    thumb_refresh_running: Arc<AtomicBool>,
    thumb_refresh_out: Arc<Mutex<Option<HashMap<String, SourceThumbnail>>>>,
    pending_stop_out: Arc<Mutex<Option<CompletedCaptureStop>>>,
    drag_undo_snapshot: Option<(&'static str, AxcutDocument)>,
    input_all_selected: bool,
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
    // During active capture, `wgc-capture.exe` owns the camera and streams frames via `cam_shm`.
    if ctx.capture.is_some() || ctx.hud.saving {
        if let Some(cam) = ctx.live_cam.take() {
            cam.stop_and_release();
        }
        return;
    }
    let editor_vis = unsafe { IsWindowVisible(ctx.editor_hwnd) }.as_bool();
    let hud_vis = unsafe { IsWindowVisible(ctx.hud_hwnd) }.as_bool();
    let hud_dev_open = hud_vis && matches!(ctx.hud.open_popover, HudPopoverKind::DeviceSettings);
    let want_stream = !ctx.state.rec_cam_devices.is_empty()
        && (ctx.cam_preview.visible
            || (editor_vis && ctx.state.mode == EditorWorkspaceMode::Rec && ctx.state.rec_camera)
            || hud_dev_open);
    if !want_stream {
        ctx.cam_start_failed_key = None;
        if let Some(cam) = ctx.live_cam.take() {
            cam.stop_and_release();
        }
        return;
    }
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
    let needs_restart = ctx
        .live_cam
        .as_ref()
        .is_none_or(|c| !c.matches_device(&cam_id, &cam_name));
    if needs_restart {
        if let Some((ref fid, ref fname, failed_at)) = ctx.cam_start_failed_key {
            if fid == &cam_id
                && fname == &cam_name
                && failed_at.elapsed().as_secs_f32() < 2.5
            {
                return;
            }
        }
        if let Some(old) = ctx.live_cam.take() {
            old.stop_and_release();
        }
        ctx.last_cam_frame_seq = 0;
        ctx.gpu.clear_live_camera_frame();
        match LiveCameraEngine::start(&cam_id, &cam_name) {
            Ok(engine) => {
                ctx.cam_start_failed_key = None;
                ctx.live_cam = Some(engine);
            }
            Err(err) => {
                ctx.cam_start_failed_key = Some((cam_id, cam_name, Instant::now()));
                eprintln!("[win_shell] LiveCameraEngine::start failed: {err:#}");
            }
        }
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
                PostQuitMessage(0);
            }
            _ => {}
        }
    }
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
        let projects_dir = state
            .project_path
            .as_ref()
            .and_then(|p| p.parent())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| default_app_config_dir()));
        let mut mcp_runtime = crate::mcp_runtime::McpRuntimeController::new(projects_dir);
        let initial_mcp = state.to_persisted_settings().mcp_settings;
        state.mcp_status = mcp_runtime.apply_settings(&initial_mcp, &state.mcp_status.token);
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let editor_cls = w!("OpenScreenNativeEditor");
        let hud_cls = w!("OpenScreenNativeHud");
        let cam_cls = w!("OpenScreenNativeCamPreview");
        let cd_cls = w!("OpenScreenNativeCountdown");
        let default_icon = unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() };
        let arrow_cursor = unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() };

        unsafe {
            let wc_ed = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
                lpfnWndProc: Some(editor_wnd_proc),
                hInstance: hinstance.into(),
                hIcon: default_icon,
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
                hCursor: arrow_cursor,
                lpszClassName: cd_cls,
                ..Default::default()
            };
            RegisterClassExW(&wc_cd);
        }

        let editor_hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                editor_cls,
                w!("OpenScreen"),
                WS_OVERLAPPEDWINDOW,
                60,
                40,
                width as i32,
                height as i32,
                None,
                None,
                hinstance,
                None,
            )?
        };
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

        let tray_icon_idle = create_tray_icon(false);
        let tray_icon_rec = create_tray_icon(true);

        let telemetry = PerfTelemetry::from_env();
        let audio_clock = audio
            .lock()
            .map(|g| Arc::clone(&g.atomic_clock))
            .unwrap_or_else(|_| Arc::new(AtomicPlaybackClock::new()));
        let gpu = ZeroCopyGpuPipeline::new()?;
        gpu.set_perf_telemetry(telemetry.clone());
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
            telemetry,
            export_job: Arc::new(Mutex::new(ExportJobState::default())),
            ai_job: Arc::new(Mutex::new(AsyncAiJobState::default())),
            current_cursor: NativeCursorKind::Arrow,
            capture: None,
            mcp_runtime,
            whisper_child: None,
            chat_cancel: Arc::new(AtomicBool::new(false)),
            export_cancel: Arc::new(AtomicBool::new(false)),
            voiceover_rec: None,
            rec_countdown_pending: None,
            notes_hwnd: None,
            notes_edit_hwnd: None,
            mic_meter: None,
            mic_start_failed_ep: None,
            live_cam: None,
            cam_start_failed_key: None,
            cam_shm: None,
            last_cam_frame_seq: 0,
            device_refresh_running: Arc::new(AtomicBool::new(false)),
            device_refresh_out: Arc::new(Mutex::new(None)),
            thumb_refresh_running: Arc::new(AtomicBool::new(false)),
            thumb_refresh_out: Arc::new(Mutex::new(None)),
            pending_stop_out: Arc::new(Mutex::new(None)),
            drag_undo_snapshot: None,
            input_all_selected: false,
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
                let _ = ShowWindow(editor_hwnd, SW_SHOW);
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
        // Poll background video export job progress/completion.
        if let Ok(mut job) = self.ctx.export_job.lock() {
            if let Some(done_msg) = job.finished_msg.take() {
                job.running = false;
                self.ctx.state.export_running = false;
                if let Some(out_p) = job.last_output_path.take() {
                    self.ctx.state.export_last_output_path = Some(out_p);
                }
                self.ctx.state.status_banner = Some(done_msg.clone());
                self.ctx.state.export_status_text = Some(done_msg);
                self.ctx.needs_render = true;
            } else if job.running {
                self.ctx.state.export_running = true;
                if job.progress_frames > 0 {
                    self.ctx.state.status_banner = Some(format!(
                        "Exporting... ({} frames)",
                        job.progress_frames
                    ));
                    self.ctx.needs_render = true;
                }
            }
        }
        // Poll async LLM / STT / TTS / HeyGen background job outputs.
        if let Ok(mut ai) = self.ctx.ai_job.lock() {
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
                self.ctx.needs_render = true;
            }
            for reply in ai.pending_chat_replies.drain(..) {
                self.ctx.state.chat_messages.push(reply);
                self.ctx.needs_render = true;
            }
            if let Some(hist) = ai.pending_chat_history.take() {
                self.ctx.state.chat_history = hist.clone();
                self.ctx.state.chat_sessions.active_session_mut().messages = hist;
                if let Err(err) = self.ctx.state.chat_sessions.save(&self.ctx.state.settings_dir) {
                    eprintln!("[win_shell] chat_sessions save failed: {err:#}");
                }
            }
            if let Some((asset_id, lang_code, tr_map)) = ai.pending_caption_translation.take() {
                let prev = self.ctx.state.doc.clone();
                openscreen_core::captions::write_caption_translation(
                    &mut self.ctx.state.doc,
                    &lang_code,
                    &lang_code.to_uppercase(),
                    &asset_id,
                    tr_map,
                    Some(self.ctx.state.model_id.clone()),
                );
                self.ctx.state.caption_settings.language = Some(lang_code.clone());
                openscreen_core::captions::write_caption_settings(
                    &mut self.ctx.state.doc,
                    &self.ctx.state.caption_settings,
                );
                self.ctx.state.caption_language = lang_code;
                self.ctx.state.history.push_snapshot("Translate Captions", prev);
                self.ctx.state.dirty = true;
                self.ctx.state.scene_dirty = true;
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
                self.ctx.state.history.push_snapshot("TTS Voiceover", prev);
                self.ctx.state.selected_id = Some(track_id);
                self.ctx.state.dirty = true;
                self.ctx.state.scene_dirty = true;
                self.ctx.needs_render = true;
                spawn_decode_audio_for_doc_opts(&self.ctx.state.doc, &self.ctx.audio, false);
                sync_audio_settings_to_mixer(&self.ctx.state, &self.ctx.audio);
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

        // Persistent event-driven WASAPI VU meter bound to the exact SELECTED microphone device.
        let want_mic_meter = self.ctx.capture.is_none()
            && !self.ctx.hud.saving
            && ((editor_vis
                && self.ctx.state.mode == EditorWorkspaceMode::Rec
                && self.ctx.state.rec_mic)
                || (hud_dev_open && !self.ctx.state.rec_mic_devices.is_empty()));
        if want_mic_meter {
            let selected_ep = self
                .ctx
                .state
                .rec_mic_device_ids
                .get(self.ctx.state.rec_mic_device_idx)
                .cloned()
                .unwrap_or_default();
            let needs_new = self
                .ctx
                .mic_meter
                .as_ref()
                .is_none_or(|m| !m.matches_endpoint(&selected_ep));
            if needs_new {
                let in_backoff = self.ctx.mic_start_failed_ep.as_ref().is_some_and(
                    |(fep, at)| fep == &selected_ep && at.elapsed().as_secs_f32() < 2.5,
                );
                if !in_backoff {
                    match SelectedMicMeter::start(&selected_ep) {
                        Ok(meter) => {
                            self.ctx.mic_start_failed_ep = None;
                            self.ctx.mic_meter = Some(meter);
                        }
                        Err(_) => {
                            self.ctx.mic_meter = None;
                            self.ctx.mic_start_failed_ep = Some((selected_ep, Instant::now()));
                        }
                    }
                }
            }
            if let Some(ref meter) = self.ctx.mic_meter {
                let sampled_lvl = meter.level();
                if (sampled_lvl - self.ctx.state.rec_mic_level).abs() > 0.01 {
                    self.ctx.state.rec_mic_level = sampled_lvl;
                    self.ctx.hud.mic_level = sampled_lvl;
                    if editor_vis && self.ctx.state.mode == EditorWorkspaceMode::Rec {
                        self.ctx.needs_render = true;
                    }
                    if hud_dev_open {
                        self.ctx.hud_needs_paint = true;
                    }
                }
            }
        } else if self.ctx.mic_meter.is_some() || self.ctx.mic_start_failed_ep.is_some() {
            self.ctx.mic_meter = None;
            self.ctx.mic_start_failed_ep = None;
            if self.ctx.state.rec_mic_level > 0.0 {
                self.ctx.state.rec_mic_level = 0.0;
                self.ctx.hud.mic_level = 0.0;
            }
        }

        // Single-owner 30–60 FPS live camera preview stream:
        // - While idle: native Media Foundation `LiveCameraEngine`
        // - While recording: zero-disk-I/O `WebcamShmSession` fed by `wgc-capture.exe`
        sync_floating_camera_preview(&mut self.ctx);
        sync_live_camera_stream(&mut self.ctx);
        let active_cam_frame = if let Some(ref shm) = self.ctx.cam_shm {
            if shm.current_seq() != self.ctx.last_cam_frame_seq {
                shm.latest_frame()
            } else {
                None
            }
        } else if let Some(ref eng) = self.ctx.live_cam {
            if eng.current_seq() != self.ctx.last_cam_frame_seq {
                eng.latest_frame()
            } else {
                None
            }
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

        // Grab waveform peaks non-blockingly if not yet populated.
        if self.ctx.state.waveform_peaks.is_empty() {
            if let Ok(guard) = self.ctx.audio.try_lock() {
                if let Some(ref peaks) = guard.waveform_peaks {
                    self.ctx.state.waveform_peaks = peaks.clone();
                    self.ctx.needs_render = true;
                }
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
            let layout = ensure_cached_layout(&mut self.ctx, self.editor_hwnd).clone();
            self.ctx.gpu.render_to_presenter_with_layout(
                &self.ctx.presenter,
                &self.ctx.state,
                &layout,
                dpi,
            )?;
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
            } else if let Some(ref cam) = self.ctx.live_cam {
                handles[n_handles] = cam.ready_event_handle();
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
                let timeout_ms = if self.ctx.rec_countdown_pending.is_some()
                    || hud_vis
                    || self.ctx.capture.is_some()
                    || self.ctx.hud.saving
                {
                    16
                } else {
                    50
                };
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
        if let Some(cam) = self.ctx.live_cam.take() {
            cam.stop_and_release();
        }
        let _ = self.ctx.cam_shm.take();
        let _ = self.ctx.mic_meter.take();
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
    let dur = edited_timeline_duration_sec(&ctx.state.doc).max(0.1);
    if !ctx.state.playing && ctx.state.timeline_sec >= dur - 0.02 {
        ctx.state.timeline_sec = 0.0;
        ctx.audio_clock.request_seek(0.0);
        if !ctx.audio_clock.is_wasapi_active() {
            if let Ok(mut g) = ctx.audio.lock() {
                g.clock.seek(0.0, &ctx.state.doc);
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
            WM_MOVE => {
                let layout = current_layout(ctx, hwnd);
                let scale = window_dpi(hwnd) / 96.0;
                ctx.uia
                    .sync_tree(&ctx.state, &layout, client_screen_origin(hwnd), scale);
                return LRESULT(0);
            }
            WM_SIZE | WM_DPICHANGED => {
                ctx.state.window_maximized = unsafe { IsZoomed(hwnd) }.as_bool();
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
            WM_APP_CAPTURE_STOPPED | WM_APP_DEVICES_READY | WM_APP_THUMBS_READY => {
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
                        ctx.state.shortcuts.rebind(cap_act, binding);
                        if let Err(err) = ctx.state.shortcuts.save(&ctx.state.settings_dir) {
                            eprintln!("[win_shell] shortcuts save failed: {err:#}");
                        }
                        ctx.state.status_banner = Some(format!(
                            "Shortcut `{}` -> {}",
                            cap_act.label(),
                            binding.format_keycap()
                        ));
                        ctx.state.capturing_shortcut = None;
                        return LRESULT(0);
                    }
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
                                Some(InputFocusTarget::ChatInput) => {
                                    if replace_all {
                                        ctx.state.ime.committed.clear();
                                    }
                                    ctx.state.ime.committed.push_str(&pasted);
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
                // User-configurable shortcuts take precedence over hardcoded timeline bindings
                // whenever no text field, chat box, or modal dialog is active (`D-3`, `C-3`).
                if !text_editing_active && ctx.state.dialog == ActiveDialog::None {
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
                                handle_ui_hit(hwnd, ctx, UiControlHit::TimelineTool(TimelineToolKind::AddAudio));
                                return LRESULT(0);
                            }
                            ShortcutActionId::SplitClip => {
                                handle_ui_hit(hwnd, ctx, UiControlHit::TimelineTool(TimelineToolKind::SplitClip));
                                return LRESULT(0);
                            }
                            ShortcutActionId::RecordVoiceover => {
                                toggle_voiceover_recording(ctx);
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
                if ctrl && vk == 0x53 /* S save */ {
                    let target = ctx.state.project_path.clone().or_else(|| {
                        rfd::FileDialog::new()
                            .add_filter("OpenScreen Project", &["openscreen"])
                            .save_file()
                    });
                    if let Some(path) = target {
                        if let Ok(json) = serde_json::to_string_pretty(&ctx.state.doc) {
                            if std::fs::write(&path, json).is_ok() {
                                ctx.state.project_path = Some(path);
                                ctx.state.dirty = false;
                                ctx.state.status_banner = Some("Project saved".into());
                            }
                        }
                    }
                    return LRESULT(0);
                } else if ctrl && vk == 0x4F /* O open */ {
                    open_project_from_dialog(ctx);
                    return LRESULT(0);
                } else if ctrl && vk == 0x5A /* Z */ {
                    let clips_before = ctx.state.doc.timeline.clips.len();
                    let tracks_before = ctx.state.doc.audio_tracks.len();
                    if shift {
                        let _ = ctx.state.redo();
                    } else {
                        let _ = ctx.state.undo();
                    }
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                    if ctx.state.doc.timeline.clips.len() != clips_before
                        || ctx.state.doc.audio_tracks.len() != tracks_before
                    {
                        if ctx.state.doc.timeline.clips.is_empty() {
                            ctx.gpu.reset_compositor_session();
                        }
                        spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                    }
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    return LRESULT(0);
                } else if ctrl && vk == 0x59 /* Y */ {
                    let clips_before = ctx.state.doc.timeline.clips.len();
                    let tracks_before = ctx.state.doc.audio_tracks.len();
                    let _ = ctx.state.redo();
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                    if ctx.state.doc.timeline.clips.len() != clips_before
                        || ctx.state.doc.audio_tracks.len() != tracks_before
                    {
                        if ctx.state.doc.timeline.clips.is_empty() {
                            ctx.gpu.reset_compositor_session();
                        }
                        spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                    }
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    return LRESULT(0);
                } else if vk == VK_ESCAPE.0 {
                    if ctx.rec_countdown_pending.is_some() {
                        cancel_countdown(ctx);
                        return LRESULT(0);
                    }
                    if ctx.state.focused_input == Some(InputFocusTarget::TranscriptWordEdit) {
                        ctx.state.focused_input = None;
                        ctx.input_all_selected = false;
                    } else if ctx.state.dialog != ActiveDialog::None {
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
                } else if (vk == VK_DELETE.0 || vk == VK_BACK.0) && ctx.state.focused_input.is_none() {
                    let clips_before = ctx.state.doc.timeline.clips.len();
                    if ctx.state.facet == InspectorFacet::Transcript
                        && (!ctx.state.transcript_prose_selected_ids.is_empty()
                            || ctx.state.selected_transcript_word_id.is_some())
                    {
                        ctx.state
                            .apply_panel_action(InspectorControlAction::ToggleTrimSelectedWord);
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
                    let delta = if vk == VK_RIGHT.0 { 0.2 } else { -0.2 };
                    let dur = edited_timeline_duration_sec(&ctx.state.doc).max(1.0);
                    let next = (ctx.state.timeline_sec + delta).clamp(0.0, dur);
                    seek_timeline_lock_free(ctx, next);
                    ctx.needs_render = true;
                    return LRESULT(0);
                }
            }
            WM_MOUSEMOVE => {
                // Safety guard: if a drag lost its `WM_LBUTTONUP` (e.g. external window capture
                // steal or synthesized mouse sequence) and `MK_LBUTTON` (`0x0001`) is no longer
                // held, finalize the drag immediately so `active_drag` never stays wedged.
                if ctx.state.active_drag.is_some() && (wparam.0 & 0x0001) == 0 {
                    finish_active_drag(ctx, hwnd, true);
                }
                let (x, y) = logical_coords(hwnd, lparam);
                ctx.state.hover_point = Some((x, y));
                let _ = ensure_cached_layout(ctx, hwnd);
                let next_cur = {
                    let layout = &ctx.cached_layout.as_ref().expect("layout").3;
                    resolve_editor_cursor(&ctx.state, layout, x, y)
                };
                if next_cur != ctx.current_cursor {
                    ctx.current_cursor = next_cur;
                    apply_native_cursor(next_cur);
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
                        ActiveDrag::TranscriptProseSelect { ref anchor_word_id } => {
                            if let Some(target_wid) = layout.inspector_controls.iter().find_map(|c| {
                                if c.rect.contains(x, y) {
                                    if let InspectorControlAction::SelectTranscriptWord(ref wid, _) =
                                        c.action
                                    {
                                        return Some(wid.clone());
                                    }
                                }
                                None
                            }) {
                                let ordered: Vec<String> = layout
                                    .inspector_controls
                                    .iter()
                                    .filter_map(|c| match &c.action {
                                        InspectorControlAction::SelectTranscriptWord(wid, _) => {
                                            Some(wid.clone())
                                        }
                                        _ => None,
                                    })
                                    .collect();
                                if let (Some(i0), Some(i1)) = (
                                    ordered.iter().position(|w| w == anchor_word_id),
                                    ordered.iter().position(|w| w == &target_wid),
                                ) {
                                    let (lo, hi) = if i0 <= i1 { (i0, i1) } else { (i1, i0) };
                                    ctx.state.transcript_prose_selected_ids =
                                        ordered[lo..=hi].to_vec();
                                }
                            }
                        }
                        ActiveDrag::ChatResize => {
                            let new_w = if layout.rtl { layout.width - x } else { x };
                            ctx.state.chat_panel_width = new_w.clamp(280.0, 560.0);
                            ctx.layout_dirty = true;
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
                        l.inspector_controls.iter().find_map(|c| {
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
                        ctx.needs_render = true;
                    }
                } else if ctx.state.transcript_hovered_word_id.is_some() {
                    ctx.state.transcript_hovered_word_id = None;
                    ctx.needs_render = true;
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                ctx.layout_dirty = true;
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
                let layout = current_layout(ctx, hwnd);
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
                        ctx.needs_render = true;
                    }
                    return LRESULT(0);
                }
                if ctx.state.dialog != ActiveDialog::None
                    && layout.dialog_panel.is_some_and(|r| r.contains(x, y))
                {
                    if let Some(body_r) = layout.dialog_body_rect {
                        let max_scroll = (layout.dialog_content_height - body_r.height).max(0.0);
                        ctx.state.dialog_scroll_y =
                            (ctx.state.dialog_scroll_y - delta_lines * 42.0).clamp(0.0, max_scroll);
                        ctx.needs_render = true;
                    }
                } else if ctx.state.app_menu_open
                    && ctx.state.app_menu_lang_open
                    && layout.app_menu_panel.is_some_and(|r| r.contains(x, y))
                {
                    ctx.state.app_menu_lang_scroll =
                        (ctx.state.app_menu_lang_scroll - delta_lines * 2.0).clamp(0.0, 11.0);
                    ctx.needs_render = true;
                } else if layout.inspector.width > 0.0 && layout.inspector.contains(x, y) {
                    let max_scroll =
                        (layout.inspector_content_height - layout.inspector_body_rect.height).max(0.0);
                    ctx.state.inspector_scroll_y =
                        (ctx.state.inspector_scroll_y - delta_lines * 36.0).clamp(0.0, max_scroll);
                    ctx.needs_render = true;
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
                        ctx.needs_render = true;
                    } else if shift_down || ctx.state.timeline_zoom > 1.01 {
                        let vis_span = dur / (ctx.state.timeline_zoom.max(1.0) as f64);
                        let max_s = (dur - vis_span).max(0.0) as f32;
                        ctx.state.timeline_scroll_x =
                            (ctx.state.timeline_scroll_x - delta_lines * 0.8).clamp(0.0, max_s);
                        ctx.needs_render = true;
                    }
                }
                return LRESULT(0);
            }
            WM_VSCROLL => {
                let code = (wparam.0 & 0xffff) as u32;
                let layout = current_layout(ctx, hwnd);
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
                        ctx.state.inspector_scroll_y =
                            (ctx.state.inspector_scroll_y + step).clamp(0.0, max_scroll);
                        ctx.needs_render = true;
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                finish_active_drag(ctx, hwnd, true);
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                let (x, y) = logical_coords(hwnd, lparam);
                ctx.layout_dirty = true;
                let layout = current_layout(ctx, hwnd);
                if ctx.state.dialog == ActiveDialog::None {
                    ctx.state.app_menu_open = false;
                    ctx.state.app_menu_lang_open = false;
                    ctx.state.presets_menu_open = false;
                    ctx.state.clip_picker_open = false;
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
                if ctx.state.mode == EditorWorkspaceMode::Edit
                    && ctx.state.dialog == ActiveDialog::None
                    && ctx.state.facet == InspectorFacet::Transcript
                    && ctx.state.transcript_subtab == crate::ui_model::TranscriptSubtab::Transcript
                    && layout.inspector_body_rect.contains(x, y)
                {
                    if let Some(ctrl) = layout.inspector_controls.iter().find(|c| {
                        c.rect.contains(x, y)
                            && matches!(
                                c.action,
                                InspectorControlAction::SelectTranscriptWord(_, _)
                            )
                    }) {
                        if let InspectorControlAction::SelectTranscriptWord(ref wid, sec) =
                            ctrl.action
                        {
                            ctx.state.apply_panel_action(
                                InspectorControlAction::SelectTranscriptWord(wid.clone(), sec),
                            );
                            ctx.state
                                .apply_panel_action(InspectorControlAction::StartEditSelectedWord);
                            ctx.input_all_selected = true;
                            ctx.layout_dirty = true;
                            ctx.needs_render = true;
                            return LRESULT(0);
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let (x, y) = logical_coords(hwnd, lparam);
                ctx.layout_dirty = true;
                let layout = current_layout(ctx, hwnd);

                // Clicking outside an active inline transcript word edit commits it (v2.5.0 blur parity).
                if ctx.state.focused_input == Some(InputFocusTarget::TranscriptWordEdit) {
                    let on_editing_word = layout.inspector_controls.iter().any(|c| {
                        c.rect.contains(x, y)
                            && matches!(
                                c.visual,
                                crate::ui_model::ControlVisual::ProseWord { editing: true, .. }
                            )
                    });
                    if !on_editing_word {
                        ctx.state
                            .apply_panel_action(InspectorControlAction::CommitEditSelectedWord);
                        ctx.input_all_selected = false;
                    }
                }

                // Check if click starts a slider, dialog crop/trim/slider, framing drag, pill drag/resize, or ruler drag
                let mut started_direct_drag = false;
                if ctx.state.open_dropdown.is_some() {
                    // Floating dropdown overlay intercepts clicks first (via `hit_test_editor_ui`).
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
                                    let frac = ((x - track_r.x) / track_r.width.max(1.0)).clamp(0.0, 1.0) as f64;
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
                    if !started_direct_drag {
                        for (idx, ctrl) in layout.dialog_controls.iter().enumerate() {
                            if ctrl.kind == PanelControlKind::Slider && ctrl.rect.contains(x, y) {
                                ctx.state.active_drag = Some(ActiveDrag::DialogSlider { index: idx });
                                unsafe { SetCapture(hwnd) };
                                break;
                            }
                        }
                    }
                } else if !ctx.state.app_menu_open {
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
                                let cx = ((x - vp_rect.x) / vp_rect.width.max(1.0))
                                    .clamp(0.05, 0.95) as f64;
                                let cy = ((y - vp_rect.y) / vp_rect.height.max(1.0))
                                    .clamp(0.05, 0.95) as f64;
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
                        }
                    } else if !started_direct_drag {
                        if let Some(pill) = layout
                            .pills
                            .iter()
                            .rev()
                            .find(|p| pill_expanded_hit(p.rect, p.kind, x, y))
                        {
                            let on_clip_badge = pill.kind == TimelinePillKind::Clip
                                && (clip_edit_badge_rect(pill.rect).is_some_and(|b| b.contains(x, y))
                                    || clip_delete_badge_rect(pill.rect, pill.selected)
                                        .is_some_and(|b| b.contains(x, y)));
                            if !on_clip_badge && pill.kind == TimelinePillKind::Clip {
                                if ctx.state.doc.timeline.clips.len() > 1 {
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
                                        None => ActiveDrag::TimelinePillMove {
                                            id: pill.id.clone(),
                                            kind: pill.kind,
                                            anchor_x: x,
                                            orig_start_sec: orig_s,
                                            orig_end_sec: orig_e,
                                        },
                                    };
                                    ctx.drag_undo_snapshot =
                                        Some(("Edit timeline region", ctx.state.doc.clone()));
                                    ctx.state.active_drag = Some(drag);
                                    unsafe { SetCapture(hwnd) };
                                }
                            }
                        } else {
                            for (idx, ctrl) in layout.inspector_controls.iter().enumerate().rev() {
                                if !ctrl.rect.contains(x, y) {
                                    continue;
                                }
                                if ctrl.kind == PanelControlKind::Slider {
                                    ctx.drag_undo_snapshot =
                                        Some(("Adjust setting", ctx.state.doc.clone()));
                                    ctx.state.active_drag = Some(ActiveDrag::Slider { index: idx });
                                    unsafe { SetCapture(hwnd) };
                                    break;
                                }
                                if layout.inspector_body_rect.contains(x, y)
                                    && ctrl.action != InspectorControlAction::None
                                {
                                    if let InspectorControlAction::SelectTranscriptWord(
                                        ref wid,
                                        _,
                                    ) = ctrl.action
                                    {
                                        ctx.state.active_drag =
                                            Some(ActiveDrag::TranscriptProseSelect {
                                                anchor_word_id: wid.clone(),
                                            });
                                        unsafe { SetCapture(hwnd) };
                                    }
                                    break;
                                }
                            }
                        }
                    }
                }

                if !started_direct_drag {
                    if let Some(hit) = hit_test_editor_ui(&ctx.state, &layout, x, y) {
                        handle_ui_hit(hwnd, ctx, hit);
                    }
                }
                // Never block `WM_LBUTTONDOWN` inside a synchronous GPU/FFmpeg render —
                // mark dirty so the unified VSync event loop paints immediately after the message burst!
                ctx.layout_dirty = true;
                ctx.needs_render = true;
                return LRESULT(0);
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
                    ctx.state.reset_to_new_project();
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
                }
                AppMenuAction::OpenProject => {
                    open_project_from_dialog(ctx);
                }
                AppMenuAction::ManageRecordings => {
                    ctx.state.refresh_recordings_entries();
                    ctx.state.dialog = ActiveDialog::ManageRecordings;
                }
                AppMenuAction::SaveProject => {
                    let target = ctx.state.project_path.clone().or_else(|| {
                        rfd::FileDialog::new()
                            .add_filter("OpenScreen Project", &["openscreen"])
                            .save_file()
                    });
                    if let Some(path) = target {
                        if let Ok(json) = serde_json::to_string_pretty(&ctx.state.doc) {
                            if std::fs::write(&path, json).is_ok() {
                                ctx.state.project_path = Some(path);
                                ctx.state.dirty = false;
                                ctx.state.status_banner = Some("Project saved".into());
                            }
                        }
                    }
                }
                AppMenuAction::OpenShortcuts => {
                    ctx.state.dialog = ActiveDialog::Shortcuts;
                    ctx.state.dialog_scroll_y = 0.0;
                    ctx.state.clip_picker_open = false;
                }
                AppMenuAction::OpenSettings => {
                    ctx.state.dialog = ActiveDialog::Settings;
                    ctx.state.dialog_scroll_y = 0.0;
                    ctx.state.settings_provider_detail_open = false;
                    ctx.state.clip_picker_open = false;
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
                AppMenuAction::CheckForUpdates => {
                    let ai_arc = Arc::clone(&ctx.ai_job);
                    ctx.state.status_banner = Some("Checking for updates...".into());
                    std::thread::spawn(move || {
                        let res = crate::settings_store::check_latest_github_release("2.5.0", None);
                        if let Ok(mut j) = ai_arc.lock() {
                            match res {
                                Ok(info) if info.update_available => {
                                    j.pending_update_url = Some(info.release_url);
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
                AppMenuAction::ShowAbout => {
                    ctx.state.dialog = ActiveDialog::About;
                }
                AppMenuAction::SaveDiagnostics => {
                    let msg = write_diagnostics_bundle(&ctx.state);
                    ctx.state.status_banner = Some(msg);
                }
                AppMenuAction::StarOnGithub => {
                    unsafe {
                        let rc = ShellExecuteW(
                            hwnd,
                            w!("open"),
                            w!("https://github.com/getopenscreen/openscreen"),
                            PCWSTR::null(),
                            PCWSTR::null(),
                            SW_SHOWNORMAL,
                        );
                        if (rc.0 as isize) <= 32 {
                            ctx.state.status_banner = Some("Failed to open browser URL".into());
                        } else {
                            ctx.state.status_banner = Some("Opened GitHub repository".into());
                        }
                    }
                }
                AppMenuAction::OpenExport => {
                    ctx.state.dialog = ActiveDialog::Export;
                }
                AppMenuAction::CloseMenu => {}
            }
        }
        UiControlHit::SetMode(m) => {
            ctx.state.mode = m;
            ctx.state.app_menu_open = false;
            if m == EditorWorkspaceMode::Rec {
                let prev_id = ctx
                    .state
                    .rec_sources
                    .get(ctx.state.rec_source_idx)
                    .map(|s| s.id.clone());
                ctx.state.rec_sources = enumerate_capture_sources();
                if let Some(pid) = prev_id {
                    if let Some(pos) = ctx.state.rec_sources.iter().position(|s| s.id == pid) {
                        ctx.state.rec_source_idx = pos;
                    } else if ctx.state.rec_source_idx >= ctx.state.rec_sources.len() {
                        ctx.state.rec_source_idx = 0;
                    }
                }
                if ctx.state.rec_cam_devices.is_empty() || ctx.state.rec_mic_devices.is_empty() {
                    spawn_async_device_refresh(ctx);
                }
            }
            ctx.uia_deferred = true;
        }
        UiControlHit::Undo => {
            if ctx.state.undo().is_some() {
                ctx.gpu.reset_compositor_session();
                spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
            }
        }
        UiControlHit::Redo => {
            if ctx.state.redo().is_some() {
                ctx.gpu.reset_compositor_session();
                spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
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
        UiControlHit::TogglePresetsMenu => {
            ctx.state.presets_menu_open = !ctx.state.presets_menu_open;
            ctx.state.app_menu_open = false;
            ctx.state.open_dropdown = None;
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
            spawn_stt_transcription(ctx, target_asset.as_deref());
        }
        UiControlHit::OpenDialog(dlg) => {
            ctx.state.dialog = dlg;
            ctx.state.dialog_scroll_y = 0.0;
            ctx.state.settings_provider_detail_open = false;
            ctx.state.clip_picker_open = false;
            ctx.state.app_menu_open = false;
            ctx.state.presets_menu_open = false;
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
            ctx.state.help_popover_open = false;
            ctx.state.inspector_scroll_y = 0.0;
            if !had_selection && ctx.state.facet == f {
                ctx.state.inspector_open = !ctx.state.inspector_open;
            } else {
                ctx.state.facet = f;
                ctx.state.inspector_open = true;
            }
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
                    let fmt = ctx.state.export_format.clone();
                    let target = ctx.state.default_export_out.clone().or_else(|| {
                        rfd::FileDialog::new()
                            .add_filter("Video / GIF", &[fmt.as_str(), "mp4", "gif", "mov"])
                            .set_file_name(format!("openscreen-export.{fmt}"))
                            .save_file()
                    });
                    ctx.state.dialog = ActiveDialog::None;
                    if let Some(out_path) = target {
                        #[cfg(feature = "compositor-bridge")]
                        {
                            let (w, h) = openscreen_core::scene::compute_export_dimensions(
                                &ctx.state.doc,
                                &ctx.state.export_quality,
                                Some(&ctx.state.aspect_ratio),
                            );
                            let fps = ctx.state.export_fps;
                            let doc_clone = ctx.state.doc.clone();
                            let job_arc = Arc::clone(&ctx.export_job);
                            ctx.export_cancel.store(false, Ordering::Relaxed);
                            let cancel_flag = Arc::clone(&ctx.export_cancel);
                            ctx.state.export_running = true;
                            if let Ok(mut job) = job_arc.lock() {
                                job.running = true;
                                job.progress_frames = 0;
                                job.last_output_path = None;
                                job.finished_msg = None;
                            }
                            ctx.state.status_banner = Some("Exporting...".into());
                            std::thread::spawn(move || {
                                let res = crate::compositor_bridge::export_project_video_cancellable(
                                    &doc_clone,
                                    &fmt,
                                    w,
                                    h,
                                    fps,
                                    &out_path,
                                    cancel_flag,
                                    |frames| {
                                        if let Ok(mut j) = job_arc.lock() {
                                            j.progress_frames = frames;
                                        }
                                    },
                                );
                                if let Ok(mut j) = job_arc.lock() {
                                    j.running = false;
                                    match res {
                                        Ok(msg) => {
                                            j.last_output_path = Some(out_path);
                                            j.finished_msg = Some(msg);
                                        }
                                        Err(e) => {
                                            j.finished_msg = Some(format!("Export failed: {e:#}"));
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
                }
                InspectorControlAction::CancelExport => {
                    ctx.export_cancel.store(true, Ordering::Relaxed);
                    ctx.state.status_banner = Some("Cancelling export...".into());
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
                    let segs: Vec<(String, String)> = ctx
                        .state
                        .doc
                        .transcript
                        .as_ref()
                        .map(|tr| {
                            if !tr.segments.is_empty() {
                                tr.segments
                                    .iter()
                                    .filter(|s| s.kind == TranscriptSegmentKind::Speech && !s.text.trim().is_empty())
                                    .map(|s| (s.id.clone(), s.text.clone()))
                                    .collect()
                            } else if !tr.words.is_empty() {
                                vec![(
                                    tr.words.first().map(|w| w.segment_id.clone()).unwrap_or_else(|| "seg_0".into()),
                                    tr.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "),
                                )]
                            } else {
                                Vec::new()
                            }
                        })
                        .unwrap_or_default();
                    let asset_id = ctx
                        .state
                        .doc
                        .transcript
                        .as_ref()
                        .map(|t| t.asset_id.clone())
                        .unwrap_or_else(|| "asset_1".into());
                    if segs.is_empty() {
                        ctx.state.status_banner = Some("No transcript segments to translate".into());
                    } else if api_key.is_empty() {
                        ctx.state.status_banner =
                            Some(format!("Configure {} API key in Settings to translate", ctx.state.provider_id));
                    } else {
                        let ai_arc = Arc::clone(&ctx.ai_job);
                        if let Ok(mut j) = ai_arc.lock() {
                            j.running = true;
                        }
                        let provider_id = ctx.state.provider_id.clone();
                        let model = ctx.state.model_id.clone();
                        let base_override = (!ctx.state.llm_base_url.trim().is_empty())
                            .then(|| ctx.state.llm_base_url.trim().to_string());
                        let target_lang = ctx.state.caption_target_lang.clone();
                        ctx.state.status_banner = Some(format!("Translating captions -> {target_lang}..."));
                        std::thread::spawn(move || {
                            let res = crate::transcript_ops::translate_segments_via_llm(
                                &provider_id,
                                &model,
                                base_override.as_deref(),
                                api_key,
                                &target_lang,
                                &segs,
                            );
                            if let Ok(mut j) = ai_arc.lock() {
                                j.running = false;
                                match res {
                                    Ok(map) => {
                                        let count = map.len();
                                        j.pending_caption_translation =
                                            Some((asset_id, target_lang.clone(), map));
                                        j.pending_status =
                                            Some(format!("Translated {count} segments ({target_lang})"));
                                    }
                                    Err(e) => {
                                        j.pending_status = Some(format!("Translate failed: {e:#}"));
                                    }
                                }
                            }
                        });
                    }
                }
                InspectorControlAction::ChatCancelTurn => {
                    ctx.chat_cancel.store(true, Ordering::Relaxed);
                    ctx.state.chat_messages.push("Assistant: [Cancelled by user]".into());
                    ctx.state.status_banner = Some("Cancelled AI turn".into());
                }
                InspectorControlAction::RefreshLlmModels => {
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
                    .map(|s| s.expose().to_string());
                    let provider_id = ctx.state.provider_id.clone();
                    let base_override = (!ctx.state.llm_base_url.trim().is_empty())
                        .then(|| ctx.state.llm_base_url.trim().to_string());
                    let ai_arc = Arc::clone(&ctx.ai_job);
                    ctx.state.settings_status_line = "Fetching models...".into();
                    std::thread::spawn(move || {
                        let models = crate::chat_store::list_provider_models(
                            &provider_id,
                            base_override.as_deref(),
                            api_key.as_deref(),
                        );
                        let count = models.len();
                        if let Ok(mut j) = ai_arc.lock() {
                            j.pending_llm_models = Some(models);
                            j.pending_settings_status = Some(format!("Loaded {count} models for `{provider_id}`"));
                        }
                    });
                }
                InspectorControlAction::SaveLlmApiKey => {
                    let draft = ctx.state.settings_api_key_draft.trim().to_string();
                    if draft.is_empty() {
                        let msg = "Type or paste an API key first".to_string();
                        ctx.state.settings_status_line = msg.clone();
                        ctx.state.status_banner = Some(msg);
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
                    ctx.state.settings_api_key_draft.clear();
                    ctx.state.refresh_credential_statuses(vault.as_ref());
                    let msg = format!("Cleared key for `{}`", ctx.state.provider_id);
                    ctx.state.settings_status_line = msg.clone();
                    ctx.state.status_banner = Some(msg);
                }
                InspectorControlAction::TestLlmConnection => {
                    let vault = open_native_vault();
                    let env_keys = get_provider_definition(&ctx.state.provider_id)
                        .map(|d| d.env_keys)
                        .unwrap_or(&[]);
                    let api_key = resolve_provider_api_key(vault.as_ref(), &ctx.state.provider_id, env_keys)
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
                                }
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
                    ctx.state.settings_tts_key_draft.clear();
                    ctx.state.refresh_credential_statuses(vault.as_ref());
                    ctx.state.settings_status_line = format!("Cleared {label} key");
                }
                InspectorControlAction::TestTtsVoice | InspectorControlAction::GenerateVoiceover => {
                    spawn_tts_synthesis(ctx);
                }
                InspectorControlAction::ProbeSttRuntime => {
                    let probe = probe_stt_runtime(&ctx.state.settings_dir.join("models"));
                    ctx.state.stt_status = probe.summary.clone();
                    ctx.state.settings_status_line = probe.summary.clone();
                    ctx.state.status_banner = Some(probe.summary);
                }
                InspectorControlAction::TranscribeActiveClip => {
                    spawn_stt_transcription(ctx, None);
                }
                InspectorControlAction::OpenDropdown(kind) => {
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
                    toggle_voiceover_recording(ctx);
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
                    ctx.state.refresh_recordings_entries();
                }
                InspectorControlAction::ManageRecOpen(path) => {
                    if path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("openscreen"))
                    {
                        open_project_file_path(ctx, path);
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
                    ctx.state.rec_sources = enumerate_capture_sources();
                    ctx.state.dialog_scroll_y = 0.0;
                    ctx.state.apply_panel_action(InspectorControlAction::OpenRecordSourcePicker);
                    spawn_async_thumbnail_refresh(ctx);
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::RefreshRecordSources => {
                    ctx.state.rec_sources = enumerate_capture_sources();
                    ctx.state.apply_panel_action(InspectorControlAction::RefreshRecordSources);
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
                    match crate::recordings_store::move_to_recycle_bin(&path) {
                        Ok(()) => {
                            ctx.state.refresh_recordings_entries();
                            ctx.state.status_banner = Some("Moved recording to Recycle Bin".into());
                        }
                        Err(err) => {
                            ctx.state.status_banner = Some(format!("Delete failed: {err:#}"));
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
                    ctx.state.apply_panel_action(other.clone());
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
                    }
                }
            }
        }
        UiControlHit::MediaImport => {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter(
                    "Media",
                    &["mp4", "mov", "webm", "mkv", "avi", "wav", "mp3", "m4a", "flac", "ogg"],
                )
                .pick_file()
            {
                import_media_file_path(ctx, path);
            }
        }
        UiControlHit::MediaSelectAsset(id) => {
            ctx.state.media_selected_asset_id = Some(id);
        }
        UiControlHit::RecAddToCurrentProject => {
            start_wgc_recording(hwnd, ctx, RecTargetMode::AddToCurrentProject, true);
        }
        UiControlHit::RecNewRecording => {
            start_wgc_recording(hwnd, ctx, RecTargetMode::NewProject, true);
        }
        UiControlHit::RecCancel => {
            cancel_countdown(ctx);
            ctx.state.mode = EditorWorkspaceMode::Edit;
        }
        UiControlHit::TimelineTool(tool) => {
            let t_ms = (ctx.state.timeline_sec * 1000.0).max(0.0);
            match tool {
                TimelineToolKind::AutoEnhance => {
                    let has_words = ctx
                        .state
                        .doc
                        .transcript
                        .as_ref()
                        .is_some_and(|t| !t.words.is_empty());
                    if has_words {
                        let prev = ctx.state.doc.clone();
                        let cuts = crate::transcript_ops::cut_silences(&mut ctx.state.doc, 0.75);
                        let mut added_zooms = 0usize;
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
                                    .take(3)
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
                                    added_zooms += 1;
                                }
                            }
                        }
                        if cuts > 0 || added_zooms > 0 {
                            ctx.state.history.push_snapshot("Auto-Enhance", prev);
                            ctx.state.dirty = true;
                            ctx.state.scene_dirty = true;
                        }
                        ctx.state.status_banner = Some(format!(
                            "Auto-Enhance: {cuts} silence cuts, {added_zooms} smart zooms"
                        ));
                    } else {
                        ctx.state.chat_open = true;
                        ctx.state.focused_input = Some(InputFocusTarget::ChatInput);
                        ctx.state.ime.committed =
                            "Auto-enhance this recording: cut silences and add focus zooms.".into();
                        ctx.state.status_banner =
                            Some("Transcribe first or send AI Auto-Enhance prompt".into());
                    }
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
                    let active_clip = ctx.state.active_clip_for_edit().cloned();
                    let clip_id = active_clip.as_ref().map(|c| c.id.clone());
                    let asset_id = active_clip
                        .as_ref()
                        .map(|c| c.asset_id.clone())
                        .or_else(|| ctx.state.doc.assets.first().map(|a| a.id.clone()));
                    if let Err(err) = ctx.state.apply_command(DocumentCommand::TrimClip {
                        asset_id,
                        clip_id,
                        start_sec: ctx.state.timeline_sec,
                        end_sec: ctx.state.timeline_sec + 1.2,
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
                    ctx.state.facet = crate::ui_model::InspectorFacet::Audio;
                    ctx.state.inspector_open = true;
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
                TimelineToolKind::SplitClip => {
                    let t_sec = ctx.state.timeline_sec;
                    if let Some(clip) = ctx
                        .state
                        .doc
                        .timeline
                        .clips
                        .iter()
                        .find(|c| t_sec > c.timeline_start_sec && t_sec < c.timeline_end_sec)
                        .cloned()
                    {
                        if let Err(err) = ctx.state.apply_command(DocumentCommand::SplitClip {
                            clip_id: clip.id,
                            at_timeline_sec: t_sec,
                        }) {
                            eprintln!("[win_shell] SplitClip failed: {err:#}");
                        }
                    }
                }
                TimelineToolKind::ClearTimeline => {
                    let prev = ctx.state.doc.clone();
                    ctx.state.doc.zoom_ranges.clear();
                    ctx.state.doc.annotations.clear();
                    ctx.state.doc.timeline.speed_ranges.clear();
                    ctx.state.doc.timeline.trim_ranges.clear();
                    ctx.state.doc.timeline.mute_ranges.clear();
                    ctx.state.doc.audio_tracks.clear();
                    ctx.state.sync_legacy_speed_regions();
                    ctx.state.selected_id = None;
                    ctx.state.history.push_snapshot("Clear timeline", prev);
                    ctx.state.dirty = true;
                    ctx.state.scene_dirty = true;
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                }
            }
        }
        UiControlHit::SendChat => {
            let prompt = ctx.state.ime.display_text();
            if !prompt.trim().is_empty() {
                ctx.state.ime.committed.clear();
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
                if api_key.is_empty() && !local_url {
                    ctx.state.chat_messages.push(format!(
                        "No API key configured for `{}` (Settings -> AI / LLM).",
                        ctx.state.provider_id
                    ));
                } else {
                    match HttpsTransportConfig::for_provider(
                        &ctx.state.provider_id,
                        api_key,
                        base_override.as_deref(),
                    ) {
                        Ok(cfg) => {
                            let ai_arc = Arc::clone(&ctx.ai_job);
                            ctx.chat_cancel.store(false, Ordering::Relaxed);
                            let cancel_flag = Arc::clone(&ctx.chat_cancel);
                            if let Ok(mut j) = ai_arc.lock() {
                                j.running = true;
                            }
                            let provider_id = ctx.state.provider_id.clone();
                            let model = ctx.state.model_id.clone();
                            let allow_agent_edits = ctx.state.allow_agent_edits;
                            let doc_clone = ctx.state.doc.clone();
                            let hist_clone = ctx.state.chat_history.clone();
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
                                    }
                                    return;
                                }
                                if let Ok(mut j) = ai_arc.lock() {
                                    j.running = false;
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
                        Err(err) => {
                            ctx.state.chat_messages.push(format!("Provider config error: {err:#}"));
                        }
                    }
                }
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
                ctx.state.open_edit_clip(clip_id.as_deref());
            }
        }
        UiControlHit::DeleteClip(clip_id) => {
            if ctx
                .state
                .apply_command(DocumentCommand::DeleteClip { clip_id })
                .is_ok()
            {
                ctx.state.selected_id = None;
                let max_t = edited_timeline_duration_sec(&ctx.state.doc).max(0.0);
                ctx.state.timeline_sec = ctx.state.timeline_sec.clamp(0.0, max_t);
                ctx.state.sync_legacy_speed_regions();
                if ctx.state.doc.timeline.clips.is_empty() {
                    ctx.gpu.reset_compositor_session();
                }
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                ctx.audio_clock.request_seek(ctx.state.timeline_sec);
                ctx.layout_dirty = true;
                ctx.needs_render = true;
            }
        }
        UiControlHit::TimelinePill { id, .. } | UiControlHit::Overlay(id) => {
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
    }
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

fn spawn_tts_synthesis(ctx: &mut EditorWindowCtx) {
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
                    "Missing API key for {label} — configure in Settings -> TTS & HeyGen"
                );
                ctx.state.settings_status_line = msg.clone();
                ctx.state.status_banner = Some(msg);
                return;
            }
        }
    };

    let spoken_text = ctx
        .state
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
        });

    let ai_arc = Arc::clone(&ctx.ai_job);
    if let Ok(mut j) = ai_arc.lock() {
        j.running = true;
    }
    let config_dir = ctx.state.settings_dir.clone();
    let tts_id_owned = tts_id.to_string();
    let label_owned = label.to_string();
    let voice = ctx.state.tts_voice.clone();
    let start_sec = ctx.state.timeline_sec.max(0.0);
    ctx.state.settings_status_line = format!("Synthesizing {label_owned} voiceover...");
    ctx.state.status_banner = Some(format!("Generating {label_owned} voiceover..."));

    std::thread::spawn(move || {
        let res = synthesize_tts_take(&config_dir, &tts_id_owned, &voice, &spoken_text, &api_key);
        if let Ok(mut j) = ai_arc.lock() {
            j.running = false;
            match res {
                Ok(out) => {
                    let dur = out.duration_sec.max(0.5);
                    let asset_id = next_unique_id("tts_asset");
                    let track_id = next_unique_id("voiceover");
                    let path_str = out.file_path.to_string_lossy().into_owned();
                    let asset = AxcutAsset {
                        id: asset_id.clone(),
                        kind: AssetKind::Audio,
                        label: format!("{label_owned} voiceover"),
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
                        id: track_id,
                        track_id: Some("voiceover".into()),
                        start_ms: start_sec * 1000.0,
                        end_ms: (start_sec + dur) * 1000.0,
                        clip_id: None,
                        source_start_sec: Some(0.0),
                        source_end_sec: Some(dur),
                        asset_id,
                        kind: AudioTrackKind::Voiceover,
                        duration_sec: dur,
                        offset_ms: 0,
                        gain_db: 0.0,
                        loop_enabled: false,
                        fade_in_ms: 40,
                        fade_out_ms: 60,
                        end_overflow_ms: None,
                        muted: false,
                        label: format!("{label_owned} voiceover"),
                        origin: RegionOrigin::Agent,
                    };
                    j.pending_audio_track = Some((asset, track));
                    j.pending_settings_status = Some(out.summary.clone());
                    j.pending_status = Some(out.summary);
                }
                Err(err) => {
                    let msg = format!("{label_owned} TTS error: {err:#}");
                    j.pending_settings_status = Some(msg.clone());
                    j.pending_status = Some(msg);
                }
            }
        }
    });
}

fn spawn_stt_transcription(ctx: &mut EditorWindowCtx, target_asset_id: Option<&str>) {
    let models_dir = ctx.state.settings_dir.join("models");
    let probe = probe_stt_runtime(&models_dir);
    let is_transcribable_asset = |a: &AxcutAsset| {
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
    };
    let resolved_asset = target_asset_id
        .and_then(|aid| ctx.state.doc.assets.iter().find(|a| a.id == aid))
        .filter(|a| is_transcribable_asset(a))
        .or_else(|| {
            ctx.state
                .active_clip_for_edit()
                .and_then(|c| ctx.state.doc.assets.iter().find(|a| a.id == c.asset_id))
                .filter(|a| is_transcribable_asset(a))
        })
        .or_else(|| ctx.state.doc.assets.iter().find(|a| is_transcribable_asset(a)))
        .cloned();

    let Some(target_asset) = resolved_asset else {
        let msg = format!("{} (no local clip/WAV file on disk)", probe.summary);
        ctx.state.stt_status = msg.clone();
        ctx.state.settings_status_line = msg.clone();
        ctx.state.status_banner = Some(msg);
        return;
    };
    let source_media = PathBuf::from(&target_asset.original_path);
    let dur_hint_sec = target_asset.duration_sec.unwrap_or(600.0);
    let asset_id = target_asset.id;

    if !crate::transcript_ops::whisper_server_is_up(8788) {
        if let Err(err) =
            crate::transcript_ops::ensure_whisper_server_running(&models_dir, &mut ctx.whisper_child)
        {
            let msg = if probe.ready {
                format!("Whisper launch failed: {err:#}")
            } else {
                format!("{} ({err:#})", probe.summary)
            };
            ctx.state.stt_status = msg.clone();
            ctx.state.settings_status_line = msg.clone();
            ctx.state.status_banner = Some(msg);
            return;
        }
    }

    let ai_arc = Arc::clone(&ctx.ai_job);
    if let Ok(mut j) = ai_arc.lock() {
        j.running = true;
    }
    let stt_lang = ctx.state.stt_language.clone();
    ctx.state.stt_status = "Extracting 16 kHz audio & transcribing via Whisper...".into();
    ctx.state.settings_status_line = ctx.state.stt_status.clone();
    ctx.state.status_banner = Some("Transcribing clip audio via Whisper...".into());

    std::thread::spawn(move || {
        let temp_wav = std::env::temp_dir().join(format!(
            "openscreen_stt_{}_{}.wav",
            std::process::id(),
            unix_millis_now()
        ));
        if let Err(err) = crate::audio_wasapi::extract_media_to_16khz_mono_wav(
            &source_media,
            &temp_wav,
            dur_hint_sec,
        ) {
            let _ = std::fs::remove_file(&temp_wav);
            if let Ok(mut j) = ai_arc.lock() {
                j.running = false;
                let msg = format!("Audio extraction failed: {err:#}");
                j.pending_stt_status = Some(msg.clone());
                j.pending_settings_status = Some(msg.clone());
                j.pending_status = Some(msg);
            }
            return;
        }
        let bytes = std::fs::read(&temp_wav);
        let _ = std::fs::remove_file(&temp_wav);
        let bytes = match bytes {
            Ok(b) => b,
            Err(err) => {
                if let Ok(mut j) = ai_arc.lock() {
                    j.running = false;
                    let msg = format!("Read extracted WAV failed: {err:#}");
                    j.pending_stt_status = Some(msg.clone());
                    j.pending_settings_status = Some(msg);
                }
                return;
            }
        };
        let transport = TcpWhisperTransport::new("127.0.0.1", 8788);
        let lang_opt = (!stt_lang.eq_ignore_ascii_case("auto")).then_some(stt_lang.as_str());
        let res = openscreen_core::stt::SttTransport::infer(
            &transport,
            &bytes,
            "clip.wav",
            lang_opt,
            None,
        );
        if let Ok(mut j) = ai_arc.lock() {
            j.running = false;
            match res {
                Ok(raw) => {
                    let norm = normalize_whisper_inference(
                        source_media,
                        parse_backend(None),
                        raw,
                        None,
                        None,
                        SttTiming::default(),
                    );
                    let mut words = Vec::new();
                    let mut segments = Vec::new();
                    for seg in &norm.segments {
                        let mut word_ids = Vec::with_capacity(seg.words.len());
                        for w in &seg.words {
                            word_ids.push(w.id.clone());
                            words.push(openscreen_core::document::AxcutWord {
                                id: w.id.clone(),
                                segment_id: seg.id.clone(),
                                text: w.text.clone(),
                                start_sec: w.start_sec,
                                end_sec: w.end_sec,
                                original_text: None,
                                source: Some(openscreen_core::document::WordSource::Asr),
                            });
                        }
                        segments.push(AxcutTranscriptSegment {
                            id: seg.id.clone(),
                            kind: TranscriptSegmentKind::Speech,
                            start_sec: seg.start_sec,
                            end_sec: seg.end_sec,
                            text: seg.text.clone(),
                            word_ids,
                        });
                    }
                    let count = words.len();
                    j.pending_transcript = Some(AxcutTranscript {
                        asset_id,
                        language: norm.detected_language.unwrap_or(stt_lang),
                        source_dsl_path: None,
                        source_json_path: None,
                        words,
                        segments,
                    });
                    let msg = format!("Transcribed {count} words");
                    j.pending_stt_status = Some(msg.clone());
                    j.pending_settings_status = Some(msg.clone());
                    j.pending_status = Some(msg);
                }
                Err(err) => {
                    let msg = format!("Whisper error: {err:#}");
                    j.pending_stt_status = Some(msg.clone());
                    j.pending_settings_status = Some(msg.clone());
                    j.pending_status = Some(msg);
                }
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
            .map(|t| (t.start_sec, t.end_sec)),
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
            if let Some(z) = state.doc.zoom_ranges.iter_mut().find(|z| z.id == id) {
                z.start_ms = start_sec * 1000.0;
                z.end_ms = end_sec * 1000.0;
                z.source_start_sec = Some(start_sec);
                z.source_end_sec = Some(end_sec);
                state.dirty = true;
                state.scene_dirty = true;
            }
        }
        TimelinePillKind::Annotation => {
            if let Some(a) = state.doc.annotations.iter_mut().find(|a| a.id == id) {
                a.start_ms = start_sec * 1000.0;
                a.end_ms = end_sec * 1000.0;
                a.source_start_sec = Some(start_sec);
                a.source_end_sec = Some(end_sec);
                state.dirty = true;
                state.scene_dirty = true;
            }
        }
        TimelinePillKind::Trim => {
            if let Some(t) = state.doc.timeline.trim_ranges.iter_mut().find(|t| t.id == id) {
                t.start_sec = start_sec;
                t.end_sec = end_sec;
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
    if ctx.state.rec_countdown_sec > 0 {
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
    if let Some(cam) = ctx.live_cam.take() {
        cam.stop_and_release();
    }
    ctx.mic_meter = None;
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
        "720p" => (1280, 720),
        "max" => (3840, 2160),
        _ => (1920, 1080),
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
                if let Ok(json_bytes) = serde_json::to_vec_pretty(&new_doc) {
                    if let Err(err) =
                        openscreen_core::store::write_file_atomic(&proj_path, &json_bytes)
                    {
                        eprintln!("[win_shell] failed saving {}: {err:#}", proj_path.display());
                    }
                }
                ctx.state.doc = new_doc;
                ctx.state.project_path = Some(proj_path);
                ctx.state.history = openscreen_core::commands::CommandHistory::default();
                ctx.state.sync_cached_fields_from_doc();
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
    let Some(cap) = ctx.capture.take() else {
        return;
    };
    let target_mode = cap.target_mode;
    let launched_from_editor = cap.launched_from_editor;
    if let Some(cs) = cap.cursor_sampler {
        cs.cancel();
    }
    cap.process.cancel();
    ctx.hud.recording = false;
    ctx.hud.paused = false;
    ctx.hud.elapsed_sec = 0.0;
    start_wgc_recording_now(ctx.editor_hwnd, ctx, target_mode, launched_from_editor);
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
                ctx.state.rec_sources = enumerate_capture_sources();
                if ctx.state.rec_source_idx >= ctx.state.rec_sources.len() {
                    ctx.state.rec_source_idx = 0;
                }
                ctx.hud.popover_scroll_y = 0.0;
                ctx.hud.open_popover = HudPopoverKind::SourcePicker {
                    tab: HudSourceTab::Screens,
                    record_after_select: false,
                };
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
                ctx.state.rec_sources = enumerate_capture_sources();
                ctx.hud.popover_scroll_y = 0.0;
                ctx.hud.open_popover = HudPopoverKind::SourcePicker {
                    tab: HudSourceTab::Screens,
                    record_after_select: true,
                };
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
                ctx.state.rec_sources = enumerate_capture_sources();
                if ctx.state.rec_source_idx >= ctx.state.rec_sources.len() {
                    ctx.state.rec_source_idx = 0;
                }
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
                ctx.hud.camera_quality = q.clone();
                ctx.state.rec_camera_quality = q;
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
        g.clock.mute_recording = state.mute_recording;
        g.output_gain_linear = state.output_gain_linear();
        g.voice_enhance_enabled = state.voice_enhance_enabled;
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
            fresh.project_path = Some(path);
            fresh.scene_dirty = true;
            fresh.status_banner = Some(format!("Opened: {}", fresh.doc.project.title));
            ctx.state = fresh;
            ctx.gpu.reset_compositor_session();
            spawn_decode_audio_for_doc(&doc, &ctx.audio);
            sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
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
    let probed = crate::capture::probe_media_metadata(&path);
    let dur = probed
        .as_ref()
        .and_then(|p| p.duration_sec)
        .filter(|d| d.is_finite() && *d > 0.05)
        .unwrap_or(5.0);
    let video = if is_audio_only {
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
    let audio = if is_audio_only || probed.as_ref().is_some_and(|p| p.has_audio) {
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
        let track_id = next_unique_id("audio");
        let start_ms = (ctx.state.timeline_sec.max(0.0)) * 1000.0;
        ctx.state
            .doc
            .audio_tracks
            .push(openscreen_core::document::AxcutAudioTrack {
                id: track_id.clone(),
                track_id: Some("music".into()),
                start_ms,
                end_ms: start_ms + dur * 1000.0,
                clip_id: None,
                source_start_sec: Some(0.0),
                source_end_sec: Some(dur),
                asset_id,
                kind: openscreen_core::document::AudioTrackKind::Music,
                duration_sec: dur,
                offset_ms: 0,
                gain_db: 0.0,
                loop_enabled: false,
                fade_in_ms: 0,
                fade_out_ms: 0,
                end_overflow_ms: None,
                muted: false,
                label: label.clone(),
                origin: RegionOrigin::User,
            });
        ctx.state.selected_id = Some(track_id);
    } else {
        let clip_id = next_unique_id("clip");
        let start_sec = edited_timeline_duration_sec(&ctx.state.doc);
        ctx.state.doc.timeline.clips.push(AxcutClip {
            id: clip_id.clone(),
            asset_id,
            source_start_sec: 0.0,
            source_end_sec: Some(dur),
            timeline_start_sec: start_sec,
            timeline_end_sec: start_sec + dur,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: label.clone(),
            crop_region: None,
            rotation: None,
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
    ctx.layout_dirty = true;
    ctx.needs_render = true;
}

fn toggle_voiceover_recording(ctx: &mut EditorWindowCtx) {
    if let Some(rec) = ctx.voiceover_rec.take() {
        ctx.state.voiceover_recording = false;
        let dir = ctx.state.effective_recordings_dir();
        let out_path = dir.join(format!("{}.wav", next_unique_id("voiceover")));
        match rec.stop_to_wav(&out_path) {
            Ok(dur) => {
                let prev = ctx.state.doc.clone();
                let asset_id = next_unique_id("vo_asset");
                let track_id = next_unique_id("voiceover");
                let start_sec = ctx.state.timeline_sec.max(0.0);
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
                    audio: None,
                    transcription_failure: None,
                    camera_track: None,
                });
                ctx.state.doc.audio_tracks.push(AxcutAudioTrack {
                    id: track_id.clone(),
                    track_id: Some("voiceover".into()),
                    start_ms: start_sec * 1000.0,
                    end_ms: (start_sec + dur) * 1000.0,
                    clip_id: None,
                    source_start_sec: Some(0.0),
                    source_end_sec: Some(dur),
                    asset_id,
                    kind: AudioTrackKind::Voiceover,
                    duration_sec: dur,
                    offset_ms: 0,
                    gain_db: 0.0,
                    loop_enabled: false,
                    fade_in_ms: 25,
                    fade_out_ms: 40,
                    end_overflow_ms: None,
                    muted: false,
                    label: "Mic voiceover".into(),
                    origin: RegionOrigin::System,
                });
                ctx.state.history.push_snapshot("Mic voiceover WAV", prev);
                ctx.state.selected_id = Some(track_id);
                ctx.state.dirty = true;
                ctx.state.scene_dirty = true;
                ctx.state.status_banner = Some(format!("Saved voiceover ({dur:.1}s WAV)"));
                spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
            }
            Err(err) => {
                ctx.state.status_banner = Some(format!("Voiceover save failed: {err:#}"));
            }
        }
    } else {
        let selected_mic_ep = ctx
            .state
            .rec_mic_device_ids
            .get(ctx.state.rec_mic_device_idx)
            .map(String::as_str);
        match crate::audio_wasapi::wasapi::VoiceoverRecorder::start(selected_mic_ep) {
            Ok(rec) => {
                ctx.voiceover_rec = Some(rec);
                ctx.state.voiceover_recording = true;
                ctx.state.status_banner = Some("Recording mic voiceover (press V to stop)...".into());
            }
            Err(err) => {
                ctx.state.status_banner = Some(format!("Mic capture failed: {err:#}"));
            }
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
    let out_path = std::env::temp_dir().join(format!(
        "openscreen-diagnostics-{}.zip",
        next_unique_id("diag")
    ));
    let zip_bytes = crate::recordings_store::build_diagnostics_zip_bytes(state);
    match std::fs::write(&out_path, zip_bytes) {
        Ok(()) => format!("Diagnostics saved: {}", out_path.display()),
        Err(err) => format!("Failed to write diagnostics ZIP: {err}"),
    }
}
