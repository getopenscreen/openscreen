//! Portable scene asset path resolution (wallpapers, clips, cursor theme sprites,
//! and MediaPipe selfie-segmentation ONNX model paths).

use std::path::Path;

use openscreen_core::scene::{SceneBackground, SceneCursorSprite, SceneDescription};

pub use crate::settings_store::{
    ensure_onnx_runtime_env, onnx_segmentation_ready,
    resolve_bundled_asset_path as resolve_scene_asset_path, resolve_cursor_sprite_entries,
    resolve_onnx_runtime_dll, resolve_selfie_segmentation_model,
};

/// Resolve wallpaper, clip paths, cursor sprites, and selfie-segmentation ONNX model paths
/// in-place before passing a [`SceneDescription`] to a platform compositor backend.
pub fn resolve_scene_assets_in_place(scene_desc: &mut SceneDescription) {
    if let SceneBackground::Image { ref mut path, .. } = scene_desc.background {
        *path = resolve_scene_asset_path(path);
    }
    for clip in &mut scene_desc.clips {
        clip.screen_path = resolve_scene_asset_path(&clip.screen_path);
        if !clip.webcam_path.is_empty() {
            clip.webcam_path = resolve_scene_asset_path(&clip.webcam_path);
        }
    }
    if scene_desc.cursor.cursor_sprites.is_empty() {
        for entry in resolve_cursor_sprite_entries(&scene_desc.cursor.theme) {
            scene_desc.cursor.cursor_sprites.insert(
                entry.state.to_owned(),
                SceneCursorSprite {
                    path: entry.path,
                    hotspot_x: entry.hotspot_x,
                    hotspot_y: entry.hotspot_y,
                    sculpt: entry.sculpt,
                    glass: entry.glass,
                },
            );
        }
    } else {
        for sprite in scene_desc.cursor.cursor_sprites.values_mut() {
            sprite.path = resolve_scene_asset_path(&sprite.path);
        }
    }
    if let Some(eff) = scene_desc.webcam_effect.as_mut() {
        if eff.mode != "none" {
            let needs_model = eff
                .model_path
                .as_deref()
                .is_none_or(|p| !Path::new(p).is_file());
            if needs_model {
                if let Some(model) = resolve_selfie_segmentation_model() {
                    eff.model_path = Some(model.to_string_lossy().into_owned());
                }
            }
            if let Some(SceneBackground::Image { ref mut path, .. }) = eff.background {
                *path = resolve_scene_asset_path(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::create_empty_document;
    use openscreen_core::scene::{build_scene_description, SceneOutput};

    #[test]
    fn resolve_scene_assets_populates_cursor_sprites_when_bundled_assets_exist() {
        let doc = create_empty_document("sa", "Scene Assets", "2026-12-12T00:00:00Z");
        let mut scene = build_scene_description(
            &doc,
            SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(60.0),
            },
        );
        resolve_scene_assets_in_place(&mut scene);
        // Should never panic; when run inside the repo checkout, bundled cursor PNGs resolve cleanly.
        for sprite in scene.cursor.cursor_sprites.values() {
            assert!(Path::new(&sprite.path).is_file(), "missing {}", sprite.path);
        }
    }
}
