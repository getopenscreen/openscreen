//! Windows 11 / 10 Fluent 2 native window/chrome design helpers and OS accessibility queries.
//!
//! Zero third-party dependencies: queries `HKCU\...\Personalize\EnableTransparency` directly
//! via `advapi32.dll!RegGetValueW` and High Contrast via `SystemParametersInfoW(SPI_GETHIGHCONTRAST)`.

use crate::theme::{
    design_profile_for, AccessibilityPrefs, DesignPlatform, DesignProfile, RgbaColor, ThemeMode,
    ThemeTokens,
};

/// Sentinel `COLORREF` (`DWMWA_COLOR_DEFAULT`) restoring the system-managed window frame border
/// (used automatically in High Contrast mode so Windows draws its accessibility frame color).
pub const DWMWA_COLOR_DEFAULT: u32 = 0xFFFF_FFFF;

/// Interpret `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\EnableTransparency`.
///
/// Windows writes `0` when "Transparency effects" is turned off, `1` when enabled, and may omit
/// the value on clean profiles. Only an explicit `0` activates `reduce_transparency`.
pub const fn parse_enable_transparency_dword(value: Option<u32>) -> bool {
    matches!(value, Some(0))
}

/// Resolve the canonical Windows [`DesignProfile`] from theme polarity and accessibility prefs.
pub fn windows_design_profile(dark_mode: bool, prefs: AccessibilityPrefs) -> DesignProfile {
    design_profile_for(DesignPlatform::Windows, dark_mode, prefs)
}

/// Convert an [`RgbaColor`] into a Win32 `COLORREF` (`0x00BBGGRR`).
pub fn rgba_to_colorref(c: RgbaColor) -> u32 {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u32;
    r | (g << 8) | (b << 16)
}

/// Compute a subtle Fluent 2 `DWMWA_BORDER_COLOR` matching the active OpenScreen theme.
/// In High Contrast mode, returns [`DWMWA_COLOR_DEFAULT`] so Windows keeps its accessibility frame.
pub fn dwm_border_colorref(theme: ThemeMode, prefs: AccessibilityPrefs) -> u32 {
    if prefs.high_contrast {
        return DWMWA_COLOR_DEFAULT;
    }
    let tokens = ThemeTokens::for_mode(theme);
    rgba_to_colorref(tokens.border_hi)
}

/// Resolved Direct2D parameters for a Fluent 2 translucent floating surface (HUD bar, popovers,
/// notice toasts, tooltips) with automatic opaque/high-contrast fallback.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluentSurfaceSpec {
    pub fill_top: RgbaColor,
    pub fill_bot: RgbaColor,
    pub sheen_top: RgbaColor,
    pub sheen_stop: f32,
    pub draw_sheen: bool,
    pub border_top: RgbaColor,
    pub border_mid: RgbaColor,
    pub border_bot: RgbaColor,
    pub border_width: f32,
    pub opaque: bool,
}

/// User-selectable HUD glass preset (`Adaptive` default; `SolidWhite` and `LiquidWhite` retained).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HudGlassTheme {
    #[default]
    Adaptive,
    SolidWhite,
    LiquidWhite,
}

impl HudGlassTheme {
    pub const fn next(self) -> Self {
        match self {
            Self::Adaptive => Self::SolidWhite,
            Self::SolidWhite => Self::LiquidWhite,
            Self::LiquidWhite => Self::Adaptive,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Adaptive => "Adaptive",
            Self::SolidWhite => "Solid Glass",
            Self::LiquidWhite => "Liquid Glass",
        }
    }

    pub const fn is_dark_glass(self, opaque: bool, sampled_dark: bool) -> bool {
        if opaque {
            false
        } else {
            matches!(self, Self::Adaptive) && sampled_dark
        }
    }
}

/// Resolve the Direct2D surface for the visible floating HUD pill bar (`hud.bar_rect`).
/// Keeps `hud_hwnd` DirectComposition per-pixel transparent without DWM acrylic bleed.
pub const fn resolve_fluent_hud_bar_surface(prefs: AccessibilityPrefs) -> FluentSurfaceSpec {
    resolve_adaptive_hud_bar_surface(prefs, false)
}

/// Resolve HUD pill bar surface honoring user glass preset (`Adaptive` / `SolidWhite` / `LiquidWhite`).
pub const fn resolve_hud_bar_surface(
    prefs: AccessibilityPrefs,
    theme: HudGlassTheme,
    sampled_dark: bool,
) -> FluentSurfaceSpec {
    if prefs.prefers_opaque() {
        return resolve_adaptive_hud_bar_surface(prefs, false);
    }
    match theme {
        HudGlassTheme::Adaptive => resolve_adaptive_hud_bar_surface(prefs, sampled_dark),
        HudGlassTheme::SolidWhite => FluentSurfaceSpec {
            fill_top: RgbaColor::from_hex(0xffffff, 0.93),
            fill_bot: RgbaColor::from_hex(0xf8fafc, 0.91),
            sheen_top: RgbaColor::from_hex(0xffffff, 0.25),
            sheen_stop: 0.36,
            draw_sheen: true,
            border_top: RgbaColor::from_hex(0x0f172a, 0.14),
            border_mid: RgbaColor::from_hex(0x0f172a, 0.12),
            border_bot: RgbaColor::from_hex(0x0f172a, 0.10),
            border_width: 1.0,
            opaque: false,
        },
        HudGlassTheme::LiquidWhite => FluentSurfaceSpec {
            fill_top: RgbaColor::from_hex(0xffffff, 0.72),
            fill_bot: RgbaColor::from_hex(0xffffff, 0.42),
            sheen_top: RgbaColor::from_hex(0xffffff, 0.60),
            sheen_stop: 0.46,
            draw_sheen: true,
            border_top: RgbaColor::from_hex(0x0f172a, 0.12),
            border_mid: RgbaColor::from_hex(0x0f172a, 0.10),
            border_bot: RgbaColor::from_hex(0x0f172a, 0.08),
            border_width: 1.2,
            opaque: false,
        },
    }
}

/// Resolve Adaptive Smart Glass surface for the HUD pill bar based on sampled desktop luminance.
pub const fn resolve_adaptive_hud_bar_surface(
    prefs: AccessibilityPrefs,
    dark_backdrop: bool,
) -> FluentSurfaceSpec {
    if prefs.prefers_opaque() {
        let rim = RgbaColor::from_hex(0x0f172a, 1.0);
        FluentSurfaceSpec {
            fill_top: RgbaColor::from_hex(0xffffff, 1.0),
            fill_bot: RgbaColor::from_hex(0xffffff, 1.0),
            sheen_top: RgbaColor::from_hex(0xffffff, 0.0),
            sheen_stop: 0.0,
            draw_sheen: false,
            border_top: rim,
            border_mid: rim,
            border_bot: rim,
            border_width: 1.5,
            opaque: true,
        }
    } else if dark_backdrop {
        FluentSurfaceSpec {
            fill_top: RgbaColor::from_hex(0xffffff, 0.22),
            fill_bot: RgbaColor::from_hex(0xffffff, 0.10),
            sheen_top: RgbaColor::from_hex(0xffffff, 0.18),
            sheen_stop: 0.40,
            draw_sheen: true,
            border_top: RgbaColor::from_hex(0xffffff, 0.38),
            border_mid: RgbaColor::from_hex(0xffffff, 0.26),
            border_bot: RgbaColor::from_hex(0xffffff, 0.18),
            border_width: 1.0,
            opaque: false,
        }
    } else {
        FluentSurfaceSpec {
            fill_top: RgbaColor::from_hex(0xffffff, 0.86),
            fill_bot: RgbaColor::from_hex(0xf8fafc, 0.84),
            sheen_top: RgbaColor::from_hex(0xffffff, 0.35),
            sheen_stop: 0.42,
            draw_sheen: true,
            border_top: RgbaColor::from_hex(0x0f172a, 0.16),
            border_mid: RgbaColor::from_hex(0x0f172a, 0.12),
            border_bot: RgbaColor::from_hex(0x0f172a, 0.10),
            border_width: 1.0,
            opaque: false,
        }
    }
}

/// Resolve the Direct2D surface for floating HUD popovers (`SourcePicker`, `DeviceSettings`, `LanguageMenu`).
pub const fn resolve_fluent_hud_popover_surface(prefs: AccessibilityPrefs) -> FluentSurfaceSpec {
    resolve_adaptive_hud_popover_surface(prefs, false)
}

/// Resolve Adaptive Smart Glass surface for HUD popovers based on sampled desktop luminance.
pub const fn resolve_adaptive_hud_popover_surface(
    prefs: AccessibilityPrefs,
    dark_backdrop: bool,
) -> FluentSurfaceSpec {
    if prefs.prefers_opaque() {
        let rim = RgbaColor::from_hex(0x0f172a, 1.0);
        FluentSurfaceSpec {
            fill_top: RgbaColor::from_hex(0xffffff, 1.0),
            fill_bot: RgbaColor::from_hex(0xffffff, 1.0),
            sheen_top: RgbaColor::from_hex(0xffffff, 0.0),
            sheen_stop: 0.0,
            draw_sheen: false,
            border_top: rim,
            border_mid: rim,
            border_bot: rim,
            border_width: 1.5,
            opaque: true,
        }
    } else if dark_backdrop {
        FluentSurfaceSpec {
            fill_top: RgbaColor::from_hex(0x161b24, 0.92),
            fill_bot: RgbaColor::from_hex(0x11151d, 0.94),
            sheen_top: RgbaColor::from_hex(0xffffff, 0.08),
            sheen_stop: 0.28,
            draw_sheen: true,
            border_top: RgbaColor::from_hex(0xffffff, 0.22),
            border_mid: RgbaColor::from_hex(0xffffff, 0.16),
            border_bot: RgbaColor::from_hex(0xffffff, 0.12),
            border_width: 1.0,
            opaque: false,
        }
    } else {
        FluentSurfaceSpec {
            fill_top: RgbaColor::from_hex(0xffffff, 0.92),
            fill_bot: RgbaColor::from_hex(0xf8fafc, 0.90),
            sheen_top: RgbaColor::from_hex(0xffffff, 0.28),
            sheen_stop: 0.28,
            draw_sheen: true,
            border_top: RgbaColor::from_hex(0x0f172a, 0.14),
            border_mid: RgbaColor::from_hex(0x0f172a, 0.11),
            border_bot: RgbaColor::from_hex(0x0f172a, 0.09),
            border_width: 1.0,
            opaque: false,
        }
    }
}

/// Resolve the Direct2D surface for floating HUD hover tooltips & compact glass pills.
pub const fn resolve_fluent_hud_tooltip_surface(prefs: AccessibilityPrefs) -> FluentSurfaceSpec {
    resolve_adaptive_hud_tooltip_surface(prefs, false)
}

/// Resolve Adaptive Smart Glass surface for HUD hover tooltips based on sampled desktop luminance.
pub const fn resolve_adaptive_hud_tooltip_surface(
    prefs: AccessibilityPrefs,
    dark_backdrop: bool,
) -> FluentSurfaceSpec {
    if prefs.prefers_opaque() {
        let rim = RgbaColor::from_hex(0x0f172a, 1.0);
        FluentSurfaceSpec {
            fill_top: RgbaColor::from_hex(0xffffff, 1.0),
            fill_bot: RgbaColor::from_hex(0xffffff, 1.0),
            sheen_top: RgbaColor::from_hex(0xffffff, 0.0),
            sheen_stop: 0.0,
            draw_sheen: false,
            border_top: rim,
            border_mid: rim,
            border_bot: rim,
            border_width: 1.5,
            opaque: true,
        }
    } else if dark_backdrop {
        FluentSurfaceSpec {
            fill_top: RgbaColor::from_hex(0x161b24, 0.90),
            fill_bot: RgbaColor::from_hex(0x12161e, 0.92),
            sheen_top: RgbaColor::from_hex(0xffffff, 0.0),
            sheen_stop: 0.0,
            draw_sheen: false,
            border_top: RgbaColor::from_hex(0xffffff, 0.20),
            border_mid: RgbaColor::from_hex(0xffffff, 0.16),
            border_bot: RgbaColor::from_hex(0xffffff, 0.14),
            border_width: 1.0,
            opaque: false,
        }
    } else {
        FluentSurfaceSpec {
            fill_top: RgbaColor::from_hex(0xffffff, 0.94),
            fill_bot: RgbaColor::from_hex(0xf8fafc, 0.92),
            sheen_top: RgbaColor::from_hex(0xffffff, 0.0),
            sheen_stop: 0.0,
            draw_sheen: false,
            border_top: RgbaColor::from_hex(0x0f172a, 0.12),
            border_mid: RgbaColor::from_hex(0x0f172a, 0.10),
            border_bot: RgbaColor::from_hex(0x0f172a, 0.08),
            border_width: 1.0,
            opaque: false,
        }
    }
}

/// Resolve a crisp 1px Fluent 2 directional top-specular hairline (`ControlElevationBorderBrush`)
/// for editor floating popovers, inspector cards, dropdowns, and modals.
///
/// Automatically widens to a solid 1.5px high-contrast stroke when `prefs.prefers_opaque()`.
pub const fn resolve_fluent_specular_border(
    tokens: &ThemeTokens,
    prefs: AccessibilityPrefs,
    elevated: bool,
) -> (RgbaColor, RgbaColor, RgbaColor, f32) {
    if prefs.prefers_opaque() {
        let hc = match tokens.mode {
            ThemeMode::Dark => RgbaColor::from_hex(0xd4dbe6, 1.0),
            ThemeMode::Light => RgbaColor::from_hex(0x0f172a, 1.0),
        };
        return (hc, hc, hc, 1.5);
    }
    match tokens.mode {
        ThemeMode::Dark => (
            if elevated {
                RgbaColor::from_hex(0xffffff, 0.06)
            } else {
                tokens.border
            },
            if elevated {
                tokens.border_hi
            } else {
                tokens.border
            },
            if elevated {
                tokens.border
            } else {
                tokens.border_soft
            },
            1.0,
        ),
        ThemeMode::Light => (
            RgbaColor::from_hex(0xffffff, 0.78),
            if elevated {
                tokens.border_hi
            } else {
                tokens.border
            },
            tokens.border_hi,
            1.0,
        ),
    }
}

/// Query Windows OS accessibility preferences (`EnableTransparency` registry DWORD and
/// `SPI_GETHIGHCONTRAST`). Call once on init and refresh on `WM_SETTINGCHANGE` / `WM_THEMECHANGED`.
#[cfg(windows)]
pub fn query_windows_accessibility_prefs() -> AccessibilityPrefs {
    AccessibilityPrefs {
        reduce_transparency: query_enable_transparency_disabled(),
        high_contrast: query_high_contrast_enabled(),
    }
}

/// Non-Windows fallback returning default preferences.
#[cfg(not(windows))]
pub fn query_windows_accessibility_prefs() -> AccessibilityPrefs {
    AccessibilityPrefs::default()
}

#[cfg(windows)]
fn query_enable_transparency_disabled() -> bool {
    use std::ffi::c_void;

    // `HKEY_CURRENT_USER` = `((HKEY)(ULONG_PTR)((LONG)0x80000001))` (sign-extended on x64).
    const HKEY_CURRENT_USER: isize = -2_147_483_647_i32 as isize;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    const ERROR_SUCCESS: i32 = 0;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }

    let sub_key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value_name: Vec<u16> = "EnableTransparency\0".encode_utf16().collect();

    let mut data: u32 = 1;
    let mut data_size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub_key.as_ptr(),
            value_name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut data_size,
        )
    };
    let parsed = if status == ERROR_SUCCESS && data_size == std::mem::size_of::<u32>() as u32 {
        Some(data)
    } else {
        None
    };
    parse_enable_transparency_dword(parsed)
}

#[cfg(windows)]
fn query_high_contrast_enabled() -> bool {
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };

    let mut hc = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some((&mut hc as *mut HIGHCONTRASTW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    ok && (hc.dwFlags & HCF_HIGHCONTRASTON) != Default::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{CornerRadiusScale, InkPolarity};

    #[test]
    fn windows_design_profile_resolves_fluent_radii_and_solid_editor_backdrop() {
        let normal = AccessibilityPrefs::default();
        let dark = windows_design_profile(true, normal);
        assert_eq!(dark.platform, DesignPlatform::Windows);
        assert!(dark.dark_mode);
        assert_eq!(
            dark.radii,
            CornerRadiusScale::for_platform(DesignPlatform::Windows)
        );
        assert_eq!(dark.radii.window, 8.0);
        assert_eq!(dark.radii.panel, 8.0);
        assert_eq!(dark.radii.popover, 8.0);
        assert_eq!(dark.radii.hud_bar, 12.0);
        assert_eq!(dark.radii.hud_pad, 6.0);
        assert_eq!(dark.radii.hud_button, 6.0);
        assert_eq!(dark.radii.control, 4.0);
        assert_eq!(dark.radii.timeline_clip, 8.0);
        assert_eq!(dark.radii.timeline_region, 6.0);
        assert_eq!(dark.radii.tooltip, 4.0);
        assert!(!dark.chrome_uses_os_material);
        assert_eq!(dark.preferred_window_backdrop, "solid");
        assert!(!dark.smoked_pill.opaque_fallback);
        assert_eq!(dark.smoked_pill.ink_polarity, InkPolarity::LightOnDark);

        let light = windows_design_profile(false, normal);
        assert!(!light.dark_mode);
        assert_eq!(light.smoked_pill.ink_polarity, InkPolarity::DarkOnLight);
    }

    #[test]
    fn enable_transparency_dword_parsing_handles_zero_nonzero_and_missing() {
        assert!(parse_enable_transparency_dword(Some(0)));
        assert!(!parse_enable_transparency_dword(Some(1)));
        assert!(!parse_enable_transparency_dword(Some(2)));
        assert!(!parse_enable_transparency_dword(None));
    }

    #[test]
    fn accessibility_opaque_fallback_disables_hud_translucency_and_widens_chrome_borders() {
        for prefs in [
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
        ] {
            for dark_mode in [true, false] {
                let profile = windows_design_profile(dark_mode, prefs);
                assert!(profile.accessibility.prefers_opaque());
                assert!(profile.smoked_pill.opaque_fallback);
                assert!(profile.gemstone_pill.opaque_fallback);

                let tokens = ThemeTokens::for_mode(if dark_mode {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                });

                let hud_bar = resolve_fluent_hud_bar_surface(prefs);
                assert!(hud_bar.opaque);
                assert_eq!(hud_bar.fill_top.a, 1.0);
                assert_eq!(hud_bar.fill_bot.a, 1.0);
                assert!(!hud_bar.draw_sheen);
                assert_eq!(hud_bar.border_width, 1.5);

                let hud_pop = resolve_fluent_hud_popover_surface(prefs);
                assert!(hud_pop.opaque);
                assert_eq!(hud_pop.fill_top.a, 1.0);
                assert_eq!(hud_pop.fill_bot.a, 1.0);
                assert!(!hud_pop.draw_sheen);
                assert_eq!(hud_pop.border_width, 1.5);

                let hud_tip = resolve_fluent_hud_tooltip_surface(prefs);
                assert!(hud_tip.opaque);
                assert_eq!(hud_tip.fill_top.a, 1.0);
                assert_eq!(hud_tip.border_width, 1.5);

                let (ed_top, _, ed_bot, ed_brd_w) =
                    resolve_fluent_specular_border(&tokens, prefs, true);
                assert_eq!(ed_top.a, 1.0);
                assert_eq!(ed_bot.a, 1.0);
                assert_eq!(ed_brd_w, 1.5);
            }
        }
    }

    #[test]
    fn fluent_hud_surfaces_and_specular_borders_have_valid_translucent_bounds() {
        let normal = AccessibilityPrefs::default();

        let hud_bar = resolve_fluent_hud_bar_surface(normal);
        assert!(!hud_bar.opaque);
        assert!(hud_bar.fill_top.a >= 0.84 && hud_bar.fill_top.a <= 0.88);
        assert!(hud_bar.fill_bot.a >= 0.84 && hud_bar.fill_bot.a <= 0.88);
        assert!(hud_bar.draw_sheen);
        assert_eq!(hud_bar.border_width, 1.0);
        assert!(hud_bar.border_top.a > hud_bar.border_bot.a);

        let hud_pop = resolve_fluent_hud_popover_surface(normal);
        assert!(!hud_pop.opaque);
        assert!(hud_pop.fill_top.a >= 0.88 && hud_pop.fill_top.a <= 0.94);
        assert_eq!(hud_pop.border_width, 1.0);
        assert!(hud_pop.border_top.a > hud_pop.border_bot.a);

        let dark_tokens = ThemeTokens::dark();
        let (top_d, mid_d, bot_d, w_d) = resolve_fluent_specular_border(&dark_tokens, normal, true);
        assert_eq!(w_d, 1.0);
        assert!(top_d.a > 0.0 && top_d.a <= 0.07);
        assert_eq!(mid_d, dark_tokens.border_hi);
        assert_eq!(bot_d, dark_tokens.border);

        let (top_flat, mid_flat, bot_flat, w_flat) =
            resolve_fluent_specular_border(&dark_tokens, normal, false);
        assert_eq!(w_flat, 1.0);
        assert_eq!(top_flat, dark_tokens.border);
        assert_eq!(mid_flat, dark_tokens.border);
        assert_eq!(bot_flat, dark_tokens.border_soft);

        let light_tokens = ThemeTokens::light();
        let (top_l, _, _, w_l) = resolve_fluent_specular_border(&light_tokens, normal, true);
        assert_eq!(w_l, 1.0);
        assert!(top_l.a > 0.70);
    }

    #[test]
    fn dwm_border_colorref_matches_bgr_layout_and_respects_high_contrast() {
        let normal = AccessibilityPrefs::default();
        // Dark `border_hi` = #3a4150 -> COLORREF 0x0050413a
        assert_eq!(dwm_border_colorref(ThemeMode::Dark, normal), 0x0050_413a);
        // Light `border_hi` = #cbd5e1 -> COLORREF 0x00e1d5cb
        assert_eq!(dwm_border_colorref(ThemeMode::Light, normal), 0x00e1_d5cb);
        // High Contrast restores Windows system default frame color
        assert_eq!(
            dwm_border_colorref(
                ThemeMode::Dark,
                AccessibilityPrefs {
                    reduce_transparency: false,
                    high_contrast: true,
                }
            ),
            DWMWA_COLOR_DEFAULT
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_live_accessibility_query_succeeds_without_panicking() {
        let prefs = query_windows_accessibility_prefs();
        let profile = windows_design_profile(true, prefs);
        assert_eq!(profile.accessibility, prefs);
        assert_eq!(profile.smoked_pill.opaque_fallback, prefs.prefers_opaque());
    }

    #[cfg(windows)]
    #[test]
    fn hud_direct2d_render_preserves_transparent_canvas_and_honors_opaque_accessibility_fallback() {
        let gpu = crate::win_gpu::ZeroCopyGpuPipeline::new().expect("ZeroCopyGpuPipeline::new");

        let mut hud = crate::ui_model::HudPilotState::bottom_centered(1920.0, 1080.0, false);
        let w = hud.bounds.width.round() as usize;
        // Sample an empty reserve corner `(4, 4)` well outside `bar_rect`, and a pure pill fill
        // pixel inside `bar_rect` (between `source_btn` right edge +59 and divider +65.5, mid-height
        // +27 so it stays strictly inside the 27px full-pill radius and below the top sheen).
        let bar_local_x = (hud.bar_rect.x - hud.bounds.x + 62.0).round() as usize;
        let bar_local_y = (hud.bar_rect.y - hud.bounds.y + 27.0).round() as usize;
        let reserve_idx = (4 * w + 4) * 4 + 3;
        let bar_idx = (bar_local_y * w + bar_local_x) * 4 + 3;

        // 1. Normal mode: reserve canvas alpha == 0, visible bar translucent (~0.86-0.88)
        hud.accessibility = AccessibilityPrefs::default();
        let normal_bgra = gpu.render_hud_bgra(&hud).expect("render normal HUD");
        assert_eq!(
            normal_bgra[reserve_idx], 0,
            "HUD reserve canvas outside bar_rect must remain 100% per-pixel transparent"
        );
        let normal_bar_a = normal_bgra[bar_idx];
        assert!(
            (200..=248).contains(&normal_bar_a),
            "normal HUD bar pixel should be cleanly translucent (~0.86-0.88), got alpha={normal_bar_a}"
        );

        // 2. Reduce Transparency / High Contrast: reserve still alpha == 0, bar becomes 100% opaque
        hud.accessibility = AccessibilityPrefs {
            reduce_transparency: true,
            high_contrast: false,
        };
        let opaque_bgra = gpu.render_hud_bgra(&hud).expect("render opaque HUD");
        assert_eq!(
            opaque_bgra[reserve_idx], 0,
            "HUD reserve canvas outside bar_rect must remain transparent even in opaque fallback"
        );
        assert_eq!(
            opaque_bgra[bar_idx], 255,
            "reduce_transparency must force HUD bar fill to 100% opaque (alpha=255)"
        );
    }
}
