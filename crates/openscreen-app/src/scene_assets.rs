//! Portable scene asset path resolution (wallpapers, clips, cursor theme sprites,
//! and MediaPipe selfie-segmentation ONNX model paths).

use std::collections::BTreeSet;
use std::path::Path;

use openscreen_core::document::AxcutDocument;
use openscreen_core::scene::{
    SceneBackground, SceneClickHit, SceneClickSound, SceneCursorSprite, SceneDescription,
};
use serde::Deserialize;

pub use crate::settings_store::{
    ensure_onnx_runtime_env, onnx_segmentation_ready,
    resolve_bundled_asset_path as resolve_scene_asset_path, resolve_cursor_sprite_entries,
    resolve_onnx_runtime_dll, resolve_selfie_segmentation_model,
};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCursorPoint {
    time_ms: f64,
    #[serde(default)]
    interaction_type: Option<String>,
    #[serde(default, alias = "cursor_type", alias = "shape")]
    cursor_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawCursorEnvelope {
    samples: Vec<RawCursorPoint>,
}

fn load_cursor_points_for_media(media_path: &str) -> Vec<RawCursorPoint> {
    let resolved = resolve_scene_asset_path(media_path);
    let p = Path::new(&resolved);
    let mut candidates = vec![
        Path::new(&format!("{resolved}.cursor.json")).to_path_buf(),
        p.with_extension("cursor.json"),
    ];
    if let (Some(parent), Some(stem)) = (p.parent(), p.file_stem().and_then(|s| s.to_str())) {
        candidates.push(parent.join(format!("{stem}.cursor.json")));
    }
    for cand in candidates {
        if let Ok(raw) = std::fs::read_to_string(&cand) {
            if let Ok(env) = serde_json::from_str::<RawCursorEnvelope>(&raw) {
                return env.samples;
            }
            if let Ok(pts) = serde_json::from_str::<Vec<RawCursorPoint>>(&raw) {
                return pts;
            }
        }
    }
    Vec::new()
}

/// Extract distinct non-arrow cursor shape ids observed in the document's cursor sidecars (`CHK-3`).
pub fn collect_recorded_cursor_types(doc: &AxcutDocument) -> Vec<String> {
    let mut found = BTreeSet::new();
    for asset in &doc.assets {
        for pt in load_cursor_points_for_media(&asset.original_path) {
            if let Some(ty) = pt.cursor_type.as_deref().map(str::trim) {
                if !ty.is_empty() && !ty.eq_ignore_ascii_case("arrow") && !ty.eq_ignore_ascii_case("default") {
                    found.insert(ty.to_ascii_lowercase());
                }
            }
        }
    }
    found.into_iter().collect()
}

/// Build `SceneClickSound` (press + release hits on programme time) matching `src/lib/ai-edition/clickSound.ts` (`CHK-3`).
pub fn build_click_sound_for_document(doc: &AxcutDocument, gain_db: f32) -> SceneClickSound {
    const MAX_RELEASE_GAP_MS: f64 = 600.0;
    const FALLBACK_RELEASE_MS: f64 = 110.0;
    const DOUBLE_TAP_MS: f64 = 90.0;

    let down_path = resolve_scene_asset_path("sounds/click-down.wav");
    let up_path = resolve_scene_asset_path("sounds/click-up.wav");
    let gain_scale = 10.0_f32.powf(gain_db.clamp(-24.0, 0.0) / 20.0);

    let mut visible_clips = openscreen_core::scene::resolve_visible_clips(doc);
    visible_clips.sort_by(|a, b| a.timeline_start_sec.total_cmp(&b.timeline_start_sec));
    let speeds = openscreen_core::audio_live::doc_speed_spans(doc);

    let mut hits: Vec<SceneClickHit> = Vec::new();
    let mut programme_cursor_sec = 0.0_f64;

    for clip in &visible_clips {
        let clip_dur = (clip.source_end_sec.unwrap_or(clip.source_start_sec + (clip.timeline_end_sec - clip.timeline_start_sec))
            - clip.source_start_sec)
            .max(0.0);
        let raw_span = openscreen_core::timeline::segment_raw_span_sec(clip, &doc.timeline.clips);
        if let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) {
            let mut pts = load_cursor_points_for_media(&asset.original_path);
            pts.sort_by(|a, b| a.time_ms.total_cmp(&b.time_ms));
            let releases: Vec<f64> = pts
                .iter()
                .filter(|p| p.interaction_type.as_deref() == Some("mouseup") && p.time_ms.is_finite())
                .map(|p| p.time_ms)
                .collect();

            let mut push_src = |src_ms: f64, base_gain: f32, release: bool| {
                if !src_ms.is_finite() || src_ms < 0.0 {
                    return;
                }
                let src_sec = src_ms / 1000.0;
                let src_end = clip.source_start_sec + clip_dur;
                if src_sec < clip.source_start_sec || src_sec > src_end {
                    return;
                }
                let raw_sec = raw_span.start_sec + (src_sec - clip.source_start_sec);
                let t = programme_cursor_sec
                    + openscreen_core::timeline::output_duration_of_raw_span(
                        raw_span.start_sec,
                        raw_sec,
                        &speeds,
                    );
                hits.push(SceneClickHit {
                    time_sec: t.max(0.0),
                    gain: (base_gain * gain_scale).clamp(0.0, 2.0),
                    release,
                });
            };

            for pt in &pts {
                let kind = pt.interaction_type.as_deref().unwrap_or("");
                if !matches!(kind, "click" | "double-click" | "right-click" | "middle-click") {
                    continue;
                }
                let base_gain = if matches!(kind, "right-click" | "middle-click") {
                    0.85_f32
                } else {
                    1.0_f32
                };
                push_src(pt.time_ms, base_gain, false);
                if kind == "double-click" {
                    push_src(pt.time_ms + DOUBLE_TAP_MS, base_gain, false);
                }
                let rel_ms = releases
                    .iter()
                    .copied()
                    .find(|&ms| ms > pt.time_ms && ms <= pt.time_ms + MAX_RELEASE_GAP_MS)
                    .unwrap_or(pt.time_ms + FALLBACK_RELEASE_MS);
                push_src(rel_ms, base_gain * 0.7, true);
            }
        }
        programme_cursor_sec += openscreen_core::timeline::output_duration_of_raw_span(
            raw_span.start_sec,
            raw_span.start_sec + clip_dur,
            &speeds,
        );
    }

    hits.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    SceneClickSound {
        down_path: if Path::new(&down_path).is_file() {
            down_path
        } else {
            String::new()
        },
        up_path: if Path::new(&up_path).is_file() {
            up_path
        } else {
            String::new()
        },
        hits,
    }
}

/// Populate `scene_desc.click_sound` and apply `cursorAsArrow` overrides from `doc.legacy_editor`
/// after resolving bundled scene assets (`CHK-3`).
pub fn resolve_scene_assets_for_document(doc: &AxcutDocument, scene_desc: &mut SceneDescription) {
    resolve_scene_assets_in_place(scene_desc);

    let legacy = doc.legacy_editor.as_ref().and_then(|v| v.as_object());
    let click_sound_on = legacy
        .and_then(|m| m.get("cursorClickSound"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if scene_desc.cursor.show && click_sound_on {
        let gain_db = legacy
            .and_then(|m| m.get("cursorClickSoundGainDb"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as f32;
        scene_desc.click_sound = build_click_sound_for_document(doc, gain_db);
    } else {
        scene_desc.click_sound = SceneClickSound::default();
    }

    if let Some(arr) = legacy.and_then(|m| m.get("cursorAsArrow")).and_then(|v| v.as_array()) {
        if let Some(arrow_sprite) = scene_desc.cursor.cursor_sprites.get("arrow").cloned() {
            for item in arr {
                if let Some(shape) = item.as_str() {
                    let key = shape.trim().to_ascii_lowercase();
                    if !key.is_empty() && key != "arrow" {
                        scene_desc
                            .cursor
                            .cursor_sprites
                            .insert(key, arrow_sprite.clone());
                    }
                }
            }
        }
    }
}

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

    #[test]
    fn build_click_sound_honors_trims_and_speed_regions() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen-click-speed-{}",
            openscreen_core::store::next_unique_id("t")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let video_path = dir.join("take.mp4");
        std::fs::write(&video_path, b"stub").unwrap();
        let sidecar_path = format!("{}.cursor.json", video_path.display());
        std::fs::write(
            &sidecar_path,
            serde_json::json!({
                "samples": [
                    { "timeMs": 1000.0, "interactionType": "click" },
                    { "timeMs": 1100.0, "interactionType": "mouseup" },
                    { "timeMs": 2500.0, "interactionType": "click" },
                    { "timeMs": 2600.0, "interactionType": "mouseup" },
                    { "timeMs": 4000.0, "interactionType": "click" },
                    { "timeMs": 4100.0, "interactionType": "mouseup" },
                    { "timeMs": 8000.0, "interactionType": "click" },
                    { "timeMs": 8100.0, "interactionType": "mouseup" }
                ]
            })
            .to_string(),
        )
        .unwrap();

        let mut doc = create_empty_document("cs", "Click Speed", "2026-12-18T12:00:00Z");
        doc.assets.push(
            serde_json::from_value(serde_json::json!({
                "id": "a1",
                "kind": "video",
                "label": "take.mp4",
                "originalPath": video_path.to_string_lossy().into_owned(),
                "durationSec": 10.0,
                "video": { "width": 1280, "height": 720, "fps": 30.0 }
            }))
            .unwrap(),
        );
        doc.timeline.clips.push(
            serde_json::from_value(serde_json::json!({
                "id": "c1",
                "assetId": "a1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 10.0,
                "timelineStartSec": 0.0,
                "timelineEndSec": 10.0,
                "origin": "user"
            }))
            .unwrap(),
        );
        // Trim [2..3s] and 2.0x speed over [0..6s]:
        //   click@1.0s -> 0.50s (release@1.1s -> 0.55s)
        //   click@2.5s -> suppressed (trimmed)
        //   click@4.0s -> [0..2]@2x (1.0s) + [3..4]@2x (0.5s) = 1.50s (release -> 1.55s)
        //   click@8.0s -> [0..2]@2x (1.0s) + [3..6]@2x (1.5s) + [6..8]@1x (2.0s) = 4.50s (release -> 4.60s)
        doc.timeline.trim_ranges.push(openscreen_core::document::AxcutTrimRange {
            id: "t1".into(),
            asset_id: "a1".into(),
            clip_id: Some("c1".into()),
            start_sec: 2.0,
            end_sec: 3.0,
            reason: "cut".into(),
            origin: openscreen_core::document::RegionOrigin::User,
        });
        doc.legacy_editor = Some(serde_json::json!({
            "speedRegions": [{ "id": "s1", "clipId": "c1", "startMs": 0, "endMs": 6000, "speed": 2.0 }],
            "cursorShow": true,
            "cursorClickSound": true
        }));

        let cs = build_click_sound_for_document(&doc, 0.0);
        let presses: Vec<f64> = cs.hits.iter().filter(|h| !h.release).map(|h| h.time_sec).collect();
        let releases: Vec<f64> = cs.hits.iter().filter(|h| h.release).map(|h| h.time_sec).collect();
        assert_eq!(presses.len(), 3, "trimmed click must be omitted: {presses:?}");
        assert!((presses[0] - 0.50).abs() < 1e-6, "press 0: {presses:?}");
        assert!((presses[1] - 1.50).abs() < 1e-6, "press 1: {presses:?}");
        assert!((presses[2] - 4.50).abs() < 1e-6, "press 2: {presses:?}");
        assert!((releases[0] - 0.55).abs() < 1e-6, "release 0: {releases:?}");
        assert!((releases[1] - 1.55).abs() < 1e-6, "release 1: {releases:?}");
        assert!((releases[2] - 4.60).abs() < 1e-6, "release 2: {releases:?}");

        // Turning cursorShow off suppresses all click hits in resolved scene.
        doc.legacy_editor.as_mut().unwrap()["cursorShow"] = serde_json::json!(false);
        let mut scene = build_scene_description(
            &doc,
            SceneOutput { width: 1280, height: 720, fps: Some(30.0) },
        );
        resolve_scene_assets_for_document(&doc, &mut scene);
        assert!(scene.click_sound.hits.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
