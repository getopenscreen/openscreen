//! Hardware-accelerated DirectComposition + Direct2D renderer for the transparent floating HUD
//! across all 6 v2.5.0 states:
//! 1. Idle Horizontal Bar (`666×54` at `(120, 620)` inside `906×694` transparent reserve)
//! 2. Active Recording Bar (expanded Stop+timer pill, Pause/Resume, Restart, Cancel, Notes, dimmed locked toggles)
//! 3. Saving state (spinner + `"Saving"`)
//! 4. Vertical Bar (`54px` / `86px` wide, horizontal dividers, tooltips to the right)
//! 5. Floating Popovers (`Source Selector`, `Device Settings` w/ 12-seg live WASAPI meter + 16:9 camera preview, `Language Menu`)
//! 6. Floating Dark Hover Tooltips & Hover Washes

use anyhow::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use crate::camera_preview::{
    CameraPreviewButton, FloatingCameraState, CAMERA_PREVIEW_RADIUS, CAMERA_PREVIEW_SIZES,
};
use crate::lucide_data::VectorIcon;
use crate::theme::RgbaColor;
use crate::ui_model::{
    HudHitAction, HudPilotState, HudPopoverAction, HudPopoverItemKind, HudPopoverKind,
    HudSettingsTab, RectF,
};
use crate::win_design::{
    resolve_adaptive_hud_popover_surface, resolve_adaptive_hud_tooltip_surface,
    resolve_hud_bar_surface,
};
use crate::win_gpu::{d2d_rect, FontFamilyKind, TextAlignKind, ZeroCopyGpuPipeline};

pub(crate) const HUD_TOOLTIP_PAD_X: f32 = 12.0;
pub(crate) const HUD_TOOLTIP_PAD_Y: f32 = 6.0;
pub(crate) const HUD_TOOLTIP_FONT_PX: f32 = 11.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HudTooltipLayout {
    pub pill_rect: RectF,
    pub text_rect: RectF,
    pub max_pill_w: f32,
    pub measured_w: f32,
    pub measured_h: f32,
}

pub(crate) fn hud_tooltip_max_pill_width(
    canvas_w: f32,
    bar: RectF,
    vertical_layout: bool,
    is_popover_item: bool,
) -> f32 {
    let avail_canvas = (canvas_w - 16.0).max(64.0);
    let min_w = 160.0_f32.min(avail_canvas);
    if vertical_layout && !is_popover_item {
        let side_space = (canvas_w - (bar.x + bar.width + 16.0)).max(bar.x - 16.0);
        side_space.clamp(min_w, 340.0_f32.min(avail_canvas))
    } else {
        avail_canvas.clamp(min_w, 380.0_f32.min(avail_canvas))
    }
}

pub(crate) fn hud_device_settings_footer() -> String {
    format!("OpenScreen Native · v{}", crate::settings_store::APP_VERSION)
}

fn mic_meter_label(level: f32, locale: &str) -> String {
    if level > 0.0 {
        if locale.starts_with("fr") {
            "Niveau".into()
        } else {
            crate::ui_model::cached_locale_bundle(locale)
                .get("launch.deviceSettings.micLevel", "Input level")
                .to_string()
        }
    } else if locale.starts_with("fr") {
        "Aucun signal".into()
    } else if locale.starts_with("fa") {
        "بدون سیگنال".into()
    } else if locale.starts_with("ar") {
        "لا توجد إشارة".into()
    } else {
        "No signal".into()
    }
}

#[test]
fn mic_meter_reports_silence() {
    assert_eq!(mic_meter_label(0., "en"), "No signal");
    assert_eq!(mic_meter_label(0., "fr"), "Aucun signal");
    assert_eq!(mic_meter_label(0., "fa"), "بدون سیگنال");
    assert_eq!(mic_meter_label(0.5, "en"), "Input level");
    assert_eq!(mic_meter_label(0.5, "fa"), "سطح ورودی");
}

// Show the destination layout, as in HudIcons.tsx and the GTK recording bar.
fn orientation_icon(button: RectF, vertical: bool) -> (RectF, D2D_POINT_2F, D2D_POINT_2F) {
    let cx = button.x + button.width * 0.5;
    let cy = button.y + button.height * 0.5;
    let scale = 16.0 / 24.0;
    let (w, h) = if vertical { (18.0, 10.0) } else { (10.0, 18.0) };
    let width = w * scale;
    let height = h * scale;
    let rect = RectF { x: cx - width * 0.5, y: cy - height * 0.5, width, height };
    let (dx, dy) = if vertical { (0.0, height * 0.5) } else { (width * 0.5, 0.0) };
    (rect, D2D_POINT_2F { x: cx - dx, y: cy - dy }, D2D_POINT_2F { x: cx + dx, y: cy + dy })
}

#[test]
fn hud_orientation_icon_shows_the_next_layout_and_divides_its_short_axis() {
    let button = RectF { x: 34.0, y: 17.0, width: 32.0, height: 34.0 };
    let (tall, left, right) = orientation_icon(button, false);
    assert!(tall.height > tall.width);
    assert_eq!((left.y, right.y), (34.0, 34.0));
    assert!((right.x - left.x - tall.width).abs() < 0.001);
    let (wide, top, bottom) = orientation_icon(button, true);
    assert!(wide.width > wide.height);
    assert_eq!((top.x, bottom.x), (50.0, 50.0));
    assert!((bottom.y - top.y - wide.height).abs() < 0.001);
}

fn format_mm_ss(sec: f64) -> String {
    let total = sec.max(0.0).floor() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m:02}:{s:02}")
}

impl ZeroCopyGpuPipeline {
    /// Paint the complete transparent floating HUD overlay (bar, optional floating popover above
    /// or beside the bar, status toast, and hover tooltip) onto a `Clear(0,0,0,0)` D2D target.
    pub(crate) unsafe fn draw_hud_overlay(
        &self,
        hud: &HudPilotState,
        w: f32,
        h: f32,
        cam_preview_png: Option<&[u8]>,
    ) -> Result<()> {
        let local = |r: RectF| RectF {
            x: r.x - hud.bounds.x,
            y: r.y - hud.bounds.y,
            width: r.width,
            height: r.height,
        };

        let profile = hud.design_profile();
        let radii = profile.radii;
        let bar = local(hud.bar_rect);
        let r_bar = bar.width.min(bar.height) * 0.5;
        let r_btn = 17.0_f32;
        let r_pop = radii.popover;
        let r_capsule = 19.0_f32;
        let opaque = profile.accessibility.prefers_opaque();
        let dark_glass = hud
            .glass_theme
            .is_dark_glass(opaque, hud.adaptive_dark_backdrop);
        let bar_surface = resolve_hud_bar_surface(
            hud.accessibility,
            hud.glass_theme,
            hud.adaptive_dark_backdrop,
        );

        let capsule_brd_b = self.make_brush(if dark_glass {
            RgbaColor::from_hex(0xffffff, 0.24)
        } else {
            RgbaColor::from_hex(0x0f172a, if opaque { 0.24 } else { 0.11 })
        })?;
        let div_b = self.make_brush(if dark_glass {
            RgbaColor::from_hex(0xffffff, 0.16)
        } else {
            RgbaColor::from_hex(0x0f172a, if opaque { 0.18 } else { 0.12 })
        })?;
        let hover_wash_b = self.make_brush(if dark_glass {
            RgbaColor::from_hex(0xffffff, 0.18)
        } else {
            RgbaColor::from_hex(0x0f172a, if opaque { 0.12 } else { 0.08 })
        })?;
        let press_wash_b = self.make_brush(if dark_glass {
            RgbaColor::from_hex(0xffffff, if opaque { 0.26 } else { 0.24 })
        } else {
            RgbaColor::from_hex(0x0f172a, if opaque { 0.20 } else { 0.15 })
        })?;
        let quit_hover_b = self.make_brush(RgbaColor::from_hex(
            0xff3b30,
            if opaque { 0.22 } else if dark_glass { 0.24 } else { 0.12 },
        ))?;
        let quit_press_b = self.make_brush(RgbaColor::from_hex(
            0xff3b30,
            if opaque { 0.32 } else if dark_glass { 0.34 } else { 0.22 },
        ))?;
        let brand_b = self.make_brush(crate::theme::BRAND)?;
        let brand_hov_b = self.make_brush(crate::theme::ThemeTokens::dark().brand_lo)?;
        let brand_press_b = self.make_brush(RgbaColor::from_hex(0x00734a, 1.0))?;
        let brand_soft_b = self.make_brush(crate::theme::BRAND.with_alpha(if opaque { 0.24 } else { 0.16 }))?;
        let rec_sq_b = self.make_brush(RgbaColor::from_hex(0xff3b30, 1.0))?;
        let rec_sq_hov_b = self.make_brush(RgbaColor::from_hex(0xe53228, 1.0))?;
        let rec_sq_press_b = self.make_brush(RgbaColor::from_hex(0xcc2920, 1.0))?;
        let rec_halo_b = self.make_brush(RgbaColor::from_hex(
            0xff3b30,
            if opaque { 0.24 } else if dark_glass { 0.28 } else { 0.18 },
        ))?;
        let rec_on_ink_b = self.make_brush(RgbaColor::from_hex(0xffffff, 1.0))?;
        let amber_b = self.make_brush(RgbaColor::from_hex(0xf59e0b, 1.0))?;
        let src_pill_b = self.make_brush(if dark_glass {
            RgbaColor::from_hex(0xffffff, 0.18)
        } else {
            RgbaColor::from_hex(0x0f172a, 0.06)
        })?;

        let fg = if dark_glass {
            RgbaColor::from_hex(0xffffff, 1.0)
        } else {
            RgbaColor::from_hex(0x0f172a, 1.0)
        };
        let hud_bright = fg;
        let muted = if dark_glass {
            RgbaColor::from_hex(0xffffff, 0.50)
        } else {
            RgbaColor::from_hex(0x475569, 0.52)
        };
        let aux_muted = if dark_glass {
            RgbaColor::from_hex(0xe2e8f0, 0.90)
        } else {
            RgbaColor::from_hex(0x334155, 1.0)
        };
        let gear_muted = aux_muted;
        let on_brand_ink = RgbaColor::from_hex(0xffffff, 1.0);
        let brand_col = crate::theme::BRAND;
        let red_col = RgbaColor::from_hex(0xff3b30, 1.0);
        let amber_col = if dark_glass {
            RgbaColor::from_hex(0xfbbf24, 1.0)
        } else {
            RgbaColor::from_hex(0xd97706, 1.0)
        };

        let is_hov = |act: &HudHitAction| hud.hover_action.as_ref() == Some(act);
        let is_pressed = |act: &HudHitAction| hud.is_action_pressed(act);
        let dim = |col: RgbaColor, locked: bool| -> RgbaColor {
            if locked {
                col.with_alpha(col.a * 0.48)
            } else {
                col
            }
        };

        // ── 0. Tight outer drop shadow + Full-Pill Adaptive Smart Glass Bar ──
        // Magnetic center snap runs silently during drag (no guide line rendered on the bar).
        if !opaque {
            let sh1 = self.make_brush(RgbaColor::from_hex(0x000000, if dark_glass { 0.24 } else { 0.08 }))?;
            let sh2 = self.make_brush(RgbaColor::from_hex(0x000000, if dark_glass { 0.14 } else { 0.05 }))?;
            self.fill_round(
                RectF { x: bar.x, y: bar.y + 4.0, width: bar.width, height: bar.height },
                r_bar,
                &sh2,
            );
            self.fill_round(
                RectF { x: bar.x, y: bar.y + 1.5, width: bar.width, height: bar.height },
                r_bar,
                &sh1,
            );
        }
        self.draw_fluent_surface(bar, r_bar, &bar_surface)?;

        // Dividers (vertical in H mode, horizontal in V mode)
        for div in &hud.dividers {
            let d = local(*div);
            if d.width <= 1.5 {
                self.d2d_context.DrawLine(
                    D2D_POINT_2F { x: d.x, y: d.y },
                    D2D_POINT_2F { x: d.x, y: d.y + d.height },
                    &div_b,
                    1.0,
                    None,
                );
            } else {
                self.d2d_context.DrawLine(
                    D2D_POINT_2F { x: d.x, y: d.y },
                    D2D_POINT_2F { x: d.x + d.width, y: d.y },
                    &div_b,
                    1.0,
                    None,
                );
            }
        }

        // 1. 6-dot Drag Handle (vertical layout only; horizontal bar drags from any empty area)
        if hud.drag_btn.width > 0.0 {
            let dot_b = self.make_brush(gear_muted.with_alpha(0.9))?;
            let drag_r = local(hud.drag_btn);
            let gx = drag_r.x + drag_r.width * 0.5;
            let gy = drag_r.y + drag_r.height * 0.5;
            if hud.vertical_layout {
                for col in [-4.5_f32, 0.0, 4.5] {
                    for row in [-2.5_f32, 2.5] {
                        self.d2d_context.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: gx + col, y: gy + row },
                                radiusX: 1.25,
                                radiusY: 1.25,
                            },
                            &dot_b,
                        );
                    }
                }
            } else {
                for row in [-4.5_f32, 0.0, 4.5] {
                    for col in [-2.5_f32, 2.5] {
                        self.d2d_context.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: gx + col, y: gy + row },
                                radiusX: 1.25,
                                radiusY: 1.25,
                            },
                            &dot_b,
                        );
                    }
                }
            }
        }

        // 2. Orientation Toggle (hidden on compact horizontal bar)
        if hud.layout_toggle_btn.width > 0.0 {
            let lay_r = local(hud.layout_toggle_btn);
            let lay_hov = is_hov(&HudHitAction::ToggleLayout) && !hud.saving;
            let lay_pressed = is_pressed(&HudHitAction::ToggleLayout) && !hud.saving;
            if lay_pressed {
                self.fill_round(lay_r, r_btn, &press_wash_b);
            } else if lay_hov {
                self.fill_round(lay_r, r_btn, &hover_wash_b);
            }
            let (icon, start, end) = orientation_icon(lay_r, hud.vertical_layout);
            let brush = self.make_brush(if lay_hov || lay_pressed { hud_bright } else { muted })?;
            self.stroke_round(icon, 2.0, &brush, 1.5);
            self.d2d_context.DrawLine(start, end, &brush, 1.5, None);
        }

        // 3. Source selector button (compact Icon-Only + ChevronDown + emerald Window dot in H mode)
        let locked = hud.recording || hud.saving;
        let src_r = local(hud.source_btn);
        let src_open = matches!(hud.open_popover, HudPopoverKind::SourcePicker { .. });
        let src_hov = is_hov(&HudHitAction::ToggleSourcePicker) && !locked;
        let src_pressed = is_pressed(&HudHitAction::ToggleSourcePicker) && !locked;
        if !hud.vertical_layout {
            self.fill_round(
                src_r,
                src_r.height * 0.5,
                if src_pressed {
                    &press_wash_b
                } else if src_open || src_hov {
                    &hover_wash_b
                } else {
                    &src_pill_b
                },
            );
        } else if src_pressed {
            self.fill_round(src_r, r_btn, &press_wash_b);
        } else if src_open || src_hov {
            self.fill_round(src_r, r_btn, &hover_wash_b);
        }
        let src_col = dim(hud_bright, locked);
        let hud_rtl = hud.is_rtl();
        if hud.vertical_layout {
            self.draw_vec_icon(
                VectorIcon::Monitor,
                src_r.x + src_r.width * 0.5,
                src_r.y + src_r.height * 0.5,
                16.5,
                src_col,
            );
        } else {
            let (mon_x, chev_x, dot_x) = if hud_rtl {
                (src_r.x + src_r.width - 19.0, src_r.x + 14.0, src_r.x + 6.0)
            } else {
                (src_r.x + 19.0, src_r.x + src_r.width - 14.0, src_r.x + src_r.width - 6.0)
            };
            self.draw_vec_icon(
                VectorIcon::Monitor,
                mon_x,
                src_r.y + src_r.height * 0.5,
                16.0,
                src_col,
            );
            self.draw_vec_icon(
                VectorIcon::ChevronDown,
                chev_x,
                src_r.y + src_r.height * 0.5,
                11.5,
                src_col.with_alpha(src_col.a * 0.65),
            );
            // Green indicator dot only when a Window source is selected (not Display 1 / Screen).
            if hud.source_chosen && hud.source_is_window {
                let ring_b = self.make_brush(RgbaColor::from_hex(0xffffff, 1.0))?;
                let dot_c = D2D_POINT_2F { x: dot_x, y: src_r.y + 6.5 };
                self.d2d_context.FillEllipse(
                    &D2D1_ELLIPSE { point: dot_c, radiusX: 4.5, radiusY: 4.5 },
                    &ring_b,
                );
                self.d2d_context.FillEllipse(
                    &D2D1_ELLIPSE { point: dot_c, radiusX: 3.2, radiusY: 3.2 },
                    &brand_b,
                );
            }
        }

        // 4. System audio toggle (clean neutral active state — no soft green wash)
        let sys_r = local(hud.sys_audio_btn);
        let sys_hov = is_hov(&HudHitAction::ToggleSysAudio) && !locked;
        let sys_pressed = is_pressed(&HudHitAction::ToggleSysAudio) && !locked;
        if sys_pressed {
            self.fill_round(sys_r, r_btn, &press_wash_b);
        } else if sys_hov {
            self.fill_round(sys_r, r_btn, &hover_wash_b);
        }
        self.draw_vec_icon(
            if hud.system_audio_enabled {
                VectorIcon::Volume2
            } else {
                VectorIcon::VolumeX
            },
            sys_r.x + sys_r.width * 0.5,
            sys_r.y + sys_r.height * 0.5,
            15.5,
            dim(
                if hud.system_audio_enabled || sys_hov {
                    hud_bright
                } else {
                    muted
                },
                locked,
            ),
        );

        // 5. Device capsule (vertical layout only; compact H mode removes outer border)
        if hud.device_group_rect.width > 0.0 {
            let dg_r = local(hud.device_group_rect);
            self.stroke_round_crisp(dg_r, r_capsule, &capsule_brd_b);
        }

        // Live real WASAPI Mic Voice Ring (zero extra width)
        if hud.mic_enabled && hud.mic_level > 0.02 {
            let mr = local(hud.mic_btn);
            let lvl = hud.mic_level.clamp(0.0, 1.0);
            let ring_pad = 1.5 + lvl * 3.0;
            let ring_r = RectF {
                x: mr.x - ring_pad,
                y: mr.y - ring_pad,
                width: mr.width + ring_pad * 2.0,
                height: mr.height + ring_pad * 2.0,
            };
            let mic_ring_b = self.make_brush(if dark_glass {
                RgbaColor::from_hex(0xffffff, 0.16 + lvl * 0.16)
            } else {
                RgbaColor::from_hex(0x0f172a, 0.10 + lvl * 0.12)
            })?;
            self.stroke_round(ring_r, ring_r.height * 0.5, &mic_ring_b, 1.5);
        }

        let dev_open = matches!(hud.open_popover, HudPopoverKind::DeviceSettings);
        let mut dev_items: Vec<(RectF, VectorIcon, bool, HudHitAction, bool)> = vec![
            (
                hud.mic_btn,
                if hud.mic_enabled { VectorIcon::Mic } else { VectorIcon::MicOff },
                hud.mic_enabled,
                HudHitAction::ToggleMic,
                locked,
            ),
            (
                hud.camera_btn,
                if hud.camera_enabled { VectorIcon::Video } else { VectorIcon::VideoOff },
                hud.camera_enabled,
                HudHitAction::ToggleCamera,
                locked,
            ),
        ];
        if hud.camera_preview_btn.width > 0.0 {
            dev_items.push((
                hud.camera_preview_btn,
                if hud.camera_preview_visible { VectorIcon::Eye } else { VectorIcon::EyeOff },
                hud.camera_preview_visible,
                HudHitAction::ToggleCameraPreview,
                hud.saving,
            ));
        }
        dev_items.push((
            hud.device_settings_btn,
            VectorIcon::Settings,
            dev_open,
            HudHitAction::OpenDeviceSettings,
            locked,
        ));

        for (r_abs, icon, active, act, item_locked) in dev_items {
            let r = local(r_abs);
            let hov = is_hov(&act) && !item_locked;
            let pressed = is_pressed(&act) && !item_locked;
            if pressed {
                self.fill_round(r, r_btn, &press_wash_b);
            } else if hov || (act == HudHitAction::OpenDeviceSettings && dev_open) {
                self.fill_round(r, r_btn, &hover_wash_b);
            }
            let base_col = if (active && act != HudHitAction::OpenDeviceSettings)
                || hov
                || (act == HudHitAction::OpenDeviceSettings && dev_open)
            {
                hud_bright
            } else if act == HudHitAction::OpenDeviceSettings {
                gear_muted
            } else {
                muted
            };
            self.draw_vec_icon(
                icon,
                r.x + r.width * 0.5,
                r.y + r.height * 0.5,
                15.0,
                dim(base_col, item_locked),
            );
        }

        // 6. Editable Cursor pill (solid brand green + dark ink cursor when On)
        let cur_r = local(hud.cursor_btn);
        let cur_hov = is_hov(&HudHitAction::ToggleCursor) && !locked;
        let cur_pressed = is_pressed(&HudHitAction::ToggleCursor) && !locked;
        if hud.editable_cursor {
            let pill_b = if locked {
                self.make_brush(brand_col.with_alpha(0.48))?
            } else if cur_pressed {
                brand_press_b.clone()
            } else if cur_hov {
                brand_hov_b.clone()
            } else {
                brand_b.clone()
            };
            self.fill_round(cur_r, r_btn, &pill_b);
            self.draw_vec_icon_filled(
                VectorIcon::MousePointer2,
                cur_r.x + cur_r.width * 0.5,
                cur_r.y + cur_r.height * 0.5,
                15.5,
                on_brand_ink,
            );
        } else {
            if cur_pressed {
                self.fill_round(cur_r, r_btn, &press_wash_b);
            } else if cur_hov {
                self.fill_round(cur_r, r_btn, &hover_wash_b);
            }
            self.draw_vec_icon(
                VectorIcon::MousePointer2,
                cur_r.x + cur_r.width * 0.5,
                cur_r.y + cur_r.height * 0.5,
                15.5,
                dim(if cur_hov || cur_pressed { hud_bright } else { muted }, locked),
            );
        }

        // 7. Solid Red Record / Stop + Live Timer Pill (`#ff3b30` solid circle + white dot idle,
        //    expands to solid red pill with white stop square + tabular timer while recording)
        let rec_r = local(hud.record_btn);
        let rec_hov = is_hov(&HudHitAction::ToggleRecord) && !hud.saving;
        let rec_pressed = is_pressed(&HudHitAction::ToggleRecord) && !hud.saving;
        let halo_r = RectF {
            x: rec_r.x - 1.5,
            y: rec_r.y - 1.5,
            width: rec_r.width + 3.0,
            height: rec_r.height + 3.0,
        };
        self.fill_round(halo_r, halo_r.height * 0.5, &rec_halo_b);
        let rec_bg = if rec_pressed {
            &rec_sq_press_b
        } else if rec_hov {
            &rec_sq_hov_b
        } else {
            &rec_sq_b
        };
        self.fill_round(rec_r, rec_r.height * 0.5, rec_bg);

        if hud.saving {
            let (ic_x, tx_x) = if hud_rtl {
                (rec_r.x + rec_r.width - 17.0, rec_r.x + 4.0)
            } else {
                (rec_r.x + 17.0, rec_r.x + 28.0)
            };
            self.draw_vec_icon(
                VectorIcon::RefreshCw,
                ic_x,
                rec_r.y + rec_r.height * 0.5,
                13.0,
                on_brand_ink,
            );
            let saving_lbl = hud.tr("launch.recording.saving", "Saving");
            self.draw_text_ellipsized(
                &saving_lbl,
                RectF {
                    x: tx_x,
                    y: rec_r.y,
                    width: (rec_r.width - 32.0).max(30.0),
                    height: rec_r.height,
                },
                11.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                on_brand_ink,
                &hud.active_locale,
            )?;
        } else if hud.recording {
            let stop_b = if hud.paused { &amber_b } else { &rec_on_ink_b };
            self.fill_round(
                RectF {
                    x: rec_r.x + 13.0,
                    y: rec_r.y + (rec_r.height - 10.5) * 0.5,
                    width: 10.5,
                    height: 10.5,
                },
                2.5,
                stop_b,
            );
            let timer = format_mm_ss(hud.elapsed_sec);
            self.draw_text(
                &timer,
                RectF {
                    x: rec_r.x + 29.0,
                    y: rec_r.y,
                    width: (rec_r.width - 33.0).max(36.0),
                    height: rec_r.height,
                },
                12.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::UiTabular,
                TextAlignKind::Natural,
                on_brand_ink,
                "en",
            )?;
        } else {
            let rcx = rec_r.x + rec_r.width * 0.5;
            let rcy = rec_r.y + rec_r.height * 0.5;
            self.d2d_context.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: rcx, y: rcy },
                    radiusX: 5.5,
                    radiusY: 5.5,
                },
                &rec_on_ink_b,
            );
        }

        // 8. Open Studio (Idle) OR Recording Action Strip `[Pause/Resume, Restart?, Cancel?, Marker?]`
        if hud.recording || hud.saving {
            let p_r = local(hud.pause_btn);
            if p_r.width > 0.0 {
                let p_hov = is_hov(&HudHitAction::PauseResume) && !hud.saving;
                let p_pressed = is_pressed(&HudHitAction::PauseResume) && !hud.saving;
                if p_pressed {
                    self.fill_round(p_r, r_btn, &press_wash_b);
                } else if p_hov {
                    self.fill_round(p_r, r_btn, &hover_wash_b);
                }
                self.draw_vec_icon(
                    if hud.paused { VectorIcon::Play } else { VectorIcon::Pause },
                    p_r.x + p_r.width * 0.5,
                    p_r.y + p_r.height * 0.5,
                    15.0,
                    dim(
                        if hud.paused {
                            amber_col
                        } else if p_hov || p_pressed {
                            hud_bright
                        } else {
                            aux_muted
                        },
                        hud.saving,
                    ),
                );
            }

            let rst_r = local(hud.restart_btn);
            if rst_r.width > 0.0 {
                let rst_hov = is_hov(&HudHitAction::RestartRecord) && !hud.saving;
                let rst_pressed = is_pressed(&HudHitAction::RestartRecord) && !hud.saving;
                if rst_pressed {
                    self.fill_round(rst_r, r_btn, &press_wash_b);
                } else if rst_hov {
                    self.fill_round(rst_r, r_btn, &hover_wash_b);
                }
                self.draw_vec_icon(
                    VectorIcon::RotateCcw,
                    rst_r.x + rst_r.width * 0.5,
                    rst_r.y + rst_r.height * 0.5,
                    14.5,
                    dim(if rst_hov || rst_pressed { hud_bright } else { aux_muted }, hud.saving),
                );
            }

            let can_r = local(hud.cancel_btn);
            if can_r.width > 0.0 {
                let can_hov = is_hov(&HudHitAction::CancelRecord) && !hud.saving;
                let can_pressed = is_pressed(&HudHitAction::CancelRecord) && !hud.saving;
                if can_pressed {
                    self.fill_round(can_r, r_btn, &quit_press_b);
                } else if can_hov {
                    self.fill_round(can_r, r_btn, &quit_hover_b);
                }
                self.draw_vec_icon(
                    VectorIcon::Trash2,
                    can_r.x + can_r.width * 0.5,
                    can_r.y + can_r.height * 0.5,
                    14.5,
                    dim(if can_hov || can_pressed { red_col } else { aux_muted }, hud.saving),
                );
            }

            // Mid-recording timeline marker button (PR #1575) with compact count badge
            if hud.marker_btn.width > 0.0 {
                let mk_r = local(hud.marker_btn);
                let mk_locked = hud.saving || hud.paused;
                let mk_hov = is_hov(&HudHitAction::AddMarker) && !mk_locked;
                let mk_pressed = is_pressed(&HudHitAction::AddMarker) && !mk_locked;
                if mk_pressed {
                    self.fill_round(mk_r, r_btn, &press_wash_b);
                } else if mk_hov {
                    self.fill_round(mk_r, r_btn, &brand_soft_b);
                }
                self.draw_vec_icon(
                    VectorIcon::Bookmark,
                    mk_r.x + mk_r.width * 0.5,
                    mk_r.y + mk_r.height * 0.5,
                    14.5,
                    dim(
                        if hud.marker_count > 0 || mk_hov {
                            brand_col
                        } else {
                            aux_muted
                        },
                        mk_locked,
                    ),
                );
                if hud.marker_count > 0 {
                    let badge_txt = if hud.marker_count > 99 {
                        "99+".to_owned()
                    } else {
                        hud.marker_count.to_string()
                    };
                    let bw = if badge_txt.len() > 2 { 22.0 } else { 15.0 };
                    let badge_r = RectF {
                        x: mk_r.x + mk_r.width - bw + 2.0,
                        y: mk_r.y - 2.0,
                        width: bw,
                        height: 14.0,
                    };
                    self.fill_round(badge_r, 7.0, &brand_b);
                    self.draw_text(
                        &badge_txt,
                        badge_r,
                        9.0,
                        DWRITE_FONT_WEIGHT_BOLD,
                        FontFamilyKind::UiTabular,
                        TextAlignKind::Center,
                        on_brand_ink,
                        &hud.active_locale,
                    )?;
                }
            }
        } else {
            let st_r = local(hud.studio_btn);
            let st_hov = is_hov(&HudHitAction::OpenStudio);
            let st_pressed = is_pressed(&HudHitAction::OpenStudio);
            if st_pressed {
                self.fill_round(st_r, r_btn, &press_wash_b);
            } else if st_hov {
                self.fill_round(st_r, r_btn, &hover_wash_b);
            }
            self.draw_vec_icon(
                VectorIcon::Clapperboard,
                st_r.x + st_r.width * 0.5,
                st_r.y + st_r.height * 0.5,
                16.0,
                if st_hov || st_pressed { hud_bright } else { muted },
            );
        }

        // 9. Speaker Notes (visible on compact H bar and V bar)
        if hud.notes_btn.width > 0.0 {
            let n_r = local(hud.notes_btn);
            let n_hov = is_hov(&HudHitAction::ToggleNotes) && !hud.saving;
            let n_pressed = is_pressed(&HudHitAction::ToggleNotes) && !hud.saving;
            if hud.notes_open {
                self.fill_round(n_r, r_btn, &brand_soft_b);
                if n_pressed {
                    self.fill_round(n_r, r_btn, &press_wash_b);
                }
            } else if n_pressed {
                self.fill_round(n_r, r_btn, &press_wash_b);
            } else if n_hov {
                self.fill_round(n_r, r_btn, &hover_wash_b);
            }
            self.draw_vec_icon(
                VectorIcon::NotepadText,
                n_r.x + n_r.width * 0.5,
                n_r.y + n_r.height * 0.5,
                15.5,
                if hud.notes_open {
                    brand_col
                } else if n_hov || n_pressed {
                    hud_bright
                } else {
                    muted
                },
            );
        }

        // 9b. Inline Update Available Pill (when idle + update ready + not managed channel, before Language)
        if hud.update_btn.width > 0.0 {
            let ub = local(hud.update_btn);
            let ub_hov = is_hov(&HudHitAction::UpdateAvailable);
            let ub_pressed = is_pressed(&HudHitAction::UpdateAvailable);
            let blue_fill = self.make_brush(if ub_pressed {
                RgbaColor::from_hex(0x1e40af, 1.0)
            } else if ub_hov {
                RgbaColor::from_hex(0x1d4ed8, 1.0)
            } else {
                RgbaColor::from_hex(0x2563eb, 0.96)
            })?;
            let blue_brd = self.make_brush(RgbaColor::from_hex(0x60a5fa, 0.55))?;
            self.fill_round(ub, r_btn, &blue_fill);
            self.stroke_round_crisp(ub, r_btn, &blue_brd);
            if hud.vertical_layout {
                self.draw_vec_icon(
                    VectorIcon::CircleArrowDown,
                    ub.x + ub.width * 0.5,
                    ub.y + ub.height * 0.5,
                    15.0,
                    RgbaColor::from_hex(0xffffff, 1.0),
                );
            } else {
                let (ic_x, tx_x) = if hud_rtl {
                    (ub.x + ub.width - 15.0, ub.x + 6.0)
                } else {
                    (ub.x + 15.0, ub.x + 26.0)
                };
                self.draw_vec_icon(
                    VectorIcon::CircleArrowDown,
                    ic_x,
                    ub.y + ub.height * 0.5,
                    14.0,
                    RgbaColor::from_hex(0xffffff, 1.0),
                );
                let lbl = hud.tr("common.actions.update", "Update");
                self.draw_text_ellipsized(
                    &lbl,
                    RectF {
                        x: tx_x,
                        y: ub.y,
                        width: (ub.width - 32.0).max(20.0),
                        height: ub.height,
                    },
                    11.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    RgbaColor::from_hex(0xffffff, 1.0),
                    &hud.active_locale,
                )?;
            }
        }

        // 10. Language Selector (vertical layout only; hidden on compact H bar)
        if hud.locale_btn.width > 0.0 {
            let loc_r = local(hud.locale_btn);
            let loc_open = matches!(hud.open_popover, HudPopoverKind::LanguageMenu);
            let loc_hov = is_hov(&HudHitAction::ToggleLanguageMenu) && !locked;
            let loc_pressed = is_pressed(&HudHitAction::ToggleLanguageMenu) && !locked;
            if loc_pressed {
                self.fill_round(loc_r, r_btn, &press_wash_b);
            } else if loc_open || loc_hov {
                self.fill_round(loc_r, r_btn, &hover_wash_b);
            }
            if hud.vertical_layout {
                self.draw_vec_icon(
                    VectorIcon::Languages,
                    loc_r.x + loc_r.width * 0.5,
                    loc_r.y + loc_r.height * 0.5,
                    15.0,
                    dim(if loc_hov || loc_open || loc_pressed { hud_bright } else { muted }, locked),
                );
            } else {
                let (ic_x, tx_x) = if hud_rtl {
                    (loc_r.x + loc_r.width - 17.0, loc_r.x + 4.0)
                } else {
                    (loc_r.x + 17.0, loc_r.x + 30.0)
                };
                self.draw_vec_icon(
                    VectorIcon::Languages,
                    ic_x,
                    loc_r.y + loc_r.height * 0.5,
                    14.5,
                    dim(if loc_hov || loc_open || loc_pressed { hud_bright } else { muted }, locked),
                );
                self.draw_text(
                    &hud.locale_label,
                    RectF {
                        x: tx_x,
                        y: loc_r.y,
                        width: (loc_r.width - 32.0).max(20.0),
                        height: loc_r.height,
                    },
                    12.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    if hud_rtl { TextAlignKind::Center } else { TextAlignKind::Natural },
                    dim(fg, locked),
                    "en",
                )?;
            }
        }

        // 11. Hide (vertical layout only) & Quit (`Close`)
        if hud.hide_btn.width > 0.0 {
            let hide_r = local(hud.hide_btn);
            let hide_hov = is_hov(&HudHitAction::HideHud) && !hud.saving;
            let hide_pressed = is_pressed(&HudHitAction::HideHud) && !hud.saving;
            if hide_pressed {
                self.fill_round(hide_r, r_btn, &press_wash_b);
            } else if hide_hov {
                self.fill_round(hide_r, r_btn, &hover_wash_b);
            }
            self.draw_vec_icon(
                VectorIcon::Minus,
                hide_r.x + hide_r.width * 0.5,
                hide_r.y + hide_r.height * 0.5,
                14.5,
                dim(if hide_hov || hide_pressed { hud_bright } else { muted }, hud.saving),
            );
        }

        let close_r = local(hud.close_btn);
        let close_locked = hud.is_action_locked(&HudHitAction::CloseHud);
        let close_hov = is_hov(&HudHitAction::CloseHud) && !close_locked;
        let close_pressed = is_pressed(&HudHitAction::CloseHud) && !close_locked;
        if close_pressed {
            self.fill_round(close_r, r_btn, &quit_press_b);
        } else if close_hov {
            self.fill_round(close_r, r_btn, &quit_hover_b);
        }
        self.draw_vec_icon(
            VectorIcon::Close,
            close_r.x + close_r.width * 0.5,
            close_r.y + close_r.height * 0.5,
            14.5,
            dim(if close_hov || close_pressed { red_col } else { muted }, close_locked),
        );

        // ── 2. Floating Popover (`Source Selector` / `Device Settings` / `Language Menu`) ──
        if let Some(pr_abs) = hud.popover_rect {
            self.draw_hud_popover(hud, local(pr_abs), cam_preview_png)?;
        }

        // ── 3. Floating Notice Toast (e.g. capture error or hardware fallback) ──
        if let Some(ref notice) = hud.status_notice {
            let tw = (self.measure_text_width(
                notice,
                12.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                &hud.active_locale,
            ) + 28.0)
                .clamp(160.0, (w - 32.0).max(160.0));
            let base_y = hud
                .popover_rect
                .map(|p| (p.y - hud.bounds.y) - 38.0)
                .unwrap_or(bar.y - 42.0);
            let nr = RectF {
                x: ((w - tw) * 0.5).clamp(8.0, (w - tw - 8.0).max(8.0)),
                y: base_y.max(8.0),
                width: tw,
                height: 30.0,
            };
            let toast_surface = resolve_adaptive_hud_tooltip_surface(hud.accessibility, dark_glass);
            self.draw_fluent_surface(nr, r_pop, &toast_surface)?;
            let toast_brd = self.make_brush(RgbaColor::from_hex(0xf87171, if opaque { 0.90 } else { 0.45 }))?;
            self.stroke_round_crisp(nr, r_pop, &toast_brd);
            self.draw_text(
                notice,
                RectF { x: nr.x + 12.0, y: nr.y, width: nr.width - 24.0, height: nr.height },
                12.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                fg,
                &hud.active_locale,
            )?;
        }

        // ── 4. Smart Adaptive Glass Tooltip (250ms cold / 0ms warm sibling, Inter 10.5px/400, divider + shortcut or multi-line wrap) ──
        let show_tip = hud.tooltip_visible
            && (hud.open_popover == HudPopoverKind::None
                || matches!(hud.hover_action, Some(HudHitAction::PopoverItem(_))));
        if show_tip {
            if let (Some(ref act), Some(anchor_abs)) = (&hud.hover_action, hud.hover_rect) {
                if let Some(tip) = hud.tooltip_text_for(act) {
                    let shortcut = hud.tooltip_shortcut_for(act);
                    let anchor = local(anchor_abs);
                    let tip_surface =
                        resolve_adaptive_hud_tooltip_surface(hud.accessibility, dark_glass);
                    if let Some(k) = shortcut {
                        let max_pill_w = 320.0_f32.min((w - 16.0).max(56.0));
                        let tip_txt_w = self.measure_text_width(
                            &tip,
                            10.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            &hud.active_locale,
                        );
                        let kbd_w = self.measure_text_width(
                            &k,
                            9.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            "en",
                        );
                        let max_txt_w = (max_pill_w - 13.0 - kbd_w - 18.0).max(40.0);
                        let draw_txt_w = tip_txt_w.min(max_txt_w);
                        let tip_w = (draw_txt_w + 13.0 + kbd_w + 18.0).clamp(56.0, max_pill_w);
                        let tip_h = 24.0_f32;
                        let (tx, ty) = if matches!(act, HudHitAction::PopoverItem(_)) {
                            let x = (anchor.x + (anchor.width - tip_w) * 0.5)
                                .clamp(8.0, (w - tip_w - 8.0).max(8.0));
                            let y = if anchor.y >= tip_h + 12.0 {
                                anchor.y - tip_h - 6.0
                            } else {
                                (anchor.y + anchor.height + 6.0).min((h - tip_h - 8.0).max(8.0))
                            };
                            (x, y)
                        } else if hud.vertical_layout {
                            let rx = bar.x + bar.width + 8.0;
                            let x = if rx + tip_w <= w - 8.0 {
                                rx
                            } else {
                                (bar.x - 8.0 - tip_w).max(8.0)
                            };
                            let y = (anchor.y + (anchor.height - tip_h) * 0.5)
                                .clamp(8.0, (h - tip_h - 8.0).max(8.0));
                            (x, y)
                        } else {
                            let x = (anchor.x + (anchor.width - tip_w) * 0.5)
                                .clamp(8.0, (w - tip_w - 8.0).max(8.0));
                            let y = if bar.y >= tip_h + 16.0 {
                                bar.y - 8.0 - tip_h
                            } else {
                                (bar.y + bar.height + 8.0).min((h - tip_h - 8.0).max(8.0))
                            };
                            (x, y)
                        };
                        let tr = RectF {
                            x: tx.round(),
                            y: ty.round(),
                            width: tip_w.round(),
                            height: tip_h,
                        };
                        self.draw_fluent_surface(tr, tip_h * 0.5, &tip_surface)?;
                        let text_rect = RectF {
                            x: tr.x + 9.0,
                            y: tr.y,
                            width: draw_txt_w + 1.0,
                            height: tr.height,
                        };
                        self.draw_text_ellipsized(
                            &tip,
                            text_rect,
                            10.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            hud_bright,
                            &hud.active_locale,
                        )?;
                        let div_x = (text_rect.x + draw_txt_w + 6.0).round() + 0.5;
                        let tip_div_b = self.make_brush(if dark_glass {
                            RgbaColor::from_hex(0xffffff, 0.16)
                        } else {
                            RgbaColor::from_hex(0x0f172a, 0.12)
                        })?;
                        self.d2d_context.DrawLine(
                            D2D_POINT_2F { x: div_x, y: tr.y + 6.5 },
                            D2D_POINT_2F { x: div_x, y: tr.y + tr.height - 6.5 },
                            &tip_div_b,
                            1.0,
                            None,
                        );
                        self.draw_text_ellipsized(
                            &k,
                            RectF {
                                x: div_x + 6.0,
                                y: tr.y,
                                width: (tr.x + tr.width - (div_x + 6.0) - 8.0).max(16.0),
                                height: tr.height,
                            },
                            9.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            hud_bright.with_alpha(0.52),
                            "en",
                        )?;
                    } else {
                        let layout = self.compute_hud_tooltip_layout(
                            &tip,
                            &hud.active_locale,
                            w,
                            h,
                            bar,
                            anchor,
                            hud.vertical_layout,
                            matches!(act, HudHitAction::PopoverItem(_)),
                        );
                        let tip_r = layout.pill_rect.height.min(24.0) * 0.5;
                        self.draw_fluent_surface(layout.pill_rect, tip_r, &tip_surface)?;
                        self.draw_text_wrapped_aligned(
                            &tip,
                            layout.text_rect,
                            10.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            hud_bright,
                            &hud.active_locale,
                        )?;
                    }
                }
            }
        }

        Ok(())
    }

    unsafe fn draw_hud_popover(
        &self,
        hud: &HudPilotState,
        pr: RectF,
        cam_preview_png: Option<&[u8]>,
    ) -> Result<()> {
        let local = |r: RectF| RectF {
            x: r.x - hud.bounds.x,
            y: r.y - hud.bounds.y,
            width: r.width,
            height: r.height,
        };
        let profile = hud.design_profile();
        let radii = profile.radii;
        let r_pop = radii.popover;
        let r_btn = radii.hud_button;
        let r_ctrl = radii.control;
        let r_tip = radii.tooltip;
        let opaque = profile.accessibility.prefers_opaque();
        let dark_glass = hud
            .glass_theme
            .is_dark_glass(opaque, hud.adaptive_dark_backdrop);
        let pop_surface = resolve_adaptive_hud_popover_surface(hud.accessibility, dark_glass);

        let sh_b = self.make_brush(RgbaColor::from_hex(0x000000, if dark_glass { 0.36 } else { 0.14 }))?;
        let row_hov_b = self.make_brush(if dark_glass {
            RgbaColor::from_hex(0xffffff, 0.10)
        } else {
            RgbaColor::from_hex(0x0f172a, if opaque { 0.10 } else { 0.06 })
        })?;
        let row_press_b = self.make_brush(if dark_glass {
            RgbaColor::from_hex(0xffffff, if opaque { 0.24 } else { 0.18 })
        } else {
            RgbaColor::from_hex(0x0f172a, if opaque { 0.18 } else { 0.12 })
        })?;
        let row_act_b = self.make_brush(crate::theme::BRAND.with_alpha(if opaque { 0.20 } else { 0.14 }))?;
        let card_bg = self.make_brush(if dark_glass {
            RgbaColor::from_hex(0x1f2633, 0.90)
        } else {
            RgbaColor::from_hex(0xf1f5f9, if opaque { 1.0 } else { 0.88 })
        })?;
        let card_brd = self.make_brush(if dark_glass {
            RgbaColor::from_hex(0xffffff, 0.14)
        } else {
            RgbaColor::from_hex(0x0f172a, if opaque { 0.22 } else { 0.10 })
        })?;
        let brand_b = self.make_brush(crate::theme::BRAND)?;
        let seg_off_b = self.make_brush(if dark_glass {
            RgbaColor::from_hex(0xffffff, 0.14)
        } else {
            RgbaColor::from_hex(0x0f172a, 0.12)
        })?;
        let pv_bg = self.make_brush(RgbaColor::from_hex(0x0d1014, 1.0))?;

        let fg_hi = if dark_glass {
            RgbaColor::from_hex(0xf8fafc, 1.0)
        } else {
            RgbaColor::from_hex(0x0f172a, 1.0)
        };
        let fg_2 = if dark_glass {
            RgbaColor::from_hex(0xcbd5e1, 1.0)
        } else {
            RgbaColor::from_hex(0x334155, 1.0)
        };
        let muted = if dark_glass {
            RgbaColor::from_hex(0x94a3b8, 1.0)
        } else {
            RgbaColor::from_hex(0x64748b, 1.0)
        };
        let brand_col = crate::theme::BRAND;

        // Elevated shadow + Fluent 2 translucent popover (`r=8px`, 1px directional specular border,
        // auto-opaque in accessibility fallback)
        if !opaque {
            self.fill_round(
                RectF { x: pr.x, y: pr.y + 4.0, width: pr.width, height: pr.height },
                r_pop,
                &sh_b,
            );
        }
        self.draw_fluent_surface(pr, r_pop, &pop_surface)?;

        let hud_rtl = hud.is_rtl();
        // Popover-specific headers & static section labels
        match hud.open_popover {
            HudPopoverKind::SourcePicker { .. } => {
                let title = hud.tr("editor.rec.selectSource", "Choose what to record");
                self.draw_text_ellipsized(
                    &title,
                    RectF {
                        x: if hud_rtl { pr.x + 80.0 } else { pr.x + 14.0 },
                        y: pr.y + 10.0,
                        width: (pr.width - 94.0).max(60.0),
                        height: 24.0,
                    },
                    14.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    fg_hi,
                    &hud.active_locale,
                )?;
            }
            HudPopoverKind::DeviceSettings => {
                let title = hud.tr("launch.settings.title", "Settings");
                self.draw_text_ellipsized(
                    &title,
                    RectF {
                        x: if hud_rtl { pr.x + 42.0 } else { pr.x + 14.0 },
                        y: pr.y + 7.0,
                        width: (pr.width - 56.0).max(60.0),
                        height: 24.0,
                    },
                    14.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    fg_hi,
                    &hud.active_locale,
                )?;
                if hud.settings_tab == HudSettingsTab::Devices {
                    // Clip scrollable Devices body between sticky header/tabs and footer
                    let body_clip_local = hud
                        .device_settings_body_rect()
                        .map(local)
                        .unwrap_or(RectF {
                            x: pr.x + 2.0,
                            y: pr.y + 74.0,
                            width: (pr.width - 4.0).max(2.0),
                            height: (pr.height - 134.0).max(2.0),
                        });
                    self.d2d_context.PushAxisAlignedClip(
                        &d2d_rect(body_clip_local),
                        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    );
                    let scroll = hud.popover_scroll_y;
                    let has_sb = hud.popover_scrollbar_rects().is_some();
                    let scroll_gutter = if has_sb { 8.0 } else { 0.0 };
                    let text_x = pr.x + 14.0 + if hud_rtl { scroll_gutter } else { 0.0 };
                    let text_w = (pr.width - 28.0 - scroll_gutter).max(80.0);
                    let mic_hdr = hud.tr("launch.audio.microphone", "Microphone");
                    self.draw_text(
                        &mic_hdr,
                        RectF {
                            x: text_x,
                            y: pr.y + 76.0 - scroll,
                            width: text_w,
                            height: 16.0,
                        },
                        11.5,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        muted,
                        &hud.active_locale,
                    )?;
                    if hud.popover_mic_empty {
                        let no_mic = hud.tr("launch.deviceSettings.noMicrophones", "No microphone found");
                        self.draw_text(
                            &no_mic,
                            RectF {
                                x: text_x,
                                y: pr.y + 94.0 - scroll,
                                width: text_w,
                                height: 22.0,
                            },
                            12.0,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            muted,
                            &hud.active_locale,
                        )?;
                    }
                if let Some(mr_abs) = hud.popover_mic_meter_rect {
                    let mr = local(mr_abs);
                    let meter_lbl = mic_meter_label(hud.mic_level, &hud.active_locale);
                    let lbl_w = 78.0_f32;
                    let (lbl_x, bar_x) = if hud_rtl {
                        (mr.x + mr.width - lbl_w, mr.x)
                    } else {
                        (mr.x, mr.x + lbl_w + 4.0)
                    };
                    self.draw_text_ellipsized(
                        &meter_lbl,
                        RectF { x: lbl_x, y: mr.y, width: lbl_w, height: mr.height },
                        11.0,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        muted,
                        &hud.active_locale,
                    )?;
                    // 12-segment green live WASAPI VU meter (matching `HudDeviceSettings.tsx:11`)
                    let segs = 12usize;
                    let lit = ((hud.mic_level.clamp(0.0, 1.0) * segs as f32).round() as usize).min(segs);
                    let bar_w = (mr.width - lbl_w - 4.0).max(48.0);
                    let seg_gap = 2.0_f32;
                    let seg_w = ((bar_w - seg_gap * (segs as f32 - 1.0)) / segs as f32).max(2.0);
                    let seg_y = mr.y + (mr.height - 9.0) * 0.5;
                    for idx in 0..segs {
                        let slot = if hud_rtl { segs - 1 - idx } else { idx };
                        let sr = RectF {
                            x: bar_x + (slot as f32) * (seg_w + seg_gap),
                            y: seg_y,
                            width: seg_w,
                            height: 9.0,
                        };
                        self.fill_round(sr, 1.5, if idx < lit { &brand_b } else { &seg_off_b });
                    }
                    let mic_hint = hud.tr(
                        "launch.deviceSettings.micHint",
                        "Speak to check your microphone",
                    );
                    self.draw_text_ellipsized(
                        &mic_hint,
                        RectF { x: mr.x, y: mr.y + 18.0, width: mr.width, height: 14.0 },
                        10.5,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        muted.with_alpha(0.75),
                        &hud.active_locale,
                    )?;
                    let cam_hdr = hud.tr("launch.webcam.camera", "Camera");
                    self.draw_text(
                        &cam_hdr,
                        RectF { x: mr.x, y: mr.y + 36.0, width: mr.width, height: 16.0 },
                        11.5,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        muted,
                        &hud.active_locale,
                    )?;
                    if hud.popover_cam_empty {
                        let no_cam = hud.tr("launch.webcam.noneFound", "No camera found");
                        self.draw_text(
                            &no_cam,
                            RectF { x: mr.x, y: mr.y + 54.0, width: mr.width, height: 20.0 },
                            11.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            muted,
                            &hud.active_locale,
                        )?;
                    }
                }
                if let Some(pvr_abs) = hud.popover_cam_preview_rect {
                    let pvr = local(pvr_abs);
                    self.fill_round(pvr, r_btn, &pv_bg);
                    self.stroke_round_crisp(pvr, r_btn, &card_brd);
                    let mut drew = false;
                    {
                        let mut cache = self.bitmap_cache.borrow_mut();
                        if let Some(bmp) = cache.get_cached_bitmap("__live_cam__").cloned() {
                            cache.draw_fitted_frame(&self.d2d_context, &bmp, pvr, r_btn, 0, true, true);
                            drew = true;
                        }
                    }
                    if !drew {
                        if let Some(bytes) = cam_preview_png {
                            let mut cache = self.bitmap_cache.borrow_mut();
                            if let Some(bmp) = cache
                                .set_memory_png_bitmap(&self.d2d_context, "__hud_cam_preview__", bytes)
                                .cloned()
                            {
                                cache.draw_rounded_cover(&self.d2d_context, &bmp, pvr, r_btn);
                                drew = true;
                            }
                        } else {
                            let mut cache = self.bitmap_cache.borrow_mut();
                            if let Some(bmp) = cache.get_cached_bitmap("__hud_cam_preview__").cloned() {
                                cache.draw_rounded_cover(&self.d2d_context, &bmp, pvr, r_btn);
                                drew = true;
                            }
                        }
                    }
                    if !drew {
                        self.draw_vec_icon(
                            VectorIcon::Camera,
                            pvr.x + pvr.width * 0.5,
                            pvr.y + pvr.height * 0.42,
                            20.0,
                            muted.with_alpha(0.65),
                        );
                        let pv_lbl = hud.tr("launch.deviceSettings.preview", "Preview");
                        self.draw_text(
                            &pv_lbl,
                            RectF {
                                x: pvr.x + 8.0,
                                y: pvr.y + pvr.height * 0.58,
                                width: pvr.width - 16.0,
                                height: 18.0,
                            },
                            11.0,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            muted,
                            &hud.active_locale,
                        )?;
                    }
                }
                    self.d2d_context.PopAxisAlignedClip();
                }
                // About footer leaving slot for Countdown chip (mirrored cleanly in RTL)
                let footer_lbl = hud_device_settings_footer();
                let cd_w = hud
                    .popover_items
                    .iter()
                    .find(|it| matches!(it.action, HudPopoverAction::ToggleCountdown))
                    .map(|it| it.rect.width)
                    .unwrap_or(112.0);
                let footer_w = (pr.width - cd_w - 30.0).max(80.0);
                let footer_x = if hud_rtl {
                    pr.x + cd_w + 18.0
                } else {
                    pr.x + 14.0
                };
                self.draw_text_ellipsized(
                    &footer_lbl,
                    RectF {
                        x: footer_x,
                        y: pr.y + pr.height - 26.0,
                        width: footer_w,
                        height: 18.0,
                    },
                    10.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Mono,
                    if hud_rtl { TextAlignKind::Trailing } else { TextAlignKind::Natural },
                    muted.with_alpha(0.72),
                    "en",
                )?;
            }
            HudPopoverKind::LanguageMenu | HudPopoverKind::None => {}
        }

        // Clip item list strictly inside popover bounds; for DeviceSettings, clip scrollable body
        // items strictly between sticky header and sticky footer so rows never bleed into footer buttons.
        let device_body_clip = hud.device_settings_body_rect().map(local);
        let outer_clip = RectF {
            x: pr.x + 2.0,
            y: pr.y + 2.0,
            width: (pr.width - 4.0).max(2.0),
            height: (pr.height - 4.0).max(2.0),
        };
        self.d2d_context.PushAxisAlignedClip(
            &d2d_rect(outer_clip),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );

        for item in &hud.popover_items {
            let is_sticky_device_item = matches!(
                item.action,
                HudPopoverAction::Close
                    | HudPopoverAction::SwitchSettingsTab(_)
                    | HudPopoverAction::CheckForUpdates
                    | HudPopoverAction::ToggleCountdown
            );
            let pushed_body_clip = if !is_sticky_device_item {
                if let Some(bc) = device_body_clip {
                    self.d2d_context
                        .PushAxisAlignedClip(&d2d_rect(bc), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    true
                } else {
                    false
                }
            } else {
                false
            };
            let r = local(item.rect);
            let item_hit = HudHitAction::PopoverItem(item.action.clone());
            let hov = hud.hover_action.as_ref() == Some(&item_hit);
            let pressed = hud.is_action_pressed(&item_hit);
            match item.kind {
                HudPopoverItemKind::CloseButton => {
                    if pressed {
                        self.fill_round(r, r_ctrl, &row_press_b);
                    } else if hov {
                        self.fill_round(r, r_ctrl, &row_hov_b);
                    }
                    self.draw_vec_icon(
                        VectorIcon::Close,
                        r.x + r.width * 0.5,
                        r.y + r.height * 0.5,
                        14.0,
                        if hov || pressed { fg_hi } else { muted },
                    );
                }
                HudPopoverItemKind::RefreshButton => {
                    if pressed {
                        self.fill_round(r, r_ctrl, &row_press_b);
                    } else if hov {
                        self.fill_round(r, r_ctrl, &row_hov_b);
                    }
                    self.draw_vec_icon(
                        VectorIcon::RefreshCw,
                        r.x + r.width * 0.5,
                        r.y + r.height * 0.5,
                        13.5,
                        if hov || pressed { fg_hi } else { muted },
                    );
                }
                HudPopoverItemKind::Tab => {
                    if item.active {
                        self.fill_round(r, r_btn, &row_act_b);
                        if pressed {
                            self.fill_round(r, r_btn, &row_press_b);
                        }
                        self.stroke_round_crisp(r, r_btn, &brand_b);
                    } else if pressed {
                        self.fill_round(r, r_btn, &row_press_b);
                    } else if hov {
                        self.fill_round(r, r_btn, &row_hov_b);
                    } else {
                        self.fill_round(r, r_btn, &card_bg);
                    }
                    self.draw_text(
                        &item.label,
                        r,
                        12.0,
                        if item.active {
                            DWRITE_FONT_WEIGHT_SEMI_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_MEDIUM
                        },
                        FontFamilyKind::Ui,
                        TextAlignKind::Center,
                        if item.active || pressed { fg_hi } else { muted },
                        &hud.active_locale,
                    )?;
                }
                HudPopoverItemKind::SourceCard { is_window } => {
                    self.fill_round(
                        r,
                        r_btn,
                        if item.active {
                            &row_act_b
                        } else if pressed {
                            &row_press_b
                        } else if hov {
                            &row_hov_b
                        } else {
                            &card_bg
                        },
                    );
                    if item.active && pressed {
                        self.fill_round(r, r_btn, &row_press_b);
                    }
                    if item.active {
                        self.stroke_round_crisp(r, r_btn, &brand_b);
                    } else {
                        self.stroke_round_crisp(r, r_btn, &card_brd);
                    }
                    let thumb = RectF {
                        x: r.x + 6.0,
                        y: r.y + 6.0,
                        width: (r.width - 12.0).max(20.0),
                        height: (r.height - 34.0).max(24.0),
                    };
                    let src_id_opt = match item.action {
                        HudPopoverAction::SelectSource(idx) => hud.popover_source_ids.get(idx),
                        _ => None,
                    };
                    let mut drew_thumb = false;
                    if let Some(src_id) = src_id_opt {
                        let key = format!("__src_thumb__:{src_id}");
                        let mut cache = self.bitmap_cache.borrow_mut();
                        if let Some(bmp) = cache.get_cached_bitmap(&key).cloned() {
                            cache.draw_rounded_cover(&self.d2d_context, &bmp, thumb, r_ctrl);
                            drew_thumb = true;
                        }
                    }
                    if !drew_thumb {
                        if let Some(lg) = self.make_linear_gradient_brush(
                            D2D_POINT_2F { x: thumb.x, y: thumb.y },
                            D2D_POINT_2F { x: thumb.x, y: thumb.y + thumb.height },
                            RgbaColor::from_hex(if is_window { 0x1b2333 } else { 0x162432 }, 1.0),
                            RgbaColor::from_hex(0x0c0f15, 1.0),
                        ) {
                            self.d2d_context.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: d2d_rect(thumb),
                                    radiusX: r_ctrl,
                                    radiusY: r_ctrl,
                                },
                                &lg,
                            );
                        } else {
                            self.fill_round(thumb, r_ctrl, &pv_bg);
                        }
                        self.draw_vec_icon(
                            if is_window { VectorIcon::AppWindow } else { VectorIcon::Monitor },
                            thumb.x + thumb.width * 0.5,
                            thumb.y + thumb.height * 0.48,
                            22.0,
                            if item.active { brand_col } else { muted },
                        );
                    }
                    // Resolution chip
                    let chip = RectF {
                        x: thumb.x + thumb.width - 68.0,
                        y: thumb.y + thumb.height - 19.0,
                        width: 63.0,
                        height: 15.0,
                    };
                    let chip_bg = self.make_brush(RgbaColor::from_hex(0x05070b, if opaque { 1.0 } else { 0.78 }))?;
                    self.fill_round(chip, r_tip, &chip_bg);
                    self.draw_text(
                        &item.sublabel,
                        chip,
                        9.5,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::Mono,
                        TextAlignKind::Center,
                        RgbaColor::from_hex(0xf8fafc, 1.0),
                        "en",
                    )?;
                    if item.active {
                        let ck_x = thumb.x + thumb.width - 12.0;
                        let ck_y = thumb.y + 12.0;
                        self.d2d_context.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: ck_x, y: ck_y },
                                radiusX: 8.0,
                                radiusY: 8.0,
                            },
                            &brand_b,
                        );
                        self.draw_vec_icon(
                            VectorIcon::Check,
                            ck_x,
                            ck_y,
                            10.0,
                            RgbaColor::from_hex(0x08090d, 1.0),
                        );
                    }
                    let mut label_x = r.x + 8.0;
                    if let Some(src_id) = src_id_opt {
                        let icon_key = format!("__src_icon__:{src_id}");
                        let mut cache = self.bitmap_cache.borrow_mut();
                        if let Some(icon_bmp) = cache.get_cached_bitmap(&icon_key).cloned() {
                            let ir = RectF {
                                x: r.x + 8.0,
                                y: r.y + r.height - 21.0,
                                width: 14.0,
                                height: 14.0,
                            };
                            cache.draw_fitted_frame(&self.d2d_context, &icon_bmp, ir, 2.0, 0, false, false);
                            label_x = r.x + 26.0;
                        }
                    }
                    self.draw_text(
                        &item.label,
                        RectF {
                            x: label_x,
                            y: r.y + r.height - 24.0,
                            width: (r.x + r.width - label_x - 8.0).max(24.0),
                            height: 20.0,
                        },
                        11.5,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        fg_hi,
                        &hud.active_locale,
                    )?;
                }
                HudPopoverItemKind::RadioRow => {
                    if item.active {
                        self.fill_round(r, r_btn, &row_act_b);
                        if pressed {
                            self.fill_round(r, r_btn, &row_press_b);
                        }
                    } else if pressed {
                        self.fill_round(r, r_btn, &row_press_b);
                    } else if hov {
                        self.fill_round(r, r_btn, &row_hov_b);
                    }
                    let (txt_x, chk_x) = if hud_rtl {
                        (r.x + 26.0, r.x + 14.0)
                    } else {
                        (r.x + 10.0, r.x + r.width - 14.0)
                    };
                    self.draw_text_ellipsized(
                        &item.label,
                        RectF {
                            x: txt_x,
                            y: r.y,
                            width: (r.width - 36.0).max(40.0),
                            height: r.height,
                        },
                        11.5,
                        if item.active {
                            DWRITE_FONT_WEIGHT_SEMI_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_NORMAL
                        },
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        if item.active || hov { fg_hi } else { fg_2 },
                        &hud.active_locale,
                    )?;
                    if item.active {
                        self.draw_vec_icon(
                            VectorIcon::Check,
                            chk_x,
                            r.y + r.height * 0.5,
                            13.0,
                            brand_col,
                        );
                    }
                }
                HudPopoverItemKind::ToggleRow => {
                    if pressed {
                        self.fill_round(r, r_btn, &row_press_b);
                    } else if hov {
                        self.fill_round(r, r_btn, &row_hov_b);
                    }
                    let (txt_x, track_x) = if hud_rtl {
                        (r.x + 46.0, r.x + 8.0)
                    } else {
                        (r.x + 10.0, r.x + r.width - 38.0)
                    };
                    self.draw_text_ellipsized(
                        &item.label,
                        RectF {
                            x: txt_x,
                            y: r.y,
                            width: (r.width - 54.0).max(40.0),
                            height: r.height,
                        },
                        11.5,
                        if item.active {
                            DWRITE_FONT_WEIGHT_SEMI_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_NORMAL
                        },
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        if item.active || hov { fg_hi } else { fg_2 },
                        &hud.active_locale,
                    )?;
                    let track = RectF {
                        x: track_x,
                        y: r.y + (r.height - 18.0) * 0.5,
                        width: 32.0,
                        height: 18.0,
                    };
                    self.fill_round(track, 9.0, if item.active { &brand_b } else { &seg_off_b });
                    let knob_x = if item.active {
                        track.x + track.width - 9.0
                    } else {
                        track.x + 9.0
                    };
                    let knob_b = self.make_brush(RgbaColor::from_hex(0xffffff, 1.0))?;
                    self.d2d_context.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: knob_x,
                                y: track.y + track.height * 0.5,
                            },
                            radiusX: 6.5,
                            radiusY: 6.5,
                        },
                        &knob_b,
                    );
                }
                HudPopoverItemKind::QualityChip => {
                    if item.active {
                        self.fill_round(r, r_ctrl, &row_act_b);
                        if pressed {
                            self.fill_round(r, r_ctrl, &row_press_b);
                        }
                        self.stroke_round_crisp(r, r_ctrl, &brand_b);
                    } else if pressed {
                        self.fill_round(r, r_ctrl, &row_press_b);
                        self.stroke_round_crisp(r, r_ctrl, &card_brd);
                    } else if hov {
                        self.fill_round(r, r_ctrl, &row_hov_b);
                        self.stroke_round_crisp(r, r_ctrl, &card_brd);
                    } else {
                        self.fill_round(r, r_ctrl, &card_bg);
                        self.stroke_round_crisp(r, r_ctrl, &card_brd);
                    }
                    self.draw_text(
                        &item.label,
                        r,
                        11.5,
                        if item.active {
                            DWRITE_FONT_WEIGHT_SEMI_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_MEDIUM
                        },
                        FontFamilyKind::Ui,
                        TextAlignKind::Center,
                        if item.active || hov { fg_hi } else { muted },
                        &hud.active_locale,
                    )?;
                }
                HudPopoverItemKind::ActionRow { use_arrow } => {
                    let item_locked = hud.is_popover_action_locked(&item.action);
                    if hov && !item_locked {
                        self.fill_round(r, r_btn, &row_hov_b);
                    }
                    let row_alpha = if item_locked { 0.45 } else { 1.0 };
                    let (lbl_x, icon_x, val_x, val_w) = if hud_rtl {
                        (r.x + 110.0, r.x + 14.0, r.x + 24.0, 82.0)
                    } else {
                        (r.x + 10.0, r.x + r.width - 14.0, r.x + r.width - 114.0, 90.0)
                    };
                    self.draw_text_ellipsized(
                        &item.label,
                        RectF {
                            x: lbl_x,
                            y: r.y,
                            width: (r.width - 122.0).max(40.0),
                            height: r.height,
                        },
                        12.0,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        fg_hi.with_alpha(fg_hi.a * row_alpha),
                        &hud.active_locale,
                    )?;
                    if !item.sublabel.is_empty() {
                        self.draw_text_ellipsized(
                            &item.sublabel,
                            RectF {
                                x: val_x,
                                y: r.y,
                                width: val_w,
                                height: r.height,
                            },
                            11.0,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            if hud_rtl { TextAlignKind::Natural } else { TextAlignKind::Trailing },
                            muted.with_alpha(muted.a * row_alpha),
                            &hud.active_locale,
                        )?;
                    }
                    self.draw_vec_icon(
                        if use_arrow { VectorIcon::ArrowRight } else { VectorIcon::ChevronRight },
                        icon_x,
                        r.y + r.height * 0.5,
                        12.5,
                        muted.with_alpha(muted.a * row_alpha),
                    );
                }
            }
            if pushed_body_clip {
                self.d2d_context.PopAxisAlignedClip();
            }
        }

        // Draw subtle scrollbar indicator whenever popover content exceeds scroll viewport
        // (along right edge in LTR, left edge in RTL) so overflowing controls are immediately clear.
        if let Some((track_abs, thumb_abs)) = hud.popover_scrollbar_rects() {
            let track_b = self.make_brush(if dark_glass {
                RgbaColor::from_hex(0xffffff, 0.14)
            } else {
                RgbaColor::from_hex(0x0f172a, if opaque { 0.14 } else { 0.08 })
            })?;
            let thumb_b = self.make_brush(if dark_glass {
                RgbaColor::from_hex(0xffffff, 0.48)
            } else {
                RgbaColor::from_hex(0x0f172a, if opaque { 0.40 } else { 0.26 })
            })?;
            self.fill_round(local(track_abs), 2.0, &track_b);
            self.fill_round(local(thumb_abs), 2.0, &thumb_b);
        }

        self.d2d_context.PopAxisAlignedClip();
        Ok(())
    }

    /// Paint the frameless transparent Floating Live Camera Preview window matching legacy v2.5.0
    /// `FloatingCameraPreview.tsx` (`8px` outer margin, `12px` rounded `#09090b` frame, horizontally
    /// mirrored live video, soft shadow, `1px rgba(255,255,255,0.12)` ring, hover `X` and `-`/`+` buttons).
    pub(crate) unsafe fn draw_floating_camera_overlay(
        &self,
        cam: &FloatingCameraState,
    ) -> Result<()> {
        let fr = cam.frame_rect_local();
        let shadow_outer = self.make_brush(RgbaColor::from_hex(0x000000, 0.22))?;
        let shadow_inner = self.make_brush(RgbaColor::from_hex(0x000000, 0.36))?;
        let bg_b = self.make_brush(RgbaColor::from_hex(0x09090b, 1.0))?;
        let ring_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.14))?;

        // Soft layered elevation shadow inside the 8px transparent padding margin
        self.fill_round(
            RectF {
                x: fr.x - 1.0,
                y: fr.y + 3.0,
                width: fr.width + 2.0,
                height: fr.height + 3.0,
            },
            CAMERA_PREVIEW_RADIUS + 2.0,
            &shadow_outer,
        );
        self.fill_round(
            RectF {
                x: fr.x,
                y: fr.y + 2.0,
                width: fr.width,
                height: fr.height + 1.0,
            },
            CAMERA_PREVIEW_RADIUS + 1.0,
            &shadow_inner,
        );
        self.fill_round(fr, CAMERA_PREVIEW_RADIUS, &bg_b);

        let mut drew = false;
        {
            let mut cache = self.bitmap_cache.borrow_mut();
            if let Some(bmp) = cache.get_cached_bitmap("__live_cam__").cloned() {
                cache.draw_fitted_frame(
                    &self.d2d_context,
                    &bmp,
                    fr,
                    CAMERA_PREVIEW_RADIUS,
                    0,
                    cam.mirror_x,
                    true,
                );
                drew = true;
            }
        }
        if !drew {
            let muted = RgbaColor::from_hex(0xa1a1aa, 1.0);
            self.draw_vec_icon(
                VectorIcon::Camera,
                fr.x + fr.width * 0.5,
                fr.y + fr.height * 0.42,
                22.0,
                muted.with_alpha(0.7),
            );
            self.draw_text(
                "Camera preview",
                RectF {
                    x: fr.x + 10.0,
                    y: fr.y + fr.height * 0.56,
                    width: (fr.width - 20.0).max(20.0),
                    height: 18.0,
                },
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                muted,
                "en",
            )?;
        }

        // Subtle crisp 1px glass border ring
        self.stroke_round_crisp(fr, CAMERA_PREVIEW_RADIUS, &ring_b);

        // Hover overlay controls (`X` top-right, `-` / `+` bottom-center, `28×28` `#09090bbf` circles)
        if cam.hovered {
            let btn_bg = self.make_brush(RgbaColor::from_hex(0x09090b, 0.78))?;
            let btn_hov_bg = self.make_brush(RgbaColor::from_hex(0x18181b, 0.92))?;
            let btn_brd = self.make_brush(RgbaColor::from_hex(0xffffff, 0.16))?;
            let fg_hi = RgbaColor::from_hex(0xf4f4f5, 1.0);

            let draw_circle_btn = |r: RectF, icon: VectorIcon, hovered: bool, disabled: bool| {
                let cx = r.x + r.width * 0.5;
                let cy = r.y + r.height * 0.5;
                let rad = r.width * 0.5;
                let fill = if hovered && !disabled { &btn_hov_bg } else { &btn_bg };
                self.d2d_context.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: rad,
                        radiusY: rad,
                    },
                    fill,
                );
                self.d2d_context.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: rad - 0.5,
                        radiusY: rad - 0.5,
                    },
                    &btn_brd,
                    1.0,
                    None,
                );
                let col = if disabled { fg_hi.with_alpha(0.38) } else { fg_hi };
                self.draw_vec_icon(icon, cx, cy, 14.0, col);
            };

            draw_circle_btn(
                cam.hide_btn_rect_local(),
                VectorIcon::Close,
                cam.hover_btn == Some(CameraPreviewButton::Hide),
                false,
            );
            draw_circle_btn(
                cam.smaller_btn_rect_local(),
                VectorIcon::Minus,
                cam.hover_btn == Some(CameraPreviewButton::Smaller),
                cam.size_index == 0,
            );
            draw_circle_btn(
                cam.larger_btn_rect_local(),
                VectorIcon::Plus,
                cam.hover_btn == Some(CameraPreviewButton::Larger),
                cam.size_index + 1 >= CAMERA_PREVIEW_SIZES.len(),
            );
        }

        Ok(())
    }

    /// Paint the frameless transparent click-through `420×260` Countdown Overlay (`3 → 2 → 1`)
    /// matching legacy v2.5.0 `CountdownOverlay.tsx` (`160×160` `rgba(0,0,0,0.50)` circle +
    /// `80px` bold white tabular digit + gentle scale-in pop animation).
    pub(crate) unsafe fn draw_countdown_overlay(
        &self,
        w: f32,
        h: f32,
        digit: u8,
        pop_progress: f32,
    ) -> Result<()> {
        let p = pop_progress.clamp(0.0, 1.0);
        // Smooth ease-out scale pop (`1.10 -> 1.0`) over the first 180ms of each second
        let ease = 1.0 - (1.0 - p).powi(3);
        let scale = 1.10 - 0.10 * ease;
        let rad = 80.0 * scale;
        let cx = w * 0.5;
        let cy = h * 0.5;

        let shadow_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.28))?;
        let circle_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.54))?;
        let ring_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.16))?;

        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy + 4.0 },
                radiusX: rad + 2.0,
                radiusY: rad + 2.0,
            },
            &shadow_b,
        );
        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: rad,
                radiusY: rad,
            },
            &circle_b,
        );
        self.d2d_context.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: rad - 0.5,
                radiusY: rad - 0.5,
            },
            &ring_b,
            1.5,
            None,
        );

        let text = digit.to_string();
        let font_sz = (80.0 * scale).clamp(64.0, 92.0);
        let box_r = RectF {
            x: cx - rad,
            y: cy - rad,
            width: rad * 2.0,
            height: rad * 2.0,
        };
        // Soft drop shadow behind digit matching `textShadow: "0 4px 24px rgba(0, 0, 0, 0.65)"`
        self.draw_text(
            &text,
            RectF {
                x: box_r.x,
                y: box_r.y + 3.0,
                width: box_r.width,
                height: box_r.height,
            },
            font_sz,
            DWRITE_FONT_WEIGHT_BOLD,
            FontFamilyKind::UiTabular,
            TextAlignKind::Center,
            RgbaColor::from_hex(0x000000, 0.55),
            "en",
        )?;
        self.draw_text(
            &text,
            box_r,
            font_sz,
            DWRITE_FONT_WEIGHT_BOLD,
            FontFamilyKind::UiTabular,
            TextAlignKind::Center,
            RgbaColor::from_hex(0xffffff, 0.94),
            "en",
        )?;
        Ok(())
    }

    /// Paint the ~1.3s post-countdown animated recording marquee ring around the selected target
    /// display perimeter (PR #1632), driven by SSOT `openscreen_app::hud_bounds::marquee_ring_sweep_state`.
    pub(crate) unsafe fn draw_recording_marquee_ring(
        &self,
        w: f32,
        h: f32,
        elapsed_ms: u64,
    ) -> Result<()> {
        let sample = openscreen_app::hud_bounds::marquee_ring_sweep_state(elapsed_ms);
        if sample.opacity <= 0.005 || w < 16.0 || h < 16.0 {
            return Ok(());
        }
        let inset = sample.border_px * 0.5 + 1.0;
        let ring_r = RectF {
            x: inset,
            y: inset,
            width: (w - inset * 2.0).max(4.0),
            height: (h - inset * 2.0).max(4.0),
        };
        let corner_r = sample.corner_radius_px.min(ring_r.width * 0.25).min(ring_r.height * 0.25);

        // Soft base glow border around the recorded target display
        let base_b = self.make_brush(RgbaColor::from_hex(
            openscreen_app::hud_bounds::RECORDING_MARQUEE_COLOR_PRIMARY,
            0.42 * sample.opacity,
        ))?;
        self.stroke_round(ring_r, corner_r, &base_b, sample.border_px);

        // Sweeping luminous highlight traveling along the display perimeter (`0 -> 1.5` turns)
        let perim = 2.0 * (ring_r.width + ring_r.height);
        let head_dist = (sample.sweep_turns.fract() * perim).rem_euclid(perim);
        let seg_count = 18usize;
        let arc_len = perim * 0.28;
        let point_at = |dist: f32| -> (f32, f32) {
            let d = dist.rem_euclid(perim);
            let rw = ring_r.width;
            let rh = ring_r.height;
            if d < rw {
                (ring_r.x + d, ring_r.y)
            } else if d < rw + rh {
                (ring_r.x + rw, ring_r.y + (d - rw))
            } else if d < 2.0 * rw + rh {
                (ring_r.x + rw - (d - rw - rh), ring_r.y + rh)
            } else {
                (ring_r.x, ring_r.y + rh - (d - 2.0 * rw - rh))
            }
        };
        for i in 0..seg_count {
            let frac0 = i as f32 / seg_count as f32;
            let frac1 = (i + 1) as f32 / seg_count as f32;
            let (x0, y0) = point_at(head_dist - (1.0 - frac0) * arc_len);
            let (x1, y1) = point_at(head_dist - (1.0 - frac1) * arc_len);
            // Only connect points on the same edge to avoid diagonal corner shortcuts
            if (x1 - x0).abs() > 1.5 && (y1 - y0).abs() > 1.5 {
                continue;
            }
            let intensity = (frac1 * frac1) * sample.opacity;
            let hex = if frac1 > 0.65 {
                openscreen_app::hud_bounds::RECORDING_MARQUEE_COLOR_HIGHLIGHT
            } else {
                openscreen_app::hud_bounds::RECORDING_MARQUEE_COLOR_PRIMARY
            };
            let seg_b = self.make_brush(RgbaColor::from_hex(hex, intensity.clamp(0.0, 1.0)))?;
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: x0, y: y0 },
                D2D_POINT_2F { x: x1, y: y1 },
                &seg_b,
                sample.border_px + 1.5,
                None,
            );
        }
        Ok(())
    }

    /// Paint a brief non-focusable top-center status toast pill (PR #1809 global hotkey notice or
    /// PR #1633 live keystroke badge pill).
    pub(crate) unsafe fn draw_status_pill_overlay(
        &self,
        w: f32,
        h: f32,
        message: &str,
        shortcut_badge: Option<&str>,
        accent: &str,
        locale: &str,
    ) -> Result<()> {
        if message.trim().is_empty() {
            return Ok(());
        }
        let accent_color = match accent {
            "red" => RgbaColor::from_hex(0xf87171, 1.0),
            "amber" => RgbaColor::from_hex(0xfbbf24, 1.0),
            "mint" => crate::theme::BRAND,
            _ => RgbaColor::from_hex(0x94a3b8, 1.0),
        };
        let msg_w = self.measure_text_width(
            message,
            13.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            FontFamilyKind::Ui,
            locale,
        );
        let badge_w = shortcut_badge
            .map(|s| {
                self.measure_text_width(
                    s,
                    11.5,
                    DWRITE_FONT_WEIGHT_BOLD,
                    FontFamilyKind::UiTabular,
                    locale,
                ) + 18.0
            })
            .unwrap_or(0.0);
        let pill_w = (40.0 + msg_w + if badge_w > 0.0 { badge_w + 10.0 } else { 0.0 })
            .clamp(120.0, (w - 16.0).max(120.0));
        let pill_h = 38.0_f32.min((h - 8.0).max(28.0));
        let pill_r = RectF {
            x: ((w - pill_w) * 0.5).round(),
            y: ((h - pill_h) * 0.5).round(),
            width: pill_w,
            height: pill_h,
        };
        let bg_b = self.make_brush(RgbaColor::from_hex(0x0f172a, 0.90))?;
        let brd_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.16))?;
        let dot_b = self.make_brush(accent_color)?;
        self.fill_round(pill_r, pill_h * 0.5, &bg_b);
        self.stroke_round_crisp(pill_r, pill_h * 0.5, &brd_b);
        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: pill_r.x + 18.0,
                    y: pill_r.y + pill_r.height * 0.5,
                },
                radiusX: 4.5,
                radiusY: 4.5,
            },
            &dot_b,
        );
        self.draw_text(
            message,
            RectF {
                x: pill_r.x + 30.0,
                y: pill_r.y,
                width: msg_w + 8.0,
                height: pill_r.height,
            },
            13.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            RgbaColor::from_hex(0xf8fafc, 1.0),
            locale,
        )?;
        if let Some(sc) = shortcut_badge {
            let sc_r = RectF {
                x: pill_r.x + pill_r.width - badge_w - 10.0,
                y: pill_r.y + 7.0,
                width: badge_w,
                height: pill_r.height - 14.0,
            };
            let sc_bg = self.make_brush(RgbaColor::from_hex(0xffffff, 0.12))?;
            self.fill_round(sc_r, 6.0, &sc_bg);
            self.draw_text(
                sc,
                sc_r,
                11.5,
                DWRITE_FONT_WEIGHT_BOLD,
                FontFamilyKind::UiTabular,
                TextAlignKind::Center,
                RgbaColor::from_hex(0xe2e8f0, 1.0),
                locale,
            )?;
        }
        Ok(())
    }

    /// Measure and position a multi-line wrapped HUD hover tooltip strictly within the HUD canvas
    /// `[8.0, w - tip_w - 8.0] × [8.0, h - tip_h - 8.0]` with generous inset padding.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn compute_hud_tooltip_layout(
        &self,
        tip: &str,
        locale: &str,
        canvas_w: f32,
        canvas_h: f32,
        bar: RectF,
        anchor: RectF,
        vertical_layout: bool,
        is_popover_item: bool,
    ) -> HudTooltipLayout {
        let pad_x = HUD_TOOLTIP_PAD_X;
        let pad_y = HUD_TOOLTIP_PAD_Y;
        let max_pill_w =
            hud_tooltip_max_pill_width(canvas_w, bar, vertical_layout, is_popover_item);
        let max_text_w = (max_pill_w - pad_x * 2.0).max(40.0);
        let max_pill_h = (canvas_h - 16.0).max(26.0);
        let max_text_h = (max_pill_h - pad_y * 2.0).max(14.0);
        let (measured_w, measured_h) = self.measure_wrapped_text_box(
            tip,
            HUD_TOOLTIP_FONT_PX,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            locale,
            max_text_w,
            max_text_h,
        );
        let min_pill_w = 64.0_f32.min(max_pill_w);
        // Add 2px horizontal breathing room before ceiling so subpixel DirectWrite rounding
        // never triggers an unexpected extra wrap inside `text_rect`.
        let tip_w = ((measured_w + 2.0).ceil() + pad_x * 2.0).clamp(min_pill_w, max_pill_w);
        let tip_h = (measured_h.ceil() + pad_y * 2.0).max(26.0).min(max_pill_h);

        let max_x = (canvas_w - tip_w - 8.0).max(8.0);
        let max_y = (canvas_h - tip_h - 8.0).max(8.0);
        let (tx, ty) = if is_popover_item {
            let x = (anchor.x + (anchor.width - tip_w) * 0.5).clamp(8.0, max_x);
            let y = if anchor.y >= tip_h + 12.0 {
                anchor.y - tip_h - 6.0
            } else {
                anchor.y + anchor.height + 6.0
            }
            .clamp(8.0, max_y);
            (x, y)
        } else if vertical_layout {
            let rx = bar.x + bar.width + 8.0;
            let x = if rx + tip_w <= canvas_w - 8.0 {
                rx
            } else {
                bar.x - 8.0 - tip_w
            }
            .clamp(8.0, max_x);
            let y = (anchor.y + (anchor.height - tip_h) * 0.5).clamp(8.0, max_y);
            (x, y)
        } else {
            let x = (anchor.x + (anchor.width - tip_w) * 0.5).clamp(8.0, max_x);
            let y = if bar.y >= tip_h + 16.0 {
                bar.y - 8.0 - tip_h
            } else {
                bar.y + bar.height + 8.0
            }
            .clamp(8.0, max_y);
            (x, y)
        };

        let pill_w = tip_w.ceil().min((canvas_w - 16.0).max(min_pill_w));
        let pill_h = tip_h.ceil().min(max_pill_h);
        let pill_rect = RectF {
            x: tx.round().clamp(8.0, (canvas_w - pill_w - 8.0).max(8.0)),
            y: ty.round().clamp(8.0, (canvas_h - pill_h - 8.0).max(8.0)),
            width: pill_w,
            height: pill_h,
        };
        let text_rect = RectF {
            x: pill_rect.x + pad_x,
            y: pill_rect.y + pad_y,
            width: (pill_rect.width - pad_x * 2.0).max(16.0),
            height: (pill_rect.height - pad_y * 2.0).max(14.0),
        };
        HudTooltipLayout {
            pill_rect,
            text_rect,
            max_pill_w,
            measured_w,
            measured_h,
        }
    }
}

#[cfg(test)]
mod tooltip_wrap_tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn assert_tooltip_unclipped(
        gpu: &ZeroCopyGpuPipeline,
        tip: &str,
        locale: &str,
        canvas_w: f32,
        canvas_h: f32,
        bar: RectF,
        anchor: RectF,
        vertical: bool,
        expect_multiline: bool,
    ) {
        let lay = gpu.compute_hud_tooltip_layout(
            tip,
            locale,
            canvas_w,
            canvas_h,
            bar,
            anchor,
            vertical,
            false,
        );
        assert!(
            lay.pill_rect.x >= 8.0,
            "[{locale} v={vertical}] left overflow: {:?}",
            lay.pill_rect
        );
        assert!(
            lay.pill_rect.x + lay.pill_rect.width <= canvas_w - 8.0 + 0.5,
            "[{locale} v={vertical}] right overflow: {:?} (canvas_w={canvas_w})",
            lay.pill_rect
        );
        assert!(
            lay.pill_rect.y >= 8.0,
            "[{locale} v={vertical}] top overflow: {:?}",
            lay.pill_rect
        );
        assert!(
            lay.pill_rect.y + lay.pill_rect.height <= canvas_h - 8.0 + 0.5,
            "[{locale} v={vertical}] bottom overflow: {:?} (canvas_h={canvas_h})",
            lay.pill_rect
        );
        assert!(
            lay.pill_rect.width <= lay.max_pill_w + 1.0,
            "[{locale} v={vertical}] exceeded max_pill_w {}: {:?}",
            lay.max_pill_w,
            lay.pill_rect
        );
        if expect_multiline {
            assert!(
                lay.pill_rect.height > 26.0,
                "[{locale} v={vertical}] expected wrapped height > 26px for {:?}, got {:?}",
                tip,
                lay.pill_rect
            );
        }
        // Re-measure inside the final padded `text_rect` to prove zero horizontal or vertical clipping!
        let (final_w, final_h) = gpu.measure_wrapped_text_box(
            tip,
            HUD_TOOLTIP_FONT_PX,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            locale,
            lay.text_rect.width,
            canvas_h,
        );
        assert!(
            final_w <= lay.text_rect.width + 0.5,
            "[{locale} v={vertical}] text width {final_w} clipped inside text_rect.width {}",
            lay.text_rect.width
        );
        assert!(
            final_h <= lay.text_rect.height + 0.5,
            "[{locale} v={vertical}] text height {final_h} clipped inside text_rect.height {}",
            lay.text_rect.height
        );
    }

    #[test]
    fn hud_tooltips_wrap_without_clipping_in_fr_en_fa_horizontal_and_vertical() {
        let gpu = ZeroCopyGpuPipeline::new().expect("ZeroCopyGpuPipeline::new");
        let canvas_w = 906.0;
        let canvas_h = 694.0;
        let h_bar = RectF {
            x: 120.0,
            y: 620.0,
            width: 666.0,
            height: 54.0,
        };
        let v_bar_left = RectF {
            x: 16.0,
            y: 60.0,
            width: 54.0,
            height: 540.0,
        };
        let v_bar_right = RectF {
            x: 836.0,
            y: 60.0,
            width: 54.0,
            height: 540.0,
        };

        let long_cases = [
            (
                "fr",
                "Curseur éditable : enregistré séparément, pour changer son style et utiliser le zoom automatique dans l'éditeur",
                true,
            ),
            (
                "fr",
                "Masquer la barre. Réaffichez-la depuis l'icône de la zone de notification.",
                true,
            ),
            (
                "fr",
                "Ouvrir le Studio : l'éditeur de vos enregistrements",
                false,
            ),
            (
                "en",
                "Editable cursor: recorded separately, so you can restyle it and auto-zoom in the editor",
                true,
            ),
            (
                "fa",
                "نشانگر جداگانه ضبط می‌شود و در ویرایشگر می‌توانید ظاهرش را عوض کنید یا بزرگ‌نمایی خودکار داشته باشید",
                true,
            ),
            (
                "fa",
                "نوار ضبط را پنهان کنید. برای نمایش دوباره، از آیکون برنامه در ناحیهٔ اعلان‌ها استفاده کنید.",
                true,
            ),
        ];

        for (locale, tip, expect_multi_h) in long_cases {
            // Horizontal bar — test left edge, center, and right edge button anchors
            for ax in [124.0_f32, 430.0, 750.0] {
                let anchor = RectF {
                    x: ax,
                    y: h_bar.y + 8.0,
                    width: 34.0,
                    height: 34.0,
                };
                assert_tooltip_unclipped(
                    &gpu,
                    tip,
                    locale,
                    canvas_w,
                    canvas_h,
                    h_bar,
                    anchor,
                    false,
                    expect_multi_h,
                );
            }
            // Horizontal bar near top edge -> flips below bar and stays inside [8, canvas_h - 8]
            let top_bar = RectF {
                x: 120.0,
                y: 12.0,
                width: 666.0,
                height: 54.0,
            };
            assert_tooltip_unclipped(
                &gpu,
                tip,
                locale,
                canvas_w,
                canvas_h,
                top_bar,
                RectF {
                    x: 420.0,
                    y: 20.0,
                    width: 34.0,
                    height: 34.0,
                },
                false,
                expect_multi_h,
            );
            // Vertical bar on left & right sides (bottom-most and top-most buttons)
            for (v_bar, ay) in [
                (v_bar_left, 68.0_f32),
                (v_bar_left, 560.0),
                (v_bar_right, 68.0),
                (v_bar_right, 560.0),
            ] {
                let anchor = RectF {
                    x: v_bar.x + 8.0,
                    y: ay,
                    width: 36.0,
                    height: 36.0,
                };
                assert_tooltip_unclipped(
                    &gpu,
                    tip,
                    locale,
                    canvas_w,
                    canvas_h,
                    v_bar,
                    anchor,
                    true,
                    expect_multi_h,
                );
            }
        }
    }
}
