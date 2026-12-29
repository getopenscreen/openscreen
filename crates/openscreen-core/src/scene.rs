//! Scene wire contract & foundational `build_scene_description` builder.
//!
//! Aligned 1:1 with `crates/compositor/src/scene.rs` and `src/native/sceneDescription.ts`.
//! Every field serializes as `camelCase` JSON matching `Scene` in the compositor crate.

use std::collections::HashMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::clip_sound::{self, ClipSound, Curve, LevelLine};
use crate::captions::{
    caption_cues_to_scene_annotations, read_caption_settings,
};
use crate::keystrokes::{read_keystroke_settings, SceneKeystrokes};
use crate::document::{
    AnnotationType, ArrowDirection, AudioTrackKind, AxcutAnnotationRegion, AxcutAsset,
    AxcutAudioTrack, AxcutClip, AxcutDocument, AxcutShaderEffect, AxcutShaderEffectRange,
    BlurColor, BlurShape, BlurType, FontStyleKind, FontWeightKind, InsertedSpeechMode,
    LayoutPreset, Rotation3DPreset, ShaderEffectEase, ShaderEffectKeyframe,
    ShaderEffectNamedEase, ShaderEffectParam, ShaderEffectTarget as DocShaderEffectTarget,
    ShaderEffectValue, TextAlignKind, TextAnimationKind, TextDecorationKind, ZoomFocusMode,
};
use crate::layout_regions::{
    default_webcam_anchor, is_webcam_block_layout, legacy_camera_envelopes, parse_layout_preset,
    resolve_webcam_layout_preset, resolve_webcam_reactive_zoom, shown_layouts, silences,
    LAYOUT_TRANSITION_SECONDS,
};
use crate::store::next_unique_id;
use crate::timeline::{
    pills, project_raw_timeline_sec_to_playback, project_regions_to_source,
    resolve_playback_segments, segment_raw_span_sec, subtract_interval, Interval, SpeedSpan,
};

/// Shared fallback for projects without a stored wallpaper (including v2.5).
pub const DEFAULT_WALLPAPER: &str = "/wallpapers/wallpaper11.jpg";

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
    /// The sounds of the clip when their volume was changed. Empty: its own mix, as recorded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sounds: Vec<SceneClipSound>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneClipSound {
    pub path: String,
    /// `[source second, level]`, straight from one point to the next.
    pub line: Vec<[f64; 2]>,
    /// True when this stem carries the microphone voice (`-voice.wav` / `-voice-aec.wav`)
    /// separated from system audio so `VoiceEnhanceDsp` chains on voice without mangling
    /// stereo system audio.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_voice: bool,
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
    pub webcam_anchor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_layout: Option<ResolvedClipLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_webcam_reactive_zoom: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_webcam_anchor: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_lut: Option<crate::lut::ColorLutSettings>,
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
    /// How an image, an arrow or a blur appears and disappears. A text has its own, in `text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animation: Option<String>,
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
    #[serde(default, skip_serializing_if = "is_false")]
    pub touch_trail: bool,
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
    #[serde(default)]
    pub voice_enhance: bool,
    #[serde(default)]
    pub echo_cancellation: bool,
    #[serde(default)]
    pub mix_to_mono: bool,
    #[serde(default, alias = "recordingNormalization")]
    pub loudness_preset: crate::document::LoudnessPreset,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loudness_target_lufs: Option<f64>,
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
    /// Only clip-bound takes follow speed edits. Independent beds stay at native speed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback_rate: Option<f64>,
    #[serde(default)]
    pub fade_in_sec: f64,
    #[serde(default)]
    pub fade_out_sec: f64,
    #[serde(default)]
    pub kind: SceneAudioTrackKind,
    /// Level lines the sound follows, one on top of the other: its own, and the one of the
    /// clips it plays over. `[second since start_sec, level]`, straight between points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<Vec<[f64; 2]>>,
    /// The file whose loudness a voiceover follows, when it is not its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard_as: Option<String>,
    /// Target loudness normalization preset for this track (absent preserves kind default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalization: Option<crate::document::LoudnessPreset>,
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

pub const DEFAULT_WEBCAM_CHROMA_KEY_COLOR: &str = "#00FF00";
pub const DEFAULT_WEBCAM_CHROMA_KEY_SIMILARITY: f32 = 0.4;
pub const DEFAULT_WEBCAM_CHROMA_KEY_SMOOTHNESS: f32 = 0.1;
pub const DEFAULT_WEBCAM_CHROMA_KEY_SPILL: f32 = 0.5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneChromaKey {
    pub color: String,
    pub similarity: f32,
    pub smoothness: f32,
    pub spill: f32,
}

impl Default for SceneChromaKey {
    fn default() -> Self {
        Self {
            color: DEFAULT_WEBCAM_CHROMA_KEY_COLOR.to_owned(),
            similarity: DEFAULT_WEBCAM_CHROMA_KEY_SIMILARITY,
            smoothness: DEFAULT_WEBCAM_CHROMA_KEY_SMOOTHNESS,
            spill: DEFAULT_WEBCAM_CHROMA_KEY_SPILL,
        }
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chroma_key: Option<SceneChromaKey>,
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
    /// Half-open output intervals in seconds. Silence the recording before adding takes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub primary_mutes: Vec<[f64; 2]>,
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
    /// Keystroke overlay contract (PR #1633), hydrated with `<video>.keys.json` badges and
    /// rendered identically across Metal/D3D11/Vulkan inside `crates/compositor`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keystrokes: Option<SceneKeystrokes>,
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
    let mut visible = Vec::new();
    for segment in segments {
        let Some(asset) = assets.get(segment.asset_id.as_str()).filter(|a| !a.original_path.is_empty()) else {
            continue;
        };
        let Some(track) = asset.camera_track.as_ref() else {
            visible.push(segment);
            continue;
        };
        // Camera edits only split the renderer's projection. Never cut the
        // source clip, move narration, or change the project's duration.
        if track.narration_camera.is_none() {
            visible.push(segment);
            continue;
        };
        let mut start = segment.source_start_sec;
        let end = segment.resolved_source_end_sec();
        let mut boundaries: Vec<_> = track.narration_camera.iter()
            .flat_map(|layer| &layer.passages).flat_map(|p| [p.span.start, p.span.end]).collect();
        boundaries.sort_by(f64::total_cmp);
        for boundary in boundaries {
            if boundary <= start + 1e-6 || boundary >= end - 1e-6
                || track.picture_at(start) == track.picture_at(boundary)
            {
                continue;
            }
            visible.push(camera_window(&segment, start, boundary));
            start = boundary;
        }
        visible.push(camera_window(&segment, start, end));
    }
    visible
}

fn camera_window(segment: &AxcutClip, start: f64, end: f64) -> AxcutClip {
    let mut part = segment.clone();
    part.source_start_sec = start;
    part.source_end_sec = Some(end);
    part.timeline_start_sec = segment.timeline_start_sec + (start - segment.source_start_sec);
    part.timeline_end_sec = part.timeline_start_sec + (end - start);
    part
}

/// The preview decoder can seek forward to the next frame. At a camera edit
/// that frame belongs to the next passage, even though the playhead is still
/// in this one. Bound the video request only, leaving the audio clock intact.
pub fn camera_preview_last_frame(asset: &AxcutAsset, clip: &AxcutClip, fps: f64) -> Option<f64> {
    let track = asset.camera_track.as_ref()?;
    if track.narration_camera.as_ref().is_none_or(|layer| layer.passages.is_empty()) || !(1.0..=240.0).contains(&fps) {
        return None;
    }
    // Frame timestamps are relative to the source, not to the start of the
    // trimmed segment. The end is exclusive, including on an exact frame.
    let end = clip.resolved_source_end_sec();
    let last = ((end * fps - 1e-8).ceil() - 1.0) / fps;
    Some(last.max(clip.source_start_sec))
}

/// Resolve the same camera for layout, export and both preview paths.
/// Old insertions may store the video only in InsertedSpeechMeta.
pub fn clip_camera<'a>(asset: &'a AxcutAsset, clip: &'a AxcutClip) -> Option<crate::camera::CameraView<'a>> {
    let track = asset.camera_track.as_ref();
    if track.is_none_or(|t| t.narration_camera.is_none()) {
        if let Some(path) = clip.inserted_speech.as_ref()
            .and_then(|m| m.animated_webcam_path.as_deref())
            .filter(|s| !s.trim().is_empty())
        {
            return Some(crate::camera::CameraView {
                path, offset_ms: 0,
                width: track.and_then(|t| t.width), height: track.and_then(|t| t.height),
            });
        }
    }
    track?.picture_at(clip.source_start_sec)
}

/// Shared project flag for the recording itself. Added audio stays audible.
pub fn recording_muted(doc: &AxcutDocument) -> bool {
    doc.legacy_editor.as_ref()
        .and_then(|m| m.get("recordingMuted").or_else(|| m.get("muteRecording")))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Canonical master output gain in dB (`audioGainDb` / `outputGainDb`), clamped to `-12..=+12 dB`
/// matching Export `compositor::audio::finish_audio` (`AUDIO_GAIN_DB_LIMIT`).
pub fn audio_gain_db(doc: &AxcutDocument) -> f32 {
    doc.legacy_editor
        .as_ref()
        .and_then(|m| m.get("audioGainDb").or_else(|| m.get("outputGainDb")))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .map(|v| (v as f32).clamp(-12.0, 12.0))
        .unwrap_or(0.0)
}

/// Linear master output gain (`10^(audio_gain_db(doc) / 20)`), SSOT shared across Preview & Export.
pub fn audio_gain_linear(doc: &AxcutDocument) -> f32 {
    let db = audio_gain_db(doc);
    if db.abs() < 1e-6 {
        1.0
    } else {
        10.0_f32.powf(db / 20.0)
    }
}

/// Whether stereo audio is downmixed to balanced mono (`Issue #1868`, default `false`).
pub fn mix_to_mono_enabled(doc: &AxcutDocument) -> bool {
    doc.mix_to_mono()
}

/// Project loudness normalization preset (`Issue #1853` / `PR #1860`, default `Podcast` / `-16 LUFS`).
pub fn loudness_preset(doc: &AxcutDocument) -> crate::document::LoudnessPreset {
    doc.loudness_preset()
}

/// Project loudness target in LUFS, or `None` when normalization is `Off`.
pub fn loudness_target_lufs(doc: &AxcutDocument) -> Option<f64> {
    doc.loudness_target_lufs()
}

fn clip_sounds(
    sound: &ClipSound,
    mix: &str,
    window: [f64; 2],
    echo_cancellation: bool,
) -> Vec<SceneClipSound> {
    let line = |curve| {
        clip_sound::points(sound.line(curve), window)
            .into_iter()
            .map(|(t, l)| [t, l])
            .collect()
    };
    let aec_ready = echo_cancellation && crate::take_sounds::aec_voice_ready(std::path::Path::new(mix));
    if !sound.apart && !aec_ready {
        return vec![SceneClipSound {
            path: mix.to_owned(),
            line: line(Curve::Voice),
            is_voice: false,
        }];
    }
    let [voice, system] = crate::take_sounds::played_apart_with_aec(mix, echo_cancellation);
    [(voice, Curve::Voice, true), (system, Curve::Others, false)]
        .into_iter()
        // An empty path is a source that recorded nothing: the clip keeps its silence.
        .map(|(path, curve, is_voice)| SceneClipSound {
            path: path.unwrap_or_default(),
            line: line(curve),
            is_voice,
        })
        .collect()
}

/// The level lines of the voice over the whole film, as `[programme second, level]`, for
/// the sounds that run across clips. Empty when nobody touched that curve.
fn programme_line(doc: &AxcutDocument, kept: &[Interval], speeds: &[SpeedSpan]) -> Vec<[f64; 2]> {
    if doc.timeline.clips.iter().all(|c| c.sound.as_ref().is_none_or(|s| s.voice.is_neutral())) {
        return Vec::new();
    }
    let untouched = LevelLine::default();
    let mut out = Vec::new();
    for clip in &doc.timeline.clips {
        let line = clip.sound.as_ref().map_or(&untouched, |s| &s.voice);
        let base = clip.timeline_start_sec - clip.source_start_sec;
        for span in kept {
            let (a, b) = (span.start_sec.max(clip.timeline_start_sec), span.end_sec.min(clip.timeline_end_sec));
            if b <= a {
                continue;
            }
            // A line that is straight on the ruler bends where the speed changes.
            let mut at: Vec<f64> = clip_sound::points(line, [a - base, b - base]).iter().map(|p| p.0 + base)
                .chain(speeds.iter().flat_map(|s| [s.start_sec, s.end_sec]).filter(|e| a < *e && *e < b))
                .collect();
            at.sort_by(f64::total_cmp);
            for raw in at {
                let level = if line.muted { 0. } else { line.level_at(raw - base) };
                out.push([crate::timeline::playback_position_and_duration(kept, raw, speeds).0, level]);
            }
        }
    }
    out
}

/// Build the native multiclip stream (`buildNativeClipList` in `src/native/sceneDescription.ts`).
pub fn build_native_clip_list(doc: &AxcutDocument) -> Vec<SceneClip> {
    let assets: HashMap<&str, &AxcutAsset> =
        doc.assets.iter().map(|a| (a.id.as_str(), a)).collect();
    let has_audio = !recording_muted(doc);
    let echo_cancellation = crate::take_sounds::echo_cancellation_enabled(doc);
    let voice_enhance = doc
        .legacy_editor
        .as_ref()
        .and_then(|m| m.get("voiceEnhance"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    resolve_visible_clips(doc)
        .into_iter()
        .filter_map(|clip| {
            let asset = assets.get(clip.asset_id.as_str())?;
            let (webcam_path, webcam_offset_sec) = clip_camera(asset, &clip)
                .map(|c| (c.path.to_owned(), c.offset_ms as f64 / 1000.))
                .unwrap_or_default();
            let has_avatar_audio_override = asset
                .camera_track
                .as_ref()
                .and_then(|c| c.active_override_audio_path())
                .is_some();
            let clip_has_audio = if clip
                .inserted_speech
                .as_ref()
                .is_some_and(|m| m.mode == InsertedSpeechMode::SubtitleOnly)
                || has_avatar_audio_override
            {
                false
            } else {
                has_audio
            };
            let source_end_sec = clip
                .source_end_sec
                .or(asset.duration_sec)
                .unwrap_or(clip.source_start_sec + (clip.timeline_end_sec - clip.timeline_start_sec));
            let sounds = if let Some(s) = clip.sound.as_ref() {
                clip_sounds(
                    s,
                    &asset.original_path,
                    [clip.source_start_sec, source_end_sec],
                    echo_cancellation,
                )
            } else if echo_cancellation
                && crate::take_sounds::aec_voice_ready(std::path::Path::new(&asset.original_path))
            {
                let default_apart = ClipSound {
                    apart: true,
                    ..Default::default()
                };
                clip_sounds(
                    &default_apart,
                    &asset.original_path,
                    [clip.source_start_sec, source_end_sec],
                    true,
                )
            } else if voice_enhance
                && crate::take_sounds::has_aec_reference(std::path::Path::new(&asset.original_path))
            {
                // When Voice Enhance is active on a take with separated mic + system stems,
                // keep them apart so DeepFilterNet3 processes voice only and leaves stereo
                // system audio untouched.
                let default_apart = ClipSound {
                    apart: true,
                    ..Default::default()
                };
                clip_sounds(
                    &default_apart,
                    &asset.original_path,
                    [clip.source_start_sec, source_end_sec],
                    false,
                )
            } else {
                Vec::new()
            };
            Some(SceneClip {
                screen_path: asset.original_path.clone(),
                webcam_path,
                source_start_sec: clip.source_start_sec,
                source_end_sec,
                webcam_offset_sec,
                has_audio: clip_has_audio,
                sounds,
            })
        })
        .collect()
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
        let offsets = grad
            .get("offsets")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_f64().filter(|f| f.is_finite()).map(|f| (f as f32).clamp(0.0, 1.0)))
                    .collect::<Vec<_>>()
            })
            .filter(|v| v.len() == stops.len())
            .unwrap_or_default();
        return SceneBackground::Gradient {
            angle_deg,
            stops,
            offsets,
            motion,
        };
    }
    let trimmed = wallpaper.trim();
    if let Some(inner) = trimmed
        .strip_prefix("radial-gradient(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let (stops, offsets) = parse_css_hex_stops(inner);
        if stops.len() >= 2 {
            return SceneBackground::Gradient {
                angle_deg: 135.0,
                stops,
                offsets,
                motion,
            };
        }
    }
    if let Some(inner) = trimmed
        .strip_prefix("linear-gradient(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let mut angle_deg: f32 = 135.0;
        let mut stops: Vec<String> = Vec::new();
        let mut parsed_offsets: Vec<f32> = Vec::new();
        for (idx, raw_part) in inner.split(',').enumerate() {
            let part = raw_part.trim();
            if part.is_empty() {
                continue;
            }
            if idx == 0 && !part.starts_with('#') {
                let lower = part.to_ascii_lowercase();
                if let Some(deg_str) = lower.strip_suffix("deg") {
                    if let Ok(deg) = deg_str.trim().parse::<f32>() {
                        if deg.is_finite() {
                            angle_deg = deg.rem_euclid(360.0);
                            continue;
                        }
                    }
                } else {
                    let kw_angle = match lower.as_str() {
                        "to top" => Some(0.0),
                        "to top right" | "to right top" => Some(45.0),
                        "to right" => Some(90.0),
                        "to bottom right" | "to right bottom" => Some(135.0),
                        "to bottom" => Some(180.0),
                        "to bottom left" | "to left bottom" => Some(225.0),
                        "to left" => Some(270.0),
                        "to top left" | "to left top" => Some(315.0),
                        _ => None,
                    };
                    if let Some(deg) = kw_angle {
                        angle_deg = deg;
                        continue;
                    }
                }
            }
            let mut ws = part.split_whitespace();
            if let Some(tok) = ws.next() {
                if let Some(hex_body) = tok.strip_prefix('#') {
                    let expanded = if hex_body.len() == 3
                        && hex_body.chars().all(|c| c.is_ascii_hexdigit())
                    {
                        let mut out = String::with_capacity(7);
                        out.push('#');
                        for ch in hex_body.chars() {
                            out.push(ch);
                            out.push(ch);
                        }
                        Some(out)
                    } else if (hex_body.len() == 6 || hex_body.len() == 8)
                        && hex_body.chars().all(|c| c.is_ascii_hexdigit())
                    {
                        Some(tok.to_owned())
                    } else {
                        None
                    };
                    if let Some(hex) = expanded {
                        stops.push(hex);
                        if let Some(off_tok) = ws.next() {
                            if let Some(pct_str) = off_tok.strip_suffix('%') {
                                if let Ok(pct) = pct_str.trim().parse::<f32>() {
                                    if pct.is_finite() {
                                        parsed_offsets.push((pct / 100.0).clamp(0.0, 1.0));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if stops.len() >= 2 {
            let offsets = if parsed_offsets.len() == stops.len() {
                parsed_offsets
            } else {
                Vec::new()
            };
            return SceneBackground::Gradient {
                angle_deg,
                stops,
                offsets,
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

fn parse_css_hex_stops(inner: &str) -> (Vec<String>, Vec<f32>) {
    let mut stops: Vec<String> = Vec::new();
    let mut parsed_offsets: Vec<f32> = Vec::new();
    for raw_part in inner.split(',') {
        let part = raw_part.trim();
        if part.is_empty() {
            continue;
        }
        let mut ws = part.split_whitespace();
        let Some(tok) = ws.next() else {
            continue;
        };
        let Some(hex_body) = tok.strip_prefix('#') else {
            continue;
        };
        let expanded = if hex_body.len() == 3 && hex_body.chars().all(|c| c.is_ascii_hexdigit()) {
            let mut out = String::with_capacity(7);
            out.push('#');
            for ch in hex_body.chars() {
                out.push(ch);
                out.push(ch);
            }
            Some(out)
        } else if (hex_body.len() == 6 || hex_body.len() == 8)
            && hex_body.chars().all(|c| c.is_ascii_hexdigit())
        {
            Some(tok.to_owned())
        } else {
            None
        };
        if let Some(hex) = expanded {
            stops.push(hex);
            if let Some(off_tok) = ws.next() {
                if let Some(pct_str) = off_tok.strip_suffix('%') {
                    if let Ok(pct) = pct_str.trim().parse::<f32>() {
                        if pct.is_finite() {
                            parsed_offsets.push((pct / 100.0).clamp(0.0, 1.0));
                        }
                    }
                }
            }
        }
    }
    let offsets = if parsed_offsets.len() == stops.len() {
        parsed_offsets
    } else {
        Vec::new()
    };
    (stops, offsets)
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

/// Preserve video segment indices (which also address crops, layouts and captions).
/// Only audio is split at narration edits, trim edges and speed changes.
fn project_recording_audio(
    doc: &AxcutDocument,
    visible: &[AxcutClip],
    assets: &HashMap<&str, &AxcutAsset>,
    mute_recording: bool,
    tracks: &mut Vec<SceneAudioTrack>,
) -> Vec<[f64; 2]> {
    use crate::audio_live::{audible_narration, doc_speed_spans, project_doc_raw_to_programme_sec};

    let speeds = doc_speed_spans(doc);
    let mut mutes: Vec<Interval> = doc.timeline.mute_ranges.iter().map(|m| Interval {
        start_sec: m.start_sec,
        end_sec: m.end_sec,
    }).collect();
    let mut emit = |part: Interval, host: Interval, wav_start: f64, curve: Curve, track: &SceneAudioTrack| {
        let mut edges = vec![part.start_sec, part.end_sec];
        for speed in &speeds {
            for edge in [speed.start_sec, speed.end_sec] {
                if part.start_sec < edge && edge < part.end_sec {
                    edges.push(edge);
                }
            }
        }
        edges.sort_by(f64::total_cmp);
        edges.dedup();
        let mut start_sec = project_doc_raw_to_programme_sec(doc, part.start_sec);
        for pair in edges.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let rate = speeds.iter().find(|r| a >= r.start_sec && a < r.end_sec)
                .map_or(1.0, |r| r.speed);
            // A generated voice follows the voice line of its clip, the system sound its own.
            let lines = doc.timeline.clips.iter()
                .find(|c| c.timeline_start_sec <= a + 1e-9 && a + 1e-9 < c.timeline_end_sec)
                .and_then(|c| Some((c, c.sound.as_ref().filter(|s| !s.line(curve).is_neutral())?)))
                .map(|(c, sound)| {
                    let base = c.source_start_sec - c.timeline_start_sec;
                    clip_sound::points(sound.line(curve), [a + base, b + base]).into_iter()
                        .map(|(t, level)| [(t - base - a) / rate, level]).collect()
                });
            tracks.push(SceneAudioTrack {
                lines: lines.into_iter().collect(),
                start_sec,
                trim_start_sec: wav_start + (a - host.start_sec),
                trim_end_sec: Some(wav_start + (b - host.start_sec)),
                playback_rate: (rate != 1.0).then_some(rate),
                fade_in_sec: if a == host.start_sec { track.fade_in_sec } else { 0.0 },
                fade_out_sec: if b == host.end_sec { track.fade_out_sec } else { 0.0 },
                ..track.clone()
            });
            start_sec += (b - a) / rate;
        }
    };

    let segments: Vec<_> = visible.iter().map(|clip| {
        (clip, segment_raw_span_sec(clip, &doc.timeline.clips))
    }).collect();
    let project_loudness = loudness_preset(doc);
    for (t, window) in audible_narration(doc, None) {
        mutes.push(window.raw);
        let Some(asset) = assets.get(t.asset_id.as_str()) else { continue };
        let take = SceneAudioTrack {
            path: asset.original_path.clone(),
            gain_db: t.gain_db as f32,
            fade_in_sec: t.fade_in_ms as f64 / 1000.0,
            fade_out_sec: t.fade_out_ms as f64 / 1000.0,
            kind: SceneAudioTrackKind::Voiceover,
            normalization: Some(project_loudness),
            ..Default::default()
        };
        for (_, seg) in &segments {
            let part = Interval {
                start_sec: window.raw.start_sec.max(seg.start_sec),
                end_sec: window.raw.end_sec.min(seg.end_sec),
            };
            if part.end_sec > part.start_sec {
                emit(part, window.raw, window.wav_offset_sec, Curve::Voice, &take);
            }
        }
    }

    // An avatar voice is a replacement for the recording. Its external WAV must
    // obey the same silences, even when an erasure leaves no replacement take.
    if !mute_recording {
        for (clip, raw) in segments {
            let Some(asset) = assets.get(clip.asset_id.as_str()) else { continue };
            let mut kept = vec![raw];
            for mute in &mutes {
                kept = subtract_interval(&kept, *mute);
            }
            // The mutes silence the mix of the take. Its system sound plays on in their place.
            let mix = asset.effective_audio_source_path();
            if let [_, Some(path)] = crate::take_sounds::played_apart(mix) {
                let system = SceneAudioTrack {
                    path,
                    heard_as: Some(mix.to_owned()),
                    kind: SceneAudioTrackKind::Voiceover,
                    normalization: Some(project_loudness),
                    ..Default::default()
                };
                let replaced = kept.iter().fold(vec![raw], |rest, k| subtract_interval(&rest, *k));
                for part in replaced {
                    emit(part, raw, clip.source_start_sec, Curve::Others, &system);
                }
            }
            let Some(path) = asset.camera_track.as_ref().and_then(|c| c.active_override_audio_path())
            else { continue };
            let avatar = SceneAudioTrack {
                path: path.to_owned(),
                fade_in_sec: 0.02,
                fade_out_sec: 0.04,
                kind: SceneAudioTrackKind::Voiceover,
                normalization: Some(project_loudness),
                ..Default::default()
            };
            for part in kept {
                emit(part, raw, clip.source_start_sec, Curve::Voice, &avatar);
            }
        }
    }

    mutes.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let mut projected: Vec<[f64; 2]> = Vec::new();
    for mute in mutes {
        let a = project_doc_raw_to_programme_sec(doc, mute.start_sec);
        let b = project_doc_raw_to_programme_sec(doc, mute.end_sec);
        if b <= a {
            continue;
        }
        if let Some(last) = projected.last_mut().filter(|last| a <= last[1]) {
            last[1] = last[1].max(b);
        } else {
            projected.push([a, b]);
        }
    }
    projected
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
        .unwrap_or(true);
    let webcam_shape = legacy
        .and_then(|m| m.get("webcamMaskShape"))
        .and_then(Value::as_str)
        .unwrap_or("square")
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
    let raw_webcam_bg_mode = legacy
        .and_then(|m| m.get("webcamBackgroundMode"))
        .and_then(Value::as_str)
        .unwrap_or("none");
    let legacy_chromakey_mode = raw_webcam_bg_mode.eq_ignore_ascii_case("chromakey");
    let webcam_bg_mode = if legacy_chromakey_mode {
        "transparent"
    } else {
        raw_webcam_bg_mode
    };
    let webcam_keying_method = legacy
        .and_then(|m| m.get("webcamKeyingMethod"))
        .and_then(Value::as_str)
        .unwrap_or(if legacy_chromakey_mode { "chromakey" } else { "ai" });
    let use_chroma_key = legacy_chromakey_mode
        || webcam_keying_method.eq_ignore_ascii_case("chromakey")
        || webcam_keying_method.eq_ignore_ascii_case("greenscreen");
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
        .and_then(|m| {
            m.get("webcamWallpaper")
                .or_else(|| m.get("cameraBackgroundImage"))
        })
        .and_then(Value::as_str);
    let chroma_key = if use_chroma_key {
        let color = legacy
            .and_then(|m| m.get("webcamChromaKeyColor"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit()))
            .unwrap_or(DEFAULT_WEBCAM_CHROMA_KEY_COLOR)
            .to_ascii_uppercase();
        let similarity = legacy
            .and_then(|m| m.get("webcamChromaKeySimilarity"))
            .and_then(Value::as_f64)
            .map(|v| (v as f32).clamp(0.01, 0.95))
            .unwrap_or(DEFAULT_WEBCAM_CHROMA_KEY_SIMILARITY);
        let smoothness = legacy
            .and_then(|m| m.get("webcamChromaKeySmoothness"))
            .and_then(Value::as_f64)
            .map(|v| (v as f32).clamp(0.005, 0.5))
            .unwrap_or(DEFAULT_WEBCAM_CHROMA_KEY_SMOOTHNESS);
        let spill = legacy
            .and_then(|m| m.get("webcamChromaKeySpill"))
            .and_then(Value::as_f64)
            .map(|v| (v as f32).clamp(0.0, 1.0))
            .unwrap_or(DEFAULT_WEBCAM_CHROMA_KEY_SPILL);
        Some(SceneChromaKey {
            color,
            similarity,
            smoothness,
            spill,
        })
    } else {
        None
    };
    let webcam_effect = if matches!(webcam_bg_mode, "transparent" | "blur" | "custom") {
        Some(SceneWebcamEffect {
            mode: webcam_bg_mode.to_owned(),
            blur_intensity: webcam_blur_intensity.clamp(0.0, 1.0),
            background: webcam_wallpaper
                .filter(|s| !s.trim().is_empty())
                .map(|s| parse_background_value(s, None, WallpaperMotion::None)),
            model_path: None,
            chroma_key,
        })
    } else {
        None
    };
    let frame = legacy
        .and_then(|m| m.get("frame"))
        .and_then(Value::as_str)
        .map(parse_scene_frame)
        .unwrap_or(SceneFrame::None);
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
        .unwrap_or(DEFAULT_WALLPAPER);

    let background = parse_background_value(
        wallpaper,
        legacy
            .and_then(|m| m.get("wallpaperGradient"))
            .and_then(Value::as_object),
        motion,
    );

    let legacy_cursor = legacy.and_then(|m| m.get("cursor")).and_then(Value::as_object);
    let cursor_show = legacy
        .and_then(|m| m.get("cursorShow"))
        .or_else(|| legacy_cursor.and_then(|c| c.get("show")))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let cursor_auto_hide = legacy
        .and_then(|m| m.get("cursorAutoHide"))
        .or_else(|| legacy_cursor.and_then(|c| c.get("autoHide")))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cursor_size = legacy
        .and_then(|m| m.get("cursorSize"))
        .or_else(|| legacy_cursor.and_then(|c| c.get("size")))
        .and_then(Value::as_f64)
        .unwrap_or(3.6) as f32;
    let cursor_smoothing = legacy
        .and_then(|m| m.get("cursorSmoothing"))
        .or_else(|| legacy_cursor.and_then(|c| c.get("smoothing")))
        .and_then(Value::as_f64)
        .unwrap_or(0.3) as f32;
    let cursor_motion_blur = legacy
        .and_then(|m| m.get("cursorMotionBlur"))
        .or_else(|| legacy_cursor.and_then(|c| c.get("motionBlur")))
        .and_then(Value::as_f64)
        .unwrap_or(0.35) as f32;
    let cursor_click_bounce = legacy
        .and_then(|m| m.get("cursorClickBounce"))
        .or_else(|| legacy_cursor.and_then(|c| c.get("clickBounce")))
        .and_then(|v| {
            v.as_f64()
                .or_else(|| v.as_bool().map(|b| if b { 1.0 } else { 0.0 }))
        })
        .unwrap_or(1.0) as f32;
    let cursor_model3d = legacy
        .and_then(|m| m.get("cursorModel3d").or_else(|| m.get("cursor3d")))
        .or_else(|| legacy_cursor.and_then(|c| c.get("model3d").or_else(|| c.get("cursor3d"))))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cursor_click_impact = legacy
        .and_then(|m| m.get("cursorClickImpact"))
        .or_else(|| legacy_cursor.and_then(|c| c.get("clickImpact")))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cursor_touch_trail = legacy
        .and_then(|m| m.get("cursorTouchTrail"))
        .or_else(|| legacy_cursor.and_then(|c| c.get("touchTrail")))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cursor_theme = legacy
        .and_then(|m| m.get("cursorTheme"))
        .or_else(|| legacy_cursor.and_then(|c| c.get("theme")))
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_owned();

    let auto_focus_all = legacy
        .and_then(|m| m.get("autoFocusAll"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let depth_of_field = legacy
        .and_then(|m| m.get("depthOfField"))
        .and_then(Value::as_bool)
        .unwrap_or(true);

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
            focus_mode: if auto_focus_all {
                Some("auto".to_owned())
            } else {
                z.focus_mode.map(|fm| match fm {
                    ZoomFocusMode::Manual => "manual".to_owned(),
                    ZoomFocusMode::Auto => "auto".to_owned(),
                })
            },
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

    let crop_by_clip: Vec<Option<SceneCrop>> = visible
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

    let aspect = output.width.max(1) as f32 / output.height.max(1) as f32;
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
    .map(|p| {
        build_scene_annotation(
            &p.region,
            p.id,
            p.clip_index,
            p.start_ms / 1000.0,
            p.end_ms / 1000.0,
            aspect,
        )
    })
    .collect();
    annotations.sort_by_key(|a| a.z_index);

    let cap_settings = read_caption_settings(doc);
    if cap_settings.enabled {
        let cues = crate::captions::scene_caption_cues(doc, &cap_settings, &visible);
        annotations.extend(caption_cues_to_scene_annotations(&cues, &cap_settings, aspect));
    }

    let speed_regions: Vec<SceneSpeedRegion> = if !doc.timeline.speed_ranges.is_empty() {
        let mut out = Vec::new();
        for sp in &doc.timeline.speed_ranges {
            if !sp.start_sec.is_finite() || !sp.end_sec.is_finite() || sp.end_sec <= sp.start_sec {
                continue;
            }
            let speed = crate::audio_live::parse_speed_multiplier(&sp.reason);
            if visible.is_empty() {
                out.push(SceneSpeedRegion {
                    clip_index: None,
                    start_sec: sp.start_sec.max(0.0),
                    end_sec: sp.end_sec.max(0.0),
                    speed,
                });
            } else {
                for (clip_idx, clip) in visible.iter().enumerate() {
                    let seg_raw = crate::timeline::segment_raw_span_sec(clip, &doc.timeline.clips);
                    let ov_s = sp.start_sec.max(seg_raw.start_sec);
                    let ov_e = sp.end_sec.min(seg_raw.end_sec);
                    if ov_e > ov_s + 1e-6 {
                        let src_s = clip.source_start_sec + (ov_s - seg_raw.start_sec);
                        let src_e = clip.source_start_sec + (ov_e - seg_raw.start_sec);
                        out.push(SceneSpeedRegion {
                            clip_index: Some(clip_idx),
                            start_sec: src_s,
                            end_sec: src_e,
                            speed,
                        });
                    }
                }
            }
        }
        out
    } else {
        let mut out = Vec::new();
        if let Some(arr) = legacy
            .and_then(|m| m.get("speedRegions"))
            .and_then(Value::as_array)
        {
            for item in arr {
                let (Some(start_ms), Some(end_ms), Some(raw_speed)) = (
                    item.get("startMs").and_then(Value::as_f64),
                    item.get("endMs").and_then(Value::as_f64),
                    item.get("speed").and_then(Value::as_f64),
                ) else {
                    continue;
                };
                if !start_ms.is_finite() || !end_ms.is_finite() || end_ms <= start_ms || !raw_speed.is_finite() || raw_speed <= 0.0 {
                    continue;
                }
                let speed = crate::timeline::clamp_playback_speed(raw_speed);
                let sp_start = start_ms / 1000.0;
                let sp_end = end_ms / 1000.0;
                if visible.is_empty() {
                    out.push(SceneSpeedRegion {
                        clip_index: None,
                        start_sec: item
                            .get("sourceStartSec")
                            .and_then(Value::as_f64)
                            .unwrap_or(sp_start),
                        end_sec: item
                            .get("sourceEndSec")
                            .and_then(Value::as_f64)
                            .unwrap_or(sp_end),
                        speed,
                    });
                } else {
                    for (clip_idx, clip) in visible.iter().enumerate() {
                        let seg_raw = crate::timeline::segment_raw_span_sec(clip, &doc.timeline.clips);
                        let ov_s = sp_start.max(seg_raw.start_sec);
                        let ov_e = sp_end.min(seg_raw.end_sec);
                        if ov_e > ov_s + 1e-6 {
                            let src_s = clip.source_start_sec + (ov_s - seg_raw.start_sec);
                            let src_e = clip.source_start_sec + (ov_e - seg_raw.start_sec);
                            out.push(SceneSpeedRegion {
                                clip_index: Some(clip_idx),
                                start_sec: src_s,
                                end_sec: src_e,
                                speed,
                            });
                        }
                    }
                }
            }
        }
        out
    };

    let mute_recording = recording_muted(doc);
    let voice_enhance = legacy
        .and_then(|m| m.get("voiceEnhance"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let echo_cancellation = legacy
        .and_then(|m| m.get("echoCancellation"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mix_to_mono = mix_to_mono_enabled(doc);
    let project_loudness = loudness_preset(doc);
    let project_loudness_target = project_loudness.target_lufs();
    // The clips already omit the recording when muted. Applying that switch
    // to the master gain would also silence narration, music and clicks.
    let output_gain_db = legacy
        .and_then(|m| m.get("audioGainDb").or_else(|| m.get("outputGainDb")))
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;

    let assets_by_id: HashMap<&str, &AxcutAsset> = doc
        .assets
        .iter()
        .map(|a| (a.id.as_str(), a))
        .collect();
    let kept = crate::timeline::kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges);
    let speeds = crate::audio_live::doc_speed_spans(doc);
    let mut audio_tracks: Vec<SceneAudioTrack> =
        build_continuous_audio_tracks(doc, &assets_by_id, &kept, &speeds);
    for piece in crate::audio_live::voiceover_pieces(doc, &kept, &speeds) {
        let Some(asset) = assets_by_id.get(piece.track.asset_id.as_str()) else { continue };
        audio_tracks.push(SceneAudioTrack {
            path: asset.original_path.clone(),
            start_sec: piece.start_sec,
            gain_db: piece.track.gain_db as f32,
            trim_start_sec: piece.source.start_sec,
            trim_end_sec: Some(piece.source.end_sec),
            fade_in_sec: piece.fade_in_ms as f64 / 1000.,
            fade_out_sec: piece.fade_out_ms as f64 / 1000.,
            kind: SceneAudioTrackKind::Voiceover,
            playback_rate: None,
            lines: keys_line(piece.track, piece.source.start_sec),
            heard_as: None,
            normalization: Some(project_loudness),
        });
    }
    // A voice that runs across clips also follows the line of the clip it is heard on.
    let film = programme_line(doc, &kept, &speeds);
    if !film.is_empty() {
        for t in audio_tracks.iter_mut().filter(|t| t.kind == SceneAudioTrackKind::Voiceover) {
            t.lines.push(film.iter().map(|[at, level]| [at - t.start_sec, *level]).collect());
        }
    }
    // Visual seams do not split a WAV or add new audio fades.
    let audio_windows = doc.assets.iter().any(|a| a.camera_track.as_ref()
        .is_some_and(|t| t.narration_camera.is_some()))
        .then(|| resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges));
    let primary_mutes = project_recording_audio(
        doc, audio_windows.as_deref().unwrap_or(&visible), &assets_by_id, mute_recording, &mut audio_tracks,
    );

    let aspect_ratio_str = legacy
        .and_then(|m| m.get("aspectRatio"))
        .and_then(Value::as_str)
        .unwrap_or("auto");
    let even_border = aspect_ratio_str.eq_ignore_ascii_case("auto");
    let format_follow_cursor = legacy
        .and_then(|m| m.get("formatFollowCursor"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let padding_pct = (padding * 100.0).clamp(0.0, 100.0);
    let canvas_w = (output.width.max(2)) as f32;
    let canvas_h = (output.height.max(2)) as f32;
    let max_content = padded_content_size(canvas_w, canvas_h, padding_pct, even_border);
    let is_block_layout = matches!(preset.as_str(), "dual-frame" | "vertical-stack");

    // Determine whether format-fill ("Follow cursor") is active: fixed non-auto ratio differing
    // by >1% from recording shape, no device frame, and not a block camera layout.
    let first_clip_screen_dims = visible.first().map(|c| {
        let vid = assets_by_id.get(c.asset_id.as_str()).and_then(|a| a.video.as_ref());
        let cw = c.crop_region.map_or(1.0, |cr| cr.width as f32);
        let ch = c.crop_region.map_or(1.0, |cr| cr.height as f32);
        let sw = (vid.map_or(1920, |v| v.width).max(1) as f32 * cw).round().max(1.0);
        let sh = (vid.map_or(1080, |v| v.height).max(1) as f32 * ch).round().max(1.0);
        (sw, sh)
    });
    let format_fill = format_follow_cursor
        && !even_border
        && !aspect_ratio_str.eq_ignore_ascii_case("native")
        && frame == SceneFrame::None
        && !is_block_layout
        && first_clip_screen_dims.is_some_and(|(sw, sh)| {
            let src_ar = sw / sh.max(1.0);
            let out_ar = canvas_w / canvas_h.max(1.0);
            ((src_ar / out_ar) - 1.0).abs() >= 0.01
        });

    let webcam_crop_box = webcam_crop.map_or((1.0_f32, 1.0_f32), |c| (c.width, c.height));
    let webcam_size_frac = (webcam_size_preset.clamp(15.0, 50.0)) / 100.0;
    let default_cam_roundness = match webcam_shape.as_str() {
        "circle" => 1.0_f32,
        "square" => 0.70_f32,
        _ => 0.40_f32,
    };
    let eff_cam_roundness = webcam_roundness.unwrap_or(default_cam_roundness);

    struct ClipGeom {
        sw: f32,
        sh: f32,
        has_cam: bool,
        cam_dims: Option<(f32, f32)>,
    }
    let clip_geom: Vec<ClipGeom> = visible
        .iter()
        .enumerate()
        .map(|(idx, clip)| {
            let asset = assets_by_id.get(clip.asset_id.as_str());
            let vid = asset.and_then(|a| a.video.as_ref());
            let crop = crop_by_clip.get(idx).and_then(|c| *c);
            let sw = (vid.map_or(1920, |v| v.width).max(1) as f32
                * crop.map_or(1.0, |cr| cr.width))
            .round()
            .max(1.0);
            let sh = (vid.map_or(1080, |v| v.height).max(1) as f32
                * crop.map_or(1.0, |cr| cr.height))
            .round()
            .max(1.0);
            let cam_track = asset.and_then(|a| clip_camera(a, clip));
            let has_cam = cam_track.is_some();
            let cam_dims = cam_track.map(|ct| {
                let cw = ct.width.unwrap_or(960).max(1) as f32 * webcam_crop_box.0;
                let ch = ct.height.unwrap_or(720).max(1) as f32 * webcam_crop_box.1;
                (cw.round().max(1.0), ch.round().max(1.0))
            });
            ClipGeom {
                sw,
                sh,
                has_cam,
                cam_dims,
            }
        })
        .collect();

    let resolve_clip_layout =
        |idx: usize, preset_str: &str, anchor_override: Option<&str>| -> ResolvedClipLayout {
            let ClipGeom {
                sw,
                sh,
                has_cam,
                cam_dims,
            } = clip_geom[idx];
            let eff_preset = if has_cam { preset_str } else { "no-webcam" };
            let eff_anchor = anchor_override.unwrap_or(webcam_anchor.as_str());
            let preset_is_block = matches!(eff_preset, "dual-frame" | "vertical-stack");
            let clip_format_fill = format_follow_cursor
                && !even_border
                && !aspect_ratio_str.eq_ignore_ascii_case("native")
                && frame == SceneFrame::None
                && !preset_is_block
                && {
                    let src_ar = sw / sh.max(1.0);
                    let out_ar = canvas_w / canvas_h.max(1.0);
                    ((src_ar / out_ar) - 1.0).abs() >= 0.01
                };
            compute_resolved_clip_layout(
                (canvas_w, canvas_h),
                max_content,
                if clip_format_fill {
                    max_content
                } else {
                    (sw, sh)
                },
                cam_dims,
                eff_preset,
                webcam_size_frac,
                eff_anchor,
                &webcam_shape,
                eff_cam_roundness,
                frame,
                clip_format_fill,
            )
        };

    let base_preset_enum =
        parse_layout_preset(preset.as_str()).unwrap_or(LayoutPreset::PictureInPicture);
    let default_anchor_enum = default_webcam_anchor(doc);
    let layout_by_clip: Vec<Option<ResolvedClipLayout>> = (0..visible.len())
        .map(|idx| {
            let clip_preset = visible[idx]
                .forced_layout_preset()
                .map(|p| resolve_webcam_layout_preset(p, clip_geom[idx].has_cam).as_str())
                .unwrap_or(preset.as_str());
            Some(resolve_clip_layout(idx, clip_preset, None))
        })
        .collect();

    // Source-anchored layout region changes (`src/native/sceneDescription.ts:1390-1465`)
    let stored_layouts = shown_layouts(doc);
    let has_silences = doc.timeline.clips.iter().any(|c| !silences(doc, c).is_empty());
    let has_stored_layouts = doc
        .layout_regions
        .as_ref()
        .is_some_and(|v| !v.is_empty());
    let projected_layouts = if has_stored_layouts || has_silences {
        let mut make_layout_id = || next_unique_id("layout");
        project_regions_to_source(
            &stored_layouts,
            &visible,
            &doc.timeline.clips,
            &mut make_layout_id,
        )
    } else {
        Vec::new()
    };
    let mut layout_regions: Vec<SceneLayoutRegion> = projected_layouts
        .into_iter()
        .filter_map(|proj| {
            let clip_index = proj.clip_index?;
            if clip_index >= visible.len() || visible[clip_index].forced_layout_preset().is_some() {
                return None;
            }
            let has_cam = clip_geom[clip_index].has_cam;
            let requested = proj
                .region
                .legacy_camera
                .as_ref()
                .map(|lc| lc.base_preset)
                .unwrap_or(proj.region.preset);
            let eff_preset = resolve_webcam_layout_preset(requested, has_cam);
            let eff_anchor = (eff_preset == LayoutPreset::PictureInPicture).then(|| {
                proj.region
                    .pip_anchor
                    .unwrap_or(default_anchor_enum)
                    .as_str()
                    .to_owned()
            });
            let layout = resolve_clip_layout(clip_index, eff_preset.as_str(), eff_anchor.as_deref());
            let previous = stored_layouts.iter().find(|r| {
                r.clip_id == proj.region.clip_id
                    && r.source_end_sec.is_some()
                    && proj.region.source_start_sec.is_some()
                    && (r.source_end_sec.unwrap() - proj.region.source_start_sec.unwrap()).abs()
                        < 0.001
            });
            let (from_layout, from_preset, from_webcam_reactive_zoom, from_webcam_anchor) =
                if proj.region.legacy_camera.is_none() {
                    if let Some(prev) = previous.filter(|p| p.legacy_camera.is_none()) {
                        let prev_preset = resolve_webcam_layout_preset(prev.preset, has_cam);
                        let prev_anchor = (prev_preset == LayoutPreset::PictureInPicture).then(
                            || {
                                prev.pip_anchor
                                    .unwrap_or(default_anchor_enum)
                                    .as_str()
                                    .to_owned()
                            },
                        );
                        if prev_preset != eff_preset || prev_anchor != eff_anchor {
                            (
                                Some(resolve_clip_layout(
                                    clip_index,
                                    prev_preset.as_str(),
                                    prev_anchor.as_deref(),
                                )),
                                Some(prev_preset.as_str().to_owned()),
                                Some(resolve_webcam_reactive_zoom(
                                    prev_preset,
                                    webcam_reactive_zoom,
                                )),
                                prev_anchor,
                            )
                        } else {
                            (None, None, None, None)
                        }
                    } else {
                        (None, None, None, None)
                    }
                } else {
                    (None, None, None, None)
                };
            let keep_screen_clip_from_sec = stored_layouts
                .iter()
                .filter_map(|candidate| {
                    let cand_end = candidate.source_end_sec?;
                    let reg_start = proj.region.source_start_sec?;
                    if candidate.clip_id != proj.region.clip_id || cand_end > reg_start + 0.0001 {
                        return None;
                    }
                    let cand_preset = candidate
                        .legacy_camera
                        .as_ref()
                        .map(|lc| lc.base_preset)
                        .unwrap_or(candidate.preset);
                    if format_fill || (has_cam && is_webcam_block_layout(cand_preset)) {
                        Some(cand_end as f32)
                    } else {
                        None
                    }
                })
                .reduce(f32::max);
            let src_start = proj
                .region
                .source_start_sec
                .unwrap_or(proj.start_ms / 1000.0);
            let src_end = proj
                .region
                .source_end_sec
                .unwrap_or(proj.end_ms / 1000.0);
            let transition_sec = if from_layout.is_some() {
                LAYOUT_TRANSITION_SECONDS
                    .min(((src_end - src_start) * 0.5).max(0.0)) as f32
            } else {
                0.0
            };
            Some(SceneLayoutRegion {
                clip_index,
                start_sec: (proj.start_ms / 1000.0) as f32,
                end_sec: (proj.end_ms / 1000.0) as f32,
                preset: eff_preset.as_str().to_owned(),
                layout,
                webcam_reactive_zoom: resolve_webcam_reactive_zoom(
                    eff_preset,
                    webcam_reactive_zoom,
                ),
                webcam_anchor: eff_anchor,
                from_layout,
                from_preset,
                from_webcam_reactive_zoom,
                from_webcam_anchor,
                keep_screen_clip_from_sec,
                transition_start_sec: src_start as f32,
                transition_sec,
            })
        })
        .collect();

    // A layout never animates from one clip to the next, but a silence on their border does:
    // the voice goes on from one to the other, and so does the camera.
    if has_silences {
        let silent = |idx: usize, at: f32| silences(doc, &visible[idx]).iter().any(|r| r.contains(&f64::from(at)));
        for idx in 1..visible.len() {
            let edge = |last: bool| {
                let own = layout_regions.iter().enumerate().filter(|(_, r)| r.clip_index == idx - usize::from(last));
                let by_start = |a: &(usize, &SceneLayoutRegion), b: &(usize, &SceneLayoutRegion)| a.1.start_sec.total_cmp(&b.1.start_sec);
                if last { own.max_by(by_start) } else { own.min_by(by_start) }.map(|(i, _)| i)
            };
            let (Some(before), Some(after)) = (edge(true), edge(false)) else { continue };
            let from = layout_regions[before].clone();
            let to = &mut layout_regions[after];
            if to.from_layout.is_some()
                || (from.preset == to.preset && from.webcam_anchor == to.webcam_anchor)
                || !(silent(idx - 1, from.start_sec) || silent(idx, to.start_sec))
            {
                continue;
            }
            to.from_layout = Some(from.layout);
            to.from_preset = Some(from.preset);
            to.from_webcam_reactive_zoom = Some(from.webcam_reactive_zoom);
            to.from_webcam_anchor = from.webcam_anchor;
            to.transition_start_sec = to.start_sec;
            to.transition_sec = LAYOUT_TRANSITION_SECONDS.min(f64::from(to.end_sec - to.start_sec) * 0.5) as f32;
        }
    }

    // Compile forced internal layouts ONLY for inserted-speech clips that explicitly hide the
    // webcam (`HideWebcam` / `SubtitleOnly` -> `NoWebcam`) with smooth 0.2s entry/exit transitions,
    // without mutating `doc.layout_regions` / `LayoutLane`. Animated inserted clips are layout-
    // agnostic SSOT clips and receive the document's layout overlay identically to original footage.
    let has_forced_synth_clips = visible.iter().any(|c| c.forced_layout_preset().is_some());
    if has_forced_synth_clips {
        let outgoing_state_for =
            |clip_idx: usize, regions: &[SceneLayoutRegion]| -> (LayoutPreset, Option<String>) {
                if let Some(forced) = visible[clip_idx].forced_layout_preset() {
                    return (
                        resolve_webcam_layout_preset(forced, clip_geom[clip_idx].has_cam),
                        None,
                    );
                }
                if let Some(last_reg) = regions
                    .iter()
                    .filter(|r| r.clip_index == clip_idx)
                    .max_by(|a, b| a.end_sec.total_cmp(&b.end_sec))
                {
                    if let Some(p) = parse_layout_preset(&last_reg.preset) {
                        return (p, last_reg.webcam_anchor.clone());
                    }
                }
                let p = resolve_webcam_layout_preset(base_preset_enum, clip_geom[clip_idx].has_cam);
                let a = (p == LayoutPreset::PictureInPicture).then(|| webcam_anchor.clone());
                (p, a)
            };

        for idx in 0..visible.len() {
            let Some(forced_raw) = visible[idx].forced_layout_preset() else {
                continue;
            };
            let forced_preset = resolve_webcam_layout_preset(forced_raw, clip_geom[idx].has_cam);
            let forced_layout = resolve_clip_layout(idx, forced_preset.as_str(), None);
            let clip_start = visible[idx].source_start_sec.max(0.0);
            let clip_end = visible[idx].resolved_source_end_sec().max(clip_start + 0.05);
            let clip_dur = (clip_end - clip_start).max(0.0);

            let (from_layout, from_preset, from_rz, from_anchor, transition_sec) = if idx > 0 {
                let (prev_preset, prev_anchor) = outgoing_state_for(idx - 1, &layout_regions);
                if prev_preset != forced_preset {
                    let prev_layout =
                        resolve_clip_layout(idx - 1, prev_preset.as_str(), prev_anchor.as_deref());
                    (
                        Some(prev_layout),
                        Some(prev_preset.as_str().to_owned()),
                        Some(resolve_webcam_reactive_zoom(prev_preset, webcam_reactive_zoom)),
                        prev_anchor,
                        LAYOUT_TRANSITION_SECONDS.min(clip_dur * 0.5) as f32,
                    )
                } else {
                    (None, None, None, None, 0.0)
                }
            } else {
                (None, None, None, None, 0.0)
            };

            layout_regions.push(SceneLayoutRegion {
                clip_index: idx,
                start_sec: clip_start as f32,
                end_sec: clip_end as f32,
                preset: forced_preset.as_str().to_owned(),
                layout: forced_layout.clone(),
                webcam_reactive_zoom: resolve_webcam_reactive_zoom(
                    forced_preset,
                    webcam_reactive_zoom,
                ),
                webcam_anchor: None,
                from_layout,
                from_preset,
                from_webcam_reactive_zoom: from_rz,
                from_webcam_anchor: from_anchor,
                keep_screen_clip_from_sec: None,
                transition_start_sec: clip_start as f32,
                transition_sec,
            });

            // Smoothly transition back into the following clip's layout when it differs.
            let next_idx = idx + 1;
            if next_idx < visible.len() && visible[next_idx].forced_layout_preset().is_none() {
                let next_start = visible[next_idx].source_start_sec.max(0.0);
                let next_end = visible[next_idx]
                    .resolved_source_end_sec()
                    .max(next_start + 0.05);
                let next_dur = (next_end - next_start).max(0.0);
                if let Some(first_reg) = layout_regions
                    .iter_mut()
                    .filter(|r| r.clip_index == next_idx)
                    .min_by(|a, b| a.start_sec.total_cmp(&b.start_sec))
                {
                    if first_reg.preset != forced_preset.as_str() && first_reg.from_layout.is_none()
                    {
                        let reg_dur = (first_reg.end_sec - first_reg.start_sec).max(0.0) as f64;
                        first_reg.from_layout = Some(forced_layout);
                        first_reg.from_preset = Some(forced_preset.as_str().to_owned());
                        first_reg.from_webcam_reactive_zoom = Some(resolve_webcam_reactive_zoom(
                            forced_preset,
                            webcam_reactive_zoom,
                        ));
                        first_reg.from_webcam_anchor = None;
                        first_reg.transition_start_sec = first_reg.start_sec;
                        first_reg.transition_sec =
                            LAYOUT_TRANSITION_SECONDS.min(reg_dur * 0.5) as f32;
                    }
                } else {
                    let next_preset = resolve_webcam_layout_preset(
                        base_preset_enum,
                        clip_geom[next_idx].has_cam,
                    );
                    if next_preset != forced_preset {
                        let next_anchor = (next_preset == LayoutPreset::PictureInPicture)
                            .then(|| webcam_anchor.clone());
                        let next_layout = resolve_clip_layout(
                            next_idx,
                            next_preset.as_str(),
                            next_anchor.as_deref(),
                        );
                        layout_regions.push(SceneLayoutRegion {
                            clip_index: next_idx,
                            start_sec: next_start as f32,
                            end_sec: next_end as f32,
                            preset: next_preset.as_str().to_owned(),
                            layout: next_layout,
                            webcam_reactive_zoom: resolve_webcam_reactive_zoom(
                                next_preset,
                                webcam_reactive_zoom,
                            ),
                            webcam_anchor: next_anchor,
                            from_layout: Some(forced_layout),
                            from_preset: Some(forced_preset.as_str().to_owned()),
                            from_webcam_reactive_zoom: Some(resolve_webcam_reactive_zoom(
                                forced_preset,
                                webcam_reactive_zoom,
                            )),
                            from_webcam_anchor: None,
                            keep_screen_clip_from_sec: None,
                            transition_start_sec: next_start as f32,
                            transition_sec: LAYOUT_TRANSITION_SECONDS.min(next_dur * 0.5) as f32,
                        });
                    }
                }
            }
        }
        layout_regions.sort_by(|a, b| {
            a.clip_index
                .cmp(&b.clip_index)
                .then_with(|| a.start_sec.total_cmp(&b.start_sec))
        });
    }

    let legacy_cam_raw = legacy_camera_envelopes(doc);
    let camera_fullscreen_regions: Vec<SceneCameraFullscreenRegion> = if legacy_cam_raw.is_empty() {
        Vec::new()
    } else {
        let mut make_cf_id = || next_unique_id("cf");
        project_regions_to_source(
            &legacy_cam_raw,
            &visible,
            &doc.timeline.clips,
            &mut make_cf_id,
        )
        .into_iter()
        .filter(|p| {
            p.clip_index
                .is_none_or(|ci| ci < visible.len() && visible[ci].forced_layout_preset().is_none())
        })
        .map(|p| SceneCameraFullscreenRegion {
            clip_index: p.clip_index,
            start_sec: p.start_ms / 1000.0,
            end_sec: p.end_ms / 1000.0,
            continues_before: false,
            continues_after: false,
        })
        .collect()
    };

    let primary_layout = layout_by_clip.first().and_then(|l| l.clone());
    let resolved_screen_rect = primary_layout.as_ref().map(|l| l.screen_rect);
    let resolved_webcam_rect = primary_layout.as_ref().and_then(|l| l.webcam_rect);
    let resolved_webcam_pos = resolved_webcam_rect.map(|r| WebcamPosition {
        cx: r.x + r.width * 0.5,
        cy: r.y + r.height * 0.5,
    });
    let resolved_screen_radius_frac = primary_layout.as_ref().and_then(|l| l.screen_radius_frac);
    let resolved_webcam_radius_frac = primary_layout
        .as_ref()
        .and_then(|l| l.webcam_radius_frac)
        .or(webcam_radius_frac);
    let resolved_webcam_shape = primary_layout
        .as_ref()
        .and_then(|l| l.webcam_shape.clone())
        .unwrap_or(webcam_shape);
    let resolved_screen_cover = primary_layout
        .as_ref()
        .map(|l| l.screen_cover)
        .filter(|&c| c);
    let resolved_roundness_frac = if padding_pct > 0.0 || frame != SceneFrame::None {
        border_radius / ROUNDNESS_REFERENCE_PX
    } else {
        0.0
    };

    let resolved_webcam_reactive_zoom = resolve_webcam_reactive_zoom(
        parse_layout_preset(preset.as_str()).unwrap_or(LayoutPreset::PictureInPicture),
        webcam_reactive_zoom,
    );

    let keystroke_settings = read_keystroke_settings(doc);
    // Keep explicit legacy key reads visible in `scene.rs` for SSOT schema auditing
    // (`verify-ssot-architecture.mjs`).
    let _keystroke_legacy_keys = (
        legacy.and_then(|m| m.get("showKeystrokes")),
        legacy.and_then(|m| m.get("keystrokePosition")),
        legacy.and_then(|m| m.get("keystrokeSize")),
        legacy.and_then(|m| m.get("keystrokeTheme")),
        legacy.and_then(|m| m.get("timelineMarkers")),
        legacy.and_then(|m| m.get("colorLut")),
        legacy.and_then(|m| m.get("lutPreset")),
        legacy.and_then(|m| m.get("lutCustomPath")),
        legacy.and_then(|m| m.get("lutIntensity")),
    );
    let color_lut = crate::lut::read_color_lut_settings(legacy, doc.color_lut.as_ref())
        .filter(|c| c.is_active());
    let scene_keystrokes = Some(SceneKeystrokes {
        enabled: keystroke_settings.show_keystrokes,
        position: keystroke_settings.position,
        size: keystroke_settings.size,
        theme: keystroke_settings.theme,
        badges: Vec::new(),
    });

    SceneDescription {
        clips,
        layout: SceneLayout {
            preset,
            webcam_size: webcam_size_frac,
            webcam_shape: resolved_webcam_shape,
            webcam_mirror,
            webcam_position: resolved_webcam_pos,
            webcam_reactive_zoom: resolved_webcam_reactive_zoom,
            webcam_anchor: Some(webcam_anchor),
            webcam_crop,
            webcam_rect: resolved_webcam_rect,
            screen_rect: resolved_screen_rect,
            screen_radius_frac: resolved_screen_radius_frac,
            screen_cover: resolved_screen_cover,
            screen_follow: format_fill.then_some(true),
            layout_by_clip,
            webcam_radius_frac: resolved_webcam_radius_frac,
        },
        effects: SceneEffects {
            padding,
            blur,
            shadow,
            webcam_shadow,
            roundness_frac: resolved_roundness_frac,
            motion_blur,
            frame,
            frame_theme,
            depth_of_field,
            color_lut,
        },
        background,
        zoom_regions,
        annotations,
        speed_regions,
        camera_fullscreen_regions,
        layout_regions,
        cursor: SceneCursor {
            show: cursor_show,
            auto_hide: cursor_auto_hide,
            size: cursor_size,
            smoothing: cursor_smoothing,
            motion_blur: cursor_motion_blur,
            click_bounce: cursor_click_bounce,
            model3d: cursor_model3d,
            click_impact: cursor_click_impact,
            touch_trail: cursor_touch_trail,
            clip_to_bounds: false,
            theme: cursor_theme,
            cursor_sprites: HashMap::new(),
        },
        audio: SceneAudio {
            gain_db: output_gain_db,
            voice_enhance,
            echo_cancellation,
            mix_to_mono,
            loudness_preset: project_loudness,
            loudness_target_lufs: project_loudness_target,
        },
        audio_tracks,
        primary_mutes,
        click_sound: SceneClickSound::default(),
        crop_by_clip,
        rotation_by_clip,
        webcam_effect,
        shader_effects: build_scene_shader_effects(doc, &visible, &speeds),
        keystrokes: scene_keystrokes,
        output,
    }
}

fn keys_line(track: &AxcutAudioTrack, file_sec: f64) -> Vec<Vec<[f64; 2]>> {
    let line: Vec<_> = track.level_keys.iter().map(|k| [k.source_sec - file_sec, k.level]).collect();
    if line.is_empty() { Vec::new() } else { vec![line] }
}

/// Collapse continuous (music / looped voiceover) tracks into deduplicated pills, honor
/// `offset_ms`, `source_start_sec`, `source_end_sec`, `end_ms` (+ `end_overflow_ms`), removed
/// trim head, and expand `loop_enabled` into tiled programme slices matching TS
/// `sceneDescription.ts:945-1072`. Every emitted entry carries a concrete `trim_end_sec`.
fn build_continuous_audio_tracks(
    doc: &AxcutDocument,
    assets_by_id: &HashMap<&str, &AxcutAsset>,
    kept: &[Interval],
    speeds: &[SpeedSpan],
) -> Vec<SceneAudioTrack> {
    let mut collapsed: Vec<AxcutAudioTrack> = Vec::new();
    let mut group_idx: HashMap<String, usize> = HashMap::new();
    for t in doc
        .audio_tracks
        .iter()
        .filter(|t| !t.muted && crate::audio_live::plays_continuously(t))
    {
        if let Some(tid) = t.track_id.as_deref().filter(|s| !s.is_empty()) {
            if let Some(&idx) = group_idx.get(tid) {
                let entry = &mut collapsed[idx];
                if t.start_ms < entry.start_ms {
                    entry.start_ms = t.start_ms;
                    entry.offset_ms = t.offset_ms;
                    if t.source_start_sec.is_some() {
                        entry.source_start_sec = t.source_start_sec;
                    }
                    entry.fade_in_ms = t.fade_in_ms;
                }
                if t.end_ms > entry.end_ms {
                    entry.end_ms = t.end_ms;
                    if t.source_end_sec.is_some() {
                        entry.source_end_sec = t.source_end_sec;
                    }
                    entry.end_overflow_ms = t.end_overflow_ms;
                    entry.fade_out_ms = t.fade_out_ms;
                }
                entry.loop_enabled = entry.loop_enabled || t.loop_enabled;
                continue;
            }
            group_idx.insert(tid.to_owned(), collapsed.len());
        }
        collapsed.push(t.clone());
    }

    let mut out = Vec::new();
    for t in &collapsed {
        let Some(asset) = assets_by_id.get(t.asset_id.as_str()) else {
            continue;
        };
        let raw_start = (t.start_ms / 1000.0).max(0.0);
        let raw_end = (t.end_ms / 1000.0).max(raw_start);
        let overflow_sec = if t.kind == AudioTrackKind::Music {
            t.end_overflow_ms.unwrap_or(0) as f64 / 1000.0
        } else {
            0.0
        };
        let prog_start = project_raw_timeline_sec_to_playback(
            &doc.timeline.clips,
            &doc.timeline.trim_ranges,
            raw_start,
            speeds,
        )
        .max(0.0);
        let span_sec = if doc.timeline.clips.is_empty() {
            (raw_end - raw_start) + overflow_sec
        } else {
            (project_raw_timeline_sec_to_playback(
                &doc.timeline.clips,
                &doc.timeline.trim_ranges,
                raw_end,
                &[],
            ) - project_raw_timeline_sec_to_playback(
                &doc.timeline.clips,
                &doc.timeline.trim_ranges,
                raw_start,
                &[],
            ))
            .max(0.0)
                + overflow_sec
        };
        if span_sec <= 1e-6 {
            continue;
        }
        let offset_sec = t
            .source_start_sec
            .unwrap_or_else(|| (t.offset_ms as f64 / 1000.0).max(0.0))
            .max(0.0);
        let from = t.loop_start_sec.filter(|_| t.loop_enabled).unwrap_or(offset_sec);
        let explicit_end = t
            .source_end_sec
            .filter(|e| e.is_finite() && *e > from);
        let asset_dur = asset
            .duration_sec
            .filter(|d| d.is_finite() && *d > from)
            .or_else(|| (t.duration_sec.is_finite() && t.duration_sec > from).then_some(t.duration_sec));
        let source_end_bound = match (explicit_end, asset_dur) {
            (Some(e), Some(d)) => Some(e.min(d)),
            (Some(e), None) => Some(e),
            (None, Some(d)) => Some(d),
            (None, None) => None,
        };
        let window_sec = source_end_bound
            .map(|e| (e - from).max(0.0))
            .unwrap_or(span_sec);
        if window_sec <= 1e-6 {
            continue;
        }
        // If the track's head sits inside a cut, advance past the removed head (matching TS #1522).
        let head_sec = if kept.is_empty() {
            0.0
        } else {
            let in_kept = kept
                .iter()
                .any(|k| raw_start >= k.start_sec && raw_start < k.end_sec);
            if in_kept {
                0.0
            } else {
                kept.iter()
                    .find(|k| k.start_sec >= raw_start)
                    .map(|k| (k.start_sec - raw_start).max(0.0))
                    .unwrap_or(0.0)
            }
        };
        let kind = match t.kind {
            AudioTrackKind::Voiceover => SceneAudioTrackKind::Voiceover,
            AudioTrackKind::Music => SceneAudioTrackKind::Music,
        };
        let track_norm = match kind {
            SceneAudioTrackKind::Voiceover => Some(loudness_preset(doc)),
            SceneAudioTrackKind::Music => None,
        };
        let fade_in_sec = (t.fade_in_ms as f64 / 1000.0).max(0.0);
        let fade_out_sec = (t.fade_out_ms as f64 / 1000.0).max(0.0);

        if !t.loop_enabled {
            let from_sec = offset_sec + head_sec;
            let left_sec = if source_end_bound.is_some() {
                window_sec - head_sec
            } else {
                window_sec
            };
            if left_sec <= 1e-6 {
                continue;
            }
            let play_len = left_sec.min(span_sec);
            out.push(SceneAudioTrack {
                path: asset.original_path.clone(),
                start_sec: prog_start,
                gain_db: t.gain_db as f32,
                trim_start_sec: from_sec,
                trim_end_sec: Some(from_sec + play_len),
                playback_rate: None,
                fade_in_sec,
                fade_out_sec,
                kind,
                lines: keys_line(t, from_sec),
                heard_as: None,
                normalization: track_norm,
            });
        } else {
            let mut played = 0.0_f64;
            let mut slices = 0usize;
            while played + 1e-6 < span_sec && slices < 1000 {
                let phase_sec = if slices == 0 {
                    (offset_sec - from + head_sec) % window_sec
                } else {
                    0.0
                };
                let this_sec = (window_sec - phase_sec).min(span_sec - played);
                if this_sec <= 1e-6 {
                    break;
                }
                let is_first = slices == 0;
                let is_last = played + this_sec >= span_sec - 1e-6;
                out.push(SceneAudioTrack {
                    path: asset.original_path.clone(),
                    start_sec: prog_start + played,
                    gain_db: t.gain_db as f32,
                    trim_start_sec: from + phase_sec,
                    trim_end_sec: Some(from + phase_sec + this_sec),
                    playback_rate: None,
                    fade_in_sec: if is_first { fade_in_sec } else { 0.0 },
                    fade_out_sec: if is_last { fade_out_sec } else { 0.0 },
                    kind,
                    lines: keys_line(t, offset_sec + head_sec + played),
                    heard_as: None,
                    normalization: track_norm,
                });
                played += this_sec;
                slices += 1;
            }
        }
    }
    out
}

fn parse_hex_rgba_f32(hex: &str) -> Option<Vec<f32>> {
    let body = hex.strip_prefix('#')?;
    if !(body.len() == 6 || body.len() == 8) || !body.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let ch = |i: usize| u8::from_str_radix(&body[i * 2..i * 2 + 2], 16).ok().map(|b| b as f32 / 255.0);
    let r = ch(0)?;
    let g = ch(1)?;
    let b = ch(2)?;
    let a = if body.len() == 8 { ch(3)? } else { 1.0 };
    Some(vec![r, g, b, a])
}

/// Pack a document shader parameter value into the native compositor uniform representation
/// (`Scalar(f32)` for number/toggle, `Vector([x, y])` for point, `Vector([r, g, b, a])` for color),
/// falling back to the parameter's clamped default when absent or mismatched.
pub fn native_shader_effect_value(
    param: &ShaderEffectParam,
    value: Option<&ShaderEffectValue>,
) -> ShaderParamValue {
    match param {
        ShaderEffectParam::Number { default, min, max, .. } => {
            let v = match value {
                Some(ShaderEffectValue::Number(n)) if n.is_finite() => n.clamp(*min, *max),
                _ => default.clamp(*min, *max),
            };
            ShaderParamValue::Scalar(v as f32)
        }
        ShaderEffectParam::Toggle { default, .. } => {
            let b = match value {
                Some(ShaderEffectValue::Toggle(flag)) => *flag,
                _ => *default,
            };
            ShaderParamValue::Scalar(if b { 1.0 } else { 0.0 })
        }
        ShaderEffectParam::Color { default, .. } => {
            let rgba = match value {
                Some(ShaderEffectValue::Color(hex)) => parse_hex_rgba_f32(hex),
                _ => None,
            }
            .or_else(|| parse_hex_rgba_f32(default))
            .unwrap_or_else(|| vec![1.0, 1.0, 1.0, 1.0]);
            ShaderParamValue::Vector(rgba)
        }
        ShaderEffectParam::Point { default, .. } => {
            let (x, y) = match value {
                Some(ShaderEffectValue::Point(pt)) if pt.x.is_finite() && pt.y.is_finite() => {
                    (pt.x.clamp(0.0, 1.0), pt.y.clamp(0.0, 1.0))
                }
                _ => (default.x.clamp(0.0, 1.0), default.y.clamp(0.0, 1.0)),
            };
            ShaderParamValue::Vector(vec![x as f32, y as f32])
        }
    }
}

/// Convert a document shader keyframe list into time-sorted compositor [`ShaderKeyframe`]s
/// matching `src/lib/ai-edition/shaderEffects.ts#nativeShaderEffectTrack`.
pub fn native_shader_effect_track(
    param: &ShaderEffectParam,
    track: &[ShaderEffectKeyframe],
) -> Vec<ShaderKeyframe> {
    let mut sorted: Vec<&ShaderEffectKeyframe> = track
        .iter()
        .filter(|kf| kf.at_sec.is_finite())
        .collect();
    sorted.sort_by(|a, b| a.at_sec.total_cmp(&b.at_sec));
    sorted
        .into_iter()
        .map(|kf| {
            let value = native_shader_effect_value(param, Some(&kf.value));
            let is_toggle = matches!(param, ShaderEffectParam::Toggle { .. });
            let mut bezier = None;
            let mut spring = None;
            let mut hold = is_toggle;
            if !is_toggle {
                match &kf.ease {
                    Some(ShaderEffectEase::Named(ShaderEffectNamedEase::Hold)) => {
                        hold = true;
                    }
                    Some(ShaderEffectEase::Named(ShaderEffectNamedEase::Linear)) => {
                        bezier = Some([0.0, 0.0, 1.0, 1.0]);
                    }
                    Some(ShaderEffectEase::Named(ShaderEffectNamedEase::EaseIn)) => {
                        bezier = Some([0.42, 0.0, 1.0, 1.0]);
                    }
                    Some(ShaderEffectEase::Named(ShaderEffectNamedEase::EaseOut)) => {
                        bezier = Some([0.0, 0.0, 0.58, 1.0]);
                    }
                    Some(ShaderEffectEase::Named(ShaderEffectNamedEase::EaseInOut)) => {
                        bezier = Some([0.42, 0.0, 0.58, 1.0]);
                    }
                    Some(ShaderEffectEase::Bezier([x1, y1, x2, y2])) => {
                        bezier = Some([*x1 as f32, *y1 as f32, *x2 as f32, *y2 as f32]);
                    }
                    Some(ShaderEffectEase::Spring { spring: cfg }) => {
                        spring = Some(cfg.bounce as f32);
                    }
                    None => {}
                }
            }
            ShaderKeyframe {
                at_sec: kf.at_sec as f32,
                value,
                bezier,
                spring,
                hold,
            }
        })
        .collect()
}

fn read_doc_shader_effects(doc: &AxcutDocument) -> (Vec<AxcutShaderEffect>, Vec<AxcutShaderEffectRange>) {
    let effects = doc
        .shader_effects
        .clone()
        .or_else(|| {
            doc.legacy_editor
                .as_ref()
                .and_then(|v| v.get("shaderEffects"))
                .and_then(|v| serde_json::from_value::<Vec<AxcutShaderEffect>>(v.clone()).ok())
        })
        .unwrap_or_default();
    let ranges = doc
        .shader_effect_ranges
        .clone()
        .or_else(|| {
            doc.legacy_editor
                .as_ref()
                .and_then(|v| v.get("shaderEffectRanges"))
                .and_then(|v| serde_json::from_value::<Vec<AxcutShaderEffectRange>>(v.clone()).ok())
        })
        .unwrap_or_default();
    (effects, ranges)
}

fn build_scene_shader_effects(
    doc: &AxcutDocument,
    visible: &[AxcutClip],
    speeds: &[SpeedSpan],
) -> Vec<SceneShaderEffect> {
    let (effects, ranges) = read_doc_shader_effects(doc);
    if effects.is_empty() || ranges.is_empty() {
        return Vec::new();
    }
    let effects_by_id: HashMap<&str, &AxcutShaderEffect> =
        effects.iter().map(|e| (e.id.as_str(), e)).collect();

    let mut pill_span_by_id: HashMap<String, (f64, f64)> = HashMap::new();
    for pill in pills::region_pills(&ranges) {
        let prog_start = if doc.timeline.clips.is_empty() {
            pill.start.max(0.0)
        } else {
            project_raw_timeline_sec_to_playback(
                &doc.timeline.clips,
                &doc.timeline.trim_ranges,
                pill.start,
                speeds,
            )
        };
        let prog_end = if doc.timeline.clips.is_empty() {
            pill.end.max(prog_start)
        } else {
            project_raw_timeline_sec_to_playback(
                &doc.timeline.clips,
                &doc.timeline.trim_ranges,
                pill.end,
                speeds,
            )
            .max(prog_start)
        };
        for id in pill.ids {
            pill_span_by_id.insert(id, (prog_start, prog_end));
        }
    }

    let mut fx_seq = 0usize;
    let projected = project_regions_to_source(
        &ranges,
        visible,
        &doc.timeline.clips,
        &mut || {
            fx_seq += 1;
            format!("fxr_proj_{fx_seq}")
        },
    );

    let mut out = Vec::with_capacity(projected.len());
    for proj in projected {
        let range = &proj.region;
        let Some(effect) = effects_by_id.get(range.effect_id.as_str()) else {
            continue;
        };
        let start_sec = proj.start_ms / 1000.0;
        let end_sec = proj.end_ms / 1000.0;
        let (prog_start, prog_end) = pill_span_by_id
            .get(&range.id)
            .copied()
            .unwrap_or((start_sec, end_sec));
        let params: Vec<ShaderParamDecl> = effect
            .params
            .iter()
            .map(|p| ShaderParamDecl {
                name: p.name().to_owned(),
                ty: match p {
                    ShaderEffectParam::Number { .. } => ShaderParamType::Number,
                    ShaderEffectParam::Toggle { .. } => ShaderParamType::Toggle,
                    ShaderEffectParam::Color { .. } => ShaderParamType::Color,
                    ShaderEffectParam::Point { .. } => ShaderParamType::Point,
                },
            })
            .collect();
        let values: HashMap<String, ShaderParamValue> = effect
            .params
            .iter()
            .map(|p| {
                (
                    p.name().to_owned(),
                    native_shader_effect_value(p, range.values.get(p.name())),
                )
            })
            .collect();
        let mut animate: HashMap<String, Vec<ShaderKeyframe>> = HashMap::new();
        if let Some(anim_map) = &range.animate {
            for p in &effect.params {
                if let Some(track) = anim_map.get(p.name()) {
                    let converted = native_shader_effect_track(p, track);
                    if !converted.is_empty() {
                        animate.insert(p.name().to_owned(), converted);
                    }
                }
            }
        }
        out.push(SceneShaderEffect {
            clip_index: proj.clip_index,
            start_sec,
            end_sec,
            programme_start_sec: Some(prog_start),
            programme_end_sec: Some(prog_end),
            target: match range.target {
                DocShaderEffectTarget::Image => ShaderEffectTarget::Image,
                DocShaderEffectTarget::Text => ShaderEffectTarget::Text,
                DocShaderEffectTarget::Both => ShaderEffectTarget::Both,
            },
            contract: effect.contract.max(1),
            code: effect.code.clone(),
            params,
            values,
            animate,
            image: effect.image.as_ref().map(|img| img.path.clone()),
        });
    }
    out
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

pub(crate) fn is_transparent_bg(bg: &str) -> bool {
    let s = bg.trim().to_ascii_lowercase();
    if s.is_empty() || s == "transparent" || s == "none" {
        return true;
    }
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 8 {
            return &hex[6..8] == "00";
        }
        if hex.len() == 4 {
            return &hex[3..4] == "0";
        }
    }
    if let Some(inner) = s.strip_prefix("rgba(").and_then(|rest| rest.strip_suffix(')')) {
        if let Some(alpha) = inner.split(',').nth(3) {
            if let Ok(a) = alpha.trim().parse::<f32>() {
                return a <= 0.001;
            }
        }
    }
    false
}

/// Computes the largest uniform font size (as a fraction of `ROUNDNESS_REFERENCE_PX`)
/// that fits `content` cleanly inside `(box_w_frac, box_h_frac)` at `anchor_aspect`
/// without warping glyphs or splitting single words across lines.
pub(crate) fn fit_text_font_size_rel(
    content: &str,
    box_w_frac: f32,
    box_h_frac: f32,
    anchor_aspect: f32,
    bold: bool,
    has_background: bool,
) -> f32 {
    let ref_h = ROUNDNESS_REFERENCE_PX;
    let ref_w = ref_h * anchor_aspect.clamp(0.25, 4.0);
    let box_w_px = box_w_frac.clamp(0.01, 2.0) * ref_w;
    let box_h_px = box_h_frac.clamp(0.01, 2.0) * ref_h;

    if content.trim().is_empty() {
        return (box_h_px * 0.55 / ref_h).clamp(0.01, 0.45);
    }

    let char_factor = if bold { 0.62_f32 } else { 0.57_f32 };
    let word_width = |word: &str, font_px: f32| -> f32 {
        let units: f32 = word
            .chars()
            .map(|c| if c as u32 >= 0x2E80 { 1.7_f32 } else { 1.0_f32 })
            .sum();
        units * font_px * char_factor
    };

    let fits = |font_px: f32| -> bool {
        let avail_w = box_w_px - 2.0 * (0.45 * font_px) - 4.0;
        if avail_w <= 1.0 {
            return false;
        }
        let pad_v = if has_background { 2.0 * (0.25 * font_px) } else { 0.0 };
        let avail_h = box_h_px - pad_v - 2.0;
        if avail_h <= 1.0 {
            return false;
        }
        let space_w = font_px * 0.30;
        let line_h = font_px * 1.38;
        let mut total_lines = 0usize;

        for raw_line in content.split('\n') {
            if raw_line.trim().is_empty() {
                total_lines += 1;
                continue;
            }
            let mut line_w = 0.0_f32;
            let mut has_word = false;
            for word in raw_line.split_whitespace() {
                let ww = word_width(word, font_px);
                if ww > avail_w {
                    return false;
                }
                if !has_word {
                    line_w = ww;
                    has_word = true;
                    total_lines += 1;
                } else if line_w + space_w + ww <= avail_w {
                    line_w += space_w + ww;
                } else {
                    line_w = ww;
                    total_lines += 1;
                }
            }
        }
        (total_lines as f32) * line_h <= avail_h
    };

    let mut lo = 8.0_f32;
    let mut hi = (box_h_px * 0.92).clamp(8.0, 500.0);
    for _ in 0..18 {
        let mid = 0.5 * (lo + hi);
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo / ref_h).clamp(0.005, 0.85)
}

fn build_scene_annotation(
    ann: &AxcutAnnotationRegion,
    id: String,
    clip_index: Option<usize>,
    start_sec: f64,
    end_sec: f64,
    anchor_aspect: f32,
) -> SceneAnnotation {
    let ann = &*crate::annotation_space::placed(ann, anchor_aspect);
    let kind = match ann.kind {
        AnnotationType::Text => "text",
        AnnotationType::Image => "image",
        AnnotationType::Figure => "figure",
        AnnotationType::Blur => "blur",
    }
    .to_owned();
    let text_body = crate::annotation_content::text_of(ann).to_owned();
    let max_box = crate::annotation_space::max_box(ann.kind);
    let w = (ann.size.width as f32 / 100.0).clamp(0.01, max_box);
    let h = (ann.size.height as f32 / 100.0).clamp(0.01, max_box);
    let is_auto_caption = ann.annotation_source.as_deref() == Some("auto-caption");
    let font_size_rel = if is_auto_caption {
        (ann.style.font_size as f32 / ROUNDNESS_REFERENCE_PX).clamp(0.005, 0.4)
    } else {
        fit_text_font_size_rel(
            &text_body,
            w,
            h,
            anchor_aspect,
            matches!(ann.style.font_weight, FontWeightKind::Bold),
            !is_transparent_bg(&ann.style.background_color),
        )
    };

    // Letters or an arrow against the left or top edge have a box that starts before it.
    let min_pos = if ann.kind == AnnotationType::Blur { 0.0 } else { -max_box };

    SceneAnnotation {
        id,
        clip_index,
        start_sec,
        end_sec,
        kind,
        space: ann.space.clone(),
        x: (ann.position.x as f32 / 100.0).clamp(min_pos, 1.0),
        y: (ann.position.y as f32 / 100.0).clamp(min_pos, 1.0),
        w,
        h,
        z_index: ann.z_index as i32,
        animation: Some(ann.style.animation_for(ann.kind))
            .filter(|a| ann.kind != AnnotationType::Text && *a != TextAnimationKind::None)
            .map(|a| a.as_str().to_owned()),
        text: (ann.kind == AnnotationType::Text).then(|| SceneAnnotationText {
            content: text_body,
            color: ann.style.color.clone(),
            background_color: ann.style.background_color.clone(),
            font_size_rel,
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
            vertical_align: (ann.annotation_source.as_deref() == Some("auto-caption"))
                .then(|| "bottom".to_owned()),
            animation: ann.style.text_animation.map(|a| a.as_str().to_owned()),
        }),
        image_path: (ann.kind == AnnotationType::Image).then(|| {
            ann.image_content
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(ann.content.as_str())
                .to_owned()
        }),
        figure: if ann.kind == AnnotationType::Figure {
            Some(match ann.figure_data.as_ref() {
                Some(fg) => SceneAnnotationFigure {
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
                },
                None => SceneAnnotationFigure {
                    direction: "right".to_owned(),
                    color: "#34B27B".to_owned(),
                    stroke_width: 4.0,
                },
            })
        } else {
            None
        },
        blur: if ann.kind == AnnotationType::Blur {
            Some(match ann.blur_data.as_ref() {
                Some(bd) => SceneAnnotationBlur {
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
                                x: (p.x as f32 / 100.0).clamp(0.0, 1.0),
                                y: (p.y as f32 / 100.0).clamp(0.0, 1.0),
                            })
                            .collect()
                    }),
                },
                None => SceneAnnotationBlur {
                    style: "mosaic".to_owned(),
                    shape: "rectangle".to_owned(),
                    color: "white".to_owned(),
                    intensity: 12.0,
                    block_size: 12.0,
                    freehand_points: None,
                },
            })
        } else {
            None
        },
    }
}

/// Share of the frame kept at `padding_pct` (0–100): 1.0 at 0%, 0.6 at 100%.
/// Exact mirror of `compositeLayout.ts#paddingFit`.
pub fn padding_fit(padding_pct: f32) -> f32 {
    1.0 - (padding_pct.clamp(0.0, 100.0) / 100.0) * 0.4
}

/// Exact mirror of `compositeLayout.ts#paddedContentSize`.
pub fn padded_content_size(canvas_w: f32, canvas_h: f32, padding_pct: f32, even_border: bool) -> (f32, f32) {
    let fit = padding_fit(padding_pct);
    if !even_border {
        return ((canvas_w * fit).round().max(1.0), (canvas_h * fit).round().max(1.0));
    }
    let border = ((1.0 - fit) * 0.5) * canvas_w.min(canvas_h);
    (
        (canvas_w - 2.0 * border).round().max(1.0),
        (canvas_h - 2.0 * border).round().max(1.0),
    )
}

/// Exact mirror of `compositeLayout.ts#autoFrameAspect`.
pub fn auto_frame_aspect(composition_aspect: f32, padding_pct: f32) -> f32 {
    let ar = composition_aspect.max(0.05);
    let fit = padding_fit(padding_pct);
    let elongation = ar.max(1.0 / ar);
    let framed = fit * elongation + (1.0 - fit);
    if ar >= 1.0 {
        framed
    } else {
        1.0 / framed
    }
}

fn parse_scene_frame(s: &str) -> SceneFrame {
    match s {
        "window" | "browser" => SceneFrame::Window,
        "laptop" => SceneFrame::Laptop,
        "phone" => SceneFrame::Phone,
        "monitor" | "screen" => SceneFrame::Monitor,
        "window-light" => SceneFrame::WindowLight,
        "window-dark" => SceneFrame::WindowDark,
        _ => SceneFrame::None,
    }
}

fn frame_unit(screen: (f32, f32), canvas: (f32, f32)) -> f32 {
    (screen.0 / canvas.0.max(1e-6))
        .max(screen.1 / canvas.1.max(1e-6))
        * canvas.0.min(canvas.1)
}

// Mirror of `frameFootprint.ts` / `frame_geometry.rs` rest-state 3D projection constants.
const WINDOW_FRAME_BAR: f32 = 0.04;
const WINDOW_FRAME_LINE: f32 = 0.0012;
const DEV_RIM: f32 = 0.0053;
const DEV_EYE_MIN: f32 = 9.6;
const PERSPECTIVE_FACTOR: f32 = 1.6;
const DEV_DECK_LEN: f32 = 1.3;
const DEV_DECK_GAP: f32 = 0.0093;
const DEV_DECK_THICK: f32 = 0.0446;
const DEV_DECK_EYE_CLEARANCE: f32 = 0.0178;
const DEV_HINGE_MIN_RAD: f32 = std::f32::consts::FRAC_PI_3;
const DEV_HINGE_MAX_RAD: f32 = 3.0 * std::f32::consts::FRAC_PI_4;
const DEV_NECK_W: f32 = 0.255;
const DEV_NECK_LEN: f32 = 0.177;
const DEV_FOOT_W: f32 = 0.456;
const DEV_FOOT_H: f32 = 0.0456;
const DEV_STAND_Z: f32 = 0.0219;
const DEV_FOOT_Z: f32 = 0.195;

fn device_deck_angle(half: [f32; 2], chin: f32, thick: f32) -> f32 {
    let eye = (2.0 * half[0].min(half[1]) * PERSPECTIVE_FACTOR).max(DEV_EYE_MIN);
    let h = half[1] + chin;
    let opening = ((eye + thick * 0.5) / (h - DEV_DECK_EYE_CLEARANCE).max(1e-3)).atan();
    std::f32::consts::PI - opening.clamp(DEV_HINGE_MIN_RAD, DEV_HINGE_MAX_RAD)
}

fn box_corners(lo: [f32; 3], hi: [f32; 3]) -> [[f32; 3]; 8] {
    let mut out = [[0.0_f32; 3]; 8];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = [
            if (i & 1) != 0 { hi[0] } else { lo[0] },
            if (i & 2) != 0 { hi[1] } else { lo[1] },
            if (i & 4) != 0 { hi[2] } else { lo[2] },
        ];
    }
    out
}

/// Exact rest-state 3D-projected footprint `[left, top, right, bottom]` of a device/window frame
/// matching `src/lib/frameFootprint.ts#frameFootprint` and `frame_geometry.rs`.
fn frame_footprint_insets(frame: SceneFrame, screen: (f32, f32), unit: f32) -> ([f32; 4], [f32; 4]) {
    let zero = [0.0_f32; 4];
    if frame == SceneFrame::None || !unit.is_finite() || unit <= 0.0 {
        return (zero, zero);
    }
    if matches!(
        frame,
        SceneFrame::Window | SceneFrame::WindowLight | SceneFrame::WindowDark
    ) {
        let line = WINDOW_FRAME_LINE * unit;
        let bar = WINDOW_FRAME_BAR * unit;
        let b = [line, bar, line, line];
        return (b, b);
    }
    let (side, bottom, thick) = match frame {
        SceneFrame::Laptop => (0.0356_f32, 0.0409_f32, 0.0284_f32),
        SceneFrame::Phone => (0.014_f32, 0.014_f32, 0.05_f32),
        SceneFrame::Monitor => (0.0178_f32, 0.0178_f32, 0.0284_f32),
        _ => return (zero, zero),
    };
    let margins = [
        side + DEV_RIM,
        side + DEV_RIM,
        side + DEV_RIM,
        bottom + DEV_RIM,
    ];
    let half = [screen.0 / (2.0 * unit), screen.1 / (2.0 * unit)];
    let lo = [-half[0] - margins[0], -half[1] - margins[1]];
    let hi = [half[0] + margins[2], half[1] + margins[3]];

    let mut extra: Vec<[f32; 3]> = Vec::new();
    if frame == SceneFrame::Laptop {
        let angle = device_deck_angle(half, margins[3], thick);
        let (ca, sa) = (angle.cos(), angle.sin());
        let hinge = [hi[1], -thick * 0.5];
        for [x, y, z] in box_corners(
            [lo[0], DEV_DECK_GAP, -DEV_DECK_THICK],
            [hi[0], DEV_DECK_GAP + DEV_DECK_LEN, 0.0],
        ) {
            extra.push([x, hinge[0] + y * ca - z * sa, hinge[1] + y * sa + z * ca]);
        }
    } else if frame == SceneFrame::Monitor {
        let y0 = hi[1];
        let z0 = -thick * 0.5;
        extra.extend_from_slice(&box_corners(
            [-DEV_NECK_W, y0 - 0.01, z0 - DEV_STAND_Z],
            [DEV_NECK_W, y0 + DEV_NECK_LEN, z0],
        ));
        extra.extend_from_slice(&box_corners(
            [-DEV_FOOT_W, y0 + DEV_NECK_LEN - 0.01, z0 - DEV_FOOT_Z],
            [DEV_FOOT_W, y0 + DEV_NECK_LEN + DEV_FOOT_H, z0],
        ));
    }

    let mut outer = [lo[0], lo[1], hi[0], hi[1]];
    for [x, y, z] in extra {
        let k = DEV_EYE_MIN / (DEV_EYE_MIN - z).max(1e-3);
        outer[0] = outer[0].min(x * k);
        outer[1] = outer[1].min(y * k);
        outer[2] = outer[2].max(x * k);
        outer[3] = outer[3].max(y * k);
    }

    let body = [
        margins[0] * unit,
        margins[1] * unit,
        margins[2] * unit,
        margins[3] * unit,
    ];
    let outer_insets = [
        (-outer[0] - half[0]) * unit,
        (-outer[1] - half[1]) * unit,
        (outer[2] - half[0]) * unit,
        (outer[3] - half[1]) * unit,
    ];
    (body, outer_insets)
}

/// Mirror of `compositeLayout.ts#restingCompositionAspect`.
fn resting_composition_aspect(
    screen_size: (f32, f32),
    preset: &str,
    frame: SceneFrame,
    canvas: (f32, f32),
) -> f32 {
    let screen_ar = screen_size.0 / screen_size.1.max(1e-6);
    let unit_screen = (1.0_f32, 1.0 / screen_ar);
    let u = frame_unit(unit_screen, canvas);
    let (body, outer) = frame_footprint_insets(frame, unit_screen, u);
    let el_w = outer[0] + unit_screen.0 + outer[2];
    let el_h = outer[1] + unit_screen.1 + outer[3];
    let gap = 0.02_f32;
    match preset {
        "dual-frame" => {
            let cam_cross = body[1] + unit_screen.1 + body[3];
            (el_w + gap + cam_cross) / el_h.max(1e-6)
        }
        "vertical-stack" => {
            let cam_cross = body[0] + unit_screen.0 + body[2];
            el_w / (el_h + gap + cam_cross).max(1e-6)
        }
        _ => el_w / el_h.max(1e-6),
    }
}

/// Mirror of `compositeLayout.ts#autoFormatAspect` (8-pass fixed-point convergence when a device
/// or window frame is active; exact `auto_frame_aspect` when `frame == SceneFrame::None`).
pub fn auto_format_aspect(
    screen_size: (f32, f32),
    preset: &str,
    frame: SceneFrame,
    padding_pct: f32,
) -> f32 {
    let mut aspect = auto_frame_aspect(
        resting_composition_aspect(screen_size, preset, SceneFrame::None, screen_size),
        padding_pct,
    );
    if frame == SceneFrame::None {
        return aspect;
    }
    for _ in 0..8 {
        aspect = auto_frame_aspect(
            resting_composition_aspect(screen_size, preset, frame, (aspect, 1.0)),
            padding_pct,
        );
    }
    aspect
}

/// Parse a ratio token such as `"16:9"`, `"9:16"`, `"4:5"`, `"1:1"`, or `"16:10"`.
pub fn parse_aspect_ratio_token(token: &str) -> Option<f32> {
    match token {
        "9:16" => Some(9.0 / 16.0),
        "1:1" => Some(1.0),
        "4:3" => Some(4.0 / 3.0),
        "4:5" => Some(4.0 / 5.0),
        "16:10" => Some(16.0 / 10.0),
        "10:16" => Some(10.0 / 16.0),
        "16:9" => Some(16.0 / 9.0),
        other => other.split_once(':').and_then(|(a, b)| {
            let aw: f32 = a.trim().parse().ok()?;
            let ah: f32 = b.trim().parse().ok()?;
            (aw.is_finite() && ah.is_finite() && aw > 0.0 && ah > 0.0).then_some(aw / ah)
        }),
    }
}

fn reference_cropped_video_dims(doc: &AxcutDocument) -> ((u32, u32), bool) {
    let assets_by_id: HashMap<&str, &AxcutAsset> =
        doc.assets.iter().map(|a| (a.id.as_str(), a)).collect();
    for clip in &doc.timeline.clips {
        if let Some(asset) = assets_by_id.get(clip.asset_id.as_str()) {
            let has_cam = asset
                .camera_track
                .as_ref()
                .is_some_and(|ct| ct.visible && !ct.source_path.trim().is_empty());
            if let Some(v) = &asset.video {
                if v.width > 0 && v.height > 0 {
                    let cw = clip.crop_region.map_or(1.0, |c| c.width as f32).clamp(0.05, 1.0);
                    let ch = clip.crop_region.map_or(1.0, |c| c.height as f32).clamp(0.05, 1.0);
                    let w = ((v.width as f32 * cw).round() as u32).max(2);
                    let h = ((v.height as f32 * ch).round() as u32).max(2);
                    return ((w, h), has_cam);
                }
            }
        }
    }
    ((1920, 1080), false)
}

/// Shared Auto aspect ratio calculation for a project document, accounting for cropped screen
/// dimensions, active device/window frame outer footprint, webcam block layout, and padding.
pub fn compute_auto_aspect_ratio(doc: &AxcutDocument) -> f32 {
    let ((rw, rh), has_cam) = reference_cropped_video_dims(doc);
    let legacy = doc.legacy_editor.as_ref().and_then(Value::as_object);
    let padding_pct = legacy
        .and_then(|m| m.get("padding"))
        .and_then(Value::as_f64)
        .map(|p| {
            let pf = p as f32;
            if pf > 0.0 && pf < 1.0 { pf * 100.0 } else { pf }
        })
        .unwrap_or(50.0)
        .clamp(0.0, 100.0);
    let frame = legacy
        .and_then(|m| m.get("frame"))
        .and_then(Value::as_str)
        .map(parse_scene_frame)
        .unwrap_or(SceneFrame::None);
    let raw_preset = legacy
        .and_then(|m| m.get("webcamLayoutPreset"))
        .and_then(Value::as_str)
        .unwrap_or("picture-in-picture");
    let show_webcam = legacy
        .and_then(|m| m.get("showWebcam"))
        .and_then(Value::as_bool)
        .unwrap_or(has_cam);
    let eff_preset = if has_cam && show_webcam {
        raw_preset
    } else {
        "no-webcam"
    };
    auto_format_aspect((rw as f32, rh as f32), eff_preset, frame, padding_pct)
}

/// Resolve the active canvas aspect ratio for `doc` (using `aspect_ratio_override` or `legacyEditor.aspectRatio`).
pub fn resolve_document_aspect_ratio(
    doc: &AxcutDocument,
    aspect_ratio_override: Option<&str>,
) -> f32 {
    let legacy = doc.legacy_editor.as_ref().and_then(Value::as_object);
    let token = aspect_ratio_override
        .or_else(|| legacy.and_then(|m| m.get("aspectRatio")).and_then(Value::as_str))
        .unwrap_or("auto");
    if token.eq_ignore_ascii_case("auto") {
        compute_auto_aspect_ratio(doc)
    } else if token.eq_ignore_ascii_case("native") {
        let ((rw, rh), _) = reference_cropped_video_dims(doc);
        (rw as f32) / (rh.max(1) as f32)
    } else {
        parse_aspect_ratio_token(token).unwrap_or(16.0 / 9.0)
    }
}

/// Shared export `(width, height)` dimension calculator (exact parity with
/// `src/lib/exporter/mp4ExportSettings.ts`), ensuring the Export dialog UI and the native
/// compositor encoder always agree on even pixel dimensions for every aspect ratio & quality tier.
pub fn compute_export_dimensions(
    doc: &AxcutDocument,
    quality: &str,
    aspect_ratio_override: Option<&str>,
) -> (u32, u32) {
    let even_floor = |v: f32| -> u32 { (((v / 2.0).floor() as i32).max(1) * 2) as u32 };
    let ar = resolve_document_aspect_ratio(doc, aspect_ratio_override).clamp(0.1, 10.0);
    let short_side_dims = |short_side: u32| -> (u32, u32) {
        if ar >= 1.0 {
            let h = even_floor(short_side as f32);
            let w = even_floor((h as f32) * ar);
            (w.max(16), h.max(16))
        } else {
            let w = even_floor(short_side as f32);
            let h = even_floor((w as f32) / ar);
            (w.max(16), h.max(16))
        }
    };

    if quality.eq_ignore_ascii_case("480p") {
        return short_side_dims(480);
    }
    if quality.eq_ignore_ascii_case("720p") || quality.eq_ignore_ascii_case("medium") {
        return short_side_dims(720);
    }
    if quality.eq_ignore_ascii_case("1080p") || quality.eq_ignore_ascii_case("good") {
        return short_side_dims(1080);
    }
    if quality.eq_ignore_ascii_case("1440p") {
        return short_side_dims(1440);
    }
    if quality.eq_ignore_ascii_case("2160p") || quality.eq_ignore_ascii_case("4k") {
        return short_side_dims(2160);
    }

    // "Source" / "source" / fallback: preserve source long-edge resolution at the target aspect ratio.
    let ((src_w, src_h), _) = reference_cropped_video_dims(doc);
    let long_dim = src_w.max(src_h) as f32;
    if (ar - 1.0).abs() < 1e-4 {
        let base = even_floor(src_w.min(src_h) as f32).max(16);
        return (base, base);
    }
    if ar > 1.0 {
        let base_w = even_floor(long_dim).max(16);
        let mut w = base_w;
        while w >= 100 {
            let h = ((w as f32) / ar).round() as u32;
            if h >= 2 && h.is_multiple_of(2) && (((w as f32) / (h as f32)) - ar).abs() < 0.0001 {
                return (w, h);
            }
            if w <= 100 {
                break;
            }
            w -= 2;
        }
        return (base_w, even_floor((base_w as f32) / ar).max(16));
    }
    let base_h = even_floor(long_dim).max(16);
    let mut h = base_h;
    while h >= 100 {
        let w = ((h as f32) * ar).round() as u32;
        if w >= 2 && w.is_multiple_of(2) && (((w as f32) / (h as f32)) - ar).abs() < 0.0001 {
            return (w, h);
        }
        if h <= 100 {
            break;
        }
        h -= 2;
    }
    (even_floor((base_h as f32) * ar).max(16), base_h)
}

fn snap_rect(x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
    let left = x.round();
    let top = y.round();
    let width = ((x + w).round() - left).max(1.0);
    let height = ((y + h).round() - top).max(1.0);
    (left, top, width, height)
}

fn center_screen_px(
    canvas: (f32, f32),
    screen_size: (f32, f32),
    max_content: (f32, f32),
    frame: SceneFrame,
) -> (f32, f32, f32, f32) {
    if frame == SceneFrame::None {
        let scale = (max_content.0 / screen_size.0.max(1.0))
            .min(max_content.1 / screen_size.1.max(1.0));
        let rw = (screen_size.0 * scale).round();
        let rh = (screen_size.1 * scale).round();
        if max_content.0 >= canvas.0
            && max_content.1 >= canvas.1
            && (canvas.0 - rw).abs() <= 4.0
            && (canvas.1 - rh).abs() <= 4.0
        {
            return (0.0, 0.0, canvas.0, canvas.1);
        }
        return (
            ((canvas.0 - rw) * 0.5).floor().max(0.0),
            ((canvas.1 - rh) * 0.5).floor().max(0.0),
            rw.max(1.0),
            rh.max(1.0),
        );
    }
    let screen_ar = screen_size.0 / screen_size.1.max(1.0);
    let unit_screen = (1.0_f32, 1.0 / screen_ar);
    let canvas_ar = canvas.0 / canvas.1.max(1.0);
    let unit_canvas = (canvas_ar, 1.0_f32);
    let u = frame_unit(unit_screen, unit_canvas);
    let (_, outer) = frame_footprint_insets(frame, unit_screen, u);
    let el_w = 1.0 + outer[0] + outer[2];
    let el_h = unit_screen.1 + outer[1] + outer[3];
    let scale = (max_content.0 / el_w).min(max_content.1 / el_h);
    let ox = (canvas.0 - el_w * scale) * 0.5;
    let oy = (canvas.1 - el_h * scale) * 0.5;
    snap_rect(
        ox + outer[0] * scale,
        oy + outer[1] * scale,
        scale,
        unit_screen.1 * scale,
    )
}

fn webcam_anchor_fractions(anchor: &str) -> (f32, f32) {
    let fx = if anchor.ends_with("left") {
        0.0
    } else if anchor.ends_with("right") {
        1.0
    } else {
        0.5
    };
    let fy = if anchor.starts_with("top") {
        0.0
    } else if anchor.starts_with("bottom") {
        1.0
    } else {
        0.5
    };
    (fx, fy)
}

#[allow(clippy::too_many_arguments)]
fn compute_resolved_clip_layout(
    canvas: (f32, f32),
    max_content: (f32, f32),
    screen_size: (f32, f32),
    webcam_size: Option<(f32, f32)>,
    preset: &str,
    webcam_size_frac: f32,
    webcam_anchor: &str,
    webcam_mask_shape: &str,
    webcam_roundness: f32,
    frame: SceneFrame,
    format_fill: bool,
) -> ResolvedClipLayout {
    let to_frac = |r: (f32, f32, f32, f32)| SceneRect {
        x: r.0 / canvas.0.max(1.0),
        y: r.1 / canvas.1.max(1.0),
        width: r.2 / canvas.0.max(1.0),
        height: r.3 / canvas.1.max(1.0),
    };
    let rad_frac = |r: (f32, f32, f32, f32), rad_px: f32| {
        let short = r.2.min(r.3);
        if short > 0.0 {
            Some(rad_px / short)
        } else {
            None
        }
    };

    if preset == "camera-only" && webcam_size.is_some() {
        let sr = center_screen_px(canvas, screen_size, max_content, SceneFrame::None);
        return ResolvedClipLayout {
            screen_rect: to_frac(sr),
            webcam_rect: Some(SceneRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            }),
            screen_radius_frac: None,
            webcam_radius_frac: Some(0.0),
            webcam_shape: Some("rectangle".to_owned()),
            screen_cover: format_fill,
        };
    }

    if preset == "no-webcam" {
        let sr = center_screen_px(canvas, screen_size, max_content, frame);
        return ResolvedClipLayout {
            screen_rect: to_frac(sr),
            webcam_rect: None,
            screen_radius_frac: None,
            webcam_radius_frac: None,
            webcam_shape: Some(webcam_mask_shape.to_owned()),
            screen_cover: format_fill,
        };
    }

    if matches!(preset, "dual-frame" | "vertical-stack") {
        let Some((cw, ch)) = webcam_size.filter(|&(w, h)| w > 0.0 && h > 0.0) else {
            let sr = center_screen_px(canvas, screen_size, max_content, frame);
            return ResolvedClipLayout {
                screen_rect: to_frac(sr),
                webcam_rect: None,
                screen_radius_frac: None,
                webcam_radius_frac: None,
                webcam_shape: Some(webcam_mask_shape.to_owned()),
                screen_cover: format_fill,
            };
        };
        let _ = (cw, ch);
        let is_row = preset == "dual-frame";
        let gap = 0.02_f32;
        let screen_ar = screen_size.0 / screen_size.1.max(1.0);
        let unit_sh = 1.0 / screen_ar;
        let unit_canvas = (canvas.0 / canvas.1.max(1.0), 1.0_f32);
        let u = frame_unit((1.0, unit_sh), unit_canvas);
        let (body, outer) = frame_footprint_insets(frame, (1.0, unit_sh), u);
        let el_w = 1.0 + outer[0] + outer[2];
        let el_h = unit_sh + outer[1] + outer[3];
        let content_w = max_content.0.min(canvas.0).max(1.0);
        let content_h = max_content.1.min(canvas.1).max(1.0);
        let content_ar = content_w / content_h;
        let cam_cross = if is_row {
            body[1] + unit_sh + body[3]
        } else {
            body[0] + 1.0 + body[2]
        };
        let along_for_fill = if is_row {
            content_ar * el_h - el_w - gap
        } else {
            el_w / content_ar - el_h - gap
        };
        let cam_along = along_for_fill.clamp(cam_cross / 1.25, cam_cross * 1.25);
        let (unit_cw, unit_ch) = if is_row {
            (cam_along, cam_cross)
        } else {
            (cam_cross, cam_along)
        };
        let (bw, bh) = if is_row {
            (el_w + gap + cam_along, el_h)
        } else {
            (el_w, el_h + gap + cam_along)
        };
        let scale = (content_w / bw).min(content_h / bh);
        let ox = (canvas.0 - bw * scale) * 0.5;
        let oy = (canvas.1 - bh * scale) * 0.5;
        let sr = snap_rect(ox + outer[0] * scale, oy + outer[1] * scale, scale, unit_sh * scale);
        let cr = snap_rect(
            if is_row {
                ox + (el_w + gap) * scale
            } else {
                ox + (outer[0] - body[0]) * scale
            },
            if is_row {
                oy + (outer[1] - body[1]) * scale
            } else {
                oy + (el_h + gap) * scale
            },
            unit_cw * scale,
            unit_ch * scale,
        );
        let min_r = if is_row { 12.0_f32 } else { 8.0_f32 };
        let cam_rad = (cr.2.min(cr.3) * 0.06).round().clamp(min_r, 24.0);
        return ResolvedClipLayout {
            screen_rect: to_frac(sr),
            webcam_rect: Some(to_frac(cr)),
            screen_radius_frac: rad_frac(sr, cam_rad),
            webcam_radius_frac: rad_frac(cr, cam_rad),
            webcam_shape: Some("rectangle".to_owned()),
            screen_cover: true,
        };
    }

    // Picture-in-Picture overlay
    let sr = center_screen_px(canvas, screen_size, max_content, frame);
    let Some((cw, ch)) = webcam_size.filter(|&(w, h)| w > 0.0 && h > 0.0) else {
        return ResolvedClipLayout {
            screen_rect: to_frac(sr),
            webcam_rect: None,
            screen_radius_frac: None,
            webcam_radius_frac: None,
            webcam_shape: Some(webcam_mask_shape.to_owned()),
            screen_cover: format_fill,
        };
    };
    let ref_dim = canvas.0.min(canvas.1);
    let margin = (ref_dim * 0.02).round();
    let max_dim = ref_dim * webcam_size_frac.clamp(0.15, 0.50);
    let scale = (max_dim / cw).min(max_dim / ch);
    let mut w = (cw * scale).round();
    let mut h = (ch * scale).round();
    if matches!(webcam_mask_shape, "circle" | "square") {
        let side = w.min(h);
        w = side;
        h = side;
    }
    let (fx, fy) = webcam_anchor_fractions(webcam_anchor);
    let wx = (margin + fx * (canvas.0 - 2.0 * margin - w)).round().max(0.0);
    let wy = (margin + fy * (canvas.1 - 2.0 * margin - h)).round().max(0.0);
    let rad_px = (webcam_roundness.clamp(0.0, 1.0) * w.min(h) * 0.5).round();
    let wr = (wx, wy, w.max(1.0), h.max(1.0));
    ResolvedClipLayout {
        screen_rect: to_frac(sr),
        webcam_rect: Some(to_frac(wr)),
        screen_radius_frac: None,
        webcam_radius_frac: rad_frac(wr, rad_px),
        webcam_shape: Some(webcam_mask_shape.to_owned()),
        screen_cover: format_fill,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::create_empty_document;

    #[test]
    fn stable_project_without_legacy_settings_keeps_the_default_wallpaper() {
        let mut doc = narration_fixture();
        let background = |doc: &AxcutDocument| {
            build_scene_description(doc, SceneOutput { width: 1368, height: 1080, fps: Some(30.) }).background
        };
        for legacy in [None, Some(serde_json::json!({"padding": 50}))] {
            doc.legacy_editor = legacy;
            assert!(matches!(background(&doc), SceneBackground::Image { path, .. }
                if path == "/wallpapers/wallpaper11.jpg"));
        }
        doc.legacy_editor = Some(serde_json::json!({"wallpaper":"#1e1e2e"}));
        assert!(matches!(background(&doc), SceneBackground::Color { color } if color == "#1e1e2e"));
    }

    fn narration_fixture() -> AxcutDocument {
        use crate::document::{AxcutRange, AxcutTrimRange, RegionOrigin};
        use serde_json::json;

        let mut doc = create_empty_document("narration", "Narration", "2026-12-17T00:00:00Z");
        doc.assets = serde_json::from_value(json!([
            {"id":"screen","label":"Screen","originalPath":"film.mp4","durationSec":26.0},
            {"id":"voice","kind":"audio","label":"Voice","originalPath":"take.wav","durationSec":4.25}
        ])).unwrap();
        for (id, at) in [("first", 0.0), ("copy", 6.0)] {
            doc.timeline.clips.push(AxcutClip {
                id: id.into(),
                asset_id: "screen".into(),
                source_start_sec: 20.0,
                source_end_sec: Some(26.0),
                timeline_start_sec: at,
                timeline_end_sec: at + 6.0,
                origin: RegionOrigin::User,
                reason: String::new(),
                word_refs: vec![],
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
        }
        doc.audio_tracks = serde_json::from_value(json!([{
            "id":"v1","trackId":"narration","clipId":"copy","assetId":"voice","kind":"voiceover",
            "sourceStartSec":21.0,"sourceEndSec":25.0,"startMs":7000,"endMs":11000,
            "offsetMs":250,"durationSec":4.25
        }])).unwrap();
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: "cut".into(),
            asset_id: "screen".into(),
            clip_id: Some("copy".into()),
            start_sec: 22.0,
            end_sec: 23.0,
            reason: "cut".into(),
            origin: RegionOrigin::User,
        });
        doc.timeline.speed_ranges.push(AxcutRange {
            start_sec: 9.0,
            end_sec: 10.0,
            reason: "2x".into(),
        });
        doc.timeline.mute_ranges.push(AxcutRange {
            start_sec: 11.5,
            end_sec: 12.0,
            reason: "narration".into(),
        });
        doc
    }

    #[test]
    fn a_level_line_plays_the_same_in_the_preview_and_the_export() {
        use crate::audio_live::resolve_audio_mix;
        let mut doc: AxcutDocument = serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": {"id":"p","title":"t","createdAt":"","updatedAt":""},
            "assets": [
                {"id":"rec","kind":"video","label":"","originalPath":"rec.mp4","durationSec":20.0},
                {"id":"music","kind":"audio","label":"","originalPath":"music.wav","durationSec":20.0}
            ],
            "transcripts": [],
            "timeline": {"clips":[
                {"id":"a","assetId":"rec","sourceStartSec":10.0,"sourceEndSec":14.0,"timelineStartSec":0.0,"timelineEndSec":4.0,"origin":"user"},
                {"id":"b","assetId":"rec","sourceStartSec":0.0,"sourceEndSec":4.0,"timelineStartSec":4.0,"timelineEndSec":8.0,"origin":"user"}
            ], "speedRanges":[{"startSec":2.0,"endSec":4.0,"reason":"2"}]},
            "audioTracks": [{"id":"m","assetId":"music","kind":"music","startMs":1000.0,"endMs":7000.0,"offsetMs":3000,
                "durationSec":20.0,"levelKeys":[{"sourceSec":3.0,"level":0.5},{"sourceSec":5.0,"level":0.25}]}]
        })).unwrap();
        // The voice of the first clip goes down to silence, its other sounds are half way down.
        let mut sound = ClipSound::default();
        let end = sound.voice.hold(14., 0.1, [10., 14.]);
        sound.voice.move_key(end, 14., 0., [10., 14.]);
        sound.others.raise_to(12., 0.25);
        doc.timeline.clips[0].sound = Some(sound);

        let gain = |line: &[[f64; 2]], at: f64| {
            let next = line.partition_point(|p| p[0] <= at);
            let level = match (next.checked_sub(1).map(|i| line[i]), line.get(next)) {
                (Some([a, from]), Some(&[b, to])) => from + (to - from) * (at - a) / (b - a),
                (Some([_, l]), None) | (None, Some(&[_, l])) => l,
                _ => 0.5,
            };
            clip_sound::gain(level)
        };
        let scene = build_scene_description(&doc, SceneOutput { width: 1920, height: 1080, fps: None });
        assert_eq!(scene.clips[0].sounds[0].path, "rec.mp4");
        assert!(scene.clips[1].sounds.is_empty());
        for raw in [0.5, 1.5, 2.5, 3.5, 4.5, 5.9] {
            let plan = resolve_audio_mix(&doc, raw, false);
            if raw < 4. {
                let line = &scene.clips[0].sounds[0].line;
                assert!((plan.primary_gain - gain(line, 10. + raw)).abs() < 1e-5, "voice at {raw}");
            }
            let at = crate::audio_live::project_doc_raw_to_programme_sec(&doc, raw);
            let music = &scene.audio_tracks[0];
            if let Some(live) = plan.tracks.first() {
                let exported: f32 = music.lines.iter().map(|l| gain(l, at - music.start_sec)).product();
                assert!((live.gain - exported).abs() < 1e-5, "music at {raw}: {} {exported}", live.gain);
            } else {
                assert!(at < music.start_sec, "{raw}");
            }
        }

        // With its two files, the take plays them side by side instead of its mix.
        doc.timeline.clips[0].sound.as_mut().unwrap().apart = true;
        let plan = resolve_audio_mix(&doc, 1.5, false);
        assert!(plan.primary_muted);
        let of = |id: &str| plan.tracks.iter().find(|t| t.asset_id == id).unwrap();
        assert!((of("rec#voice").gain - clip_sound::gain(0.5 * 2.5 / 4.)).abs() < 1e-5);
        assert_eq!((of("rec#system").gain, of("rec#system").source_time_sec), (0.25, 11.5));
        // They are lost here: the mix takes the place of the voice.
        assert_eq!(crate::take_sounds::planned(&doc, "rec#voice").unwrap().0, "rec.mp4");
        assert_eq!(crate::take_sounds::planned(&doc, "rec#system"), None);
    }

    #[test]
    fn muting_the_recording_preserves_added_audio_and_output_gain() {
        let mut doc = narration_fixture();
        for key in ["recordingMuted", "muteRecording"] {
            doc.legacy_editor = Some(serde_json::json!({(key): true, "audioGainDb": -3.0}));
            let scene = build_scene_description(
                &doc, SceneOutput { width: 640, height: 360, fps: Some(30.) },
            );
            assert_eq!(scene.audio.gain_db, -3.);
            assert!(!scene.clips.is_empty() && scene.clips.iter().all(|c| !c.has_audio));
            assert!(!scene.audio_tracks.is_empty());
        }
    }

    #[test]
    fn camera_preview_stays_before_the_next_passage() {
        use crate::camera::CameraPassage;
        let mut doc = narration_fixture();
        let mut clip = doc.timeline.clips[0].clone();
        clip.source_start_sec = 2.013;
        clip.source_end_sec = Some(5.0);
        let asset = &mut doc.assets[0];
        assert_eq!(camera_preview_last_frame(asset, &clip, 20.0), None);
        let mut track = crate::document::AxcutCameraTrack {
            source_path: "original.mp4".into(),
            ..Default::default()
        };
        track.apply_camera_passages(0.0..18.0, vec![CameraPassage {
            span: 5.0..10.0, path: "replacement.mp4".into(), offset_ms: 0, voice: None,
        }], 320, 240);
        asset.camera_track = Some(track);
        assert_eq!(camera_preview_last_frame(asset, &clip, 20.0), Some(4.95));
        assert_eq!(camera_preview_last_frame(asset, &clip, 0.0), None);
        clip.source_start_sec = 5.0;
        clip.source_end_sec = Some(10.0);
        assert_eq!(camera_preview_last_frame(asset, &clip, 20.0), Some(9.95));
        clip.source_end_sec = Some(10.013);
        assert_eq!(camera_preview_last_frame(asset, &clip, 20.0), Some(10.0));
        clip.source_start_sec = 10.01;
        assert_eq!(camera_preview_last_frame(asset, &clip, 20.0), Some(10.01));
    }

    #[test]
    fn narration_camera_projection_keeps_the_audio_clock_through_a_cut() {
        use crate::camera::CameraPassage;
        let mut doc = narration_fixture();
        let output = SceneOutput { width:1280, height:720, fps:Some(25.) };
        let base = build_scene_description(&doc, output);
        let mut camera = crate::document::AxcutCameraTrack {
            source_path: "recording.mp4".into(),
            offset_ms: 100,
            ..Default::default()
        };
        let take = |span| CameraPassage { span, path: "sync.mp4".into(), offset_ms: 500, voice: None };
        camera.apply_camera_passages(20.0..26.0, vec![take(20.0..22.0), take(22.0..25.0)], 640, 480);
        assert!(camera.restore_camera_passage(20.0..26.0, &(20.0..22.0)));
        doc.assets[0].camera_track = Some(camera);
        let scene = build_scene_description(&doc, output);
        let clips = &scene.clips;
        assert_eq!(clips.len(), 6);
        for (i,c) in clips.iter().enumerate() {
            if matches!(i,1|4) {
                assert_eq!(c.webcam_path,"sync.mp4");
                assert_eq!(c.webcam_offset_sec,0.5);
            } else {
                assert_eq!(c.webcam_path,"recording.mp4");
                assert_eq!(c.webcam_offset_sec,0.1);
            }
        }
        assert_eq!(clips[4].source_start_sec,23.);
        assert_eq!(clips[4].source_end_sec,25.);
        assert_eq!(clips.iter().map(|c| c.source_end_sec-c.source_start_sec).sum::<f64>(),11.);
        assert_eq!(doc.timeline.clips.len(),2);
        assert_eq!(base.audio_tracks, scene.audio_tracks);
    }

    #[test]
    fn a_silence_without_a_camera_animates_like_a_layout_change() {
        use crate::camera::CameraPassage;
        let mut doc = narration_fixture();
        doc.timeline.trim_ranges.clear();
        doc.timeline.clips.truncate(1);
        let (start, end) = (doc.timeline.clips[0].source_start_sec, doc.timeline.clips[0].resolved_source_end_sec());
        let mut camera = crate::document::AxcutCameraTrack { source_path: "recording.mp4".into(), ..Default::default() };
        let silence = start + 1.0..start + 2.0;
        camera.exclude_camera(silence.clone());
        doc.assets[0].camera_track = Some(camera.clone());
        let output = SceneOutput { width: 1280, height: 720, fps: Some(30.) };
        let scene = build_scene_description(&doc, output);
        // One segment: the camera file goes on under the silence, nothing is reopened.
        assert_eq!(scene.clips.len(), 1);
        assert_eq!(scene.clips[0].webcam_path, "recording.mp4");
        let seen: Vec<_> = scene.layout_regions.iter()
            .map(|r| (r.preset.as_str(), f64::from(r.start_sec), f64::from(r.transition_sec) > 0.19, r.from_preset.as_deref()))
            .collect();
        let pip = "picture-in-picture";
        assert_eq!(seen, [
            (pip, start, false, None),
            ("no-webcam", silence.start, true, Some(pip)),
            (pip, silence.end, true, Some("no-webcam")),
        ]);
        assert!(scene.layout_regions[1].from_layout.as_ref().unwrap().webcam_rect.is_some());
        // Between two generated passages, each with its own file, it is the same.
        let take = |span| CameraPassage { span, path: "sync.mp4".into(), offset_ms: 0, voice: None };
        camera.apply_camera_passages(start..end, vec![take(start..silence.start), take(silence.end..end)], 640, 480);
        doc.assets[0].camera_track = Some(camera);
        let scene = build_scene_description(&doc, output);
        assert_eq!(scene.clips.iter().map(|c| c.webcam_path.as_str()).collect::<Vec<_>>(), ["sync.mp4", "recording.mp4", "sync.mp4"]);
        assert!(scene.layout_regions[1..].iter().all(|r| r.from_layout.is_some() && r.transition_sec > 0.19));
        assert!(doc.layout_regions.is_none(), "the layout lane keeps only the user's own choices");
        // The next clip starts with a silence: the camera leaves the same way.
        let mut second = doc.timeline.clips[0].clone();
        second.id = "second".into();
        second.asset_id = "second".into();
        let length = second.timeline_end_sec - second.timeline_start_sec;
        second.timeline_start_sec += length;
        second.timeline_end_sec += length;
        let mut asset = doc.assets[0].clone();
        asset.id = "second".into();
        let mut camera = crate::document::AxcutCameraTrack { source_path: "recording.mp4".into(), ..Default::default() };
        camera.exclude_camera(start..silence.end);
        asset.camera_track = Some(camera);
        doc.assets.push(asset);
        doc.timeline.clips.push(second);
        let scene = build_scene_description(&doc, output);
        let first = scene.layout_regions.iter().find(|r| r.clip_index == 3).unwrap();
        assert_eq!((first.preset.as_str(), first.from_preset.as_deref()), ("no-webcam", Some(pip)));
    }

    #[test]
    fn narration_preview_and_export_share_clip_offsets_after_a_trim() {
        use crate::audio_live::{next_playback_boundary_dt_sec, resolve_audio_mix};
        let doc = narration_fixture();
        let mix = |raw| resolve_audio_mix(&doc, raw, false);
        assert!(mix(1.5).tracks.is_empty() && !mix(1.5).primary_muted);
        assert_eq!(next_playback_boundary_dt_sec(&doc, 6.9, 1.0), Some(7.0 - 6.9));
        assert!(mix(7.5).primary_muted);
        assert_eq!(mix(7.5).tracks[0].source_time_sec, 0.75);
        assert!(mix(8.5).primary_muted && mix(8.5).tracks.is_empty());
        assert_eq!(mix(9.5).tracks[0].source_time_sec, 2.75);
        assert_eq!(mix(9.5).tracks[0].playback_rate, 2.0);
        assert_eq!(mix(10.5).tracks[0].source_time_sec, 3.75);
        assert!(!mix(11.25).primary_muted && mix(11.25).tracks.is_empty());
        assert_eq!(next_playback_boundary_dt_sec(&doc, 11.25, 1.0), Some(0.25));
        assert!(mix(11.75).primary_muted && mix(11.75).tracks.is_empty());

        let out = SceneOutput { width: 1280, height: 720, fps: Some(30.0) };
        let scene = build_scene_description(&doc, out);
        assert_eq!(scene.clips.len(), 3); // one original and the two kept video segments
        assert_eq!(scene.primary_mutes, [[7.0, 9.5], [10.0, 10.5]]);
        let windows: Vec<_> = scene.audio_tracks.iter().map(|t| {
            (t.start_sec, t.trim_start_sec, t.trim_end_sec.unwrap(), t.playback_rate)
        }).collect();
        assert_eq!(windows, [
            (7.0, 0.25, 1.25, None),
            (8.0, 2.25, 3.25, Some(2.0)),
            (8.5, 3.25, 4.25, None),
        ]);
    }

    #[test]
    fn the_system_sound_plays_on_under_an_erased_or_replaced_voice() {
        use crate::audio_live::{project_doc_raw_to_programme_sec, resolve_audio_mix};
        let dir = std::env::temp_dir().join(format!("openscreen-system-under-voice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str| {
            std::fs::write(dir.join(name), [0; 100]).unwrap();
            dir.join(name).to_string_lossy().into_owned()
        };
        let mut doc = narration_fixture();
        let film = file("film.mp4");
        doc.assets[0].original_path = film.clone();
        file("film-voice.wav");
        let system = file("film-system.wav");
        let out = SceneOutput { width: 1280, height: 720, fps: Some(30.0) };
        for own_volume in [false, true] {
            if own_volume {
                let mut sound = ClipSound { apart: true, ..Default::default() };
                sound.others.raise_to(22., 0.25);
                doc.timeline.clips[1].sound = Some(sound);
            }
            let scene = build_scene_description(&doc, out);
            assert_eq!(scene.primary_mutes, [[7.0, 9.5], [10.0, 10.5]]);
            let exported: Vec<_> = scene.audio_tracks.iter().filter(|t| t.path == system).collect();
            assert!(exported.iter().all(|t| t.heard_as.as_deref() == Some(film.as_str())));
            // Replaced at 7.5, 9.5 (twice as fast) and 10.5, erased at 11.75.
            for raw in [6.5, 7.5, 9.5, 10.5, 11.25, 11.75] {
                let live = resolve_audio_mix(&doc, raw, false).tracks.into_iter()
                    .find(|t| t.asset_id == "screen#system");
                let at = project_doc_raw_to_programme_sec(&doc, raw);
                let cover = exported.iter().find(|t| {
                    let len = (t.trim_end_sec.unwrap() - t.trim_start_sec) / t.playback_rate.unwrap_or(1.);
                    t.start_sec <= at && at < t.start_sec + len
                });
                let replaced = [7.5, 9.5, 10.5, 11.75].contains(&raw);
                assert_eq!(cover.is_some(), replaced, "export at {raw}");
                assert_eq!(live.is_some(), replaced || own_volume, "preview at {raw}");
                if let (Some(live), Some(t)) = (live, cover) {
                    let source = t.trim_start_sec + (at - t.start_sec) * t.playback_rate.unwrap_or(1.);
                    assert!((live.source_time_sec - source).abs() < 1e-6, "source at {raw}");
                    let gain = t.lines.first().map_or(1., |l| clip_sound::gain(l[0][1]));
                    assert!((live.gain - gain).abs() < 1e-6, "gain at {raw}");
                    assert_eq!(gain, if own_volume { 0.25 } else { 1. });
                }
            }
        }
        // Footage that was cut out stays silent, and muting the recording mutes both sounds.
        assert!(resolve_audio_mix(&doc, 8.5, false).tracks.is_empty());
        doc.legacy_editor = Some(serde_json::json!({"recordingMuted": true}));
        assert!(build_scene_description(&doc, out).audio_tracks.iter().all(|t| t.path != system));
        assert!(resolve_audio_mix(&doc, 7.5, false).tracks.iter().all(|t| t.asset_id != "screen#system"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn narration_replaces_avatar_audio_only_on_the_edited_occurrence() {
        use crate::document::AxcutCameraTrack;
        let mut doc = narration_fixture();
        let mut camera = AxcutCameraTrack::default();
        camera.set_avatar_source("face.mp4".into(), Some("old.wav".into()), None, None);
        doc.assets[0].camera_track = Some(camera);
        let out = SceneOutput { width: 1280, height: 720, fps: Some(30.0) };
        let scene = build_scene_description(&doc, out);
        let old: Vec<_> = scene.audio_tracks.iter().filter(|t| t.path == "old.wav")
            .map(|t| (t.start_sec, t.trim_start_sec, t.trim_end_sec.unwrap())).collect();
        assert_eq!(old, [(0.0, 20.0, 26.0), (6.0, 20.0, 21.0), (9.5, 25.0, 25.5)]);
    }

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
            inserted_speech: None,
            sound: None,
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
            loop_start_sec: None,
            fade_in_ms: 100,
            fade_out_ms: 200,
            end_overflow_ms: None,
            muted: false,
            label: "VO".into(),
            origin: RegionOrigin::User,
            level_keys: Vec::new(),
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
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w1".into(), segment_id: "s1".into(), start_sec: 0.5, end_sec: 0.9, text: "Caption".into(), original_text: None, source: None },
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w2".into(), segment_id: "s1".into(), start_sec: 1.0, end_sec: 1.5, text: "text".into(), original_text: None, source: None },
            ],
        });
        doc.legacy_editor = Some(serde_json::json!({
            "outputGainDb": -2.5,
            "voiceEnhance": true,
            "webcamCropPan": { "x": 0.2, "y": -0.1, "zoom": 2.0 },
            "speedRegions": [{ "id": "sp1", "startMs": 4000, "endMs": 6000, "speed": 1.5, "clipId": "c1" }]
        }));
        let cap = CaptionSettings {
            enabled: true,
            ..Default::default()
        };
        write_caption_settings(&mut doc, &cap);

        let scene = build_scene_description(&doc, SceneOutput { width: 1920, height: 1080, fps: Some(60.0) });
        assert_eq!(scene.annotations.len(), 2);
        assert_eq!(scene.annotations[0].text.as_ref().unwrap().content, "Note");
        assert_eq!(scene.annotations[1].space.as_deref(), Some("frame"));
        assert_eq!(scene.annotations[1].text.as_ref().unwrap().content, "Caption text");
        assert_eq!(scene.speed_regions.len(), 1);
        assert!((scene.speed_regions[0].speed - 1.5).abs() < 1e-6);
        assert!((scene.audio.gain_db - (-2.5)).abs() < 1e-5);
        assert!(scene.audio.voice_enhance, "voiceEnhance must serialize into SceneAudio");
        assert_eq!(scene.audio_tracks.len(), 1);
        assert_eq!(scene.audio_tracks[0].kind, SceneAudioTrackKind::Voiceover);
        let crop = scene.layout.webcam_crop.expect("webcamCropPan fallback");
        assert!((crop.width - 0.5).abs() < 1e-5);
    }

    #[test]
    fn composite_layout_matches_legacy_even_border_pip_frame_and_9_16_follow() {
        use crate::document::{AxcutAsset, AxcutAssetVideo, AxcutCameraTrack, AxcutClip, RegionOrigin};

        let mut doc = create_empty_document("r3_layout", "R3 Layout", "2026-12-13T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: crate::document::AssetKind::Video,
            label: "screen.mp4".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(12.0),
            size_bytes: Some(4_243_229),
            video: Some(AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 30.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: Some(AxcutCameraTrack {
                source_path: "webcam.mp4".into(),
                start_ms: 0.0,
                offset_ms: 0,
                visible: true,
                width: Some(1280),
                height: Some(720),
                ..Default::default()
            }),
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(12.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 12.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Clip 1".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.legacy_editor = Some(serde_json::json!({
            "aspectRatio": "auto",
            "padding": 45,
            "borderRadius": 12,
            "frame": "none",
            "webcamLayoutPreset": "picture-in-picture",
            "webcamMaskShape": "square",
            "webcamRoundness": 0.85,
            "webcamSizePreset": 24,
            "webcamAnchor": "bottom-right"
        }));

        // Legacy 02_editor_dark viewport: 683×417 (`autoFrameAspect(16/9, 45) = 1.6378`)
        let scene = build_scene_description(
            &doc,
            SceneOutput {
                width: 683,
                height: 417,
                fps: Some(60.0),
            },
        );
        let sr = scene.layout.screen_rect.expect("screen_rect populated");
        let sr_w = sr.width * 683.0;
        let sr_h = sr.height * 417.0;
        assert!(
            (sr_w - 607.0).abs() <= 2.0 && (sr_h - 342.0).abs() <= 2.0,
            "expected ~607x342 inner screen rect, got {sr_w:.1}x{sr_h:.1}"
        );
        assert!(scene.layout.screen_radius_frac.is_none());

        let wr = scene.layout.webcam_rect.expect("webcam_rect populated");
        let wr_w = wr.width * 683.0;
        let wr_h = wr.height * 417.0;
        assert!(
            (wr_w - 56.0).abs() <= 2.0 && (wr_h - 56.0).abs() <= 2.0,
            "expected ~56x56 square PiP bubble on 683x417, got {wr_w:.1}x{wr_h:.1}"
        );

        // Window & Monitor wire names map to real SceneFrame variants (never None)
        doc.legacy_editor.as_mut().unwrap()["frame"] = serde_json::json!("window");
        let win_scene = build_scene_description(&doc, SceneOutput { width: 683, height: 417, fps: Some(60.0) });
        assert_eq!(win_scene.effects.frame, SceneFrame::Window);
        doc.legacy_editor.as_mut().unwrap()["frame"] = serde_json::json!("monitor");
        let mon_scene = build_scene_description(&doc, SceneOutput { width: 683, height: 417, fps: Some(60.0) });
        assert_eq!(mon_scene.effects.frame, SceneFrame::Monitor);

        // 9:16 portrait format with formatFollowCursor=true activates screen_cover + screen_follow
        doc.legacy_editor.as_mut().unwrap()["frame"] = serde_json::json!("none");
        doc.legacy_editor.as_mut().unwrap()["aspectRatio"] = serde_json::json!("9:16");
        doc.legacy_editor.as_mut().unwrap()["formatFollowCursor"] = serde_json::json!(true);
        let p_scene = build_scene_description(&doc, SceneOutput { width: 1080, height: 1920, fps: Some(60.0) });
        assert_eq!(p_scene.layout.screen_cover, Some(true));
        assert_eq!(p_scene.layout.screen_follow, Some(true));
    }

    #[test]
    fn portrait_frame_unit_exact_3d_footprint_and_fixed_ratio_invariance() {
        use crate::document::{AssetKind, AxcutAssetVideo, RegionOrigin};
        // `E-2`: Portrait canvas `(0.5625, 1.0)` with 16:9 screen `(1.0, 0.5625)`:
        // exact formula `(1.0 / 0.5625).max(0.5625 / 1.0) * 0.5625 == 1.0` (old `.max(1.0)` gave 0.5625!).
        let u_9_16 = frame_unit((1.0, 9.0 / 16.0), (9.0 / 16.0, 1.0));
        assert!((u_9_16 - 1.0).abs() < 1e-5, "portrait 9:16 frame_unit should be 1.0, got {u_9_16}");

        let u_4_5 = frame_unit((1.0, 9.0 / 16.0), (4.0 / 5.0, 1.0));
        assert!((u_4_5 - 1.0).abs() < 1e-5, "portrait 4:5 frame_unit should be 1.0, got {u_4_5}");

        let u_1_1 = frame_unit((1.0, 9.0 / 16.0), (1.0, 1.0));
        assert!((u_1_1 - 1.0).abs() < 1e-5);

        // `E-1`: Exact 3D-projected footprint for Laptop & Monitor extends strictly beyond body chin.
        let (lap_body, lap_outer) = frame_footprint_insets(SceneFrame::Laptop, (1.0, 9.0 / 16.0), 1.0);
        assert!(lap_outer[3] > lap_body[3], "laptop deck must extend below body chin");
        assert!(lap_outer[0] >= lap_body[0] && lap_outer[2] >= lap_body[2]);

        let (mon_body, mon_outer) = frame_footprint_insets(SceneFrame::Monitor, (1.0, 9.0 / 16.0), 1.0);
        assert!(mon_outer[3] > mon_body[3] + 0.15, "monitor stand must extend below chin");

        let (ph_body, ph_outer) = frame_footprint_insets(SceneFrame::Phone, (1.0, 16.0 / 9.0), 1.0);
        for i in 0..4 {
            assert!((ph_body[i] - ph_outer[i]).abs() < 1e-6);
        }

        // Auto format adapts smoothly when switching Device Frame; fixed ratios stay invariant.
        let ar_none = auto_format_aspect((1920.0, 1080.0), "no-webcam", SceneFrame::None, 50.0);
        let ar_mon = auto_format_aspect((1920.0, 1080.0), "no-webcam", SceneFrame::Monitor, 50.0);
        assert!(ar_mon < ar_none, "monitor stand makes auto aspect slightly taller: {ar_mon} vs {ar_none}");

        let mut doc = create_empty_document("fix_ar", "Fixed Ratio", "2026-12-13T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "s.mp4".into(),
            original_path: "s.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(5.0),
            size_bytes: None,
            video: Some(AxcutAssetVideo { codec: "h264".into(), width: 1920, height: 1080, fps: 60.0 }),
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(5.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 5.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "clip".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        for frame_name in ["none", "window", "laptop", "monitor", "phone"] {
            doc.legacy_editor = Some(serde_json::json!({
                "aspectRatio": "9:16",
                "frame": frame_name,
                "padding": 50,
            }));
            assert_eq!(
                compute_export_dimensions(&doc, "1080p", None),
                (1080, 1920),
                "fixed 9:16 export dims must stay invariant under frame={frame_name}"
            );
            let sc = build_scene_description(&doc, SceneOutput { width: 1080, height: 1920, fps: Some(60.0) });
            assert_eq!((sc.output.width, sc.output.height), (1080, 1920));
            if frame_name != "none" {
                assert!(sc.layout.screen_cover.is_none(), "format_fill disabled under frame={frame_name}");
            }
        }
    }

    #[test]
    fn speed_ranges_canonical_in_scene_and_audio_live_and_export_dimensions() {
        use crate::document::{AssetKind, AxcutAssetVideo, RegionOrigin};
        let mut doc = create_empty_document("spd", "Speed + Export", "2026-12-13T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "s.mp4".into(),
            original_path: "s.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
            size_bytes: None,
            video: Some(AxcutAssetVideo { codec: "h264".into(), width: 3840, height: 2160, fps: 60.0 }),
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "clip".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.timeline.speed_ranges.push(crate::document::AxcutRange {
            start_sec: 2.0,
            end_sec: 4.5,
            reason: "2.00×".into(),
        });

        // Canonical `doc.timeline.speed_ranges` drives both scene and live audio clock (`C-4`).
        let scene = build_scene_description(&doc, SceneOutput { width: 1920, height: 1080, fps: Some(60.0) });
        assert_eq!(scene.speed_regions.len(), 1);
        assert!((scene.speed_regions[0].speed - 2.0).abs() < 1e-6);
        assert!((scene.speed_regions[0].start_sec - 2.0).abs() < 1e-6);
        assert!((scene.speed_regions[0].end_sec - 4.5).abs() < 1e-6);
        assert!((crate::audio_live::effective_speed_at(&doc, 3.0) - 2.0).abs() < 1e-6);
        assert!((crate::audio_live::effective_speed_at(&doc, 1.0) - 1.0).abs() < 1e-6);

        // Shared export dimension calculator (`D-1`) across ratios and tiers (including 4K Source).
        assert_eq!(compute_export_dimensions(&doc, "720p", Some("16:9")), (1280, 720));
        assert_eq!(compute_export_dimensions(&doc, "1080p", Some("16:9")), (1920, 1080));
        assert_eq!(compute_export_dimensions(&doc, "Source", Some("16:9")), (3840, 2160));
        assert_eq!(compute_export_dimensions(&doc, "720p", Some("9:16")), (720, 1280));
        assert_eq!(compute_export_dimensions(&doc, "1080p", Some("9:16")), (1080, 1920));
        assert_eq!(compute_export_dimensions(&doc, "1080p", Some("1:1")), (1080, 1080));
        assert_eq!(compute_export_dimensions(&doc, "1080p", Some("4:5")), (1080, 1350));
        let (aw, ah) = compute_export_dimensions(&doc, "1080p", Some("auto"));
        assert_eq!(aw % 2, 0);
        assert_eq!(ah % 2, 0);
        assert!(aw > 0 && ah > 0);
    }

    #[test]
    fn round14_5b_linear_gradient_parses_real_angle_keywords_and_offsets() {
        let g1 = parse_background_value(
            "linear-gradient(45deg, #10b981 10%, #3b82f6 90%)",
            None,
            WallpaperMotion::None,
        );
        match g1 {
            SceneBackground::Gradient {
                angle_deg,
                stops,
                offsets,
                ..
            } => {
                assert!((angle_deg - 45.0).abs() < 1e-4, "expected 45deg, got {angle_deg}");
                assert_eq!(stops, vec!["#10b981", "#3b82f6"]);
                assert_eq!(offsets.len(), 2);
                assert!((offsets[0] - 0.1).abs() < 1e-4);
                assert!((offsets[1] - 0.9).abs() < 1e-4);
            }
            other => panic!("expected Gradient, got {other:?}"),
        }

        let g2 = parse_background_value(
            "linear-gradient(to right, #f00, #00f)",
            None,
            WallpaperMotion::Aurora,
        );
        match g2 {
            SceneBackground::Gradient {
                angle_deg,
                stops,
                offsets,
                motion,
            } => {
                assert!((angle_deg - 90.0).abs() < 1e-4);
                assert_eq!(stops, vec!["#ff0000", "#0000ff"]);
                assert!(offsets.is_empty());
                assert_eq!(motion, WallpaperMotion::Aurora);
            }
            other => panic!("expected Gradient, got {other:?}"),
        }
    }

    #[test]
    fn round15_atomic_inserted_speech_clip_forces_internal_layout_without_mutating_doc_layout_regions() {
        use crate::document::{
            create_empty_document, AssetKind, AxcutAsset, AxcutAssetVideo, AxcutCameraTrack,
            AxcutClip, InsertedSpeechMeta, InsertedSpeechMode, InsertedWebcamMode, RegionOrigin,
        };

        let mut doc = create_empty_document("r15_scene", "Round 15 Scene", "2026-12-14T00:00:00Z");
        doc.legacy_editor = Some(serde_json::json!({
            "showWebcam": true,
            "webcamLayoutPreset": "camera-only",
            "aspectRatio": "16:9",
            "padding": 40
        }));
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
            size_bytes: None,
            video: Some(AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 30.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: Some(AxcutCameraTrack {
                source_path: "webcam.mp4".into(),
                start_ms: 0.0,
                offset_ms: 0,
                visible: true,
                width: Some(1280),
                height: Some(720),
                ..Default::default()
            }),
        });
        doc.assets.push(AxcutAsset {
            id: "ext:synth_1".into(),
            kind: AssetKind::Video,
            label: "Inserted".into(),
            original_path: "synth_1.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(3.0),
            size_bytes: None,
            video: Some(AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 30.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips = vec![
            AxcutClip {
                id: "c1a".into(),
                asset_id: "a1".into(),
                source_start_sec: 0.0,
                source_end_sec: Some(4.0),
                timeline_start_sec: 0.0,
                timeline_end_sec: 4.0,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: "Left".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            },
            AxcutClip {
                id: "c_synth".into(),
                asset_id: "ext:synth_1".into(),
                source_start_sec: 0.0,
                source_end_sec: Some(3.0),
                timeline_start_sec: 4.0,
                timeline_end_sec: 7.0,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: "AI Speech (gemini)".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: Some(InsertedSpeechMeta {
                    text: "Forgotten sentence here.".into(),
                    provider: "gemini".into(),
                    voice_id: "Kore".into(),
                    mode: InsertedSpeechMode::Voice,
                    webcam_mode: InsertedWebcamMode::HideWebcam,
                    parent_source_asset_id: "a1".into(),
                    split_source_sec: 4.0,
                    animated_webcam_path: None,
                }),
                sound: None,
            },
            AxcutClip {
                id: "c1b".into(),
                asset_id: "a1".into(),
                source_start_sec: 4.0,
                source_end_sec: Some(10.0),
                timeline_start_sec: 7.0,
                timeline_end_sec: 13.0,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: "Right".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            },
        ];

        // 1. HideWebcam mode: doc.layout_regions stays None, scene forces clip 1 to `no-webcam`
        //    with smooth 0.2s transition from `camera-only` and back to `camera-only` on clip 2.
        assert!(doc.layout_regions.is_none());
        let scene_hide = build_scene_description(
            &doc,
            SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(30.0),
            },
        );
        assert!(doc.layout_regions.is_none(), "scene build must never mutate doc.layout_regions");
        assert!(
            scene_hide.layout.layout_by_clip[1]
                .as_ref()
                .unwrap()
                .webcam_rect
                .is_none(),
            "HideWebcam synth clip must hide webcam"
        );
        let reg1 = scene_hide
            .layout_regions
            .iter()
            .find(|r| r.clip_index == 1)
            .expect("forced layout region for synth clip");
        assert_eq!(reg1.preset, "no-webcam");
        assert_eq!(reg1.from_preset.as_deref(), Some("camera-only"));
        assert!((reg1.transition_sec - 0.2).abs() < 1e-3);
        let reg2 = scene_hide
            .layout_regions
            .iter()
            .find(|r| r.clip_index == 2)
            .expect("return layout transition on following clip");
        assert_eq!(reg2.preset, "camera-only");
        assert_eq!(reg2.from_preset.as_deref(), Some("no-webcam"));
        assert!((reg2.transition_sec - 0.2).abs() < 1e-3);

        // 2. AnimatePip mode: layout-agnostic SSOT clip! Under host `camera-only` (fullscreen),
        //    the animated clip stays fullscreen (`camera-only`) — NEVER forces `picture-in-picture` —
        //    with ZERO `doc.layout_regions` pollution!
        doc.timeline.clips[1].inserted_speech.as_mut().unwrap().webcam_mode =
            InsertedWebcamMode::AnimatePip;
        doc.timeline.clips[1]
            .inserted_speech
            .as_mut()
            .unwrap()
            .animated_webcam_path = Some("cam_bridge.mp4".into());
        let scene_anim = build_scene_description(
            &doc,
            SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(30.0),
            },
        );
        assert!(doc.layout_regions.is_none());
        assert_eq!(scene_anim.clips[1].webcam_path, "cam_bridge.mp4");
        assert_eq!(
            scene_anim.layout.layout_by_clip[1], scene_anim.layout.layout_by_clip[0],
            "Animated inserted clip must be layout-agnostic and match host camera-only layout"
        );
        assert!(
            scene_anim.layout_regions.iter().all(|r| r.clip_index != 1),
            "No forced picture-in-picture override should be injected for animated inserted clip"
        );

        // 3. Stored `layout_regions` overlay cleanly across an animated inserted clip:
        //    even if default preset is `picture-in-picture`, a `CameraOnly` region before the
        //    insertion point flows straight through the animated inserted clip without polluting
        //    `doc.layout_regions`.
        doc.legacy_editor
            .as_mut()
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("webcamLayoutPreset".into(), serde_json::json!("picture-in-picture"));
        doc.layout_regions = Some(vec![
            crate::document::LayoutRegion {
                id: "lr_left".into(),
                start_ms: 0.0,
                end_ms: 4000.0,
                clip_id: Some("c1a".into()),
                source_start_sec: Some(0.0),
                source_end_sec: Some(4.0),
                preset: LayoutPreset::CameraOnly,
                pip_anchor: None,
                legacy_camera: None,
                follows_default: false,
            },
            crate::document::LayoutRegion {
                id: "lr_right".into(),
                start_ms: 7000.0,
                end_ms: 13000.0,
                clip_id: Some("c1b".into()),
                source_start_sec: Some(4.0),
                source_end_sec: Some(10.0),
                preset: LayoutPreset::CameraOnly,
                pip_anchor: None,
                legacy_camera: None,
                follows_default: false,
            },
        ]);
        let scene_overlay = build_scene_description(
            &doc,
            SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(30.0),
            },
        );
        let synth_reg = scene_overlay
            .layout_regions
            .iter()
            .find(|r| r.clip_index == 1)
            .expect("materialized layout overlay for animated inserted clip");
        assert_eq!(
            synth_reg.preset, "camera-only",
            "Animated inserted clip must receive the surrounding CameraOnly layout overlay"
        );
    }

    #[test]
    fn round24_camera_source_switch_swaps_webcam_and_audio_cleanly() {
        use crate::document::{
            create_empty_document, AssetKind, AxcutAsset, AxcutAssetVideo, AxcutCameraTrack,
            AxcutClip, CameraTrackSource, RegionOrigin,
        };

        let mut doc = create_empty_document("r24_cam", "Round 24 Cam Switch", "2026-12-16T00:00:00Z");
        let mut cam = AxcutCameraTrack {
            source_path: "filmed_cam.mp4".into(),
            visible: true,
            width: Some(1280),
            height: Some(720),
            ..Default::default()
        };
        cam.set_avatar_source(
            "avatar_cam.mp4".into(),
            Some("avatar_voice.wav".into()),
            Some(1920),
            Some(1080),
        );
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
            size_bytes: None,
            video: Some(AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 30.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: Some(cam),
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Clip".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.legacy_editor = Some(serde_json::json!({
            "showWebcam": true,
            "webcamLayoutPreset": "picture-in-picture"
        }));

        // 1. Active source == Avatar: webcam_path = avatar_cam.mp4, recorded mic muted,
        //    and virtual Voiceover SceneAudioTrack injected for avatar_voice.wav!
        let scene_av = build_scene_description(
            &doc,
            SceneOutput { width: 1920, height: 1080, fps: Some(30.0) },
        );
        assert_eq!(scene_av.clips[0].webcam_path, "avatar_cam.mp4");
        assert!(
            !scene_av.clips[0].has_audio,
            "Clip's recorded mic must be muted while AI Avatar narration overrides it"
        );
        assert_eq!(scene_av.audio_tracks.len(), 1);
        assert_eq!(scene_av.audio_tracks[0].path, "avatar_voice.wav");
        assert_eq!(scene_av.audio_tracks[0].kind, SceneAudioTrackKind::Voiceover);

        // 2. Switch back to Recorded: filmed_cam.mp4 + original clip mic audio restored,
        //    zero virtual avatar audio tracks!
        assert!(doc.assets[0]
            .camera_track
            .as_mut()
            .unwrap()
            .switch_source(CameraTrackSource::Recorded));
        let scene_rec = build_scene_description(
            &doc,
            SceneOutput { width: 1920, height: 1080, fps: Some(30.0) },
        );
        assert_eq!(scene_rec.clips[0].webcam_path, "filmed_cam.mp4");
        assert!(
            scene_rec.clips[0].has_audio,
            "Switching back to Recorded must restore original clip mic audio"
        );
        assert!(scene_rec.audio_tracks.is_empty());
    }

    #[test]
    fn ssot_core_p0_depth_of_field_auto_focus_cursor_v25_radial_freehand_and_audio_tracks() {
        use crate::document::{
            AnnotationStyle, AnnotationType, AudioTrackKind, AxcutAnnotationRegion, AxcutAsset,
            AxcutAssetVideo, AxcutAudioTrack, AxcutClip, AxcutShaderEffect,
            AxcutShaderEffectRange, AxcutZoomRegion, BlurColor, BlurData, BlurShape, BlurType,
            Point2D, RegionOrigin, ShaderEffectEase, ShaderEffectKeyframe, ShaderEffectNamedEase,
            ShaderEffectParam, ShaderEffectTarget as DocShaderTarget, ShaderEffectValue, Size2D,
            ZoomFocus, ZoomFocusMode, ZoomSource,
        };
        let mut doc = create_empty_document("ssot_p0", "SSOT P0", "2026-12-19T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "vid1".into(),
            kind: crate::document::AssetKind::Video,
            label: "screen.mp4".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(12.0),
            size_bytes: None,
            video: Some(AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 30.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.assets.push(AxcutAsset {
            id: "bgm1".into(),
            kind: crate::document::AssetKind::Audio,
            label: "loop.wav".into(),
            original_path: "loop.wav".into(),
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
            asset_id: "vid1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(12.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 12.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "z1".into(),
            start_ms: 1000.0,
            end_ms: 4000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(1.0),
            source_end_sec: Some(4.0),
            depth: 3,
            focus: ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: Some(ZoomFocusMode::Manual),
            rotation_preset: None,
            custom_scale: None,
            source: Some(ZoomSource::Manual),
            hide_cursor: None,
        });
        // Two multi-clip fragments sharing `track_id` + looping 3s music window over 9s pill with `source_end_sec: None`.
        doc.audio_tracks.push(AxcutAudioTrack {
            id: "bgm_a".into(),
            track_id: Some("grp_bgm".into()),
            start_ms: 0.0,
            end_ms: 5000.0,
            clip_id: Some("c1".into()),
            source_start_sec: None,
            source_end_sec: None,
            asset_id: "bgm1".into(),
            kind: AudioTrackKind::Music,
            duration_sec: 4.0,
            offset_ms: 1000,
            gain_db: -3.0,
            loop_enabled: true,
            loop_start_sec: None,
            fade_in_ms: 250,
            fade_out_ms: 0,
            muted: false,
            label: "BGM".into(),
            end_overflow_ms: None,
            origin: RegionOrigin::User,
            level_keys: Vec::new(),
        });
        doc.audio_tracks.push(AxcutAudioTrack {
            id: "bgm_b".into(),
            track_id: Some("grp_bgm".into()),
            start_ms: 5000.0,
            end_ms: 9000.0,
            clip_id: Some("c1".into()),
            source_start_sec: None,
            source_end_sec: None,
            asset_id: "bgm1".into(),
            kind: AudioTrackKind::Music,
            duration_sec: 4.0,
            offset_ms: 1000,
            gain_db: -3.0,
            loop_enabled: true,
            loop_start_sec: None,
            fade_in_ms: 0,
            fade_out_ms: 400,
            muted: false,
            label: "BGM".into(),
            end_overflow_ms: None,
            origin: RegionOrigin::User,
            level_keys: Vec::new(),
        });
        // Figure with `figure_data: None`, Blur with `freehand_points` in 0..100, and auto-caption.
        doc.annotations.push(AxcutAnnotationRegion {
            id: "fig1".into(),
            start_ms: 0.0,
            end_ms: 2000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(0.0),
            source_end_sec: Some(2.0),
            kind: AnnotationType::Figure,
            content: String::new(),
            text_content: None,
            image_content: None,
            space: None,
            position: Point2D { x: 10.0, y: 10.0 },
            size: Size2D { width: 20.0, height: 20.0 },
            style: AnnotationStyle {
                color: "#ffffff".into(),
                background_color: "transparent".into(),
                last_background_color: None,
                font_size: 24.0,
                font_family: "Inter".into(),
                font_weight: Default::default(),
                font_style: Default::default(),
                text_decoration: Default::default(),
                text_align: Default::default(),
                text_animation: None,
            },
            z_index: 1,
            annotation_source: None,
            figure_data: None,
            blur_data: None,
        });
        doc.annotations.push(AxcutAnnotationRegion {
            id: "blur1".into(),
            start_ms: 0.0,
            end_ms: 2000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(0.0),
            source_end_sec: Some(2.0),
            kind: AnnotationType::Blur,
            content: String::new(),
            text_content: None,
            image_content: None,
            space: None,
            position: Point2D { x: 10.0, y: 10.0 },
            size: Size2D { width: 20.0, height: 20.0 },
            style: doc.annotations[0].style.clone(),
            z_index: 2,
            annotation_source: None,
            figure_data: None,
            blur_data: Some(BlurData {
                kind: BlurType::Blur,
                shape: BlurShape::Freehand,
                color: BlurColor::Black,
                intensity: 16.0,
                block_size: 8.0,
                freehand_points: Some(vec![
                    Point2D { x: 25.0, y: 50.0 },
                    Point2D { x: 75.0, y: 80.0 },
                ]),
            }),
        });
        doc.annotations.push(AxcutAnnotationRegion {
            id: "cap1".into(),
            start_ms: 0.0,
            end_ms: 2000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(0.0),
            source_end_sec: Some(2.0),
            kind: AnnotationType::Text,
            content: "Auto subtitle".into(),
            text_content: None,
            image_content: None,
            space: Some("frame".into()),
            position: Point2D { x: 10.0, y: 80.0 },
            size: Size2D { width: 80.0, height: 15.0 },
            style: doc.annotations[0].style.clone(),
            z_index: 3,
            annotation_source: Some("auto-caption".into()),
            figure_data: None,
            blur_data: None,
        });
        // Off-Menu shader effect + animated keyframe.
        doc.shader_effects = Some(vec![AxcutShaderEffect {
            id: "fx_tint".into(),
            name: "Tint".into(),
            description: "Warm tint".into(),
            contract: 1,
            code: "fn effect(uv: vec2<f32>) -> vec4<f32> { return mix(frame(uv), params.tint, params.amount); }".into(),
            params: vec![
                ShaderEffectParam::Number {
                    name: "amount".into(),
                    label: "Amount".into(),
                    default: 0.5,
                    min: 0.0,
                    max: 1.0,
                },
                ShaderEffectParam::Color {
                    name: "tint".into(),
                    label: "Tint".into(),
                    default: "#ff0000".into(),
                },
            ],
            image: None,
            origin: RegionOrigin::Agent,
            cost: None,
        }]);
        let mut fx_vals = HashMap::new();
        fx_vals.insert("amount".into(), ShaderEffectValue::Number(0.75));
        let mut fx_anim = HashMap::new();
        fx_anim.insert(
            "amount".into(),
            vec![
                ShaderEffectKeyframe {
                    at_sec: 0.0,
                    value: ShaderEffectValue::Number(0.0),
                    ease: Some(ShaderEffectEase::Named(ShaderEffectNamedEase::EaseOut)),
                },
                ShaderEffectKeyframe {
                    at_sec: 2.0,
                    value: ShaderEffectValue::Number(1.0),
                    ease: None,
                },
            ],
        );
        doc.shader_effect_ranges = Some(vec![AxcutShaderEffectRange {
            id: "fxr_1".into(),
            start_ms: 1000.0,
            end_ms: 4000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(1.0),
            source_end_sec: Some(4.0),
            effect_id: "fx_tint".into(),
            values: fx_vals,
            animate: Some(fx_anim),
            target: DocShaderTarget::Both,
        }]);
        doc.legacy_editor = Some(serde_json::json!({
            "depthOfField": false,
            "autoFocusAll": true,
            "padding": 1,
            "wallpaper": "radial-gradient(circle at center, #112233 0%, #445566 100%)",
            "cursor": {
                "model3d": true,
                "clickBounce": true,
                "theme": "prism-glow",
                "size": 4.2
            }
        }));

        let scene = build_scene_description(
            &doc,
            SceneOutput { width: 1920, height: 1080, fps: Some(30.0) },
        );
        assert!(!scene.effects.depth_of_field, "depthOfField=false must be honored");
        assert_eq!(scene.zoom_regions[0].focus_mode.as_deref(), Some("auto"), "autoFocusAll must override manual");
        assert!(scene.cursor.model3d, "v2.5 nested cursor.model3d must be read");
        assert_eq!(scene.cursor.theme, "prism-glow");
        assert!((scene.cursor.click_bounce - 1.0).abs() < 1e-6);
        assert!((scene.cursor.size - 4.2).abs() < 1e-6);

        match &scene.background {
            SceneBackground::Gradient { stops, offsets, .. } => {
                assert_eq!(stops, &vec!["#112233".to_owned(), "#445566".to_owned()]);
                assert_eq!(offsets, &vec![0.0_f32, 1.0_f32]);
            }
            other => panic!("expected radial-gradient to parse as Gradient, got {other:?}"),
        }

        // 9s span over 3s window (4.0s asset - 1.0s offset) -> 3 tiled slices with edge-only fades & concrete trim_end_sec.
        assert_eq!(scene.audio_tracks.len(), 3, "looping music must tile into 3 slices");
        assert!((scene.audio_tracks[0].trim_start_sec - 1.0).abs() < 1e-6);
        assert_eq!(scene.audio_tracks[0].trim_end_sec, Some(4.0));
        assert!((scene.audio_tracks[0].fade_in_sec - 0.25).abs() < 1e-6);
        assert_eq!(scene.audio_tracks[0].fade_out_sec, 0.0);
        assert_eq!(scene.audio_tracks[1].fade_in_sec, 0.0);
        assert_eq!(scene.audio_tracks[1].fade_out_sec, 0.0);
        assert_eq!(scene.audio_tracks[2].fade_in_sec, 0.0);
        assert!((scene.audio_tracks[2].fade_out_sec - 0.4).abs() < 1e-6);

        // Annotations: figure fallback, freehand_points normalized, auto-caption bottom aligned.
        assert!(scene.annotations[0].figure.is_some());
        let pts = scene.annotations[1].blur.as_ref().unwrap().freehand_points.as_ref().unwrap();
        assert!((pts[0].x - 0.25).abs() < 1e-6 && (pts[0].y - 0.50).abs() < 1e-6);
        assert_eq!(scene.annotations[2].text.as_ref().unwrap().vertical_align.as_deref(), Some("bottom"));

        // Off-Menu shader effects compiled cleanly into SceneDescription.shader_effects.
        assert_eq!(scene.shader_effects.len(), 1);
        let fx = &scene.shader_effects[0];
        assert_eq!(fx.target, ShaderEffectTarget::Both);
        assert_eq!(fx.clip_index, Some(0));
        assert!((fx.start_sec - 1.0).abs() < 1e-6 && (fx.end_sec - 4.0).abs() < 1e-6);
        assert_eq!(fx.values.get("amount"), Some(&ShaderParamValue::Scalar(0.75)));
        assert_eq!(fx.values.get("tint"), Some(&ShaderParamValue::Vector(vec![1.0, 0.0, 0.0, 1.0])));
        assert_eq!(fx.animate.get("amount").map(Vec::len), Some(2));
        assert_eq!(fx.animate["amount"][0].bezier, Some([0.0, 0.0, 0.58, 1.0]));

        // `padding: 1` must be 1% (not 100%).
        let ar_1 = compute_auto_aspect_ratio(&doc);
        doc.legacy_editor.as_mut().unwrap()["padding"] = serde_json::json!(100);
        let ar_100 = compute_auto_aspect_ratio(&doc);
        assert!((ar_1 - ar_100).abs() > 0.05, "padding=1 must not behave like padding=100 ({ar_1} vs {ar_100})");
    }

    #[test]
    fn shrink_on_zoom_applies_only_to_picture_in_picture_layout() {
        let mut doc = create_empty_document("shrink_pip", "Shrink PiP", "2026-12-20T00:00:00Z");
        let legacy = doc
            .legacy_editor
            .get_or_insert_with(|| serde_json::json!({}));
        legacy["webcamReactiveZoom"] = serde_json::json!(true);

        for (preset, expected) in [
            ("picture-in-picture", true),
            ("vertical-stack", false),
            ("dual-frame", false),
            ("camera-only", false),
            ("no-webcam", false),
        ] {
            doc.legacy_editor.as_mut().unwrap()["webcamLayoutPreset"] = serde_json::json!(preset);
            doc.layout_regions = Some(Vec::new());
            let scene = build_scene_description(
                &doc,
                SceneOutput {
                    width: 1920,
                    height: 1080,
                    fps: Some(60.0),
                },
            );
            assert_eq!(
                scene.layout.webcam_reactive_zoom, expected,
                "preset '{preset}' expected webcam_reactive_zoom={expected}"
            );
        }
    }

    #[test]
    fn shrink_on_zoom_applies_to_pip_pill_even_when_default_layout_is_not_pip() {
        let mut doc = create_empty_document("shrink_pip_pill", "Shrink PiP Pill", "2026-12-21T00:00:00Z");
        doc.assets.push(crate::document::AxcutAsset {
            id: "a1".into(),
            kind: crate::document::AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: Some(crate::document::AxcutCameraTrack {
                source_path: "cam.mp4".into(),
                offset_ms: 0,
                visible: true,
                ..Default::default()
            }),
        });
        doc.timeline.clips.push(crate::document::AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: crate::document::RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        // Default layout is vertical-stack and `webcamReactiveZoom` is intentionally OMITTED.
        doc.legacy_editor = Some(serde_json::json!({
            "webcamLayoutPreset": "vertical-stack"
        }));
        let doc = crate::layout_regions::add_layout_change(
            &doc,
            5.0,
            LayoutPreset::PictureInPicture,
        );
        let scene = build_scene_description(
            &doc,
            SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(60.0),
            },
        );
        assert!(
            !scene.layout.webcam_reactive_zoom,
            "default vertical-stack layout must not shrink"
        );
        let vs_reg = scene
            .layout_regions
            .iter()
            .find(|r| r.preset == "vertical-stack")
            .expect("vertical-stack region");
        let pip_reg = scene
            .layout_regions
            .iter()
            .find(|r| r.preset == "picture-in-picture")
            .expect("picture-in-picture region");
        assert!(!vs_reg.webcam_reactive_zoom);
        assert!(
            pip_reg.webcam_reactive_zoom,
            "PiP timeline pill must shrink on zoom even when default layout is non-PiP"
        );
    }

    #[test]
    fn fit_text_fills_default_gimbal_box_proportionally() {
        let rel = fit_text_font_size_rel("Enter text...", 0.30, 0.15, 16.0 / 9.0, false, false);
        assert!(
            rel > 0.045 && rel < 0.15,
            "expected text to fill 0.30x0.15 box proportionally, got font_size_rel={rel}"
        );
    }

    #[test]
    fn fit_text_scales_linearly_with_gimbal_size() {
        let small = fit_text_font_size_rel("Hello world", 0.25, 0.12, 16.0 / 9.0, true, true);
        let large = fit_text_font_size_rel("Hello world", 0.50, 0.24, 16.0 / 9.0, true, true);
        let ratio = large / small;
        assert!(
            (ratio - 2.0).abs() < 0.2,
            "doubling gimbal box should ~double font_size_rel (small={small}, large={large}, ratio={ratio})"
        );
    }

    #[test]
    fn fit_text_wraps_multilines_in_tall_narrow_gimbal_without_chopping_words() {
        let rel = fit_text_font_size_rel(
            "Smart text wrapping inside narrow box",
            0.16,
            0.40,
            16.0 / 9.0,
            false,
            true,
        );
        assert!(rel > 0.02, "expected readable wrapped font size, got {rel}");
        // Single very long word must be kept smaller than short words in same narrow box.
        let long_word = fit_text_font_size_rel(
            "Supercalifragilistic",
            0.16,
            0.40,
            16.0 / 9.0,
            false,
            true,
        );
        assert!(long_word < rel, "single unbreakable word should fit smaller ({long_word} < {rel})");
    }

    #[test]
    fn fit_text_shorter_text_fits_larger_than_longer_text() {
        let short = fit_text_font_size_rel("Hi", 0.30, 0.15, 16.0 / 9.0, false, false);
        let long = fit_text_font_size_rel(
            "This is a much longer annotation sentence that needs to wrap cleanly inside the same box",
            0.30,
            0.15,
            16.0 / 9.0,
            false,
            false,
        );
        assert!(short > long, "shorter text ({short}) should fit larger than longer text ({long})");
    }

    #[test]
    fn every_annotation_type_sends_the_animation_it_can_play() {
        let mut ann: AxcutAnnotationRegion = serde_json::from_value(serde_json::json!({
            "id": "a", "startMs": 0.0, "endMs": 1000.0, "type": "text", "content": "Hi",
            "position": {"x": 10.0, "y": 10.0}, "size": {"width": 30.0, "height": 20.0},
            "style": {}, "zIndex": 1,
        }))
        .unwrap();
        let mut sent = |kind, animation| {
            ann.kind = kind;
            ann.style.text_animation = Some(animation);
            let scene = build_scene_annotation(&ann, "a".into(), None, 0.0, 1.0, 16.0 / 9.0);
            (scene.animation, scene.text.and_then(|t| t.animation))
        };
        use AnnotationType::*;
        for kind in [Image, Figure] {
            assert_eq!(sent(kind, TextAnimationKind::Pop), (Some("pop".into()), None));
            assert_eq!(sent(kind, TextAnimationKind::Typewriter), (None, None));
        }
        assert_eq!(sent(Blur, TextAnimationKind::Fade), (Some("fade".into()), None));
        assert_eq!(sent(Blur, TextAnimationKind::Pop), (None, None), "a blur never moves off what it hides");
        assert_eq!(sent(Text, TextAnimationKind::Typewriter), (None, Some("typewriter".into())));
    }

    #[test]
    fn build_scene_annotation_preserves_explicit_font_size_for_auto_captions() {
        use crate::document::{
            AnnotationStyle, AnnotationType, AxcutAnnotationRegion, FontStyleKind, FontWeightKind,
            Point2D, Size2D, TextAlignKind, TextDecorationKind,
        };
        let mut ann = AxcutAnnotationRegion {
            id: "cap1".into(),
            start_ms: 0.0,
            end_ms: 1000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            kind: AnnotationType::Text,
            space: None,
            content: "Caption line".into(),
            position: Point2D { x: 10.0, y: 80.0 },
            size: Size2D { width: 80.0, height: 15.0 },
            style: AnnotationStyle {
                color: "#ffffff".into(),
                background_color: "rgba(0,0,0,0.7)".into(),
                last_background_color: None,
                font_size: 48.0,
                font_family: "Inter".into(),
                font_weight: FontWeightKind::Normal,
                font_style: FontStyleKind::Normal,
                text_decoration: TextDecorationKind::None,
                text_align: TextAlignKind::Center,
                text_animation: None,
            },
            z_index: 1,
            text_content: Some("Caption line".into()),
            image_content: None,
            figure_data: None,
            blur_data: None,
            annotation_source: Some("auto-caption".into()),
        };
        let cap_scene = build_scene_annotation(&ann, "cap1".into(), None, 0.0, 1.0, 16.0 / 9.0);
        let cap_rel = cap_scene.text.unwrap().font_size_rel;
        let expected = (48.0_f32 / ROUNDNESS_REFERENCE_PX).clamp(0.005, 0.4);
        assert!((cap_rel - expected).abs() < 1e-6, "auto-caption expected {expected}, got {cap_rel}");

        ann.annotation_source = None;
        ann.style.font_size = 24.0;
        ann.size = Size2D { width: 30.0, height: 15.0 };
        ann.text_content = Some("Hi".into());
        ann.content = "Hi".into();
        let fitted = build_scene_annotation(&ann, "ann1".into(), None, 0.0, 1.0, 16.0 / 9.0)
            .text
            .unwrap()
            .font_size_rel;
        assert!(
            fitted > 0.07 && fitted < 0.15,
            "user annotation should smart-fit its gimbal box, got {fitted}"
        );
    }

    #[test]
    fn pip_bottom_left_to_top_right_and_dual_frame_compile_exact_smooth_scene_regions() {
        use crate::document::{
            AssetKind, AxcutAsset, AxcutAssetVideo, AxcutCameraTrack, CameraAnchor, RegionOrigin,
        };
        use crate::layout_regions::{add_layout_change_with_anchor, set_default_layout_with_anchor};

        let mut doc = create_empty_document("pip_pos", "Positioned PiP", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(12.0),
            size_bytes: None,
            video: Some(AxcutAssetVideo {
                width: 1920,
                height: 1080,
                fps: 60.0,
                codec: "h264".into(),
            }),
            audio: None,
            transcription_failure: None,
            camera_track: Some(AxcutCameraTrack {
                source_path: "webcam.mp4".into(),
                visible: true,
                offset_ms: 0,
                start_ms: 0.0,
                width: Some(960),
                height: Some(720),
                ..Default::default()
            }),
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(12.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 12.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        // Segment 0: PiP Bottom-Left [0..4s]
        // Segment 1: PiP Top-Right [4..8s]
        // Segment 2: DualFrame [8..12s]
        let doc = set_default_layout_with_anchor(
            &doc,
            LayoutPreset::PictureInPicture,
            Some(CameraAnchor::BottomLeft),
        );
        let doc = add_layout_change_with_anchor(
            &doc,
            4.0,
            LayoutPreset::PictureInPicture,
            Some(CameraAnchor::TopRight),
        );
        let doc = add_layout_change_with_anchor(&doc, 8.0, LayoutPreset::DualFrame, None);

        let scene = build_scene_description(
            &doc,
            SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(60.0),
            },
        );
        assert_eq!(scene.layout_regions.len(), 3);

        let r0 = &scene.layout_regions[0];
        let r1 = &scene.layout_regions[1];
        let r2 = &scene.layout_regions[2];

        assert_eq!(r0.preset, "picture-in-picture");
        assert_eq!(r0.webcam_anchor.as_deref(), Some("bottom-left"));
        let bl = r0.layout.webcam_rect.expect("r0 PiP rect");
        assert!(bl.x < 0.1, "bottom-left PiP x={}", bl.x);
        assert!(bl.y > 0.5, "bottom-left PiP y={}", bl.y);
        assert_eq!(r0.transition_sec, 0.0);

        assert_eq!(r1.preset, "picture-in-picture");
        assert_eq!(r1.webcam_anchor.as_deref(), Some("top-right"));
        assert_eq!(r1.from_webcam_anchor.as_deref(), Some("bottom-left"));
        let tr = r1.layout.webcam_rect.expect("r1 PiP rect");
        assert!(tr.x > 0.6, "top-right PiP x={}", tr.x);
        assert!(tr.y < 0.1, "top-right PiP y={}", tr.y);
        assert_eq!(r1.from_layout.as_ref().unwrap().webcam_rect, Some(bl));
        assert_eq!(r1.layout.screen_rect, r0.layout.screen_rect, "screen rect stays identical between PiP corners");
        assert!((r1.transition_sec - 0.2).abs() < 1e-4, "smooth PiP->PiP transition must be 0.2s");

        assert_eq!(r2.preset, "dual-frame");
        assert_eq!(r2.from_webcam_anchor.as_deref(), Some("top-right"));
        assert_eq!(r2.from_layout.as_ref().unwrap().webcam_rect, Some(tr));
        assert!((r2.transition_sec - 0.2).abs() < 1e-4, "smooth PiP->DualFrame transition must be 0.2s");
    }

    #[test]
    fn build_scene_description_wires_color_lut_from_document_and_legacy_editor() {
        let mut doc = crate::document::create_empty_document(
            "lut_scene_test",
            "LUT Scene",
            "2026-12-29T00:00:00Z",
        );

        let out = SceneOutput { width: 1920, height: 1080, fps: Some(30.0) };

        // Default: no LUT active
        let scene_default = build_scene_description(&doc, out);
        assert!(scene_default.effects.color_lut.is_none());

        // Legacy editor settings flow into scene.effects.color_lut
        doc.legacy_editor = Some(serde_json::json!({
            "lutPreset": "cinematic-warm",
            "lutIntensity": 0.75
        }));
        let scene_legacy = build_scene_description(&doc, out);
        let lut_legacy = scene_legacy
            .effects
            .color_lut
            .expect("expected color_lut from legacyEditor");
        assert_eq!(lut_legacy.preset.as_deref(), Some("cinematic-warm"));
        assert!((lut_legacy.intensity - 0.75).abs() < 1e-6);

        // Explicit doc.color_lut with intensity == 0.0 is omitted from scene (zero-overhead no-op)
        doc.legacy_editor = None;
        doc.color_lut = Some(crate::lut::ColorLutSettings {
            preset: Some("clean-bw".to_owned()),
            custom_path: None,
            intensity: 0.0,
        });
        let scene_zero = build_scene_description(&doc, out);
        assert!(scene_zero.effects.color_lut.is_none());

        // Custom path is preserved cleanly
        doc.color_lut = Some(crate::lut::ColorLutSettings {
            preset: Some("custom".to_owned()),
            custom_path: Some("C:/luts/custom.cube".to_owned()),
            intensity: 0.9,
        });
        let scene_custom = build_scene_description(&doc, out);
        let lut_custom = scene_custom
            .effects
            .color_lut
            .expect("expected custom color_lut");
        assert_eq!(lut_custom.custom_path.as_deref(), Some("C:/luts/custom.cube"));
        assert!((lut_custom.intensity - 0.9).abs() < 1e-6);
    }
}
