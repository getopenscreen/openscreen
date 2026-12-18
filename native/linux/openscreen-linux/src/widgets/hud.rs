//! Wayland-safe floating recording HUD matching v2.5.0 (`01_hud.png`):
//! - Horizontal & Vertical pill layouts with live toggle
//! - Drag handle, Source indicator, System audio, Device Capsule (Mic / Camera / Preview Eye / Gear),
//!   Mint Editable Cursor toggle, Record / Stop+Timer pill, Pause / Restart / Cancel, Open Studio,
//!   Persistent floating Notes window, 18-locale Language popover, Wayland-safe Hide & Quit
//! - Device Settings popover: real PipeWire/PulseAudio mics + live 12-segment Mic VU meter,
//!   real V4L2 cameras + live mirrored 16:9 camera preview, 3s Countdown toggle, Auto-zoom toggle
//! - Floating 3..2..1 Countdown overlay (`Escape` cancels) & floating Camera Preview window
//! - Real `openscreen-pipewire-helper` recording saving real `.openscreen` project + `auto_zoom` + T-001.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::recordings_store::default_recordings_dir;
use openscreen_app::settings_store::{
    default_app_config_dir, load_persisted_settings, save_persisted_settings,
};

use crate::capture::{
    discover_pipewire_helper, enumerate_linux_microphones, is_portal_cancelled_error,
    resolve_effective_recordings_dir, unmute_linux_microphone, AudioCaptureConfig,
    AudioInputDevice, CursorCaptureMode, FinishedRecording, LiveMicLevelMeter, MicCaptureConfig,
    NativeLinuxRecordingRequest, PipeWireCaptureProcess, PipeWireHelperEvent, SystemAudioConfig,
    VideoCaptureConfig, X11Source,
};
use crate::desktop::{detect_session_kind, DesktopSessionKind, HudWaylandPolicy, HudWindowCommand};
use crate::i18n::{
    apply_gtk_locale_direction, locale_display_name, locale_short_code, LocaleCatalog,
    SUPPORTED_LOCALES,
};
use crate::icons::lucide_image;
use crate::webcam::{enumerate_v4l2_devices, LiveCameraPreviewStream, WebcamDevice};
use crate::widgets::app::RecordOptions;

/// Callback fired when a real recording finishes and is ready to open or append (T-001).
pub type OnRecordingFinished = Rc<dyn Fn(FinishedRecording, bool)>;

pub struct HudOptions {
    pub config_dir: PathBuf,
    pub add_to_current_project: bool,
    pub on_open_studio: Rc<dyn Fn()>,
    pub on_toggle_record: Rc<dyn Fn(bool)>,
    pub on_recording_finished: OnRecordingFinished,
    pub on_locale_changed: Rc<dyn Fn(String)>,
    pub on_quit: Rc<dyn Fn()>,
}

struct HudRuntimeState {
    vertical: bool,
    system_audio: bool,
    mic_enabled: bool,
    selected_mic: Option<String>,
    selected_camera: Option<PathBuf>,
    camera_preview_visible: bool,
    editable_cursor: bool,
    countdown_enabled: bool,
    auto_zoom: bool,
    add_to_current_project: bool,
    recordings_dir: Option<PathBuf>,
    locale: String,
    capture: Option<PipeWireCaptureProcess>,
    countdown_active: bool,
    countdown_remaining: u8,
    mic_meter: Option<LiveMicLevelMeter>,
    cam_stream: Option<LiveCameraPreviewStream>,
}

pub struct HudWindowWidget {
    pub window: gtk4::Window,
    pub bar_box: gtk4::Box,
    pub policy: Rc<RefCell<HudWaylandPolicy>>,
    pub orient_btn: gtk4::Button,
    pub source_btn: gtk4::Button,
    pub sys_audio_btn: gtk4::ToggleButton,
    pub auto_zoom_switch: gtk4::Switch,
    pub countdown_switch: gtk4::Switch,
    pub rec_dir_label: gtk4::Label,
    pub mic_btn: gtk4::ToggleButton,
    pub camera_toggle_btn: gtk4::ToggleButton,
    pub cam_eye_btn: gtk4::ToggleButton,
    pub settings_btn: gtk4::MenuButton,
    pub cursor_btn: gtk4::ToggleButton,
    pub record_btn: gtk4::Button,
    pub record_label: gtk4::Label,
    pub pause_btn: gtk4::Button,
    pub restart_btn: gtk4::Button,
    pub cancel_btn: gtk4::Button,
    pub studio_btn: gtk4::Button,
    pub notes_btn: gtk4::Button,
    pub lang_btn: gtk4::MenuButton,
    pub hide_btn: gtk4::Button,
    pub quit_btn: gtk4::Button,
    pub camera_preview: gtk4::DrawingArea,
    pub floating_camera_win: gtk4::Window,
    pub countdown_win: gtk4::Window,
    pub countdown_label: gtk4::Label,
    pub notes_win: gtk4::Window,
    pub status_notice: gtk4::Label,
    mic_dropdown: gtk4::DropDown,
    cam_dropdown: gtk4::DropDown,
    real_mics: Vec<AudioInputDevice>,
    real_cams: Vec<WebcamDevice>,
    config_dir: PathBuf,
    begin_recording: Rc<dyn Fn()>,
    runtime: Rc<RefCell<HudRuntimeState>>,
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
                on_quit: Rc::new(|| {}),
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
        let real_mics = enumerate_linux_microphones();
        let real_cams = enumerate_v4l2_devices();

        let runtime = Rc::new(RefCell::new(HudRuntimeState {
            vertical: false,
            system_audio: false,
            mic_enabled: false,
            selected_mic: real_mics.first().map(|m| m.node_name.clone()),
            selected_camera: real_cams.first().map(|c| c.path.clone()),
            camera_preview_visible: true,
            editable_cursor: true,
            countdown_enabled: initial_countdown,
            auto_zoom: true,
            add_to_current_project: opts.add_to_current_project,
            recordings_dir: initial_rec_dir.clone(),
            locale: catalog.locale.clone(),
            capture: None,
            countdown_active: false,
            countdown_remaining: 0,
            mic_meter: None,
            cam_stream: None,
        }));

        let window = gtk4::Window::builder()
            .application(app)
            .title("OpenScreen")
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("openscreen-hud-window");

        let policy = Rc::new(RefCell::new(HudWaylandPolicy::new(detect_session_kind())));

        let outer_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        outer_vbox.set_margin_top(6);
        outer_vbox.set_margin_bottom(6);
        outer_vbox.set_margin_start(6);
        outer_vbox.set_margin_end(6);

        let status_notice = gtk4::Label::new(None);
        status_notice.add_css_class("openscreen-overlay-badge");
        status_notice.set_visible(false);
        outer_vbox.append(&status_notice);

        let bar_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        bar_box.add_css_class("openscreen-hud-bar");

        // 1. Drag handle (6 dots)
        let drag_handle = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        drag_handle.append(&lucide_image(
            VectorIcon::LayoutGrid,
            16,
            "#64748b",
            "view-grid-symbolic",
        ));
        drag_handle.set_margin_start(4);
        drag_handle.set_margin_end(2);
        drag_handle.set_tooltip_text(Some("Drag HUD bar"));
        let drag_click = gtk4::GestureClick::new();
        {
            let win_ref = window.clone();
            drag_click.connect_pressed(move |gesture, _n, x, y| {
                if let (Some(surface), Some(device)) = (
                    win_ref.surface().and_downcast::<gdk::Toplevel>(),
                    gesture.current_event_device(),
                ) {
                    let ts = gesture.current_event_time();
                    surface.begin_move(&device, 1, x, y, ts);
                }
            });
        }
        drag_handle.add_controller(drag_click);

        // 2. Orientation toggle (H / V)
        let orient_btn = gtk4::Button::new();
        orient_btn.set_child(Some(&lucide_image(
            VectorIcon::FoldVertical,
            16,
            "#828c99",
            "object-rotate-right-symbolic",
        )));
        orient_btn.add_css_class("openscreen-hud-btn");
        orient_btn.set_tooltip_text(Some("Switch horizontal / vertical bar"));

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
        let source_lbl = gtk4::Label::new(Some(&catalog.t_or("editor.rec.entireScreen", "Screen")));
        source_lbl.add_css_class("heading");
        source_inner.append(&source_lbl);
        source_btn.set_child(Some(&source_inner));
        let x11 = detect_session_kind() == DesktopSessionKind::X11;
        // On Linux, the HUD omits the inert Source button (Wayland uses the ScreenCast portal on record;
        // X11 captures the monitor containing the HUD without a pre-record picker).
        source_btn.set_visible(false);
        source_btn.set_tooltip_text(Some("Record the screen containing this toolbar"));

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
                "#10b981"
            } else {
                "#828c99"
            },
            "audio-volume-high-symbolic",
        )));
        sys_audio_btn.set_tooltip_text(Some("System audio"));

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
                "#10b981"
            } else {
                "#828c99"
            },
            "audio-input-microphone-symbolic",
        )));
        mic_btn.set_tooltip_text(Some("Microphone"));

        let camera_toggle_btn = gtk4::ToggleButton::new();
        camera_toggle_btn.add_css_class("openscreen-hud-btn");
        camera_toggle_btn.set_child(Some(&lucide_image(
            VectorIcon::CameraOff,
            16,
            "#828c99",
            "camera-web-symbolic",
        )));
        camera_toggle_btn.set_tooltip_text(Some("Camera"));

        let cam_eye_btn = gtk4::ToggleButton::new();
        cam_eye_btn.add_css_class("openscreen-hud-btn");
        cam_eye_btn.set_active(true);
        cam_eye_btn.set_visible(false);
        cam_eye_btn.set_child(Some(&lucide_image(
            VectorIcon::Eye,
            16,
            "#10b981",
            "view-reveal-symbolic",
        )));
        cam_eye_btn.set_tooltip_text(Some("Show / hide floating camera preview"));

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
        settings_btn.set_tooltip_text(Some("Device settings"));

        let settings_popover = gtk4::Popover::new();
        settings_popover.set_position(gtk4::PositionType::Top);
        let pop_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        pop_box.add_css_class("openscreen-popover-surface");
        pop_box.set_width_request(340);

        let pop_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let pop_title =
            gtk4::Label::new(Some(&catalog.t_or("launch.deviceSettings.title", "Device settings")));
        pop_title.add_css_class("title-4");
        pop_title.set_xalign(0.0);
        pop_title.set_hexpand(true);
        let pop_close = gtk4::Button::new();
        pop_close.add_css_class("flat");
        pop_close.set_tooltip_text(Some(&catalog.t_or("common.actions.close", "Close")));
        pop_close.set_child(Some(&lucide_image(
            VectorIcon::Close,
            15,
            "#8b95a3",
            "window-close-symbolic",
        )));
        {
            let pop_ref = settings_popover.clone();
            pop_close.connect_clicked(move |_| pop_ref.popdown());
        }
        pop_hdr.append(&pop_title);
        pop_hdr.append(&pop_close);
        pop_box.append(&pop_hdr);

        // Microphone section
        let is_fr_init = catalog.locale.starts_with("fr");
        let mic_hdr = gtk4::Label::new(Some(&catalog.t_or("editor.rec.microphone", "Microphone")));
        mic_hdr.add_css_class("heading");
        mic_hdr.set_xalign(0.0);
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
        let hud_mic_muted_lbl = gtk4::Label::new(Some(if is_fr_init {
            "Coupé dans le système"
        } else {
            "Muted in system audio"
        }));
        hud_mic_muted_lbl.add_css_class("openscreen-badge-warn");
        hud_mic_muted_lbl.set_hexpand(true);
        hud_mic_muted_lbl.set_xalign(0.0);
        let hud_mic_unmute_btn = gtk4::Button::with_label(if is_fr_init {
            "Réactiver"
        } else {
            "Unmute"
        });
        hud_mic_unmute_btn.add_css_class("openscreen-rec-picker-btn");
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

        // Live 12-segment green Mic VU meter
        let vu_bar = gtk4::ProgressBar::new();
        vu_bar.add_css_class("openscreen-vu-bar");
        vu_bar.set_fraction(0.0);
        let vu_hint = gtk4::Label::new(Some(&catalog.t_or("launch.deviceSettings.micHint", "Live microphone input level")));
        vu_hint.add_css_class("caption");
        vu_hint.add_css_class("openscreen-muted");
        vu_hint.set_xalign(0.0);
        pop_box.append(&vu_bar);
        pop_box.append(&vu_hint);

        // Camera section
        let cam_hdr = gtk4::Label::new(Some(&catalog.t_or("editor.rec.camera", "Camera")));
        cam_hdr.add_css_class("heading");
        cam_hdr.set_xalign(0.0);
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
                        st.cam_stream = Some(LiveCameraPreviewStream::start(c.path.clone(), 320, 180));
                    }
                }
            });
        }
        pop_box.append(&cam_dd);

        // 16:9 Live mirrored Camera preview inside Device Settings
        let popover_cam_area = gtk4::DrawingArea::new();
        popover_cam_area.set_content_width(316);
        popover_cam_area.set_content_height(178);
        {
            let rt_ref = Rc::clone(&runtime);
            popover_cam_area.set_draw_func(move |_area, cr, w, h| {
                draw_live_camera_frame(cr, w as f64, h as f64, &rt_ref.borrow());
            });
        }
        pop_box.append(&popover_cam_area);

        // 3s Countdown toggle + Auto-zoom toggle
        let countdown_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let countdown_lbl = gtk4::Label::new(Some(&format!("{} · 3 s", catalog.t_or("editor.rec.countdown", "Countdown"))));
        countdown_lbl.set_hexpand(true);
        countdown_lbl.set_xalign(0.0);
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
        let az_lbl = gtk4::Label::new(Some(&catalog.t_or("editor.rec.autoZoom", "Auto-zoom after recording")));
        az_lbl.set_hexpand(true);
        az_lbl.set_wrap(true);
        az_lbl.set_xalign(0.0);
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

        let initial_effective_rec_dir = initial_rec_dir
            .clone()
            .unwrap_or_else(|| default_recordings_dir(&opts.config_dir));
        let rec_dir_lbl = gtk4::Label::new(Some(&format!(
            "Recordings: {}",
            initial_effective_rec_dir.display()
        )));
        rec_dir_lbl.add_css_class("caption");
        rec_dir_lbl.add_css_class("openscreen-muted");
        rec_dir_lbl.set_xalign(0.0);
        rec_dir_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        pop_box.append(&rec_dir_lbl);

        settings_popover.set_child(Some(&pop_box));
        settings_btn.set_popover(Some(&settings_popover));

        // Start/stop live Mic VU meter & V4L2 camera preview when popover opens/closes
        {
            let rt_ref = Rc::clone(&runtime);
            let vu_ref = vu_bar.clone();
            let cam_area_ref = popover_cam_area.clone();
            settings_popover.connect_show(move |_| {
                let (mic_dev, cam_dev) = {
                    let mut st = rt_ref.borrow_mut();
                    let m = st.selected_mic.clone();
                    let c = st.selected_camera.clone();
                    if st.mic_meter.is_none() {
                        st.mic_meter = Some(LiveMicLevelMeter::start(m.clone()));
                    }
                    if st.cam_stream.is_none() {
                        if let Some(ref p) = c {
                            st.cam_stream = Some(LiveCameraPreviewStream::start(p.clone(), 320, 180));
                        }
                    }
                    (m, c)
                };
                let _ = (mic_dev, cam_dev);
                let rt_poll = Rc::clone(&rt_ref);
                let vu_poll = vu_ref.clone();
                let cam_poll = cam_area_ref.clone();
                glib::timeout_add_local(Duration::from_millis(50), move || {
                    let st = rt_poll.borrow();
                    if st.mic_meter.is_none() && st.cam_stream.is_none() {
                        return glib::ControlFlow::Break;
                    }
                    if let Some(meter) = &st.mic_meter {
                        vu_poll.set_fraction(meter.current_level() as f64);
                    }
                    cam_poll.queue_draw();
                    glib::ControlFlow::Continue
                });
            });
        }
        {
            let rt_ref = Rc::clone(&runtime);
            let pol_ref = Rc::clone(&policy);
            settings_popover.connect_closed(move |_| {
                let mut st = rt_ref.borrow_mut();
                st.mic_meter = None;
                if !pol_ref.borrow().camera_active {
                    st.cam_stream = None;
                }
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
        cursor_btn.set_tooltip_text(Some("Editable cursor (hide OS cursor & record cursor sidecar)"));

        // 7. Record / Stop + Live Timer Pill (exact 36x36 circle when idle)
        let record_btn = gtk4::Button::new();
        record_btn.add_css_class("openscreen-record-btn");
        let rec_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        rec_inner.set_halign(gtk4::Align::Center);
        rec_inner.set_valign(gtk4::Align::Center);
        let rec_icon = lucide_image(VectorIcon::RecordDot, 14, "#ef4444", "media-record-symbolic");
        let record_label = gtk4::Label::new(Some(""));
        record_label.add_css_class("monospace");
        record_label.set_visible(false);
        rec_inner.append(&rec_icon);
        rec_inner.append(&record_label);
        record_btn.set_child(Some(&rec_inner));
        record_btn.set_tooltip_text(Some(&catalog.t("launch.record")));

        // 8. Active Recording Controls: Pause/Resume, Restart, Cancel (hidden when idle)
        let pause_btn = gtk4::Button::new();
        pause_btn.add_css_class("openscreen-hud-btn");
        pause_btn.set_child(Some(&lucide_image(
            VectorIcon::Pause,
            16,
            "#f5f7fa",
            "media-playback-pause-symbolic",
        )));
        pause_btn.set_tooltip_text(Some("Pause / Resume recording"));
        pause_btn.set_visible(false);

        let restart_btn = gtk4::Button::new();
        restart_btn.add_css_class("openscreen-hud-btn");
        restart_btn.set_child(Some(&lucide_image(
            VectorIcon::RotateCcw,
            16,
            "#f5f7fa",
            "view-refresh-symbolic",
        )));
        restart_btn.set_tooltip_text(Some("Restart take"));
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
        cancel_btn.set_tooltip_text(Some("Cancel & discard recording"));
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
        studio_btn.set_tooltip_text(Some(&catalog.t("launch.openStudio")));

        // 10. Floating Persistent Notes Window (`notes.txt`)
        let notes_path = opts.config_dir.join("notes.txt");
        let notes_win = gtk4::Window::builder()
            .application(app)
            .title("Speaker Notes")
            .default_width(340)
            .default_height(260)
            .build();
        notes_win.add_css_class("openscreen-root");
        notes_win.set_hide_on_close(true);
        let notes_view = gtk4::TextView::new();
        notes_view.set_wrap_mode(gtk4::WrapMode::WordChar);
        notes_view.set_margin_top(10);
        notes_view.set_margin_bottom(10);
        notes_view.set_margin_start(10);
        notes_view.set_margin_end(10);
        if let Ok(existing) = std::fs::read_to_string(&notes_path) {
            notes_view.buffer().set_text(&existing);
        }
        {
            let np = notes_path.clone();
            notes_view.buffer().connect_changed(move |buf| {
                let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
                if let Some(p) = np.parent() {
                    let _ = std::fs::create_dir_all(p);
                }
                let _ = std::fs::write(&np, text.as_str());
            });
        }
        let notes_scroll = gtk4::ScrolledWindow::new();
        notes_scroll.set_child(Some(&notes_view));
        notes_win.set_child(Some(&notes_scroll));

        let notes_btn = gtk4::Button::new();
        notes_btn.add_css_class("openscreen-hud-btn");
        notes_btn.set_child(Some(&lucide_image(
            VectorIcon::NotepadText,
            16,
            "#828c99",
            "document-edit-symbolic",
        )));
        notes_btn.set_tooltip_text(Some("Speaker notes"));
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
        lang_btn.set_tooltip_text(Some("Language"));

        let lang_popover = gtk4::Popover::new();
        lang_popover.set_position(gtk4::PositionType::Top);
        let lang_scroll = gtk4::ScrolledWindow::new();
        lang_scroll.set_min_content_width(210);
        lang_scroll.set_min_content_height(260);
        lang_scroll.set_max_content_height(320);
        lang_scroll.set_propagate_natural_height(true);
        lang_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        let lang_list = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        for &code in SUPPORTED_LOCALES {
            let item = gtk4::Button::with_label(locale_display_name(code));
            item.add_css_class("flat");
            let pop_ref = lang_popover.clone();
            let lbl_ref = lang_code_lbl.clone();
            let loc_cb = Rc::clone(&opts.on_locale_changed);
            let rt_lang = Rc::clone(&runtime);
            item.connect_clicked(move |_| {
                lbl_ref.set_text(locale_short_code(code));
                rt_lang.borrow_mut().locale = code.to_string();
                let next_cat = LocaleCatalog::load_default(code);
                apply_gtk_locale_direction(&next_cat);
                loc_cb(code.to_string());
                pop_ref.popdown();
            });
            lang_list.append(&item);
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
        hide_btn.set_tooltip_text(Some(&catalog.t("launch.hideBar")));

        let quit_btn = gtk4::Button::new();
        quit_btn.add_css_class("openscreen-hud-btn");
        quit_btn.add_css_class("openscreen-hud-quit");
        quit_btn.set_child(Some(&lucide_image(
            VectorIcon::Close,
            16,
            "#828c99",
            "window-close-symbolic",
        )));
        quit_btn.set_tooltip_text(Some("Quit OpenScreen"));

        // Floating Camera Preview Window (Wayland-safe 1x1 shrink!)
        let camera_preview = gtk4::DrawingArea::new();
        camera_preview.set_content_width(0);
        camera_preview.set_content_height(0);
        camera_preview.set_visible(false);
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
        floating_camera_win.add_css_class("openscreen-panel");
        floating_camera_win.set_child(Some(&camera_preview));

        // Floating 3..2..1 Countdown Overlay (`Escape` cancels)
        let countdown_win = gtk4::Window::builder()
            .application(app)
            .title("Countdown")
            .decorated(false)
            .resizable(false)
            .build();
        countdown_win.add_css_class("openscreen-hud-window");
        let countdown_label = gtk4::Label::new(Some("3"));
        countdown_label.add_css_class("openscreen-countdown-pill");
        countdown_win.set_child(Some(&countdown_label));

        let cd_key = gtk4::EventControllerKey::new();
        {
            let rt_ref = Rc::clone(&runtime);
            let cd_win_ref = countdown_win.clone();
            let notice_ref = status_notice.clone();
            cd_key.connect_key_pressed(move |_ctrl, keyval, _code, _mods| {
                if keyval == gdk::Key::Escape {
                    let mut st = rt_ref.borrow_mut();
                    st.countdown_active = false;
                    if let Some(mut cap) = st.capture.take() {
                        cap.cancel_and_cleanup();
                    }
                    cd_win_ref.set_visible(false);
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
        bar_box.append(&restart_btn);
        bar_box.append(&cancel_btn);
        bar_box.append(&studio_btn);
        bar_box.append(&notes_btn);
        // Blue self-update pill right before Language when idle (`manual-e2e-checklist.md:987-988`)
        let hud_install_channel = openscreen_app::updater::probe_install_channel();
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
            hud_update_btn.connect_clicked(move |_| {
                if let (Some(prepared), Some(widget)) =
                    (slot_ref.borrow().clone(), btn_weak.upgrade())
                {
                    let cat = LocaleCatalog::load_default(&rt_ref.borrow().locale);
                    super::header_bar::trigger_linux_update_install(
                        &widget,
                        &cat,
                        hud_install_channel,
                        &prepared,
                    );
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
                    *slot_ref.borrow_mut() = Some(prepared);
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
            let bar_ref = bar_box.clone();
            let cap_ref = capsule.clone();
            let src_lbl_ref = source_lbl.clone();
            let lng_lbl_ref = lang_code_lbl.clone();
            let lng_inner_ref = lang_inner.clone();
            let drag_ref = drag_handle.clone();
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
                restart_btn.clone().upcast(),
                cancel_btn.clone().upcast(),
                studio_btn.clone().upcast(),
                notes_btn.clone().upcast(),
                lang_btn.clone().upcast(),
                hide_btn.clone().upcast(),
                quit_btn.clone().upcast(),
            ];
            orient_btn.connect_clicked(move |_| {
                let vert = {
                    let mut st = rt_ref.borrow_mut();
                    st.vertical = !st.vertical;
                    st.vertical
                };
                let orient = if vert {
                    gtk4::Orientation::Vertical
                } else {
                    gtk4::Orientation::Horizontal
                };
                bar_ref.set_orientation(orient);
                cap_ref.set_orientation(orient);
                src_lbl_ref.set_visible(!vert);
                lng_lbl_ref.set_visible(!vert);
                let align = if vert {
                    gtk4::Align::Center
                } else {
                    gtk4::Align::Fill
                };
                drag_ref.set_halign(gtk4::Align::Center);
                drag_ref.set_margin_start(if vert { 0 } else { 4 });
                drag_ref.set_margin_end(if vert { 0 } else { 2 });
                cap_ref.set_halign(align);
                lng_inner_ref.set_halign(gtk4::Align::Center);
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
            });
        }

        // Wire SysAudio, Mic, Cursor toggles
        {
            let rt_ref = Rc::clone(&runtime);
            sys_audio_btn.connect_toggled(move |btn| {
                let on = btn.is_active();
                rt_ref.borrow_mut().system_audio = on;
                btn.set_child(Some(&lucide_image(
                    if on { VectorIcon::Volume2 } else { VectorIcon::VolumeX },
                    16,
                    if on { "#10b981" } else { "#828c99" },
                    "audio-volume-high-symbolic",
                )));
            });
        }
        {
            let rt_ref = Rc::clone(&runtime);
            mic_btn.connect_toggled(move |btn| {
                let on = btn.is_active();
                rt_ref.borrow_mut().mic_enabled = on;
                btn.set_child(Some(&lucide_image(
                    if on { VectorIcon::Mic } else { VectorIcon::MicOff },
                    16,
                    if on { "#10b981" } else { "#828c99" },
                    "audio-input-microphone-symbolic",
                )));
            });
        }
        {
            let rt_ref = Rc::clone(&runtime);
            cursor_btn.connect_toggled(move |btn| {
                let on = btn.is_active();
                rt_ref.borrow_mut().editable_cursor = on;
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
                    if active { VectorIcon::Camera } else { VectorIcon::CameraOff },
                    16,
                    if active { "#10b981" } else { "#828c99" },
                    "camera-web-symbolic",
                )));
                eye_ref.set_visible(active);

                let (w, h) = {
                    let mut p = pol_ref.borrow_mut();
                    p.camera_active = active;
                    p.camera_collapsed = false;
                    p.camera_preview_dimensions()
                };
                cam_ref.set_visible(w > 0 && h > 0);
                cam_ref.set_content_width(w);
                cam_ref.set_content_height(h);

                if active {
                    let mut st = rt_ref.borrow_mut();
                    if st.cam_stream.is_none() {
                        if let Some(dev) = st.selected_camera.clone() {
                            st.cam_stream = Some(LiveCameraPreviewStream::start(dev, 320, 180));
                        }
                    }
                    drop(st);
                    if rt_ref.borrow().camera_preview_visible {
                        cam_win_ref.present();
                    }
                    let rt_poll = Rc::clone(&rt_ref);
                    let pol_poll = Rc::clone(&pol_ref);
                    let area_poll = cam_ref.clone();
                    glib::timeout_add_local(Duration::from_millis(66), move || {
                        if !pol_poll.borrow().camera_active {
                            return glib::ControlFlow::Break;
                        }
                        if rt_poll.borrow().cam_stream.is_some() {
                            area_poll.queue_draw();
                        }
                        glib::ControlFlow::Continue
                    });
                } else {
                    rt_ref.borrow_mut().cam_stream = None;
                    cam_win_ref.set_visible(false);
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
                    if show { VectorIcon::Eye } else { VectorIcon::EyeOff },
                    16,
                    if show { "#10b981" } else { "#828c99" },
                    "view-reveal-symbolic",
                )));
                let (w, h) = {
                    let mut p = pol_ref.borrow_mut();
                    p.camera_collapsed = !show;
                    p.camera_preview_dimensions()
                };
                if w > 0 && h > 0 {
                    cam_ref.set_content_width(w);
                    cam_ref.set_content_height(h);
                }
                if show && pol_ref.borrow().camera_active {
                    cam_win_ref.present();
                } else {
                    cam_win_ref.set_visible(false);
                }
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

        let apply_recording_visuals = {
            let rec_btn_ref = record_btn.clone();
            let rec_lbl_ref = record_label.clone();
            let pause_ref = pause_btn.clone();
            let restart_ref = restart_btn.clone();
            let cancel_ref = cancel_btn.clone();
            let studio_ref = studio_btn.clone();
            let upd_btn_ref = hud_update_btn.clone();
            let upd_slot_ref = Rc::clone(&hud_prepared_update);
            let locked = pre_take_widgets.clone();
            Rc::new(move |recording: bool, paused: bool| {
                for w in &locked {
                    w.set_sensitive(!recording);
                    w.set_opacity(if recording { 0.5 } else { 1.0 });
                }
                pause_ref.set_visible(recording);
                restart_ref.set_visible(recording);
                cancel_ref.set_visible(recording);
                studio_ref.set_visible(!recording);
                upd_btn_ref.set_visible(!recording && upd_slot_ref.borrow().is_some());
                rec_lbl_ref.set_visible(recording);

                rec_btn_ref.remove_css_class("openscreen-record-btn");
                rec_btn_ref.remove_css_class("openscreen-record-btn-recording");
                rec_btn_ref.remove_css_class("openscreen-record-btn-paused");
                if recording {
                    if paused {
                        rec_btn_ref.add_css_class("openscreen-record-btn-paused");
                        pause_ref.set_child(Some(&lucide_image(
                            VectorIcon::Play,
                            16,
                            "#fbbf24",
                            "media-playback-start-symbolic",
                        )));
                    } else {
                        rec_btn_ref.add_css_class("openscreen-record-btn-recording");
                        pause_ref.set_child(Some(&lucide_image(
                            VectorIcon::Pause,
                            16,
                            "#f5f7fa",
                            "media-playback-pause-symbolic",
                        )));
                    }
                } else {
                    rec_btn_ref.add_css_class("openscreen-record-btn");
                    rec_lbl_ref.set_text("");
                }
            })
        };

        // Start a real PipeWire capture session (with optional 3s countdown)
        let begin_recording_session: Rc<dyn Fn()> = {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let cfg_dir = opts.config_dir.clone();
            let vis_fn = Rc::clone(&apply_recording_visuals);
            let rec_lbl_ref = record_label.clone();
            let notice_ref = status_notice.clone();
            let cd_win_ref = countdown_win.clone();
            let cd_lbl_ref = countdown_label.clone();
            let toggle_cb = Rc::clone(&opts.on_toggle_record);
            let hud = window.downgrade();

            Rc::new(move || {
                if rt_ref.borrow().capture.is_some() {
                    return;
                }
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
                let stamp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                let out_path = rec_dir.join(format!("recording-{stamp}.mp4"));

                let (sys_aud, mic_on, mic_dev, editable, use_cd) = {
                    let st = rt_ref.borrow();
                    let resolved_mic = st
                        .selected_mic
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"))
                        .map(ToOwned::to_owned);
                    (
                        st.system_audio,
                        st.mic_enabled,
                        resolved_mic,
                        st.editable_cursor,
                        st.countdown_enabled,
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
                    probe_only: false,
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
                    match PipeWireCaptureProcess::spawn(&helper, &req) {
                        Ok(proc) => {
                            rt_ref.borrow_mut().capture = Some(proc);
                            notice_ref.set_visible(false);
                        }
                        Err(err) => {
                            notice_ref.set_text(&format!("Capture failed: {err}"));
                            notice_ref.set_visible(true);
                            pol_ref.borrow_mut().recording = false;
                            vis_fn(false, false);
                            return;
                        }
                    }
                } else {
                    notice_ref.set_text("openscreen-pipewire-helper not found");
                    notice_ref.set_visible(true);
                    return;
                }

                {
                    let mut st = rt_ref.borrow_mut();
                    st.countdown_active = true;
                    st.countdown_remaining = if use_cd { 3 } else { 0 };
                }
                cd_lbl_ref.set_text("3");

                // Poll capture events, countdown ticks, and tabular MM:SS timer
                let rt_poll = Rc::clone(&rt_ref);
                let pol_poll = Rc::clone(&pol_ref);
                let vis_poll = Rc::clone(&vis_fn);
                let lbl_poll = rec_lbl_ref.clone();
                let notice_poll = notice_ref.clone();
                let cd_w = cd_win_ref.clone();
                let cd_l = cd_lbl_ref.clone();
                let t_cb = Rc::clone(&toggle_cb);
                let cd_ticks = Rc::new(RefCell::new(0u32));

                glib::timeout_add_local(Duration::from_millis(100), move || {
                    let mut st_guard = rt_poll.borrow_mut();
                    let st = &mut *st_guard;
                    let mut source_ready = false;
                    let mut err_event: Option<(Option<String>, String)> = None;
                    let mut child_exited_early = false;
                    if let Some(cap) = st.capture.as_mut() {
                        for ev in cap.poll_events() {
                            match ev {
                                PipeWireHelperEvent::SourceSelected { .. } => source_ready = true,
                                PipeWireHelperEvent::Error { code, message } => {
                                    err_event = Some((code, message));
                                }
                                _ => {}
                            }
                        }
                        if cap.is_source_selected() {
                            source_ready = true;
                        }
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
                        st.capture = None;
                        cd_w.set_visible(false);
                        pol_poll.borrow_mut().recording = false;
                        vis_poll(false, false);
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
                        st.capture = None;
                        cd_w.set_visible(false);
                        pol_poll.borrow_mut().recording = false;
                        vis_poll(false, false);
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
                        if source_ready {
                            let mut ticks = cd_ticks.borrow_mut();
                            if use_cd && *ticks == 0 && st.countdown_remaining == 3 {
                                cd_w.present();
                            }
                            *ticks += 1;
                            if !use_cd || *ticks >= 10 {
                                *ticks = 0;
                                if st.countdown_remaining > 1 {
                                    st.countdown_remaining -= 1;
                                    cd_l.set_text(&st.countdown_remaining.to_string());
                                } else {
                                    st.countdown_active = false;
                                    cd_w.set_visible(false);
                                    if let Some(cap) = st.capture.as_mut() {
                                        if let Err(e) = cap.start_deferred_recording() {
                                            notice_poll.set_text(&format!("Recording error: {e}"));
                                            notice_poll.set_visible(true);
                                            st.capture = None;
                                            return glib::ControlFlow::Break;
                                        }
                                    }
                                    pol_poll.borrow_mut().recording = true;
                                    vis_poll(true, false);
                                    lbl_poll.set_text("00:00");
                                    t_cb(true);
                                }
                            }
                        }
                        return glib::ControlFlow::Continue;
                    }

                    if !pol_poll.borrow().recording {
                        return glib::ControlFlow::Break;
                    }
                    if let Some(cap) = st.capture.as_ref() {
                        let secs = cap.active_elapsed().as_secs();
                        let mm = secs / 60;
                        let ss = secs % 60;
                        lbl_poll.set_text(&format!("{mm:02}:{ss:02}"));
                    }
                    glib::ControlFlow::Continue
                });
            })
        };

        // Wire Record / Stop button
        {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let start_fn = Rc::clone(&begin_recording_session);
            let vis_fn = Rc::clone(&apply_recording_visuals);
            let toggle_cb = Rc::clone(&opts.on_toggle_record);
            let finish_cb = Rc::clone(&opts.on_recording_finished);
            let notice_ref = status_notice.clone();
            let win_ref = window.clone();

            record_btn.connect_clicked(move |_| {
                let was_recording = pol_ref.borrow().recording;
                if !was_recording {
                    start_fn();
                } else {
                    pol_ref.borrow_mut().recording = false;
                    vis_fn(false, false);
                    toggle_cb(false);
                    let (cap_opt, auto_zoom, add_to_proj) = {
                        let mut st = rt_ref.borrow_mut();
                        (
                            st.capture.take(),
                            st.auto_zoom,
                            st.add_to_current_project,
                        )
                    };
                    if let Some(mut cap) = cap_opt {
                        notice_ref.set_text("Saving recording…");
                        notice_ref.set_visible(true);
                        match cap.stop_and_finalize(auto_zoom) {
                            Ok(rec) => {
                                notice_ref.set_visible(false);
                                win_ref.set_visible(false);
                                finish_cb(rec, add_to_proj);
                            }
                            Err(err) => {
                                notice_ref.set_text(&format!("Save failed: {err}"));
                                notice_ref.set_visible(true);
                            }
                        }
                    }
                }
            });
        }

        // Wire Pause / Resume
        {
            let rt_ref = Rc::clone(&runtime);
            let vis_fn = Rc::clone(&apply_recording_visuals);
            pause_btn.connect_clicked(move |_| {
                let mut st = rt_ref.borrow_mut();
                if let Some(cap) = st.capture.as_mut() {
                    if cap.is_paused() {
                        let _ = cap.resume();
                        vis_fn(true, false);
                    } else {
                        let _ = cap.pause();
                        vis_fn(true, true);
                    }
                }
            });
        }

        // Wire Restart take
        {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let start_fn = Rc::clone(&begin_recording_session);
            restart_btn.connect_clicked(move |_| {
                if let Some(mut cap) = rt_ref.borrow_mut().capture.take() {
                    cap.cancel_and_cleanup();
                }
                pol_ref.borrow_mut().recording = false;
                start_fn();
            });
        }

        // Wire Cancel & discard recording (returns cleanly to Idle HUD)
        {
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            let vis_fn = Rc::clone(&apply_recording_visuals);
            let toggle_cb = Rc::clone(&opts.on_toggle_record);
            let cd_w = countdown_win.clone();
            cancel_btn.connect_clicked(move |_| {
                {
                    let mut st = rt_ref.borrow_mut();
                    st.countdown_active = false;
                    if let Some(mut cap) = st.capture.take() {
                        cap.cancel_and_cleanup();
                    }
                }
                cd_w.set_visible(false);
                pol_ref.borrow_mut().recording = false;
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
            let pol_ref = Rc::clone(&policy);
            let rt_ref = Rc::clone(&runtime);
            studio_btn.connect_clicked(move |_| {
                if !pol_ref.borrow().recording {
                    let mut st = rt_ref.borrow_mut();
                    st.countdown_active = false;
                    if let Some(mut cap) = st.capture.take() {
                        cap.cancel_and_cleanup();
                    }
                }
                cd_w.set_visible(false);
                win_ref.set_visible(false);
                cam_w.set_visible(false);
                st_cb();
            });
        }

        // Wire Hide (Wayland-safe hide + 1x1 camera shrink)
        {
            let pol_ref = Rc::clone(&policy);
            let win_ref = window.clone();
            let cam_ref = camera_preview.clone();
            hide_btn.connect_clicked(move |_| {
                let (cmd, (w, h)) = {
                    let mut p = pol_ref.borrow_mut();
                    let cmd = p.hide_bar();
                    (cmd, p.camera_preview_dimensions())
                };
                if cmd == HudWindowCommand::Hide {
                    win_ref.set_visible(false);
                }
                if w > 0 && h > 0 {
                    cam_ref.set_content_width(w);
                    cam_ref.set_content_height(h);
                }
            });
        }

        // Wire Quit
        {
            let quit_cb = Rc::clone(&opts.on_quit);
            let win_ref = window.clone();
            let cam_w = floating_camera_win.clone();
            let notes_w = notes_win.clone();
            let cd_w = countdown_win.clone();
            let rt_ref = Rc::clone(&runtime);
            quit_btn.connect_clicked(move |_| {
                if let Some(mut cap) = rt_ref.borrow_mut().capture.take() {
                    cap.cancel_and_cleanup();
                }
                rt_ref.borrow_mut().mic_meter = None;
                rt_ref.borrow_mut().cam_stream = None;
                cam_w.close();
                notes_w.close();
                cd_w.close();
                win_ref.close();
                quit_cb();
            });
        }

        Self {
            window,
            bar_box,
            policy,
            orient_btn,
            source_btn,
            sys_audio_btn,
            auto_zoom_switch: az_switch,
            countdown_switch,
            rec_dir_label: rec_dir_lbl,
            mic_btn,
            camera_toggle_btn,
            cam_eye_btn,
            settings_btn,
            cursor_btn,
            record_btn,
            record_label,
            pause_btn,
            restart_btn,
            cancel_btn,
            studio_btn,
            notes_btn,
            lang_btn,
            hide_btn,
            quit_btn,
            camera_preview,
            floating_camera_win,
            countdown_win,
            countdown_label,
            notes_win,
            status_notice,
            mic_dropdown: mic_dd,
            cam_dropdown: cam_dd,
            real_mics,
            real_cams,
            config_dir: opts.config_dir,
            begin_recording: begin_recording_session,
            runtime,
        }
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
        self.rec_dir_label
            .set_text(&format!("Recordings: {}", effective_dir.display()));

        self.sys_audio_btn.set_active(options.system_audio);
        self.mic_btn.set_active(options.microphone);
        self.camera_toggle_btn.set_active(options.camera);
        if options.camera && cam_changed && self.camera_toggle_btn.is_active() {
            let mut st = self.runtime.borrow_mut();
            if st.cam_stream.is_none() {
                if let Some(dev) = st.selected_camera.clone() {
                    st.cam_stream = Some(LiveCameraPreviewStream::start(dev, 320, 180));
                }
            }
        }
        self.cursor_btn.set_active(options.editable_cursor);
        self.auto_zoom_switch.set_active(options.auto_zoom);
        self.countdown_switch.set_active(options.countdown_sec >= 3);
    }

    /// Immediately trigger recording capture (opening the XDG `ScreenCast` portal on Wayland,
    /// or capturing the display on X11) if the HUD is currently idle.
    pub fn start_recording_now(&self) -> bool {
        if self.policy.borrow().recording || self.runtime.borrow().capture.is_some() {
            return false;
        }
        (self.begin_recording)();
        true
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
                if !pol_ref.borrow().recording && rt_ref.borrow().capture.is_none() {
                    start_fn();
                }
            });
        }
    }

    pub fn is_vertical(&self) -> bool {
        self.runtime.borrow().vertical
    }

    pub fn restore_wayland_safe(&self) {
        let (cmd, (w, h)) = {
            let mut p = self.policy.borrow_mut();
            let cmd = p.show_bar();
            (cmd, p.camera_preview_dimensions())
        };
        if cmd == HudWindowCommand::ShowAndPresent {
            self.window.set_visible(true);
            self.window.present();
        }
        if w > 0 && h > 0 {
            self.camera_preview.set_content_width(w);
            self.camera_preview.set_content_height(h);
        }
    }
}

fn make_hud_divider(vertical: bool) -> gtk4::Box {
    let d = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    d.add_css_class(if vertical {
        "openscreen-hud-divider-h"
    } else {
        "openscreen-hud-divider"
    });
    d
}

fn draw_live_camera_frame(cr: &gtk4::cairo::Context, w: f64, h: f64, st: &HudRuntimeState) {
    cr.set_source_rgb(0.08, 0.10, 0.13);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    if let Some(stream) = &st.cam_stream {
        if let Some(frame) = stream.latest_frame() {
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
                let sx = w / (fw.max(1) as f64);
                let sy = h / (fh.max(1) as f64);
                let _ = cr.save();
                cr.scale(sx, sy);
                let _ = cr.set_source_surface(&surf, 0.0, 0.0);
                let _ = cr.paint();
                let _ = cr.restore();
                return;
            }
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
