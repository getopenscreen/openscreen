//! Scene wire contract & foundational `build_scene_description` builder.
//!
//! Aligned 1:1 with `crates/compositor/src/scene.rs` and `src/native/sceneDescription.ts`.
//! Every field serializes as `camelCase` JSON matching `Scene` in the compositor crate.

use std::collections::HashMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::captions::{
    caption_cues_to_scene_annotations, derive_caption_cues, read_caption_settings,
};
use crate::document::{
    AnnotationType, ArrowDirection, AudioTrackKind, AxcutAnnotationRegion, AxcutAsset, AxcutClip,
    AxcutDocument, BlurColor, BlurShape, BlurType, FontStyleKind, FontWeightKind, LayoutPreset,
    Rotation3DPreset, TextAlignKind, TextAnimationKind, TextDecorationKind, ZoomFocusMode,
};
use crate::timeline::{project_regions_to_source, resolve_playback_segments, RulerRegion};

/// Reference short-side pixels for `roundnessFrac` (`paramUnits.ts`).
pub const ROUNDNESS_REFERENCE_PX: f32 = 1080.0;

pub const MIN_ZOOM_SCALE: f64 = 1.0;
pub const MAX_ZOOM_SCALE: f64 = 5.0;

/// Non-linear ordinal zoom depth table (`src/lib/ai-edition/timeline/zoom-scale.ts`).
pub fn zoom_scale_for_depth(depth: u8) -> f64 {
    match depth {
        1 => 1.25,
        2 => 1.5,
        3 => 1.8,
        4 => 2.2,
        5 => 3.5,
        6 => 5.0,
        _ => 1.8,
    }
}

pub fn effective_zoom_scale(depth: u8, custom_scale: Option<f64>) -> f64 {
    if let Some(cs) = custom_scale {
        if cs.is_finite() {
            return cs.clamp(MIN_ZOOM_SCALE, MAX_ZOOM_SCALE);
        }
    }
    zoom_scale_for_depth(depth)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneClip {
    pub screen_path: String,
    pub webcam_path: String,
    pub source_start_sec: f64,
    pub source_end_sec: f64,
    pub webcam_offset_sec: f64,
    #[serde(default)]
    pub has_audio: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebcamPosition {
    pub cx: f32,
    pub cy: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneCrop {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedClipLayout {
    pub screen_rect: SceneRect,
    #[serde(default)]
    pub webcam_rect: Option<SceneRect>,
    #[serde(default)]
    pub screen_radius_frac: Option<f32>,
    #[serde(default)]
    pub webcam_radius_frac: Option<f32>,
    #[serde(default)]
    pub webcam_shape: Option<String>,
    #[serde(default)]
    pub screen_cover: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneLayout {
    pub preset: String,
    pub webcam_size: f32,
    pub webcam_shape: String,
    pub webcam_mirror: bool,
    pub webcam_position: Option<WebcamPosition>,
    pub webcam_reactive_zoom: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webcam_anchor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webcam_crop: Option<SceneCrop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webcam_rect: Option<SceneRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_rect: Option<SceneRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_radius_frac: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_cover: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_follow: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layout_by_clip: Vec<Option<ResolvedClipLayout>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webcam_radius_frac: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneLayoutRegion {
    pub clip_index: usize,
    pub start_sec: f32,
    pub end_sec: f32,
    pub preset: String,
    pub layout: ResolvedClipLayout,
    pub webcam_reactive_zoom: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_layout: Option<ResolvedClipLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_webcam_reactive_zoom: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_screen_clip_from_sec: Option<f32>,
    pub transition_start_sec: f32,
    pub transition_sec: f32,
}

fn deserialize_blur_amount<'de, D>(d: D) -> Result<f32, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum BlurInput {
        Switch(bool),
        Amount(f32),
    }
    Ok(match BlurInput::deserialize(d)? {
        BlurInput::Switch(on) => {
            if on {
                0.5
            } else {
                0.0
            }
        }
        BlurInput::Amount(a) => a.clamp(0.0, 1.0),
    })
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SceneFrame {
    Window,
    Laptop,
    Phone,
    Monitor,
    WindowLight,
    WindowDark,
    #[default]
    #[serde(other)]
    None,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SceneFrameTheme {
    #[default]
    Light,
    #[serde(other)]
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneEffects {
    pub padding: f32,
    #[serde(deserialize_with = "deserialize_blur_amount")]
    pub blur: f32,
    pub shadow: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webcam_shadow: Option<f32>,
    pub roundness_frac: f32,
    pub motion_blur: f32,
    #[serde(default)]
    pub frame: SceneFrame,
    #[serde(default)]
    pub frame_theme: SceneFrameTheme,
    #[serde(default = "default_true")]
    pub depth_of_field: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperMotion {
    Drift,
    Aurora,
    Waves,
    #[default]
    #[serde(other)]
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SceneBackground {
    Color {
        color: String,
    },
    Gradient {
        #[serde(rename = "angleDeg")]
        angle_deg: f32,
        stops: Vec<String>,
        #[serde(default)]
        offsets: Vec<f32>,
        #[serde(default)]
        motion: WallpaperMotion,
    },
    Image {
        path: String,
        #[serde(default)]
        motion: WallpaperMotion,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneZoomRegion {
    #[serde(default)]
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_index: Option<usize>,
    pub start_sec: f64,
    pub end_sec: f64,
    pub scale: f32,
    pub focus_x: f32,
    pub focus_y: f32,
    #[serde(default)]
    pub focus_mode: Option<String>,
    pub rotation: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub under_trim: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hide_cursor: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneSpeedRegion {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_index: Option<usize>,
    pub start_sec: f64,
    pub end_sec: f64,
    pub speed: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneCameraFullscreenRegion {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_index: Option<usize>,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub continues_before: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub continues_after: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneAnnotationText {
    pub content: String,
    pub color: String,
    pub background_color: String,
    pub font_size_rel: f32,
    pub font_family: String,
    pub font_weight: String,
    pub font_style: String,
    pub text_decoration: String,
    pub text_align: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_align: Option<String>,
    #[serde(default)]
    pub animation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneAnnotationFigure {
    pub direction: String,
    pub color: String,
    pub stroke_width: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneAnnotationPoint {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneAnnotationBlur {
    pub style: String,
    pub shape: String,
    pub color: String,
    pub intensity: f32,
    pub block_size: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freehand_points: Option<Vec<SceneAnnotationPoint>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneAnnotation {
    #[serde(default)]
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_index: Option<usize>,
    pub start_sec: f64,
    pub end_sec: f64,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default)]
    pub z_index: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<SceneAnnotationText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub figure: Option<SceneAnnotationFigure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur: Option<SceneAnnotationBlur>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShaderEffectTarget {
    #[default]
    Image,
    Text,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShaderParamType {
    Number,
    Toggle,
    Color,
    Point,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShaderParamDecl {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: ShaderParamType,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ShaderParamValue {
    Scalar(f32),
    Vector(Vec<f32>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderKeyframe {
    pub at_sec: f32,
    pub value: ShaderParamValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bezier: Option<[f32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spring: Option<f32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hold: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneShaderEffect {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_index: Option<usize>,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub programme_start_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub programme_end_sec: Option<f64>,
    #[serde(default)]
    pub target: ShaderEffectTarget,
    #[serde(default = "default_shader_contract")]
    pub contract: u32,
    pub code: String,
    #[serde(default)]
    pub params: Vec<ShaderParamDecl>,
    #[serde(default)]
    pub values: HashMap<String, ShaderParamValue>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub animate: HashMap<String, Vec<ShaderKeyframe>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

fn default_shader_contract() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneCursorSprite {
    pub path: String,
    pub hotspot_x: f32,
    pub hotspot_y: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sculpt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glass: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneCursor {
    pub show: bool,
    #[serde(default)]
    pub auto_hide: bool,
    pub size: f32,
    pub smoothing: f32,
    pub motion_blur: f32,
    pub click_bounce: f32,
    #[serde(default)]
    pub model3d: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub click_impact: bool,
    pub clip_to_bounds: bool,
    pub theme: String,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub cursor_sprites: HashMap<String, SceneCursorSprite>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneAudio {
    #[serde(default)]
    pub gain_db: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SceneAudioTrackKind {
    #[default]
    Music,
    Voiceover,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneAudioTrack {
    pub path: String,
    #[serde(default)]
    pub start_sec: f64,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub trim_start_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim_end_sec: Option<f64>,
    #[serde(default)]
    pub fade_in_sec: f64,
    #[serde(default)]
    pub fade_out_sec: f64,
    #[serde(default)]
    pub kind: SceneAudioTrackKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneClickHit {
    pub time_sec: f64,
    #[serde(default = "default_one")]
    pub gain: f32,
    #[serde(default)]
    pub release: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneClickSound {
    #[serde(default)]
    pub down_path: String,
    #[serde(default)]
    pub up_path: String,
    #[serde(default)]
    pub hits: Vec<SceneClickHit>,
}

fn default_one() -> f32 {
    1.0
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneOutput {
    pub width: u32,
    pub height: u32,
    pub fps: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneWebcamEffect {
    pub mode: String,
    #[serde(default)]
    pub blur_intensity: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<SceneBackground>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_path: Option<String>,
}

/// Complete serializable scene description consumed by `crates/compositor`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneDescription {
    pub clips: Vec<SceneClip>,
    pub layout: SceneLayout,
    pub effects: SceneEffects,
    pub background: SceneBackground,
    pub zoom_regions: Vec<SceneZoomRegion>,
    #[serde(default)]
    pub annotations: Vec<SceneAnnotation>,
    #[serde(default)]
    pub speed_regions: Vec<SceneSpeedRegion>,
    #[serde(default)]
    pub camera_fullscreen_regions: Vec<SceneCameraFullscreenRegion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layout_regions: Vec<SceneLayoutRegion>,
    pub cursor: SceneCursor,
    #[serde(default)]
    pub audio: SceneAudio,
    #[serde(default)]
    pub audio_tracks: Vec<SceneAudioTrack>,
    #[serde(default)]
    pub click_sound: SceneClickSound,
    #[serde(default)]
    pub crop_by_clip: Vec<Option<SceneCrop>>,
    #[serde(default)]
    pub rotation_by_clip: Vec<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webcam_effect: Option<SceneWebcamEffect>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shader_effects: Vec<SceneShaderEffect>,
    pub output: SceneOutput,
}

fn is_false(b: &bool) -> bool {
    !*b
}

// ---------------------------------------------------------------------------
// Document -> SceneDescription projection foundation
// ---------------------------------------------------------------------------

/// Resolve the ordered visible playback segments whose backing asset has a resolvable path
/// (`resolveVisibleClips` in `src/native/sceneDescription.ts`).
pub fn resolve_visible_clips(doc: &AxcutDocument) -> Vec<AxcutClip> {
    let assets: HashMap<&str, &AxcutAsset> =
        doc.assets.iter().map(|a| (a.id.as_str(), a)).collect();
    let mut segments = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
    segments.sort_by(|a, b| a.timeline_start_sec.total_cmp(&b.timeline_start_sec));
    segments
        .into_iter()
        .filter(|clip| {
            assets
                .get(clip.asset_id.as_str())
                .is_some_and(|a| !a.original_path.is_empty())
        })
        .collect()
}

/// Build the native multiclip stream (`buildNativeClipList` in `src/native/sceneDescription.ts`).
pub fn build_native_clip_list(doc: &AxcutDocument) -> Vec<SceneClip> {
    let assets: HashMap<&str, &AxcutAsset> =
        doc.assets.iter().map(|a| (a.id.as_str(), a)).collect();
    let recording_muted = doc
        .legacy_editor
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|m| m.get("recordingMuted"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let has_audio = !recording_muted;

    resolve_visible_clips(doc)
        .into_iter()
        .filter_map(|clip| {
            let asset = assets.get(clip.asset_id.as_str())?;
            let (webcam_path, webcam_offset_sec) = match &asset.camera_track {
                Some(cam) if cam.visible && !cam.source_path.is_empty() => {
                    (cam.source_path.clone(), cam.offset_ms as f64 / 1000.0)
                }
                _ => (String::new(), 0.0),
            };
            let source_end_sec = clip
                .source_end_sec
                .or(asset.duration_sec)
                .unwrap_or(clip.source_start_sec + (clip.timeline_end_sec - clip.timeline_start_sec));
            Some(SceneClip {
                screen_path: asset.original_path.clone(),
                webcam_path,
                source_start_sec: clip.source_start_sec,
                source_end_sec,
                webcam_offset_sec,
                has_audio,
            })
        })
        .collect()
}

impl RulerRegion for crate::document::AxcutZoomRegion {
    fn region_id(&self) -> &str {
        &self.id
    }
    fn start_ms(&self) -> f64 {
        self.start_ms
    }
    fn end_ms(&self) -> f64 {
        self.end_ms
    }
    fn clip_id(&self) -> Option<&str> {
        self.clip_id.as_deref()
    }
    fn source_start_sec(&self) -> Option<f64> {
        self.source_start_sec
    }
    fn source_end_sec(&self) -> Option<f64> {
        self.source_end_sec
    }
    fn identity_key(&self) -> String {
        let mut map = Map::new();
        map.insert("depth".to_owned(), Value::from(self.depth));
        map.insert(
            "focus".to_owned(),
            serde_json::json!({ "cx": self.focus.cx, "cy": self.focus.cy }),
        );
        if let Some(fm) = self.focus_mode {
            map.insert(
                "focusMode".to_owned(),
                Value::String(match fm {
                    ZoomFocusMode::Manual => "manual".to_owned(),
                    ZoomFocusMode::Auto => "auto".to_owned(),
                }),
            );
        }
        if let Some(rp) = self.rotation_preset {
            map.insert(
                "rotationPreset".to_owned(),
                Value::String(match rp {
                    Rotation3DPreset::Left => "left".to_owned(),
                    Rotation3DPreset::Right => "right".to_owned(),
                    Rotation3DPreset::Orbit => "orbit".to_owned(),
                }),
            );
        }
        if let Some(cs) = self.custom_scale {
            map.insert("customScale".to_owned(), Value::from(cs));
        }
        if let Some(hc) = self.hide_cursor {
            map.insert("hideCursor".to_owned(), Value::Bool(hc));
        }
        crate::timeline::region_identity_key(&map)
    }
}

fn parse_background_value(
    wallpaper: &str,
    grad_obj: Option<&Map<String, Value>>,
    motion: WallpaperMotion,
) -> SceneBackground {
    if let Some(grad) = grad_obj {
        let angle_deg = grad
            .get("angleDeg")
            .and_then(Value::as_f64)
            .unwrap_or(135.0) as f32;
        let stops = grad
            .get("stops")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect::<Vec<_>>()
            })
            .filter(|v| v.len() >= 2)
            .unwrap_or_else(|| vec!["#ff6b5b".to_owned(), "#3b82f6".to_owned()]);
        return SceneBackground::Gradient {
            angle_deg,
            stops,
            offsets: Vec::new(),
            motion,
        };
    }
    let trimmed = wallpaper.trim();
    if trimmed.starts_with("linear-gradient(") {
        let mut stops: Vec<String> = Vec::new();
        for token in trimmed.split([',', '(', ')']) {
            let tok = token.trim();
            if tok.starts_with('#') && tok.len() >= 4 {
                let hex = tok.split_whitespace().next().unwrap_or(tok);
                stops.push(hex.to_owned());
            }
        }
        if stops.len() >= 2 {
            return SceneBackground::Gradient {
                angle_deg: 135.0,
                stops,
                offsets: Vec::new(),
                motion,
            };
        }
    }
    if trimmed.starts_with('#') {
        SceneBackground::Color {
            color: trimmed.to_owned(),
        }
    } else {
        SceneBackground::Image {
            path: trimmed.to_owned(),
            motion,
        }
    }
}

fn parse_webcam_crop(val: Option<&Value>) -> Option<SceneCrop> {
    let obj = val.and_then(Value::as_object)?;
    let x = obj.get("x").and_then(Value::as_f64)? as f32;
    let y = obj.get("y").and_then(Value::as_f64)? as f32;
    let w = obj.get("width").and_then(Value::as_f64)? as f32;
    let h = obj.get("height").and_then(Value::as_f64)? as f32;
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
        return None;
    }
    let width = w.clamp(0.1, 1.0);
    let height = h.clamp(0.1, 1.0);
    Some(SceneCrop {
        x: x.clamp(0.0, 1.0 - width),
        y: y.clamp(0.0, 1.0 - height),
        width,
        height,
    })
}

/// Foundational `AxcutDocument -> SceneDescription` builder covering visible clips,
/// clip-anchored zoom projection, per-clip crop/rotation, camera framing/effects, and editor defaults.
pub fn build_scene_description(doc: &AxcutDocument, output: SceneOutput) -> SceneDescription {
    let visible = resolve_visible_clips(doc);
    let clips = build_native_clip_list(doc);

    let legacy = doc.legacy_editor.as_ref().and_then(Value::as_object);
    let show_webcam = legacy
        .and_then(|m| m.get("showWebcam"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let preset = legacy
        .and_then(|m| m.get("webcamLayoutPreset"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            if show_webcam {
                LayoutPreset::PictureInPicture.as_str().to_owned()
            } else {
                LayoutPreset::NoWebcam.as_str().to_owned()
            }
        });
    let webcam_size_preset = legacy
        .and_then(|m| m.get("webcamSizePreset"))
        .and_then(Value::as_f64)
        .unwrap_or(40.0) as f32;
    let padding = legacy
        .and_then(|m| m.get("padding"))
        .and_then(Value::as_f64)
        .unwrap_or(50.0) as f32
        / 100.0;
    let border_radius = legacy
        .and_then(|m| m.get("borderRadius"))
        .and_then(Value::as_f64)
        .unwrap_or(40.0) as f32;
    let shadow = legacy
        .and_then(|m| m.get("shadowIntensity"))
        .and_then(Value::as_f64)
        .unwrap_or(0.6) as f32;
    let blur = legacy
        .and_then(|m| m.get("backgroundBlur"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    let motion_blur = legacy
        .and_then(|m| m.get("motionBlurAmount"))
        .and_then(Value::as_f64)
        .unwrap_or(0.2) as f32;
    let webcam_mirror = legacy
        .and_then(|m| m.get("webcamMirrored").or_else(|| m.get("webcamMirror")))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let webcam_reactive_zoom = legacy
        .and_then(|m| m.get("webcamReactiveZoom"))
        .and_then(Value::as_bool)
        .unwrap_or(preset == LayoutPreset::PictureInPicture.as_str());
    let webcam_shape = legacy
        .and_then(|m| m.get("webcamMaskShape"))
        .and_then(Value::as_str)
        .unwrap_or("rounded")
        .to_owned();
    let webcam_roundness = legacy
        .and_then(|m| m.get("webcamRoundness"))
        .and_then(Value::as_f64)
        .map(|v| (v as f32).clamp(0.0, 1.0));
    let webcam_radius_frac = webcam_roundness.map(|r| {
        if preset == LayoutPreset::PictureInPicture.as_str() {
            (r * 0.5).clamp(0.0, 0.5)
        } else {
            0.0
        }
    });
    let webcam_anchor = legacy
        .and_then(|m| m.get("webcamAnchor"))
        .and_then(Value::as_str)
        .unwrap_or("bottom-right")
        .to_owned();
    let webcam_crop = parse_webcam_crop(legacy.and_then(|m| m.get("webcamCropRegion")))
        .or_else(|| parse_webcam_crop_pan(legacy.and_then(|m| m.get("webcamCropPan"))));
    let webcam_bg_mode = legacy
        .and_then(|m| m.get("webcamBackgroundMode"))
        .and_then(Value::as_str)
        .unwrap_or("none");
    let webcam_shadow = if webcam_bg_mode == "transparent" {
        Some(0.0)
    } else {
        legacy
            .and_then(|m| m.get("webcamShadowIntensity"))
            .and_then(Value::as_f64)
            .map(|v| (v as f32).clamp(0.0, 1.0))
    };
    let webcam_blur_intensity = legacy
        .and_then(|m| m.get("webcamBlurIntensity"))
        .and_then(Value::as_f64)
        .unwrap_or(0.5) as f32;
    let webcam_wallpaper = legacy
        .and_then(|m| m.get("webcamWallpaper"))
        .and_then(Value::as_str);
    let webcam_effect = if matches!(webcam_bg_mode, "transparent" | "blur" | "custom") {
        Some(SceneWebcamEffect {
            mode: webcam_bg_mode.to_owned(),
            blur_intensity: webcam_blur_intensity.clamp(0.0, 1.0),
            background: webcam_wallpaper
                .filter(|s| !s.trim().is_empty())
                .map(|s| parse_background_value(s, None, WallpaperMotion::None)),
            model_path: None,
        })
    } else {
        None
    };
    let frame = match legacy.and_then(|m| m.get("frame")).and_then(Value::as_str) {
        Some("window") => SceneFrame::Window,
        Some("laptop") => SceneFrame::Laptop,
        Some("phone") => SceneFrame::Phone,
        Some("monitor") => SceneFrame::Monitor,
        Some("window-light") => SceneFrame::WindowLight,
        Some("window-dark") => SceneFrame::WindowDark,
        _ => SceneFrame::None,
    };
    let frame_theme = match legacy.and_then(|m| m.get("frameTheme")).and_then(Value::as_str) {
        Some("dark") => SceneFrameTheme::Dark,
        _ => SceneFrameTheme::Light,
    };
    let motion = match legacy.and_then(|m| m.get("wallpaperMotion")).and_then(Value::as_str) {
        Some("drift") => WallpaperMotion::Drift,
        Some("aurora") => WallpaperMotion::Aurora,
        Some("waves") => WallpaperMotion::Waves,
        _ => WallpaperMotion::None,
    };
    let wallpaper = legacy
        .and_then(|m| m.get("wallpaper"))
        .and_then(Value::as_str)
        .unwrap_or("#1e1e2e");

    let background = parse_background_value(
        wallpaper,
        legacy
            .and_then(|m| m.get("wallpaperGradient"))
            .and_then(Value::as_object),
        motion,
    );

    let cursor_show = legacy
        .and_then(|m| m.get("cursorShow"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let cursor_auto_hide = legacy
        .and_then(|m| m.get("cursorAutoHide"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cursor_size = legacy
        .and_then(|m| m.get("cursorSize"))
        .and_then(Value::as_f64)
        .unwrap_or(3.6) as f32;
    let cursor_smoothing = legacy
        .and_then(|m| m.get("cursorSmoothing"))
        .and_then(Value::as_f64)
        .unwrap_or(0.3) as f32;
    let cursor_motion_blur = legacy
        .and_then(|m| m.get("cursorMotionBlur"))
        .and_then(Value::as_f64)
        .unwrap_or(0.35) as f32;
    let cursor_click_bounce = legacy
        .and_then(|m| m.get("cursorClickBounce"))
        .and_then(Value::as_f64)
        .unwrap_or(1.0) as f32;
    let cursor_model3d = legacy
        .and_then(|m| m.get("cursorModel3d"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cursor_click_impact = legacy
        .and_then(|m| m.get("cursorClickImpact"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cursor_theme = legacy
        .and_then(|m| m.get("cursorTheme"))
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_owned();

    let mut proj_seq = 0usize;
    let zoom_regions: Vec<SceneZoomRegion> = project_regions_to_source(
        &doc.zoom_ranges,
        &visible,
        &doc.timeline.clips,
        &mut || {
            proj_seq += 1;
            format!("zoom_proj_{proj_seq}")
        },
    )
    .into_iter()
    .map(|p| {
        let z = &p.region;
        SceneZoomRegion {
            id: p.id,
            clip_index: p.clip_index,
            start_sec: p.start_ms / 1000.0,
            end_sec: p.end_ms / 1000.0,
            scale: effective_zoom_scale(z.depth, z.custom_scale) as f32,
            focus_x: z.focus.cx as f32,
            focus_y: z.focus.cy as f32,
            focus_mode: z.focus_mode.map(|fm| match fm {
                ZoomFocusMode::Manual => "manual".to_owned(),
                ZoomFocusMode::Auto => "auto".to_owned(),
            }),
            rotation: z.rotation_preset.map(|rp| match rp {
                Rotation3DPreset::Left => "left".to_owned(),
                Rotation3DPreset::Right => "right".to_owned(),
                Rotation3DPreset::Orbit => "orbit".to_owned(),
            }),
            under_trim: p.under_trim,
            hide_cursor: z.hide_cursor.unwrap_or(false),
        }
    })
    .collect();

    let crop_by_clip = visible
        .iter()
        .map(|c| {
            c.crop_region.map(|cr| SceneCrop {
                x: cr.x as f32,
                y: cr.y as f32,
                width: cr.width as f32,
                height: cr.height as f32,
            })
        })
        .collect();
    let rotation_by_clip = visible
        .iter()
        .map(|c| c.rotation.unwrap_or(0))
        .collect();

    let mut ann_seq = 0usize;
    let mut annotations: Vec<SceneAnnotation> = project_regions_to_source(
        &doc.annotations,
        &visible,
        &doc.timeline.clips,
        &mut || {
            ann_seq += 1;
            format!("ann_proj_{ann_seq}")
        },
    )
    .into_iter()
    .map(|p| build_scene_annotation(&p.region, p.id, p.clip_index, p.start_ms / 1000.0, p.end_ms / 1000.0))
    .collect();
    annotations.sort_by_key(|a| a.z_index);

    let cap_settings = read_caption_settings(doc);
    if cap_settings.enabled {
        let cues = derive_caption_cues(doc, &cap_settings);
        let aspect = output.width.max(1) as f32 / output.height.max(1) as f32;
        annotations.extend(caption_cues_to_scene_annotations(&cues, &cap_settings, aspect));
    }

    let speed_regions: Vec<SceneSpeedRegion> = legacy
        .and_then(|m| m.get("speedRegions"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let start_ms = item.get("startMs")?.as_f64()?;
                    let end_ms = item.get("endMs")?.as_f64()?;
                    let speed = item.get("speed")?.as_f64()?.clamp(0.25, 8.0);
                    if end_ms <= start_ms {
                        return None;
                    }
                    let clip_index = item
                        .get("clipId")
                        .and_then(Value::as_str)
                        .and_then(|cid| visible.iter().position(|c| c.id == cid));
                    Some(SceneSpeedRegion {
                        clip_index,
                        start_sec: item
                            .get("sourceStartSec")
                            .and_then(Value::as_f64)
                            .unwrap_or(start_ms / 1000.0),
                        end_sec: item
                            .get("sourceEndSec")
                            .and_then(Value::as_f64)
                            .unwrap_or(end_ms / 1000.0),
                        speed,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let mute_recording = legacy
        .and_then(|m| m.get("muteRecording"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let output_gain_db = if mute_recording {
        -96.0
    } else {
        legacy
            .and_then(|m| m.get("outputGainDb"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32
    };

    let assets_by_id: HashMap<&str, &AxcutAsset> = doc
        .assets
        .iter()
        .map(|a| (a.id.as_str(), a))
        .collect();
    let audio_tracks: Vec<SceneAudioTrack> = doc
        .audio_tracks
        .iter()
        .filter(|t| !t.muted)
        .filter_map(|t| {
            let asset = assets_by_id.get(t.asset_id.as_str())?;
            Some(SceneAudioTrack {
                path: asset.original_path.clone(),
                start_sec: (t.start_ms / 1000.0).max(0.0),
                gain_db: t.gain_db as f32,
                trim_start_sec: t.source_start_sec.unwrap_or(0.0).max(0.0),
                trim_end_sec: t.source_end_sec,
                fade_in_sec: (t.fade_in_ms as f64 / 1000.0).max(0.0),
                fade_out_sec: (t.fade_out_ms as f64 / 1000.0).max(0.0),
                kind: match t.kind {
                    AudioTrackKind::Voiceover => SceneAudioTrackKind::Voiceover,
                    AudioTrackKind::Music => SceneAudioTrackKind::Music,
                },
            })
        })
        .collect();

    SceneDescription {
        clips,
        layout: SceneLayout {
            preset,
            webcam_size: (webcam_size_preset / 100.0).clamp(0.10, 0.60),
            webcam_shape,
            webcam_mirror,
            webcam_position: None,
            webcam_reactive_zoom,
            webcam_anchor: Some(webcam_anchor),
            webcam_crop,
            webcam_rect: None,
            screen_rect: None,
            screen_radius_frac: None,
            screen_cover: None,
            screen_follow: None,
            layout_by_clip: Vec::new(),
            webcam_radius_frac,
        },
        effects: SceneEffects {
            padding,
            blur,
            shadow,
            webcam_shadow,
            roundness_frac: border_radius / ROUNDNESS_REFERENCE_PX,
            motion_blur,
            frame,
            frame_theme,
            depth_of_field: true,
        },
        background,
        zoom_regions,
        annotations,
        speed_regions,
        camera_fullscreen_regions: Vec::new(),
        layout_regions: Vec::new(),
        cursor: SceneCursor {
            show: cursor_show,
            auto_hide: cursor_auto_hide,
            size: cursor_size,
            smoothing: cursor_smoothing,
            motion_blur: cursor_motion_blur,
            click_bounce: cursor_click_bounce,
            model3d: cursor_model3d,
            click_impact: cursor_click_impact,
            clip_to_bounds: false,
            theme: cursor_theme,
            cursor_sprites: HashMap::new(),
        },
        audio: SceneAudio {
            gain_db: output_gain_db,
        },
        audio_tracks,
        click_sound: SceneClickSound::default(),
        crop_by_clip,
        rotation_by_clip,
        webcam_effect,
        shader_effects: Vec::new(),
        output,
    }
}

impl RulerRegion for AxcutAnnotationRegion {
    fn region_id(&self) -> &str {
        &self.id
    }
    fn start_ms(&self) -> f64 {
        self.start_ms
    }
    fn end_ms(&self) -> f64 {
        self.end_ms
    }
    fn clip_id(&self) -> Option<&str> {
        self.clip_id.as_deref()
    }
    fn source_start_sec(&self) -> Option<f64> {
        self.source_start_sec
    }
    fn source_end_sec(&self) -> Option<f64> {
        self.source_end_sec
    }
    fn identity_key(&self) -> String {
        let mut map = Map::new();
        map.insert(
            "kind".to_owned(),
            Value::String(match self.kind {
                AnnotationType::Text => "text".to_owned(),
                AnnotationType::Image => "image".to_owned(),
                AnnotationType::Figure => "figure".to_owned(),
                AnnotationType::Blur => "blur".to_owned(),
            }),
        );
        map.insert("content".to_owned(), Value::String(self.content.clone()));
        crate::timeline::region_identity_key(&map)
    }
}

fn parse_webcam_crop_pan(val: Option<&Value>) -> Option<SceneCrop> {
    let obj = val.and_then(Value::as_object)?;
    let pan_x = obj.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let pan_y = obj.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let zoom = obj.get("zoom").and_then(Value::as_f64).unwrap_or(1.0) as f32;
    if !pan_x.is_finite() || !pan_y.is_finite() || !zoom.is_finite() {
        return None;
    }
    let z = zoom.clamp(1.0, 3.0);
    if (z - 1.0).abs() < 1e-4 && pan_x.abs() < 1e-4 && pan_y.abs() < 1e-4 {
        return None;
    }
    let side = (1.0 / z).clamp(0.1, 1.0);
    let max_offset = (1.0 - side).max(0.0);
    let cx = (0.5 + pan_x * 0.5).clamp(0.0, 1.0);
    let cy = (0.5 + pan_y * 0.5).clamp(0.0, 1.0);
    Some(SceneCrop {
        x: (cx - side * 0.5).clamp(0.0, max_offset),
        y: (cy - side * 0.5).clamp(0.0, max_offset),
        width: side,
        height: side,
    })
}

fn build_scene_annotation(
    ann: &AxcutAnnotationRegion,
    id: String,
    clip_index: Option<usize>,
    start_sec: f64,
    end_sec: f64,
) -> SceneAnnotation {
    let kind = match ann.kind {
        AnnotationType::Text => "text",
        AnnotationType::Image => "image",
        AnnotationType::Figure => "figure",
        AnnotationType::Blur => "blur",
    }
    .to_owned();
    let text_body = ann
        .text_content
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(ann.content.as_str())
        .to_owned();

    SceneAnnotation {
        id,
        clip_index,
        start_sec,
        end_sec,
        kind,
        space: ann.space.clone(),
        x: (ann.position.x as f32 / 100.0).clamp(0.0, 1.0),
        y: (ann.position.y as f32 / 100.0).clamp(0.0, 1.0),
        w: (ann.size.width as f32 / 100.0).clamp(0.01, 1.0),
        h: (ann.size.height as f32 / 100.0).clamp(0.01, 1.0),
        z_index: ann.z_index as i32,
        text: (ann.kind == AnnotationType::Text).then(|| SceneAnnotationText {
            content: text_body,
            color: ann.style.color.clone(),
            background_color: ann.style.background_color.clone(),
            font_size_rel: (ann.style.font_size as f32 / ROUNDNESS_REFERENCE_PX).clamp(0.005, 0.4),
            font_family: ann.style.font_family.clone(),
            font_weight: match ann.style.font_weight {
                FontWeightKind::Normal => "normal",
                FontWeightKind::Bold => "bold",
            }
            .to_owned(),
            font_style: match ann.style.font_style {
                FontStyleKind::Normal => "normal",
                FontStyleKind::Italic => "italic",
            }
            .to_owned(),
            text_decoration: match ann.style.text_decoration {
                TextDecorationKind::None => "none",
                TextDecorationKind::Underline => "underline",
            }
            .to_owned(),
            text_align: match ann.style.text_align {
                TextAlignKind::Left => "left",
                TextAlignKind::Center => "center",
                TextAlignKind::Right => "right",
            }
            .to_owned(),
            vertical_align: None,
            animation: ann.style.text_animation.map(|a| {
                match a {
                    TextAnimationKind::None => "none",
                    TextAnimationKind::Fade => "fade",
                    TextAnimationKind::Rise => "rise",
                    TextAnimationKind::Pop => "pop",
                    TextAnimationKind::SlideLeft => "slide-left",
                    TextAnimationKind::Typewriter => "typewriter",
                    TextAnimationKind::Pulse => "pulse",
                }
                .to_owned()
            }),
        }),
        image_path: (ann.kind == AnnotationType::Image)
            .then(|| ann.image_content.clone().unwrap_or_else(|| ann.content.clone())),
        figure: if ann.kind == AnnotationType::Figure {
            ann.figure_data.as_ref().map(|fg| SceneAnnotationFigure {
                direction: match fg.arrow_direction {
                    ArrowDirection::Up => "up",
                    ArrowDirection::Down => "down",
                    ArrowDirection::Left => "left",
                    ArrowDirection::Right => "right",
                    ArrowDirection::UpRight => "up-right",
                    ArrowDirection::UpLeft => "up-left",
                    ArrowDirection::DownRight => "down-right",
                    ArrowDirection::DownLeft => "down-left",
                }
                .to_owned(),
                color: fg.color.clone(),
                stroke_width: fg.stroke_width as f32,
            })
        } else {
            None
        },
        blur: if ann.kind == AnnotationType::Blur {
            ann.blur_data.as_ref().map(|bd| SceneAnnotationBlur {
                style: match bd.kind {
                    BlurType::Blur => "blur",
                    BlurType::Mosaic => "mosaic",
                }
                .to_owned(),
                shape: match bd.shape {
                    BlurShape::Rectangle => "rectangle",
                    BlurShape::Oval => "oval",
                    BlurShape::Freehand => "freehand",
                }
                .to_owned(),
                color: match bd.color {
                    BlurColor::White => "white",
                    BlurColor::Black => "black",
                }
                .to_owned(),
                intensity: bd.intensity as f32,
                block_size: bd.block_size as f32,
                freehand_points: bd.freehand_points.as_ref().map(|pts| {
                    pts.iter()
                        .map(|p| SceneAnnotationPoint {
                            x: p.x as f32,
                            y: p.y as f32,
                        })
                        .collect()
                }),
            })
        } else {
            None
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::create_empty_document;

    #[test]
    fn build_scene_serializes_camera_framing_and_webcam_effect() {
        let mut doc = create_empty_document("cam_fx", "Camera Effects", "2026-12-12T00:00:00Z");
        doc.legacy_editor = Some(serde_json::json!({
            "webcamLayoutPreset": "picture-in-picture",
            "webcamMirrored": true,
            "webcamReactiveZoom": false,
            "webcamMaskShape": "square",
            "webcamRoundness": 0.8,
            "webcamSizePreset": 30,
            "webcamAnchor": "top-left",
            "webcamShadowIntensity": 0.65,
            "webcamBackgroundMode": "transparent",
            "webcamBlurIntensity": 0.72,
            "webcamWallpaper": "#10b981",
            "webcamCropRegion": { "x": 0.15, "y": 0.10, "width": 0.5, "height": 0.5 }
        }));

        let scene = build_scene_description(
            &doc,
            SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(60.0),
            },
        );
        assert_eq!(scene.layout.preset, "picture-in-picture");
        assert!(scene.layout.webcam_mirror);
        assert!(!scene.layout.webcam_reactive_zoom);
        assert_eq!(scene.layout.webcam_anchor.as_deref(), Some("top-left"));
        assert!((scene.layout.webcam_radius_frac.unwrap() - 0.4).abs() < 1e-5);
        let crop = scene.layout.webcam_crop.expect("webcam_crop");
        assert!((crop.x - 0.15).abs() < 1e-5);
        assert!((crop.width - 0.5).abs() < 1e-5);
        // Transparent cutout hides rectangular bubble shadow
        assert_eq!(scene.effects.webcam_shadow, Some(0.0));
        let fx = scene.webcam_effect.expect("webcam_effect");
        assert_eq!(fx.mode, "transparent");
        assert!((fx.blur_intensity - 0.72).abs() < 1e-5);
        assert_eq!(
            fx.background,
            Some(SceneBackground::Color {
                color: "#10b981".into()
            })
        );

        // Blur & Custom serialize shadow and gradient properly
        doc.legacy_editor.as_mut().unwrap()["webcamBackgroundMode"] = Value::from("custom");
        doc.legacy_editor.as_mut().unwrap()["webcamWallpaper"] =
            Value::from("linear-gradient(135deg, #10b981 0%, #0f172a 100%)");
        let custom_scene = build_scene_description(
            &doc,
            SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(60.0),
            },
        );
        assert!((custom_scene.effects.webcam_shadow.unwrap() - 0.65).abs() < 1e-5);
        let custom_fx = custom_scene.webcam_effect.expect("custom webcam_effect");
        assert_eq!(custom_fx.mode, "custom");
        match custom_fx.background {
            Some(SceneBackground::Gradient { stops, .. }) => {
                assert_eq!(stops, vec!["#10b981".to_string(), "#0f172a".to_string()]);
            }
            other => panic!("expected gradient background, got {other:?}"),
        }
    }

    #[test]
    fn build_scene_populates_annotations_captions_speed_audio_and_crop_pan() {
        use crate::captions::{write_caption_settings, CaptionSettings};
        use crate::document::{
            AnnotationStyle, AxcutAudioTrack, AxcutTranscript, AxcutTranscriptSegment, AxcutWord,
            Point2D, RegionOrigin, Size2D, TranscriptSegmentKind,
        };

        let mut doc = create_empty_document("scene_full", "Full Scene", "2026-12-12T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "v1".into(),
            kind: crate::document::AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(12.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.assets.push(AxcutAsset {
            id: "aud1".into(),
            kind: crate::document::AssetKind::Audio,
            label: "VO".into(),
            original_path: "vo.wav".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(4.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "v1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(12.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 12.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
        });
        doc.annotations.push(AxcutAnnotationRegion {
            id: "ann1".into(),
            start_ms: 1000.0,
            end_ms: 3000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(1.0),
            source_end_sec: Some(3.0),
            kind: AnnotationType::Text,
            content: "Hello".into(),
            text_content: Some("Note".into()),
            image_content: None,
            space: None,
            position: Point2D { x: 10.0, y: 20.0 },
            size: Size2D { width: 30.0, height: 15.0 },
            style: AnnotationStyle {
                color: "#ffffff".into(),
                background_color: "transparent".into(),
                last_background_color: None,
                font_size: 32.0,
                font_family: "Inter".into(),
                font_weight: FontWeightKind::Bold,
                font_style: FontStyleKind::Normal,
                text_decoration: TextDecorationKind::None,
                text_align: TextAlignKind::Center,
                text_animation: None,
            },
            z_index: 5,
            annotation_source: None,
            figure_data: None,
            blur_data: None,
        });
        doc.audio_tracks.push(AxcutAudioTrack {
            id: "trk1".into(),
            track_id: None,
            start_ms: 2000.0,
            end_ms: 6000.0,
            clip_id: None,
            source_start_sec: Some(0.0),
            source_end_sec: Some(4.0),
            asset_id: "aud1".into(),
            kind: AudioTrackKind::Voiceover,
            duration_sec: 4.0,
            offset_ms: 0,
            gain_db: 3.0,
            loop_enabled: false,
            fade_in_ms: 100,
            fade_out_ms: 200,
            end_overflow_ms: None,
            muted: false,
            label: "VO".into(),
            origin: RegionOrigin::User,
        });
        doc.transcripts.push(AxcutTranscript {
            asset_id: "v1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "s1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.5,
                end_sec: 1.5,
                text: "Caption text".into(),
                word_ids: vec!["w1".into(), "w2".into()],
            }],
            words: vec![
                AxcutWord { id: "w1".into(), segment_id: "s1".into(), start_sec: 0.5, end_sec: 0.9, text: "Caption".into(), original_text: None, source: None },
                AxcutWord { id: "w2".into(), segment_id: "s1".into(), start_sec: 1.0, end_sec: 1.5, text: "text".into(), original_text: None, source: None },
            ],
        });
        doc.legacy_editor = Some(serde_json::json!({
            "outputGainDb": -2.5,
            "webcamCropPan": { "x": 0.2, "y": -0.1, "zoom": 2.0 },
            "speedRegions": [{ "id": "sp1", "startMs": 4000, "endMs": 6000, "speed": 1.5, "clipId": "c1" }]
        }));
        let mut cap = CaptionSettings::default();
        cap.enabled = true;
        write_caption_settings(&mut doc, &cap);

        let scene = build_scene_description(&doc, SceneOutput { width: 1920, height: 1080, fps: Some(60.0) });
        assert_eq!(scene.annotations.len(), 2);
        assert_eq!(scene.annotations[0].text.as_ref().unwrap().content, "Note");
        assert_eq!(scene.annotations[1].space.as_deref(), Some("frame"));
        assert_eq!(scene.annotations[1].text.as_ref().unwrap().content, "Caption text");
        assert_eq!(scene.speed_regions.len(), 1);
        assert!((scene.speed_regions[0].speed - 1.5).abs() < 1e-6);
        assert!((scene.audio.gain_db - (-2.5)).abs() < 1e-5);
        assert_eq!(scene.audio_tracks.len(), 1);
        assert_eq!(scene.audio_tracks[0].kind, SceneAudioTrackKind::Voiceover);
        let crop = scene.layout.webcam_crop.expect("webcamCropPan fallback");
        assert!((crop.width - 0.5).abs() < 1e-5);
    }
}
