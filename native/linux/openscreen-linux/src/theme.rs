//! Design tokens directly re-exported from `openscreen_app::theme` (`design/tokens/v4.css`),
//! GTK4 CSS generation matching v2.5.0 Dark/Light parity, and `adw::StyleManager` sync.

use libadwaita as adw;
pub use openscreen_app::theme::{RgbaColor, ThemeMode, ThemeTokens};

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
        if (self.a - 1.0).abs() < 1e-4 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("rgba({r}, {g}, {b}, {:.3})", self.a)
        }
    }

    fn to_cairo_tuple(self) -> (f64, f64, f64, f64) {
        (self.r as f64, self.g as f64, self.b as f64, self.a as f64)
    }
}

/// GTK4 CSS stylesheet generator on `openscreen_app::theme::ThemeTokens`.
pub trait ThemeTokensGtkExt {
    fn to_gtk_css(&self) -> String;
}

impl ThemeTokensGtkExt for ThemeTokens {
    fn to_gtk_css(&self) -> String {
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
        let accent_on = self.accent_on.to_css_rgba();
        let accent_soft = self.accent_soft.to_css_rgba();
        let accent_border = self.accent_border.to_css_rgba();
        let danger = self.danger.to_css_rgba();
        let danger_soft = self.danger_soft.to_css_rgba();
        let warn = self.warn.to_css_rgba();
        let warn_soft = self.warn_soft.to_css_rgba();
        let playhead = self.playhead.to_css_rgba();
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
.openscreen-header {{
    background-color: {bg};
    border-bottom: 1px solid {shell_rule};
    color: {fg};
    min-height: 58px;
    padding: 0 12px;
}}
.openscreen-header headerbar {{
    background-color: {bg};
    box-shadow: none;
    border-bottom: 1px solid {shell_rule};
    min-height: 58px;
    padding: 0 8px;
}}
.openscreen-header button.flat,
.openscreen-header button.toggle.flat,
.openscreen-header menubutton.flat > button.toggle {{
    background-color: transparent;
    background-image: none;
    border: none;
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
.openscreen-header button.openscreen-export-btn {{
    background-color: {brand};
    background-image: none;
    box-shadow: none;
    color: {accent_on};
    border: none;
    border-radius: 9px;
    font-weight: 700;
    font-size: 13px;
    padding: 4px 12px;
    min-height: 30px;
}}
.openscreen-header button.openscreen-export-btn:hover {{
    background-color: {brand_lo};
}}
.openscreen-update-btn {{
    background-color: #2563eb;
    background-image: none;
    box-shadow: none;
    color: #ffffff;
    border: none;
    border-radius: 9px;
    font-weight: 600;
    font-size: 12.5px;
    padding: 4px 11px;
    min-height: 32px;
}}
.openscreen-update-btn:hover {{
    background-color: #1d4ed8;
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
    border-radius: 7px;
    padding: 3px 8px;
    min-height: 28px;
    color: {fg};
}}
.openscreen-title-btn:hover {{
    background-color: {surface_2};
    border-color: {border};
}}
.openscreen-danger-btn {{
    background-color: {danger_soft};
    background-image: none;
    box-shadow: none;
    border: 1px solid {danger};
    border-radius: 8px;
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
.openscreen-header-sep {{
    background-color: {border};
    min-width: 1px;
    min-height: 20px;
    margin: 0 4px;
}}
.openscreen-saved-dot {{
    background-color: {brand};
    border-radius: 9999px;
    min-width: 7px;
    min-height: 7px;
    margin-left: 6px;
}}
.openscreen-saved-dot-warn {{
    background-color: {warn};
    border-radius: 9999px;
    min-width: 7px;
    min-height: 7px;
    margin-left: 6px;
}}
.openscreen-mode-pill {{
    background-color: {surface};
    border: 1px solid {border};
    border-radius: 10px;
    padding: 3px;
}}
headerbar .openscreen-mode-pill button.toggle,
.openscreen-panel .openscreen-mode-pill button.toggle,
.openscreen-mode-pill button.toggle {{
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    border: none;
    border-radius: 7px;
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
.openscreen-panel .openscreen-mode-pill button.toggle {{
    padding: 3px 6px;
    min-width: 0;
    min-height: 26px;
    font-size: 12px;
}}
.openscreen-modal-scrim {{
    background-color: rgba(6, 8, 12, 0.72);
}}
.openscreen-seg-btn {{
    background-color: {surface_1};
    background-image: none;
    box-shadow: none;
    border: 1px solid {border};
    border-radius: 8px;
    color: {fg_2};
    font-size: 12px;
    font-weight: 500;
    padding: 5px 8px;
    min-height: 30px;
}}
.openscreen-seg-btn:hover {{
    background-color: {surface_2};
    color: {fg_emph};
}}
.openscreen-seg-btn:checked,
.openscreen-seg-btn.active {{
    background-color: {accent_soft};
    border: 1px solid {brand};
    color: {fg_emph};
    font-weight: 600;
}}
.openscreen-seg-pill {{
    background-color: {surface_1};
    background-image: none;
    box-shadow: none;
    border: 1px solid {border};
    border-radius: 8px;
    color: {muted};
    font-size: 12px;
    font-weight: 500;
    padding: 4px 10px;
    min-height: 26px;
}}
.openscreen-seg-pill:checked {{
    background-color: {accent_soft};
    border: 1px solid {accent_border};
    color: {brand};
    font-weight: 600;
}}
.openscreen-modal-card {{
    background-color: {surface};
    border: 1px solid {border};
    border-radius: 16px;
    color: {fg};
}}
.openscreen-wallpaper-thumb {{
    background: transparent;
    background-image: none;
    box-shadow: none;
    border: 1px solid {border_soft};
    border-radius: 5px;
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
    border-radius: 12px;
    color: {fg_2};
    padding: 14px;
    min-height: 46px;
}}
.openscreen-dashed-btn:hover {{
    background-color: {surface_1};
    border-color: {brand};
}}
.openscreen-rec-preview {{
    background: linear-gradient(135deg, #1a1c22 0%, #0e0f14 100%);
    border: 1px solid rgba(255, 255, 255, 0.09);
    border-radius: 16px;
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
    border: 1px solid {border};
    border-radius: 16px;
    color: {fg};
}}
.openscreen-rec-badge {{
    background-color: rgba(8, 10, 13, 0.68);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 9999px;
    padding: 5px 12px;
    font-size: 12px;
    font-weight: 500;
    color: #f5f7fa;
}}
.openscreen-rec-toggle {{
    background-color: {surface_2};
    background-image: none;
    box-shadow: none;
    border: 1px solid {border};
    border-radius: 9px;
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
.openscreen-rec-toggle:checked {{
    background-color: {accent_soft};
    border: 1px solid {accent_border};
    color: {brand};
}}
.openscreen-rec-picker-btn {{
    background-color: {surface_2};
    background-image: none;
    box-shadow: none;
    border: 1px solid {border};
    border-radius: 9px;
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
.openscreen-rec-cancel-btn {{
    background-color: {surface_1};
    background-image: none;
    box-shadow: none;
    border: 1px solid {border};
    border-radius: 12px;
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
.openscreen-rec-start-btn {{
    background-color: {brand};
    background-image: none;
    box-shadow: 0 6px 20px rgba(16, 185, 129, 0.24);
    color: {accent_on};
    border: none;
    border-radius: 13px;
    font-weight: 700;
    font-size: 14px;
    padding: 0 22px;
    min-width: 176px;
    min-height: 48px;
}}
.openscreen-rec-start-btn:hover {{
    background-color: {brand_lo};
}}
.openscreen-rec-start-dot {{
    background-color: #ffffff;
    border-radius: 9999px;
    min-width: 9px;
    min-height: 9px;
}}
.openscreen-media-thumb {{
    background: linear-gradient(135deg, #fb7185 0%, #fb923c 100%);
    border-radius: 10px 10px 0 0;
    min-height: 92px;
}}
scale trough {{
    background-color: {surface_3};
    border-radius: 9999px;
    min-height: 4px;
}}
scale highlight {{
    background-color: {brand};
    border-radius: 9999px;
    min-height: 4px;
}}
scale slider {{
    background-color: #ffffff;
    border: none;
    border-radius: 9999px;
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
    border: 1px solid {border};
    border-radius: 14px;
    color: {fg};
}}
.openscreen-card {{
    background-color: {surface_1};
    border: 1px solid {border};
    border-radius: 10px;
    padding: 10px 12px;
    color: {fg};
}}
.openscreen-card:hover {{
    border-color: {border_hi};
    background-color: {surface_2};
}}
.openscreen-card-active {{
    background-color: {accent_soft};
    border: 1px solid {accent_border};
    border-radius: 10px;
    padding: 10px 12px;
    color: {fg_emph};
}}
.openscreen-rail {{
    background-color: {surface};
    border: 1px solid {border};
    border-radius: 14px;
    padding: 6px 4px;
}}
.openscreen-rail button.toggle {{
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    border: 1px solid transparent;
    border-radius: 10px;
    min-width: 38px;
    min-height: 38px;
    padding: 0;
    color: {muted};
}}
.openscreen-rail button.toggle:hover {{
    background-color: {surface_2};
    color: {fg_emph};
}}
.openscreen-rail button.toggle:checked {{
    background-color: {accent_soft};
    border-color: {accent_border};
    color: {brand};
}}
.openscreen-stage {{
    background-color: {bg};
}}
.openscreen-timeline {{
    background-color: {surface};
    border-top: 1px solid {shell_rule};
}}
.openscreen-export-btn {{
    background-color: {brand};
    background-image: none;
    box-shadow: none;
    color: {accent_on};
    border: none;
    border-radius: 10px;
    font-weight: 700;
    font-size: 13px;
    padding: 6px 14px;
    min-height: 32px;
}}
.openscreen-export-btn:hover {{
    background-color: {brand_lo};
}}
.openscreen-update-btn {{
    background-color: #2563eb;
    background-image: none;
    box-shadow: none;
    color: #ffffff;
    border: none;
    border-radius: 9px;
    font-weight: 600;
    font-size: 12.5px;
    padding: 4px 11px;
    min-height: 32px;
}}
.openscreen-update-btn:hover {{
    background-color: #1d4ed8;
}}
.openscreen-badge-accent {{
    background-color: {accent_soft};
    color: {brand};
    border: 1px solid {accent_border};
    border-radius: 9999px;
    font-weight: 600;
    font-size: 11px;
    padding: 2px 8px;
}}
.openscreen-badge-warn {{
    background-color: {warn_soft};
    color: {warn};
    border: 1px solid {warn};
    border-radius: 9999px;
    font-weight: 600;
    font-size: 11px;
    padding: 2px 8px;
}}
.openscreen-badge-muted {{
    background-color: {surface_2};
    color: {muted};
    border: 1px solid {border};
    border-radius: 9999px;
    font-size: 11px;
    padding: 2px 8px;
}}
.openscreen-keycap {{
    background-color: {surface_2};
    border: 1px solid {border_hi};
    border-radius: 6px;
    color: {fg_2};
    font-family: monospace;
    font-size: 12px;
    padding: 3px 10px;
}}
.openscreen-playhead-accent {{
    color: {playhead};
}}
/* Floating Recording HUD matching v2.5.0 01_hud.png (exact ~664x56 pill) */
window.openscreen-hud-window {{
    background-color: transparent;
}}
.openscreen-hud-bar {{
    background-color: #14171c;
    border: 1px solid #242932;
    border-radius: 16px;
    padding: 6px 8px;
    color: #f5f7fa;
    box-shadow: 0 10px 30px rgba(0, 0, 0, 0.45);
}}
.openscreen-hud-capsule {{
    background-color: #1c2029;
    border: 1px solid #282e39;
    border-radius: 11px;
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
    border: none;
    border-radius: 9px;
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
.openscreen-hud-btn:checked {{
    color: #10b981;
    background-color: rgba(16, 185, 129, 0.14);
}}
.openscreen-hud-pill-btn,
.openscreen-hud-pill-btn > button.toggle {{
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    border: none;
    border-radius: 9px;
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
.openscreen-hud-cursor-active {{
    background-color: #10b981;
    background-image: none;
    box-shadow: none;
    color: #08090d;
    border-radius: 10px;
    min-width: 34px;
    min-height: 34px;
    padding: 0;
}}
.openscreen-hud-cursor-active:hover {{
    background-color: #34d399;
}}
.openscreen-record-btn {{
    background-color: rgba(248, 113, 113, 0.16);
    background-image: none;
    box-shadow: none;
    color: #ef4444;
    border: 1px solid rgba(248, 113, 113, 0.25);
    border-radius: 9999px;
    min-width: 36px;
    min-height: 36px;
    padding: 0;
    font-weight: 700;
}}
.openscreen-record-btn:hover {{
    background-color: rgba(248, 113, 113, 0.26);
}}
.openscreen-record-btn-recording {{
    background-color: {danger_soft};
    color: {danger};
    border: 1px solid {danger};
    border-radius: 17px;
    min-width: 78px;
    min-height: 34px;
    padding: 0 12px;
    font-weight: 700;
}}
.openscreen-record-btn-paused {{
    background-color: {warn_soft};
    color: {warn};
    border: 1px solid {warn};
    border-radius: 17px;
    min-width: 78px;
    min-height: 34px;
    padding: 0 12px;
    font-weight: 700;
}}
.openscreen-hud-quit:hover {{
    background-color: rgba(248, 113, 113, 0.16);
    color: #f87171;
}}
.openscreen-countdown-pill {{
    background-color: rgba(14, 18, 24, 0.90);
    border: 2px solid #10b981;
    border-radius: 28px;
    color: #ffffff;
    font-size: 64px;
    font-weight: 800;
    padding: 24px 48px;
}}
.openscreen-popover-surface {{
    background-color: #1a1e25;
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 15px;
    color: #e6e9ef;
    padding: 12px;
}}
.openscreen-vu-bar progress {{
    background-color: #10b981;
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
.openscreen-overlay-badge {{
    background-color: rgba(10, 13, 18, 0.82);
    color: #ffffff;
    border: 1px solid {brand};
    border-radius: 8px;
    padding: 4px 8px;
}}
.openscreen-swatch {{
    border-radius: 8px;
    border: 1px solid {border_soft};
    min-width: 34px;
    min-height: 24px;
}}
.openscreen-swatch-active {{
    border: 2px solid {brand};
}}
.openscreen-timeline-toolbar {{
    background-color: {bg};
}}
.openscreen-timeline-btn {{
    background: transparent;
    background-image: none;
    box-shadow: none;
    border: none;
    border-radius: 7px;
    color: {muted};
    min-width: 30px;
    min-height: 30px;
    padding: 0;
}}
.openscreen-timeline-btn:hover {{
    background-color: {surface_hi};
    color: {fg_emph};
}}
.openscreen-play-circle {{
    background-color: {fg_emph};
    background-image: none;
    box-shadow: none;
    color: {bg};
    border: none;
    border-radius: 9999px;
    min-width: 34px;
    min-height: 34px;
    padding: 0;
}}
.openscreen-timecode {{
    font-size: 13px;
    font-weight: 600;
    color: {fg_emph};
}}
"#
        )
    }
}

/// Apply the theme mode to `adw::StyleManager` and return the corresponding `ThemeTokens`.
/// Must be called on the GTK main thread when a display is available.
pub fn apply_adwaita_theme(mode: ThemeMode) -> ThemeTokens {
    let style_manager = adw::StyleManager::default();
    let scheme = match mode {
        ThemeMode::Dark => adw::ColorScheme::ForceDark,
        ThemeMode::Light => adw::ColorScheme::ForceLight,
    };
    style_manager.set_color_scheme(scheme);
    ThemeTokens::for_mode(mode)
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
        assert!(css.contains(".openscreen-countdown-pill"));
        assert!(css.contains(".openscreen-rec-preview"));
        assert!(css.contains(".openscreen-rec-start-btn"));
        assert!(css.contains("#10b981"));
    }
}
