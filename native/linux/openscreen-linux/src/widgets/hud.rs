//! Wayland-safe floating recording HUD matching v2.5.0 (`01_hud.png`):
//! - Horizontal & Vertical pill layouts with live toggle
//! - Drag handle, Source indicator, System audio, Device Capsule (Mic / Camera / Preview Eye / Gear),
//!   Mint Editable Cursor toggle, Record / Stop+Timer pill, Pause / Restart / Cancel, Open Studio,
//!   Persistent floating Notes window, 18-locale Language popover, Wayland-safe Hide & Quit
//! - Device Settings popover: real PipeWire/PulseAudio mics + live 12-segment Mic VU meter,
//!   real V4L2 cameras + live mirrored 16:9 camera preview, 3s Countdown toggle, Auto-zoom toggle
//! - Floating 3..2..1 Countdown overlay (`Escape` cancels) & floating Camera Preview window
//! - Real `openscreen-pipewire-helper` recording saving real `.openscreen` project + `auto_zoom` + T-001.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use gtk4::gdk;
use gtk4::glib;
use libadwaita as adw;
use openscreen_app::hud_bounds::{
    marquee_ring_sweep_state, CountdownOverlayPhase, CountdownOverlayStateMachine,
    MarqueeRingSample, RecordingKeystrokeSession, RecordingMarkerSession,
    RECORDING_MARQUEE_COLOR_HIGHLIGHT, RECORDING_MARQUEE_COLOR_PRIMARY,
};
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::recordings_store::{default_recordings_dir, low_recording_space_mib};
use openscreen_app::settings_store::{
    default_app_config_dir, load_persisted_settings, sanitize_camera_quality,
    save_persisted_settings,
};

use crate::capture::{
    delete_take, derive_webcam_output_path, discover_pipewire_helper, enumerate_linux_microphones,
    is_portal_cancelled_error, resolve_effective_recordings_dir, unmute_linux_microphone,
    AudioCaptureConfig, AudioInputDevice, CursorCaptureMode, FinishedRecording, LiveMicLevelMeter,
    MicCaptureConfig, NativeLinuxRecordingRequest, PipeWireCaptureProcess, PipeWireHelperEvent,
    SystemAudioConfig, VideoCaptureConfig, WebcamCaptureConfig, X11Source,
};
use crate::desktop::{
    compute_hud_cursor_display_target, current_desktop_supports_taskbar_minimize,
    detect_session_kind, move_and_resize_x11_window, move_x11_window, resolve_monitor_for_point,
    resolve_x11_monitors_and_cursor, DesktopSessionKind, HudWaylandPolicy, HudWindowCommand,
    LinuxKeystrokeMonitor, LiveKeystrokePillOverlay,
};
use crate::i18n::{
    apply_gtk_locale_direction, locale_display_name, locale_short_code, LocaleCatalog,
    LocaleRegistry, SUPPORTED_LOCALES,
};
use crate::icons::{lucide_image, svg_to_texture};
use crate::theme::{apply_interactive_cursors, mark_custom_cursor};
use crate::webcam::{enumerate_v4l2_devices, LiveCameraPreviewStream, WebcamDevice};
use crate::widgets::app::RecordOptions;

// Mutter still composites the closing animation after GTK unmaps the HUD.
// Keep the grant deferred until after the fade, before starting audio or video.
fn capture_delay(session: DesktopSessionKind) -> Duration {
    match session {
        DesktopSessionKind::Wayland => Duration::from_millis(300),
        DesktopSessionKind::X11 | DesktopSessionKind::Headless => Duration::ZERO,
    }
}

/// Callback fired when a real recording finishes and is ready to open or append (T-001).
pub type OnRecordingFinished = Rc<dyn Fn(FinishedRecording, bool)>;
pub type OnQuit = Rc<dyn Fn(Rc<dyn Fn()>)>;
type GuardQuitFn = Rc<dyn Fn(Option<gtk4::Widget>, Rc<dyn Fn()>)>;

/// Action chosen by the user when quitting or closing a window during an active recording (#1785).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingQuitChoice {
    Cancel,
    DiscardAndQuit,
    SaveAndQuit,
}

impl RecordingQuitChoice {
    pub fn from_response(id: &str) -> Self {
        match id {
            "save" => Self::SaveAndQuit,
            "discard" => Self::DiscardAndQuit,
            _ => Self::Cancel,
        }
    }
}

/// Immediate decision made when a quit or window-close request arrives (#1785).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingQuitAction {
    /// No active recording (or quit already confirmed) — close/quit immediately.
    QuitImmediately,
    /// Prompt or save-before-quit already in progress — ignore duplicate request.
    PromptAlreadyOpen,
    /// Active recording detected — present confirmation dialog before quitting.
    PromptUser,
}

/// Next step after the user answers the quit-while-recording confirmation dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingQuitResolution {
    KeepRecording,
    DiscardAndQuit,
    SaveBeforeQuit,
}

/// Outcome after attempting to stop and finalize the recording during Save & Quit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingQuitSaveOutcome {
    ProceedToQuit,
    PromptQuitAnyway,
}

/// Pure coordinator for the quit-while-recording data-loss guard (#1785).
#[derive(Debug, Default)]
pub struct RecordingQuitGuard {
    prompt_open: bool,
    saving: bool,
    confirmed: bool,
}

impl RecordingQuitGuard {
    pub fn request_quit(&mut self, recording_active: bool) -> RecordingQuitAction {
        if self.saving || self.prompt_open {
            return RecordingQuitAction::PromptAlreadyOpen;
        }
        if self.confirmed || !recording_active {
            return RecordingQuitAction::QuitImmediately;
        }
        self.prompt_open = true;
        RecordingQuitAction::PromptUser
    }

    pub fn resolve_choice(&mut self, choice: RecordingQuitChoice) -> RecordingQuitResolution {
        self.prompt_open = false;
        match choice {
            RecordingQuitChoice::Cancel => RecordingQuitResolution::KeepRecording,
            RecordingQuitChoice::DiscardAndQuit => {
                self.confirmed = true;
                RecordingQuitResolution::DiscardAndQuit
            }
            RecordingQuitChoice::SaveAndQuit => {
                self.saving = true;
                RecordingQuitResolution::SaveBeforeQuit
            }
        }
    }

    pub fn finish_save(&mut self, saved_ok: bool) -> RecordingQuitSaveOutcome {
        self.saving = false;
        if saved_ok {
            self.confirmed = true;
            RecordingQuitSaveOutcome::ProceedToQuit
        } else {
            self.prompt_open = true;
            RecordingQuitSaveOutcome::PromptQuitAnyway
        }
    }

    pub fn resolve_save_failure(&mut self, quit_anyway: bool) -> bool {
        self.prompt_open = false;
        if quit_anyway {
            self.confirmed = true;
            true
        } else {
            false
        }
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    pub fn is_prompt_open(&self) -> bool {
        self.prompt_open
    }

    pub fn reset(&mut self) {
        self.prompt_open = false;
        self.saving = false;
        self.confirmed = false;
    }
}

/// Build the Libadwaita confirmation dialog shown when quitting/closing during a live recording (#1785).
pub fn build_recording_quit_dialog(catalog: &LocaleCatalog) -> adw::AlertDialog {
    let heading = catalog.t("dialogs.recording.quitTitle");
    let body = catalog.t("dialogs.recording.quitDetail");
    let cancel = catalog.t("common.actions.cancel");
    let discard = catalog.t("dialogs.recording.discardAndQuit");
    let save = catalog.t("dialogs.recording.saveAndQuit");
    let dlg = adw::AlertDialog::new(Some(&heading), Some(&body));
    dlg.add_responses(&[
        ("cancel", &cancel),
        ("discard", &discard),
        ("save", &save),
    ]);
    dlg.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
    dlg.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dlg.set_default_response(Some("save"));
    dlg.set_close_response("cancel");
    dlg
}

/// Build the dialog shown before Restart deletes the current take.
pub fn build_recording_restart_dialog(catalog: &LocaleCatalog) -> adw::AlertDialog {
    let heading = catalog.t("dialogs.recording.restartTitle");
    let body = catalog.t("dialogs.recording.restartDetail");
    let keep = catalog.t("dialogs.recording.restartKeep");
    let restart = catalog.t("dialogs.recording.restartConfirm");
    let dlg = adw::AlertDialog::new(Some(&heading), Some(&body));
    dlg.add_responses(&[("keep", &keep), ("restart", &restart)]);
    dlg.set_response_appearance("restart", adw::ResponseAppearance::Destructive);
    dlg.set_default_response(Some("keep"));
    dlg.set_close_response("keep");
    dlg
}

/// Build the fallback dialog shown if saving the take fails during Save & Quit (#1785).
pub fn build_recording_quit_save_failed_dialog(
    catalog: &LocaleCatalog,
    err: &str,
) -> adw::AlertDialog {
    let heading = catalog.t("dialogs.recording.quitSaveFailedTitle");
    let detail = format!(
        "{}\n\n{err}",
        catalog.t("dialogs.recording.quitSaveFailedDetail")
    );
    let cancel = catalog.t("common.actions.cancel");
    let quit_anyway = catalog.t("dialogs.recording.quitAnyway");
    let dlg = adw::AlertDialog::new(Some(&heading), Some(&detail));
    dlg.add_responses(&[("cancel", &cancel), ("quit", &quit_anyway)]);
    dlg.set_response_appearance("quit", adw::ResponseAppearance::Destructive);
    dlg.set_default_response(Some("cancel"));
    dlg.set_close_response("cancel");
    dlg
}

pub struct HudOptions {
    pub config_dir: PathBuf,
    pub add_to_current_project: bool,
    pub on_open_studio: Rc<dyn Fn()>,
    pub on_toggle_record: Rc<dyn Fn(bool)>,
    pub on_recording_finished: OnRecordingFinished,
    pub on_locale_changed: Rc<dyn Fn(String)>,
    pub on_update_ready: Rc<dyn Fn(openscreen_app::updater::PreparedUpdate)>,
    /// Gets what closes the HUD, to run once nothing keeps the app open.
    pub on_quit: OnQuit,
}

const CAMERA_BUBBLE_SIZES: [(i32, i32); 4] = [(176, 99), (240, 135), (320, 180), (400, 225)];
const DEFAULT_CAMERA_BUBBLE_SIZE_IDX: usize = 1;

/// Canonical countdown overlay geometry (centered circular progress ring + safe outer margin
/// so drop shadow and ring stroke are never clipped at window edges).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CountdownOverlayGeometry {
    pub panel_w: i32,
    pub panel_h: i32,
    pub ring_center_x: f64,
    pub ring_center_y: f64,
    pub ring_radius: f64,
    pub ring_line_width: f64,
    pub outer_margin: f64,
}

impl CountdownOverlayGeometry {
    pub const DEFAULT: Self = Self {
        panel_w: 240,
        panel_h: 256,
        ring_center_x: 120.0,
        ring_center_y: 110.0,
        ring_radius: 74.0,
        ring_line_width: 5.0,
        outer_margin: 28.0,
    };
}

fn camera_quality_to_index(raw: &str) -> u32 {
    match sanitize_camera_quality(raw).as_str() {
        "1080p" => 0,
        "1440p" => 1,
        _ => 2,
    }
}

fn camera_quality_from_index(idx: u32) -> &'static str {
    match idx {
        0 => "1080p",
        1 => "1440p",
        _ => "2160p",
    }
}

fn hud_svg_image(svg: &str, size_px: i32, fallback_icon_name: &str) -> gtk4::Image {
    let img = if let Some(tex) = svg_to_texture(svg) {
        gtk4::Image::from_paintable(Some(&tex))
    } else {
        gtk4::Image::from_icon_name(fallback_icon_name)
    };
    img.set_pixel_size(size_px);
    img.set_size_request(size_px, size_px);
    img.set_halign(gtk4::Align::Center);
    img.set_valign(gtk4::Align::Center);
    img
}

/// Exact 6-dot grip handle matching v2.5 `RxDragHandleDots2`, Windows `hud_gpu.rs`, and macOS.
fn hud_drag_handle_image(size_px: i32, color_hex: &str) -> gtk4::Image {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size_px}" height="{size_px}" viewBox="0 0 24 24" fill="{color_hex}">
<circle cx="9" cy="6" r="1.6"/>
<circle cx="15" cy="6" r="1.6"/>
<circle cx="9" cy="12" r="1.6"/>
<circle cx="15" cy="12" r="1.6"/>
<circle cx="9" cy="18" r="1.6"/>
<circle cx="15" cy="18" r="1.6"/>
</svg>"#
    );
    hud_svg_image(&svg, size_px, "view-grid-symbolic")
}

/// Exact v2.5 `OrientationIcon` (`src/components/launch/HudIcons.tsx:46-68`).
fn hud_orientation_image(vertical: bool, size_px: i32, color_hex: &str) -> gtk4::Image {
    let body = if vertical {
        r#"<rect x="3" y="7" width="18" height="10" rx="3"/><path d="M12 7v10"/>"#
    } else {
        r#"<rect x="7" y="3" width="10" height="18" rx="3"/><path d="M7 12h10"/>"#
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size_px}" height="{size_px}" viewBox="0 0 24 24" fill="none" stroke="{color_hex}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    );
    hud_svg_image(&svg, size_px, "object-rotate-right-symbolic")
}

/// Pure SSOT guard coordinating recording start / restart exclusivity and one-shot
/// Hyprland ScreenCast restore-token replay (#1406).
///
/// Restart clears `recording` before the next take begins waiting on the portal;
/// without this guard a Record press in that window spawns overlapping capture
/// helpers that stall behind `xdg-desktop-portal-hyprland`'s picker.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RecordingStartGuard {
    restarting: bool,
    countdown_active: bool,
    recording_active: bool,
    capture_in_flight: bool,
    pending_restart_restore_token: Option<String>,
}

impl RecordingStartGuard {
    /// Returns `true` only when idle with no restart, countdown, or capture in flight.
    pub fn can_start_fresh(&self) -> bool {
        !self.restarting
            && !self.countdown_active
            && !self.recording_active
            && !self.capture_in_flight
    }

    pub fn is_restarting(&self) -> bool {
        self.restarting
    }

    /// Enter Restart transition. Returns `false` if a restart is already in flight.
    /// Retains `restore_token` in memory ONLY when `persist_for_hyprland` is `true`.
    pub fn begin_restart(
        &mut self,
        restore_token: Option<String>,
        persist_for_hyprland: bool,
    ) -> bool {
        if self.restarting {
            return false;
        }
        self.restarting = true;
        self.recording_active = false;
        self.capture_in_flight = false;
        self.countdown_active = false;
        self.pending_restart_restore_token = if persist_for_hyprland {
            restore_token.filter(|t| !t.trim().is_empty())
        } else {
            None
        };
        true
    }

    /// Spend the in-memory restore token. Always clears it so a fresh recording never
    /// silently replays a previous source; returns `Some(token)` only for `is_restart == true`.
    pub fn consume_restore_token(&mut self, is_restart: bool) -> Option<String> {
        let token = self.pending_restart_restore_token.take();
        if is_restart {
            token
        } else {
            None
        }
    }

    pub fn mark_capture_spawned(&mut self) {
        self.capture_in_flight = true;
        self.countdown_active = true;
    }

    pub fn mark_recording_started(&mut self) {
        self.restarting = false;
        self.countdown_active = false;
        self.recording_active = true;
        self.capture_in_flight = true;
    }

    pub fn mark_idle(&mut self) {
        self.restarting = false;
        self.countdown_active = false;
        self.recording_active = false;
        self.capture_in_flight = false;
    }
}

struct HudRuntimeState {
    vertical: bool,
    is_dragging: bool,
    system_audio: bool,
    mic_enabled: bool,
    selected_mic: Option<String>,
    selected_camera: Option<PathBuf>,
    camera_quality: String,
    camera_preview_visible: bool,
    camera_bubble_size_idx: usize,
    editable_cursor: bool,
    countdown_enabled: bool,
    auto_zoom: bool,
    keystroke_overlay_enabled: bool,
    echo_cancellation: bool,
    add_to_current_project: bool,
    recordings_dir: Option<PathBuf>,
    locale: String,
    capture: Option<PipeWireCaptureProcess>,
    start_guard: RecordingStartGuard,
    countdown_active: bool,
    countdown_progress: f64,
    countdown_sm: CountdownOverlayStateMachine,
    marquee_started_at: Option<Instant>,
    marker_session: RecordingMarkerSession,
    saving_recording: bool,
    pause_in_flight: bool,
    keystroke_session: RecordingKeystrokeSession,
    keystroke_monitor: Option<LinuxKeystrokeMonitor>,
    popover_open: bool,
    popover_poll_source: Option<glib::SourceId>,
    mic_meter: Option<LiveMicLevelMeter>,
    mic_level: f32,
    cam_stream: Option<LiveCameraPreviewStream>,
}

/// Cross-Linux cleanup: immediately stop polling and release both the PipeWire/PulseAudio
/// microphone VU meter and the V4L2 camera preview stream when Device Settings closes or hides.
fn release_device_settings_streams(st: &mut HudRuntimeState) {
    st.popover_open = false;
    if let Some(id) = st.popover_poll_source.take() {
        id.remove();
    }
    st.mic_meter = None;
    st.mic_level = 0.0;
    st.cam_stream = None;
}

/// Re-entrancy-safe stream release for GTK `hide` / `closed` signals: if `runtime` is already
/// mutably borrowed by an outer call (e.g. recording start hiding the HUD), defer cleanup onto
/// the next GLib idle turn instead of panicking with `RefCell already borrowed`.
fn release_device_settings_streams_safe<F>(
    rt_ref: &Rc<RefCell<HudRuntimeState>>,
    on_released: F,
) where
    F: Fn() + 'static,
{
    release_device_settings_streams_with_scheduler(
        rt_ref,
        |task| {
            glib::idle_add_local_once(task);
        },
        on_released,
    );
}

fn release_device_settings_streams_with_scheduler<S, F>(
    rt_ref: &Rc<RefCell<HudRuntimeState>>,
    schedule_idle: S,
    on_released: F,
) where
    S: FnOnce(Box<dyn FnOnce()>),
    F: Fn() + 'static,
{
    match rt_ref.try_borrow_mut() {
        Ok(mut st) => {
            release_device_settings_streams(&mut st);
            drop(st);
            on_released();
        }
        Err(_) => {
            let rt_idle = Rc::clone(rt_ref);
            schedule_idle(Box::new(move || {
                if let Ok(mut st) = rt_idle.try_borrow_mut() {
                    release_device_settings_streams(&mut st);
                }
                on_released();
            }));
        }
    }
}

fn measure_hyprland_size(widget: &impl IsA<gtk4::Widget>) -> crate::hyprland::Size {
    let (_, nat_w, _, _) = widget.measure(gtk4::Orientation::Horizontal, -1);
    let (_, nat_h, _, _) = widget.measure(gtk4::Orientation::Vertical, -1);
    let w = widget.width().max(nat_w).max(40);
    let h = widget.height().max(nat_h).max(40);
    crate::hyprland::Size {
        width: w,
        height: h,
    }
}

fn spawn_hyprland_bar_placement(bar_size: crate::hyprland::Size, also_place_panel: bool) {
    if !crate::hyprland::runs_under_hyprland() {
        return;
    }
    std::thread::spawn(move || {
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(40));
            if crate::hyprland::place_hud_bar_env(bar_size) {
                if also_place_panel {
                    let _ = crate::hyprland::place_hud_panel_env(bar_size);
                }
                return;
            }
        }
    });
}

fn spawn_hyprland_panel_placement(bar_size: crate::hyprland::Size) {
    if !crate::hyprland::runs_under_hyprland() {
        return;
    }
    std::thread::spawn(move || {
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(40));
            if crate::hyprland::place_hud_panel_env(bar_size) {
                return;
            }
        }
    });
}

pub struct HudWindowWidget {
    pub window: gtk4::Window,
    pub bar_box: gtk4::Box,
    pub policy: Rc<RefCell<HudWaylandPolicy>>,
    pub orient_btn: gtk4::Button,
    pub source_btn: gtk4::Button,
    pub sys_audio_btn: gtk4::ToggleButton,
    pub auto_zoom_switch: gtk4::Switch,
    pub echo_cancellation_switch: gtk4::Switch,
    pub countdown_switch: gtk4::Switch,
    pub keystrokes_switch: gtk4::Switch,
    pub rec_dir_label: gtk4::Label,
    pub mic_btn: gtk4::ToggleButton,
    pub mic_vu_area: gtk4::DrawingArea,
    pub cam_quality_row: gtk4::Box,
    pub cam_quality_dropdown: gtk4::DropDown,
    pub popover_cam_area: gtk4::DrawingArea,
    pub check_updates_btn: gtk4::Button,
    pub camera_toggle_btn: gtk4::ToggleButton,
    pub cam_eye_btn: gtk4::ToggleButton,
    pub settings_btn: gtk4::MenuButton,
    pub cursor_btn: gtk4::ToggleButton,
    pub record_btn: gtk4::Button,
    pub record_label: gtk4::Label,
    pub pause_btn: gtk4::Button,
    pub marker_btn: gtk4::Button,
    pub marker_badge_label: gtk4::Label,
    pub restart_btn: gtk4::Button,
    /// The question Restart is waiting on, while it is open.
    pub restart_prompt: Rc<RefCell<Option<adw::AlertDialog>>>,
    pub cancel_btn: gtk4::Button,
    pub studio_btn: gtk4::Button,
    pub notes_btn: gtk4::Button,
    pub lang_btn: gtk4::MenuButton,
    pub hide_btn: gtk4::Button,
    pub quit_btn: gtk4::Button,
    pub camera_preview: gtk4::DrawingArea,
    pub floating_camera_win: gtk4::Window,
    pub cam_bubble_controls: gtk4::Box,
    pub cam_bubble_smaller_btn: gtk4::Button,
    pub cam_bubble_larger_btn: gtk4::Button,
    pub cam_bubble_close_btn: gtk4::Button,
    pub countdown_win: gtk4::Window,
    pub countdown_label: gtk4::Label,
    pub live_keystroke_pill: Rc<LiveKeystrokePillOverlay>,
    pub notes_win: gtk4::Window,
    pub notes_toolbar: gtk4::Box,
    pub notes_play_btn: gtk4::ToggleButton,
    pub notes_mirror_btn: gtk4::ToggleButton,
    pub notes_scroll: gtk4::ScrolledWindow,
    pub prepared_update: Rc<RefCell<Option<openscreen_app::updater::PreparedUpdate>>>,
    pub status_notice: gtk4::Label,
    mic_dropdown: gtk4::DropDown,
    cam_dropdown: gtk4::DropDown,
    real_mics: Vec<AudioInputDevice>,
    real_cams: Vec<WebcamDevice>,
    config_dir: PathBuf,
    begin_recording: Rc<dyn Fn(bool)>,
    settings_panel_win: Option<gtk4::Window>,
    stop_recording_fn: Rc<dyn Fn() -> bool>,
    toggle_pause_fn: Rc<dyn Fn() -> Option<bool>>,
    add_marker_fn: Rc<dyn Fn() -> Option<usize>>,
    runtime: Rc<RefCell<HudRuntimeState>>,
    hud_catalog: Rc<RefCell<LocaleCatalog>>,
    locale_reg: Rc<LocaleRegistry>,
    lang_code_lbl: gtk4::Label,
    lang_checks: Rc<Vec<(&'static str, gtk4::Label, gtk4::Button)>>,
    quit_guard: Rc<RefCell<RecordingQuitGuard>>,
    close_hud_fn: Rc<dyn Fn()>,
    guard_quit_fn: GuardQuitFn,
    on_quit_cb: OnQuit,
}

impl HudWindowWidget {
    /// Convenience constructor preserving legacy call sites & unit tests.
    pub fn new(
        app: &impl IsA<gtk4::Application>,
        catalog: &LocaleCatalog,
        on_open_studio: Rc<dyn Fn()>,
        on_toggle_record: Rc<dyn Fn(bool)>,
    ) -> Self {
        Self::build(
            app,
            catalog,
            HudOptions {
                config_dir: default_app_config_dir(),
                add_to_current_project: false,
                on_open_studio,
                on_toggle_record,
                on_recording_finished: Rc::new(|_, _| {}),
                on_locale_changed: Rc::new(|_| {}),
                on_update_ready: Rc::new(|_| {}),
                on_quit: Rc::new(|close_hud| close_hud()),
            },
        )
    }

    pub fn build(
        app: &impl IsA<gtk4::Application>,
        catalog: &LocaleCatalog,
        opts: HudOptions,
    ) -> Self {
        let persisted = load_persisted_settings(&opts.config_dir);
        let initial_countdown =
            persisted.rec_countdown_sec >= 3 || persisted.recording_prefs.countdown_sec >= 3;
        let initial_rec_dir = persisted
            .recordings_dir
            .clone()
            .or_else(|| persisted.recording_prefs.recordings_dir.clone())
            .map(PathBuf::from);
        let initial_cam_quality =
            sanitize_camera_quality(&persisted.recording_prefs.camera_quality);
        let initial_keystrokes = persisted.recording_prefs.keystroke_overlay_enabled;
        let hud_install_channel = openscreen_app::updater::probe_install_channel();
        let real_mics = enumerate_linux_microphones();
        let real_cams = enumerate_v4l2_devices();

        let runtime = Rc::new(RefCell::new(HudRuntimeState {
            vertical: false,
            is_dragging: false,
            system_audio: false,
            mic_enabled: false,
            selected_mic: real_mics.first().map(|m| m.node_name.clone()),
            selected_camera: real_cams.first().map(|c| c.path.clone()),
            camera_quality: initial_cam_quality.clone(),
            camera_preview_visible: false,
            camera_bubble_size_idx: DEFAULT_CAMERA_BUBBLE_SIZE_IDX,
            editable_cursor: true,
            countdown_enabled: initial_countdown,
            auto_zoom: true,
            keystroke_overlay_enabled: initial_keystrokes,
            echo_cancellation: persisted.recording_prefs.echo_cancellation,
            add_to_current_project: opts.add_to_current_project,
            recordings_dir: initial_rec_dir.clone(),
            locale: catalog.locale.clone(),
            capture: None,
            start_guard: RecordingStartGuard::default(),
            countdown_active: false,
            countdown_progress: 1.0,
            countdown_sm: CountdownOverlayStateMachine::default(),
            marquee_started_at: None,
            marker_session: RecordingMarkerSession::new(),
            saving_recording: false,
            pause_in_flight: false,
            keystroke_session: RecordingKeystrokeSession::new(),
            keystroke_monitor: None,
            popover_open: false,
            popover_poll_source: None,
            mic_meter: None,
            mic_level: 0.0,
            cam_stream: None,
        }));
        let live_keystroke_pill = Rc::new(LiveKeystrokePillOverlay::new(app));
        let hud_catalog = Rc::new(RefCell::new(catalog.clone()));
        let locale_reg = Rc::new(LocaleRegistry::new());

        let hyprland_active = crate::hyprland::runs_under_hyprland();
        let hud_title = if hyprland_active {
            crate::hyprland::HUD_BAR_TITLE
        } else {
            "OpenScreen"
        };
        let window = gtk4::Window::builder()
            .application(app)
            .title(hud_title)
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("openscreen-hud-window");
        crate::theme::ensure_high_contrast_theme_sync();

        let policy = Rc::new(RefCell::new(HudWaylandPolicy::new(detect_session_kind())));

        let outer_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let outer_margin = if hyprland_active { 0 } else { 6 };
        outer_vbox.set_margin_top(outer_margin);
        outer_vbox.set_margin_bottom(outer_margin);
        outer_vbox.set_margin_start(outer_margin);
        outer_vbox.set_margin_end(outer_margin);

        let status_notice = gtk4::Label::new(None);
        status_notice.add_css_class("osd");
        status_notice.add_css_class("openscreen-overlay-badge");
        status_notice.set_visible(false);
        outer_vbox.append(&status_notice);

        let bar_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        bar_box.add_css_class("osd");
        bar_box.add_css_class("openscreen-hud-bar");
        if hyprland_active {
            bar_box.add_css_class("openscreen-hud-framed");
        }

        // 1. Drag handle (6 dots matching v2.5 HudIcons.tsx)
        let drag_handle = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        drag_handle.append(&hud_drag_handle_image(16, "#64748b"));
        drag_handle.set_size_request(24, 24);
        drag_handle.set_halign(gtk4::Align::Center);
        drag_handle.set_valign(gtk4::Align::Center);
        drag_handle.set_margin_start(4);
        drag_handle.set_margin_end(2);
        drag_handle.set_tooltip_text(Some(&catalog.t_or("launch.tooltips.dragBar", "Drag HUD bar")));
        locale_reg.bind_tooltip(&drag_handle, "launch.tooltips.dragBar", "Drag HUD bar");
        mark_custom_cursor(&drag_handle);
        drag_handle.set_cursor_from_name(Some("grab"));
        let drag_click = gtk4::GestureClick::new();
        {
            let win_ref = window.clone();
            let handle_ref = drag_handle.clone();
            let rt_drag = Rc::clone(&runtime);
            drag_click.connect_pressed(move |gesture, _n, x, y| {
                rt_drag.borrow_mut().is_dragging = true;
                if let (Some(surface), Some(device)) = (
                    win_ref.surface().and_downcast::<gdk::Toplevel>(),
                    gesture.current_event_device(),
                ) {
                    let ts = gesture.current_event_time();
                    let (sx, sy) = handle_ref
                        .compute_point(&win_ref, &gtk4::graphene::Point::new(x as f32, y as f32))
                        .map(|pt| (f64::from(pt.x()), f64::from(pt.y())))
                        .unwrap_or((x, y));
                    surface.begin_move(&device, 1, sx, sy, ts);
                }
            });
            let rt_rel = Rc::clone(&runtime);
            drag_click.connect_released(move |_, _, _, _| {
                rt_rel.borrow_mut().is_dragging = false;
            });
            let rt_stop = Rc::clone(&runtime);
            drag_click.connect_stopped(move |_| {
                rt_stop.borrow_mut().is_dragging = false;
            });
            let rt_cancel = Rc::clone(&runtime);
            drag_click.connect_cancel(move |_, _| {
                rt_cancel.borrow_mut().is_dragging = false;
            });
        }
        drag_handle.add_controller(drag_click);

        // 2. Orientation toggle (H / V — exact v2.5 OrientationIcon)
        let orient_btn = gtk4::Button::new();
        orient_btn.set_child(Some(&hud_orientation_image(false, 16, "#828c99")));
        orient_btn.add_css_class("openscreen-hud-btn");
        orient_btn.set_tooltip_text(Some(
            &catalog.t_or("launch.tooltips.useVerticalTray", "Switch to vertical bar"),
        ));
        {
            let ob = orient_btn.downgrade();
            let rt_o = Rc::clone(&runtime);
            locale_reg.bind_custom(move |cat| {
                if let Some(b) = ob.upgrade() {
                    let vert = rt_o.borrow().vertical;
                    let tip = if vert {
                        cat.t_or("launch.tooltips.useHorizontalTray", "Switch to horizontal bar")
                    } else {
                        cat.t_or("launch.tooltips.useVerticalTray", "Switch to vertical bar")
                    };
                    b.set_tooltip_text(Some(&tip));
                }
            });
        }

        // 3. Source indicator ("Screen" — on Linux Wayland, ScreenCast portal opens on record)
        let source_btn = gtk4::Button::new();
        source_btn.add_css_class("openscreen-hud-pill-btn");
        source_btn.set_margin_start(6);
        source_btn.set_margin_end(6);
        let source_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        source_inner.append(&lucide_image(
            VectorIcon::Monitor,
            16,
            "#f5f7fa",
            "video-display-symbolic",
        ));
        let source_lbl = gtk4::Label::new(Some(
            &catalog.t_or("launch.sourceSelector.defaultSourceName", "Screen"),
        ));
        source_lbl.add_css_class("heading");
        locale_reg.bind_label(
            &source_lbl,
            "launch.sourceSelector.defaultSourceName",
            "Screen",
        );
        source_inner.append(&source_lbl);
        source_btn.set_child(Some(&source_inner));
        let x11 = detect_session_kind() == DesktopSessionKind::X11;
        // On Linux, the HUD omits the inert Source button (Wayland uses the ScreenCast portal on record;
        // X11 captures the monitor containing the HUD without a pre-record picker).
        source_btn.set_visible(false);
        source_btn.set_tooltip_text(Some(&catalog.t_or(
            "launch.tooltips.changeSource",
            "Choose another screen or window",
        )));
        locale_reg.bind_tooltip(
            &source_btn,
            "launch.tooltips.changeSource",
            "Choose another screen or window",
        );

        // 4. System audio toggle
        let sys_audio_btn = gtk4::ToggleButton::new();
        sys_audio_btn.add_css_class("openscreen-hud-btn");
        sys_audio_btn.set_active(runtime.borrow().system_audio);
        sys_audio_btn.set_child(Some(&lucide_image(
            if runtime.borrow().system_audio {
                VectorIcon::Volume2
            } else {
                VectorIcon::VolumeX
            },
            16,
            if runtime.borrow().system_audio {
                crate::theme::BRAND_HEX
            } else {
                "#828c99"
            },
            "audio-volume-high-symbolic",
        )));
        sys_audio_btn.set_tooltip_text(Some(
            &catalog.t_or("launch.tooltips.systemAudio", "System audio"),
        ));
        locale_reg.bind_tooltip(&sys_audio_btn, "launch.tooltips.systemAudio", "System audio");

        // 5. Device Capsule: [Mic, Camera, Eye (visible when Cam On), Gear (Device Settings)]
        let capsule = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        capsule.add_css_class("openscreen-hud-capsule");

        let mic_btn = gtk4::ToggleButton::new();
        mic_btn.add_css_class("openscreen-hud-btn");
        mic_btn.set_active(runtime.borrow().mic_enabled);
        mic_btn.set_child(Some(&lucide_image(
            if runtime.borrow().mic_enabled {
                VectorIcon::Mic
            } else {
                VectorIcon::MicOff
            },
            16,
            if runtime.borrow().mic_enabled {
                crate::theme::BRAND_HEX
            } else {
                "#828c99"
            },
            "audio-input-microphone-symbolic",
        )));
        mic_btn.set_tooltip_text(Some(
            &catalog.t_or("launch.tooltips.microphone", "Microphone"),
        ));
        locale_reg.bind_tooltip(&mic_btn, "launch.tooltips.microphone", "Microphone");

        let camera_toggle_btn = gtk4::ToggleButton::new();
        camera_toggle_btn.add_css_class("openscreen-hud-btn");
        camera_toggle_btn.set_child(Some(&lucide_image(
            VectorIcon::CameraOff,
            16,
            "#828c99",
            "camera-web-symbolic",
        )));
        camera_toggle_btn.set_tooltip_text(Some(&catalog.t_or("launch.tooltips.camera", "Camera")));
        locale_reg.bind_tooltip(&camera_toggle_btn, "launch.tooltips.camera", "Camera");

        let cam_eye_btn = gtk4::ToggleButton::new();
        cam_eye_btn.add_css_class("openscreen-hud-btn");
        cam_eye_btn.set_active(false);
        // Floating live camera preview window is disabled on Linux (PipeWire cannot exclude it from capture);
        // live camera preview lives exclusively inside Device Settings.
        cam_eye_btn.set_visible(false);
        cam_eye_btn.set_child(Some(&lucide_image(
            VectorIcon::Eye,
            16,
            crate::theme::BRAND_HEX,
            "view-reveal-symbolic",
        )));
        cam_eye_btn.set_tooltip_text(Some(
            &catalog.t_or("launch.floatingCamera.show", "Show camera preview"),
        ));
        locale_reg.bind_tooltip(
            &cam_eye_btn,
            "launch.floatingCamera.show",
            "Show camera preview",
        );

        // Device Settings Popover (real mics + live VU meter + real V4L2 cams + live 16:9 preview + 3s countdown)
        let settings_btn = gtk4::MenuButton::new();
        settings_btn.add_css_class("flat");
        settings_btn.add_css_class("openscreen-hud-btn");
        settings_btn.set_child(Some(&lucide_image(
            VectorIcon::Settings,
            16,
            "#828c99",
            "emblem-system-symbolic",
        )));
        settings_btn.set_tooltip_text(Some(
            &catalog.t_or("launch.deviceSettings.title", "Device settings"),
        ));
        locale_reg.bind_tooltip(
            &settings_btn,
            "launch.deviceSettings.title",
            "Device settings",
        );

        let settings_popover = gtk4::Popover::new();
        settings_popover.add_css_class("openscreen-hud-popover");
        settings_popover.set_position(gtk4::PositionType::Top);
        let pop_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        pop_box.add_css_class("openscreen-popover-surface");
        pop_box.set_width_request(340);
        pop_box.set_margin_bottom(if hyprland_active { 0 } else { 6 });
        if hyprland_active {
            settings_popover.add_css_class("openscreen-hud-framed");
            pop_box.add_css_class("openscreen-hud-framed");
        }

        // Under Hyprland, host Device Settings in a dedicated floating toplevel placed next to the
        // bar over Hyprland's IPC (`PANEL_RULE` + `place_hud_panel_env`) so it never clips or lands
        // behind maximized/fullscreen windows. GNOME, KDE, Sway, and X11 keep `settings_popover`.
        let settings_panel_win: Option<gtk4::Window> = if hyprland_active {
            let panel_win = gtk4::Window::builder()
                .application(app)
                .title(crate::hyprland::HUD_PANEL_TITLE)
                .decorated(false)
                .resizable(false)
                .build();
            panel_win.add_css_class("openscreen-hud-window");
            panel_win.add_css_class("openscreen-hud-panel");
            panel_win.add_css_class("openscreen-hud-framed");
            panel_win.set_hide_on_close(true);
            Some(panel_win)
        } else {
            None
        };

        let close_device_settings_ui: Rc<dyn Fn()> = {
            let pop_ref = settings_popover.clone();
            let panel_ref = settings_panel_win.clone();
            Rc::new(move || {
                if let Some(panel) = panel_ref.as_ref() {
                    panel.set_visible(false);
                } else {
                    pop_ref.popdown();
                }
            })
        };

        let pop_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let pop_title = gtk4::Label::new(Some(
            &catalog.t_or("launch.deviceSettings.title", "Device settings"),
        ));
        pop_title.add_css_class("title-4");
        pop_title.set_xalign(0.0);
        pop_title.set_hexpand(true);
        locale_reg.bind_label(&pop_title, "launch.deviceSettings.title", "Device settings");
        let pop_close = gtk4::Button::new();
        pop_close.add_css_class("flat");
        pop_close.set_tooltip_text(Some(&catalog.t_or("launch.deviceSettings.close", "Close")));
        locale_reg.bind_tooltip(&pop_close, "launch.deviceSettings.close", "Close");
        pop_close.set_child(Some(&lucide_image(
            VectorIcon::Close,
            15,
            "#8b95a3",
            "window-close-symbolic",
        )));
        {
            let close_ui = Rc::clone(&close_device_settings_ui);
            pop_close.connect_clicked(move |_| close_ui());
        }
        pop_hdr.append(&pop_title);
        pop_hdr.append(&pop_close);
        pop_box.append(&pop_hdr);

        // Microphone section
        let is_fr_init = catalog.locale.starts_with("fr");
        let mic_hdr = gtk4::Label::new(Some(&catalog.t_or("editor.rec.microphone", "Microphone")));
        mic_hdr.add_css_class("heading");
        mic_hdr.set_xalign(0.0);
        locale_reg.bind_label(&mic_hdr, "editor.rec.microphone", "Microphone");
        pop_box.append(&mic_hdr);

        let mic_labels: Vec<String> = if real_mics.is_empty() {
            vec![catalog.t_or("launch.deviceSettings.noMicrophones", "No microphone found")]
        } else {
            real_mics.iter().map(|m| m.ui_label(is_fr_init)).collect()
        };
        let mic_str_refs: Vec<&str> = mic_labels.iter().map(String::as_str).collect();
        let mic_dd = gtk4::DropDown::from_strings(&mic_str_refs);
        mic_dd.set_sensitive(!real_mics.is_empty());

        // OS-level mute warning + quick Unmute button when the selected mic is muted in PipeWire/PulseAudio
        let hud_mic_muted_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let hud_mic_muted_lbl = gtk4::Label::new(Some(&catalog.t_or(
            "launch.deviceSettings.mutedInSystem",
            "Muted in system audio",
        )));
        hud_mic_muted_lbl.add_css_class("openscreen-badge-warn");
        hud_mic_muted_lbl.set_hexpand(true);
        hud_mic_muted_lbl.set_xalign(0.0);
        locale_reg.bind_label(
            &hud_mic_muted_lbl,
            "launch.deviceSettings.mutedInSystem",
            "Muted in system audio",
        );
        let hud_mic_unmute_btn =
            gtk4::Button::with_label(&catalog.t_or("editor.contextMenu.unmute", "Unmute"));
        hud_mic_unmute_btn.add_css_class("openscreen-rec-picker-btn");
        locale_reg.bind_button(&hud_mic_unmute_btn, "editor.contextMenu.unmute", "Unmute");
        hud_mic_muted_row.append(&hud_mic_muted_lbl);
        hud_mic_muted_row.append(&hud_mic_unmute_btn);
        hud_mic_muted_row.set_visible(real_mics.first().is_some_and(|m| m.muted));
        {
            let rt_ref = Rc::clone(&runtime);
            let muted_row_ref = hud_mic_muted_row.clone();
            hud_mic_unmute_btn.connect_clicked(move |_| {
                let target = rt_ref.borrow().selected_mic.clone();
                if let Some(node) = target {
                    if unmute_linux_microphone(&node) {
                        muted_row_ref.set_visible(false);
                    }
                }
            });
        }
        {
            let rt_ref = Rc::clone(&runtime);
            let mics_owned = real_mics.clone();
            let muted_row_ref = hud_mic_muted_row.clone();
            mic_dd.connect_selected_notify(move |dd| {
                if let Some(m) = mics_owned.get(dd.selected() as usize) {
                    muted_row_ref.set_visible(m.muted);
                    let mut st = rt_ref.borrow_mut();
                    st.selected_mic = Some(m.node_name.clone());
                    if st.mic_meter.is_some() {
                        st.mic_meter = Some(LiveMicLevelMeter::start(Some(m.node_name.clone())));
                    }
                }
            });
        }
        pop_box.append(&mic_dd);
        pop_box.append(&hud_mic_muted_row);

        // Live 12-segment green Mic VU equalizer (`hud.dev.mic_vu_meter`)
        let vu_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        vu_row.append(&lucide_image(
            VectorIcon::AudioLines,
            14,
            crate::theme::BRAND_HEX,
            "audio-input-microphone-symbolic",
        ));
        let mic_vu_area = gtk4::DrawingArea::new();
        mic_vu_area.set_content_height(18);
        mic_vu_area.set_hexpand(true);
        mic_vu_area.set_valign(gtk4::Align::Center);
        {
            let rt_ref = Rc::clone(&runtime);
            mic_vu_area.set_draw_func(move |_area, cr, w, h| {
                draw_hud_mic_equalizer(cr, w as f64, h as f64, rt_ref.borrow().mic_level);
            });
        }
        vu_row.append(&mic_vu_area);
        let vu_hint = gtk4::Label::new(Some(&catalog.t_or(
            "launch.deviceSettings.micHint",
            "Live microphone input level",
        )));
        vu_hint.add_css_class("caption");
        vu_hint.add_css_class("openscreen-muted");
        vu_hint.set_xalign(0.0);
        locale_reg.bind_label(
            &vu_hint,
            "launch.deviceSettings.micHint",
            "Live microphone input level",
        );
        pop_box.append(&vu_row);
        pop_box.append(&vu_hint);

        // Camera section
        let cam_hdr = gtk4::Label::new(Some(&catalog.t_or("editor.rec.camera", "Camera")));
        cam_hdr.add_css_class("heading");
        cam_hdr.set_xalign(0.0);
        locale_reg.bind_label(&cam_hdr, "editor.rec.camera", "Camera");
        pop_box.append(&cam_hdr);

        let cam_labels: Vec<String> = if real_cams.is_empty() {
            vec![catalog.t_or("editor.rec.noCameraFound", "No camera found")]
        } else {
            real_cams
                .iter()
                .map(|c| format!("{} ({})", c.name, c.path.display()))
                .collect()
        };
        let cam_str_refs: Vec<&str> = cam_labels.iter().map(String::as_str).collect();
        let cam_dd = gtk4::DropDown::from_strings(&cam_str_refs);
        cam_dd.set_sensitive(!real_cams.is_empty());
        {
            let rt_ref = Rc::clone(&runtime);
            let cams_owned = real_cams.clone();
            cam_dd.connect_selected_notify(move |dd| {
                if let Some(c) = cams_owned.get(dd.selected() as usize) {
                    let mut st = rt_ref.borrow_mut();
                    st.selected_camera = Some(c.path.clone());
                    if st.cam_stream.is_some() {
                        st.cam_stream =
                            Some(LiveCameraPreviewStream::start(c.path.clone(), 320, 180));
                    }
                }
            });
        }
        pop_box.append(&cam_dd);

        // Camera quality selector (`hud.dev.cam_quality`: 1080p / 1440p / 4K)
        let cam_q_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let cam_q_lbl = gtk4::Label::new(Some(
            &catalog.t_or("launch.webcam.quality", "Camera quality"),
        ));
        cam_q_lbl.set_hexpand(true);
        cam_q_lbl.set_xalign(0.0);
        locale_reg.bind_label(&cam_q_lbl, "launch.webcam.quality", "Camera quality");
        let cam_quality_dropdown = gtk4::DropDown::from_strings(&["1080p", "1440p", "4K"]);
        cam_quality_dropdown.set_selected(camera_quality_to_index(&initial_cam_quality));
        cam_quality_dropdown.set_sensitive(!real_cams.is_empty());
        cam_q_row.set_visible(!real_cams.is_empty());
        {
            let rt_ref = Rc::clone(&runtime);
            let cfg_dir = opts.config_dir.clone();
            cam_quality_dropdown.connect_selected_notify(move |dd| {
                let quality = camera_quality_from_index(dd.selected());
                rt_ref.borrow_mut().camera_quality = quality.to_string();
                let mut s = load_persisted_settings(&cfg_dir);
                s.recording_prefs.camera_quality = quality.to_string();
                let _ = save_persisted_settings(&cfg_dir, &s);
            });
        }
        cam_q_row.append(&cam_q_lbl);
        cam_q_row.append(&cam_quality_dropdown);
        pop_box.append(&cam_q_row);

        // 16:9 Live mirrored Camera preview inside Device Settings (hidden when no camera detected)
        let popover_cam_area = gtk4::DrawingArea::new();
        popover_cam_area.set_content_width(316);
        popover_cam_area.set_content_height(178);
        popover_cam_area.set_margin_bottom(6);
        popover_cam_area.set_visible(!real_cams.is_empty());
        {
            let rt_ref = Rc::clone(&runtime);
            popover_cam_area.set_draw_func(move |_area, cr, w, h| {
                draw_live_camera_frame(cr, w as f64, h as f64, &rt_ref.borrow());
            });
        }
        pop_box.append(&popover_cam_area);

        // 3s Countdown toggle + Auto-zoom toggle
        let countdown_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let countdown_lbl = gtk4::Label::new(Some(&format!(
            "{} · 3 s",
            catalog.t_or("editor.rec.countdown", "Countdown")
        )));
        countdown_lbl.set_hexpand(true);
        countdown_lbl.set_xalign(0.0);
        {
            let cd_w = countdown_lbl.downgrade();
            locale_reg.bind_custom(move |cat| {
                if let Some(l) = cd_w.upgrade() {
                    l.set_text(&format!("{} · 3 s", cat.t_or("editor.rec.countdown", "Countdown")));
                }
            });
        }
        let countdown_switch = gtk4::Switch::new();
        countdown_switch.set_active(initial_countdown);
        {
            let rt_ref = Rc::clone(&runtime);
            let cfg_dir = opts.config_dir.clone();
            countdown_switch.connect_active_notify(move |sw| {
                let on = sw.is_active();
                rt_ref.borrow_mut().countdown_enabled = on;
                let mut s = load_persisted_settings(&cfg_dir);
                let sec = if on { 3 } else { 0 };
                s.rec_countdown_sec = sec;
                s.recording_prefs.countdown_sec = sec;
                let _ = save_persisted_settings(&cfg_dir, &s);
            });
        }
        countdown_row.append(&countdown_lbl);
        countdown_row.append(&countdown_switch);
        pop_box.append(&countdown_row);

        let az_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let az_lbl = gtk4::Label::new(Some(
            &catalog.t_or("editor.rec.autoZoom", "Auto-zoom after recording"),
        ));
        az_lbl.set_hexpand(true);
        az_lbl.set_wrap(true);
        az_lbl.set_xalign(0.0);
        locale_reg.bind_label(&az_lbl, "editor.rec.autoZoom", "Auto-zoom after recording");
        let az_switch = gtk4::Switch::new();
        az_switch.set_active(true);
        {
            let rt_ref = Rc::clone(&runtime);
            az_switch.connect_active_notify(move |sw| {
                rt_ref.borrow_mut().auto_zoom = sw.is_active();
            });
        }
        az_row.append(&az_lbl);
        az_row.append(&az_switch);
        pop_box.append(&az_row);

        // Opt-in Keystroke Overlay toggle (`hud.dev.keystrokes_toggle`, PR #1633 — default OFF)
        let ks_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let ks_lbl = gtk4::Label::new(Some(&catalog.t_or(
            "editor.inspector.keystrokes.show",
            "Show keystrokes",
        )));
        ks_lbl.set_hexpand(true);
        ks_lbl.set_wrap(true);
        ks_lbl.set_xalign(0.0);
        locale_reg.bind_label(
            &ks_lbl,
            "editor.inspector.keystrokes.show",
            "Show keystrokes",
        );
        let keystrokes_switch = gtk4::Switch::new();
        keystrokes_switch.set_widget_name("hud.dev.keystrokes_toggle");
        keystrokes_switch.set_active(initial_keystrokes);
        {
            let rt_ref = Rc::clone(&runtime);
            let cfg_dir = opts.config_dir.clone();
            keystrokes_switch.connect_active_notify(move |sw| {
                let on = sw.is_active();
                rt_ref.borrow_mut().keystroke_overlay_enabled = on;
                let mut s = load_persisted_settings(&cfg_dir);
                s.recording_prefs.keystroke_overlay_enabled = on;
                let _ = save_persisted_settings(&cfg_dir, &s);
            });
        }
        ks_row.append(&ks_lbl);
        ks_row.append(&keystrokes_switch);
        pop_box.append(&ks_row);

        let aec_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let aec_lbl = gtk4::Label::new(Some(&catalog.t_or(
            "settings.audio.echoCancellation",
            "Speaker echo cancellation",
        )));
        aec_lbl.set_hexpand(true);
        aec_lbl.set_wrap(true);
        aec_lbl.set_xalign(0.0);
        locale_reg.bind_label(
            &aec_lbl,
            "settings.audio.echoCancellation",
            "Speaker echo cancellation",
        );
        let aec_switch = gtk4::Switch::new();
        aec_switch.set_widget_name("hud.device.echo_cancellation");
        aec_switch.set_active(persisted.recording_prefs.echo_cancellation);
        {
            let rt_ref = Rc::clone(&runtime);
            let cfg_dir = opts.config_dir.clone();
            aec_switch.connect_active_notify(move |sw| {
                let on = sw.is_active();
                rt_ref.borrow_mut().echo_cancellation = on;
                let mut s = load_persisted_settings(&cfg_dir);
                s.recording_prefs.echo_cancellation = on;
                let _ = save_persisted_settings(&cfg_dir, &s);
            });
        }
        aec_row.append(&aec_lbl);
        aec_row.append(&aec_switch);
        aec_row.set_visible(runtime.borrow().mic_enabled);
        pop_box.append(&aec_row);

        let initial_effective_rec_dir = initial_rec_dir
            .clone()
            .unwrap_or_else(|| default_recordings_dir(&opts.config_dir));
        let rec_dir_lbl = gtk4::Label::new(Some(&format!(
            "{}: {}",
            catalog.t_or("editor.rec.recordingsFolder", "Recordings"),
            initial_effective_rec_dir.display()
        )));
        rec_dir_lbl.add_css_class("caption");
        rec_dir_lbl.add_css_class("openscreen-muted");
        rec_dir_lbl.set_xalign(0.0);
        rec_dir_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        {
            let rw = rec_dir_lbl.downgrade();
            let rt_r = Rc::clone(&runtime);
            let cfg_r = opts.config_dir.clone();
            locale_reg.bind_custom(move |cat| {
                if let Some(l) = rw.upgrade() {
                    let dir = rt_r
                        .borrow()
                        .recordings_dir
                        .clone()
                        .unwrap_or_else(|| default_recordings_dir(&cfg_r));
                    l.set_text(&format!(
                        "{}: {}",
                        cat.t_or("editor.rec.recordingsFolder", "Recordings"),
                        dir.display()
                    ));
                }
            });
        }
        pop_box.append(&rec_dir_lbl);

        // Check for Updates button (`hud.dev.check_updates_btn`: hidden on managed channels & while recording)
        let check_updates_sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
        let check_updates_btn = gtk4::Button::new();
        check_updates_btn.add_css_class("openscreen-seg-btn");
        let upd_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        upd_inner.set_halign(gtk4::Align::Center);
        upd_inner.append(&lucide_image(
            VectorIcon::RefreshCw,
            14,
            "#8b95a3",
            "software-update-available-symbolic",
        ));
        let check_updates_lbl = gtk4::Label::new(Some(
            &catalog.t_or("common.actions.checkForUpdates", "Check for Updates"),
        ));
        locale_reg.bind_label(
            &check_updates_lbl,
            "common.actions.checkForUpdates",
            "Check for Updates",
        );
        upd_inner.append(&check_updates_lbl);
        check_updates_btn.set_child(Some(&upd_inner));
        let show_update_check = !hud_install_channel.platform_owns_updates();
        check_updates_sep.set_visible(show_update_check);
        check_updates_btn.set_visible(show_update_check);
        let guard_quit_slot: Rc<RefCell<Option<GuardQuitFn>>> = Rc::new(RefCell::new(None));
        {
            let close_ui = Rc::clone(&close_device_settings_ui);
            let win_weak = window.downgrade();
            let rt_ref = Rc::clone(&runtime);
            let guard_slot = Rc::clone(&guard_quit_slot);
            check_updates_btn.connect_clicked(move |_| {
                close_ui();
                if let Some(w) = win_weak.upgrade() {
                    let cat = LocaleCatalog::load_default(&rt_ref.borrow().locale);
                    if let Some(app) = w
                        .application()
                        .and_then(|a| a.downcast::<adw::Application>().ok())
                    {
                        let slot_for_guard = Rc::clone(&guard_slot);
                        let win_for_guard = w.downgrade();
                        let quit_guard: super::header_bar::UpdateQuitGuard =
                            Rc::new(move |proceed: Rc<dyn Fn()>| {
                                let guard_fn = slot_for_guard.borrow().clone();
                                if let Some(guard) = guard_fn {
                                    let parent = win_for_guard
                                        .upgrade()
                                        .filter(|win| win.is_visible())
                                        .map(|win| win.upcast::<gtk4::Widget>());
                                    guard(parent, proceed);
                                } else {
                                    proceed();
                                }
                            });
                        super::header_bar::present_standalone_update_check_window(
                            &app,
                            &cat,
                            hud_install_channel,
                            Some(quit_guard),
                        );
                    } else {
                        super::header_bar::present_update_check_dialog(
                            &w,
                            &cat,
                            hud_install_channel,
                        );
                    }
                }
            });
        }
        pop_box.append(&check_updates_sep);
        pop_box.append(&check_updates_btn);

        let pop_scroll = gtk4::ScrolledWindow::new();
        pop_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        pop_scroll.set_vscrollbar_policy(gtk4::PolicyType::Automatic);
        pop_scroll.set_propagate_natural_width(true);
        pop_scroll.set_propagate_natural_height(true);
        pop_scroll.set_min_content_width(340);
        pop_scroll.set_min_content_height(260);
        pop_scroll.set_max_content_height(480);
        pop_scroll.set_child(Some(&pop_box));

        // Start/stop live Mic VU meter & V4L2 camera preview when Device Settings opens/closes.
        // Tracks a single `popover_poll_source` so reopening never leaks duplicate 50 ms timers.
        let on_device_settings_opened: Rc<dyn Fn()> = {
            let rt_ref = Rc::clone(&runtime);
            let cat_ref = Rc::clone(&hud_catalog);
            let vu_ref = mic_vu_area.clone();
            let cam_area_ref = popover_cam_area.clone();
            let pop_scroll_ref = pop_scroll.clone();
            let vu_hint_ref = vu_hint.clone();
            Rc::new(move || {
                pop_scroll_ref.vadjustment().set_value(0.0);
                {
                    let mut st = rt_ref.borrow_mut();
                    st.popover_open = true;
                    if let Some(old_id) = st.popover_poll_source.take() {
                        old_id.remove();
                    }
                    let m = st.selected_mic.clone();
                    let c = st.selected_camera.clone();
                    if st.mic_meter.is_none() {
                        st.mic_meter = Some(LiveMicLevelMeter::start(m));
                    }
                    if st.cam_stream.is_none() && st.capture.is_none() {
                        if let Some(p) = c {
                            st.cam_stream = Some(LiveCameraPreviewStream::start(p, 320, 180));
                        }
                    }
                }
                let rt_poll = Rc::clone(&rt_ref);
                let cat_poll = Rc::clone(&cat_ref);
                let vu_poll = vu_ref.clone();
                let hint = vu_hint_ref.clone();
                let cam_poll = cam_area_ref.clone();
                let src_id = glib::timeout_add_local(Duration::from_millis(50), move || {
                    {
                        let mut st = rt_poll.borrow_mut();
                        if !st.popover_open || (st.mic_meter.is_none() && st.cam_stream.is_none()) {
                            st.popover_poll_source = None;
                            return glib::ControlFlow::Break;
                        }
                        st.mic_level = st
                            .mic_meter
                            .as_ref()
                            .map(LiveMicLevelMeter::current_level)
                            .unwrap_or(0.0);
                        let cat = cat_poll.borrow();
                        let label = if mic_segments(st.mic_level) == 0 {
                            cat.t_or("launch.deviceSettings.noSignal", "No signal")
                        } else {
                            cat.t_or(
                                "launch.deviceSettings.micHint",
                                "Live microphone input level",
                            )
                        };
                        if hint.text().as_str() != label {
                            hint.set_text(&label);
                        }
                    }
                    vu_poll.queue_draw();
                    cam_poll.queue_draw();
                    glib::ControlFlow::Continue
                });
                rt_ref.borrow_mut().popover_poll_source = Some(src_id);
            })
        };

        let on_device_settings_closed: Rc<dyn Fn()> = {
            let rt_ref = Rc::clone(&runtime);
            let vu_ref = mic_vu_area.clone();
            Rc::new(move || {
                let vu = vu_ref.clone();
                release_device_settings_streams_safe(&rt_ref, move || {
                    vu.queue_draw();
                });
            })
        };

        if let Some(panel_win) = settings_panel_win.as_ref() {
            panel_win.set_child(Some(&pop_scroll));
            {
                let open_fn = Rc::clone(&on_device_settings_opened);
                panel_win.connect_show(move |_| open_fn());
            }
            {
                let close_fn = Rc::clone(&on_device_settings_closed);
                panel_win.connect_hide(move |_| close_fn());
            }
            {
                let esc = gtk4::EventControllerKey::new();
                let panel_esc = panel_win.clone();
                esc.connect_key_pressed(move |_, keyval, _, _| {
                    if keyval == gdk::Key::Escape {
                        panel_esc.set_visible(false);
                        return glib::Propagation::Stop;
                    }
                    glib::Propagation::Proceed
                });
                panel_win.add_controller(esc);
            }
            {
                let panel_ref = panel_win.clone();
                let win_ref = window.clone();
                let bar_ref = bar_box.clone();
                settings_btn.set_create_popup_func(move |_| {
                    if panel_ref.is_visible() {
                        panel_ref.set_visible(false);
                    } else {
                        let bar_size = measure_hyprland_size(&bar_ref);
                        let panel_size = measure_hyprland_size(&panel_ref);
                        let _ = crate::hyprland::preset_hud_panel_env(panel_size, bar_size);
                        if win_ref.is_visible() {
                            panel_ref.present();
                            spawn_hyprland_panel_placement(bar_size);
                        }
                    }
                });
            }
        } else {
            settings_popover.set_child(Some(&pop_scroll));
            settings_btn.set_popover(Some(&settings_popover));
            {
                let open_fn = Rc::clone(&on_device_settings_opened);
                settings_popover.connect_show(move |_| open_fn());
            }
            {
                let close_fn = Rc::clone(&on_device_settings_closed);
                settings_popover.connect_closed(move |_| close_fn());
            }
            {
                let close_fn = Rc::clone(&on_device_settings_closed);
                settings_popover.connect_hide(move |_| close_fn());
            }
        }

        // Cross-Linux safety: hiding the HUD always closes Device Settings and releases
        // camera + mic meter handles so nothing keeps `/dev/video*` or PipeWire streams open.
        {
            let close_ui = Rc::clone(&close_device_settings_ui);
            let close_streams = Rc::clone(&on_device_settings_closed);
            window.connect_hide(move |_| {
                close_ui();
                close_streams();
            });
        }
        if hyprland_active {
            let bar_ref = bar_box.clone();
            let panel_opt = settings_panel_win.clone();
            window.connect_show(move |_| {
                let bar_size = measure_hyprland_size(&bar_ref);
                let _ = crate::hyprland::preset_hud_bar_env(bar_size);
                let panel_visible = panel_opt.as_ref().is_some_and(|w| w.is_visible());
                spawn_hyprland_bar_placement(bar_size, panel_visible);
            });
        }

        capsule.append(&mic_btn);
        capsule.append(&camera_toggle_btn);
        capsule.append(&cam_eye_btn);
        capsule.append(&settings_btn);

        // 6. Mint Editable Cursor toggle
        let cursor_btn = gtk4::ToggleButton::new();
        cursor_btn.set_active(true);
        cursor_btn.add_css_class("openscreen-hud-cursor-active");
        cursor_btn.set_child(Some(&lucide_image(
            VectorIcon::MousePointer2,
            16,
            "#08090d",
            "input-mouse-symbolic",
        )));
        cursor_btn.set_tooltip_text(Some(&catalog.t_or(
            "launch.cursor.editableTip",
            "Editable cursor (hide OS cursor & record cursor sidecar)",
        )));
        {
            let cb = cursor_btn.downgrade();
            let rt_c = Rc::clone(&runtime);
            locale_reg.bind_custom(move |cat| {
                if let Some(b) = cb.upgrade() {
                    let tip = if rt_c.borrow().editable_cursor {
                        cat.t_or(
                            "launch.cursor.editableTip",
                            "Editable cursor (hide OS cursor & record cursor sidecar)",
                        )
                    } else {
                        cat.t_or("launch.cursor.systemTip", "System cursor")
                    };
                    b.set_tooltip_text(Some(&tip));
                }
            });
        }

        // 7. Record / Stop + Live Timer Pill (exact 36x36 circle when idle)
        let record_btn = gtk4::Button::new();
        record_btn.add_css_class("openscreen-record-btn");
        let rec_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        rec_inner.set_halign(gtk4::Align::Center);
        rec_inner.set_valign(gtk4::Align::Center);
        let rec_icon_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        rec_icon_box.set_valign(gtk4::Align::Center);
        rec_icon_box.append(&lucide_image(
            VectorIcon::RecordDot,
            14,
            "#ef4444",
            "media-record-symbolic",
        ));
        let record_label = gtk4::Label::new(Some(""));
        record_label.add_css_class("monospace");
        record_label.set_visible(false);
        rec_inner.append(&rec_icon_box);
        rec_inner.append(&record_label);
        record_btn.set_child(Some(&rec_inner));
        record_btn.set_tooltip_text(Some(&catalog.t_or("launch.recording.start", "Start recording")));
        {
            let rb = record_btn.downgrade();
            let pol_r = Rc::clone(&policy);
            locale_reg.bind_custom(move |cat| {
                if let Some(b) = rb.upgrade() {
                    let tip = if pol_r.borrow().recording {
                        cat.t_or("launch.recording.stop", "Stop recording")
                    } else {
                        cat.t_or("launch.recording.start", "Start recording")
                    };
                    b.set_tooltip_text(Some(&tip));
                }
            });
        }

        // 8. Active Recording Controls: Pause/Resume, Add Marker (`hud.marker_btn`), Restart, Cancel
        let pause_btn = gtk4::Button::new();
        pause_btn.add_css_class("openscreen-hud-btn");
        pause_btn.set_child(Some(&lucide_image(
            VectorIcon::Pause,
            16,
            "#f5f7fa",
            "media-playback-pause-symbolic",
        )));
        pause_btn.set_tooltip_text(Some(
            &catalog.t_or("launch.tooltips.pauseRecording", "Pause recording"),
        ));
        locale_reg.bind_tooltip(&pause_btn, "launch.tooltips.pauseRecording", "Pause recording");
        pause_btn.set_visible(false);

        let marker_btn = gtk4::Button::new();
        marker_btn.set_widget_name("hud.marker_btn");
        marker_btn.add_css_class("openscreen-hud-btn");
        marker_btn.set_tooltip_text(Some(&catalog.t_or(
            "shortcuts.actions.addMarker",
            "Add timeline marker",
        )));
        locale_reg.bind_tooltip(
            &marker_btn,
            "shortcuts.actions.addMarker",
            "Add timeline marker",
        );
        let marker_overlay = gtk4::Overlay::new();
        marker_overlay.set_child(Some(&lucide_image(
            VectorIcon::Bookmark,
            16,
            "#f59e0b",
            "user-bookmarks-symbolic",
        )));
        let marker_badge_label = gtk4::Label::new(None);
        marker_badge_label.add_css_class("openscreen-hud-marker-badge");
        marker_badge_label.set_halign(gtk4::Align::End);
        marker_badge_label.set_valign(gtk4::Align::Start);
        marker_badge_label.set_visible(false);
        marker_overlay.add_overlay(&marker_badge_label);
        marker_btn.set_child(Some(&marker_overlay));
        marker_btn.set_visible(false);

        let restart_btn = gtk4::Button::new();
        restart_btn.add_css_class("openscreen-hud-btn");
        restart_btn.set_child(Some(&lucide_image(
            VectorIcon::RotateCcw,
            16,
            "#f5f7fa",
            "view-refresh-symbolic",
        )));
        restart_btn.set_tooltip_text(Some(
            &catalog.t_or("launch.tooltips.restartRecording", "Restart recording"),
        ));
        locale_reg.bind_tooltip(
            &restart_btn,
            "launch.tooltips.restartRecording",
            "Restart recording",
        );
        restart_btn.set_visible(false);

        let cancel_btn = gtk4::Button::new();
        cancel_btn.add_css_class("openscreen-hud-btn");
        cancel_btn.add_css_class("openscreen-hud-quit");
        cancel_btn.set_child(Some(&lucide_image(
            VectorIcon::Trash2,
            16,
            "#f87171",
            "edit-delete-symbolic",
        )));
        cancel_btn.set_tooltip_text(Some(
            &catalog.t_or("launch.tooltips.cancelRecording", "Cancel recording"),
        ));
        locale_reg.bind_tooltip(
            &cancel_btn,
            "launch.tooltips.cancelRecording",
            "Cancel recording",
        );
        cancel_btn.set_visible(false);

        // 9. Open Studio clapper
        let studio_btn = gtk4::Button::new();
        studio_btn.add_css_class("openscreen-hud-btn");
        studio_btn.set_child(Some(&lucide_image(
            VectorIcon::Clapperboard,
            16,
            "#828c99",
            "applications-multimedia-symbolic",
        )));
        studio_btn.set_tooltip_text(Some(
            &catalog.t_or("launch.tooltips.openStudio", "Open Studio"),
        ));
        locale_reg.bind_tooltip(&studio_btn, "launch.tooltips.openStudio", "Open Studio");

        // 10. Floating Persistent Notes & Teleprompter Window (`notes.txt`)
        let notes_path = opts.config_dir.join("notes.txt");
        let notes_win = gtk4::Window::builder()
            .application(app)
            .title("Speaker Notes")
            .default_width(440)
            .default_height(340)
            .build();
        notes_win.add_css_class("openscreen-root");
        notes_win.set_hide_on_close(true);

        let notes_root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let notes_toolbar = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        notes_toolbar.set_margin_top(6);
        notes_toolbar.set_margin_bottom(6);
        notes_toolbar.set_margin_start(8);
        notes_toolbar.set_margin_end(8);

        let notes_fmt_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let notes_bold_btn = gtk4::Button::with_label("B");
        notes_bold_btn.add_css_class("openscreen-seg-btn");
        notes_bold_btn.set_tooltip_text(Some("Bold"));
        let notes_italic_btn = gtk4::Button::with_label("I");
        notes_italic_btn.add_css_class("openscreen-seg-btn");
        notes_italic_btn.set_tooltip_text(Some("Italic"));
        let notes_bullet_btn = gtk4::Button::with_label("•");
        notes_bullet_btn.add_css_class("openscreen-seg-btn");
        notes_bullet_btn.set_tooltip_text(Some("Bullet list"));

        let notes_font_dec_btn = gtk4::Button::with_label("A-");
        notes_font_dec_btn.add_css_class("openscreen-seg-btn");
        notes_font_dec_btn.set_tooltip_text(Some("Decrease font size"));
        let notes_font_lbl = gtk4::Label::new(Some("15px"));
        notes_font_lbl.add_css_class("caption");
        notes_font_lbl.add_css_class("monospace");
        let notes_font_inc_btn = gtk4::Button::with_label("A+");
        notes_font_inc_btn.add_css_class("openscreen-seg-btn");
        notes_font_inc_btn.set_tooltip_text(Some("Increase font size"));

        let notes_fmt_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        notes_fmt_spacer.set_hexpand(true);
        let notes_clear_btn = gtk4::Button::with_label("Clear");
        notes_clear_btn.add_css_class("flat");
        notes_clear_btn.set_tooltip_text(Some("Clear speaker notes"));

        notes_fmt_row.append(&notes_bold_btn);
        notes_fmt_row.append(&notes_italic_btn);
        notes_fmt_row.append(&notes_bullet_btn);
        notes_fmt_row.append(&notes_font_dec_btn);
        notes_fmt_row.append(&notes_font_lbl);
        notes_fmt_row.append(&notes_font_inc_btn);
        notes_fmt_row.append(&notes_fmt_spacer);
        notes_fmt_row.append(&notes_clear_btn);
        notes_toolbar.append(&notes_fmt_row);

        let notes_tp_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let notes_play_btn = gtk4::ToggleButton::with_label("▶ Play");
        notes_play_btn.add_css_class("openscreen-seg-btn");
        notes_play_btn.set_tooltip_text(Some("Start / pause teleprompter scroll"));

        let notes_speed_dec_btn = gtk4::Button::with_label("−");
        notes_speed_dec_btn.add_css_class("openscreen-seg-btn");
        notes_speed_dec_btn.set_tooltip_text(Some("Slower teleprompter"));
        let notes_speed_lbl = gtk4::Label::new(Some("40 px/s"));
        notes_speed_lbl.add_css_class("caption");
        notes_speed_lbl.add_css_class("monospace");
        let notes_speed_inc_btn = gtk4::Button::with_label("+");
        notes_speed_inc_btn.add_css_class("openscreen-seg-btn");
        notes_speed_inc_btn.set_tooltip_text(Some("Faster teleprompter"));

        let notes_tp_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        notes_tp_spacer.set_hexpand(true);

        let notes_mirror_btn = gtk4::ToggleButton::with_label("Mirror");
        notes_mirror_btn.add_css_class("openscreen-seg-btn");
        notes_mirror_btn.set_tooltip_text(Some("Mirror text horizontally for teleprompter"));

        let notes_reset_btn = gtk4::Button::with_label("Top");
        notes_reset_btn.add_css_class("openscreen-seg-btn");
        notes_reset_btn.set_tooltip_text(Some("Reset teleprompter to top"));

        notes_tp_row.append(&notes_play_btn);
        notes_tp_row.append(&notes_speed_dec_btn);
        notes_tp_row.append(&notes_speed_lbl);
        notes_tp_row.append(&notes_speed_inc_btn);
        notes_tp_row.append(&notes_tp_spacer);
        notes_tp_row.append(&notes_mirror_btn);
        notes_tp_row.append(&notes_reset_btn);
        notes_toolbar.append(&notes_tp_row);

        let notes_view = gtk4::TextView::new();
        notes_view.add_css_class("openscreen-notes-view");
        notes_view.set_wrap_mode(gtk4::WrapMode::WordChar);
        notes_view.set_margin_top(10);
        notes_view.set_margin_bottom(10);
        notes_view.set_margin_start(10);
        notes_view.set_margin_end(10);

        let notes_buf = notes_view.buffer();
        let bold_tag = gtk4::TextTag::builder()
            .name("notes-bold")
            .weight(700)
            .build();
        let italic_tag = gtk4::TextTag::builder()
            .name("notes-italic")
            .style(gtk4::pango::Style::Italic)
            .build();
        let _ = notes_buf.tag_table().add(&bold_tag);
        let _ = notes_buf.tag_table().add(&italic_tag);

        if let Ok(existing) = std::fs::read_to_string(&notes_path) {
            notes_buf.set_text(&existing);
        }

        let notes_font_px = Rc::new(Cell::new(15i32));
        let notes_speed_px_s = Rc::new(Cell::new(40i32));
        let notes_playing = Rc::new(Cell::new(false));
        let notes_mirrored = Rc::new(Cell::new(false));
        let notes_mirror_scroll_y = Rc::new(Cell::new(0.0_f64));
        let notes_mirror_max_y = Rc::new(Cell::new(0.0_f64));
        let notes_mirror_measured = Rc::new(Cell::new(false));

        let notes_css = gtk4::CssProvider::new();
        notes_css.load_from_string("textview.openscreen-notes-view { font-size: 15px; }");
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &notes_css,
                gtk4::STYLE_PROVIDER_PRIORITY_USER,
            );
        }

        let notes_scroll = gtk4::ScrolledWindow::new();
        notes_scroll.set_vexpand(true);
        notes_scroll.set_hexpand(true);
        notes_scroll.set_child(Some(&notes_view));

        let mirror_canvas = gtk4::DrawingArea::new();
        mirror_canvas.set_vexpand(true);
        mirror_canvas.set_hexpand(true);
        {
            let buf_ref = notes_buf.clone();
            let font_ref = Rc::clone(&notes_font_px);
            let scroll_y_ref = Rc::clone(&notes_mirror_scroll_y);
            let max_y_ref = Rc::clone(&notes_mirror_max_y);
            let measured_ref = Rc::clone(&notes_mirror_measured);
            let bold_ref = bold_tag.clone();
            let italic_ref = italic_tag.clone();
            mirror_canvas.set_draw_func(move |_area, cr, w, h| {
                draw_mirrored_teleprompter(
                    cr,
                    w as f64,
                    h as f64,
                    &buf_ref,
                    &bold_ref,
                    &italic_ref,
                    font_ref.get() as f64,
                    scroll_y_ref.get(),
                    &max_y_ref,
                );
                measured_ref.set(true);
            });
        }
        {
            let scroll_ctrl =
                gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
            let scroll_y_ref = Rc::clone(&notes_mirror_scroll_y);
            let max_y_ref = Rc::clone(&notes_mirror_max_y);
            let canvas_ref = mirror_canvas.clone();
            scroll_ctrl.connect_scroll(move |_, _dx, dy| {
                let next = (scroll_y_ref.get() + dy * 28.0).clamp(0.0, max_y_ref.get().max(0.0));
                scroll_y_ref.set(next);
                canvas_ref.queue_draw();
                glib::Propagation::Stop
            });
            mirror_canvas.add_controller(scroll_ctrl);
        }

        let notes_stack = gtk4::Stack::new();
        notes_stack.set_vexpand(true);
        notes_stack.set_hexpand(true);
        notes_stack.add_named(&notes_scroll, Some("edit"));
        notes_stack.add_named(&mirror_canvas, Some("mirror"));
        notes_stack.set_visible_child_name("edit");

        // Persist edits and pause teleprompter when user edits text
        {
            let np = notes_path.clone();
            let playing_ref = Rc::clone(&notes_playing);
            let play_btn_ref = notes_play_btn.clone();
            let mirror_ref = mirror_canvas.clone();
            notes_buf.connect_changed(move |buf| {
                let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
                if let Some(p) = np.parent() {
                    let _ = std::fs::create_dir_all(p);
                }
                let _ = std::fs::write(&np, text.as_str());
                if playing_ref.get() {
                    playing_ref.set(false);
                    play_btn_ref.set_active(false);
                }
                mirror_ref.queue_draw();
            });
        }

        // Bold & Italic TextTag toggles
        let wire_tag_toggle = |btn: &gtk4::Button, tag: gtk4::TextTag| {
            let buf_ref = notes_buf.clone();
            let mirror_ref = mirror_canvas.clone();
            btn.connect_clicked(move |_| {
                let range = buf_ref.selection_bounds().or_else(|| {
                    let ins = buf_ref.iter_at_mark(&buf_ref.get_insert());
                    let line = ins.line();
                    let start = buf_ref.iter_at_line(line)?;
                    let mut end = start;
                    if !end.ends_line() {
                        end.forward_to_line_end();
                    }
                    (start != end).then_some((start, end))
                });
                if let Some((start, end)) = range {
                    if start.has_tag(&tag) {
                        buf_ref.remove_tag(&tag, &start, &end);
                    } else {
                        buf_ref.apply_tag(&tag, &start, &end);
                    }
                    mirror_ref.queue_draw();
                }
            });
        };
        wire_tag_toggle(&notes_bold_btn, bold_tag.clone());
        wire_tag_toggle(&notes_italic_btn, italic_tag.clone());

        // Bullet list toggle on selected lines (or current line)
        {
            let buf_ref = notes_buf.clone();
            notes_bullet_btn.connect_clicked(move |_| {
                let (first_line, last_line) = if let Some((s, e)) = buf_ref.selection_bounds() {
                    (s.line().min(e.line()), s.line().max(e.line()))
                } else {
                    let line = buf_ref.iter_at_mark(&buf_ref.get_insert()).line();
                    (line, line)
                };
                for line in (first_line..=last_line).rev() {
                    let Some(mut start) = buf_ref.iter_at_line(line) else {
                        continue;
                    };
                    let mut line_end = start;
                    if !line_end.ends_line() {
                        line_end.forward_to_line_end();
                    }
                    let text = buf_ref.text(&start, &line_end, false);
                    if text.starts_with("• ") {
                        let mut after = start;
                        after.forward_chars(2);
                        buf_ref.delete(&mut start, &mut after);
                    } else {
                        buf_ref.insert(&mut start, "• ");
                    }
                }
            });
        }

        // Font size - / +
        let apply_notes_font = {
            let font_ref = Rc::clone(&notes_font_px);
            let lbl_ref = notes_font_lbl.clone();
            let css_ref = notes_css.clone();
            let mirror_ref = mirror_canvas.clone();
            Rc::new(move |delta: i32| {
                let next = (font_ref.get() + delta).clamp(11, 36);
                font_ref.set(next);
                lbl_ref.set_text(&format!("{next}px"));
                css_ref.load_from_string(&format!(
                    "textview.openscreen-notes-view {{ font-size: {next}px; }}"
                ));
                mirror_ref.queue_draw();
            })
        };
        {
            let f = Rc::clone(&apply_notes_font);
            notes_font_dec_btn.connect_clicked(move |_| f(-2));
        }
        {
            let f = Rc::clone(&apply_notes_font);
            notes_font_inc_btn.connect_clicked(move |_| f(2));
        }

        // Clear notes
        {
            let buf_ref = notes_buf.clone();
            let scroll_ref = notes_scroll.clone();
            let mirror_y = Rc::clone(&notes_mirror_scroll_y);
            let mirror_ref = mirror_canvas.clone();
            notes_clear_btn.connect_clicked(move |_| {
                buf_ref.set_text("");
                scroll_ref.vadjustment().set_value(0.0);
                mirror_y.set(0.0);
                mirror_ref.queue_draw();
            });
        }

        // Speed - / +
        let apply_notes_speed = {
            let spd_ref = Rc::clone(&notes_speed_px_s);
            let lbl_ref = notes_speed_lbl.clone();
            Rc::new(move |delta: i32| {
                let next = (spd_ref.get() + delta).clamp(10, 200);
                spd_ref.set(next);
                lbl_ref.set_text(&format!("{next} px/s"));
            })
        };
        {
            let f = Rc::clone(&apply_notes_speed);
            notes_speed_dec_btn.connect_clicked(move |_| f(-10));
        }
        {
            let f = Rc::clone(&apply_notes_speed);
            notes_speed_inc_btn.connect_clicked(move |_| f(10));
        }

        // Mirror toggle
        {
            let mir_flag = Rc::clone(&notes_mirrored);
            let stack_ref = notes_stack.clone();
            let scroll_ref = notes_scroll.clone();
            let mirror_y = Rc::clone(&notes_mirror_scroll_y);
            let mirror_ref = mirror_canvas.clone();
            notes_mirror_btn.connect_toggled(move |btn| {
                let on = btn.is_active();
                mir_flag.set(on);
                if on {
                    mirror_y.set(scroll_ref.vadjustment().value());
                    stack_ref.set_visible_child_name("mirror");
                    mirror_ref.queue_draw();
                } else {
                    scroll_ref.vadjustment().set_value(mirror_y.get());
                    stack_ref.set_visible_child_name("edit");
                }
            });
        }

        // Reset to top
        {
            let scroll_ref = notes_scroll.clone();
            let mirror_y = Rc::clone(&notes_mirror_scroll_y);
            let mirror_ref = mirror_canvas.clone();
            notes_reset_btn.connect_clicked(move |_| {
                scroll_ref.vadjustment().set_value(0.0);
                mirror_y.set(0.0);
                mirror_ref.queue_draw();
            });
        }

        // Smooth teleprompter auto-scroll loop (~30 FPS) driven by `notes_play_btn`
        {
            let playing_ref = Rc::clone(&notes_playing);
            let speed_ref = Rc::clone(&notes_speed_px_s);
            let mir_flag = Rc::clone(&notes_mirrored);
            let scroll_ref = notes_scroll.clone();
            let mirror_y = Rc::clone(&notes_mirror_scroll_y);
            let mirror_max = Rc::clone(&notes_mirror_max_y);
            let mirror_measured = Rc::clone(&notes_mirror_measured);
            let mirror_ref = mirror_canvas.clone();
            let win_weak = notes_win.downgrade();
            notes_play_btn.connect_toggled(move |btn| {
                let active = btn.is_active();
                btn.set_label(if active { "⏸ Pause" } else { "▶ Play" });
                let was_playing = playing_ref.replace(active);
                if !active || was_playing {
                    return;
                }
                let p_flag = Rc::clone(&playing_ref);
                let spd = Rc::clone(&speed_ref);
                let mir = Rc::clone(&mir_flag);
                let sc = scroll_ref.clone();
                let my = Rc::clone(&mirror_y);
                let mmax = Rc::clone(&mirror_max);
                let mmeas = Rc::clone(&mirror_measured);
                let mcanv = mirror_ref.clone();
                let btn_weak = btn.downgrade();
                let nw = win_weak.clone();
                glib::timeout_add_local(Duration::from_millis(33), move || {
                    if !p_flag.get() || nw.upgrade().is_none() {
                        return glib::ControlFlow::Break;
                    }
                    let step = f64::from(spd.get()) * 0.033;
                    if mir.get() {
                        let max_v = mmax.get().max(0.0);
                        let next = my.get() + step;
                        if next >= max_v && (max_v > 0.0 || mmeas.get()) {
                            my.set(max_v);
                            mcanv.queue_draw();
                            p_flag.set(false);
                            if let Some(b) = btn_weak.upgrade() {
                                b.set_active(false);
                            }
                            return glib::ControlFlow::Break;
                        }
                        my.set(next.min(max_v));
                        mcanv.queue_draw();
                    } else {
                        let vadj = sc.vadjustment();
                        let max_v = (vadj.upper() - vadj.page_size()).max(0.0);
                        let next = vadj.value() + step;
                        if next >= max_v {
                            vadj.set_value(max_v);
                            p_flag.set(false);
                            if let Some(b) = btn_weak.upgrade() {
                                b.set_active(false);
                            }
                            return glib::ControlFlow::Break;
                        }
                        vadj.set_value(next);
                    }
                    glib::ControlFlow::Continue
                });
            });
        }

        // Pause teleprompter cleanly when Notes window hides
        {
            let playing_ref = Rc::clone(&notes_playing);
            let play_btn_ref = notes_play_btn.clone();
            notes_win.connect_hide(move |_| {
                if playing_ref.get() {
                    playing_ref.set(false);
                    play_btn_ref.set_active(false);
                }
            });
        }

        notes_root.append(&notes_toolbar);
        notes_root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        notes_root.append(&notes_stack);
        notes_win.set_child(Some(&notes_root));

        let notes_btn = gtk4::Button::new();
        notes_btn.add_css_class("openscreen-hud-btn");
        notes_btn.set_child(Some(&lucide_image(
            VectorIcon::NotepadText,
            16,
            "#828c99",
            "document-edit-symbolic",
        )));
        notes_btn.set_tooltip_text(Some(
            &catalog.t_or("launch.tooltips.openNotes", "Speaker notes"),
        ));
        locale_reg.bind_tooltip(&notes_btn, "launch.tooltips.openNotes", "Speaker notes");
        {
            let nw = notes_win.clone();
            notes_btn.connect_clicked(move |_| {
                if nw.is_visible() {
                    nw.set_visible(false);
                } else {
                    nw.present();
                }
            });
        }

        // 11. Language Selector Popover (18 locales)
        let lang_btn = gtk4::MenuButton::new();
        lang_btn.add_css_class("flat");
        lang_btn.add_css_class("openscreen-hud-pill-btn");
        let lang_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        lang_inner.append(&lucide_image(
            VectorIcon::Languages,
            16,
            "#828c99",
            "preferences-desktop-locale-symbolic",
        ));
        let lang_code_lbl = gtk4::Label::new(Some(locale_short_code(&catalog.locale)));
        lang_inner.append(&lang_code_lbl);
        lang_btn.set_child(Some(&lang_inner));
        lang_btn.set_tooltip_text(Some(&catalog.t_or("launch.language", "Language")));
        locale_reg.bind_tooltip(&lang_btn, "launch.language", "Language");

        let lang_popover = gtk4::Popover::new();
        lang_popover.add_css_class("openscreen-hud-popover");
        if hyprland_active {
            lang_popover.add_css_class("openscreen-hud-framed");
        }
        lang_popover.set_position(gtk4::PositionType::Top);
        let lang_scroll = gtk4::ScrolledWindow::new();
        lang_scroll.set_min_content_width(210);
        lang_scroll.set_min_content_height(260);
        lang_scroll.set_max_content_height(320);
        lang_scroll.set_propagate_natural_height(true);
        lang_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        let lang_list = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let lang_checks: Rc<Vec<(&'static str, gtk4::Label, gtk4::Button)>> = Rc::new(
            SUPPORTED_LOCALES
                .iter()
                .map(|&code| {
                    let item = gtk4::Button::new();
                    item.add_css_class("flat");
                    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                    row.set_hexpand(true);
                    let name_lbl = gtk4::Label::new(Some(locale_display_name(code)));
                    name_lbl.set_xalign(0.0);
                    name_lbl.set_hexpand(true);
                    let check_lbl = gtk4::Label::new(Some(if code == catalog.locale {
                        "✓"
                    } else {
                        ""
                    }));
                    check_lbl.add_css_class("openscreen-badge-accent");
                    check_lbl.set_width_chars(2);
                    if code == catalog.locale {
                        item.add_css_class("openscreen-hud-btn-active");
                    }
                    row.append(&name_lbl);
                    row.append(&check_lbl);
                    item.set_child(Some(&row));
                    lang_list.append(&item);
                    (code, check_lbl, item)
                })
                .collect(),
        );
        for &(code, _, ref item) in lang_checks.iter() {
            let pop_ref = lang_popover.clone();
            let lbl_ref = lang_code_lbl.clone();
            let loc_cb = Rc::clone(&opts.on_locale_changed);
            let rt_lang = Rc::clone(&runtime);
            let cat_lang = Rc::clone(&hud_catalog);
            let reg_lang = Rc::clone(&locale_reg);
            let checks_ref = Rc::clone(&lang_checks);
            item.connect_clicked(move |_| {
                lbl_ref.set_text(locale_short_code(code));
                rt_lang.borrow_mut().locale = code.to_string();
                for &(c, ref chk, ref btn) in checks_ref.iter() {
                    if c == code {
                        chk.set_text("✓");
                        btn.add_css_class("openscreen-hud-btn-active");
                    } else {
                        chk.set_text("");
                        btn.remove_css_class("openscreen-hud-btn-active");
                    }
                }
                let next_cat = LocaleCatalog::load_default(code);
                apply_gtk_locale_direction(&next_cat);
                *cat_lang.borrow_mut() = next_cat.clone();
                reg_lang.apply(&next_cat);
                loc_cb(code.to_string());
                pop_ref.popdown();
            });
        }
        lang_scroll.set_child(Some(&lang_list));
        lang_popover.set_child(Some(&lang_scroll));
        lang_btn.set_popover(Some(&lang_popover));

        // 12. Hide & Quit buttons
        let hide_btn = gtk4::Button::new();
        hide_btn.add_css_class("openscreen-hud-btn");
        hide_btn.set_child(Some(&lucide_image(
            VectorIcon::Minus,
            16,
            "#828c99",
            "window-minimize-symbolic",
        )));
        hide_btn.set_tooltip_text(Some(
            &catalog.t_or("launch.tooltips.hideHUD", "Hide recording bar"),
        ));
        locale_reg.bind_tooltip(&hide_btn, "launch.tooltips.hideHUD", "Hide recording bar");

        let quit_btn = gtk4::Button::new();
        quit_btn.add_css_class("openscreen-hud-btn");
        quit_btn.add_css_class("openscreen-hud-quit");
        quit_btn.set_child(Some(&lucide_image(
            VectorIcon::Close,
            16,
            "#828c99",
            "window-close-symbolic",
        )));
        quit_btn.set_tooltip_text(Some(
            &catalog.t_or("launch.tooltips.closeApp", "Quit OpenScreen"),
        ));
        locale_reg.bind_tooltip(&quit_btn, "launch.tooltips.closeApp", "Quit OpenScreen");

        // Floating Camera Preview Window (Wayland-safe 1x1 shrink + hover controls + drag move!)
        let camera_preview = gtk4::DrawingArea::new();
        camera_preview.set_content_width(0);
        camera_preview.set_content_height(0);
        camera_preview.set_visible(false);
        mark_custom_cursor(&camera_preview);
        camera_preview.set_cursor_from_name(Some("grab"));
        {
            let rt_ref = Rc::clone(&runtime);
            camera_preview.set_draw_func(move |_area, cr, w, h| {
                draw_live_camera_frame(cr, w as f64, h as f64, &rt_ref.borrow());
            });
        }
        let floating_camera_win = gtk4::Window::builder()
            .application(app)
            .title("Camera Preview")
            .decorated(false)
            .resizable(false)
            .build();
        floating_camera_win.add_css_class("osd");
        floating_camera_win.add_css_class("openscreen-camera-bubble");

        // Drag anywhere on the camera bubble surface to move it (Wayland + X11 safe)
        {
            let cam_drag = gtk4::GestureClick::new();
            let cam_win_drag = floating_camera_win.clone();
            let cam_area_drag = camera_preview.clone();
            cam_drag.connect_pressed(move |gesture, _n, x, y| {
                if let (Some(surface), Some(device)) = (
                    cam_win_drag.surface().and_downcast::<gdk::Toplevel>(),
                    gesture.current_event_device(),
                ) {
                    let ts = gesture.current_event_time();
                    let (sx, sy) = cam_area_drag
                        .compute_point(
                            &cam_win_drag,
                            &gtk4::graphene::Point::new(x as f32, y as f32),
                        )
                        .map(|pt| (f64::from(pt.x()), f64::from(pt.y())))
                        .unwrap_or((x, y));
                    surface.begin_move(&device, 1, sx, sy, ts);
                }
            });
            camera_preview.add_controller(cam_drag);
        }

        // Hover overlay controls (`hud.cam_bubble.controls`: resize -/+, close X)
        let cam_bubble_controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        cam_bubble_controls.add_css_class("osd");
        cam_bubble_controls.add_css_class("openscreen-rec-badge");
        cam_bubble_controls.set_halign(gtk4::Align::End);
        cam_bubble_controls.set_valign(gtk4::Align::Start);
        cam_bubble_controls.set_margin_top(8);
        cam_bubble_controls.set_margin_end(8);
        cam_bubble_controls.set_visible(false);

        let cam_bubble_smaller_btn = gtk4::Button::new();
        cam_bubble_smaller_btn.add_css_class("flat");
        cam_bubble_smaller_btn.set_tooltip_text(Some("Smaller camera preview"));
        cam_bubble_smaller_btn.set_child(Some(&lucide_image(
            VectorIcon::Minus,
            13,
            "#f5f7fa",
            "zoom-out-symbolic",
        )));

        let cam_bubble_larger_btn = gtk4::Button::new();
        cam_bubble_larger_btn.add_css_class("flat");
        cam_bubble_larger_btn.set_tooltip_text(Some("Larger camera preview"));
        cam_bubble_larger_btn.set_child(Some(&lucide_image(
            VectorIcon::Plus,
            13,
            "#f5f7fa",
            "zoom-in-symbolic",
        )));

        let cam_bubble_close_btn = gtk4::Button::new();
        cam_bubble_close_btn.add_css_class("flat");
        cam_bubble_close_btn.add_css_class("openscreen-hud-quit");
        cam_bubble_close_btn.set_tooltip_text(Some("Hide camera preview"));
        cam_bubble_close_btn.set_child(Some(&lucide_image(
            VectorIcon::Close,
            13,
            "#f87171",
            "window-close-symbolic",
        )));

        cam_bubble_controls.append(&cam_bubble_smaller_btn);
        cam_bubble_controls.append(&cam_bubble_larger_btn);
        cam_bubble_controls.append(&cam_bubble_close_btn);

        let apply_cam_bubble_resize: Rc<dyn Fn(isize)> = {
            let rt_ref = Rc::clone(&runtime);
            let pol_ref = Rc::clone(&policy);
            let cam_ref = camera_preview.clone();
            let win_ref = floating_camera_win.clone();
            Rc::new(move |delta: isize| {
                let (w, h) = {
                    let mut st = rt_ref.borrow_mut();
                    let max_idx = CAMERA_BUBBLE_SIZES.len() - 1;
                    let next = if delta < 0 {
                        st.camera_bubble_size_idx
                            .saturating_sub(delta.unsigned_abs())
                    } else {
                        st.camera_bubble_size_idx
                            .saturating_add(delta as usize)
                            .min(max_idx)
                    };
                    st.camera_bubble_size_idx = next;
                    CAMERA_BUBBLE_SIZES[next]
                };
                let (pw, ph) = pol_ref.borrow().camera_preview_dimensions();
                if pw > 1 && ph > 1 {
                    cam_ref.set_content_width(w);
                    cam_ref.set_content_height(h);
                    win_ref.set_default_size(w, h);
                }
            })
        };
        {
            let resize = Rc::clone(&apply_cam_bubble_resize);
            cam_bubble_smaller_btn.connect_clicked(move |_| resize(-1));
        }
        {
            let resize = Rc::clone(&apply_cam_bubble_resize);
            cam_bubble_larger_btn.connect_clicked(move |_| resize(1));
        }
        {
            let eye_ref = cam_eye_btn.clone();
            cam_bubble_close_btn.connect_clicked(move |_| {
                eye_ref.set_active(false);
            });
        }

        let cam_overlay = gtk4::Overlay::new();
        cam_overlay.add_css_class("openscreen-camera-bubble-inner");
        cam_overlay.set_overflow(gtk4::Overflow::Hidden);
        cam_overlay.set_child(Some(&camera_preview));
        cam_overlay.add_overlay(&cam_bubble_controls);
        {
            let hover_ctrl = gtk4::EventControllerMotion::new();
            let ctrls_enter = cam_bubble_controls.clone();
            hover_ctrl.connect_enter(move |_, _, _| {
                ctrls_enter.set_visible(true);
            });
            let ctrls_leave = cam_bubble_controls.clone();
            hover_ctrl.connect_leave(move |_| {
                ctrls_leave.set_visible(false);
            });
            cam_overlay.add_controller(hover_ctrl);
        }
        floating_camera_win.set_child(Some(&cam_overlay));

        // Target-display 3..2..1 Countdown + ~1.3s Cairo Marquee Ring Overlay (PR #1632; `Escape` cancels)
        let cd_geom = CountdownOverlayGeometry::DEFAULT;
        if hyprland_active {
            let _ = crate::hyprland::preset_undecorated_window_env(
                crate::hyprland::COUNTDOWN_RULE,
                crate::hyprland::COUNTDOWN_TITLE,
            );
        }
        let countdown_title = if hyprland_active {
            crate::hyprland::COUNTDOWN_TITLE
        } else {
            "Countdown"
        };
        let countdown_win = gtk4::Window::builder()
            .application(app)
            .title(countdown_title)
            .decorated(false)
            // Keep resizable so GTK does not emit fixed min/max xdg_toplevel bounds (240x256)
            // that clamp fullscreen surfaces to a top-left box on GNOME Wayland (Mutter).
            .resizable(true)
            .default_width(cd_geom.panel_w)
            .default_height(cd_geom.panel_h)
            .build();
        countdown_win.add_css_class("openscreen-hud-window");
        countdown_win.add_css_class("openscreen-countdown-window");
        let countdown_ring_area = gtk4::DrawingArea::new();
        countdown_ring_area.set_hexpand(true);
        countdown_ring_area.set_vexpand(true);
        {
            let rt_ref = Rc::clone(&runtime);
            let cat_ref = Rc::clone(&hud_catalog);
            countdown_ring_area.set_draw_func(move |_area, cr, w, h| {
                let (phase, progress) = {
                    let st = rt_ref.borrow();
                    (st.countdown_sm.phase, st.countdown_progress)
                };
                let esc_hint = cat_ref
                    .borrow()
                    .t_or("timeline.volume.help.cancel", "Esc to cancel");
                draw_countdown_overlay(cr, w as f64, h as f64, phase, progress, &esc_hint);
            });
        }
        let countdown_label = gtk4::Label::new(Some("3"));
        countdown_label.add_css_class("osd");
        countdown_label.add_css_class("openscreen-countdown-pill");
        countdown_label.set_halign(gtk4::Align::Center);
        countdown_label.set_valign(gtk4::Align::Center);
        countdown_label.set_margin_bottom(36);
        let countdown_overlay = gtk4::Overlay::new();
        countdown_overlay.set_hexpand(true);
        countdown_overlay.set_vexpand(true);
        countdown_overlay.set_child(Some(&countdown_ring_area));
        countdown_overlay.add_overlay(&countdown_label);
        countdown_win.set_child(Some(&countdown_overlay));

        let cd_key = gtk4::EventControllerKey::new();
        {
            let rt_ref = Rc::clone(&runtime);
            let cd_win_ref = countdown_win.clone();
            let cd_lbl_ref = countdown_label.clone();
            let cd_ring_ref = countdown_ring_area.clone();
            let pill_ref = Rc::clone(&live_keystroke_pill);
            let notice_ref = status_notice.clone();
            cd_key.connect_key_pressed(move |_ctrl, keyval, _code, _mods| {
                if keyval == gdk::Key::Escape {
                    {
                        let mut st = rt_ref.borrow_mut();
                        st.countdown_active = false;
                        st.start_guard.mark_idle();
                        st.countdown_sm.cancel();
                        st.marquee_started_at = None;
                        st.marker_session.reset_for_new_take();
                        st.keystroke_session.reset_for_new_take();
                        if let Some(mon) = st.keystroke_monitor.take() {
                            mon.stop();
                        }
                        if let Some(mut cap) = st.capture.take() {
                            cap.cancel_and_cleanup();
                        }
                        if st.popover_open && st.cam_stream.is_none() {
                            if let Some(dev) = st.selected_camera.clone() {
                                st.cam_stream =
                                    Some(LiveCameraPreviewStream::start(dev, 320, 180));
                            }
                        }
                    }
                    pill_ref.hide();
                    hide_countdown_overlay_atomically(&cd_win_ref, &cd_lbl_ref, &cd_ring_ref);
                    notice_ref.set_text("Recording cancelled");
                    notice_ref.set_visible(true);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        countdown_win.add_controller(cd_key);

        // Dividers
        let div1 = make_hud_divider(false);
        let div2 = make_hud_divider(false);
        let div3 = make_hud_divider(false);
        let div4 = make_hud_divider(false);
        let div5 = make_hud_divider(false);

        bar_box.append(&drag_handle);
        bar_box.append(&div1);
        bar_box.append(&orient_btn);
        bar_box.append(&source_btn);
        bar_box.append(&div2);
        bar_box.append(&sys_audio_btn);
        bar_box.append(&capsule);
        bar_box.append(&cursor_btn);
        bar_box.append(&div3);
        bar_box.append(&record_btn);
        bar_box.append(&pause_btn);
        bar_box.append(&marker_btn);
        bar_box.append(&restart_btn);
        bar_box.append(&cancel_btn);
        bar_box.append(&studio_btn);
        bar_box.append(&notes_btn);
        // Blue self-update pill right before Language when idle (`manual-e2e-checklist.md:987-988`)
        let hud_update_btn = gtk4::Button::new();
        hud_update_btn.add_css_class("openscreen-update-btn");
        hud_update_btn.set_valign(gtk4::Align::Center);
        hud_update_btn.set_visible(false);
        let hud_prepared_update: Rc<RefCell<Option<openscreen_app::updater::PreparedUpdate>>> =
            Rc::new(RefCell::new(None));
        {
            let slot_ref = Rc::clone(&hud_prepared_update);
            let rt_ref = Rc::clone(&runtime);
            let btn_weak = hud_update_btn.downgrade();
            let guard_slot = Rc::clone(&guard_quit_slot);
            let win_weak = window.downgrade();
            hud_update_btn.connect_clicked(move |_| {
                if let (Some(prepared), Some(widget)) =
                    (slot_ref.borrow().clone(), btn_weak.upgrade())
                {
                    let cat = LocaleCatalog::load_default(&rt_ref.borrow().locale);
                    if let Some(app) = widget
                        .root()
                        .and_then(|r| r.downcast::<gtk4::Window>().ok())
                        .and_then(|w| w.application())
                        .and_then(|a| a.downcast::<adw::Application>().ok())
                    {
                        let slot_for_guard = Rc::clone(&guard_slot);
                        let win_for_guard = win_weak.clone();
                        let quit_guard: super::header_bar::UpdateQuitGuard =
                            Rc::new(move |proceed: Rc<dyn Fn()>| {
                                let guard_fn = slot_for_guard.borrow().clone();
                                if let Some(guard) = guard_fn {
                                    let parent = win_for_guard
                                        .upgrade()
                                        .filter(|win| win.is_visible())
                                        .map(|win| win.upcast::<gtk4::Widget>());
                                    guard(parent, proceed);
                                } else {
                                    proceed();
                                }
                            });
                        super::header_bar::trigger_standalone_linux_update_install(
                            &app,
                            &cat,
                            hud_install_channel,
                            &prepared,
                            Some(quit_guard),
                        );
                    } else {
                        super::header_bar::trigger_linux_update_install(
                            &widget,
                            &cat,
                            hud_install_channel,
                            &prepared,
                        );
                    }
                }
            });
        }
        if openscreen_app::updater::should_start_background_updates(hud_install_channel) {
            let (tx, rx) = std::sync::mpsc::channel::<openscreen_app::updater::PreparedUpdate>();
            std::thread::Builder::new()
                .name("openscreen-hud-bg-updater".into())
                .spawn(move || {
                    let first_ms = openscreen_app::updater::configured_first_check_delay_ms();
                    std::thread::sleep(std::time::Duration::from_millis(first_ms));
                    loop {
                        let cache = openscreen_app::updater::default_updater_cache_dir();
                        match openscreen_app::updater::check_and_prepare_update(
                            env!("CARGO_PKG_VERSION"),
                            hud_install_channel,
                            &cache,
                            None,
                        ) {
                            Ok(Some(prepared)) => {
                                if tx.send(prepared).is_err() {
                                    break;
                                }
                            }
                            Ok(None) => {}
                            Err(err) => {
                                eprintln!("[updates] HUD background check failed: {err:#}");
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(
                            openscreen_app::updater::BACKGROUND_UPDATE_INTERVAL_MS,
                        ));
                    }
                })
                .ok();
            let btn_weak = hud_update_btn.downgrade();
            let slot_ref = Rc::clone(&hud_prepared_update);
            let rt_ref = Rc::clone(&runtime);
            let on_upd_cb = Rc::clone(&opts.on_update_ready);
            glib::timeout_add_local(Duration::from_millis(500), move || {
                let Some(btn) = btn_weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                while let Ok(prepared) = rx.try_recv() {
                    let label = format!("v{}", prepared.version);
                    let inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
                    inner.append(&lucide_image(
                        VectorIcon::Download,
                        13,
                        "#ffffff",
                        "software-update-available-symbolic",
                    ));
                    inner.append(&gtk4::Label::new(Some(&label)));
                    btn.set_child(Some(&inner));
                    btn.set_tooltip_text(Some(&format!("Update to v{}", prepared.version)));
                    *slot_ref.borrow_mut() = Some(prepared.clone());
                    on_upd_cb(prepared);
                }
                let has_update = slot_ref.borrow().is_some();
                let is_recording = rt_ref.borrow().capture.is_some();
                btn.set_visible(has_update && !is_recording);
                glib::ControlFlow::Continue
            });
        }

        bar_box.append(&div4);
        bar_box.append(&hud_update_btn);
        bar_box.append(&lang_btn);
        bar_box.append(&div5);
        bar_box.append(&hide_btn);
        bar_box.append(&quit_btn);

        outer_vbox.append(&bar_box);
        window.set_child(Some(&outer_vbox));

        // Wire orientation H <-> V toggle (centering all controls cleanly in vertical mode)
        {
            let rt_ref = Rc::clone(&runtime);
            let win_ref = window.clone();
            let bar_ref = bar_box.clone();
            let cap_ref = capsule.clone();
            let src_lbl_ref = source_lbl.clone();
            let lng_lbl_ref = lang_code_lbl.clone();
            let lng_inner_ref = lang_inner.clone();
            let drag_ref = drag_handle.clone();
            let set_pop_ref = settings_popover.clone();
            let lng_pop_ref = lang_popover.clone();
            let divs = [div1, div2, div3, div4, div5];
            let center_widgets: Vec<gtk4::Widget> = vec![
                orient_btn.clone().upcast(),
                sys_audio_btn.clone().upcast(),
                mic_btn.clone().upcast(),
                camera_toggle_btn.clone().upcast(),
                cam_eye_btn.clone().upcast(),
                settings_btn.clone().upcast(),
                cursor_btn.clone().upcast(),
                record_btn.clone().upcast(),
                pause_btn.clone().upcast(),
                marker_btn.clone().upcast(),
                restart_btn.clone().upcast(),
                cancel_btn.clone().upcast(),
                studio_btn.clone().upcast(),
                notes_btn.clone().upcast(),
                lang_btn.clone().upcast(),
                hide_btn.clone().upcast(),
                quit_btn.clone().upcast(),
            ];
            let orient_btn_ref = orient_btn.clone();
            let panel_win_ref = settings_panel_win.clone();
            let cat_orient = Rc::clone(&hud_catalog);
            orient_btn.connect_clicked(move |_| {
                let vert = {
                    let mut st = rt_ref.borrow_mut();
                    st.vertical = !st.vertical;
                    st.vertical
                };
                orient_btn_ref.set_child(Some(&hud_orientation_image(vert, 16, "#828c99")));
                {
                    let cat = cat_orient.borrow();
                    let tip = if vert {
                        cat.t_or("launch.tooltips.useHorizontalTray", "Switch to horizontal bar")
                    } else {
                        cat.t_or("launch.tooltips.useVerticalTray", "Switch to vertical bar")
                    };
                    orient_btn_ref.set_tooltip_text(Some(&tip));
                }
                let orient = if vert {
                    gtk4::Orientation::Vertical
                } else {
                    gtk4::Orientation::Horizontal
                };
                bar_ref.set_orientation(orient);
                bar_ref.set_spacing(if vert { 2 } else { 4 });
                cap_ref.set_orientation(orient);
                cap_ref.set_spacing(if vert { 1 } else { 2 });
                if vert {
                    bar_ref.add_css_class("openscreen-hud-bar-vertical");
                } else {
                    bar_ref.remove_css_class("openscreen-hud-bar-vertical");
                }
                src_lbl_ref.set_visible(!vert);
                lng_lbl_ref.set_visible(!vert);
                let align = if vert {
                    gtk4::Align::Center
                } else {
                    gtk4::Align::Fill
                };
                drag_ref.set_size_request(if vert { 20 } else { 24 }, if vert { 18 } else { 24 });
                drag_ref.set_halign(gtk4::Align::Center);
                drag_ref.set_margin_start(if vert { 0 } else { 4 });
                drag_ref.set_margin_end(if vert { 0 } else { 2 });
                drag_ref.set_margin_top(if vert { 1 } else { 0 });
                drag_ref.set_margin_bottom(if vert { 1 } else { 0 });
                cap_ref.set_halign(align);
                lng_inner_ref.set_halign(gtk4::Align::Center);
                let pop_pos = if vert {
                    gtk4::PositionType::Right
                } else {
                    gtk4::PositionType::Top
                };
                set_pop_ref.set_position(pop_pos);
                lng_pop_ref.set_position(pop_pos);
                for w in &center_widgets {
                    w.set_halign(if vert {
                        gtk4::Align::Center
                    } else {
                        gtk4::Align::Fill
                    });
                }
                for d in &divs {
                    if vert {
                        d.remove_css_class("openscreen-hud-divider");
                        d.add_css_class("openscreen-hud-divider-h");
                        d.set_halign(gtk4::Align::Center);
                    } else {
                        d.remove_css_class("openscreen-hud-divider-h");
                        d.add_css_class("openscreen-hud-divider");
                        d.set_halign(gtk4::Align::Fill);
                    }
                }
                // Release cached size so the non-resizable HUD shrinks/expands cleanly on H <-> V pivot,
                // then clamp its X11 screen position into the active monitor work area (LIN-A3 / LIN-10).
                win_ref.set_default_size(-1, -1);
                let win_clamp = win_ref.downgrade();
                let bar_reanchor = bar_ref.downgrade();
                let panel_reanchor = panel_win_ref.as_ref().map(glib::object::ObjectExt::downgrade);
                glib::idle_add_local_once(move || {
                    if let Some(w) = win_clamp.upgrade() {
                        clamp_x11_hud_window_to_monitor(&w);
                        if hyprland_active {
                            if let Some(bar_w) = bar_reanchor.upgrade() {
                                let bar_size = measure_hyprland_size(&bar_w);
                                let _ = crate::hyprland::preset_hud_bar_env(bar_size);
                                let panel_open = panel_reanchor
                                    .as_ref()
                                    .and_then(glib::WeakRef::upgrade)
                                    .is_some_and(|p| p.is_visible());
                                spawn_hyprland_bar_placement(bar_size, panel_open);
                            }
                        }
                    }
                });
            });
        }

        // Wire SysAudio, Mic, Cursor toggles
        {
            let rt_ref = Rc::clone(&runtime);
            sys_audio_btn.connect_toggled(move |btn| {
                let on = btn.is_active();
                rt_ref.borrow_mut().system_audio = on;
                btn.set_child(Some(&lucide_image(
                    if on {
                        VectorIcon::Volume2
                    } else {
                        VectorIcon::VolumeX
                    },
                    16,
                    if on { crate::theme::BRAND_HEX } else { "#828c99" },
                    "audio-volume-high-symbolic",
                )));
            });
        }
        {
            let rt_ref = Rc::clone(&runtime);
            let aec_row_ref = aec_row.clone();
            mic_btn.connect_toggled(move |btn| {
                let on = btn.is_active();
                rt_ref.borrow_mut().mic_enabled = on;
                aec_row_ref.set_visible(on);
                btn.set_child(Some(&lucide_image(
                    if on {
                        VectorIcon::Mic
                    } else {
                        VectorIcon::MicOff
                    },
                    16,
                    if on { crate::theme::BRAND_HEX } else { "#828c99" },
                    "audio-input-microphone-symbolic",
                )));
            });
        }
        {
            let rt_ref = Rc::clone(&runtime);
            let cat_cur = Rc::clone(&hud_catalog);
            cursor_btn.connect_toggled(move |btn| {
                let on = btn.is_active();
                rt_ref.borrow_mut().editable_cursor = on;
                {
                    let cat = cat_cur.borrow();
                    let tip = if on {
                        cat.t_or(
                            "launch.cursor.editableTip",
                            "Editable cursor (hide OS cursor & record cursor sidecar)",
                        )
                    } else {
                        cat.t_or("launch.cursor.systemTip", "System cursor")
                    };
                    btn.set_tooltip_text(Some(&tip));
                }
                if on {
                    btn.remove_css_class("openscreen-hud-btn");
                    btn.add_css_class("openscreen-hud-cursor-active");
                    btn.set_child(Some(&lucide_image(
                        VectorIcon::MousePointer2,
                        16,
                        "#08090d",
                        "input-mouse-symbolic",
                    )));
                } else {
                    btn.remove_css_class("openscreen-hud-cursor-active");
                    btn.add_css_class("openscreen-hud-btn");
                    btn.set_child(Some(&lucide_image(
                        VectorIcon::MousePointer2,
                        16,
                        "#828c99",
                        "input-mouse-symbolic",
                    )));
                }
            });
        }

        // Wire Camera toggle + Eye toggle (Wayland 1x1 shrink preserved!)
        {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let cam_ref = camera_preview.clone();
            let cam_win_ref = floating_camera_win.clone();
            let eye_ref = cam_eye_btn.clone();
            camera_toggle_btn.connect_toggled(move |btn| {
                let active = btn.is_active();
                btn.set_child(Some(&lucide_image(
                    if active {
                        VectorIcon::Camera
                    } else {
                        VectorIcon::CameraOff
                    },
                    16,
                    if active { crate::theme::BRAND_HEX } else { "#828c99" },
                    "camera-web-symbolic",
                )));
                // Keep floating camera-preview toggle hidden on Linux (preview stays inside Device Settings).
                eye_ref.set_visible(false);

                let (pw, ph) = {
                    let mut p = pol_ref.borrow_mut();
                    p.camera_active = active;
                    p.camera_collapsed = false;
                    p.camera_preview_dimensions()
                };
                let (w, h) = if pw > 1 && ph > 1 {
                    let idx = rt_ref.borrow().camera_bubble_size_idx;
                    CAMERA_BUBBLE_SIZES[idx.min(CAMERA_BUBBLE_SIZES.len() - 1)]
                } else {
                    (pw, ph)
                };
                // Floating live camera preview window is disabled on Linux so it never bakes into
                // PipeWire captures or gets buried behind other windows on GNOME Wayland.
                cam_ref.set_visible(false);
                cam_ref.set_content_width(w);
                cam_ref.set_content_height(h);
                cam_win_ref.set_visible(false);

                if !active && !rt_ref.borrow().popover_open {
                    rt_ref.borrow_mut().cam_stream = None;
                }
            });
        }
        {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let cam_ref = camera_preview.clone();
            let cam_win_ref = floating_camera_win.clone();
            cam_eye_btn.connect_toggled(move |btn| {
                let show = btn.is_active();
                rt_ref.borrow_mut().camera_preview_visible = show;
                btn.set_child(Some(&lucide_image(
                    if show {
                        VectorIcon::Eye
                    } else {
                        VectorIcon::EyeOff
                    },
                    16,
                    if show { crate::theme::BRAND_HEX } else { "#828c99" },
                    "view-reveal-symbolic",
                )));
                let (pw, ph) = {
                    let mut p = pol_ref.borrow_mut();
                    p.camera_collapsed = !show;
                    p.camera_preview_dimensions()
                };
                let (w, h) = if pw > 1 && ph > 1 {
                    let idx = rt_ref.borrow().camera_bubble_size_idx;
                    CAMERA_BUBBLE_SIZES[idx.min(CAMERA_BUBBLE_SIZES.len() - 1)]
                } else {
                    (pw, ph)
                };
                if w > 0 && h > 0 {
                    cam_ref.set_content_width(w);
                    cam_ref.set_content_height(h);
                    if w > 1 && h > 1 {
                        cam_win_ref.set_default_size(w, h);
                    }
                }
                // Floating live camera preview window is disabled on Linux.
                cam_win_ref.set_visible(false);
            });
        }

        // Helper closure to switch HUD controls between Idle and Recording states
        let pre_take_widgets: Vec<gtk4::Widget> = vec![
            source_btn.clone().upcast(),
            sys_audio_btn.clone().upcast(),
            mic_btn.clone().upcast(),
            camera_toggle_btn.clone().upcast(),
            settings_btn.clone().upcast(),
            cursor_btn.clone().upcast(),
        ];

        let sync_marker_badge: Rc<dyn Fn()> = {
            let rt_ref = Rc::clone(&runtime);
            let badge_ref = marker_badge_label.clone();
            Rc::new(move || {
                let text = rt_ref.borrow().marker_session.badge_text();
                if let Some(txt) = text {
                    badge_ref.set_text(&txt);
                    badge_ref.set_visible(true);
                } else {
                    badge_ref.set_text("");
                    badge_ref.set_visible(false);
                }
            })
        };

        let restart_prompt: Rc<RefCell<Option<adw::AlertDialog>>> = Rc::default();

        let apply_recording_visuals = {
            let prompt_ref = Rc::clone(&restart_prompt);
            let rec_btn_ref = record_btn.clone();
            let rec_icon_ref = rec_icon_box.clone();
            let rec_lbl_ref = record_label.clone();
            let pause_ref = pause_btn.clone();
            let marker_ref = marker_btn.clone();
            let marker_badge_ref = marker_badge_label.clone();
            let rt_vis = Rc::clone(&runtime);
            let cat_vis = Rc::clone(&hud_catalog);
            let restart_ref = restart_btn.clone();
            let cancel_ref = cancel_btn.clone();
            let studio_ref = studio_btn.clone();
            let upd_btn_ref = hud_update_btn.clone();
            let upd_slot_ref = Rc::clone(&hud_prepared_update);
            let dev_upd_btn_ref = check_updates_btn.clone();
            let dev_upd_sep_ref = check_updates_sep.clone();
            let allow_upd_check = !hud_install_channel.platform_owns_updates();
            let locked = pre_take_widgets.clone();
            Rc::new(move |recording: bool, paused: bool| {
                if !recording {
                    // The take ended some other way, so the question no longer applies. Taken
                    // first, so that closing it does not count as an answer.
                    let prompt = prompt_ref.borrow_mut().take();
                    if let Some(prompt) = prompt {
                        prompt.force_close();
                    }
                }
                for w in &locked {
                    w.set_sensitive(!recording);
                    w.set_opacity(if recording { 0.5 } else { 1.0 });
                }
                let saving = rt_vis.borrow().saving_recording;
                let marker_active = recording && !paused && !saving;
                pause_ref.set_visible(recording);
                marker_ref.set_visible(recording);
                marker_ref.set_sensitive(marker_active);
                marker_ref.set_opacity(if marker_active { 1.0 } else { 0.45 });
                if !recording {
                    marker_badge_ref.set_text("");
                    marker_badge_ref.set_visible(false);
                }
                restart_ref.set_visible(recording);
                cancel_ref.set_visible(recording);
                studio_ref.set_visible(!recording);
                upd_btn_ref.set_visible(!recording && upd_slot_ref.borrow().is_some());
                dev_upd_btn_ref.set_visible(!recording && allow_upd_check);
                dev_upd_sep_ref.set_visible(!recording && allow_upd_check);
                rec_lbl_ref.set_visible(recording);

                while let Some(ch) = rec_icon_ref.first_child() {
                    rec_icon_ref.remove(&ch);
                }
                rec_btn_ref.remove_css_class("openscreen-record-btn");
                rec_btn_ref.remove_css_class("openscreen-record-btn-recording");
                rec_btn_ref.remove_css_class("openscreen-record-btn-paused");
                let cat = cat_vis.borrow();
                if recording {
                    rec_btn_ref.set_tooltip_text(Some(
                        &cat.t_or("launch.recording.stop", "Stop recording"),
                    ));
                    if paused {
                        rec_btn_ref.add_css_class("openscreen-record-btn-paused");
                        rec_icon_ref.append(&lucide_image(
                            VectorIcon::RecordDot,
                            14,
                            "#fbbf24",
                            "media-record-symbolic",
                        ));
                        pause_ref.set_tooltip_text(Some(
                            &cat.t_or("launch.tooltips.resumeRecording", "Resume recording"),
                        ));
                        pause_ref.set_child(Some(&lucide_image(
                            VectorIcon::Play,
                            16,
                            "#fbbf24",
                            "media-playback-start-symbolic",
                        )));
                    } else {
                        rec_btn_ref.add_css_class("openscreen-record-btn-recording");
                        rec_icon_ref.append(&lucide_image(
                            VectorIcon::RecordDot,
                            14,
                            "#ef4444",
                            "media-record-symbolic",
                        ));
                        pause_ref.set_tooltip_text(Some(
                            &cat.t_or("launch.tooltips.pauseRecording", "Pause recording"),
                        ));
                        pause_ref.set_child(Some(&lucide_image(
                            VectorIcon::Pause,
                            16,
                            "#f5f7fa",
                            "media-playback-pause-symbolic",
                        )));
                    }
                } else {
                    rec_btn_ref.add_css_class("openscreen-record-btn");
                    rec_btn_ref.set_tooltip_text(Some(
                        &cat.t_or("launch.recording.start", "Start recording"),
                    ));
                    rec_icon_ref.append(&lucide_image(
                        VectorIcon::RecordDot,
                        14,
                        "#ef4444",
                        "media-record-symbolic",
                    ));
                    rec_lbl_ref.set_text("");
                    pause_ref.set_tooltip_text(Some(
                        &cat.t_or("launch.tooltips.pauseRecording", "Pause recording"),
                    ));
                }
            })
        };

        // Start a real PipeWire capture session (with target-display 3..2..1 countdown + ~1.3s marquee ring).
        // `is_restart`: true only when invoked by Restart take, which replays the one-shot
        // Hyprland restore token and bypasses the fresh-start guard held by Restart itself.
        let quit_guard = Rc::new(RefCell::new(RecordingQuitGuard::default()));
        let begin_recording_session: Rc<dyn Fn(bool)> = {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let qg_ref = Rc::clone(&quit_guard);
            let cfg_dir = opts.config_dir.clone();
            let vis_fn = Rc::clone(&apply_recording_visuals);
            let sync_badge_fn = Rc::clone(&sync_marker_badge);
            let rec_lbl_ref = record_label.clone();
            let notice_ref = status_notice.clone();
            let cd_win_ref = countdown_win.clone();
            let cd_lbl_ref = countdown_label.clone();
            let cd_ring_ref = countdown_ring_area.clone();
            let pill_ref = Rc::clone(&live_keystroke_pill);
            let toggle_cb = Rc::clone(&opts.on_toggle_record);
            let close_settings_ui = Rc::clone(&close_device_settings_ui);
            let hud = window.downgrade();

            Rc::new(move |is_restart: bool| {
                let restore_token = {
                    let mut st = rt_ref.borrow_mut();
                    if st.capture.is_some() || st.saving_recording {
                        return;
                    }
                    if !is_restart && !st.start_guard.can_start_fresh() {
                        return;
                    }
                    st.start_guard.consume_restore_token(is_restart)
                };
                close_settings_ui();
                qg_ref.borrow_mut().reset();
                let rec_dir = {
                    let st = rt_ref.borrow();
                    st.recordings_dir.clone().unwrap_or_else(|| {
                        let persisted = load_persisted_settings(&cfg_dir);
                        let custom = persisted
                            .recordings_dir
                            .as_deref()
                            .or(persisted.recording_prefs.recordings_dir.as_deref());
                        resolve_effective_recordings_dir(&cfg_dir, custom)
                    })
                };
                let _ = std::fs::create_dir_all(&rec_dir);
                let low_space = gtk4::gio::File::for_path(&rec_dir)
                    .query_filesystem_info("filesystem::free", gtk4::gio::Cancellable::NONE)
                    .ok()
                    .and_then(|info| low_recording_space_mib(info.attribute_uint64("filesystem::free")));
                if let Some(mib) = low_space {
                    rt_ref.borrow_mut().start_guard.mark_idle();
                    let catalog = LocaleCatalog::load_default(&rt_ref.borrow().locale);
                    gtk4::AlertDialog::builder()
                        .message(catalog.t_with(
                            "dialogs.recording.lowDiskSpace",
                            &[("availableMb", &mib.to_string())],
                        ))
                        .buttons([catalog.t_or("common.actions.close", "Close")])
                        .build()
                        .show(hud.upgrade().as_ref());
                    return;
                }
                let stamp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                let out_path = rec_dir.join(format!("recording-{stamp}.mp4"));

                let (sys_aud, mic_on, aec_on, mic_dev, editable, use_cd, cam_cfg) = {
                    let cam_enabled = pol_ref.borrow().camera_active;
                    let mut st = rt_ref.borrow_mut();
                    let resolved_mic = st
                        .selected_mic
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"))
                        .map(ToOwned::to_owned);
                    let webcam_cfg = if cam_enabled {
                        st.selected_camera.clone().map(|device_path| {
                            // Release standalone preview V4L2 handle before recording so the
                            // webcam recorder opens `/dev/videoN` exclusively and tees live
                            // 16:9 preview frames back to the floating bubble without `EBUSY`.
                            st.cam_stream = None;
                            WebcamCaptureConfig {
                                device_path,
                                output_path: derive_webcam_output_path(&out_path),
                                quality: st.camera_quality.clone(),
                                emit_preview_frames: true,
                            }
                        })
                    } else {
                        None
                    };
                    (
                        st.system_audio,
                        st.mic_enabled,
                        st.echo_cancellation,
                        resolved_mic,
                        st.editable_cursor,
                        st.countdown_enabled,
                        webcam_cfg,
                    )
                };

                let source = if x11 {
                    let Some(monitor) = hud.upgrade().and_then(|w| {
                        w.surface()
                            .and_then(|s| s.display().monitor_at_surface(&s))
                            .or_else(|| {
                                gtk4::prelude::WidgetExt::display(&w)
                                    .monitors()
                                    .item(0)
                                    .and_downcast::<gdk::Monitor>()
                            })
                    }) else {
                        notice_ref.set_text("No X11 monitor found");
                        notice_ref.set_visible(true);
                        return;
                    };
                    let bounds = monitor.geometry();
                    let scale = monitor.scale_factor();
                    Some(X11Source::Display {
                        x: bounds.x() * scale,
                        y: bounds.y() * scale,
                        width: (bounds.width() * scale) as u32,
                        height: (bounds.height() * scale) as u32,
                    })
                } else {
                    None
                };
                let req = NativeLinuxRecordingRequest {
                    source,
                    output_path: Some(out_path),
                    cursor_mode: Some(
                        if editable {
                            CursorCaptureMode::Metadata
                        } else {
                            CursorCaptureMode::Embedded
                        }
                        .as_str()
                        .to_string(),
                    ),
                    sample_interval_ms: Some(16),
                    defer_start: true,
                    restore_token,
                    persist_grant: hyprland_active,
                    probe_only: false,
                    capture_aec_reference: mic_on && !sys_aud && aec_on,
                    video: VideoCaptureConfig {
                        fps: 60,
                        bitrate: None,
                    },
                    audio: AudioCaptureConfig {
                        system: SystemAudioConfig { enabled: sys_aud },
                        microphone: MicCaptureConfig {
                            enabled: mic_on,
                            device_name: mic_dev,
                            gain: Some(1.0),
                        },
                    },
                };

                if let Some(helper) = discover_pipewire_helper() {
                    match PipeWireCaptureProcess::spawn_with_webcam(&helper, &req, cam_cfg) {
                        Ok(mut proc) => {
                            proc.set_echo_cancellation_pre_enabled(aec_on && mic_on);
                            let mut st = rt_ref.borrow_mut();
                            st.capture = Some(proc);
                            st.start_guard.mark_capture_spawned();
                            notice_ref.set_visible(false);
                        }
                        Err(err) => {
                            notice_ref.set_text(&format!("Capture failed: {err}"));
                            notice_ref.set_visible(true);
                            pol_ref.borrow_mut().recording = false;
                            {
                                let mut st = rt_ref.borrow_mut();
                                st.start_guard.mark_idle();
                                if st.popover_open && st.cam_stream.is_none() {
                                    if let Some(dev) = st.selected_camera.clone() {
                                        st.cam_stream =
                                            Some(LiveCameraPreviewStream::start(dev, 320, 180));
                                    }
                                }
                            }
                            vis_fn(false, false);
                            return;
                        }
                    }
                } else {
                    rt_ref.borrow_mut().start_guard.mark_idle();
                    notice_ref.set_text("openscreen-pipewire-helper not found");
                    notice_ref.set_visible(true);
                    return;
                }

                {
                    let mut st = rt_ref.borrow_mut();
                    st.countdown_active = true;
                    st.countdown_progress = 1.0;
                    st.countdown_sm.cancel();
                    st.marquee_started_at = None;
                    st.marker_session.reset_for_new_take();
                    st.keystroke_session.reset_for_new_take();
                    st.saving_recording = false;
                    st.pause_in_flight = false;
                    if let Some(mon) = st.keystroke_monitor.take() {
                        mon.stop();
                    }
                }
                pill_ref.hide();
                sync_badge_fn();
                cd_lbl_ref.set_text("3");
                cd_ring_ref.queue_draw();

                // Poll capture events, target-display countdown + marquee ring (#1632),
                // tabular MM:SS timer, and opt-in keystroke monitor (#1633) at ~30 Hz.
                let rt_poll = Rc::clone(&rt_ref);
                let pol_poll = Rc::clone(&pol_ref);
                let vis_poll = Rc::clone(&vis_fn);
                let sync_badge_poll = Rc::clone(&sync_badge_fn);
                let lbl_poll = rec_lbl_ref.clone();
                let notice_poll = notice_ref.clone();
                let cd_w = cd_win_ref.clone();
                let cd_l = cd_lbl_ref.clone();
                let cd_r = cd_ring_ref.clone();
                let pill_poll = Rc::clone(&pill_ref);
                let hud_ref = hud.clone();
                let t_cb = Rc::clone(&toggle_cb);
                let mut overlay_started = false;
                let mut hud_hidden_for_start = false;
                let mut countdown_sec_started: Option<Instant> = None;
                let mut clear_wait_until: Option<Instant> = None;
                let mut start_after: Option<Instant> = None;
                let mut last_timer_text = String::new();

                glib::timeout_add_local(Duration::from_millis(33), move || {
                    let mut live_keystroke_labels: Vec<String> = Vec::new();
                    let mut flow = glib::ControlFlow::Continue;
                    {
                        let mut st_guard = rt_poll.borrow_mut();
                        let st = &mut *st_guard;
                        let mut source_ready = false;
                        let mut err_event: Option<(Option<String>, String)> = None;
                        let mut child_exited_early = false;
                        let mut source_rect: Option<(i32, i32, i32, i32)> = None;
                        if let Some(cap) = st.capture.as_mut() {
                            for ev in cap.poll_events() {
                                match ev {
                                    PipeWireHelperEvent::SourceSelected { .. } => {
                                        source_ready = true;
                                    }
                                    PipeWireHelperEvent::Error { code, message } => {
                                        err_event = Some((code, message));
                                    }
                                    _ => {}
                                }
                            }
                            if cap.is_source_selected() {
                                source_ready = true;
                            }
                            source_rect = cap.source_monitor_rect();
                            if err_event.is_none()
                                && st.countdown_active
                                && !source_ready
                                && cap.has_exited()
                            {
                                child_exited_early = true;
                            }
                        }
                        if let Some((code, msg)) = err_event {
                            let cancelled = is_portal_cancelled_error(code.as_deref(), &msg);
                            let is_fr = st.locale.starts_with("fr");
                            st.countdown_active = false;
                            st.start_guard.mark_idle();
                            st.countdown_sm.cancel();
                            st.marquee_started_at = None;
                            if let Some(mon) = st.keystroke_monitor.take() {
                                mon.stop();
                            }
                            st.capture = None;
                            drop(st_guard);
                            pill_poll.hide();
                            hide_countdown_overlay_atomically(&cd_w, &cd_l, &cd_r);
                            pol_poll.borrow_mut().recording = false;
                            vis_poll(false, false);
                            if pol_poll.borrow_mut().show_bar() == HudWindowCommand::ShowAndPresent {
                                if let Some(w) = hud_ref.upgrade() {
                                    w.set_visible(true);
                                    w.present();
                                }
                            }
                            t_cb(false);
                            if cancelled {
                                let cancel_txt = if is_fr {
                                    "Sélection de l'écran annulée"
                                } else {
                                    "Screen selection cancelled"
                                };
                                notice_poll.set_text(cancel_txt);
                                notice_poll.set_visible(true);
                                let n_hide = notice_poll.clone();
                                let expected = cancel_txt.to_string();
                                glib::timeout_add_local_once(
                                    Duration::from_millis(2600),
                                    move || {
                                        if n_hide.text() == expected {
                                            n_hide.set_visible(false);
                                        }
                                    },
                                );
                            } else {
                                notice_poll.set_text(&format!("Recording error: {msg}"));
                                notice_poll.set_visible(true);
                            }
                            return glib::ControlFlow::Break;
                        }
                        if child_exited_early {
                            let last_err = st.capture.as_ref().and_then(|c| c.last_error());
                            let cancelled = last_err
                                .as_deref()
                                .map(|m| is_portal_cancelled_error(None, m))
                                .unwrap_or(true);
                            let is_fr = st.locale.starts_with("fr");
                            st.countdown_active = false;
                            st.start_guard.mark_idle();
                            st.countdown_sm.cancel();
                            st.marquee_started_at = None;
                            if let Some(mon) = st.keystroke_monitor.take() {
                                mon.stop();
                            }
                            st.capture = None;
                            drop(st_guard);
                            pill_poll.hide();
                            hide_countdown_overlay_atomically(&cd_w, &cd_l, &cd_r);
                            pol_poll.borrow_mut().recording = false;
                            vis_poll(false, false);
                            if pol_poll.borrow_mut().show_bar() == HudWindowCommand::ShowAndPresent {
                                if let Some(w) = hud_ref.upgrade() {
                                    w.set_visible(true);
                                    w.present();
                                }
                            }
                            t_cb(false);
                            if cancelled {
                                let cancel_txt = if is_fr {
                                    "Sélection de l'écran annulée"
                                } else {
                                    "Screen selection cancelled"
                                };
                                notice_poll.set_text(cancel_txt);
                                notice_poll.set_visible(true);
                                let n_hide = notice_poll.clone();
                                let expected = cancel_txt.to_string();
                                glib::timeout_add_local_once(
                                    Duration::from_millis(2600),
                                    move || {
                                        if n_hide.text() == expected {
                                            n_hide.set_visible(false);
                                        }
                                    },
                                );
                            } else if let Some(msg) = last_err {
                                notice_poll.set_text(&format!("Recording error: {msg}"));
                                notice_poll.set_visible(true);
                            }
                            return glib::ControlFlow::Break;
                        }

                        if st.countdown_active {
                            if !source_ready {
                                return glib::ControlFlow::Continue;
                            }
                            if let Some(deadline) = clear_wait_until {
                                if Instant::now() < deadline {
                                    return glib::ControlFlow::Continue;
                                }
                                clear_wait_until = None;
                                hud_hidden_for_start = true;
                                // Drop `rt_poll` BEFORE hiding the HUD so synchronous `window.connect_hide`
                                // -> `on_device_settings_closed` never re-enters `runtime.borrow_mut()`.
                                drop(st_guard);
                                cd_w.unfullscreen();
                                cd_w.unmaximize();
                                cd_w.set_visible(false);
                                let (should_hide_bar, delay) = {
                                    let mut p = pol_poll.borrow_mut();
                                    (
                                        p.hide_bar() == HudWindowCommand::Hide,
                                        capture_delay(p.session),
                                    )
                                };
                                if should_hide_bar {
                                    if let Some(w) = hud_ref.upgrade() {
                                        w.set_visible(false);
                                    }
                                }
                                if !delay.is_zero() {
                                    start_after = Some(Instant::now() + delay);
                                    return glib::ControlFlow::Continue;
                                }
                                st_guard = rt_poll.borrow_mut();
                            }
                            if let Some(deadline) = start_after {
                                if Instant::now() < deadline {
                                    return glib::ControlFlow::Continue;
                                }
                                start_after = None;
                            }

                            if use_cd && !overlay_started {
                                overlay_started = true;
                                {
                                    let st = &mut *st_guard;
                                    let _ = st.countdown_sm.begin(3);
                                    st.countdown_progress = 1.0;
                                    st.marquee_started_at = None;
                                }
                                countdown_sec_started = Some(Instant::now());
                                drop(st_guard);
                                cd_l.set_text("3");
                                cd_l.set_visible(true);
                                if hyprland_active {
                                    let _ = crate::hyprland::preset_undecorated_window_env(
                                        crate::hyprland::COUNTDOWN_RULE,
                                        crate::hyprland::COUNTDOWN_TITLE,
                                    );
                                }
                                let hud_opt = hud_ref.upgrade();
                                show_countdown_overlay_on_target_display(
                                    &cd_w,
                                    hud_opt.as_ref(),
                                    source_rect,
                                );
                                cd_r.queue_draw();
                                return glib::ControlFlow::Continue;
                            }

                            if use_cd {
                                let st = &mut *st_guard;
                                match st.countdown_sm.phase {
                                    CountdownOverlayPhase::Counting { run_id, .. } => {
                                        let elapsed_ms = countdown_sec_started
                                            .map(|t| t.elapsed().as_secs_f64() * 1000.0)
                                            .unwrap_or(0.0);
                                        if elapsed_ms >= 1000.0 {
                                            countdown_sec_started = Some(Instant::now());
                                            match st.countdown_sm.tick_countdown_second(run_id) {
                                                CountdownOverlayPhase::Counting {
                                                    value, ..
                                                } => {
                                                    st.countdown_progress = 1.0;
                                                    cd_l.set_text(&value.to_string());
                                                }
                                                CountdownOverlayPhase::Marquee { .. } => {
                                                    // Hide digit immediately when marquee sweep begins (#1632)
                                                    st.countdown_progress = 0.0;
                                                    st.marquee_started_at = Some(Instant::now());
                                                    cd_l.set_visible(false);
                                                }
                                                CountdownOverlayPhase::Hidden => {}
                                            }
                                        } else {
                                            st.countdown_progress =
                                                (1.0 - elapsed_ms / 1000.0).clamp(0.0, 1.0);
                                        }
                                        drop(st_guard);
                                        cd_r.queue_draw();
                                        return glib::ControlFlow::Continue;
                                    }
                                    CountdownOverlayPhase::Marquee { run_id, .. } => {
                                        let marquee_ms = st
                                            .marquee_started_at
                                            .map(|t| t.elapsed().as_millis() as u64)
                                            .unwrap_or(0);
                                        let finished =
                                            st.countdown_sm.tick_marquee(run_id, marquee_ms);
                                        drop(st_guard);
                                        cd_r.queue_draw();
                                        if finished {
                                            // Atomic surface clear frame before unmapping & arming capture (#1632)
                                            cd_l.set_visible(false);
                                            cd_r.queue_draw();
                                            clear_wait_until =
                                                Some(Instant::now() + Duration::from_millis(50));
                                        }
                                        return glib::ControlFlow::Continue;
                                    }
                                    CountdownOverlayPhase::Hidden => {}
                                }
                            } else if !hud_hidden_for_start {
                                // Countdown disabled: drop `runtime` BEFORE hiding HUD so
                                // `window.connect_hide` never re-enters `runtime.borrow_mut()`.
                                hud_hidden_for_start = true;
                                drop(st_guard);
                                cd_w.set_visible(false);
                                let (should_hide_bar, delay) = {
                                    let mut p = pol_poll.borrow_mut();
                                    (
                                        p.hide_bar() == HudWindowCommand::Hide,
                                        capture_delay(p.session),
                                    )
                                };
                                if should_hide_bar {
                                    if let Some(w) = hud_ref.upgrade() {
                                        w.set_visible(false);
                                    }
                                }
                                if !delay.is_zero() {
                                    start_after = Some(Instant::now() + delay);
                                    return glib::ControlFlow::Continue;
                                }
                                st_guard = rt_poll.borrow_mut();
                            }

                            let st = &mut *st_guard;
                            st.countdown_active = false;
                            st.marquee_started_at = None;
                            if let Some(cap) = st.capture.as_mut() {
                                if let Err(e) = cap.start_deferred_recording() {
                                    st.start_guard.mark_idle();
                                    st.capture = None;
                                    drop(st_guard);
                                    pol_poll.borrow_mut().show_bar();
                                    if let Some(w) = hud_ref.upgrade() {
                                        w.present();
                                    }
                                    notice_poll.set_text(&format!("Recording error: {e}"));
                                    notice_poll.set_visible(true);
                                    return glib::ControlFlow::Break;
                                }
                            }
                            if st.keystroke_overlay_enabled && st.keystroke_monitor.is_none() {
                                st.keystroke_monitor = Some(LinuxKeystrokeMonitor::start());
                            }
                            st.start_guard.mark_recording_started();
                            drop(st_guard);
                            pol_poll.borrow_mut().recording = true;
                            vis_poll(true, false);
                            sync_badge_poll();
                            last_timer_text = "00:00".to_string();
                            lbl_poll.set_text(&last_timer_text);
                            t_cb(true);
                            return glib::ControlFlow::Continue;
                        }

                        if !pol_poll.borrow().recording {
                            flow = glib::ControlFlow::Break;
                        } else {
                            let (timer_secs, elapsed_ms, is_paused) = st
                                .capture
                                .as_ref()
                                .map(|cap| {
                                    let dur = cap.active_elapsed();
                                    (dur.as_secs(), dur.as_millis() as u64, cap.is_paused())
                                })
                                .unwrap_or((0, 0, false));
                            let mm = timer_secs / 60;
                            let ss = timer_secs % 60;
                            let txt = format!("{mm:02}:{ss:02}");
                            if txt != last_timer_text {
                                lbl_poll.set_text(&txt);
                                last_timer_text = txt;
                            }
                            if let Some(samples) = st
                                .keystroke_monitor
                                .as_ref()
                                .map(LinuxKeystrokeMonitor::poll_samples)
                            {
                                for s in samples {
                                    if s.is_down {
                                        if let Some(ev) = st.keystroke_session.on_key_down(
                                            elapsed_ms,
                                            Some(s.pressed_at_mono_ms),
                                            s.vk,
                                            s.modifiers,
                                            s.extended,
                                            false,
                                            is_paused,
                                            false,
                                        ) {
                                            live_keystroke_labels.push(ev.label);
                                        }
                                    } else {
                                        st.keystroke_session.on_key_up(s.vk, s.extended);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(last_label) = live_keystroke_labels.last() {
                        pill_poll.show_label(last_label);
                    }
                    flow
                });
            })
        };

        // Shared Stop Recording action (used by HUD Stop button & global StopRecording hotkey #1809)
        let stop_recording_fn: Rc<dyn Fn() -> bool> = {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let vis_fn = Rc::clone(&apply_recording_visuals);
            let sync_badge = Rc::clone(&sync_marker_badge);
            let pill_ref = Rc::clone(&live_keystroke_pill);
            let toggle_cb = Rc::clone(&opts.on_toggle_record);
            let finish_cb = Rc::clone(&opts.on_recording_finished);
            let notice_ref = status_notice.clone();
            let win_ref = window.clone();

            Rc::new(move || {
                if !pol_ref.borrow().recording {
                    return false;
                }
                let (
                    cap_opt,
                    auto_zoom,
                    add_to_proj,
                    mut pending_markers,
                    mut pending_keystrokes,
                ) = {
                    let mut st = rt_ref.borrow_mut();
                    st.saving_recording = true;
                    st.start_guard.mark_idle();
                    drain_and_stop_keystroke_monitor(&mut st);
                    (
                        st.capture.take(),
                        st.auto_zoom,
                        st.add_to_current_project,
                        std::mem::take(&mut st.marker_session),
                        std::mem::take(&mut st.keystroke_session),
                    )
                };
                pill_ref.hide();
                sync_badge();
                pol_ref.borrow_mut().recording = false;
                vis_fn(false, false);
                toggle_cb(false);
                if let Some(mut cap) = cap_opt {
                    notice_ref.set_text("Saving recording…");
                    notice_ref.set_visible(true);
                    match cap.stop_and_finalize(auto_zoom) {
                        Ok(rec) => {
                            let _ = pending_markers.flush_to_sidecar(&rec.screen_path);
                            let _ = pending_keystrokes.flush_to_sidecar(&rec.screen_path, "linux");
                            rt_ref.borrow_mut().saving_recording = false;
                            notice_ref.set_visible(false);
                            win_ref.set_visible(false);
                            finish_cb(rec, add_to_proj);
                        }
                        Err(err) => {
                            rt_ref.borrow_mut().saving_recording = false;
                            if pol_ref.borrow_mut().show_bar() == HudWindowCommand::ShowAndPresent {
                                win_ref.set_visible(true);
                                win_ref.present();
                            }
                            notice_ref.set_text(&format!("Save failed: {err}"));
                            notice_ref.set_visible(true);
                        }
                    }
                } else {
                    rt_ref.borrow_mut().saving_recording = false;
                }
                true
            })
        };

        // Shared Add Marker action (`hud.marker_btn` & global AddMarker hotkey #1575 / #1809)
        let add_marker_fn: Rc<dyn Fn() -> Option<usize>> = {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let sync_badge = Rc::clone(&sync_marker_badge);
            Rc::new(move || {
                let recording = pol_ref.borrow().recording;
                let count = {
                    let mut st = rt_ref.borrow_mut();
                    let cap = st.capture.as_ref()?;
                    let paused = cap.is_paused();
                    let elapsed_ms = cap.active_elapsed().as_secs_f64() * 1000.0;
                    let saving = st.saving_recording;
                    let pause_in_flight = st.pause_in_flight;
                    st.marker_session.stamp(
                        elapsed_ms,
                        recording,
                        paused,
                        saving,
                        pause_in_flight,
                        None,
                    )
                };
                if count.is_some() {
                    sync_badge();
                }
                count
            })
        };

        // Shared Pause / Resume action (HUD Pause button & global PauseResumeRecording hotkey #1809)
        let toggle_pause_fn: Rc<dyn Fn() -> Option<bool>> = {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let vis_fn = Rc::clone(&apply_recording_visuals);
            let pill_ref = Rc::clone(&live_keystroke_pill);
            Rc::new(move || {
                if !pol_ref.borrow().recording {
                    return None;
                }
                let next_paused = {
                    let mut st = rt_ref.borrow_mut();
                    st.pause_in_flight = true;
                    let res = if let Some(cap) = st.capture.as_mut() {
                        if cap.is_paused() {
                            let _ = cap.resume();
                            Some(false)
                        } else {
                            let _ = cap.pause();
                            Some(true)
                        }
                    } else {
                        None
                    };
                    if let Some(paused_now) = res {
                        if paused_now {
                            st.keystroke_session.on_paused();
                        } else {
                            let mono_ms = st
                                .keystroke_monitor
                                .as_ref()
                                .map(LinuxKeystrokeMonitor::mono_ms)
                                .unwrap_or(0);
                            st.keystroke_session.on_resumed(mono_ms);
                        }
                    }
                    st.pause_in_flight = false;
                    res
                };
                if let Some(paused_now) = next_paused {
                    if paused_now {
                        pill_ref.hide();
                    }
                    vis_fn(true, paused_now);
                }
                next_paused
            })
        };

        // Wire Record / Stop button
        {
            let pol_ref = Rc::clone(&policy);
            let start_fn = Rc::clone(&begin_recording_session);
            let stop_fn = Rc::clone(&stop_recording_fn);

            record_btn.connect_clicked(move |_| {
                if !pol_ref.borrow().recording {
                    start_fn(false);
                } else {
                    stop_fn();
                }
            });
        }

        // Wire Pause / Resume
        {
            let pause_fn = Rc::clone(&toggle_pause_fn);
            pause_btn.connect_clicked(move |_| {
                let _ = pause_fn();
            });
        }

        // Wire Add Timeline Marker button (`hud.marker_btn`, PR #1575)
        {
            let marker_fn = Rc::clone(&add_marker_fn);
            marker_btn.connect_clicked(move |_| {
                let _ = marker_fn();
            });
        }

        // Restart take, once confirmed
        let restart_take: Rc<dyn Fn()> = {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let start_fn = Rc::clone(&begin_recording_session);
            let vis_fn = Rc::clone(&apply_recording_visuals);
            let sync_badge = Rc::clone(&sync_marker_badge);
            let pill_ref = Rc::clone(&live_keystroke_pill);
            let toggle_cb = Rc::clone(&opts.on_toggle_record);
            let finish_cb = Rc::clone(&opts.on_recording_finished);
            let win_ref = window.clone();
            Rc::new(move || {
                let (cap, auto_zoom, add_to_proj, mut old_markers, mut old_keystrokes) = {
                    let mut st = rt_ref.borrow_mut();
                    let restore_token = st
                        .capture
                        .as_ref()
                        .and_then(PipeWireCaptureProcess::restore_token);
                    if !st.start_guard.begin_restart(restore_token, hyprland_active) {
                        return;
                    }
                    drain_and_stop_keystroke_monitor(&mut st);
                    (
                        st.capture.take(),
                        st.auto_zoom,
                        st.add_to_current_project,
                        std::mem::take(&mut st.marker_session),
                        std::mem::take(&mut st.keystroke_session),
                    )
                };
                pill_ref.hide();
                sync_badge();
                // Finished rather than deleted: it is all there is if the new take cannot start.
                let mut replaced = cap.and_then(|mut cap| {
                    let rec = cap.stop_and_finalize(auto_zoom).ok()?;
                    let _ = old_markers.flush_to_sidecar(&rec.screen_path);
                    let _ = old_keystrokes.flush_to_sidecar(&rec.screen_path, "linux");
                    Some(rec)
                });
                pol_ref.borrow_mut().recording = false;
                start_fn(true);

                let rt_ref = Rc::clone(&rt_ref);
                let vis_fn = Rc::clone(&vis_fn);
                let toggle_cb = Rc::clone(&toggle_cb);
                let finish_cb = Rc::clone(&finish_cb);
                let win_ref = win_ref.clone();
                glib::timeout_add_local(Duration::from_millis(100), move || {
                    let started = rt_ref
                        .borrow()
                        .capture
                        .as_ref()
                        .map(|c| c.is_capture_started());
                    if started == Some(false) {
                        return glib::ControlFlow::Continue;
                    }
                    if started.is_none() {
                        rt_ref.borrow_mut().start_guard.mark_idle();
                    }
                    if let Some(take) = replaced.take() {
                        if started.is_some() {
                            delete_take(&take.screen_path, take.webcam_path.as_deref());
                        } else {
                            vis_fn(false, false);
                            toggle_cb(false);
                            win_ref.set_visible(false);
                            finish_cb(take, add_to_proj);
                        }
                    }
                    glib::ControlFlow::Break
                });
            })
        };

        // Wire Restart take: it deletes what is recorded so far, so it asks first.
        {
            let rt_ref = Rc::clone(&runtime);
            let pause_fn = Rc::clone(&toggle_pause_fn);
            let prompt_ref = Rc::clone(&restart_prompt);
            let win_ref = window.clone();
            restart_btn.connect_clicked(move |_| {
                if prompt_ref.borrow().is_some() {
                    return;
                }
                let (take, was_paused, catalog) = {
                    let st = rt_ref.borrow();
                    let Some(cap) = st.capture.as_ref().filter(|c| c.is_capture_started()) else {
                        drop(st);
                        // Nothing is recorded yet, so there is nothing to lose.
                        restart_take();
                        return;
                    };
                    (
                        cap.output_path().to_path_buf(),
                        cap.is_paused(),
                        LocaleCatalog::load_default(&st.locale),
                    )
                };
                // The take waits while the user decides, so the dialog is not recorded, and goes
                // on if they keep it.
                if !was_paused {
                    let _ = pause_fn();
                }
                let dlg = build_recording_restart_dialog(&catalog);
                *prompt_ref.borrow_mut() = Some(dlg.clone());
                let rt_ref = Rc::clone(&rt_ref);
                let pause_fn = Rc::clone(&pause_fn);
                let prompt_ref = Rc::clone(&prompt_ref);
                let restart_take = Rc::clone(&restart_take);
                dlg.connect_response(None, move |_, response| {
                    if prompt_ref.borrow_mut().take().is_none() {
                        return;
                    }
                    // A shortcut or the tray may have ended this take while the dialog was open.
                    let paused = rt_ref
                        .borrow()
                        .capture
                        .as_ref()
                        .filter(|cap| cap.output_path() == take)
                        .map(PipeWireCaptureProcess::is_paused);
                    let Some(paused) = paused else {
                        return;
                    };
                    if response == "restart" {
                        restart_take();
                    } else if !was_paused && paused {
                        let _ = pause_fn();
                    }
                });
                dlg.present(Some(&win_ref));
            });
        }

        // Wire Cancel & discard recording (returns cleanly to Idle HUD)
        {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let vis_fn = Rc::clone(&apply_recording_visuals);
            let sync_badge = Rc::clone(&sync_marker_badge);
            let pill_ref = Rc::clone(&live_keystroke_pill);
            let toggle_cb = Rc::clone(&opts.on_toggle_record);
            let cd_w = countdown_win.clone();
            let cd_l = countdown_label.clone();
            let cd_r = countdown_ring_area.clone();
            let win_ref = window.clone();
            cancel_btn.connect_clicked(move |_| {
                {
                    let mut st = rt_ref.borrow_mut();
                    st.countdown_active = false;
                    st.start_guard.mark_idle();
                    st.countdown_sm.cancel();
                    st.marquee_started_at = None;
                    st.marker_session.reset_for_new_take();
                    st.keystroke_session.reset_for_new_take();
                    if let Some(mon) = st.keystroke_monitor.take() {
                        mon.stop();
                    }
                    if let Some(mut cap) = st.capture.take() {
                        cap.cancel_and_cleanup();
                    }
                    if st.popover_open && st.cam_stream.is_none() {
                        if let Some(dev) = st.selected_camera.clone() {
                            st.cam_stream = Some(LiveCameraPreviewStream::start(dev, 320, 180));
                        }
                    }
                }
                pill_ref.hide();
                sync_badge();
                hide_countdown_overlay_atomically(&cd_w, &cd_l, &cd_r);
                let should_show_bar = {
                    let mut p = pol_ref.borrow_mut();
                    p.recording = false;
                    p.show_bar() == HudWindowCommand::ShowAndPresent
                };
                if should_show_bar {
                    win_ref.set_visible(true);
                    win_ref.present();
                }
                vis_fn(false, false);
                toggle_cb(false);
            });
        }

        // Wire Open Studio
        {
            let st_cb = Rc::clone(&opts.on_open_studio);
            let win_ref = window.clone();
            let cam_w = floating_camera_win.clone();
            let cd_w = countdown_win.clone();
            let cd_l = countdown_label.clone();
            let cd_r = countdown_ring_area.clone();
            let pill_ref = Rc::clone(&live_keystroke_pill);
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            studio_btn.connect_clicked(move |_| {
                if !pol_ref.borrow().recording {
                    let mut st = rt_ref.borrow_mut();
                    st.countdown_active = false;
                    st.start_guard.mark_idle();
                    st.countdown_sm.cancel();
                    st.marquee_started_at = None;
                    if let Some(mon) = st.keystroke_monitor.take() {
                        mon.stop();
                    }
                    if let Some(mut cap) = st.capture.take() {
                        cap.cancel_and_cleanup();
                    }
                }
                pill_ref.hide();
                hide_countdown_overlay_atomically(&cd_w, &cd_l, &cd_r);
                win_ref.set_visible(false);
                cam_w.set_visible(false);
                st_cb();
            });
        }

        // Wire Hide (minimize on taskbar/dock desktops so the Dash/taskbar icon stays visible,
        // or Wayland-safe unmap on Hyprland/tiling/headless + 1x1 camera shrink)
        {
            let pol_ref = Rc::clone(&policy);
            let win_ref = window.clone();
            let cam_ref = camera_preview.clone();
            let close_ui = Rc::clone(&close_device_settings_ui);
            let close_streams = Rc::clone(&on_device_settings_closed);
            hide_btn.connect_clicked(move |_| {
                let (cmd, (w, h)) = {
                    let mut p = pol_ref.borrow_mut();
                    let supports_minimize = current_desktop_supports_taskbar_minimize(p.session);
                    let cmd = p.hide_bar_for_user(supports_minimize);
                    (cmd, p.camera_preview_dimensions())
                };
                match cmd {
                    HudWindowCommand::Minimize => {
                        close_ui();
                        close_streams();
                        win_ref.minimize();
                    }
                    HudWindowCommand::Hide => {
                        win_ref.set_visible(false);
                    }
                    HudWindowCommand::ShowAndPresent => {}
                }
                if w > 0 && h > 0 {
                    cam_ref.set_content_width(w);
                    cam_ref.set_content_height(h);
                }
            });
        }
        // When the user restores a minimized HUD via the GNOME Dash / KDE / X11 taskbar icon,
        // sync `policy.hud_visible` back to true so subsequent restores never treat it as hidden.
        {
            let pol_ref = Rc::clone(&policy);
            let cam_ref = camera_preview.clone();
            window.connect_notify_local(Some("is-active"), move |win, _| {
                if win.is_active() {
                    let dims = pol_ref.try_borrow_mut().ok().map(|mut p| {
                        if !p.hud_visible {
                            let _ = p.show_bar();
                        }
                        p.camera_preview_dimensions()
                    });
                    if let Some((w, h)) = dims.filter(|&(w, h)| w > 0 && h > 0) {
                        cam_ref.set_content_width(w);
                        cam_ref.set_content_height(h);
                    }
                }
            });
        }

        // Wire Quit (with active-recording data-loss guard #1785)
        let force_close_hud = Rc::new(Cell::new(false));
        let close_hud: Rc<dyn Fn()> = {
            let force_ref = Rc::clone(&force_close_hud);
            let win_ref = window.clone();
            let cam_w = floating_camera_win.clone();
            let notes_w = notes_win.clone();
            let cd_w = countdown_win.clone();
            let panel_w = settings_panel_win.clone();
            let pill_ref = Rc::clone(&live_keystroke_pill);
            let rt_ref = Rc::clone(&runtime);
            Rc::new(move || {
                force_ref.set(true);
                {
                    let mut st = rt_ref.borrow_mut();
                    st.start_guard.mark_idle();
                    st.countdown_sm.cancel();
                    if let Some(mon) = st.keystroke_monitor.take() {
                        mon.stop();
                    }
                    if let Some(mut cap) = st.capture.take() {
                        cap.cancel_and_cleanup();
                    }
                    release_device_settings_streams(&mut st);
                }
                if let Some(panel) = panel_w.as_ref() {
                    panel.close();
                }
                pill_ref.close();
                cam_w.close();
                notes_w.close();
                cd_w.unfullscreen();
                cd_w.unmaximize();
                cd_w.close();
                win_ref.close();
            })
        };

        let guard_quit_fn: GuardQuitFn = {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let qg_ref = Rc::clone(&quit_guard);
            let vis_fn = Rc::clone(&apply_recording_visuals);
            let sync_badge = Rc::clone(&sync_marker_badge);
            let pill_ref = Rc::clone(&live_keystroke_pill);
            let toggle_cb = Rc::clone(&opts.on_toggle_record);
            let finish_cb = Rc::clone(&opts.on_recording_finished);
            let notice_ref = status_notice.clone();
            let win_ref = window.clone();
            let cd_w = countdown_win.clone();
            let cd_l = countdown_label.clone();
            let cd_r = countdown_ring_area.clone();

            Rc::new(move |parent: Option<gtk4::Widget>, proceed: Rc<dyn Fn()>| {
                let recording_active = pol_ref.borrow().recording
                    || rt_ref
                        .borrow()
                        .capture
                        .as_ref()
                        .is_some_and(|c| c.is_capture_started());
                let quit_action = qg_ref.borrow_mut().request_quit(recording_active);
                match quit_action {
                    RecordingQuitAction::QuitImmediately => {
                        proceed();
                    }
                    RecordingQuitAction::PromptAlreadyOpen => {}
                    RecordingQuitAction::PromptUser => {
                        let locale = rt_ref.borrow().locale.clone();
                        let cat = LocaleCatalog::load_default(&locale);
                        let dlg = build_recording_quit_dialog(&cat);
                        let present_parent = parent
                            .filter(|w| w.is_visible())
                            .or_else(|| {
                                win_ref
                                    .is_visible()
                                    .then(|| win_ref.clone().upcast::<gtk4::Widget>())
                            });

                        let pol_r = Rc::clone(&pol_ref);
                        let rt_r = Rc::clone(&rt_ref);
                        let qg_r = Rc::clone(&qg_ref);
                        let vis_r = Rc::clone(&vis_fn);
                        let badge_r = Rc::clone(&sync_badge);
                        let pill_r = Rc::clone(&pill_ref);
                        let toggle_r = Rc::clone(&toggle_cb);
                        let finish_r = Rc::clone(&finish_cb);
                        let notice_r = notice_ref.clone();
                        let win_r = win_ref.clone();
                        let cd_r_win = cd_w.clone();
                        let cd_r_lbl = cd_l.clone();
                        let cd_r_ring = cd_r.clone();
                        let proceed_r = Rc::clone(&proceed);
                        let retry_parent = present_parent.clone();

                        dlg.connect_response(None, move |_, resp| {
                            let choice = RecordingQuitChoice::from_response(resp);
                            let quit_resolution = qg_r.borrow_mut().resolve_choice(choice);
                            match quit_resolution {
                                RecordingQuitResolution::KeepRecording => {}
                                RecordingQuitResolution::DiscardAndQuit => {
                                    {
                                        let mut st = rt_r.borrow_mut();
                                        st.countdown_active = false;
                                        st.start_guard.mark_idle();
                                        st.countdown_sm.cancel();
                                        st.marquee_started_at = None;
                                        st.marker_session.reset_for_new_take();
                                        st.keystroke_session.reset_for_new_take();
                                        if let Some(mon) = st.keystroke_monitor.take() {
                                            mon.stop();
                                        }
                                        if let Some(mut cap) = st.capture.take() {
                                            cap.cancel_and_cleanup();
                                        }
                                    }
                                    pill_r.hide();
                                    badge_r();
                                    hide_countdown_overlay_atomically(
                                        &cd_r_win,
                                        &cd_r_lbl,
                                        &cd_r_ring,
                                    );
                                    pol_r.borrow_mut().recording = false;
                                    vis_r(false, false);
                                    toggle_r(false);
                                    proceed_r();
                                }
                                RecordingQuitResolution::SaveBeforeQuit => {
                                    let (
                                        cap_opt,
                                        auto_zoom,
                                        add_to_proj,
                                        pending_markers,
                                        pending_keystrokes,
                                    ) = {
                                        let mut st = rt_r.borrow_mut();
                                        st.saving_recording = true;
                                        st.countdown_active = false;
                                        st.start_guard.mark_idle();
                                        st.countdown_sm.cancel();
                                        st.marquee_started_at = None;
                                        drain_and_stop_keystroke_monitor(&mut st);
                                        (
                                            st.capture.take(),
                                            st.auto_zoom,
                                            st.add_to_current_project,
                                            std::mem::take(&mut st.marker_session),
                                            std::mem::take(&mut st.keystroke_session),
                                        )
                                    };
                                    pill_r.hide();
                                    badge_r();
                                    pol_r.borrow_mut().recording = false;
                                    vis_r(false, false);
                                    toggle_r(false);
                                    hide_countdown_overlay_atomically(
                                        &cd_r_win,
                                        &cd_r_lbl,
                                        &cd_r_ring,
                                    );
                                    let Some(mut cap) = cap_opt else {
                                        rt_r.borrow_mut().saving_recording = false;
                                        let _ = qg_r.borrow_mut().finish_save(true);
                                        proceed_r();
                                        return;
                                    };
                                    notice_r.set_text("Saving recording…");
                                    notice_r.set_visible(true);
                                    let (tx, rx) = std::sync::mpsc::channel();
                                    std::thread::spawn(move || {
                                        let res = cap
                                            .stop_and_finalize(auto_zoom)
                                            .map_err(|e| format!("{e:#}"));
                                        let _ = tx.send(res);
                                    });
                                    let mut pending_markers = Some(pending_markers);
                                    let mut pending_keystrokes = Some(pending_keystrokes);
                                    let qg_poll = Rc::clone(&qg_r);
                                    let rt_save_poll = Rc::clone(&rt_r);
                                    let finish_poll = Rc::clone(&finish_r);
                                    let notice_poll = notice_r.clone();
                                    let pol_poll = Rc::clone(&pol_r);
                                    let win_poll = win_r.clone();
                                    let proceed_poll = Rc::clone(&proceed_r);
                                    let cat_poll = cat.clone();
                                    let err_parent = retry_parent.clone();
                                    glib::timeout_add_local(
                                        Duration::from_millis(40),
                                        move || match rx.try_recv() {
                                            Ok(Ok(rec)) => {
                                                if let Some(mut ms) = pending_markers.take() {
                                                    let _ = ms.flush_to_sidecar(&rec.screen_path);
                                                }
                                                if let Some(mut ks) = pending_keystrokes.take() {
                                                    let _ = ks.flush_to_sidecar(
                                                        &rec.screen_path,
                                                        "linux",
                                                    );
                                                }
                                                rt_save_poll.borrow_mut().saving_recording = false;
                                                notice_poll.set_visible(false);
                                                finish_poll(rec, add_to_proj);
                                                let _ = qg_poll.borrow_mut().finish_save(true);
                                                proceed_poll();
                                                glib::ControlFlow::Break
                                            }
                                            Ok(Err(err_msg)) => {
                                                rt_save_poll.borrow_mut().saving_recording = false;
                                                let _ = qg_poll.borrow_mut().finish_save(false);
                                                if pol_poll.borrow_mut().show_bar()
                                                    == HudWindowCommand::ShowAndPresent
                                                {
                                                    win_poll.set_visible(true);
                                                    win_poll.present();
                                                }
                                                notice_poll
                                                    .set_text(&format!("Save failed: {err_msg}"));
                                                notice_poll.set_visible(true);
                                                let fail_dlg =
                                                    build_recording_quit_save_failed_dialog(
                                                        &cat_poll, &err_msg,
                                                    );
                                                let qg_f = Rc::clone(&qg_poll);
                                                let proc_f = Rc::clone(&proceed_poll);
                                                fail_dlg.connect_response(None, move |_, r| {
                                                    if qg_f
                                                        .borrow_mut()
                                                        .resolve_save_failure(r == "quit")
                                                    {
                                                        proc_f();
                                                    }
                                                });
                                                let p_ref = err_parent
                                                    .as_ref()
                                                    .filter(|w| w.is_visible())
                                                    .cloned()
                                                    .or_else(|| {
                                                        win_poll.is_visible().then(|| {
                                                            win_poll.clone().upcast::<gtk4::Widget>()
                                                        })
                                                    });
                                                fail_dlg.present(p_ref.as_ref());
                                                glib::ControlFlow::Break
                                            }
                                            Err(std::sync::mpsc::TryRecvError::Empty) => {
                                                glib::ControlFlow::Continue
                                            }
                                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                                rt_save_poll.borrow_mut().saving_recording = false;
                                                let _ = qg_poll.borrow_mut().finish_save(false);
                                                let _ = qg_poll
                                                    .borrow_mut()
                                                    .resolve_save_failure(false);
                                                glib::ControlFlow::Break
                                            }
                                        },
                                    );
                                }
                            }
                        });
                        dlg.present(present_parent.as_ref());
                    }
                }
            })
        };
        *guard_quit_slot.borrow_mut() = Some(Rc::clone(&guard_quit_fn));

        {
            let quit_cb = Rc::clone(&opts.on_quit);
            let close_ref = Rc::clone(&close_hud);
            let guard_ref = Rc::clone(&guard_quit_fn);
            let win_ref = window.clone();
            quit_btn.connect_clicked(move |_| {
                let q = Rc::clone(&quit_cb);
                let c = Rc::clone(&close_ref);
                guard_ref(
                    Some(win_ref.clone().upcast()),
                    Rc::new(move || q(Rc::clone(&c))),
                );
            });
        }

        // Intercept OS/WM close (Alt+F4) on the HUD window while a recording is active (#1785)
        {
            let force_ref = Rc::clone(&force_close_hud);
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let guard_ref = Rc::clone(&guard_quit_fn);
            let quit_cb = Rc::clone(&opts.on_quit);
            let close_ref = Rc::clone(&close_hud);
            window.connect_close_request(move |win| {
                if force_ref.get() {
                    return glib::Propagation::Proceed;
                }
                let recording_active = pol_ref.borrow().recording
                    || rt_ref
                        .borrow()
                        .capture
                        .as_ref()
                        .is_some_and(|c| c.is_capture_started());
                if recording_active {
                    let q = Rc::clone(&quit_cb);
                    let c = Rc::clone(&close_ref);
                    guard_ref(
                        Some(win.clone().upcast()),
                        Rc::new(move || q(Rc::clone(&c))),
                    );
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }

        apply_interactive_cursors(&window);
        apply_interactive_cursors(&floating_camera_win);
        apply_interactive_cursors(&notes_win);
        if let Some(panel) = settings_panel_win.as_ref() {
            apply_interactive_cursors(panel);
        }

        Self {
            window,
            bar_box,
            policy,
            orient_btn,
            source_btn,
            sys_audio_btn,
            auto_zoom_switch: az_switch,
            echo_cancellation_switch: aec_switch,
            countdown_switch,
            keystrokes_switch,
            rec_dir_label: rec_dir_lbl,
            mic_btn,
            mic_vu_area,
            cam_quality_row: cam_q_row,
            cam_quality_dropdown,
            popover_cam_area,
            check_updates_btn,
            camera_toggle_btn,
            cam_eye_btn,
            settings_btn,
            cursor_btn,
            record_btn,
            record_label,
            pause_btn,
            marker_btn,
            marker_badge_label,
            restart_btn,
            restart_prompt,
            cancel_btn,
            studio_btn,
            notes_btn,
            lang_btn,
            hide_btn,
            quit_btn,
            camera_preview,
            floating_camera_win,
            cam_bubble_controls,
            cam_bubble_smaller_btn,
            cam_bubble_larger_btn,
            cam_bubble_close_btn,
            countdown_win,
            countdown_label,
            live_keystroke_pill,
            notes_win,
            notes_toolbar,
            notes_play_btn,
            notes_mirror_btn,
            notes_scroll,
            prepared_update: hud_prepared_update,
            status_notice,
            mic_dropdown: mic_dd,
            cam_dropdown: cam_dd,
            real_mics,
            real_cams,
            config_dir: opts.config_dir,
            begin_recording: begin_recording_session,
            settings_panel_win,
            stop_recording_fn,
            toggle_pause_fn,
            add_marker_fn,
            runtime,
            hud_catalog,
            locale_reg,
            lang_code_lbl,
            lang_checks,
            quit_guard,
            close_hud_fn: close_hud,
            guard_quit_fn,
            on_quit_cb: opts.on_quit,
        }
    }

    /// Apply a live locale update to the floating HUD (bar tooltips, Device Settings labels,
    /// language indicator, and countdown overlay hint) without rebuilding the window.
    pub fn apply_locale(&self, catalog: &LocaleCatalog) {
        self.runtime.borrow_mut().locale = catalog.locale.clone();
        *self.hud_catalog.borrow_mut() = catalog.clone();
        self.lang_code_lbl
            .set_text(locale_short_code(&catalog.locale));
        for &(c, ref chk, ref btn) in self.lang_checks.iter() {
            if c == catalog.locale {
                chk.set_text("✓");
                btn.add_css_class("openscreen-hud-btn-active");
            } else {
                chk.set_text("");
                btn.remove_css_class("openscreen-hud-btn-active");
            }
        }
        self.locale_reg.apply(catalog);
    }

    /// True while a screen recording is actively capturing frames (#1785).
    pub fn is_recording_active(&self) -> bool {
        self.policy.borrow().recording
            || self
                .runtime
                .borrow()
                .capture
                .as_ref()
                .is_some_and(|c| c.is_capture_started())
    }

    /// True while the Save & Quit path is finalizing and persisting the active take (#1785).
    pub fn is_saving_before_quit(&self) -> bool {
        self.quit_guard.borrow().is_saving()
    }

    /// Close the HUD and auxiliary windows directly without re-triggering the recording prompt.
    pub fn close_without_prompt(&self) {
        (self.close_hud_fn)();
    }

    /// Guard a quit or window-close request when a recording is active, running `on_confirmed_quit`
    /// only after the recording is saved or explicitly discarded (#1785).
    pub fn guard_recording_quit(
        &self,
        parent: Option<&gtk4::Widget>,
        on_confirmed_quit: Rc<dyn Fn()>,
    ) {
        (self.guard_quit_fn)(parent.cloned(), on_confirmed_quit);
    }

    /// Request application quit (e.g. from the system tray), running the active-recording guard
    /// first and anchoring any confirmation dialog to `parent` (or the HUD if visible).
    pub fn request_quit_with_parent(&self, parent: Option<&gtk4::Widget>) {
        let q = Rc::clone(&self.on_quit_cb);
        let c = Rc::clone(&self.close_hud_fn);
        self.guard_recording_quit(parent, Rc::new(move || q(Rc::clone(&c))));
    }

    pub fn set_add_to_current_project(&self, append: bool) {
        self.runtime.borrow_mut().add_to_current_project = append;
    }

    pub fn add_to_current_project(&self) -> bool {
        self.runtime.borrow().add_to_current_project
    }

    pub fn countdown_enabled(&self) -> bool {
        self.runtime.borrow().countdown_enabled
    }

    pub fn keystroke_overlay_enabled(&self) -> bool {
        self.runtime.borrow().keystroke_overlay_enabled
    }

    pub fn marker_count(&self) -> usize {
        self.runtime.borrow().marker_session.count()
    }

    pub fn selected_mic(&self) -> Option<String> {
        self.runtime.borrow().selected_mic.clone()
    }

    pub fn selected_camera(&self) -> Option<PathBuf> {
        self.runtime.borrow().selected_camera.clone()
    }

    pub fn recordings_dir(&self) -> Option<PathBuf> {
        self.runtime.borrow().recordings_dir.clone()
    }

    /// Apply every option chosen in the editor's Record tab onto the floating HUD before launch.
    pub fn apply_record_options(&self, options: &RecordOptions) {
        self.status_notice.set_visible(false);
        let cam_changed = {
            let mut st = self.runtime.borrow_mut();
            st.add_to_current_project = options.append;
            if let Some(ref mic_node) = options.selected_mic {
                st.selected_mic = Some(mic_node.clone());
            }
            let cam_changed = if let Some(ref cam_path) = options.selected_camera {
                let changed = st.selected_camera.as_ref() != Some(cam_path);
                st.selected_camera = Some(cam_path.clone());
                if changed {
                    st.cam_stream = None;
                }
                changed
            } else {
                false
            };
            st.recordings_dir = options.recordings_dir.clone();
            cam_changed
        };

        if let Some(ref mic_node) = options.selected_mic {
            if let Some(idx) = self.real_mics.iter().position(|m| &m.node_name == mic_node) {
                self.mic_dropdown.set_selected(idx as u32);
            }
        }
        if let Some(ref cam_path) = options.selected_camera {
            if let Some(idx) = self.real_cams.iter().position(|c| &c.path == cam_path) {
                self.cam_dropdown.set_selected(idx as u32);
            }
        }

        let effective_dir = options
            .recordings_dir
            .clone()
            .unwrap_or_else(|| default_recordings_dir(&self.config_dir));
        let rec_dir_prefix = self
            .hud_catalog
            .borrow()
            .t_or("editor.rec.recordingsFolder", "Recordings");
        self.rec_dir_label
            .set_text(&format!("{rec_dir_prefix}: {}", effective_dir.display()));

        self.sys_audio_btn.set_active(options.system_audio);
        self.mic_btn.set_active(options.microphone);
        self.camera_toggle_btn.set_active(options.camera);
        if options.camera && cam_changed && self.camera_toggle_btn.is_active() {
            let mut st = self.runtime.borrow_mut();
            if st.popover_open && st.cam_stream.is_none() {
                if let Some(dev) = st.selected_camera.clone() {
                    st.cam_stream = Some(LiveCameraPreviewStream::start(dev, 320, 180));
                }
            }
        }
        self.cursor_btn.set_active(options.editable_cursor);
        self.auto_zoom_switch.set_active(options.auto_zoom);
        self.countdown_switch.set_active(options.countdown_sec >= 3);
        self.runtime.borrow_mut().keystroke_overlay_enabled = options.keystroke_overlay_enabled;
        self.keystrokes_switch
            .set_active(options.keystroke_overlay_enabled);
    }

    /// Immediately trigger recording capture (opening the XDG `ScreenCast` portal on Wayland,
    /// or capturing the display on X11) if the HUD is currently idle.
    pub fn start_recording_now(&self) -> bool {
        if self.policy.borrow().recording {
            return false;
        }
        {
            let st = self.runtime.borrow();
            if st.capture.is_some() || st.saving_recording || !st.start_guard.can_start_fresh() {
                return false;
            }
        }
        (self.begin_recording)(false);
        true
    }

    /// Stop an active recording immediately (global `StopRecording` hotkey, PR #1809).
    pub fn stop_recording_now(&self) -> bool {
        (self.stop_recording_fn)()
    }

    /// Toggle pause/resume on an active recording (global `PauseResumeRecording` hotkey, PR #1809).
    /// Returns `Some(true)` if now paused, `Some(false)` if resumed, or `None` if not recording.
    /// Whether the current take has its first image. Until then Restart does not ask.
    pub fn is_capture_started(&self) -> bool {
        self.runtime
            .borrow()
            .capture
            .as_ref()
            .is_some_and(PipeWireCaptureProcess::is_capture_started)
    }

    /// Does nothing while Restart asks: the take has to stay paused behind the question.
    pub fn toggle_pause_recording(&self) -> Option<bool> {
        if self.restart_prompt.borrow().is_some() {
            return None;
        }
        (self.toggle_pause_fn)()
    }

    /// Stamp a live timeline marker at the current pause-excluded recording clock (PR #1575 / #1809).
    pub fn add_live_marker(&self) -> Option<usize> {
        (self.add_marker_fn)()
    }

    /// Move the HUD bar to the bottom-center of the active cursor display on X11 (PR #1820).
    /// Gracefully a no-op on Wayland where global pointer coordinates are unavailable.
    pub fn move_to_cursor_display(&self, force_initial: bool) {
        let session = self.policy.borrow().session;
        let win_weak = self.window.downgrade();
        let rt_ref = Rc::clone(&self.runtime);
        if self.window.is_mapped() {
            let is_dragging = rt_ref.borrow().is_dragging;
            move_hud_window_to_cursor_display(&self.window, session, is_dragging, force_initial);
        }
        glib::idle_add_local_once(move || {
            if let Some(w) = win_weak.upgrade() {
                let is_dragging = rt_ref.borrow().is_dragging;
                move_hud_window_to_cursor_display(&w, session, is_dragging, force_initial);
            }
        });
    }

    /// Present the HUD bar and place it on the active cursor display on launch (PR #1820).
    pub fn present_on_cursor_display(&self) {
        self.window.set_visible(true);
        self.window.present();
        self.move_to_cursor_display(true);
    }

    /// Hand off from the editor's Record tab to the floating HUD.
    /// When `options.auto_start` is `true`, schedules capture immediately on the next GTK main-loop
    /// idle turn so the HUD maps cleanly and opens the `ScreenCast` portal without a second click.
    pub fn launch_from_record_options(&self, options: &RecordOptions) {
        self.apply_record_options(options);
        self.restore_wayland_safe();
        if options.auto_start {
            let start_fn = Rc::clone(&self.begin_recording);
            let pol_ref = Rc::clone(&self.policy);
            let rt_ref = Rc::clone(&self.runtime);
            glib::idle_add_local_once(move || {
                let can_start = !pol_ref.borrow().recording && {
                    let st = rt_ref.borrow();
                    st.capture.is_none() && st.start_guard.can_start_fresh()
                };
                if can_start {
                    start_fn(false);
                }
            });
        }
    }

    pub fn is_vertical(&self) -> bool {
        self.runtime.borrow().vertical
    }

    pub fn current_locale(&self) -> String {
        self.runtime.borrow().locale.clone()
    }

    pub fn camera_quality(&self) -> String {
        self.runtime.borrow().camera_quality.clone()
    }

    pub fn camera_bubble_size(&self) -> (i32, i32) {
        let idx = self.runtime.borrow().camera_bubble_size_idx;
        CAMERA_BUBBLE_SIZES[idx.min(CAMERA_BUBBLE_SIZES.len() - 1)]
    }

    pub fn restore_wayland_safe(&self) {
        let (was_visible, session, cmd) = {
            let mut pol = self.policy.borrow_mut();
            let was_visible = pol.hud_visible;
            let session = pol.session;
            let cmd = pol.show_bar();
            (was_visible, session, cmd)
        };
        if cmd == HudWindowCommand::ShowAndPresent {
            // Clear any pending GTK `minimize_initially` request from a prior `minimize()`
            // before remapping/presenting so compositors never immediately re-minimize the HUD.
            self.window.unminimize();
            if crate::hyprland::runs_under_hyprland() {
                let bar_size = measure_hyprland_size(&self.bar_box);
                let _ = crate::hyprland::preset_hud_bar_env(bar_size);
                self.window.set_visible(true);
                self.window.present();
                let panel_open = self
                    .settings_panel_win
                    .as_ref()
                    .is_some_and(|w| w.is_visible());
                spawn_hyprland_bar_placement(bar_size, panel_open);
            } else {
                // On Wayland, `xdg_toplevel` has no `unset_minimized` request and `present()`
                // from a D-Bus tray click can be held back by focus-stealing prevention while
                // minimized. Re-mapping guarantees a minimized Wayland HUD comes back cleanly;
                // on X11 `present()` de-iconifies in place.
                if matches!(session, DesktopSessionKind::Wayland)
                    && !was_visible
                    && self.window.is_visible()
                {
                    self.window.set_visible(false);
                }
                self.window.set_visible(true);
                self.window.present();
                self.move_to_cursor_display(false);
            }
        }
        // Floating live camera preview window remains disabled on Linux.
        self.floating_camera_win.set_visible(false);
    }

    /// Alias emphasizing cursor-display reactivation placement on X11 (PR #1820).
    pub fn restore_wayland_safe_on_cursor_display(&self) {
        self.restore_wayland_safe();
    }
}

fn drain_and_stop_keystroke_monitor(st: &mut HudRuntimeState) {
    if let Some(mon) = st.keystroke_monitor.take() {
        if let Some(cap) = st.capture.as_ref() {
            let elapsed_ms = cap.active_elapsed().as_millis() as u64;
            let is_paused = cap.is_paused();
            for s in mon.poll_samples() {
                if s.is_down {
                    let _ = st.keystroke_session.on_key_down(
                        elapsed_ms,
                        Some(s.pressed_at_mono_ms),
                        s.vk,
                        s.modifiers,
                        s.extended,
                        false,
                        is_paused,
                        false,
                    );
                } else {
                    st.keystroke_session.on_key_up(s.vk, s.extended);
                }
            }
        }
        mon.stop();
    }
}

fn move_hud_window_to_cursor_display(
    win: &gtk4::Window,
    session: DesktopSessionKind,
    is_dragging: bool,
    force_initial: bool,
) {
    if matches!(session, DesktopSessionKind::Wayland) || !win.is_mapped() {
        return;
    }
    let is_minimized = win
        .surface()
        .and_downcast::<gdk::Toplevel>()
        .is_some_and(|t| t.state().contains(gdk::ToplevelState::MINIMIZED));
    let display = win
        .surface()
        .map(|s| s.display())
        .unwrap_or_else(|| gtk4::prelude::WidgetExt::display(win));
    let Some((cur_id, cursor_mon)) =
        resolve_x11_monitors_and_cursor(&display, win.surface().as_ref())
    else {
        return;
    };
    let (_, nat_w, _, _) = win.measure(gtk4::Orientation::Horizontal, -1);
    let (_, nat_h, _, _) = win.measure(gtk4::Orientation::Vertical, -1);
    let hud_w = nat_w.max(win.width()).max(320) as f32;
    let hud_h = nat_h.max(win.height()).max(54) as f32;
    let Some(target) = compute_hud_cursor_display_target(
        cur_id,
        &cursor_mon,
        hud_w,
        hud_h,
        is_dragging,
        is_minimized,
        session,
        force_initial,
    ) else {
        return;
    };
    let sf = cursor_mon.scale.max(1) as f32;
    let _ = move_x11_window(
        win,
        (target.x * sf).round() as i32,
        (target.y * sf).round() as i32,
    );
}

fn hide_countdown_overlay_atomically(
    cd_win: &gtk4::Window,
    cd_label: &gtk4::Label,
    cd_ring: &gtk4::DrawingArea,
) {
    cd_label.set_visible(false);
    cd_ring.queue_draw();
    cd_win.unfullscreen();
    cd_win.unmaximize();
    cd_win.set_visible(false);
}

fn is_gnome_desktop_env(
    xdg_current_desktop: Option<&str>,
    desktop_session: Option<&str>,
) -> bool {
    xdg_current_desktop
        .into_iter()
        .chain(desktop_session)
        .any(|v| v.to_ascii_uppercase().contains("GNOME"))
}

/// On GNOME Wayland (Mutter), `xdg_toplevel.set_fullscreen` engages Mutter's opaque black
/// fullscreen backdrop/direct-scanout curtain even for ARGB8888 surfaces (Mutter #2520).
/// Using an undecorated maximized window covers the entire display work area while preserving
/// true per-pixel alpha transparency over the desktop and underlying windows.
/// Hyprland, KDE, and other Wayland compositors keep `fullscreen_on_monitor`.
fn prefers_maximized_transparent_countdown(
    is_x11_display: bool,
    hyprland_active: bool,
    xdg_current_desktop: Option<&str>,
    desktop_session: Option<&str>,
) -> bool {
    !is_x11_display
        && !hyprland_active
        && is_gnome_desktop_env(xdg_current_desktop, desktop_session)
}

fn show_countdown_overlay_on_target_display(
    cd_win: &gtk4::Window,
    hud_win: Option<&gtk4::Window>,
    source_rect: Option<(i32, i32, i32, i32)>,
) {
    let display = hud_win
        .and_then(|w| w.surface().map(|s| s.display()))
        .or_else(gdk::Display::default);
    let target_monitor = display.as_ref().and_then(|d| {
        source_rect
            .and_then(|(sx, sy, sw, sh)| {
                resolve_monitor_for_point(d, sx + sw / 2, sy + sh / 2)
            })
            .or_else(|| {
                hud_win
                    .and_then(|w| w.surface())
                    .and_then(|s| d.monitor_at_surface(&s))
            })
            .or_else(|| d.monitors().item(0).and_downcast::<gdk::Monitor>())
    });

    let is_x11_display = display
        .as_ref()
        .is_some_and(|d| d.type_().name().starts_with("GdkX11"));
    let xdg_desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
    let desktop_session = std::env::var("DESKTOP_SESSION").ok();
    let use_gnome_maximized = prefers_maximized_transparent_countdown(
        is_x11_display,
        crate::hyprland::runs_under_hyprland(),
        xdg_desktop.as_deref(),
        desktop_session.as_deref(),
    );

    if let Some(mon) = target_monitor {
        let g = mon.geometry();
        let scale = mon.scale_factor().max(1);
        if is_x11_display {
            cd_win.set_default_size(g.width().max(240), g.height().max(256));
            cd_win.present();
            let cd_weak = cd_win.downgrade();
            let (gx, gy, gw, gh) = (
                g.x() * scale,
                g.y() * scale,
                g.width().max(240) * scale,
                g.height().max(256) * scale,
            );
            glib::idle_add_local_once(move || {
                if let Some(cw) = cd_weak.upgrade() {
                    let _ = move_and_resize_x11_window(&cw, gx, gy, gw, gh);
                }
            });
        } else if use_gnome_maximized {
            cd_win.unfullscreen();
            cd_win.set_default_size(g.width().max(240), g.height().max(256));
            cd_win.maximize();
            cd_win.present();
        } else {
            cd_win.unmaximize();
            cd_win.set_default_size(g.width().max(240), g.height().max(256));
            cd_win.fullscreen_on_monitor(&mon);
            cd_win.present();
        }
    } else if use_gnome_maximized {
        cd_win.unfullscreen();
        cd_win.maximize();
        cd_win.present();
    } else {
        cd_win.unmaximize();
        cd_win.fullscreen();
        cd_win.present();
    }
}

/// Clamp a floating HUD window's top-left origin `(x, y)` of size `(w, h)` so the
/// entire pill remains inside `monitor_rect` `(mx, my, mw, mh)` with a `margin` inset.
pub fn clamp_hud_origin_to_monitor(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    monitor_rect: (i32, i32, i32, i32),
    margin: i32,
) -> (i32, i32) {
    let (mx, my, mw, mh) = monitor_rect;
    let m = margin.max(0);
    let min_x = mx + m;
    let max_x = (mx + mw - m - w.max(1)).max(min_x);
    let min_y = my + m;
    let max_y = (my + mh - m - h.max(1)).max(min_y);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

#[cfg(target_os = "linux")]
fn clamp_x11_hud_window_to_monitor(win: &gtk4::Window) {
    use std::ffi::c_void;

    if !win.is_mapped() {
        return;
    }
    let Some(surface) = win.surface() else {
        return;
    };
    let display = surface.display();
    if !surface.type_().name().starts_with("GdkX11")
        || !display.type_().name().starts_with("GdkX11")
    {
        return;
    }
    let Some(monitor) = display
        .monitor_at_surface(&surface)
        .or_else(|| display.monitors().item(0).and_downcast::<gdk::Monitor>())
    else {
        return;
    };

    let scale = monitor.scale_factor().max(1);
    let geom = monitor.geometry();
    let mon_dev = (
        geom.x() * scale,
        geom.y() * scale,
        geom.width() * scale,
        geom.height() * scale,
    );
    let (_, nat_w, _, _) = win.measure(gtk4::Orientation::Horizontal, -1);
    let (_, nat_h, _, _) = win.measure(gtk4::Orientation::Vertical, -1);
    let w_dev = nat_w.max(1) * scale;
    let h_dev = nat_h.max(1) * scale;

    type GdkX11DisplayGetXDisplayFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type GdkX11SurfaceGetXidFn = unsafe extern "C" fn(*mut c_void) -> libc::c_ulong;
    type XDefaultRootWindowFn = unsafe extern "C" fn(*mut c_void) -> libc::c_ulong;
    type XTranslateCoordinatesFn = unsafe extern "C" fn(
        *mut c_void,
        libc::c_ulong,
        libc::c_ulong,
        libc::c_int,
        libc::c_int,
        *mut libc::c_int,
        *mut libc::c_int,
        *mut libc::c_ulong,
    ) -> libc::c_int;
    type XMoveWindowFn =
        unsafe extern "C" fn(*mut c_void, libc::c_ulong, libc::c_int, libc::c_int) -> libc::c_int;
    type XFlushFn = unsafe extern "C" fn(*mut c_void) -> libc::c_int;

    unsafe {
        let p_disp = libc::dlsym(libc::RTLD_DEFAULT, c"gdk_x11_display_get_xdisplay".as_ptr());
        let p_xid = libc::dlsym(libc::RTLD_DEFAULT, c"gdk_x11_surface_get_xid".as_ptr());
        let p_root = libc::dlsym(libc::RTLD_DEFAULT, c"XDefaultRootWindow".as_ptr());
        let p_xlate = libc::dlsym(libc::RTLD_DEFAULT, c"XTranslateCoordinates".as_ptr());
        let p_move = libc::dlsym(libc::RTLD_DEFAULT, c"XMoveWindow".as_ptr());
        let p_flush = libc::dlsym(libc::RTLD_DEFAULT, c"XFlush".as_ptr());
        if p_disp.is_null()
            || p_xid.is_null()
            || p_root.is_null()
            || p_xlate.is_null()
            || p_move.is_null()
            || p_flush.is_null()
        {
            return;
        }
        let get_xdisplay: GdkX11DisplayGetXDisplayFn = std::mem::transmute(p_disp);
        let get_xid: GdkX11SurfaceGetXidFn = std::mem::transmute(p_xid);
        let default_root: XDefaultRootWindowFn = std::mem::transmute(p_root);
        let xlate_coords: XTranslateCoordinatesFn = std::mem::transmute(p_xlate);
        let move_window: XMoveWindowFn = std::mem::transmute(p_move);
        let flush: XFlushFn = std::mem::transmute(p_flush);

        let xdisplay = get_xdisplay(glib::object::ObjectType::as_ptr(&display).cast::<c_void>());
        let xid = get_xid(glib::object::ObjectType::as_ptr(&surface).cast::<c_void>());
        if xdisplay.is_null() || xid == 0 {
            return;
        }
        let root_win = default_root(xdisplay);
        let mut root_x: libc::c_int = 0;
        let mut root_y: libc::c_int = 0;
        let mut child: libc::c_ulong = 0;
        if xlate_coords(
            xdisplay,
            xid,
            root_win,
            0,
            0,
            &mut root_x,
            &mut root_y,
            &mut child,
        ) == 0
        {
            return;
        }
        let (cx, cy) =
            clamp_hud_origin_to_monitor(root_x, root_y, w_dev, h_dev, mon_dev, 24 * scale);
        if (cx, cy) != (root_x, root_y) {
            move_window(xdisplay, xid, cx, cy);
            flush(xdisplay);
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn clamp_x11_hud_window_to_monitor(_win: &gtk4::Window) {}

fn make_hud_divider(vertical: bool) -> gtk4::Box {
    let d = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    d.add_css_class(if vertical {
        "openscreen-hud-divider-h"
    } else {
        "openscreen-hud-divider"
    });
    d
}

/// Compute the exact centered top-left origin `(x, y)` for a `(w, h)` floating overlay
/// inside `monitor_rect` `(mx, my, mw, mh)` with safe clamping to the monitor bounds.
pub fn center_rect_on_monitor(w: i32, h: i32, monitor_rect: (i32, i32, i32, i32)) -> (i32, i32) {
    let (mx, my, mw, mh) = monitor_rect;
    let cx = mx + ((mw - w) / 2).max(0);
    let cy = my + ((mh - h) / 2).max(0);
    (cx, cy)
}

/// Compute uniform aspect-preserving cover transform `(scale, dx, dy)` so a `(src_w, src_h)`
/// 16:9 camera feed fills `(dst_w, dst_h)` without horizontal/vertical squish.
pub fn compute_cover_transform(dst_w: f64, dst_h: f64, src_w: f64, src_h: f64) -> (f64, f64, f64) {
    let sw = src_w.max(1.0);
    let sh = src_h.max(1.0);
    let scale = (dst_w / sw).max(dst_h / sh);
    let dx = (dst_w - sw * scale) * 0.5;
    let dy = (dst_h - sh * scale) * 0.5;
    (scale, dx, dy)
}

fn draw_countdown_overlay(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    phase: CountdownOverlayPhase,
    progress: f64,
    esc_hint: &str,
) {
    // Always clear the overlay surface atomically before painting so no stale digit or marquee
    // pixel ever leaks across frames or into capture frame 1 (PR #1632).
    let _ = cr.save();
    cr.set_operator(gtk4::cairo::Operator::Clear);
    let _ = cr.paint();
    let _ = cr.restore();

    match phase {
        CountdownOverlayPhase::Hidden => {}
        CountdownOverlayPhase::Counting { .. } => {
            draw_countdown_progress_ring(cr, w, h, progress, esc_hint);
        }
        CountdownOverlayPhase::Marquee { elapsed_ms, .. } => {
            draw_recording_marquee_ring_cairo(cr, w, h, marquee_ring_sweep_state(elapsed_ms));
        }
    }
}

/// Draw the ~1.3s sky-cyan animated border marquee ring around the target display (PR #1632).
pub fn draw_recording_marquee_ring_cairo(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    sample: MarqueeRingSample,
) {
    let opacity = f64::from(sample.opacity).clamp(0.0, 1.0);
    if opacity <= 0.001 || w < 16.0 || h < 16.0 {
        return;
    }
    let border = f64::from(sample.border_px).max(2.0);
    let inset = border * 0.5 + 2.0;
    let rw = (w - inset * 2.0).max(4.0);
    let rh = (h - inset * 2.0).max(4.0);
    let r = f64::from(sample.corner_radius_px)
        .min(rw * 0.25)
        .min(rh * 0.25);

    let pr = f64::from((RECORDING_MARQUEE_COLOR_PRIMARY >> 16) & 0xFF) / 255.0;
    let pg = f64::from((RECORDING_MARQUEE_COLOR_PRIMARY >> 8) & 0xFF) / 255.0;
    let pb = f64::from(RECORDING_MARQUEE_COLOR_PRIMARY & 0xFF) / 255.0;
    let hr = f64::from((RECORDING_MARQUEE_COLOR_HIGHLIGHT >> 16) & 0xFF) / 255.0;
    let hg = f64::from((RECORDING_MARQUEE_COLOR_HIGHLIGHT >> 8) & 0xFF) / 255.0;
    let hb = f64::from(RECORDING_MARQUEE_COLOR_HIGHLIGHT & 0xFF) / 255.0;

    let trace_rounded_rect = |cr: &gtk4::cairo::Context, x: f64, y: f64, rw: f64, rh: f64, rad: f64| {
        let deg = std::f64::consts::PI / 180.0;
        cr.new_sub_path();
        cr.arc(x + rw - rad, y + rad, rad, -90.0 * deg, 0.0);
        cr.arc(x + rw - rad, y + rh - rad, rad, 0.0, 90.0 * deg);
        cr.arc(x + rad, y + rh - rad, rad, 90.0 * deg, 180.0 * deg);
        cr.arc(x + rad, y + rad, rad, 180.0 * deg, 270.0 * deg);
        cr.close_path();
    };

    // Subtle full-perimeter sky-cyan glow base
    trace_rounded_rect(cr, inset, inset, rw, rh, r);
    cr.set_source_rgba(pr, pg, pb, 0.24 * opacity);
    cr.set_line_width(border + 4.0);
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    let _ = cr.stroke();

    // Rotating luminous beam sweeping 1.5 turns around the target display perimeter
    let cx = w * 0.5;
    let cy = h * 0.5;
    let radius = w.hypot(h) * 0.5;
    let angle = f64::from(sample.sweep_radians) - std::f64::consts::FRAC_PI_2;
    let dx = angle.cos() * radius;
    let dy = angle.sin() * radius;
    let grad = gtk4::cairo::LinearGradient::new(cx - dx, cy - dy, cx + dx, cy + dy);
    grad.add_color_stop_rgba(0.0, pr, pg, pb, 0.05 * opacity);
    grad.add_color_stop_rgba(0.32, pr, pg, pb, 0.22 * opacity);
    grad.add_color_stop_rgba(0.68, pr, pg, pb, 0.90 * opacity);
    grad.add_color_stop_rgba(0.90, hr, hg, hb, 0.98 * opacity);
    grad.add_color_stop_rgba(1.0, pr, pg, pb, 0.72 * opacity);

    trace_rounded_rect(cr, inset, inset, rw, rh, r);
    let _ = cr.set_source(&grad);
    cr.set_line_width(border);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    let _ = cr.stroke();

    // Crisp inner highlight rim
    let inner_inset = inset + border * 0.5;
    let irw = (w - inner_inset * 2.0).max(2.0);
    let irh = (h - inner_inset * 2.0).max(2.0);
    let ir = (r - border * 0.5).max(2.0).min(irw * 0.25).min(irh * 0.25);
    trace_rounded_rect(cr, inner_inset, inner_inset, irw, irh, ir);
    cr.set_source_rgba(hr, hg, hb, 0.35 * opacity);
    cr.set_line_width(1.25);
    let _ = cr.stroke();
}

fn draw_countdown_progress_ring(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    progress: f64,
    esc_hint: &str,
) {
    let geom = CountdownOverlayGeometry::DEFAULT;
    let cx = w * 0.5;
    let cy = (h * 0.5 - 18.0).max(geom.ring_radius + geom.outer_margin);
    let r = geom.ring_radius.min((w.min(h) * 0.5) - geom.outer_margin);
    if r <= 8.0 {
        return;
    }

    // Soft outer halo kept strictly inside `outer_margin` so edges never clip.
    for (dr, alpha) in [(12.0, 0.10), (7.0, 0.18), (3.0, 0.28)] {
        cr.set_source_rgba(0.0, 0.0, 0.0, alpha);
        cr.arc(cx, cy + 3.0, r + dr, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }

    // Dark translucent circular disc behind the countdown numeral.
    cr.set_source_rgba(0.055, 0.067, 0.094, 0.90);
    cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();

    // Subtle track ring.
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
    cr.set_line_width(geom.ring_line_width);
    cr.arc(
        cx,
        cy,
        r - geom.ring_line_width * 0.5,
        0.0,
        std::f64::consts::TAU,
    );
    let _ = cr.stroke();

    // Animated emerald progress arc sweeping clockwise from 12 o'clock.
    let frac = progress.clamp(0.0, 1.0);
    if frac > 0.005 {
        let start = -std::f64::consts::FRAC_PI_2;
        let end = start + std::f64::consts::TAU * frac;
        crate::theme::set_brand_source(cr, 0.98);
        cr.set_line_width(geom.ring_line_width);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        cr.arc(cx, cy, r - geom.ring_line_width * 0.5, start, end);
        let _ = cr.stroke();
    }

    // Compact rounded Esc cancel pill below the ring.
    cr.select_font_face(
        "Sans",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Normal,
    );
    cr.set_font_size(11.5);
    let (tw, th) = cr
        .text_extents(esc_hint)
        .map(|e| (e.width(), e.height()))
        .unwrap_or((72.0, 11.0));
    let pill_w = (tw + 20.0).min(w - 16.0);
    let pill_h = 24.0;
    let px = (w - pill_w) * 0.5;
    let py = (cy + r + 14.0).min(h - pill_h - 6.0);
    let pr = pill_h * 0.5;
    let deg = std::f64::consts::PI / 180.0;
    cr.new_sub_path();
    cr.arc(px + pill_w - pr, py + pr, pr, -90.0 * deg, 0.0);
    cr.arc(px + pill_w - pr, py + pill_h - pr, pr, 0.0, 90.0 * deg);
    cr.arc(px + pr, py + pill_h - pr, pr, 90.0 * deg, 180.0 * deg);
    cr.arc(px + pr, py + pr, pr, 180.0 * deg, 270.0 * deg);
    cr.close_path();
    cr.set_source_rgba(0.055, 0.067, 0.094, 0.84);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
    cr.set_line_width(1.0);
    let _ = cr.stroke();

    cr.set_source_rgba(0.86, 0.90, 0.95, 0.92);
    cr.move_to(cx - tw * 0.5, py + (pill_h + th) * 0.5 - 1.0);
    let _ = cr.show_text(esc_hint);
}

fn draw_live_camera_frame(cr: &gtk4::cairo::Context, w: f64, h: f64, st: &HudRuntimeState) {
    cr.set_source_rgb(0.08, 0.10, 0.13);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    let latest = st
        .cam_stream
        .as_ref()
        .and_then(LiveCameraPreviewStream::latest_frame)
        .or_else(|| {
            st.capture
                .as_ref()
                .and_then(PipeWireCaptureProcess::latest_webcam_preview_frame)
        });
    if let Some(frame) = latest {
        // Convert RGBA -> BGRA32 (Cairo ARGB32 native little-endian)
        let fw = frame.width as i32;
        let fh = frame.height as i32;
        let stride = fw * 4;
        let mut bgra = Vec::with_capacity(frame.rgba.len());
        for px in frame.rgba.as_chunks::<4>().0 {
            bgra.push(px[2]);
            bgra.push(px[1]);
            bgra.push(px[0]);
            bgra.push(255);
        }
        if let Ok(surf) = gtk4::cairo::ImageSurface::create_for_data(
            bgra,
            gtk4::cairo::Format::ARgb32,
            fw,
            fh,
            stride,
        ) {
            let (scale, dx, dy) = compute_cover_transform(w, h, fw.max(1) as f64, fh.max(1) as f64);
            let _ = cr.save();
            cr.rectangle(0.0, 0.0, w, h);
            cr.clip();
            cr.translate(dx, dy);
            cr.scale(scale, scale);
            let _ = cr.set_source_surface(&surf, 0.0, 0.0);
            let _ = cr.paint();
            let _ = cr.restore();
            return;
        }
    }

    // Subtle placeholder when camera stream is initializing or absent
    cr.set_source_rgba(0.55, 0.60, 0.68, 0.7);
    cr.select_font_face(
        "Sans",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Normal,
    );
    cr.set_font_size(12.0);
    let msg = if st.selected_camera.is_some() {
        "Camera preview ready"
    } else {
        "No camera detected"
    };
    cr.move_to(14.0, h * 0.5 + 4.0);
    let _ = cr.show_text(msg);
}

#[allow(clippy::too_many_arguments)]
fn draw_mirrored_teleprompter(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    buf: &gtk4::TextBuffer,
    bold_tag: &gtk4::TextTag,
    italic_tag: &gtk4::TextTag,
    font_px: f64,
    scroll_y: f64,
    max_y_out: &Cell<f64>,
) {
    cr.set_source_rgb(0.075, 0.086, 0.114);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    let pad = 14.0;
    let max_line_w = (w - pad * 2.0).max(60.0);
    let line_h = (font_px * 1.48).max(18.0);

    let _ = cr.save();
    // Horizontally mirror around canvas center for beam-splitter teleprompters
    cr.translate(w, 0.0);
    cr.scale(-1.0, 1.0);
    cr.set_source_rgb(0.94, 0.96, 0.98);

    let line_count = buf.line_count();
    let mut y = pad + font_px - scroll_y;
    let mut total_h = pad * 2.0;

    for line_idx in 0..line_count {
        let Some(start) = buf.iter_at_line(line_idx) else {
            continue;
        };
        let mut end = start;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        let is_bold = start.has_tag(bold_tag);
        let is_italic = start.has_tag(italic_tag);
        cr.select_font_face(
            "Sans",
            if is_italic {
                gtk4::cairo::FontSlant::Italic
            } else {
                gtk4::cairo::FontSlant::Normal
            },
            if is_bold {
                gtk4::cairo::FontWeight::Bold
            } else {
                gtk4::cairo::FontWeight::Normal
            },
        );
        cr.set_font_size(font_px);

        let raw = buf.text(&start, &end, false);
        if raw.is_empty() {
            y += line_h;
            total_h += line_h;
            continue;
        }
        let mut current = String::new();
        for word in raw.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            let fits = cr
                .text_extents(&candidate)
                .map(|e| e.width() <= max_line_w)
                .unwrap_or(true);
            if !fits && !current.is_empty() {
                if y + line_h >= 0.0 && y - line_h <= h {
                    cr.move_to(pad, y);
                    let _ = cr.show_text(&current);
                }
                y += line_h;
                total_h += line_h;
                current = word.to_string();
            } else {
                current = candidate;
            }
        }
        if !current.is_empty() {
            if y + line_h >= 0.0 && y - line_h <= h {
                cr.move_to(pad, y);
                let _ = cr.show_text(&current);
            }
            y += line_h;
            total_h += line_h;
        }
    }
    let _ = cr.restore();
    max_y_out.set((total_h - h).max(0.0));
}

/// Draw a live 12-segment microphone equalizer (emerald -> amber -> red peak).
fn mic_segments(level: f32) -> usize {
    if level.is_finite() {
        (level.clamp(0.0, 1.0) * 12.0).round() as usize
    } else {
        0
    }
}

fn draw_hud_mic_equalizer(cr: &gtk4::cairo::Context, w: f64, h: f64, level: f32) {
    let bars = 12usize;
    let gap = 3.0;
    let total_gap = gap * (bars as f64 - 1.0);
    let bar_w = ((w - total_gap) / bars as f64).max(2.0);
    let lit = mic_segments(level);
    let deg = std::f64::consts::PI / 180.0;
    for i in 0..bars {
        let x = (i as f64) * (bar_w + gap);
        let frac = (i + 1) as f64 / bars as f64;
        let bh = if h <= 4.0 {
            h.max(1.0)
        } else {
            (h * (0.55 + 0.45 * frac)).clamp(4.0, h)
        };
        let y = (h - bh) * 0.5;
        let r = (bar_w * 0.4).min(2.5);
        if i < lit {
            if i >= 10 {
                cr.set_source_rgba(0.937, 0.267, 0.267, 0.95);
            } else if i >= 8 {
                cr.set_source_rgba(0.961, 0.620, 0.043, 0.95);
            } else {
                crate::theme::set_brand_source(cr, 0.95);
            }
        } else {
            cr.set_source_rgba(0.55, 0.60, 0.68, 0.26);
        }
        cr.new_sub_path();
        cr.arc(x + bar_w - r, y + r, r, -90.0 * deg, 0.0);
        cr.arc(x + bar_w - r, y + bh - r, r, 0.0, 90.0 * deg);
        cr.arc(x + r, y + bh - r, r, 90.0 * deg, 180.0 * deg);
        cr.arc(x + r, y + r, r, 180.0 * deg, 270.0 * deg);
        cr.close_path();
        let _ = cr.fill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_signal_matches_an_empty_microphone_meter() {
        assert_eq!(mic_segments(f32::NAN), 0);
        assert_eq!(mic_segments(0.01), 0);
        assert_eq!(mic_segments(0.5), 6);
        assert_eq!(mic_segments(1.0), 12);
    }

    #[test]
    fn only_wayland_waits_for_the_hud_to_fade() {
        assert!(capture_delay(DesktopSessionKind::Wayland) >= Duration::from_millis(200));
        assert!(capture_delay(DesktopSessionKind::X11).is_zero());
        assert!(capture_delay(DesktopSessionKind::Headless).is_zero());
    }

    #[test]
    fn hud_camera_quality_mapping_and_bubble_sizes_match_spec() {
        assert_eq!(camera_quality_to_index("1080p"), 0);
        assert_eq!(camera_quality_to_index("1440p"), 1);
        assert_eq!(camera_quality_to_index("2160p"), 2);
        assert_eq!(camera_quality_to_index("4K"), 2);
        assert_eq!(camera_quality_from_index(0), "1080p");
        assert_eq!(camera_quality_from_index(1), "1440p");
        assert_eq!(camera_quality_from_index(2), "2160p");
        assert_eq!(
            CAMERA_BUBBLE_SIZES[DEFAULT_CAMERA_BUBBLE_SIZE_IDX],
            (240, 135)
        );
        for &(w, h) in &CAMERA_BUBBLE_SIZES {
            let ar = f64::from(w) / f64::from(h);
            assert!(
                (ar - (16.0 / 9.0)).abs() < 0.01,
                "camera bubble size {w}x{h} must preserve 16:9 aspect ratio"
            );
        }

        // Cover-crop transform never squishes a 16:9 camera feed in any container shape.
        let (s16, dx16, dy16) = compute_cover_transform(240.0, 135.0, 320.0, 180.0);
        assert!((s16 - 0.75).abs() < 1e-6);
        assert!(dx16.abs() < 1e-6 && dy16.abs() < 1e-6);
        let (ssq, dxsq, dysq) = compute_cover_transform(180.0, 180.0, 320.0, 180.0);
        assert!((ssq - 1.0).abs() < 1e-6);
        assert!((dxsq - (-70.0)).abs() < 1e-6 && dysq.abs() < 1e-6);

        // Countdown geometry keeps generous outer margin & centers cleanly on multi-monitor rects.
        let geom = CountdownOverlayGeometry::DEFAULT;
        assert!(geom.outer_margin >= 24.0);
        assert!(geom.ring_center_x - geom.ring_radius >= geom.outer_margin);
        assert!(
            f64::from(geom.panel_w) - (geom.ring_center_x + geom.ring_radius) >= geom.outer_margin
        );
        assert_eq!(
            center_rect_on_monitor(geom.panel_w, geom.panel_h, (1920, 0, 2560, 1440)),
            (1920 + (2560 - 240) / 2, (1440 - 256) / 2)
        );
    }

    #[test]
    fn recording_quit_guard_handles_cancel_discard_save_and_save_failure() {
        let mut guard = RecordingQuitGuard::default();

        // Idle: quit proceeds immediately without prompting.
        assert_eq!(guard.request_quit(false), RecordingQuitAction::QuitImmediately);

        // Active recording: prompts once, suppresses duplicate requests while open.
        assert_eq!(guard.request_quit(true), RecordingQuitAction::PromptUser);
        assert!(guard.is_prompt_open());
        assert_eq!(
            guard.request_quit(true),
            RecordingQuitAction::PromptAlreadyOpen
        );

        // Cancel keeps recording active and allows a later quit request to prompt again.
        assert_eq!(
            guard.resolve_choice(RecordingQuitChoice::Cancel),
            RecordingQuitResolution::KeepRecording
        );
        assert!(!guard.is_prompt_open());
        assert!(!guard.is_saving());

        // Discard & Quit confirms quit immediately.
        assert_eq!(guard.request_quit(true), RecordingQuitAction::PromptUser);
        assert_eq!(
            guard.resolve_choice(RecordingQuitChoice::DiscardAndQuit),
            RecordingQuitResolution::DiscardAndQuit
        );
        assert_eq!(guard.request_quit(true), RecordingQuitAction::QuitImmediately);

        // Reset for a fresh recording -> Save & Quit -> success -> proceed.
        guard.reset();
        assert_eq!(guard.request_quit(true), RecordingQuitAction::PromptUser);
        assert_eq!(
            guard.resolve_choice(RecordingQuitChoice::SaveAndQuit),
            RecordingQuitResolution::SaveBeforeQuit
        );
        assert!(guard.is_saving());
        assert_eq!(
            guard.request_quit(true),
            RecordingQuitAction::PromptAlreadyOpen
        );
        assert_eq!(
            guard.finish_save(true),
            RecordingQuitSaveOutcome::ProceedToQuit
        );
        assert!(!guard.is_saving());
        assert_eq!(guard.request_quit(true), RecordingQuitAction::QuitImmediately);

        // Save failure prompts Quit Anyway vs Cancel; Cancel stays, Quit Anyway quits.
        guard.reset();
        assert_eq!(guard.request_quit(true), RecordingQuitAction::PromptUser);
        assert_eq!(
            guard.resolve_choice(RecordingQuitChoice::SaveAndQuit),
            RecordingQuitResolution::SaveBeforeQuit
        );
        assert_eq!(
            guard.finish_save(false),
            RecordingQuitSaveOutcome::PromptQuitAnyway
        );
        assert!(guard.is_prompt_open());
        assert!(!guard.resolve_save_failure(false));
        assert!(!guard.is_prompt_open());

        assert_eq!(guard.request_quit(true), RecordingQuitAction::PromptUser);
        assert_eq!(
            guard.resolve_choice(RecordingQuitChoice::SaveAndQuit),
            RecordingQuitResolution::SaveBeforeQuit
        );
        assert_eq!(
            guard.finish_save(false),
            RecordingQuitSaveOutcome::PromptQuitAnyway
        );
        assert!(guard.resolve_save_failure(true));
        assert_eq!(guard.request_quit(true), RecordingQuitAction::QuitImmediately);

        assert_eq!(
            RecordingQuitChoice::from_response("save"),
            RecordingQuitChoice::SaveAndQuit
        );
        assert_eq!(
            RecordingQuitChoice::from_response("discard"),
            RecordingQuitChoice::DiscardAndQuit
        );
        assert_eq!(
            RecordingQuitChoice::from_response("cancel"),
            RecordingQuitChoice::Cancel
        );
        assert_eq!(
            RecordingQuitChoice::from_response("close"),
            RecordingQuitChoice::Cancel
        );
    }

    #[test]
    fn recording_start_guard_blocks_record_during_restart_and_spends_restore_token_once() {
        let mut guard = RecordingStartGuard::default();
        assert!(guard.can_start_fresh());

        // Start a normal take: fresh start drops any stale token and blocks re-entry.
        assert_eq!(guard.consume_restore_token(false), None);
        guard.mark_capture_spawned();
        assert!(!guard.can_start_fresh());
        guard.mark_recording_started();
        assert!(!guard.can_start_fresh());

        // Restart under Hyprland retains the one-shot restore token and blocks Record + duplicate Restart.
        assert!(guard.begin_restart(Some("hypr-tok-1".into()), true));
        assert!(guard.is_restarting());
        assert!(
            !guard.can_start_fresh(),
            "Record presses must be ignored while Restart is in progress"
        );
        assert!(
            !guard.begin_restart(Some("hypr-tok-2".into()), true),
            "Duplicate Restart press while restarting must be ignored"
        );

        // Restart start consumes the token once; a subsequent fresh start never sees it.
        assert_eq!(
            guard.consume_restore_token(true).as_deref(),
            Some("hypr-tok-1")
        );
        assert_eq!(guard.consume_restore_token(true), None);
        guard.mark_capture_spawned();
        assert!(!guard.can_start_fresh());
        guard.mark_recording_started();
        assert!(!guard.is_restarting());

        // Outside Hyprland (GNOME/KDE/X11), Restart keeps no restore token and still guards presses.
        assert!(guard.begin_restart(Some("ignored-non-hypr".into()), false));
        assert!(!guard.can_start_fresh());
        assert_eq!(guard.consume_restore_token(true), None);
        guard.mark_idle();
        assert!(guard.can_start_fresh());
    }

    #[test]
    fn countdown_marquee_ring_draws_border_and_hidden_clears_surface_atomically() {
        let mut surf =
            gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, 320, 200).unwrap();
        {
            let cr = gtk4::cairo::Context::new(&surf).unwrap();
            draw_countdown_overlay(
                &cr,
                320.0,
                200.0,
                CountdownOverlayPhase::Marquee {
                    run_id: 1,
                    elapsed_ms: 400,
                },
                0.0,
                "Esc to cancel",
            );
        }
        surf.flush();
        let painted_alpha = {
            let data = surf.data().unwrap();
            data.as_chunks::<4>().0.iter().filter(|px| px[3] > 0).count()
        };
        assert!(
            painted_alpha > 200,
            "marquee ring phase must paint visible perimeter border pixels"
        );

        // Transitioning to Hidden must atomically clear every pixel to transparent before frame 1.
        {
            let cr = gtk4::cairo::Context::new(&surf).unwrap();
            draw_countdown_overlay(
                &cr,
                320.0,
                200.0,
                CountdownOverlayPhase::Hidden,
                0.0,
                "Esc to cancel",
            );
        }
        surf.flush();
        let remaining_alpha = {
            let data = surf.data().unwrap();
            data.as_chunks::<4>().0.iter().filter(|px| px[3] > 0).count()
        };
        assert_eq!(
            remaining_alpha, 0,
            "Hidden phase must clear Cairo surface to 0 alpha before capture arms"
        );
    }

    #[test]
    fn release_device_settings_streams_safe_defers_when_runtime_already_borrowed() {
        let rt = Rc::new(RefCell::new(HudRuntimeState {
            vertical: false,
            is_dragging: false,
            system_audio: false,
            mic_enabled: false,
            selected_mic: None,
            selected_camera: None,
            camera_quality: "1080p".to_string(),
            camera_preview_visible: false,
            camera_bubble_size_idx: DEFAULT_CAMERA_BUBBLE_SIZE_IDX,
            editable_cursor: true,
            countdown_enabled: true,
            auto_zoom: true,
            keystroke_overlay_enabled: false,
            echo_cancellation: false,
            add_to_current_project: false,
            recordings_dir: None,
            locale: "en".to_string(),
            capture: None,
            start_guard: RecordingStartGuard::default(),
            countdown_active: true,
            countdown_progress: 1.0,
            countdown_sm: CountdownOverlayStateMachine::default(),
            marquee_started_at: None,
            marker_session: RecordingMarkerSession::new(),
            saving_recording: false,
            pause_in_flight: false,
            keystroke_session: RecordingKeystrokeSession::new(),
            keystroke_monitor: None,
            popover_open: true,
            popover_poll_source: None,
            mic_meter: None,
            mic_level: 0.75,
            cam_stream: None,
        }));

        type DeferredTask = Box<dyn FnOnce()>;
        let released = Rc::new(Cell::new(0usize));
        let deferred: Rc<RefCell<Vec<DeferredTask>>> = Rc::new(RefCell::new(Vec::new()));
        // Simulate `window.connect_hide` firing synchronously while `runtime` is already mutably borrowed.
        {
            let _outer_guard = rt.borrow_mut();
            let rel_cb = Rc::clone(&released);
            let q = Rc::clone(&deferred);
            release_device_settings_streams_with_scheduler(
                &rt,
                move |task| q.borrow_mut().push(task),
                move || {
                    rel_cb.set(rel_cb.get() + 1);
                },
            );
            assert_eq!(
                released.get(),
                0,
                "deferred cleanup must wait until outer mutable borrow is dropped"
            );
            assert_eq!(
                deferred.borrow().len(),
                1,
                "re-entrant hide must schedule exactly one deferred idle cleanup"
            );
        }

        // Run deferred idle task once outer borrow is dropped: popover/mic state must be cleared.
        for task in deferred.borrow_mut().drain(..) {
            task();
        }
        assert_eq!(released.get(), 1);
        assert!(!rt.borrow().popover_open);
        assert!((rt.borrow().mic_level - 0.0).abs() < 1e-6);

        // Direct non-reentrant call must release synchronously without deferring.
        rt.borrow_mut().popover_open = true;
        rt.borrow_mut().mic_level = 0.5;
        let rel_cb = Rc::clone(&released);
        let q = Rc::clone(&deferred);
        release_device_settings_streams_with_scheduler(
            &rt,
            move |task| q.borrow_mut().push(task),
            move || {
                rel_cb.set(rel_cb.get() + 1);
            },
        );
        assert_eq!(released.get(), 2);
        assert!(deferred.borrow().is_empty());
        assert!(!rt.borrow().popover_open);
        assert!((rt.borrow().mic_level - 0.0).abs() < 1e-6);
    }

    #[test]
    fn gnome_wayland_uses_maximized_transparent_countdown_while_hyprland_and_kde_keep_fullscreen() {
        assert!(prefers_maximized_transparent_countdown(
            false,
            false,
            Some("ubuntu:GNOME"),
            Some("ubuntu"),
        ));
        assert!(prefers_maximized_transparent_countdown(
            false,
            false,
            Some("GNOME"),
            None,
        ));
        // Hyprland keeps fullscreen_on_monitor + COUNTDOWN_RULE.
        assert!(!prefers_maximized_transparent_countdown(
            false,
            true,
            Some("Hyprland"),
            None,
        ));
        assert!(!prefers_maximized_transparent_countdown(
            false,
            true,
            Some("GNOME"),
            None,
        ));
        // KDE / Sway keep fullscreen_on_monitor; X11 uses X11 monitor positioning.
        assert!(!prefers_maximized_transparent_countdown(
            false,
            false,
            Some("KDE"),
            None,
        ));
        assert!(!prefers_maximized_transparent_countdown(
            true,
            false,
            Some("ubuntu:GNOME"),
            None,
        ));
    }
}
