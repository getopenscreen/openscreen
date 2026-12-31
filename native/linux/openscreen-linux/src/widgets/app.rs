//! Full GTK4 + Libadwaita Editor Shell (`adw::ApplicationWindow`) matching v2.5.0 / V3 parity:
//! - Top `HeaderBarWidget` (Chat toggle, Wordmark menu, Click-to-rename Title + Saved dot,
//!   `[Media | Edit | Record]`, Undo/Redo, Style Presets CRUD, Mint Export)
//! - Mode Stack: `Media` view (asset cards + Import), `Edit` view (Chat | Stage/Empty-State |
//!   Inspector + Timeline), `Record` view (preview + settings + T-001 "Add to current project")
//! - Live `McpRuntimeController`, `ShortcutMap` keyboard dispatcher (guarded against text input focus),
//!   `PersistedNativeSettings`, Recordings Manager & Diagnostics ZIP, and full dynamic localization.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use gtk4::gdk;
use libadwaita as adw;
use openscreen_app::acp_runtime::load_acp_config;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::mcp_runtime::{
    load_or_create_mcp_token, LiveApplyResult, LiveCaptureHost, LiveEditorHost,
    LiveEditorSnapshot, McpRuntimeController,
};
use openscreen_app::recordings_store::{build_diagnostics_zip_from_snapshot, DiagnosticsSnapshot};
use openscreen_app::settings_store::{
    load_editor_window_bounds, load_persisted_settings, onnx_segmentation_ready,
    resolve_ffmpeg_executable, save_editor_window_bounds, save_persisted_settings,
    EditorWindowBounds, PersistedNativeSettings,
};
use openscreen_app::shortcuts_store::{ShortcutActionId, ShortcutMap};
use openscreen_core::commands::{CommandHistory, DocumentCommand};
use openscreen_core::document::{create_empty_document, parse_document_file, AxcutDocument};
use openscreen_core::perf_telemetry::PerfTelemetry;
use openscreen_core::region_clipboard::{self, CopiedRegion};
use openscreen_core::store::{next_unique_id, now_iso8601, ProjectStore};

use crate::audio::LiveAudioWorker;
use crate::capture::{
    append_recording_to_document, discover_pipewire_helper, probe_video_metadata,
    resolve_effective_recordings_dir, FinishedRecording,
};
use crate::compositor_bridge::{compute_preview_render_size, AsyncCompositorWorker};
use crate::gpu_surface::{InteractivePreviewStage, PresentCompositedOutcome};
use crate::i18n::{apply_gtk_locale_direction, LocaleCatalog, LocaleRegistry};
use crate::icons::{brand_logo_image, lucide_image};
use crate::secrets_linux::{LinuxPreferencesBundle, LinuxSecretServiceStore};
use crate::stt_client::{
    needs_whisper_model_download, AutoTranscribeGate, WhisperDownloadChoice, WhisperDownloadConsent,
};
use crate::theme::{
    apply_adwaita_theme, apply_interactive_cursors, present_responsive_dialog, ThemeMode,
    ThemeTokens, ThemeTokensGtkExt,
};
use crate::ui_state::{
    add_text_annotation_with_history, add_trim_with_history, add_zoom_with_history,
    apply_style_preset_to_doc, extract_style_preset_from_doc, rename_project_with_history,
    save_document_to_path, split_clip_with_history, timeline_span_duration_sec,
    toggle_mute_recording_with_history, EditorMode, ExportDialogState, InspectorFacet,
    TimelineSelection,
};
use crate::video_player::AsyncVideoDecodeWorker;
use crate::widgets::chat_panel::{ChatPanelDeps, ChatStripPanelWidget};
use crate::widgets::dialogs::{
    build_ai_settings_dialog, build_edit_clip_dialog, build_export_dialog_with_sharing,
    build_recordings_manager_dialog, build_shortcuts_dialog, build_whisper_download_opt_in_dialog,
    gdk_key_to_keycode, AiSettingsDialogDeps, AiSettingsTab, EditClipDialogDeps, ExportDialogDeps,
    RecordingsDialogDeps,
};
use crate::widgets::header_bar::{HeaderBarCallbacks, HeaderBarWidget};
use crate::widgets::inspector::{FloatingInspectorWidget, InspectorDeps};
use crate::widgets::project_dialogs::{
    build_new_project_dialog, build_open_project_dialog, build_unsaved_changes_dialog,
    NewProjectStartMode, OpenProjectDialogDeps,
};
use crate::widgets::timeline::{
    tool_callback_with_context, OnSplitAt, TimelineCallbacks, TimelineEdit, Tool,
    V4TimelineWidget,
};
use crate::widgets::transcript::TranscriptPaneWidget;

mod media;
mod record;

pub use media::{media_card_context_menu_items, MediaTabWidget};
pub use record::RecordTabWidget;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResponsiveEditorLayout {
    pub inspector_card_width: i32,
    pub max_inspector_card_width: i32,
    pub chat_width: i32,
    pub vertical_split_pos: i32,
    pub horizontal_split_pos: i32,
    pub compact_toolbar: bool,
    pub inspector_margin_top: i32,
    pub inspector_margin_bottom: i32,
    pub inspector_margin_end: i32,
    pub preview_width: i32,
    pub preview_height: i32,
}

/// Compute responsive split bounds & compact flags for `(window_w, window_h)` so Preview
/// always retains `>= 320×180`, Inspector keeps `>= 12px` bottom breathing margin above
/// Timeline, and HeaderBar/Timeline toolbars never collide down to `960×680`.
pub fn compute_responsive_editor_layout(
    window_w: i32,
    window_h: i32,
    chat_open: bool,
    transcript_open: bool,
    current_vertical_split: Option<i32>,
) -> ResponsiveEditorLayout {
    const HEADER_H: i32 = 58;
    const MIN_PREVIEW_W: i32 = 320;
    const MIN_PREVIEW_H: i32 = 180;
    const MIN_TIMELINE_H: i32 = 200;
    const RAIL_W: i32 = 52;
    const RAIL_GAP: i32 = 10;

    let w = window_w.max(640);
    let h = window_h.max(480);
    let compact_toolbar = w < 1080;

    let inspector_margin_top = if h <= 720 { 12 } else { 19 };
    let inspector_margin_bottom = if h <= 720 { 14 } else { 18 };
    let inspector_margin_end = if w < 1120 { 12 } else { 20 };

    let chat_width = if w < 1120 {
        272
    } else if w < 1340 {
        328
    } else {
        392
    };
    let active_chat_w = if chat_open { chat_width } else { 0 };
    let workspace_w = (w - active_chat_w).max(MIN_PREVIEW_W);

    let rail_chrome = RAIL_W + RAIL_GAP + inspector_margin_end;
    let max_inspector_card_width = (workspace_w - MIN_PREVIEW_W - rail_chrome).clamp(260, 456);
    let desired_card = if transcript_open { 456 } else { 316 };
    let inspector_card_width = desired_card.min(max_inspector_card_width);
    let inspector_total_w = inspector_card_width + rail_chrome;
    let horizontal_split_pos = (workspace_w - inspector_total_w).max(MIN_PREVIEW_W);

    let body_h = (h - HEADER_H).max(MIN_PREVIEW_H + MIN_TIMELINE_H);
    let default_tl_h = if h <= 720 { 240 } else { 267 };
    let min_top = MIN_PREVIEW_H + 24;
    let max_top = (body_h - MIN_TIMELINE_H).max(min_top);
    let target_top = current_vertical_split
        .filter(|&p| p > 0)
        .unwrap_or(body_h - default_tl_h);
    let vertical_split_pos = target_top.clamp(min_top, max_top);

    ResponsiveEditorLayout {
        inspector_card_width,
        max_inspector_card_width,
        chat_width,
        vertical_split_pos,
        horizontal_split_pos,
        compact_toolbar,
        inspector_margin_top,
        inspector_margin_bottom,
        inspector_margin_end,
        preview_width: horizontal_split_pos,
        preview_height: vertical_split_pos,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordOptions {
    pub append: bool,
    pub system_audio: bool,
    pub microphone: bool,
    pub camera: bool,
    pub editable_cursor: bool,
    pub auto_zoom: bool,
    pub countdown_sec: u8,
    pub keystroke_overlay_enabled: bool,
    pub selected_mic: Option<String>,
    pub selected_camera: Option<PathBuf>,
    pub recordings_dir: Option<PathBuf>,
    /// When `true` (e.g. triggered from the editor's Record tab *Start recording* CTA),
    /// the HUD immediately starts capture (raising the GNOME/XDG `ScreenCast` portal
    /// on Wayland or capturing directly on X11) without requiring a second Rec click.
    pub auto_start: bool,
}

impl Default for RecordOptions {
    fn default() -> Self {
        Self {
            append: true,
            system_audio: false,
            microphone: false,
            camera: false,
            editable_cursor: true,
            auto_zoom: true,
            countdown_sec: 0,
            keystroke_overlay_enabled: false,
            selected_mic: None,
            selected_camera: None,
            recordings_dir: None,
            auto_start: false,
        }
    }
}

pub type OnLaunchHudFromEditor = Rc<dyn Fn(RecordOptions)>;
type VoidCallback = Rc<dyn Fn()>;
type UnsavedGuard = Rc<dyn Fn(VoidCallback)>;

/// Pure state-machine inputs governing whether the vsync `GdkFrameClock` tick callback
/// stays active (`LIN-P0-3` / `EXP-P0-1`: strictly 0 Hz when idle, stationary-dragged, or exporting).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewClockInputs {
    pub playing: bool,
    pub scrubbing_moved: bool,
    pub decode_pending: bool,
    pub export_active: bool,
}

impl PreviewClockInputs {
    #[inline]
    pub fn should_continue(self) -> bool {
        if self.export_active {
            return false;
        }
        self.playing || self.scrubbing_moved || self.decode_pending
    }
}

struct ReentrancyGuard(Rc<Cell<bool>>);
impl Drop for ReentrancyGuard {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

thread_local! {
    static COMPOSITOR_CLOCK_WAKERS: RefCell<HashMap<u64, std::rc::Weak<dyn Fn()>>> =
        RefCell::new(HashMap::new());
}
static NEXT_COMPOSITOR_WAKER_ID: AtomicU64 = AtomicU64::new(1);

fn register_compositor_frame_wake(starter: &VoidCallback) -> Arc<dyn Fn() + Send + Sync> {
    let id = NEXT_COMPOSITOR_WAKER_ID.fetch_add(1, Ordering::Relaxed);
    COMPOSITOR_CLOCK_WAKERS.with(|reg| {
        reg.borrow_mut().insert(id, Rc::downgrade(starter));
    });
    let scheduled = Arc::new(AtomicBool::new(false));
    Arc::new(move || {
        if scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        let flag = Arc::clone(&scheduled);
        gtk4::glib::MainContext::default().invoke(move || {
            flag.store(false, Ordering::Release);
            let cb_opt = COMPOSITOR_CLOCK_WAKERS.with(|reg| {
                let mut map = reg.borrow_mut();
                match map.get(&id).and_then(|w| w.upgrade()) {
                    Some(cb) => Some(cb),
                    None => {
                        map.remove(&id);
                        None
                    }
                }
            });
            if let Some(cb) = cb_opt {
                cb();
            }
        });
    })
}

fn stage_preview_render_dims(
    stage_slot: &Rc<RefCell<Option<Rc<InteractivePreviewStage>>>>,
    doc: &AxcutDocument,
) -> (u32, u32, u32, u32) {
    let (scene_w, scene_h) =
        crate::exporter::dimensions_for(doc, crate::ui_state::UiExportQuality::Source);
    let (stage_w, stage_h, scale) = stage_slot
        .borrow()
        .as_ref()
        .map(|s| (s.root.width(), s.root.height(), s.root.scale_factor()))
        .unwrap_or((1280, 720, 1));
    let (vp_w, vp_h) = compute_preview_render_size(stage_w, stage_h, scale, scene_w, scene_h);
    (vp_w, vp_h, scene_w, scene_h)
}

fn is_text_input_focused(window: &adw::ApplicationWindow) -> bool {
    let Some(focus) = gtk4::prelude::GtkWindowExt::focus(window) else {
        return false;
    };
    focus.is::<gtk4::Text>()
        || focus.is::<gtk4::Entry>()
        || focus.is::<gtk4::TextView>()
        || focus.is::<gtk4::PasswordEntry>()
        || focus.is::<gtk4::SpinButton>()
        || focus.is::<gtk4::SearchEntry>()
        || focus.is::<gtk4::Editable>()
}

#[allow(clippy::large_enum_variant)]
enum LinuxMcpLiveRequest {
    Snapshot {
        reply: std::sync::mpsc::SyncSender<Option<LiveEditorSnapshot>>,
    },
    Apply {
        expected_revision: u64,
        next_doc: AxcutDocument,
        summary: String,
        reply: std::sync::mpsc::SyncSender<LiveApplyResult>,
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
struct LinuxMcpCaptureWait {
    generation: u64,
    in_flight: bool,
    started_at_ms: Option<f64>,
    pending_title: Option<String>,
    last_result: Option<Result<serde_json::Value, String>>,
}

#[derive(Default)]
struct LinuxMcpCaptureShared {
    active: AtomicBool,
    wait_lock: Mutex<LinuxMcpCaptureWait>,
    wait_cv: Condvar,
}

impl LinuxMcpCaptureShared {
    fn unix_millis_now() -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64() * 1000.0)
            .unwrap_or(0.0)
    }

    fn mark_recording(&self, recording: bool) {
        self.active.store(recording, Ordering::Release);
        if recording {
            if let Ok(mut w) = self.wait_lock.lock() {
                w.in_flight = true;
                if w.started_at_ms.is_none() {
                    w.started_at_ms = Some(Self::unix_millis_now());
                }
                w.last_result = None;
            }
        }
    }

    fn take_pending_title(&self) -> Option<String> {
        self.wait_lock
            .lock()
            .ok()
            .and_then(|mut w| w.pending_title.take())
    }

    fn finish(&self, outcome: Result<serde_json::Value, String>) {
        self.active.store(false, Ordering::Release);
        if let Ok(mut w) = self.wait_lock.lock() {
            w.in_flight = false;
            w.generation = w.generation.wrapping_add(1);
            w.started_at_ms = None;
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
            .map_err(|_| anyhow::anyhow!("Linux capture wait lock poisoned"))?;
        while guard.generation == from_gen && guard.in_flight {
            let now = Instant::now();
            if now >= deadline {
                anyhow::bail!(
                    "Timed out after {} s waiting for the Linux recording to finish.",
                    timeout.as_secs()
                );
            }
            let (next_guard, wait_res) = self
                .wait_cv
                .wait_timeout(guard, deadline.saturating_duration_since(now))
                .map_err(|_| anyhow::anyhow!("Linux capture wait condvar poisoned"))?;
            guard = next_guard;
            if wait_res.timed_out() && guard.generation == from_gen && guard.in_flight {
                anyhow::bail!(
                    "Timed out after {} s waiting for the Linux recording to finish.",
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

static LINUX_LIVE_HOST_NEXT_ID: AtomicU64 = AtomicU64::new(1);

type LinuxLiveHandler = Rc<dyn Fn(LinuxMcpLiveRequest)>;
type OptionalVoidCallbackSlot = Rc<RefCell<Option<VoidCallback>>>;

thread_local! {
    static LINUX_LIVE_HANDLERS: RefCell<HashMap<u64, LinuxLiveHandler>> =
        RefCell::new(HashMap::new());
}

struct LinuxLiveEditorHost {
    host_id: u64,
    alive: Arc<AtomicBool>,
    capture_shared: Arc<LinuxMcpCaptureShared>,
}

impl LinuxLiveEditorHost {
    fn detach(&self) {
        self.alive.store(false, Ordering::Release);
        let id = self.host_id;
        LINUX_LIVE_HANDLERS.with(|map| {
            map.borrow_mut().remove(&id);
        });
        self.capture_shared
            .finish(Err("OpenScreen Linux window closed.".into()));
    }
}

impl LiveEditorHost for LinuxLiveEditorHost {
    fn snapshot(&self) -> Option<LiveEditorSnapshot> {
        if !self.alive.load(Ordering::Acquire) {
            return None;
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let host_id = self.host_id;
        gtk4::glib::MainContext::default().invoke(move || {
            let handler = LINUX_LIVE_HANDLERS.with(|map| map.borrow().get(&host_id).cloned());
            if let Some(cb) = handler {
                cb(LinuxMcpLiveRequest::Snapshot { reply: tx });
            } else {
                let _ = tx.send(None);
            }
        });
        rx.recv_timeout(std::time::Duration::from_secs(30))
            .ok()
            .flatten()
    }

    fn apply(
        &self,
        expected_revision: u64,
        next_doc: AxcutDocument,
        summary: &str,
    ) -> LiveApplyResult {
        if !self.alive.load(Ordering::Acquire) {
            return LiveApplyResult::NoEditor;
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let host_id = self.host_id;
        let summary = summary.to_owned();
        gtk4::glib::MainContext::default().invoke(move || {
            let handler = LINUX_LIVE_HANDLERS.with(|map| map.borrow().get(&host_id).cloned());
            if let Some(cb) = handler {
                cb(LinuxMcpLiveRequest::Apply {
                    expected_revision,
                    next_doc,
                    summary,
                    reply: tx,
                });
            } else {
                let _ = tx.send(LiveApplyResult::NoEditor);
            }
        });
        match rx.recv_timeout(std::time::Duration::from_secs(30)) {
            Ok(res) => res,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => LiveApplyResult::Timeout,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => LiveApplyResult::NoEditor,
        }
    }
}

impl LiveCaptureHost for LinuxLiveEditorHost {
    fn list_sources(&self) -> anyhow::Result<serde_json::Value> {
        if !self.alive.load(Ordering::Acquire) {
            anyhow::bail!("OpenScreen Linux desktop window is not running.");
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let host_id = self.host_id;
        gtk4::glib::MainContext::default().invoke(move || {
            let handler = LINUX_LIVE_HANDLERS.with(|map| map.borrow().get(&host_id).cloned());
            if let Some(cb) = handler {
                cb(LinuxMcpLiveRequest::ListSources { reply: tx });
            } else {
                let _ = tx.send(Err("OpenScreen Linux desktop window closed.".into()));
            }
        });
        rx.recv_timeout(Duration::from_secs(30))
            .map_err(|_| anyhow::anyhow!("Timed out listing Linux capture sources."))?
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    fn start_recording(&self, request: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
        if !self.alive.load(Ordering::Acquire) {
            anyhow::bail!("OpenScreen Linux desktop window is not running.");
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let host_id = self.host_id;
        let req_clone = request.clone();
        gtk4::glib::MainContext::default().invoke(move || {
            let handler = LINUX_LIVE_HANDLERS.with(|map| map.borrow().get(&host_id).cloned());
            if let Some(cb) = handler {
                cb(LinuxMcpLiveRequest::StartRecording {
                    request: req_clone,
                    reply: tx,
                });
            } else {
                let _ = tx.send(Err("OpenScreen Linux desktop window closed.".into()));
            }
        });
        rx.recv_timeout(Duration::from_secs(30))
            .map_err(|_| anyhow::anyhow!("Timed out starting Linux recording."))?
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    fn stop_recording(&self, title: Option<&str>) -> anyhow::Result<serde_json::Value> {
        if !self.alive.load(Ordering::Acquire) {
            anyhow::bail!("OpenScreen Linux desktop window is not running.");
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let host_id = self.host_id;
        let title_owned = title.map(ToOwned::to_owned);
        gtk4::glib::MainContext::default().invoke(move || {
            let handler = LINUX_LIVE_HANDLERS.with(|map| map.borrow().get(&host_id).cloned());
            if let Some(cb) = handler {
                cb(LinuxMcpLiveRequest::StopRecording {
                    title: title_owned,
                    reply: tx,
                });
            } else {
                let _ = tx.send(Err("OpenScreen Linux desktop window closed.".into()));
            }
        });
        let gen = rx
            .recv_timeout(Duration::from_secs(30))
            .map_err(|_| anyhow::anyhow!("Timed out requesting Linux recording stop."))?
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
                .map_err(|_| anyhow::anyhow!("Linux capture wait lock poisoned"))?;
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

/// Callback invoked when the editor window receives a close request; returns `true` when an
/// active recording intercepted the close (and will run `proceed` if the user confirms quit).
pub type RecordingQuitInterceptor = Rc<dyn Fn(&gtk4::Widget, Rc<dyn Fn()>) -> bool>;
type OptionalRecordingQuitSlot = Rc<RefCell<Option<RecordingQuitInterceptor>>>;

/// Read and validate an `.openscreen` project file from disk, returning a human-readable error
/// string when unreadable or corrupt so the caller can preserve the active project and notify
/// the user (PR #1838).
pub fn load_project_file(path: &std::path::Path) -> Result<AxcutDocument, String> {
    let raw = std::fs::read_to_string(path).map_err(|err| err.to_string())?;
    parse_document_file(&raw).map_err(|err| err.to_string())
}

pub struct OpenScreenAppWindow {
    pub window: adw::ApplicationWindow,
    pub toast_overlay: adw::ToastOverlay,
    pub last_toast_message: Rc<RefCell<Option<String>>>,
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub history: Rc<RefCell<CommandHistory>>,
    pub opened_project_path: Rc<RefCell<Option<PathBuf>>>,
    pub catalog: Rc<RefCell<LocaleCatalog>>,
    pub tokens: Rc<RefCell<ThemeTokens>>,
    pub header: Rc<HeaderBarWidget>,
    pub stage: Rc<InteractivePreviewStage>,
    pub timeline: Rc<V4TimelineWidget>,
    pub inspector: Rc<FloatingInspectorWidget>,
    pub chat: Rc<ChatStripPanelWidget>,
    pub media_tab: Rc<MediaTabWidget>,
    pub record_tab: Rc<RecordTabWidget>,
    pub workspace_paned: gtk4::Paned,
    pub timeline_paned: gtk4::Paned,
    pub mode_stack: gtk4::Stack,
    pub shortcuts: Rc<RefCell<ShortcutMap>>,
    pub settings: Rc<RefCell<PersistedNativeSettings>>,
    pub vault: Rc<LinuxSecretServiceStore>,
    pub mcp_runtime: Rc<RefCell<McpRuntimeController>>,
    pub audio_worker: Rc<LiveAudioWorker>,
    pub compositor_worker: Rc<AsyncCompositorWorker>,
    pub video_worker: Rc<AsyncVideoDecodeWorker>,
    pub perf: PerfTelemetry,
    pub scrubbing: Rc<RefCell<bool>>,
    pub timeline_sec: Rc<RefCell<f64>>,
    pub css_provider: gtk4::CssProvider,
    pub active_dialog: Rc<RefCell<Option<adw::Dialog>>>,
    pub modal_scrim: gtk4::Box,
    pub wordmark_overlay_card: gtk4::Box,
    pub presets_overlay_card: gtk4::Box,
    pub config_dir: PathBuf,
    pub on_doc_changed: Rc<dyn Fn()>,
    pub on_seek: Rc<dyn Fn(f64)>,
    pub on_toggle_play: Rc<dyn Fn()>,
    app_locale_reg: Rc<LocaleRegistry>,
    export_active: Rc<Cell<bool>>,
    frame_clock_id: Rc<RefCell<Option<gtk4::TickCallbackId>>>,
    _frame_clock_starter: VoidCallback,
    on_set_export_active: Rc<dyn Fn(bool)>,
    on_save_diagnostics: Rc<dyn Fn()>,
    maybe_auto_transcribe: Rc<dyn Fn(String)>,
    dirty: Rc<RefCell<bool>>,
    on_save: Rc<dyn Fn()>,
    guard_unsaved: UnsavedGuard,
    show_document: Rc<dyn Fn(AxcutDocument, Option<PathBuf>)>,
    load_project_path_fn: Rc<dyn Fn(PathBuf) -> bool>,
    show_error_toast_fn: Rc<dyn Fn(&str)>,
    recording_quit_guard: OptionalRecordingQuitSlot,
    mcp_capture_shared: Arc<LinuxMcpCaptureShared>,
    mcp_capture_stop_cb: OptionalVoidCallbackSlot,
}

impl OpenScreenAppWindow {
    pub fn build(
        app: &adw::Application,
        initial_doc: Option<AxcutDocument>,
        projects_root: PathBuf,
    ) -> Rc<Self> {
        Self::build_with_project_path(app, initial_doc, None, projects_root, Rc::new(|_| {}))
    }

    pub fn build_with_hud_launcher(
        app: &adw::Application,
        initial_doc: Option<AxcutDocument>,
        projects_root: PathBuf,
        on_launch_hud: OnLaunchHudFromEditor,
    ) -> Rc<Self> {
        Self::build_with_project_path(app, initial_doc, None, projects_root, on_launch_hud)
    }

    pub fn build_with_project_path(
        app: &adw::Application,
        initial_doc: Option<AxcutDocument>,
        initial_project_path: Option<PathBuf>,
        projects_root: PathBuf,
        on_launch_hud: OnLaunchHudFromEditor,
    ) -> Rc<Self> {
        let doc = Rc::new(RefCell::new(initial_doc.unwrap_or_else(|| {
            create_empty_document(next_unique_id("proj"), "Untitled Project", now_iso8601())
        })));
        openscreen_app::media_probe::prepare_document(&mut doc.borrow_mut());
        let opened_project_path = Rc::new(RefCell::new(initial_project_path));

        let config_dir = projects_root.join("config");
        let settings = Rc::new(RefCell::new(load_persisted_settings(&config_dir)));
        let theme_mode = match settings
            .borrow()
            .recording_prefs
            .ui_theme
            .as_deref()
            .map(str::trim)
        {
            Some(t) if t.eq_ignore_ascii_case("light") => ThemeMode::Light,
            _ => ThemeMode::Dark,
        };
        let tokens = Rc::new(RefCell::new(apply_adwaita_theme(theme_mode)));
        let initial_catalog = match settings
            .borrow()
            .recording_prefs
            .ui_locale
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(saved) => LocaleCatalog::load_default(saved),
            None => LocaleCatalog::from_system_language(),
        };
        let catalog = Rc::new(RefCell::new(initial_catalog));
        apply_gtk_locale_direction(&catalog.borrow());
        super::timeline::sync_locale_from_catalog(&catalog.borrow());
        let app_locale_reg = Rc::new(LocaleRegistry::new());

        let css_provider = gtk4::CssProvider::new();
        css_provider.load_from_string(&tokens.borrow().to_gtk_css());
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &css_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("OpenScreen")
            .default_width(1438)
            .default_height(898)
            .build();
        window.add_css_class("openscreen-root");

        if !cfg!(test) {
            if let Some(b) = load_editor_window_bounds(&config_dir) {
                window.set_default_size(b.width, b.height);
                window.set_maximized(b.maximized);
            }
            // Quitting from a menu ends the app without unmapping its window.
            let dir = config_dir.clone();
            let save_bounds = move |win: &adw::ApplicationWindow| {
                let (width, height) = win.default_size();
                // Wayland does not tell an app where its window is.
                let bounds = EditorWindowBounds {
                    x: 0,
                    y: 0,
                    width,
                    height,
                    maximized: win.is_maximized(),
                };
                let _ = save_editor_window_bounds(&dir, &bounds);
            };
            window.connect_unmap(save_bounds.clone());
            let win_ref = window.downgrade();
            app.connect_shutdown(move |_| {
                if let Some(win) = win_ref.upgrade().filter(|w| w.is_visible()) {
                    save_bounds(&win);
                }
            });
        }
        let vault = Rc::new(LinuxSecretServiceStore::open_default());
        let legacy_bundle = Rc::new(RefCell::new(LinuxPreferencesBundle::load_from_dir(
            &config_dir,
        )));
        let shortcuts = Rc::new(RefCell::new(ShortcutMap::load(&config_dir)));
        let mcp_runtime = Rc::new(RefCell::new(McpRuntimeController::new(
            projects_root.clone(),
        )));
        if settings.borrow().mcp_settings.enabled {
            let mcp_cfg = settings.borrow().mcp_settings.clone();
            let token = load_or_create_mcp_token(vault.as_ref(), &config_dir);
            let _ = mcp_runtime.borrow_mut().apply_settings(&mcp_cfg, &token);
        }

        let export_state = Rc::new(RefCell::new(ExportDialogState {
            export_credit: settings.borrow().export_credit,
            ..ExportDialogState::default()
        }));
        let store = Rc::new(ProjectStore::new(projects_root.clone()));
        let timeline_sec = Rc::new(RefCell::new(0.0_f64));
        let scrubbing = Rc::new(RefCell::new(false));
        let last_scrub_input: Rc<RefCell<Option<Instant>>> = Rc::new(RefCell::new(None));
        let last_dispatched_sec: Rc<Cell<Option<f64>>> = Rc::new(Cell::new(None));
        let export_active = Rc::new(Cell::new(false));
        let frame_clock_id: Rc<RefCell<Option<gtk4::TickCallbackId>>> = Rc::new(RefCell::new(None));
        let last_playing_tick = Rc::new(Cell::new(false));
        // Chronological timeline stays strictly LTR even in RTL locales (`I18N-RTL-FA`).
        let rtl_flag = Rc::new(RefCell::new(false));
        let dirty_flag = Rc::new(RefCell::new(false));
        let history = Rc::new(RefCell::new(CommandHistory::new(50)));
        let perf = PerfTelemetry::from_env();
        let use_real_audio = !cfg!(test) && std::env::var("OPENSCREEN_HEADLESS_AUDIO").is_err();
        let audio_worker = Rc::new(LiveAudioWorker::spawn(doc.borrow().clone(), use_real_audio));
        let compositor_worker = Rc::new(AsyncCompositorWorker::spawn(perf.clone()));
        compositor_worker.set_export_credit(settings.borrow().export_credit);
        let video_worker = Rc::new(AsyncVideoDecodeWorker::spawn(perf.clone()));
        {
            let doc_b = doc.borrow();
            if !doc_b.timeline.clips.is_empty() {
                let (scene_w, scene_h) = crate::exporter::dimensions_for(
                    &doc_b,
                    crate::ui_state::UiExportQuality::Source,
                );
                let (vp_w, vp_h) = compute_preview_render_size(1280, 720, 1, scene_w, scene_h);
                compositor_worker.sync_document(&doc_b, 0.0, vp_w, vp_h, scene_w, scene_h);
            }
        }

        let timeline_slot: Rc<RefCell<Option<Rc<V4TimelineWidget>>>> = Rc::new(RefCell::new(None));
        let inspector_slot: Rc<RefCell<Option<Rc<FloatingInspectorWidget>>>> =
            Rc::new(RefCell::new(None));
        let stage_slot: Rc<RefCell<Option<Rc<InteractivePreviewStage>>>> =
            Rc::new(RefCell::new(None));
        let stage_stack_slot: Rc<RefCell<Option<gtk4::Stack>>> = Rc::new(RefCell::new(None));
        let header_slot: Rc<RefCell<Option<Rc<HeaderBarWidget>>>> = Rc::new(RefCell::new(None));
        let chat_slot: Rc<RefCell<Option<Rc<ChatStripPanelWidget>>>> = Rc::new(RefCell::new(None));
        let media_tab_slot: Rc<RefCell<Option<Rc<MediaTabWidget>>>> = Rc::new(RefCell::new(None));
        let active_dialog: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
        let toast_overlay = adw::ToastOverlay::new();
        let last_toast_message: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let recording_quit_guard: OptionalRecordingQuitSlot = Rc::new(RefCell::new(None));
        let show_error_toast: Rc<dyn Fn(&str)> = {
            let toast_ov = toast_overlay.clone();
            let last_msg = Rc::clone(&last_toast_message);
            Rc::new(move |msg: &str| {
                *last_msg.borrow_mut() = Some(msg.to_string());
                let toast = adw::Toast::builder().title(msg).timeout(6).build();
                toast_ov.add_toast(toast);
            })
        };
        let modal_scrim = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        modal_scrim.add_css_class("openscreen-modal-scrim");
        modal_scrim.set_hexpand(true);
        modal_scrim.set_vexpand(true);
        modal_scrim.set_visible(false);

        // On-demand vsync `GdkFrameClock` controller (`LIN-P0-3` / `EXP-P0-1`):
        // - Active ONLY while playing, actively scrubbing, or draining an in-flight decode.
        // - Returns `ControlFlow::Break` immediately when idle, stationary-dragged, or exporting -> 0 Hz!
        let stop_frame_clock: VoidCallback = {
            let tick_slot = Rc::clone(&frame_clock_id);
            Rc::new(move || {
                if let Some(id) = tick_slot.borrow_mut().take() {
                    id.remove();
                }
            })
        };

        let ensure_frame_clock: VoidCallback = {
            let win_ref = window.clone();
            let tick_slot = Rc::clone(&frame_clock_id);
            let export_flag = Rc::clone(&export_active);
            let aud_ref = Rc::clone(&audio_worker);
            let comp_ref = Rc::clone(&compositor_worker);
            let vid_ref = Rc::clone(&video_worker);
            let doc_ref = Rc::clone(&doc);
            let stg_slot = Rc::clone(&stage_slot);
            let tl_slot = Rc::clone(&timeline_slot);
            let insp_slot = Rc::clone(&inspector_slot);
            let sec_ref = Rc::clone(&timeline_sec);
            let scrub_ref = Rc::clone(&scrubbing);
            let scrub_ts = Rc::clone(&last_scrub_input);
            let last_disp = Rc::clone(&last_dispatched_sec);
            let last_play = Rc::clone(&last_playing_tick);
            let perf_ref = perf.clone();
            Rc::new(move || {
                if export_flag.get() || crate::exporter::is_export_active() {
                    return;
                }
                if tick_slot.borrow().is_some() {
                    return;
                }
                let tick_slot_cb = Rc::clone(&tick_slot);
                let export_cb = Rc::clone(&export_flag);
                let aud_cb = Rc::clone(&aud_ref);
                let comp_cb = Rc::clone(&comp_ref);
                let vid_cb = Rc::clone(&vid_ref);
                let doc_cb = Rc::clone(&doc_ref);
                let stg_cb = Rc::clone(&stg_slot);
                let tl_cb = Rc::clone(&tl_slot);
                let insp_cb = Rc::clone(&insp_slot);
                let sec_cb = Rc::clone(&sec_ref);
                let scrub_cb = Rc::clone(&scrub_ref);
                let scrub_ts_cb = Rc::clone(&scrub_ts);
                let last_disp_cb = Rc::clone(&last_disp);
                let last_play_cb = Rc::clone(&last_play);
                let perf_cb = perf_ref.clone();

                let id = win_ref.add_tick_callback(move |_win, _clock| {
                    let export_now = export_cb.get() || crate::exporter::is_export_active();
                    if export_now {
                        *tick_slot_cb.borrow_mut() = None;
                        return gtk4::glib::ControlFlow::Break;
                    }

                    let tick_start = Instant::now();
                    let is_scrubbing = *scrub_cb.borrow();
                    let (heard_sec, playing) = aud_cb.read_heard_state();
                    let cur_sec = if playing && !is_scrubbing {
                        *sec_cb.borrow_mut() = heard_sec;
                        heard_sec
                    } else {
                        *sec_cb.borrow()
                    };

                    if last_play_cb.get() != playing {
                        last_play_cb.set(playing);
                        if let Some(tl) = tl_cb.borrow().as_ref() {
                            tl.refresh(cur_sec, playing);
                        }
                    }

                    let moved = last_disp_cb
                        .get()
                        .is_none_or(|prev| (cur_sec - prev).abs() > 1e-6);
                    let scrubbing_moved = is_scrubbing && moved;

                    if playing || scrubbing_moved {
                        last_disp_cb.set(Some(cur_sec));
                        let doc_b = doc_cb.borrow();
                        if comp_cb.is_available() {
                            let (vp_w, vp_h, scene_w, scene_h) =
                                stage_preview_render_dims(&stg_cb, &doc_b);
                            comp_cb.request_frame(
                                &doc_b,
                                cur_sec,
                                vp_w,
                                vp_h,
                                scene_w,
                                scene_h,
                                playing,
                                is_scrubbing,
                            );
                        } else {
                            vid_cb.request_timeline_time(&doc_b, cur_sec, is_scrubbing);
                        }
                        if let Some(s) = stg_cb.borrow().as_ref() {
                            s.set_timeline_sec(cur_sec);
                        }
                        if !is_scrubbing {
                            if let Some(i) = insp_cb.borrow().as_ref() {
                                i.transcript_pane.follow_playback(cur_sec);
                            }
                        }
                        if let Some(t) = tl_cb.borrow().as_ref() {
                            t.refresh_playhead_fast(cur_sec);
                        }
                    }

                    // Poll `has_pending_work()` BEFORE draining the latest frame so Acquire/Release
                    // ordering guarantees we never park past the final composited/decoded frame.
                    let mut comp_pending = comp_cb.has_pending_work();
                    let vid_pending = vid_cb.has_pending_work();
                    let vid_unread = vid_cb.has_unread();
                    let mut frame_updated = false;

                    if let Some(cframe) = comp_cb.take_latest_frame() {
                        if let Some(s) = stg_cb.borrow().as_ref() {
                            match s.present_composited_frame(cframe) {
                                PresentCompositedOutcome::Updated => {
                                    frame_updated = true;
                                }
                                PresentCompositedOutcome::DmabufRejected => {
                                    comp_cb.disable_dmabuf();
                                    comp_pending = true;
                                }
                                PresentCompositedOutcome::Unchanged => {}
                            }
                        }
                    }

                    if !comp_cb.is_available() || vid_pending || vid_unread {
                        let (frame, cam, cur) = vid_cb.latest_snapshot();
                        let aux_updated = stg_cb
                            .borrow()
                            .as_ref()
                            .is_some_and(|s| s.update_decoded_frames(frame, cam, cur));
                        if aux_updated {
                            frame_updated = true;
                            if let Some(i) = insp_cb.borrow().as_ref() {
                                i.queue_webcam_crop_redraw();
                            }
                        }
                    }

                    if playing || frame_updated {
                        let frame_ms = tick_start.elapsed().as_secs_f64() * 1000.0;
                        let m2p = scrub_ts_cb
                            .borrow_mut()
                            .take()
                            .map(|t0| t0.elapsed().as_secs_f64() * 1000.0);
                        perf_cb.record_ui_frame(frame_ms, playing, is_scrubbing, cur_sec, m2p);
                    }

                    let inputs = PreviewClockInputs {
                        playing,
                        scrubbing_moved,
                        decode_pending: comp_pending || vid_pending || vid_cb.has_unread(),
                        export_active: false,
                    };
                    if inputs.should_continue() {
                        gtk4::glib::ControlFlow::Continue
                    } else {
                        *tick_slot_cb.borrow_mut() = None;
                        gtk4::glib::ControlFlow::Break
                    }
                });
                *tick_slot.borrow_mut() = Some(id);
            })
        };
        compositor_worker
            .set_on_frame_ready(Some(register_compositor_frame_wake(&ensure_frame_clock)));
        video_worker
            .set_on_frame_ready(Some(register_compositor_frame_wake(&ensure_frame_clock)));

        let on_set_export_active: Rc<dyn Fn(bool)> = {
            let export_flag = Rc::clone(&export_active);
            let aud_ref = Rc::clone(&audio_worker);
            let comp_ref = Rc::clone(&compositor_worker);
            let vid_ref = Rc::clone(&video_worker);
            let stg_slot = Rc::clone(&stage_slot);
            let doc_ref = Rc::clone(&doc);
            let sec_ref = Rc::clone(&timeline_sec);
            let tl_slot = Rc::clone(&timeline_slot);
            let last_play = Rc::clone(&last_playing_tick);
            let last_disp = Rc::clone(&last_dispatched_sec);
            let stop_clk = Rc::clone(&stop_frame_clock);
            let start_clk = Rc::clone(&ensure_frame_clock);
            Rc::new(move |active: bool| {
                export_flag.set(active);
                if active {
                    let (cur_t, was_playing) = aud_ref.read_heard_state();
                    let pause_t = if was_playing {
                        cur_t
                    } else {
                        *sec_ref.borrow()
                    };
                    if was_playing {
                        *sec_ref.borrow_mut() = pause_t;
                        aud_ref.set_playing(false, pause_t);
                        last_play.set(false);
                        if let Some(t) = tl_slot.borrow().as_ref() {
                            t.refresh(pause_t, false);
                        }
                    }
                    comp_ref.set_export_paused(true);
                    vid_ref.set_export_paused(true);
                    stop_clk();
                } else {
                    comp_ref.set_export_paused(false);
                    vid_ref.set_export_paused(false);
                    let cur_sec = *sec_ref.borrow();
                    let doc_b = doc_ref.borrow();
                    if !doc_b.timeline.clips.is_empty() {
                        last_disp.set(None);
                        if comp_ref.is_available() {
                            let (vp_w, vp_h, scene_w, scene_h) =
                                stage_preview_render_dims(&stg_slot, &doc_b);
                            comp_ref.sync_document(&doc_b, cur_sec, vp_w, vp_h, scene_w, scene_h);
                        } else {
                            vid_ref.sync_document(&doc_b, cur_sec);
                        }
                        start_clk();
                    }
                }
            })
        };

        let on_seek: Rc<dyn Fn(f64)> = {
            let inspector = Rc::clone(&inspector_slot);
            let sec_ref = Rc::clone(&timeline_sec);
            let scrub_ref = Rc::clone(&scrubbing);
            let scrub_ts = Rc::clone(&last_scrub_input);
            let last_disp = Rc::clone(&last_dispatched_sec);
            let export_flag = Rc::clone(&export_active);
            let stg_slot = Rc::clone(&stage_slot);
            let tl_slot = Rc::clone(&timeline_slot);
            let aud_ref = Rc::clone(&audio_worker);
            let comp_ref = Rc::clone(&compositor_worker);
            let vid_ref = Rc::clone(&video_worker);
            let doc_ref = Rc::clone(&doc);
            let start_clk = Rc::clone(&ensure_frame_clock);
            let perf_ref = perf.clone();
            Rc::new(move |sec: f64| {
                let t0 = Instant::now();
                let is_scrub = *scrub_ref.borrow();
                *sec_ref.borrow_mut() = sec;
                // Update the playhead needle immediately before audio/compositor handoff.
                if let Some(t) = tl_slot.borrow().as_ref() {
                    t.refresh_playhead_fast(sec);
                }
                if let Some(panel) = inspector.borrow().as_ref() {
                    panel.transcript_pane.follow_playback(sec);
                }
                aud_ref.request_seek(sec);
                if is_scrub {
                    *scrub_ts.borrow_mut() = Some(t0);
                }
                let changed = last_disp.get().is_none_or(|prev| (sec - prev).abs() > 1e-6);
                if changed && !export_flag.get() && !crate::exporter::is_export_active() {
                    last_disp.set(Some(sec));
                    let doc_b = doc_ref.borrow();
                    if comp_ref.is_available() {
                        let (vp_w, vp_h, scene_w, scene_h) =
                            stage_preview_render_dims(&stg_slot, &doc_b);
                        comp_ref.request_frame(
                            &doc_b, sec, vp_w, vp_h, scene_w, scene_h, false, is_scrub,
                        );
                        if !is_scrub
                            && inspector.borrow().as_ref().is_some_and(|i| {
                                *i.active_facet.borrow() == InspectorFacet::Layout
                            })
                            && super::inspector::doc_has_camera_track(&doc_b)
                        {
                            vid_ref.request_webcam_preview(&doc_b, sec);
                        }
                    } else {
                        vid_ref.request_timeline_time(&doc_b, sec, is_scrub);
                    }
                    start_clk();
                }
                // Always keep the stage's hit-test / gimbal clock synchronized with `sec`
                // so overlays created or clicked right after a ruler click / scrub never
                // see a stale `timeline_sec`.
                if let Some(s) = stg_slot.borrow().as_ref() {
                    s.set_timeline_sec(sec);
                }
                // During active drag scrubbing, defer frame texture upload and overlay
                // updates to the frame clock tick so raw pointer motion stays zero-latency.
                if !is_scrub {
                    if let Some(s) = stg_slot.borrow().as_ref() {
                        if let Some(cframe) = comp_ref.take_latest_frame() {
                            if matches!(
                                s.present_composited_frame(cframe),
                                PresentCompositedOutcome::DmabufRejected
                            ) {
                                comp_ref.disable_dmabuf();
                                start_clk();
                            }
                        } else if !comp_ref.is_available() {
                            let (frame, cam, cur) = vid_ref.latest_snapshot();
                            s.update_decoded_frames(frame, cam, cur);
                        }
                    }
                }
                if is_scrub {
                    let ms = t0.elapsed().as_secs_f64() * 1000.0;
                    perf_ref.record_ui_frame(ms, false, true, sec, Some(ms));
                }
            })
        };

        let in_doc_changed = Rc::new(Cell::new(false));
        let doc_revision = Rc::new(Cell::new(1_u64));
        let on_doc_changed: Rc<dyn Fn()> = {
            let reentrancy = Rc::clone(&in_doc_changed);
            let rev_ref = Rc::clone(&doc_revision);
            let media_slot = Rc::clone(&media_tab_slot);
            let dirty_ref = Rc::clone(&dirty_flag);
            let hdr_slot = Rc::clone(&header_slot);
            let cat_ref = Rc::clone(&catalog);
            let tl_slot = Rc::clone(&timeline_slot);
            let stg_slot = Rc::clone(&stage_slot);
            let stg_stack_slot = Rc::clone(&stage_stack_slot);
            let insp_slot = Rc::clone(&inspector_slot);
            let hist_ref = Rc::clone(&history);
            let sec_ref = Rc::clone(&timeline_sec);
            let aud_ref = Rc::clone(&audio_worker);
            let comp_ref = Rc::clone(&compositor_worker);
            let vid_ref = Rc::clone(&video_worker);
            let doc_ref = Rc::clone(&doc);
            let perf_ref = perf.clone();
            let scrub_ref = Rc::clone(&scrubbing);
            let last_disp = Rc::clone(&last_dispatched_sec);
            let start_clk = Rc::clone(&ensure_frame_clock);
            let chat_ref = Rc::clone(&chat_slot);
            Rc::new(move || {
                if reentrancy.replace(true) {
                    return;
                }
                let _guard = ReentrancyGuard(Rc::clone(&reentrancy));

                rev_ref.set(rev_ref.get().wrapping_add(1).max(1));
                *dirty_ref.borrow_mut() = true;
                let doc_snap = doc_ref.borrow().clone();
                let is_empty = doc_snap.timeline.clips.is_empty();
                let cur_sec = *sec_ref.borrow();
                aud_ref.update_document(&doc_snap);
                last_disp.set(None);
                if is_empty {
                    comp_ref.clear();
                    vid_ref.clear();
                } else {
                    if comp_ref.is_available() {
                        let (vp_w, vp_h, scene_w, scene_h) =
                            stage_preview_render_dims(&stg_slot, &doc_snap);
                        comp_ref.sync_document(&doc_snap, cur_sec, vp_w, vp_h, scene_w, scene_h);
                        if super::inspector::doc_has_camera_track(&doc_snap) {
                            vid_ref.request_webcam_preview(&doc_snap, cur_sec);
                        } else {
                            vid_ref.clear();
                        }
                    } else {
                        vid_ref.sync_document(&doc_snap, cur_sec);
                    }
                    start_clk();
                }
                if let Some(h) = hdr_slot.borrow().as_ref() {
                    h.title_label.set_text(&doc_snap.project.title);
                    h.export_btn.set_sensitive(!is_empty);
                    h.apply_locale(&cat_ref.borrow(), true);
                    let hist = hist_ref.borrow();
                    h.set_undo_redo_state(hist.can_undo(), hist.can_redo());
                }
                if let Some(chat) = chat_ref.borrow().as_ref() {
                    chat.sync_project();
                }
                if let Some(st) = stg_stack_slot.borrow().as_ref() {
                    st.set_visible_child_name(if is_empty { "empty" } else { "stage" });
                }
                if let Some(t) = tl_slot.borrow().as_ref() {
                    let (_, playing) = aud_ref.read_heard_state();
                    t.refresh(cur_sec, playing);
                }
                if let Some(s) = stg_slot.borrow().as_ref() {
                    if is_empty {
                        s.clear_frames();
                    }
                    s.set_timeline_sec(cur_sec);
                    s.refresh_document(&doc_snap);
                }
                if !*scrub_ref.borrow() {
                    perf_ref.record_a11y_sync(false);
                    if let Some(i) = insp_slot.borrow().as_ref() {
                        i.sync_from_doc(&doc_snap);
                        i.transcript_pane.refresh();
                    }
                    if let Some(m) = media_slot.borrow().as_ref() {
                        m.refresh();
                    }
                }
            })
        };

        // Wire LinuxLiveEditorHost + LiveCaptureHost onto McpRuntimeController so MCP clients
        // (both loopback HTTP and the local Unix-socket app channel) read & edit this live GTK4
        // document directly with revision guards and 1-step Ctrl+Z undo, and enumerate/control
        // Linux PipeWire/V4L2 live capture.
        let mcp_capture_shared = Arc::new(LinuxMcpCaptureShared::default());
        let mcp_capture_stop_cb: OptionalVoidCallbackSlot = Rc::new(RefCell::new(None));
        let linux_live_host = {
            let host_id = LINUX_LIVE_HOST_NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let alive = Arc::new(AtomicBool::new(true));
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let rev_ref = Rc::clone(&doc_revision);
            let ch_cb = Rc::clone(&on_doc_changed);
            let launch_hud_ref = Rc::clone(&on_launch_hud);
            let cap_shared = Arc::clone(&mcp_capture_shared);
            let stop_cb_ref = Rc::clone(&mcp_capture_stop_cb);
            let handler: Rc<dyn Fn(LinuxMcpLiveRequest)> = Rc::new(move |req| match req {
                LinuxMcpLiveRequest::Snapshot { reply } => {
                    let cur = doc_ref.borrow();
                    let snap = (!cur.project.id.trim().is_empty()).then(|| LiveEditorSnapshot {
                        project_id: cur.project.id.clone(),
                        revision: rev_ref.get(),
                        document: cur.clone(),
                    });
                    let _ = reply.send(snap);
                }
                LinuxMcpLiveRequest::Apply {
                    expected_revision,
                    next_doc,
                    summary,
                    reply,
                } => {
                    let current = rev_ref.get();
                    if current != expected_revision {
                        let _ = reply.send(LiveApplyResult::StaleRevision {
                            current_revision: current,
                        });
                        return;
                    }
                    let prev = doc_ref.borrow().clone();
                    let label = if summary.trim().is_empty() {
                        "MCP Edit".to_string()
                    } else {
                        format!("MCP: {summary}")
                    };
                    hist_ref.borrow_mut().push_snapshot(label, prev);
                    *doc_ref.borrow_mut() = next_doc;
                    ch_cb();
                    let new_revision = rev_ref.get();
                    let _ = reply.send(LiveApplyResult::Applied { new_revision });
                }
                LinuxMcpLiveRequest::ListSources { reply } => {
                    let session = crate::desktop::detect_session_kind();
                    let session_str = match session {
                        crate::desktop::DesktopSessionKind::Wayland => "wayland",
                        crate::desktop::DesktopSessionKind::X11 => "x11",
                        crate::desktop::DesktopSessionKind::Headless => "headless",
                    };
                    let mut displays = Vec::new();
                    if let Some(display) = gdk::Display::default() {
                        let list = display.monitors();
                        let count = list.n_items();
                        for idx in 0..count {
                            if let Some(mon) = list.item(idx).and_downcast::<gdk::Monitor>() {
                                let rect = mon.geometry();
                                let scale = mon.scale_factor().max(1);
                                let name = mon
                                    .model()
                                    .or_else(|| mon.connector())
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| format!("Display {}", idx + 1));
                                displays.push(serde_json::json!({
                                    "index": idx,
                                    "id": mon.connector().map(|s| s.to_string()).unwrap_or_else(|| format!("display:{idx}")),
                                    "name": name,
                                    "width": rect.width().max(0) * scale,
                                    "height": rect.height().max(0) * scale,
                                    "x": rect.x() * scale,
                                    "y": rect.y() * scale,
                                    "primary": idx == 0,
                                }));
                            }
                        }
                    }
                    let mics = crate::capture::enumerate_linux_microphones();
                    let cams = crate::webcam::enumerate_v4l2_devices();
                    let helper_available = discover_pipewire_helper().is_some();
                    let _ = reply.send(Ok(serde_json::json!({
                        "displays": displays,
                        "windows": [],
                        "microphones": mics.iter().map(|m| m.display_name.clone()).collect::<Vec<_>>(),
                        "cameras": cams.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
                        "microphoneLabelsUnavailable": false,
                        "cameraLabelsUnavailable": false,
                        "sessionKind": session_str,
                        "portalInteractive": matches!(session, crate::desktop::DesktopSessionKind::Wayland),
                        "helperAvailable": helper_available,
                        "recording": cap_shared.active.load(Ordering::Acquire),
                        "note": if matches!(session, crate::desktop::DesktopSessionKind::Wayland) {
                            "Wayland uses the XDG Desktop Portal ScreenCast dialog for screen/window selection; startRecording opens the portal confirmation prompt."
                        } else {
                            "Linux X11 capture uses openscreen-pipewire-helper on the active monitor."
                        },
                    })));
                }
                LinuxMcpLiveRequest::StartRecording { request, reply } => {
                    let session = crate::desktop::detect_session_kind();
                    if matches!(session, crate::desktop::DesktopSessionKind::Headless) {
                        let _ = reply.send(Err(
                            "Headless Linux session detected (no Wayland or X11 display). Live screen capture requires an active desktop session.".into()
                        ));
                        return;
                    }
                    if discover_pipewire_helper().is_none() {
                        let _ = reply.send(Err(
                            "openscreen-pipewire-helper was not found next to openscreen-linux. Build or install the Linux PipeWire capture helper to record.".into()
                        ));
                        return;
                    }
                    if cap_shared.active.load(Ordering::Acquire) {
                        let _ = reply.send(Err(
                            "A recording is already in progress. Call stopRecording or waitForRecording first.".into()
                        ));
                        return;
                    }
                    let system_audio = request
                        .get("systemAudio")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    let mut microphone = false;
                    let mut selected_mic: Option<String> = None;
                    match request.get("microphone") {
                        None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false)) => {}
                        Some(serde_json::Value::Bool(true)) => {
                            microphone = true;
                        }
                        Some(serde_json::Value::String(q)) => {
                            let q_lower = q.trim().to_ascii_lowercase();
                            let mics = crate::capture::enumerate_linux_microphones();
                            if let Some(found) = mics.iter().find(|m| {
                                m.display_name.to_ascii_lowercase().contains(&q_lower)
                                    || m.node_name.eq_ignore_ascii_case(q.trim())
                            }) {
                                microphone = true;
                                selected_mic = Some(found.node_name.clone());
                            } else {
                                let _ = reply.send(Err(format!(
                                    "No Linux microphone matched \"{q}\". Call listSources to inspect available microphones."
                                )));
                                return;
                            }
                        }
                        Some(_) => {
                            let _ = reply.send(Err("`microphone` must be a boolean or device name string.".into()));
                            return;
                        }
                    }
                    let mut camera = false;
                    let mut selected_camera: Option<PathBuf> = None;
                    match request.get("camera") {
                        None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false)) => {}
                        Some(serde_json::Value::Bool(true)) => {
                            camera = true;
                        }
                        Some(serde_json::Value::String(q)) => {
                            let q_lower = q.trim().to_ascii_lowercase();
                            let cams = crate::webcam::enumerate_v4l2_devices();
                            if let Some(found) = cams.iter().find(|c| {
                                c.name.to_ascii_lowercase().contains(&q_lower)
                                    || c.path.to_string_lossy().eq_ignore_ascii_case(q.trim())
                            }) {
                                camera = true;
                                selected_camera = Some(found.path.clone());
                            } else {
                                let _ = reply.send(Err(format!(
                                    "No V4L2 camera matched \"{q}\". Call listSources to inspect available cameras."
                                )));
                                return;
                            }
                        }
                        Some(_) => {
                            let _ = reply.send(Err("`camera` must be a boolean or device name string.".into()));
                            return;
                        }
                    }
                    let editable_cursor = match request
                        .get("cursor")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("editable")
                    {
                        "editable" => true,
                        "system" => false,
                        other => {
                            let _ = reply.send(Err(format!(
                                "Unsupported `cursor` mode \"{other}\"; expected \"editable\" or \"system\"."
                            )));
                            return;
                        }
                    };
                    let show_keystrokes = request
                        .get("showKeystrokes")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    let opts = RecordOptions {
                        append: false,
                        system_audio,
                        microphone,
                        camera,
                        editable_cursor,
                        auto_zoom: true,
                        countdown_sec: 0,
                        keystroke_overlay_enabled: show_keystrokes,
                        selected_mic,
                        selected_camera,
                        recordings_dir: None,
                        auto_start: true,
                    };
                    cap_shared.mark_recording(true);
                    launch_hud_ref(opts);
                    let started_at = LinuxMcpCaptureShared::unix_millis_now();
                    let is_wayland = matches!(session, crate::desktop::DesktopSessionKind::Wayland);
                    let _ = reply.send(Ok(serde_json::json!({
                        "recording": true,
                        "startedAt": started_at,
                        "systemAudio": system_audio,
                        "microphone": microphone,
                        "camera": camera,
                        "cursor": if editable_cursor { "editable" } else { "system" },
                        "portalConfirmationRequired": is_wayland,
                        "note": if is_wayland {
                            "Wayland ScreenCast portal opened; confirm the screen or window in the desktop portal dialog to begin capture."
                        } else {
                            "Linux capture launched via OpenScreen HUD."
                        },
                    })));
                }
                LinuxMcpLiveRequest::StopRecording { title, reply } => {
                    if !cap_shared.active.load(Ordering::Acquire) {
                        let _ = reply.send(Err("No recording is in progress.".into()));
                        return;
                    }
                    let Some(stop_fn) = stop_cb_ref.borrow().clone() else {
                        let _ = reply.send(Err(
                            "Linux HUD stop hook is not attached; stop the recording from the OpenScreen HUD bar or system tray.".into()
                        ));
                        return;
                    };
                    let gen = match cap_shared.wait_lock.lock() {
                        Ok(mut w) => {
                            w.in_flight = true;
                            if title.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                                w.pending_title = title;
                            }
                            w.generation
                        }
                        Err(_) => {
                            let _ = reply.send(Err("Linux capture wait lock poisoned.".into()));
                            return;
                        }
                    };
                    stop_fn();
                    let _ = reply.send(Ok(gen));
                }
            });
            LINUX_LIVE_HANDLERS.with(|map| {
                map.borrow_mut().insert(host_id, handler);
            });
            let host = Arc::new(LinuxLiveEditorHost {
                host_id,
                alive,
                capture_shared: Arc::clone(&mcp_capture_shared),
            });
            {
                let mut rt = mcp_runtime.borrow_mut();
                rt.set_live_editor(Some(Arc::clone(&host) as Arc<dyn LiveEditorHost>));
                rt.set_live_capture(Some(Arc::clone(&host) as Arc<dyn LiveCaptureHost>));
                if !cfg!(test) {
                    if let Err(err) = rt.start_app_channel() {
                        eprintln!("[linux] MCP app channel start failed: {err:#}");
                    }
                }
            }
            host
        };
        {
            let host_close = Arc::clone(&linux_live_host);
            let mcp_close = Rc::clone(&mcp_runtime);
            let chat_close = Rc::clone(&chat_slot);
            window.connect_destroy(move |_| {
                if let Some(chat) = chat_close.borrow().as_ref() {
                    chat.shutdown();
                }
                host_close.detach();
                let mut rt = mcp_close.borrow_mut();
                rt.set_live_editor(None);
                rt.set_live_capture(None);
                rt.stop_all();
            });
            let host_shut = Arc::clone(&linux_live_host);
            let mcp_shut = Rc::clone(&mcp_runtime);
            let chat_shut = Rc::clone(&chat_slot);
            app.connect_shutdown(move |_| {
                if let Some(chat) = chat_shut.borrow().as_ref() {
                    chat.shutdown();
                }
                host_shut.detach();
                let mut rt = mcp_shut.borrow_mut();
                rt.set_live_editor(None);
                rt.set_live_capture(None);
                rt.stop_all();
            });
        }

        let do_undo: Rc<dyn Fn()> = {
            let hist_ref = Rc::clone(&history);
            let doc_ref = Rc::clone(&doc);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move || {
                let applied = hist_ref
                    .borrow_mut()
                    .undo(&mut doc_ref.borrow_mut())
                    .is_some();
                if applied {
                    changed_cb();
                }
            })
        };

        let do_redo: Rc<dyn Fn()> = {
            let hist_ref = Rc::clone(&history);
            let doc_ref = Rc::clone(&doc);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move || {
                let applied = hist_ref
                    .borrow_mut()
                    .redo(&mut doc_ref.borrow_mut())
                    .is_some();
                if applied {
                    changed_cb();
                }
            })
        };

        let do_toggle_mute: Rc<dyn Fn()> = {
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move || {
                if toggle_mute_recording_with_history(
                    &mut hist_ref.borrow_mut(),
                    &mut doc_ref.borrow_mut(),
                )
                .is_ok()
                {
                    changed_cb();
                }
            })
        };

        let do_toggle_play: Rc<dyn Fn()> = {
            let aud_ref = Rc::clone(&audio_worker);
            let tl_slot = Rc::clone(&timeline_slot);
            let sec_ref = Rc::clone(&timeline_sec);
            let export_flag = Rc::clone(&export_active);
            let last_play = Rc::clone(&last_playing_tick);
            let start_clk = Rc::clone(&ensure_frame_clock);
            Rc::new(move || {
                let (cur_t, was_playing) = aud_ref.read_heard_state();
                let next_play = !was_playing;
                if next_play && (export_flag.get() || crate::exporter::is_export_active()) {
                    return;
                }
                let base_t = if was_playing {
                    cur_t
                } else {
                    *sec_ref.borrow()
                };
                aud_ref.set_playing(next_play, base_t);
                last_play.set(next_play);
                if let Some(t) = tl_slot.borrow().as_ref() {
                    t.refresh(base_t, next_play);
                }
                if next_play {
                    start_clk();
                }
            })
        };

        let do_add_trim: Rc<dyn Fn(f64)> = {
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move |sec| {
                if add_trim_with_history(
                    &mut hist_ref.borrow_mut(),
                    &mut doc_ref.borrow_mut(),
                    sec,
                    sec + 1.5,
                )
                .is_ok()
                {
                    changed_cb();
                }
            })
        };

        let do_add_zoom: Rc<dyn Fn(f64)> = {
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move |sec| {
                if add_zoom_with_history(
                    &mut hist_ref.borrow_mut(),
                    &mut doc_ref.borrow_mut(),
                    sec,
                    sec + 2.0,
                    2,
                    0.5,
                    0.5,
                )
                .is_ok()
                {
                    changed_cb();
                }
            })
        };

        let do_add_annotation: Rc<dyn Fn(f64)> = {
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let changed_cb = Rc::clone(&on_doc_changed);
            let stg_slot = Rc::clone(&stage_slot);
            let insp_slot = Rc::clone(&inspector_slot);
            Rc::new(move |sec| {
                if add_text_annotation_with_history(
                    &mut hist_ref.borrow_mut(),
                    &mut doc_ref.borrow_mut(),
                    sec,
                    sec + 3.0,
                    "Callout",
                    25.0,
                    20.0,
                )
                .is_ok()
                {
                    let new_id = doc_ref.borrow().annotations.last().map(|a| a.id.clone());
                    changed_cb();
                    if let Some(id) = new_id {
                        if let Some(s) = stg_slot.borrow().as_ref() {
                            s.set_timeline_sec(sec);
                            s.set_selected_overlay(Some(id.clone()));
                        }
                        if let Some(i) = insp_slot.borrow().as_ref() {
                            i.show_selection(Some(&TimelineSelection::Annotation(id)));
                        }
                    }
                }
            })
        };

        let do_split_at: OnSplitAt = {
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let changed_cb = Rc::clone(&on_doc_changed);
            Rc::new(move |selected, sec| {
                let split = split_clip_with_history(
                    &mut hist_ref.borrow_mut(),
                    &mut doc_ref.borrow_mut(),
                    selected,
                    sec,
                );
                let outcome = split.ok().flatten()?;
                changed_cb();
                outcome.created_id
            })
        };

        // Save back to the opened `.openscreen` file path when present (`P1-8`),
        // falling back to `ProjectStore` (`XDG_DATA_HOME/openscreen/<id>.openscreen`) for new projects.
        let do_save: Rc<dyn Fn()> = {
            let store_ref = Rc::clone(&store);
            let doc_ref = Rc::clone(&doc);
            let path_ref = Rc::clone(&opened_project_path);
            let dirty_ref = Rc::clone(&dirty_flag);
            let hdr_slot = Rc::clone(&header_slot);
            let cat_ref = Rc::clone(&catalog);
            Rc::new(move || {
                let mut snapshot = doc_ref.borrow().clone();
                let opened = path_ref.borrow().clone();
                let saved_doc = if let Some(ref target_path) = opened {
                    save_document_to_path(&mut snapshot, target_path)
                        .ok()
                        .map(|()| snapshot)
                } else {
                    let saved = store_ref.save_project(snapshot).ok();
                    // From now on this project has a file, so autosave applies to it.
                    *path_ref.borrow_mut() = saved
                        .as_ref()
                        .and_then(|doc| store_ref.project_path(&doc.project.id).ok());
                    saved
                };
                if let Some(saved) = saved_doc {
                    *doc_ref.borrow_mut() = saved;
                    *dirty_ref.borrow_mut() = false;
                    if let Some(h) = hdr_slot.borrow().as_ref() {
                        h.apply_locale(&cat_ref.borrow(), false);
                    }
                }
            })
        };

        // Like Windows: save 1.2 s after the last edit, once the project has a file.
        {
            let win_ref = window.downgrade();
            let doc_ref = Rc::clone(&doc);
            let path_ref = Rc::clone(&opened_project_path);
            let dirty_ref = Rc::clone(&dirty_flag);
            let save = Rc::clone(&do_save);
            let seen = RefCell::new(None);
            gtk4::glib::timeout_add_local(std::time::Duration::from_millis(1200), move || {
                // A closed editor must not write over the project once it is open elsewhere.
                if win_ref.upgrade().is_none_or(|w| w.application().is_none()) {
                    return gtk4::glib::ControlFlow::Break;
                }
                if *dirty_ref.borrow() && path_ref.borrow().is_some() {
                    let now = doc_ref.borrow().clone();
                    if seen.replace(Some(now.clone())) == Some(now) {
                        seen.take();
                        save();
                    }
                }
                gtk4::glib::ControlFlow::Continue
            });
        }
        // Quitting from the bar, a menu or an update does not go through the close dialog.
        if !cfg!(test) {
            let win_ref = window.downgrade();
            let dirty_ref = Rc::clone(&dirty_flag);
            let save = Rc::clone(&do_save);
            app.connect_shutdown(move |_| {
                let open = win_ref.upgrade().is_some_and(|w| w.application().is_some());
                if open && *dirty_ref.borrow() {
                    save();
                }
            });
        }

        let auto_tr_in_flight: Rc<RefCell<std::collections::HashSet<String>>> =
            Rc::new(RefCell::new(std::collections::HashSet::new()));
        let whisper_consent: Rc<RefCell<WhisperDownloadConsent>> =
            Rc::new(RefCell::new(WhisperDownloadConsent::default()));
        let run_auto_transcribe: Rc<dyn Fn(String)> = {
            let doc_ref = Rc::clone(&doc);
            let set_ref = Rc::clone(&settings);
            let cfg_ref = config_dir.clone();
            let ch_cb = Rc::clone(&on_doc_changed);
            let flight_ref = Rc::clone(&auto_tr_in_flight);
            Rc::new(move |asset_id: String| {
                if asset_id.trim().is_empty() {
                    return;
                }
                let stt_lang = set_ref.borrow().tts_audio_config.stt_language.clone();
                if !flight_ref.borrow_mut().insert(asset_id.clone()) {
                    return;
                }
                let target = {
                    let d = doc_ref.borrow();
                    let already = d
                        .transcripts
                        .iter()
                        .any(|t| t.asset_id == asset_id && !t.words.is_empty());
                    if already {
                        None
                    } else {
                        d.assets
                            .iter()
                            .find(|a| {
                                a.id == asset_id
                                    && !a.original_path.trim().is_empty()
                                    && std::path::Path::new(&a.original_path).is_file()
                            })
                            .map(|a| (a.original_path.clone(), d.project.vocabulary.clone()))
                    }
                };
                let Some((orig_path, vocab)) = target else {
                    flight_ref.borrow_mut().remove(&asset_id);
                    return;
                };
                let (tx, rx) = std::sync::mpsc::channel();
                let worker_cfg = cfg_ref.clone();
                let worker_aid = asset_id.clone();
                std::thread::spawn(move || {
                    let res = media::transcribe_asset_file(
                        &worker_cfg,
                        &worker_aid,
                        &orig_path,
                        Some(&stt_lang),
                        vocab.as_deref(),
                    );
                    let _ = tx.send(res);
                });
                let d_poll = Rc::clone(&doc_ref);
                let ch_poll = Rc::clone(&ch_cb);
                let flight_poll = Rc::clone(&flight_ref);
                let aid_poll = asset_id.clone();
                gtk4::glib::timeout_add_local(
                    std::time::Duration::from_millis(120),
                    move || match rx.try_recv() {
                        Ok(Ok(tr)) => {
                            flight_poll.borrow_mut().remove(&aid_poll);
                            if !tr.words.is_empty() {
                                let applied = {
                                    let mut d = d_poll.borrow_mut();
                                    if d.assets.iter().any(|a| a.id == aid_poll) {
                                        openscreen_app::local_stt::apply_recognition(&mut d, tr, None)
                                            .is_ok()
                                    } else {
                                        false
                                    }
                                };
                                if applied {
                                    ch_poll();
                                }
                            }
                            gtk4::glib::ControlFlow::Break
                        }
                        Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            flight_poll.borrow_mut().remove(&aid_poll);
                            gtk4::glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            gtk4::glib::ControlFlow::Continue
                        }
                    },
                );
            })
        };
        let maybe_auto_transcribe: Rc<dyn Fn(String)> = {
            let doc_ref = Rc::clone(&doc);
            let set_ref = Rc::clone(&settings);
            let cfg_ref = config_dir.clone();
            let cat_ref = Rc::clone(&catalog);
            let win_ref = window.clone();
            let consent_ref = Rc::clone(&whisper_consent);
            let run_ref = Rc::clone(&run_auto_transcribe);
            Rc::new(move |asset_id: String| {
                if asset_id.trim().is_empty() {
                    return;
                }
                let (enabled, configured_model) = {
                    let disk_auto = openscreen_app::settings_store::load_persisted_settings(&cfg_ref)
                        .tts_audio_config
                        .auto_transcribe_import;
                    let mut s = set_ref.borrow_mut();
                    if disk_auto && !s.tts_audio_config.auto_transcribe_import {
                        s.tts_audio_config.auto_transcribe_import = true;
                    }
                    (
                        s.tts_audio_config.auto_transcribe_import,
                        s.tts_audio_config.whisper_model.clone(),
                    )
                };
                if !enabled {
                    return;
                }
                let has_transcribable_file = {
                    let d = doc_ref.borrow();
                    let already = d
                        .transcripts
                        .iter()
                        .any(|t| t.asset_id == asset_id && !t.words.is_empty());
                    !already
                        && d.assets.iter().any(|a| {
                            a.id == asset_id
                                && !a.original_path.trim().is_empty()
                                && std::path::Path::new(&a.original_path).is_file()
                        })
                };
                if !has_transcribable_file {
                    return;
                }
                let model_missing =
                    needs_whisper_model_download(&cfg_ref, Some(&configured_model));
                match consent_ref
                    .borrow_mut()
                    .evaluate_auto_transcribe(&asset_id, model_missing)
                {
                    AutoTranscribeGate::RunNow => run_ref(asset_id),
                    AutoTranscribeGate::Skip => {}
                    AutoTranscribeGate::PromptUser => {
                        let cat = cat_ref.borrow().clone();
                        let dlg = build_whisper_download_opt_in_dialog(&cat, true);
                        let consent_r = Rc::clone(&consent_ref);
                        let run_r = Rc::clone(&run_ref);
                        let set_r = Rc::clone(&set_ref);
                        let dir_r = cfg_ref.clone();
                        dlg.connect_response(None, move |_, resp| {
                            let choice = WhisperDownloadChoice::from_response(resp);
                            let pending = consent_r.borrow_mut().resolve_choice(choice);
                            if choice == WhisperDownloadChoice::DisableAuto {
                                let mut s = set_r.borrow_mut();
                                s.tts_audio_config.auto_transcribe_import = false;
                                let _ = save_persisted_settings(&dir_r, &s);
                            }
                            if choice == WhisperDownloadChoice::Download {
                                for aid in pending {
                                    run_r(aid);
                                }
                            }
                        });
                        dlg.present(Some(&win_ref));
                    }
                }
            })
        };

        let do_import_video: Rc<dyn Fn()> = {
            let win_ref = window.clone();
            let doc_ref = Rc::clone(&doc);
            let cat_ref = Rc::clone(&catalog);
            let ch = Rc::clone(&on_doc_changed);
            let auto_tr = Rc::clone(&maybe_auto_transcribe);
            Rc::new(move || {
                let title = cat_ref.borrow().t_or(
                    "dialogs.fileDialogs.selectVideoOrImage",
                    "Import Media File",
                );
                let chooser = gtk4::FileDialog::builder().title(&title).build();
                let d_ref = Rc::clone(&doc_ref);
                let ch_cb = Rc::clone(&ch);
                let auto_tr_cb = Rc::clone(&auto_tr);
                chooser.open(Some(&win_ref), gtk4::gio::Cancellable::NONE, move |res| {
                    let Ok(file) = res else {
                        return;
                    };
                    let Some(path) = file.path() else {
                        return;
                    };
                    let meta = probe_video_metadata(&path);
                    let rec = FinishedRecording::from_import(path, meta);
                    let asset_id = {
                        let mut d = d_ref.borrow_mut();
                        let clip_id = append_recording_to_document(&mut d, &rec);
                        d.timeline
                            .clips
                            .iter()
                            .find(|c| c.id == clip_id)
                            .map(|c| c.asset_id.clone())
                    };
                    ch_cb();
                    if let Some(aid) = asset_id {
                        auto_tr_cb(aid);
                    }
                });
            })
        };

        let show_document: Rc<dyn Fn(AxcutDocument, Option<PathBuf>)> = {
            let doc_ref = Rc::clone(&doc);
            let path_ref = Rc::clone(&opened_project_path);
            let hist_ref = Rc::clone(&history);
            let sec_ref = Rc::clone(&timeline_sec);
            let aud_ref = Rc::clone(&audio_worker);
            let insp_slot = Rc::clone(&inspector_slot);
            let hdr_slot = Rc::clone(&header_slot);
            let dirty_ref = Rc::clone(&dirty_flag);
            let cat_ref = Rc::clone(&catalog);
            let ch = Rc::clone(&on_doc_changed);
            Rc::new(move |mut next: AxcutDocument, path: Option<PathBuf>| {
                openscreen_app::media_probe::prepare_document(&mut next);
                let unsaved = path.is_none();
                aud_ref.set_playing(false, 0.0);
                *sec_ref.borrow_mut() = 0.0;
                *hist_ref.borrow_mut() = CommandHistory::new(50);
                *path_ref.borrow_mut() = path;
                *doc_ref.borrow_mut() = next;
                if let Some(i) = insp_slot.borrow().as_ref() {
                    i.show_selection(None);
                }
                ch();
                *dirty_ref.borrow_mut() = unsaved;
                if let Some(h) = hdr_slot.borrow().as_ref() {
                    h.apply_locale(&cat_ref.borrow(), unsaved);
                }
            })
        };

        let load_project_path_fn: Rc<dyn Fn(PathBuf) -> bool> = {
            let show = Rc::clone(&show_document);
            let toast_fn = Rc::clone(&show_error_toast);
            let cat_ref = Rc::clone(&catalog);
            Rc::new(move |path: PathBuf| match load_project_file(&path) {
                Ok(parsed) => {
                    show(parsed, Some(path));
                    true
                }
                Err(err) => {
                    let heading = cat_ref.borrow().t("editor.project.openFailed");
                    toast_fn(&format!("{heading}: {err}"));
                    false
                }
            })
        };
        let load_project_from_path: Rc<dyn Fn(PathBuf)> = {
            let load_fn = Rc::clone(&load_project_path_fn);
            Rc::new(move |path: PathBuf| {
                let _ = load_fn(path);
            })
        };

        let create_new_project: Rc<dyn Fn(String, NewProjectStartMode)> = {
            let doc_ref = Rc::clone(&doc);
            let path_ref = Rc::clone(&opened_project_path);
            let hist_ref = Rc::clone(&history);
            let sec_ref = Rc::clone(&timeline_sec);
            let aud_ref = Rc::clone(&audio_worker);
            let comp_ref = Rc::clone(&compositor_worker);
            let vid_ref = Rc::clone(&video_worker);
            let stg_slot = Rc::clone(&stage_slot);
            let insp_slot = Rc::clone(&inspector_slot);
            let hdr_slot = Rc::clone(&header_slot);
            let dirty_ref = Rc::clone(&dirty_flag);
            let cat_ref = Rc::clone(&catalog);
            let ch = Rc::clone(&on_doc_changed);
            let imp = Rc::clone(&do_import_video);
            Rc::new(
                move |project_title: String, start_mode: NewProjectStartMode| {
                    aud_ref.set_playing(false, 0.0);
                    *sec_ref.borrow_mut() = 0.0;
                    *path_ref.borrow_mut() = None;
                    *hist_ref.borrow_mut() = CommandHistory::new(50);
                    comp_ref.clear();
                    vid_ref.clear();
                    if let Some(s) = stg_slot.borrow().as_ref() {
                        s.clear_frames();
                    }
                    if let Some(i) = insp_slot.borrow().as_ref() {
                        i.show_selection(None);
                    }
                    let title = if project_title.trim().is_empty() {
                        cat_ref
                            .borrow()
                            .t_or("editor.newProjectDialog.defaultTitle", "Untitled Project")
                    } else {
                        project_title.trim().to_string()
                    };
                    *doc_ref.borrow_mut() =
                        create_empty_document(next_unique_id("proj"), title, now_iso8601());
                    ch();
                    *dirty_ref.borrow_mut() = false;
                    if let Some(h) = hdr_slot.borrow().as_ref() {
                        h.apply_locale(&cat_ref.borrow(), false);
                    }
                    match start_mode {
                        NewProjectStartMode::Empty => {}
                        NewProjectStartMode::ImportMedia => imp(),
                        NewProjectStartMode::ScreenRecording => {
                            if let Some(h) = hdr_slot.borrow().as_ref() {
                                h.mode_rec_btn.set_active(true);
                            }
                        }
                    }
                },
            )
        };

        let guard_unsaved: UnsavedGuard = {
            let win_ref = window.clone();
            let dirty_ref = Rc::clone(&dirty_flag);
            let doc_ref = Rc::clone(&doc);
            let cat_ref = Rc::clone(&catalog);
            let ad_ref = Rc::clone(&active_dialog);
            let save_cb = Rc::clone(&do_save);
            Rc::new(move |next: VoidCallback| {
                if !*dirty_ref.borrow() {
                    next();
                    return;
                }
                if let Some(prev) = ad_ref.borrow_mut().take() {
                    prev.close();
                }
                let title = doc_ref.borrow().project.title.clone();
                let dirty_next = Rc::clone(&dirty_ref);
                let dlg = build_unsaved_changes_dialog(
                    &title,
                    &cat_ref.borrow(),
                    Rc::clone(&save_cb),
                    Rc::new(move || {
                        // Saved or discarded: nothing is left to write when the app quits.
                        *dirty_next.borrow_mut() = false;
                        next();
                    }),
                );
                present_responsive_dialog(&dlg, &win_ref);
                *ad_ref.borrow_mut() = Some(dlg);
            })
        };

        let do_open_project: Rc<dyn Fn()> = {
            let win_ref = window.clone();
            let proj_root = projects_root.clone();
            let cfg_dir = config_dir.clone();
            let settings_ref = Rc::clone(&settings);
            let path_ref = Rc::clone(&opened_project_path);
            let doc_ref = Rc::clone(&doc);
            let cat_ref = Rc::clone(&catalog);
            let ad_ref = Rc::clone(&active_dialog);
            let load_fn = Rc::clone(&load_project_from_path);
            let guard = Rc::clone(&guard_unsaved);
            Rc::new(move || {
                let win_r = win_ref.clone();
                let p_root = proj_root.clone();
                let c_dir = cfg_dir.clone();
                let s_ref = Rc::clone(&settings_ref);
                let op_ref = Rc::clone(&path_ref);
                let d_ref = Rc::clone(&doc_ref);
                let ct_ref = Rc::clone(&cat_ref);
                let ad_r = Rc::clone(&ad_ref);
                let ld_fn = Rc::clone(&load_fn);
                guard(Rc::new(move || {
                    if let Some(prev) = ad_r.borrow_mut().take() {
                        prev.close();
                    }
                    let rec_dir = {
                        let s = s_ref.borrow();
                        resolve_effective_recordings_dir(
                            &c_dir,
                            s.recordings_dir
                                .as_deref()
                                .or(s.recording_prefs.recordings_dir.as_deref()),
                        )
                    };
                    let dlg = build_open_project_dialog(
                        OpenProjectDialogDeps {
                            projects_root: p_root.clone(),
                            recordings_dir: rec_dir,
                            config_dir: c_dir.clone(),
                            open_project_path: Rc::clone(&op_ref),
                            doc: Rc::clone(&d_ref),
                            on_open_path: Rc::clone(&ld_fn),
                        },
                        &ct_ref.borrow(),
                    );
                    present_responsive_dialog(&dlg, &win_r);
                    *ad_r.borrow_mut() = Some(dlg);
                }));
            })
        };

        let do_new_project: Rc<dyn Fn()> = {
            let win_ref = window.clone();
            let cat_ref = Rc::clone(&catalog);
            let ad_ref = Rc::clone(&active_dialog);
            let create_fn = Rc::clone(&create_new_project);
            let guard = Rc::clone(&guard_unsaved);
            Rc::new(move || {
                let win_r = win_ref.clone();
                let ct_ref = Rc::clone(&cat_ref);
                let ad_r = Rc::clone(&ad_ref);
                let cr_fn = Rc::clone(&create_fn);
                guard(Rc::new(move || {
                    if let Some(prev) = ad_r.borrow_mut().take() {
                        prev.close();
                    }
                    let dlg = build_new_project_dialog(&ct_ref.borrow(), Rc::clone(&cr_fn));
                    present_responsive_dialog(&dlg, &win_r);
                    *ad_r.borrow_mut() = Some(dlg);
                }));
            })
        };

        let open_preferences_on_tab: Rc<dyn Fn(AiSettingsTab) -> adw::Dialog> = {
            let win_ref = window.clone();
            let v_ref = Rc::clone(&vault);
            let s_ref = Rc::clone(&settings);
            let b_ref = Rc::clone(&legacy_bundle);
            let mcp_ref = Rc::clone(&mcp_runtime);
            let doc_ref = Rc::clone(&doc);
            let sc_ref = Rc::clone(&shortcuts);
            let dir_ref = config_dir.clone();
            let cat_ref = Rc::clone(&catalog);
            let ad_ref = Rc::clone(&active_dialog);
            let ch = Rc::clone(&on_doc_changed);
            let chat_ref = Rc::clone(&chat_slot);
            let consent_ref = Rc::clone(&whisper_consent);
            Rc::new(move |initial_tab: AiSettingsTab| {
                if let Some(prev) = ad_ref.borrow_mut().take() {
                    prev.close();
                }
                {
                    let disk_auto =
                        openscreen_app::settings_store::load_persisted_settings(&dir_ref)
                            .tts_audio_config
                            .auto_transcribe_import;
                    s_ref.borrow_mut().tts_audio_config.auto_transcribe_import = disk_auto;
                }
                let on_ai_settings_changed: Rc<dyn Fn()> = {
                    let (chat_r, cat_r) = (Rc::clone(&chat_ref), Rc::clone(&cat_ref));
                    Rc::new(move || {
                        if let Some(chat) = chat_r.borrow().as_ref() {
                            chat.refresh(&cat_r.borrow());
                        }
                    })
                };
                let dlg = build_ai_settings_dialog(
                    AiSettingsDialogDeps {
                        vault: Rc::clone(&v_ref),
                        settings: Rc::clone(&s_ref),
                        legacy_bundle: Rc::clone(&b_ref),
                        mcp_runtime: Rc::clone(&mcp_ref),
                        doc: Rc::clone(&doc_ref),
                        shortcuts: Rc::clone(&sc_ref),
                        config_dir: dir_ref.clone(),
                        on_doc_changed: Rc::clone(&ch),
                        on_ai_settings_changed,
                        initial_tab,
                    },
                    &cat_ref.borrow(),
                );
                let (chat_ref, cat_ref) = (Rc::clone(&chat_ref), Rc::clone(&cat_ref));
                let s_close = Rc::clone(&s_ref);
                let dir_close = dir_ref.clone();
                let consent_close = Rc::clone(&consent_ref);
                dlg.connect_closed(move |_| {
                    if let Some(chat) = chat_ref.borrow().as_ref() {
                        chat.refresh(&cat_ref.borrow());
                    }
                    if needs_whisper_model_download(&dir_close, None)
                        && !s_close.borrow().tts_audio_config.auto_transcribe_import
                    {
                        consent_close.borrow_mut().reset();
                    }
                });
                present_responsive_dialog(&dlg, &win_ref);
                *ad_ref.borrow_mut() = Some(dlg.clone());
                dlg
            })
        };
        let open_preferences: Rc<dyn Fn()> = {
            let open_tab = Rc::clone(&open_preferences_on_tab);
            Rc::new(move || drop(open_tab(AiSettingsTab::Chat)))
        };

        let open_edit_clip: Rc<dyn Fn(String)> = {
            let win_ref = window.clone();
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let stg_slot = Rc::clone(&stage_slot);
            let vid_ref = Rc::clone(&video_worker);
            let aud_ref = Rc::clone(&audio_worker);
            let sec_ref = Rc::clone(&timeline_sec);
            let cat_ref = Rc::clone(&catalog);
            let ad_ref = Rc::clone(&active_dialog);
            let ch = Rc::clone(&on_doc_changed);
            Rc::new(move |clip_id: String| {
                let target_id = if clip_id.trim().is_empty() {
                    let Some(first_id) = doc_ref
                        .borrow()
                        .timeline
                        .clips
                        .first()
                        .map(|c| c.id.clone())
                    else {
                        return;
                    };
                    first_id
                } else {
                    clip_id
                };
                aud_ref.set_playing(false, *sec_ref.borrow());
                if let Some(prev) = ad_ref.borrow_mut().take() {
                    prev.close();
                }
                let frame = stg_slot
                    .borrow()
                    .as_ref()
                    .and_then(|s| s.latest_frame.borrow().clone());
                let dlg = build_edit_clip_dialog(
                    EditClipDialogDeps {
                        doc: Rc::clone(&doc_ref),
                        history: Rc::clone(&hist_ref),
                        clip_id: target_id,
                        preview_frame: frame,
                        crop_override: None,
                        video_worker: Some(Rc::clone(&vid_ref)),
                        audio_worker: Some(Rc::clone(&aud_ref)),
                        on_doc_changed: Rc::clone(&ch),
                    },
                    &cat_ref.borrow(),
                );
                present_responsive_dialog(&dlg, &win_ref);
                *ad_ref.borrow_mut() = Some(dlg);
            })
        };

        let voice_settings = {
            let open_tab = Rc::clone(&open_preferences_on_tab);
            Rc::new(move || open_tab(AiSettingsTab::Voice))
        };
        let transcript_pane = TranscriptPaneWidget::new(
            Rc::clone(&doc),
            Rc::clone(&history),
            Rc::clone(&catalog),
            config_dir.clone(),
            Rc::clone(&on_seek),
            Rc::clone(&on_doc_changed),
            Rc::clone(&vault),
            Rc::clone(&audio_worker),
            voice_settings,
        );

        let on_timeline_edit: Rc<dyn Fn(TimelineEdit)> = {
            let doc = Rc::clone(&doc);
            let history = Rc::clone(&history);
            let changed = Rc::clone(&on_doc_changed);
            let parent = window.clone();
            Rc::new(move |edit: TimelineEdit| {
                let outcome = edit.apply(&mut doc.borrow_mut(), &mut history.borrow_mut());
                if let Err(err) = outcome {
                    let dlg = gtk4::AlertDialog::builder()
                        .message("OpenScreen")
                        .detail(err.to_string())
                        .cancel_button(0)
                        .default_button(0)
                        .build();
                    dlg.set_buttons(&["OK"]);
                    dlg.show(Some(&parent));
                } else {
                    changed();
                }
            })
        };
        let on_tool = tool_callback_with_context(
            &window,
            Rc::clone(&doc),
            Rc::clone(&catalog),
            Rc::clone(&show_error_toast),
            Rc::clone(&on_timeline_edit),
        );

        let stage = Rc::new(InteractivePreviewStage::new(
            Rc::clone(&doc),
            Rc::clone(&tokens),
            {
                let insp_slot = Rc::clone(&inspector_slot);
                let doc_sel = Rc::clone(&doc);
                Rc::new(move |hit_id| {
                    if let Some(i) = insp_slot.borrow().as_ref() {
                        let sel = hit_id.map(|id| {
                            if doc_sel.borrow().zoom_ranges.iter().any(|z| z.id == id) {
                                TimelineSelection::Zoom(id)
                            } else {
                                TimelineSelection::Annotation(id)
                            }
                        });
                        i.show_selection(sel.as_ref());
                    }
                })
            },
            {
                let changed_cb = Rc::clone(&on_doc_changed);
                let hist_mut = Rc::clone(&history);
                let doc_mut = Rc::clone(&doc);
                Rc::new(move |completed| {
                    if completed {
                        changed_cb();
                    } else {
                        hist_mut
                            .borrow_mut()
                            .push_snapshot("Edit stage overlay", doc_mut.borrow().clone());
                    }
                })
            },
        ));
        stage.set_on_stage_drag_live({
            let comp_ref = Rc::clone(&compositor_worker);
            let doc_ref = Rc::clone(&doc);
            let sec_ref = Rc::clone(&timeline_sec);
            let stg_slot = Rc::clone(&stage_slot);
            let export_flag = Rc::clone(&export_active);
            let start_clk = Rc::clone(&ensure_frame_clock);
            Rc::new(move || {
                if export_flag.get() || crate::exporter::is_export_active() {
                    return;
                }
                if comp_ref.is_available() {
                    let doc_b = doc_ref.borrow();
                    if !doc_b.timeline.clips.is_empty() {
                        let (vp_w, vp_h, scene_w, scene_h) =
                            stage_preview_render_dims(&stg_slot, &doc_b);
                        comp_ref.sync_document(
                            &doc_b,
                            *sec_ref.borrow(),
                            vp_w,
                            vp_h,
                            scene_w,
                            scene_h,
                        );
                        start_clk();
                    }
                }
            })
        });
        *stage_slot.borrow_mut() = Some(Rc::clone(&stage));

        let inspector = Rc::new(FloatingInspectorWidget::new(InspectorDeps {
            locale: Rc::clone(&catalog),
            doc: Rc::clone(&doc),
            history: Rc::clone(&history),
            settings: Rc::clone(&settings),
            vault: Rc::clone(&vault),
            latest_webcam: Rc::clone(&stage.latest_webcam),
            on_tool: Rc::clone(&on_tool),
            transcript_pane,
            on_facet_selected: {
                let comp_ref = Rc::clone(&compositor_worker);
                let vid_ref = Rc::clone(&video_worker);
                let doc_ref = Rc::clone(&doc);
                let sec_ref = Rc::clone(&timeline_sec);
                let export_flag = Rc::clone(&export_active);
                let start_clk = Rc::clone(&ensure_frame_clock);
                Rc::new(move |facet| {
                    if facet == InspectorFacet::Layout
                        && !export_flag.get()
                        && !crate::exporter::is_export_active()
                    {
                        let doc_b = doc_ref.borrow();
                        if super::inspector::doc_has_camera_track(&doc_b) {
                            if comp_ref.is_available() {
                                vid_ref.request_webcam_preview(&doc_b, *sec_ref.borrow());
                            } else {
                                vid_ref.sync_document(&doc_b, *sec_ref.borrow());
                            }
                            start_clk();
                        }
                    }
                })
            },
            on_clear_selection: {
                let insp_slot = Rc::clone(&inspector_slot);
                Rc::new(move || {
                    if let Some(i) = insp_slot.borrow().as_ref() {
                        i.show_selection(None);
                    }
                })
            },
            on_open_edit_clip: Rc::clone(&open_edit_clip),
            on_open_preferences: {
                let open_tab = Rc::clone(&open_preferences_on_tab);
                Rc::new(move || drop(open_tab(AiSettingsTab::Voice)))
            },
            on_doc_changed: Rc::clone(&on_doc_changed),
            on_toggle_mute: Rc::clone(&do_toggle_mute),
            on_voice_enhance: {
                let aud_ref = Rc::clone(&audio_worker);
                Rc::new(move |enabled| {
                    aud_ref.set_voice_enhance(enabled);
                })
            },
            on_echo_cancellation: {
                let aud_ref = Rc::clone(&audio_worker);
                let doc_ref = Rc::clone(&doc);
                Rc::new(move |enabled| {
                    let snap = doc_ref.borrow().clone();
                    aud_ref.update_document(&snap);
                    if enabled {
                        let st = openscreen_app::aec_cache::poll_aec_for_doc(&snap);
                        if st.computing {
                            let aud_poll = Rc::clone(&aud_ref);
                            let doc_poll = Rc::clone(&doc_ref);
                            gtk4::glib::timeout_add_local(
                                std::time::Duration::from_millis(120),
                                move || {
                                    let cur = doc_poll.borrow().clone();
                                    if !openscreen_core::take_sounds::echo_cancellation_enabled(&cur) {
                                        return gtk4::glib::ControlFlow::Break;
                                    }
                                    let s = openscreen_app::aec_cache::poll_aec_for_doc(&cur);
                                    if !s.computing {
                                        aud_poll.update_document(&cur);
                                        return gtk4::glib::ControlFlow::Break;
                                    }
                                    gtk4::glib::ControlFlow::Continue
                                },
                            );
                        }
                    }
                })
            },
        }));
        *inspector_slot.borrow_mut() = Some(Rc::clone(&inspector));

        let timeline = Rc::new(V4TimelineWidget::new(
            Rc::clone(&doc),
            Rc::clone(&timeline_sec),
            Rc::clone(&rtl_flag),
            Rc::clone(&tokens),
            TimelineCallbacks {
                on_edit: on_timeline_edit,
                on_edit_clip: Rc::clone(&open_edit_clip),
                on_tool: Rc::clone(&on_tool),
                on_seek: Rc::clone(&on_seek),
                on_scrub_state: {
                    let sc_ref = Rc::clone(&scrubbing);
                    let aud_ref = Rc::clone(&audio_worker);
                    let comp_ref = Rc::clone(&compositor_worker);
                    let vid_ref = Rc::clone(&video_worker);
                    let stg_slot = Rc::clone(&stage_slot);
                    let insp_slot = Rc::clone(&inspector_slot);
                    let doc_ref = Rc::clone(&doc);
                    let sec_ref = Rc::clone(&timeline_sec);
                    let export_flag = Rc::clone(&export_active);
                    let start_clk = Rc::clone(&ensure_frame_clock);
                    let resume = Cell::new(false);
                    Rc::new(move |is_scrubbing| {
                        *sc_ref.borrow_mut() = is_scrubbing;
                        if is_scrubbing {
                            let (_, was_playing) = aud_ref.read_heard_state();
                            if was_playing {
                                resume.set(true);
                                aud_ref.set_playing(false, *sec_ref.borrow());
                            }
                            start_clk();
                        } else if resume.replace(false) {
                            aud_ref.set_playing(true, *sec_ref.borrow());
                            start_clk();
                        } else if !export_flag.get() && !crate::exporter::is_export_active() {
                            // Settle onto the exact final frame after scrub release, then drop to 0 Hz.
                            let cur_sec = *sec_ref.borrow();
                            if let Some(s) = stg_slot.borrow().as_ref() {
                                s.set_timeline_sec(cur_sec);
                            }
                            if let Some(i) = insp_slot.borrow().as_ref() {
                                i.transcript_pane.follow_playback(cur_sec);
                            }
                            let doc_b = doc_ref.borrow();
                            if !doc_b.timeline.clips.is_empty() {
                                if comp_ref.is_available() {
                                    let (vp_w, vp_h, scene_w, scene_h) =
                                        stage_preview_render_dims(&stg_slot, &doc_b);
                                    comp_ref.request_frame(
                                        &doc_b, cur_sec, vp_w, vp_h, scene_w, scene_h, false, false,
                                    );
                                    if insp_slot.borrow().as_ref().is_some_and(|i| {
                                        *i.active_facet.borrow() == InspectorFacet::Layout
                                    }) && super::inspector::doc_has_camera_track(&doc_b)
                                    {
                                        vid_ref.request_webcam_preview(&doc_b, cur_sec);
                                    }
                                } else {
                                    vid_ref.request_timeline_time(&doc_b, cur_sec, false);
                                }
                                start_clk();
                            }
                        }
                    })
                },
                on_select: {
                    let insp_slot = Rc::clone(&inspector_slot);
                    let stg_slot = Rc::clone(&stage_slot);
                    Rc::new(move |sel| {
                        if let Some(s) = stg_slot.borrow().as_ref() {
                            let overlay_id = match &sel {
                                Some(TimelineSelection::Zoom(id))
                                | Some(TimelineSelection::Annotation(id)) => Some(id.clone()),
                                _ => None,
                            };
                            s.set_selected_overlay(overlay_id);
                        }
                        if let Some(i) = insp_slot.borrow().as_ref() {
                            i.show_selection(sel.as_ref());
                        }
                    })
                },
                on_toggle_play: Rc::clone(&do_toggle_play),
                on_toggle_mute: Rc::clone(&do_toggle_mute),
                on_split_at: Rc::clone(&do_split_at),
                on_add_trim: Rc::clone(&do_add_trim),
                on_add_zoom: Rc::clone(&do_add_zoom),
                on_add_annotation: Rc::clone(&do_add_annotation),
                on_open_audio: {
                    let inspector = Rc::clone(&inspector_slot);
                    Rc::new(move || {
                        if let Some(inspector) = inspector.borrow().as_ref() {
                            inspector.open_facet(InspectorFacet::Audio);
                        }
                    })
                },
                initial_transport_clock: settings.borrow().transport_clock,
                on_toggle_transport_clock: {
                    let s_ref = Rc::clone(&settings);
                    let cfg_dir = config_dir.clone();
                    Rc::new(move |mode| {
                        s_ref.borrow_mut().transport_clock = mode;
                        let _ = save_persisted_settings(&cfg_dir, &s_ref.borrow());
                    })
                },
                on_toast: Rc::clone(&show_error_toast),
            },
        ));
        *timeline_slot.borrow_mut() = Some(Rc::clone(&timeline));

        let live_mcp_handle = mcp_runtime.borrow().acp_live_handle();
        let open_voice_for_chat: Rc<dyn Fn()> = {
            let open_tab = Rc::clone(&open_preferences_on_tab);
            Rc::new(move || drop(open_tab(AiSettingsTab::Voice)))
        };
        let chat = Rc::new(ChatStripPanelWidget::new(ChatPanelDeps {
            doc: Rc::clone(&doc),
            catalog: Rc::clone(&catalog),
            vault: Rc::clone(&vault),
            mcp_runtime: Rc::clone(&mcp_runtime),
            live_mcp: live_mcp_handle,
            config_dir: config_dir.clone(),
            on_doc_mutated: Rc::clone(&on_doc_changed),
            on_open_preferences: Rc::clone(&open_preferences),
            on_open_voice_settings: open_voice_for_chat,
        }));
        *chat_slot.borrow_mut() = Some(Rc::clone(&chat));

        // Mode Stack: Edit | Media | Record
        let mode_stack = gtk4::Stack::new();
        mode_stack.set_hhomogeneous(false);
        mode_stack.set_vhomogeneous(false);
        mode_stack.set_vexpand(true);
        mode_stack.set_hexpand(true);

        // Clean v2.5.0 Empty State CTA (`P1-7`) shown whenever `doc.timeline.clips.is_empty()`
        let cat_init = catalog.borrow().clone();
        let empty_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        empty_wrap.set_hexpand(true);
        empty_wrap.set_vexpand(true);
        let empty_card = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
        empty_card.set_valign(gtk4::Align::Center);
        empty_card.set_halign(gtk4::Align::Center);
        empty_card.set_vexpand(true);
        empty_card.set_margin_start(28);
        empty_card.set_margin_end(28);

        let empty_logo = brand_logo_image(44);
        empty_logo.set_halign(gtk4::Align::Center);
        empty_card.append(&empty_logo);

        let empty_title = gtk4::Label::new(Some(
            &cat_init.t_or("editor.emptyState.title", "No project open"),
        ));
        empty_title.add_css_class("title-2");
        empty_title.set_halign(gtk4::Align::Center);
        app_locale_reg.bind_label(&empty_title, "editor.emptyState.title", "No project open");
        empty_card.append(&empty_title);

        let empty_desc = gtk4::Label::new(Some(&cat_init.t_or(
            "editor.emptyState.description",
            "Start a new project or open an existing one.",
        )));
        empty_desc.add_css_class("openscreen-muted");
        empty_desc.set_wrap(true);
        empty_desc.set_justify(gtk4::Justification::Center);
        app_locale_reg.bind_label(
            &empty_desc,
            "editor.emptyState.description",
            "Start a new project or open an existing one.",
        );
        empty_card.append(&empty_desc);

        let empty_btns = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        empty_btns.set_halign(gtk4::Align::Center);
        empty_btns.set_margin_top(6);

        let empty_rec_btn = gtk4::Button::with_label(
            &cat_init.t_or("editor.emptyState.recordButton", "Record your screen"),
        );
        empty_rec_btn.add_css_class("openscreen-export-btn");
        empty_rec_btn.set_height_request(38);
        app_locale_reg.bind_button(
            &empty_rec_btn,
            "editor.emptyState.recordButton",
            "Record your screen",
        );
        {
            let hdr_slot = Rc::clone(&header_slot);
            empty_rec_btn.connect_clicked(move |_| {
                if let Some(h) = hdr_slot.borrow().as_ref() {
                    h.mode_rec_btn.set_active(true);
                }
            });
        }

        let empty_import_btn = gtk4::Button::with_label(
            &cat_init.t_or("editor.emptyState.importVideoButton", "Import a video"),
        );
        empty_import_btn.add_css_class("openscreen-seg-btn");
        empty_import_btn.set_height_request(38);
        app_locale_reg.bind_button(
            &empty_import_btn,
            "editor.emptyState.importVideoButton",
            "Import a video",
        );
        {
            let imp = Rc::clone(&do_import_video);
            empty_import_btn.connect_clicked(move |_| imp());
        }

        let empty_open_btn = gtk4::Button::with_label(
            &cat_init.t_or("editor.emptyState.loadProjectButton", "Open project"),
        );
        empty_open_btn.add_css_class("openscreen-seg-btn");
        empty_open_btn.set_height_request(38);
        app_locale_reg.bind_button(
            &empty_open_btn,
            "editor.emptyState.loadProjectButton",
            "Open project",
        );
        {
            let opn = Rc::clone(&do_open_project);
            empty_open_btn.connect_clicked(move |_| opn());
        }

        empty_btns.append(&empty_rec_btn);
        empty_btns.append(&empty_import_btn);
        empty_btns.append(&empty_open_btn);
        empty_card.append(&empty_btns);

        let empty_fmt = gtk4::Label::new(Some(&cat_init.t_or(
            "editor.emptyState.supportedFormats",
            "Supported: MP4, MOV, WebM, MKV, AVI, M4V, WMV",
        )));
        empty_fmt.add_css_class("caption");
        empty_fmt.add_css_class("openscreen-muted");
        empty_fmt.set_margin_top(4);
        app_locale_reg.bind_label(
            &empty_fmt,
            "editor.emptyState.supportedFormats",
            "Supported: MP4, MOV, WebM, MKV, AVI, M4V, WMV",
        );
        empty_card.append(&empty_fmt);
        empty_wrap.append(&empty_card);

        let stage_stack = gtk4::Stack::new();
        stage_stack.set_hexpand(true);
        stage_stack.set_vexpand(true);
        stage_stack.set_size_request(320, 180);
        stage_stack.add_named(&stage.root, Some("stage"));
        stage_stack.add_named(&empty_wrap, Some("empty"));
        stage_stack.set_visible_child_name(if doc.borrow().timeline.clips.is_empty() {
            "empty"
        } else {
            "stage"
        });
        *stage_stack_slot.borrow_mut() = Some(stage_stack.clone());

        // Mode 1: Edit workspace (Chat | Stage/Empty | Inspector) + V4Timeline
        let edit_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let chat_split = gtk4::Paned::new(gtk4::Orientation::Horizontal);
        chat_split.add_css_class("openscreen-split");
        chat_split.set_wide_handle(true);
        chat_split.set_vexpand(true);
        chat_split.set_start_child(Some(&chat.root));
        chat_split.set_shrink_start_child(false);
        chat_split.set_shrink_end_child(false);
        chat_split.set_resize_start_child(false);
        let workspace = gtk4::Paned::new(gtk4::Orientation::Horizontal);
        workspace.add_css_class("openscreen-split");
        workspace.set_wide_handle(true);
        workspace.set_hexpand(true);
        workspace.set_start_child(Some(&stage_stack));
        workspace.set_end_child(Some(&inspector.root));
        workspace.set_shrink_start_child(false);
        workspace.set_shrink_end_child(false);
        workspace.set_resize_end_child(false);
        chat_split.set_end_child(Some(&workspace));
        let split = gtk4::Paned::new(gtk4::Orientation::Vertical);
        split.add_css_class("openscreen-split");
        split.set_wide_handle(true);
        split.set_start_child(Some(&chat_split));
        split.set_end_child(Some(&timeline.root));
        split.set_shrink_start_child(false);
        split.set_shrink_end_child(false);
        split.set_resize_end_child(false);
        split.set_position(535);
        edit_vbox.append(&split);
        mode_stack.add_named(&edit_vbox, Some("edit"));

        // Mode 2: Media workspace — searchable video library, Source Detail drawer (metadata,
        // vocabulary, Whisper regeneration, transcript preview), and bottom Arrange Clips strip.
        let media_tab = Rc::new(media::build_media_tab(media::MediaTabDeps {
            window: window.clone(),
            doc: Rc::clone(&doc),
            history: Rc::clone(&history),
            catalog: Rc::clone(&catalog),
            locale_reg: Rc::clone(&app_locale_reg),
            config_dir: config_dir.clone(),
            on_doc_changed: Rc::clone(&on_doc_changed),
            on_import_media: Rc::clone(&do_import_video),
            on_new_recording: {
                let hdr_slot = Rc::clone(&header_slot);
                Rc::new(move || {
                    if let Some(h) = hdr_slot.borrow().as_ref() {
                        h.mode_rec_btn.set_active(true);
                    }
                })
            },
            on_toast: Rc::clone(&show_error_toast),
        }));
        *media_tab_slot.borrow_mut() = Some(Rc::clone(&media_tab));
        mode_stack.add_named(&media_tab.root, Some("media"));

        // Mode 3: Record workspace — v2.5.0 / Windows / macOS visual parity with live camera &
        // 12-segment mic VU equalizer, inline device selectors, 3s countdown, folder picker,
        // T-001 append toggle, and immediate ScreenCast portal launch (`auto_start: true`).
        let record_tab = Rc::new(record::build_record_tab(record::RecordTabDeps {
            window: window.clone(),
            catalog: Rc::clone(&catalog),
            locale_reg: Rc::clone(&app_locale_reg),
            settings: Rc::clone(&settings),
            config_dir: config_dir.clone(),
            on_cancel: {
                let hdr_slot = Rc::clone(&header_slot);
                Rc::new(move || {
                    if let Some(h) = hdr_slot.borrow().as_ref() {
                        h.mode_edit_btn.set_active(true);
                    }
                })
            },
            on_launch_hud: Rc::clone(&on_launch_hud),
        }));
        mode_stack.add_named(&record_tab.root, Some("rec"));
        mode_stack.set_visible_child_name("edit");

        let make_diag_snapshot = {
            let doc_ref = Rc::clone(&doc);
            let path_ref = Rc::clone(&opened_project_path);
            let cfg_dir = config_dir.clone();
            let mcp_ref = Rc::clone(&mcp_runtime);
            let s_ref = Rc::clone(&settings);
            Rc::new(move || {
                let d = doc_ref.borrow();
                let m = mcp_ref.borrow().status().clone();
                let s = s_ref.borrow();
                let acp_cfg = load_acp_config(&cfg_dir);
                DiagnosticsSnapshot {
                    app_version: env!("CARGO_PKG_VERSION").to_string(),
                    onnx_ready: onnx_segmentation_ready(),
                    capture_helper_found: discover_pipewire_helper()
                        .map(|p| p.display().to_string()),
                    ffmpeg_found: resolve_ffmpeg_executable().map(|p| p.display().to_string()),
                    mcp_running: m.running,
                    mcp_port: m.port,
                    mcp_token_present: !m.token.is_empty(),
                    recordings_dir: resolve_effective_recordings_dir(
                        &cfg_dir,
                        s.recordings_dir
                            .as_deref()
                            .or(s.recording_prefs.recordings_dir.as_deref()),
                    )
                    .display()
                    .to_string(),
                    settings_dir: cfg_dir.display().to_string(),
                    llm_provider: acp_cfg
                        .harness_id
                        .unwrap_or_else(|| "acp:unconfigured".to_string()),
                    model_id: acp_cfg.model_id.unwrap_or_default(),
                    allow_agent_edits: acp_cfg.allow_openscreen_edits,
                    tts_provider_idx: 5,
                    tts_voice: s.tts_audio_config.tts_voice.clone(),
                    stt_language: s.tts_audio_config.stt_language.clone(),
                    rec_countdown_sec: s.rec_countdown_sec,
                    project_title: d.project.title.clone(),
                    project_path: path_ref.borrow().as_ref().map(|p| p.display().to_string()),
                    clips: d.timeline.clips.len(),
                    assets: d.assets.len(),
                    zoom_ranges: d.zoom_ranges.len(),
                    annotations: d.annotations.len(),
                    audio_tracks: d.audio_tracks.len(),
                    wallpaper: d
                        .legacy_editor
                        .as_ref()
                        .and_then(|v| v.get("wallpaper"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    captions_enabled: openscreen_core::captions::read_caption_settings(&d).enabled,
                    commit_sha: None,
                    gpu_backend: Some("GTK4 / VAAPI".to_string()),
                }
            })
        };

        let do_save_diagnostics: Rc<dyn Fn()> = {
            let cfg_dir = config_dir.clone();
            let diag_fn = Rc::clone(&make_diag_snapshot);
            Rc::new(move || {
                let bytes = build_diagnostics_zip_from_snapshot(&diag_fn());
                let _ = std::fs::create_dir_all(&cfg_dir);
                let _ = std::fs::write(cfg_dir.join("openscreen-linux-diagnostics.zip"), bytes);
            })
        };

        let title_str = doc.borrow().project.title.clone();
        let header = Rc::new(HeaderBarWidget::new(
            &title_str,
            theme_mode,
            &catalog.borrow(),
            config_dir.clone(),
            HeaderBarCallbacks {
                on_mode_change: {
                    let ms = mode_stack.clone();
                    let rec_tab = Rc::clone(&record_tab);
                    Rc::new(move |mode| {
                        ms.set_visible_child_name(match mode {
                            EditorMode::Media => "media",
                            EditorMode::Edit => "edit",
                            EditorMode::Rec => "rec",
                        });
                        rec_tab.set_active(mode == EditorMode::Rec);
                    })
                },
                on_theme_toggle: {
                    let tok_ref = Rc::clone(&tokens);
                    let css_ref = css_provider.clone();
                    let stg_ref = Rc::clone(&stage);
                    let tl_ref = Rc::clone(&timeline);
                    let aud_ref = Rc::clone(&audio_worker);
                    let set_ref = Rc::clone(&settings);
                    let cfg_ref = config_dir.clone();
                    Rc::new(move |mode| {
                        let next = ThemeTokens::for_mode(mode);
                        *tok_ref.borrow_mut() = next;
                        css_ref.load_from_string(&next.to_gtk_css());
                        {
                            let mut s = set_ref.borrow_mut();
                            s.recording_prefs.ui_theme = Some(
                                match mode {
                                    ThemeMode::Light => "light",
                                    ThemeMode::Dark => "dark",
                                }
                                .to_string(),
                            );
                            let _ = save_persisted_settings(&cfg_ref, &s);
                        }
                        tl_ref.set_play_button_icon(
                            aud_ref.read_heard_state().1,
                            mode == ThemeMode::Dark,
                        );
                        stg_ref.queue_redraw();
                        tl_ref.drawing_area.queue_draw();
                    })
                },
                on_locale_change: {
                    let cat_ref = Rc::clone(&catalog);
                    let rtl_ref = Rc::clone(&rtl_flag);
                    let hdr_slot = Rc::clone(&header_slot);
                    let ch_slot = Rc::clone(&chat_slot);
                    let dirty_ref = Rc::clone(&dirty_flag);
                    let tl_slot = Rc::clone(&timeline_slot);
                    let insp_slot = Rc::clone(&inspector_slot);
                    let reg_ref = Rc::clone(&app_locale_reg);
                    let set_ref = Rc::clone(&settings);
                    let cfg_ref = config_dir.clone();
                    Rc::new(move |code| {
                        let next = LocaleCatalog::load_default(&code);
                        {
                            let mut s = set_ref.borrow_mut();
                            s.recording_prefs.ui_locale = Some(next.locale.clone());
                            let _ = save_persisted_settings(&cfg_ref, &s);
                        }
                        apply_gtk_locale_direction(&next);
                        *rtl_ref.borrow_mut() = false;
                        *cat_ref.borrow_mut() = next.clone();
                        reg_ref.apply(&next);
                        if let Some(i) = insp_slot.borrow().as_ref() {
                            i.apply_locale(&next);
                        }
                        if let Some(h) = hdr_slot.borrow().as_ref() {
                            h.apply_locale(&next, *dirty_ref.borrow());
                        }
                        if let Some(c) = ch_slot.borrow().as_ref() {
                            c.refresh(&next);
                        }
                        if let Some(t) = tl_slot.borrow().as_ref() {
                            t.apply_locale(&next);
                        }
                    })
                },
                on_toggle_chat: {
                    let ch_slot = Rc::clone(&chat_slot);
                    let win_r = window.clone();
                    let hdr_s = Rc::clone(&header_slot);
                    let insp_s = Rc::clone(&inspector_slot);
                    let tl_s = Rc::clone(&timeline_slot);
                    let ws_r = workspace.clone();
                    let sp_r = split.clone();
                    Rc::new(move |open| {
                        if let Some(c) = ch_slot.borrow().as_ref() {
                            c.root.set_visible(open);
                            let w = win_r.width().max(win_r.default_width());
                            let h = win_r.height().max(win_r.default_height());
                            let tr_open = insp_s
                                .borrow()
                                .as_ref()
                                .is_some_and(|i| i.is_transcript_wide_active());
                            let layout = compute_responsive_editor_layout(
                                w,
                                h,
                                open,
                                tr_open,
                                Some(sp_r.position()),
                            );
                            let chat_extra = c.set_responsive_width(layout.chat_width);
                            if let Some(hdr) = hdr_s.borrow().as_ref() {
                                hdr.set_compact(layout.compact_toolbar);
                            }
                            if let Some(tl) = tl_s.borrow().as_ref() {
                                tl.set_compact(layout.compact_toolbar);
                            }
                            if let Some(insp) = insp_s.borrow().as_ref() {
                                insp.set_responsive_bounds(
                                    layout.max_inspector_card_width,
                                    layout.inspector_margin_top,
                                    layout.inspector_margin_bottom,
                                    layout.inspector_margin_end,
                                );
                            }
                            ws_r.set_position((layout.horizontal_split_pos - chat_extra).max(320));
                            sp_r.set_position(layout.vertical_split_pos);
                        }
                    })
                },
                on_rename_project: {
                    let doc_ref = Rc::clone(&doc);
                    let hist_ref = Rc::clone(&history);
                    let ch = Rc::clone(&on_doc_changed);
                    Rc::new(move |new_title: String| {
                        let renamed = {
                            let mut h = hist_ref.borrow_mut();
                            let mut d = doc_ref.borrow_mut();
                            rename_project_with_history(&mut h, &mut d, &new_title)
                        };
                        if renamed {
                            ch();
                        }
                    })
                },
                on_new_project: Rc::clone(&do_new_project),
                on_open_project: Rc::clone(&do_open_project),
                on_open_recordings: {
                    let win_ref = window.clone();
                    let proj_root = projects_root.clone();
                    let cfg_dir = config_dir.clone();
                    let s_ref = Rc::clone(&settings);
                    let doc_ref = Rc::clone(&doc);
                    let cat_ref = Rc::clone(&catalog);
                    let ad_ref = Rc::clone(&active_dialog);
                    let ch = Rc::clone(&on_doc_changed);
                    let load_fn = Rc::clone(&load_project_from_path);
                    let guard = Rc::clone(&guard_unsaved);
                    let diag_fn = Rc::clone(&make_diag_snapshot);
                    let auto_tr_rec = Rc::clone(&maybe_auto_transcribe);
                    Rc::new(move || {
                        if let Some(prev) = ad_ref.borrow_mut().take() {
                            prev.close();
                        }
                        let d_ref = Rc::clone(&doc_ref);
                        let ch_cb = Rc::clone(&ch);
                        let ld_fn = Rc::clone(&load_fn);
                        let guard_r = Rc::clone(&guard);
                        let auto_tr_open_rec = Rc::clone(&auto_tr_rec);
                        let dlg = build_recordings_manager_dialog(
                            RecordingsDialogDeps {
                                projects_root: proj_root.clone(),
                                config_dir: cfg_dir.clone(),
                                settings: Rc::clone(&s_ref),
                                doc: Rc::clone(&doc_ref),
                                on_open_recording: Rc::new(move |path| {
                                    if path.extension().and_then(|e| e.to_str())
                                        == Some("openscreen")
                                    {
                                        let load_inner = Rc::clone(&ld_fn);
                                        guard_r(Rc::new(move || load_inner(path.clone())));
                                        return;
                                    }
                                    let meta = probe_video_metadata(&path);
                                    let rec = FinishedRecording {
                                        screen_path: path,
                                        webcam_path: None,
                                        cursor_sidecar_path: None,
                                        duration_sec: meta
                                            .map(|m| m.duration_sec)
                                            .unwrap_or(5.0)
                                            .max(0.5),
                                        width: meta.map(|m| m.width).unwrap_or(1920),
                                        height: meta.map(|m| m.height).unwrap_or(1080),
                                        fps: meta.map(|m| m.fps).unwrap_or(30.0),
                                        source_label: "Recording".to_string(),
                                        auto_zoom: false,
                                        aec_reference_only: false,
                                        echo_cancellation_pre_enabled: false,
                                    };
                                    let asset_id = {
                                        let mut d = d_ref.borrow_mut();
                                        let clip_id = append_recording_to_document(&mut d, &rec);
                                        d.timeline
                                            .clips
                                            .iter()
                                            .find(|c| c.id == clip_id)
                                            .map(|c| c.asset_id.clone())
                                    };
                                    ch_cb();
                                    if let Some(aid) = asset_id {
                                        auto_tr_open_rec(aid);
                                    }
                                }),
                                diag_snapshot: diag_fn(),
                            },
                            &cat_ref.borrow(),
                        );
                        present_responsive_dialog(&dlg, &win_ref);
                        *ad_ref.borrow_mut() = Some(dlg);
                    })
                },
                on_save: Rc::clone(&do_save),
                on_save_diagnostics: Rc::clone(&do_save_diagnostics),
                on_undo: Rc::clone(&do_undo),
                on_redo: Rc::clone(&do_redo),
                on_export: {
                    let doc_ref = Rc::clone(&doc);
                    let exp_ref = Rc::clone(&export_state);
                    let vault_ref = Rc::clone(&vault);
                    let settings_ref = Rc::clone(&settings);
                    let cfg_dir = config_dir.clone();
                    let comp_ref = Rc::clone(&compositor_worker);
                    let start_clk = Rc::clone(&ensure_frame_clock);
                    let cat_ref = Rc::clone(&catalog);
                    let ad_ref = Rc::clone(&active_dialog);
                    let export_hook = Rc::clone(&on_set_export_active);
                    let parent = window.clone();
                    Rc::new(move || {
                        if doc_ref.borrow().timeline.clips.is_empty() {
                            return;
                        }
                        if let Some(prev) = ad_ref.borrow_mut().take() {
                            prev.close();
                        }
                        exp_ref.borrow_mut().export_credit = settings_ref.borrow().export_credit;
                        let dlg = build_export_dialog_with_sharing(
                            ExportDialogDeps {
                                doc: Rc::clone(&doc_ref),
                                export_state: Rc::clone(&exp_ref),
                                vault: Rc::clone(&vault_ref),
                                on_export_active: Some(Rc::clone(&export_hook)),
                                on_export_credit_changed: Some({
                                    let s_cb = Rc::clone(&settings_ref);
                                    let comp_cb = Rc::clone(&comp_ref);
                                    let clk_cb = Rc::clone(&start_clk);
                                    Rc::new(move |enabled| {
                                        s_cb.borrow_mut().export_credit = enabled;
                                        comp_cb.set_export_credit(enabled);
                                        clk_cb();
                                    })
                                }),
                                config_dir: cfg_dir.clone(),
                            },
                            &cat_ref.borrow(),
                        );
                        present_responsive_dialog(&dlg, &parent);
                        *ad_ref.borrow_mut() = Some(dlg);
                    })
                },
                on_open_preferences: Rc::clone(&open_preferences),
                on_open_shortcuts: {
                    let win_ref = window.clone();
                    let sc_ref = Rc::clone(&shortcuts);
                    let dir_ref = config_dir.clone();
                    let cat_ref = Rc::clone(&catalog);
                    let ad_ref = Rc::clone(&active_dialog);
                    Rc::new(move || {
                        if let Some(prev) = ad_ref.borrow_mut().take() {
                            prev.close();
                        }
                        let dlg = build_shortcuts_dialog(
                            Rc::clone(&sc_ref),
                            dir_ref.clone(),
                            &cat_ref.borrow(),
                        );
                        present_responsive_dialog(&dlg, &win_ref);
                        *ad_ref.borrow_mut() = Some(dlg);
                    })
                },
                on_apply_preset: {
                    let doc_ref = Rc::clone(&doc);
                    let hist_ref = Rc::clone(&history);
                    let ch = Rc::clone(&on_doc_changed);
                    Rc::new(move |style| {
                        {
                            let before = doc_ref.borrow().clone();
                            openscreen_core::annotation_space::refit_after(
                                &mut doc_ref.borrow_mut(),
                                |doc| apply_style_preset_to_doc(doc, &style),
                            );
                            hist_ref.borrow_mut().push_snapshot("Apply preset", before);
                        }
                        ch();
                    })
                },
                get_current_style: {
                    let doc_ref = Rc::clone(&doc);
                    Rc::new(move || extract_style_preset_from_doc(&doc_ref.borrow()))
                },
            },
        ));
        header
            .export_btn
            .set_sensitive(!doc.borrow().timeline.clips.is_empty());
        *header_slot.borrow_mut() = Some(Rc::clone(&header));

        let root_overlay = gtk4::Overlay::new();
        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header.bar);
        toolbar_view.set_content(Some(&mode_stack));
        root_overlay.set_child(Some(&toolbar_view));

        let wordmark_overlay_card = build_wordmark_overlay_card();
        root_overlay.add_overlay(&wordmark_overlay_card);

        let presets_overlay_card = build_presets_overlay_card();
        root_overlay.add_overlay(&presets_overlay_card);
        root_overlay.add_overlay(&modal_scrim);

        toast_overlay.set_child(Some(&root_overlay));
        window.set_content(Some(&toast_overlay));

        // A voice take owns the keyboard, whatever has the focus.
        let take_keys = gtk4::EventControllerKey::new();
        take_keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let held = Rc::new(Cell::new(None));
        let released = Rc::clone(&held);
        take_keys.connect_key_released(move |_, _, _, _| released.set(None));
        let (insp, keys) = (Rc::clone(&inspector), Rc::clone(&shortcuts));
        take_keys.connect_key_pressed(move |_, key, _, state| {
            let repeat = held.replace(Some(key)) == Some(key);
            let down = |mask| state.contains(mask);
            let again = !repeat
                && gdk_key_to_keycode(key).and_then(|code| {
                    keys.borrow().match_key_code(
                        code,
                        down(gdk::ModifierType::CONTROL_MASK),
                        down(gdk::ModifierType::SHIFT_MASK),
                        down(gdk::ModifierType::ALT_MASK),
                    )
                }) == Some(ShortcutActionId::RecordVoiceover);
            if insp.transcript_pane.take_key(key, again) {
                gtk4::glib::Propagation::Stop
            } else {
                gtk4::glib::Propagation::Proceed
            }
        });
        window.add_controller(take_keys);

        // Keyboard shortcuts dispatcher (`ShortcutMap` + Fixed Ctrl+Z/Ctrl+Shift+Z/Ctrl+S)
        // Guarded so typing inside inline title rename, search, or text entries is NEVER hijacked!
        // A click anywhere but on the timeline drops the selected part of a level line. The
        // timeline handles its own clicks.
        {
            let press = gtk4::GestureClick::new();
            press.set_button(0);
            press.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let stretch = Rc::clone(&timeline.level_stretch);
            let area = timeline.drawing_area.clone();
            press.connect_pressed(move |gesture, _, x, y| {
                let on_area = gesture.widget().and_then(|w| w.pick(x, y, gtk4::PickFlags::DEFAULT))
                    .is_some_and(|w| w == *area.upcast_ref::<gtk4::Widget>());
                if !on_area && stretch.take().is_some() {
                    area.queue_draw();
                }
            });
            window.add_controller(press);
        }
        let key_ctrl = gtk4::EventControllerKey::new();
        {
            let win_ref = window.clone();
            let undo_cb = Rc::clone(&do_undo);
            let redo_cb = Rc::clone(&do_redo);
            let save_cb = Rc::clone(&do_save);
            let play_cb = Rc::clone(&do_toggle_play);
            let zoom_cb = Rc::clone(&do_add_zoom);
            let trim_cb = Rc::clone(&do_add_trim);
            let ann_cb = Rc::clone(&do_add_annotation);
            let level_drag = Rc::clone(&timeline.level_drag);
            let level_stretch = Rc::clone(&timeline.level_stretch);
            let sel_marker_ref = Rc::clone(&timeline.selected_marker);
            let timeline_area = timeline.drawing_area.clone();
            let sec_ref = Rc::clone(&timeline_sec);
            let sc_ref = Rc::clone(&shortcuts);
            let open_cb = Rc::clone(&do_open_project);
            let prefs_cb = Rc::clone(&open_preferences);
            let insp_ref = Rc::clone(&inspector);
            let doc_ref = Rc::clone(&doc);
            let hist_ref = Rc::clone(&history);
            let changed_cb = Rc::clone(&on_doc_changed);
            let clipboard: RefCell<Option<CopiedRegion>> = RefCell::new(None);
            key_ctrl.connect_key_pressed(move |_ctrl, keyval, _keycode, state| {
                let ctrl_down = state.contains(gdk::ModifierType::CONTROL_MASK);
                let shift_down = state.contains(gdk::ModifierType::SHIFT_MASK);
                let alt_down = state.contains(gdk::ModifierType::ALT_MASK);
                if ctrl_down && (keyval == gdk::Key::s || keyval == gdk::Key::S) {
                    save_cb();
                    return gtk4::glib::Propagation::Stop;
                }
                if ctrl_down && (keyval == gdk::Key::o || keyval == gdk::Key::O) {
                    open_cb();
                    return gtk4::glib::Propagation::Stop;
                }
                if ctrl_down && !shift_down && !alt_down && keyval == gdk::Key::comma {
                    prefs_cb();
                    return gtk4::glib::Propagation::Stop;
                }
                // Let text inputs own normal typing, Space, Backspace, and their own Ctrl+Z
                if is_text_input_focused(&win_ref) {
                    return gtk4::glib::Propagation::Proceed;
                }
                if ctrl_down && (keyval == gdk::Key::z || keyval == gdk::Key::Z) {
                    if shift_down {
                        redo_cb();
                    } else {
                        undo_cb();
                    }
                    return gtk4::glib::Propagation::Stop;
                }
                if keyval == gdk::Key::Escape {
                    let cleared_drag = level_drag.take().is_some();
                    let cleared_stretch = level_stretch.take().is_some();
                    let cleared_marker = sel_marker_ref.borrow_mut().take().is_some();
                    if cleared_drag || cleared_stretch || cleared_marker {
                        if cleared_marker
                            && matches!(insp_ref.selection(), Some(TimelineSelection::Marker(_)))
                        {
                            insp_ref.show_selection(None);
                        }
                        timeline_area.queue_draw();
                        return gtk4::glib::Propagation::Stop;
                    }
                }
                if matches!(
                    keyval,
                    gdk::Key::Delete | gdk::Key::KP_Delete | gdk::Key::BackSpace
                ) {
                    if let Some(TimelineSelection::Marker(marker_id)) = insp_ref.selection() {
                        let removed = hist_ref
                            .borrow_mut()
                            .apply(
                                &mut doc_ref.borrow_mut(),
                                DocumentCommand::RemoveTimelineMarker { id: marker_id },
                            )
                            .is_ok();
                        if removed {
                            *sel_marker_ref.borrow_mut() = None;
                            insp_ref.show_selection(None);
                            changed_cb();
                            timeline_area.queue_draw();
                            return gtk4::glib::Propagation::Stop;
                        }
                    }
                }
                if let Some(kc) = gdk_key_to_keycode(keyval) {
                    if let Some(action) = sc_ref
                        .borrow()
                        .match_key_code(kc, ctrl_down, shift_down, alt_down)
                    {
                        let t = *sec_ref.borrow();
                        match action {
                            ShortcutActionId::PlayPause => play_cb(),
                            ShortcutActionId::AddZoom => zoom_cb(t),
                            ShortcutActionId::AddAudio => on_tool(Tool::Audio, t),
                            ShortcutActionId::AddSpeed => on_tool(Tool::Speed, t),
                            ShortcutActionId::ChangeLayout => on_tool(Tool::Layout, t),
                            ShortcutActionId::RecordVoiceover => insp_ref.record_voice(),
                            ShortcutActionId::AddTrim => trim_cb(t),
                            ShortcutActionId::AddAnnotation => ann_cb(t),
                            ShortcutActionId::Copy => {
                                let copied = insp_ref.selection().and_then(|sel| {
                                    region_clipboard::copy(&doc_ref.borrow(), &sel.region_id())
                                });
                                let Some((region, _)) = copied else {
                                    return gtk4::glib::Propagation::Proceed;
                                };
                                clipboard.replace(Some(region));
                            }
                            ShortcutActionId::Paste => {
                                let Some(region) = clipboard.borrow().clone() else {
                                    return gtk4::glib::Propagation::Proceed;
                                };
                                let paste = DocumentCommand::PasteRegion {
                                    region: region.clone(),
                                    at_sec: t,
                                };
                                let pasted = hist_ref
                                    .borrow_mut()
                                    .apply(&mut doc_ref.borrow_mut(), paste);
                                if let Some(id) = pasted.ok().and_then(|out| out.created_id) {
                                    changed_cb();
                                    insp_ref.show_selection(Some(&TimelineSelection::pasted(
                                        &region, id,
                                    )));
                                }
                            }
                            _ => return gtk4::glib::Propagation::Proceed,
                        }
                        return gtk4::glib::Propagation::Stop;
                    }
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        window.add_controller(key_ctrl);

        // Schedule an initial vsync drain ONLY when the document actually has clips to decode;
        // once frame 0 arrives (or immediately for empty projects), `GdkFrameClock` rests at 0 Hz!
        if !doc.borrow().timeline.clips.is_empty() {
            ensure_frame_clock();
        }

        // Pause Record tab live camera/mic previews when window hides; resume if shown on Record tab
        {
            let rec_tab_hide = Rc::clone(&record_tab);
            window.connect_hide(move |_| {
                rec_tab_hide.set_active(false);
            });
        }
        {
            let rec_tab_show = Rc::clone(&record_tab);
            let ms_show = mode_stack.clone();
            window.connect_show(move |_| {
                rec_tab_show.set_active(ms_show.visible_child_name().as_deref() == Some("rec"));
            });
        }

        // Guard active recordings (#1785) and unsaved changes on window close, flush
        // `OPENSCREEN_PERF_LOG`, stop vsync clock, and release Record previews
        {
            let force_close = Rc::new(Cell::new(false));
            let perf_close = perf.clone();
            let rec_tab_close = Rc::clone(&record_tab);
            let stop_clk_close = Rc::clone(&stop_frame_clock);
            let dirty_close = Rc::clone(&dirty_flag);
            let doc_close = Rc::clone(&doc);
            let cat_close = Rc::clone(&catalog);
            let ad_close = Rc::clone(&active_dialog);
            let save_close = Rc::clone(&do_save);
            let rec_guard_close = Rc::clone(&recording_quit_guard);
            window.connect_close_request(move |win| {
                if !force_close.get() {
                    if let Some(intercept) = rec_guard_close.borrow().as_ref().cloned() {
                        let force_inner = Rc::clone(&force_close);
                        let rec_inner = Rc::clone(&rec_tab_close);
                        let stop_inner = Rc::clone(&stop_clk_close);
                        let perf_inner = perf_close.clone();
                        let win_weak = win.downgrade();
                        let proceed = Rc::new(move || {
                            force_inner.set(true);
                            stop_inner();
                            rec_inner.set_active(false);
                            perf_inner.flush_now();
                            if let Some(w) = win_weak.upgrade() {
                                w.close();
                            }
                        });
                        if intercept(win.upcast_ref::<gtk4::Widget>(), proceed) {
                            return gtk4::glib::Propagation::Stop;
                        }
                    }
                }
                if !cfg!(test) && !force_close.get() && *dirty_close.borrow() {
                    if let Some(prev) = ad_close.borrow_mut().take() {
                        prev.close();
                    }
                    let title = doc_close.borrow().project.title.clone();
                    let force_inner = Rc::clone(&force_close);
                    let rec_inner = Rc::clone(&rec_tab_close);
                    let stop_inner = Rc::clone(&stop_clk_close);
                    let perf_inner = perf_close.clone();
                    let win_weak = win.downgrade();
                    let dlg = build_unsaved_changes_dialog(
                        &title,
                        &cat_close.borrow(),
                        Rc::clone(&save_close),
                        Rc::new(move || {
                            force_inner.set(true);
                            stop_inner();
                            rec_inner.set_active(false);
                            perf_inner.flush_now();
                            if let Some(w) = win_weak.upgrade() {
                                w.close();
                            }
                        }),
                    );
                    present_responsive_dialog(&dlg, win);
                    *ad_close.borrow_mut() = Some(dlg);
                    return gtk4::glib::Propagation::Stop;
                }
                stop_clk_close();
                rec_tab_close.set_active(false);
                perf_close.flush_now();
                gtk4::glib::Propagation::Proceed
            });
        }

        // Live responsive resize handler: clamp splits, Inspector width, and compact toolbars
        // smoothly whenever the user or WM resizes the window (including 960×680 and 1024×680).
        {
            let hdr_r = Rc::clone(&header);
            let tl_r = Rc::clone(&timeline);
            let ch_r = Rc::clone(&chat);
            let insp_r = Rc::clone(&inspector);
            let ws_r = workspace.clone();
            let sp_r = split.clone();
            let last_size = Rc::new(Cell::new((0_i32, 0_i32)));
            let pending = Rc::new(Cell::new(false));
            type ApplyResponsiveFn = Rc<dyn Fn(&adw::ApplicationWindow, bool)>;
            type ScheduleResponsiveFn = Rc<dyn Fn(&adw::ApplicationWindow)>;
            let apply_for_window: ApplyResponsiveFn = Rc::new(
                move |win: &adw::ApplicationWindow, force_default_split: bool| {
                    let w = if win.width() > 0 {
                        win.width()
                    } else {
                        win.default_width()
                    };
                    let h = if win.height() > 0 {
                        win.height()
                    } else {
                        win.default_height()
                    };
                    if w <= 0 || h <= 0 {
                        return;
                    }
                    if !force_default_split && last_size.get() == (w, h) {
                        return;
                    }
                    last_size.set((w, h));
                    let cur_split = if force_default_split {
                        None
                    } else {
                        Some(sp_r.position())
                    };
                    let layout = compute_responsive_editor_layout(
                        w,
                        h,
                        ch_r.root.get_visible(),
                        insp_r.is_transcript_wide_active(),
                        cur_split,
                    );
                    hdr_r.set_compact(layout.compact_toolbar);
                    tl_r.set_compact(layout.compact_toolbar);
                    let chat_extra = ch_r.set_responsive_width(layout.chat_width);
                    insp_r.set_responsive_bounds(
                        layout.max_inspector_card_width,
                        layout.inspector_margin_top,
                        layout.inspector_margin_bottom,
                        layout.inspector_margin_end,
                    );
                    ws_r.set_position((layout.horizontal_split_pos - chat_extra).max(320));
                    sp_r.set_position(layout.vertical_split_pos);
                },
            );
            let schedule_apply: ScheduleResponsiveFn = {
                let pend = Rc::clone(&pending);
                let apply_fn = Rc::clone(&apply_for_window);
                Rc::new(move |win: &adw::ApplicationWindow| {
                    if pend.replace(true) {
                        return;
                    }
                    let pend_idle = Rc::clone(&pend);
                    let apply_idle = Rc::clone(&apply_fn);
                    let win_weak = win.downgrade();
                    gtk4::glib::idle_add_local_once(move || {
                        pend_idle.set(false);
                        if let Some(w) = win_weak.upgrade() {
                            apply_idle(&w, false);
                        }
                    });
                })
            };

            apply_for_window(&window, true);

            let surface_bound = Rc::new(Cell::new(false));
            {
                let sched = Rc::clone(&schedule_apply);
                let bound = Rc::clone(&surface_bound);
                window.connect_map(move |win| {
                    sched(win);
                    if bound.replace(true) {
                        return;
                    }
                    if let Some(surface) = win.surface() {
                        let s_w = Rc::clone(&sched);
                        let w_weak = win.downgrade();
                        surface.connect_notify_local(Some("width"), move |_, _| {
                            if let Some(w) = w_weak.upgrade() {
                                s_w(&w);
                            }
                        });
                        let s_h = Rc::clone(&sched);
                        let h_weak = win.downgrade();
                        surface.connect_notify_local(Some("height"), move |_, _| {
                            if let Some(w) = h_weak.upgrade() {
                                s_h(&w);
                            }
                        });
                    }
                });
            }
            {
                let sched = Rc::clone(&schedule_apply);
                window.connect_notify_local(Some("default-width"), move |win, _| sched(win));
            }
            {
                let sched = Rc::clone(&schedule_apply);
                window.connect_notify_local(Some("default-height"), move |win, _| sched(win));
            }
        }

        let startup_assets: Vec<String> = {
            let d = doc.borrow();
            let mut seen = std::collections::HashSet::new();
            d.timeline
                .clips
                .iter()
                .filter_map(|c| {
                    if !seen.insert(c.asset_id.clone()) {
                        return None;
                    }
                    let has_tr = d
                        .transcripts
                        .iter()
                        .any(|t| t.asset_id == c.asset_id && !t.words.is_empty());
                    (!has_tr).then(|| c.asset_id.clone())
                })
                .collect()
        };
        if !startup_assets.is_empty() {
            let auto_tr = Rc::clone(&maybe_auto_transcribe);
            let win_weak = window.downgrade();
            gtk4::glib::idle_add_local_once(move || {
                if win_weak.upgrade().is_some_and(|w| w.is_visible()) {
                    for aid in startup_assets {
                        auto_tr(aid);
                    }
                }
            });
        }

        {
            let doc_b = doc.borrow();
            if !doc_b.timeline.clips.is_empty() && super::inspector::doc_has_camera_track(&doc_b) {
                video_worker.request_webcam_preview(&doc_b, 0.0);
                ensure_frame_clock();
            }
        }

        apply_interactive_cursors(&window);

        Rc::new(Self {
            window,
            toast_overlay,
            last_toast_message,
            doc,
            history,
            opened_project_path,
            catalog,
            tokens,
            header,
            stage,
            timeline,
            inspector,
            chat,
            media_tab,
            record_tab,
            workspace_paned: workspace,
            timeline_paned: split,
            mode_stack,
            shortcuts,
            settings,
            vault,
            mcp_runtime,
            audio_worker,
            compositor_worker,
            video_worker,
            perf,
            scrubbing,
            timeline_sec,
            css_provider,
            active_dialog,
            modal_scrim,
            wordmark_overlay_card,
            presets_overlay_card,
            config_dir,
            on_doc_changed,
            on_seek,
            on_toggle_play: do_toggle_play,
            app_locale_reg,
            export_active,
            frame_clock_id,
            _frame_clock_starter: ensure_frame_clock,
            on_set_export_active,
            on_save_diagnostics: do_save_diagnostics,
            maybe_auto_transcribe,
            dirty: dirty_flag,
            on_save: do_save,
            guard_unsaved,
            show_document,
            load_project_path_fn,
            show_error_toast_fn: show_error_toast,
            recording_quit_guard,
            mcp_capture_shared,
            mcp_capture_stop_cb,
        })
    }

    /// Apply a live locale update across the entire Studio window (header, inspector,
    /// transcript, timeline, chat, and media/record tabs) while keeping the timeline LTR.
    pub fn apply_locale(&self, next: &LocaleCatalog) {
        *self.catalog.borrow_mut() = next.clone();
        self.app_locale_reg.apply(next);
        self.inspector.apply_locale(next);
        self.header.apply_locale(next, *self.dirty.borrow());
        self.timeline.apply_locale(next);
        self.chat.refresh(next);
    }

    /// Attach a guard invoked when the user tries to close the editor while recording (#1785).
    pub fn attach_recording_quit_guard(&self, guard: RecordingQuitInterceptor) {
        *self.recording_quit_guard.borrow_mut() = Some(guard);
    }

    /// Attempt to open an `.openscreen` project file; on error, preserves the current project
    /// and displays a localized error toast (PR #1838).
    pub fn load_project_path(&self, path: PathBuf) -> bool {
        (self.load_project_path_fn)(path)
    }

    /// Show a localized project-open error toast without disturbing the open project (PR #1838).
    pub fn show_project_open_error(&self, detail: &str) {
        let heading = self.catalog.borrow().t("editor.project.openFailed");
        let msg = if detail.trim().is_empty() {
            heading
        } else {
            format!("{heading}: {detail}")
        };
        (self.show_error_toast_fn)(&msg);
    }

    /// Attach the HUD stop callback so MCP `stopRecording` can stop an active Linux take.
    pub fn attach_mcp_capture_stop(&self, stop_cb: Rc<dyn Fn()>) {
        *self.mcp_capture_stop_cb.borrow_mut() = Some(stop_cb);
    }

    /// Update the live MCP capture recording indicator when HUD recording starts or cancels.
    pub fn notify_mcp_recording_state(&self, recording: bool) {
        self.mcp_capture_shared.mark_recording(recording);
    }

    /// Notify any MCP `stopRecording` / `waitForRecording` waiter that a take finished.
    pub fn notify_mcp_recording_finished(
        &self,
        project_id: &str,
        rec: &FinishedRecording,
        auto_zooms: usize,
    ) {
        let started_at = self
            .mcp_capture_shared
            .wait_lock
            .lock()
            .ok()
            .and_then(|w| w.started_at_ms)
            .unwrap_or_else(LinuxMcpCaptureShared::unix_millis_now);
        self.mcp_capture_shared.finish(Ok(serde_json::json!({
            "projectId": project_id,
            "videoPath": rec.screen_path.to_string_lossy(),
            "durationSec": rec.duration_sec,
            "recordingStartedAt": started_at,
            "autoZooms": auto_zooms,
            "hasWebcam": rec.webcam_path.is_some(),
            "hasCursorTrack": rec.cursor_sidecar_path.is_some(),
        })));
    }

    /// Consume any project title requested by MCP `stopRecording`.
    pub fn take_mcp_pending_recording_title(&self) -> Option<String> {
        self.mcp_capture_shared.take_pending_title()
    }

    /// False once the user has closed this window.
    pub fn is_open(&self) -> bool {
        self.window.application().is_some()
    }

    /// Replace the open project. Edits still waiting for autosave are written first.
    pub fn open_document(&self, doc: AxcutDocument, path: Option<PathBuf>) {
        self.save_pending_edits();
        (self.show_document)(doc, path);
    }

    pub fn save_pending_edits(&self) {
        if *self.dirty.borrow() {
            (self.on_save)();
        }
    }

    /// Run `next` now, or once the user has answered the unsaved changes dialog.
    pub fn guard_unsaved_changes(&self, next: Rc<dyn Fn()>) {
        if *self.dirty.borrow() {
            self.window.present();
        }
        (self.guard_unsaved)(next);
    }

    pub fn close_active_dialog(&self) {
        if let Some(dlg) = self.active_dialog.borrow_mut().take() {
            dlg.close();
        }
        while let Some(ch) = self.modal_scrim.first_child() {
            self.modal_scrim.remove(&ch);
        }
        self.modal_scrim.set_visible(false);
    }

    pub fn open_edit_clip_modal(
        &self,
        clip_id: String,
        crop_override: Option<(f64, f64, f64, f64, f64, f64)>,
    ) {
        let target_id = if clip_id.trim().is_empty() {
            let Some(first_id) = self
                .doc
                .borrow()
                .timeline
                .clips
                .first()
                .map(|c| c.id.clone())
            else {
                return;
            };
            first_id
        } else {
            clip_id
        };
        self.audio_worker
            .set_playing(false, *self.timeline_sec.borrow());
        self.close_active_dialog();
        let frame = self.stage.latest_frame.borrow().clone();
        let dlg = build_edit_clip_dialog(
            EditClipDialogDeps {
                doc: Rc::clone(&self.doc),
                history: Rc::clone(&self.history),
                clip_id: target_id,
                preview_frame: frame,
                crop_override,
                video_worker: Some(Rc::clone(&self.video_worker)),
                audio_worker: Some(Rc::clone(&self.audio_worker)),
                on_doc_changed: Rc::clone(&self.on_doc_changed),
            },
            &self.catalog.borrow(),
        );
        present_responsive_dialog(&dlg, &self.window);
        *self.active_dialog.borrow_mut() = Some(dlg);
    }

    pub fn save_diagnostics(&self) {
        (self.on_save_diagnostics)();
    }

    pub fn open_shortcuts_modal(&self) {
        self.close_active_dialog();
        let dlg = build_shortcuts_dialog(
            Rc::clone(&self.shortcuts),
            self.config_dir.clone(),
            &self.catalog.borrow(),
        );
        present_responsive_dialog(&dlg, &self.window);
        *self.active_dialog.borrow_mut() = Some(dlg);
    }

    /// Apply responsive split bounds, compact toolbars, and Inspector breathing margins for `(width, height)`.
    pub fn apply_responsive_layout(&self, width: i32, height: i32) -> ResponsiveEditorLayout {
        let layout = compute_responsive_editor_layout(
            width,
            height,
            self.chat.root.get_visible(),
            self.inspector.is_transcript_wide_active(),
            None,
        );
        self.header.set_compact(layout.compact_toolbar);
        self.timeline.set_compact(layout.compact_toolbar);
        let chat_extra = self.chat.set_responsive_width(layout.chat_width);
        self.inspector.set_responsive_bounds(
            layout.max_inspector_card_width,
            layout.inspector_margin_top,
            layout.inspector_margin_bottom,
            layout.inspector_margin_end,
        );
        self.workspace_paned
            .set_position((layout.horizontal_split_pos - chat_extra).max(320));
        self.timeline_paned.set_position(layout.vertical_split_pos);
        layout
    }

    pub fn show_wordmark_overlay(&self, visible: bool) {
        self.wordmark_overlay_card.set_visible(visible);
    }

    pub fn show_presets_overlay(&self, visible: bool) {
        self.presets_overlay_card.set_visible(visible);
    }

    /// **T-001**: Append a finished recording onto this open Studio window's timeline and refresh UI.
    pub fn append_finished_recording(&self, rec: &FinishedRecording) {
        let asset_id = {
            let mut d = self.doc.borrow_mut();
            let clip_id = append_recording_to_document(&mut d, rec);
            d.timeline
                .clips
                .iter()
                .find(|c| c.id == clip_id)
                .map(|c| c.asset_id.clone())
        };
        (self.on_doc_changed)();
        if let Some(aid) = asset_id {
            (self.maybe_auto_transcribe)(aid);
        }
        self.header.mode_edit_btn.set_active(true);
        self.window.present();
    }

    /// Append a finalized recording and persist immediately before quitting (skips auto-transcribe).
    pub fn append_finished_recording_for_quit(&self, rec: &FinishedRecording) {
        {
            let mut d = self.doc.borrow_mut();
            append_recording_to_document(&mut d, rec);
        }
        (self.on_doc_changed)();
        self.save_pending_edits();
    }

    pub fn set_scrubbing(&self, active: bool) {
        *self.scrubbing.borrow_mut() = active;
    }

    pub fn seek_to(&self, sec: f64) {
        (self.on_seek)(sec);
    }

    pub fn toggle_playback(&self) {
        (self.on_toggle_play)();
    }

    /// Suspend or resume live preview playback, `GdkFrameClock` ticks, and async video
    /// decoding while a native export runs (`EXP-P0-1`).
    pub fn set_export_active(&self, active: bool) {
        (self.on_set_export_active)(active);
    }

    pub fn is_export_active(&self) -> bool {
        self.export_active.get() || crate::exporter::is_export_active()
    }

    pub fn is_frame_clock_active(&self) -> bool {
        self.frame_clock_id.borrow().is_some()
    }

    pub fn flush_perf(&self) {
        self.perf.flush_now();
    }
}

fn build_wordmark_overlay_card() -> gtk4::Box {
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    card.add_css_class("openscreen-modal-card");
    card.set_halign(gtk4::Align::Start);
    card.set_valign(gtk4::Align::Start);
    card.set_margin_start(78);
    card.set_margin_top(52);
    card.set_width_request(234);
    card.set_visible(false);

    let inner = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    inner.set_margin_top(10);
    inner.set_margin_bottom(10);
    inner.set_margin_start(12);
    inner.set_margin_end(12);

    let add_item = |box_: &gtk4::Box, icon: VectorIcon, text: &str, trailing: Option<&str>| {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        row.set_height_request(28);
        row.append(&lucide_image(icon, 15, "#64748b", "document-open-symbolic"));
        let l = gtk4::Label::new(Some(text));
        l.set_xalign(0.0);
        l.set_hexpand(true);
        row.append(&l);
        if let Some(tr) = trailing {
            let tl = gtk4::Label::new(Some(tr));
            tl.add_css_class("caption");
            tl.add_css_class("openscreen-muted");
            row.append(&tl);
        }
        box_.append(&row);
    };

    add_item(&inner, VectorIcon::FolderPlus, "New project", None);
    add_item(&inner, VectorIcon::FolderOpen, "Open project", None);
    add_item(&inner, VectorIcon::HardDrive, "Manage recordings", None);
    add_item(&inner, VectorIcon::Save, "Save project", None);
    inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    add_item(&inner, VectorIcon::Settings, "Settings…", Some("Ctrl+,"));
    add_item(&inner, VectorIcon::Keyboard, "Keyboard Shortcuts", None);
    add_item(&inner, VectorIcon::Moon, "Switch to dark theme", None);
    add_item(
        &inner,
        VectorIcon::Languages,
        "Change language",
        Some("English ▾"),
    );
    inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    add_item(&inner, VectorIcon::RefreshCw, "Check for Updates", None);
    add_item(
        &inner,
        VectorIcon::Info,
        "About OpenScreen",
        Some(env!("CARGO_PKG_VERSION")),
    );
    add_item(&inner, VectorIcon::LifeBuoy, "Save Diagnostics", None);
    add_item(&inner, VectorIcon::Star, "Star on GitHub", None);

    card.append(&inner);
    card
}

fn build_presets_overlay_card() -> gtk4::Box {
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    card.add_css_class("openscreen-modal-card");
    card.set_halign(gtk4::Align::End);
    card.set_valign(gtk4::Align::Start);
    card.set_margin_end(264);
    card.set_margin_top(52);
    card.set_width_request(214);
    card.set_visible(false);

    let inner = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    inner.set_margin_top(10);
    inner.set_margin_bottom(10);
    inner.set_margin_start(12);
    inner.set_margin_end(12);

    let hdr = gtk4::Label::new(Some("Style presets"));
    hdr.add_css_class("caption");
    hdr.add_css_class("openscreen-muted");
    hdr.set_xalign(0.0);
    inner.append(&hdr);

    let r0 = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let n0 = gtk4::Label::new(Some("OpenScreen"));
    n0.add_css_class("heading");
    n0.set_hexpand(true);
    n0.set_xalign(0.0);
    let b0 = gtk4::Label::new(Some("Built-in"));
    b0.add_css_class("caption");
    b0.add_css_class("openscreen-muted");
    r0.append(&n0);
    r0.append(&b0);
    inner.append(&r0);

    inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let create_lbl = gtk4::Label::new(Some("Create new preset..."));
    create_lbl.add_css_class("heading");
    create_lbl.set_xalign(0.0);
    inner.append(&create_lbl);

    card.append(&inner);
    card
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_state::V4TimelineModel;
    use crate::widgets::hud::HudWindowWidget;
    use crate::widgets::timeline::snapshot_timeline;
    use openscreen_core::document::{AssetKind, AxcutAsset, AxcutClip, RegionOrigin};
    use openscreen_core::store::next_unique_id;

    #[test]
    fn gtk4_libadwaita_widgets_construct_and_render_under_xvfb() {
        if gtk4::init().is_err() || adw::init().is_err() {
            return;
        }
        let app = adw::Application::builder()
            .application_id("com.getopenscreen.OpenScreen.Test")
            .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
            .build();
        let _ = app.register(gtk4::gio::Cancellable::NONE);
        let projects_root =
            std::env::temp_dir().join(format!("os_gtk_test_{}", next_unique_id("g")));
        let mut doc = create_empty_document("gtk_smoke", "GTK Smoke", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(8.0),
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

        let win = OpenScreenAppWindow::build(&app, Some(doc.clone()), projects_root.clone());
        assert_eq!(win.inspector.facet_buttons.len(), InspectorFacet::ALL.len());
        assert!(win.header.export_btn.is_sensitive());

        // #1847: Cursor size slider accepts 0.5x..=6.0x while keeping default 3.6x.
        let cursor_adj = win.inspector.cursor_size_scale().adjustment();
        assert!((cursor_adj.lower() - 0.5).abs() < 1e-6);
        assert!((cursor_adj.upper() - 6.0).abs() < 1e-6);
        assert!((win.inspector.cursor_size_scale().value() - 3.6).abs() < 1e-6);
        win.inspector.cursor_size_scale().set_value(0.5);
        assert!((win.inspector.cursor_size_scale().value() - 0.5).abs() < 1e-6);

        // Exercise interactive timeline buttons + Undo/Redo under Xvfb
        win.timeline.zoom_btn.emit_clicked();
        assert_eq!(win.doc.borrow().zoom_ranges.len(), 1);
        let zoom_id = win.doc.borrow().zoom_ranges[0].id.clone();
        win.inspector
            .show_selection(Some(&TimelineSelection::Zoom(zoom_id)));
        win.header.undo_btn.emit_clicked();
        assert_eq!(win.doc.borrow().zoom_ranges.len(), 0);
        win.header.redo_btn.emit_clicked();
        assert_eq!(win.doc.borrow().zoom_ranges.len(), 1);

        // Verify Edit Clip selection shows crop controls
        win.inspector
            .show_selection(Some(&TimelineSelection::Clip("c1".into())));
        assert_eq!(win.inspector.selection_label.text(), "Edit clip");

        // Verify Empty project disables Export button and keeps frame clock at 0 Hz idle!
        let empty_win = OpenScreenAppWindow::build(&app, None, projects_root.clone());
        assert!(!empty_win.header.export_btn.is_sensitive());
        assert!(!empty_win.is_frame_clock_active());

        // A new project gets its file on the first save, then autosave keeps it up to date.
        assert!(empty_win.opened_project_path.borrow().is_none());
        empty_win.doc.borrow_mut().project.title = "First save".into();
        (empty_win.on_doc_changed)();
        empty_win.save_pending_edits();
        let file = empty_win.opened_project_path.borrow().clone().unwrap();
        empty_win.doc.borrow_mut().project.title = "Autosaved".into();
        (empty_win.on_doc_changed)();
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while *empty_win.dirty.borrow() && Instant::now() < deadline {
            gtk4::glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(std::fs::read_to_string(&file).unwrap().contains("Autosaved"));

        // Another project replaces this one without losing the edit made just before.
        empty_win.doc.borrow_mut().project.title = "Last edit".into();
        (empty_win.on_doc_changed)();
        let other = create_empty_document("proj_other", "Other", now_iso8601());
        empty_win.open_document(other, Some(projects_root.join("other.openscreen")));
        assert!(std::fs::read_to_string(&file).unwrap().contains("Last edit"));
        assert_eq!(empty_win.doc.borrow().project.title, "Other");
        assert!(!empty_win.history.borrow().can_undo());
        assert!(!*empty_win.dirty.borrow());

        // PR #1838: Opening a corrupt or missing .openscreen file preserves the current project
        // and surfaces a localized error toast.
        let bad_file = projects_root.join("corrupt.openscreen");
        std::fs::write(&bad_file, "{ not valid json").unwrap();
        assert!(!empty_win.load_project_path(bad_file.clone()));
        assert_eq!(empty_win.doc.borrow().project.title, "Other");
        assert_eq!(
            empty_win.opened_project_path.borrow().as_deref(),
            Some(projects_root.join("other.openscreen").as_path())
        );
        let en_toast = empty_win
            .last_toast_message
            .borrow()
            .clone()
            .expect("corrupt project must emit error toast");
        assert!(en_toast.contains("Could not open project"), "got: {en_toast}");

        *empty_win.catalog.borrow_mut() = LocaleCatalog::load("fr", None);
        assert!(!empty_win.load_project_path(projects_root.join("does_not_exist.openscreen")));
        assert_eq!(empty_win.doc.borrow().project.title, "Other");
        let fr_toast = empty_win
            .last_toast_message
            .borrow()
            .clone()
            .expect("missing project must emit localized error toast");
        assert!(
            fr_toast.contains("Impossible d'ouvrir le projet"),
            "got: {fr_toast}"
        );

        // #1785 & #1733: Verify quit-while-recording and Whisper ~266 MB opt-in AdwAlertDialogs
        // build cleanly under Libadwaita 1.5 with localized EN/FR copy.
        let quit_dlg =
            crate::widgets::hud::build_recording_quit_dialog(&LocaleCatalog::load("en", None));
        assert_eq!(
            quit_dlg.heading().as_deref(),
            Some("A recording is in progress. Save before quitting?")
        );
        assert!(quit_dlg.has_response("cancel"));
        assert!(quit_dlg.has_response("discard"));
        assert!(quit_dlg.has_response("save"));
        assert_eq!(quit_dlg.default_response().as_deref(), Some("save"));
        assert_eq!(quit_dlg.close_response().as_str(), "cancel");

        let stt_dlg = build_whisper_download_opt_in_dialog(&LocaleCatalog::load("en", None), true);
        assert!(stt_dlg.body().contains("266 MB"));
        assert!(stt_dlg.has_response("cancel"));
        assert!(stt_dlg.has_response("disable"));
        assert!(stt_dlg.has_response("download"));

        let stt_dlg_fr =
            build_whisper_download_opt_in_dialog(&LocaleCatalog::load("fr", None), false);
        assert!(stt_dlg_fr.body().contains("266 Mo"));
        assert!(stt_dlg_fr.has_response("cancel"));
        assert!(!stt_dlg_fr.has_response("disable"));
        assert!(stt_dlg_fr.has_response("download"));

        // Verify EXP-P0-1 export preview pause suspends playback, video worker, and frame clock!
        win.toggle_playback();
        assert!(win.audio_worker.read_heard_state().1);
        assert!(win.is_frame_clock_active());
        win.set_export_active(true);
        assert!(win.is_export_active());
        assert!(!win.audio_worker.read_heard_state().1);
        assert!(win.compositor_worker.is_export_paused());
        assert!(win.video_worker.is_export_paused());
        assert!(!win.is_frame_clock_active());
        win.set_export_active(false);
        assert!(!win.is_export_active());
        assert!(!win.compositor_worker.is_export_paused());
        assert!(!win.video_worker.is_export_paused());

        // Verify Snapshot rendering of V4Timeline
        let tl_model = V4TimelineModel::build(&doc, 2.0, 800.0, false, 1.0);
        let tok = ThemeTokens::dark();
        let snapshot = snapshot_timeline(&tl_model, &tok, 800.0, 210.0);
        assert!(snapshot.to_node().is_some());

        // Verify Wayland-safe HUD + H/V layout toggle + 1x1 camera reduction
        let hud = HudWindowWidget::new(
            &app,
            &LocaleCatalog::load_default("en"),
            Rc::new(|| {}),
            Rc::new(|_| {}),
        );
        assert!(!hud.is_vertical());
        hud.orient_btn.emit_clicked();
        assert!(hud.is_vertical());
        hud.camera_toggle_btn.set_active(true);
        assert_eq!(hud.policy.borrow().camera_preview_dimensions(), (240, 135));
        hud.hide_btn.emit_clicked();
        assert_eq!(hud.policy.borrow().camera_preview_dimensions(), (1, 1));
        assert!(!hud.window.is_visible());

        assert_record_tab_auto_start_and_hud_handoff(&app);
        crate::ui_parity::assert_linux_ui_spec_parity(&win, &hud);

        let _ = std::fs::remove_dir_all(&projects_root);
    }

    #[test]
    fn record_options_default_and_auto_start_fields() {
        let def = RecordOptions::default();
        assert!(def.append);
        assert!(!def.system_audio);
        assert!(!def.microphone);
        assert!(!def.camera);
        assert!(def.editable_cursor);
        assert!(def.auto_zoom);
        assert_eq!(def.countdown_sec, 0);
        assert!(!def.keystroke_overlay_enabled);
        assert_eq!(def.selected_mic, None);
        assert_eq!(def.selected_camera, None);
        assert_eq!(def.recordings_dir, None);
        assert!(!def.auto_start);

        let custom = RecordOptions {
            append: false,
            system_audio: true,
            microphone: true,
            camera: false,
            editable_cursor: false,
            auto_zoom: false,
            countdown_sec: 3,
            keystroke_overlay_enabled: true,
            selected_mic: Some("mic_dcfix".to_string()),
            selected_camera: Some(PathBuf::from("/dev/video0")),
            recordings_dir: Some(PathBuf::from("/tmp/os-rec")),
            auto_start: true,
        };
        assert!(custom.auto_start);
        assert!(custom.keystroke_overlay_enabled);
        assert_eq!(custom.countdown_sec, 3);
        assert_eq!(custom.selected_mic.as_deref(), Some("mic_dcfix"));
        assert_eq!(
            custom.selected_camera.as_deref(),
            Some(std::path::Path::new("/dev/video0"))
        );
        assert_eq!(
            custom.recordings_dir.as_deref(),
            Some(std::path::Path::new("/tmp/os-rec"))
        );
    }

    #[test]
    fn preview_clock_inputs_enforce_zero_hz_idle_and_export_pause() {
        // Idle -> 0 Hz.
        assert!(!PreviewClockInputs {
            playing: false,
            scrubbing_moved: false,
            decode_pending: false,
            export_active: false,
        }
        .should_continue());

        // Playing, active scrub movement, or pending async decode -> vsync active.
        assert!(PreviewClockInputs {
            playing: true,
            scrubbing_moved: false,
            decode_pending: false,
            export_active: false,
        }
        .should_continue());
        assert!(PreviewClockInputs {
            playing: false,
            scrubbing_moved: true,
            decode_pending: false,
            export_active: false,
        }
        .should_continue());
        assert!(PreviewClockInputs {
            playing: false,
            scrubbing_moved: false,
            decode_pending: true,
            export_active: false,
        }
        .should_continue());

        // Active export unconditionally suspends preview clock (0 Hz) even if other flags are set.
        assert!(!PreviewClockInputs {
            playing: true,
            scrubbing_moved: true,
            decode_pending: true,
            export_active: true,
        }
        .should_continue());
    }

    // Called from `gtk4_libadwaita_widgets_construct_and_render_under_xvfb` so all GTK4/Libadwaita
    // widget creation runs strictly on one OS thread (GTK4 is not thread-safe across cargo test workers).
    fn assert_record_tab_auto_start_and_hud_handoff(app: &adw::Application) {
        let projects_root =
            std::env::temp_dir().join(format!("os_rec_tab_test_{}", next_unique_id("r")));

        let received: Rc<RefCell<Option<RecordOptions>>> = Rc::new(RefCell::new(None));
        let received_cb = Rc::clone(&received);
        let win = OpenScreenAppWindow::build_with_hud_launcher(
            app,
            None,
            projects_root.clone(),
            Rc::new(move |opts| {
                *received_cb.borrow_mut() = Some(opts);
            }),
        );

        // Preview card subtitle & footer hint must never show the misleading "Opens the recording widget" copy
        let preview_sub = win.record_tab.preview_subtitle_label.text().to_string();
        let footer_hint = win.record_tab.footer_hint_label.text().to_string();
        for forbidden in [
            "widget",
            "recording bar",
            "closes this editor",
            "ferme cette fenêtre",
        ] {
            assert!(!preview_sub.to_lowercase().contains(forbidden));
            assert!(!footer_hint.to_lowercase().contains(forbidden));
        }

        win.record_tab.system_audio_btn.set_active(true);
        win.record_tab.countdown_btn.set_active(true);
        win.record_tab.editable_cursor_btn.set_active(false);
        win.record_tab.auto_zoom_btn.set_active(false);
        win.record_tab.add_to_project_btn.set_active(false);
        win.record_tab.start_btn.emit_clicked();

        let opts = received
            .borrow()
            .clone()
            .expect("Start recording must invoke HUD launcher callback");
        assert!(opts.auto_start);
        assert!(opts.system_audio);
        assert_eq!(opts.countdown_sec, 3);
        assert!(!opts.editable_cursor);
        assert!(!opts.auto_zoom);
        assert!(!opts.append);

        let hud = HudWindowWidget::new(
            app,
            &LocaleCatalog::load_default("en"),
            Rc::new(|| {}),
            Rc::new(|_| {}),
        );
        let mut hud_opts = opts.clone();
        hud_opts.selected_mic = Some("mic_dcfix".to_string());
        hud_opts.recordings_dir = Some(projects_root.join("captures"));
        hud.apply_record_options(&hud_opts);
        assert!(hud.sys_audio_btn.is_active());
        assert!(hud.countdown_enabled());
        assert!(!hud.cursor_btn.is_active());
        assert!(!hud.auto_zoom_switch.is_active());
        assert!(!hud.add_to_current_project());
        assert_eq!(hud.selected_mic().as_deref(), Some("mic_dcfix"));
        assert_eq!(
            hud.recordings_dir().as_deref(),
            Some(projects_root.join("captures").as_path())
        );

        // Non-auto-start handoff must restore the HUD cleanly without panicking.
        let mut idle_opts = hud_opts;
        idle_opts.auto_start = false;
        hud.launch_from_record_options(&idle_opts);
        assert!(hud.window.is_visible());

        let _ = std::fs::remove_dir_all(&projects_root);
    }
}
