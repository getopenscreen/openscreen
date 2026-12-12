//! Wayland-safe floating recording HUD widget:
//! - Uses `hide()` (`set_visible(false)`) instead of `minimize()`
//! - Shrinks webcam preview to `1x1` when collapsed/hidden on Wayland
//! - Drives `pipewire-capture` / ScreenCast portal controls & opens Studio window.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;

use crate::desktop::{detect_session_kind, HudWaylandPolicy, HudWindowCommand};
use crate::i18n::LocaleCatalog;

pub struct HudWindowWidget {
    pub window: gtk4::Window,
    pub policy: Rc<RefCell<HudWaylandPolicy>>,
    pub record_btn: gtk4::Button,
    pub studio_btn: gtk4::Button,
    pub hide_btn: gtk4::Button,
    pub camera_toggle_btn: gtk4::ToggleButton,
    pub camera_preview: gtk4::DrawingArea,
}

impl HudWindowWidget {
    pub fn new(
        app: &impl IsA<gtk4::Application>,
        catalog: &LocaleCatalog,
        on_open_studio: Rc<dyn Fn()>,
        on_toggle_record: Rc<dyn Fn(bool)>,
    ) -> Self {
        let window = gtk4::Window::builder()
            .application(app)
            .title("OpenScreen HUD")
            .decorated(false)
            .resizable(false)
            .default_width(480)
            .default_height(64)
            .build();

        let policy = Rc::new(RefCell::new(HudWaylandPolicy::new(detect_session_kind())));

        let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        bar.add_css_class("openscreen-hud-bar");

        let record_btn = gtk4::Button::with_label(&catalog.t("launch.record"));
        record_btn.add_css_class("openscreen-record-btn");

        let studio_btn = gtk4::Button::with_label(&catalog.t("launch.openStudio"));
        let camera_toggle_btn = gtk4::ToggleButton::new();
        camera_toggle_btn.set_icon_name("camera-web-symbolic");
        let hide_btn = gtk4::Button::with_label(&catalog.t("launch.hideBar"));

        let camera_preview = gtk4::DrawingArea::new();
        camera_preview.set_content_width(0);
        camera_preview.set_content_height(0);
        camera_preview.set_visible(false);

        {
            let pol_ref = Rc::clone(&policy);
            let rec_cb = Rc::clone(&on_toggle_record);
            record_btn.connect_clicked(move |btn| {
                let next = {
                    let mut p = pol_ref.borrow_mut();
                    p.recording = !p.recording;
                    p.recording
                };
                btn.set_label(if next { "Stop" } else { "Record" });
                rec_cb(next);
            });
        }

        {
            let st_cb = Rc::clone(&on_open_studio);
            let win_ref = window.clone();
            studio_btn.connect_clicked(move |_| {
                win_ref.set_visible(false);
                st_cb();
            });
        }

        {
            let pol_ref = Rc::clone(&policy);
            let cam_ref = camera_preview.clone();
            camera_toggle_btn.connect_toggled(move |btn| {
                let (w, h) = {
                    let mut p = pol_ref.borrow_mut();
                    p.camera_active = btn.is_active();
                    p.camera_collapsed = false;
                    p.camera_preview_dimensions()
                };
                cam_ref.set_visible(w > 0 && h > 0);
                cam_ref.set_content_width(w);
                cam_ref.set_content_height(h);
            });
        }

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
                    // Wayland-safe: hide instead of minimize()
                    win_ref.set_visible(false);
                }
                if w > 0 && h > 0 {
                    cam_ref.set_content_width(w);
                    cam_ref.set_content_height(h);
                }
            });
        }

        bar.append(&camera_toggle_btn);
        bar.append(&camera_preview);
        bar.append(&record_btn);
        bar.append(&studio_btn);
        bar.append(&hide_btn);
        window.set_child(Some(&bar));

        Self {
            window,
            policy,
            record_btn,
            studio_btn,
            hide_btn,
            camera_toggle_btn,
            camera_preview,
        }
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
