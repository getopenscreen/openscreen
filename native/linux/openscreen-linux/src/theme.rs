//! Design tokens directly re-exported from `openscreen_app::theme` (`design/tokens/v4.css`),
//! pure-native Linux / Libadwaita 1.5 [`DesignProfile`] CSS generation (100% GTK 4.14-safe:
//! zero `--*` CSS custom properties, zero `color-mix()`, zero compositor blur hacks),
//! and live `adw::StyleManager` theme + `notify::high-contrast` synchronization.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use gtk4::gdk;
use libadwaita as adw;
use openscreen_app::lucide_data::VectorIcon;
pub use openscreen_app::theme::{
    concentric_inner, design_profile_for, AccessibilityPrefs, CornerRadiusScale, DesignPlatform,
    DesignProfile, InkPolarity, PillWeight, RgbaColor, SurfaceMaterial, ThemeMode, ThemeTokens,
    TintedGlassSpec, BRAND,
};

use crate::icons::lucide_image;

/// Static SVG paint for Lucide icons. Checked against the shared theme below.
pub const BRAND_HEX: &str = "#009c65";

pub fn set_brand_source(cr: &gtk4::cairo::Context, alpha: f64) {
    let (r, g, b, _) = BRAND.to_cairo_tuple();
    cr.set_source_rgba(r, g, b, alpha);
}

/// Shared by the trim dialog and the media arrangement strip.
pub fn set_clip_gradient(gradient: &gtk4::cairo::LinearGradient) {
    let mode = ACTIVE_THEME_MODE.with(Cell::get);
    let (r, g, b, _) = mode.clip_highlight().to_cairo_tuple();
    gradient.add_color_stop_rgb(0.0, r, g, b);
    let (r, g, b, _) = BRAND.to_cairo_tuple();
    gradient.add_color_stop_rgb(1.0, r, g, b);
}

/// Marker CSS class for widgets whose pointer cursor is managed dynamically via
/// `EventControllerMotion` (timeline canvas, crop canvases, transcript gutter/text, stage).
pub const CUSTOM_CURSOR_CLASS: &str = "os-custom-cursor";
const MANAGED_POINTER_CLASS: &str = "os-cursor-pointer";
const MANAGED_TEXT_CLASS: &str = "os-cursor-text";
const MANAGED_RESIZE_CLASS: &str = "os-cursor-resize";

thread_local! {
    static ACTIVE_THEME_MODE: Cell<ThemeMode> = const { Cell::new(ThemeMode::Dark) };
    static HIGH_CONTRAST_WATCHER_ATTACHED: Cell<bool> = const { Cell::new(false) };
    static LIVE_THEME_CSS_PROVIDER: RefCell<Option<gtk4::CssProvider>> = const { RefCell::new(None) };
}

/// GTK4 / Cairo conversion helpers on `openscreen_app::theme::RgbaColor`.
pub trait RgbaColorGtkExt {
    fn to_css_rgba(self) -> String;
    fn to_cairo_tuple(self) -> (f64, f64, f64, f64);
}

impl RgbaColorGtkExt for RgbaColor {
    fn to_css_rgba(self) -> String {
        let r = (self.r * 255.0).round().clamp(0.0, 255.0) as u8;
        let g = (self.g * 255.0).round().clamp(0.0, 255.0) as u8;
        let b = (self.b * 255.0).round().clamp(0.0, 255.0) as u8;
        let a = self.a.clamp(0.0, 1.0);
        if (a - 1.0).abs() < 1e-4 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("rgba({r}, {g}, {b}, {a:.3})")
        }
    }

    fn to_cairo_tuple(self) -> (f64, f64, f64, f64) {
        (
            f64::from(self.r),
            f64::from(self.g),
            f64::from(self.b),
            f64::from(self.a),
        )
    }
}

/// Query Linux OS accessibility preferences via `adw::StyleManager::default().is_high_contrast()`.
/// Safe to call in headless unit tests before `gtk4::init()` / `adw::init()` (returns defaults).
pub fn current_accessibility_prefs() -> AccessibilityPrefs {
    let high_contrast = if gtk4::is_initialized_main_thread() && adw::is_initialized() {
        adw::StyleManager::default().is_high_contrast()
    } else {
        false
    };
    AccessibilityPrefs {
        reduce_transparency: false,
        high_contrast,
    }
}

/// Resolve the canonical Linux [`DesignProfile`] for `mode` and explicit `prefs`.
pub fn linux_design_profile(mode: ThemeMode, prefs: AccessibilityPrefs) -> DesignProfile {
    design_profile_for(DesignPlatform::Linux, mode == ThemeMode::Dark, prefs)
}

/// Resolve the live Linux [`DesignProfile`] using `adw::StyleManager::default().is_high_contrast()`.
pub fn current_linux_design_profile(mode: ThemeMode) -> DesignProfile {
    linux_design_profile(mode, current_accessibility_prefs())
}

/// Subscribe to live `notify::high-contrast` changes on `adw::StyleManager::default()`.
/// Returns `None` when called off the GTK main thread or before `adw::init()`.
pub fn connect_high_contrast_changed<F: Fn(AccessibilityPrefs) + 'static>(
    on_change: F,
) -> Option<gtk4::glib::SignalHandlerId> {
    if !gtk4::is_initialized_main_thread() || !adw::is_initialized() {
        return None;
    }
    let style_manager = adw::StyleManager::default();
    Some(
        style_manager.connect_notify_local(Some("high-contrast"), move |sm, _| {
            on_change(AccessibilityPrefs {
                reduce_transparency: false,
                high_contrast: sm.is_high_contrast(),
            });
        }),
    )
}

fn reload_live_theme_css(mode: ThemeMode, high_contrast: bool) {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let prefs = AccessibilityPrefs {
        reduce_transparency: false,
        high_contrast,
    };
    let profile = linux_design_profile(mode, prefs);
    let css_text = ThemeTokens::for_mode(mode).to_gtk_css_with_profile(&profile);

    LIVE_THEME_CSS_PROVIDER.with(|slot| {
        let mut guard = slot.borrow_mut();
        let provider = guard.get_or_insert_with(|| {
            let p = gtk4::CssProvider::new();
            gtk4::style_context_add_provider_for_display(
                &display,
                &p,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
            p
        });
        provider.load_from_string(&css_text);
    });
}

/// Ensure a single `notify::high-contrast` listener is attached on `adw::StyleManager::default()`
/// so GTK CSS updates live when GNOME / Ubuntu High Contrast is toggled.
pub fn ensure_high_contrast_theme_sync() {
    if !gtk4::is_initialized_main_thread() || !adw::is_initialized() {
        return;
    }
    let already_attached = HIGH_CONTRAST_WATCHER_ATTACHED.with(|flag| flag.replace(true));
    if already_attached {
        return;
    }
    let _ = connect_high_contrast_changed(|prefs| {
        let mode = ACTIVE_THEME_MODE.with(Cell::get);
        reload_live_theme_css(mode, prefs.high_contrast);
    });
}

/// GTK4 4.14-safe CSS stylesheet generator on `openscreen_app::theme::ThemeTokens`.
pub trait ThemeTokensGtkExt {
    fn to_gtk_css(&self) -> String;
    fn to_gtk_css_with_profile(&self, profile: &DesignProfile) -> String;
}

impl ThemeTokensGtkExt for ThemeTokens {
    fn to_gtk_css(&self) -> String {
        let profile = current_linux_design_profile(self.mode);
        self.to_gtk_css_with_profile(&profile)
    }

    fn to_gtk_css_with_profile(&self, profile: &DesignProfile) -> String {
        let opaque = profile.accessibility.prefers_opaque();
        let is_dark = self.mode == ThemeMode::Dark;
        let dark_ref = ThemeTokens::dark();

        // Pre-compute every color & alpha in Rust so the emitted stylesheet stays 100%
        // compatible with Ubuntu 24.04 LTS (GTK 4.14 / Libadwaita 1.5): no `--*`, no `color-mix()`.
        let bg = self.bg.to_css_rgba();
        let surface = self.surface.to_css_rgba();
        let surface_1 = self.surface_1.to_css_rgba();
        let surface_2 = self.surface_2.to_css_rgba();
        let surface_3 = self.surface_3.to_css_rgba();
        let surface_hi = self.surface_hi.to_css_rgba();
        let border = self.border.to_css_rgba();
        let border_soft = self.border_soft.to_css_rgba();
        let border_hi = self.border_hi.to_css_rgba();
        let shell_rule = self.shell_rule.to_css_rgba();
        let fg = self.fg.to_css_rgba();
        let fg_2 = self.fg_2.to_css_rgba();
        let fg_emph = self.fg_emphasis.to_css_rgba();
        let muted = self.muted.to_css_rgba();
        let brand = self.brand.to_css_rgba();
        let brand_lo = self.brand_lo.to_css_rgba();
        let brand_press = "#00734a";
        let accent_on = self.accent_on.to_css_rgba();
        let accent_soft = if opaque {
            self.brand.with_alpha(0.28).to_css_rgba()
        } else {
            self.accent_soft.to_css_rgba()
        };
        let accent_border = if opaque {
            brand.clone()
        } else {
            self.accent_border.to_css_rgba()
        };
        let danger = self.danger.to_css_rgba();
        let danger_soft = self.danger_soft.to_css_rgba();
        let warn = self.warn.to_css_rgba();
        let warn_soft = self.warn_soft.to_css_rgba();
        let ai_violet = self.ai_violet.to_css_rgba();
        let ai_violet_soft = self
            .ai_violet
            .with_alpha(if opaque { 0.28 } else { 0.14 })
            .to_css_rgba();
        let ai_violet_border = self
            .ai_violet
            .with_alpha(if opaque { 1.0 } else { 0.42 })
            .to_css_rgba();
        let playhead = self.playhead.to_css_rgba();

        // CornerRadiusScale::Linux (`12px` panels/popovers/modals, `16px` HUD `.osd`,
        // `6–8px` controls, `10px` clips, `6px` regions/tooltips, `9999px` badges).
        let radii = profile.radii;
        let r_panel = radii.panel.round() as i32;
        let r_popover = radii.popover.round() as i32;
        let r_hud_bar = radii.hud_bar.round() as i32;
        let r_hud_pad = radii.hud_pad.round() as i32;
        let r_hud_btn = radii.hud_button.round() as i32;
        let r_hud_capsule = concentric_inner(radii.hud_bar, 6.0, 4.0).round() as i32;
        let r_control = radii.control.round() as i32;
        let r_control_lg = (radii.control + 2.0).round() as i32;
        let r_rail_btn = concentric_inner(radii.panel, 4.0, radii.control).round() as i32;
        let r_mode_pill = (radii.control + 4.0).round() as i32;
        let r_mode_btn = concentric_inner(radii.control + 4.0, 3.0, radii.control).round() as i32;
        let r_clip = radii.timeline_clip.round() as i32;
        let r_tooltip = radii.tooltip.round() as i32;
        let r_badge = radii.badge.round() as i32;

        // Subtle tonal elevation on Libadwaita panels/popovers/modals (100% solid opaque).
        let panel_border_w = if opaque { "1.5px" } else { "1px" };
        let panel_border_color = if opaque { fg.as_str() } else { border.as_str() };
        let panel_shadow = if opaque {
            "none"
        } else if is_dark {
            "inset 0 1px 0 rgba(255, 255, 255, 0.06)"
        } else {
            "inset 0 1px 0 rgba(255, 255, 255, 0.72)"
        };
        let rule_w = if opaque { "1.5px" } else { "1px" };

        // GNOME `.osd` styling for floating HUD bar, camera bubble & overlay pills:
        // translucent `rgba(20, 24, 31, 0.900)` + top highlight gradient + specular rim;
        // 100% opaque solid with crisp 1.5px high-contrast border when High Contrast is enabled.
        let osd_bg = dark_ref
            .surface
            .with_alpha(if opaque { 1.0 } else { 0.90 })
            .to_css_rgba();
        let osd_bg_image = if opaque {
            "none"
        } else {
            "linear-gradient(180deg, rgba(255, 255, 255, 0.08) 0%, rgba(255, 255, 255, 0.00) 45%)"
        };
        let osd_border_w = if opaque { "1.5px" } else { "1px" };
        let osd_border_color = if opaque {
            "#ffffff"
        } else {
            "rgba(255, 255, 255, 0.14)"
        };
        let osd_shadow = if opaque {
            "none"
        } else {
            "0 10px 30px rgba(0, 0, 0, 0.45), inset 0 1px 0 rgba(255, 255, 255, 0.20)"
        };
        let hud_bar_shadow = "none";
        let timeline_border_top = if opaque {
            format!("{rule_w} solid {shell_rule}")
        } else {
            "none".to_string()
        };
        let scrollbar_thumb = if opaque {
            fg.clone()
        } else if is_dark {
            "rgba(255, 255, 255, 0.22)".to_string()
        } else {
            "rgba(15, 23, 42, 0.22)".to_string()
        };
        let scrollbar_thumb_hover = if opaque {
            brand.clone()
        } else if is_dark {
            "rgba(255, 255, 255, 0.36)".to_string()
        } else {
            "rgba(15, 23, 42, 0.36)".to_string()
        };
        let osd_badge_bg = dark_ref
            .surface
            .with_alpha(if opaque { 1.0 } else { 0.86 })
            .to_css_rgba();
        let osd_badge_shadow = if opaque {
            "none"
        } else {
            "inset 0 1px 0 rgba(255, 255, 255, 0.20)"
        };
        let osd_capsule_bg = dark_ref
            .surface_2
            .with_alpha(if opaque { 1.0 } else { 0.86 })
            .to_css_rgba();
        let osd_capsule_border = if opaque {
            "1.5px solid #cbd5e1"
        } else {
            "1px solid rgba(255, 255, 255, 0.10)"
        };
        let osd_popover_bg = dark_ref
            .surface_1
            .with_alpha(if opaque { 1.0 } else { 0.96 })
            .to_css_rgba();
        let osd_popover_shadow = "none";
        let scrim_bg = if opaque {
            "rgba(6, 8, 12, 0.88)"
        } else {
            "rgba(6, 8, 12, 0.72)"
        };
        let hud_brand = dark_ref.brand.to_css_rgba();
        let hud_brand_lo = dark_ref.brand_lo.to_css_rgba();
        let hud_brand_soft = dark_ref
            .brand
            .with_alpha(if opaque { 0.32 } else { 0.16 })
            .to_css_rgba();
        let hud_brand_border = dark_ref
            .brand
            .with_alpha(if opaque { 1.0 } else { 0.42 })
            .to_css_rgba();
        let hud_rec_bg = dark_ref
            .danger
            .with_alpha(if opaque { 0.30 } else { 0.16 })
            .to_css_rgba();
        let hud_rec_hover_bg = dark_ref
            .danger
            .with_alpha(if opaque { 0.42 } else { 0.26 })
            .to_css_rgba();
        let hud_rec_press_bg = dark_ref
            .danger
            .with_alpha(if opaque { 0.52 } else { 0.36 })
            .to_css_rgba();
        let hud_rec_border = dark_ref
            .danger
            .with_alpha(if opaque { 1.0 } else { 0.30 })
            .to_css_rgba();
        let rec_start_shadow = if opaque {
            "none"
        } else {
            "0 6px 20px rgba(0, 156, 101, 0.24)"
        };
        let pill_active_bg = self
            .brand
            .with_alpha(if opaque { 0.34 } else { 0.22 })
            .to_css_rgba();
        let pill_active_border = self
            .brand
            .with_alpha(if opaque { 1.0 } else { 0.68 })
            .to_css_rgba();

        format!(
            r#"
@define-color accent_bg_color {brand};
@define-color accent_color {brand};
@define-color accent_fg_color {accent_on};
@define-color window_bg_color {bg};
@define-color window_fg_color {fg};
@define-color card_bg_color {surface};
@define-color card_fg_color {fg};
@define-color dialog_bg_color {surface};
@define-color dialog_fg_color {fg};

window.openscreen-root {{
    background-color: {bg};
    color: {fg};
}}
.openscreen-root {{
    background-color: {bg};
    color: {fg};
}}
tooltip,
tooltip.background {{
    border-radius: {r_tooltip}px;
}}
popover > contents {{
    background-color: {surface};
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_popover}px;
    box-shadow: {panel_shadow};
    color: {fg};
}}
popover > contents button.flat {{
    color: {fg};
    border-radius: {r_control}px;
}}
popover > contents button.flat:hover {{
    background-color: {surface_2};
    color: {fg_emph};
}}
popover > contents button.flat:active {{
    background-color: {surface_3};
    color: {fg_emph};
    opacity: 0.88;
}}
popover.openscreen-hud-popover > contents {{
    background-color: {osd_popover_bg};
    border: {osd_border_w} solid {osd_border_color};
    border-radius: {r_popover}px;
    box-shadow: {osd_popover_shadow};
    color: #e6e9ef;
    padding: 0;
}}
popover.openscreen-hud-popover .openscreen-popover-surface {{
    background-color: transparent;
    background-image: none;
    border: none;
    border-radius: 0;
    box-shadow: none;
    color: #e6e9ef;
    padding: 12px;
}}
.openscreen-header {{
    background-color: {bg};
    border-bottom: {rule_w} solid {shell_rule};
    color: {fg};
    min-height: 58px;
    padding: 0 12px;
}}
.openscreen-header headerbar {{
    background-color: {bg};
    box-shadow: none;
    border-bottom: {rule_w} solid {shell_rule};
    min-height: 58px;
    padding: 0 8px;
}}
.openscreen-header button.flat,
.openscreen-header button.toggle.flat,
.openscreen-header menubutton.flat > button.toggle {{
    background-color: transparent;
    background-image: none;
    border: none;
    border-radius: {r_control}px;
    box-shadow: none;
    min-height: 32px;
    padding: 4px 8px;
    color: {fg};
}}
.openscreen-header button.flat:hover,
.openscreen-header button.toggle.flat:hover,
.openscreen-header menubutton.flat > button.toggle:hover {{
    background-color: {surface_2};
}}
.openscreen-header button.flat:active,
.openscreen-header button.toggle.flat:active,
.openscreen-header menubutton.flat > button.toggle:active {{
    background-color: {surface_3};
    opacity: 0.88;
}}
.openscreen-header button.openscreen-export-btn {{
    background-color: {brand};
    background-image: none;
    box-shadow: none;
    color: {accent_on};
    border: none;
    border-radius: {r_control_lg}px;
    font-weight: 700;
    font-size: 13px;
    padding: 4px 12px;
    min-height: 30px;
}}
.openscreen-header button.openscreen-export-btn:hover {{
    background-color: {brand_lo};
}}
.openscreen-header button.openscreen-export-btn:active {{
    background-color: {brand_press};
    opacity: 0.90;
}}
.openscreen-header.openscreen-header-compact headerbar {{
    padding: 0 4px;
}}
.openscreen-header.openscreen-header-compact button.flat,
.openscreen-header.openscreen-header-compact button.toggle.flat,
.openscreen-header.openscreen-header-compact menubutton.flat > button.toggle {{
    padding: 3px 5px;
}}
.openscreen-header.openscreen-header-compact button.openscreen-export-btn {{
    padding: 4px 8px;
}}
.openscreen-header.openscreen-header-compact .openscreen-title-btn {{
    padding: 3px 5px;
}}
.openscreen-update-btn {{
    background-color: #2563eb;
    background-image: none;
    box-shadow: none;
    color: #ffffff;
    border: none;
    border-radius: {r_control_lg}px;
    font-weight: 600;
    font-size: 12.5px;
    padding: 4px 11px;
    min-height: 32px;
}}
.openscreen-update-btn:hover {{
    background-color: #1d4ed8;
}}
.openscreen-update-btn:active {{
    background-color: #1e40af;
    opacity: 0.90;
}}
.openscreen-header button.openscreen-export-btn:disabled,
.openscreen-export-btn:disabled {{
    opacity: 0.42;
}}
.openscreen-title-btn {{
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    border: 1px solid transparent;
    border-radius: {r_control}px;
    padding: 3px 8px;
    min-height: 28px;
    color: {fg};
}}
.openscreen-title-btn:hover {{
    background-color: {surface_2};
    border-color: {panel_border_color};
}}
.openscreen-title-btn:active {{
    background-color: {surface_3};
    border-color: {border_hi};
    opacity: 0.88;
}}
.openscreen-danger-btn {{
    background-color: {danger_soft};
    background-image: none;
    box-shadow: none;
    border: {panel_border_w} solid {danger};
    border-radius: {r_control_lg}px;
    color: {danger};
    font-size: 12px;
    font-weight: 600;
    padding: 6px 12px;
    min-height: 32px;
}}
.openscreen-danger-btn:hover {{
    background-color: {danger};
    color: #ffffff;
}}
.openscreen-danger-btn:active {{
    background-color: {danger};
    color: #ffffff;
    opacity: 0.84;
}}
.openscreen-header-sep {{
    background-color: {border};
    min-width: 1px;
    min-height: 20px;
    margin: 0 4px;
}}
.openscreen-saved-dot {{
    background-color: {brand};
    border-radius: {r_badge}px;
    min-width: 7px;
    min-height: 7px;
    margin-left: 6px;
}}
.openscreen-saved-dot-warn {{
    background-color: {warn};
    border-radius: {r_badge}px;
    min-width: 7px;
    min-height: 7px;
    margin-left: 6px;
}}
.openscreen-mode-pill {{
    background-color: {surface};
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_mode_pill}px;
    padding: 3px;
}}
headerbar .openscreen-mode-pill button.toggle,
.openscreen-panel .openscreen-mode-pill button.toggle,
.openscreen-mode-pill button.toggle {{
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    border: none;
    border-radius: {r_mode_btn}px;
    color: {muted};
    font-weight: 500;
    font-size: 13px;
    padding: 3px 16px;
    min-height: 28px;
    min-width: 56px;
}}
headerbar .openscreen-mode-pill button.toggle:checked,
.openscreen-panel .openscreen-mode-pill button.toggle:checked,
.openscreen-mode-pill button.toggle:checked {{
    background-color: {surface_2};
    background-image: none;
    box-shadow: none;
    color: {fg_emph};
    font-weight: 600;
}}
headerbar .openscreen-mode-pill button.toggle:active,
.openscreen-panel .openscreen-mode-pill button.toggle:active,
.openscreen-mode-pill button.toggle:active {{
    background-color: {surface_3};
    color: {fg_emph};
    opacity: 0.88;
}}
.openscreen-panel .openscreen-mode-pill button.toggle {{
    padding: 3px 6px;
    min-width: 0;
    min-height: 26px;
    font-size: 12px;
}}
.openscreen-modal-scrim {{
    background-color: {scrim_bg};
}}
.openscreen-seg-btn {{
    background-color: {surface_1};
    background-image: none;
    box-shadow: none;
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_control_lg}px;
    color: {fg_2};
    font-size: 12px;
    font-weight: 500;
    padding: 5px 8px;
    min-height: 30px;
}}
.openscreen-seg-btn-tight {{
    padding: 5px 4px;
    min-width: 0;
}}
.openscreen-seg-btn:hover {{
    background-color: {surface_2};
    color: {fg_emph};
}}
.openscreen-seg-btn:active {{
    background-color: {surface_3};
    color: {fg_emph};
    opacity: 0.88;
}}
.openscreen-seg-btn:checked,
.openscreen-seg-btn.active {{
    background-color: {accent_soft};
    border: {panel_border_w} solid {brand};
    color: {fg_emph};
    font-weight: 600;
}}
.openscreen-seg-pill {{
    background-color: {surface_1};
    background-image: none;
    box-shadow: none;
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_control_lg}px;
    color: {muted};
    font-size: 12px;
    font-weight: 500;
    padding: 4px 10px;
    min-height: 26px;
}}
.openscreen-seg-pill:checked {{
    background-color: {accent_soft};
    border: {panel_border_w} solid {accent_border};
    color: {fg_emph};
    font-weight: 600;
}}
.openscreen-modal-card {{
    background-color: {surface};
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_popover}px;
    box-shadow: {panel_shadow};
    color: {fg};
}}
.openscreen-wallpaper-thumb {{
    background: transparent;
    background-image: none;
    box-shadow: none;
    border: 1px solid {border_soft};
    border-radius: {r_control}px;
    padding: 0;
    margin: 0;
    min-width: 24px;
    min-height: 18px;
}}
.openscreen-wallpaper-thumb-active {{
    border: 2px solid {brand};
}}
.openscreen-dashed-btn {{
    background: transparent;
    border: 1px dashed {border_hi};
    border-radius: {r_panel}px;
    color: {fg_2};
    padding: 14px;
    min-height: 46px;
}}
.openscreen-dashed-btn:hover {{
    background-color: {surface_1};
    border-color: {brand};
}}
.openscreen-dashed-btn:active {{
    background-color: {surface_2};
    border-color: {brand};
    opacity: 0.88;
}}
.openscreen-rec-preview {{
    background: linear-gradient(135deg, #1a1c22 0%, #0e0f14 100%);
    border: {osd_border_w} solid {osd_border_color};
    border-radius: {r_panel}px;
    color: #f5f7fa;
    box-shadow: 0 24px 56px rgba(0, 0, 0, 0.55), 0 8px 20px rgba(0, 0, 0, 0.35);
}}
.openscreen-rec-preview-title {{
    color: rgba(255, 255, 255, 0.88);
    font-size: 13.5px;
    font-weight: 600;
}}
.openscreen-rec-preview-hint {{
    color: rgba(255, 255, 255, 0.56);
    font-size: 12.5px;
    font-weight: 400;
}}
.openscreen-rec-panel {{
    background-color: {surface_1};
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_panel}px;
    box-shadow: {panel_shadow};
    color: {fg};
}}
.openscreen-rec-badge,
.osd.openscreen-rec-badge {{
    background-color: {osd_badge_bg};
    background-image: {osd_bg_image};
    border: {osd_border_w} solid {osd_border_color};
    border-radius: {r_badge}px;
    box-shadow: {osd_badge_shadow};
    padding: 5px 12px;
    font-size: 12px;
    font-weight: 500;
    color: #f5f7fa;
}}
.openscreen-rec-toggle {{
    background-color: {surface_2};
    background-image: none;
    box-shadow: none;
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_control_lg}px;
    color: {muted};
    font-size: 12px;
    font-weight: 600;
    padding: 4px 12px;
    min-width: 48px;
    min-height: 30px;
}}
.openscreen-rec-toggle:hover {{
    border-color: {border_hi};
    color: {fg_emph};
}}
.openscreen-rec-toggle:active {{
    background-color: {surface_3};
    border-color: {border_hi};
    opacity: 0.88;
}}
.openscreen-rec-toggle:checked {{
    background-color: {accent_soft};
    border: {panel_border_w} solid {accent_border};
    color: {fg_emph};
}}
.openscreen-rec-picker-btn {{
    background-color: {surface_2};
    background-image: none;
    box-shadow: none;
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_control_lg}px;
    color: {fg};
    font-size: 12.5px;
    font-weight: 500;
    padding: 4px 10px;
    min-height: 30px;
}}
.openscreen-rec-picker-btn:hover {{
    border-color: {border_hi};
    background-color: {surface_3};
}}
.openscreen-rec-picker-btn:active {{
    background-color: {surface_3};
    border-color: {border_hi};
    opacity: 0.86;
}}
.openscreen-rec-cancel-btn {{
    background-color: {surface_1};
    background-image: none;
    box-shadow: none;
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_panel}px;
    color: {fg_2};
    font-size: 13.5px;
    font-weight: 500;
    padding: 0 18px;
    min-height: 44px;
}}
.openscreen-rec-cancel-btn:hover {{
    background-color: {surface_2};
    border-color: {border_hi};
    color: {fg_emph};
}}
.openscreen-rec-cancel-btn:active {{
    background-color: {surface_3};
    border-color: {border_hi};
    color: {fg_emph};
    opacity: 0.88;
}}
.openscreen-rec-start-btn {{
    background-color: {brand};
    background-image: none;
    box-shadow: {rec_start_shadow};
    color: {accent_on};
    border: none;
    border-radius: {r_panel}px;
    font-weight: 700;
    font-size: 14px;
    padding: 0 22px;
    min-width: 176px;
    min-height: 48px;
}}
.openscreen-rec-start-btn:hover {{
    background-color: {brand_lo};
}}
.openscreen-rec-start-btn:active {{
    background-color: {brand_press};
    opacity: 0.90;
}}
.openscreen-rec-start-dot {{
    background-color: #ffffff;
    border-radius: {r_badge}px;
    min-width: 9px;
    min-height: 9px;
}}
.openscreen-media-thumb {{
    background: linear-gradient(135deg, #fb7185 0%, #fb923c 100%);
    border-radius: {r_clip}px {r_clip}px 0 0;
    min-height: 92px;
}}
scale trough {{
    background-color: {surface_3};
    border-radius: {r_badge}px;
    min-height: 4px;
}}
scale highlight {{
    background-color: {brand};
    border-radius: {r_badge}px;
    min-height: 4px;
}}
scale slider {{
    background-color: #ffffff;
    border: none;
    border-radius: {r_badge}px;
    min-width: 14px;
    min-height: 14px;
    margin: -5px;
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.45);
}}
switch {{
    min-width: 40px;
    min-height: 22px;
}}
switch:checked {{
    background-color: {brand};
}}
.openscreen-panel {{
    background-color: {surface};
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_panel}px;
    box-shadow: {panel_shadow};
    color: {fg};
}}
.openscreen-card {{
    background-color: {surface_1};
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_control_lg}px;
    padding: 10px 12px;
    color: {fg};
}}
.openscreen-card:hover {{
    border-color: {border_hi};
    background-color: {surface_2};
}}
.openscreen-card:active {{
    border-color: {border_hi};
    background-color: {surface_3};
    opacity: 0.90;
}}
.openscreen-card-active {{
    background-color: {accent_soft};
    border: {panel_border_w} solid {accent_border};
    border-radius: {r_control_lg}px;
    padding: 10px 12px;
    color: {fg_emph};
}}
.openscreen-card-featured {{
    background-color: {surface_1};
    border: 1.5px solid {accent_border};
    border-radius: {r_control_lg}px;
    padding: 11px 12px;
    color: {fg};
}}
.openscreen-card-warn {{
    background-color: {warn_soft};
    border: {panel_border_w} solid {warn};
    border-radius: {r_control_lg}px;
    padding: 10px 12px;
    color: {fg};
}}
.openscreen-card-danger {{
    background-color: {danger_soft};
    border: 1.5px solid {danger};
    border-radius: {r_control_lg}px;
    padding: 10px 12px;
    color: {fg};
}}
.openscreen-card-ai {{
    background-color: {ai_violet_soft};
    border: {panel_border_w} solid {ai_violet_border};
    border-radius: {r_control_lg}px;
    padding: 9px 11px;
    color: {fg};
}}
.openscreen-plan-box {{
    background-color: {ai_violet_soft};
    border: {panel_border_w} solid {ai_violet_border};
    border-radius: {r_control}px;
    padding: 8px 10px;
    color: {fg_2};
}}
.openscreen-rail {{
    background-color: {surface};
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_panel}px;
    box-shadow: {panel_shadow};
    padding: 6px 4px;
}}
.openscreen-rail button.toggle {{
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    border: 1px solid transparent;
    border-radius: {r_rail_btn}px;
    min-width: 38px;
    min-height: 38px;
    padding: 0;
    color: {muted};
}}
.openscreen-rail button.toggle:hover {{
    background-color: {surface_2};
    color: {fg_emph};
}}
.openscreen-rail button.toggle:active {{
    background-color: {surface_3};
    color: {fg_emph};
    opacity: 0.88;
}}
.openscreen-rail button.toggle:checked {{
    background-color: {accent_soft};
    border-color: {accent_border};
    color: {fg_emph};
}}
.openscreen-stage {{
    background-color: {bg};
    background-image: none;
}}
.openscreen-timeline {{
    background-color: {surface};
    background-image: none;
    border-top: {timeline_border_top};
}}
.openscreen-export-btn {{
    background-color: {brand};
    background-image: none;
    box-shadow: none;
    color: {accent_on};
    border: none;
    border-radius: {r_control_lg}px;
    font-weight: 700;
    font-size: 13px;
    padding: 6px 14px;
    min-height: 32px;
}}
.openscreen-export-btn:hover {{
    background-color: {brand_lo};
}}
.openscreen-export-btn:active {{
    background-color: {brand_press};
    opacity: 0.90;
}}
.openscreen-badge-accent {{
    background-color: {accent_soft};
    color: {fg_emph};
    border: {panel_border_w} solid {accent_border};
    border-radius: {r_badge}px;
    font-weight: 600;
    font-size: 11px;
    padding: 2px 8px;
}}
.openscreen-badge-saved {{
    background-color: {surface_2};
    color: {fg_2};
    border: {panel_border_w} solid {border_hi};
    border-radius: {r_badge}px;
    font-weight: 500;
    font-size: 11px;
    padding: 2px 8px;
}}
.openscreen-badge-warn {{
    background-color: {warn_soft};
    color: {warn};
    border: {panel_border_w} solid {warn};
    border-radius: {r_badge}px;
    font-weight: 600;
    font-size: 11px;
    padding: 2px 8px;
}}
.openscreen-badge-paid {{
    background-color: {warn_soft};
    color: {warn};
    border: {panel_border_w} solid {warn};
    border-radius: {r_badge}px;
    font-weight: 700;
    font-size: 11px;
    padding: 2px 8px;
}}
.openscreen-badge-danger {{
    background-color: {danger_soft};
    color: {danger};
    border: {panel_border_w} solid {danger};
    border-radius: {r_badge}px;
    font-weight: 700;
    font-size: 11px;
    padding: 2px 8px;
}}
.openscreen-badge-ai {{
    background-color: {ai_violet_soft};
    color: {ai_violet};
    border: {panel_border_w} solid {ai_violet_border};
    border-radius: {r_badge}px;
    font-weight: 600;
    font-size: 11px;
    padding: 2px 8px;
}}
.openscreen-badge-muted {{
    background-color: {surface_2};
    color: {muted};
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_badge}px;
    font-size: 11px;
    padding: 2px 8px;
}}
.openscreen-keycap {{
    background-color: {surface_2};
    border: {panel_border_w} solid {border_hi};
    border-radius: {r_control}px;
    color: {fg_2};
    font-family: monospace;
    font-size: 12px;
    padding: 3px 10px;
}}
.openscreen-playhead-accent {{
    color: {playhead};
}}
/* Floating Recording HUD & Camera Bubble: GNOME/Libadwaita `.osd` translucent pill (opaque in High Contrast) */
window.openscreen-hud-window {{
    background-color: transparent;
    box-shadow: none;
}}
window.openscreen-countdown-window,
window.openscreen-countdown-window.background,
window.openscreen-countdown-window.maximized,
window.openscreen-countdown-window.tiled-top,
window.openscreen-countdown-window.tiled-left,
window.openscreen-countdown-window.tiled-right,
window.openscreen-countdown-window.tiled-bottom,
window.openscreen-countdown-window.fullscreen,
window.openscreen-countdown-window.csd,
window.openscreen-countdown-window.solid-csd,
window.openscreen-countdown-window overlay,
window.openscreen-countdown-window drawingarea {{
    background: transparent;
    background-color: transparent;
    background-image: none;
    border: none;
    outline: none;
    box-shadow: none;
}}
window.openscreen-hud-panel {{
    background-color: {osd_popover_bg};
    color: #e6e9ef;
    box-shadow: none;
}}
.openscreen-hud-bar,
.osd.openscreen-hud-bar {{
    background-color: {osd_bg};
    background-image: {osd_bg_image};
    border: {osd_border_w} solid {osd_border_color};
    border-radius: {r_hud_bar}px;
    padding: 6px {r_hud_pad}px;
    color: #f5f7fa;
    box-shadow: {hud_bar_shadow};
}}
/* Hyprland draws its own border and corner rounding around every floating window;
   draw the bar and settings panel square and flat inside the compositor's frame. */
.openscreen-hud-bar.openscreen-hud-framed,
.osd.openscreen-hud-bar.openscreen-hud-framed,
window.openscreen-hud-panel.openscreen-hud-framed,
popover.openscreen-hud-popover.openscreen-hud-framed > contents,
.openscreen-popover-surface.openscreen-hud-framed {{
    border-radius: 0;
    border: none;
    box-shadow: none;
}}
.openscreen-hud-bar-vertical,
.osd.openscreen-hud-bar-vertical {{
    padding: 5px 5px;
}}
.openscreen-hud-bar-vertical .openscreen-hud-btn,
.openscreen-hud-bar-vertical .openscreen-hud-btn > button.toggle,
.openscreen-hud-bar-vertical .openscreen-hud-pill-btn,
.openscreen-hud-bar-vertical .openscreen-hud-pill-btn > button.toggle {{
    min-width: 28px;
    min-height: 28px;
    padding: 0;
}}
.openscreen-hud-bar-vertical .openscreen-hud-cursor-active {{
    min-width: 30px;
    min-height: 30px;
}}
.openscreen-hud-bar-vertical .openscreen-record-btn {{
    min-width: 32px;
    min-height: 32px;
}}
.openscreen-hud-bar-vertical .openscreen-hud-divider-h {{
    margin: 1px 4px;
}}
.openscreen-hud-bar-vertical .openscreen-hud-capsule {{
    padding: 2px 2px;
}}
window.openscreen-camera-bubble,
window.osd.openscreen-camera-bubble,
.openscreen-camera-bubble {{
    background-color: {osd_bg};
    background-image: {osd_bg_image};
    border: {osd_border_w} solid {osd_border_color};
    border-radius: {r_panel}px;
    color: #f5f7fa;
    box-shadow: {osd_shadow};
}}
.openscreen-camera-bubble-inner {{
    border-radius: {r_panel}px;
}}
.openscreen-hud-capsule {{
    background-color: {osd_capsule_bg};
    border: {osd_capsule_border};
    border-radius: {r_hud_capsule}px;
    padding: 2px 3px;
}}
.openscreen-hud-divider {{
    background-color: rgba(255, 255, 255, 0.10);
    min-width: 1px;
    min-height: 20px;
    margin: 4px 2px;
}}
.openscreen-hud-divider-h {{
    background-color: rgba(255, 255, 255, 0.10);
    min-width: 20px;
    min-height: 1px;
    margin: 2px 4px;
}}
.openscreen-hud-btn,
.openscreen-hud-btn > button.toggle {{
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    border: 1px solid transparent;
    border-radius: {r_hud_btn}px;
    min-width: 32px;
    min-height: 32px;
    padding: 0;
    margin: 0;
    color: #828c99;
}}
.openscreen-hud-btn:hover,
.openscreen-hud-btn > button.toggle:hover {{
    background-color: rgba(255, 255, 255, 0.08);
    color: #f5f7fa;
}}
.openscreen-hud-btn:active,
.openscreen-hud-btn > button.toggle:active {{
    background-color: rgba(255, 255, 255, 0.16);
    color: #ffffff;
    opacity: 0.88;
}}
.openscreen-hud-btn:checked {{
    color: {hud_brand};
    background-color: {hud_brand_soft};
    border: {osd_border_w} solid {hud_brand_border};
}}
.openscreen-hud-pill-btn,
.openscreen-hud-pill-btn > button.toggle {{
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    border: none;
    border-radius: {r_hud_btn}px;
    min-width: 32px;
    min-height: 32px;
    padding: 0 7px;
    margin: 0;
    color: #d6dce6;
    font-size: 13px;
}}
.openscreen-hud-pill-btn:hover,
.openscreen-hud-pill-btn > button.toggle:hover {{
    background-color: rgba(255, 255, 255, 0.08);
    color: #ffffff;
}}
.openscreen-hud-pill-btn:active,
.openscreen-hud-pill-btn > button.toggle:active {{
    background-color: rgba(255, 255, 255, 0.16);
    color: #ffffff;
    opacity: 0.88;
}}
.openscreen-hud-cursor-active {{
    background-color: {hud_brand};
    background-image: none;
    box-shadow: none;
    color: #08090d;
    border: none;
    border-radius: {r_hud_btn}px;
    min-width: 34px;
    min-height: 34px;
    padding: 0;
}}
.openscreen-hud-cursor-active:hover {{
    background-color: {hud_brand_lo};
}}
.openscreen-hud-cursor-active:active {{
    background-color: {brand_press};
    opacity: 0.90;
}}
.openscreen-record-btn {{
    background-color: {hud_rec_bg};
    background-image: none;
    box-shadow: none;
    color: #ef4444;
    border: {osd_border_w} solid {hud_rec_border};
    border-radius: {r_badge}px;
    min-width: 36px;
    min-height: 36px;
    padding: 0;
    font-weight: 700;
}}
.openscreen-record-btn:hover {{
    background-color: {hud_rec_hover_bg};
}}
.openscreen-record-btn:active {{
    background-color: {hud_rec_press_bg};
    opacity: 0.88;
}}
.openscreen-record-btn-recording {{
    background-color: {danger_soft};
    color: {danger};
    border: {osd_border_w} solid {danger};
    border-radius: {r_badge}px;
    min-width: 78px;
    min-height: 34px;
    padding: 0 12px;
    font-weight: 700;
}}
.openscreen-record-btn-paused {{
    background-color: {warn_soft};
    color: {warn};
    border: {osd_border_w} solid {warn};
    border-radius: {r_badge}px;
    min-width: 78px;
    min-height: 34px;
    padding: 0 12px;
    font-weight: 700;
}}
.openscreen-hud-quit:hover {{
    background-color: {hud_rec_bg};
    color: #f87171;
}}
.openscreen-hud-quit:active {{
    background-color: {hud_rec_press_bg};
    color: #ffffff;
    opacity: 0.88;
}}
.openscreen-hud-marker-badge {{
    background-color: #f59e0b;
    color: #090b10;
    border-radius: 9999px;
    font-size: 9px;
    font-weight: 800;
    min-width: 14px;
    min-height: 14px;
    padding: 0 3px;
}}
.openscreen-hotkey-toast,
.osd.openscreen-hotkey-toast {{
    background-color: {osd_bg};
    background-image: {osd_bg_image};
    border: {osd_border_w} solid {osd_border_color};
    border-radius: 9999px;
    box-shadow: {osd_badge_shadow};
    color: #f5f7fa;
    padding: 7px 14px;
    font-weight: 600;
    font-size: 13px;
}}
.openscreen-hotkey-toast-dot {{
    min-width: 8px;
    min-height: 8px;
    border-radius: 9999px;
}}
.openscreen-hotkey-toast-dot-mint {{
    background-color: {hud_brand};
}}
.openscreen-hotkey-toast-dot-amber {{
    background-color: #fbbf24;
}}
.openscreen-hotkey-toast-dot-red {{
    background-color: #ef4444;
}}
.openscreen-hotkey-toast-dot-neutral {{
    background-color: #94a3b8;
}}
.openscreen-keystroke-live-pill,
.osd.openscreen-keystroke-live-pill {{
    background-color: rgba(14, 17, 23, 0.90);
    border: 1px solid rgba(255, 255, 255, 0.18);
    border-radius: 10px;
    box-shadow: {osd_badge_shadow};
    color: #f8fafc;
    padding: 6px 14px;
    font-size: 15px;
    font-weight: 700;
    letter-spacing: 0.3px;
}}
.openscreen-countdown-pill,
.osd.openscreen-countdown-pill {{
    background-color: transparent;
    background-image: none;
    border: none;
    border-radius: 0;
    box-shadow: none;
    color: #ffffff;
    font-size: 64px;
    font-weight: 800;
    padding: 0;
}}
.openscreen-popover-surface {{
    background-color: {osd_popover_bg};
    border: {osd_border_w} solid {osd_border_color};
    border-radius: {r_popover}px;
    box-shadow: {osd_popover_shadow};
    color: #e6e9ef;
    padding: 12px;
}}
.openscreen-vu-bar progress {{
    background-color: {brand};
    border-radius: 4px;
}}
.openscreen-vu-bar trough {{
    background-color: {surface_3};
    border-radius: 4px;
    min-height: 8px;
}}
.openscreen-muted {{
    color: {muted};
}}
.openscreen-overlay-badge,
.osd.openscreen-overlay-badge {{
    background-color: {osd_bg};
    background-image: {osd_bg_image};
    color: #ffffff;
    border: {osd_border_w} solid {brand};
    border-radius: {r_control_lg}px;
    box-shadow: {osd_badge_shadow};
    padding: 4px 8px;
}}
.openscreen-swatch {{
    border-radius: {r_control_lg}px;
    border: 1px solid {border_soft};
    min-width: 22px;
    min-height: 22px;
    padding: 0;
}}
.openscreen-swatch-active {{
    border: 2px solid {brand};
}}
.openscreen-timeline-toolbar {{
    background-color: {bg};
    background-image: none;
}}
.openscreen-timeline-btn {{
    background: transparent;
    background-image: none;
    box-shadow: none;
    border: none;
    border-radius: {r_control}px;
    color: {muted};
    min-width: 30px;
    min-height: 30px;
    padding: 0;
}}
.openscreen-timeline-btn:hover {{
    background-color: {surface_hi};
    color: {fg_emph};
}}
.openscreen-timeline-btn:active {{
    background-color: {surface_3};
    color: {fg_emph};
    opacity: 0.86;
}}
.openscreen-timeline-btn.active,
.openscreen-timeline-btn:checked {{
    background-color: {accent_soft};
}}
.openscreen-play-circle {{
    background-color: {fg_emph};
    background-image: none;
    box-shadow: none;
    color: {bg};
    border: none;
    border-radius: {r_badge}px;
    min-width: 34px;
    min-height: 34px;
    padding: 0;
}}
.openscreen-play-circle:hover {{
    opacity: 0.92;
}}
.openscreen-play-circle:active {{
    opacity: 0.80;
}}
.openscreen-timecode {{
    font-size: 13px;
    font-weight: 600;
    color: {fg_emph};
}}
.openscreen-timecode-btn {{
    background-color: transparent;
    background-image: none;
    border: none;
    border-radius: {r_control}px;
    box-shadow: none;
    padding: 2px 8px;
    min-height: 28px;
}}
.openscreen-timecode-btn:hover {{
    background-color: {surface_2};
}}
.openscreen-timecode-btn:active {{
    background-color: {surface_3};
    opacity: 0.88;
}}
.openscreen-help-btn,
.openscreen-help-btn > button.toggle {{
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    border: none;
    border-radius: {r_control}px;
    min-width: 24px;
    min-height: 24px;
    padding: 2px;
    color: {muted};
}}
.openscreen-help-btn:hover,
.openscreen-help-btn > button.toggle:hover {{
    background-color: {surface_2};
    color: {fg_emph};
}}
.openscreen-help-btn:active,
.openscreen-help-btn > button.toggle:active {{
    background-color: {surface_3};
    color: {fg_emph};
    opacity: 0.88;
}}
#transcript-writing,
#transcript-writing text,
#transcript-selection,
#transcript-selection text {{
    background: transparent;
}}

/* Our own line is the caret. GTK stops the arrow keys when it hides its caret. */
#transcript-writing {{
    caret-color: transparent;
}}
.openscreen-transcript-menu {{
    background-color: {surface_1};
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_control_lg}px;
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.35);
    padding: 3px 4px;
}}
.openscreen-transcript-menu button.openscreen-transcript-pill {{
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    border: 1px solid transparent;
    border-radius: {r_control}px;
    color: {fg_2};
    font-size: 12px;
    font-weight: 500;
    padding: 3px 8px;
    min-height: 26px;
}}
.openscreen-transcript-menu button.openscreen-transcript-pill:hover {{
    background-color: {surface_2};
    color: {fg_emph};
}}
.openscreen-transcript-menu button.openscreen-transcript-pill:active {{
    background-color: {surface_3};
    color: {fg_emph};
    opacity: 0.88;
}}
.openscreen-transcript-menu button.os-pill-active,
.openscreen-transcript-menu button.toggle.os-pill-active,
.openscreen-transcript-menu button.toggle:checked,
button.os-pill-active {{
    background-color: {pill_active_bg};
    background-image: none;
    box-shadow: none;
    border: {panel_border_w} solid {pill_active_border};
    border-radius: {r_control}px;
    color: {fg_emph};
    font-weight: 600;
}}
.openscreen-transcript-menu button.os-pill-active:hover,
.openscreen-transcript-menu button.toggle.os-pill-active:hover,
.openscreen-transcript-menu button.toggle:checked:hover {{
    background-color: {pill_active_bg};
    border-color: {brand};
    color: {fg_emph};
}}
progressbar.openscreen-export-progress trough {{
    background-color: {surface_3};
    border: none;
    border-radius: {r_badge}px;
    min-height: 8px;
}}
progressbar.openscreen-export-progress progress {{
    background-color: {brand};
    background-image: none;
    border: none;
    border-radius: {r_badge}px;
    min-height: 8px;
}}
.openscreen-export-done-card {{
    background-color: {accent_soft};
    border: {panel_border_w} solid {brand};
    border-radius: {r_panel}px;
    padding: 14px 16px;
    color: {fg};
}}
.openscreen-star-prompt-card {{
    background-color: {surface_1};
    border: {panel_border_w} solid {panel_border_color};
    border-radius: {r_control_lg}px;
    padding: 10px 12px;
    color: {fg_2};
}}
scrolledwindow > scrollbar.vertical,
scrolledwindow > scrollbar.vertical > range > trough {{
    background-color: transparent;
    background-image: none;
    border: none;
    box-shadow: none;
    margin: 0;
    padding: 0 2px;
    min-width: 6px;
}}
scrolledwindow > scrollbar.vertical > range > trough > slider {{
    background-color: {scrollbar_thumb};
    background-image: none;
    border: none;
    border-radius: {r_badge}px;
    min-width: 6px;
    min-height: 28px;
    margin: 2px 0;
}}
scrolledwindow > scrollbar.vertical > range > trough > slider:hover,
scrolledwindow > scrollbar.vertical > range > trough > slider:active {{
    background-color: {scrollbar_thumb_hover};
}}
paned.openscreen-split > separator {{
    background-color: transparent;
    background-image: none;
    border: none;
    box-shadow: none;
    min-width: 6px;
    min-height: 6px;
}}
paned.openscreen-split > separator:hover {{
    background-color: {accent_soft};
}}
"#
        )
    }
}

/// Apply the theme mode to `adw::StyleManager`, wire live `notify::high-contrast` CSS sync,
/// and return the corresponding `ThemeTokens`.
/// Must be called on the GTK main thread when a display is available.
pub fn apply_adwaita_theme(mode: ThemeMode) -> ThemeTokens {
    ACTIVE_THEME_MODE.with(|slot| slot.set(mode));
    let style_manager = adw::StyleManager::default();
    let scheme = match mode {
        ThemeMode::Dark => adw::ColorScheme::ForceDark,
        ThemeMode::Light => adw::ColorScheme::ForceLight,
    };
    style_manager.set_color_scheme(scheme);
    ensure_high_contrast_theme_sync();
    reload_live_theme_css(mode, style_manager.is_high_contrast());
    ThemeTokens::for_mode(mode)
}

/// Mark a widget whose cursor is driven dynamically (e.g. `EventControllerMotion`) so
/// [`apply_interactive_cursors`] will not overwrite its custom cursor.
pub fn mark_custom_cursor<W: IsA<gtk4::Widget>>(widget: &W) {
    widget.as_ref().add_css_class(CUSTOM_CURSOR_CLASS);
}

/// Set `"pointer"` (hand) cursor on a clickable widget when enabled and `"default"` when
/// insensitive, updating automatically whenever `notify::sensitive` fires.
///
/// GTK4 CSS does not support a `cursor:` property, so interactive cursors are enforced
/// in Rust via `WidgetExt::set_cursor_from_name`.
pub fn set_interactive_cursor<W: IsA<gtk4::Widget>>(widget: &W) {
    let w: &gtk4::Widget = widget.as_ref();
    w.set_cursor_from_name(Some(if w.is_sensitive() {
        "pointer"
    } else {
        "default"
    }));
    if !w.has_css_class(MANAGED_POINTER_CLASS) {
        w.add_css_class(MANAGED_POINTER_CLASS);
        w.connect_notify_local(Some("sensitive"), |target, _| {
            target.set_cursor_from_name(Some(if target.is_sensitive() {
                "pointer"
            } else {
                "default"
            }));
        });
    }
}

/// Set `"text"` (I-Beam) cursor on a text input widget when enabled and `"default"` when
/// insensitive, updating automatically on `notify::sensitive`.
pub fn set_text_cursor<W: IsA<gtk4::Widget>>(widget: &W) {
    let w: &gtk4::Widget = widget.as_ref();
    w.set_cursor_from_name(Some(if w.is_sensitive() { "text" } else { "default" }));
    if !w.has_css_class(MANAGED_TEXT_CLASS) {
        w.add_css_class(MANAGED_TEXT_CLASS);
        w.connect_notify_local(Some("sensitive"), |target, _| {
            target.set_cursor_from_name(Some(if target.is_sensitive() {
                "text"
            } else {
                "default"
            }));
        });
    }
}

/// Set a resize cursor (e.g. `"ew-resize"`, `"ns-resize"`, `"col-resize"`, `"row-resize"`)
/// on a divider or resize handle, falling back to `"default"` when insensitive.
pub fn set_resize_cursor<W: IsA<gtk4::Widget>>(widget: &W, cursor_name: &'static str) {
    let w: &gtk4::Widget = widget.as_ref();
    w.set_cursor_from_name(Some(if w.is_sensitive() {
        cursor_name
    } else {
        "default"
    }));
    if !w.has_css_class(MANAGED_RESIZE_CLASS) {
        w.add_css_class(MANAGED_RESIZE_CLASS);
        w.connect_notify_local(Some("sensitive"), move |target, _| {
            target.set_cursor_from_name(Some(if target.is_sensitive() {
                cursor_name
            } else {
                "default"
            }));
        });
    }
}

/// Explicitly set the standard `"default"` arrow cursor on non-interactive surfaces or popovers
/// (preventing cursor inheritance from a parent clickable widget such as a `MenuButton`).
pub fn set_default_cursor<W: IsA<gtk4::Widget>>(widget: &W) {
    widget.as_ref().set_cursor_from_name(Some("default"));
}

/// Configure a `gtk4::Paned`'s internal separator handle with `"col-resize"` (horizontal split)
/// or `"row-resize"` (vertical split).
pub fn set_paned_resize_cursor(paned: &gtk4::Paned) {
    let cursor_name = if paned.orientation() == gtk4::Orientation::Horizontal {
        "col-resize"
    } else {
        "row-resize"
    };
    let mut child = paned.first_child();
    while let Some(ch) = child {
        if ch.css_name() == "separator" {
            set_resize_cursor(&ch, cursor_name);
        }
        child = ch.next_sibling();
    }
}

/// Recursively enforce OpenScreen's app-wide GTK4 cursor policy across a widget subtree:
/// - Clickable controls (`Button`, `ToggleButton`, `MenuButton`, `LinkButton`, `CheckButton`,
///   `Switch`, `DropDown`, `Scale`, activatable/selectable `ListBoxRow`, `FlowBoxChild`,
///   `Expander` title) -> `"pointer"` when enabled, `"default"` when insensitive
/// - Text inputs (`Entry`, `SearchEntry`, `PasswordEntry`, `Text`, `TextView`, `EditableLabel`)
///   -> `"text"` when enabled, `"default"` when insensitive
/// - `Paned` separator dividers -> `"col-resize"` / `"row-resize"`
/// - `Popover` surfaces -> `"default"` (so popovers don't inherit `"pointer"` from `MenuButton`),
///   with their inner controls styled recursively
/// - Widgets tagged with [`CUSTOM_CURSOR_CLASS`] keep their custom dynamic cursor untouched.
pub fn apply_interactive_cursors<W: IsA<gtk4::Widget>>(root: &W) {
    apply_interactive_cursors_widget(root.as_ref());
}

fn apply_interactive_cursors_widget(w: &gtk4::Widget) {
    if !w.has_css_class(CUSTOM_CURSOR_CLASS) {
        if w.is::<gtk4::Window>() {
            set_default_cursor(w);
        } else if let Some(paned) = w.downcast_ref::<gtk4::Paned>() {
            set_paned_resize_cursor(paned);
        } else if let Some(popover) = w.downcast_ref::<gtk4::Popover>() {
            set_default_cursor(popover);
            if let Some(ch) = popover.child() {
                apply_interactive_cursors_widget(&ch);
            }
        } else if w.is::<gtk4::Entry>()
            || w.is::<gtk4::SearchEntry>()
            || w.is::<gtk4::PasswordEntry>()
            || w.is::<gtk4::Text>()
            || w.is::<gtk4::TextView>()
            || w.is::<gtk4::EditableLabel>()
        {
            set_text_cursor(w);
        } else if w.is::<gtk4::Button>()
            || w.is::<gtk4::ColorDialogButton>()
            || w.is::<gtk4::MenuButton>()
            || w.is::<gtk4::CheckButton>()
            || w.is::<gtk4::Switch>()
            || w.is::<gtk4::DropDown>()
            || w.is::<gtk4::Scale>()
            || w.is::<gtk4::FlowBoxChild>()
        {
            set_interactive_cursor(w);
        } else if let Some(row) = w.downcast_ref::<gtk4::ListBoxRow>() {
            if row.is_activatable() || row.is_selectable() {
                set_interactive_cursor(row);
            }
        } else if let Some(expander) = w.downcast_ref::<gtk4::Expander>() {
            let mut ch = expander.first_child();
            while let Some(c) = ch {
                if c.css_name() == "title" {
                    set_interactive_cursor(&c);
                }
                ch = c.next_sibling();
            }
        }
    }

    if let Some(mb) = w.downcast_ref::<gtk4::MenuButton>() {
        if let Some(pop) = mb.popover() {
            apply_interactive_cursors_widget(pop.upcast_ref::<gtk4::Widget>());
        }
    }

    let mut child = w.first_child();
    while let Some(ch) = child {
        apply_interactive_cursors_widget(&ch);
        child = ch.next_sibling();
    }
}

/// Interactive `?` help `MenuButton` + `Popover` bundle so help buttons always open a real
/// GTK4 popover, carry a tooltip + `"pointer"` cursor, and support live locale updates.
#[derive(Clone)]
pub struct HelpPopoverButton {
    pub button: gtk4::MenuButton,
    pub popover: gtk4::Popover,
    pub title_label: gtk4::Label,
    pub body_label: gtk4::Label,
}

impl HelpPopoverButton {
    pub fn set_content(&self, tooltip: &str, title: &str, body: &str) {
        self.button.set_tooltip_text(Some(tooltip));
        self.title_label.set_text(title);
        self.body_label.set_text(body);
    }
}

/// Build an interactive `?` help `MenuButton` wired to a real `gtk4::Popover`.
pub fn build_help_popover_button(tooltip: &str, title: &str, body: &str) -> HelpPopoverButton {
    let button = gtk4::MenuButton::new();
    button.add_css_class("flat");
    button.add_css_class("openscreen-help-btn");
    button.set_valign(gtk4::Align::Center);
    button.set_child(Some(&lucide_image(
        VectorIcon::HelpCircle,
        15,
        "#8b95a3",
        "help-about-symbolic",
    )));
    button.set_tooltip_text(Some(tooltip));
    set_interactive_cursor(&button);

    let popover = gtk4::Popover::new();
    popover.set_autohide(true);
    set_default_cursor(&popover);

    let box_col = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    box_col.set_margin_top(10);
    box_col.set_margin_bottom(10);
    box_col.set_margin_start(12);
    box_col.set_margin_end(12);
    box_col.set_width_request(264);

    let title_label = gtk4::Label::new(Some(title));
    title_label.add_css_class("heading");
    title_label.set_xalign(0.0);
    title_label.set_wrap(true);

    let body_label = gtk4::Label::new(Some(body));
    body_label.add_css_class("caption");
    body_label.add_css_class("openscreen-muted");
    body_label.set_xalign(0.0);
    body_label.set_wrap(true);
    body_label.set_max_width_chars(38);

    box_col.append(&title_label);
    box_col.append(&body_label);
    popover.set_child(Some(&box_col));
    button.set_popover(Some(&popover));

    HelpPopoverButton {
        button,
        popover,
        title_label,
        body_label,
    }
}

/// Clamp an `adw::Dialog`'s preferred `(content_width, content_height)` against the host
/// window dimensions so modals never clip or overflow on `1024×680` or `1280×720` screens.
pub fn clamp_dialog_content_size(
    desired_w: i32,
    desired_h: i32,
    parent_w: i32,
    parent_h: i32,
) -> (i32, i32) {
    let max_w = if parent_w > 0 {
        (parent_w - 48).max(320)
    } else {
        desired_w
    };
    let max_h = if parent_h > 0 {
        (parent_h - 64).max(340)
    } else {
        desired_h
    };
    let clamped_w = if desired_w > 0 {
        desired_w.min(max_w)
    } else {
        desired_w
    };
    let clamped_h = if desired_h > 0 {
        desired_h.min(max_h)
    } else {
        desired_h
    };
    (clamped_w, clamped_h)
}

/// Present an `adw::Dialog` after clamping its content dimensions to fit cleanly inside `parent`.
pub fn present_responsive_dialog(dialog: &adw::Dialog, parent: &impl IsA<gtk4::Widget>) {
    let (cw, ch) = clamp_dialog_content_size(
        dialog.content_width(),
        dialog.content_height(),
        parent.width(),
        parent.height(),
    );
    if cw > 0 {
        dialog.set_content_width(cw);
    }
    if ch > 0 {
        dialog.set_content_height(ch);
    }
    dialog.present(Some(parent));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_delegate_to_openscreen_app_and_generate_v4_css() {
        let light = ThemeTokens::light();
        let dark = ThemeTokens::dark();
        assert_eq!(light.playhead, dark.playhead);
        assert_eq!(light.brand, dark.brand);
        assert!(dark.bg.r < light.bg.r);
        assert_eq!(light.bg.to_css_rgba(), "#eaeef3");
        assert_eq!(dark.bg.to_css_rgba(), "#0a0d12");

        let css = dark.to_gtk_css();
        assert!(css.contains(".openscreen-hud-bar"));
        assert!(css.contains(".openscreen-camera-bubble"));
        assert!(css.contains(".openscreen-countdown-pill"));
        assert!(css.contains(".openscreen-rec-preview"));
        assert!(css.contains(".openscreen-rec-start-btn"));
        assert!(css.contains(".os-pill-active"));
        assert_eq!(BRAND.to_css_rgba(), BRAND_HEX);
        assert!(css.contains(BRAND_HEX));
        let legacy_mint = concat!("#", "10b981");
        assert!(
            !css.contains(legacy_mint),
            "GTK CSS must not leak legacy mint green"
        );
        assert!(css.contains(".openscreen-badge-ai"));
        assert!(css.contains(".openscreen-card-ai"));
        assert!(css.contains(".openscreen-badge-paid"));
        assert!(css.contains(".openscreen-badge-danger"));
        assert!(css.contains(".openscreen-card-danger"));
        assert!(css.contains(".openscreen-card-warn"));
        assert!(css.contains("#9361e3"));
    }

    #[test]
    fn gtk_4_14_css_forbids_gtk416_syntax_and_applies_linux_radii_and_osd() {
        let normal = linux_design_profile(ThemeMode::Dark, AccessibilityPrefs::default());
        let css = ThemeTokens::dark().to_gtk_css_with_profile(&normal);

        // Hard GTK 4.14 / Ubuntu 24.04 compatibility guards.
        assert!(!css.contains("--window-bg-color"));
        assert!(!css.contains("color-mix("));
        assert!(!css.contains("backdrop-filter"));
        assert!(!css.contains("@media"));

        // Linux Libadwaita 1.5 CornerRadiusScale & GNOME `.osd` HUD styling.
        assert!(css.contains("rgba(20, 24, 31, 0.900)"));
        assert!(css.contains("inset 0 1px 0 rgba(255, 255, 255, 0.20)"));
        assert!(css.contains("border-radius: 16px;"));
        assert!(css.contains("border-radius: 12px;"));
        assert!(css.contains("border-radius: 8px;"));
        assert!(css.contains("border-radius: 6px;"));

        // High Contrast switches floating `.osd` surfaces to 100% opaque solid + crisp 1.5px rim.
        let hc = linux_design_profile(
            ThemeMode::Dark,
            AccessibilityPrefs {
                reduce_transparency: false,
                high_contrast: true,
            },
        );
        let hc_css = ThemeTokens::dark().to_gtk_css_with_profile(&hc);
        assert!(hc.accessibility.prefers_opaque());
        assert!(!hc_css.contains("rgba(20, 24, 31, 0.900)"));
        assert!(!hc_css.contains("inset 0 1px 0 rgba(255, 255, 255, 0.20)"));
        assert!(hc_css.contains("background-color: #14181f;"));
        assert!(hc_css.contains("1.5px solid #ffffff"));

        // HUD has zero drop shadow (no edge clipping), split borders are invisible,
        // export progress bar & slim scrollbar CSS are present.
        assert!(css.contains("window.openscreen-hud-window {\n    background-color: transparent;\n    box-shadow: none;\n}"));
        assert!(css.contains(".osd.openscreen-hud-bar {\n    background-color: rgba(20, 24, 31, 0.900);"));
        assert!(css.contains("box-shadow: none;\n}\n.openscreen-hud-bar-vertical"));
        assert!(css.contains("paned.openscreen-split > separator {\n    background-color: transparent;\n    background-image: none;\n    border: none;\n    box-shadow: none;"));
        assert!(css.contains(".openscreen-export-progress progress"));
        assert!(css.contains(".openscreen-export-done-card"));
        assert!(css.contains(".openscreen-star-prompt-card"));
        assert!(css.contains("scrolledwindow > scrollbar.vertical"));
        assert!(css.contains(".openscreen-timeline {\n    background-color: #14181f;\n    background-image: none;\n    border-top: none;\n}"));
    }

    #[test]
    fn gtk_css_defines_hover_and_active_rules_for_core_button_classes_in_dark_and_light() {
        let required_selectors = [
            ".openscreen-export-btn",
            ".openscreen-update-btn",
            ".openscreen-seg-btn",
            ".openscreen-title-btn",
            ".openscreen-danger-btn",
            ".openscreen-dashed-btn",
            ".openscreen-rec-toggle",
            ".openscreen-rec-picker-btn",
            ".openscreen-rec-cancel-btn",
            ".openscreen-rec-start-btn",
            ".openscreen-hud-btn",
            ".openscreen-hud-pill-btn",
            ".openscreen-record-btn",
            ".openscreen-hud-quit",
            ".openscreen-timeline-btn",
            ".openscreen-timecode-btn",
            ".openscreen-help-btn",
            ".openscreen-header button.flat",
            ".openscreen-rail button.toggle",
            ".openscreen-card",
            "popover > contents button.flat",
        ];

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let profile = linux_design_profile(mode, AccessibilityPrefs::default());
            let css = ThemeTokens::for_mode(mode).to_gtk_css_with_profile(&profile);
            // Strip /* ... */ comments and collect complete, trimmed CSS selectors so scoped
            // rules (e.g. `.openscreen-header button.openscreen-export-btn:active`) cannot
            // falsely satisfy assertions for global rules (`.openscreen-export-btn:active`).
            let mut stripped = String::with_capacity(css.len());
            let mut rest = css.as_str();
            while let Some(start) = rest.find("/*") {
                stripped.push_str(&rest[..start]);
                if let Some(end) = rest[start + 2..].find("*/") {
                    rest = &rest[start + 2 + end + 2..];
                } else {
                    rest = "";
                    break;
                }
            }
            stripped.push_str(rest);
            let complete_selectors: std::collections::HashSet<&str> = stripped
                .split('}')
                .filter_map(|block| block.split('{').next())
                .map(|header| header.rsplit(';').next().unwrap_or(header))
                .flat_map(|header| header.split(','))
                .map(str::trim)
                .filter(|sel| !sel.is_empty())
                .collect();

            for selector in required_selectors {
                let hover_sel = format!("{selector}:hover");
                let active_sel = format!("{selector}:active");
                assert!(
                    complete_selectors.contains(hover_sel.as_str()),
                    "{mode:?} CSS missing complete hover selector `{hover_sel}`"
                );
                assert!(
                    complete_selectors.contains(active_sel.as_str()),
                    "{mode:?} CSS missing complete active (pressed) selector `{active_sel}`"
                );
            }
        }
    }
}
