//! Design tokens faithful to `design/tokens/v4.css`, GTK4 CSS generation, and
//! `adw::StyleManager` theme synchronization.

use libadwaita as adw;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RgbaColor {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl RgbaColor {
    pub const fn from_hex(hex: u32, a: f64) -> Self {
        let r = ((hex >> 16) & 0xff) as f64 / 255.0;
        let g = ((hex >> 8) & 0xff) as f64 / 255.0;
        let b = (hex & 0xff) as f64 / 255.0;
        Self { r, g, b, a }
    }

    pub fn to_css_rgba(self) -> String {
        let r = (self.r * 255.0).round() as u8;
        let g = (self.g * 255.0).round() as u8;
        let b = (self.b * 255.0).round() as u8;
        if (self.a - 1.0).abs() < 1e-4 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("rgba({r}, {g}, {b}, {:.3})", self.a)
        }
    }

    pub fn to_cairo_tuple(self) -> (f64, f64, f64, f64) {
        (self.r, self.g, self.b, self.a)
    }
}

/// Exact palette from `design/tokens/v4.css` (Light & Dark themes).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeTokens {
    pub mode: ThemeMode,
    pub bg: RgbaColor,
    pub surface: RgbaColor,
    pub surface_1: RgbaColor,
    pub surface_2: RgbaColor,
    pub border: RgbaColor,
    pub fg: RgbaColor,
    pub fg_emphasis: RgbaColor,
    pub muted: RgbaColor,
    pub brand: RgbaColor,
    pub accent_on: RgbaColor,
    pub playhead: RgbaColor,
    pub zoom: RgbaColor,
    pub annotation: RgbaColor,
    pub speed: RgbaColor,
    pub danger: RgbaColor,
    pub titlebar_h: f32,
    pub rail_w: f32,
    pub inspector_w: f32,
    pub bottom_h: f32,
}

impl ThemeTokens {
    pub const fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            bg: RgbaColor::from_hex(0xf8fafc, 1.0),
            surface: RgbaColor::from_hex(0xffffff, 1.0),
            surface_1: RgbaColor::from_hex(0xf1f5f9, 1.0),
            surface_2: RgbaColor::from_hex(0xe2e8f0, 1.0),
            border: RgbaColor::from_hex(0xe2e8f0, 1.0),
            fg: RgbaColor::from_hex(0x0f172a, 1.0),
            fg_emphasis: RgbaColor::from_hex(0x020617, 1.0),
            muted: RgbaColor::from_hex(0x64748b, 1.0),
            brand: RgbaColor::from_hex(0x10b981, 1.0),
            accent_on: RgbaColor::from_hex(0x04221a, 1.0),
            playhead: RgbaColor::from_hex(0x6c55ff, 1.0),
            zoom: RgbaColor::from_hex(0x3b82f6, 1.0),
            annotation: RgbaColor::from_hex(0xeab308, 1.0),
            speed: RgbaColor::from_hex(0xf97316, 1.0),
            danger: RgbaColor::from_hex(0xef4444, 1.0),
            titlebar_h: 34.0,
            rail_w: 48.0,
            inspector_w: 320.0,
            bottom_h: 224.0,
        }
    }

    pub const fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            bg: RgbaColor::from_hex(0x0a0d12, 1.0),
            surface: RgbaColor::from_hex(0x14181f, 1.0),
            surface_1: RgbaColor::from_hex(0x191d26, 1.0),
            surface_2: RgbaColor::from_hex(0x1c2029, 1.0),
            border: RgbaColor::from_hex(0x252a35, 1.0),
            fg: RgbaColor::from_hex(0xe6e9ef, 1.0),
            fg_emphasis: RgbaColor::from_hex(0xffffff, 1.0),
            muted: RgbaColor::from_hex(0x8b95a3, 1.0),
            brand: RgbaColor::from_hex(0x10b981, 1.0),
            accent_on: RgbaColor::from_hex(0x0a0d12, 1.0),
            playhead: RgbaColor::from_hex(0x6c55ff, 1.0),
            zoom: RgbaColor::from_hex(0x3b82f6, 1.0),
            annotation: RgbaColor::from_hex(0xfbbf24, 1.0),
            speed: RgbaColor::from_hex(0xfb923c, 1.0),
            danger: RgbaColor::from_hex(0xf87171, 1.0),
            titlebar_h: 34.0,
            rail_w: 48.0,
            inspector_w: 320.0,
            bottom_h: 224.0,
        }
    }

    pub const fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
        }
    }

    /// Generate GTK4 CSS matching `design/tokens/v4.css` for the editor and HUD.
    pub fn to_gtk_css(&self) -> String {
        let bg = self.bg.to_css_rgba();
        let surface = self.surface.to_css_rgba();
        let surface_1 = self.surface_1.to_css_rgba();
        let surface_2 = self.surface_2.to_css_rgba();
        let border = self.border.to_css_rgba();
        let fg = self.fg.to_css_rgba();
        let fg_emph = self.fg_emphasis.to_css_rgba();
        let muted = self.muted.to_css_rgba();
        let brand = self.brand.to_css_rgba();
        let accent_on = self.accent_on.to_css_rgba();
        let danger = self.danger.to_css_rgba();
        format!(
            r#"
.openscreen-root {{
    background-color: {bg};
    color: {fg};
}}
.openscreen-header {{
    background-color: {surface};
    border-bottom: 1px solid {border};
    color: {fg};
}}
.openscreen-panel {{
    background-color: {surface};
    border: 1px solid {border};
    border-radius: 12px;
    color: {fg};
}}
.openscreen-rail {{
    background-color: {surface_1};
    border-left: 1px solid {border};
    padding: 6px;
}}
.openscreen-stage {{
    background-color: {bg};
}}
.openscreen-timeline {{
    background-color: {surface};
    border-top: 1px solid {border};
}}
.openscreen-badge-accent {{
    background-color: {brand};
    color: {accent_on};
    border-radius: 9999px;
    font-weight: 600;
    padding: 2px 10px;
}}
.openscreen-hud-bar {{
    background-color: {surface_2};
    border: 1px solid {border};
    border-radius: 9999px;
    padding: 6px 12px;
    color: {fg_emph};
}}
.openscreen-record-btn {{
    background-color: {danger};
    color: #ffffff;
    border-radius: 9999px;
    font-weight: 700;
}}
.openscreen-muted {{
    color: {muted};
}}
.openscreen-overlay-badge {{
    background-color: rgba(10, 13, 18, 0.78);
    color: #ffffff;
    border: 1px solid {brand};
    border-radius: 8px;
    padding: 4px 8px;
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
    fn tokens_match_v4_css_light_and_dark() {
        let light = ThemeTokens::light();
        let dark = ThemeTokens::dark();
        assert_eq!(light.playhead, dark.playhead);
        assert_eq!(light.brand, dark.brand);
        assert!(dark.bg.r < light.bg.r);
        assert_eq!(light.bg.to_css_rgba(), "#f8fafc");
        assert_eq!(dark.bg.to_css_rgba(), "#0a0d12");

        let css = dark.to_gtk_css();
        assert!(css.contains(".openscreen-hud-bar"));
        assert!(css.contains("#10b981"));
    }
}
