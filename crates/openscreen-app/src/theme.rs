//! Design tokens faithful to `design/tokens/v4.css`, pure-native OS [`DesignProfile`] SSOT,
//! and 18-locale direction metadata.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use crate::ui_spec::UiPlatform;

/// Target OS platform for native design profiles (canonical alias of [`UiPlatform`]).
pub type DesignPlatform = UiPlatform;

/// Parse a platform identifier (`"macos"`, `"windows"`, `"linux"`, ASCII case-insensitive).
pub fn parse_design_platform(raw: &str) -> Option<DesignPlatform> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "macos" => Some(DesignPlatform::Macos),
        "windows" => Some(DesignPlatform::Windows),
        "linux" => Some(DesignPlatform::Linux),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RgbaColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl RgbaColor {
    pub const fn from_hex(hex: u32, a: f32) -> Self {
        let r = ((hex >> 16) & 0xff) as f32 / 255.0;
        let g = ((hex >> 8) & 0xff) as f32 / 255.0;
        let b = (hex & 0xff) as f32 / 255.0;
        Self { r, g, b, a }
    }

    pub const fn with_alpha(self, a: f32) -> Self {
        Self {
            r: self.r,
            g: self.g,
            b: self.b,
            a,
        }
    }

    pub fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// Shared native accent. Project colors (backgrounds, annotations, etc.) are separate.
pub const BRAND: RgbaColor = RgbaColor::from_hex(0x009c65, 1.0);
const BRAND_HOVER: RgbaColor = RgbaColor::from_hex(0x27aa76, 1.0);

impl ThemeMode {
    /// The lower stop stays on the official green in both themes.
    pub const fn clip_highlight(self) -> RgbaColor {
        match self {
            Self::Dark => RgbaColor::from_hex(0x69c998, 1.0),
            Self::Light => RgbaColor::from_hex(0x73e0a9, 1.0),
        }
    }
}

/// Exact palette and layout metrics from `design/tokens/v4.css` (Light & Dark themes).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeTokens {
    pub mode: ThemeMode,
    pub bg: RgbaColor,
    pub bg_glow: RgbaColor,
    pub surface: RgbaColor,
    pub surface_1: RgbaColor,
    pub surface_2: RgbaColor,
    pub surface_3: RgbaColor,
    pub surface_hi: RgbaColor,
    pub border: RgbaColor,
    pub border_soft: RgbaColor,
    pub border_hi: RgbaColor,
    pub shell_rule: RgbaColor,
    pub shell_rule_soft: RgbaColor,
    pub fg: RgbaColor,
    pub fg_2: RgbaColor,
    pub fg_emphasis: RgbaColor,
    pub muted: RgbaColor,
    pub meta: RgbaColor,
    pub brand: RgbaColor,
    pub brand_lo: RgbaColor,
    pub accent_on: RgbaColor,
    pub accent_soft: RgbaColor,
    pub accent_border: RgbaColor,
    pub playhead: RgbaColor,
    pub zoom: RgbaColor,
    pub annotation: RgbaColor,
    pub speed: RgbaColor,
    pub danger: RgbaColor,
    pub danger_soft: RgbaColor,
    pub warn: RgbaColor,
    pub warn_soft: RgbaColor,
    /// Music / SFX audio track pill hue (Pink 400 dark / Pink 500 light).
    #[serde(default = "default_audio_pill")]
    pub audio_pill: RgbaColor,
    /// Camera layout region pill hue (Purple 500 dark / Purple 600 light).
    #[serde(default = "default_layout_pill")]
    pub layout_pill: RgbaColor,
    /// AI / inserted-speech clip card hue (`#9361e3` dark / `#7c3aed` light).
    #[serde(default = "default_ai_violet")]
    pub ai_violet: RgbaColor,
    pub topbar_h: f32,
    pub rail_w: f32,
    pub inspector_w: f32,
    pub chat_w: f32,
    pub bottom_h: f32,
}

impl ThemeTokens {
    pub const fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            bg: RgbaColor::from_hex(0xeaeef3, 1.0),
            bg_glow: RgbaColor::from_hex(0xffffff, 1.0),
            surface: RgbaColor::from_hex(0xffffff, 1.0),
            surface_1: RgbaColor::from_hex(0xf1f5f9, 1.0),
            surface_2: RgbaColor::from_hex(0xe2e8f0, 1.0),
            surface_3: RgbaColor::from_hex(0xcbd5e1, 1.0),
            surface_hi: RgbaColor::from_hex(0xffffff, 1.0),
            border: RgbaColor::from_hex(0xe2e8f0, 1.0),
            border_soft: RgbaColor::from_hex(0xe6eaef, 1.0),
            border_hi: RgbaColor::from_hex(0xcbd5e1, 1.0),
            shell_rule: RgbaColor::from_hex(0xcbd5e1, 1.0),
            shell_rule_soft: RgbaColor::from_hex(0xd3dbe4, 1.0),
            fg: RgbaColor::from_hex(0x0f172a, 1.0),
            fg_2: RgbaColor::from_hex(0x334155, 1.0),
            fg_emphasis: RgbaColor::from_hex(0x020617, 1.0),
            muted: RgbaColor::from_hex(0x64748b, 1.0),
            meta: RgbaColor::from_hex(0x6b7a90, 1.0),
            brand: BRAND,
            brand_lo: BRAND_HOVER,
            accent_on: RgbaColor::from_hex(0x0a0d12, 1.0),
            accent_soft: BRAND.with_alpha(0.12),
            accent_border: BRAND.with_alpha(0.28),
            playhead: RgbaColor::from_hex(0x6c55ff, 1.0),
            zoom: RgbaColor::from_hex(0x3b82f6, 1.0),
            annotation: RgbaColor::from_hex(0xeab308, 1.0),
            speed: RgbaColor::from_hex(0xf97316, 1.0),
            danger: RgbaColor::from_hex(0xef4444, 1.0),
            danger_soft: RgbaColor::from_hex(0xef4444, 0.12),
            warn: RgbaColor::from_hex(0xf59e0b, 1.0),
            warn_soft: RgbaColor::from_hex(0xf59e0b, 0.14),
            audio_pill: RgbaColor::from_hex(0xec4899, 1.0),
            layout_pill: RgbaColor::from_hex(0x9333ea, 1.0),
            ai_violet: RgbaColor::from_hex(0x7c3aed, 1.0),
            topbar_h: 57.0,
            rail_w: 52.0,
            inspector_w: 316.0,
            chat_w: 392.0,
            bottom_h: 392.0,
        }
    }

    pub const fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            bg: RgbaColor::from_hex(0x0a0d12, 1.0),
            bg_glow: RgbaColor::from_hex(0x13171f, 1.0),
            surface: RgbaColor::from_hex(0x14181f, 1.0),
            surface_1: RgbaColor::from_hex(0x191d26, 1.0),
            surface_2: RgbaColor::from_hex(0x1c2029, 1.0),
            surface_3: RgbaColor::from_hex(0x252a35, 1.0),
            surface_hi: RgbaColor::from_hex(0x2b313b, 1.0),
            border: RgbaColor::from_hex(0x252a35, 1.0),
            border_soft: RgbaColor::from_hex(0x1c2029, 1.0),
            border_hi: RgbaColor::from_hex(0x3a4150, 1.0),
            shell_rule: RgbaColor::from_hex(0x252a35, 1.0),
            shell_rule_soft: RgbaColor::from_hex(0x1c2029, 1.0),
            fg: RgbaColor::from_hex(0xe6e9ef, 1.0),
            fg_2: RgbaColor::from_hex(0xf3f5f8, 1.0),
            fg_emphasis: RgbaColor::from_hex(0xffffff, 1.0),
            muted: RgbaColor::from_hex(0x8b95a3, 1.0),
            meta: RgbaColor::from_hex(0x7a8491, 1.0),
            brand: BRAND,
            brand_lo: BRAND_HOVER,
            accent_on: RgbaColor::from_hex(0x0a0d12, 1.0),
            accent_soft: BRAND.with_alpha(0.14),
            accent_border: BRAND.with_alpha(0.30),
            playhead: RgbaColor::from_hex(0x6c55ff, 1.0),
            zoom: RgbaColor::from_hex(0x3b82f6, 1.0),
            annotation: RgbaColor::from_hex(0xfbbf24, 1.0),
            speed: RgbaColor::from_hex(0xfb923c, 1.0),
            danger: RgbaColor::from_hex(0xf87171, 1.0),
            danger_soft: RgbaColor::from_hex(0xf87171, 0.16),
            warn: RgbaColor::from_hex(0xfbbf24, 1.0),
            warn_soft: RgbaColor::from_hex(0xfbbf24, 0.16),
            audio_pill: RgbaColor::from_hex(0xf472b6, 1.0),
            layout_pill: RgbaColor::from_hex(0xa855f7, 1.0),
            ai_violet: RgbaColor::from_hex(0x9361e3, 1.0),
            topbar_h: 57.0,
            rail_w: 52.0,
            inspector_w: 316.0,
            chat_w: 392.0,
            bottom_h: 392.0,
        }
    }

    pub const fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
        }
    }
}

const fn default_audio_pill() -> RgbaColor {
    RgbaColor::from_hex(0xf472b6, 1.0)
}

const fn default_layout_pill() -> RgbaColor {
    RgbaColor::from_hex(0xa855f7, 1.0)
}

const fn default_ai_violet() -> RgbaColor {
    RgbaColor::from_hex(0x9361e3, 1.0)
}

// ── Pure-Native OS DesignProfile & "OpenScreen Tinted Glass" SSOT ────────────────────────

/// Visual weight for "OpenScreen Tinted Glass" semantic pills (0 blur passes, pure GPU vectors).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PillWeight {
    /// Translucent smoked glass for 24px timeline editing pills (zoom, annotation, speed, trim, layout, audio).
    Smoked,
    /// Denser tinted acrylic/gemstone glass for 66px clip cards (emerald / AI violet) & primary CTAs.
    Gemstone,
}

/// Declarative surface material tier shared across macOS, Windows, and Linux shells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SurfaceMaterial {
    /// 100% solid opaque work surface (video stage, timeline well, transcript editor).
    SolidCanvas,
    /// Main editor chrome (topbar / rail): native OS material on macOS, solid/optional Mica Alt on Win, flat tonal on Linux.
    ChromeBackdrop,
    /// Floating overlay chrome (HUD bar, tooltip, camera preview VU badge).
    FloatingChrome,
    /// Elevated popovers, menus, modals, and floating inspector cards.
    PopoverSurface,
    /// Signature "OpenScreen Tinted Glass" semantic pills — pure GPU vector math, zero blur passes.
    TintedGlassPill(PillWeight),
}

/// Label ink polarity enforcing WCAG AAA legibility on tinted glass and opaque fallbacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InkPolarity {
    /// Luminous white ink (`rgba(255, 255, 255, 0.95)`) on dark smoked glass (>9:1 contrast).
    LightOnDark,
    /// Deep slate ink (`#0f172a`) on light smoked glass (>7.5:1 contrast).
    DarkOnLight,
    /// High-contrast opaque dark ink (`#0b1220`) on dense gemstone pills or accessibility fallback.
    OpaqueDarkInk,
}

impl InkPolarity {
    /// Canonical RGBA ink color for this polarity.
    pub const fn color(self) -> RgbaColor {
        match self {
            InkPolarity::LightOnDark => RgbaColor::from_hex(0xffffff, 0.95),
            InkPolarity::DarkOnLight => RgbaColor::from_hex(0x0f172a, 1.0),
            InkPolarity::OpaqueDarkInk => RgbaColor::from_hex(0x0b1220, 1.0),
        }
    }
}

/// OS accessibility preferences governing automatic opaque / high-contrast fallback.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessibilityPrefs {
    pub reduce_transparency: bool,
    pub high_contrast: bool,
}

impl AccessibilityPrefs {
    /// Returns `true` when either Reduce Transparency or High Contrast requires 100% opaque surfaces.
    pub const fn prefers_opaque(self) -> bool {
        self.reduce_transparency || self.high_contrast
    }
}

/// Pure GPU vector parameters for an "OpenScreen Tinted Glass" pill (zero blur passes, 60–120 fps).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TintedGlassSpec {
    pub fill_top_alpha: f32,
    pub fill_bot_alpha: f32,
    pub sheen_top_alpha: f32,
    pub sheen_stop: f32,
    pub rim_top_alpha: f32,
    pub rim_bot_alpha: f32,
    pub selected_fill_top_alpha: f32,
    pub selected_fill_bot_alpha: f32,
    pub selected_rim_width: f32,
    pub glow_alpha: f32,
    pub ink_polarity: InkPolarity,
    pub opaque_fallback: bool,
}

impl TintedGlassSpec {
    /// Resolve the calibrated *Smoked* tinted glass spec (24px edit pills) for theme & accessibility.
    pub const fn smoked(dark_mode: bool, prefs: AccessibilityPrefs) -> Self {
        if prefs.prefers_opaque() {
            return Self::opaque_fallback_spec();
        }
        if dark_mode {
            Self {
                fill_top_alpha: 0.25,
                fill_bot_alpha: 0.16,
                sheen_top_alpha: 0.20,
                sheen_stop: 0.42,
                rim_top_alpha: 0.68,
                rim_bot_alpha: 0.28,
                selected_fill_top_alpha: 0.38,
                selected_fill_bot_alpha: 0.28,
                selected_rim_width: 1.75,
                glow_alpha: 0.35,
                ink_polarity: InkPolarity::LightOnDark,
                opaque_fallback: false,
            }
        } else {
            Self {
                fill_top_alpha: 0.20,
                fill_bot_alpha: 0.12,
                sheen_top_alpha: 0.65,
                sheen_stop: 0.42,
                rim_top_alpha: 0.55,
                rim_bot_alpha: 0.32,
                selected_fill_top_alpha: 0.30,
                selected_fill_bot_alpha: 0.22,
                selected_rim_width: 1.75,
                glow_alpha: 0.22,
                ink_polarity: InkPolarity::DarkOnLight,
                opaque_fallback: false,
            }
        }
    }

    /// Resolve the calibrated *Gemstone* tinted glass spec (66px clip cards & primary CTAs).
    pub const fn gemstone(dark_mode: bool, prefs: AccessibilityPrefs) -> Self {
        if prefs.prefers_opaque() {
            return Self::opaque_fallback_spec();
        }
        if dark_mode {
            Self {
                fill_top_alpha: 0.80,
                fill_bot_alpha: 0.68,
                sheen_top_alpha: 0.28,
                sheen_stop: 0.42,
                rim_top_alpha: 0.48,
                rim_bot_alpha: 0.12,
                selected_fill_top_alpha: 0.90,
                selected_fill_bot_alpha: 0.80,
                selected_rim_width: 2.0,
                glow_alpha: 0.30,
                ink_polarity: InkPolarity::OpaqueDarkInk,
                opaque_fallback: false,
            }
        } else {
            Self {
                fill_top_alpha: 0.88,
                fill_bot_alpha: 0.78,
                sheen_top_alpha: 0.38,
                sheen_stop: 0.42,
                rim_top_alpha: 0.55,
                rim_bot_alpha: 0.18,
                selected_fill_top_alpha: 0.96,
                selected_fill_bot_alpha: 0.88,
                selected_rim_width: 2.0,
                glow_alpha: 0.14,
                ink_polarity: InkPolarity::OpaqueDarkInk,
                opaque_fallback: false,
            }
        }
    }

    /// Resolve a [`TintedGlassSpec`] for the given [`PillWeight`].
    pub const fn for_weight(
        weight: PillWeight,
        dark_mode: bool,
        prefs: AccessibilityPrefs,
    ) -> Self {
        match weight {
            PillWeight::Smoked => Self::smoked(dark_mode, prefs),
            PillWeight::Gemstone => Self::gemstone(dark_mode, prefs),
        }
    }

    /// Unselected stroke width (`1.5 px` in accessibility opaque fallback, `1.0 px` otherwise).
    pub const fn base_rim_width(&self) -> f32 {
        if self.opaque_fallback {
            1.5
        } else {
            1.0
        }
    }

    const fn opaque_fallback_spec() -> Self {
        Self {
            fill_top_alpha: 1.0,
            fill_bot_alpha: 1.0,
            sheen_top_alpha: 0.0,
            sheen_stop: 0.0,
            rim_top_alpha: 1.0,
            rim_bot_alpha: 1.0,
            selected_fill_top_alpha: 1.0,
            selected_fill_bot_alpha: 1.0,
            selected_rim_width: 2.0,
            glow_alpha: 0.0,
            ink_polarity: InkPolarity::OpaqueDarkInk,
            opaque_fallback: true,
        }
    }
}

/// OS-native corner radius scale (macOS `.continuous` concentric, Windows Fluent 2, Linux Libadwaita 1.5+).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CornerRadiusScale {
    pub window: f32,
    pub panel: f32,
    pub popover: f32,
    pub hud_bar: f32,
    pub hud_pad: f32,
    pub hud_button: f32,
    pub control: f32,
    pub timeline_clip: f32,
    pub timeline_region: f32,
    pub tooltip: f32,
    pub badge: f32,
}

impl CornerRadiusScale {
    /// Concentric inner corner radius formula: `max(min_radius, outer - pad)`, clamped `>= 0.0`.
    pub fn concentric_inner(outer: f32, pad: f32, min_radius: f32) -> f32 {
        (outer - pad).max(min_radius).max(0.0)
    }

    /// Canonical radius scale for `platform`.
    pub const fn for_platform(platform: DesignPlatform) -> Self {
        match platform {
            // macOS (.continuous squircles & concentric nesting: panel 16 / pad 6 / btn 10, hud 17 / pad 7 / btn 10)
            DesignPlatform::Macos => Self {
                window: 16.0,
                panel: 16.0,
                popover: 14.0,
                hud_bar: 17.0,
                hud_pad: 7.0,
                hud_button: 10.0,
                control: 8.0,
                timeline_clip: 12.0,
                timeline_region: 8.0,
                tooltip: 8.0,
                badge: 9999.0,
            },
            // Windows 11 / 10 (Fluent 2: crisp 8px window/panels, 4–6px controls, concentric 12/6/6 HUD)
            DesignPlatform::Windows => Self {
                window: 8.0,
                panel: 8.0,
                popover: 8.0,
                hud_bar: 12.0,
                hud_pad: 6.0,
                hud_button: 6.0,
                control: 4.0,
                timeline_clip: 8.0,
                timeline_region: 6.0,
                tooltip: 4.0,
                badge: 9999.0,
            },
            // Linux / Ubuntu (Libadwaita 1.5+: 12px CSD/cards, 6–8px controls, concentric 16/8/8 .osd HUD)
            DesignPlatform::Linux => Self {
                window: 12.0,
                panel: 12.0,
                popover: 12.0,
                hud_bar: 16.0,
                hud_pad: 8.0,
                hud_button: 8.0,
                control: 6.0,
                timeline_clip: 10.0,
                timeline_region: 6.0,
                tooltip: 6.0,
                badge: 9999.0,
            },
        }
    }
}

/// Concentric inner corner radius helper (`R_inner = max(min_radius, outer - pad)`, clamped `>= 0.0`).
pub fn concentric_inner(outer: f32, pad: f32, min_radius: f32) -> f32 {
    CornerRadiusScale::concentric_inner(outer, pad, min_radius)
}

/// Complete resolved OS-native design profile shared by macOS, Windows, and Linux shells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignProfile {
    pub platform: DesignPlatform,
    pub dark_mode: bool,
    pub accessibility: AccessibilityPrefs,
    pub radii: CornerRadiusScale,
    pub smoked_pill: TintedGlassSpec,
    pub gemstone_pill: TintedGlassSpec,
    pub chrome_uses_os_material: bool,
    pub preferred_window_backdrop: String,
}

impl DesignProfile {
    /// Resolve the canonical [`DesignProfile`] for `platform`, theme polarity, and accessibility flags.
    pub fn resolve(
        platform: DesignPlatform,
        dark_mode: bool,
        prefs: AccessibilityPrefs,
    ) -> Self {
        design_profile_for(platform, dark_mode, prefs)
    }

    /// Look up the resolved [`TintedGlassSpec`] for a given [`PillWeight`].
    pub fn pill_spec(&self, weight: PillWeight) -> &TintedGlassSpec {
        match weight {
            PillWeight::Smoked => &self.smoked_pill,
            PillWeight::Gemstone => &self.gemstone_pill,
        }
    }

    /// Returns `true` when `material` should render with translucency/OS glass under this profile.
    pub fn material_uses_translucency(&self, material: SurfaceMaterial) -> bool {
        if self.accessibility.prefers_opaque() {
            return false;
        }
        match material {
            SurfaceMaterial::SolidCanvas => false,
            SurfaceMaterial::ChromeBackdrop => self.chrome_uses_os_material,
            SurfaceMaterial::FloatingChrome => true,
            SurfaceMaterial::PopoverSurface => matches!(self.platform, DesignPlatform::Macos),
            SurfaceMaterial::TintedGlassPill(_) => true,
        }
    }
}

/// Resolve the canonical pure-native [`DesignProfile`] for a target OS, theme mode, and
/// OS accessibility preferences (`reduce_transparency` / `high_contrast`).
pub fn design_profile_for(
    platform: DesignPlatform,
    dark_mode: bool,
    prefs: AccessibilityPrefs,
) -> DesignProfile {
    let opaque = prefs.prefers_opaque();
    let (chrome_uses_os_material, preferred_window_backdrop) = if opaque {
        (false, "solid")
    } else {
        match platform {
            DesignPlatform::Macos => (true, "hudWindow"),
            DesignPlatform::Windows => (false, "solid"),
            DesignPlatform::Linux => (false, "tonal"),
        }
    };

    DesignProfile {
        platform,
        dark_mode,
        accessibility: prefs,
        radii: CornerRadiusScale::for_platform(platform),
        smoked_pill: TintedGlassSpec::smoked(dark_mode, prefs),
        gemstone_pill: TintedGlassSpec::gemstone(dark_mode, prefs),
        chrome_uses_os_material,
        preferred_window_backdrop: preferred_window_backdrop.to_string(),
    }
}

/// The 18 locales matching `src/i18n/locales/*`.
pub const SUPPORTED_LOCALES: &[&str] = &[
    "ar", "cs", "de", "en", "es", "fa", "fr", "it", "ja-JP", "ko-KR", "nl", "pl", "pt-BR", "ru",
    "tr", "vi", "zh-CN", "zh-TW",
];

pub fn is_rtl_locale(locale: &str) -> bool {
    let base = locale
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(base.as_str(), "ar" | "fa" | "he" | "ur")
}

/// Loaded i18n JSON namespaces from `src/i18n/locales/<locale>/*.json` with English fallback.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocaleBundle {
    pub locale: String,
    pub rtl: bool,
    pub locales_root: Option<PathBuf>,
    pub strings: std::collections::HashMap<String, String>,
}

impl LocaleBundle {
    pub fn load_from_dir(locales_root: &Path, locale: &str) -> Self {
        let mut strings = std::collections::HashMap::new();
        for lang in ["en", locale] {
            let dir = locales_root.join(lang);
            if !dir.is_dir() {
                continue;
            }
            for ns in [
                "common",
                "dialogs",
                "editor",
                "launch",
                "settings",
                "shortcuts",
                "timeline",
            ] {
                let path = dir.join(format!("{ns}.json"));
                if let Ok(raw) = std::fs::read_to_string(&path) {
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                        flatten_json_strings(ns, &val, &mut strings);
                    }
                }
            }
        }
        Self {
            locale: locale.to_string(),
            rtl: is_rtl_locale(locale),
            locales_root: Some(locales_root.to_path_buf()),
            strings,
        }
    }

    pub fn get<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.strings
            .get(key)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback)
    }
}

/// Discover `src/i18n/locales` or packaged `locales/` across common dev/installed paths.
pub fn resolve_locale_bundle(locales_dir: Option<&Path>, locale: &str) -> LocaleBundle {
    if let Some(dir) = locales_dir {
        if dir.is_dir() {
            return LocaleBundle::load_from_dir(dir, locale);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().take(5) {
            for candidate in [ancestor.join("locales"), ancestor.join("src/i18n/locales")] {
                if candidate.is_dir() {
                    return LocaleBundle::load_from_dir(&candidate, locale);
                }
            }
        }
    }
    for rel in [
        "src/i18n/locales",
        "../src/i18n/locales",
        "../../src/i18n/locales",
    ] {
        let p = Path::new(rel);
        if p.is_dir() {
            return LocaleBundle::load_from_dir(p, locale);
        }
    }
    #[cfg(any(debug_assertions, test))]
    {
        let manifest_locales =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../src/i18n/locales");
        if manifest_locales.is_dir() {
            return LocaleBundle::load_from_dir(&manifest_locales, locale);
        }
    }
    LocaleBundle {
        locale: locale.to_string(),
        rtl: is_rtl_locale(locale),
        locales_root: None,
        strings: Default::default(),
    }
}

fn flatten_json_strings(
    prefix: &str,
    val: &serde_json::Value,
    out: &mut std::collections::HashMap<String, String>,
) {
    match val {
        serde_json::Value::String(s) => {
            out.insert(prefix.to_string(), s.clone());
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                flatten_json_strings(&format!("{prefix}.{k}"), v, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brand_matches_the_mark_and_keeps_dark_ink_in_both_themes() {
        let mark = include_str!("../../../src/assets/openscreen-mark.svg");
        assert!(mark.contains(r##"fill="#009C65""##));
        assert_eq!(mark.matches(" Z").count(), 6, "official mark must have 6 aperture blades");
        assert_eq!(
            mark.matches("A14 14").count(),
            18,
            "6 blades x 3 corners must preserve 1.4% rounding on 1000x1000 viewBox"
        );
        let css = include_str!("../../../design/tokens/v4.css");
        assert!(css.contains("--brand: #009c65;"));
        assert!(css.contains("--accent: #009c65;"));
        let legacy_brand = concat!("--brand: #", "10b981");
        assert!(!css.contains(legacy_brand));
        for tokens in [ThemeTokens::light(), ThemeTokens::dark()] {
            assert_eq!(tokens.brand, RgbaColor::from_hex(0x009c65, 1.0));
            assert_eq!(tokens.accent_on, RgbaColor::from_hex(0x0a0d12, 1.0));
            assert_eq!(tokens.accent_soft.with_alpha(1.0), tokens.brand);
            assert_eq!(tokens.accent_border.with_alpha(1.0), tokens.brand);
            assert!(tokens.mode.clip_highlight().g > tokens.brand.g);
        }
    }

    #[test]
    fn promoted_semantic_pill_colors_and_json_backwards_compatibility() {
        let dark = ThemeTokens::dark();
        let light = ThemeTokens::light();

        assert_eq!(dark.audio_pill, RgbaColor::from_hex(0xf472b6, 1.0));
        assert_eq!(light.audio_pill, RgbaColor::from_hex(0xec4899, 1.0));
        assert_eq!(dark.layout_pill, RgbaColor::from_hex(0xa855f7, 1.0));
        assert_eq!(light.layout_pill, RgbaColor::from_hex(0x9333ea, 1.0));
        assert_eq!(dark.ai_violet, RgbaColor::from_hex(0x9361e3, 1.0));
        assert_eq!(light.ai_violet, RgbaColor::from_hex(0x7c3aed, 1.0));

        // Verify camelCase JSON keys & full round-trip while preserving all existing keys.
        let json = serde_json::to_string(&dark).expect("serialize dark ThemeTokens");
        for expected_key in [
            "\"mode\":\"dark\"",
            "\"bg\":",
            "\"brand\":",
            "\"playhead\":",
            "\"zoom\":",
            "\"annotation\":",
            "\"speed\":",
            "\"danger\":",
            "\"audioPill\":",
            "\"layoutPill\":",
            "\"aiViolet\":",
            "\"topbarH\":",
            "\"bottomH\":",
        ] {
            assert!(json.contains(expected_key), "missing key {expected_key} in {json}");
        }
        let roundtrip: ThemeTokens =
            serde_json::from_str(&json).expect("deserialize dark ThemeTokens");
        assert_eq!(roundtrip, dark);

        // Legacy payload missing the 3 promoted pill fields still deserializes cleanly.
        let mut legacy_val: serde_json::Value = serde_json::to_value(dark).unwrap();
        let obj = legacy_val.as_object_mut().unwrap();
        obj.remove("audioPill");
        obj.remove("layoutPill");
        obj.remove("aiViolet");
        let parsed: ThemeTokens =
            serde_json::from_value(legacy_val).expect("legacy ThemeTokens JSON should deserialize");
        assert_eq!(parsed.audio_pill, dark.audio_pill);
        assert_eq!(parsed.layout_pill, dark.layout_pill);
        assert_eq!(parsed.ai_violet, dark.ai_violet);
    }

    #[test]
    fn concentric_inner_math_matches_os_geometry_and_clamps() {
        // macOS FloatingInspector rail: r=16, pad=6 -> btn=10
        assert_eq!(CornerRadiusScale::concentric_inner(16.0, 6.0, 4.0), 10.0);
        assert_eq!(concentric_inner(16.0, 6.0, 4.0), 10.0);
        // macOS FloatingHUD bar: r=17, pad=7 -> btn=10
        assert_eq!(concentric_inner(17.0, 7.0, 4.0), 10.0);
        // Clamping to min_radius when outer - pad < min_radius
        assert_eq!(concentric_inner(8.0, 6.0, 4.0), 4.0);
        // Never returns negative radius
        assert_eq!(concentric_inner(4.0, 10.0, 0.0), 0.0);
        assert_eq!(concentric_inner(2.0, 10.0, -4.0), 0.0);

        // Every platform's HUD scale obeys exact concentric HUD geometry.
        for platform in DesignPlatform::ALL {
            let radii = CornerRadiusScale::for_platform(platform);
            assert_eq!(
                CornerRadiusScale::concentric_inner(radii.hud_bar, radii.hud_pad, 4.0),
                radii.hud_button,
                "HUD radii must be concentric on {:?}",
                platform
            );
            assert_eq!(radii.badge, 9999.0);
        }
    }

    #[test]
    fn design_profile_matrix_platforms_modes_and_accessibility() {
        let accessibility_cases = [
            AccessibilityPrefs {
                reduce_transparency: false,
                high_contrast: false,
            },
            AccessibilityPrefs {
                reduce_transparency: true,
                high_contrast: false,
            },
            AccessibilityPrefs {
                reduce_transparency: false,
                high_contrast: true,
            },
            AccessibilityPrefs {
                reduce_transparency: true,
                high_contrast: true,
            },
        ];

        for platform in DesignPlatform::ALL {
            for dark_mode in [true, false] {
                for prefs in accessibility_cases {
                    let profile = design_profile_for(platform, dark_mode, prefs);
                    assert_eq!(profile, DesignProfile::resolve(platform, dark_mode, prefs));
                    assert_eq!(profile.platform, platform);
                    assert_eq!(profile.dark_mode, dark_mode);
                    assert_eq!(profile.accessibility, prefs);
                    assert_eq!(profile.radii, CornerRadiusScale::for_platform(platform));
                    assert_eq!(profile.pill_spec(PillWeight::Smoked), &profile.smoked_pill);
                    assert_eq!(
                        profile.pill_spec(PillWeight::Gemstone),
                        &profile.gemstone_pill
                    );

                    // Video stage / work canvas is ALWAYS 100% solid opaque.
                    assert!(!profile.material_uses_translucency(SurfaceMaterial::SolidCanvas));

                    if prefs.prefers_opaque() {
                        // Strict opaque accessibility fallback across all 3 platforms & both pill weights.
                        assert!(!profile.chrome_uses_os_material);
                        assert_eq!(profile.preferred_window_backdrop, "solid");
                        for weight in [PillWeight::Smoked, PillWeight::Gemstone] {
                            let spec = profile.pill_spec(weight);
                            assert!(spec.opaque_fallback);
                            assert_eq!(spec.fill_top_alpha, 1.0);
                            assert_eq!(spec.fill_bot_alpha, 1.0);
                            assert_eq!(spec.selected_fill_top_alpha, 1.0);
                            assert_eq!(spec.selected_fill_bot_alpha, 1.0);
                            assert_eq!(spec.sheen_top_alpha, 0.0);
                            assert_eq!(spec.sheen_stop, 0.0);
                            assert_eq!(spec.rim_top_alpha, 1.0);
                            assert_eq!(spec.rim_bot_alpha, 1.0);
                            assert_eq!(spec.base_rim_width(), 1.5);
                            assert_eq!(spec.selected_rim_width, 2.0);
                            assert_eq!(spec.glow_alpha, 0.0);
                            assert_eq!(spec.ink_polarity, InkPolarity::OpaqueDarkInk);
                            assert_eq!(
                                spec.ink_polarity.color(),
                                RgbaColor::from_hex(0x0b1220, 1.0)
                            );
                        }
                        for mat in [
                            SurfaceMaterial::SolidCanvas,
                            SurfaceMaterial::ChromeBackdrop,
                            SurfaceMaterial::FloatingChrome,
                            SurfaceMaterial::PopoverSurface,
                            SurfaceMaterial::TintedGlassPill(PillWeight::Smoked),
                            SurfaceMaterial::TintedGlassPill(PillWeight::Gemstone),
                        ] {
                            assert!(!profile.material_uses_translucency(mat));
                        }
                    } else {
                        // Normal mode: OS-adapted chrome & strict WCAG AAA ink polarity on pills.
                        match platform {
                            DesignPlatform::Macos => {
                                assert!(profile.chrome_uses_os_material);
                                assert_eq!(profile.preferred_window_backdrop, "hudWindow");
                                assert_eq!(profile.radii.panel, 16.0);
                                assert_eq!(profile.radii.hud_bar, 17.0);
                                assert_eq!(profile.radii.hud_pad, 7.0);
                                assert_eq!(profile.radii.hud_button, 10.0);
                                assert_eq!(profile.radii.timeline_clip, 12.0);
                                assert_eq!(profile.radii.timeline_region, 8.0);
                                assert!(
                                    profile.material_uses_translucency(SurfaceMaterial::ChromeBackdrop)
                                );
                                assert!(
                                    profile.material_uses_translucency(SurfaceMaterial::PopoverSurface)
                                );
                            }
                            DesignPlatform::Windows => {
                                assert!(!profile.chrome_uses_os_material);
                                assert_eq!(profile.preferred_window_backdrop, "solid");
                                assert_eq!(profile.radii.window, 8.0);
                                assert_eq!(profile.radii.panel, 8.0);
                                assert_eq!(profile.radii.control, 4.0);
                                assert_eq!(profile.radii.timeline_clip, 8.0);
                                assert_eq!(profile.radii.timeline_region, 6.0);
                                assert_eq!(profile.radii.tooltip, 4.0);
                                assert!(
                                    !profile.material_uses_translucency(SurfaceMaterial::ChromeBackdrop)
                                );
                                assert!(
                                    profile.material_uses_translucency(SurfaceMaterial::FloatingChrome)
                                );
                            }
                            DesignPlatform::Linux => {
                                assert!(!profile.chrome_uses_os_material);
                                assert_eq!(profile.preferred_window_backdrop, "tonal");
                                assert_eq!(profile.radii.window, 12.0);
                                assert_eq!(profile.radii.panel, 12.0);
                                assert_eq!(profile.radii.control, 6.0);
                                assert_eq!(profile.radii.hud_bar, 16.0);
                                assert_eq!(profile.radii.timeline_clip, 10.0);
                                assert_eq!(profile.radii.tooltip, 6.0);
                                assert!(
                                    !profile.material_uses_translucency(SurfaceMaterial::ChromeBackdrop)
                                );
                                assert!(
                                    profile.material_uses_translucency(SurfaceMaterial::FloatingChrome)
                                );
                            }
                        }

                        // Smoked pill polarity: WCAG AAA (>9:1 dark, >7.5:1 light)
                        assert!(!profile.smoked_pill.opaque_fallback);
                        assert_eq!(profile.smoked_pill.base_rim_width(), 1.0);
                        assert!(profile.smoked_pill.sheen_top_alpha > 0.0);
                        assert!(
                            profile.smoked_pill.selected_fill_top_alpha
                                > profile.smoked_pill.fill_top_alpha
                        );
                        if dark_mode {
                            assert_eq!(profile.smoked_pill.ink_polarity, InkPolarity::LightOnDark);
                            assert_eq!(
                                profile.smoked_pill.ink_polarity.color(),
                                RgbaColor::from_hex(0xffffff, 0.95)
                            );
                        } else {
                            assert_eq!(profile.smoked_pill.ink_polarity, InkPolarity::DarkOnLight);
                            assert_eq!(
                                profile.smoked_pill.ink_polarity.color(),
                                RgbaColor::from_hex(0x0f172a, 1.0)
                            );
                        }

                        // Gemstone pill: dense fill (> smoked), opaque dark ink for emerald/amber clips
                        assert!(!profile.gemstone_pill.opaque_fallback);
                        assert!(
                            profile.gemstone_pill.fill_top_alpha
                                > profile.smoked_pill.fill_top_alpha
                        );
                        assert_eq!(
                            profile.gemstone_pill.ink_polarity,
                            InkPolarity::OpaqueDarkInk
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn design_profile_and_surface_material_json_camel_case_roundtrip() {
        let profile = design_profile_for(
            DesignPlatform::Macos,
            true,
            AccessibilityPrefs {
                reduce_transparency: false,
                high_contrast: false,
            },
        );
        let json = serde_json::to_string(&profile).expect("serialize DesignProfile");
        for expected in [
            "\"platform\":\"macos\"",
            "\"darkMode\":true",
            "\"accessibility\":{\"reduceTransparency\":false,\"highContrast\":false}",
            "\"radii\":{",
            "\"hudBar\":17.0",
            "\"hudPad\":7.0",
            "\"hudButton\":10.0",
            "\"timelineClip\":12.0",
            "\"timelineRegion\":8.0",
            "\"smokedPill\":{",
            "\"fillTopAlpha\":0.25",
            "\"inkPolarity\":\"lightOnDark\"",
            "\"opaqueFallback\":false",
            "\"gemstonePill\":{",
            "\"chromeUsesOsMaterial\":true",
            "\"preferredWindowBackdrop\":\"hudWindow\"",
        ] {
            assert!(json.contains(expected), "missing {expected} in {json}");
        }
        let decoded: DesignProfile =
            serde_json::from_str(&json).expect("deserialize DesignProfile");
        assert_eq!(decoded, profile);

        for mat in [
            SurfaceMaterial::SolidCanvas,
            SurfaceMaterial::ChromeBackdrop,
            SurfaceMaterial::FloatingChrome,
            SurfaceMaterial::PopoverSurface,
            SurfaceMaterial::TintedGlassPill(PillWeight::Smoked),
            SurfaceMaterial::TintedGlassPill(PillWeight::Gemstone),
        ] {
            let s = serde_json::to_string(&mat).unwrap();
            let back: SurfaceMaterial = serde_json::from_str(&s).unwrap();
            assert_eq!(back, mat);
        }
        assert_eq!(
            serde_json::to_string(&SurfaceMaterial::SolidCanvas).unwrap(),
            "\"solidCanvas\""
        );
        assert_eq!(
            serde_json::to_string(&SurfaceMaterial::TintedGlassPill(PillWeight::Smoked)).unwrap(),
            "{\"tintedGlassPill\":\"smoked\"}"
        );
    }

    #[test]
    fn parse_design_platform_accepts_canonical_and_rejects_unknown() {
        assert_eq!(parse_design_platform("macos"), Some(DesignPlatform::Macos));
        assert_eq!(parse_design_platform("MacOS"), Some(DesignPlatform::Macos));
        assert_eq!(
            parse_design_platform(" windows "),
            Some(DesignPlatform::Windows)
        );
        assert_eq!(parse_design_platform("LINUX"), Some(DesignPlatform::Linux));
        assert_eq!(parse_design_platform(""), None);
        assert_eq!(parse_design_platform("freebsd"), None);
    }
}
