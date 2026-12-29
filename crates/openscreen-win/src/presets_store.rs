//! Windows adapter over cross-platform `openscreen_app::presets_store`.

pub use openscreen_app::presets_store::*;

use crate::ui_model::EditorPilotState;

/// Snapshot `EditorPilotState`'s current visual/camera/cursor appearance into a
/// portable [`StylePresetAppearance`] for saving or updating a style preset.
pub fn appearance_from_editor_state(state: &EditorPilotState) -> StylePresetAppearance {
    StylePresetAppearance {
        wallpaper_value: state.wallpaper_value.clone(),
        wallpaper_motion: state.wallpaper_motion,
        bg_blur_pct: state.bg_blur_pct,
        aspect_ratio: state.aspect_ratio.clone(),
        frame_style: state.frame_style,
        frame_theme: state.frame_theme,
        shadow_level: state.shadow_level,
        padding_pct: state.padding_pct,
        roundness_px: state.roundness_px,
        motion_blur_pct: state.motion_blur_pct,
        cam_preset: state.cam_layout_preset,
        cam_shape: state.cam_mask_shape,
        cam_anchor: state.cam_anchor,
        cam_size_pct: state.cam_size_pct,
        cam_bg_mode: state.cam_bg_mode,
        cam_shadow: state.cam_shadow_level,
        cursor_theme: state.cursor_theme.to_owned(),
        cursor_size: state.cursor_size_pct,
        cursor_smooth: state.cursor_smoothing,
        cursor_3d: state.cursor_3d,
        click_bounce: state.cursor_click_bounce,
        click_impact: state.click_impact,
        loudness_preset: Some(state.loudness_preset),
        lut_preset: if state.lut_preset == openscreen_core::lut::LUT_PRESET_NONE {
            None
        } else {
            Some(state.lut_preset.clone())
        },
        lut_custom_path: state.lut_custom_path.clone(),
        lut_intensity: (state.lut_intensity_pct / 100.0).clamp(0.0, 1.0),
    }
}
