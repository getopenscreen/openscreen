//! Full Win32 application shell (`#[cfg(windows)]`):
//! - Editor window (`WS_OVERLAPPEDWINDOW`) with `DirectComposition` zero-copy presenter,
//!   HiDPI (`GetDpiForWindow`), dynamic `WM_SIZE` resize, Windows 11 dark titlebar (`DWM`),
//!   live mouse hover/drag, UI Automation (`uia.rs`), and `WM_IME_*` composition
//! - Click-through HUD (`WS_EX_TOPMOST | WS_EX_APPWINDOW | WS_EX_NOREDIRECTIONBITMAP`,
//!   `WS_POPUP | WS_MINIMIZEBOX`, dynamic `WS_EX_LAYERED | WS_EX_TRANSPARENT`)
//!   with `SetWindowDisplayAffinity` (`WDA_EXCLUDEFROMCAPTURE` / `OPENSCREEN_DISABLE_CONTENT_PROTECTION=1`)
//! - System Tray (`Shell_NotifyIconW`) & Global Hotkey (`Ctrl+Shift+O` via `RegisterHotKey`)

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND,
    LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWCP_DONOTROUND, DWMWCP_ROUND,
    DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateBitmap, CreateDIBSection, DeleteObject, GetDC, GetMonitorInfoW,
    GetPixel, InvalidateRect, MonitorFromPoint, MonitorFromWindow, ReleaseDC, ScreenToClient,
    BITMAPINFO, BITMAPV5HEADER, BI_BITFIELDS, DIB_RGB_COLORS, HDC, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForWindow, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR, GCS_CURSORPOS,
    GCS_RESULTSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, RegisterHotKey, ReleaseCapture, SetCapture, TrackMouseEvent, UnregisterHotKey,
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_MENU, VK_RETURN,
    VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, ShellExecuteW, Shell_NotifyIconW, HDROP, NIF_ICON,
    NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowExW, GetClientRect, GetCursorPos,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowLongW, GetWindowPlacement, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, IsIconic, IsWindowVisible, IsZoomed, LoadCursorW,
    LoadIconW, LoadImageW, MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SendMessageW, SetCursor,
    SetForegroundWindow, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowLongW, SetWindowPos,
    SendMessageTimeoutW, ShowWindow, SMTO_ABORTIFHUNG,
    SystemParametersInfoW, TrackPopupMenu, TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, GWL_EXSTYLE, HICON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT,
    HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HTTRANSPARENT, HWND_TOPMOST, ICONINFO,
    ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW,
    IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR,
    MA_NOACTIVATE, MF_SEPARATOR, MF_STRING, MINMAXINFO, MSG, MWMO_INPUTAVAILABLE,
    NCCALCSIZE_PARAMS, PM_REMOVE, QS_ALLINPUT, SHOW_WINDOW_CMD, SIZE_MINIMIZED, SIZE_RESTORED,
    SM_CXICON, SM_CXPADDEDBORDER, SM_CXSCREEN,
    SM_CXSIZEFRAME, SM_CXSMICON, SM_CYICON, SM_CYSCREEN, SM_CYSIZEFRAME, SM_CYSMICON,
    SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWMAXIMIZED, SW_SHOWNOACTIVATE,
    SW_SHOWNORMAL, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WINDOWPLACEMENT, WM_APP, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE,
    WM_CONTEXTMENU, WM_COPYDATA, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES,
    WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_GETOBJECT, WM_HOTKEY, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION,
    WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOVE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE,
    WM_NCHITTEST, WM_NULL, WM_PAINT, WM_QUIT, WM_RBUTTONUP, WM_SETCURSOR,
    WM_SETICON, WM_SETTINGCHANGE, WM_SIZE, WM_THEMECHANGED, WM_VSCROLL, WNDCLASSEXW,
    WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_MINIMIZEBOX, WS_OVERLAPPEDWINDOW, WS_POPUP,
};

use openscreen_core::audio_live::{
    first_kept_raw_start_sec, last_kept_raw_end_sec, next_kept_raw_start_for_doc,
};
use openscreen_core::commands::DocumentCommand;
use openscreen_core::document::{
    create_empty_document, AnnotationType, AssetKind, AxcutAsset,
    AxcutAudioTrack, AxcutDocument, AxcutRange, AxcutTranscript,
    AxcutTranscriptSegment, RegionOrigin, TranscriptSegmentKind,
};
use openscreen_core::secrets::{resolve_provider_api_key, SecretString};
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
use crate::theme::{AccessibilityPrefs, ThemeMode};
use crate::win_design::{dwm_border_colorref, query_windows_accessibility_prefs};
use crate::uia::WindowsAccessKitHost;
use crate::ui_model::{
    apply_crop_drag, apply_webcam_crop_drag, build_hud_uia_tree, clip_delete_badge_rect,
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
    PanelControlKind, SttPhase, TimelinePillKind, TimelineToolKind, UiControlHit,
    WallpaperMotionKind, WindowCaptionAction,
};
use crate::vault::{open_native_vault, run_safestorage_migration_to_vault};
use crate::win_gpu::{DirectCompositionPresenter, ZeroCopyGpuPipeline};

const HOTKEY_TOGGLE_ID: i32 = 1;
const HOTKEY_CANCEL_COUNTDOWN_ID: i32 = 2;
const HOTKEY_START_REC_ID: i32 = 3;
const HOTKEY_PAUSE_RESUME_ID: i32 = 4;
const HOTKEY_STOP_REC_ID: i32 = 5;
const HOTKEY_ADD_MARKER_ID: i32 = 6;
const WM_APP_MCP_LIVE: u32 = WM_APP + 42;
const WM_TRAY_ICON: u32 = WM_APP + 101;
const WM_APP_CAPTURE_STOPPED: u32 = WM_APP + 102;
const WM_APP_DEVICES_READY: u32 = WM_APP + 103;
const WM_APP_THUMBS_READY: u32 = WM_APP + 104;
const WM_APP_SOURCES_READY: u32 = WM_APP + 105;
const WM_APP_LIVE_KEYSTROKE: u32 = WM_APP + 106;
const WM_APP_UPDATE_CHECK_DONE: u32 = WM_APP + 107;
const TRAY_UID: u32 = 1;
const COUNTDOWN_W_DIP: f32 = 420.0;
const COUNTDOWN_H_DIP: f32 = 260.0;
const STATUS_PILL_W_DIP: f32 = 420.0;
const STATUS_PILL_H_DIP: f32 = 54.0;

#[allow(clippy::large_enum_variant)]
enum McpLiveRequest {
    Snapshot {
        reply: std::sync::mpsc::SyncSender<Option<crate::mcp_runtime::LiveEditorSnapshot>>,
    },
    Apply {
        expected_revision: u64,
        next_doc: AxcutDocument,
        summary: String,
        reply: std::sync::mpsc::SyncSender<crate::mcp_runtime::LiveApplyResult>,
    },
    ListSources {
        reply: std::sync::mpsc::SyncSender<Result<serde_json::Value, String>>,
    },
    StartRecording {
        request: serde_json::Value,
        reply: std::sync::mpsc::SyncSender<Result<serde_json::Value, String>>,
    },
    StopRecording {
        title: Option<String>,
        reply: std::sync::mpsc::SyncSender<Result<u64, String>>,
    },
}

#[derive(Default)]
struct WinMcpCaptureWait {
    generation: u64,
    in_flight: bool,
    started_at_ms: Option<f64>,
    pending_title: Option<String>,
    last_result: Option<Result<serde_json::Value, String>>,
}

#[derive(Default)]
struct WinMcpCaptureShared {
    active: AtomicBool,
    wait_lock: Mutex<WinMcpCaptureWait>,
    wait_cv: std::sync::Condvar,
}

impl WinMcpCaptureShared {
    fn mark_started(&self, started_at_ms: f64) {
        self.active.store(true, Ordering::Release);
        if let Ok(mut w) = self.wait_lock.lock() {
            w.in_flight = true;
            w.started_at_ms = Some(started_at_ms);
            w.last_result = None;
        }
    }

    fn take_pending_title(&self) -> Option<String> {
        self.wait_lock
            .lock()
            .ok()
            .and_then(|mut w| w.pending_title.take())
    }

    fn started_at_ms(&self) -> f64 {
        self.wait_lock
            .lock()
            .ok()
            .and_then(|w| w.started_at_ms)
            .unwrap_or_else(|| unix_millis_now() as f64)
    }

    fn finish(&self, outcome: Result<serde_json::Value, String>) {
        self.active.store(false, Ordering::Release);
        if let Ok(mut w) = self.wait_lock.lock() {
            w.in_flight = false;
            w.generation = w.generation.wrapping_add(1);
            w.pending_title = None;
            w.last_result = Some(outcome);
            self.wait_cv.notify_all();
        }
    }

    fn wait_until_generation_advances(
        &self,
        from_gen: u64,
        timeout: Duration,
    ) -> anyhow::Result<serde_json::Value> {
        let deadline = Instant::now() + timeout;
        let mut guard = self
            .wait_lock
            .lock()
            .map_err(|_| anyhow::anyhow!("capture wait lock poisoned"))?;
        while guard.generation == from_gen && guard.in_flight {
            let now = Instant::now();
            if now >= deadline {
                anyhow::bail!(
                    "Timed out after {} s waiting for the Windows recording to finish.",
                    timeout.as_secs()
                );
            }
            let (next_guard, wait_res) = self
                .wait_cv
                .wait_timeout(guard, deadline.saturating_duration_since(now))
                .map_err(|_| anyhow::anyhow!("capture wait condvar poisoned"))?;
            guard = next_guard;
            if wait_res.timed_out() && guard.generation == from_gen && guard.in_flight {
                anyhow::bail!(
                    "Timed out after {} s waiting for the Windows recording to finish.",
                    timeout.as_secs()
                );
            }
        }
        match guard.last_result.clone() {
            Some(Ok(val)) => Ok(val),
            Some(Err(msg)) => anyhow::bail!("{msg}"),
            None => anyhow::bail!("Recording ended without producing a project result."),
        }
    }
}

struct WinLiveEditorHost {
    hwnd_raw: std::sync::atomic::AtomicIsize,
    queue: Arc<Mutex<VecDeque<McpLiveRequest>>>,
    capture_shared: Arc<WinMcpCaptureShared>,
}

impl WinLiveEditorHost {
    fn new(
        hwnd: HWND,
        queue: Arc<Mutex<VecDeque<McpLiveRequest>>>,
        capture_shared: Arc<WinMcpCaptureShared>,
    ) -> Self {
        Self {
            hwnd_raw: std::sync::atomic::AtomicIsize::new(hwnd.0 as isize),
            queue,
            capture_shared,
        }
    }

    fn detach(&self) {
        self.hwnd_raw.store(0, Ordering::Release);
        if let Ok(mut q) = self.queue.lock() {
            while let Some(req) = q.pop_front() {
                match req {
                    McpLiveRequest::Snapshot { reply } => {
                        let _ = reply.send(None);
                    }
                    McpLiveRequest::Apply { reply, .. } => {
                        let _ = reply.send(crate::mcp_runtime::LiveApplyResult::NoEditor);
                    }
                    McpLiveRequest::ListSources { reply }
                    | McpLiveRequest::StartRecording { reply, .. } => {
                        let _ = reply.send(Err("OpenScreen desktop window closed.".into()));
                    }
                    McpLiveRequest::StopRecording { reply, .. } => {
                        let _ = reply.send(Err("OpenScreen desktop window closed.".into()));
                    }
                }
            }
        }
        self.capture_shared
            .finish(Err("OpenScreen desktop window closed.".into()));
    }

    fn wake_window(&self) -> bool {
        let raw = self.hwnd_raw.load(Ordering::Acquire);
        if raw == 0 {
            return false;
        }
        unsafe {
            let _ = PostMessageW(
                HWND(raw as *mut std::ffi::c_void),
                WM_APP_MCP_LIVE,
                WPARAM(0),
                LPARAM(0),
            );
        }
        true
    }
}

impl crate::mcp_runtime::LiveEditorHost for WinLiveEditorHost {
    fn snapshot(&self) -> Option<crate::mcp_runtime::LiveEditorSnapshot> {
        if self.hwnd_raw.load(Ordering::Acquire) == 0 {
            return None;
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        {
            let Ok(mut q) = self.queue.lock() else {
                return None;
            };
            q.push_back(McpLiveRequest::Snapshot { reply: tx });
        }
        if !self.wake_window() {
            return None;
        }
        rx.recv_timeout(Duration::from_secs(30)).ok().flatten()
    }

    fn apply(
        &self,
        expected_revision: u64,
        next_doc: AxcutDocument,
        summary: &str,
    ) -> crate::mcp_runtime::LiveApplyResult {
        if self.hwnd_raw.load(Ordering::Acquire) == 0 {
            return crate::mcp_runtime::LiveApplyResult::NoEditor;
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        {
            let Ok(mut q) = self.queue.lock() else {
                return crate::mcp_runtime::LiveApplyResult::Failed(
                    "MCP live queue lock poisoned".into(),
                );
            };
            q.push_back(McpLiveRequest::Apply {
                expected_revision,
                next_doc,
                summary: summary.to_owned(),
                reply: tx,
            });
        }
        if !self.wake_window() {
            return crate::mcp_runtime::LiveApplyResult::NoEditor;
        }
        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(res) => res,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                crate::mcp_runtime::LiveApplyResult::Timeout
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                crate::mcp_runtime::LiveApplyResult::NoEditor
            }
        }
    }
}

impl crate::mcp_runtime::LiveCaptureHost for WinLiveEditorHost {
    fn list_sources(&self) -> anyhow::Result<serde_json::Value> {
        if self.hwnd_raw.load(Ordering::Acquire) == 0 {
            anyhow::bail!("OpenScreen desktop window is not running.");
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        {
            let mut q = self
                .queue
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP live queue lock poisoned"))?;
            q.push_back(McpLiveRequest::ListSources { reply: tx });
        }
        if !self.wake_window() {
            anyhow::bail!("OpenScreen desktop window is not running.");
        }
        rx.recv_timeout(Duration::from_secs(30))
            .map_err(|_| anyhow::anyhow!("Timed out listing Windows capture sources."))?
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    fn start_recording(&self, request: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
        if self.hwnd_raw.load(Ordering::Acquire) == 0 {
            anyhow::bail!("OpenScreen desktop window is not running.");
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        {
            let mut q = self
                .queue
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP live queue lock poisoned"))?;
            q.push_back(McpLiveRequest::StartRecording {
                request: request.clone(),
                reply: tx,
            });
        }
        if !self.wake_window() {
            anyhow::bail!("OpenScreen desktop window is not running.");
        }
        rx.recv_timeout(Duration::from_secs(30))
            .map_err(|_| anyhow::anyhow!("Timed out starting Windows recording."))?
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    fn stop_recording(&self, title: Option<&str>) -> anyhow::Result<serde_json::Value> {
        if self.hwnd_raw.load(Ordering::Acquire) == 0 {
            anyhow::bail!("OpenScreen desktop window is not running.");
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        {
            let mut q = self
                .queue
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP live queue lock poisoned"))?;
            q.push_back(McpLiveRequest::StopRecording {
                title: title.map(ToOwned::to_owned),
                reply: tx,
            });
        }
        if !self.wake_window() {
            anyhow::bail!("OpenScreen desktop window is not running.");
        }
        let gen = rx
            .recv_timeout(Duration::from_secs(30))
            .map_err(|_| anyhow::anyhow!("Timed out requesting Windows recording stop."))?
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        self.capture_shared
            .wait_until_generation_advances(gen, Duration::from_secs(60))
    }

    fn wait_for_recording(&self, timeout_ms: u64) -> anyhow::Result<serde_json::Value> {
        let from_gen = {
            let guard = self
                .capture_shared
                .wait_lock
                .lock()
                .map_err(|_| anyhow::anyhow!("capture wait lock poisoned"))?;
            if !guard.in_flight && !self.capture_shared.active.load(Ordering::Acquire) {
                anyhow::bail!("No recording is in progress.");
            }
            guard.generation
        };
        self.capture_shared
            .wait_until_generation_advances(from_gen, Duration::from_millis(timeout_ms.max(1000)))
    }

    fn is_recording(&self) -> bool {
        self.capture_shared.active.load(Ordering::Acquire)
    }
}

fn handle_mcp_list_sources(ctx: &mut EditorWindowCtx) -> Result<serde_json::Value, String> {
    refresh_hardware_devices(&mut ctx.state);
    let mut displays = Vec::new();
    let mut windows = Vec::new();
    let mut display_index = 0usize;
    for src in &ctx.state.rec_sources {
        if src.source_type == "window" {
            windows.push(serde_json::json!({
                "id": src.id,
                "name": src.label,
                "width": src.width,
                "height": src.height,
            }));
        } else {
            displays.push(serde_json::json!({
                "index": display_index,
                "id": src.id,
                "name": src.label,
                "width": src.width,
                "height": src.height,
                "x": src.x,
                "y": src.y,
                "primary": src.is_primary,
            }));
            display_index += 1;
        }
    }
    let microphones: Vec<String> = ctx
        .state
        .rec_mic_devices
        .iter()
        .zip(ctx.state.rec_mic_device_ids.iter())
        .filter(|(name, id)| {
            !name.trim().is_empty()
                && (!id.is_empty() || !name.to_ascii_lowercase().contains("no microphone"))
        })
        .map(|(name, _)| name.clone())
        .collect();
    let cameras: Vec<String> = ctx
        .state
        .rec_cam_devices
        .iter()
        .zip(ctx.state.rec_cam_device_ids.iter())
        .filter(|(name, id)| {
            !name.trim().is_empty()
                && (!id.is_empty() || !name.to_ascii_lowercase().contains("no camera"))
        })
        .map(|(name, _)| name.clone())
        .collect();
    Ok(serde_json::json!({
        "displays": displays,
        "windows": windows,
        "microphones": microphones,
        "cameras": cameras,
        "microphoneLabelsUnavailable": false,
        "cameraLabelsUnavailable": false,
        "recording": ctx.capture.is_some() || ctx.hud.saving,
    }))
}

fn handle_mcp_start_recording(
    ctx: &mut EditorWindowCtx,
    request: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    if ctx.capture.is_some()
        || ctx.rec_countdown_pending.is_some()
        || ctx.rec_marquee_pending.is_some()
        || ctx.hud.saving
    {
        return Err(
            "A recording is already in progress. Call stopRecording or waitForRecording first."
                .into(),
        );
    }
    refresh_hardware_devices(&mut ctx.state);

    let window_query = request
        .get("window")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let display_idx = request.get("display").and_then(serde_json::Value::as_u64);

    if let Some(q) = window_query {
        let q_lower = q.to_ascii_lowercase();
        let matched = ctx.state.rec_sources.iter().position(|s| {
            s.source_type == "window"
                && (s.id == q || s.label.to_ascii_lowercase().contains(&q_lower))
        });
        let Some(idx) = matched else {
            let avail: Vec<&str> = ctx
                .state
                .rec_sources
                .iter()
                .filter(|s| s.source_type == "window")
                .map(|s| s.label.as_str())
                .take(12)
                .collect();
            return Err(format!(
                "No open window matched \"{q}\". Available windows: {avail:?}"
            ));
        };
        ctx.state.rec_source_idx = idx;
    } else if let Some(d_idx) = display_idx {
        let displays: Vec<usize> = ctx
            .state
            .rec_sources
            .iter()
            .enumerate()
            .filter_map(|(i, s)| (s.source_type != "window").then_some(i))
            .collect();
        let Some(&idx) = displays.get(d_idx as usize) else {
            return Err(format!(
                "Display index {d_idx} is out of range ({} display(s) available). Call listSources first.",
                displays.len()
            ));
        };
        ctx.state.rec_source_idx = idx;
    } else if let Some(primary) = ctx
        .state
        .rec_sources
        .iter()
        .position(|s| s.source_type != "window" && s.is_primary)
        .or_else(|| {
            ctx.state
                .rec_sources
                .iter()
                .position(|s| s.source_type != "window")
        })
    {
        ctx.state.rec_source_idx = primary;
    }

    ctx.state.rec_system_audio = request
        .get("systemAudio")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);

    match request.get("microphone") {
        None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false)) => {
            ctx.state.rec_mic = false;
        }
        Some(serde_json::Value::Bool(true)) => {
            ctx.state.rec_mic = true;
        }
        Some(serde_json::Value::String(q)) => {
            let q_lower = q.trim().to_ascii_lowercase();
            let found = ctx
                .state
                .rec_mic_devices
                .iter()
                .position(|m| m.to_ascii_lowercase().contains(&q_lower));
            let Some(idx) = found else {
                return Err(format!(
                    "No microphone matched \"{q}\". Call listSources to inspect available microphones."
                ));
            };
            ctx.state.rec_mic_device_idx = idx;
            ctx.state.rec_mic = true;
        }
        Some(_) => return Err("`microphone` must be a boolean or device name string.".into()),
    }

    match request.get("camera") {
        None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false)) => {
            ctx.state.rec_camera = false;
        }
        Some(serde_json::Value::Bool(true)) => {
            ctx.state.rec_camera = true;
        }
        Some(serde_json::Value::String(q)) => {
            let q_lower = q.trim().to_ascii_lowercase();
            let found = ctx
                .state
                .rec_cam_devices
                .iter()
                .position(|c| c.to_ascii_lowercase().contains(&q_lower));
            let Some(idx) = found else {
                return Err(format!(
                    "No camera matched \"{q}\". Call listSources to inspect available cameras."
                ));
            };
            ctx.state.rec_cam_device_idx = idx;
            ctx.state.rec_camera = true;
        }
        Some(_) => return Err("`camera` must be a boolean or device name string.".into()),
    }

    ctx.state.rec_editable_cursor = match request
        .get("cursor")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("editable")
    {
        "editable" => true,
        "system" => false,
        other => {
            return Err(format!(
                "Unsupported `cursor` mode \"{other}\"; expected \"editable\" or \"system\"."
            ))
        }
    };

    let selected_label = ctx
        .state
        .rec_sources
        .get(ctx.state.rec_source_idx)
        .map(|s| s.label.clone())
        .unwrap_or_else(|| "Primary Display".into());
    ctx.hud.source_label = selected_label.clone();

    preflight_recording_dir(&ctx.state.effective_recordings_dir())?;
    ctx.state.status_banner = None;
    ctx.hud.status_notice = None;
    start_wgc_recording_inner(ctx.editor_hwnd, ctx, RecTargetMode::NewProject, false, false);
    if ctx.capture.is_none() {
        let msg = ctx
            .state
            .status_banner
            .clone()
            .or_else(|| ctx.hud.status_notice.clone())
            .unwrap_or_else(|| "Failed to start Windows WGC screen capture.".into());
        return Err(msg);
    }
    let started_at = ctx.mcp_capture_shared.started_at_ms();
    Ok(serde_json::json!({
        "recording": true,
        "startedAt": started_at,
        "source": selected_label,
        "systemAudio": ctx.state.rec_system_audio,
        "microphone": ctx.state.rec_mic,
        "camera": ctx.state.rec_camera,
        "cursor": if ctx.state.rec_editable_cursor { "editable" } else { "system" },
    }))
}

fn drain_mcp_live_requests(ctx: &mut EditorWindowCtx) {
    let requests: Vec<McpLiveRequest> = {
        let Ok(mut q) = ctx.mcp_live_queue.lock() else {
            return;
        };
        q.drain(..).collect()
    };
    if requests.is_empty() {
        return;
    }

    for req in requests {
        ctx.state.sync_doc_revision();
        let editor_open = unsafe { IsWindowVisible(ctx.editor_hwnd) }.as_bool()
            && !ctx.state.doc.project.id.trim().is_empty();
        match req {
            McpLiveRequest::Snapshot { reply } => {
                let snap = editor_open.then(|| crate::mcp_runtime::LiveEditorSnapshot {
                    project_id: ctx.state.doc.project.id.clone(),
                    revision: ctx.state.doc_revision,
                    document: ctx.state.doc.clone(),
                });
                let _ = reply.send(snap);
            }
            McpLiveRequest::Apply {
                expected_revision,
                next_doc,
                summary,
                reply,
            } => {
                if !editor_open {
                    let _ = reply.send(crate::mcp_runtime::LiveApplyResult::NoEditor);
                    continue;
                }
                if ctx.state.doc_revision != expected_revision {
                    let _ = reply.send(crate::mcp_runtime::LiveApplyResult::StaleRevision {
                        current_revision: ctx.state.doc_revision,
                    });
                    continue;
                }
                let prev = ctx.state.doc.clone();
                let label = if summary.trim().is_empty() {
                    "MCP Edit".to_string()
                } else {
                    format!("MCP: {summary}")
                };
                ctx.state.history.push_snapshot(label, prev);
                ctx.state.doc = next_doc;
                ctx.state.narration.after_history();
                ctx.state.sync_legacy_speed_regions();
                ctx.state.sync_cached_fields_from_doc();
                ctx.state.avatar_profile =
                    crate::avatar_store::load_avatar_profile(&ctx.state.settings_dir);
                find_silences(ctx);
                ctx.gpu.reset_compositor_session();
                ctx.cam_sidebar_path = None;
                spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                ctx.audio_clock.request_seek(ctx.state.timeline_sec);
                ctx.state.dirty = true;
                ctx.state.scene_dirty = true;
                ctx.state.status_banner = Some(if summary.trim().is_empty() {
                    "Updated via MCP".into()
                } else {
                    format!("Updated via MCP ({summary})")
                });
                ctx.layout_dirty = true;
                ctx.needs_render = true;
                ctx.uia_deferred = true;
                let new_revision = ctx.state.bump_doc_revision();
                unsafe {
                    let _ = InvalidateRect(ctx.editor_hwnd, None, false);
                }
                let _ = reply.send(crate::mcp_runtime::LiveApplyResult::Applied { new_revision });
            }
            McpLiveRequest::ListSources { reply } => {
                let _ = reply.send(handle_mcp_list_sources(ctx));
            }
            McpLiveRequest::StartRecording { request, reply } => {
                let _ = reply.send(handle_mcp_start_recording(ctx, &request));
            }
            McpLiveRequest::StopRecording { title, reply } => {
                if ctx.capture.is_none() && !ctx.hud.saving {
                    let _ = reply.send(Err("No recording is in progress.".into()));
                    continue;
                }
                let gen = {
                    if let Ok(mut w) = ctx.mcp_capture_shared.wait_lock.lock() {
                        w.in_flight = true;
                        if title.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                            w.pending_title = title;
                        }
                        w.generation
                    } else {
                        let _ = reply.send(Err("Capture state lock poisoned.".into()));
                        continue;
                    }
                };
                if ctx.capture.is_some() {
                    finish_wgc_recording(ctx.editor_hwnd, ctx, false);
                }
                let _ = reply.send(Ok(gen));
            }
        }
    }
}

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

/// Hand `path` to the running app of this `hash`. False when no window took it.
fn send_project_to_running_instance(hash: usize, path: &std::path::Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let data = COPYDATASTRUCT {
        dwData: hash,
        cbData: std::mem::size_of_val(wide.as_slice()) as u32,
        lpData: wide.as_ptr() as *mut c_void,
    };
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
        let mut taken = 0usize;
        unsafe {
            SendMessageTimeoutW(
                found,
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(std::ptr::from_ref(&data) as isize),
                SMTO_ABORTIFHUNG,
                5000,
                Some(&mut taken),
            );
        }
        if taken == 1 {
            return true;
        }
        prev = found;
    }
    false
}

/// The project file in a `WM_COPYDATA` sent by `send_project_to_running_instance`.
///
/// # Safety
/// `lparam` must be the one Windows passed with `WM_COPYDATA`.
unsafe fn received_project_path(hash: usize, lparam: LPARAM) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let data = unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref() }?;
    if data.dwData != hash || data.lpData.is_null() || data.cbData == 0 {
        return None;
    }
    // The buffer comes from another process: read it as bytes, whatever its alignment.
    let bytes =
        unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
    let wide: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_ne_bytes(*pair))
        .collect();
    Some(PathBuf::from(std::ffi::OsString::from_wide(&wide)))
}

/// Acquire a per-`settings_dir` Windows single-instance mutex (`DEF-6`).
/// Returns `Some(guard)` for the primary instance. When a duplicate process launches, the
/// existing instance opens `project_file`, or comes forward without one, and this is `None`.
pub fn acquire_single_instance(
    settings_dir: &std::path::Path,
    project_file: Option<&std::path::Path>,
) -> Option<SingleInstanceGuard> {
    let hash = settings_dir_instance_hash(settings_dir);
    let mutex_name: Vec<u16> = format!("Local\\OpenScreenNative_{hash:016x}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe { CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) }.ok()?;
    let last_err = unsafe { GetLastError() };
    if last_err == ERROR_ALREADY_EXISTS {
        // The existing app may still be starting, with no window to take the file yet.
        let project_sent = project_file.is_some_and(|path| {
            (0..50).any(|attempt| {
                if attempt > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                send_project_to_running_instance(hash, path)
            })
        });
        let restore_msg = single_instance_restore_msg();
        if restore_msg != 0 && !project_sent {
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

fn content_protection_disabled_by_env() -> bool {
    std::env::var("OPENSCREEN_DISABLE_CONTENT_PROTECTION")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

pub fn apply_hud_content_protection(hwnd: HWND, protect: bool) -> Result<()> {
    let disabled_by_env = content_protection_disabled_by_env();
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

/// Apply subtle Windows 11 Fluent 2 DWM window chrome on the Editor HWND:
/// immersive dark mode, native 8px rounded corners (`DWMWCP_ROUND`), and theme-matched
/// `DWMWA_BORDER_COLOR` (graceful no-op on Windows 10; restores system High Contrast frame).
///
/// NEVER call this on `hud_hwnd` (which must stay `DWMWCP_DONOTROUND` with DirectComposition
/// per-pixel alpha and zero DWM system backdrop).
pub fn apply_dwm_editor_chrome(hwnd: HWND, theme: ThemeMode, prefs: AccessibilityPrefs) {
    apply_dwm_theme(hwnd, theme);
    let corner_pref = DWMWCP_ROUND;
    let border_color = dwm_border_colorref(theme, prefs);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner_pref as *const _) as *const c_void,
            std::mem::size_of_val(&corner_pref) as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border_color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

/// Re-query Windows OS accessibility preferences (`EnableTransparency` + `SPI_GETHIGHCONTRAST`)
/// on `WM_SETTINGCHANGE` / `WM_THEMECHANGED` and trigger repaints if changed.
fn refresh_windows_accessibility(ctx: &mut EditorWindowCtx, force_repaint: bool) {
    let prefs = query_windows_accessibility_prefs();
    let changed = prefs != ctx.state.accessibility || prefs != ctx.hud.accessibility;
    if changed || force_repaint {
        ctx.state.accessibility = prefs;
        ctx.hud.accessibility = prefs;
        apply_dwm_editor_chrome(ctx.editor_hwnd, ctx.state.theme, prefs);
        ctx.state.scene_dirty = true;
        ctx.needs_render = true;
        ctx.hud_needs_paint = true;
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

fn default_hud_source_label(locale: &str) -> String {
    crate::ui_model::cached_locale_bundle(locale)
        .get("launch.sourceSelector.defaultSourceName", "Screen")
        .to_string()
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

fn sync_hud_locale_and_persist(ctx: &mut EditorWindowCtx, code: &str) {
    ctx.state.set_locale(code);
    ctx.hud.set_locale(&ctx.state.locale);
    ctx.hud_needs_paint = true;
    ctx.needs_render = true;
    about_window::sync_about_window_locale(ctx);
    update_dialog::sync_update_dialog_locale(ctx);
    persist_editor_settings(&ctx.state);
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
/// `public/rec-button.png` while recording) at DPI-exact `SM_CXSMICON` size (`#248`),
/// falling back to the embedded resource ID `1` `.ico` (`build.rs`) if PNG decoding fails.
pub(crate) fn create_tray_icon(recording: bool) -> HICON {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64) as u32;
    let bytes = if recording {
        OFFICIAL_REC_TRAY_PNG
    } else {
        OFFICIAL_APP_ICON_PNG
    };
    create_hicon_from_png_bytes(bytes, size).unwrap_or_else(|_| unsafe {
        let res_id = PCWSTR(std::ptr::without_provenance::<u16>(1));
        GetModuleHandleW(None)
            .ok()
            .and_then(|h| LoadIconW(h, res_id).ok())
            .unwrap_or_default()
    })
}

/// Suppresses the single `WM_CHAR` that `TranslateMessage` synthesizes immediately after a
/// `WM_KEYDOWN` shortcut opens/focuses an editor surface (such as `V` opening Transcript, `P2-8`).
#[derive(Debug, Default)]
pub(crate) struct CharSuppressor {
    pending: bool,
}

impl CharSuppressor {
    pub(crate) fn on_keydown(&mut self) {
        self.pending = false;
    }

    pub(crate) fn suppress_next(&mut self) {
        self.pending = true;
    }

    pub(crate) fn take_wm_char(&mut self) -> bool {
        std::mem::take(&mut self.pending)
    }
}

fn monitor_work_area_and_id_at_cursor() -> (i64, (f32, f32, f32, f32), f32) {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !hmon.is_invalid() && GetMonitorInfoW(hmon, &mut mi).as_bool() {
                let mut dpi_x = 96u32;
                let mut dpi_y = 96u32;
                let scale = if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y)
                    .is_ok()
                    && dpi_x >= 96
                {
                    dpi_x as f32 / 96.0
                } else {
                    1.0
                };
                let r = mi.rcWork;
                return (
                    hmon.0 as isize as i64,
                    (
                        r.left as f32,
                        r.top as f32,
                        (r.right - r.left).max(320) as f32,
                        (r.bottom - r.top).max(240) as f32,
                    ),
                    scale,
                );
            }
        }
    }
    (0, primary_work_area(), 1.0)
}

fn hud_current_monitor_id(hwnd: HWND) -> Option<i64> {
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_invalid() {
        None
    } else {
        Some(hmon.0 as isize as i64)
    }
}

fn move_hud_to_cursor_display(ctx: &mut EditorWindowCtx) {
    let is_dragging = ctx.hud_drag.is_some();
    let is_minimized = unsafe { IsIconic(ctx.hud_hwnd) }.as_bool();
    let cur_mon = hud_current_monitor_id(ctx.hud_hwnd).unwrap_or(-1);
    let (target_mon, (wx, wy, ww, wh), target_scale) = monitor_work_area_and_id_at_cursor();
    if !openscreen_app::hud_bounds::should_move_hud_to_cursor_display(
        cur_mon,
        target_mon,
        is_dragging,
        is_minimized,
        false,
    ) {
        return;
    }
    let scale = target_scale.max(1.0);
    ctx.hud
        .move_to_work_area(wx / scale, wy / scale, ww / scale, wh / scale);
    let px_x = (ctx.hud.bounds.x * scale).round() as i32;
    let px_y = (ctx.hud.bounds.y * scale).round() as i32;
    let px_w = (ctx.hud.bounds.width * scale).round().max(2.0) as i32;
    let px_h = (ctx.hud.bounds.height * scale).round().max(2.0) as i32;
    unsafe {
        let _ = SetWindowPos(
            ctx.hud_hwnd,
            HWND_TOPMOST,
            px_x,
            px_y,
            px_w,
            px_h,
            SWP_NOACTIVATE,
        );
    }
    if (px_w as u32) != ctx.hud_presenter.width || (px_h as u32) != ctx.hud_presenter.height {
        let _ = ctx
            .hud_presenter
            .resize(&ctx.gpu, (px_w as u32).max(2), (px_h as u32).max(2));
    }
    sync_hud_popover(ctx);
    ctx.hud_needs_paint = true;
}

fn global_hotkey_id_for_action(act: crate::shortcuts_store::ShortcutActionId) -> Option<i32> {
    use crate::shortcuts_store::ShortcutActionId as A;
    match act {
        A::ToggleRecording => Some(HOTKEY_TOGGLE_ID),
        A::StartRecording => Some(HOTKEY_START_REC_ID),
        A::PauseResumeRecording => Some(HOTKEY_PAUSE_RESUME_ID),
        A::StopRecording => Some(HOTKEY_STOP_REC_ID),
        A::AddMarker => Some(HOTKEY_ADD_MARKER_ID),
        _ => None,
    }
}

fn unregister_all_global_hotkeys(editor_hwnd: HWND) {
    unsafe {
        for id in [
            HOTKEY_TOGGLE_ID,
            HOTKEY_START_REC_ID,
            HOTKEY_PAUSE_RESUME_ID,
            HOTKEY_STOP_REC_ID,
            HOTKEY_ADD_MARKER_ID,
        ] {
            let _ = UnregisterHotKey(editor_hwnd, id);
        }
    }
}

fn register_all_global_hotkeys(
    editor_hwnd: HWND,
    shortcuts: &crate::shortcuts_store::ShortcutMap,
) -> Vec<String> {
    unregister_all_global_hotkeys(editor_hwnd);
    let mut failed = Vec::new();
    for &act in crate::shortcuts_store::ShortcutActionId::global_actions() {
        let Some(hk_id) = global_hotkey_id_for_action(act) else {
            continue;
        };
        let b = shortcuts.binding_for(act);
        if !b.is_valid_global_binding() {
            continue;
        }
        let mut mods = HOT_KEY_MODIFIERS(0);
        if b.ctrl {
            mods |= MOD_CONTROL;
        }
        if b.shift {
            mods |= MOD_SHIFT;
        }
        if b.alt {
            mods |= MOD_ALT;
        }
        if unsafe { RegisterHotKey(editor_hwnd, hk_id, mods, u32::from(b.vk)) }.is_err() {
            failed.push(format!("{} ({})", act.label(), b.format_keycap()));
        }
    }
    failed
}

fn show_status_pill(
    ctx: &mut EditorWindowCtx,
    message: &str,
    shortcut_badge: Option<&str>,
    accent: &str,
    duration_ms: u64,
) {
    let (_mon, (wx, wy, ww, wh), scale) = monitor_work_area_and_id_at_cursor();
    let sc = scale.max(1.0);
    let px_w = (STATUS_PILL_W_DIP * sc).round().max(120.0) as i32;
    let px_h = (STATUS_PILL_H_DIP * sc).round().max(32.0) as i32;
    let px_x = (wx + (ww - px_w as f32) * 0.5).round() as i32;
    let px_y = (wy + 28.0 * sc).min(wy + wh - px_h as f32 - 16.0).round() as i32;
    unsafe {
        let _ = SetWindowPos(
            ctx.status_pill_hwnd,
            HWND_TOPMOST,
            px_x,
            px_y,
            px_w,
            px_h,
            SWP_NOACTIVATE,
        );
    }
    if (px_w as u32) != ctx.status_pill_presenter.width
        || (px_h as u32) != ctx.status_pill_presenter.height
    {
        let _ = ctx
            .status_pill_presenter
            .resize(&ctx.gpu, (px_w as u32).max(2), (px_h as u32).max(2));
    }
    let dpi = window_dpi(ctx.status_pill_hwnd);
    if let Err(err) = ctx.gpu.render_status_pill_to_presenter(
        &ctx.status_pill_presenter,
        message,
        shortcut_badge,
        accent,
        &ctx.state.locale,
        dpi,
    ) {
        eprintln!("[win_shell] render_status_pill_to_presenter failed: {err:#}");
    }
    unsafe {
        let _ = ShowWindow(ctx.status_pill_hwnd, SW_SHOWNOACTIVATE);
    }
    ctx.status_pill_expires_at = Some(Instant::now() + Duration::from_millis(duration_ms.max(400)));
}

fn show_hotkey_notice_toast(
    ctx: &mut EditorWindowCtx,
    kind: openscreen_app::hud_bounds::HotkeyNoticeKind,
    action: Option<crate::shortcuts_store::ShortcutActionId>,
) {
    let badge = action.map(|a| ctx.state.shortcuts.binding_for(a).format_keycap());
    let payload = openscreen_app::hud_bounds::build_hotkey_notice(
        kind,
        badge.as_deref(),
        &ctx.state.locale,
    );
    show_status_pill(
        ctx,
        &payload.message,
        payload.shortcut_label.as_deref(),
        &payload.accent,
        payload.duration_ms,
    );
}

fn add_live_recording_marker(
    ctx: &mut EditorWindowCtx,
    from_hotkey: bool,
) {
    let Some(cap) = ctx.capture.as_ref() else {
        return;
    };
    let elapsed_ms = cap.process.active_elapsed_sec() * 1000.0;
    let paused = ctx.hud.paused || cap.process.is_paused();
    if let Some(count) = ctx.marker_session.stamp(
        elapsed_ms,
        true,
        paused,
        ctx.hud.saving,
        false,
        None,
    ) {
        ctx.hud.marker_count = count;
        ctx.hud_needs_paint = true;
        show_hotkey_notice_toast(
            ctx,
            openscreen_app::hud_bounds::HotkeyNoticeKind::MarkerAdded { count },
            from_hotkey.then_some(crate::shortcuts_store::ShortcutActionId::AddMarker),
        );
    }
}

fn hud_monitor_work_area(hwnd: HWND) -> (f32, crate::ui_model::RectF) {
    let scale = (window_dpi(hwnd) / 96.0).max(1.0);
    let work = unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !hmon.is_invalid() && GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let r = mi.rcWork;
            crate::ui_model::RectF {
                x: r.left as f32 / scale,
                y: r.top as f32 / scale,
                width: (r.right - r.left).max(320) as f32 / scale,
                height: (r.bottom - r.top).max(240) as f32 / scale,
            }
        } else {
            let (wx, wy, ww, wh) = primary_work_area();
            crate::ui_model::RectF {
                x: wx / scale,
                y: wy / scale,
                width: ww / scale,
                height: wh / scale,
            }
        }
    };
    (scale, work)
}

fn sync_hud_window_pos(hwnd: HWND, hud: &HudPilotState, scale: f32) {
    let px_x = (hud.bounds.x * scale).round() as i32;
    let px_y = (hud.bounds.y * scale).round() as i32;
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            px_x,
            px_y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn clamp_hud_window_to_monitor(hwnd: HWND, hud: &mut HudPilotState) {
    let (scale, work) = hud_monitor_work_area(hwnd);
    let (dx, dy) = hud.clamp_bar_to_work_area(work, 8.0);
    let moved = dx.abs() > 0.01 || dy.abs() > 0.01;
    let prev_bx = hud.bounds.x;
    let prev_by = hud.bounds.y;
    hud.reanchor_canvas_in_work_area(work);
    if moved || (hud.bounds.x - prev_bx).abs() > 0.01 || (hud.bounds.y - prev_by).abs() > 0.01 {
        sync_hud_window_pos(hwnd, hud, scale);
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

/// Keep the title bar and every edge reachable, including after a resolution change.
fn editor_open_bounds(
    work: (f32,f32,f32,f32),
    preferred: (i32,i32),
    saved: Option<crate::settings_store::EditorWindowBounds>,
) -> (i32,i32,i32,i32,bool) {
    let (left,top)=(work.0 as i32,work.1 as i32);
    let (width,height)=((work.2 as i32).max(1),(work.3 as i32).max(1));
    let (x,y,w,h,maximized)=saved.map_or(
        (left+60,top+40,preferred.0,preferred.1,false),
        |s|(s.x,s.y,s.width,s.height,s.maximized)
    );
    let w=w.max(640).min(width);
    let h=h.max(480).min(height);
    (x.clamp(left,left+width-w),y.clamp(top,top+height-h),w,h,maximized)
}

#[test]
fn editor_stays_inside_small_or_resized_work_area() {
    let work=(0.,0.,1024.,720.);
    assert_eq!(editor_open_bounds(work,(1440,900),None),(0,0,1024,720,false));
    let old=crate::settings_store::EditorWindowBounds{x:1400,y:-70,width:900,height:650,maximized:true};
    assert_eq!(editor_open_bounds((24.,30.,1024.,720.),(1440,900),Some(old)),(148,30,900,650,true));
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
    let scale = (window_dpi(hwnd) / 96.0).max(1.0);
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
        NativeCursorKind::Cross => IDC_CROSS,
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
    destination: openscreen_app::sharing::ExportDestination,
    fingerprint: Option<openscreen_app::sharing::ExportRenderFingerprint>,
    progress_frames: u64,
    total_frames: u64,
    started_at: Option<Instant>,
    elapsed_sec: f64,
    video_duration_s: f64,
    output_bytes: u64,
    used_cpu_fallback: bool,
    saved_with_credit: bool,
    cancelled: bool,
    last_output_path: Option<PathBuf>,
    finished_msg: Option<String>,
    error_msg: Option<String>,
}

#[derive(Default)]
struct ShareJobState {
    running: bool,
    phase: crate::ui_model::SharePhase,
    provider: Option<openscreen_app::sharing::ShareProvider>,
    uploaded_bytes: u64,
    total_bytes: u64,
    finished_url: Option<String>,
    error_msg: Option<String>,
    cancelled: bool,
}

/// Put a real file object (`CF_HDROP`) onto the Windows clipboard so `Ctrl+V` pastes the actual
/// MP4/GIF file directly into Slack, Discord, Teams, GitHub Issues, Mail, or Explorer.
fn start_google_share_job(
    ctx: &mut EditorWindowCtx,
    provider: openscreen_app::sharing::ShareProvider,
) {
    use crate::ui_model::SharePhase;
    let fr = ctx.state.locale.starts_with("fr");
    if ctx.state.share_is_busy() {
        return;
    }
    let Some(path) = ctx.state.export_last_output_path.clone() else {
        ctx.state.status_banner = Some("No exported file to share".into());
        return;
    };
    if openscreen_app::sharing::resolve_google_oauth_client(&ctx.state.settings_dir).is_none() {
        let msg = if fr {
            "Build dev : cliquez sur « Importer JSON OAuth… » pour charger votre fichier Desktop Google Cloud (pré-inclus en release)."
                .to_string()
        } else {
            "Dev build: click \"Import OAuth JSON…\" to load your Google Cloud Desktop JSON (pre-bundled in official releases)."
                .to_string()
        };
        ctx.state.share_phase = SharePhase::Error;
        ctx.state.share_provider = Some(provider);
        ctx.state.share_oauth_missing = true;
        ctx.state.share_error_message = Some(msg.clone());
        ctx.state.status_banner = Some(msg);
        ctx.layout_dirty = true;
        ctx.needs_render = true;
        return;
    }

    let title = if ctx.state.doc.project.title.trim().is_empty() {
        "OpenScreen Recording".to_string()
    } else {
        ctx.state.doc.project.title.clone()
    };
    let description = openscreen_app::sharing::build_youtube_description(&ctx.state.doc);
    let req = openscreen_app::sharing::ShareRequest::for_file(provider, path, title, description);
    let config_dir = ctx.state.settings_dir.clone();
    let job_arc = Arc::clone(&ctx.share_job);
    ctx.share_cancel.store(false, Ordering::Release);
    let cancel_flag = Arc::clone(&ctx.share_cancel);

    ctx.state.share_phase = SharePhase::Uploading;
    ctx.state.share_provider = Some(provider);
    ctx.state.share_oauth_missing = false;
    ctx.state.share_uploaded_bytes = 0;
    ctx.state.share_total_bytes = 0;
    ctx.state.share_url = None;
    ctx.state.share_error_message = None;
    ctx.layout_dirty = true;
    ctx.needs_render = true;

    if let Ok(mut sj) = job_arc.lock() {
        sj.running = true;
        sj.phase = SharePhase::Uploading;
        sj.provider = Some(provider);
        sj.uploaded_bytes = 0;
        sj.total_bytes = 0;
        sj.finished_url = None;
        sj.error_msg = None;
        sj.cancelled = false;
    }

    std::thread::spawn(move || {
        let vault = open_native_vault();
        let endpoints = openscreen_app::sharing::ShareEndpoints::from_env();
        let job_cb = Arc::clone(&job_arc);
        let res = openscreen_app::sharing::publish_export(
            &config_dir,
            vault.as_ref(),
            &req,
            &endpoints,
            openscreen_app::sharing::open_url_in_system_browser,
            &cancel_flag,
            move |prog| {
                if let Ok(mut sj) = job_cb.lock() {
                    match prog {
                        openscreen_app::sharing::ShareProgress::Authorizing => {
                            sj.phase = SharePhase::Authorizing;
                        }
                        openscreen_app::sharing::ShareProgress::Initiating
                        | openscreen_app::sharing::ShareProgress::Finalizing => {
                            sj.phase = SharePhase::Uploading;
                        }
                        openscreen_app::sharing::ShareProgress::Uploading {
                            uploaded_bytes,
                            total_bytes,
                        } => {
                            sj.phase = SharePhase::Uploading;
                            sj.uploaded_bytes = uploaded_bytes;
                            sj.total_bytes = total_bytes;
                        }
                    }
                }
            },
        );
        if let Ok(mut sj) = job_arc.lock() {
            match res {
                Ok(outcome) => {
                    sj.finished_url = Some(outcome.url);
                }
                Err(_) if cancel_flag.load(Ordering::Acquire) => {
                    sj.cancelled = true;
                }
                Err(err) => {
                    sj.error_msg = Some(format!("{err:#}"));
                }
            }
        }
    });
}

fn copy_file_to_windows_clipboard(path: &Path) -> Result<()> {
    use windows::Win32::Foundation::{GlobalFree, BOOL, HANDLE, POINT};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
    };
    use windows::Win32::UI::Shell::DROPFILES;

    const CF_HDROP_FORMAT: u32 = 15;

    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    // Strip extended-length `\\?\` prefix so Explorer/Slack/Chromium accept the path cleanly.
    let raw = abs.to_string_lossy();
    let clean: std::borrow::Cow<'_, str> = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        std::borrow::Cow::Owned(format!(r"\\{unc}"))
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        std::borrow::Cow::Borrowed(stripped)
    } else {
        std::borrow::Cow::Borrowed(raw.as_ref())
    };
    let mut wide: Vec<u16> = clean.encode_utf16().collect();
    wide.push(0); // path NUL terminator
    wide.push(0); // double-NUL end of file list

    let header_size = std::mem::size_of::<DROPFILES>();
    let total_bytes = header_size + wide.len() * std::mem::size_of::<u16>();

    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes)
            .map_err(|e| anyhow::anyhow!("GlobalAlloc failed for clipboard file: {e}"))?;
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(hmem);
            anyhow::bail!("GlobalLock failed for clipboard file");
        }
        let df = DROPFILES {
            pFiles: header_size as u32,
            pt: POINT { x: 0, y: 0 },
            fNC: BOOL(0),
            fWide: BOOL(1),
        };
        std::ptr::write(ptr.cast::<DROPFILES>(), df);
        std::ptr::copy_nonoverlapping(
            wide.as_ptr(),
            ptr.cast::<u8>().add(header_size).cast::<u16>(),
            wide.len(),
        );
        let _ = GlobalUnlock(hmem);

        if let Err(err) = OpenClipboard(HWND::default()) {
            let _ = GlobalFree(hmem);
            anyhow::bail!("OpenClipboard failed: {err}");
        }
        let res = (|| -> Result<()> {
            EmptyClipboard().map_err(|e| anyhow::anyhow!("EmptyClipboard failed: {e}"))?;
            SetClipboardData(CF_HDROP_FORMAT, HANDLE(hmem.0))
                .map_err(|e| anyhow::anyhow!("SetClipboardData(CF_HDROP) failed: {e}"))?;
            Ok(())
        })();
        let _ = CloseClipboard();
        if res.is_err() {
            let _ = GlobalFree(hmem);
        }
        res
    }
}

#[derive(Default)]
struct SttJobState {
    running: bool,
    phase: SttPhase,
    progress_pct: f32,
    progress_label: String,
    backend_label: String,
    models_disk_bytes: Option<u64>,
    pending_transcript: Option<(String, Option<String>, AxcutTranscript)>,
    /// The project, and where the voice is in its recordings.
    pending_voice: Option<(String, openscreen_core::stt::Voices)>,
    pending_status: Option<String>,
    pending_stt_status: Option<String>,
    pending_settings_status: Option<String>,
    pending_error: Option<String>,
    pending_auto_enable_auto_transcribe: bool,
    finished: bool,
}

#[derive(Default)]
struct AsyncAiJobState {
    running: bool,
    pending_status: Option<String>,
    pending_settings_status: Option<String>,
    pending_stt_status: Option<String>,
    pending_acp_connect:
        Option<(u64, String, Result<crate::acp_runtime::AcpConnectOutcome, String>)>,
    pending_acp_detection: Option<crate::acp_runtime::AcpDetectionSnapshot>,
    pending_acp_registry: Option<Result<Vec<openscreen_acp::RegistryAgentSpec>, String>>,
    pending_acp_opencode_install: Option<Result<PathBuf, String>>,
    pending_acp_send_error: Option<String>,
    pending_transcript: Option<AxcutTranscript>,
    pending_audio_track: Option<(AxcutAsset, AxcutAudioTrack)>,
    pending_caption_translation: Option<(String, String, BTreeMap<String, String>)>,
    pending_caption_translations: Vec<(String, String, BTreeMap<String, String>)>,
    pending_caption_error: Option<String>,
    caption_translating_done: bool,
    pending_update_url: Option<String>,
    pending_update_version: Option<String>,
    pending_update_staged_path: Option<PathBuf>,
    pending_update_sha256: Option<String>,
    pending_update_dialog_state: Option<update_dialog::UpdateDialogState>,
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
        clip_media_path: String,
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
    aec_reference_only: bool,
    echo_cancellation_pre_enabled: bool,
}

struct CompletedCaptureStop {
    stop_res: Result<WgcStopResult, String>,
    cursor_path: Option<PathBuf>,
    elapsed: f64,
    target_mode: RecTargetMode,
    launched_from_editor: bool,
    /// Stopped by Restart: a new take replaces this one.
    restart: bool,
    aec_reference_only: bool,
    echo_cancellation_pre_enabled: bool,
}

type DeviceRefreshPayload = (Vec<MediaDeviceOption>, Vec<MediaDeviceOption>);

mod about_window;
mod avatar_video;
mod narration_generate;
mod narration_input;
mod narration_mic;
mod notes_window;
mod update_dialog;

/// Minimum interval between export progress modal repaints (~10 Hz, `EXP-P0-1`).
pub(crate) const EXPORT_PROGRESS_REPAINT_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ExportProgressPollDecision {
    pub should_repaint: bool,
    pub layout_changed: bool,
}

/// Coordinates live preview pause & ~10 Hz progress modal repaint throttling while Export runs (`EXP-P0-1`).
#[derive(Default)]
pub(crate) struct ExportPreviewCoordinator {
    preview_paused: bool,
    was_playing_before_export: bool,
    last_progress_repaint: Option<Instant>,
    last_painted_phase: Option<ExportPhase>,
    last_painted_used_cpu: Option<bool>,
    last_painted_frame: u64,
}

impl ExportPreviewCoordinator {
    #[cfg(any(test, feature = "compositor-bridge"))]
    pub(crate) fn begin_export(&mut self, was_playing: bool, now: Instant) {
        self.preview_paused = true;
        self.was_playing_before_export = was_playing;
        self.last_progress_repaint = Some(now);
        self.last_painted_phase = None;
        self.last_painted_used_cpu = None;
        self.last_painted_frame = u64::MAX;
    }

    #[cfg(test)]
    pub(crate) fn is_paused(&self) -> bool {
        self.preview_paused
    }

    pub(crate) fn poll_running_progress(
        &mut self,
        phase: ExportPhase,
        frame: u64,
        used_cpu: bool,
        now: Instant,
    ) -> ExportProgressPollDecision {
        let phase_changed = self.last_painted_phase != Some(phase);
        let cpu_changed = self.last_painted_used_cpu != Some(used_cpu);
        if phase_changed || cpu_changed {
            self.last_painted_phase = Some(phase);
            self.last_painted_used_cpu = Some(used_cpu);
            self.last_painted_frame = frame;
            self.last_progress_repaint = Some(now);
            return ExportProgressPollDecision {
                should_repaint: true,
                layout_changed: true,
            };
        }
        let elapsed_ok = self
            .last_progress_repaint
            .is_none_or(|t| now.saturating_duration_since(t) >= EXPORT_PROGRESS_REPAINT_INTERVAL);
        if elapsed_ok {
            self.last_painted_frame = frame;
            self.last_progress_repaint = Some(now);
            ExportProgressPollDecision {
                should_repaint: true,
                layout_changed: false,
            }
        } else {
            ExportProgressPollDecision {
                should_repaint: false,
                layout_changed: false,
            }
        }
    }

    /// End export preview pause and return whether playback should be restored to playing.
    pub(crate) fn end_export(&mut self) -> bool {
        let restore_playing = self.preview_paused && self.was_playing_before_export;
        self.preview_paused = false;
        self.was_playing_before_export = false;
        self.last_progress_repaint = None;
        self.last_painted_phase = None;
        self.last_painted_used_cpu = None;
        self.last_painted_frame = u64::MAX;
        restore_playing
    }
}

/// Returns whether the wallpaper motion animation is active. Animations only run during active
/// playback (driven by `programme_t` for Preview == Export parity); paused/idle editor windows
/// and solid `#hex` colors never advance wall-clock animation or spin the event loop.
pub(crate) fn is_wallpaper_motion_active(state: &EditorPilotState) -> bool {
    state.playing
        && state.mode == EditorWorkspaceMode::Edit
        && state.wallpaper_motion != WallpaperMotionKind::None
        && !state.wallpaper_value.trim().starts_with('#')
        && state.dialog == ActiveDialog::None
}

/// Decides whether the editor event loop should stay active (VSync paced) or block cleanly in
/// `MsgWaitForMultipleObjectsEx` (`WIN-P1-1`: NEVER busy-spin on stationary drag or active export!).
#[allow(clippy::too_many_arguments)]
pub(crate) fn should_spin_editor_event_loop(
    editor_vis: bool,
    needs_render: bool,
    playing: bool,
    clip_reorder_animating: bool,
    scene_dirty: bool,
    has_unrendered_video_frame: bool,
    wallpaper_motion_active: bool,
    export_running: bool,
) -> bool {
    if !editor_vis {
        return false;
    }
    if export_running {
        return needs_render || scene_dirty;
    }
    needs_render
        || playing
        || clip_reorder_animating
        || scene_dirty
        || has_unrendered_video_frame
        || wallpaper_motion_active
}

struct EditorWindowCtx {
    narration_generation: Option<narration_generate::Generation>,
    narration_input: narration_input::Input,
    narration_mic: Option<narration_mic::Mic>,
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
    status_pill_hwnd: HWND,
    status_pill_presenter: DirectCompositionPresenter,
    status_pill_expires_at: Option<Instant>,
    live_keystroke_queue: Arc<Mutex<VecDeque<String>>>,
    marker_session: openscreen_app::hud_bounds::RecordingMarkerSession,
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
    hud_drag: Option<(f32, f32)>,
    hud_last_timer_paint: Instant,
    hud_hover_since: Option<Instant>,
    hud_tip_warm_until: Option<Instant>,
    hud_last_backdrop_sample: Instant,
    cached_layout: Option<(u32, u32, i32, Rc<crate::ui_model::EditorLayout>)>,
    cached_layout_overlays_sec: Option<f64>,
    layout_dirty: bool,
    last_scrub_mouse_instant: Option<Instant>,
    last_auto_scrolled_word_id: Option<String>,
    last_user_inspector_scroll: Option<Instant>,
    telemetry: PerfTelemetry,
    export_job: Arc<Mutex<ExportJobState>>,
    share_job: Arc<Mutex<ShareJobState>>,
    export_preview: ExportPreviewCoordinator,
    stt_job: Arc<Mutex<SttJobState>>,
    ai_job: Arc<Mutex<AsyncAiJobState>>,
    audio_silence_rx: Option<
        std::sync::mpsc::Receiver<(
            String,
            usize,
            openscreen_app::silence_detect::AudioSilenceScanResult,
        )>,
    >,
    current_cursor: NativeCursorKind,
    current_hover_target: Option<u64>,
    editor_tracking_mouse: bool,
    hud_tracking_mouse: bool,
    capture: Option<ActiveWgcCapture>,
    mcp_runtime: crate::mcp_runtime::McpRuntimeController,
    acp_controller: Arc<Mutex<crate::acp_runtime::AcpChatController>>,
    acp_connect_gen: Arc<std::sync::atomic::AtomicU64>,
    mcp_live_host: Arc<WinLiveEditorHost>,
    mcp_live_queue: Arc<Mutex<VecDeque<McpLiveRequest>>>,
    mcp_capture_shared: Arc<WinMcpCaptureShared>,
    whisper_child: Option<std::process::Child>,
    export_cancel: Arc<AtomicBool>,
    share_cancel: Arc<AtomicBool>,
    export_copy_feedback_until: Option<Instant>,
    #[cfg(feature = "compositor-bridge")]
    export_ctrl: Option<openscreen_compositor::export_control::ExportControl>,
    stt_cancel: Arc<AtomicBool>,
    stt_queue: VecDeque<String>,
    tts_cancel: Arc<AtomicBool>,
    avatar_rec: Option<crate::audio_wasapi::wasapi::MicrophoneRecorder>,
    avatar_rec_started: Option<Instant>,
    avatar_video: Option<avatar_video::Capture>,
    avatar_best_frame: Option<crate::camera_preview::LiveCameraFrame>,
    rec_countdown_pending: Option<(RecTargetMode, bool, Instant)>,
    rec_marquee_pending: Option<(RecTargetMode, bool, Instant)>,
    notes_hwnd: Option<HWND>,
    notes_edit_hwnd: Option<HWND>,
    about_hwnd: Option<HWND>,
    about_shared: Arc<Mutex<about_window::AboutSharedState>>,
    update_dialog_hwnd: Option<HWND>,
    update_dialog_shared: Arc<Mutex<update_dialog::UpdateDialogShared>>,
    mic_ctrl: MicMeterController,
    cam_ctrl: CameraPreviewController,
    last_desired_cam: Option<CameraTarget>,
    /// True while `start_native_recording` is handing the camera off to `wgc-capture.exe`
    /// so `WM_SIZE` / `show_or_restore_hud` never re-open the preview camera mid-startup.
    capture_starting: bool,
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
    /// The take Restart replaces, kept until the new one has an image.
    replaced_take: Option<CompletedCaptureStop>,
    /// Coordinates Quit / Close requests while a WGC recording is running or saving (#1785).
    quit_guard: QuitRecordingGuardState,
    /// True once the user explicitly confirmed downloading local STT models in this session (#1733).
    stt_download_confirmed: bool,
    drag_undo_snapshot: Option<(&'static str, AxcutDocument)>,
    input_all_selected: bool,
    last_synth_word_click: Option<(String, f32, f32, Instant)>,
    last_text_dblclk: Option<(InputFocusTarget, Instant)>,
    last_caret_blink_phase: bool,
    restore_instance_msg: u32,
    taskbar_created_msg: u32,
    settings_dir_hash: usize,
    /// A project file another launch asked this app to open.
    received_project: Option<PathBuf>,
    char_suppressor: CharSuppressor,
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
    // Keep an unavailable preference unselected until that camera reappears
    // or the user picks a different one. Index zero is only the initial default.
    state.rec_cam_device_idx = prev_cam_id.as_ref().map_or(0, |id| {
        state
            .rec_cam_device_ids
            .iter()
            .position(|s| s.eq_ignore_ascii_case(id))
            .unwrap_or(state.rec_cam_devices.len())
    });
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

/// True iff a Win32 window is actually on-screen: visible (`IsWindowVisible`) and not minimized
/// (`!IsIconic`). Minimized taskbar windows still report `IsWindowVisible == true` on Windows.
pub(crate) fn is_window_on_screen_state(visible: bool, iconic: bool) -> bool {
    visible && !iconic
}

/// Choose `SW_RESTORE` when a window is minimized (`IsIconic`), otherwise `SW_SHOW`.
pub(crate) fn show_cmd_for_window(iconic: bool) -> SHOW_WINDOW_CMD {
    if iconic {
        SW_RESTORE
    } else {
        SW_SHOW
    }
}

fn is_hud_on_screen(hud_hwnd: HWND) -> bool {
    unsafe {
        is_window_on_screen_state(
            IsWindowVisible(hud_hwnd).as_bool(),
            IsIconic(hud_hwnd).as_bool(),
        )
    }
}

fn show_or_restore_hud(ctx: &mut EditorWindowCtx, move_to_cursor: bool, foreground: bool) {
    unsafe {
        let was_iconic = IsIconic(ctx.hud_hwnd).as_bool();
        if was_iconic {
            let _ = ShowWindow(ctx.hud_hwnd, show_cmd_for_window(true));
            if move_to_cursor {
                move_hud_to_cursor_display(ctx);
            }
        } else {
            if move_to_cursor {
                move_hud_to_cursor_display(ctx);
            }
            let _ = ShowWindow(ctx.hud_hwnd, show_cmd_for_window(false));
        }
        ctx.hud.visible = true;
        ctx.hud_needs_paint = true;
        if foreground {
            let _ = SetForegroundWindow(ctx.hud_hwnd);
        }
    }
    sync_floating_camera_preview(ctx);
    sync_live_camera_stream(ctx);
}

fn sync_floating_camera_preview(ctx: &mut EditorWindowCtx) {
    let hud_vis = is_hud_on_screen(ctx.hud_hwnd);
    let is_recording =
        ctx.capture.is_some() || ctx.capture_starting || ctx.hud.recording || ctx.hud.saving;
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

fn missing_camera_notice(locale: &str) -> &'static str {
    if locale.starts_with("fr") {
        "Caméra indisponible. Sélectionnez une caméra ou désactivez-la."
    } else {
        "Camera unavailable. Select a camera or turn it off."
    }
}

fn camera_unavailable(state: &EditorPilotState) -> bool {
    state.rec_camera && state.rec_cam_device_idx >= state.rec_cam_devices.len()
}

fn sync_live_camera_stream(ctx: &mut EditorWindowCtx) {
    // The device may also have returned during a background refresh. Leave
    // unrelated recording errors visible when dismissing this warning.
    if !camera_unavailable(&ctx.state) {
        let notice = missing_camera_notice(&ctx.state.locale);
        if ctx.hud.status_notice.as_deref() == Some(notice) {
            ctx.hud.status_notice = None;
            ctx.hud_needs_paint = true;
        }
        if ctx.state.status_banner.as_deref() == Some(notice) {
            ctx.state.status_banner = None;
            ctx.needs_render = true;
        }
    }
    // Non-blocking (< 0.01 ms) desired-state dispatch to the serialized background MF actor (`#231`).
    // During active capture, saving, or countdown, release the preview camera immediately.
    let editor_vis = unsafe { IsWindowVisible(ctx.editor_hwnd) }.as_bool();
    let hud_vis = is_hud_on_screen(ctx.hud_hwnd);
    let hud_dev_open = hud_vis && matches!(ctx.hud.open_popover, HudPopoverKind::DeviceSettings);
    let voice_ref_live = editor_vis
        && ctx.state.dialog == ActiveDialog::Settings
        && ctx.state.settings_tab == SettingsTab::VoiceLipSync
        && ctx.state.avatar_capture_recording;
    let want_stream = ctx.capture.is_none()
        && !ctx.capture_starting
        && !ctx.hud.saving
        && ctx.rec_countdown_pending.is_none()
        && ctx.rec_marquee_pending.is_none()
        && ctx.state.rec_cam_device_idx < ctx.state.rec_cam_devices.len()
        && (ctx.cam_preview.visible
            || (editor_vis && ctx.state.mode == EditorWorkspaceMode::Rec && ctx.state.rec_camera)
            || hud_dev_open
            || voice_ref_live);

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
            directshow_clsid: ctx
                .state
                .rec_cam_device_clsids
                .get(ctx.state.rec_cam_device_idx)
                .cloned()
                .unwrap_or_default(),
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

fn target_recording_bounds_px(ctx: &EditorWindowCtx) -> (i32, i32, i32, i32) {
    if let Some(src) = ctx.state.rec_sources.get(ctx.state.rec_source_idx) {
        if src.source_type == "window" {
            if let Ok(raw_hwnd) = src.id.trim().parse::<isize>() {
                if raw_hwnd != 0 {
                    let mut rc = RECT::default();
                    if unsafe { GetWindowRect(HWND(raw_hwnd as *mut c_void), &mut rc) }.is_ok()
                        && rc.right > rc.left + 32
                        && rc.bottom > rc.top + 32
                    {
                        return (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top);
                    }
                }
            }
            if src.width > 32 && src.height > 32 {
                return (src.x, src.y, src.width as i32, src.height as i32);
            }
        } else if src.width > 0 && src.height > 0 {
            return (src.x, src.y, src.width as i32, src.height as i32);
        }
    }
    let (wx, wy, ww, wh) = primary_work_area();
    (
        wx.round() as i32,
        wy.round() as i32,
        ww.round().max(320.0) as i32,
        wh.round().max(240.0) as i32,
    )
}

fn position_countdown_window(ctx: &mut EditorWindowCtx) {
    // PR #1632: Bound the countdown + marquee overlay to the FULL target display or window
    // so both the centered countdown digit and the post-countdown marquee border ring align
    // with the exact screen/window being captured.
    let (rx, ry, rw, rh) = target_recording_bounds_px(ctx);
    let w = rw.max(64);
    let h = rh.max(64);
    unsafe {
        let _ = SetWindowPos(
            ctx.countdown_hwnd,
            HWND_TOPMOST,
            rx,
            ry,
            w,
            h,
            SWP_NOACTIVATE,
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
    let had_cd = ctx.rec_countdown_pending.take().is_some();
    let had_mq = ctx.rec_marquee_pending.take().is_some();
    if had_cd || had_mq {
        ctx.state.rec_countdown_remaining = None;
        let cd_dpi = window_dpi(ctx.countdown_hwnd);
        let _ = ctx
            .gpu
            .render_clear_to_presenter(&ctx.countdown_presenter, cd_dpi);
        unsafe {
            let _ = UnregisterHotKey(ctx.editor_hwnd, HOTKEY_CANCEL_COUNTDOWN_ID);
            let _ = ShowWindow(ctx.countdown_hwnd, SW_HIDE);
        }
        ctx.hud_needs_paint = true;
        ctx.needs_render = true;
        settle_replaced_take(ctx);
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

fn sync_hud_shortcut_hints(
    hud: &mut HudPilotState,
    shortcuts: &crate::shortcuts_store::ShortcutMap,
) {
    use crate::shortcuts_store::ShortcutActionId;
    hud.shortcut_hints = crate::ui_model::HudShortcutHints {
        start_recording: shortcuts
            .binding_for(ShortcutActionId::StartRecording)
            .format_keycap(),
        stop_recording: shortcuts
            .binding_for(ShortcutActionId::StopRecording)
            .format_keycap(),
        pause_resume: shortcuts
            .binding_for(ShortcutActionId::PauseResumeRecording)
            .format_keycap(),
        add_marker: shortcuts
            .binding_for(ShortcutActionId::AddMarker)
            .format_keycap(),
    };
}

fn sync_hud_popover(ctx: &mut EditorWindowCtx) {
    sync_hud_shortcut_hints(&mut ctx.hud, &ctx.state.shortcuts);
    ctx.hud.source_is_window = ctx.state.rec_source_chosen
        && ctx
            .state
            .rec_sources
            .get(ctx.state.rec_source_idx)
            .is_some_and(|s| s.source_type == "window");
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
            show_or_restore_hud(ctx, true, true);
        } else {
            let _ = ShowWindow(
                ctx.editor_hwnd,
                show_cmd_for_window(IsIconic(ctx.editor_hwnd).as_bool()),
            );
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
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let open_rec_lbl: Vec<u16> = ctx
                .state
                .tr("common.actions.openRecordingsFolder", "Open Recordings Folder")
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let _ = AppendMenuW(menu, MF_STRING, 208, PCWSTR(open_rec_lbl.as_ptr()));
            let rec_dir = ctx
                .state
                .recordings_dir_override
                .clone()
                .unwrap_or_else(|| {
                    crate::recordings_store::default_recordings_dir(&ctx.state.settings_dir)
                });
            if openscreen_app::file_actions::latest_recording_path(&rec_dir).is_some() {
                let latest_lbl: Vec<u16> = ctx
                    .state
                    .tr("common.actions.revealLatestRecording", "Reveal Latest Recording")
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                let _ = AppendMenuW(menu, MF_STRING, 209, PCWSTR(latest_lbl.as_ptr()));
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            if !ctx.state.install_channel.platform_owns_updates() {
                if let Some(ref ver) = ctx.state.available_update_version {
                    let lbl_str = crate::ui_model::format_update_available_label(&ctx.state.locale, ver);
                    let lbl: Vec<u16> = format!("{lbl_str}\0").encode_utf16().collect();
                    let _ = AppendMenuW(menu, MF_STRING, 206, PCWSTR(lbl.as_ptr()));
                }
                let _ = AppendMenuW(menu, MF_STRING, 207, w!("Check for Updates"));
            }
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
        let _ = PostMessageW(ctx.editor_hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match cmd {
            101 => finish_wgc_recording(ctx.editor_hwnd, ctx, false),
            102 => execute_hud_action(ctx.hud_hwnd, ctx, HudHitAction::PauseResume),
            103 => cancel_wgc_recording(ctx.hud_hwnd, ctx),
            201 => show_main_window(ctx),
            202 => execute_hud_action(ctx.hud_hwnd, ctx, HudHitAction::OpenStudio),
            203 => {
                match about_window::choose_about_window_target(
                    IsWindowVisible(ctx.editor_hwnd).as_bool(),
                    IsIconic(ctx.editor_hwnd).as_bool(),
                ) {
                    about_window::AboutWindowTarget::EditorModal => {
                        ctx.state.dialog = ActiveDialog::About;
                        let _ = ShowWindow(ctx.editor_hwnd, SW_SHOW);
                        let _ = SetForegroundWindow(ctx.editor_hwnd);
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                    }
                    about_window::AboutWindowTarget::StandaloneWindow => {
                        about_window::show_about_window(ctx);
                    }
                }
            }
            204 => {
                let msg = write_diagnostics_bundle(&ctx.state);
                ctx.state.status_banner = Some(msg.clone());
                ctx.hud.status_notice = Some(msg);
                ctx.hud_needs_paint = true;
                ctx.needs_render = true;
            }
            205 => {
                request_app_quit(ctx);
            }
            206 => {
                trigger_windows_update_install(quit_dialog_owner(ctx), ctx);
            }
            207 => {
                spawn_update_check(ctx, true);
            }
            208 => {
                let rec_dir = ctx
                    .state
                    .recordings_dir_override
                    .clone()
                    .unwrap_or_else(|| {
                        crate::recordings_store::default_recordings_dir(&ctx.state.settings_dir)
                    });
                let _ = std::fs::create_dir_all(&rec_dir);
                let _ = openscreen_app::file_actions::reveal_in_folder(&rec_dir);
            }
            209 => {
                let rec_dir = ctx
                    .state
                    .recordings_dir_override
                    .clone()
                    .unwrap_or_else(|| {
                        crate::recordings_store::default_recordings_dir(&ctx.state.settings_dir)
                    });
                let target = openscreen_app::file_actions::latest_recording_path(&rec_dir)
                    .unwrap_or(rec_dir);
                let _ = openscreen_app::file_actions::reveal_in_folder(&target);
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

/// Move `files` to the Recycle Bin, stopping at the first that refuses. The preview lets go of its
/// videos first: Windows does not delete a file the app itself holds open.
fn recycle_media<'a>(
    ctx: &EditorWindowCtx,
    files: impl IntoIterator<Item = &'a PathBuf>,
) -> Result<(), String> {
    ctx.gpu.release_media();
    for file in files {
        crate::recordings_store::move_to_recycle_bin(file).map_err(|err| {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            format!("Could not delete {name}: {err}")
        })?;
    }
    Ok(())
}

/// Pre-flight reachability & >= 500 MiB free disk space check before recording (`F3-2`).
fn preflight_recording_dir(dir: &std::path::Path) -> Result<(), String> {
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
    check_recording_space(free_bytes_available)
}

fn check_recording_space(free_bytes_available: u64) -> Result<(), String> {
    use crate::recordings_store::{low_recording_space_mib, MIN_RECORDING_FREE_MIB};
    if let Some(mib) = low_recording_space_mib(free_bytes_available) {
        return Err(format!(
            "Not enough disk space to start recording. {mib} MiB available. Free up space until at least {MIN_RECORDING_FREE_MIB} MiB is available."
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
    let scan = crate::recordings_store::scan_managed_recordings(
        &dir,
        &ctx.state.effective_projects_dir(),
        &ctx.state.recent_project_paths,
        Some(&ctx.state.doc),
    );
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
    ctx.state.open_project_entries = crate::recordings_store::scan_open_projects(
        &ctx.state.effective_recordings_dir(),
        &ctx.state.effective_projects_dir(),
        &ctx.state.recent_project_paths,
        ctx.state.project_path.as_deref(),
        Some(&ctx.state.doc),
    );
    ctx.state.open_project_search.clear();
    ctx.state.open_project_selected_idx = 0;
    ctx.state.open_project_confirm_delete_path = None;
    ctx.state.open_project_error = None;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuitRecordingChoice {
    SaveAndQuit,
    DiscardAndQuit,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuitRecordingAction {
    ProceedNormalQuit,
    WaitForPendingSaveQuit,
    StopSaveThenQuit,
    AttachQuitToInFlightSave,
    DiscardAndQuit,
    Stay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct QuitRecordingGuardState {
    quit_after_save: bool,
    prompt_open: bool,
}

impl QuitRecordingGuardState {
    fn decide_on_quit_request(
        &mut self,
        recording_active: bool,
        recording_saving: bool,
        prompt: impl FnOnce() -> QuitRecordingChoice,
    ) -> QuitRecordingAction {
        if self.prompt_open {
            return QuitRecordingAction::WaitForPendingSaveQuit;
        }
        if self.quit_after_save {
            if recording_active || recording_saving {
                return QuitRecordingAction::WaitForPendingSaveQuit;
            }
            self.quit_after_save = false;
        }
        if !recording_active && !recording_saving {
            return QuitRecordingAction::ProceedNormalQuit;
        }
        self.prompt_open = true;
        let choice = prompt();
        self.prompt_open = false;
        match choice {
            QuitRecordingChoice::SaveAndQuit => {
                self.quit_after_save = true;
                if recording_active {
                    QuitRecordingAction::StopSaveThenQuit
                } else {
                    QuitRecordingAction::AttachQuitToInFlightSave
                }
            }
            QuitRecordingChoice::DiscardAndQuit => {
                self.quit_after_save = false;
                QuitRecordingAction::DiscardAndQuit
            }
            QuitRecordingChoice::Cancel => {
                self.quit_after_save = false;
                QuitRecordingAction::Stay
            }
        }
    }

    fn on_save_completed(
        &mut self,
        save_ok: bool,
        confirm_quit_on_error: impl FnOnce() -> bool,
    ) -> bool {
        if !self.quit_after_save {
            return false;
        }
        self.quit_after_save = false;
        if save_ok {
            return true;
        }
        self.prompt_open = true;
        let quit_anyway = confirm_quit_on_error();
        self.prompt_open = false;
        quit_anyway
    }
}

fn quit_choice_from_messagebox(
    ret: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_RESULT,
) -> QuitRecordingChoice {
    use windows::Win32::UI::WindowsAndMessaging::{IDNO, IDYES};
    if ret == IDYES {
        QuitRecordingChoice::SaveAndQuit
    } else if ret == IDNO {
        QuitRecordingChoice::DiscardAndQuit
    } else {
        QuitRecordingChoice::Cancel
    }
}

fn quit_while_recording_dialog_copy(
    locale: &str,
    already_saving: bool,
) -> (&'static str, &'static str) {
    let fr = locale.starts_with("fr");
    match (already_saving, fr) {
        (false, true) => (
            "Enregistrement en cours — OpenScreen",
            "Un enregistrement est en cours. Arrêter et sauvegarder avant de quitter ?\n\n• Oui — Sauvegarder et quitter\n• Non — Abandonner et quitter\n• Annuler — Continuer l'enregistrement",
        ),
        (false, false) => (
            "Recording in progress — OpenScreen",
            "A recording is in progress. Stop and save before quitting?\n\n• Yes — Save & Quit\n• No — Discard & Quit\n• Cancel — Keep recording",
        ),
        (true, true) => (
            "Sauvegarde en cours — OpenScreen",
            "Un enregistrement est en cours de sauvegarde. Attendre la fin avant de quitter ?\n\n• Oui — Sauvegarder et quitter\n• Non — Abandonner et quitter\n• Annuler — Rester dans OpenScreen",
        ),
        (true, false) => (
            "Saving recording — OpenScreen",
            "A recording is being saved. Wait for it to finish before quitting?\n\n• Yes — Save & Quit\n• No — Discard & Quit\n• Cancel — Stay in OpenScreen",
        ),
    }
}

fn confirm_quit_during_recording(
    owner: HWND,
    locale: &str,
    already_saving: bool,
) -> QuitRecordingChoice {
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_DEFBUTTON1, MB_ICONWARNING, MB_YESNOCANCEL,
    };
    let (title_str, body_str) = quit_while_recording_dialog_copy(locale, already_saving);
    let title: Vec<u16> = title_str.encode_utf16().chain([0]).collect();
    let body: Vec<u16> = body_str.encode_utf16().chain([0]).collect();
    let ret = unsafe {
        MessageBoxW(
            owner,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNOCANCEL | MB_ICONWARNING | MB_DEFBUTTON1,
        )
    };
    quit_choice_from_messagebox(ret)
}

fn confirm_quit_after_save_failure(owner: HWND, locale: &str, err: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONERROR, MB_YESNO,
    };
    let fr = locale.starts_with("fr");
    let title_str = if fr {
        "Impossible d'enregistrer — OpenScreen"
    } else {
        "Recording could not be saved — OpenScreen"
    };
    let body_str = if fr {
        format!(
            "L'enregistrement n'a pas pu être finalisé et sauvegardé :\n{err}\n\nQuitter quand même et perdre l'enregistrement ?"
        )
    } else {
        format!(
            "The recording failed to finish and save:\n{err}\n\nQuit anyway and lose the recording?"
        )
    };
    let title: Vec<u16> = title_str.encode_utf16().chain([0]).collect();
    let body: Vec<u16> = body_str.encode_utf16().chain([0]).collect();
    // Staying is the safe default (`MB_DEFBUTTON2`) so pressing Enter does not lose the take.
    unsafe {
        MessageBoxW(
            owner,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONERROR | MB_DEFBUTTON2,
        ) == IDYES
    }
}

fn confirm_open_microphone_privacy_settings(owner: HWND, locale: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_DEFBUTTON1, MB_ICONWARNING, MB_YESNO,
    };
    let title_str = if locale.starts_with("fr") {
        "Accès au micro bloqué — OpenScreen"
    } else {
        "Microphone blocked — OpenScreen"
    };
    let body_str = crate::capture::windows_microphone_blocked_prompt(locale);
    let title: Vec<u16> = title_str.encode_utf16().chain([0]).collect();
    let body: Vec<u16> = body_str.encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(
            owner,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON1,
        ) == IDYES
    }
}

fn quit_dialog_owner(ctx: &EditorWindowCtx) -> HWND {
    unsafe {
        if is_window_on_screen_state(
            IsWindowVisible(ctx.editor_hwnd).as_bool(),
            IsIconic(ctx.editor_hwnd).as_bool(),
        ) {
            ctx.editor_hwnd
        } else if is_hud_on_screen(ctx.hud_hwnd) {
            ctx.hud_hwnd
        } else {
            HWND::default()
        }
    }
}

/// Intercepts Quit / Close while a WGC recording is running or being saved (#1785).
/// Returns `true` when the quit is held (cancelled or waiting on Save & Quit finalization),
/// and `false` when the caller may proceed with normal shutdown checks.
fn handle_quit_while_recording(ctx: &mut EditorWindowCtx) -> bool {
    let recording_active = ctx.capture.is_some() || ctx.hud.recording;
    let recording_saving = ctx.hud.saving;
    let owner = quit_dialog_owner(ctx);
    let locale = ctx.state.locale.clone();
    let action = ctx.quit_guard.decide_on_quit_request(
        recording_active,
        recording_saving,
        || confirm_quit_during_recording(owner, &locale, !recording_active && recording_saving),
    );
    match action {
        QuitRecordingAction::ProceedNormalQuit => false,
        QuitRecordingAction::WaitForPendingSaveQuit
        | QuitRecordingAction::AttachQuitToInFlightSave
        | QuitRecordingAction::Stay => true,
        QuitRecordingAction::StopSaveThenQuit => {
            if ctx.capture.is_some() {
                finish_wgc_recording(ctx.editor_hwnd, ctx, false);
                true
            } else if ctx.hud.saving {
                true
            } else {
                // Take finished while the confirmation dialog was open.
                ctx.quit_guard.quit_after_save = false;
                false
            }
        }
        QuitRecordingAction::DiscardAndQuit => {
            if ctx.capture.is_some()
                || ctx.rec_countdown_pending.is_some()
                || ctx.rec_marquee_pending.is_some()
            {
                cancel_wgc_recording(ctx.hud_hwnd, ctx);
            }
            false
        }
    }
}

/// Unified quit entry point for Tray Quit and HUD Quit (including Alt+F4 on HUD).
fn request_app_quit(ctx: &mut EditorWindowCtx) {
    if handle_quit_while_recording(ctx) {
        return;
    }
    if ask_before_quitting(ctx) {
        return;
    }
    if ctx.rec_countdown_pending.is_some() || ctx.rec_marquee_pending.is_some() {
        cancel_countdown(ctx);
    }
    persist_editor_window_bounds(ctx.editor_hwnd, &ctx.state.settings_dir);
    save_notes_window_text(ctx);
    unsafe {
        PostQuitMessage(0);
    }
}

/// Quitting from the HUD or the tray, with the editor hidden: brings it back to ask about unsaved
/// edits, as closing it does. `false` when there is nothing to ask.
fn ask_before_quitting(ctx: &mut EditorWindowCtx) -> bool {
    if !ctx.state.dirty && !ctx.state.export_is_busy() {
        return false;
    }
    unsafe {
        if ctx.capture.is_none() && !ctx.hud.saving {
            ctx.hud.visible = false;
            let _ = ShowWindow(ctx.hud_hwnd, SW_HIDE);
        }
        let _ = ShowWindow(
            ctx.editor_hwnd,
            show_cmd_for_window(IsIconic(ctx.editor_hwnd).as_bool()),
        );
        let _ = SetForegroundWindow(ctx.editor_hwnd);
    }
    guard_or_run_destructive_action(ctx.editor_hwnd, ctx, PendingUnsavedAction::Close);
    true
}

fn spawn_update_check(ctx: &mut EditorWindowCtx, user_initiated: bool) {
    if !ctx.state.install_channel.offers_update_check(ctx.capture.is_some()) {
        return;
    }
    let current_ver = crate::settings_store::APP_VERSION.to_string();
    if user_initiated {
        update_dialog::show_update_dialog(
            ctx,
            update_dialog::UpdateDialogState::Checking {
                current_version: current_ver.clone(),
            },
        );
    }
    static CHECKING: AtomicBool = AtomicBool::new(false);
    if CHECKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let ai_arc = Arc::clone(&ctx.ai_job);
    let channel = ctx.state.install_channel;
    let fr = ctx.state.locale.starts_with("fr");
    let notify_hwnd = ctx.editor_hwnd.0 as isize;
    ctx.state.status_banner =
        Some(if fr { "Recherche de mises à jour…" } else { "Checking for updates…" }.into());
    std::thread::spawn(move || {
        let current = crate::settings_store::APP_VERSION;
        let cache = openscreen_app::updater::default_updater_cache_dir();
        let res = openscreen_app::updater::check_and_prepare_update(current, channel, &cache, None);
        CHECKING.store(false, Ordering::SeqCst);
        if let Ok(mut j) = ai_arc.lock() {
            match res {
                Ok(Some(prepared)) => {
                    let release_url = prepared.release_url.clone();
                    j.pending_update_url = Some(prepared.release_url);
                    j.pending_update_version = Some(prepared.version.clone());
                    j.pending_update_staged_path = prepared.staged_path.clone();
                    j.pending_update_sha256 = prepared.expected_sha256.clone();
                    use openscreen_app::updater::UpdateBadgeState::{Available, Ready};
                    let (new, old) = (prepared.version, prepared.current_version);
                    if user_initiated {
                        j.pending_update_dialog_state = Some(match prepared.state {
                            Ready => update_dialog::UpdateDialogState::ReadyToInstall {
                                current_version: old.clone(),
                                new_version: new.clone(),
                            },
                            Available => update_dialog::UpdateDialogState::UpdateAvailable {
                                current_version: old.clone(),
                                new_version: new.clone(),
                                release_url,
                            },
                        });
                    }
                    j.pending_status = Some(match (prepared.state, fr) {
                        (Ready, true) => format!("Mise à jour v{new} prête (version actuelle v{old}). Cliquez sur Mettre à jour pour redémarrer."),
                        (Ready, false) => format!("Update ready: v{new} (current v{old}). Click Update to restart."),
                        (Available, true) => format!("Mise à jour disponible : v{new} (version actuelle v{old})"),
                        (Available, false) => format!("Update available: v{new} (current v{old})"),
                    });
                }
                Ok(None) => {
                    if user_initiated {
                        j.pending_update_dialog_state =
                            Some(update_dialog::UpdateDialogState::UpToDate {
                                current_version: current.to_string(),
                            });
                    }
                    j.pending_status = Some(if fr {
                        format!("OpenScreen est à jour (v{current})")
                    } else {
                        format!("You are up to date (v{current})")
                    });
                }
                Err(err) => {
                    let err_msg = format!("{err:#}");
                    if user_initiated {
                        j.pending_update_dialog_state =
                            Some(update_dialog::UpdateDialogState::Failed {
                                error: err_msg.clone(),
                            });
                    }
                    j.pending_status = Some(if fr {
                        format!("Recherche de mises à jour impossible : {err_msg}")
                    } else {
                        format!("Update check failed: {err_msg}")
                    });
                }
            }
        }
        unsafe {
            let _ = PostMessageW(
                HWND(notify_hwnd as *mut c_void),
                WM_APP_UPDATE_CHECK_DONE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });
}

fn start_background_update_thread(
    ai_arc: Arc<Mutex<AsyncAiJobState>>,
    channel: openscreen_app::updater::InstallChannel,
) {
    if !openscreen_app::updater::should_start_background_updates(channel) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("openscreen-bg-updater".into())
        .spawn(move || {
            let first_ms = openscreen_app::updater::configured_first_check_delay_ms();
            std::thread::sleep(std::time::Duration::from_millis(first_ms));
            loop {
                let current = crate::settings_store::APP_VERSION;
                let cache = openscreen_app::updater::default_updater_cache_dir();
                match openscreen_app::updater::check_and_prepare_update(
                    current, channel, &cache, None,
                ) {
                    Ok(Some(prepared)) => {
                        if let Ok(mut j) = ai_arc.lock() {
                            j.pending_update_url = Some(prepared.release_url);
                            j.pending_update_version = Some(prepared.version);
                            j.pending_update_staged_path = prepared.staged_path;
                            j.pending_update_sha256 = prepared.expected_sha256;
                        }
                    }
                    Ok(None) => {}
                    Err(err) => {
                        eprintln!("[updates] background check failed: {err:#}");
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(
                    openscreen_app::updater::BACKGROUND_UPDATE_INTERVAL_MS,
                ));
            }
        });
}

/// Check whether update installation is currently blocked (active recording or unsaved changes).
fn windows_update_install_block_reason(ctx: &EditorWindowCtx) -> Option<&'static str> {
    let readiness = openscreen_app::updater::InstallReadiness {
        recording: ctx.capture.is_some()
            || ctx.capture_starting
            || ctx.rec_countdown_pending.is_some()
            || ctx.rec_marquee_pending.is_some(),
        editor_has_unsaved_changes: ctx.state.dirty,
        in_applications_folder: true,
        is_windows: true,
        is_macos: false,
    };
    openscreen_app::updater::blocked_from_installing(readiness).map(|reason| match reason {
        "recording" => "Stop recording before installing the update.",
        "unsaved-changes" => "Save your project before installing the update.",
        _ => "Cannot install update right now.",
    })
}

/// Click-only installer handoff matching v2.5.0: NEVER called on app quit.
fn trigger_windows_update_install(hwnd: HWND, ctx: &mut EditorWindowCtx) {
    if let Some(reason) = windows_update_install_block_reason(ctx) {
        ctx.state.status_banner = Some(reason.into());
        ctx.needs_render = true;
        return;
    }

    if ctx.state.install_channel == openscreen_app::updater::InstallChannel::Nsis {
        if let (Some(staged), Some(sha256)) = (
            ctx.state.available_update_staged_path.clone(),
            ctx.state.available_update_sha256.clone(),
        ) {
            let ver = ctx
                .state
                .available_update_version
                .as_deref()
                .unwrap_or("latest");
            let skip_confirm =
                std::env::var("OPENSCREEN_UPDATE_SKIP_CONFIRM").as_deref() == Ok("1");
            let confirmed = if skip_confirm {
                true
            } else {
                use windows::Win32::UI::WindowsAndMessaging::{
                    MessageBoxW, IDOK, MB_ICONINFORMATION, MB_OKCANCEL,
                };
                let title: Vec<u16> = "Update OpenScreen\0".encode_utf16().collect();
                let body: Vec<u16> = format!(
                    "Restart OpenScreen to install v{ver}?\n\nYour recordings and projects are preserved.\0"
                )
                .encode_utf16()
                .collect();
                unsafe {
                    MessageBoxW(
                        hwnd,
                        PCWSTR(body.as_ptr()),
                        PCWSTR(title.as_ptr()),
                        MB_OKCANCEL | MB_ICONINFORMATION,
                    ) == IDOK
                }
            };
            if !confirmed {
                ctx.state.status_banner = Some("Update postponed.".into());
                ctx.needs_render = true;
                return;
            }
            match openscreen_app::updater::launch_windows_nsis_update(&staged, &sha256) {
                Ok(true) => {
                    persist_editor_window_bounds(ctx.editor_hwnd, &ctx.state.settings_dir);
                    unsafe {
                        PostQuitMessage(0);
                    }
                    return;
                }
                Ok(false) => {
                    ctx.state.status_banner = Some("Update cancelled.".into());
                    ctx.needs_render = true;
                    return;
                }
                Err(err) => {
                    eprintln!("[updates] self-update handoff failed: {err:#}");
                    ctx.state.status_banner = Some(format!(
                        "Self-update failed ({err}); opening release page..."
                    ));
                }
            }
        }
    }

    let url = ctx
        .state
        .available_update_url
        .as_deref()
        .unwrap_or(openscreen_app::updater::DEFAULT_RELEASE_PAGE_URL);
    if open_url_in_browser(hwnd, url) {
        ctx.state.status_banner = Some("Opened release download page".into());
    } else {
        ctx.state.status_banner = Some("Failed to open update URL".into());
    }
    ctx.needs_render = true;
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
            .projects_dir_override
            .clone()
            .or_else(|| {
                state
                    .project_path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map(PathBuf::from)
            })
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

        let saved=crate::settings_store::load_editor_window_bounds(&state.settings_dir);
        let (init_x,init_y,init_w,init_h,init_max)=editor_open_bounds(
            primary_work_area(),(width as i32,height as i32),saved,
        );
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
        let initial_accessibility = query_windows_accessibility_prefs();
        state.accessibility = initial_accessibility;
        apply_dwm_editor_chrome(editor_hwnd, state.theme, initial_accessibility);
        unsafe {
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

        let (_cursor_mon, (wx, wy, ww, wh), cursor_scale) = monitor_work_area_and_id_at_cursor();
        let init_scale = cursor_scale.max(1.0);
        let mut hud = HudPilotState::bottom_centered_in_work_area(
            wx / init_scale,
            wy / init_scale,
            ww / init_scale,
            wh / init_scale,
            !disable_content_protection,
        );
        hud.active_locale = state.locale.clone();
        hud.accessibility = initial_accessibility;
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
        hud.auto_zoom_enabled = state.rec_auto_zoom;
        hud.keystrokes_enabled = state.rec_keystrokes_enabled;
        hud.echo_cancellation_enabled = state.rec_echo_cancellation;
        hud.managed_install_channel = state.install_channel.platform_owns_updates();
        hud.countdown_sec = state.rec_countdown_sec;
        hud.camera_quality = state.rec_camera_quality.clone();
        sync_hud_shortcut_hints(&mut hud, &state.shortcuts);
        sync_audio_settings_to_mixer(&state, &audio);
        if state.rec_source_chosen {
            if let Some(src) = state.rec_sources.get(state.rec_source_idx) {
                hud.source_label = format_hud_source_label(&src.label);
                hud.source_is_window = src.source_type == "window";
            }
        } else {
            hud.source_label = default_hud_source_label(&hud.active_locale);
            hud.source_is_window = false;
        }
        hud.recompute_layout();
        let hud_px_x = (hud.bounds.x * init_scale).round() as i32;
        let hud_px_y = (hud.bounds.y * init_scale).round() as i32;
        let hud_px_w = (hud.bounds.width * init_scale).round().max(2.0) as i32;
        let hud_px_h = (hud.bounds.height * init_scale).round().max(2.0) as i32;
        let hud_hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_APPWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                hud_cls,
                w!("OpenScreen HUD"),
                WS_POPUP | WS_MINIMIZEBOX,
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

        let sp_px_w = (STATUS_PILL_W_DIP * init_scale).round().max(120.0) as i32;
        let sp_px_h = (STATUS_PILL_H_DIP * init_scale).round().max(32.0) as i32;
        let status_pill_hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED
                    | WS_EX_NOREDIRECTIONBITMAP,
                cd_cls,
                w!("OpenScreen Status Pill"),
                WS_POPUP,
                0,
                0,
                sp_px_w,
                sp_px_h,
                None,
                None,
                hinstance,
                None,
            )?
        };
        unsafe {
            let pref = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                status_pill_hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&pref as *const _) as *const c_void,
                std::mem::size_of_val(&pref) as u32,
            );
        }
        let _ = apply_hud_content_protection(status_pill_hwnd, hud.content_protection_enabled);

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
        let status_pill_presenter =
            gpu.attach_hwnd(status_pill_hwnd, sp_px_w as u32, sp_px_h as u32)?;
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
        let mcp_live_queue = Arc::new(Mutex::new(VecDeque::new()));
        let mcp_capture_shared = Arc::new(WinMcpCaptureShared::default());
        let mcp_live_host = Arc::new(WinLiveEditorHost::new(
            editor_hwnd,
            Arc::clone(&mcp_live_queue),
            Arc::clone(&mcp_capture_shared),
        ));
        mcp_runtime.set_live_editor(Some(
            Arc::clone(&mcp_live_host) as Arc<dyn crate::mcp_runtime::LiveEditorHost>
        ));
        mcp_runtime.set_live_capture(Some(
            Arc::clone(&mcp_live_host) as Arc<dyn crate::mcp_runtime::LiveCaptureHost>
        ));
        if let Err(err) = mcp_runtime.start_app_channel() {
            eprintln!("[win_shell] MCP app channel start failed: {err:#}");
        }

        let acp_controller = Arc::new(Mutex::new(crate::acp_runtime::AcpChatController::new(
            state.settings_dir.clone(),
            mcp_runtime.acp_live_handle(),
        )));
        let acp_connect_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let settings_dir_hash = settings_dir_instance_hash(&state.settings_dir);
        let restore_instance_msg = single_instance_restore_msg();
        let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        let init_theme = state.theme;
        let init_locale = state.locale.clone();
        let init_gpu_backend = state.gpu_backend_label.clone();
        let mut ctx = Box::new(EditorWindowCtx {
            narration_generation: None,
            narration_input: Default::default(),
            narration_mic: None,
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
            status_pill_hwnd,
            status_pill_presenter,
            status_pill_expires_at: None,
            live_keystroke_queue: Arc::new(Mutex::new(VecDeque::new())),
            marker_session: openscreen_app::hud_bounds::RecordingMarkerSession::new(),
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
            hud_drag: None,
            hud_last_timer_paint: Instant::now(),
            hud_hover_since: None,
            hud_tip_warm_until: None,
            hud_last_backdrop_sample: Instant::now(),
            cached_layout: Some((
                client_w,
                client_h,
                (scale * 960.0).round() as i32,
                Rc::new(init_layout),
            )),
            cached_layout_overlays_sec: None,
            layout_dirty: false,
            last_scrub_mouse_instant: None,
            last_auto_scrolled_word_id: None,
            last_user_inspector_scroll: None,
            telemetry,
            export_job: Arc::new(Mutex::new(ExportJobState::default())),
            share_job: Arc::new(Mutex::new(ShareJobState::default())),
            export_preview: ExportPreviewCoordinator::default(),
            stt_job: Arc::new(Mutex::new(SttJobState::default())),
            ai_job: Arc::new(Mutex::new(AsyncAiJobState::default())),
            audio_silence_rx: None,
            current_cursor: NativeCursorKind::Arrow,
            current_hover_target: None,
            editor_tracking_mouse: false,
            hud_tracking_mouse: false,
            capture: None,
            mcp_runtime,
            acp_controller,
            acp_connect_gen,
            mcp_live_host,
            mcp_live_queue,
            mcp_capture_shared,
            whisper_child: None,
            export_cancel: Arc::new(AtomicBool::new(false)),
            share_cancel: Arc::new(AtomicBool::new(false)),
            export_copy_feedback_until: None,
            #[cfg(feature = "compositor-bridge")]
            export_ctrl: None,
            stt_cancel: Arc::new(AtomicBool::new(false)),
            stt_queue: VecDeque::new(),
            tts_cancel: Arc::new(AtomicBool::new(false)),
            avatar_rec: None,
            avatar_rec_started: None,
            avatar_video: None,
            avatar_best_frame: None,
            rec_countdown_pending: None,
            rec_marquee_pending: None,
            notes_hwnd: None,
            notes_edit_hwnd: None,
            about_hwnd: None,
            about_shared: Arc::new(Mutex::new(about_window::AboutSharedState {
                theme: init_theme,
                locale: init_locale.clone(),
                gpu_backend: init_gpu_backend,
                status_line: None,
            })),
            update_dialog_hwnd: None,
            update_dialog_shared: Arc::new(Mutex::new(update_dialog::UpdateDialogShared {
                theme: init_theme,
                locale: init_locale,
                state: update_dialog::UpdateDialogState::Checking {
                    current_version: crate::settings_store::APP_VERSION.to_string(),
                },
            })),
            mic_ctrl: MicMeterController::new()?,
            cam_ctrl: CameraPreviewController::new()?,
            last_desired_cam: None,
            capture_starting: false,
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
            replaced_take: None,
            quit_guard: QuitRecordingGuardState::default(),
            stt_download_confirmed: false,
            drag_undo_snapshot: None,
            input_all_selected: false,
            last_synth_word_click: None,
            last_text_dblclk: None,
            last_caret_blink_phase: false,
            restore_instance_msg,
            taskbar_created_msg,
            settings_dir_hash,
            received_project: None,
            char_suppressor: CharSuppressor::default(),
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
            start_background_update_thread(Arc::clone(&ctx.ai_job), ctx.state.install_channel);
            let failed_hk = register_all_global_hotkeys(editor_hwnd, &ctx.state.shortcuts);
            if !failed_hk.is_empty() {
                eprintln!("[win_shell] some global hotkeys could not be registered: {failed_hk:?}");
            }
            register_tray_icon(editor_hwnd, ctx.tray_icon_idle, "OpenScreen");
            // Round 15.5: Pre-fetch live ElevenLabs voices off-thread when configured so the user's
            // personal / Professional Voice Clone is ready immediately on first interaction.
            spawn_fetch_elevenlabs_voices(&mut ctx, false);
            find_silences(&ctx);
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
                if msg.message == WM_KEYDOWN
                    && msg.wParam.0 as u16 == VK_ESCAPE.0
                    && (about_window::handle_escape_if_targeted(&self.ctx, msg.hwnd)
                        || update_dialog::handle_escape_if_targeted(&self.ctx, msg.hwnd))
                {
                    continue;
                }
                if about_window::handle_dialog_message_if_targeted(&self.ctx, &msg)
                    || update_dialog::handle_dialog_message_if_targeted(&self.ctx, &msg)
                {
                    continue;
                }
                let playback_key = msg.message == WM_KEYDOWN
                    && msg.hwnd == self.editor_hwnd
                    && narration_input::consumes_playback_key(&self.ctx, msg.wParam.0 as u16);
                if !playback_key {
                    let _ = TranslateMessage(&msg);
                }
                DispatchMessageW(&msg);
            }
        }

        narration_input::tick(&mut self.ctx);
        narration_mic::tick(&mut self.ctx);
        // Real click-through & live OS hover polling on the transparent `906×694` HUD window:
        // empty reserve pixels stay `WS_EX_LAYERED | WS_EX_TRANSPARENT` so desktop clicks pass
        // right through; hovering the painted bar or open popover lifts click-through immediately!
        if is_hud_on_screen(self.hud_hwnd) {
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
                    let warm = self
                        .ctx
                        .hud_tip_warm_until
                        .is_some_and(|until| Instant::now() < until);
                    self.ctx.hud.hover_action = next_hov.clone();
                    self.ctx.hud.hover_rect = next_rect;
                    if next_hov.is_some() {
                        self.ctx.hud.tooltip_visible = warm || self.ctx.hud.tooltip_visible;
                        self.ctx.hud_hover_since = Some(Instant::now());
                    } else {
                        if self.ctx.hud.tooltip_visible {
                            self.ctx.hud_tip_warm_until =
                                Some(Instant::now() + std::time::Duration::from_millis(350));
                        }
                        self.ctx.hud.tooltip_visible = false;
                        self.ctx.hud_hover_since = None;
                    }
                    self.ctx.hud_needs_paint = true;
                }
            }
        }
        // Poll background video export job progress/completion (`EXP-1..EXP-12`, `EXP-P0-1`).
        let mut persist_after_export = false;
        let mut finish_export_pause = false;
        let mut chain_after_export: Option<openscreen_app::sharing::ExportDestination> = None;
        if let Ok(mut job) = self.ctx.export_job.lock() {
            if job.cancelled {
                job.running = false;
                job.cancelled = false;
                job.phase = ExportPhase::Idle;
                job.fingerprint = None;
                job.finished_msg = None;
                job.error_msg = None;
                #[cfg(feature = "compositor-bridge")]
                {
                    self.ctx.export_ctrl = None;
                }
                self.ctx.state.export_running = false;
                self.ctx.state.export_cancel_pending = false;
                self.ctx.state.export_phase = ExportPhase::Idle;
                self.ctx.state.export_pending_destination = None;
                self.ctx.state.export_error_message = None;
                self.ctx.state.status_banner = Some("Export cancelled".into());
                finish_export_pause = true;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            } else if let Some(err_msg) = job.error_msg.take() {
                job.running = false;
                job.phase = ExportPhase::Error;
                job.fingerprint = None;
                #[cfg(feature = "compositor-bridge")]
                {
                    self.ctx.export_ctrl = None;
                }
                self.ctx.state.export_running = false;
                self.ctx.state.export_cancel_pending = false;
                self.ctx.state.export_phase = ExportPhase::Error;
                self.ctx.state.export_pending_destination = None;
                self.ctx.state.export_error_message = Some(err_msg.clone());
                self.ctx.state.status_banner = Some(err_msg.clone());
                self.ctx.state.export_status_text = Some(err_msg);
                finish_export_pause = true;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            } else if let Some(done_msg) = job.finished_msg.take() {
                job.running = false;
                job.phase = ExportPhase::Done;
                let completed_dest = job.destination;
                let completed_fp = job.fingerprint.take();
                #[cfg(feature = "compositor-bridge")]
                {
                    self.ctx.export_ctrl = None;
                }
                let was_cancel_pending = self.ctx.state.export_cancel_pending;
                self.ctx.state.export_running = false;
                self.ctx.state.export_cancel_pending = false;
                self.ctx.state.export_phase = if was_cancel_pending {
                    ExportPhase::Idle
                } else {
                    ExportPhase::Done
                };
                self.ctx.state.export_pending_destination = None;
                self.ctx.state.dialog_scroll_y = 0.0;
                self.ctx.state.focused_input = None;
                self.ctx.state.export_error_message = None;
                self.ctx.state.export_elapsed_sec = job.elapsed_sec;
                self.ctx.state.export_video_duration_s = job.video_duration_s;
                self.ctx.state.export_output_bytes = job.output_bytes;
                self.ctx.state.export_used_cpu_compositor = job.used_cpu_fallback;
                self.ctx.state.export_saved_with_credit = job.saved_with_credit;
                self.ctx.state.export_last_fingerprint = completed_fp;
                self.ctx.state.reset_share_state();
                let share_vault = open_native_vault();
                self.ctx.state.refresh_google_share_status(share_vault.as_ref());
                if let Some(out_p) = job.last_output_path.take() {
                    self.ctx.state.export_last_file_stamp =
                        openscreen_app::sharing::file_identity_stamp(&out_p);
                    self.ctx.state.export_last_output_path = Some(out_p);
                }
                if !was_cancel_pending {
                    self.ctx.state.successful_exports =
                        self.ctx.state.successful_exports.saturating_add(1);
                    self.ctx.state.export_star_prompt_visible =
                        crate::settings_store::offers_star_prompt(
                            self.ctx.state.successful_exports,
                            self.ctx.state.star_prompt_dismissed,
                            self.ctx.capture.is_some(),
                        );
                    persist_after_export = true;
                }
                finish_export_pause = true;
                if !was_cancel_pending
                    && completed_dest != openscreen_app::sharing::ExportDestination::LocalFile
                {
                    chain_after_export = Some(completed_dest);
                }
                if was_cancel_pending {
                    self.ctx.state.status_banner = Some(
                        self.ctx
                            .state
                            .tr("editor.exportDialog.cancelled", "Export cancelled")
                            .to_string(),
                    );
                    self.ctx.state.export_status_text = None;
                } else {
                    self.ctx.state.status_banner = Some(done_msg.clone());
                    self.ctx.state.export_status_text = Some(done_msg);
                }
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            } else if job.running {
                self.ctx.state.export_running = true;
                let decision = self.ctx.export_preview.poll_running_progress(
                    job.phase,
                    job.progress_frames,
                    job.used_cpu_fallback,
                    Instant::now(),
                );
                if decision.should_repaint {
                    self.ctx.state.export_phase = job.phase;
                    self.ctx.state.export_current_frame = job.progress_frames;
                    if job.total_frames > 0 {
                        self.ctx.state.export_total_frames = job.total_frames;
                    }
                    self.ctx.state.export_elapsed_sec = job
                        .started_at
                        .map_or(0.0, |t| t.elapsed().as_secs_f64());
                    self.ctx.state.export_used_cpu_compositor = job.used_cpu_fallback;
                    if decision.layout_changed {
                        self.ctx.layout_dirty = true;
                    }
                    self.ctx.needs_render = true;
                }
            }
        }
        if finish_export_pause {
            end_export_preview_pause(&mut self.ctx);
        }
        if persist_after_export {
            persist_editor_settings(&self.ctx.state);
        }
        if let Some(dest) = chain_after_export {
            match dest {
                openscreen_app::sharing::ExportDestination::CopyClipboard => {
                    let fr = self.ctx.state.locale.starts_with("fr");
                    if let Some(path) = self.ctx.state.export_last_output_path.clone() {
                        match copy_file_to_windows_clipboard(&path) {
                            Ok(()) => {
                                self.ctx.state.export_copy_failed = false;
                                self.ctx.state.export_copy_feedback =
                                    Some(crate::ui_model::ExportCopyFeedback::VideoFile);
                                self.ctx.export_copy_feedback_until =
                                    Some(Instant::now() + std::time::Duration::from_millis(3200));
                                self.ctx.state.status_banner = Some(if fr {
                                    "Vidéo rendue et copiée — collez-la avec Ctrl+V".into()
                                } else {
                                    "Video rendered & copied — paste with Ctrl+V".into()
                                });
                            }
                            Err(err) => {
                                eprintln!("[win_shell] auto copy export file failed: {err:#}");
                                self.ctx.state.export_copy_failed = true;
                                self.ctx.state.export_copy_feedback = None;
                                self.ctx.state.status_banner = Some(if fr {
                                    "Fichier prêt, mais la copie dans le presse-papiers a échoué — cliquez sur Copier à nouveau".into()
                                } else {
                                    "File ready, but clipboard copy failed — click Copy again".into()
                                });
                            }
                        }
                        self.ctx.layout_dirty = true;
                        self.ctx.needs_render = true;
                    }
                }
                openscreen_app::sharing::ExportDestination::GoogleDrive => {
                    start_google_share_job(
                        &mut self.ctx,
                        openscreen_app::sharing::ShareProvider::GoogleDrive,
                    );
                }
                openscreen_app::sharing::ExportDestination::YouTubeUnlisted => {
                    start_google_share_job(
                        &mut self.ctx,
                        openscreen_app::sharing::ShareProvider::YouTubeUnlisted,
                    );
                }
                openscreen_app::sharing::ExportDestination::LocalFile => {}
            }
        }

        // Poll background sharing / OAuth upload job.
        if let Ok(mut sj) = self.ctx.share_job.lock() {
            use crate::ui_model::SharePhase;
            let fr = self.ctx.state.locale.starts_with("fr");
            if sj.cancelled {
                sj.running = false;
                sj.cancelled = false;
                sj.phase = SharePhase::Idle;
                sj.finished_url = None;
                sj.error_msg = None;
                self.ctx.state.reset_share_state();
                if self.ctx.state.export_phase == ExportPhase::Done
                    && matches!(
                        self.ctx.state.export_destination,
                        openscreen_app::sharing::ExportDestination::GoogleDrive
                            | openscreen_app::sharing::ExportDestination::YouTubeUnlisted
                    )
                {
                    self.ctx.state.export_phase = ExportPhase::Idle;
                }
                self.ctx.state.status_banner = Some(if fr {
                    "Partage annulé".into()
                } else {
                    "Share cancelled".into()
                });
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            } else if let Some(err_msg) = sj.error_msg.take() {
                sj.running = false;
                sj.phase = SharePhase::Error;
                self.ctx.state.share_phase = SharePhase::Error;
                self.ctx.state.share_error_message = Some(err_msg.clone());
                self.ctx.state.status_banner = Some(err_msg);
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            } else if let Some(url) = sj.finished_url.take() {
                sj.running = false;
                sj.phase = SharePhase::Done;
                self.ctx.state.share_phase = SharePhase::Done;
                self.ctx.state.share_url = Some(url.clone());
                self.ctx.state.share_error_message = None;
                let share_vault = open_native_vault();
                self.ctx.state.refresh_google_share_status(share_vault.as_ref());
                self.ctx.state.share_google_connected = true;
                if let Ok(mut cb) = arboard::Clipboard::new() {
                    let _ = cb.set_text(url.clone());
                }
                self.ctx.state.status_banner = Some(if fr {
                    format!("Lien copié dans le presse-papiers : {url}")
                } else {
                    format!("Share link copied to clipboard: {url}")
                });
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            } else if sj.running
                && (self.ctx.state.share_phase != sj.phase
                    || self.ctx.state.share_uploaded_bytes != sj.uploaded_bytes
                    || self.ctx.state.share_total_bytes != sj.total_bytes)
            {
                let phase_changed = self.ctx.state.share_phase != sj.phase;
                self.ctx.state.share_phase = sj.phase;
                self.ctx.state.share_provider = sj.provider;
                self.ctx.state.share_uploaded_bytes = sj.uploaded_bytes;
                self.ctx.state.share_total_bytes = sj.total_bytes;
                if phase_changed {
                    self.ctx.layout_dirty = true;
                }
                self.ctx.needs_render = true;
            }
        }

        // Poll dedicated background STT job progress, transcripts & auto-transcribe queue (`STT-1..STT-8`).
        let mut stt_ready_for_next = false;
        let mut transcribed = false;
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
            if stt.pending_auto_enable_auto_transcribe {
                stt.pending_auto_enable_auto_transcribe = false;
                self.ctx.stt_download_confirmed = true;
                if !self.ctx.state.auto_transcribe_import {
                    self.ctx.state.auto_transcribe_import = true;
                    let _ = save_persisted_settings(
                        &self.ctx.state.settings_dir,
                        &self.ctx.state.to_persisted_settings(),
                    );
                    self.ctx.layout_dirty = true;
                    self.ctx.needs_render = true;
                }
            }
            if let Some((project, clip_id, tr)) = stt.pending_transcript.take() {
                let state = &mut self.ctx.state;
                if state.doc.project.id == project {
                    let mut next = state.doc.clone();
                    match openscreen_app::local_stt::apply_recognition(&mut next, tr, clip_id.as_deref()) {
                        Ok(()) => {
                            let prev = std::mem::replace(&mut state.doc, next);
                            state.history.push_snapshot("Whisper STT Transcript", prev);
                            transcribed = true;
                            state.dirty = true;
                            state.scene_dirty = true;
                            self.ctx.layout_dirty = true;
                            self.ctx.needs_render = true;
                        }
                        Err(err) => {
                            state.status_banner = Some(err.to_string());
                            stt.pending_error = Some(err.to_string());
                        }
                    }
                }
            }
            if let Some((project, found)) = stt.pending_voice.take() {
                let state = &mut self.ctx.state;
                if state.doc.project.id == project && openscreen_core::stt::learn(&mut state.doc, found) {
                    state.scene_dirty = true;
                    self.ctx.layout_dirty = true;
                    self.ctx.needs_render = true;
                }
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
        if transcribed {
            find_silences(&self.ctx);
        }
        if stt_ready_for_next && !self.ctx.stt_cancel.load(Ordering::Relaxed) {
            if let Some(next_aid) = self.ctx.stt_queue.pop_front() {
                spawn_stt_transcription(&mut self.ctx, Some(&next_aid), true);
            }
        }
        // Poll live ACP session events cleanly without blocking the Win32 UI thread.
        if self.ctx.state.acp.phase == crate::acp_ui::AcpConnectionPhase::Connected
            || self.ctx.state.acp.streaming
        {
            let drained_events = if let Ok(ctrl) = self.ctx.acp_controller.try_lock() {
                ctrl.poll_events()
            } else {
                Vec::new()
            };
            if !drained_events.is_empty() {
                let mut scroll_feed = false;
                for ev in drained_events {
                    if matches!(
                        ev,
                        openscreen_acp::AcpEvent::TextDelta { .. }
                            | openscreen_acp::AcpEvent::ThoughtDelta { .. }
                            | openscreen_acp::AcpEvent::ToolCallStart { .. }
                            | openscreen_acp::AcpEvent::ToolCallUpdate { .. }
                            | openscreen_acp::AcpEvent::TurnComplete { .. }
                            | openscreen_acp::AcpEvent::Error { .. }
                    ) {
                        scroll_feed = true;
                    }
                    let _ = self.ctx.state.apply_acp_event(ev);
                }
                if scroll_feed {
                    self.ctx.state.chat_scroll_y = 100_000.0;
                }
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
        }
        // Poll async ACP / STT / TTS / translation background job outputs.
        if let Ok(mut ai) = self.ctx.ai_job.lock() {
            if let Some((gen, hid, res)) = ai.pending_acp_connect.take() {
                if gen == self.ctx.acp_connect_gen.load(Ordering::SeqCst) {
                    match res {
                        Ok(outcome) => {
                            let agent_label = outcome.agent_name.clone();
                            self.ctx.state.acp.apply_connect_outcome(hid, outcome);
                            self.ctx.state.chat_scroll_y = 100_000.0;
                            self.ctx.state.status_banner =
                                Some(format!("Connected ACP agent: {agent_label}"));
                            let now = utc_iso_now();
                            self.ctx.state.acp.sync_to_session_record(
                                self.ctx.state.chat_sessions.active_session_mut(),
                                &now,
                            );
                            let _ = self
                                .ctx
                                .state
                                .chat_sessions
                                .save(&self.ctx.state.settings_dir);
                        }
                        Err(err) => {
                            self.ctx.state.acp.apply_connect_error(&hid, err.clone());
                            self.ctx.state.status_banner =
                                Some(format!("ACP connect failed: {err}"));
                        }
                    }
                    self.ctx.layout_dirty = true;
                    self.ctx.needs_render = true;
                    self.ctx.uia_deferred = true;
                }
            }
            if let Some(snap) = ai.pending_acp_detection.take() {
                self.ctx.state.acp.detection = snap;
                self.ctx.state.acp.status_message = Some("Checked ACP harnesses".into());
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
            if let Some(reg_res) = ai.pending_acp_registry.take() {
                self.ctx.state.acp.registry_loading = false;
                match reg_res {
                    Ok(agents) => {
                        self.ctx.state.acp.registry_error = None;
                        self.ctx.state.acp.registry_agents = agents;
                    }
                    Err(err) => {
                        self.ctx.state.acp.registry_error = Some(err);
                    }
                }
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
            if let Some(inst_res) = ai.pending_acp_opencode_install.take() {
                self.ctx.state.acp.installing_opencode = false;
                match inst_res {
                    Ok(path) => {
                        let path_str = path.to_string_lossy().into_owned();
                        self.ctx.state.acp.config.managed_opencode_path = Some(path_str);
                        let _ = self.ctx.state.acp.persist_config(&self.ctx.state.settings_dir);
                        self.ctx.state.acp.detection = crate::acp_runtime::detect_harnesses_for_app(
                            &self.ctx.state.settings_dir,
                            self.ctx.state.fal_key_saved,
                        );
                        self.ctx.state.acp.install_error = None;
                        self.ctx.state.acp.install_status = Some(format!(
                            "Installed OpenCode to {}",
                            path.display()
                        ));
                        self.ctx.state.status_banner = Some("OpenCode installed & ready".into());
                    }
                    Err(err) => {
                        self.ctx.state.acp.install_status = None;
                        self.ctx.state.acp.install_error = Some(err.clone());
                        self.ctx.state.status_banner =
                            Some(format!("OpenCode install failed: {err}"));
                    }
                }
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
            }
            if let Some(send_err) = ai.pending_acp_send_error.take() {
                let _ = self.ctx.state.apply_acp_event(openscreen_acp::AcpEvent::Error {
                    code: openscreen_acp::AcpErrorKind::ProtocolError,
                    message: send_err,
                    remediation: None,
                    suggest_fal_fallback: false,
                });
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
                self.ctx.uia_deferred = true;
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
            if let Some(msg) = ai.pending_status.take() {
                // The recording bar announced the update check: give it the answer too.
                if self.ctx.hud.checking_for_updates {
                    self.ctx.hud.checking_for_updates = false;
                    self.ctx.hud.status_notice = Some(msg.clone());
                    self.ctx.hud_needs_paint = true;
                }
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
            if let Some(url) = ai.pending_update_url.take() {
                self.ctx.state.available_update_url = Some(url);
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            if let Some(staged) = ai.pending_update_staged_path.take() {
                self.ctx.state.available_update_staged_path = Some(staged);
            }
            if let Some(sha) = ai.pending_update_sha256.take() {
                self.ctx.state.available_update_sha256 = Some(sha);
            }
            if let Some(ver) = ai.pending_update_version.take() {
                self.ctx.state.available_update_version = Some(ver.clone());
                self.ctx.hud.available_update_version = Some(ver);
                self.ctx.hud.recompute_layout();
                self.ctx.hud_needs_paint = true;
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
            if let Some(dialog_state) = ai.pending_update_dialog_state.take() {
                update_dialog::update_dialog_set_state(&self.ctx, dialog_state);
            }
            let mut tr_batches: Vec<(String, String, BTreeMap<String, String>)> =
                std::mem::take(&mut ai.pending_caption_translations);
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
                        Some(crate::transcript_ops::DEFAULT_FAL_TRANSLATE_MODEL.to_string()),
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
            if let Some(tr) = ai.pending_transcript.take() {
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
                        clip_media_path,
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
                            openscreen_core::document::InsertedWebcamMode::HideWebcam,
                            Some(&clip_media_path),
                            None,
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
                        let speech_dur = if res.outcome.speech_duration_sec > 0.1 {
                            res.outcome.speech_duration_sec
                        } else {
                            res.outcome.duration_sec
                        };
                        let attach_res = crate::transcript_ops::attach_generated_avatar_clip_to_doc(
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
                        );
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
                && self.ctx.state.settings_tab == SettingsTab::VoiceLipSync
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
            if completed.restart {
                start_replacement_take(&mut self.ctx, completed);
            } else {
                complete_wgc_recording_stop(self.editor_hwnd, &mut self.ctx, completed);
            }
        }

        // Advance playback clock smoothly when playing & update floating countdown, marquee, mic meter & live camera.
        let now = Instant::now();
        if let Some(exp) = self.ctx.status_pill_expires_at {
            if now >= exp {
                self.ctx.status_pill_expires_at = None;
                let sp_dpi = window_dpi(self.ctx.status_pill_hwnd);
                let _ = self
                    .ctx
                    .gpu
                    .render_clear_to_presenter(&self.ctx.status_pill_presenter, sp_dpi);
                unsafe {
                    let _ = ShowWindow(self.ctx.status_pill_hwnd, SW_HIDE);
                }
            }
        }
        if let Some((target_mode, from_editor, deadline)) = self.ctx.rec_countdown_pending {
            if now >= deadline {
                // PR #1632: Transition from countdown digit directly into the ~1.3s target-display
                // marquee sweep (total 1.4s with fade-out margin) BEFORE arming WGC capture.
                self.ctx.rec_countdown_pending = None;
                self.ctx.state.rec_countdown_remaining = None;
                self.ctx.rec_marquee_pending = Some((target_mode, from_editor, now));
                let cd_dpi = window_dpi(self.ctx.countdown_hwnd);
                if let Err(err) = self.ctx.gpu.render_marquee_to_presenter(
                    &self.ctx.countdown_presenter,
                    0,
                    cd_dpi,
                ) {
                    eprintln!("[win_shell] render_marquee_to_presenter failed: {err:#}");
                }
                self.ctx.needs_render = true;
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
        } else if let Some((target_mode, from_editor, marquee_start)) = self.ctx.rec_marquee_pending
        {
            let elapsed_ms = now.saturating_duration_since(marquee_start).as_millis() as u64;
            if elapsed_ms >= openscreen_app::hud_bounds::RECORDING_MARQUEE_TOTAL_MS {
                // PR #1632 invariant: atomically clear the overlay backbuffer and hide the window
                // BEFORE frame 1 of WGC capture arms.
                self.ctx.rec_marquee_pending = None;
                let cd_dpi = window_dpi(self.ctx.countdown_hwnd);
                let _ = self
                    .ctx
                    .gpu
                    .render_clear_to_presenter(&self.ctx.countdown_presenter, cd_dpi);
                unsafe {
                    let _ = UnregisterHotKey(self.editor_hwnd, HOTKEY_CANCEL_COUNTDOWN_ID);
                    let _ = ShowWindow(self.ctx.countdown_hwnd, SW_HIDE);
                }
                self.ctx.needs_render = true;
                start_wgc_recording_now(self.editor_hwnd, &mut self.ctx, target_mode, from_editor);
                settle_replaced_take(&mut self.ctx);
            } else {
                let cd_dpi = window_dpi(self.ctx.countdown_hwnd);
                if let Err(err) = self.ctx.gpu.render_marquee_to_presenter(
                    &self.ctx.countdown_presenter,
                    elapsed_ms,
                    cd_dpi,
                ) {
                    eprintln!("[win_shell] render_marquee_to_presenter failed: {err:#}");
                }
            }
        }
        let hud_vis = is_hud_on_screen(self.hud_hwnd);
        let hud_dev_open = hud_vis
            && matches!(self.ctx.hud.open_popover, HudPopoverKind::DeviceSettings);
        let editor_vis = unsafe { IsWindowVisible(self.editor_hwnd) }.as_bool();

        // Persistent event-driven WASAPI VU meter bound to the exact SELECTED microphone device.
        // Stays active for a visible HUD with mic enabled (not just Settings open), while yielding
        // cleanly during countdown/startup/active capture handoff to `wgc-capture.exe`.
        let want_mic_meter = self.ctx.capture.is_none()
            && !self.ctx.capture_starting
            && self.ctx.rec_countdown_pending.is_none()
            && self.ctx.narration_mic.is_none()
            && !self.ctx.hud.saving
            && ((editor_vis
                && self.ctx.state.mode == EditorWorkspaceMode::Rec
                && self.ctx.state.rec_mic)
                || ((hud_dev_open || (hud_vis && self.ctx.hud.mic_enabled))
                    && !self.ctx.state.rec_mic_devices.is_empty()));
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
                    && self.ctx.state.mode == EditorWorkspaceMode::Rec
                {
                    self.ctx.needs_render = true;
                }
                if hud_vis && (hud_dev_open || self.ctx.hud.mic_enabled) {
                    self.ctx.hud_needs_paint = true;
                }
            }
        } else {
            self.ctx.mic_ctrl.set_desired(None);
            if self.ctx.narration_mic.is_none()
                && (self.ctx.state.rec_mic_level > 0.0 || self.ctx.hud.mic_level > 0.0)
            {
                self.ctx.state.rec_mic_level = 0.0;
                self.ctx.hud.mic_level = 0.0;
                if hud_vis {
                    self.ctx.hud_needs_paint = true;
                }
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
                && self.ctx.state.settings_tab == SettingsTab::VoiceLipSync
                && self.ctx.state.avatar_capture_recording
            {
                let elapsed = self
                    .ctx
                    .avatar_rec_started
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                if let Some(video) = self.ctx.avatar_video.as_mut() {
                    video.push(elapsed, &frame);
                }
                // Grab a sharp settled frame around 0.8–4.0s (or first available frame).
                if self.ctx.avatar_best_frame.is_none() || (0.8..=4.0).contains(&elapsed) {
                    self.ctx.avatar_best_frame = Some(frame);
                }
                self.ctx.needs_render = true;
            }
        }
        drain_mcp_live_requests(&mut self.ctx);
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
                self.ctx.state.settings_tab = SettingsTab::VoiceLipSync;
                self.ctx.state.dialog_scroll_y = 0.0;
                self.ctx.state.open_dropdown = None;
                self.ctx.state.avatar_status_msg =
                    "Ready to record a 10s video and voice sample."
                        .into();
                unsafe {
                    if self.ctx.capture.is_none() && !self.ctx.hud.saving {
                        self.ctx.hud.visible = false;
                        let _ = ShowWindow(self.hud_hwnd, SW_HIDE);
                    }
                    let _ = ShowWindow(
                        self.editor_hwnd,
                        show_cmd_for_window(IsIconic(self.editor_hwnd).as_bool()),
                    );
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
                    find_silences(&self.ctx);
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
        // Guided capture timer + safety auto-cancel if modal/tab closed.
        if self.ctx.state.avatar_capture_recording || self.ctx.avatar_rec.is_some() {
            let still_on_avatar_tab = self.ctx.state.dialog == ActiveDialog::Settings
                && self.ctx.state.settings_tab == SettingsTab::VoiceLipSync;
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

        if let Some(rx) = &self.ctx.audio_silence_rx {
            match rx.try_recv() {
                Ok((proj_id, clip_count, scan)) => {
                    self.ctx.audio_silence_rx = None;
                    self.ctx.state.audio_silence_scanning = false;
                    if self.ctx.state.doc.project.id == proj_id {
                        if self.ctx.state.doc.timeline.clips.len() != clip_count {
                            self.ctx.state.status_banner = Some(
                                self.ctx
                                    .state
                                    .tr(
                                        "timeline.toolbar.silenceCutsNewRecording",
                                        "No silences cut: a recording was added during the analysis. Run Cut silences again",
                                    )
                                    .to_string(),
                            );
                        } else if scan.cuts.is_empty() {
                            let msg = if scan.skipped_reason.as_deref() == Some("no_audio") {
                                self.ctx
                                    .state
                                    .tr(
                                        "timeline.toolbar.noRecordedSound",
                                        "No recorded sound to cut silences from",
                                    )
                                    .to_string()
                            } else {
                                self.ctx
                                    .state
                                    .tr("timeline.toolbar.noSilences", "No silences to cut")
                                    .to_string()
                            };
                            self.ctx.state.status_banner = Some(msg);
                        } else {
                            let n = scan.cuts.len();
                            let dur_str = format!("{:.1}", scan.total_cut_sec);
                            if let Err(err) = self.ctx.state.apply_command(
                                DocumentCommand::ApplyAudioSilenceCuts { cuts: scan.cuts },
                            ) {
                                self.ctx.state.status_banner = Some(format!("{err}"));
                            } else {
                                let tpl = if n == 1 {
                                    self.ctx.state.tr(
                                        "timeline.toolbar.cutSilence",
                                        "Cut {{count}} silence ({{duration}} s)",
                                    )
                                } else {
                                    self.ctx.state.tr(
                                        "timeline.toolbar.cutSilencePlural",
                                        "Cut {{count}} silences ({{duration}} s)",
                                    )
                                };
                                self.ctx.state.status_banner = Some(
                                    tpl.replace("{{count}}", &n.to_string())
                                        .replace("{{duration}}", &dur_str),
                                );
                            }
                        }
                        self.ctx.layout_dirty = true;
                        self.ctx.needs_render = true;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.ctx.audio_silence_rx = None;
                    self.ctx.state.audio_silence_scanning = false;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        let wave_vp = {
            let track_w = self
                .ctx
                .cached_layout
                .as_ref()
                .map(|(_, _, _, l)| l.scrub_track.width as f64)
                .unwrap_or(960.0)
                .max(120.0);
            let total_dur = raw_timeline_duration_sec(&self.ctx.state.doc).max(1.0);
            let vis_span =
                (total_dur / (self.ctx.state.timeline_zoom.max(1.0) as f64)).max(0.25);
            let max_scroll = (total_dur - vis_span).max(0.0);
            let scroll_s = (self.ctx.state.timeline_scroll_x as f64).clamp(0.0, max_scroll);
            openscreen_core::clip_wave::WaveViewport {
                px_per_sec: track_w / vis_span,
                visible_start_sec: scroll_s,
                visible_end_sec: (scroll_s + vis_span).min(total_dur),
            }
        };
        if self
            .ctx
            .state
            .clip_waves
            .poll_viewport(&self.ctx.state.doc, wave_vp)
        {
            self.ctx.needs_render = true;
        }
        if self.ctx.state.echo_cancellation_enabled || self.ctx.state.aec_computing {
            let prev_computing = self.ctx.state.aec_computing;
            let aec_status = openscreen_app::aec_cache::poll_aec_for_doc(&self.ctx.state.doc);
            self.ctx.state.aec_computing = aec_status.computing;
            if prev_computing && !aec_status.computing {
                sync_audio_settings_to_mixer(&self.ctx.state, &self.ctx.audio);
                spawn_decode_audio_for_doc_opts(&self.ctx.state.doc, &self.ctx.audio, false);
                self.ctx.needs_render = true;
            }
        }
        // Single authoritative 1.000× master playback clock:
        // - When WASAPI render thread is active, it alone advances `clock.timeline_sec` at exact
        //   hardware sample rate and publishes hardware-padding-compensated heard time atomically.
        //   The UI thread NEVER adds `dt` on top of WASAPI and NEVER calls `seek()` during playback!
        // - Only when WASAPI is unavailable (headless/no audio endpoint) do we advance via wall `dt`.
        if self.ctx.state.playing
            && !matches!(self.ctx.state.active_drag, Some(ActiveDrag::TimelineScrub))
        {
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

        if let Some(path) = self.ctx.received_project.take() {
            open_received_project(&mut self.ctx, path);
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

        // Animate visible progress indicators without rebuilding the layout.
        if (self.ctx.state.layout_avatar_busy && self.ctx.state.facet == InspectorFacet::Layout)
            || (self.ctx.state.narration.generating() && self.ctx.state.narration_panel())
        {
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

        // Poll armed global Editor hover tooltip (`400 ms` delay, zero spin-loop)
        if self.ctx.state.poll_hover_tooltip(Instant::now()) {
            self.ctx.needs_render = true;
        }
        if self
            .ctx
            .export_copy_feedback_until
            .is_some_and(|until| Instant::now() >= until)
        {
            self.ctx.export_copy_feedback_until = None;
            if self.ctx.state.export_copy_feedback.take().is_some() {
                self.ctx.layout_dirty = true;
                self.ctx.needs_render = true;
            }
        }

        // Animated wallpapers follow `programme_t` strictly during playback/scrub so Preview ==
        // Export and paused/idle windows block cleanly in `MsgWaitForMultipleObjectsEx`.
        let dpi = window_dpi(self.editor_hwnd);
        let mut unexpected_err: Option<String> = None;
        if let Some(cap) = &mut self.ctx.capture {
            if let Some(err_msg) = cap.process.has_exited_unexpectedly() {
                unexpected_err = Some(err_msg);
            } else {
                self.ctx.hud.elapsed_sec = cap.process.active_elapsed_sec();
                if hud_vis && self.ctx.hud_last_timer_paint.elapsed().as_millis() >= 250 {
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
        if hud_vis {
            if let Some(since) = self.ctx.hud_hover_since {
                if !self.ctx.hud.tooltip_visible && since.elapsed().as_millis() >= 250 {
                    self.ctx.hud.tooltip_visible = true;
                    self.ctx.hud_needs_paint = true;
                }
            }
            if !self.ctx.hud.accessibility.prefers_opaque()
                && !content_protection_disabled_by_env()
                && self.ctx.hud.glass_theme == crate::win_design::HudGlassTheme::Adaptive
                && self.ctx.hud_last_backdrop_sample.elapsed().as_millis() >= 500
            {
                let scale = (window_dpi(self.hud_hwnd) / 96.0).max(1.0);
                let is_dark = sample_hud_backdrop_is_dark(self.ctx.hud.bar_rect, scale);
                if is_dark != self.ctx.hud.adaptive_dark_backdrop {
                    self.ctx.hud.adaptive_dark_backdrop = is_dark;
                    self.ctx.hud_needs_paint = true;
                }
                self.ctx.hud_last_backdrop_sample = Instant::now();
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
        let has_new_video_frame =
            !self.ctx.state.export_running && self.ctx.gpu.has_unrendered_video_frame();
        if unsafe { IsWindowVisible(self.editor_hwnd) }.as_bool()
            && (self.ctx.needs_render
                || (!self.ctx.state.export_running && self.ctx.state.playing)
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
                && !self.ctx.state.narration_panel()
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
            self.ctx.needs_render = matches!(&self.ctx.state.active_drag,
                Some(ActiveDrag::ClipReorder(drag)) if drag.animating());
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
            let hud_vis = is_hud_on_screen(self.hud_hwnd);
            let clip_reorder_animating = matches!(
                &self.ctx.state.active_drag,
                Some(ActiveDrag::ClipReorder(drag)) if drag.animating()
            );
            let wallpaper_motion_active = is_wallpaper_motion_active(&self.ctx.state);
            let active_editor = should_spin_editor_event_loop(
                editor_vis,
                self.ctx.needs_render,
                self.ctx.state.playing,
                clip_reorder_animating,
                self.ctx.state.scene_dirty,
                self.ctx.gpu.has_unrendered_video_frame(),
                wallpaper_motion_active,
                self.ctx.state.export_running,
            );

            let mut handles: [HANDLE; 2] = [HANDLE::default(); 2];
            let mut n_handles: usize = 0;
            let mut video_idx: Option<usize> = None;
            if !self.ctx.state.export_running {
                if let Some(vev) = self.ctx.gpu.video_ready_event() {
                    video_idx = Some(n_handles);
                    handles[n_handles] = vev;
                    n_handles += 1;
                }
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
                // Idle, stationary drag, active export, or HUD-only: event-driven ~0% CPU wait
                // waking immediately on Win32 input, background video worker completion, or camera arrival!
                let mut timeout_ms = if self.ctx.rec_countdown_pending.is_some()
                    || self.ctx.rec_marquee_pending.is_some()
                    || self.ctx.status_pill_expires_at.is_some()
                    || hud_vis
                    || self.ctx.capture.is_some()
                    || self.ctx.hud.saving
                {
                    16
                } else if self.ctx.state.export_running {
                    // ~10 Hz progress modal poll while export owns the GPU (`EXP-P0-1`).
                    100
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
        if let Some(ah) = self.ctx.about_hwnd.take() {
            unsafe {
                let _ = DestroyWindow(ah);
            }
        }
        if let Some(uh) = self.ctx.update_dialog_hwnd.take() {
            unsafe {
                let _ = DestroyWindow(uh);
            }
        }
        self.ctx.acp_connect_gen.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut acp) = self.ctx.acp_controller.lock() {
            acp.disconnect();
        }
        self.ctx.mcp_live_host.detach();
        self.ctx.mcp_runtime.set_live_editor(None);
        self.ctx.mcp_runtime.set_live_capture(None);
        self.ctx.mcp_runtime.stop_all();
        if let Some(mut child) = self.ctx.whisper_child.take() {
            let _ = child.kill();
        }
        unsafe {
            unregister_all_global_hotkeys(self.editor_hwnd);
            let _ = UnregisterHotKey(self.editor_hwnd, HOTKEY_CANCEL_COUNTDOWN_ID);
            let _ = DestroyWindow(self.ctx.cam_preview_hwnd);
            let _ = DestroyWindow(self.ctx.countdown_hwnd);
            let _ = DestroyWindow(self.ctx.status_pill_hwnd);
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

#[cfg(feature = "compositor-bridge")]
fn begin_export_preview_pause(ctx: &mut EditorWindowCtx) {
    let was_playing = ctx.state.playing;
    if was_playing {
        ctx.state.playing = false;
        ctx.audio_clock.set_playing(false, ctx.state.timeline_sec);
        if !ctx.audio_clock.is_wasapi_active() {
            if let Ok(mut g) = ctx.audio.lock() {
                g.clock.playing = false;
            }
        }
    }
    ctx.gpu.set_export_preview_paused(true);
    ctx.export_preview.begin_export(was_playing, Instant::now());
}

fn end_export_preview_pause(ctx: &mut EditorWindowCtx) {
    let restore_playing = ctx.export_preview.end_export();
    ctx.gpu.set_export_preview_paused(false);
    if restore_playing {
        ctx.state.playing = true;
        ctx.audio_clock.set_playing(true, ctx.state.timeline_sec);
        if !ctx.audio_clock.is_wasapi_active() {
            if let Ok(mut g) = ctx.audio.lock() {
                g.clock.seek(ctx.state.timeline_sec, &ctx.state.doc);
                g.clock.playing = true;
            }
        }
    }
}

fn ensure_cached_layout(
    ctx: &mut EditorWindowCtx,
    hwnd: HWND,
) -> &Rc<crate::ui_model::EditorLayout> {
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
        if ctx.state.mode == EditorWorkspaceMode::Media {
            // A resized window, new filter or removed asset can shorten the list.
            ctx.state.media_scroll_y = lay.media_grid.offset;
        }
        ctx.cached_layout = Some((w, h, dpi_tenths, Rc::new(lay)));
        ctx.cached_layout_overlays_sec = Some(ctx.state.timeline_sec);
        ctx.layout_dirty = false;
    } else if let Some((_, _, _, ref mut lay_rc)) = ctx.cached_layout {
        // Keep time-dependent layout fields live in O(1) without deep-cloning `EditorLayout`!
        let next_ph = compute_playhead_x(&ctx.state, lay_rc.scrub_track, false);
        let need_ph = (lay_rc.playhead_x - next_ph).abs() > 1e-4;
        let need_ov = !ctx.state.doc.annotations.is_empty()
            && ctx.cached_layout_overlays_sec != Some(ctx.state.timeline_sec);
        if need_ph || need_ov {
            let lay = Rc::make_mut(lay_rc);
            if need_ph {
                lay.playhead_x = next_ph;
            }
            if need_ov {
                lay.overlays = crate::ui_model::project_editor_overlays(
                    &ctx.state,
                    lay.viewport,
                );
                ctx.cached_layout_overlays_sec = Some(ctx.state.timeline_sec);
            }
        }
    }
    &ctx.cached_layout.as_ref().expect("cached layout").3
}

fn current_layout(ctx: &mut EditorWindowCtx, hwnd: HWND) -> Rc<crate::ui_model::EditorLayout> {
    Rc::clone(ensure_cached_layout(ctx, hwnd))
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

/// Append planned auto-zoom regions while rejecting any region that overlaps an
/// already-present zoom (including previously accepted regions from the same batch).
fn append_non_overlapping_zooms(
    zoom_ranges: &mut Vec<openscreen_core::document::AxcutZoomRegion>,
    planned: impl IntoIterator<Item = openscreen_core::document::AxcutZoomRegion>,
) -> usize {
    let mut added = 0usize;
    for z in planned {
        let overlaps = zoom_ranges
            .iter()
            .any(|existing| existing.start_ms < z.end_ms && existing.end_ms > z.start_ms);
        if !overlaps {
            zoom_ranges.push(z);
            added += 1;
        }
    }
    added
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

fn begin_timeline_scrub(
    hwnd: HWND,
    ctx: &mut EditorWindowCtx,
    layout: &crate::ui_model::EditorLayout,
    x: f32,
    clear_selection: bool,
) {
    if clear_selection {
        ctx.state.selected_id = None;
    }
    ctx.state.focused_input = None;
    ctx.state.selected_transcript_word_id = None;
    ctx.state.transcript_prose_selected_ids.clear();
    let sec = scrub_sec_from_x(&ctx.state, layout, x);
    if ctx.state.playing {
        // Pause audio output during active scrub so WASAPI neither glitches nor
        // pulls the playhead back; `finish_active_drag` resumes from the dropped time.
        ctx.audio_clock.set_playing(false, sec);
        if !ctx.audio_clock.is_wasapi_active() {
            if let Ok(mut g) = ctx.audio.try_lock() {
                g.clock.playing = false;
            }
        }
    }
    seek_timeline_lock_free(ctx, sec);
    ctx.last_scrub_mouse_instant = Some(Instant::now());
    ctx.state.active_drag = Some(ActiveDrag::TimelineScrub);
    let scale = (window_dpi(hwnd) / 96.0).max(1.0);
    ctx.gpu
        .submit_async_video_target(&ctx.state, layout, scale, false);
    let next_cur = resolve_editor_cursor(&ctx.state, layout, x, layout.scrub_track.y);
    if next_cur != ctx.current_cursor {
        ctx.current_cursor = next_cur;
        apply_native_cursor(next_cur);
    }
    unsafe { SetCapture(hwnd) };
}

/// Unified drag completion used by `WM_LBUTTONUP`, `WM_CAPTURECHANGED`, `WM_CANCELMODE`,
/// and the `WM_MOUSEMOVE` (`MK_LBUTTON == 0`) safety guard so `active_drag` can NEVER
/// remain stuck and deferred post-scrub UIA (`timeline.scrub`) always syncs immediately.
fn finish_active_drag(ctx: &mut EditorWindowCtx, hwnd: HWND, release_capture: bool, release_x: Option<f32>) {
    if let Some(drag) = ctx.state.active_drag.take() {
        if matches!(drag, ActiveDrag::TimelineScrub) {
            if ctx.state.playing {
                let sec = ctx.state.timeline_sec;
                ctx.audio_clock.request_seek(sec);
                ctx.audio_clock.set_playing(true, sec);
                if !ctx.audio_clock.is_wasapi_active() {
                    if let Ok(mut g) = ctx.audio.try_lock() {
                        g.clock.seek(sec, &ctx.state.doc);
                        g.clock.playing = true;
                    }
                }
            }
        } else if let ActiveDrag::PanelResize(_) = drag {
            let _ = ctx.state.panel_sizes.save(&ctx.state.settings_dir);
        } else if let ActiveDrag::MediaCardDrag {
            asset_id,
            cur_x,
            cur_y,
            ..
        } = drag
        {
            let layout = current_layout(ctx, hwnd);
            if layout.timeline_dock.contains(cur_x, cur_y) {
                add_library_clip(ctx, &asset_id);
            }
        } else if let ActiveDrag::Level(level) = drag {
            // Capture loss, cancellation and Escape leave the line as it was.
            if release_x.is_none() {
                ctx.state.level_stretch = None;
            }
            if let Some(edit) = release_x.and_then(|_| level.release(&ctx.state.doc)) {
                if let Err(err) = ctx.state.apply_command(edit) {
                    eprintln!("[win_shell] level line failed: {err:#}");
                }
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
            }
        } else if let ActiveDrag::ClipReorder(mut reorder) = drag {
            // Capture loss, cancellation and Escape discard the visual preview.
            if let Some(x) = release_x {
                reorder.update(x, Instant::now());
                if reorder.click() {
                    narration_input::select_clip(ctx, &reorder.clip_id, false);
                } else if let Some(to_index) = reorder.destination() {
                    if let Err(err) = ctx.state.apply_command(DocumentCommand::ReorderClip {
                        clip_id: reorder.clip_id,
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
        } else if let ActiveDrag::PreviewAnnotation { orig_doc, .. } = drag {
            let orig = *orig_doc;
            if ctx.state.doc != orig {
                ctx.state.history.push_snapshot("Edit annotation", orig);
                ctx.state.dirty = true;
                ctx.state.scene_dirty = true;
            }
        } else if let ActiveDrag::PreviewWebcamPip { .. } = drag {
            if let Some((label, orig_doc)) = ctx.drag_undo_snapshot.take() {
                if ctx.state.doc != orig_doc {
                    ctx.state.history.push_snapshot(label, orig_doc);
                    ctx.state.dirty = true;
                    ctx.state.scene_dirty = true;
                }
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
                if ctx.state.doc.timeline.trim_ranges != orig_doc.timeline.trim_ranges
                    || ctx.state.doc.timeline.speed_ranges != orig_doc.timeline.speed_ranges
                {
                    ctx.gpu.reset_compositor_session();
                }
                ctx.state.history.push_snapshot(label, orig_doc);
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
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
        if let Some((hx, hy)) = ctx.state.hover_point {
            let next_cur = resolve_editor_cursor(&ctx.state, &layout, hx, hy);
            if next_cur != ctx.current_cursor {
                ctx.current_cursor = next_cur;
                apply_native_cursor(next_cur);
            }
        }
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
                    let _ = ShowWindow(hwnd, show_cmd_for_window(IsIconic(hwnd).as_bool()));
                    let _ = SetForegroundWindow(hwnd);
                } else {
                    ctx.hud.recompute_layout();
                    show_or_restore_hud(ctx, true, true);
                }
            }
            return LRESULT(0);
        }
        if msg != 0 && msg == ctx.taskbar_created_msg {
            let is_rec = ctx.capture.is_some();
            let icon = if is_rec {
                ctx.tray_icon_rec
            } else {
                ctx.tray_icon_idle
            };
            let tip = if is_rec { "Recording..." } else { "OpenScreen" };
            register_tray_icon(hwnd, icon, tip);
            return LRESULT(0);
        }
        match msg {
            WM_NCCALCSIZE if wparam.0 != 0 && lparam.0 != 0 => {
                if unsafe { IsZoomed(hwnd) }.as_bool() {
                    let params = unsafe { &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS) };
                    let dpi = window_dpi(hwnd).round().max(96.0) as u32;
                    let (pad_x, pad_y) = unsafe {
                        let padded = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                        (
                            GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + padded,
                            GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + padded,
                        )
                    };
                    params.rgrc[0].left += pad_x;
                    params.rgrc[0].top += pad_y;
                    params.rgrc[0].right -= pad_x;
                    params.rgrc[0].bottom -= pad_y;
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
                let scale = (window_dpi(hwnd) / 96.0).max(1.0);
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
                    || layout.topbar_update_btn.contains(lx, ly)
                    || layout.settings_btn.contains(lx, ly)
                    || layout.locale_btn.contains(lx, ly)
                    || layout.theme_btn.contains(lx, ly)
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
                let scale = (window_dpi(hwnd) / 96.0).max(1.0);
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
            WM_GETMINMAXINFO if lparam.0 != 0 => {
                let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                mmi.ptMinTrackSize.x = (960.0 * scale).round() as i32;
                mmi.ptMinTrackSize.y = (640.0 * scale).round() as i32;
                return LRESULT(0);
            }
            WM_CLOSE => {
                narration_mic::cancel(ctx);
                if handle_quit_while_recording(ctx) {
                    return LRESULT(0);
                }
                // CHK-1: Never silently drop unsaved changes or an active export on window close!
                guard_or_run_destructive_action(hwnd, ctx, PendingUnsavedAction::Close);
                return LRESULT(0);
            }
            WM_COPYDATA => {
                // Opened from the event loop: this can arrive while a file dialog is up.
                let received = unsafe { received_project_path(ctx.settings_dir_hash, lparam) };
                let Some(path) = received else {
                    return LRESULT(0);
                };
                ctx.received_project = Some(path);
                return LRESULT(1);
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
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                refresh_windows_accessibility(ctx, msg == WM_THEMECHANGED);
            }
            WM_MOVE => {
                persist_editor_window_bounds(hwnd, &ctx.state.settings_dir);
                let layout = current_layout(ctx, hwnd);
                let scale = (window_dpi(hwnd) / 96.0).max(1.0);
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
                show_hotkey_notice_toast(
                    ctx,
                    openscreen_app::hud_bounds::HotkeyNoticeKind::ToggleHud,
                    Some(crate::shortcuts_store::ShortcutActionId::ToggleRecording),
                );
                return LRESULT(0);
            }
            WM_HOTKEY if wparam.0 as i32 == HOTKEY_CANCEL_COUNTDOWN_ID => {
                cancel_countdown(ctx);
                return LRESULT(0);
            }
            WM_HOTKEY if wparam.0 as i32 == HOTKEY_START_REC_ID => {
                if ctx.capture.is_none()
                    && ctx.rec_countdown_pending.is_none()
                    && ctx.rec_marquee_pending.is_none()
                    && !ctx.hud.saving
                {
                    if !ctx.hud.source_chosen {
                        if ctx.state.rec_sources.is_empty() {
                            refresh_hardware_devices(&mut ctx.state);
                        }
                        if let Some((idx, src)) = ctx
                            .state
                            .rec_sources
                            .iter()
                            .enumerate()
                            .find(|(_, s)| s.source_type != "window" && s.is_primary)
                            .or_else(|| ctx.state.rec_sources.iter().enumerate().next())
                        {
                            ctx.state.rec_source_idx = idx;
                            ctx.state.rec_source_chosen = true;
                            ctx.hud.source_chosen = true;
                            ctx.hud.source_is_window = src.source_type == "window";
                            ctx.hud.source_label = format_hud_source_label(&src.label);
                            ctx.hud.recompute_layout();
                        }
                    }
                    if ctx.hud.source_chosen {
                        show_hotkey_notice_toast(
                            ctx,
                            openscreen_app::hud_bounds::HotkeyNoticeKind::Started,
                            Some(crate::shortcuts_store::ShortcutActionId::StartRecording),
                        );
                        start_wgc_recording(hwnd, ctx, RecTargetMode::NewProject, false);
                    } else {
                        show_main_window(ctx);
                        show_hotkey_notice_toast(
                            ctx,
                            openscreen_app::hud_bounds::HotkeyNoticeKind::SelectSource,
                            Some(crate::shortcuts_store::ShortcutActionId::StartRecording),
                        );
                    }
                }
                return LRESULT(0);
            }
            WM_HOTKEY if wparam.0 as i32 == HOTKEY_PAUSE_RESUME_ID => {
                if ctx.capture.is_some() && !ctx.hud.saving {
                    let was_paused = ctx.hud.paused;
                    execute_hud_action(ctx.hud_hwnd, ctx, HudHitAction::PauseResume);
                    let kind = if was_paused {
                        openscreen_app::hud_bounds::HotkeyNoticeKind::Resumed
                    } else {
                        openscreen_app::hud_bounds::HotkeyNoticeKind::Paused
                    };
                    show_hotkey_notice_toast(
                        ctx,
                        kind,
                        Some(crate::shortcuts_store::ShortcutActionId::PauseResumeRecording),
                    );
                }
                return LRESULT(0);
            }
            WM_HOTKEY if wparam.0 as i32 == HOTKEY_STOP_REC_ID => {
                if ctx.rec_countdown_pending.is_some() || ctx.rec_marquee_pending.is_some() {
                    cancel_countdown(ctx);
                } else if ctx.capture.is_some() && !ctx.hud.saving {
                    show_hotkey_notice_toast(
                        ctx,
                        openscreen_app::hud_bounds::HotkeyNoticeKind::Stopped,
                        Some(crate::shortcuts_store::ShortcutActionId::StopRecording),
                    );
                    finish_wgc_recording(hwnd, ctx, false);
                }
                return LRESULT(0);
            }
            WM_HOTKEY if wparam.0 as i32 == HOTKEY_ADD_MARKER_ID => {
                add_live_recording_marker(ctx, true);
                return LRESULT(0);
            }
            WM_APP_LIVE_KEYSTROKE => {
                let latest = ctx
                    .live_keystroke_queue
                    .lock()
                    .ok()
                    .and_then(|mut q| {
                        let mut last = None;
                        while let Some(lbl) = q.pop_front() {
                            last = Some(lbl);
                        }
                        last
                    });
                if let Some(label) = latest {
                    if ctx.capture.is_some() && !ctx.hud.paused && ctx.state.rec_keystrokes_enabled {
                        show_status_pill(ctx, &label, None, "neutral", 1_200);
                    }
                }
                return LRESULT(0);
            }
            notes_window::WM_NOTES_WINDOW_CLOSED => {
                ctx.state.notes_window_open = false;
                ctx.hud.notes_open = false;
                ctx.hud_needs_paint = true;
                ctx.needs_render = true;
                return LRESULT(0);
            }
            about_window::WM_ABOUT_SAVE_DIAGNOSTICS => {
                let msg = write_diagnostics_bundle(&ctx.state);
                about_window::set_about_window_status(ctx, msg.clone());
                ctx.state.status_banner = Some(msg);
                ctx.needs_render = true;
                return LRESULT(0);
            }
            update_dialog::WM_UPDATE_DIALOG_TRIGGER_INSTALL => {
                if let Some(reason) = windows_update_install_block_reason(ctx) {
                    ctx.state.status_banner = Some(reason.into());
                    ctx.needs_render = true;
                    update_dialog::update_dialog_set_state(
                        ctx,
                        update_dialog::UpdateDialogState::InstallBlocked {
                            current_version: crate::settings_store::APP_VERSION.to_string(),
                            new_version: ctx
                                .state
                                .available_update_version
                                .clone()
                                .unwrap_or_default(),
                            reason: reason.to_string(),
                        },
                    );
                } else {
                    update_dialog::hide_update_dialog(ctx);
                    trigger_windows_update_install(quit_dialog_owner(ctx), ctx);
                }
                return LRESULT(0);
            }
            update_dialog::WM_UPDATE_DIALOG_TRIGGER_RETRY => {
                spawn_update_check(ctx, true);
                return LRESULT(0);
            }
            WM_APP_MCP_LIVE => {
                drain_mcp_live_requests(ctx);
                return LRESULT(0);
            }
            WM_APP_CAPTURE_STOPPED
            | WM_APP_DEVICES_READY
            | WM_APP_THUMBS_READY
            | WM_APP_SOURCES_READY
            | WM_APP_UPDATE_CHECK_DONE => {
                ctx.hud_needs_paint = true;
                ctx.needs_render = true;
                return LRESULT(0);
            }
            WM_TRAY_ICON => {
                let ev = (lparam.0 & 0xffff) as u32;
                if ev == WM_LBUTTONDOWN || ev == WM_LBUTTONDBLCLK {
                    show_main_window(ctx);
                } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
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
                    let scale = (window_dpi(hwnd) / 96.0).max(1.0);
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
                if ctx.char_suppressor.take_wm_char() {
                    return LRESULT(0);
                }
                if narration_input::character(ctx,wparam.0 as u16) { return LRESULT(0); }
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
                                | InputFocusTarget::AnnotationText => {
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
                                InputFocusTarget::AcpCustomCommand
                                | InputFocusTarget::AcpCustomArgs => {
                                    handle_ui_hit(
                                        hwnd,
                                        ctx,
                                        UiControlHit::PanelControl(
                                            InspectorControlAction::AcpSaveCustomHarness,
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
                                InputFocusTarget::SpeedMultiplier => {
                                    ctx.state.finish_speed_input(true);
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
                                if matches!(focus, InputFocusTarget::SettingsTtsVoice) {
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
                        Some(InputFocusTarget::SpeedMultiplier | InputFocusTarget::AnnotationText) => {} // Unified text input above.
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
                            ctx.state.media_scroll_y = 0.0;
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
                        Some(InputFocusTarget::AcpCustomCommand) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.acp.custom_command_draft.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.acp.custom_command_draft.pop();
                                }
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                handle_ui_hit(
                                    hwnd,
                                    ctx,
                                    UiControlHit::PanelControl(
                                        InspectorControlAction::AcpSaveCustomHarness,
                                    ),
                                );
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.acp.custom_command_draft.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.acp.custom_command_draft.push(ch);
                            }
                        }
                        Some(InputFocusTarget::AcpCustomArgs) => {
                            if ch == '\x08' {
                                if ctx.input_all_selected {
                                    ctx.state.acp.custom_args_draft.clear();
                                    ctx.input_all_selected = false;
                                } else {
                                    ctx.state.acp.custom_args_draft.pop();
                                }
                            } else if ch == '\r' || ch == '\n' {
                                ctx.input_all_selected = false;
                                handle_ui_hit(
                                    hwnd,
                                    ctx,
                                    UiControlHit::PanelControl(
                                        InspectorControlAction::AcpSaveCustomHarness,
                                    ),
                                );
                            } else if !ch.is_control() {
                                if ctx.input_all_selected {
                                    ctx.state.acp.custom_args_draft.clear();
                                    ctx.input_all_selected = false;
                                }
                                ctx.state.acp.custom_args_draft.push(ch);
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
                        None if !ctx.state.narration_panel()
                            && ctx.state.transcript_caret_ready_for_inline_typing()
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
                ctx.char_suppressor.on_keydown();
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
                let vk = wparam.0 as u16;
                ctx.needs_render = true;
                let repeat = lparam.0 & (1 << 30) != 0;
                if narration_input::key(ctx,vk,ctrl,shift,alt,repeat) { return LRESULT(0); }
                let in_shortcut_capture_ui = ctx.state.dialog == ActiveDialog::Shortcuts
                    || (ctx.state.dialog == ActiveDialog::Settings
                        && ctx.state.settings_tab == SettingsTab::Hotkeys);
                if in_shortcut_capture_ui {
                    if let Some(cap_act) = ctx.state.capturing_shortcut {
                        if matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C) {
                            return LRESULT(0);
                        }
                        if vk == VK_ESCAPE.0 {
                            ctx.state.capturing_shortcut = None;
                            let _ = register_all_global_hotkeys(hwnd, &ctx.state.shortcuts);
                            return LRESULT(0);
                        }
                        let binding = crate::shortcuts_store::ShortcutBinding { vk, ctrl, shift, alt };
                        let draft = ctx
                            .state
                            .shortcuts_draft
                            .get_or_insert_with(|| ctx.state.shortcuts.clone());
                        match draft.validate_rebind(cap_act, binding) {
                            Ok(None) => {
                                draft.bindings.insert(cap_act, binding);
                                ctx.state.shortcut_conflict_error = None;
                                ctx.state.shortcut_pending_swap = None;
                                ctx.state.capturing_shortcut = None;
                                let _ = register_all_global_hotkeys(hwnd, &ctx.state.shortcuts);
                            }
                            Ok(Some(other)) => {
                                ctx.state.shortcut_conflict_error = None;
                                ctx.state.shortcut_pending_swap = Some((cap_act, other, binding));
                                ctx.state.capturing_shortcut = None;
                                let _ = register_all_global_hotkeys(hwnd, &ctx.state.shortcuts);
                            }
                            Err(err) => {
                                ctx.state.shortcut_conflict_error = Some(err.to_string());
                                ctx.state.shortcut_pending_swap = None;
                            }
                        }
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
                if ctx.state.app_menu_open
                    && ctx.state.dialog == ActiveDialog::None
                    && ctx.state.focused_input.is_none()
                {
                    let layout = current_layout(ctx, hwnd);
                    let count = layout.app_menu_items.len();
                    if vk == VK_DOWN.0 && count > 0 {
                        ctx.state.app_menu_focus_idx = Some(match ctx.state.app_menu_focus_idx {
                            Some(i) => (i + 1) % count,
                            None => 0,
                        });
                        ctx.needs_render = true;
                        return LRESULT(0);
                    } else if vk == VK_UP.0 && count > 0 {
                        ctx.state.app_menu_focus_idx = Some(match ctx.state.app_menu_focus_idx {
                            Some(i) => (i + count - 1) % count,
                            None => count - 1,
                        });
                        ctx.needs_render = true;
                        return LRESULT(0);
                    } else if vk == VK_RETURN.0 {
                        if let Some(act) = ctx
                            .state
                            .app_menu_focus_idx
                            .and_then(|i| layout.app_menu_items.get(i))
                            .map(|(a, ..)| *a)
                        {
                            handle_ui_hit(hwnd, ctx, UiControlHit::AppMenuItem(act));
                            ctx.layout_dirty = true;
                            ctx.needs_render = true;
                            return LRESULT(0);
                        }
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
                    if focus == InputFocusTarget::SpeedMultiplier && vk == VK_ESCAPE.0 {
                        ctx.state.finish_speed_input(false);
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                    let spec = EditorPilotState::text_input_spec(focus);
                    let persist_if_settings = |state: &EditorPilotState| {
                        if matches!(focus, InputFocusTarget::SettingsTtsVoice) {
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
                    } else if vk == VK_RETURN.0
                        && (focus == InputFocusTarget::AnnotationText
                            || (focus == InputFocusTarget::ChatInput && shift))
                    {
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
                                Some(
                                    InputFocusTarget::SpeedMultiplier
                                    | InputFocusTarget::AnnotationText,
                                ) => {} // Unified paste above.
                                Some(InputFocusTarget::ProjectTitle) => {
                                    if replace_all {
                                        ctx.state.doc.project.title.clear();
                                    }
                                    ctx.state.doc.project.title.push_str(clean);
                                    ctx.state.dirty = true;
                                }
                                Some(InputFocusTarget::MediaSearch) => {
                                    ctx.state.media_scroll_y = 0.0;
                                    if replace_all {
                                        ctx.state.media_search_query.clear();
                                    }
                                    ctx.state.media_search_query.push_str(clean);
                                }
                                Some(InputFocusTarget::AcpCustomCommand) => {
                                    if replace_all {
                                        ctx.state.acp.custom_command_draft.clear();
                                    }
                                    ctx.state.acp.custom_command_draft.push_str(clean);
                                }
                                Some(InputFocusTarget::AcpCustomArgs) => {
                                    if replace_all {
                                        ctx.state.acp.custom_args_draft.clear();
                                    }
                                    ctx.state.acp.custom_args_draft.push_str(clean);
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
                                Some(InputFocusTarget::LayoutAvatarScript) => {
                                    if replace_all {
                                        ctx.state.layout_avatar_script.clear();
                                    }
                                    ctx.state.layout_avatar_script.push_str(&pasted);
                                    ctx.state.layout_avatar_error.clear();
                                }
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
                                None if !ctx.state.narration_panel()
                                    && ctx.state.transcript_caret_ready_for_inline_typing() => {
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
                            Some(InputFocusTarget::SpeedMultiplier) => ctx.state.text_buffer_for(InputFocusTarget::SpeedMultiplier).unwrap_or_default(),
                            Some(InputFocusTarget::AnnotationText) => ctx.state.text_buffer_for(InputFocusTarget::AnnotationText).unwrap_or_default(),
                            Some(InputFocusTarget::ProjectTitle) => ctx.state.doc.project.title.clone(),
                            Some(InputFocusTarget::MediaSearch) => ctx.state.media_search_query.clone(),
                            Some(InputFocusTarget::AcpCustomCommand) => {
                                ctx.state.acp.custom_command_draft.clone()
                            }
                            Some(InputFocusTarget::AcpCustomArgs) => {
                                ctx.state.acp.custom_args_draft.clone()
                            }
                            Some(InputFocusTarget::SettingsTtsVoice) => ctx.state.tts_voice.clone(),
                            Some(InputFocusTarget::McpPortInput) => ctx.state.mcp_port_draft.clone(),
                            Some(InputFocusTarget::PresetNameInput) => {
                                ctx.state.preset_name_draft.clone()
                            }
                            Some(InputFocusTarget::TranscriptWordEdit) => {
                                ctx.state.transcript_word_edit_draft.clone()
                            }
                            Some(InputFocusTarget::SettingsTtsApiKey) => String::new(),
                            Some(InputFocusTarget::SttVocabulary) => {
                                ctx.state.stt_vocabulary.clone()
                            }
                            Some(InputFocusTarget::LayoutAvatarScript) => {
                                ctx.state.layout_avatar_script.clone()
                            }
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
                // Legacy inline drafts have their own selection shortcuts.
                if !text_editing_active && !ctx.state.narration_panel()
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
                // Standard `Ctrl+,` shortcut opens Settings from anywhere when no dialog or text input is active.
                if !text_editing_active
                    && ctrl
                    && !alt
                    && !shift
                    && vk == 0xBC /* VK_OEM_COMMA */
                    && ctx.state.dialog == ActiveDialog::None
                {
                    let probe = probe_stt_runtime(&ctx.state.settings_dir);
                    ctx.state.stt_status = probe.summary;
                    ctx.state.stt_models_disk_bytes = probe.models_disk_bytes;
                    let vault = open_native_vault();
                    ctx.state.refresh_credential_statuses(vault.as_ref());
                    ctx.state.refresh_google_share_status(vault.as_ref());
                    ctx.state.dialog = ActiveDialog::Settings;
                    ctx.state.dialog_scroll_y = 0.0;
                    ctx.state.clip_picker_open = false;
                    ctx.state.app_menu_open = false;
                    ctx.state.presets_menu_open = false;
                    if ctx.state.settings_tab == SettingsTab::VoiceLipSync {
                        spawn_async_device_refresh(ctx);
                    } else if ctx.state.settings_tab == SettingsTab::Llm {
                        spawn_acp_recheck(ctx);
                    }
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                    return LRESULT(0);
                }
                // Power-user shortcut `Ctrl+I` in Transcript pane opens an empty inline insertion span
                // at the active caret (`#295`); bare typing opens it automatically via `WM_CHAR`.
                if !text_editing_active
                    && ctrl
                    && !alt
                    && !shift
                    && vk == 0x49 /* Ctrl+I */
                    && !ctx.state.narration.generating()
                    && ctx.state.dialog == ActiveDialog::None
                    && ctx.state.facet == InspectorFacet::Transcript
                    && !ctx.state.doc.timeline.clips.is_empty()
                {
                    if ctx.state.playing {
                        toggle_play_pause(ctx);
                    }
                    if ctx.state.narration_panel() {
                        narration_input::action(ctx, crate::narration::Action::Mode(crate::narration::Mode::Insert));
                    } else {
                        ctx.state.begin_inline_transcript_insert(None);
                        spawn_fetch_elevenlabs_voices(ctx, false);
                    }
                    ctx.input_all_selected = false;
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                    return LRESULT(0);
                }
                // Pure Descript (`#295`): while the Transcript caret is active, prevent bare single-key
                // timeline shortcuts (`C`, `S`, `Z`, `V`, `A`, `I`, `M`, etc.) from hijacking typing so
                // Windows delivers the character (including Shift/AltGr/accents) cleanly to `WM_CHAR`.
                let block_transcript_single_key = !ctx.state.narration_panel() && ctx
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
                                    finish_wgc_recording(hwnd, ctx, false);
                                } else {
                                    start_wgc_recording(hwnd, ctx, RecTargetMode::AddToCurrentProject, true);
                                }
                                return LRESULT(0);
                            }
                            ShortcutActionId::StartRecording => {
                                if ctx.capture.is_none()
                                    && ctx.rec_countdown_pending.is_none()
                                    && ctx.rec_marquee_pending.is_none()
                                {
                                    start_wgc_recording(
                                        hwnd,
                                        ctx,
                                        RecTargetMode::AddToCurrentProject,
                                        true,
                                    );
                                }
                                return LRESULT(0);
                            }
                            ShortcutActionId::PauseResumeRecording => {
                                if ctx.capture.is_some() && !ctx.hud.saving {
                                    execute_hud_action(ctx.hud_hwnd, ctx, HudHitAction::PauseResume);
                                }
                                return LRESULT(0);
                            }
                            ShortcutActionId::StopRecording => {
                                if ctx.rec_countdown_pending.is_some()
                                    || ctx.rec_marquee_pending.is_some()
                                {
                                    cancel_countdown(ctx);
                                } else if ctx.capture.is_some() && !ctx.hud.saving {
                                    finish_wgc_recording(hwnd, ctx, false);
                                }
                                return LRESULT(0);
                            }
                            ShortcutActionId::AddMarker => {
                                if ctx.capture.is_some() {
                                    add_live_recording_marker(ctx, true);
                                } else {
                                    ctx.state.apply_panel_action(
                                        InspectorControlAction::AddTimelineMarkerAtPlayhead,
                                    );
                                    ctx.layout_dirty = true;
                                    ctx.needs_render = true;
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
                                narration_input::record_at_playhead(ctx);
                                ctx.char_suppressor.suppress_next();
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
                    if matches!(ctx.state.active_drag, Some(ActiveDrag::ClipReorder(_) | ActiveDrag::Level(_))) {
                        finish_active_drag(ctx, hwnd, true, None);
                        return LRESULT(0);
                    }
                    if ctx.state.open_dropdown.is_none() && ctx.state.level_stretch.take().is_some() {
                        ctx.needs_render = true;
                        ctx.uia_deferred = true;
                        return LRESULT(0);
                    }
                    let _ = ctx.state.dismiss_hover_tooltip(Instant::now(), false);
                    let cancelable_drag = matches!(
                        ctx.state.active_drag,
                        Some(
                            ActiveDrag::LayoutBoundary { .. }
                                | ActiveDrag::PreviewAnnotation { .. }
                                | ActiveDrag::PreviewWebcamPip { .. }
                        )
                    );
                    if cancelable_drag {
                        match ctx.state.active_drag.take() {
                            Some(
                                ActiveDrag::LayoutBoundary { orig_doc, .. }
                                | ActiveDrag::PreviewAnnotation { orig_doc, .. },
                            ) => {
                                ctx.state.doc = *orig_doc;
                                ctx.state.sync_cached_fields_from_doc();
                                ctx.state.scene_dirty = true;
                            }
                            Some(ActiveDrag::PreviewWebcamPip { orig_anchor, .. }) => {
                                if let Some((_, orig_doc)) = ctx.drag_undo_snapshot.take() {
                                    ctx.state.doc = orig_doc;
                                    ctx.state.sync_cached_fields_from_doc();
                                    ctx.state.scene_dirty = true;
                                } else {
                                    ctx.state.apply_panel_action(
                                        InspectorControlAction::SetCamAnchor(orig_anchor),
                                    );
                                }
                            }
                            _ => {}
                        }
                        unsafe {
                            let _ = ReleaseCapture();
                        }
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        if let Some((hx, hy)) = ctx.state.hover_point {
                            let layout = ensure_cached_layout(ctx, hwnd).clone();
                            let next_cur = resolve_editor_cursor(&ctx.state, &layout, hx, hy);
                            ctx.current_cursor = next_cur;
                            apply_native_cursor(next_cur);
                        }
                        return LRESULT(0);
                    }
                    if ctx.rec_countdown_pending.is_some() || ctx.rec_marquee_pending.is_some() {
                        cancel_countdown(ctx);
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
                    if ctx.state.dialog == ActiveDialog::Settings && ctx.state.settings_sync_help_open {
                        ctx.state.settings_sync_help_open = false;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                    if ctx.state.auto_enhance_popover_open {
                        ctx.state.auto_enhance_popover_open = false;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                    if ctx.state.add_audio_popover_open {
                        ctx.state.add_audio_popover_open = false;
                        ctx.needs_render = true;
                        return LRESULT(0);
                    }
                    if ctx.state.layout_change_popover_open {
                        ctx.state.layout_change_popover_open = false;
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
                    } else if ctx.state.dialog == ActiveDialog::Export
                        && (ctx.state.export_is_busy() || ctx.state.share_is_busy())
                    {
                        // Never close an in-flight export or share upload via Escape (`EXP-5`).
                        return LRESULT(0);
                    } else if ctx.state.dialog == ActiveDialog::Export
                        && ctx.state.export_phase != ExportPhase::Idle
                    {
                        // Dismissing the layered Done/Error overlay returns directly to Export & Share.
                        ctx.state
                            .apply_panel_action(InspectorControlAction::DialogEditExportSettings);
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        ctx.uia_deferred = true;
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
                        let _ = register_all_global_hotkeys(hwnd, &ctx.state.shortcuts);
                    } else if ctx.state.dialog != ActiveDialog::None {
                        if ctx.state.dialog == ActiveDialog::Export {
                            ctx.state.reset_export_modal_state();
                        }
                        if ctx.state.dialog == ActiveDialog::EditClip {
                            ctx.gpu.clear_edit_clip_preview();
                        }
                        ctx.state.edit_clip_playing = false;
                        ctx.state.focused_input = None;
                        ctx.state.dialog = ctx.state.transcript_review.after(ctx.state.dialog);
                        ctx.state.dialog_scroll_y = 0.0;
                        if ctx.state.capturing_shortcut.take().is_some() {
                            let _ = register_all_global_hotkeys(hwnd, &ctx.state.shortcuts);
                        }
                    } else if ctx.state.clip_picker_open {
                        ctx.state.clip_picker_open = false;
                    } else if ctx.state.app_menu_open {
                        ctx.state.app_menu_open = false;
                        ctx.state.app_menu_lang_open = false;
                        ctx.state.app_menu_focus_idx = None;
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
                    if let Some(marker_id) = ctx.state.selected_marker_id.clone() {
                        ctx.state.apply_panel_action(
                            InspectorControlAction::RemoveTimelineMarker(marker_id),
                        );
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        ctx.uia_deferred = true;
                        return LRESULT(0);
                    }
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
                        && !ctx.state.narration.generating()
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
                if ctx.state.narration.dragging {
                    if wparam.0 & 1 != 0 {
                        let (x,y) = logical_coords(hwnd,lparam);
                        let layout = current_layout(ctx,hwnd);
                        narration_input::drag(ctx,&layout,x,y);
                        return LRESULT(0);
                    }
                    ctx.state.narration.dragging = false;
                }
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
                    finish_active_drag(ctx, hwnd, true, None);
                }
                let (x, y) = logical_coords(hwnd, lparam);
                let was = ctx.state.hover_point.replace((x, y));
                // The lines of a card show under the pointer, and leave with it.
                let on_tracks = |p: (f32, f32)| ctx.cached_layout.as_ref()
                    .is_some_and(|c| c.3.levels_live && c.3.track_viewport.contains(p.0, p.1));
                if on_tracks((x, y)) || was.is_some_and(on_tracks) {
                    ctx.needs_render = true;
                }
                // WIN-P1-1: Hoist ultra-fast zero-allocation `TimelineScrub` path ABOVE full UI
                // cursor & tooltip hit-tests so 240-1000 Hz mouse-move scrubbing never pays linear scans!
                if matches!(ctx.state.active_drag, Some(ActiveDrag::TimelineScrub)) {
                    if ctx.cached_layout.is_none() || ctx.layout_dirty {
                        let _ = ensure_cached_layout(ctx, hwnd);
                    }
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
                let _ = ensure_cached_layout(ctx, hwnd);
                let (next_cur, next_tip, next_hover_target) = {
                    let layout = &ctx.cached_layout.as_ref().expect("layout").3;
                    (
                        resolve_editor_cursor(&ctx.state, layout, x, y),
                        crate::ui_model::resolve_editor_tooltip(&ctx.state, layout, x, y),
                        crate::ui_model::resolve_editor_hover_target(&ctx.state, layout, x, y),
                    )
                };
                if next_hover_target != ctx.current_hover_target {
                    ctx.current_hover_target = next_hover_target;
                    ctx.needs_render = true;
                }
                if next_cur != ctx.current_cursor {
                    ctx.needs_render = true;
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
                if let Some(ActiveDrag::Level(level)) = &mut ctx.state.active_drag {
                    level.moved(x.into(), y.into());
                    ctx.state.level_stretch = level.stretch.clone();
                    ctx.needs_render = true;
                    return LRESULT(0);
                }
                if let Some(ActiveDrag::ClipReorder(reorder)) = &mut ctx.state.active_drag {
                    reorder.update(x, Instant::now());
                    ctx.needs_render = true;
                    return LRESULT(0);
                }
                if let Some(drag) = ctx.state.active_drag.clone() {
                    let layout = ctx.cached_layout.as_ref().expect("layout").3.clone();
                    let dur = raw_timeline_duration_sec(&ctx.state.doc).max(1.0);
                    let vis_span = (dur / (ctx.state.timeline_zoom.max(1.0) as f64)).max(0.25);
                    let track_w = layout.scrub_track.width.max(1.0);
                    // Timeline drags always move chronologically LTR (`0:00 -> duration`) in all locales.
                    let dir = 1.0_f64;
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
                            update_inspector_slider(ctx, &layout, index, x);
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
                        ActiveDrag::TimelinePillMove { .. }
                        | ActiveDrag::TimelinePillResizeLeft { .. }
                        | ActiveDrag::TimelinePillResizeRight { .. } => {
                            if let Some((_, original)) = ctx.drag_undo_snapshot.as_ref() {
                                crate::pill_ops::drag_to(
                                    &mut ctx.state, original, &drag, x, vis_span * dir / f64::from(track_w), dur,
                                );
                                ctx.layout_dirty = true;
                            }
                        }
                        ActiveDrag::TimelineAudioSlip {
                            ref id,
                            anchor_x,
                            orig_offset_ms,
                            duration_sec,
                        } => {
                            // One track width crosses the whole file, never slower than the ruler.
                            let dt_ms = (((x - anchor_x) as f64 / track_w as f64) * vis_span.max(duration_sec) * dir * 1000.0).round() as i64;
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
                            ctx.state.sync_edit_clip_crop_px_drafts();
                            // The frame and its handles are drawn from the layout.
                            ctx.layout_dirty = true;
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
                        ActiveDrag::WebcamFraming {
                            handle,
                            anchor_x,
                            anchor_y,
                            orig_rect,
                            box_rect,
                        } => {
                            let dx = (x - anchor_x) / box_rect.width.max(1.0);
                            let dy = (y - anchor_y) / box_rect.height.max(1.0);
                            let next_rect = apply_webcam_crop_drag(orig_rect, handle, dx, dy);
                            ctx.state.set_cam_crop_rect(next_rect);
                            ctx.state.sync_camera_to_doc();
                        }
                        ActiveDrag::ZoomFocus {
                            ref id,
                            viewport_rect,
                        } => {
                            if !ctx.state.doc.auto_focus_all() {
                                let cx = ((x - viewport_rect.x) / viewport_rect.width.max(1.0))
                                    .clamp(0.05, 0.95) as f64;
                                let cy = ((y - viewport_rect.y) / viewport_rect.height.max(1.0))
                                    .clamp(0.05, 0.95) as f64;
                                if crate::pill_ops::edit_zoom(&mut ctx.state.doc, id, |z| {
                                    if z.focus_mode
                                        != Some(openscreen_core::document::ZoomFocusMode::Auto)
                                    {
                                        z.focus.cx = cx;
                                        z.focus.cy = cy;
                                    }
                                }) {
                                    ctx.state.dirty = true;
                                    ctx.state.scene_dirty = true;
                                }
                            }
                        }
                        ActiveDrag::PreviewAnnotation {
                            ref id,
                            handle,
                            anchor_x,
                            anchor_y,
                            viewport_rect,
                            ref orig_doc,
                            ref start_doc,
                        } => {
                            let dx = (x - anchor_x) / viewport_rect.width.max(1.0);
                            let dy = (y - anchor_y) / viewport_rect.height.max(1.0);
                            let aspect =
                                (viewport_rect.width / viewport_rect.height.max(1.0)).max(0.1);
                            // A click is not a move: it writes nothing.
                            let still = dx == 0.0
                                && dy == 0.0
                                && ctx.state.doc.annotations == orig_doc.annotations;
                            if !still && crate::ui_model::apply_preview_annotation_drag(
                                &mut ctx.state.doc,
                                start_doc,
                                id,
                                crate::ui_model::AnnotationDrag {
                                    handle,
                                    dx_norm: dx,
                                    dy_norm: dy,
                                    viewport_aspect: aspect,
                                },
                            ) {
                                ctx.state.dirty = true;
                                ctx.state.scene_dirty = true;
                                ctx.layout_dirty = true;
                            }
                        }
                        ActiveDrag::PreviewWebcamPip { viewport_rect, .. } => {
                            let next = crate::ui_model::nearest_cam_anchor(viewport_rect, x, y);
                            if next != ctx.state.effective_pip_anchor_at_playhead() {
                                if let Some((_, ref orig_doc)) = ctx.drag_undo_snapshot {
                                    let orig = orig_doc.clone();
                                    ctx.state.preview_pip_drag_anchor(&orig, next);
                                } else {
                                    ctx.state.apply_panel_action(
                                        InspectorControlAction::SetCamAnchor(next),
                                    );
                                }
                                ctx.layout_dirty = true;
                            }
                        }
                        ActiveDrag::MediaScroll { grab_y } => {
                            ctx.state.media_scroll_y = layout.media_grid.drag(y, grab_y);
                            ctx.layout_dirty = true;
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
                        ActiveDrag::PanelResize(grip) => {
                            grip.update(&mut ctx.state, &layout, x, y);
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
                        ActiveDrag::ClipReorder(_) | ActiveDrag::Level(_) => unreachable!("handled before layout cloning"),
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
                ctx.state.pressed_point = None;
                ctx.current_hover_target = None;
                ctx.needs_render = true;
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
                let scale = (window_dpi(hwnd) / 96.0).max(1.0);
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
                    let next = (ctx.state.app_menu_lang_scroll - delta_lines * 2.0).clamp(0.0, 15.0);
                    if (next - ctx.state.app_menu_lang_scroll).abs() > 0.01 {
                        ctx.state.app_menu_lang_scroll = next;
                        mutated = true;
                    }
                } else if ctx.state.mode == EditorWorkspaceMode::Media
                    && ctx.state.dialog == ActiveDialog::None
                    && !ctx.state.has_blocking_tooltip_overlay()
                    && layout
                        .media_detail_transcript_rect
                        .is_some_and(|r| r.contains(x, y))
                {
                    if let Some(tr_r) = layout.media_detail_transcript_rect {
                        let max_scroll =
                            (layout.media_detail_transcript_content_h - tr_r.height).max(0.0);
                        let next = (ctx.state.media_detail_transcript_scroll_y - delta_lines * 32.0)
                            .clamp(0.0, max_scroll);
                        if (next - ctx.state.media_detail_transcript_scroll_y).abs() > 0.01 {
                            ctx.state.media_detail_transcript_scroll_y = next;
                            mutated = true;
                        }
                    }
                } else if ctx.state.mode == EditorWorkspaceMode::Media
                    && ctx.state.dialog == ActiveDialog::None
                    && !ctx.state.has_blocking_tooltip_overlay()
                    && layout.media_grid.viewport.contains(x, y)
                {
                    let next = layout.media_grid.wheel(delta_lines);
                    if (next - ctx.state.media_scroll_y).abs() > 0.01 {
                        ctx.state.media_scroll_y = next;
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
                    } else if !shift_down && layout.max_track_scroll > 0.0
                        && layout.track_viewport.contains(x, y)
                    {
                        let current = ctx.state.timeline_scroll_y.min(layout.max_track_scroll);
                        ctx.state.timeline_scroll_y =
                            (current + delta_lines * 34.0).clamp(0.0, layout.max_track_scroll);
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
                let (x, y) = logical_coords(hwnd, lparam);
                ctx.state.hover_point = Some((x, y));
                if ctx.state.pressed_point.take().is_some() {
                    ctx.needs_render = true;
                }
                if std::mem::take(&mut ctx.state.narration.dragging) {
                    if ctx.state.dialog == ActiveDialog::TranscriptReview {
                        ctx.state.transcript_review.release();
                    }
                    ctx.state.narration.follow = true;
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    unsafe { let _ = ReleaseCapture(); }
                    let layout = ensure_cached_layout(ctx, hwnd).clone();
                    let next_cur = resolve_editor_cursor(&ctx.state, &layout, x, y);
                    ctx.current_cursor = next_cur;
                    apply_native_cursor(next_cur);
                    return LRESULT(0);
                }
                if let Some((_, original)) = ctx.drag_undo_snapshot.as_ref() {
                    crate::pill_ops::activate_body_on_release(&mut ctx.state, original, x, y);
                }
                finish_active_drag(ctx, hwnd, true, Some(x));
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                let _ = ctx.state.dismiss_hover_tooltip(Instant::now(), false);
                let (x, y) = logical_coords(hwnd, lparam);
                ctx.layout_dirty = true;
                let layout = current_layout(ctx, hwnd);
                if narration_input::context_menu(ctx, &layout, x, y) {
                    return LRESULT(0);
                }
                if ctx.state.dialog == ActiveDialog::None {
                    ctx.state.app_menu_open = false;
                    ctx.state.app_menu_lang_open = false;
                    ctx.state.presets_menu_open = false;
                    ctx.state.clip_picker_open = false;
                    ctx.state.layout_change_popover_open = false;
                    if ctx.state.mode == EditorWorkspaceMode::Media {
                        if let Some(asset_id) = layout.media_card_at(x, y) {
                            ctx.state
                                .open_media_card_context_menu(asset_id.to_owned(), x, y);
                        } else {
                            ctx.state.open_dropdown = None;
                        }
                    } else if let Some(mkr) = layout
                        .timeline_markers
                        .iter()
                        .find(|m| m.rect.contains(x, y))
                    {
                        ctx.state.open_marker_context_menu(
                            mkr.id.clone(),
                            &mkr.formatted_time,
                            x,
                            y,
                        );
                    } else if ctx.state.open_level_context_menu(&layout, x, y) {
                    } else if let Some(pill) = layout
                        .pills
                        .iter()
                        .rev()
                        .find(|p| layout.track_viewport.contains(x, y) && pill_expanded_hit(p.rect, p.kind, x, y))
                    {
                        ctx.state
                            .open_timeline_context_menu(pill.id.clone(), pill.kind, x, y);
                    } else {
                        ctx.state.open_dropdown = None;
                    }
                    // The menu selects what it is about.
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                }
                return LRESULT(0);
            }
            WM_CAPTURECHANGED => {
                ctx.state.narration.dragging=false;
                if ctx.state.pressed_point.take().is_some() {
                    ctx.needs_render = true;
                }
                finish_active_drag(ctx, hwnd, false, None);
                return LRESULT(0);
            }
            WM_CANCELMODE => {
                ctx.state.narration.dragging=false;
                if ctx.state.pressed_point.take().is_some() {
                    ctx.needs_render = true;
                }
                finish_active_drag(ctx, hwnd, true, None);
                return LRESULT(0);
            }
            WM_KILLFOCUS => {
                if ctx.state.pressed_point.take().is_some() {
                    ctx.needs_render = true;
                }
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = logical_coords(hwnd, lparam);
                ctx.layout_dirty = true;
                let layout = current_layout(ctx, hwnd);
                if let Some(panel) = ctx.state.divider_at(&layout, x, y) {
                    ctx.state.panel_sizes.reset(panel);
                    let _ = ctx.state.panel_sizes.save(&ctx.state.settings_dir);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    return LRESULT(0);
                }
                if ctx.state.narration_panel() && narration_input::click(ctx, &layout, x, y, true) {
                    return LRESULT(0);
                }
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
                if ctx.state.mode == EditorWorkspaceMode::Edit
                    && ctx.state.dialog == ActiveDialog::None
                    && ctx.state.open_dropdown.is_none()
                    && !ctx.state.app_menu_open
                    && !ctx.state.presets_menu_open
                    && !ctx.state.auto_enhance_popover_open
                    && !ctx.state.add_audio_popover_open
                    && !ctx.state.layout_change_popover_open
                    && !ctx.state.clip_picker_open
                {
                    if press_level(hwnd, ctx, &layout, x, y) {
                        return LRESULT(0);
                    }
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
                    // Double-clicking an insertion places the text caret in the same sheet.
                    if let Some(pill) = layout.pills.iter().rev().find(|p| {
                        layout.track_viewport.contains(x, y)
                            && p.kind == TimelinePillKind::Clip
                            && pill_expanded_hit(p.rect, p.kind, x, y)
                            && !(clip_edit_badge_rect(p.rect).is_some_and(|b| b.contains(x, y))
                                || clip_delete_badge_rect(p.rect).is_some_and(|b| b.contains(x, y)))
                    }) {
                        if pill.is_synth_speech {
                            narration_input::select_clip(ctx, &pill.id, true);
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
                narration_mic::cancel(ctx);
                narration_generate::cancel(ctx);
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
                if let Some(ah) = ctx.about_hwnd.take() {
                    unsafe {
                        let _ = DestroyWindow(ah);
                    }
                }
                if let Some(uh) = ctx.update_dialog_hwnd.take() {
                    unsafe {
                        let _ = DestroyWindow(uh);
                    }
                }
                ctx.acp_connect_gen.fetch_add(1, Ordering::SeqCst);
                if let Ok(mut acp) = ctx.acp_controller.lock() {
                    acp.disconnect();
                }
                ctx.mcp_live_host.detach();
                ctx.mcp_runtime.set_live_editor(None);
                ctx.mcp_runtime.set_live_capture(None);
                ctx.mcp_runtime.stop_all();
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

fn resolve_fal_api_key_from_vault() -> Option<SecretString> {
    let vault = open_native_vault();
    if let Ok((Some(sec), _)) = resolve_tts_api_key(vault.as_ref(), "fal") {
        if !sec.expose().trim().is_empty() {
            return Some(sec);
        }
    }
    if let Ok((Some(sec), _)) =
        resolve_provider_api_key(vault.as_ref(), "fal", &["FAL_KEY", "FAL_API_KEY"])
    {
        if !sec.expose().trim().is_empty() {
            return Some(sec);
        }
    }
    for env_k in ["FAL_KEY", "FAL_API_KEY"] {
        if let Ok(val) = std::env::var(env_k) {
            if !val.trim().is_empty() {
                return Some(SecretString::new(val.trim().to_string()));
            }
        }
    }
    None
}

fn disconnect_acp_session(ctx: &mut EditorWindowCtx, open_wizard: bool) {
    ctx.acp_connect_gen.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut ctrl) = ctx.acp_controller.lock() {
        ctrl.disconnect();
    }
    ctx.state.acp.mark_disconnected(open_wizard);
    ctx.state.chat_running = false;
}

fn spawn_acp_recheck(ctx: &mut EditorWindowCtx) {
    let vault = open_native_vault();
    ctx.state.refresh_credential_statuses(vault.as_ref());
    let config_dir = ctx.state.settings_dir.clone();
    let has_fal = ctx.state.fal_key_saved;
    let ai_arc = Arc::clone(&ctx.ai_job);
    ctx.state.acp.status_message = Some("Checking ACP harnesses…".into());
    std::thread::spawn(move || {
        let snap = crate::acp_runtime::detect_harnesses_for_app(&config_dir, has_fal);
        if let Ok(mut j) = ai_arc.lock() {
            j.pending_acp_detection = Some(snap);
        }
    });
}

fn spawn_acp_browse_registry(ctx: &mut EditorWindowCtx) {
    ctx.state.acp.registry_open = true;
    if ctx.state.acp.registry_loading {
        return;
    }
    ctx.state.acp.registry_loading = true;
    ctx.state.acp.registry_error = None;
    let ai_arc = Arc::clone(&ctx.ai_job);
    std::thread::spawn(move || {
        let res = crate::acp_runtime::fetch_registry_catalog().map_err(|e| format!("{e:#}"));
        if let Ok(mut j) = ai_arc.lock() {
            j.pending_acp_registry = Some(res);
        }
    });
}

fn spawn_acp_install_opencode(ctx: &mut EditorWindowCtx) {
    if ctx.state.acp.installing_opencode {
        return;
    }
    ctx.state.acp.installing_opencode = true;
    ctx.state.acp.install_error = None;
    ctx.state.acp.install_status = Some("Downloading & verifying OpenCode (SHA-256)…".into());
    let config_dir = ctx.state.settings_dir.clone();
    let ai_arc = Arc::clone(&ctx.ai_job);
    std::thread::spawn(move || {
        let res =
            crate::acp_runtime::install_managed_opencode(&config_dir).map_err(|e| format!("{e:#}"));
        if let Ok(mut j) = ai_arc.lock() {
            j.pending_acp_opencode_install = Some(res);
        }
    });
}

fn spawn_acp_connect(ctx: &mut EditorWindowCtx) {
    let vault = open_native_vault();
    ctx.state.refresh_credential_statuses(vault.as_ref());
    ctx.state.acp.sync_custom_draft_to_config();
    let fal_key = if ctx.state.acp.selected_harness_id.eq_ignore_ascii_case("opencode")
        && ctx.state.acp.config.use_fal_with_opencode
    {
        resolve_fal_api_key_from_vault().map(|s| s.expose().trim().to_string())
    } else {
        None
    };
    let cwd = ctx
        .state
        .project_path
        .as_ref()
        .and_then(|p| p.parent())
        .map(PathBuf::from)
        .or_else(|| Some(ctx.state.settings_dir.clone()));
    let active_sess = ctx.state.chat_sessions.active_session().clone();
    let req = ctx
        .state
        .acp
        .build_connect_request(&ctx.state.doc, &active_sess, fal_key, cwd);
    let harness_id = req
        .harness_id
        .clone()
        .unwrap_or_else(|| ctx.state.acp.selected_harness_id.clone());
    if let Err(err) = ctx.state.acp.persist_config(&ctx.state.settings_dir) {
        eprintln!("[win_shell] save_acp_config failed: {err:#}");
    }
    ctx.state.acp.phase = crate::acp_ui::AcpConnectionPhase::Connecting;
    ctx.state.acp.connection_error = None;
    ctx.state.acp.auth_banner = None;
    ctx.state.acp.status_message = Some(format!("Connecting to {harness_id}…"));

    let gen = ctx.acp_connect_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let gen_arc = Arc::clone(&ctx.acp_connect_gen);
    let acp_arc = Arc::clone(&ctx.acp_controller);
    let ai_arc = Arc::clone(&ctx.ai_job);
    std::thread::spawn(move || {
        let res = match acp_arc.lock() {
            Ok(mut ctrl) => {
                if gen_arc.load(Ordering::SeqCst) != gen {
                    return;
                }
                let out = ctrl.connect(req).map_err(|e| format!("{e:#}"));
                if gen_arc.load(Ordering::SeqCst) != gen {
                    ctrl.disconnect();
                    return;
                }
                out
            }
            Err(_) => Err("ACP controller mutex poisoned".to_string()),
        };
        if let Ok(mut j) = ai_arc.lock() {
            j.pending_acp_connect = Some((gen, harness_id, res));
        }
    });
}

fn update_inspector_slider(
    ctx: &mut EditorWindowCtx,
    layout: &crate::ui_model::EditorLayout,
    index: usize,
    x: f32,
) {
    let Some(ctrl) = layout.inspector_controls.get(index) else { return };
    let Some(action) = slider_action_for_state(&ctx.state, ctrl.rect, x, &ctrl.action) else { return };
    let update_gain = matches!(action, InspectorControlAction::SetOutputGain(_));
    ctx.state.apply_panel_action(action);
    ctx.layout_dirty = true;
    if update_gain {
        if let Ok(mut mixer) = ctx.audio.try_lock() {
            mixer.output_gain_linear = ctx.state.output_gain_linear();
        }
    }
}

/// A press on a curve or on the bar of its selected part belongs to them. The strip above
/// moves the clip.
fn press_level(
    hwnd: HWND,
    ctx: &mut EditorWindowCtx,
    layout: &crate::ui_model::EditorLayout,
    x: f32,
    y: f32,
) -> bool {
    let bar = ctx.state.level_stretch_bar(layout);
    if let Some(button) = bar.iter().find(|b| b.rect.contains(x, y)) {
        if let Err(err) = ctx.state.apply_level_stretch(layout, button) {
            eprintln!("[win_shell] level stretch failed: {err:#}");
        }
        sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
        ctx.layout_dirty = true;
        ctx.needs_render = true;
        ctx.uia_deferred = true;
        return true;
    }
    let stretch = ctx.state.level_stretch.take();
    if stretch.is_some() {
        ctx.needs_render = true;
        ctx.uia_deferred = true;
    }
    // Alt slips the sound under its pill instead.
    let slips = |lane: &openscreen_core::level_lane::LevelLane| {
        lane.sound == openscreen_core::level_lane::LevelSound::Added && unsafe { GetKeyState(VK_MENU.0 as i32) } < 0
    };
    let Some(drag) = layout.level_at(x, y).filter(|l| !slips(l)).cloned().and_then(|lane| {
        openscreen_core::level_lane::LevelDrag::press(lane, stretch.as_ref(), x.into(), y.into())
    }) else { return false };
    let (id, kind) = crate::ui_model::level_pill(&drag.lane.target);
    if kind == TimelinePillKind::Clip {
        // The tab that shows the volumes of the selected clip.
        ctx.state.facet = InspectorFacet::Audio;
    }
    ctx.state.selected_id = Some(id.to_owned());
    ctx.state.inspector_open = true;
    ctx.state.level_stretch = drag.stretch.clone();
    ctx.state.active_drag = Some(ActiveDrag::Level(Box::new(drag)));
    ctx.state.hover_point = Some((x, y));
    ctx.layout_dirty = true;
    ctx.needs_render = true;
    unsafe { SetCapture(hwnd) };
    true
}

fn handle_editor_lbuttondown(hwnd: HWND, ctx: &mut EditorWindowCtx, lparam: LPARAM) -> LRESULT {
    let _ = ctx.state.dismiss_hover_tooltip(Instant::now(), false);
    ctx.last_synth_word_click = None;
    let (x, y) = logical_coords(hwnd, lparam);
    ctx.state.hover_point = Some((x, y));
    ctx.state.pressed_point = Some((x, y));
    ctx.needs_render = true;
    ctx.layout_dirty = true;
    let layout = current_layout(ctx, hwnd);
    if !layout.track_viewport.contains(x, y)
        && !ctx.state.level_stretch_bar(&layout).iter().any(|b| b.rect.contains(x, y))
        && ctx.state.level_stretch.take().is_some()
    {
        ctx.needs_render = true;
        ctx.uia_deferred = true;
    }

    if let Some(panel) = ctx.state.divider_at(&layout, x, y) {
        ctx.state.active_drag = Some(ActiveDrag::PanelResize(panel.start(&layout, x, y)));
        unsafe { SetCapture(hwnd) };
        ctx.needs_render = true;
        return LRESULT(0);
    }

    // An edge gesture must not dismiss an open Transcript range or generation
    // chooser.
    let resizing_pill = ctx.narration_mic.is_none()
        && layout.track_viewport.contains(x, y)
        && layout.pills.iter().any(|p| pill_resize_edge_hit(p.rect, p.kind, x, y).is_some());
    if !resizing_pill && narration_input::click(ctx,&layout,x,y,false) { return LRESULT(0); }

    // Dismiss Settings Sync Mode `?` popover when clicking outside of it and its `?` toggle button.
    if ctx.state.dialog == ActiveDialog::Settings && ctx.state.settings_sync_help_open {
        if let Some(dialog_rect) = layout.dialog_panel {
            let anchor = layout
                .dialog_controls
                .iter()
                .find(|c| c.id == "dlg.set.tts.syncHelp")
                .map(|c| c.rect);
            let pop_r = crate::ui_model::settings_sync_help_popover_rect(dialog_rect, anchor);
            if !pop_r.contains(x, y) && !anchor.is_some_and(|r| r.contains(x, y)) {
                ctx.state.settings_sync_help_open = false;
                ctx.needs_render = true;
            }
        }
    }

    // Inspector `?` help popover: clicking inside absorbs the click; clicking outside closes it
    // and passes the click straight through to the underlying control.
    if ctx.state.help_popover_open {
        let help_r = crate::ui_model::inspector_help_popover_rect(layout.inspector);
        if help_r.contains(x, y) && !layout.inspector_help_btn.contains(x, y) {
            return LRESULT(0);
        }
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
            InputFocusTarget::SpeedMultiplier => {
                if !layout.inspector_controls.iter().any(|c| {
                    c.rect.contains(x, y)
                        && c.action == InspectorControlAction::FocusSettingsField(InputFocusTarget::SpeedMultiplier)
                }) {
                    ctx.state.finish_speed_input(true);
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
        && !ctx.state.auto_enhance_popover_open
        && !ctx.state.add_audio_popover_open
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
        if !started_direct_drag && layout.inspector_body_rect.contains(x, y) {
            if let (Some(box_r), Some(crop_r)) = (
                layout.webcam_framing_box_rect,
                layout.webcam_framing_crop_rect,
            ) {
                if let Some(handle) = hit_test_crop_handles(crop_r, x, y, false) {
                    ctx.drag_undo_snapshot = Some(("Crop camera", ctx.state.doc.clone()));
                    ctx.state.active_drag = Some(ActiveDrag::WebcamFraming {
                        handle,
                        anchor_x: x,
                        anchor_y: y,
                        orig_rect: ctx.state.effective_cam_crop_rect(),
                        box_rect: box_r,
                    });
                    unsafe { SetCapture(hwnd) };
                    started_direct_drag = true;
                }
            }
        }
        if !started_direct_drag
            && !ctx.state.doc.auto_focus_all()
            && layout.zoom_focus_box_rect.is_some()
            && hit_test_editor_ui(&ctx.state, &layout, x, y).is_none()
        {
            let ann_anchor = crate::ui_model::annotation_anchor_viewport(&ctx.state, layout.viewport);
            let vp_rect = crate::ui_model::RectF {
                x: ann_anchor.x,
                y: ann_anchor.y,
                width: ann_anchor.width,
                height: ann_anchor.height,
            };
            let in_focus = layout.zoom_focus_box_rect.is_some_and(|r| r.contains(x, y))
                || vp_rect.contains(x, y);
            if in_focus {
                if let Some(sel_id) = ctx.state.selected_id.clone() {
                    let manual_zoom = ctx.state.doc.zoom_ranges.iter().any(|z| {
                        z.id == sel_id
                            && z.focus_mode != Some(openscreen_core::document::ZoomFocusMode::Auto)
                    });
                    if manual_zoom {
                        let prev_doc = ctx.state.doc.clone();
                        let cx = ((x - vp_rect.x) / vp_rect.width.max(1.0)).clamp(0.05, 0.95) as f64;
                        let cy = ((y - vp_rect.y) / vp_rect.height.max(1.0)).clamp(0.05, 0.95) as f64;
                        if crate::pill_ops::edit_zoom(&mut ctx.state.doc, &sel_id, |z| {
                            z.focus.cx = cx;
                            z.focus.cy = cy;
                        }) {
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
        }
        if !started_direct_drag
            && ctx.state.mode == EditorWorkspaceMode::Edit
            && !layout.track_viewport.contains(x, y)
            && !layout.inspector.contains(x, y)
            && !layout.rail.contains(x, y)
            && !layout.topbar.contains(x, y)
            && !layout.timeline_dock.contains(x, y)
        {
            let ann_anchor = crate::ui_model::annotation_anchor_viewport(&ctx.state, layout.viewport);
            let vp_rect = crate::ui_model::RectF {
                x: ann_anchor.x,
                y: ann_anchor.y,
                width: ann_anchor.width,
                height: ann_anchor.height,
            };
            if let Some((ann_id, handle)) = crate::ui_model::hit_test_preview_annotation(
                &layout.overlays,
                ctx.state.selected_id.as_deref(),
                x,
                y,
            ) {
                let orig_doc = Box::new(ctx.state.doc.clone());
                let mut start_doc = orig_doc.clone();
                openscreen_core::annotation_space::reanchor(
                    &mut start_doc,
                    &ann_id,
                    ctx.state.timeline_sec,
                );
                if let Some(ann) = start_doc.annotations.iter().find(|a| a.id == ann_id) {
                    let drag_box = if openscreen_core::annotation_space::is_on_frame(ann) {
                        crate::ui_model::RectF {
                            x: layout.viewport.x,
                            y: layout.viewport.y,
                            width: layout.viewport.width,
                            height: layout.viewport.height,
                        }
                    } else {
                        vp_rect
                    };
                    ctx.state.selected_id = Some(ann_id.clone());
                    ctx.state.inspector_open = true;
                    ctx.state.active_drag = Some(ActiveDrag::PreviewAnnotation {
                        id: ann_id,
                        handle,
                        anchor_x: x,
                        anchor_y: y,
                        viewport_rect: drag_box,
                        orig_doc,
                        start_doc,
                    });
                    unsafe { SetCapture(hwnd) };
                    started_direct_drag = true;
                }
            } else if layout.webcam_pip_preview_rect.is_some_and(|r| r.contains(x, y)) {
                ctx.drag_undo_snapshot = Some(("Move camera", ctx.state.doc.clone()));
                ctx.state.active_drag = Some(ActiveDrag::PreviewWebcamPip {
                    viewport_rect: vp_rect,
                    orig_anchor: ctx.state.effective_pip_anchor_at_playhead(),
                });
                unsafe { SetCapture(hwnd) };
                started_direct_drag = true;
            }
        }
        if !started_direct_drag {
            if let Some(index) = ctx.state.begin_inspector_slider_drag(&layout, x, y) {
                ctx.drag_undo_snapshot = Some(("Adjust setting", ctx.state.doc.clone()));
                update_inspector_slider(ctx, &layout, index, x);
                unsafe { SetCapture(hwnd) };
                started_direct_drag = true;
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
                    ctx.state.active_drag = Some(ActiveDrag::TimelineNav {
                        mode: crate::ui_model::TimelineNavDragMode::ResizeLeft,
                        anchor_x: x,
                        orig_zoom: ctx.state.timeline_zoom,
                        orig_scroll_x: ctx.state.timeline_scroll_x,
                    });
                    unsafe { SetCapture(hwnd) };
                    started_direct_drag = true;
                } else if layout.nav_right_grip.is_some_and(|g| g.contains(x, y)) {
                    ctx.state.active_drag = Some(ActiveDrag::TimelineNav {
                        mode: crate::ui_model::TimelineNavDragMode::ResizeRight,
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
                    let frac = ((x - groove.x) / groove.width.max(1.0)).clamp(0.0, 1.0) as f64;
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
        if !started_direct_drag
            && crate::ui_model::is_timeline_ruler_scrub_hit(&ctx.state, &layout, x, y)
        {
            begin_timeline_scrub(hwnd, ctx, &layout, x, false);
            started_direct_drag = true;
        } else if !started_direct_drag
            && ctx.state.mode == EditorWorkspaceMode::Media
            && !layout.media_detail_panel.is_some_and(|dp| dp.contains(x, y))
        {
            if let Some(grab_y) = layout.media_grid.grab(x, y) {
                ctx.state.media_scroll_y = layout.media_grid.drag(y, grab_y);
                ctx.state.active_drag = Some(ActiveDrag::MediaScroll { grab_y });
                unsafe { SetCapture(hwnd) };
                started_direct_drag = true;
                ctx.uia_deferred = true;
            } else if let Some(asset_id) = layout.media_card_at(x, y) {
                if ctx.state.media_selected_asset_id.as_deref() != Some(asset_id) {
                    ctx.state.media_detail_transcript_scroll_y = 0.0;
                }
                ctx.state.media_selected_asset_id = Some(asset_id.to_owned());
                ctx.state.active_drag = Some(ActiveDrag::MediaCardDrag {
                    asset_id: asset_id.to_owned(),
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
            if press_level(hwnd, ctx, &layout, x, y) {
                return LRESULT(0);
            }
            if layout.track_viewport.contains(x, y) {
                // LayoutLane draggable boundary handles take priority over pill hits
                if let Some((seg_id, orig_start_sec)) = layout.layout_segments.iter().find_map(|s| {
                    s.boundary_handle
                        .filter(|bh| bh.contains(x, y))
                        .map(|_| (s.id.clone(), s.start_sec))
                }) {
                    ctx.state.active_drag = Some(ActiveDrag::LayoutBoundary {
                        segment_id: seg_id.clone(),
                        orig_start_sec,
                        orig_doc: Box::new(ctx.state.doc.clone()),
                    });
                    ctx.state.selected_id = Some(seg_id);
                    ctx.state.inspector_open = true;
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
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
                            || clip_delete_badge_rect(pill.rect).is_some_and(|b| b.contains(x, y)));
                    if !on_clip_badge && pill.kind == TimelinePillKind::Clip {
                        // Defer selection until release so dragging cannot seek the playhead
                        // or open a different inspector under the pointer.
                        if ctx.state.doc.timeline.clips.len() > 1 {
                            if let Some(orig_index) = ctx
                                .state
                                .doc
                                .timeline
                                .clips
                                .iter()
                                .position(|c| c.id == pill.id)
                            {
                                ctx.state.active_drag = Some(ActiveDrag::ClipReorder(
                                    crate::clip_reorder::ClipReorder::new(&ctx.state, &layout, orig_index, x),
                                ));
                                started_direct_drag = true;
                                unsafe { SetCapture(hwnd) };
                            }
                        }
                    } else if !on_clip_badge && pill.kind != TimelinePillKind::Clip {
                        let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
                        let pill = crate::pill_ops::member_under_pointer(&ctx.state, &layout, pill, x);
                        if let Some(drag) = crate::pill_ops::begin_pointer(&ctx.state.doc, &pill, x, y, false, alt) {
                            ctx.drag_undo_snapshot = Some(("Edit timeline region", ctx.state.doc.clone()));
                            ctx.state.active_drag = Some(drag);
                            // Select the dragged pill immediately (`WIN-03`) so the open Inspector
                            // switches to its matching card and live-updates readouts during drag.
                            ctx.state.selected_id = Some(pill.id);
                            ctx.state.inspector_open = true;
                            ctx.layout_dirty = true;
                            ctx.needs_render = true;
                            started_direct_drag = true;
                            unsafe { SetCapture(hwnd) };
                        }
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
            let pre_press_target =
                crate::ui_model::resolve_editor_hover_target(&ctx.state, &layout, x, y);
            handle_ui_hit(hwnd, ctx, hit);
            ctx.layout_dirty = true;
            let _ = ensure_cached_layout(ctx, hwnd);
            let post_press_target = {
                let post_layout = &ctx.cached_layout.as_ref().expect("layout").3;
                crate::ui_model::resolve_editor_hover_target(&ctx.state, post_layout, x, y)
            };
            if post_press_target != pre_press_target {
                ctx.state.pressed_point = None;
            }
            ctx.current_hover_target = post_press_target;
        } else if ctx.state.dialog == ActiveDialog::None
            && no_overlay_popover
            && crate::ui_model::is_timeline_empty_scrub_region(&ctx.state, &layout, x, y)
        {
            // Empty timeline lane click: clear selection & seek/scrub playhead (`#227`).
            begin_timeline_scrub(hwnd, ctx, &layout, x, true);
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
            ctx.state.app_menu_focus_idx = None;
            if !ctx.state.app_menu_open {
                ctx.state.app_menu_lang_open = false;
            }
        }
        UiControlHit::AppMenuItem(act) => {
            if !matches!(act, AppMenuAction::ToggleLanguageSubmenu) {
                ctx.state.app_menu_open = false;
                ctx.state.app_menu_lang_open = false;
                ctx.state.app_menu_focus_idx = None;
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
                    ctx.state.clip_picker_open = false;
                    let vault = open_native_vault();
                    ctx.state.refresh_credential_statuses(vault.as_ref());
                    ctx.state.refresh_google_share_status(vault.as_ref());
                    spawn_fetch_elevenlabs_voices(ctx, false);
                    if ctx.state.settings_tab == SettingsTab::VoiceLipSync {
                        spawn_async_device_refresh(ctx);
                        spawn_probe_elevenlabs_caps(ctx, false);
                    } else if ctx.state.settings_tab == SettingsTab::Llm {
                        spawn_acp_recheck(ctx);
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
                    apply_dwm_editor_chrome(hwnd, ctx.state.theme, ctx.state.accessibility);
                    notes_window::sync_notes_window_theme(ctx);
                    about_window::sync_about_window_theme(ctx);
                    update_dialog::sync_update_dialog_theme(ctx);
                }
                AppMenuAction::ToggleLanguageSubmenu => {
                    ctx.state.app_menu_lang_open = !ctx.state.app_menu_lang_open;
                    ctx.state.app_menu_lang_scroll = 0.0;
                }
                AppMenuAction::SelectLocale(code) => {
                    sync_hud_locale_and_persist(ctx, code);
                    ctx.state.app_menu_lang_open = false;
                    ctx.state.app_menu_open = false;
                }
                AppMenuAction::UpdateAvailable => {
                    trigger_windows_update_install(hwnd, ctx);
                }
                AppMenuAction::CheckForUpdates => {
                    spawn_update_check(ctx, true);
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
                    if !ctx.state.doc.timeline.clips.is_empty() {
                        ctx.state.dialog = ActiveDialog::Export;
                    }
                }
                AppMenuAction::Quit => {
                    guard_or_run_destructive_action(hwnd, ctx, PendingUnsavedAction::Close);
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
        UiControlHit::DismissAutoEnhancePopover => {
            ctx.state.auto_enhance_popover_open = false;
            ctx.layout_dirty = true;
            ctx.uia_deferred = true;
        }
        UiControlHit::DismissAddAudioPopover => {
            ctx.state.add_audio_popover_open = false;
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
            trigger_windows_update_install(hwnd, ctx);
        }
        UiControlHit::ChatHarnessPill => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::AcpOpenWizard),
            );
        }
        UiControlHit::ChatModelPill => {
            if ctx.state.acp.phase == crate::acp_ui::AcpConnectionPhase::Connected
                && !ctx.state.acp.available_models.is_empty()
            {
                let layout = current_layout(ctx, hwnd);
                let anchor = if layout.chat_model_pill_rect.width > 0.0 {
                    layout.chat_model_pill_rect
                } else {
                    layout.chat_input_rect
                };
                ctx.state
                    .toggle_dropdown_for_kind(DropdownKind::AcpModel, anchor);
                ctx.uia_deferred = true;
            } else {
                ctx.state.dialog = ActiveDialog::Settings;
                ctx.state.settings_tab = SettingsTab::Llm;
                ctx.state.dialog_scroll_y = 0.0;
                spawn_acp_recheck(ctx);
            }
        }
        UiControlHit::ChatModePill => {
            if ctx.state.acp.phase == crate::acp_ui::AcpConnectionPhase::Connected
                && !ctx.state.acp.available_modes.is_empty()
            {
                let layout = current_layout(ctx, hwnd);
                let anchor = if layout.chat_mode_pill_rect.width > 0.0 {
                    layout.chat_mode_pill_rect
                } else {
                    layout.chat_input_rect
                };
                ctx.state
                    .toggle_dropdown_for_kind(DropdownKind::AcpMode, anchor);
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
            apply_dwm_editor_chrome(hwnd, ctx.state.theme, ctx.state.accessibility);
            notes_window::sync_notes_window_theme(ctx);
            about_window::sync_about_window_theme(ctx);
            update_dialog::sync_update_dialog_theme(ctx);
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
            if ctx.state.narration.generating() {
                return;
            }
            ctx.state.stt_language = ctx.state.media_transcript_lang.clone();
            let target_asset = ctx.state.media_selected_asset_id.clone();
            spawn_stt_transcription(ctx, target_asset.as_deref(), false);
        }
        UiControlHit::OpenDialog(dlg) => {
            if dlg == ActiveDialog::Export && ctx.state.doc.timeline.clips.is_empty() {
                return;
            }
            if ctx.state.dialog == ActiveDialog::Export
                && (ctx.state.export_is_busy() || ctx.state.share_is_busy())
                && dlg == ActiveDialog::None
            {
                return;
            }
            if dlg == ActiveDialog::Export
                && ctx.state.dialog != ActiveDialog::Export
                && !ctx.state.export_is_busy()
            {
                ctx.state.reset_export_modal_state();
                ctx.state.export_used_cpu_compositor = ctx.gpu.used_warp_fallback;
                let share_vault = open_native_vault();
                ctx.state.refresh_google_share_status(share_vault.as_ref());
            }
            if dlg == ActiveDialog::Settings {
                let probe = probe_stt_runtime(&ctx.state.settings_dir);
                ctx.state.stt_status = probe.summary;
                ctx.state.stt_models_disk_bytes = probe.models_disk_bytes;
                let vault = open_native_vault();
                ctx.state.refresh_credential_statuses(vault.as_ref());
                ctx.state.refresh_google_share_status(vault.as_ref());
                // Smart contextual default tab when opening AI Settings from Chat/Audio/Transcript/Captions.
                if ctx.state.chat_open && ctx.state.focused_input == Some(InputFocusTarget::ChatInput) {
                    ctx.state.settings_tab = SettingsTab::Llm;
                } else if ctx.state.inspector_open {
                    match ctx.state.facet {
                        InspectorFacet::Audio => {
                            ctx.state.settings_tab = SettingsTab::VoiceLipSync;
                        }
                        InspectorFacet::Transcript => {
                            if ctx.state.transcript_subtab == crate::ui_model::TranscriptSubtab::Captions {
                                ctx.state.settings_tab = SettingsTab::AudioStt;
                            } else if ctx.state.transcript_insert_open
                                || ctx.state.selected_inserted_clip_id.is_some()
                            {
                                ctx.state.settings_tab = SettingsTab::VoiceLipSync;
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
                if ctx.state.settings_tab == SettingsTab::VoiceLipSync {
                    spawn_async_device_refresh(ctx);
                } else if ctx.state.settings_tab == SettingsTab::Llm {
                    spawn_acp_recheck(ctx);
                }
            }
            ctx.state.dialog = if dlg == ActiveDialog::None {
                ctx.state.transcript_review.after(ctx.state.dialog)
            } else {
                dlg
            };
            ctx.state.dialog_scroll_y = 0.0;
            ctx.state.clip_picker_open = false;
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
            ctx.state.select_inspector_facet(f);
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
            if let InspectorControlAction::TranscriptReview(cmd) = act {
                narration_input::review_command(ctx, cmd);
                return;
            }
            if let InspectorControlAction::Narration(a) = act {
                narration_input::action(ctx,a);
                return;
            }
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
                InspectorControlAction::ImportCustomLut => {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("3D LUT (.cube)", &["cube"])
                        .pick_file()
                    {
                        match openscreen_core::lut::validate_cube_file(&path) {
                            Ok(_) => {
                                let s = path.to_string_lossy().into_owned();
                                ctx.state
                                    .apply_panel_action(InspectorControlAction::SetCustomLutPath(s));
                                ctx.layout_dirty = true;
                                ctx.needs_render = true;
                            }
                            Err(err) => {
                                ctx.state.status_banner = Some(format!(
                                    "{}: {err}",
                                    ctx.state
                                        .tr("settings.effects.lutInvalidFile", "Invalid .cube LUT file")
                                ));
                                ctx.layout_dirty = true;
                                ctx.needs_render = true;
                            }
                        }
                    }
                }
                InspectorControlAction::PickAnnotationImage => {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Image Files", &["png", "jpg", "jpeg", "gif", "webp"])
                        .pick_file()
                    {
                        let s = path.to_string_lossy().into_owned();
                        ctx.state
                            .apply_panel_action(InspectorControlAction::SetAnnotationImagePath(s));
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                    }
                }
                InspectorControlAction::DialogConfirmExport
                | InspectorControlAction::DialogExportToDestination(_) => {
                    if ctx.state.export_is_busy() || ctx.state.share_is_busy() {
                        return;
                    }
                    ctx.state.focused_input = None;
                    let dest = match act {
                        InspectorControlAction::DialogExportToDestination(d) => d,
                        _ => openscreen_app::sharing::ExportDestination::LocalFile,
                    };
                    ctx.state.export_destination = dest;
                    if dest.requires_mp4() && ctx.state.export_format == "gif" {
                        ctx.state.export_format = "mp4".to_string();
                        if ![24_u32, 30, 60].contains(&ctx.state.export_fps) {
                            ctx.state.export_fps = 60;
                        }
                        if ctx.state.export_quality == "480p" {
                            ctx.state.export_quality = "1080p".to_string();
                        }
                    }
                    if dest != openscreen_app::sharing::ExportDestination::LocalFile
                        && ctx.state.can_reuse_current_export()
                    {
                        // Smart cache hit: existing rendered file matches current doc & settings!
                        // Skip re-rendering and deliver directly from View 3 (`Done`).
                        ctx.state.export_phase = ExportPhase::Done;
                        ctx.state.export_pending_destination = None;
                        ctx.state.dialog_scroll_y = 0.0;
                        ctx.state.reset_share_state();
                        match dest {
                            openscreen_app::sharing::ExportDestination::CopyClipboard => {
                                let fr = ctx.state.locale.starts_with("fr");
                                if let Some(path) = ctx.state.export_last_output_path.clone() {
                                    match copy_file_to_windows_clipboard(&path) {
                                        Ok(()) => {
                                            ctx.state.export_copy_failed = false;
                                            ctx.state.export_copy_feedback =
                                                Some(crate::ui_model::ExportCopyFeedback::VideoFile);
                                            ctx.export_copy_feedback_until = Some(
                                                Instant::now() + std::time::Duration::from_millis(3200),
                                            );
                                            ctx.state.status_banner = Some(if fr {
                                                "Vidéo copiée — collez-la avec Ctrl+V".into()
                                            } else {
                                                "Video copied — paste with Ctrl+V".into()
                                            });
                                        }
                                        Err(err) => {
                                            eprintln!("[win_shell] cached copy export file failed: {err:#}");
                                            ctx.state.export_copy_failed = true;
                                            ctx.state.export_copy_feedback = None;
                                            ctx.state.status_banner = Some(if fr {
                                                "Fichier prêt, mais la copie dans le presse-papiers a échoué — cliquez sur Copier à nouveau".into()
                                            } else {
                                                "File ready, but clipboard copy failed — click Copy again".into()
                                            });
                                        }
                                    }
                                }
                            }
                            openscreen_app::sharing::ExportDestination::GoogleDrive => {
                                start_google_share_job(
                                    ctx,
                                    openscreen_app::sharing::ShareProvider::GoogleDrive,
                                );
                            }
                            openscreen_app::sharing::ExportDestination::YouTubeUnlisted => {
                                start_google_share_job(
                                    ctx,
                                    openscreen_app::sharing::ShareProvider::YouTubeUnlisted,
                                );
                            }
                            openscreen_app::sharing::ExportDestination::LocalFile => {}
                        }
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        return;
                    }

                    let fmt = ctx.state.export_format.clone();
                    #[cfg(feature = "compositor-bridge")]
                    let fingerprint = ctx.state.current_export_fingerprint();
                    let default_name = openscreen_core::export::sanitize_export_filename(
                        &ctx.state.doc.project.title,
                        &fmt,
                    );
                    let target = ctx.state.default_export_out.clone().or_else(|| {
                        if dest.uses_save_dialog() {
                            let filter_lbl =
                                if fmt == "gif" { "Animated GIF" } else { "MP4 Video" };
                            rfd::FileDialog::new()
                                .add_filter(filter_lbl, &[fmt.as_str()])
                                .set_file_name(&default_name)
                                .save_file()
                        } else {
                            let exports_root = std::env::var_os("USERPROFILE")
                                .map(|h| PathBuf::from(h).join("Videos").join("OpenScreen").join("Exports"))
                                .unwrap_or_else(|| ctx.state.settings_dir.join("exports"));
                            Some(openscreen_app::sharing::default_quick_export_path(
                                &exports_root,
                                &ctx.state.doc.project.title,
                                &fmt,
                            ))
                        }
                    });
                    // Keep Export modal OPEN throughout (`EXP-1..EXP-12`).
                    let Some(out_path) = target else {
                        ctx.state.export_phase = ExportPhase::Idle;
                        ctx.state.export_pending_destination = None;
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                        return;
                    };
                    ctx.state.export_phase = ExportPhase::Configuring;
                    ctx.state.export_pending_destination = Some(dest);
                    ctx.state.export_error_message = None;
                    ctx.state.export_star_prompt_visible = false;
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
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
                            let (_, picked_w, picked_h) = choices
                                .iter()
                                .copied()
                                .find(|&(p, _, _)| p == ctx.state.export_gif_size)
                                .or_else(|| choices.last().copied())
                                .unwrap_or((
                                    openscreen_core::export::GifSizePreset::Original,
                                    base_w,
                                    base_h,
                                ));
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
                        let quality = ctx.state.export_quality.to_ascii_lowercase();
                        let gif_loop = ctx.state.export_gif_loop;
                        let mute_recording = ctx.state.mute_recording;
                        let export_with_credit = ctx.state.export_credit;
                        let doc_clone = if export_with_credit {
                            openscreen_core::export::with_made_with_credit(&ctx.state.doc)
                        } else {
                            ctx.state.doc.clone()
                        };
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
                        ctx.state.export_saved_with_credit = false;
                        if let Ok(mut job) = job_arc.lock() {
                            job.running = true;
                            job.phase = ExportPhase::Rendering;
                            job.destination = dest;
                            job.fingerprint = Some(fingerprint);
                            job.progress_frames = 0;
                            job.total_frames = total_frames;
                            job.started_at = Some(Instant::now());
                            job.elapsed_sec = 0.0;
                            job.video_duration_s = 0.0;
                            job.output_bytes = 0;
                            job.used_cpu_fallback = ctx.gpu.used_warp_fallback;
                            job.saved_with_credit = export_with_credit;
                            job.cancelled = false;
                            job.last_output_path = None;
                            job.finished_msg = None;
                            job.error_msg = None;
                        }
                        // Pause live preview playback & async GPU decode/composition so Export gets
                        // 100% of the GPU 3D & video engines (`EXP-P0-1`).
                        begin_export_preview_pause(ctx);
                        ctx.state.status_banner = Some("Exporting…".into());
                        // Ensure the live progress card is painted immediately even before the first worker frame.
                        ctx.state.dialog_scroll_y = f32::MAX;
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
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
                            // `export_project_native_cancellable` already applies `ExportProgressThrottle` (100ms),
                            // and `ExportPreviewCoordinator::poll_running_progress` caps UI repaints at ~10 Hz.
                            // Avoid a second 100ms gate here so jitter never drops alternating ticks.
                            let res = crate::compositor_bridge::export_project_native_cancellable(
                                req,
                                cancel_flag,
                                export_ctrl,
                                move |frames| {
                                    if let Ok(mut j) = job_for_cb.lock() {
                                        j.progress_frames = j.progress_frames.max(frames);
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
                                            "{} of video exported in {} ({} frames @ {:.1} fps)",
                                            crate::dialogs_layout::format_hms(outcome.video_duration_s),
                                            crate::dialogs_layout::format_hms(outcome.wall_s),
                                            outcome.frames,
                                            outcome.fps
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
                        if let Err(err) = openscreen_app::file_actions::reveal_in_folder(path) {
                            eprintln!("[win_shell] reveal export failed: {err:#}");
                            ctx.state.status_banner = Some(
                                ctx.state
                                    .tr("editor.contextMenu.revealFailed", "Could not show the file")
                                    .to_string(),
                            );
                        }
                    } else {
                        ctx.state.status_banner = Some("No recent export to reveal".into());
                    }
                }
                InspectorControlAction::CopyExportFilePath => {
                    if let Some(path) = &ctx.state.export_last_output_path {
                        let s = path.to_string_lossy().into_owned();
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            if cb.set_text(s).is_ok() {
                                ctx.state.export_copy_feedback =
                                    Some(crate::ui_model::ExportCopyFeedback::FilePath);
                                ctx.export_copy_feedback_until =
                                    Some(Instant::now() + std::time::Duration::from_millis(2800));
                                ctx.state.status_banner = Some(
                                    ctx.state
                                        .tr("editor.contextMenu.pathCopied", "Path copied")
                                        .to_string(),
                                );
                                ctx.layout_dirty = true;
                                ctx.needs_render = true;
                            } else {
                                ctx.state.status_banner = Some(
                                    ctx.state
                                        .tr("editor.contextMenu.copyFailed", "Could not copy the path")
                                        .to_string(),
                                );
                            }
                        }
                    }
                }
                InspectorControlAction::CopyExportFile => {
                    let fr = ctx.state.locale.starts_with("fr");
                    if let Some(path) = ctx.state.export_last_output_path.clone() {
                        match copy_file_to_windows_clipboard(&path) {
                            Ok(()) => {
                                ctx.state.export_copy_failed = false;
                                ctx.state.export_copy_feedback =
                                    Some(crate::ui_model::ExportCopyFeedback::VideoFile);
                                ctx.export_copy_feedback_until =
                                    Some(Instant::now() + std::time::Duration::from_millis(3200));
                                ctx.state.status_banner = Some(if fr {
                                    "Vidéo copiée — collez-la avec Ctrl+V dans Slack, Discord, GitHub ou Mail"
                                        .into()
                                } else {
                                    "Video copied — paste with Ctrl+V into Slack, Discord, GitHub, or Mail"
                                        .into()
                                });
                                ctx.layout_dirty = true;
                                ctx.needs_render = true;
                            }
                            Err(err) => {
                                eprintln!("[win_shell] copy export file failed: {err:#}");
                                ctx.state.status_banner = Some(if fr {
                                    format!("Impossible de copier le fichier : {err}")
                                } else {
                                    format!("Could not copy video file: {err}")
                                });
                            }
                        }
                    }
                }
                InspectorControlAction::ShareExportToProvider(provider) => {
                    start_google_share_job(ctx, provider);
                }
                InspectorControlAction::ImportGoogleOAuthJson => {
                    use crate::ui_model::SharePhase;
                    let fr = ctx.state.locale.starts_with("fr");
                    let title = if fr {
                        "Sélectionner le fichier JSON OAuth Desktop Google Cloud"
                    } else {
                        "Select Google Cloud Desktop OAuth JSON file"
                    };
                    if let Some(picked) = rfd::FileDialog::new()
                        .set_title(title)
                        .add_filter("Google OAuth JSON", &["json"])
                        .pick_file()
                    {
                        match fs::read_to_string(&picked).and_then(|raw| {
                            openscreen_app::sharing::parse_google_oauth_client_json(&raw)
                                .map(|_| raw)
                                .map_err(|e| {
                                    std::io::Error::new(
                                        std::io::ErrorKind::InvalidData,
                                        e.to_string(),
                                    )
                                })
                        }) {
                            Ok(raw) => {
                                let dest = ctx
                                    .state
                                    .settings_dir
                                    .join(openscreen_app::sharing::GOOGLE_OAUTH_CLIENT_FILE);
                                if let Some(parent) = dest.parent() {
                                    let _ = fs::create_dir_all(parent);
                                }
                                if let Err(err) = fs::write(&dest, raw) {
                                    ctx.state.share_phase = SharePhase::Error;
                                    ctx.state.share_error_message =
                                        Some(format!("Failed to save {}: {err}", dest.display()));
                                } else {
                                    ctx.state.share_oauth_missing = false;
                                    ctx.state.share_error_message = None;
                                    if let Some(prov) = ctx.state.share_provider {
                                        start_google_share_job(ctx, prov);
                                    } else {
                                        ctx.state.share_phase = SharePhase::Idle;
                                    }
                                }
                            }
                            Err(err) => {
                                ctx.state.share_phase = SharePhase::Error;
                                ctx.state.share_oauth_missing = true;
                                ctx.state.share_error_message = Some(if fr {
                                    format!("JSON OAuth invalide : {err}")
                                } else {
                                    format!("Invalid Google OAuth JSON: {err}")
                                });
                            }
                        }
                        ctx.layout_dirty = true;
                        ctx.needs_render = true;
                    }
                }
                InspectorControlAction::CancelShareUpload => {
                    ctx.share_cancel.store(true, Ordering::Release);
                    let fr = ctx.state.locale.starts_with("fr");
                    ctx.state.status_banner = Some(if fr {
                        "Annulation du partage…".into()
                    } else {
                        "Cancelling share…".into()
                    });
                }
                InspectorControlAction::CopySharedUrl => {
                    let fr = ctx.state.locale.starts_with("fr");
                    if let Some(url) = ctx.state.share_url.clone() {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            if cb.set_text(url).is_ok() {
                                ctx.state.export_copy_feedback =
                                    Some(crate::ui_model::ExportCopyFeedback::ShareUrl);
                                ctx.export_copy_feedback_until =
                                    Some(Instant::now() + std::time::Duration::from_millis(2800));
                                ctx.state.status_banner = Some(if fr {
                                    "Lien copié dans le presse-papiers".into()
                                } else {
                                    "Share link copied".into()
                                });
                                ctx.layout_dirty = true;
                                ctx.needs_render = true;
                            }
                        }
                    }
                }
                InspectorControlAction::OpenSharedUrl => {
                    if let Some(url) = ctx.state.share_url.clone() {
                        open_url_in_browser(hwnd, &url);
                    }
                }
                InspectorControlAction::DisconnectGoogleShare => {
                    let vault = open_native_vault();
                    let revokable_tokens =
                        openscreen_app::sharing::take_revokable_google_tokens(vault.as_ref());
                    let disconnect_res =
                        openscreen_app::sharing::disconnect_google_account(vault.as_ref());
                    if !revokable_tokens.is_empty() {
                        std::thread::spawn(move || {
                            let endpoints = openscreen_app::sharing::ShareEndpoints::from_env();
                            for tok in revokable_tokens {
                                let _ = openscreen_app::sharing::revoke_google_token(&endpoints, &tok);
                            }
                        });
                    }
                    ctx.state.reset_share_state();
                    ctx.state.refresh_google_share_status(vault.as_ref());
                    let fr = ctx.state.locale.starts_with("fr");
                    ctx.state.status_banner = Some(match disconnect_res {
                        Ok(()) => {
                            if fr {
                                "Liaison Google supprimée localement d'OpenScreen ; révocation distante demandée".into()
                            } else {
                                "Google account unlinked locally from OpenScreen; remote revocation requested".into()
                            }
                        }
                        Err(err) => {
                            eprintln!("[win_shell] disconnect google share failed: {err:#}");
                            if fr {
                                format!("Impossible de supprimer certains identifiants locaux : {err:#}")
                            } else {
                                format!("Could not remove some local credentials: {err:#}")
                            }
                        }
                    });
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                }
                InspectorControlAction::ToggleExportCredit => {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::ToggleExportCredit);
                    persist_editor_settings(&ctx.state);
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
                    let api_key = resolve_fal_api_key_from_vault().unwrap_or_default();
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
                        let msg = ctx
                            .state
                            .tr_bi(
                                "editor.captions.falKeyRequired",
                                "Configure your fal.ai API key in Settings -> Voice, Lip-Sync & Translation to translate captions",
                                "Configurez votre clé fal.ai dans Paramètres -> Voix, Lip-Sync & Traduction pour traduire",
                            )
                            .to_string();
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
                        ctx.state.status_banner =
                            Some(format!("Translating captions -> {target_lang} via fal.ai..."));
                        std::thread::spawn(move || {
                            let mut total_count = 0usize;
                            let mut batch_results = Vec::new();
                            let mut first_err: Option<String> = None;
                            for (aid, segs) in clip_batches {
                                match crate::transcript_ops::translate_segments_via_fal(
                                    api_key.clone(),
                                    None,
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
                InspectorControlAction::ChatNewConversation => {
                    let was_connected =
                        ctx.state.acp.phase == crate::acp_ui::AcpConnectionPhase::Connected;
                    cancel_chat_turn(ctx);
                    ctx.state
                        .apply_panel_action(InspectorControlAction::ChatNewConversation);
                    if was_connected {
                        spawn_acp_connect(ctx);
                    }
                }
                InspectorControlAction::ChatSelectSession(id) => {
                    let was_connected =
                        ctx.state.acp.phase == crate::acp_ui::AcpConnectionPhase::Connected;
                    cancel_chat_turn(ctx);
                    ctx.state
                        .apply_panel_action(InspectorControlAction::ChatSelectSession(id));
                    if was_connected {
                        spawn_acp_connect(ctx);
                    }
                }
                InspectorControlAction::ChatDeleteSession(id) => {
                    let title = ctx.state.chat_sessions.sessions.iter().find(|s| s.id == id);
                    let title = title.map_or(String::new(), |s| s.title.clone());
                    let question = ctx
                        .state
                        .tr_bi(
                            "editor.chat.confirmDeleteConversation",
                            "Delete \"{{title}}\"?",
                            "Supprimer « {{title}} » ?",
                        )
                        .replace("{{title}}", &title);
                    if confirm_delete(hwnd, &question) {
                        let deleting_active = id == ctx.state.chat_sessions.active_session_id;
                        if deleting_active {
                            cancel_chat_turn(ctx);
                        }
                        ctx.state
                            .apply_panel_action(InspectorControlAction::ChatDeleteSession(id));
                        if deleting_active
                            && ctx.state.acp.phase == crate::acp_ui::AcpConnectionPhase::Connected
                        {
                            spawn_acp_connect(ctx);
                        }
                        ctx.state.dialog = ActiveDialog::ChatHistory;
                    }
                }
                InspectorControlAction::ChatCancelTurn => {
                    cancel_chat_turn(ctx);
                    ctx.state.status_banner = Some("Cancelled AI turn".into());
                }
                InspectorControlAction::AcpRecheckHarnesses => {
                    spawn_acp_recheck(ctx);
                }
                InspectorControlAction::AcpBrowseRegistry => {
                    spawn_acp_browse_registry(ctx);
                }
                InspectorControlAction::AcpInstallManagedOpenCode => {
                    spawn_acp_install_opencode(ctx);
                }
                InspectorControlAction::AcpConnect => {
                    spawn_acp_connect(ctx);
                }
                InspectorControlAction::AcpDisconnect => {
                    disconnect_acp_session(ctx, true);
                    ctx.state.acp.status_message = Some("Disconnected ACP harness".into());
                    ctx.state.status_banner = Some("Disconnected ACP harness".into());
                }
                InspectorControlAction::AcpSwitchToOpenCodeFal => {
                    disconnect_acp_session(ctx, false);
                    ctx.state.acp.select_harness("opencode");
                    ctx.state.acp.config.harness_id = Some("opencode".into());
                    ctx.state.acp.config.use_fal_with_opencode = true;
                    ctx.state.acp.auth_banner = None;
                    let _ = ctx.state.acp.persist_config(&ctx.state.settings_dir);
                    let vault = open_native_vault();
                    ctx.state.refresh_credential_statuses(vault.as_ref());
                    ctx.state.acp.detection = crate::acp_runtime::detect_harnesses_for_app(
                        &ctx.state.settings_dir,
                        ctx.state.fal_key_saved,
                    );
                    if !ctx.state.fal_key_saved {
                        ctx.state.acp.wizard_override = true;
                        ctx.state.dialog = ActiveDialog::Settings;
                        ctx.state.settings_tab = SettingsTab::VoiceLipSync;
                        ctx.state.dialog_scroll_y = 0.0;
                        ctx.state.status_banner = Some(
                            "Add your fal.ai API key in Voice, Lip-Sync & Translation, then connect OpenCode."
                                .into(),
                        );
                    } else if ctx.state.acp.selected_is_ready() {
                        ctx.state.chat_open = true;
                        spawn_acp_connect(ctx);
                    } else {
                        ctx.state.chat_open = true;
                        ctx.state.acp.wizard_override = true;
                        ctx.state.status_banner = Some(
                            "OpenCode + fal.ai selected — click 'Install OpenCode' in the Setup Wizard to connect."
                                .into(),
                        );
                    }
                }
                InspectorControlAction::AcpRespondPermission { request_id, allow } => {
                    if let Some(perm) = ctx.state.acp.take_pending_permission(&request_id) {
                        let opt_id =
                            crate::acp_ui::choose_permission_option_id(&perm.options, allow);
                        let acp_arc = Arc::clone(&ctx.acp_controller);
                        let ai_arc = Arc::clone(&ctx.ai_job);
                        std::thread::spawn(move || {
                            if let Ok(ctrl) = acp_arc.lock() {
                                if let Err(err) =
                                    ctrl.respond_permission(&request_id, opt_id.as_deref(), allow)
                                {
                                    if let Ok(mut j) = ai_arc.lock() {
                                        j.pending_status =
                                            Some(format!("ACP permission reply failed: {err:#}"));
                                    }
                                }
                            }
                        });
                        ctx.state.status_banner = Some(if allow {
                            format!("Allowed `{}`", perm.title)
                        } else {
                            format!("Denied `{}`", perm.title)
                        });
                    }
                }
                InspectorControlAction::AcpSelectModel(model_id) => {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::AcpSelectModel(model_id.clone()));
                    if ctx.state.acp.phase == crate::acp_ui::AcpConnectionPhase::Connected {
                        let acp_arc = Arc::clone(&ctx.acp_controller);
                        let ai_arc = Arc::clone(&ctx.ai_job);
                        std::thread::spawn(move || {
                            if let Ok(ctrl) = acp_arc.lock() {
                                if let Err(err) = ctrl.set_model(&model_id) {
                                    if let Ok(mut j) = ai_arc.lock() {
                                        j.pending_status =
                                            Some(format!("Switch model failed: {err:#}"));
                                    }
                                }
                            }
                        });
                    }
                }
                InspectorControlAction::AcpSelectMode(mode_id) => {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::AcpSelectMode(mode_id.clone()));
                    if ctx.state.acp.phase == crate::acp_ui::AcpConnectionPhase::Connected {
                        let acp_arc = Arc::clone(&ctx.acp_controller);
                        let ai_arc = Arc::clone(&ctx.ai_job);
                        std::thread::spawn(move || {
                            if let Ok(ctrl) = acp_arc.lock() {
                                if let Err(err) = ctrl.set_mode(&mode_id) {
                                    if let Ok(mut j) = ai_arc.lock() {
                                        j.pending_status =
                                            Some(format!("Switch mode failed: {err:#}"));
                                    }
                                }
                            }
                        });
                    }
                }
                InspectorControlAction::AcpCopyInstallCommand => {
                    if let Some(sel) = ctx.state.acp.selected_entry() {
                        let badge = crate::acp_ui::classify_harness_badge(&sel.status, false);
                        let cmd = crate::acp_ui::extract_copyable_command(&badge.install_steps)
                            .or_else(|| {
                                crate::acp_ui::extract_copyable_command(&sel.install_commands)
                            });
                        if let Some(text) = cmd {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                let _ = cb.set_text(text);
                                ctx.state.acp.status_message =
                                    Some("Copied install command to clipboard".into());
                                ctx.state.status_banner =
                                    Some("Copied install command to clipboard".into());
                            }
                        }
                    }
                }
                InspectorControlAction::AcpCopyLiveMcpSnippet => {
                    let snippet = crate::acp_ui::format_live_mcp_snippet(
                        &ctx.state.acp.selected_harness_id,
                        &ctx.state.mcp_status.url,
                        &ctx.state.mcp_status.token,
                    );
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(snippet);
                        ctx.state.acp.status_message =
                            Some("Copied Live MCP HTTP snippet to clipboard".into());
                        ctx.state.status_banner =
                            Some("Copied Live MCP HTTP snippet to clipboard".into());
                    }
                }
                InspectorControlAction::AcpCopyAuthLoginCommand => {
                    let cmd = ctx
                        .state
                        .acp
                        .auth_banner
                        .as_ref()
                        .and_then(|b| b.login_command.clone())
                        .or_else(|| ctx.state.acp.official_login_command_for(None));
                    if let Some(text) = cmd {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            let _ = cb.set_text(text.clone());
                            ctx.state.status_banner =
                                Some(format!("Copied `{text}` to clipboard"));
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
                InspectorControlAction::OpenSettingsFromChat => {
                    let probe = probe_stt_runtime(&ctx.state.settings_dir);
                    ctx.state.stt_status = probe.summary;
                    ctx.state.stt_models_disk_bytes = probe.models_disk_bytes;
                    let vault = open_native_vault();
                    ctx.state.refresh_credential_statuses(vault.as_ref());
                    ctx.state
                        .apply_panel_action(InspectorControlAction::OpenSettingsFromChat);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::OpenAvatarStudioSettings | InspectorControlAction::OpenVoiceSettings => {
                    refresh_voice_settings(ctx);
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
                    if tab == SettingsTab::Sharing {
                        let vault = open_native_vault();
                        ctx.state.refresh_google_share_status(vault.as_ref());
                    }
                    if tab == SettingsTab::VoiceLipSync {
                        refresh_voice_settings(ctx);
                    } else if ctx.state.avatar_capture_recording {
                        cancel_avatar_guided_capture(ctx);
                    }
                    if tab == SettingsTab::VoiceLipSync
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
                InspectorControlAction::DialogCancel => {
                    if ctx.state.dialog == ActiveDialog::EditClip {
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
                InspectorControlAction::TranscribeActiveClip => {
                    if ctx.state.narration.generating() {
                        return;
                    }
                    let target_asset = if ctx.state.mode == EditorWorkspaceMode::Media {
                        ctx.state.stt_language = ctx.state.media_transcript_lang.clone();
                        ctx.state.media_selected_asset_id.clone()
                    } else {
                        let doc = &ctx.state.doc;
                        openscreen_core::narration::Sheet::new(doc).untranscribed(doc).map(|c| c.asset_id.clone())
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
                        && ctx.state.settings_tab == SettingsTab::VoiceLipSync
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
                        .chain(layout.media_detail_controls.iter())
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
                InspectorControlAction::SetAudioTrackGainDb(_)
                | InspectorControlAction::SetClipGainDb(..)
                | InspectorControlAction::ToggleClipMute(_)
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
                        ctx.hud.source_is_window = src.source_type == "window";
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
                        let result = recycle_media(ctx, std::iter::once(&path).chain(&sidecars));
                        refresh_managed_recordings_state(ctx);
                        match result {
                            Ok(()) => {
                                ctx.state.status_banner =
                                    Some("Moved recording and sidecars to Recycle Bin".into());
                            }
                            Err(err) => ctx.state.managed_recordings_error = Some(err),
                        }
                    }
                }
                InspectorControlAction::ManageRecConfirmDelete => {
                    let bundles: Vec<_> = ctx
                        .state
                        .managed_recordings
                        .iter()
                        .filter(|b| {
                            !b.in_open_project
                                && ctx.state.managed_recordings_selected.contains(&b.primary_path)
                        })
                        .cloned()
                        .collect();
                    let errors: Vec<String> = bundles
                        .iter()
                        .filter_map(|b| {
                            recycle_media(ctx, std::iter::once(&b.primary_path).chain(&b.sidecars)).err()
                        })
                        .collect();
                    ctx.state.managed_recordings_selected.clear();
                    refresh_managed_recordings_state(ctx);
                    ctx.state.status_banner = Some(format!(
                        "Moved {} recording(s) to Recycle Bin",
                        bundles.len() - errors.len()
                    ));
                    if !errors.is_empty() {
                        ctx.state.managed_recordings_error = Some(errors.join(" · "));
                    }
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
                        end_export_preview_pause(ctx);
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
                        let recordings = entry
                            .as_ref()
                            .filter(|_| ctx.state.open_project_delete_recordings)
                            .map(|e| e.owned_recordings.clone())
                            .unwrap_or_default();
                        // The project goes last, so a recording that cannot move leaves it usable.
                        match recycle_media(ctx, recordings.iter().chain([&path])) {
                            Ok(()) => {
                                if let Some(pid) = entry.as_ref().and_then(|e| e.project_id.as_ref()) {
                                    crate::recordings_store::delete_project_chat_file(
                                        &ctx.state.settings_dir,
                                        pid,
                                    );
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
                                refresh_open_projects_state(ctx);
                                ctx.state.open_project_error = Some(err);
                            }
                        }
                    }
                }
                InspectorControlAction::NewProjectCreateMedia
                | InspectorControlAction::NewProjectCreateRecord => {
                    let is_media = matches!(act, InspectorControlAction::NewProjectCreateMedia);
                    let custom_title = ctx.state.new_project_title_draft.trim().to_string();
                    disconnect_acp_session(ctx, false);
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
                        g.asset_loudness_gain.clear();
                        g.decoded_pcm = None;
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
                InspectorControlAction::EditClipSelectClip(clip_id) => {
                    ctx.gpu.clear_edit_clip_preview();
                    ctx.state.open_edit_clip(Some(&clip_id));
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::EditClipApply => {
                    ctx.state.apply_panel_action(InspectorControlAction::EditClipApply);
                    ctx.gpu.reset_compositor_session();
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                    ctx.audio_clock.request_seek(ctx.state.timeline_sec);
                }
                InspectorControlAction::ChatUndoBatch => {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::ChatUndoBatch);
                    ctx.gpu.reset_compositor_session();
                    spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                }
                InspectorControlAction::ChatConfirmRevert => {
                    ctx.state
                        .apply_panel_action(InspectorControlAction::ChatConfirmRevert);
                    ctx.gpu.reset_compositor_session();
                    spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                }
                InspectorControlAction::ChatCopyMessage(idx) => {
                    if let Some(t) = ctx.state.acp.copyable_text_at(idx) {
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
                        let catalog = openscreen_core::stt::WHISPER_DOWNLOAD_CATALOG;
                        let entry = catalog[idx % catalog.len()];
                        let mname = entry.display_name;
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
                            let res = if let Some(shared_idx) = entry.shared_index {
                                crate::settings_store::download_whisper_model_by_index(
                                    &config_dir,
                                    shared_idx,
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
                                )
                            } else {
                                let dest = config_dir
                                    .join("stt-models")
                                    .join("whisper-ggml")
                                    .join(entry.target_filename);
                                download_stt_url_with_curl(entry.download_url, &dest, None)
                                    .map(|()| dest)
                            };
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
                                        s.pending_auto_enable_auto_transcribe = true;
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
                    let catalog = openscreen_core::stt::WHISPER_DOWNLOAD_CATALOG;
                    let entry = catalog[idx % catalog.len()];
                    let mname = entry.display_name;
                    let res = if let Some(shared_idx) = entry.shared_index {
                        crate::settings_store::delete_whisper_model_by_index(
                            &ctx.state.settings_dir,
                            shared_idx,
                        )
                    } else {
                        delete_stt_files_matching(&ctx.state.settings_dir, entry.filename_prefix)
                    };
                    match res {
                        Ok(freed) => {
                            let mb = (freed as f64) / (1024.0 * 1024.0);
                            let probe = probe_stt_runtime(&ctx.state.settings_dir);
                            ctx.state.stt_status = probe.summary;
                            ctx.state.stt_models_disk_bytes = probe.models_disk_bytes;
                            if missing_stt_models_download_mb(&ctx.state.settings_dir).is_some() {
                                ctx.stt_download_confirmed = false;
                                if ctx.state.auto_transcribe_import {
                                    ctx.state.auto_transcribe_import = false;
                                    let _ = save_persisted_settings(
                                        &ctx.state.settings_dir,
                                        &ctx.state.to_persisted_settings(),
                                    );
                                }
                            }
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
                InspectorControlAction::DownloadSileroVad => {
                    if !ctx.stt_job.lock().is_ok_and(|s| s.running) {
                        ctx.stt_cancel.store(false, Ordering::Relaxed);
                        let stt_arc = Arc::clone(&ctx.stt_job);
                        let config_dir = ctx.state.settings_dir.clone();
                        let vad = openscreen_core::stt::SILERO_VAD_MODEL;
                        if let Ok(mut s) = stt_arc.lock() {
                            s.running = true;
                            s.finished = false;
                            s.phase = SttPhase::Downloading;
                            s.progress_pct = 0.0;
                            s.progress_label = "Downloading Silero VAD…".into();
                            s.pending_error = None;
                        }
                        ctx.state.stt_phase = SttPhase::Downloading;
                        ctx.state.stt_progress_pct = 0.0;
                        ctx.state.stt_progress_label = "Downloading Silero VAD…".into();
                        std::thread::spawn(move || {
                            let dest = config_dir
                                .join("stt-models")
                                .join(vad.cache_dir)
                                .join(vad.file);
                            let res = download_stt_url_with_curl(
                                vad.url,
                                &dest,
                                Some(vad.expected_sha256),
                            );
                            let probe = probe_stt_runtime(&config_dir);
                            if let Ok(mut s) = stt_arc.lock() {
                                s.running = false;
                                s.finished = true;
                                s.models_disk_bytes = Some(probe.models_disk_bytes);
                                s.pending_stt_status = Some(probe.summary);
                                match res {
                                    Ok(()) => {
                                        s.phase = SttPhase::Idle;
                                        s.progress_pct = 100.0;
                                        if missing_stt_models_download_mb(&config_dir).is_none() {
                                            s.pending_auto_enable_auto_transcribe = true;
                                        }
                                        let msg = "Downloaded Silero VAD model".to_string();
                                        s.pending_settings_status = Some(msg.clone());
                                        s.pending_status = Some(msg);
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
                InspectorControlAction::DeleteSileroVad => {
                    match delete_stt_files_matching(&ctx.state.settings_dir, "ggml-silero") {
                        Ok(_) => {
                            let probe = probe_stt_runtime(&ctx.state.settings_dir);
                            ctx.state.stt_status = probe.summary;
                            ctx.state.stt_models_disk_bytes = probe.models_disk_bytes;
                            if missing_stt_models_download_mb(&ctx.state.settings_dir).is_some() {
                                ctx.stt_download_confirmed = false;
                                if ctx.state.auto_transcribe_import {
                                    ctx.state.auto_transcribe_import = false;
                                    let _ = save_persisted_settings(
                                        &ctx.state.settings_dir,
                                        &ctx.state.to_persisted_settings(),
                                    );
                                }
                            }
                            let msg = "Deleted Silero VAD model".to_string();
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
                InspectorControlAction::AboutSaveDiagnostics => {
                    let msg = write_diagnostics_bundle(&ctx.state);
                    ctx.state.status_banner = Some(msg);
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
                            added += append_non_overlapping_zooms(
                                &mut ctx.state.doc.zoom_ranges,
                                planned,
                            );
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
                InspectorControlAction::TimelineImportAudioFile => {
                    ctx.state.add_audio_popover_open = false;
                    import_audio_track_dialog(ctx);
                    ctx.layout_dirty = true;
                    ctx.needs_render = true;
                    ctx.uia_deferred = true;
                }
                InspectorControlAction::AutoEnhanceCutAudioSilences => {
                    ctx.state.auto_enhance_popover_open = false;
                    if ctx.state.audio_silence_scanning {
                        return;
                    }
                    if ctx.state.doc.timeline.clips.is_empty() {
                        ctx.state.status_banner = Some(
                            ctx.state
                                .tr("timeline.toolbar.noRecordedSound", "No recorded sound to cut silences from")
                                .to_string(),
                        );
                        return;
                    }
                    let doc_clone = ctx.state.doc.clone();
                    let proj_id = doc_clone.project.id.clone();
                    let clip_count = doc_clone.timeline.clips.len();
                    let (tx, rx) = std::sync::mpsc::channel();
                    ctx.audio_silence_rx = Some(rx);
                    ctx.state.audio_silence_scanning = true;
                    ctx.state.status_banner = Some("Scanning audio for silences…".into());
                    std::thread::spawn(move || {
                        let scan =
                            openscreen_app::silence_detect::detect_document_audio_silences(&doc_clone);
                        let _ = tx.send((proj_id, clip_count, scan));
                    });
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
                    } else if ctx.state.acp.phase != crate::acp_ui::AcpConnectionPhase::Connected {
                        ctx.state.chat_open = true;
                        ctx.state.acp.wizard_override = true;
                        ctx.state.status_banner = Some(
                            "Connect an ACP harness in AI Chat to run Smart Cuts".into(),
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
                InspectorControlAction::ToggleAutoTranscribe => {
                    let missing_mb = missing_stt_models_download_mb(&ctx.state.settings_dir);
                    let outcome = apply_auto_transcribe_toggle(
                        ctx.state.auto_transcribe_import,
                        missing_mb.is_none(),
                        ctx.stt_download_confirmed,
                        || {
                            confirm_stt_model_download(
                                hwnd,
                                &ctx.state.locale,
                                missing_mb.unwrap_or(DEFAULT_STT_DOWNLOAD_APPROX_MB),
                            )
                        },
                    );
                    ctx.stt_download_confirmed = outcome.confirmed;
                    if outcome.auto_transcribe == ctx.state.auto_transcribe_import {
                        return;
                    }
                    ctx.state
                        .apply_panel_action(InspectorControlAction::ToggleAutoTranscribe);
                    if let Err(err) = save_persisted_settings(
                        &ctx.state.settings_dir,
                        &ctx.state.to_persisted_settings(),
                    ) {
                        eprintln!("[win_shell] save_persisted_settings failed: {err:#}");
                    }
                    if ctx.state.auto_transcribe_import {
                        enqueue_auto_transcribe_for_doc(ctx);
                        if outcome.start_download && !ctx.stt_job.lock().is_ok_and(|s| s.running) {
                            spawn_stt_models_download(ctx);
                        }
                    }
                    ctx.uia_deferred = true;
                }
                other => {
                    let is_mcp_runtime_change = matches!(
                        other,
                        InspectorControlAction::ToggleMcpServer
                            | InspectorControlAction::ToggleMcpAllowEdits
                    );
                    let is_setting_change = matches!(
                        other,
                        InspectorControlAction::DialogToggleAgentEdits
                            | InspectorControlAction::AcpToggleAllowEdits
                            | InspectorControlAction::SelectWhisperModel(_)
                            | InspectorControlAction::SelectSttLanguage(_)
                            | InspectorControlAction::SelectMediaTranscriptLang(_)
                            | InspectorControlAction::ToggleVoiceEnhance
                            | InspectorControlAction::ToggleEchoCancellation
                            | InspectorControlAction::ToggleMixToMono
                            | InspectorControlAction::SetLoudnessPreset(_)
                            | InspectorControlAction::SelectTtsProvider(_)
                            | InspectorControlAction::ToggleMuteRecording
                            | InspectorControlAction::ToggleMcpServer
                            | InspectorControlAction::ToggleMcpAllowEdits
                            | InspectorControlAction::RecToggleSystemAudio
                            | InspectorControlAction::RecToggleMic
                            | InspectorControlAction::RecToggleCamera
                            | InspectorControlAction::RecToggleEditableCursor
                            | InspectorControlAction::RecToggleAutoZoom
                            | InspectorControlAction::RecToggleKeystrokes
                            | InspectorControlAction::RecToggleEchoCancellation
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
                    match other {
                        InspectorControlAction::ShortcutBeginCapture(_) => {
                            if ctx.state.capturing_shortcut.is_some() {
                                unregister_all_global_hotkeys(hwnd);
                            } else {
                                let _ = register_all_global_hotkeys(hwnd, &ctx.state.shortcuts);
                            }
                        }
                        InspectorControlAction::ShortcutsSaveDraft
                        | InspectorControlAction::ShortcutsCancelDraft
                        | InspectorControlAction::ShortcutsResetDefaults
                        | InspectorControlAction::ShortcutsResetGlobalDefaults
                        | InspectorControlAction::ShortcutsSwapConflict
                        | InspectorControlAction::ShortcutsCancelConflict
                        | InspectorControlAction::DialogCancel => {
                            let failed = register_all_global_hotkeys(hwnd, &ctx.state.shortcuts);
                            if !failed.is_empty() {
                                ctx.state.status_banner = Some(format!(
                                    "Could not register global hotkeys: {}",
                                    failed.join(", ")
                                ));
                            }
                        }
                        _ => {}
                    }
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
                            | InspectorControlAction::RecToggleAutoZoom
                            | InspectorControlAction::RecToggleKeystrokes
                            | InspectorControlAction::RecToggleEchoCancellation
                            | InspectorControlAction::RecToggleCountdown
                            | InspectorControlAction::SelectRecMicDevice(_)
                            | InspectorControlAction::SelectRecCamDevice(_)
                    ) {
                        ctx.hud.system_audio_enabled = ctx.state.rec_system_audio;
                        ctx.hud.mic_enabled = ctx.state.rec_mic;
                        ctx.hud.camera_enabled = ctx.state.rec_camera;
                        ctx.hud.editable_cursor = ctx.state.rec_editable_cursor;
                        ctx.hud.auto_zoom_enabled = ctx.state.rec_auto_zoom;
                        ctx.hud.keystrokes_enabled = ctx.state.rec_keystrokes_enabled;
                        ctx.hud.echo_cancellation_enabled = ctx.state.rec_echo_cancellation;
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
            ctx.state.rec_add_to_current_project = !ctx.state.rec_add_to_current_project;
            ctx.uia_deferred = true;
        }
        UiControlHit::RecNewRecording => {
            if ctx.state.rec_add_to_current_project {
                start_wgc_recording(hwnd, ctx, RecTargetMode::AddToCurrentProject, true);
            } else {
                guard_or_run_destructive_action(hwnd, ctx, PendingUnsavedAction::Record);
            }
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
                    ctx.state.add_audio_popover_open = false;
                    ctx.state.layout_change_popover_open = false;
                    ctx.state.clip_picker_open = false;
                    ctx.state.app_menu_open = false;
                    ctx.state.presets_menu_open = false;
                    ctx.uia_deferred = true;
                }
                TimelineToolKind::AddZoom => {
                    let end_ms = (t_ms + 2400.0).min(raw_timeline_duration_sec(&ctx.state.doc) * 1000.0);
                    match ctx.state.apply_command(DocumentCommand::AddZoomRegion {
                        start_ms: t_ms,
                        end_ms,
                        depth: 2,
                        cx: 0.5,
                        cy: 0.5,
                        clip_id: None,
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
                    let start_sec = ctx.state.timeline_sec.max(0.0);
                    match ctx.state.apply_command(DocumentCommand::TrimClip {
                        asset_id: None,
                        clip_id: None,
                        start_sec,
                        end_sec: start_sec + 1.2,
                        reason: Some("Trim".into()),
                    }) {
                        Ok(outcome) => {
                            if let Some(new_id) = outcome.created_id {
                                ctx.state.selected_id = Some(new_id);
                                ctx.state.selected_inserted_clip_id = None;
                                ctx.state.focused_input = None;
                                ctx.state.narration.blur();
                                ctx.state.inspector_open = true;
                                ctx.state.inspector_scroll_y = 0.0;
                            }
                            sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                            ctx.gpu.reset_compositor_session();
                        }
                        Err(err) => {
                            eprintln!("[win_shell] TrimClip failed: {err:#}");
                        }
                    }
                }
                TimelineToolKind::SplitClip => {
                    if let Some(id) = ctx.state.split_target().map(str::to_owned) {
                        split_at_playhead(ctx, id);
                    }
                }
                TimelineToolKind::AddAnnotation => {
                    match ctx.state.apply_command(DocumentCommand::AddAnnotation {
                        kind: AnnotationType::Text,
                        start_ms: t_ms,
                        end_ms: t_ms + 2000.0,
                        content: "Callout".into(),
                        x: 20.0,
                        y: 20.0,
                        width: 30.0,
                        height: 14.0,
                    }) {
                        Ok(outcome) => {
                            if let Some(new_id) = outcome.created_id.or_else(|| {
                                ctx.state.doc.annotations.last().map(|a| a.id.clone())
                            }) {
                                ctx.state.selected_id = Some(new_id);
                                ctx.state.selected_inserted_clip_id = None;
                                ctx.state.focused_input = None;
                                ctx.state.narration.blur();
                                ctx.state.inspector_open = true;
                                ctx.state.inspector_scroll_y = 0.0;
                            }
                        }
                        Err(err) => {
                            eprintln!("[win_shell] AddAnnotation failed: {err:#}");
                        }
                    }
                }
                TimelineToolKind::AddSpeed => {
                    let prev = ctx.state.doc.clone();
                    let end_sec = (ctx.state.timeline_sec + 1.5).min(raw_timeline_duration_sec(&ctx.state.doc));
                    if end_sec <= ctx.state.timeline_sec {
                        return;
                    }
                    let new_idx = ctx.state.doc.timeline.speed_ranges.len();
                    ctx.state.doc.timeline.speed_ranges.push(AxcutRange {
                        start_sec: ctx.state.timeline_sec,
                        end_sec,
                        reason: "1.50×".into(),
                    });
                    ctx.state.sync_legacy_speed_regions();
                    ctx.state.selected_id = Some(format!("speed_{new_idx}"));
                    ctx.state.selected_inserted_clip_id = None;
                    ctx.state.focused_input = None;
                    ctx.state.narration.blur();
                    ctx.state.inspector_open = true;
                    ctx.state.inspector_scroll_y = 0.0;
                    ctx.state.history.push_snapshot("Add speed", prev);
                    ctx.state.dirty = true;
                    ctx.state.scene_dirty = true;
                }
                TimelineToolKind::AddAudio => {
                    ctx.state.add_audio_popover_open = false;
                    ctx.state.auto_enhance_popover_open = false;
                    ctx.state.layout_change_popover_open = false;
                    ctx.state.clip_picker_open = false;
                    ctx.state.app_menu_open = false;
                    ctx.state.presets_menu_open = false;
                    import_audio_track_dialog(ctx);
                    ctx.uia_deferred = true;
                }
                TimelineToolKind::AutoFocusAll => {
                    if ctx.state.doc.zoom_ranges.is_empty() {
                        ctx.state.status_banner = Some("Add zoom regions to apply auto-focus".into());
                    } else {
                        let prev = ctx.state.doc.clone();
                        ctx.state.doc.toggle_auto_focus_all();
                        let count = ctx.state.doc.zoom_ranges.len();
                        let word = if ctx.state.doc.auto_focus_all() { "enabled" } else { "disabled" };
                        ctx.state.history.push_snapshot("Auto-focus all zooms", prev);
                        ctx.state.dirty = true;
                        ctx.state.scene_dirty = true;
                        ctx.state.status_banner =
                            Some(format!("Auto-focus {word} on {count} zoom regions"));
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
                        ctx.state.auto_enhance_popover_open = false;
                        ctx.state.add_audio_popover_open = false;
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
            if ctx.state.chat_running || ctx.state.acp.streaming {
                handle_ui_hit(
                    hwnd,
                    ctx,
                    UiControlHit::PanelControl(InspectorControlAction::ChatCancelTurn),
                );
                return;
            }
            if ctx.state.acp.phase != crate::acp_ui::AcpConnectionPhase::Connected {
                ctx.state.acp.wizard_override = true;
                ctx.state.status_banner = Some(
                    "Connect an ACP harness in the Setup Wizard before sending a prompt.".into(),
                );
                return;
            }
            let prompt = ctx.state.ime.display_text();
            if !prompt.trim().is_empty() {
                // Capture pre-turn document snapshot for 1-click Undo AI / Rewind!
                let pre_turn_doc = ctx.state.doc.clone();
                ctx.state.chat_undo_batch_doc = Some(pre_turn_doc.clone());
                let user_item_idx = ctx.state.acp.items.len();
                ctx.state
                    .chat_checkpoints
                    .push((user_item_idx, pre_turn_doc));

                let resume_summary = ctx
                    .state
                    .acp
                    .build_resume_summary(ctx.state.chat_sessions.active_session());
                let project_ctx = ctx.state.acp.build_project_context(&ctx.state.doc);

                ctx.state.ime.committed.clear();
                ctx.state
                    .acp
                    .begin_user_turn(prompt.clone(), Some(user_item_idx));
                ctx.state.chat_running = true;
                ctx.state.chat_scroll_y = 100_000.0;

                let now = utc_iso_now();
                ctx.state.acp.sync_to_session_record(
                    ctx.state.chat_sessions.active_session_mut(),
                    &now,
                );
                let _ = ctx.state.chat_sessions.save(&ctx.state.settings_dir);

                let acp_arc = Arc::clone(&ctx.acp_controller);
                let ai_arc = Arc::clone(&ctx.ai_job);
                std::thread::spawn(move || {
                    let res = match acp_arc.lock() {
                        Ok(mut ctrl) => ctrl
                            .send_prompt(&prompt, Some(&project_ctx), resume_summary.as_deref())
                            .map_err(|e| format!("{e:#}")),
                        Err(_) => Err("ACP controller mutex poisoned".to_string()),
                    };
                    if let Err(err) = res {
                        if let Ok(mut j) = ai_arc.lock() {
                            j.pending_acp_send_error = Some(err);
                        }
                    }
                });
            }
        }
        UiControlHit::TimelineZoomOut => {
            let dur = raw_timeline_duration_sec(&ctx.state.doc).max(1.0);
            ctx.state.timeline_zoom = (ctx.state.timeline_zoom / 1.35).clamp(1.0, 12.0);
            let vis_span = dur / (ctx.state.timeline_zoom as f64);
            let max_s = (dur - vis_span).max(0.0) as f32;
            ctx.state.timeline_scroll_x = ctx.state.timeline_scroll_x.clamp(0.0, max_s);
            ctx.layout_dirty = true;
            ctx.needs_render = true;
        }
        UiControlHit::TimelineZoomFit => {
            ctx.state.timeline_zoom = 1.0;
            ctx.state.timeline_scroll_x = 0.0;
            ctx.layout_dirty = true;
            ctx.needs_render = true;
        }
        UiControlHit::TimelineZoomIn => {
            let dur = raw_timeline_duration_sec(&ctx.state.doc).max(1.0);
            ctx.state.timeline_zoom = (ctx.state.timeline_zoom * 1.35).clamp(1.0, 12.0);
            let vis_span = dur / (ctx.state.timeline_zoom as f64);
            let max_s = (dur - vis_span).max(0.0) as f32;
            let centered = (ctx.state.timeline_sec - vis_span * 0.5).max(0.0) as f32;
            ctx.state.timeline_scroll_x = centered.clamp(0.0, max_s);
            ctx.layout_dirty = true;
            ctx.needs_render = true;
        }
        UiControlHit::PlayPause => {
            toggle_play_pause(ctx);
        }
        UiControlHit::TransportClockToggle => {
            ctx.state.transport_clock = ctx.state.transport_clock.toggled();
            persist_editor_settings(&ctx.state);
            ctx.needs_render = true;
            ctx.uia_deferred = true;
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
            ctx.state.selected_marker_id = None;
            if kind == TimelinePillKind::Clip {
                narration_input::select_clip(ctx, &id, false);
            } else {
                ctx.state.selected_id = Some(id);
                ctx.state.inspector_open = true;
            }
            ctx.uia_deferred = true;
        }
        UiControlHit::TimelineMarker { id, raw_sec } => {
            ctx.state.selected_marker_id = Some(id);
            seek_timeline_lock_free(ctx, raw_sec);
            ctx.layout_dirty = true;
            ctx.needs_render = true;
            ctx.uia_deferred = true;
        }
        UiControlHit::LevelStretchButton(idx) => {
            let layout = current_layout(ctx, hwnd);
            let bar = ctx.state.level_stretch_bar(&layout);
            if let Some(button) = bar.get(idx) {
                if let Err(err) = ctx.state.apply_level_stretch(&layout, button) {
                    eprintln!("[win_shell] level stretch failed: {err:#}");
                }
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                ctx.layout_dirty = true;
                ctx.needs_render = true;
                ctx.uia_deferred = true;
            }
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
            sync_hud_locale_and_persist(ctx, &code);
        }
        DropdownOptionAction::AcpSelectModel(model) => {
            ctx.state.focused_input = None;
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::AcpSelectModel(model)),
            );
        }
        DropdownOptionAction::AcpSelectMode(mode) => {
            ctx.state.focused_input = None;
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::AcpSelectMode(mode)),
            );
        }
        DropdownOptionAction::SelectMediaTranscriptLang(lang) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectMediaTranscriptLang(lang)),
            );
        }
        DropdownOptionAction::SelectColorLutPreset(preset_id) => {
            handle_ui_hit(
                hwnd,
                ctx,
                UiControlHit::PanelControl(InspectorControlAction::SelectColorLutPreset(preset_id)),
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
        DropdownOptionAction::ContextJumpToMarker(id) => {
            ctx.state
                .apply_panel_action(InspectorControlAction::JumpToTimelineMarker(id));
            seek_timeline_lock_free(ctx, ctx.state.timeline_sec);
        }
        DropdownOptionAction::ContextDeleteMarker(id) => {
            ctx.state
                .apply_panel_action(InspectorControlAction::RemoveTimelineMarker(id));
            ctx.layout_dirty = true;
            ctx.needs_render = true;
        }
        DropdownOptionAction::ContextDuplicateItem(id) => {
            ctx.state.selected_id = Some(id);
            if ctx.state.duplicate_selected_region() {
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
            }
        }
        DropdownOptionAction::ContextSplitClipAtPlayhead(id) => split_at_playhead(ctx, id),
        DropdownOptionAction::Title => {}
        DropdownOptionAction::ContextLevel(lane, openscreen_core::level_lane::LevelEdit::SelectStretch { secs }) => {
            ctx.state.level_stretch = Some(openscreen_core::level_lane::LevelStretch { target: lane.target, secs });
            ctx.uia_deferred = true;
        }
        DropdownOptionAction::ContextLevel(lane, edit) => {
            let command = lane.edited(edit).command(&ctx.state.doc);
            if let Err(err) = ctx.state.apply_command(command) {
                eprintln!("[win_shell] level point failed: {err:#}");
            }
            sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
        }
        DropdownOptionAction::ContextEditClip(id) => {
            ctx.state.open_edit_clip(Some(&id));
        }
        DropdownOptionAction::ContextRevealInExplorer(asset_id) => {
            if let Some(asset) = ctx.state.doc.assets.iter().find(|a| a.id == asset_id) {
                let p = PathBuf::from(&asset.original_path);
                if let Err(err) = openscreen_app::file_actions::reveal_in_folder(&p) {
                    eprintln!("[win_shell] reveal media failed: {err:#}");
                    ctx.state.status_banner = Some(
                        ctx.state
                            .tr("editor.contextMenu.revealFailed", "Could not show the file")
                            .to_string(),
                    );
                }
            }
        }
        DropdownOptionAction::ContextRevealWebcamInExplorer(asset_id) => {
            if let Some(cam) = ctx
                .state
                .doc
                .assets
                .iter()
                .find(|a| a.id == asset_id)
                .and_then(|a| a.camera_track.as_ref())
            {
                let p = PathBuf::from(&cam.source_path);
                if let Err(err) = openscreen_app::file_actions::reveal_in_folder(&p) {
                    eprintln!("[win_shell] reveal webcam failed: {err:#}");
                    ctx.state.status_banner = Some(
                        ctx.state
                            .tr("editor.contextMenu.revealFailed", "Could not show the file")
                            .to_string(),
                    );
                }
            }
        }
        DropdownOptionAction::ContextCopyFilePath(asset_id) => {
            if let Some(asset) = ctx.state.doc.assets.iter().find(|a| a.id == asset_id) {
                if let Ok(mut cb) = arboard::Clipboard::new() {
                    if cb.set_text(asset.original_path.clone()).is_ok() {
                        ctx.state.status_banner = Some(
                            ctx.state
                                .tr("editor.contextMenu.pathCopied", "Path copied")
                                .to_string(),
                        );
                    } else {
                        ctx.state.status_banner = Some(
                            ctx.state
                                .tr("editor.contextMenu.copyFailed", "Could not copy the path")
                                .to_string(),
                        );
                    }
                }
            }
        }
        DropdownOptionAction::ContextSaveRawCopy(asset_id) => {
            if let Some(asset) = ctx.state.doc.assets.iter().find(|a| a.id == asset_id) {
                let src = PathBuf::from(&asset.original_path);
                let suggested = openscreen_app::file_actions::suggested_raw_copy_filename(&src);
                let title = ctx
                    .state
                    .tr("dialogs.fileDialogs.saveRawCopy", "Save a copy of the original")
                    .to_string();
                if let Some(dst) = rfd::FileDialog::new()
                    .set_title(&title)
                    .set_file_name(&suggested)
                    .save_file()
                {
                    match openscreen_app::file_actions::save_raw_copy(&src, &dst) {
                        Ok(_) => {
                            ctx.state.status_banner = Some(
                                ctx.state
                                    .tr("editor.contextMenu.rawCopySaved", "Copy saved")
                                    .to_string(),
                            );
                        }
                        Err(err) => {
                            eprintln!("[win_shell] save_raw_copy failed: {err:#}");
                            ctx.state.status_banner = Some(
                                ctx.state
                                    .tr("editor.contextMenu.rawCopyFailed", "Could not save the copy")
                                    .to_string(),
                            );
                        }
                    }
                }
            }
        }
        DropdownOptionAction::ContextAddMediaToTimeline(asset_id) => {
            if add_library_clip(ctx, &asset_id) {
                ctx.state.mode = EditorWorkspaceMode::Edit;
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

// Legacy speech inserts only prepare audio and the still frame. Camera work
// belongs to the confirmed narration plan, including on an inserted clip.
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

    let (host_asset_id, host_video_path, cut_source_sec, vid_w, vid_h, vid_fps) =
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
            let (w, h, fps) = parent_asset
                .and_then(|a| a.video.as_ref())
                .map(|v| (v.width.max(320), v.height.max(180), v.fps.clamp(15.0, 60.0)))
                .unwrap_or((1920, 1080, 30.0));
            (Some(parent_id), path, cut_sec, w, h, fps)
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
            let (w, h, fps) = asset
                .and_then(|a| a.video.as_ref())
                .map(|v| (v.width.max(320), v.height.max(180), v.fps.clamp(15.0, 60.0)))
                .unwrap_or((1920, 1080, 30.0));
            (aid, path, cut_sec, w, h, fps)
        };

    let fal_voice_model = ctx.state.fal_voice_model.clone();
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
        "Step 1/2 · Cloning speaker voice from recording…".to_owned()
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
                push_progress("Step 1/2 · Cloning speaker voice from recording…".to_owned());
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
                        &mut |p| push_progress(format!("Step 1/2 · {p}")),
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
                push_progress("Step 1/2 · Cloning speaker voice from recording…".to_owned());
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
            let step_msg = if need_clone_now {
                "Step 2/2 · Generating speech with cloned voice…".to_owned()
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

        let completion_notice = no_key_subtitle_notice;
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
                    clip_media_path: clip_media_str,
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
                        webcam_mode: openscreen_core::document::InsertedWebcamMode::HideWebcam,
                        clip_media_path: clip_media_str,
                        audio_path: audio_path_str,
                        animated_webcam_path: None,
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

// Missing audio metadata is normal for older projects. Ask FFmpeg on the
// worker before downloading models, and only reject a confirmed video-only file.
fn video_without_audio(
    asset: &AxcutAsset,
    probe: impl FnOnce(&std::path::Path) -> Option<crate::capture::ProbedMediaInfo>,
) -> bool {
    asset.kind == AssetKind::Video
        && asset.audio.is_none()
        && probe(std::path::Path::new(&asset.original_path)).is_some_and(|media| !media.has_audio)
}

#[test]
fn stt_checks_legacy_video_before_downloading_models() {
    use crate::capture::parse_ffmpeg_probe_output;
    let mut asset: AxcutAsset = serde_json::from_value(serde_json::json!({
        "id": "test", "label": "Screen", "originalPath": "screen.mp4"
    })).unwrap();
    let video = "Duration: 00:00:12.65, start: 0.000000\nStream #0:0: Video: h264, 1024x768, 60 fps";
    let recorded = format!("{video}\nStream #0:1: Audio: aac, 48000 Hz, stereo");
    assert!(video_without_audio(&asset, |path| {
        assert_eq!(path, std::path::Path::new("screen.mp4"));
        parse_ffmpeg_probe_output(video)
    }));
    assert!(!video_without_audio(&asset, |_| parse_ffmpeg_probe_output(&recorded)));
    assert!(!video_without_audio(&asset, |_| None));
    asset.audio = parse_ffmpeg_probe_output(&recorded).unwrap().audio;
    assert!(!video_without_audio(&asset, |_| panic!("already has audio")));
    asset.audio = None;
    asset.kind = AssetKind::Audio;
    assert!(!video_without_audio(&asset, |_| panic!("audio-only file")));
}

/// Approximate combined download size (MB) of Whisper Small q8_0 + Silero VAD (#1733).
const DEFAULT_STT_DOWNLOAD_APPROX_MB: u64 = 266;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SttDownloadDecision {
    /// Required models are already installed locally (or user already opted in this session).
    Proceed,
    /// Explicit user transcription request when models are missing: prompt with ~266 MB size first.
    PromptForDownload,
    /// Automatic background transcription when models are missing: never download silently.
    SkipSilentAutoDownload,
}

fn approximate_stt_download_mb(whisper_present: bool, vad_present: bool) -> Option<u64> {
    match (whisper_present, vad_present) {
        (true, true) => None,
        (false, false) => Some(DEFAULT_STT_DOWNLOAD_APPROX_MB),
        (false, true) => Some(265),
        (true, false) => Some(1),
    }
}

fn missing_stt_models_download_mb(config_dir: &std::path::Path) -> Option<u64> {
    let whisper_present =
        openscreen_app::local_stt::discover_local_whisper_model(config_dir, None).is_some();
    let vad_present = crate::settings_store::resolve_installed_vad_model(config_dir).is_some();
    approximate_stt_download_mb(whisper_present, vad_present)
}

fn decide_stt_model_download(
    models_installed: bool,
    is_auto: bool,
    download_confirmed_in_session: bool,
) -> SttDownloadDecision {
    if models_installed || download_confirmed_in_session {
        SttDownloadDecision::Proceed
    } else if is_auto {
        SttDownloadDecision::SkipSilentAutoDownload
    } else {
        SttDownloadDecision::PromptForDownload
    }
}

/// First-time opt-in confirmation (when models were missing and user confirmed the download)
/// enables `auto_transcribe_import`. When models are already installed, manual transcription
/// preserves the user's explicit `auto_transcribe_import` choice (#1733).
fn should_auto_enable_after_stt_confirmation(
    models_installed_before: bool,
    confirmed_download: bool,
) -> bool {
    !models_installed_before && confirmed_download
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AutoTranscribeToggleOutcome {
    auto_transcribe: bool,
    confirmed: bool,
    start_download: bool,
}

/// Bidirectional Settings toggle state machine (#1733): turning `auto_transcribe_import` ON
/// while models are missing prompts for confirmation; accepting persists `true` and starts the
/// model download immediately, while cancelling reverts to `false`.
fn apply_auto_transcribe_toggle(
    currently_on: bool,
    models_installed: bool,
    confirmed_in_session: bool,
    confirm_fn: impl FnOnce() -> bool,
) -> AutoTranscribeToggleOutcome {
    if currently_on {
        return AutoTranscribeToggleOutcome {
            auto_transcribe: false,
            confirmed: confirmed_in_session,
            start_download: false,
        };
    }
    if models_installed {
        return AutoTranscribeToggleOutcome {
            auto_transcribe: true,
            confirmed: confirmed_in_session,
            start_download: false,
        };
    }
    let confirmed = confirmed_in_session || confirm_fn();
    if !confirmed {
        return AutoTranscribeToggleOutcome {
            auto_transcribe: false,
            confirmed: false,
            start_download: false,
        };
    }
    AutoTranscribeToggleOutcome {
        auto_transcribe: true,
        confirmed: true,
        start_download: true,
    }
}

fn stt_models_not_downloaded_hint(locale: &str) -> &'static str {
    if locale.starts_with("fr") {
        "Modèles vocaux (~266 Mo) non téléchargés. Téléchargez-les dans Paramètres → Transcription."
    } else {
        "Speech models (~266 MB) not downloaded. Download them in Settings → Transcription."
    }
}

fn stt_model_download_confirm_text(locale: &str, approx_mb: u64) -> (&'static str, String) {
    if locale.starts_with("fr") {
        (
            "Télécharger les modèles vocaux — OpenScreen",
            format!(
                "La transcription doit télécharger des modèles de reconnaissance vocale et de détection de la voix (environ {approx_mb} Mo) depuis Hugging Face. Les télécharger maintenant ?"
            ),
        )
    } else {
        (
            "Download speech models — OpenScreen",
            format!(
                "Transcription needs to download speech recognition and voice detection models (about {approx_mb} MB) from Hugging Face. Download them now?"
            ),
        )
    }
}

fn confirm_stt_model_download(owner: HWND, locale: &str, approx_mb: u64) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_DEFBUTTON1, MB_ICONQUESTION, MB_YESNO,
    };
    let (title_str, body_str) = stt_model_download_confirm_text(locale, approx_mb);
    let title: Vec<u16> = title_str.encode_utf16().chain([0]).collect();
    let body: Vec<u16> = body_str.encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(
            owner,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON1,
        ) == IDYES
    }
}

fn spawn_stt_models_download(ctx: &mut EditorWindowCtx) {
    if ctx.stt_job.lock().is_ok_and(|s| s.running) {
        return;
    }
    ctx.stt_cancel.store(false, Ordering::Relaxed);
    let cancel = Arc::clone(&ctx.stt_cancel);
    let stt_arc = Arc::clone(&ctx.stt_job);
    let config_dir = ctx.state.settings_dir.clone();
    let fr = ctx.state.locale.starts_with("fr");
    let init_label = if fr {
        "Téléchargement des modèles vocaux…"
    } else {
        "Downloading speech models…"
    };
    if let Ok(mut s) = stt_arc.lock() {
        s.running = true;
        s.finished = false;
        s.phase = SttPhase::Downloading;
        s.progress_pct = 0.0;
        s.progress_label = init_label.into();
        s.pending_error = None;
    }
    ctx.state.stt_phase = SttPhase::Downloading;
    ctx.state.stt_progress_pct = 0.0;
    ctx.state.stt_progress_label = init_label.into();
    std::thread::spawn(move || {
        let stt_cb = Arc::clone(&stt_arc);
        let res = crate::settings_store::ensure_stt_models_with_progress(
            &config_dir,
            &cancel,
            move |label, done, total| {
                let pct = if total > 0 {
                    ((done as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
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
                    let msg = if fr {
                        "Modèles vocaux téléchargés".to_string()
                    } else {
                        "Downloaded speech models".to_string()
                    };
                    s.pending_settings_status = Some(msg.clone());
                    s.pending_status = Some(msg);
                }
                Err(_) if cancel.load(Ordering::Relaxed) => {
                    s.phase = SttPhase::Idle;
                    s.pending_settings_status = Some("Model download cancelled".into());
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

fn enqueue_auto_transcribe_asset(ctx: &mut EditorWindowCtx, asset_id: String) {
    if !ctx.state.auto_transcribe_import {
        return;
    }
    let models_installed = missing_stt_models_download_mb(&ctx.state.settings_dir).is_none();
    if matches!(
        decide_stt_model_download(models_installed, true, ctx.stt_download_confirmed),
        SttDownloadDecision::SkipSilentAutoDownload
    ) {
        ctx.state.stt_status = stt_models_not_downloaded_hint(&ctx.state.locale).to_string();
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

/// Listen to the recordings of the project for their silences.
fn find_silences(ctx: &EditorWindowCtx) {
    let (doc, job) = (ctx.state.doc.clone(), Arc::clone(&ctx.stt_job));
    std::thread::spawn(move || {
        let found = openscreen_app::local_stt::voices(&openscreen_app::settings_store::default_app_config_dir(), &doc);
        if let Ok(mut job) = job.lock() {
            job.pending_voice = Some((doc.project.id, found));
        }
    });
}

fn enqueue_auto_transcribe_for_doc(ctx: &mut EditorWindowCtx) {
    if !ctx.state.auto_transcribe_import {
        return;
    }
    let models_installed = missing_stt_models_download_mb(&ctx.state.settings_dir).is_none();
    if matches!(
        decide_stt_model_download(models_installed, true, ctx.stt_download_confirmed),
        SttDownloadDecision::SkipSilentAutoDownload
    ) {
        ctx.state.stt_status = stt_models_not_downloaded_hint(&ctx.state.locale).to_string();
        return;
    }
    let mut candidate_ids: Vec<String> = Vec::new();
    for clip in &ctx.state.doc.timeline.clips {
        if !candidate_ids.iter().any(|id| id == &clip.asset_id) {
            candidate_ids.push(clip.asset_id.clone());
        }
    }
    for tr in &ctx.state.doc.audio_tracks {
        if openscreen_core::audio_live::is_legacy_voiceover(tr)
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

    let project = ctx.state.doc.project.id.clone();
    let target_clip = if target_asset_id.is_none() && !is_auto && ctx.state.mode == EditorWorkspaceMode::Edit {
        ctx.state.active_clip_for_edit()
    } else {
        None
    };
    let clip_id = target_clip.map(|c| c.id.clone());
    let requested = target_asset_id.or_else(|| target_clip.map(|c| c.asset_id.as_str()));
    let resolved_asset = ctx.state.doc.assets.iter().find(|a| {
        requested.is_none_or(|id| id == a.id)
            && target_clip.is_none_or(|c| c.inserted_speech.is_none())
            && is_transcribable_media_asset(a)
    }).cloned();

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
    let config_dir = ctx.state.settings_dir.clone();
    let missing_mb = missing_stt_models_download_mb(&config_dir);
    match decide_stt_model_download(missing_mb.is_none(), is_auto, ctx.stt_download_confirmed) {
        SttDownloadDecision::Proceed => {}
        SttDownloadDecision::SkipSilentAutoDownload => {
            ctx.state.stt_status = stt_models_not_downloaded_hint(&ctx.state.locale).to_string();
            return;
        }
        SttDownloadDecision::PromptForDownload => {
            let approx_mb = missing_mb.unwrap_or(DEFAULT_STT_DOWNLOAD_APPROX_MB);
            if !confirm_stt_model_download(ctx.editor_hwnd, &ctx.state.locale, approx_mb) {
                return;
            }
            ctx.stt_download_confirmed = true;
            if should_auto_enable_after_stt_confirmation(missing_mb.is_none(), true)
                && !ctx.state.auto_transcribe_import
            {
                ctx.state.auto_transcribe_import = true;
                let _ = save_persisted_settings(
                    &ctx.state.settings_dir,
                    &ctx.state.to_persisted_settings(),
                );
                ctx.layout_dirty = true;
            }
        }
    }
    let french = ctx.state.locale.starts_with("fr");
    let doc_for_aec = ctx.state.doc.clone();
    let stt_lang = ctx.state.stt_language.clone();
    let vocab = ctx.state.stt_vocabulary.trim().to_string();
    let preferred_model = openscreen_core::stt::WHISPER_DOWNLOAD_CATALOG
        .get(ctx.state.whisper_model_idx % openscreen_core::stt::WHISPER_DOWNLOAD_CATALOG.len())
        .map(|entry| entry.filename_prefix.to_string());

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
                    // Auto-transcription fails quietly without popup toast spam (`STT-6`),
                    // while surfacing the error line cleanly inside the Transcript panel (`T2`).
                    s.phase = SttPhase::Error;
                    s.pending_error = Some(msg.clone());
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

        if video_without_audio(&target_asset, crate::capture::probe_media_metadata) {
            report_err(if french {
                "Cette vidéo ne contient aucune piste audio.".into()
            } else {
                "This video has no audio track.".into()
            });
            return;
        }
        if openscreen_app::take_sounds::echo_cancellation_enabled(&doc_for_aec) {
            let cancel_aec = Arc::clone(&cancel);
            let _ = openscreen_app::aec_cache::ensure_aec_ready_for_doc(&doc_for_aec, move || {
                cancel_aec.load(Ordering::Relaxed)
            });
        }
        let source_media = match openscreen_app::take_sounds::speech_source(&source_media) {
            Ok(path) => path,
            Err(_) => {
                report_err(if french {
                    "Le micro était coupé pendant cet enregistrement.".into()
                } else {
                    "The microphone was off during this recording.".into()
                });
                return;
            }
        };
        let asset_id = target_asset.id;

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
            s.progress_label = if french { "Transcription…" } else { "Transcribing…" }.into();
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
                    format!("{} {}/{n_chunks}…", if french { "Transcription" } else { "Transcribing" }, ci + 1)
                } else {
                    if french { "Transcription…" } else { "Transcribing…" }.into()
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
                        fragment_of: None,
                        keep_voice: false,
                        camera_requested: None,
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
            s.pending_transcript = Some((project, clip_id, AxcutTranscript {
                asset_id,
                language: detected_lang.unwrap_or(stt_lang),
                source_dsl_path: None,
                source_json_path: None,
                words: all_words,
                segments: all_segments,
            }));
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
        "timeline.transportClock" => Some(UiControlHit::TransportClockToggle),
        "rec.sourcePill" => Some(UiControlHit::PanelControl(
            InspectorControlAction::OpenRecordSourcePicker,
        )),
        "rec.cancel" => Some(UiControlHit::RecCancel),
        "rec.startRecording" => Some(UiControlHit::RecNewRecording),
        "rec.addToProject" => Some(UiControlHit::RecAddToCurrentProject),
        "media.search" => Some(UiControlHit::FocusInput(InputFocusTarget::MediaSearch)),
        "media.sttVocabulary" => Some(UiControlHit::FocusInput(InputFocusTarget::SttVocabulary)),
        "media.import" | "stage.import" => Some(UiControlHit::MediaImport),
        "stage.record" => Some(UiControlHit::SetMode(EditorWorkspaceMode::Rec)),
        "stage.open" => Some(UiControlHit::AppMenuItem(AppMenuAction::OpenProject)),
        "media.sttLang" => Some(UiControlHit::MediaTranscriptLangDropdown),
        "media.regenTranscript" => Some(UiControlHit::MediaRegenerateTranscript),
        "chat.harness" => Some(UiControlHit::ChatHarnessPill),
        "chat.settings" => Some(UiControlHit::OpenDialog(ActiveDialog::Settings)),
        "chat.history" => Some(UiControlHit::PanelControl(InspectorControlAction::OpenChatHistory)),
        "chat.new" => Some(UiControlHit::PanelControl(InspectorControlAction::ChatNewConversation)),
        "chat.model" => Some(UiControlHit::ChatModelPill),
        "chat.mode" => Some(UiControlHit::ChatModePill),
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
                    .iter()
                    .chain(layout.dialog_controls.iter())
                    .chain(layout.presets_controls.iter())
                    .chain(layout.clip_picker_controls.iter())
                    .chain(layout.chat_controls.iter())
                    .find(|ctrl| ctrl.id == rest)
                    .map(|ctrl| UiControlHit::PanelControl(ctrl.action.clone()))
            } else if let Some(rest) = automation_id.strip_prefix("timeline.levelStretch.") {
                let idx = rest.parse::<usize>().ok()?;
                Some(UiControlHit::LevelStretchButton(idx))
            } else if let Some(rest) = automation_id.strip_prefix("timeline.pill.") {
                let layout = current_layout(ctx, hwnd);
                layout
                    .pills
                    .iter()
                    .find(|pill| pill.id == rest)
                    .map(|pill| UiControlHit::TimelinePill {
                        id: pill.id.clone(),
                        kind: pill.kind,
                    })
            } else {
                None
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
    if ctx.capture.is_some()
        || ctx.rec_countdown_pending.is_some()
        || ctx.rec_marquee_pending.is_some()
        || ctx.hud.saving
    {
        return;
    }
    // Never leave a stale Source Picker / modal dialog open across recording start (`DEF-7a`).
    ctx.state.dialog = ActiveDialog::None;
    ctx.state.open_dropdown = None;
    ctx.state.app_menu_open = false;
    ctx.state.presets_menu_open = false;
    ctx.uia_deferred = true;
    if let Err(msg) = preflight_recording_dir(&ctx.state.effective_recordings_dir()) {
        // Record has no Edit preview banner, and the HUD is still hidden at this point.
        if launched_from_editor {
            use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK};
            let body: Vec<u16> = msg.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                let _ = MessageBoxW(
                    editor_hwnd,
                    PCWSTR(body.as_ptr()),
                    windows::core::w!("OpenScreen"),
                    MB_OK | MB_ICONWARNING,
                );
            }
        } else {
            ctx.hud.status_notice = Some(msg);
            ctx.hud_needs_paint = true;
        }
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
    start_wgc_recording_inner(editor_hwnd, ctx, target_mode, launched_from_editor, true);
}

fn start_wgc_recording_inner(
    editor_hwnd: HWND,
    ctx: &mut EditorWindowCtx,
    target_mode: RecTargetMode,
    launched_from_editor: bool,
    interactive: bool,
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
    if camera_unavailable(&ctx.state) {
        let msg = missing_camera_notice(&ctx.state.locale).to_string();
        ctx.state.status_banner = Some(msg.clone());
        ctx.hud.status_notice = Some(msg);
        ctx.hud_needs_paint = true;
        ctx.needs_render = true;
        return;
    }
    // Single-owner handoff: cleanly release the preview camera and WASAPI mic meter
    // BEFORE spawning `wgc-capture.exe` so there is zero device-busy contention!
    // Hold `capture_starting` until `WgcCaptureProcess::spawn` finishes so intermediate
    // `WM_SIZE` / `show_or_restore_hud` calls cannot re-acquire the preview camera.
    ctx.capture_starting = true;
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
    let want_aec_ref = want_mic && !want_sys_audio && ctx.state.rec_echo_cancellation;
    let pre_enabled_aec = want_mic && ctx.state.rec_echo_cancellation;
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
        capture_aec_reference: want_aec_ref,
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

    // Spawn sibling `cursor-sampler.exe` before WGC when Editable Cursor OR Keystroke Overlay is enabled.
    let capture_keys = ctx.state.rec_keystrokes_enabled;
    let cursor_sampler = if editable_cursor || capture_keys {
        let live_q = Arc::clone(&ctx.live_keystroke_queue);
        let notify_hwnd_raw = editor_hwnd.0 as isize;
        let on_live_key: Option<Arc<dyn Fn(String) + Send + Sync>> = if capture_keys {
            Some(Arc::new(move |label: String| {
                if let Ok(mut q) = live_q.lock() {
                    q.push_back(label);
                }
                unsafe {
                    let _ = PostMessageW(
                        HWND(notify_hwnd_raw as *mut c_void),
                        WM_APP_LIVE_KEYSTROKE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }))
        } else {
            None
        };
        resolve_cursor_sampler_exe().and_then(|cs_exe| {
            match CursorSamplerSession::spawn_with_options(
                &cs_exe,
                (dx, dy, dw.max(1) as u32, dh.max(1) as u32),
                window_handle.as_deref(),
                editable_cursor,
                capture_keys,
                on_live_key,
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

    ctx.marker_session.reset_for_new_take();
    ctx.hud.marker_count = 0;

    // Close any open HUD popover & hide Editor before starting capture so the recording is clean.
    ctx.hud.open_popover = HudPopoverKind::None;
    ctx.hud.status_notice = None;
    sync_hud_popover(ctx);
    unsafe {
        let _ = ShowWindow(editor_hwnd, SW_HIDE);
    }
    show_or_restore_hud(ctx, false, false);

    match WgcCaptureProcess::spawn(&exe, cfg, &rec_dir) {
        Ok(proc) => {
            ctx.capture = Some(ActiveWgcCapture {
                process: proc,
                cursor_sampler,
                target_mode,
                launched_from_editor,
                screen_path: out_path,
                aec_reference_only: want_aec_ref,
                echo_cancellation_pre_enabled: pre_enabled_aec,
            });
            ctx.capture_starting = false;
            ctx.hud.recording = true;
            ctx.hud.saving = false;
            ctx.hud.paused = false;
            ctx.hud.elapsed_sec = 0.0;
            ctx.hud.visible = true;
            ctx.hud.recompute_layout();
            clamp_hud_window_to_monitor(ctx.hud_hwnd, &mut ctx.hud);
            sync_hud_popover(ctx);
            sync_floating_camera_preview(ctx);
            let tip = format!("Recording: {}", ctx.hud.source_label);
            update_tray_icon(editor_hwnd, ctx.tray_icon_rec, &tip);
            ctx.mcp_capture_shared.mark_started(unix_millis_now() as f64);
            ctx.hud_needs_paint = true;
        }
        Err(err) => {
            ctx.capture_starting = false;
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
            if crate::capture::is_windows_microphone_blocked_error(&err) {
                let msg = crate::capture::windows_microphone_blocked_message(&ctx.state.locale)
                    .to_string();
                eprintln!("[win_shell] microphone blocked by Windows privacy settings: {err:#}");
                ctx.state.status_banner = Some(msg.clone());
                ctx.hud.status_notice = Some(msg);
                ctx.hud.recording = false;
                ctx.hud.saving = false;
                ctx.hud.recompute_layout();
                sync_floating_camera_preview(ctx);
                sync_live_camera_stream(ctx);
                ctx.hud_needs_paint = true;
                if launched_from_editor {
                    ctx.hud.visible = false;
                    unsafe {
                        let _ = ShowWindow(ctx.hud_hwnd, SW_HIDE);
                        let _ = ShowWindow(
                            editor_hwnd,
                            show_cmd_for_window(IsIconic(editor_hwnd).as_bool()),
                        );
                        let _ = SetForegroundWindow(editor_hwnd);
                    }
                    ctx.needs_render = true;
                }
                if interactive {
                    let owner = if launched_from_editor {
                        editor_hwnd
                    } else {
                        ctx.hud_hwnd
                    };
                    if confirm_open_microphone_privacy_settings(owner, &ctx.state.locale)
                        && !open_url_in_browser(
                            owner,
                            crate::capture::WINDOWS_MIC_PRIVACY_SETTINGS_URL,
                        )
                    {
                        let fallback = crate::capture::windows_microphone_settings_failed_message(
                            &ctx.state.locale,
                        )
                        .to_string();
                        ctx.state.status_banner = Some(fallback.clone());
                        ctx.hud.status_notice = Some(fallback);
                        ctx.hud_needs_paint = true;
                        ctx.needs_render = true;
                    }
                }
            } else {
                let msg = format!("Capture launch failed: {err:#}");
                eprintln!("[win_shell] {msg}");
                ctx.state.status_banner = Some(msg.clone());
                ctx.hud.status_notice = Some(msg);
                ctx.hud.recording = false;
                ctx.hud.saving = false;
                ctx.hud.recompute_layout();
                sync_floating_camera_preview(ctx);
                sync_live_camera_stream(ctx);
                ctx.hud_needs_paint = true;
                if launched_from_editor {
                    ctx.hud.visible = false;
                    unsafe {
                        let _ = ShowWindow(ctx.hud_hwnd, SW_HIDE);
                        let _ = ShowWindow(
                            editor_hwnd,
                            show_cmd_for_window(IsIconic(editor_hwnd).as_bool()),
                        );
                        let _ = SetForegroundWindow(editor_hwnd);
                    }
                    ctx.needs_render = true;
                }
            }
        }
    }
}

/// Non-blocking async recording stop: immediately switches HUD to `"Saving"` and finalizes
/// `wgc-capture.exe` + `cursor-sampler.exe` on a worker thread so the Win32 UI pump stays 100% live!
fn finish_wgc_recording(editor_hwnd: HWND, ctx: &mut EditorWindowCtx, restart: bool) {
    let Some(cap) = ctx.capture.take() else {
        return;
    };
    let elapsed = cap.process.active_elapsed_sec().max(0.5);
    let timing = cap.process.capture_timing();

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
    let pending_markers = ctx.marker_session.entries().to_vec();
    ctx.marker_session.reset_for_new_take();
    ctx.hud.marker_count = 0;
    std::thread::Builder::new()
        .name("openscreen-capture-stop".to_string())
        .spawn(move || {
            let stop_res = cap.process.stop(None).map_err(|e| format!("{e:#}"));
            if !pending_markers.is_empty() {
                if let Err(err) = openscreen_core::markers::write_markers_sidecar(
                    &cap.screen_path,
                    &pending_markers,
                ) {
                    eprintln!("[win_shell] markers sidecar write failed: {err:#}");
                }
            }
            let cursor_path = if let Some(cs) = cap.cursor_sampler {
                match cs.stop_and_write(&cap.screen_path, &timing) {
                    Ok(p) => p,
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
                    restart,
                    aec_reference_only: cap.aec_reference_only,
                    echo_cancellation_pre_enabled: cap.echo_cancellation_pre_enabled,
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

    let quit_requested = ctx.quit_guard.quit_after_save;
    match completed.stop_res {
        Ok(mut res) => {
            let mut project_save_err: Option<String> = None;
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
            let mcp_pending_title = ctx.mcp_capture_shared.take_pending_title();
            let mcp_started_at = ctx.mcp_capture_shared.started_at_ms();
            let mut auto_zooms_added = 0usize;
            if completed.target_mode == RecTargetMode::NewProject {
                let stem = res
                    .screen_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Recording")
                    .to_string();
                let proj_title = mcp_pending_title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(stem.as_str());
                let mut new_doc = create_empty_document(
                    next_unique_id("proj"),
                    proj_title,
                    utc_iso_now(),
                );
                let (_asset_id, clip_id) =
                    append_capture_to_document(&mut new_doc, &res, Some(completed.elapsed));
                if completed.aec_reference_only {
                    if let Some(clip) = new_doc.timeline.clips.iter_mut().find(|c| c.id == clip_id) {
                        let mut sound = clip.sound.clone().unwrap_or_default();
                        sound.apart = true;
                        sound.others.muted = true;
                        clip.sound = sound.stored();
                    }
                }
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
                        auto_zooms_added = auto_zooms.len();
                        append_non_overlapping_zooms(&mut new_doc.zoom_ranges, auto_zooms);
                    }
                }
                // Configure default v2.5.0 appearance (`aspectRatio: "auto"`) & enable webcam/keystrokes if captured.
                let has_keys_sidecar =
                    openscreen_core::keystrokes::keystrokes_sidecar_path(&res.screen_path)
                        .is_file();
                let mut legacy = serde_json::json!({
                    "wallpaper": openscreen_core::scene::DEFAULT_WALLPAPER,
                    "padding": 50,
                    "borderRadius": 12,
                    "shadowIntensity": 0.6,
                    "aspectRatio": "auto",
                    "cursorShow": true,
                    "cursorTheme": "default",
                    "recordingMuted": false,
                    "echoCancellation": completed.echo_cancellation_pre_enabled,
                    "showWebcam": res.webcam_path.is_some(),
                    "showKeystrokes": has_keys_sidecar,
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
                disconnect_acp_session(ctx, false);
                ctx.state.doc = new_doc;
                ctx.state.load_project_chat();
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
                match serde_json::to_vec_pretty(&ctx.state.doc) {
                    Ok(json_bytes) => {
                        if let Err(err) =
                            openscreen_core::store::write_file_atomic(&proj_path, &json_bytes)
                        {
                            eprintln!("[win_shell] failed saving {}: {err:#}", proj_path.display());
                            project_save_err = Some(format!("{err:#}"));
                        }
                    }
                    Err(err) => {
                        eprintln!("[win_shell] failed serializing {}: {err:#}", proj_path.display());
                        project_save_err = Some(format!("{err:#}"));
                    }
                }
                record_recent_project(&mut ctx.state, &proj_path);
                ctx.state.selected_id = Some(clip_id);
                ctx.state.timeline_sec = 0.0;
                ctx.state.playing = false;
                ctx.state.dirty = false;
            } else {
                let prev = ctx.state.doc.clone();
                let (_asset_id, clip_id) =
                    append_capture_to_document(&mut ctx.state.doc, &res, Some(completed.elapsed));
                if completed.aec_reference_only {
                    if let Some(clip) = ctx.state.doc.timeline.clips.iter_mut().find(|c| c.id == clip_id) {
                        let mut sound = clip.sound.clone().unwrap_or_default();
                        sound.apart = true;
                        sound.others.muted = true;
                        clip.sound = sound.stored();
                    }
                }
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
                        append_non_overlapping_zooms(&mut ctx.state.doc.zoom_ranges, auto_zooms);
                    }
                }
                ctx.state.history.push_snapshot("Add recorded clip", prev);
                ctx.state.selected_id = Some(clip_id);
                ctx.state.dirty = true;
                if quit_requested {
                    let target_path = ctx.state.project_path.clone().unwrap_or_else(|| {
                        let stem = res
                            .screen_path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Recording");
                        rec_dir.join(format!("{stem}.openscreen"))
                    });
                    match serde_json::to_vec_pretty(&ctx.state.doc) {
                        Ok(json_bytes) => {
                            if let Err(err) = openscreen_core::store::write_file_atomic(
                                &target_path,
                                &json_bytes,
                            ) {
                                eprintln!(
                                    "[win_shell] failed saving {}: {err:#}",
                                    target_path.display()
                                );
                                project_save_err = Some(format!("{err:#}"));
                            } else {
                                record_recent_project(&mut ctx.state, &target_path);
                                ctx.state.project_path = Some(target_path);
                                ctx.state.dirty = false;
                            }
                        }
                        Err(err) => {
                            project_save_err = Some(format!("{err:#}"));
                        }
                    }
                }
            }
            ctx.mcp_capture_shared.finish(Ok(serde_json::json!({
                "projectId": ctx.state.doc.project.id,
                "videoPath": res.screen_path.to_string_lossy(),
                "durationSec": completed.elapsed,
                "recordingStartedAt": mcp_started_at,
                "autoZooms": auto_zooms_added,
                "hasWebcam": res.webcam_path.is_some(),
                "hasCursorTrack": res.cursor_path.is_some(),
            })));
            if quit_requested {
                let save_ok = project_save_err.is_none();
                let owner = quit_dialog_owner(ctx);
                let locale = ctx.state.locale.clone();
                let should_quit = ctx.quit_guard.on_save_completed(save_ok, || {
                    confirm_quit_after_save_failure(
                        owner,
                        &locale,
                        project_save_err
                            .as_deref()
                            .unwrap_or("Failed to save project file"),
                    )
                });
                if should_quit {
                    persist_editor_window_bounds(editor_hwnd, &ctx.state.settings_dir);
                    save_notes_window_text(ctx);
                    unsafe {
                        PostQuitMessage(0);
                    }
                    return;
                }
            }
            ctx.state.mode = EditorWorkspaceMode::Edit;
            ctx.state.scene_dirty = true;
            ctx.state.status_banner = Some(res.studio_status(&ctx.state.locale));
            ctx.state.refresh_recordings_entries();
            ctx.gpu.reset_compositor_session();
            let reset_clk = matches!(completed.target_mode, RecTargetMode::NewProject);
            spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, reset_clk);
            sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);

            ctx.hud.visible = false;
            unsafe {
                let _ = ShowWindow(ctx.hud_hwnd, SW_HIDE);
                let _ = ShowWindow(ctx.cam_preview_hwnd, SW_HIDE);
                let _ = ShowWindow(
                    editor_hwnd,
                    show_cmd_for_window(IsIconic(editor_hwnd).as_bool()),
                );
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
            ctx.hud.status_notice = Some(msg.clone());
            ctx.mcp_capture_shared.finish(Err(msg));
            sync_floating_camera_preview(ctx);
            ctx.hud_needs_paint = true;
            let owner = quit_dialog_owner(ctx);
            let locale = ctx.state.locale.clone();
            if ctx.quit_guard.on_save_completed(false, || {
                confirm_quit_after_save_failure(owner, &locale, &err)
            }) {
                persist_editor_window_bounds(editor_hwnd, &ctx.state.settings_dir);
                save_notes_window_text(ctx);
                unsafe {
                    PostQuitMessage(0);
                }
                return;
            }
            if completed.launched_from_editor {
                ctx.hud.visible = false;
                unsafe {
                    let _ = ShowWindow(ctx.hud_hwnd, SW_HIDE);
                    let _ = ShowWindow(
                        editor_hwnd,
                        show_cmd_for_window(IsIconic(editor_hwnd).as_bool()),
                    );
                    let _ = SetForegroundWindow(editor_hwnd);
                }
                ctx.needs_render = true;
            }
        }
    }
}

fn cancel_wgc_recording(hud_hwnd: HWND, ctx: &mut EditorWindowCtx) {
    if ctx.rec_countdown_pending.is_some() || ctx.rec_marquee_pending.is_some() {
        cancel_countdown(ctx);
        return;
    }
    let Some(cap) = ctx.capture.take() else {
        return;
    };
    ctx.marker_session.reset_for_new_take();
    ctx.hud.marker_count = 0;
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
    ctx.mcp_capture_shared
        .finish(Err("Recording was cancelled.".to_string()));
    ctx.hud_needs_paint = true;
    // Return to Editor ONLY if recording was launched from Editor's Add-to-project flow;
    // otherwise stay cleanly on the Idle HUD bar (matching v2.5.0).
    if cap.launched_from_editor && cap.target_mode == RecTargetMode::AddToCurrentProject {
        ctx.hud.visible = false;
        unsafe {
            let _ = ShowWindow(hud_hwnd, SW_HIDE);
            let _ = ShowWindow(ctx.cam_preview_hwnd, SW_HIDE);
            let _ = ShowWindow(
                ctx.editor_hwnd,
                show_cmd_for_window(IsIconic(ctx.editor_hwnd).as_bool()),
            );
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
    finish_wgc_recording(ctx.editor_hwnd, ctx, true);
}

/// The stopped take has released the camera, so the one replacing it can start.
fn start_replacement_take(ctx: &mut EditorWindowCtx, replaced: CompletedCaptureStop) {
    ctx.cam_shm = None;
    ctx.last_cam_frame_seq = 0;
    ctx.hud.recording = false;
    ctx.hud.saving = false;
    ctx.hud.paused = false;
    ctx.hud.elapsed_sec = 0.0;
    ctx.hud.status_notice = None;
    let (target_mode, launched_from_editor) = (replaced.target_mode, replaced.launched_from_editor);
    ctx.replaced_take = Some(replaced);
    start_wgc_recording(ctx.editor_hwnd, ctx, target_mode, launched_from_editor);
    settle_replaced_take(ctx);
}

/// Deletes the replaced take once the new one records, or opens it when there is no new one.
fn settle_replaced_take(ctx: &mut EditorWindowCtx) {
    if ctx.rec_countdown_pending.is_some() || ctx.rec_marquee_pending.is_some() {
        return;
    }
    let Some(replaced) = ctx.replaced_take.take() else {
        return;
    };
    if ctx.capture.is_some() {
        if let Ok(res) = &replaced.stop_res {
            crate::capture::delete_take(&res.screen_path, res.webcam_path.as_deref());
        }
        return;
    }
    let failure = ctx.hud.status_notice.take();
    complete_wgc_recording_stop(ctx.editor_hwnd, ctx, replaced);
    if failure.is_some() {
        ctx.state.status_banner = failure;
    }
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
        "hud.marker" => Some(HudHitAction::AddMarker),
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
            let scale = (window_dpi(hwnd) / 96.0).max(1.0);
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                let sx = pt.x as f32 / scale;
                let sy = pt.y as f32 / scale;
                ctx.hud_drag = Some((sx - ctx.hud.bar_rect.x, sy - ctx.hud.bar_rect.y));
                ctx.hud.is_dragging = true;
                ctx.hud.tooltip_visible = false;
                ctx.hud_hover_since = None;
                if ctx.hud.open_popover != HudPopoverKind::None {
                    ctx.hud.open_popover = HudPopoverKind::None;
                    sync_hud_popover(ctx);
                }
                let _ = SetCapture(hwnd);
                apply_native_cursor(NativeCursorKind::GrabMove);
                ctx.hud_needs_paint = true;
            }
        },
        HudHitAction::ToggleLayout => {
            let (scale, work) = hud_monitor_work_area(hwnd);
            ctx.hud.toggle_orientation_in_place(work, 8.0);
            sync_hud_window_pos(hwnd, &ctx.hud, scale);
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
            clamp_hud_window_to_monitor(hwnd, &mut ctx.hud);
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
                if ctx.hud.recording {
                    ctx.hud.settings_tab = crate::ui_model::HudSettingsTab::General;
                } else {
                    spawn_async_device_refresh(ctx);
                }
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
            sync_hud_popover(ctx);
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
            ctx.hud.hover_action = None;
            ctx.hud.hover_rect = None;
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
            sync_floating_camera_preview(ctx);
            sync_live_camera_stream(ctx);
        },
        HudHitAction::ToggleRecord => {
            if ctx.rec_countdown_pending.is_some() || ctx.rec_marquee_pending.is_some() {
                cancel_countdown(ctx);
            } else if ctx.capture.is_some() {
                finish_wgc_recording(ctx.editor_hwnd, ctx, false);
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
        HudHitAction::AddMarker => {
            add_live_recording_marker(ctx, false);
        }
        HudHitAction::UpdateAvailable => {
            trigger_windows_update_install(quit_dialog_owner(ctx), ctx);
        }
        HudHitAction::OpenStudio => unsafe {
            ctx.hud.open_popover = HudPopoverKind::None;
            sync_hud_popover(ctx);
            ctx.hud.visible = false;
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = ShowWindow(ctx.cam_preview_hwnd, SW_HIDE);
            let _ = ShowWindow(
                ctx.editor_hwnd,
                show_cmd_for_window(IsIconic(ctx.editor_hwnd).as_bool()),
            );
            let _ = SetForegroundWindow(ctx.editor_hwnd);
            sync_floating_camera_preview(ctx);
            sync_live_camera_stream(ctx);
            ctx.layout_dirty = true;
            ctx.needs_render = true;
        },
        HudHitAction::CloseHud => unsafe {
            if ctx.capture.is_some()
                || ctx.hud.recording
                || ctx.hud.saving
                || !IsWindowVisible(ctx.editor_hwnd).as_bool()
            {
                request_app_quit(ctx);
            } else {
                ctx.hud.open_popover = HudPopoverKind::None;
                sync_hud_popover(ctx);
                ctx.hud.visible = false;
                let _ = ShowWindow(hwnd, SW_HIDE);
                sync_floating_camera_preview(ctx);
                sync_live_camera_stream(ctx);
            }
        },
        HudHitAction::PopoverItem(pop_act) => {
            if ctx.hud.is_popover_action_locked(&pop_act) {
                return;
            }
            match pop_act {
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
                    ctx.hud.source_is_window = src.source_type == "window";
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
            HudPopoverAction::ToggleAutoZoom => {
                ctx.state
                    .apply_panel_action(InspectorControlAction::RecToggleAutoZoom);
                ctx.hud.auto_zoom_enabled = ctx.state.rec_auto_zoom;
                persist_editor_settings(&ctx.state);
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
                ctx.needs_render = true;
            }
            HudPopoverAction::ToggleKeystrokes => {
                ctx.state
                    .apply_panel_action(InspectorControlAction::RecToggleKeystrokes);
                ctx.hud.keystrokes_enabled = ctx.state.rec_keystrokes_enabled;
                persist_editor_settings(&ctx.state);
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
                ctx.needs_render = true;
            }
            HudPopoverAction::ToggleEchoCancellation => {
                ctx.state
                    .apply_panel_action(InspectorControlAction::RecToggleEchoCancellation);
                ctx.hud.echo_cancellation_enabled = ctx.state.rec_echo_cancellation;
                persist_editor_settings(&ctx.state);
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
                ctx.needs_render = true;
            }
            HudPopoverAction::SwitchSettingsTab(tab) => {
                ctx.hud.settings_tab = tab;
                ctx.hud.popover_scroll_y = 0.0;
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
            }
            HudPopoverAction::CycleHudTheme => {
                ctx.hud.glass_theme = ctx.hud.glass_theme.next();
                if ctx.hud.glass_theme == crate::win_design::HudGlassTheme::Adaptive
                    && !ctx.hud.accessibility.prefers_opaque()
                    && !content_protection_disabled_by_env()
                {
                    let scale = (window_dpi(ctx.hud_hwnd) / 96.0).max(1.0);
                    ctx.hud.adaptive_dark_backdrop =
                        sample_hud_backdrop_is_dark(ctx.hud.bar_rect, scale);
                }
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
            }
            HudPopoverAction::ToggleBarLayout => {
                execute_hud_action(ctx.hud_hwnd, ctx, HudHitAction::ToggleLayout);
            }
            HudPopoverAction::OpenLanguageMenuFromSettings => {
                ctx.hud.popover_scroll_y = 0.0;
                ctx.hud.open_popover = HudPopoverKind::LanguageMenu;
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
            }
            HudPopoverAction::OpenGlobalHotkeys => unsafe {
                ctx.hud.open_popover = HudPopoverKind::None;
                sync_hud_popover(ctx);
                ctx.state.shortcuts_draft = Some(ctx.state.shortcuts.clone());
                ctx.state.shortcut_conflict_error = None;
                ctx.state.shortcut_pending_swap = None;
                ctx.state.capturing_shortcut = None;
                ctx.state.dialog = ActiveDialog::Shortcuts;
                ctx.state.dialog_scroll_y = 0.0;
                ctx.state.clip_picker_open = false;
                let _ = ShowWindow(ctx.hud_hwnd, SW_HIDE);
                let _ = ShowWindow(ctx.cam_preview_hwnd, SW_HIDE);
                let _ = ShowWindow(ctx.editor_hwnd, SW_SHOW);
                let _ = SetForegroundWindow(ctx.editor_hwnd);
                sync_floating_camera_preview(ctx);
                sync_live_camera_stream(ctx);
                ctx.layout_dirty = true;
                ctx.needs_render = true;
            },
            HudPopoverAction::HideHudFromSettings => {
                execute_hud_action(ctx.hud_hwnd, ctx, HudHitAction::HideHud);
            }
            HudPopoverAction::CheckForUpdates => {
                if !ctx.hud.managed_install_channel && ctx.capture.is_none() {
                    ctx.hud.open_popover = HudPopoverKind::None;
                    sync_hud_popover(ctx);
                    ctx.hud.checking_for_updates = true;
                    ctx.hud_needs_paint = true;
                    ctx.needs_render = true;
                    spawn_update_check(ctx, true);
                }
            }
            HudPopoverAction::SelectLocale(code) => {
                sync_hud_locale_and_persist(ctx, &code);
                ctx.hud.open_popover = HudPopoverKind::None;
                sync_hud_popover(ctx);
            }
        }
        }
    }
}

/// Sample 5 desktop pixels behind `bar_rect` to drive Adaptive Smart Glass polarity.
/// Because `hud_hwnd` uses `WDA_EXCLUDEFROMCAPTURE`, `GetDC(None)` reads what sits behind the pill.
fn sample_hud_backdrop_is_dark(bar_rect: crate::ui_model::RectF, scale: f32) -> bool {
    if content_protection_disabled_by_env() {
        return false;
    }
    let hdc = unsafe { GetDC(None) };
    if hdc.0.is_null() {
        return false;
    }
    let y = ((bar_rect.y + bar_rect.height * 0.5) * scale).round() as i32;
    let mut lum_sum = 0.0_f32;
    let mut count = 0_u32;
    for frac in [0.15_f32, 0.32, 0.50, 0.68, 0.85] {
        let x = ((bar_rect.x + bar_rect.width * frac) * scale).round() as i32;
        let cref = unsafe { GetPixel(hdc, x, y) };
        if cref.0 != u32::MAX {
            let r = (cref.0 & 0xff) as f32 / 255.0;
            let g = ((cref.0 >> 8) & 0xff) as f32 / 255.0;
            let b = ((cref.0 >> 16) & 0xff) as f32 / 255.0;
            lum_sum += 0.2126 * r + 0.7152 * g + 0.0722 * b;
            count += 1;
        }
    }
    unsafe {
        let _ = ReleaseDC(None, hdc);
    }
    if count == 0 {
        false
    } else {
        (lum_sum / count as f32) < 0.45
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
                if is_hud_on_screen(hwnd) {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(hwnd);
                } else if IsWindowVisible(ctx.editor_hwnd).as_bool() {
                    let _ = ShowWindow(
                        ctx.editor_hwnd,
                        show_cmd_for_window(IsIconic(ctx.editor_hwnd).as_bool()),
                    );
                    let _ = SetForegroundWindow(ctx.editor_hwnd);
                } else {
                    ctx.hud.recompute_layout();
                    show_or_restore_hud(ctx, true, true);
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
                let scale = (window_dpi(hwnd) / 96.0).max(1.0);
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
                let kind = if ctx.hud_drag.is_some() {
                    NativeCursorKind::GrabMove
                } else {
                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                        unsafe {
                            let _ = ScreenToClient(hwnd, &mut pt);
                        }
                        let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                        resolve_hud_cursor(&ctx.hud, pt.x as f32 / scale, pt.y as f32 / scale)
                    } else {
                        NativeCursorKind::Arrow
                    }
                };
                apply_native_cursor(kind);
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                if !ctx.hud_tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    ctx.hud_tracking_mouse = true;
                }
                if let Some((off_x, off_y)) = ctx.hud_drag {
                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                        let (scale, work) = hud_monitor_work_area(hwnd);
                        let sx = pt.x as f32 / scale;
                        let sy = pt.y as f32 / scale;
                        let mut target_x = sx - off_x;
                        let bar_center = target_x + ctx.hud.bar_rect.width * 0.5;
                        let work_center = work.x + work.width * 0.5;
                        if (bar_center - work_center).abs() < 22.0 {
                            target_x = work_center - ctx.hud.bar_rect.width * 0.5;
                        }
                        ctx.hud.move_bar_to_screen(target_x, sy - off_y, work, 4.0);
                        ctx.hud.is_dragging = true;
                        sync_hud_window_pos(hwnd, &ctx.hud, scale);
                        if ctx.cam_preview.visible && ctx.cam_preview.custom_pos.is_none() {
                            reposition_floating_camera_preview(ctx, false);
                        }
                        ctx.hud_needs_paint = true;
                    }
                    apply_native_cursor(NativeCursorKind::GrabMove);
                    return LRESULT(0);
                }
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
                    let warm = ctx
                        .hud_tip_warm_until
                        .is_some_and(|until| Instant::now() < until);
                    ctx.hud.hover_action = next_hov.clone();
                    ctx.hud.hover_rect = next_rect;
                    if next_hov.is_some() {
                        ctx.hud.tooltip_visible = warm || ctx.hud.tooltip_visible;
                        ctx.hud_hover_since = Some(Instant::now());
                    } else {
                        if ctx.hud.tooltip_visible {
                            ctx.hud_tip_warm_until =
                                Some(Instant::now() + std::time::Duration::from_millis(350));
                        }
                        ctx.hud.tooltip_visible = false;
                        ctx.hud_hover_since = None;
                    }
                    ctx.hud_needs_paint = true;
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                ctx.hud_tracking_mouse = false;
                if ctx.hud.tooltip_visible {
                    ctx.hud_tip_warm_until =
                        Some(Instant::now() + std::time::Duration::from_millis(350));
                }
                let dirty = ctx.hud.hover_action.take().is_some()
                    | ctx.hud.hover_rect.take().is_some()
                    | ctx.hud.pressed_action.take().is_some()
                    | std::mem::take(&mut ctx.hud.tooltip_visible);
                ctx.hud_hover_since = None;
                if dirty {
                    ctx.hud_needs_paint = true;
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let was_drag = ctx.hud_drag.take().is_some();
                let was_pressed = ctx.hud.pressed_action.take().is_some();
                if was_drag {
                    ctx.hud.is_dragging = false;
                    let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                    if !ctx.hud.accessibility.prefers_opaque()
                        && !content_protection_disabled_by_env()
                    {
                        ctx.hud.adaptive_dark_backdrop =
                            sample_hud_backdrop_is_dark(ctx.hud.bar_rect, scale);
                    }
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    let (lx, ly) = logical_coords(hwnd, lparam);
                    apply_native_cursor(resolve_hud_cursor(&ctx.hud, lx, ly));
                }
                if was_drag || was_pressed {
                    ctx.hud_needs_paint = true;
                }
                return LRESULT(0);
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                let was_drag = ctx.hud_drag.take().is_some();
                let was_pressed = ctx.hud.pressed_action.take().is_some();
                if was_drag {
                    ctx.hud.is_dragging = false;
                    if msg == WM_CANCELMODE {
                        unsafe {
                            let _ = ReleaseCapture();
                        }
                    }
                    let mut pt = POINT::default();
                    let kind = if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                        unsafe {
                            let _ = ScreenToClient(hwnd, &mut pt);
                        }
                        let scale = (window_dpi(hwnd) / 96.0).max(1.0);
                        resolve_hud_cursor(&ctx.hud, pt.x as f32 / scale, pt.y as f32 / scale)
                    } else {
                        NativeCursorKind::Arrow
                    };
                    apply_native_cursor(kind);
                }
                if was_drag || was_pressed {
                    ctx.hud_needs_paint = true;
                    return LRESULT(0);
                }
            }
            WM_MOUSEWHEEL if ctx.hud.open_popover != HudPopoverKind::None => {
                let delta = ((wparam.0 >> 16) as i16) as f32;
                ctx.hud.popover_scroll_y = (ctx.hud.popover_scroll_y - delta * 0.35).max(0.0);
                sync_hud_popover(ctx);
                ctx.hud_needs_paint = true;
                return LRESULT(0);
            }
            WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
                if ctx.rec_countdown_pending.is_some() || ctx.rec_marquee_pending.is_some() {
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
            WM_KILLFOCUS => {
                let mut dirty = ctx.hud.pressed_action.take().is_some();
                if ctx.hud.open_popover != HudPopoverKind::None {
                    ctx.hud.open_popover = HudPopoverKind::None;
                    sync_hud_popover(ctx);
                    dirty = true;
                }
                if dirty {
                    ctx.hud_needs_paint = true;
                }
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
                let (sx, sy) = (ctx.hud.bounds.x + lx, ctx.hud.bounds.y + ly);
                if let Some((act, rect)) = ctx.hud.hit_screen(sx, sy) {
                    ctx.hud.hover_action = Some(act.clone());
                    ctx.hud.hover_rect = Some(rect);
                    ctx.hud.pressed_action = Some(act.clone());
                    ctx.hud_needs_paint = true;
                    execute_hud_action(hwnd, ctx, act.clone());
                    let post_hit = ctx.hud.hit_screen(sx, sy);
                    if post_hit.as_ref().map(|(a, _)| a) != Some(&act) {
                        ctx.hud.pressed_action = None;
                        ctx.hud.hover_action = post_hit.as_ref().map(|(a, _)| a.clone());
                        ctx.hud.hover_rect = post_hit.map(|(_, r)| r);
                    }
                    return LRESULT(0);
                } else if ctx.hud.open_popover != HudPopoverKind::None {
                    ctx.hud.open_popover = HudPopoverKind::None;
                    sync_hud_popover(ctx);
                    ctx.hud_needs_paint = true;
                    return LRESULT(0);
                }
            }
            WM_CLOSE => {
                execute_hud_action(hwnd, ctx, HudHitAction::CloseHud);
                return LRESULT(0);
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                refresh_windows_accessibility(ctx, msg == WM_THEMECHANGED);
            }
            WM_SIZE => {
                match wparam.0 as u32 {
                    SIZE_MINIMIZED => {
                        ctx.hud.open_popover = HudPopoverKind::None;
                        sync_hud_popover(ctx);
                        ctx.hud.visible = false;
                        ctx.hud.hover_action = None;
                        ctx.hud.hover_rect = None;
                        ctx.hud.pressed_action = None;
                        ctx.hud_needs_paint = false;
                        sync_floating_camera_preview(ctx);
                        sync_live_camera_stream(ctx);
                    }
                    SIZE_RESTORED if is_hud_on_screen(hwnd) => {
                        ctx.hud.visible = true;
                        ctx.hud_needs_paint = true;
                        sync_floating_camera_preview(ctx);
                        sync_live_camera_stream(ctx);
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_MOVE => {
                if unsafe { IsIconic(hwnd) }.as_bool() {
                    return LRESULT(0);
                }
                let hud_scale = window_dpi(hwnd) / 96.0;
                let mut rc = RECT::default();
                if ctx.hud_drag.is_none() && unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
                    let dx = (rc.left as f32 / hud_scale) - ctx.hud.bounds.x;
                    let dy = (rc.top as f32 / hud_scale) - ctx.hud.bounds.y;
                    if dx.abs() >= 1.0 || dy.abs() >= 1.0 {
                        ctx.hud.translate_by(dx, dy);
                    }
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
                if IsWindowVisible(ctx.editor_hwnd).as_bool() {
                    let _ = ShowWindow(
                        ctx.editor_hwnd,
                        show_cmd_for_window(IsIconic(ctx.editor_hwnd).as_bool()),
                    );
                    let _ = SetForegroundWindow(ctx.editor_hwnd);
                } else {
                    ctx.hud.recompute_layout();
                    show_or_restore_hud(ctx, true, true);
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

/// Cut a clip or an added sound in two; the second half ends up selected.
fn split_at_playhead(ctx: &mut EditorWindowCtx, id: String) {
    let at_timeline_sec = ctx.state.timeline_sec;
    match ctx.state.apply_command(DocumentCommand::SplitClip { clip_id: id, at_timeline_sec }) {
        Ok(outcome) => {
            if outcome.created_id.is_some() {
                ctx.state.selected_id = outcome.created_id;
                ctx.state.inspector_open = true;
            }
            ctx.gpu.reset_compositor_session();
            sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
            spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
            ctx.uia_deferred = true;
        }
        Err(err) => eprintln!("[win_shell] SplitClip failed: {err:#}"),
    }
}

fn sync_audio_settings_to_mixer(
    state: &EditorPilotState,
    audio: &Arc<Mutex<SharedAudioMixerState>>,
) {
    let target_lufs = state.loudness_preset.target_lufs();
    let mix_to_mono = state.mix_to_mono;
    let (should_warm, loudness_changed) = if let Ok(mut g) = audio.lock() {
        g.doc = state.doc.clone();
        g.clock.mute_recording = state.mute_recording;
        g.output_gain_linear = state.output_gain_linear();
        g.voice_enhance_enabled = state.voice_enhance_enabled;
        g.mix_to_mono = mix_to_mono;
        g.loudness_target_lufs = target_lufs;
        g.sync_click_sound(
            state.cursor_visible && state.cursor_click_sound,
            state.cursor_click_volume_db,
        );
        (
            state.voice_enhance_enabled && !g.voice_enhance_warmed,
            g.loudness_gains_key != (target_lufs, mix_to_mono),
        )
    } else {
        (false, false)
    };
    if loudness_changed {
        crate::audio_wasapi::refresh_loudness_gains_for_target(audio, target_lufs, mix_to_mono);
    }
    if state.echo_cancellation_enabled {
        let _ = openscreen_app::aec_cache::poll_aec_for_doc(&state.doc);
    }
    // A clip that just got its own volumes, or lost some of its voice, or enabled AEC, plays the sounds of its take.
    if state.doc.timeline.clips.iter().any(|c| !openscreen_app::take_sounds::played_beside(&state.doc, c).is_empty()) {
        spawn_decode_audio_for_doc_opts(&state.doc, audio, false);
    }
    if should_warm {
        crate::audio_wasapi::warm_up_voice_enhance_async(audio);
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

/// Cancel any running ACP prompt turn cleanly via `AcpChatController::cancel()`.
fn cancel_chat_turn(ctx: &mut EditorWindowCtx) {
    if !ctx.state.chat_running && !ctx.state.acp.streaming {
        return;
    }
    let acp_arc = Arc::clone(&ctx.acp_controller);
    std::thread::spawn(move || {
        if let Ok(ctrl) = acp_arc.lock() {
            let _ = ctrl.cancel();
        }
    });
    let _ = ctx.state.apply_acp_event(openscreen_acp::AcpEvent::Error {
        code: openscreen_acp::AcpErrorKind::Cancelled,
        message: "Cancelled by user".into(),
        remediation: None,
        suggest_fal_fallback: false,
    });
}

fn confirm_delete(hwnd: HWND, question: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDOK, MB_DEFBUTTON2, MB_ICONWARNING, MB_OKCANCEL,
    };
    let body: Vec<u16> = question.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = "OpenScreen\0".encode_utf16().collect();
    unsafe {
        MessageBoxW(
            hwnd,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDOK
    }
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

/// Show the editor and open a project another launch handed over, once unsaved changes are settled.
fn open_received_project(ctx: &mut EditorWindowCtx, path: PathBuf) {
    let recording = ctx.capture.is_some()
        || ctx.rec_countdown_pending.is_some()
        || ctx.rec_marquee_pending.is_some()
        || ctx.hud.saving;
    let editor_hwnd = ctx.editor_hwnd;
    unsafe {
        if !recording {
            ctx.hud.open_popover = HudPopoverKind::None;
            sync_hud_popover(ctx);
            ctx.hud.visible = false;
            let _ = ShowWindow(ctx.hud_hwnd, SW_HIDE);
        }
        let show = show_cmd_for_window(IsIconic(editor_hwnd).as_bool());
        let _ = ShowWindow(editor_hwnd, show);
        let _ = SetForegroundWindow(editor_hwnd);
    }
    sync_floating_camera_preview(ctx);
    sync_live_camera_stream(ctx);
    guard_or_run_destructive_action(editor_hwnd, ctx, PendingUnsavedAction::Open(Some(path)));
    ctx.layout_dirty = true;
    ctx.needs_render = true;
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
            fresh.rec_echo_cancellation = ctx.state.rec_echo_cancellation;
            fresh.rec_hide_icons = ctx.state.rec_hide_icons;
            fresh.rec_editable_cursor = ctx.state.rec_editable_cursor;
            fresh.rec_camera_quality = ctx.state.rec_camera_quality.clone();
            fresh.recent_project_paths = ctx.state.recent_project_paths.clone();
            fresh.available_update_url = ctx.state.available_update_url.clone();
            fresh.available_update_version = ctx.state.available_update_version.clone();
            fresh.available_update_staged_path = ctx.state.available_update_staged_path.clone();
            fresh.available_update_sha256 = ctx.state.available_update_sha256.clone();
            fresh.gpu_backend_label = ctx.state.gpu_backend_label.clone();
            fresh.onnx_ready = ctx.state.onnx_ready;
            record_recent_project(&mut fresh, &path);
            fresh.project_path = Some(path);
            fresh.scene_dirty = true;
            fresh.status_banner = Some(format!("Opened: {}", fresh.doc.project.title));
            // Discard the old receiver even for Save As copies with identical IDs.
            ctx.narration_generation = None;
            disconnect_acp_session(ctx, false);
            ctx.state = fresh;
            ctx.gpu.reset_compositor_session();
            spawn_decode_audio_for_doc(&doc, &ctx.audio);
            sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
            find_silences(ctx);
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
                loop_start_sec: None,
                fade_in_ms: 1000,
                fade_out_ms: 1000,
                end_overflow_ms: None,
                muted: false,
                label: label.clone(),
                origin: RegionOrigin::User,
                level_keys: Vec::new(),
            });
        ctx.state.selected_id = Some(track_id);
        ctx.state.inspector_open = true;
    } else {
        ctx.state.selected_id =
            openscreen_core::timeline::append_video_asset(&mut ctx.state.doc, &asset_id);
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

/// A drop and "Add to timeline" create the same independent occurrence.
fn add_library_clip(ctx: &mut EditorWindowCtx, asset_id: &str) -> bool {
    let before = ctx.state.doc.clone();
    if openscreen_core::timeline::append_video_asset(&mut ctx.state.doc, asset_id).is_none() {
        return false;
    }
    ctx.state.history.push_snapshot("Add clip to timeline", before);
    ctx.state.dirty = true;
    ctx.state.scene_dirty = true;
    ctx.gpu.reset_compositor_session();
    spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
    true
}

fn import_audio_track_dialog(ctx: &mut EditorWindowCtx) {
    if let Some(path) = rfd::FileDialog::new()
        .add_filter("Audio Files", &["mp3", "wav", "m4a", "aac", "ogg", "flac"])
        .pick_file()
    {
        import_media_file_path(ctx, path);
    }
}

fn refresh_voice_settings(ctx: &mut EditorWindowCtx) {
    spawn_async_device_refresh(ctx);
    ctx.state.avatar_capture_error = false;
    ctx.state.avatar_profile = crate::avatar_store::load_avatar_profile(&ctx.state.settings_dir);
    ctx.state.avatar_status_msg.clear();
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
    let video = match avatar_video::Capture::start(&ctx.state.settings_dir) {
        Ok(video) => video,
        Err(err) => {
            ctx.state.avatar_capture_error = true;
            ctx.state.avatar_status_msg = if is_fr {
                format!("Impossible de préparer la vidéo de référence. {err:#}")
            } else {
                format!("Cannot prepare the video reference. {err:#}")
            };
            return;
        }
    };
    // Release preview VU meter first so WASAPI capture opens cleanly without contention.
    let _ = ctx
        .mic_ctrl
        .wait_until_released(std::time::Duration::from_millis(250));
    match crate::audio_wasapi::wasapi::MicrophoneRecorder::start_avatar(selected_mic_ep) {
        Ok(rec) => {
            ctx.avatar_video = Some(video);
            ctx.avatar_rec = Some(rec);
            ctx.state.avatar_capture_error = false;
            ctx.avatar_rec_started = Some(Instant::now());
            ctx.avatar_best_frame = None;
            ctx.state.avatar_capture_recording = true;
            ctx.state.avatar_capture_elapsed_sec = 0.0;
            ctx.state.avatar_status_msg = if is_fr {
                "Enregistrement en cours (10 s). Lisez le texte à voix haute…"
            } else {
                "Recording reference (10s) — read the prompt aloud…"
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
    ctx.avatar_video = None;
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
    let video = ctx.avatar_video.take();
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
    if let Err(err) = save_guided_avatar(ctx, rec, video, &tmp_wav) {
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
    rec: crate::audio_wasapi::wasapi::MicrophoneRecorder,
    video: Option<avatar_video::Capture>,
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
    let video = video
        .ok_or_else(|| anyhow::anyhow!("Missing camera capture"))?
        .finish()
        .map_err(|err| if ctx.state.locale.starts_with("fr") {
            anyhow::anyhow!("Vidéo de référence incomplète. Vérifiez la caméra et réessayez. ({err:#})")
        } else {
            anyhow::anyhow!("Incomplete reference video. Check your camera and try again. ({err:#})")
        })?;
    let png = crate::avatar_store::encode_bgra_to_png(frame.width, frame.height, &frame.bgra)?;
    let script = crate::avatar_store::avatar_capture_script_for_locale(&ctx.state.locale);
    let profile = crate::avatar_store::save_avatar_capture_bundle(
        &ctx.state.settings_dir,
        Some(&png),
        tmp_wav,
        script,
        Some(&video.0),
    )?;
    if let Some(path) = profile.portrait_path.as_deref() {
        ctx.gpu.invalidate_file_bitmap(path);
    }
    ctx.state.avatar_profile = profile;
    ctx.state.avatar_status_msg = if ctx.state.locale.starts_with("fr") {
        format!("Vidéo et voix enregistrées sur cet appareil ({dur:.1} s).")
    } else {
        format!("Video and voice saved on this device ({dur:.1}s).")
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
            })
            .map_err(|e| format!("{e:#}"));
            if let Ok(mut j) = ai_job.lock() {
                j.pending_layout_avatar = Some(res);
            }
        });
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

fn toggle_notes_window(editor_hwnd: HWND, ctx: &mut EditorWindowCtx) {
    notes_window::toggle_notes_window(editor_hwnd, ctx);
}

fn download_stt_url_with_curl(
    url: &str,
    dest: &std::path::Path,
    expected_sha256: Option<&str>,
) -> anyhow::Result<()> {
    use std::os::windows::process::CommandExt;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = dest.with_extension("part");
    let status = std::process::Command::new("curl.exe")
        .args(["-fsSL", "--retry", "2", "-o"])
        .arg(&tmp)
        .arg(url)
        .creation_flags(0x0800_0000)
        .status()?;
    if !status.success() {
        let _ = std::fs::remove_file(&tmp);
        anyhow::bail!("curl exited with status {status}");
    }
    if let Some(expected) = expected_sha256.filter(|s| !s.is_empty()) {
        if !openscreen_core::stt::verify_sha256_file(&tmp, expected)? {
            let _ = std::fs::remove_file(&tmp);
            anyhow::bail!("Downloaded file failed SHA-256 verification");
        }
    }
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

fn delete_stt_files_matching(config_dir: &std::path::Path, prefix: &str) -> anyhow::Result<u64> {
    let prefix_low = prefix.to_ascii_lowercase();
    let stt_root = config_dir.join("stt-models");
    let dirs = [
        stt_root.join("whisper-ggml"),
        stt_root,
        config_dir.join("models").join("whisper-ggml"),
        config_dir.join("models"),
    ];
    let mut freed = 0u64;
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.to_ascii_lowercase().starts_with(&prefix_low) {
                if let Ok(meta) = path.metadata() {
                    freed = freed.saturating_add(meta.len());
                }
                std::fs::remove_file(&path)?;
            }
        }
    }
    Ok(freed)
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
            let name = out_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("diagnostics.zip");
            format!("Diagnostics saved: {name}")
        }
        Err(err) => format!("Failed to write diagnostics ZIP: {err}"),
    }
}

#[cfg(test)]
mod perf_regression_tests {
    use super::*;
    use crate::ui_model::{compute_editor_layout, EditorPilotState};
    use openscreen_core::document::create_empty_document;

    #[test]
    fn missing_preferred_camera_stays_unselected_until_it_returns() {
        let doc = create_empty_document("camera", "Camera", "2026-12-22T00:00:00Z");
        let mut state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        let camera = |name: &str| MediaDeviceOption {
            id: name.into(),
            name: name.into(),
            clsid: String::new(),
        };
        let streamcam = camera("Logitech StreamCam");
        let obs = camera("OBS Virtual Camera");
        state.rec_preferred_cam_id = Some(obs.id.clone());
        state.rec_camera = true;
        apply_enumerated_devices(&mut state, vec![streamcam.clone()], vec![]);
        assert!(camera_unavailable(&state));
        state.rec_camera = false;
        assert!(!camera_unavailable(&state));
        state.rec_camera = true;
        apply_enumerated_devices(&mut state, vec![streamcam.clone(), obs.clone()], vec![]);
        assert_eq!(state.rec_cam_device_idx, 1);
        assert!(!camera_unavailable(&state));
        apply_enumerated_devices(&mut state, vec![streamcam], vec![]);
        assert!(state.rec_cam_devices.get(state.rec_cam_device_idx).is_none());
        apply_enumerated_devices(&mut state, vec![obs], vec![]);
        assert_eq!(state.rec_cam_device_idx, 0);
    }

    #[test]
    fn recording_space_error_reports_available_space_and_required_minimum() {
        let threshold = 500 * 1024 * 1024;
        assert!(check_recording_space(threshold).is_ok());
        let msg = check_recording_space(threshold - 1).unwrap_err();
        assert!(msg.contains("499 MiB"));
        assert!(msg.contains("500 MiB"));
    }

    #[test]
    fn win_p0_3_rc_editor_layout_zero_clone_reuse() {
        let doc = create_empty_document("rc_layout", "Rc Layout", "2026-12-19T00:00:00Z");
        let state = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        let mut cached = Rc::new(compute_editor_layout(&state, 1280.0, 800.0));
        let orig_ptr = Rc::as_ptr(&cached);

        // Sharing layout across render/hit-test/UIA only bumps refcount (zero deep Vec/String clone!).
        let shared = Rc::clone(&cached);
        assert!(Rc::ptr_eq(&cached, &shared));
        assert_eq!(Rc::strong_count(&cached), 2);
        drop(shared);
        assert_eq!(Rc::strong_count(&cached), 1);

        // Live playhead update mutates in place via `Rc::make_mut` without reallocating!
        let lay_mut = Rc::make_mut(&mut cached);
        lay_mut.playhead_x += 42.0;
        assert_eq!(
            Rc::as_ptr(&cached),
            orig_ptr,
            "Rc::make_mut with strong_count == 1 must update playhead_x in place with 0 clones"
        );
    }

    #[test]
    fn win_p1_1_stationary_drag_and_export_idle_do_not_busy_spin_event_loop() {
        // Stationary drag (`needs_render=false`, `!playing`, `!clip_reorder_animating`) -> MUST sleep!
        assert!(
            !should_spin_editor_event_loop(true, false, false, false, false, false, false, false),
            "stationary drag when !needs_render must wait cleanly in MsgWaitForMultipleObjectsEx"
        );
        // Active render or playback or ClipReorder spring animation -> spin paced by VSync.
        assert!(should_spin_editor_event_loop(true, true, false, false, false, false, false, false));
        assert!(should_spin_editor_event_loop(true, false, true, false, false, false, false, false));
        assert!(should_spin_editor_event_loop(true, false, false, true, false, false, false, false));

        // During export (`export_running=true`), animated wallpaper & background video frames
        // must NOT keep the editor spinning when `!needs_render` (`EXP-P0-1`).
        assert!(
            !should_spin_editor_event_loop(true, false, false, false, false, true, true, true),
            "active export must suppress idle wallpaper/video spin while !needs_render"
        );
        // Only repaint on the 10 Hz progress tick (`needs_render=true`).
        assert!(should_spin_editor_event_loop(true, true, false, false, false, false, false, true));
    }

    #[test]
    fn exp_p0_1_export_preview_coordinator_pauses_throttles_10hz_and_restores() {
        let mut coord = ExportPreviewCoordinator::default();
        assert!(!coord.is_paused());

        let t0 = Instant::now();
        coord.begin_export(true, t0);
        assert!(coord.is_paused());

        // First Rendering tick triggers immediate repaint + layout update for phase transition.
        let d0 = coord.poll_running_progress(
            ExportPhase::Rendering,
            1,
            false,
            t0 + Duration::from_millis(5),
        );
        assert!(d0.should_repaint);
        assert!(d0.layout_changed);

        // Rapid progress ticks within 100 ms MUST be throttled (no redraw / no layout_dirty storm!).
        for ms in [15_u64, 30, 50, 75, 95] {
            let d = coord.poll_running_progress(
                ExportPhase::Rendering,
                ms,
                false,
                t0 + Duration::from_millis(ms),
            );
            assert!(
                !d.should_repaint && !d.layout_changed,
                "tick at {ms}ms (<100ms) must be throttled without layout_dirty"
            );
        }

        // At >=100 ms (~10 Hz), repaint progress bar WITHOUT triggering `layout_dirty`!
        let d_10hz = coord.poll_running_progress(
            ExportPhase::Rendering,
            120,
            false,
            t0 + Duration::from_millis(106),
        );
        assert!(d_10hz.should_repaint, "must repaint at 10 Hz (>=100ms)");
        assert!(
            !d_10hz.layout_changed,
            "same-phase progress repaint must NOT trigger layout_dirty storm"
        );

        // Phase change (`Rendering -> Writing`) immediately repaints AND updates layout.
        let d_phase = coord.poll_running_progress(
            ExportPhase::Writing,
            120,
            false,
            t0 + Duration::from_millis(120),
        );
        assert!(d_phase.should_repaint);
        assert!(d_phase.layout_changed);

        // Ending export restores prior playing state cleanly.
        assert!(coord.end_export(), "was_playing=true must restore playback");
        assert!(!coord.is_paused());

        // Export started while paused must NOT auto-start playback on cancel/finish.
        coord.begin_export(false, t0);
        assert!(coord.is_paused());
        assert!(!coord.end_export(), "was_playing=false must stay paused");
        assert!(!coord.is_paused());
    }

    #[test]
    fn wallpaper_motion_active_excludes_solid_hex_colors() {
        let doc = crate::ui_model::create_demo_project_document();
        let mut st = EditorPilotState::new(doc, ThemeMode::Dark, "en");
        st.mode = EditorWorkspaceMode::Edit;
        st.dialog = ActiveDialog::None;
        st.wallpaper_motion = WallpaperMotionKind::Drift;
        st.wallpaper_value = "linear-gradient(135deg, #0f172a, #1e293b)".into();

        // Paused/idle state MUST NEVER animate wallpaper or spin the editor event loop.
        st.playing = false;
        assert!(!is_wallpaper_motion_active(&st));
        assert!(!should_spin_editor_event_loop(
            true,
            false,
            false,
            false,
            false,
            false,
            is_wallpaper_motion_active(&st),
            false,
        ));

        // Active playback on gradient wallpaper with Drift motion is active.
        st.playing = true;
        assert!(is_wallpaper_motion_active(&st));
        assert!(should_spin_editor_event_loop(
            true,
            false,
            false,
            false,
            false,
            false,
            is_wallpaper_motion_active(&st),
            false,
        ));

        // Image wallpaper with Aurora motion is active during playback.
        st.wallpaper_motion = WallpaperMotionKind::Aurora;
        st.wallpaper_value = "/wallpapers/wallpaper3.jpg".into();
        assert!(is_wallpaper_motion_active(&st));

        // Solid hex color MUST NOT animate even during playback with motion != None.
        st.wallpaper_value = "#112233".into();
        assert!(!is_wallpaper_motion_active(&st));
        assert!(!should_spin_editor_event_loop(
            true,
            false,
            false,
            false,
            false,
            false,
            is_wallpaper_motion_active(&st),
            false,
        ));

        // Leading whitespace before `#` is also rejected safely.
        st.wallpaper_value = "  #abcdef".into();
        assert!(!is_wallpaper_motion_active(&st));

        // Motion None disables animation even on gradients during playback.
        st.wallpaper_value = "linear-gradient(135deg, #0f172a, #1e293b)".into();
        st.wallpaper_motion = WallpaperMotionKind::None;
        assert!(!is_wallpaper_motion_active(&st));
    }

    #[test]
    fn a_project_file_reaches_only_the_running_app_it_is_meant_for() {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = std::ffi::OsStr::new(r"C:\Démos\été 1.openscreen")
            .encode_wide()
            .collect();
        let mut data = COPYDATASTRUCT {
            dwData: 42,
            cbData: std::mem::size_of_val(wide.as_slice()) as u32,
            lpData: wide.as_ptr() as *mut c_void,
        };
        let read = |hash, data: &COPYDATASTRUCT| unsafe {
            received_project_path(hash, LPARAM(std::ptr::from_ref(data) as isize))
        };
        assert_eq!(read(42, &data), Some(PathBuf::from(r"C:\Démos\été 1.openscreen")));
        assert_eq!(read(7, &data), None);
        data.cbData = 0;
        assert_eq!(read(42, &data), None);
    }

    #[test]
    fn append_non_overlapping_zooms_filters_existing_and_batch_overlaps() {
        use openscreen_core::document::{AxcutZoomRegion, ZoomFocus, ZoomFocusMode, ZoomSource};
        let mk = |id: &str, start_ms: f64, end_ms: f64| AxcutZoomRegion {
            id: id.into(),
            start_ms,
            end_ms,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            depth: 2,
            focus: ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: Some(ZoomFocusMode::Manual),
            rotation_preset: None,
            custom_scale: None,
            source: Some(ZoomSource::Auto),
            hide_cursor: None,
        };
        let mut existing = vec![mk("z_exist", 2_000.0, 4_000.0)];
        let planned = vec![
            mk("z_overlap_left", 1_500.0, 2_500.0),
            mk("z_overlap_inside", 2_200.0, 3_500.0),
            mk("z_overlap_right", 3_900.0, 5_000.0),
            mk("z_touch_left", 1_000.0, 2_000.0),
            mk("z_touch_right", 4_000.0, 6_000.0),
            mk("z_batch_overlap", 5_500.0, 7_000.0),
            mk("z_clean", 7_000.0, 8_500.0),
        ];
        let added = append_non_overlapping_zooms(&mut existing, planned);
        assert_eq!(added, 3);
        let ids: Vec<&str> = existing.iter().map(|z| z.id.as_str()).collect();
        assert_eq!(ids, vec!["z_exist", "z_touch_left", "z_touch_right", "z_clean"]);
    }

    #[test]
    fn quit_while_recording_state_machine_covers_save_discard_cancel_and_failures() {
        use windows::Win32::UI::WindowsAndMessaging::{IDCANCEL, IDNO, IDYES};

        assert_eq!(quit_choice_from_messagebox(IDYES), QuitRecordingChoice::SaveAndQuit);
        assert_eq!(quit_choice_from_messagebox(IDNO), QuitRecordingChoice::DiscardAndQuit);
        assert_eq!(quit_choice_from_messagebox(IDCANCEL), QuitRecordingChoice::Cancel);

        // 1. Idle (neither recording nor saving) -> proceeds straight to normal quit without prompting.
        let mut guard = QuitRecordingGuardState::default();
        assert_eq!(
            guard.decide_on_quit_request(false, false, || panic!("must not prompt when idle")),
            QuitRecordingAction::ProceedNormalQuit
        );
        assert!(!guard.quit_after_save);

        // 2. Active recording + Cancel -> stays recording and asks again on subsequent quit.
        assert_eq!(
            guard.decide_on_quit_request(true, false, || QuitRecordingChoice::Cancel),
            QuitRecordingAction::Stay
        );
        assert!(!guard.quit_after_save);

        // 3. Active recording + Discard & Quit -> discards and quits without setting quit_after_save.
        assert_eq!(
            guard.decide_on_quit_request(true, false, || QuitRecordingChoice::DiscardAndQuit),
            QuitRecordingAction::DiscardAndQuit
        );
        assert!(!guard.quit_after_save);

        // 4. Active recording + Save & Quit -> stops & saves, holds duplicate quit while saving,
        //    and quits automatically once save succeeds.
        assert_eq!(
            guard.decide_on_quit_request(true, false, || QuitRecordingChoice::SaveAndQuit),
            QuitRecordingAction::StopSaveThenQuit
        );
        assert!(guard.quit_after_save);
        assert_eq!(
            guard.decide_on_quit_request(false, true, || panic!("must not prompt twice")),
            QuitRecordingAction::WaitForPendingSaveQuit
        );
        assert!(guard.on_save_completed(true, || panic!("must not prompt on save success")));
        assert!(!guard.quit_after_save);

        // 5. Already saving (normal Stop in flight) + Save & Quit -> attaches quit to in-flight save.
        assert_eq!(
            guard.decide_on_quit_request(false, true, || QuitRecordingChoice::SaveAndQuit),
            QuitRecordingAction::AttachQuitToInFlightSave
        );
        // Save failure + user chooses Cancel -> stays in app and clears pending quit.
        assert!(!guard.on_save_completed(false, || false));
        assert!(!guard.quit_after_save);

        // 6. Save failure + user explicitly confirms Quit anyway -> quits.
        assert_eq!(
            guard.decide_on_quit_request(true, false, || QuitRecordingChoice::SaveAndQuit),
            QuitRecordingAction::StopSaveThenQuit
        );
        assert!(guard.on_save_completed(false, || true));
        assert!(!guard.quit_after_save);

        // 7. Normal Stop completion when no quit was requested never triggers quit.
        assert!(!guard.on_save_completed(true, || panic!("not quitting")));

        // 8. Localized dialog copy mentions Save & Quit / Discard & Quit / Cancel in EN and FR.
        let (en_t, en_b) = quit_while_recording_dialog_copy("en", false);
        assert!(en_t.contains("Recording"));
        assert!(en_b.contains("Stop and save before quitting?"));
        assert!(en_b.contains("Save & Quit") && en_b.contains("Discard & Quit"));
        let (fr_t, fr_b) = quit_while_recording_dialog_copy("fr", false);
        assert!(fr_t.contains("Enregistrement"));
        assert!(fr_b.contains("Sauvegarder et quitter"));
    }

    #[test]
    fn stt_download_opt_in_policy_blocks_silent_auto_download_and_prompts_explicit_run() {
        // Missing models: auto-transcription must NEVER silently download (~266 MB).
        assert_eq!(
            decide_stt_model_download(false, true, false),
            SttDownloadDecision::SkipSilentAutoDownload
        );
        // Missing models: explicit user transcription prompts with download size first.
        assert_eq!(
            decide_stt_model_download(false, false, false),
            SttDownloadDecision::PromptForDownload
        );
        // Once models are installed locally (or user opted in during session), proceed cleanly.
        assert_eq!(
            decide_stt_model_download(true, true, false),
            SttDownloadDecision::Proceed
        );
        assert_eq!(
            decide_stt_model_download(true, false, false),
            SttDownloadDecision::Proceed
        );
        assert_eq!(
            decide_stt_model_download(false, true, true),
            SttDownloadDecision::Proceed
        );

        // Approximate download size reporting.
        assert_eq!(approximate_stt_download_mb(true, true), None);
        assert_eq!(approximate_stt_download_mb(false, false), Some(266));
        assert_eq!(approximate_stt_download_mb(false, true), Some(265));
        assert_eq!(approximate_stt_download_mb(true, false), Some(1));

        let (_, en_confirm) = stt_model_download_confirm_text("en", 266);
        assert!(en_confirm.contains("266 MB") && en_confirm.contains("Hugging Face"));
        let (_, fr_confirm) = stt_model_download_confirm_text("fr", 266);
        assert!(fr_confirm.contains("266 Mo") && fr_confirm.contains("Hugging Face"));

        // Direction 1: first-time opt-in confirmation enables auto_transcribe_import, whereas
        // already-installed models preserve an explicit user `false`.
        assert!(should_auto_enable_after_stt_confirmation(false, true));
        assert!(!should_auto_enable_after_stt_confirmation(false, false));
        assert!(!should_auto_enable_after_stt_confirmation(true, true));

        // Direction 2: enabling auto_transcribe_import in Settings while models are missing
        // prompts and starts download immediately when accepted, or reverts to false if cancelled.
        let mut prompts = 0;
        let cancelled = apply_auto_transcribe_toggle(false, false, false, || {
            prompts += 1;
            false
        });
        assert_eq!(
            cancelled,
            AutoTranscribeToggleOutcome {
                auto_transcribe: false,
                confirmed: false,
                start_download: false,
            }
        );
        assert_eq!(prompts, 1);

        let accepted = apply_auto_transcribe_toggle(false, false, false, || {
            prompts += 1;
            true
        });
        assert_eq!(
            accepted,
            AutoTranscribeToggleOutcome {
                auto_transcribe: true,
                confirmed: true,
                start_download: true,
            }
        );
        assert_eq!(prompts, 2);

        // When models are already installed, toggling ON enables without prompting or downloading.
        let already_installed = apply_auto_transcribe_toggle(false, true, false, || {
            panic!("must not prompt when models are already installed")
        });
        assert_eq!(
            already_installed,
            AutoTranscribeToggleOutcome {
                auto_transcribe: true,
                confirmed: false,
                start_download: false,
            }
        );

        // Toggling OFF never prompts or downloads.
        let turned_off = apply_auto_transcribe_toggle(true, true, true, || {
            panic!("must not prompt when turning auto-transcribe off")
        });
        assert_eq!(
            turned_off,
            AutoTranscribeToggleOutcome {
                auto_transcribe: false,
                confirmed: true,
                start_download: false,
            }
        );
    }

    #[test]
    fn hud_visibility_and_restore_helpers_handle_minimized_taskbar_state() {
        // Minimized Windows taskbar windows report IsWindowVisible=true and IsIconic=true;
        // they must NOT be treated as on-screen, and restoring must use SW_RESTORE.
        assert!(is_window_on_screen_state(true, false));
        assert!(!is_window_on_screen_state(true, true));
        assert!(!is_window_on_screen_state(false, false));
        assert!(!is_window_on_screen_state(false, true));

        assert_eq!(show_cmd_for_window(true), SW_RESTORE);
        assert_eq!(show_cmd_for_window(false), SW_SHOW);
    }
}
