//! Editor Record workspace (`EditorMode::Rec`) matching v2.5.0 (`RecStage.tsx`), Windows,
//! and macOS visual parity with Linux-native Wayland/X11 portal handoff:
//! - Left 16:9 dark preview card (`max-width: 720px`) with live mirrored V4L2 camera feed
//!   when Camera is toggled on, top-left frosted source badge, and bottom-left live Mic VU pill
//!   when Microphone is toggled on.
//! - Right `360px` settings panel with dynamic icons, inline Microphone & Camera device
//!   selectors, Editable cursor, Auto-zoom, 3s Countdown toggle, interactive Recordings folder
//!   picker + Reset, and T-001 "Add to current project" toggle.
//! - Footer `[Cancel]` + mint `[● Start recording]` CTA that immediately hides the editor,
//!   releases preview devices, and launches the HUD with `auto_start: true` so the GNOME/XDG
//!   `ScreenCast` portal opens directly without a second Rec click.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use libadwaita as adw;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::recordings_store::default_recordings_dir;
use openscreen_app::settings_store::{save_persisted_settings, PersistedNativeSettings};

use super::{OnLaunchHudFromEditor, RecordOptions};
use crate::capture::{
    enumerate_linux_microphones, resolve_effective_recordings_dir, unmute_linux_microphone,
    AudioInputDevice, LiveMicLevelMeter,
};
use crate::desktop::{detect_session_kind, DesktopSessionKind};
use crate::i18n::{LocaleCatalog, LocaleRegistry};
use crate::icons::lucide_image;
use crate::theme::apply_interactive_cursors;
use crate::webcam::{enumerate_v4l2_devices, LiveCameraPreviewStream};

pub struct RecordTabDeps {
    pub window: adw::ApplicationWindow,
    pub catalog: Rc<RefCell<LocaleCatalog>>,
    pub locale_reg: Rc<LocaleRegistry>,
    pub settings: Rc<RefCell<PersistedNativeSettings>>,
    pub config_dir: PathBuf,
    pub on_cancel: Rc<dyn Fn()>,
    pub on_launch_hud: OnLaunchHudFromEditor,
}

pub struct RecordTabWidget {
    pub root: gtk4::Box,
    pub start_btn: gtk4::Button,
    pub cancel_btn: gtk4::Button,
    pub system_audio_btn: gtk4::Switch,
    pub microphone_btn: gtk4::Switch,
    pub camera_btn: gtk4::Switch,
    pub editable_cursor_btn: gtk4::Switch,
    pub auto_zoom_btn: gtk4::Switch,
    pub countdown_btn: gtk4::Switch,
    pub keystrokes_btn: gtk4::Switch,
    pub add_to_project_btn: gtk4::Switch,
    pub footer_hint_label: gtk4::Label,
    pub preview_subtitle_label: gtk4::Label,
    on_tab_active: Rc<dyn Fn(bool)>,
}

impl RecordTabWidget {
    pub fn set_active(&self, active: bool) {
        (self.on_tab_active)(active);
    }
}

struct RecTabLivePreview {
    active_tab: bool,
    cam_stream: Option<LiveCameraPreviewStream>,
    mic_meter: Option<LiveMicLevelMeter>,
    mic_level: f32,
    cam_poll_gen: u64,
    mic_poll_gen: u64,
}

pub fn build_record_tab(deps: RecordTabDeps) -> RecordTabWidget {
    let RecordTabDeps {
        window,
        catalog,
        locale_reg,
        settings,
        config_dir,
        on_cancel,
        on_launch_hud,
    } = deps;

    let cat_init = catalog.borrow().clone();
    let is_x11 = detect_session_kind() == DesktopSessionKind::X11;
    let (source_key, source_fallback) = record_source_copy(is_x11);
    let (footer_hint_key, footer_hint_fallback) = record_footer_hint_copy(is_x11);
    let source_hint_init = cat_init.t_or(source_key, source_fallback);

    let real_mics = Rc::new(RefCell::new(enumerate_linux_microphones()));
    let real_cams = enumerate_v4l2_devices();

    let (
        init_sys_audio,
        init_mic,
        init_cam,
        init_cursor,
        init_auto_zoom,
        init_countdown,
        init_keystrokes,
        init_mic_id,
        init_cam_id,
        init_custom_rec_dir,
    ) = {
        let s = settings.borrow();
        let prefs = &s.recording_prefs;
        let custom_dir = s
            .recordings_dir
            .as_deref()
            .or(prefs.recordings_dir.as_deref())
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(PathBuf::from);
        (
            prefs.system_audio,
            prefs.mic_enabled && !real_mics.borrow().is_empty(),
            prefs.camera_enabled && !real_cams.is_empty(),
            prefs.editable_cursor,
            prefs.auto_zoom,
            s.rec_countdown_sec >= 3 || prefs.countdown_sec >= 3,
            prefs.keystroke_overlay_enabled,
            prefs.mic_device_id.clone(),
            prefs.cam_device_id.clone(),
            custom_dir,
        )
    };

    let selected_mic: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new({
        let mics = real_mics.borrow();
        init_mic_id
            .as_deref()
            .and_then(|saved| {
                mics.iter()
                    .find(|m| m.node_name == saved)
                    .map(|m| m.node_name.clone())
            })
            .or_else(|| mics.first().map(|m| m.node_name.clone()))
    }));
    let selected_camera: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(
        init_cam_id
            .as_deref()
            .and_then(|saved| {
                let saved_path = Path::new(saved);
                real_cams
                    .iter()
                    .find(|c| c.path == saved_path)
                    .map(|c| c.path.clone())
            })
            .or_else(|| real_cams.first().map(|c| c.path.clone())),
    ));
    let custom_recordings_dir: Rc<RefCell<Option<PathBuf>>> =
        Rc::new(RefCell::new(init_custom_rec_dir));

    let live = Rc::new(RefCell::new(RecTabLivePreview {
        active_tab: false,
        cam_stream: None,
        mic_meter: None,
        mic_level: 0.0,
        cam_poll_gen: 0,
        mic_poll_gen: 0,
    }));

    let rec_root = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    rec_root.set_margin_top(14);
    rec_root.set_margin_bottom(14);
    rec_root.set_margin_start(20);
    rec_root.set_margin_end(20);

    let rec_hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 20);
    rec_hbox.set_vexpand(true);
    rec_hbox.set_hexpand(true);

    // ── Left 16:9 Preview Card (max-width 720px, centered, dark gradient + live cam/VU) ──
    let rec_preview_card = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    rec_preview_card.add_css_class("openscreen-rec-preview");
    rec_preview_card.set_overflow(gtk4::Overflow::Hidden);
    rec_preview_card.set_vexpand(true);
    rec_preview_card.set_hexpand(true);

    let rec_preview_stack = gtk4::Stack::new();
    rec_preview_stack.set_hexpand(true);
    rec_preview_stack.set_vexpand(true);

    let rec_center_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    rec_center_box.set_valign(gtk4::Align::Center);
    rec_center_box.set_halign(gtk4::Align::Center);
    rec_center_box.set_vexpand(true);
    rec_center_box.set_hexpand(true);
    rec_center_box.set_margin_start(20);
    rec_center_box.set_margin_end(20);
    rec_center_box.append(&lucide_image(
        VectorIcon::MonitorSmartphone,
        28,
        "#b4bcc8",
        "video-display-symbolic",
    ));
    let rec_hint_title = gtk4::Label::new(Some(&source_hint_init));
    rec_hint_title.add_css_class("openscreen-rec-preview-title");
    rec_hint_title.set_wrap(true);
    rec_hint_title.set_justify(gtk4::Justification::Center);
    locale_reg.bind_label(&rec_hint_title, source_key, source_fallback);

    let preview_subtitle_label = gtk4::Label::new(Some(&cat_init.t_or(
        "editor.rec.turnOnCameraHint",
        "Turn on the camera for a live preview",
    )));
    preview_subtitle_label.set_wrap(true);
    preview_subtitle_label.set_max_width_chars(44);
    preview_subtitle_label.set_justify(gtk4::Justification::Center);
    preview_subtitle_label.add_css_class("openscreen-rec-preview-hint");
    locale_reg.bind_label(
        &preview_subtitle_label,
        "editor.rec.turnOnCameraHint",
        "Turn on the camera for a live preview",
    );
    rec_center_box.append(&rec_hint_title);
    rec_center_box.append(&preview_subtitle_label);
    rec_preview_stack.add_named(&rec_center_box, Some("placeholder"));

    let rec_cam_area = gtk4::DrawingArea::new();
    rec_cam_area.set_hexpand(true);
    rec_cam_area.set_vexpand(true);
    {
        let live_ref = Rc::clone(&live);
        let cat_ref = Rc::clone(&catalog);
        let has_cams = !real_cams.is_empty();
        rec_cam_area.set_draw_func(move |_area, cr, w, h| {
            draw_rec_camera_preview(
                cr,
                w as f64,
                h as f64,
                &live_ref.borrow(),
                &cat_ref.borrow(),
                has_cams,
            );
        });
    }
    rec_preview_stack.add_named(&rec_cam_area, Some("camera"));
    rec_preview_stack.set_visible_child_name(if init_cam { "camera" } else { "placeholder" });
    rec_preview_card.append(&rec_preview_stack);

    // Top-left frosted source badge
    let rec_badge = gtk4::Box::new(gtk4::Orientation::Horizontal, 7);
    rec_badge.add_css_class("openscreen-rec-badge");
    rec_badge.set_halign(gtk4::Align::Start);
    rec_badge.set_valign(gtk4::Align::Start);
    rec_badge.set_margin_top(16);
    rec_badge.set_margin_start(16);
    rec_badge.append(&lucide_image(
        VectorIcon::RecordDot,
        9,
        "#f87171",
        "media-record-symbolic",
    ));
    let rec_badge_lbl = gtk4::Label::new(Some(&source_hint_init));
    locale_reg.bind_label(&rec_badge_lbl, source_key, source_fallback);
    rec_badge.append(&rec_badge_lbl);

    // Bottom-left frosted Mic VU equalizer pill (visible only when Microphone is On)
    let rec_mic_pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    rec_mic_pill.add_css_class("openscreen-rec-badge");
    rec_mic_pill.set_halign(gtk4::Align::Start);
    rec_mic_pill.set_valign(gtk4::Align::End);
    rec_mic_pill.set_margin_bottom(16);
    rec_mic_pill.set_margin_start(16);
    rec_mic_pill.set_visible(init_mic);
    rec_mic_pill.append(&lucide_image(
        VectorIcon::Mic,
        14,
        crate::theme::BRAND_HEX,
        "audio-input-microphone-symbolic",
    ));
    let rec_mic_eq_overlay = gtk4::DrawingArea::new();
    rec_mic_eq_overlay.set_content_width(92);
    rec_mic_eq_overlay.set_content_height(16);
    rec_mic_eq_overlay.set_valign(gtk4::Align::Center);
    {
        let live_ref = Rc::clone(&live);
        rec_mic_eq_overlay.set_draw_func(move |_area, cr, w, h| {
            draw_mic_equalizer(cr, w as f64, h as f64, live_ref.borrow().mic_level);
        });
    }
    rec_mic_pill.append(&rec_mic_eq_overlay);

    // Inline 12-segment Mic VU equalizer placed directly under the Microphone dropdown
    let rec_mic_eq_inline = gtk4::DrawingArea::new();
    rec_mic_eq_inline.set_content_height(18);
    rec_mic_eq_inline.set_hexpand(true);
    rec_mic_eq_inline.set_valign(gtk4::Align::Center);
    {
        let live_ref = Rc::clone(&live);
        rec_mic_eq_inline.set_draw_func(move |_area, cr, w, h| {
            draw_mic_equalizer(cr, w as f64, h as f64, live_ref.borrow().mic_level);
        });
    }

    let rec_card_overlay = gtk4::Overlay::new();
    rec_card_overlay.set_hexpand(true);
    rec_card_overlay.set_vexpand(true);
    rec_card_overlay.set_child(Some(&rec_preview_card));
    rec_card_overlay.add_overlay(&rec_badge);
    rec_card_overlay.add_overlay(&rec_mic_pill);

    let rec_aspect = gtk4::AspectFrame::new(0.5, 0.5, 16.0 / 9.0, false);
    rec_aspect.set_hexpand(true);
    rec_aspect.set_vexpand(true);
    rec_aspect.set_child(Some(&rec_card_overlay));

    let rec_clamp = adw::Clamp::new();
    rec_clamp.set_maximum_size(720);
    rec_clamp.set_tightening_threshold(540);
    rec_clamp.set_hexpand(true);
    rec_clamp.set_vexpand(true);
    rec_clamp.set_child(Some(&rec_aspect));

    // ── Live preview lifecycle helpers ──
    let start_cam_preview: Rc<dyn Fn()> = {
        let live_ref = Rc::clone(&live);
        let sel_cam = Rc::clone(&selected_camera);
        let area_ref = rec_cam_area.clone();
        Rc::new(move || {
            let dev = sel_cam.borrow().clone();
            let gen = {
                let mut st = live_ref.borrow_mut();
                if !st.active_tab {
                    return;
                }
                st.cam_poll_gen = st.cam_poll_gen.wrapping_add(1);
                st.cam_stream = dev.map(|p| LiveCameraPreviewStream::start(p, 320, 180));
                st.cam_poll_gen
            };
            area_ref.queue_draw();
            let live_poll = Rc::clone(&live_ref);
            let area_poll = area_ref.clone();
            let area_weak = area_ref.downgrade();
            gtk4::glib::timeout_add_local(Duration::from_millis(66), move || {
                if area_weak.upgrade().is_none() {
                    return gtk4::glib::ControlFlow::Break;
                }
                let st = live_poll.borrow();
                if !st.active_tab || st.cam_poll_gen != gen || st.cam_stream.is_none() {
                    return gtk4::glib::ControlFlow::Break;
                }
                area_poll.queue_draw();
                gtk4::glib::ControlFlow::Continue
            });
        })
    };

    let stop_cam_preview: Rc<dyn Fn()> = {
        let live_ref = Rc::clone(&live);
        Rc::new(move || {
            let mut st = live_ref.borrow_mut();
            st.cam_poll_gen = st.cam_poll_gen.wrapping_add(1);
            st.cam_stream = None;
        })
    };

    let start_mic_meter: Rc<dyn Fn()> = {
        let live_ref = Rc::clone(&live);
        let sel_mic = Rc::clone(&selected_mic);
        let eq_overlay = rec_mic_eq_overlay.clone();
        let eq_inline = rec_mic_eq_inline.clone();
        Rc::new(move || {
            let dev = sel_mic.borrow().clone();
            let gen = {
                let mut st = live_ref.borrow_mut();
                if !st.active_tab {
                    return;
                }
                st.mic_poll_gen = st.mic_poll_gen.wrapping_add(1);
                st.mic_level = 0.0;
                st.mic_meter = Some(LiveMicLevelMeter::start(dev));
                st.mic_poll_gen
            };
            eq_overlay.queue_draw();
            eq_inline.queue_draw();
            let live_poll = Rc::clone(&live_ref);
            let eq_ov_poll = eq_overlay.clone();
            let eq_in_poll = eq_inline.clone();
            let eq_weak = eq_overlay.downgrade();
            gtk4::glib::timeout_add_local(Duration::from_millis(55), move || {
                if eq_weak.upgrade().is_none() {
                    return gtk4::glib::ControlFlow::Break;
                }
                let lvl = {
                    let mut st = live_poll.borrow_mut();
                    if !st.active_tab || st.mic_poll_gen != gen {
                        return gtk4::glib::ControlFlow::Break;
                    }
                    let Some(meter) = st.mic_meter.as_ref() else {
                        return gtk4::glib::ControlFlow::Break;
                    };
                    let l = meter.current_level();
                    st.mic_level = l;
                    l
                };
                let _ = lvl;
                eq_ov_poll.queue_draw();
                eq_in_poll.queue_draw();
                gtk4::glib::ControlFlow::Continue
            });
        })
    };

    let stop_mic_meter: Rc<dyn Fn()> = {
        let live_ref = Rc::clone(&live);
        let eq_overlay = rec_mic_eq_overlay.clone();
        let eq_inline = rec_mic_eq_inline.clone();
        Rc::new(move || {
            {
                let mut st = live_ref.borrow_mut();
                st.mic_poll_gen = st.mic_poll_gen.wrapping_add(1);
                st.mic_meter = None;
                st.mic_level = 0.0;
            }
            eq_overlay.queue_draw();
            eq_inline.queue_draw();
        })
    };

    // ── Right 360px Settings Card (`.openscreen-rec-panel`) ──
    let rec_side = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    rec_side.add_css_class("openscreen-rec-panel");
    rec_side.set_width_request(328);
    rec_side.set_hexpand(false);
    rec_side.set_valign(gtk4::Align::Fill);

    let rec_side_inner = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    rec_side_inner.set_margin_top(6);
    rec_side_inner.set_margin_bottom(6);
    rec_side_inner.set_margin_start(16);
    rec_side_inner.set_margin_end(16);

    let make_row_shell = |icon: VectorIcon,
                          color: &str,
                          fallback_icon: &str,
                          key: &'static str,
                          fallback_txt: &'static str,
                          right: &gtk4::Widget|
     -> (gtk4::Box, gtk4::Box) {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        row.set_height_request(46);
        let icon_slot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        icon_slot.set_valign(gtk4::Align::Center);
        icon_slot.append(&lucide_image(icon, 16, color, fallback_icon));
        let lbl = gtk4::Label::new(Some(&cat_init.t_or(key, fallback_txt)));
        lbl.add_css_class("heading");
        lbl.set_wrap(true);
        lbl.set_max_width_chars(24);
        lbl.set_hexpand(true);
        lbl.set_xalign(0.0);
        locale_reg.bind_label(&lbl, key, fallback_txt);
        row.append(&icon_slot);
        row.append(&lbl);
        row.append(right);
        (row, icon_slot)
    };

    let make_switch = |initial_on: bool| {
        let sw = gtk4::Switch::new();
        sw.set_active(initial_on);
        sw.set_valign(gtk4::Align::Center);
        sw
    };

    // Row 1: Source (non-interactive muted text on Linux; portal decides on Start)
    let source_lbl = gtk4::Label::new(Some(&source_hint_init));
    source_lbl.add_css_class("caption");
    source_lbl.add_css_class("openscreen-muted");
    source_lbl.set_wrap(true);
    source_lbl.set_xalign(1.0);
    source_lbl.set_justify(gtk4::Justification::Right);
    source_lbl.set_max_width_chars(22);
    locale_reg.bind_label(&source_lbl, source_key, source_fallback);
    let (source_row, _) = make_row_shell(
        VectorIcon::MonitorSmartphone,
        "#8b95a3",
        "video-display-symbolic",
        "editor.rec.source",
        "Source",
        source_lbl.upcast_ref(),
    );
    rec_side_inner.append(&source_row);
    rec_side_inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // Row 2: System audio
    let system_audio_btn = make_switch(init_sys_audio);
    system_audio_btn.set_tooltip_text(Some(&cat_init.t_or(
        "editor.rec.systemAudioTip",
        "Records the sound your computer plays",
    )));
    locale_reg.bind_tooltip(
        &system_audio_btn,
        "editor.rec.systemAudioTip",
        "Records the sound your computer plays",
    );
    let (sys_row, sys_icon_slot) = make_row_shell(
        if init_sys_audio {
            VectorIcon::Volume2
        } else {
            VectorIcon::VolumeX
        },
        if init_sys_audio { crate::theme::BRAND_HEX } else { "#8b95a3" },
        "audio-volume-high-symbolic",
        "editor.rec.systemAudio",
        "System audio",
        system_audio_btn.upcast_ref(),
    );
    {
        let slot = sys_icon_slot.clone();
        system_audio_btn.connect_active_notify(move |sw| {
            let on = sw.is_active();
            set_icon_slot(
                &slot,
                if on {
                    VectorIcon::Volume2
                } else {
                    VectorIcon::VolumeX
                },
                if on { crate::theme::BRAND_HEX } else { "#8b95a3" },
                "audio-volume-high-symbolic",
            );
        });
    }
    rec_side_inner.append(&sys_row);
    rec_side_inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // Row 3: Microphone + inline device selector + live 12-segment Mic VU equalizer when On
    let microphone_btn = make_switch(init_mic);
    let (mic_row, mic_icon_slot) = make_row_shell(
        if init_mic {
            VectorIcon::Mic
        } else {
            VectorIcon::MicOff
        },
        if init_mic { crate::theme::BRAND_HEX } else { "#8b95a3" },
        "audio-input-microphone-symbolic",
        "editor.rec.microphone",
        "Microphone",
        microphone_btn.upcast_ref(),
    );
    rec_side_inner.append(&mic_row);

    let mic_device_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    mic_device_box.set_margin_bottom(10);
    mic_device_box.set_visible(init_mic);
    let has_real_mics = !real_mics.borrow().is_empty();
    if !has_real_mics {
        let no_mic_lbl = gtk4::Label::new(Some(&cat_init.t_or(
            "editor.rec.noMicrophoneFound",
            "No microphone found",
        )));
        no_mic_lbl.add_css_class("caption");
        no_mic_lbl.add_css_class("openscreen-muted");
        no_mic_lbl.set_xalign(0.0);
        locale_reg.bind_label(
            &no_mic_lbl,
            "editor.rec.noMicrophoneFound",
            "No microphone found",
        );
        mic_device_box.append(&no_mic_lbl);
    } else {
        let is_fr_init = cat_init.locale.starts_with("fr");
        let mic_labels: Vec<String> = real_mics
            .borrow()
            .iter()
            .map(|m| m.ui_label(is_fr_init))
            .collect();
        let mic_refs: Vec<&str> = mic_labels.iter().map(String::as_str).collect();
        let mic_dd = gtk4::DropDown::from_strings(&mic_refs);
        mic_dd.set_hexpand(true);
        let init_mic_idx = {
            let mics = real_mics.borrow();
            selected_mic
                .borrow()
                .as_deref()
                .and_then(|cur| mics.iter().position(|m| m.node_name == cur))
                .unwrap_or(0)
        };
        mic_dd.set_selected(init_mic_idx as u32);
        let updating_mic_model = Rc::new(Cell::new(false));

        // Live 12-segment equalizer row directly below the Microphone dropdown
        let eq_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        eq_row.set_tooltip_text(Some(&cat_init.t_or(
            "launch.deviceSettings.micHint",
            "Speak to check your microphone",
        )));
        locale_reg.bind_tooltip(
            &eq_row,
            "launch.deviceSettings.micHint",
            "Speak to check your microphone",
        );
        eq_row.append(&lucide_image(
            VectorIcon::AudioLines,
            14,
            crate::theme::BRAND_HEX,
            "audio-input-microphone-symbolic",
        ));
        eq_row.append(&rec_mic_eq_inline);

        // OS-level muted notice + quick Unmute button when the chosen mic is muted in PipeWire/PulseAudio
        let mic_muted_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let mic_muted_lbl = gtk4::Label::new(Some(if is_fr_init {
            "Micro coupé dans le système"
        } else {
            "Microphone muted in system"
        }));
        mic_muted_lbl.add_css_class("openscreen-badge-warn");
        mic_muted_lbl.set_hexpand(true);
        mic_muted_lbl.set_xalign(0.0);
        let mic_unmute_btn = gtk4::Button::with_label(if is_fr_init {
            "Réactiver"
        } else {
            "Unmute"
        });
        mic_unmute_btn.add_css_class("openscreen-rec-picker-btn");
        mic_muted_row.append(&mic_muted_lbl);
        mic_muted_row.append(&mic_unmute_btn);
        mic_muted_row.set_visible(
            real_mics
                .borrow()
                .get(init_mic_idx)
                .is_some_and(|m| m.muted),
        );
        {
            let lw = mic_muted_lbl.downgrade();
            let bw = mic_unmute_btn.downgrade();
            let ddw = mic_dd.downgrade();
            let mics_ref = Rc::clone(&real_mics);
            let guard = Rc::clone(&updating_mic_model);
            locale_reg.bind_custom(move |c| {
                let is_fr = c.locale.starts_with("fr");
                if let Some(l) = lw.upgrade() {
                    l.set_text(if is_fr {
                        "Micro coupé dans le système"
                    } else {
                        "Microphone muted in system"
                    });
                }
                if let Some(b) = bw.upgrade() {
                    b.set_label(if is_fr { "Réactiver" } else { "Unmute" });
                }
                if let Some(dd) = ddw.upgrade() {
                    let prev = dd.selected();
                    let labels: Vec<String> = mics_ref
                        .borrow()
                        .iter()
                        .map(|m| m.ui_label(is_fr))
                        .collect();
                    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                    guard.set(true);
                    dd.set_model(Some(&gtk4::StringList::new(&refs)));
                    dd.set_selected(prev);
                    guard.set(false);
                }
            });
        }
        {
            let sel_ref = Rc::clone(&selected_mic);
            let mics_ref = Rc::clone(&real_mics);
            let cat_ref = Rc::clone(&catalog);
            let dd_ref = mic_dd.clone();
            let muted_row_ref = mic_muted_row.clone();
            let guard = Rc::clone(&updating_mic_model);
            let mic_btn_ref = microphone_btn.clone();
            let start_vu = Rc::clone(&start_mic_meter);
            mic_unmute_btn.connect_clicked(move |_| {
                let target = sel_ref.borrow().clone();
                if let Some(node) = target {
                    if unmute_linux_microphone(&node) {
                        {
                            let mut mics = mics_ref.borrow_mut();
                            for m in mics.iter_mut() {
                                if m.node_name == node {
                                    m.muted = false;
                                }
                            }
                        }
                        muted_row_ref.set_visible(false);
                        let is_fr = cat_ref.borrow().locale.starts_with("fr");
                        let prev = dd_ref.selected();
                        let labels: Vec<String> = mics_ref
                            .borrow()
                            .iter()
                            .map(|m| m.ui_label(is_fr))
                            .collect();
                        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                        guard.set(true);
                        dd_ref.set_model(Some(&gtk4::StringList::new(&refs)));
                        dd_ref.set_selected(prev);
                        guard.set(false);
                        if mic_btn_ref.is_active() {
                            start_vu();
                        }
                    }
                }
            });
        }
        {
            let sel_ref = Rc::clone(&selected_mic);
            let mics_ref = Rc::clone(&real_mics);
            let mic_btn_ref = microphone_btn.clone();
            let muted_row_ref = mic_muted_row.clone();
            let guard = Rc::clone(&updating_mic_model);
            let start_vu = Rc::clone(&start_mic_meter);
            mic_dd.connect_selected_notify(move |dd| {
                if guard.get() {
                    return;
                }
                let picked: Option<AudioInputDevice> =
                    mics_ref.borrow().get(dd.selected() as usize).cloned();
                if let Some(m) = picked {
                    *sel_ref.borrow_mut() = Some(m.node_name);
                    muted_row_ref.set_visible(m.muted);
                    if mic_btn_ref.is_active() {
                        start_vu();
                    }
                }
            });
        }
        mic_device_box.append(&mic_dd);
        mic_device_box.append(&eq_row);
        mic_device_box.append(&mic_muted_row);
    }
    rec_side_inner.append(&mic_device_box);
    {
        let slot = mic_icon_slot.clone();
        let dev_box = mic_device_box.clone();
        let pill = rec_mic_pill.clone();
        let start_vu = Rc::clone(&start_mic_meter);
        let stop_vu = Rc::clone(&stop_mic_meter);
        microphone_btn.connect_active_notify(move |sw| {
            let on = sw.is_active();
            set_icon_slot(
                &slot,
                if on {
                    VectorIcon::Mic
                } else {
                    VectorIcon::MicOff
                },
                if on { crate::theme::BRAND_HEX } else { "#8b95a3" },
                "audio-input-microphone-symbolic",
            );
            dev_box.set_visible(on);
            pill.set_visible(on);
            if on {
                start_vu();
            } else {
                stop_vu();
            }
        });
    }
    rec_side_inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // Row 4: Camera + inline device selector when On + live preview in left card
    let camera_btn = make_switch(init_cam);
    if real_cams.is_empty() {
        camera_btn.set_sensitive(false);
        camera_btn.set_tooltip_text(Some(
            &cat_init.t_or("editor.rec.noCameraFound", "No camera found"),
        ));
        locale_reg.bind_tooltip(&camera_btn, "editor.rec.noCameraFound", "No camera found");
    }
    let (cam_row, cam_icon_slot) = make_row_shell(
        if init_cam {
            VectorIcon::Camera
        } else {
            VectorIcon::CameraOff
        },
        if init_cam { crate::theme::BRAND_HEX } else { "#8b95a3" },
        "camera-web-symbolic",
        "editor.rec.camera",
        "Camera",
        camera_btn.upcast_ref(),
    );
    rec_side_inner.append(&cam_row);

    let cam_device_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    cam_device_box.set_margin_bottom(8);
    cam_device_box.set_visible(init_cam && !real_cams.is_empty());
    if !real_cams.is_empty() {
        let cam_labels: Vec<String> = real_cams
            .iter()
            .map(|c| format!("{} ({})", c.name, c.path.display()))
            .collect();
        let cam_refs: Vec<&str> = cam_labels.iter().map(String::as_str).collect();
        let cam_dd = gtk4::DropDown::from_strings(&cam_refs);
        cam_dd.set_hexpand(true);
        if let Some(cur) = selected_camera.borrow().as_ref() {
            if let Some(pos) = real_cams.iter().position(|c| &c.path == cur) {
                cam_dd.set_selected(pos as u32);
            }
        }
        {
            let sel_ref = Rc::clone(&selected_camera);
            let cams_owned = real_cams.clone();
            let cam_btn_ref = camera_btn.clone();
            let start_cam = Rc::clone(&start_cam_preview);
            cam_dd.connect_selected_notify(move |dd| {
                if let Some(c) = cams_owned.get(dd.selected() as usize) {
                    *sel_ref.borrow_mut() = Some(c.path.clone());
                    if cam_btn_ref.is_active() {
                        start_cam();
                    }
                }
            });
        }
        cam_device_box.append(&cam_dd);
    }
    rec_side_inner.append(&cam_device_box);
    {
        let slot = cam_icon_slot.clone();
        let dev_box = cam_device_box.clone();
        let has_cams = !real_cams.is_empty();
        let pv_stack = rec_preview_stack.clone();
        let start_cam = Rc::clone(&start_cam_preview);
        let stop_cam = Rc::clone(&stop_cam_preview);
        camera_btn.connect_active_notify(move |sw| {
            let on = sw.is_active();
            set_icon_slot(
                &slot,
                if on {
                    VectorIcon::Camera
                } else {
                    VectorIcon::CameraOff
                },
                if on { crate::theme::BRAND_HEX } else { "#8b95a3" },
                "camera-web-symbolic",
            );
            dev_box.set_visible(on && has_cams);
            pv_stack.set_visible_child_name(if on { "camera" } else { "placeholder" });
            if on {
                start_cam();
            } else {
                stop_cam();
            }
        });
    }
    rec_side_inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // Row 5: Editable cursor
    let editable_cursor_btn = make_switch(init_cursor);
    editable_cursor_btn.set_tooltip_text(Some(&cat_init.t_or(
        "editor.rec.editableCursorTip",
        "On: editable cursor, with restyling and auto-zoom. Off: system cursor, recorded in the video.",
    )));
    locale_reg.bind_tooltip(
        &editable_cursor_btn,
        "editor.rec.editableCursorTip",
        "On: editable cursor, with restyling and auto-zoom. Off: system cursor, recorded in the video.",
    );
    let (cur_row, cur_icon_slot) = make_row_shell(
        VectorIcon::MousePointer2,
        if init_cursor { crate::theme::BRAND_HEX } else { "#8b95a3" },
        "input-mouse-symbolic",
        "editor.rec.editableCursor",
        "Editable cursor",
        editable_cursor_btn.upcast_ref(),
    );
    {
        let slot = cur_icon_slot.clone();
        editable_cursor_btn.connect_active_notify(move |sw| {
            set_icon_slot(
                &slot,
                VectorIcon::MousePointer2,
                if sw.is_active() {
                    crate::theme::BRAND_HEX
                } else {
                    "#8b95a3"
                },
                "input-mouse-symbolic",
            );
        });
    }
    rec_side_inner.append(&cur_row);
    rec_side_inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // Row 6: Auto-zoom after recording
    let auto_zoom_btn = make_switch(init_auto_zoom);
    let (az_row, az_icon_slot) = make_row_shell(
        VectorIcon::ZoomIn,
        if init_auto_zoom { crate::theme::BRAND_HEX } else { "#8b95a3" },
        "zoom-in-symbolic",
        "editor.rec.autoZoom",
        "Auto-zoom after recording",
        auto_zoom_btn.upcast_ref(),
    );
    {
        let slot = az_icon_slot.clone();
        auto_zoom_btn.connect_active_notify(move |sw| {
            set_icon_slot(
                &slot,
                VectorIcon::ZoomIn,
                if sw.is_active() {
                    crate::theme::BRAND_HEX
                } else {
                    "#8b95a3"
                },
                "zoom-in-symbolic",
            );
        });
    }
    rec_side_inner.append(&az_row);
    rec_side_inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // Row 7: Countdown (3 s) — native Switch persisted & forwarded to HUD
    let countdown_btn = make_switch(init_countdown);
    let cd_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    cd_row.set_height_request(46);
    let cd_icon_slot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    cd_icon_slot.set_valign(gtk4::Align::Center);
    cd_icon_slot.append(&lucide_image(
        VectorIcon::Clock,
        16,
        if init_countdown { crate::theme::BRAND_HEX } else { "#8b95a3" },
        "alarm-symbolic",
    ));
    let cd_lbl = gtk4::Label::new(Some(&format!(
        "{} · 3 s",
        cat_init.t_or("editor.rec.countdown", "Countdown")
    )));
    cd_lbl.add_css_class("heading");
    cd_lbl.set_wrap(true);
    cd_lbl.set_max_width_chars(24);
    cd_lbl.set_hexpand(true);
    cd_lbl.set_xalign(0.0);
    {
        let lw = cd_lbl.downgrade();
        locale_reg.bind_custom(move |c| {
            if let Some(l) = lw.upgrade() {
                l.set_text(&format!("{} · 3 s", c.t_or("editor.rec.countdown", "Countdown")));
            }
        });
    }
    cd_row.append(&cd_icon_slot);
    cd_row.append(&cd_lbl);
    cd_row.append(&countdown_btn);
    {
        let slot = cd_icon_slot.clone();
        let settings_ref = Rc::clone(&settings);
        let cfg_dir = config_dir.clone();
        countdown_btn.connect_active_notify(move |sw| {
            let on = sw.is_active();
            set_icon_slot(
                &slot,
                VectorIcon::Clock,
                if on { crate::theme::BRAND_HEX } else { "#8b95a3" },
                "alarm-symbolic",
            );
            let sec = if on { 3 } else { 0 };
            {
                let mut s = settings_ref.borrow_mut();
                s.rec_countdown_sec = sec;
                s.recording_prefs.countdown_sec = sec;
            }
            let _ = save_persisted_settings(&cfg_dir, &settings_ref.borrow());
        });
    }
    rec_side_inner.append(&cd_row);
    rec_side_inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // Row 7b: Show keystrokes (`rec.keystrokes_toggle`, PR #1633 — opt-in, default OFF)
    let keystrokes_btn = make_switch(init_keystrokes);
    keystrokes_btn.set_widget_name("rec.keystrokes_toggle");
    let ks_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    ks_row.set_height_request(46);
    let ks_icon_slot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    ks_icon_slot.set_valign(gtk4::Align::Center);
    ks_icon_slot.append(&lucide_image(
        VectorIcon::Keyboard,
        16,
        if init_keystrokes {
            crate::theme::BRAND_HEX
        } else {
            "#8b95a3"
        },
        "input-keyboard-symbolic",
    ));
    let ks_lbl = gtk4::Label::new(Some(&cat_init.t_or(
        "editor.inspector.keystrokes.show",
        if cat_init.locale.starts_with("fr") {
            "Afficher les touches"
        } else {
            "Show keystrokes"
        },
    )));
    ks_lbl.add_css_class("heading");
    ks_lbl.set_wrap(true);
    ks_lbl.set_max_width_chars(24);
    ks_lbl.set_hexpand(true);
    ks_lbl.set_xalign(0.0);
    {
        let lw = ks_lbl.downgrade();
        locale_reg.bind_custom(move |c| {
            if let Some(l) = lw.upgrade() {
                l.set_text(&c.t_or(
                    "editor.inspector.keystrokes.show",
                    if c.locale.starts_with("fr") {
                        "Afficher les touches"
                    } else {
                        "Show keystrokes"
                    },
                ));
            }
        });
    }
    ks_row.append(&ks_icon_slot);
    ks_row.append(&ks_lbl);
    ks_row.append(&keystrokes_btn);
    {
        let slot = ks_icon_slot.clone();
        let settings_ref = Rc::clone(&settings);
        let cfg_dir = config_dir.clone();
        keystrokes_btn.connect_active_notify(move |sw| {
            let on = sw.is_active();
            set_icon_slot(
                &slot,
                VectorIcon::Keyboard,
                if on {
                    crate::theme::BRAND_HEX
                } else {
                    "#8b95a3"
                },
                "input-keyboard-symbolic",
            );
            settings_ref
                .borrow_mut()
                .recording_prefs
                .keystroke_overlay_enabled = on;
            let _ = save_persisted_settings(&cfg_dir, &settings_ref.borrow());
        });
    }
    rec_side_inner.append(&ks_row);
    rec_side_inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // Row 8: Recordings folder (clickable picker button + Reset when custom)
    let effective_dir_init = resolve_effective_recordings_dir(
        &config_dir,
        custom_recordings_dir
            .borrow()
            .as_deref()
            .and_then(|p| p.to_str()),
    );
    let folder_controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    folder_controls.set_valign(gtk4::Align::Center);

    let folder_btn = gtk4::Button::new();
    folder_btn.add_css_class("openscreen-rec-picker-btn");
    folder_btn.set_valign(gtk4::Align::Center);
    folder_btn.set_tooltip_text(Some(&effective_dir_init.display().to_string()));
    let folder_btn_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
    let folder_name_lbl = gtk4::Label::new(Some(&folder_basename(&effective_dir_init)));
    folder_name_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    folder_name_lbl.set_max_width_chars(14);
    folder_btn_inner.append(&folder_name_lbl);
    folder_btn_inner.append(&lucide_image(
        VectorIcon::ChevronDown,
        13,
        "#8b95a3",
        "pan-down-symbolic",
    ));
    folder_btn.set_child(Some(&folder_btn_inner));

    let folder_reset_btn = gtk4::Button::new();
    folder_reset_btn.add_css_class("openscreen-rec-picker-btn");
    folder_reset_btn.set_valign(gtk4::Align::Center);
    folder_reset_btn.set_visible(custom_recordings_dir.borrow().is_some());
    folder_reset_btn.set_child(Some(&lucide_image(
        VectorIcon::RotateCcw,
        13,
        "#8b95a3",
        "edit-undo-symbolic",
    )));
    folder_reset_btn.set_tooltip_text(Some(&cat_init.t_or(
        "editor.rec.resetRecordingsFolder",
        "Reset to default",
    )));
    locale_reg.bind_tooltip(
        &folder_reset_btn,
        "editor.rec.resetRecordingsFolder",
        "Reset to default",
    );

    {
        let win_ref = window.clone();
        let cat_ref = Rc::clone(&catalog);
        let dir_slot = Rc::clone(&custom_recordings_dir);
        let settings_ref = Rc::clone(&settings);
        let cfg_dir = config_dir.clone();
        let lbl_ref = folder_name_lbl.clone();
        let btn_ref = folder_btn.clone();
        let reset_ref = folder_reset_btn.clone();
        folder_btn.connect_clicked(move |_| {
            let title = cat_ref
                .borrow()
                .t_or("editor.rec.recordingsFolder", "Recordings folder");
            let chooser = gtk4::FileDialog::builder().title(&title).build();
            let dir_cb = Rc::clone(&dir_slot);
            let set_cb = Rc::clone(&settings_ref);
            let cfg_cb = cfg_dir.clone();
            let lbl_cb = lbl_ref.clone();
            let btn_cb = btn_ref.clone();
            let rst_cb = reset_ref.clone();
            chooser.select_folder(
                Some(&win_ref),
                gtk4::gio::Cancellable::NONE,
                move |res| {
                    if let Ok(file) = res {
                        if let Some(path) = file.path() {
                            let path_str = path.to_string_lossy().to_string();
                            *dir_cb.borrow_mut() = Some(path.clone());
                            lbl_cb.set_text(&folder_basename(&path));
                            btn_cb.set_tooltip_text(Some(&path_str));
                            rst_cb.set_visible(true);
                            {
                                let mut s = set_cb.borrow_mut();
                                s.recordings_dir = Some(path_str.clone());
                                s.recording_prefs.recordings_dir = Some(path_str);
                            }
                            let _ = save_persisted_settings(&cfg_cb, &set_cb.borrow());
                        }
                    }
                },
            );
        });
    }
    {
        let dir_slot = Rc::clone(&custom_recordings_dir);
        let settings_ref = Rc::clone(&settings);
        let cfg_dir = config_dir.clone();
        let lbl_ref = folder_name_lbl.clone();
        let btn_ref = folder_btn.clone();
        let reset_ref = folder_reset_btn.clone();
        folder_reset_btn.connect_clicked(move |_| {
            *dir_slot.borrow_mut() = None;
            let def_dir = default_recordings_dir(&cfg_dir);
            lbl_ref.set_text(&folder_basename(&def_dir));
            btn_ref.set_tooltip_text(Some(&def_dir.display().to_string()));
            reset_ref.set_visible(false);
            {
                let mut s = settings_ref.borrow_mut();
                s.recordings_dir = None;
                s.recording_prefs.recordings_dir = None;
            }
            let _ = save_persisted_settings(&cfg_dir, &settings_ref.borrow());
        });
    }

    folder_controls.append(&folder_btn);
    folder_controls.append(&folder_reset_btn);
    let (folder_row, _) = make_row_shell(
        VectorIcon::FolderOpen,
        "#8b95a3",
        "folder-open-symbolic",
        "editor.rec.recordingsFolder",
        "Recordings folder",
        folder_controls.upcast_ref(),
    );
    rec_side_inner.append(&folder_row);
    rec_side_inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    // Row 9: T-001 Add to current project
    let add_to_project_btn = make_switch(true);
    let add_to_proj_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    add_to_proj_row.set_height_request(46);
    let add_icon_slot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    add_icon_slot.set_valign(gtk4::Align::Center);
    add_icon_slot.append(&lucide_image(
        VectorIcon::Plus,
        16,
        crate::theme::BRAND_HEX,
        "list-add-symbolic",
    ));
    let add_to_proj_lbl = gtk4::Label::new(Some(if cat_init.locale.starts_with("fr") {
        "Ajouter au projet actuel"
    } else {
        "Add to current project"
    }));
    add_to_proj_lbl.set_wrap(true);
    add_to_proj_lbl.add_css_class("heading");
    add_to_proj_lbl.set_hexpand(true);
    add_to_proj_lbl.set_xalign(0.0);
    {
        let lw = add_to_proj_lbl.downgrade();
        locale_reg.bind_custom(move |c| {
            if let Some(l) = lw.upgrade() {
                l.set_text(if c.locale.starts_with("fr") {
                    "Ajouter au projet actuel"
                } else {
                    "Add to current project"
                });
            }
        });
    }
    {
        let slot = add_icon_slot.clone();
        add_to_project_btn.connect_active_notify(move |sw| {
            set_icon_slot(
                &slot,
                VectorIcon::Plus,
                if sw.is_active() {
                    crate::theme::BRAND_HEX
                } else {
                    "#8b95a3"
                },
                "list-add-symbolic",
            );
        });
    }
    add_to_proj_row.append(&add_icon_slot);
    add_to_proj_row.append(&add_to_proj_lbl);
    add_to_proj_row.append(&add_to_project_btn);
    rec_side_inner.append(&add_to_proj_row);

    let options_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .min_content_height(0)
        .vexpand(true)
        .child(&rec_side_inner)
        .build();
    rec_side.append(&options_scroll);

    rec_hbox.append(&rec_clamp);
    rec_hbox.append(&rec_side);
    rec_root.append(&rec_hbox);

    // ── Footer CTA (Cancel + Mint Start Recording + truthful localized hint) ──
    let rec_footer_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    rec_footer_wrap.set_halign(gtk4::Align::Center);
    rec_footer_wrap.set_margin_top(2);

    let rec_footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    rec_footer.set_halign(gtk4::Align::Center);

    let cancel_btn = gtk4::Button::with_label(&cat_init.t_or("editor.rec.cancel", "Cancel"));
    cancel_btn.add_css_class("openscreen-rec-cancel-btn");
    cancel_btn.set_height_request(44);
    cancel_btn.set_valign(gtk4::Align::Center);
    locale_reg.bind_button(&cancel_btn, "editor.rec.cancel", "Cancel");

    let start_btn = gtk4::Button::new();
    start_btn.add_css_class("openscreen-rec-start-btn");
    start_btn.set_height_request(48);
    start_btn.set_valign(gtk4::Align::Center);
    let start_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 9);
    start_inner.set_halign(gtk4::Align::Center);
    start_inner.set_valign(gtk4::Align::Center);
    let start_dot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    start_dot.add_css_class("openscreen-rec-start-dot");
    start_dot.set_width_request(9);
    start_dot.set_height_request(9);
    start_dot.set_valign(gtk4::Align::Center);
    let start_lbl = gtk4::Label::new(Some(
        &cat_init.t_or("editor.rec.startRecording", "Start recording"),
    ));
    locale_reg.bind_label(&start_lbl, "editor.rec.startRecording", "Start recording");
    start_inner.append(&start_dot);
    start_inner.append(&start_lbl);
    start_btn.set_child(Some(&start_inner));

    let footer_hint_label =
        gtk4::Label::new(Some(&cat_init.t_or(footer_hint_key, footer_hint_fallback)));
    footer_hint_label.add_css_class("caption");
    footer_hint_label.add_css_class("openscreen-muted");
    footer_hint_label.set_justify(gtk4::Justification::Center);
    footer_hint_label.set_halign(gtk4::Align::Center);
    locale_reg.bind_label(&footer_hint_label, footer_hint_key, footer_hint_fallback);

    let on_tab_active: Rc<dyn Fn(bool)> = {
        let live_ref = Rc::clone(&live);
        let cam_btn = camera_btn.clone();
        let mic_btn = microphone_btn.clone();
        let start_cam = Rc::clone(&start_cam_preview);
        let stop_cam = Rc::clone(&stop_cam_preview);
        let start_vu = Rc::clone(&start_mic_meter);
        let stop_vu = Rc::clone(&stop_mic_meter);
        Rc::new(move |active: bool| {
            live_ref.borrow_mut().active_tab = active;
            if active {
                if cam_btn.is_active() {
                    start_cam();
                }
                if mic_btn.is_active() {
                    start_vu();
                }
            } else {
                stop_cam();
                stop_vu();
            }
        })
    };

    {
        let tab_cb = Rc::clone(&on_tab_active);
        let cancel_cb = Rc::clone(&on_cancel);
        cancel_btn.connect_clicked(move |_| {
            tab_cb(false);
            cancel_cb();
        });
    }

    {
        let launch_cb = Rc::clone(&on_launch_hud);
        let tab_cb = Rc::clone(&on_tab_active);
        let win_ref = window.clone();
        let settings_ref = Rc::clone(&settings);
        let cfg_dir = config_dir.clone();
        let sys_ref = system_audio_btn.clone();
        let mic_ref = microphone_btn.clone();
        let cam_ref = camera_btn.clone();
        let cur_ref = editable_cursor_btn.clone();
        let az_ref = auto_zoom_btn.clone();
        let cd_ref = countdown_btn.clone();
        let ks_ref = keystrokes_btn.clone();
        let sw_ref = add_to_project_btn.clone();
        let sel_mic_ref = Rc::clone(&selected_mic);
        let sel_cam_ref = Rc::clone(&selected_camera);
        let custom_dir_ref = Rc::clone(&custom_recordings_dir);
        start_btn.connect_clicked(move |_| {
            // Release preview V4L2/PipeWire streams before hiding & opening the HUD / ScreenCast portal.
            tab_cb(false);
            let cd_sec: u8 = if cd_ref.is_active() { 3 } else { 0 };
            let mic_choice = sel_mic_ref.borrow().clone();
            let cam_choice = sel_cam_ref.borrow().clone();
            let rec_dir_choice = custom_dir_ref.borrow().clone();
            let keystrokes_on = ks_ref.is_active();
            {
                let mut s = settings_ref.borrow_mut();
                s.rec_countdown_sec = cd_sec;
                s.recording_prefs.countdown_sec = cd_sec;
                s.recording_prefs.system_audio = sys_ref.is_active();
                s.recording_prefs.mic_enabled = mic_ref.is_active();
                s.recording_prefs.camera_enabled = cam_ref.is_active();
                s.recording_prefs.editable_cursor = cur_ref.is_active();
                s.recording_prefs.auto_zoom = az_ref.is_active();
                s.recording_prefs.keystroke_overlay_enabled = keystrokes_on;
                s.recording_prefs.mic_device_id = mic_choice.clone();
                s.recording_prefs.cam_device_id =
                    cam_choice.as_ref().map(|p| p.to_string_lossy().to_string());
                let dir_str = rec_dir_choice
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string());
                s.recordings_dir = dir_str.clone();
                s.recording_prefs.recordings_dir = dir_str;
            }
            let _ = save_persisted_settings(&cfg_dir, &settings_ref.borrow());
            win_ref.set_visible(false);
            launch_cb(RecordOptions {
                append: sw_ref.is_active(),
                system_audio: sys_ref.is_active(),
                microphone: mic_ref.is_active(),
                camera: cam_ref.is_active(),
                editable_cursor: cur_ref.is_active(),
                auto_zoom: az_ref.is_active(),
                countdown_sec: cd_sec,
                keystroke_overlay_enabled: keystrokes_on,
                selected_mic: mic_choice,
                selected_camera: cam_choice,
                recordings_dir: rec_dir_choice,
                auto_start: true,
            });
        });
    }

    rec_footer.append(&cancel_btn);
    rec_footer.append(&start_btn);
    rec_footer_wrap.append(&rec_footer);
    rec_footer_wrap.append(&footer_hint_label);
    rec_root.append(&rec_footer_wrap);
    apply_interactive_cursors(&rec_root);

    RecordTabWidget {
        root: rec_root,
        start_btn,
        cancel_btn,
        system_audio_btn,
        microphone_btn,
        camera_btn,
        editable_cursor_btn,
        auto_zoom_btn,
        countdown_btn,
        keystrokes_btn,
        add_to_project_btn,
        footer_hint_label,
        preview_subtitle_label,
        on_tab_active,
    }
}

pub(crate) fn record_source_copy(is_x11: bool) -> (&'static str, &'static str) {
    if is_x11 {
        ("editor.rec.entireScreen", "Entire Screen")
    } else {
        (
            "editor.rec.systemPicker",
            "Your system will ask what to share",
        )
    }
}

pub(crate) fn record_footer_hint_copy(is_x11: bool) -> (&'static str, &'static str) {
    if is_x11 {
        (
            "editor.newProjectDialog.templates.screenRecordingDesc",
            "Start system capture",
        )
    } else {
        (
            "editor.rec.systemPicker",
            "Your system will ask what to share",
        )
    }
}

fn set_icon_slot(slot: &gtk4::Box, icon: VectorIcon, color: &str, fallback: &str) {
    while let Some(ch) = slot.first_child() {
        slot.remove(&ch);
    }
    slot.append(&lucide_image(icon, 16, color, fallback));
}

fn folder_basename(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| path.display().to_string())
}

/// Draw a live 12-segment microphone equalizer (emerald -> amber -> red peak).
pub(crate) fn draw_mic_equalizer(cr: &gtk4::cairo::Context, w: f64, h: f64, level: f32) {
    let bars = 12usize;
    let gap = 3.0;
    let total_gap = gap * (bars as f64 - 1.0);
    let bar_w = ((w - total_gap) / bars as f64).max(2.0);
    let clamped = if level.is_finite() {
        level.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let lit = (clamped * bars as f32).round() as usize;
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

fn draw_rec_camera_preview(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    live: &RecTabLivePreview,
    catalog: &LocaleCatalog,
    has_camera: bool,
) {
    let grad = gtk4::cairo::LinearGradient::new(0.0, 0.0, w, h);
    grad.add_color_stop_rgb(0.0, 0.10, 0.11, 0.13);
    grad.add_color_stop_rgb(1.0, 0.055, 0.06, 0.08);
    let _ = cr.set_source(&grad);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();

    if let Some(stream) = &live.cam_stream {
        if let Some(frame) = stream.latest_frame() {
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
                let scale = (w / (fw.max(1) as f64)).max(h / (fh.max(1) as f64));
                let draw_w = (fw as f64) * scale;
                let draw_h = (fh as f64) * scale;
                let ox = (w - draw_w) * 0.5;
                let oy = (h - draw_h) * 0.5;
                let _ = cr.save();
                cr.translate(ox, oy);
                cr.scale(scale, scale);
                let _ = cr.set_source_surface(&surf, 0.0, 0.0);
                let _ = cr.paint();
                let _ = cr.restore();
                return;
            }
        }
    }

    // Centered mint halo + localized status while camera initializes (or if unavailable)
    let cx = w * 0.5;
    let cy = h * 0.46;
    crate::theme::set_brand_source(cr, 0.14);
    cr.arc(cx, cy, 46.0, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();
    crate::theme::set_brand_source(cr, 0.55);
    cr.set_line_width(1.5);
    cr.arc(cx, cy, 36.0, 0.0, std::f64::consts::TAU);
    let _ = cr.stroke();

    let msg = if has_camera {
        catalog.t_or("editor.rec.startingCamera", "Starting camera…")
    } else {
        catalog.t_or("editor.rec.noCameraFound", "No camera found")
    };
    cr.set_source_rgba(0.92, 0.94, 0.97, 0.85);
    cr.select_font_face(
        "Sans",
        gtk4::cairo::FontSlant::Normal,
        gtk4::cairo::FontWeight::Normal,
    );
    cr.set_font_size(13.0);
    if let Ok(ext) = cr.text_extents(&msg) {
        cr.move_to(cx - ext.width() * 0.5, cy + 62.0);
        let _ = cr.show_text(&msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_copy_uses_valid_i18n_keys_and_never_misleading_widget_hint() {
        let (w_src_key, _) = record_source_copy(false);
        let (w_hint_key, _) = record_footer_hint_copy(false);
        let (x_src_key, _) = record_source_copy(true);
        let (x_hint_key, _) = record_footer_hint_copy(true);

        assert_eq!(w_src_key, "editor.rec.systemPicker");
        assert_eq!(w_hint_key, "editor.rec.systemPicker");
        assert_ne!(w_hint_key, "editor.rec.startRecordingHint");
        assert_eq!(x_src_key, "editor.rec.entireScreen");
        assert_eq!(
            x_hint_key,
            "editor.newProjectDialog.templates.screenRecordingDesc"
        );
        assert_ne!(x_hint_key, "editor.rec.startRecordingHint");

        let dir = LocaleCatalog::discover_locales_dir();
        if dir.is_some() {
            for loc in ["en", "fr"] {
                let cat = LocaleCatalog::load(loc, dir.as_deref());
                for key in [
                    w_src_key,
                    w_hint_key,
                    x_src_key,
                    x_hint_key,
                    "editor.rec.turnOnCameraHint",
                    "editor.rec.startingCamera",
                    "editor.rec.countdown",
                    "editor.rec.resetRecordingsFolder",
                    "editor.rec.systemAudioTip",
                    "editor.rec.editableCursorTip",
                    "editor.rec.noMicrophoneFound",
                    "editor.rec.noCameraFound",
                ] {
                    let resolved = cat.t_or(key, "__MISSING__");
                    assert_ne!(resolved, "__MISSING__", "missing i18n key {key} in {loc}");
                    assert!(!resolved.trim().is_empty(), "empty i18n key {key} in {loc}");
                }
            }
        }
    }

    #[test]
    fn folder_basename_handles_standard_and_root_paths() {
        assert_eq!(
            folder_basename(Path::new("/home/alice/Videos/OpenScreen")),
            "OpenScreen"
        );
        assert_eq!(folder_basename(Path::new("/")), "/");
    }
}
