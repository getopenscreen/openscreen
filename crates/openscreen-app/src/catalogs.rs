//! Canonical cross-platform UI palettes, ranges, caption catalogs, and media model catalogs.
//!
//! Single source of truth consumed by Windows (`openscreen-win`), Linux (`openscreen-linux`),
//! and macOS SwiftUI (via `os_app_ui_catalogs_json`). Eliminates per-OS drift across shadow
//! intensities, wallpaper ordering, gradient/color presets, slider bounds, and model IDs.

use serde::Serialize;

use crate::settings_store::TRANSLATION_LANGUAGES;
use crate::style_types::ShadowLevelKind;

/// Exact wallpaper picker order matching v2.5 `src/lib/wallpaper.ts` (`WALLPAPER_ORDER`).
pub const WALLPAPER_ORDER: [u8; 18] = [
    11, 1, 3, 4, 5, 6, 7, 8, 9, 10, 2, 12, 13, 14, 15, 16, 17, 18,
];

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GradientPresetSpec {
    pub css: &'static str,
    pub start_rgb: u32,
    pub end_rgb: u32,
    pub angle_deg: f32,
}

/// Exact 16 curated gradients matching v2.5 `RightPanes.tsx` `GRAD_PRESETS`.
pub const GRADIENT_PRESETS: &[GradientPresetSpec] = &[
    GradientPresetSpec {
        css: "linear-gradient(135deg, #eaebed, #bcc0c6)",
        start_rgb: 0xeaebed,
        end_rgb: 0xbcc0c6,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #3b82f6, #8b5cf6)",
        start_rgb: 0x3b82f6,
        end_rgb: 0x8b5cf6,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #8b5cf6, #ec4899)",
        start_rgb: 0x8b5cf6,
        end_rgb: 0xec4899,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #f97316, #ec4899)",
        start_rgb: 0xf97316,
        end_rgb: 0xec4899,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #f59e0b, #f97316)",
        start_rgb: 0xf59e0b,
        end_rgb: 0xf97316,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #10b981, #3b82f6)",
        start_rgb: 0x10b981,
        end_rgb: 0x3b82f6,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #22c55e, #10b981)",
        start_rgb: 0x22c55e,
        end_rgb: 0x10b981,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #6b7280, #16171d)",
        start_rgb: 0x6b7280,
        end_rgb: 0x16171d,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #ec4899, #ef4444)",
        start_rgb: 0xec4899,
        end_rgb: 0xef4444,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #3b82f6, #22c55e)",
        start_rgb: 0x3b82f6,
        end_rgb: 0x22c55e,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #8b5cf6, #3b82f6)",
        start_rgb: 0x8b5cf6,
        end_rgb: 0x3b82f6,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #f59e0b, #ef4444)",
        start_rgb: 0xf59e0b,
        end_rgb: 0xef4444,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #16171d, #1e293b)",
        start_rgb: 0x16171d,
        end_rgb: 0x1e293b,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #34d399, #3b82f6)",
        start_rgb: 0x34d399,
        end_rgb: 0x3b82f6,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #ef4444, #8b5cf6)",
        start_rgb: 0xef4444,
        end_rgb: 0x8b5cf6,
        angle_deg: 135.0,
    },
    GradientPresetSpec {
        css: "linear-gradient(135deg, #bcc0c6, #eaebed)",
        start_rgb: 0xbcc0c6,
        end_rgb: 0xeaebed,
        angle_deg: 135.0,
    },
];

/// Exact 16 curated solid background colors matching v2.5 `RightPanes.tsx` `COLOR_PALETTE`.
pub const SOLID_COLOR_PRESETS: &[(&str, u32)] = &[
    ("#16171d", 0x16171d),
    ("#6b7280", 0x6b7280),
    ("#bcc0c6", 0xbcc0c6),
    ("#eaebed", 0xeaebed),
    ("#ffffff", 0xffffff),
    ("#10b981", 0x10b981),
    ("#0ea371", 0x0ea371),
    ("#34d399", 0x34d399),
    ("#f59e0b", 0xf59e0b),
    ("#ef4444", 0xef4444),
    ("#3b82f6", 0x3b82f6),
    ("#8b5cf6", 0x8b5cf6),
    ("#ec4899", 0xec4899),
    ("#f97316", 0xf97316),
    ("#22c55e", 0x22c55e),
    ("#1e293b", 0x1e293b),
];

/// Exact 16 ColorField quick swatches matching v2.5 `ColorField.tsx:22-39`.
pub const COLOR_FIELD_PRESETS: &[(&str, u32)] = &[
    ("#ffffff", 0xffffff),
    ("#bcc0c6", 0xbcc0c6),
    ("#6b7280", 0x6b7280),
    ("#16171d", 0x16171d),
    ("#0f172a", 0x0f172a),
    ("#10b981", 0x10b981),
    ("#22c55e", 0x22c55e),
    ("#3b82f6", 0x3b82f6),
    ("#0ea5e9", 0x0ea5e9),
    ("#6366f1", 0x6366f1),
    ("#8b5cf6", 0x8b5cf6),
    ("#ec4899", 0xec4899),
    ("#f43f5e", 0xf43f5e),
    ("#ef4444", 0xef4444),
    ("#f97316", 0xf97316),
    ("#f59e0b", 0xf59e0b),
];

/// Exact 7 fixed aspect ratio presets matching v2.5 `ASPECT_RATIO_PRESETS` (UI prepends `"auto"`).
pub const FIXED_ASPECT_RATIO_PRESETS: &[&str] =
    &["16:9", "9:16", "1:1", "4:3", "4:5", "16:10", "10:16"];

pub const ANNOTATION_COLOR_PRESETS: &[&str] = &[
    "#ffffff", "#000000", "#ef4444", "#f97316", "#eab308", "#10b981", "#3b82f6", "#a855f7",
];

pub const CAPTION_TEXT_COLOR_PRESETS: &[&str] = &[
    "#ffffff", "#fde047", "#34d399", "#38bdf8", "#fb7185", "#111111",
];

pub const CAPTION_PLATE_COLOR_PRESETS: &[&str] = &["#000000", "#0f172a", "#1e1b4b", "#ffffff"];

pub const WEBCAM_BG_COLOR_PRESETS: &[&str] = &[
    "#10b981", "#0f172a", "#1e293b", "#3b82f6", "#6366f1", "#ec4899", "#f97316", "#ffffff",
];

pub const CAPTION_FONT_FAMILIES: &[&str] = &["Inter", "Geist", "Oswald", "Georgia"];

/// Canonical 18 caption translation target languages `(code, native_label)`.
pub const CAPTION_LANGUAGES: &[(&str, &str)] = TRANSLATION_LANGUAGES;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionAnchorSpec {
    pub anchor_v: &'static str,
    pub anchor_h: &'static str,
    pub en_label: &'static str,
    pub fr_label: &'static str,
}

pub const CAPTION_ANCHORS: &[CaptionAnchorSpec] = &[
    CaptionAnchorSpec {
        anchor_v: "top",
        anchor_h: "left",
        en_label: "↖ Top L",
        fr_label: "↖ Haut G",
    },
    CaptionAnchorSpec {
        anchor_v: "top",
        anchor_h: "center",
        en_label: "↑ Top",
        fr_label: "↑ Haut",
    },
    CaptionAnchorSpec {
        anchor_v: "top",
        anchor_h: "right",
        en_label: "↗ Top R",
        fr_label: "↗ Haut D",
    },
    CaptionAnchorSpec {
        anchor_v: "bottom",
        anchor_h: "left",
        en_label: "↙ Bot L",
        fr_label: "↙ Bas G",
    },
    CaptionAnchorSpec {
        anchor_v: "bottom",
        anchor_h: "center",
        en_label: "↓ Bottom",
        fr_label: "↓ Bas",
    },
    CaptionAnchorSpec {
        anchor_v: "bottom",
        anchor_h: "right",
        en_label: "↘ Bot R",
        fr_label: "↘ Bas D",
    },
];

/// Canonical slider bounds & defaults across all 3 OS inspectors.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleRanges {
    pub screen_padding_pct_min: u32,
    pub screen_padding_pct_max: u32,
    pub screen_padding_pct_default: u32,
    pub screen_roundness_px_min: u32,
    pub screen_roundness_px_max: u32,
    pub screen_roundness_px_default: u32,
    pub cam_size_pct_min: u32,
    pub cam_size_pct_max: u32,
    pub cam_size_pct_default: u32,
    pub cam_roundness_pct_min: u32,
    pub cam_roundness_pct_max: u32,
    pub cam_roundness_default_square: f64,
    pub cam_roundness_default_rectangle: f64,
    pub cam_crop_min_side: f64,
    pub cursor_size_min: f64,
    pub cursor_size_max: f64,
    pub cursor_size_default: f64,
}

pub const DEFAULT_STYLE_RANGES: StyleRanges = StyleRanges {
    screen_padding_pct_min: 0,
    screen_padding_pct_max: 100,
    screen_padding_pct_default: 50,
    screen_roundness_px_min: 0,
    screen_roundness_px_max: 64,
    screen_roundness_px_default: 40,
    cam_size_pct_min: 15,
    cam_size_pct_max: 60,
    cam_size_pct_default: 40,
    cam_roundness_pct_min: 0,
    cam_roundness_pct_max: 100,
    cam_roundness_default_square: openscreen_core::style_math::DEFAULT_WEBCAM_ROUNDNESS_SQUARE,
    cam_roundness_default_rectangle:
        openscreen_core::style_math::DEFAULT_WEBCAM_ROUNDNESS_RECTANGLE,
    cam_crop_min_side: openscreen_core::style_math::WEBCAM_FREE_MIN_CROP_SIZE,
    cursor_size_min: 0.5,
    cursor_size_max: 6.0,
    cursor_size_default: 3.6,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FalMediaModelSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

pub const FAL_VOICE_MODELS: &[FalMediaModelSpec] = &[
    FalMediaModelSpec {
        id: "minimax-2.8-hd",
        label: "MiniMax Speech 2.8 HD",
        hint: "Best voice cloning & multilingual speech",
    },
    FalMediaModelSpec {
        id: "chatterbox-multilingual",
        label: "Chatterbox Multilingual",
        hint: "Fast open-source voice cloning (23 languages)",
    },
    FalMediaModelSpec {
        id: "qwen3-tts-1.7b",
        label: "Qwen 3 TTS 1.7B",
        hint: "Natural voice cloning & expressive cadence",
    },
    FalMediaModelSpec {
        id: "elevenlabs-v4-turbo",
        label: "ElevenLabs v4 Turbo",
        hint: "Fast preset voice (no cloning)",
    },
    FalMediaModelSpec {
        id: "elevenlabs-v4",
        label: "ElevenLabs v4",
        hint: "Expressive preset voice (no cloning)",
    },
];

pub const FAL_LIPSYNC_MODELS: &[FalMediaModelSpec] = &[
    FalMediaModelSpec {
        id: "sync-lipsync-v2",
        label: "Sync LipSync v2",
        hint: "Clean & natural webcam lip-sync",
    },
    FalMediaModelSpec {
        id: "sync-lipsync-v2-pro",
        label: "Sync LipSync v2 Pro",
        hint: "Studio-grade detail & facial alignment",
    },
    FalMediaModelSpec {
        id: "sync-lipsync-1.9",
        label: "Sync LipSync 1.9",
        hint: "Fast economical lip-sync",
    },
];

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct ColorPresetDto {
    hex: &'static str,
    rgb: u32,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct LanguageDto {
    code: &'static str,
    label: &'static str,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShadowLevelsDto {
    none: f64,
    light: f64,
    medium: f64,
    strong: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CaptionCatalogDto {
    text_colors: &'static [&'static str],
    plate_colors: &'static [&'static str],
    font_families: &'static [&'static str],
    languages: Vec<LanguageDto>,
    anchors: &'static [CaptionAnchorSpec],
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiCatalogsSnapshot {
    pub wallpaper_order: [u8; 18],
    pub gradients: &'static [GradientPresetSpec],
    solid_colors: Vec<ColorPresetDto>,
    color_field_presets: Vec<ColorPresetDto>,
    pub aspect_presets: &'static [&'static str],
    pub annotation_colors: &'static [&'static str],
    pub webcam_bg_colors: &'static [&'static str],
    shadow_levels: ShadowLevelsDto,
    pub ranges: StyleRanges,
    caption_catalog: CaptionCatalogDto,
    pub fal_voice_models: &'static [FalMediaModelSpec],
    #[serde(rename = "falLipSyncModels")]
    pub fal_lipsync_models: &'static [FalMediaModelSpec],
}

/// Build the one-shot startup JSON catalog snapshot exported via `os_app_ui_catalogs_json`.
pub fn ui_catalogs_snapshot() -> UiCatalogsSnapshot {
    UiCatalogsSnapshot {
        wallpaper_order: WALLPAPER_ORDER,
        gradients: GRADIENT_PRESETS,
        solid_colors: SOLID_COLOR_PRESETS
            .iter()
            .map(|&(hex, rgb)| ColorPresetDto { hex, rgb })
            .collect(),
        color_field_presets: COLOR_FIELD_PRESETS
            .iter()
            .map(|&(hex, rgb)| ColorPresetDto { hex, rgb })
            .collect(),
        aspect_presets: FIXED_ASPECT_RATIO_PRESETS,
        annotation_colors: ANNOTATION_COLOR_PRESETS,
        webcam_bg_colors: WEBCAM_BG_COLOR_PRESETS,
        shadow_levels: ShadowLevelsDto {
            none: ShadowLevelKind::None.intensity(),
            light: ShadowLevelKind::Light.intensity(),
            medium: ShadowLevelKind::Medium.intensity(),
            strong: ShadowLevelKind::Strong.intensity(),
        },
        ranges: DEFAULT_STYLE_RANGES,
        caption_catalog: CaptionCatalogDto {
            text_colors: CAPTION_TEXT_COLOR_PRESETS,
            plate_colors: CAPTION_PLATE_COLOR_PRESETS,
            font_families: CAPTION_FONT_FAMILIES,
            languages: CAPTION_LANGUAGES
                .iter()
                .map(|&(code, label)| LanguageDto { code, label })
                .collect(),
            anchors: CAPTION_ANCHORS,
        },
        fal_voice_models: FAL_VOICE_MODELS,
        fal_lipsync_models: FAL_LIPSYNC_MODELS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_catalog_counts_and_values_match_v25() {
        assert_eq!(WALLPAPER_ORDER.len(), 18);
        assert_eq!(WALLPAPER_ORDER[0], 11);
        assert_eq!(WALLPAPER_ORDER[10], 2);
        assert_eq!(GRADIENT_PRESETS.len(), 16);
        assert_eq!(SOLID_COLOR_PRESETS.len(), 16);
        assert_eq!(COLOR_FIELD_PRESETS.len(), 16);
        assert_eq!(FIXED_ASPECT_RATIO_PRESETS.len(), 7);
        assert_eq!(CAPTION_LANGUAGES.len(), 18);
        assert_eq!(CAPTION_ANCHORS.len(), 6);
        assert_eq!(FAL_VOICE_MODELS.len(), 5);
        assert_eq!(FAL_LIPSYNC_MODELS.len(), 3);
    }

    #[test]
    fn shadow_levels_and_style_ranges_match_ssot() {
        assert_eq!(ShadowLevelKind::None.intensity(), 0.0);
        assert_eq!(ShadowLevelKind::Light.intensity(), 0.3);
        assert_eq!(ShadowLevelKind::Medium.intensity(), 0.6);
        assert_eq!(ShadowLevelKind::Strong.intensity(), 0.9);
        assert_eq!(ShadowLevelKind::from_intensity(0.0), ShadowLevelKind::None);
        assert_eq!(ShadowLevelKind::from_intensity(0.3), ShadowLevelKind::Light);
        assert_eq!(ShadowLevelKind::from_intensity(0.6), ShadowLevelKind::Medium);
        assert_eq!(ShadowLevelKind::from_intensity(0.9), ShadowLevelKind::Strong);

        assert_eq!(DEFAULT_STYLE_RANGES.screen_roundness_px_max, 64);
        assert_eq!(DEFAULT_STYLE_RANGES.screen_roundness_px_default, 40);
        assert_eq!(DEFAULT_STYLE_RANGES.cam_size_pct_min, 15);
        assert_eq!(DEFAULT_STYLE_RANGES.cam_size_pct_max, 60);
        assert_eq!(DEFAULT_STYLE_RANGES.cam_size_pct_default, 40);
        assert_eq!(DEFAULT_STYLE_RANGES.cam_crop_min_side, 0.15);
        assert_eq!(DEFAULT_STYLE_RANGES.cursor_size_min, 0.5);
        assert_eq!(DEFAULT_STYLE_RANGES.cursor_size_max, 6.0);
        assert_eq!(DEFAULT_STYLE_RANGES.cursor_size_default, 3.6);
    }

    #[test]
    fn snapshot_serializes_with_expected_camel_case_keys() {
        let val = serde_json::to_value(ui_catalogs_snapshot()).expect("serialize");
        assert!(val.get("wallpaperOrder").is_some());
        assert!(val.get("gradients").is_some());
        assert!(val.get("solidColors").is_some());
        assert!(val.get("colorFieldPresets").is_some());
        assert!(val.get("aspectPresets").is_some());
        assert!(val.get("shadowLevels").is_some());
        assert!(val.get("ranges").is_some());
        assert!(val.get("captionCatalog").is_some());
        assert!(val.get("falVoiceModels").is_some());
        assert!(val.get("falLipSyncModels").is_some());
    }
}
