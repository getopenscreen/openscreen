//! `AxcutDocument` v9 single source of truth, schema validation, and forward-only
//! migrations (`v2..v8 -> v9`).
//!
//! Mirrors `src/lib/ai-edition/schema/index.ts`,
//! `src/lib/ai-edition/document/migrate.ts`, and
//! `technical-documentation/architecture/document-model.md`.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::timeline::{anchor_json_regions_with_derived_ms, ClipAnchorSpan};

/// Current persisted schema version (`axcutSchemaVersion = 9` in TS).
pub const AXCUT_SCHEMA_VERSION: u32 = 9;

/// Minimum and maximum text annotation font size at 1080p reference (`SETTING_BOUNDS.annotationFontSize`).
pub const ANNOTATION_FONT_SIZE_MIN: f64 = 8.0;
pub const ANNOTATION_FONT_SIZE_MAX: f64 = 200.0;

/// Canonical integrated loudness normalization presets (`Issue #1853` / `PR #1860`).
///
/// Default is [`LoudnessPreset::Podcast`] (`-16 LUFS`), preserving 100% existing behavior.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoudnessPreset {
    Off,
    #[serde(alias = "-23", alias = "-23.0")]
    Broadcast,
    #[default]
    #[serde(alias = "default", alias = "voice", alias = "-16", alias = "-16.0")]
    Podcast,
    #[serde(alias = "web", alias = "-14", alias = "-14.0")]
    YouTube,
    #[serde(alias = "shorts", alias = "reels", alias = "-12", alias = "-12.0")]
    Loud,
}

impl LoudnessPreset {
    pub const ALL: [Self; 5] = [
        Self::Off,
        Self::Broadcast,
        Self::Podcast,
        Self::YouTube,
        Self::Loud,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Broadcast => "broadcast",
            Self::Podcast => "podcast",
            Self::YouTube => "youtube",
            Self::Loud => "loud",
        }
    }

    /// Target integrated loudness in LUFS, or `None` when normalization is disabled (`Off`).
    pub const fn target_lufs(self) -> Option<f64> {
        match self {
            Self::Off => None,
            Self::Broadcast => Some(-23.0),
            Self::Podcast => Some(-16.0),
            Self::YouTube => Some(-14.0),
            Self::Loud => Some(-12.0),
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "none" => Some(Self::Off),
            "broadcast" | "-23" | "-23.0" => Some(Self::Broadcast),
            "podcast" | "voice" | "default" | "-16" | "-16.0" => Some(Self::Podcast),
            "youtube" | "web" | "-14" | "-14.0" => Some(Self::YouTube),
            "loud" | "shorts" | "reels" | "-12" | "-12.0" => Some(Self::Loud),
            _ => None,
        }
    }

    pub fn from_target_lufs(target: Option<f64>) -> Option<Self> {
        match target {
            None => Some(Self::Off),
            Some(v) if !v.is_finite() => None,
            Some(v) if (v - -23.0).abs() < 1e-6 => Some(Self::Broadcast),
            Some(v) if (v - -16.0).abs() < 1e-6 => Some(Self::Podcast),
            Some(v) if (v - -14.0).abs() < 1e-6 => Some(Self::YouTube),
            Some(v) if (v - -12.0).abs() < 1e-6 => Some(Self::Loud),
            _ => None,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::Off => "settings.audio.loudnessOff",
            Self::Broadcast => "settings.audio.loudnessBroadcast",
            Self::Podcast => "settings.audio.loudnessPodcast",
            Self::YouTube => "settings.audio.loudnessYouTube",
            Self::Loud => "settings.audio.loudnessLoud",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Broadcast => "Broadcast (−23 LUFS)",
            Self::Podcast => "Podcast (−16 LUFS)",
            Self::YouTube => "YouTube (−14 LUFS)",
            Self::Loud => "Loud (−12 LUFS)",
        }
    }

    pub const fn label_fr(self) -> &'static str {
        match self {
            Self::Off => "Désactivée",
            Self::Broadcast => "Broadcast (−23 LUFS)",
            Self::Podcast => "Podcast (−16 LUFS)",
            Self::YouTube => "YouTube (−14 LUFS)",
            Self::Loud => "Fort (−12 LUFS)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutDocument {
    pub schema_version: u32,
    pub project: AxcutProject,
    #[serde(default)]
    pub assets: Vec<AxcutAsset>,
    #[serde(default)]
    pub transcript: Option<AxcutTranscript>,
    #[serde(default)]
    pub transcripts: Vec<AxcutTranscript>,
    #[serde(default)]
    pub timeline: AxcutTimeline,
    #[serde(default)]
    pub annotations: Vec<AxcutAnnotationRegion>,
    #[serde(default)]
    pub zoom_ranges: Vec<AxcutZoomRegion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader_effects: Option<Vec<AxcutShaderEffect>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader_effect_ranges: Option<Vec<AxcutShaderEffectRange>>,
    #[serde(default)]
    pub audio_tracks: Vec<AxcutAudioTrack>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_regions: Option<Vec<LayoutRegion>>,
    #[serde(default)]
    pub legacy_editor: Option<Value>,
    /// The project before its first transcript edit, as JSON. Kept as text so
    /// that copying or loading a project never has to read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_narration: Option<std::sync::Arc<str>>,
    /// Where the voice is in each recording, by the path of its sound, in seconds.
    /// Everything else is silence. See [`crate::stt::follow_voice`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub voice_spans: BTreeMap<String, Vec<(f64, f64)>>,
    /// What each generated voice says and when, by the path of its sound.
    /// The words of a voice listed here already have these times.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub spoken_voices: BTreeMap<String, crate::narration::recording::Spoken>,
    /// Mid-recording and user-authored timeline markers (PR #1575).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<crate::markers::AxcutTimelineMarker>,
    /// Optional color grading LUT settings (issue #1869).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_lut: Option<crate::lut::ColorLutSettings>,
}

impl AxcutDocument {
    /// Whether every zoom follows the cursor, either one by one or through the
    /// project-wide flag that v2 projects carry.
    pub fn auto_focus_all(&self) -> bool {
        self.auto_focus_all_flag()
            || (!self.zoom_ranges.is_empty()
                && self.zoom_ranges.iter().all(|z| z.focus_mode == Some(ZoomFocusMode::Auto)))
    }

    /// What one zoom does today, project-wide flag included.
    pub fn zoom_focus_mode(&self, zoom_id: &str) -> ZoomFocusMode {
        if self.auto_focus_all_flag() {
            return ZoomFocusMode::Auto;
        }
        self.zoom_ranges
            .iter()
            .find(|z| z.id == zoom_id)
            .and_then(|z| z.focus_mode)
            .unwrap_or(ZoomFocusMode::Manual)
    }

    fn auto_focus_all_flag(&self) -> bool {
        self.legacy_editor
            .as_ref()
            .and_then(|v| v.get("autoFocusAll"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// Replace the v2 project-wide flag by the same setting on each zoom, so one
    /// zoom can then differ from the others.
    pub fn expand_auto_focus_all(&mut self) {
        if !self.auto_focus_all_flag() {
            return;
        }
        if let Some(editor) = self.legacy_editor.as_mut().and_then(Value::as_object_mut) {
            editor.remove("autoFocusAll");
        }
        for zoom in &mut self.zoom_ranges {
            zoom.focus_mode = Some(ZoomFocusMode::Auto);
        }
    }

    pub fn toggle_auto_focus_all(&mut self) {
        self.expand_auto_focus_all();
        let mode = if self.auto_focus_all() { ZoomFocusMode::Manual } else { ZoomFocusMode::Auto };
        for zoom in &mut self.zoom_ranges {
            zoom.focus_mode = Some(mode);
        }
    }

    /// Whether stereo audio is downmixed to balanced mono (`m = 0.5 * (L + R)`) before
    /// Voice Enhance, gain trim, and limiting (`Issue #1868`, default `false`).
    pub fn mix_to_mono(&self) -> bool {
        self.legacy_editor
            .as_ref()
            .and_then(|v| v.get("mixToMono"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// Selected integrated loudness normalization preset (`Issue #1853` / `PR #1860`).
    /// Defaults to [`LoudnessPreset::Podcast`] (`-16 LUFS`) to preserve existing behavior.
    pub fn loudness_preset(&self) -> LoudnessPreset {
        let Some(obj) = self.legacy_editor.as_ref().and_then(Value::as_object) else {
            return LoudnessPreset::Podcast;
        };
        if let Some(raw) = obj
            .get("loudnessPreset")
            .or_else(|| obj.get("recordingNormalization"))
            .and_then(Value::as_str)
        {
            if let Some(preset) = LoudnessPreset::parse_str(raw) {
                return preset;
            }
        }
        if let Some(val) = obj.get("loudnessTargetLufs") {
            if val.is_null() {
                return LoudnessPreset::Off;
            }
            if let Some(lufs) = val.as_f64() {
                if let Some(preset) = LoudnessPreset::from_target_lufs(Some(lufs)) {
                    return preset;
                }
            }
        }
        LoudnessPreset::Podcast
    }

    /// Resolved target integrated loudness in LUFS, or `None` when normalization is `Off`.
    pub fn loudness_target_lufs(&self) -> Option<f64> {
        self.loudness_preset().target_lufs()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutProject {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_asset_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vocabulary: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind {
    #[default]
    Video,
    Audio,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutAsset {
    pub id: String,
    #[serde(default)]
    pub kind: AssetKind,
    pub label: String,
    pub original_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<AxcutAssetVideo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<AxcutAssetAudio>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcription_failure: Option<AssetTranscriptionFailure>,
    #[serde(default)]
    pub camera_track: Option<AxcutCameraTrack>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutAssetVideo {
    #[serde(default = "default_unknown")]
    pub codec: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutAssetAudio {
    #[serde(default = "default_unknown")]
    pub codec: String,
    #[serde(default)]
    pub sample_rate: u32,
    #[serde(default)]
    pub channels: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TranscriptionFailureKind {
    NoAudio,
    UnsupportedAudio,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetTranscriptionFailure {
    pub kind: TranscriptionFailureKind,
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// SSOT active camera source on an [`AxcutCameraTrack`] (`Recorded` filmed webcam vs `Avatar`
/// generated presenter). All downstream layers (preview, export, layout, and inline transcript
/// lip-sync) read `source_path` agnostically.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CameraTrackSource {
    #[default]
    Recorded,
    Avatar,
}

impl CameraTrackSource {
    pub fn is_recorded(&self) -> bool {
        matches!(self, Self::Recorded)
    }
}

/// One timed speech cue stored on a clip's AI Avatar camera track (used by MCP
/// `generateAvatarTimeline` and persisted on `AxcutCameraTrack` for `.openscreen` project compatibility).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutAvatarCue {
    pub id: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutCameraTrack {
    pub source_path: String,
    #[serde(default)]
    pub start_ms: f64,
    #[serde(default)]
    pub offset_ms: i64,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "CameraTrackSource::is_recorded")]
    pub active_source: CameraTrackSource,
    /// Original filmed webcam video path preserved when switching to an AI Avatar source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_source_path: Option<String>,
    /// Generated AI Avatar video path preserved when switching back to the filmed webcam.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_source_path: Option<String>,
    /// Optional synthesized voice WAV tied to `avatar_source_path` (when generated from script).
    /// When `active_source == Avatar`, this replaces the clip's recorded mic audio cleanly;
    /// switching back to `Recorded` immediately restores the clip's original recorded mic audio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_audio_path: Option<String>,
    /// Original recorded clip transcript preserved when an AI Avatar script replaces `doc.transcripts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_transcript: Option<AxcutTranscript>,
    /// Script-generated AI Avatar transcript preserved when toggling back to `Recorded`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_transcript: Option<AxcutTranscript>,
    /// Timed speech cues authored for this clip's AI Avatar timeline (empty for clip-audio mode).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avatar_cues: Vec<AxcutAvatarCue>,
    /// Independent replacements on the source clock. Use camera_at for playback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub narration_camera: Option<crate::camera::NarrationCamera>,
    /// Non-destructive transcript exclusions on the source clock.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_camera: Vec<std::ops::Range<f64>>,
    /// Exclusions the next lip-sync may fill with a face at rest, when the pause is short.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resting_camera: Vec<std::ops::Range<f64>>,
}

impl Default for AxcutCameraTrack {
    fn default() -> Self {
        Self {
            source_path: String::new(),
            start_ms: 0.0,
            offset_ms: 0,
            visible: true,
            width: None,
            height: None,
            active_source: CameraTrackSource::Recorded,
            recorded_source_path: None,
            avatar_source_path: None,
            avatar_audio_path: None,
            recorded_transcript: None,
            avatar_transcript: None,
            avatar_cues: Vec::new(),
            narration_camera: None,
            excluded_camera: Vec::new(),
            resting_camera: Vec::new(),
        }
    }
}

impl AxcutCameraTrack {
    pub fn recorded_path(&self) -> Option<&str> {
        self.recorded_source_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                (self.active_source == CameraTrackSource::Recorded && !self.source_path.trim().is_empty())
                    .then_some(self.source_path.trim())
            })
    }

    pub fn avatar_path(&self) -> Option<&str> {
        self.avatar_source_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                (self.active_source == CameraTrackSource::Avatar && !self.source_path.trim().is_empty())
                    .then_some(self.source_path.trim())
            })
    }

    pub fn has_both_sources(&self) -> bool {
        self.recorded_path().is_some() && self.avatar_path().is_some()
    }

    /// Active avatar narration WAV that replaces the clip's recorded mic audio (only when
    /// `active_source == Avatar` and a script-synthesized WAV is present).
    pub fn active_override_audio_path(&self) -> Option<&str> {
        (self.active_source == CameraTrackSource::Avatar)
            .then(|| {
                self.avatar_audio_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .flatten()
    }

    /// Attach or replace the generated AI Avatar source while preserving any existing recorded
    /// webcam path so the user can always toggle back and forth cleanly.
    pub fn set_avatar_source(
        &mut self,
        avatar_video_path: String,
        avatar_audio_path: Option<String>,
        width: Option<u32>,
        height: Option<u32>,
    ) {
        if self.recorded_source_path.is_none()
            && self.active_source == CameraTrackSource::Recorded
            && !self.source_path.trim().is_empty()
        {
            self.recorded_source_path = Some(self.source_path.clone());
        }
        self.narration_camera = None;
        self.avatar_source_path = Some(avatar_video_path.clone());
        self.avatar_audio_path = avatar_audio_path
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        self.source_path = avatar_video_path;
        self.active_source = CameraTrackSource::Avatar;
        self.visible = true;
        if width.is_some() {
            self.width = width;
        }
        if height.is_some() {
            self.height = height;
        }
    }

    /// Switch the active SSOT camera source (`Recorded` <-> `Avatar`). Returns `true` if switched.
    pub fn switch_source(&mut self, target: CameraTrackSource) -> bool {
        if self.active_source == target {
            return false;
        }
        match target {
            CameraTrackSource::Recorded => {
                let Some(rec) = self.recorded_path().map(ToOwned::to_owned) else {
                    return false;
                };
                if self.avatar_source_path.is_none() && !self.source_path.trim().is_empty() {
                    self.avatar_source_path = Some(self.source_path.clone());
                }
                self.source_path = rec;
                self.active_source = CameraTrackSource::Recorded;
                self.visible = true;
                true
            }
            CameraTrackSource::Avatar => {
                let Some(av) = self.avatar_path().map(ToOwned::to_owned) else {
                    return false;
                };
                if self.recorded_source_path.is_none() && !self.source_path.trim().is_empty() {
                    self.recorded_source_path = Some(self.source_path.clone());
                }
                self.source_path = av;
                self.active_source = CameraTrackSource::Avatar;
                self.visible = true;
                true
            }
        }
    }
}

impl AxcutAsset {
    /// SSOT audio file path for this clip asset: returns `camera_track.avatar_audio_path` when
    /// the clip's active camera source is an avatar with its own generated narration (cleanly
    /// replacing the clip's recorded mic audio), otherwise returns `original_path`.
    pub fn effective_audio_source_path(&self) -> &str {
        if let Some(ap) = self
            .camera_track
            .as_ref()
            .and_then(AxcutCameraTrack::active_override_audio_path)
        {
            return ap;
        }
        &self.original_path
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WordSource {
    Asr,
    User,
    Synth,
    /// Explicit opt-in for the next render. Old Synth words can already have
    /// embedded audio and must never implicitly request another paid render.
    Retake,
    /// Typed text that no playing take pronounces yet.
    Script,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutWord {
    pub id: String,
    /// ID of the original token when a trim or hold splits it. Boundaries
    /// between these pieces never introduce a space in the saved script.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fragment_of: Option<String>,
    pub segment_id: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<WordSource>,
    /// Pending camera intent for this word. None follows the visible camera
    /// on a new voice take. Explicit choices survive reflow and save/reopen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_requested: Option<bool>,
    /// An explicit "keep" also protects a deliberately silent word from bulk fill.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_voice: bool,
}

impl AxcutWord {
    pub(crate) fn continues(&self, left: &Self) -> bool {
        self.fragment_of.as_deref().is_some_and(|id| {
            id == left.fragment_of.as_deref().unwrap_or(&left.id)
                && self.segment_id == left.segment_id
                && (self.start_sec - left.end_sec).abs() < 1e-6
        })
    }

    pub(crate) fn append_text(&self, out: &mut String, previous: Option<&Self>) {
        if previous.is_some_and(|left| !self.continues(left)) {
            out.push(' ');
        }
        out.push_str(&self.text);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranscriptSegmentKind {
    Speech,
    Silence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutTranscriptSegment {
    pub id: String,
    pub kind: TranscriptSegmentKind,
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    #[serde(default)]
    pub word_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutTranscript {
    pub asset_id: String,
    pub language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_dsl_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_json_path: Option<String>,
    #[serde(default)]
    pub segments: Vec<AxcutTranscriptSegment>,
    #[serde(default)]
    pub words: Vec<AxcutWord>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RegionOrigin {
    System,
    Agent,
    #[default]
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutClipCropRegion {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl AxcutClipCropRegion {
    /// The document stores a normalized rectangle in unrotated source space.
    /// Rotate clockwise for the editor and undo that turn before saving.
    pub fn rotated(self, degrees: u16) -> Self {
        let w = self.width.clamp(0., 1.);
        let h = self.height.clamp(0., 1.);
        let x = self.x.clamp(0., 1. - w);
        let y = self.y.clamp(0., 1. - h);
        let right = (1. - w) - x;
        let bottom = (1. - h) - y;
        let (x, y, width, height) = match degrees % 360 {
            90 => (bottom, x, h, w),
            180 => (right, bottom, w, h),
            270 => (y, right, h, w),
            _ => (x, y, w, h),
        };
        Self { x, y, width, height }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InsertedSpeechMode {
    #[default]
    Voice,
    SubtitleOnly,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InsertedWebcamMode {
    #[default]
    HideWebcam,
    AnimatePip,
}

/// Metadata welded onto an atomic inserted-speech clip in the Main Clip Track.
/// Pure SSOT: whether the clip has a webcam stream is determined strictly by whether a
/// generated lip-sync video exists (`animated_webcam_path`). Displaying or hiding the
/// webcam is solely the layout layer's responsibility (`doc.layout_regions` / default preset).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InsertedSpeechMeta {
    pub text: String,
    pub provider: String,
    #[serde(default)]
    pub voice_id: String,
    #[serde(default)]
    pub mode: InsertedSpeechMode,
    #[serde(default)]
    pub webcam_mode: InsertedWebcamMode,
    #[serde(default)]
    pub parent_source_asset_id: String,
    #[serde(default)]
    pub split_source_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animated_webcam_path: Option<String>,
}

impl InsertedSpeechMeta {
    /// True iff a lip-synced webcam video was actually generated for this inserted clip.
    pub fn has_generated_webcam(&self) -> bool {
        self.animated_webcam_path
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutClip {
    pub id: String,
    pub asset_id: String,
    pub source_start_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_end_sec: Option<f64>,
    pub timeline_start_sec: f64,
    pub timeline_end_sec: f64,
    #[serde(default)]
    pub word_refs: Vec<String>,
    pub origin: RegionOrigin,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_region: Option<AxcutClipCropRegion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inserted_speech: Option<InsertedSpeechMeta>,
    /// Volume set on the curves of the card. Absent: everything plays as recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<crate::clip_sound::ClipSound>,
}

impl AxcutClip {
    pub fn resolved_source_end_sec(&self) -> f64 {
        self.source_end_sec.unwrap_or(self.source_start_sec)
    }

    pub fn is_synth_speech(&self) -> bool {
        self.inserted_speech.is_some()
    }

    /// Forced internal webcam layout override for an atomic inserted-speech clip (pure SSOT).
    /// - When NO webcam video was generated (`!has_generated_webcam()`), the clip has no camera
    ///   stream and compiles smoothly as `NoWebcam` without mutating `doc.layout_regions`.
    /// - When a webcam video WAS generated (`has_generated_webcam()`), the clip is **100%
    ///   layout-agnostic** (`None`): it lives on the SSOT like original footage, so the
    ///   document's layout layer (`webcamLayoutPreset` + `layout_regions`, including fullscreen
    ///   `camera-only`, `dual-frame`, `vertical-stack`, PiP, or `no-webcam`) overlays directly on top.
    pub fn forced_layout_preset(&self) -> Option<LayoutPreset> {
        let meta = self.inserted_speech.as_ref()?;
        if meta.has_generated_webcam() {
            None
        } else {
            Some(LayoutPreset::NoWebcam)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutGap {
    pub id: String,
    pub timeline_start_sec: f64,
    pub timeline_end_sec: f64,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutRange {
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutTrimRange {
    pub id: String,
    pub asset_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_id: Option<String>,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default)]
    pub reason: String,
    pub origin: RegionOrigin,
}

/// A deleted word belongs to one clip occurrence. Only the live transcript
/// is indexed, captioned and synthesized. All times here are source-local;
/// restoring never rewinds the rest of the project or embeds audio bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErasedNarration {
    pub clip_id: String,
    pub group_id: String,
    pub word: AxcutWord,
    /// End of the muted sound when a selection also covers the interval
    /// before the next word. The original word timing stays unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_end_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub takes: Vec<AxcutAudioTrack>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous_mutes: Vec<AxcutRange>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutTimeline {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub erased_narration: Vec<ErasedNarration>,
    #[serde(default)]
    pub clips: Vec<AxcutClip>,
    #[serde(default)]
    pub gaps: Vec<AxcutGap>,
    #[serde(default, alias = "skipRanges")]
    pub trim_ranges: Vec<AxcutTrimRange>,
    #[serde(default)]
    pub mute_ranges: Vec<AxcutRange>,
    #[serde(default)]
    pub speed_ranges: Vec<AxcutRange>,
    #[serde(default)]
    pub caption_ranges: Vec<AxcutRange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnnotationType {
    Text,
    Image,
    Figure,
    Blur,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Point2D {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Size2D {
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontWeightKind {
    Normal,
    #[default]
    Bold,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontStyleKind {
    #[default]
    Normal,
    Italic,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextDecorationKind {
    #[default]
    None,
    Underline,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextAlignKind {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextAnimationKind {
    None,
    Fade,
    Rise,
    Pop,
    SlideLeft,
    Typewriter,
    Pulse,
}

impl TextAnimationKind {
    /// The animations an annotation of this type can play, in the order the inspectors list them.
    /// The typewriter reveals letters, so only a text has it. A blur hides something: it may only
    /// fade, and the fade plays outside its range (see `SceneAnnotation::animation_at`).
    pub fn choices(kind: AnnotationType) -> &'static [TextAnimationKind] {
        use TextAnimationKind::*;
        match kind {
            AnnotationType::Text => &[None, Fade, Rise, Pop, SlideLeft, Typewriter, Pulse],
            AnnotationType::Image | AnnotationType::Figure => &[None, Fade, Rise, Pop, SlideLeft, Pulse],
            AnnotationType::Blur => &[None, Fade],
        }
    }

    /// The name used in the project file and in the scene.
    pub fn as_str(self) -> &'static str {
        match self {
            TextAnimationKind::None => "none",
            TextAnimationKind::Fade => "fade",
            TextAnimationKind::Rise => "rise",
            TextAnimationKind::Pop => "pop",
            TextAnimationKind::SlideLeft => "slide-left",
            TextAnimationKind::Typewriter => "typewriter",
            TextAnimationKind::Pulse => "pulse",
        }
    }
}

impl AnnotationStyle {
    /// The animation an annotation of this type plays: a choice left over from another type that
    /// this one does not offer counts as none.
    pub fn animation_for(&self, kind: AnnotationType) -> TextAnimationKind {
        self.text_animation
            .filter(|a| TextAnimationKind::choices(kind).contains(a))
            .unwrap_or(TextAnimationKind::None)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationStyle {
    #[serde(default = "default_white")]
    pub color: String,
    #[serde(default = "default_transparent")]
    pub background_color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_background_color: Option<String>,
    #[serde(
        default = "default_annotation_font_size",
        deserialize_with = "deserialize_clamped_annotation_font_size"
    )]
    pub font_size: f64,
    #[serde(default = "default_inter")]
    pub font_family: String,
    #[serde(default)]
    pub font_weight: FontWeightKind,
    #[serde(default)]
    pub font_style: FontStyleKind,
    #[serde(default)]
    pub text_decoration: TextDecorationKind,
    #[serde(default)]
    pub text_align: TextAlignKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_animation: Option<TextAnimationKind>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArrowDirection {
    Up,
    Down,
    Left,
    #[default]
    Right,
    UpRight,
    UpLeft,
    DownRight,
    DownLeft,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FigureData {
    #[serde(default)]
    pub arrow_direction: ArrowDirection,
    #[serde(default = "default_figure_color")]
    pub color: String,
    #[serde(default = "default_stroke_width")]
    pub stroke_width: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlurType {
    Blur,
    #[default]
    Mosaic,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlurShape {
    #[default]
    Rectangle,
    Oval,
    Freehand,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlurColor {
    #[default]
    White,
    Black,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlurData {
    #[serde(rename = "type", default)]
    pub kind: BlurType,
    #[serde(default)]
    pub shape: BlurShape,
    #[serde(default)]
    pub color: BlurColor,
    #[serde(default = "default_blur_intensity")]
    pub intensity: f64,
    #[serde(default = "default_blur_block_size")]
    pub block_size: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freehand_points: Option<Vec<Point2D>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutAnnotationRegion {
    pub id: String,
    pub start_ms: f64,
    pub end_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_start_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_end_sec: Option<f64>,
    #[serde(rename = "type")]
    pub kind: AnnotationType,
    #[serde(default)]
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    pub position: Point2D,
    pub size: Size2D,
    pub style: AnnotationStyle,
    pub z_index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotation_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub figure_data: Option<FigureData>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur_data: Option<BlurData>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoomFocus {
    pub cx: f64,
    pub cy: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ZoomFocusMode {
    Manual,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rotation3DPreset {
    /// Legacy `"iso"` transforms forward to `Left` at parse time (`schema/index.ts:527-528`).
    #[serde(alias = "iso")]
    Left,
    Right,
    Orbit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ZoomSource {
    Auto,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutZoomRegion {
    pub id: String,
    pub start_ms: f64,
    pub end_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_start_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_end_sec: Option<f64>,
    pub depth: u8,
    pub focus: ZoomFocus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_mode: Option<ZoomFocusMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_preset: Option<Rotation3DPreset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ZoomSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_cursor: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ShaderEffectParam {
    Number {
        name: String,
        #[serde(default)]
        label: String,
        default: f64,
        min: f64,
        max: f64,
    },
    Toggle {
        name: String,
        #[serde(default)]
        label: String,
        default: bool,
    },
    Color {
        name: String,
        #[serde(default)]
        label: String,
        default: String,
    },
    Point {
        name: String,
        #[serde(default)]
        label: String,
        default: Point2D,
    },
}

impl ShaderEffectParam {
    pub fn name(&self) -> &str {
        match self {
            Self::Number { name, .. }
            | Self::Toggle { name, .. }
            | Self::Color { name, .. }
            | Self::Point { name, .. } => name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ShaderEffectValue {
    Number(f64),
    Toggle(bool),
    Color(String),
    Point(Point2D),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShaderEffectNamedEase {
    Linear,
    Hold,
    EaseIn,
    EaseOut,
    EaseInOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ShaderSpringConfig {
    pub bounce: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ShaderEffectEase {
    Named(ShaderEffectNamedEase),
    Bezier([f64; 4]),
    Spring { spring: ShaderSpringConfig },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderEffectKeyframe {
    pub at_sec: f64,
    pub value: ShaderEffectValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<ShaderEffectEase>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderEffectImage {
    pub path: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShaderCostTier {
    Light,
    Medium,
    Heavy,
    VeryHeavy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderEffectCost {
    pub tier: ShaderCostTier,
    pub frame_reads: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutShaderEffect {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub contract: u32,
    pub code: String,
    #[serde(default)]
    pub params: Vec<ShaderEffectParam>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ShaderEffectImage>,
    #[serde(default = "default_agent_origin")]
    pub origin: RegionOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<ShaderEffectCost>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShaderEffectTarget {
    #[default]
    Image,
    Text,
    Both,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutShaderEffectRange {
    pub id: String,
    pub start_ms: f64,
    pub end_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_start_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_end_sec: Option<f64>,
    pub effect_id: String,
    #[serde(default)]
    pub values: HashMap<String, ShaderEffectValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animate: Option<HashMap<String, Vec<ShaderEffectKeyframe>>>,
    #[serde(default)]
    pub target: ShaderEffectTarget,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioTrackKind {
    Voiceover,
    #[default]
    Music,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxcutAudioTrack {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_id: Option<String>,
    pub start_ms: f64,
    pub end_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_start_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_end_sec: Option<f64>,
    pub asset_id: String,
    #[serde(default)]
    pub kind: AudioTrackKind,
    #[serde(default)]
    pub duration_sec: f64,
    #[serde(default)]
    pub offset_ms: u64,
    #[serde(default)]
    pub gain_db: f64,
    /// Volume keyframes, on top of `gain_db`, see `clip_sound::track_line`. Times are in
    /// the file, and keep counting past its end when it loops.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub level_keys: Vec<crate::clip_sound::LevelKey>,
    #[serde(rename = "loop", default)]
    pub loop_enabled: bool,
    /// Where each pass of a split loop starts over. The track itself starts later in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_start_sec: Option<f64>,
    #[serde(default)]
    pub fade_in_ms: u64,
    #[serde(default)]
    pub fade_out_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_overflow_ms: Option<u64>,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub origin: RegionOrigin,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutPreset {
    #[default]
    PictureInPicture,
    DualFrame,
    VerticalStack,
    CameraOnly,
    NoWebcam,
}

impl LayoutPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PictureInPicture => "picture-in-picture",
            Self::DualFrame => "dual-frame",
            Self::VerticalStack => "vertical-stack",
            Self::CameraOnly => "camera-only",
            Self::NoWebcam => "no-webcam",
        }
    }
}

/// Canonical PiP anchor position on the 3×3 perimeter grid (`legacyEditor.webcamAnchor` & `#1627`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CameraAnchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    Right,
    BottomLeft,
    Bottom,
    #[default]
    BottomRight,
}

impl CameraAnchor {
    /// The 4 first-class PiP corner positions exposed as layout tiles (`#1627`).
    pub const CORNERS: [CameraAnchor; 4] = [
        Self::BottomRight,
        Self::BottomLeft,
        Self::TopLeft,
        Self::TopRight,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::Top => "top",
            Self::TopRight => "top-right",
            Self::Left => "left",
            Self::Right => "right",
            Self::BottomLeft => "bottom-left",
            Self::Bottom => "bottom",
            Self::BottomRight => "bottom-right",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let norm = raw.trim().to_ascii_lowercase();
        match norm.as_str() {
            "top-left" | "topleft" | "tl" => Some(Self::TopLeft),
            "top" | "top-center" | "topcenter" => Some(Self::Top),
            "top-right" | "topright" | "tr" => Some(Self::TopRight),
            "left" | "middle-left" | "middleleft" => Some(Self::Left),
            "right" | "middle-right" | "middleright" => Some(Self::Right),
            "bottom-left" | "bottomleft" | "bl" => Some(Self::BottomLeft),
            "bottom" | "bottom-center" | "bottomcenter" => Some(Self::Bottom),
            "bottom-right" | "bottomright" | "br" => Some(Self::BottomRight),
            _ => None,
        }
    }

    pub fn fractions(self) -> (f32, f32) {
        match self {
            Self::TopLeft => (0.0, 0.0),
            Self::Top => (0.5, 0.0),
            Self::TopRight => (1.0, 0.0),
            Self::Left => (0.0, 0.5),
            Self::Right => (1.0, 0.5),
            Self::BottomLeft => (0.0, 1.0),
            Self::Bottom => (0.5, 1.0),
            Self::BottomRight => (1.0, 1.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceEnvelope {
    pub source_start_sec: f64,
    pub source_end_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyCameraMetadata {
    pub base_preset: LayoutPreset,
    pub envelopes: Vec<SourceEnvelope>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutRegion {
    pub id: String,
    pub start_ms: f64,
    pub end_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_start_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_end_sec: Option<f64>,
    pub preset: LayoutPreset,
    /// Optional per-segment PiP corner/edge anchor (`#1627`).
    /// `None` inherits `legacyEditor.webcamAnchor` for 100% v9 backwards compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pip_anchor: Option<CameraAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_camera: Option<LegacyCameraMetadata>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub follows_default: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Note: `AxcutAudioTrack::loop_enabled` maps to `"loop"` in JSON; serde rename below handles it.
/// Let's verify via an explicit test or rename. Wait — Rust `loop` is a keyword, so use `r#loop` or `#[serde(rename = "loop")]`.
/// Because `#[serde(rename_all = "camelCase")]` was on `AxcutAudioTrack` above, we must make sure `"loop"` is used!
/// Let's provide a helper / check: actually let's fix `loop_enabled` right below with a clean wrapper or `#[serde(rename = "loop")]`?
/// Wait: we can't apply an attribute twice if we already wrote `loop_enabled` without `rename = "loop"`. Let's check!
/// Indeed! Let's fix `loop_enabled` in `AxcutAudioTrack` immediately or keep `#[serde(rename = "loop")]` before finishing this file!
fn default_unknown() -> String {
    "unknown".to_owned()
}
fn default_true() -> bool {
    true
}
fn default_white() -> String {
    "#ffffff".to_owned()
}
fn default_transparent() -> String {
    "transparent".to_owned()
}
fn default_annotation_font_size() -> f64 {
    32.0
}
fn default_inter() -> String {
    "Inter".to_owned()
}
fn default_figure_color() -> String {
    "#34B27B".to_owned()
}
fn default_stroke_width() -> f64 {
    4.0
}
fn default_blur_intensity() -> f64 {
    12.0
}
fn default_blur_block_size() -> f64 {
    12.0
}
fn default_agent_origin() -> RegionOrigin {
    RegionOrigin::Agent
}

fn deserialize_clamped_annotation_font_size<'de, D>(deserializer: D) -> Result<f64, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = f64::deserialize(deserializer)?;
    Ok(raw.clamp(ANNOTATION_FONT_SIZE_MIN, ANNOTATION_FONT_SIZE_MAX))
}

/// Construct an empty v9 `AxcutDocument` matching `createEmptyDocument` in TS.
pub fn create_empty_document(
    project_id: impl Into<String>,
    title: impl Into<String>,
    created_at: impl Into<String>,
) -> AxcutDocument {
    let created = created_at.into();
    AxcutDocument {
        schema_version: AXCUT_SCHEMA_VERSION,
        project: AxcutProject {
            id: project_id.into(),
            title: title.into(),
            created_at: created.clone(),
            updated_at: created,
            primary_asset_id: None,
            vocabulary: None,
        },
        assets: Vec::new(),
        transcript: None,
        transcripts: Vec::new(),
        timeline: AxcutTimeline::default(),
        annotations: Vec::new(),
        zoom_ranges: Vec::new(),
        shader_effects: None,
        shader_effect_ranges: None,
        audio_tracks: Vec::new(),
        layout_regions: None,
        legacy_editor: None,
        original_narration: None,
        voice_spans: BTreeMap::new(),
        spoken_voices: BTreeMap::new(),
        markers: Vec::new(),
        color_lut: None,
    }
}

/// Validate a parsed `AxcutDocument` against the schema invariants in `src/lib/ai-edition/schema/index.ts`.
pub fn validate_document(doc: &AxcutDocument) -> Result<()> {
    if doc.schema_version != AXCUT_SCHEMA_VERSION {
        bail!(
            "unsupported schemaVersion {}: expected {}",
            doc.schema_version,
            AXCUT_SCHEMA_VERSION
        );
    }
    if doc.project.id.is_empty() || doc.project.title.is_empty() {
        bail!("project.id and project.title must be non-empty");
    }
    for asset in &doc.assets {
        if asset.id.is_empty() || asset.label.is_empty() || asset.original_path.is_empty() {
            bail!("asset fields id, label, and originalPath must be non-empty");
        }
        if let Some(dur) = asset.duration_sec {
            if dur < 0.0 || !dur.is_finite() {
                bail!("asset {} has invalid durationSec", asset.id);
            }
        }
        if let Some(cam) = &asset.camera_track {
            if cam.source_path.is_empty() || cam.start_ms < 0.0
                || cam.narration_camera.as_ref().is_some_and(|layer| !layer.valid())
            {
                bail!("asset {} has invalid cameraTrack", asset.id);
            }
        }
    }
    for clip in &doc.timeline.clips {
        if clip.id.is_empty() || clip.asset_id.is_empty() {
            bail!("clip id and assetId must be non-empty");
        }
        if clip.source_start_sec < 0.0 || clip.timeline_start_sec < 0.0 {
            bail!("clip {} has negative start timestamp", clip.id);
        }
        if clip.timeline_end_sec < clip.timeline_start_sec {
            bail!("clip {} timelineEndSec < timelineStartSec", clip.id);
        }
        if let Some(src_end) = clip.source_end_sec {
            if src_end < clip.source_start_sec {
                bail!("clip {} sourceEndSec < sourceStartSec", clip.id);
            }
        }
        if let Some(rot) = clip.rotation {
            if rot != 180 {
                bail!("clip {} rotation must be 180 when present", clip.id);
            }
        }
    }
    for trim in &doc.timeline.trim_ranges {
        if trim.start_sec < 0.0 || trim.end_sec < trim.start_sec {
            bail!("trim {} has invalid range", trim.id);
        }
    }
    for zoom in &doc.zoom_ranges {
        if zoom.start_ms < 0.0 || zoom.end_ms < zoom.start_ms {
            bail!("zoom {} has invalid ms range", zoom.id);
        }
        if !(1..=6).contains(&zoom.depth) {
            bail!("zoom {} depth {} out of range 1..=6", zoom.id, zoom.depth);
        }
        if !(0.0..=1.0).contains(&zoom.focus.cx) || !(0.0..=1.0).contains(&zoom.focus.cy) {
            bail!("zoom {} focus out of range 0..=1", zoom.id);
        }
    }
    for ann in &doc.annotations {
        if ann.start_ms < 0.0 || ann.end_ms < ann.start_ms {
            bail!("annotation {} has invalid ms range", ann.id);
        }
        if ann.size.width <= 0.0 || ann.size.height <= 0.0 {
            bail!("annotation {} size must be positive", ann.id);
        }
        if ann.kind == AnnotationType::Blur && (ann.position.x < 0.0 || ann.position.y < 0.0) {
            bail!("annotation {} position must be >= 0", ann.id);
        }
        if ann.position.x > 100.0 || ann.position.y > 100.0 {
            bail!("annotation {} position must be <= 100", ann.id);
        }
    }
    if let Some(effects) = &doc.shader_effects {
        for fx in effects {
            if fx.id.is_empty() || fx.name.is_empty() || fx.code.is_empty() {
                bail!("shader effect fields id, name, code must be non-empty");
            }
            let mut names = HashSet::new();
            for param in &fx.params {
                if !names.insert(param.name().to_owned()) {
                    bail!(
                        "shader effect {} declares duplicate parameter {:?}",
                        fx.id,
                        param.name()
                    );
                }
                if let ShaderEffectParam::Number {
                    name,
                    default,
                    min,
                    max,
                    ..
                } = param
                {
                    if !(min <= default && default <= max) {
                        bail!("shader effect {} parameter {}: min <= default <= max violated", fx.id, name);
                    }
                }
            }
        }
    }
    if let Some(layouts) = &doc.layout_regions {
        for lr in layouts {
            if lr.start_ms < 0.0 || lr.end_ms < lr.start_ms {
                bail!("layout region {} has invalid ms range", lr.id);
            }
        }
    }
    for tr in doc.transcripts.iter().chain(doc.transcript.iter()) {
        for w in &tr.words {
            if w.start_sec < 0.0 || w.end_sec < w.start_sec {
                bail!("word {} has invalid range", w.id);
            }
        }
        for seg in &tr.segments {
            if seg.start_sec < 0.0 || seg.end_sec < seg.start_sec {
                bail!("segment {} has invalid range", seg.id);
            }
        }
    }
    Ok(())
}

/// Parse an already-current v9 JSON document string without running migrations.
pub fn ensure_document(json_str: &str) -> Result<AxcutDocument> {
    let doc: AxcutDocument =
        serde_json::from_str(json_str).context("failed to parse AxcutDocument JSON")?;
    validate_document(&doc)?;
    Ok(doc)
}

/// Whether raw JSON looks like an `AxcutDocument` (`schemaVersion` + `timeline`)
/// rather than a legacy v2 `{ version, media, editor }` project.
pub fn is_axcut_document_value(raw: &Value) -> bool {
    raw.as_object()
        .is_some_and(|obj| obj.contains_key("schemaVersion") && obj.contains_key("timeline"))
}

// ---------------------------------------------------------------------------
// Forward-only schema migrations: v3 -> v4 -> v5 -> v6 -> v7 -> v8 -> v9
// ---------------------------------------------------------------------------

/// `v3 -> v4`: move root-level `cameraTrack` onto the primary asset.
pub fn upgrade_v3_to_v4(raw: Value) -> Value {
    let Some(mut obj) = raw.as_object().cloned() else {
        return raw;
    };
    if obj.get("schemaVersion").and_then(Value::as_u64) != Some(3) {
        return Value::Object(obj);
    }

    let legacy_cam = obj.remove("cameraTrack").unwrap_or(Value::Null);
    let primary_id = obj
        .get("project")
        .and_then(Value::as_object)
        .and_then(|p| p.get("primaryAssetId"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    if let Some(Value::Array(assets)) = obj.get_mut("assets") {
        let fallback_id = assets
            .first()
            .and_then(Value::as_object)
            .and_then(|a| a.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let target_id = primary_id.or(fallback_id);

        if !legacy_cam.is_null() {
            if let Some(target) = target_id {
                for asset in assets.iter_mut() {
                    if let Some(aobj) = asset.as_object_mut() {
                        let is_target = aobj.get("id").and_then(Value::as_str) == Some(target.as_str());
                        let has_cam = aobj
                            .get("cameraTrack")
                            .is_some_and(|v| !v.is_null());
                        if is_target && !has_cam {
                            aobj.insert("cameraTrack".to_owned(), legacy_cam.clone());
                        }
                    }
                }
            }
        }
    }
    obj.insert("schemaVersion".to_owned(), Value::from(4));
    Value::Object(obj)
}

fn clips_from_raw(obj: &Map<String, Value>) -> Vec<ClipAnchorSpan> {
    let Some(clips) = obj
        .get("timeline")
        .and_then(Value::as_object)
        .and_then(|t| t.get("clips"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    clips
        .iter()
        .filter_map(|v| {
            let c = v.as_object()?;
            Some(ClipAnchorSpan {
                id: c.get("id")?.as_str()?.to_owned(),
                asset_id: c.get("assetId").and_then(Value::as_str).unwrap_or("").to_owned(),
                source_start_sec: c.get("sourceStartSec")?.as_f64()?,
                source_end_sec: c.get("sourceEndSec").and_then(Value::as_f64),
                timeline_start_sec: c.get("timelineStartSec")?.as_f64()?,
                timeline_end_sec: c.get("timelineEndSec")?.as_f64()?,
            })
        })
        .collect()
}

/// `v4 -> v5`: anchor RAW-ms modifiers (`zoomRanges`, `annotations`,
/// `legacyEditor.speedRegions`, `legacyEditor.cameraFullscreenRegions`) onto clips.
pub fn upgrade_v4_to_v5(raw: Value) -> Value {
    let Some(mut obj) = raw.as_object().cloned() else {
        return raw;
    };
    if obj.get("schemaVersion").and_then(Value::as_u64) != Some(4) {
        return Value::Object(obj);
    }

    let clips = clips_from_raw(&obj);
    let mut seq = 0usize;
    let mut next_id = |prefix: &str| {
        seq += 1;
        format!("{prefix}_mig_{seq}")
    };

    if !clips.is_empty() {
        if let Some(Value::Array(zooms)) = obj.get("zoomRanges").cloned() {
            let anchored = anchor_json_regions_with_derived_ms(zooms, &clips, &mut || next_id("zoom"));
            obj.insert("zoomRanges".to_owned(), Value::Array(anchored));
        }
        if let Some(Value::Array(anns)) = obj.get("annotations").cloned() {
            let anchored = anchor_json_regions_with_derived_ms(anns, &clips, &mut || next_id("ann"));
            obj.insert("annotations".to_owned(), Value::Array(anchored));
        }
        if let Some(Value::Object(mut legacy)) = obj.get("legacyEditor").cloned() {
            if let Some(Value::Array(speeds)) = legacy.get("speedRegions").cloned() {
                let anchored =
                    anchor_json_regions_with_derived_ms(speeds, &clips, &mut || next_id("speed"));
                legacy.insert("speedRegions".to_owned(), Value::Array(anchored));
            }
            if let Some(Value::Array(cam_full)) = legacy.get("cameraFullscreenRegions").cloned() {
                let anchored = anchor_json_regions_with_derived_ms(
                    cam_full,
                    &clips,
                    &mut || next_id("camfull"),
                );
                legacy.insert("cameraFullscreenRegions".to_owned(), Value::Array(anchored));
            }
            obj.insert("legacyEditor".to_owned(), Value::Object(legacy));
        }
    }

    obj.insert("schemaVersion".to_owned(), Value::from(5));
    Value::Object(obj)
}

fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let next = a % b;
        a = b;
        b = next;
    }
    a.max(1)
}

fn at_least_even(value: f64) -> u32 {
    let rounded = value.round().max(0.0) as u32;
    (rounded / 2 * 2).max(2)
}

fn largest_clip_dims(obj: &Map<String, Value>) -> Option<(u32, u32)> {
    let clips = obj
        .get("timeline")
        .and_then(Value::as_object)
        .and_then(|t| t.get("clips"))
        .and_then(Value::as_array)?;
    let assets = obj.get("assets").and_then(Value::as_array)?;
    let mut asset_map = HashMap::new();
    for a in assets {
        if let Some(aobj) = a.as_object() {
            if let Some(id) = aobj.get("id").and_then(Value::as_str) {
                asset_map.insert(id, aobj);
            }
        }
    }
    let mut best: Option<(u32, u32)> = None;
    let mut best_area = 0u64;
    for clip in clips {
        let Some(cobj) = clip.as_object() else { continue };
        let Some(asset_id) = cobj.get("assetId").and_then(Value::as_str) else { continue };
        let Some(asset) = asset_map.get(asset_id) else { continue };
        let Some(video) = asset.get("video").and_then(Value::as_object) else { continue };
        let raw_w = video.get("width").and_then(Value::as_f64).unwrap_or(0.0);
        let raw_h = video.get("height").and_then(Value::as_f64).unwrap_or(0.0);
        if raw_w <= 0.0 || raw_h <= 0.0 {
            continue;
        }
        let crop = cobj.get("cropRegion").and_then(Value::as_object);
        let crop_w = crop
            .and_then(|c| c.get("width"))
            .and_then(Value::as_f64)
            .filter(|&w| w > 0.0)
            .unwrap_or(1.0);
        let crop_h = crop
            .and_then(|c| c.get("height"))
            .and_then(Value::as_f64)
            .filter(|&h| h > 0.0)
            .unwrap_or(1.0);
        let w = at_least_even(raw_w * crop_w);
        let h = at_least_even(raw_h * crop_h);
        let area = u64::from(w) * u64::from(h);
        if area > best_area {
            best_area = area;
            best = Some((w, h));
        }
    }
    best
}

/// `v5 -> v6`: opportunistically replace `"native"` `aspectRatio` with a concrete `"W:H"` token.
pub fn upgrade_v5_to_v6(raw: Value) -> Value {
    let Some(mut obj) = raw.as_object().cloned() else {
        return raw;
    };
    if obj.get("schemaVersion").and_then(Value::as_u64) != Some(5) {
        return Value::Object(obj);
    }

    if let Some(Value::Object(mut legacy)) = obj.get("legacyEditor").cloned() {
        if legacy.get("aspectRatio").and_then(Value::as_str) == Some("native") {
            if let Some((w, h)) = largest_clip_dims(&obj) {
                let d = gcd_u32(w, h);
                legacy.insert(
                    "aspectRatio".to_owned(),
                    Value::String(format!("{}:{}", w / d, h / d)),
                );
                obj.insert("legacyEditor".to_owned(), Value::Object(legacy));
            }
        }
    }

    obj.insert("schemaVersion".to_owned(), Value::from(6));
    Value::Object(obj)
}

/// `v6 -> v7`: anchor `timeline.trimRanges` to individual clips (`clipId`).
pub fn upgrade_v6_to_v7(raw: Value) -> Value {
    let Some(mut obj) = raw.as_object().cloned() else {
        return raw;
    };
    if obj.get("schemaVersion").and_then(Value::as_u64) != Some(6) {
        return Value::Object(obj);
    }

    let clips = clips_from_raw(&obj);
    if !clips.is_empty() {
        if let Some(Value::Object(mut timeline)) = obj.get("timeline").cloned() {
            if let Some(Value::Array(trims)) = timeline.get("trimRanges").cloned() {
                let mut seq = 0usize;
                let mut anchored = Vec::with_capacity(trims.len());
                for entry in trims {
                    let Some(trim_obj) = entry.as_object() else {
                        anchored.push(entry);
                        continue;
                    };
                    if trim_obj.get("clipId").is_some_and(|v| v.is_string()) {
                        anchored.push(entry);
                        continue;
                    }
                    let Some(asset_id) = trim_obj.get("assetId").and_then(Value::as_str) else {
                        anchored.push(entry);
                        continue;
                    };
                    let Some(s0) = trim_obj.get("startSec").and_then(Value::as_f64) else {
                        anchored.push(entry);
                        continue;
                    };
                    let Some(e0) = trim_obj.get("endSec").and_then(Value::as_f64) else {
                        anchored.push(entry);
                        continue;
                    };
                    let lo = s0.min(e0);
                    let hi = s0.max(e0);

                    let mut frags = Vec::new();
                    for clip in &clips {
                        if clip.asset_id != asset_id {
                            continue;
                        }
                        let clip_end = clip.source_end_sec.unwrap_or(clip.source_start_sec);
                        if clip_end <= clip.source_start_sec {
                            continue;
                        }
                        let start_sec = lo.max(clip.source_start_sec);
                        let end_sec = hi.min(clip_end);
                        if end_sec > start_sec {
                            let mut frag = trim_obj.clone();
                            frag.insert("clipId".to_owned(), Value::String(clip.id.clone()));
                            frag.insert("startSec".to_owned(), Value::from(start_sec));
                            frag.insert("endSec".to_owned(), Value::from(end_sec));
                            frags.push(frag);
                        }
                    }

                    if frags.is_empty() {
                        anchored.push(entry);
                    } else {
                        for (idx, mut frag) in frags.into_iter().enumerate() {
                            if idx > 0 {
                                seq += 1;
                                frag.insert("id".to_owned(), Value::String(format!("trim_mig_{seq}")));
                            }
                            anchored.push(Value::Object(frag));
                        }
                    }
                }
                timeline.insert("trimRanges".to_owned(), Value::Array(anchored));
                obj.insert("timeline".to_owned(), Value::Object(timeline));
            }
        }
    }

    obj.insert("schemaVersion".to_owned(), Value::from(7));
    Value::Object(obj)
}

/// `v7 -> v8`: pin missing `legacyEditor.aspectRatio` to `"16:9"` before `"auto"` became default.
pub fn upgrade_v7_to_v8(raw: Value) -> Value {
    let Some(mut obj) = raw.as_object().cloned() else {
        return raw;
    };
    if obj.get("schemaVersion").and_then(Value::as_u64) != Some(7) {
        return Value::Object(obj);
    }

    let has_ratio = obj
        .get("legacyEditor")
        .and_then(Value::as_object)
        .and_then(|l| l.get("aspectRatio"))
        .is_some_and(|v| !v.is_null());

    if !has_ratio {
        let mut legacy = obj
            .get("legacyEditor")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        legacy.insert("aspectRatio".to_owned(), Value::String("16:9".to_owned()));
        obj.insert("legacyEditor".to_owned(), Value::Object(legacy));
    }

    obj.insert("schemaVersion".to_owned(), Value::from(8));
    Value::Object(obj)
}

fn lift_zoom_click_impact(raw: Value) -> Value {
    let Some(mut obj) = raw.as_object().cloned() else {
        return raw;
    };
    let has_click_impact = obj
        .get("zoomRanges")
        .and_then(Value::as_array)
        .is_some_and(|zs| {
            zs.iter()
                .any(|z| z.get("clickImpact").and_then(Value::as_bool) == Some(true))
        });
    if !has_click_impact {
        return Value::Object(obj);
    }
    let already_set = obj
        .get("legacyEditor")
        .and_then(Value::as_object)
        .and_then(|l| l.get("cursorClickImpact"))
        .is_some_and(Value::is_boolean);
    if already_set {
        return Value::Object(obj);
    }
    let mut legacy = obj
        .get("legacyEditor")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    legacy.insert("cursorClickImpact".to_owned(), Value::Bool(true));
    obj.insert("legacyEditor".to_owned(), Value::Object(legacy));
    Value::Object(obj)
}

fn drop_audio_anchored_trims(raw: Value) -> Value {
    let Some(mut obj) = raw.as_object().cloned() else {
        return raw;
    };
    let mut audio_ids = HashSet::new();
    if let Some(assets) = obj.get("assets").and_then(Value::as_array) {
        for a in assets {
            if let Some(aobj) = a.as_object() {
                if aobj.get("kind").and_then(Value::as_str) == Some("audio") {
                    if let Some(id) = aobj.get("id").and_then(Value::as_str) {
                        audio_ids.insert(id.to_owned());
                    }
                }
            }
        }
    }
    if audio_ids.is_empty() {
        return Value::Object(obj);
    }
    if let Some(Value::Object(mut timeline)) = obj.get("timeline").cloned() {
        if let Some(Value::Array(trims)) = timeline.get("trimRanges").cloned() {
            let kept: Vec<Value> = trims
                .into_iter()
                .filter(|t| {
                    let aid = t.get("assetId").and_then(Value::as_str);
                    !aid.is_some_and(|id| audio_ids.contains(id))
                })
                .collect();
            timeline.insert("trimRanges".to_owned(), Value::Array(kept));
            obj.insert("timeline".to_owned(), Value::Object(timeline));
        }
    }
    Value::Object(obj)
}

fn raise_inverted_transcript_ends(raw: Value) -> Value {
    let Some(mut obj) = raw.as_object().cloned() else {
        return raw;
    };
    fn repair_spans(val: &mut Value) -> bool {
        let Some(arr) = val.as_array_mut() else {
            return false;
        };
        let mut changed = false;
        for item in arr.iter_mut() {
            let Some(m) = item.as_object_mut() else { continue };
            let (Some(s), Some(e)) = (
                m.get("startSec").and_then(Value::as_f64),
                m.get("endSec").and_then(Value::as_f64),
            ) else {
                continue;
            };
            if e < s {
                m.insert("endSec".to_owned(), Value::from(s));
                changed = true;
            }
        }
        changed
    }
    fn repair_transcript(val: &mut Value) {
        if let Some(t) = val.as_object_mut() {
            if let Some(segs) = t.get_mut("segments") {
                repair_spans(segs);
            }
            if let Some(words) = t.get_mut("words") {
                repair_spans(words);
            }
        }
    }
    if let Some(tr) = obj.get_mut("transcript") {
        repair_transcript(tr);
    }
    if let Some(Value::Array(trs)) = obj.get_mut("transcripts") {
        for tr in trs.iter_mut() {
            repair_transcript(tr);
        }
    }
    Value::Object(obj)
}

fn read_follow_cursor_as_auto_orbit(raw: Value) -> Value {
    let Some(mut obj) = raw.as_object().cloned() else {
        return raw;
    };
    if let Some(Value::Array(zooms)) = obj.get_mut("zoomRanges") {
        for entry in zooms.iter_mut() {
            if let Some(z) = entry.as_object_mut() {
                if z.get("rotationPreset").and_then(Value::as_str) == Some("follow-cursor") {
                    z.insert("rotationPreset".to_owned(), Value::String("orbit".to_owned()));
                    z.insert("focusMode".to_owned(), Value::String("auto".to_owned()));
                }
            }
        }
    }
    Value::Object(obj)
}

/// `v8 -> v9`: convert `legacyEditor.cameraFullscreenRegions` into continuous `layoutRegions`
/// and strip the retired mutable collection.
pub fn upgrade_v8_to_v9(raw: Value) -> Value {
    let Some(mut obj) = raw.as_object().cloned() else {
        return raw;
    };
    if obj.get("schemaVersion").and_then(Value::as_u64) != Some(8) {
        return Value::Object(obj);
    }

    let clips = clips_from_raw(&obj);
    if clips.is_empty() && !obj.get("timeline").and_then(|t| t.get("clips")).is_some_and(Value::is_array)
    {
        obj.insert("schemaVersion".to_owned(), Value::from(9));
        return Value::Object(obj);
    }

    let mut legacy_obj = obj
        .get("legacyEditor")
        .and_then(Value::as_object)
        .cloned();

    let cam_regions = legacy_obj
        .as_mut()
        .and_then(|l| l.remove("cameraFullscreenRegions"))
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();

    let base_preset = legacy_obj
        .as_ref()
        .and_then(|l| l.get("webcamLayoutPreset"))
        .and_then(Value::as_str)
        .unwrap_or("picture-in-picture")
        .to_owned();

    let existing_layouts_present = obj
        .get("layoutRegions")
        .and_then(Value::as_array)
        .is_some();

    if !cam_regions.is_empty() && !existing_layouts_present {
        let materialized = materialize_v9_layouts_from_camera(&clips, &cam_regions, &base_preset);
        obj.insert("layoutRegions".to_owned(), Value::Array(materialized));
    }

    if let Some(ref mut l) = legacy_obj {
        if existing_layouts_present && l.get("aspectRatio").is_none_or(|v| v.is_null()) {
            l.insert("aspectRatio".to_owned(), Value::String("16:9".to_owned()));
        }
        obj.insert("legacyEditor".to_owned(), Value::Object(l.clone()));
    }

    obj.insert("schemaVersion".to_owned(), Value::from(9));
    Value::Object(obj)
}

fn materialize_v9_layouts_from_camera(
    clips: &[ClipAnchorSpan],
    cam_regions: &[Value],
    base_preset: &str,
) -> Vec<Value> {
    const EPS_MS: f64 = 1.0;
    let mut out = Vec::new();
    for clip in clips {
        let clip_end_src = clip.source_end_sec.unwrap_or(clip.source_start_sec);
        let start_ms = clip.timeline_start_sec * 1000.0;
        let end_ms = (clip.timeline_start_sec + (clip_end_src - clip.source_start_sec)) * 1000.0;
        if end_ms <= start_ms {
            continue;
        }
        let mut envelopes = Vec::new();
        for item in cam_regions {
            let Some(m) = item.as_object() else { continue };
            if let Some(cid) = m.get("clipId").and_then(Value::as_str) {
                if cid != clip.id {
                    continue;
                }
            }
            let span_ms = match (
                m.get("sourceStartSec").and_then(Value::as_f64),
                m.get("sourceEndSec").and_then(Value::as_f64),
                m.get("clipId").and_then(Value::as_str),
            ) {
                (Some(ss), Some(se), Some(cid)) if cid == clip.id => Some((
                    (clip.timeline_start_sec + (ss - clip.source_start_sec)) * 1000.0,
                    (clip.timeline_start_sec + (se - clip.source_start_sec)) * 1000.0,
                )),
                _ => match (
                    m.get("startMs").and_then(Value::as_f64),
                    m.get("endMs").and_then(Value::as_f64),
                ) {
                    (Some(s), Some(e)) => Some((s, e)),
                    _ => None,
                },
            };
            if let Some((s, e)) = span_ms {
                let a = start_ms.max(s);
                let b = end_ms.min(e);
                if b > a {
                    envelopes.push((
                        clip.source_start_sec + (a - start_ms) / 1000.0,
                        clip.source_start_sec + (b - start_ms) / 1000.0,
                    ));
                }
            }
        }

        let mut boundaries = vec![start_ms, end_ms];
        for (ss, se) in &envelopes {
            boundaries.push(start_ms + (ss - clip.source_start_sec) * 1000.0);
            boundaries.push(start_ms + (se - clip.source_start_sec) * 1000.0);
        }
        boundaries.sort_by(f64::total_cmp);
        boundaries.dedup_by(|a, b| (*a - *b).abs() < 1e-6);

        let env_json: Vec<Value> = envelopes
            .iter()
            .map(|(ss, se)| {
                serde_json::json!({
                    "sourceStartSec": ss,
                    "sourceEndSec": se,
                })
            })
            .collect();

        for win in boundaries.windows(2) {
            let (a, b) = (win[0], win[1]);
            if b - a < EPS_MS {
                continue;
            }
            let src_start = clip.source_start_sec + (a - start_ms) / 1000.0;
            let src_end = clip.source_start_sec + (b - start_ms) / 1000.0;
            let is_cam = envelopes
                .iter()
                .any(|(ss, se)| *ss <= src_start + 1e-9 && *se >= src_end - 1e-9);
            let mut row = serde_json::json!({
                "id": format!("layout_{}_{}", clip.id, a as i64),
                "clipId": clip.id,
                "sourceStartSec": src_start,
                "sourceEndSec": src_end,
                "startMs": a,
                "endMs": b,
                "preset": if is_cam { "camera-only" } else { base_preset },
            });
            if is_cam {
                if let Some(m) = row.as_object_mut() {
                    m.insert(
                        "legacyCamera".to_owned(),
                        serde_json::json!({
                            "basePreset": base_preset,
                            "envelopes": env_json,
                        }),
                    );
                }
            }
            out.push(row);
        }
    }
    out
}

/// Run the full forward-only migration chain `v3 -> ... -> v9` on an untrusted JSON value.
pub fn migrate_raw_document_to_current(raw: Value) -> Value {
    let v4 = upgrade_v3_to_v4(raw);
    let v5 = upgrade_v4_to_v5(v4);
    let v6 = upgrade_v5_to_v6(v5);
    let v7 = upgrade_v6_to_v7(v6);
    let v8 = upgrade_v7_to_v8(v7);
    let v8 = lift_zoom_click_impact(v8);
    let v8 = drop_audio_anchored_trims(v8);
    let v8 = raise_inverted_transcript_ends(v8);
    let v8 = read_follow_cursor_as_auto_orbit(v8);
    upgrade_v8_to_v9(v8)
}

/// Fold legacy project-wide `audioGainDb` / `outputGainDb` (from before per-clip level
/// lines replaced the global Output level slider) into clip level lines and independent
/// music track gains, then strip the legacy keys so the gain is visible, editable, and
/// never applied twice.
fn fold_legacy_audio_gain(doc: &mut AxcutDocument) {
    let raw_db = {
        let Some(obj) = doc.legacy_editor.as_mut().and_then(Value::as_object_mut) else {
            return;
        };
        let audio = obj.remove("audioGainDb").and_then(|v| v.as_f64());
        let output = obj.remove("outputGainDb").and_then(|v| v.as_f64());
        audio.or(output)
    };
    let Some(raw_db) = raw_db.filter(|v| v.is_finite()) else {
        return;
    };
    let db = raw_db.clamp(-12.0, 12.0);
    if db.abs() < 1e-6 {
        return;
    }
    let factor = 10_f64.powf(db / 40.0);
    let shift_line = |line: &mut crate::clip_sound::LevelLine| {
        line.level = (line.level * factor).clamp(0.0, 1.0);
        for key in &mut line.keys {
            key.level = (key.level * factor).clamp(0.0, 1.0);
        }
    };
    let has_clips = !doc.timeline.clips.is_empty();
    for clip in &mut doc.timeline.clips {
        let take_apart = doc
            .assets
            .iter()
            .find(|a| a.id == clip.asset_id)
            .and_then(|a| crate::take_sounds::apart(a.effective_audio_source_path().as_ref()));
        let has_system = matches!(take_apart, Some([_, Some(_)]))
            || clip
                .sound
                .as_ref()
                .is_some_and(|s| s.apart || !s.others.is_neutral());
        let mut sound = clip.sound.clone().unwrap_or_default();
        shift_line(&mut sound.voice);
        if has_system {
            shift_line(&mut sound.others);
            if take_apart.is_some() {
                sound.apart = true;
            }
        }
        clip.sound = sound.stored();
    }
    for track in &mut doc.audio_tracks {
        // Voiceover tracks already follow the clips' voice curve when clips exist;
        // shifting them as well would double-apply the legacy gain.
        if track.kind == AudioTrackKind::Music || !has_clips {
            track.gain_db = (track.gain_db + db).clamp(-60.0, 12.0);
        }
    }
}

/// Parse an `.openscreen` document file at any supported `schemaVersion` (`v3..v9`),
/// upgrading forward to v9 and validating all invariants.
pub fn parse_document_file(raw_json: &str) -> Result<AxcutDocument> {
    let raw: Value = serde_json::from_str(raw_json).context("invalid JSON in document file")?;
    if !is_axcut_document_value(&raw) {
        bail!("input JSON is not an AxcutDocument (missing schemaVersion or timeline)");
    }
    let upgraded = migrate_raw_document_to_current(raw);
    let mut doc: AxcutDocument =
        serde_json::from_value(upgraded).context("migrated document failed v9 deserialization")?;
    fold_legacy_audio_gain(&mut doc);
    // OpenScreen 2 left the source out of every word the transcriber heard.
    for word in doc.transcripts.iter_mut().chain(&mut doc.transcript).flat_map(|t| &mut t.words) {
        word.source.get_or_insert(WordSource::Asr);
    }
    validate_document(&doc)?;
    Ok(doc)
}

/// Legacy OpenScreen v2 project envelope (`PROJECT_VERSION = 2`) for import into v9.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyV2ProjectData {
    pub version: u32,
    #[serde(default)]
    pub video_path: Option<String>,
    #[serde(default)]
    pub media: Option<LegacyV2Media>,
    #[serde(default)]
    pub editor: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyV2Media {
    #[serde(default)]
    pub screen_video_path: Option<String>,
    #[serde(default)]
    pub webcam_video_path: Option<String>,
    #[serde(default)]
    pub webcam_offset_ms: Option<f64>,
}

/// Migrate a legacy v2 `EditorProjectData` JSON into a validated v9 `AxcutDocument`.
/// Mirrors `migrateProjectDataToAxcutDocument` in `src/lib/ai-edition/document/migrate.ts`.
pub fn migrate_v2_project_to_axcut_document(
    raw_json: &str,
    project_id: &str,
    title: &str,
    created_at: &str,
) -> Result<AxcutDocument> {
    let v2: LegacyV2ProjectData =
        serde_json::from_str(raw_json).context("invalid legacy v2 project JSON")?;
    if v2.version != 2 {
        bail!("expected legacy v2 project (version == 2), got {}", v2.version);
    }

    let screen_path = v2
        .media
        .as_ref()
        .and_then(|m| m.screen_video_path.as_deref())
        .filter(|s| !s.is_empty())
        .or_else(|| v2.video_path.as_deref().filter(|s| !s.is_empty()))
        .map(str::to_owned);

    let mut assets = Vec::new();
    let mut clips = Vec::new();
    let mut trim_ranges = Vec::new();
    let mut primary_asset_id = None;

    if let Some(screen) = screen_path {
        let asset_id = "asset_1".to_owned();
        let clip_id = "clip_1".to_owned();
        primary_asset_id = Some(asset_id.clone());
        let label = screen
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("Recording")
            .to_owned();
        let camera_track = v2
            .media
            .as_ref()
            .and_then(|m| m.webcam_video_path.as_ref())
            .filter(|p| !p.is_empty())
            .map(|p| {
                let offset_ms = v2
                    .media
                    .as_ref()
                    .and_then(|m| m.webcam_offset_ms)
                    .unwrap_or(0.0)
                    .round() as i64;
                serde_json::json!({
                    "sourcePath": p,
                    "startMs": 0,
                    "offsetMs": offset_ms,
                    "visible": true,
                })
            });
        assets.push(serde_json::json!({
            "id": asset_id,
            "kind": "video",
            "label": label,
            "originalPath": screen,
            "cameraTrack": camera_track,
        }));
        clips.push(serde_json::json!({
            "id": clip_id,
            "assetId": "asset_1",
            "sourceStartSec": 0.0,
            "timelineStartSec": 0.0,
            "timelineEndSec": 0.0,
            "wordRefs": [],
            "origin": "system",
            "reason": "migrated from v2",
        }));

        if let Some(trims) = v2
            .editor
            .as_ref()
            .and_then(|e| e.get("trimRegions"))
            .and_then(Value::as_array)
        {
            for (idx, tr) in trims.iter().enumerate() {
                let Some(tobj) = tr.as_object() else { continue };
                if !tobj.get("id").is_some_and(Value::is_string) {
                    continue;
                }
                let start_ms = tobj
                    .get("startMs")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
                    .max(0.0);
                let end_ms = tobj
                    .get("endMs")
                    .and_then(Value::as_f64)
                    .unwrap_or(start_ms + 1.0)
                    .max(start_ms + 1.0);
                trim_ranges.push(serde_json::json!({
                    "id": format!("trim_{}", idx + 1),
                    "assetId": "asset_1",
                    "clipId": "clip_1",
                    "startSec": (start_ms / 1000.0 * 1000.0).round() / 1000.0,
                    "endSec": (end_ms / 1000.0 * 1000.0).round() / 1000.0,
                    "origin": "user",
                    "reason": "migrated from v2 trimRegion",
                }));
            }
        }
    }

    let zoom_ranges = v2
        .editor
        .as_ref()
        .and_then(|e| e.get("zoomRegions"))
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let annotations = v2
        .editor
        .as_ref()
        .and_then(|e| e.get("annotationRegions"))
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));

    let draft = serde_json::json!({
        "schemaVersion": 4,
        "project": {
            "id": project_id,
            "title": title,
            "createdAt": created_at,
            "updatedAt": created_at,
            "primaryAssetId": primary_asset_id,
        },
        "assets": assets,
        "transcript": null,
        "transcripts": [],
        "timeline": {
            "clips": clips,
            "gaps": [],
            "trimRanges": trim_ranges,
            "muteRanges": [],
            "speedRanges": [],
            "captionRanges": [],
        },
        "annotations": annotations,
        "zoomRanges": zoom_ranges,
        "legacyEditor": v2.editor,
    });

    let upgraded = migrate_raw_document_to_current(draft);
    let mut doc: AxcutDocument = serde_json::from_value(upgraded)
        .context("migrated v2 project failed v9 deserialization")?;
    fold_legacy_audio_gain(&mut doc);
    validate_document(&doc)?;
    Ok(doc)
}

#[cfg(test)]
mod legacy_audio_gain_tests {
    use super::*;

    #[test]
    fn parse_folds_legacy_audio_gain_into_clip_and_music_levels_idempotently() {
        let raw = serde_json::json!({
            "schemaVersion": 9,
            "project": {
                "id": "proj_gain",
                "title": "Legacy Gain",
                "createdAt": "2026-01-01T00:00:00Z",
                "updatedAt": "2026-01-01T00:00:00Z"
            },
            "assets": [
                { "id": "v1", "kind": "video", "label": "clip.mp4", "originalPath": "clip.mp4", "durationSec": 10.0 },
                { "id": "m1", "kind": "audio", "label": "bg.mp3", "originalPath": "bg.mp3", "durationSec": 10.0 },
                { "id": "vo1", "kind": "audio", "label": "vo.wav", "originalPath": "vo.wav", "durationSec": 10.0 }
            ],
            "timeline": {
                "clips": [{
                    "id": "c1",
                    "assetId": "v1",
                    "sourceStartSec": 0.0,
                    "sourceEndSec": 10.0,
                    "timelineStartSec": 0.0,
                    "timelineEndSec": 10.0,
                    "origin": "user"
                }]
            },
            "audioTracks": [
                { "id": "t_music", "assetId": "m1", "kind": "music", "startMs": 0.0, "endMs": 8000.0, "gainDb": -3.0 },
                { "id": "t_vo", "assetId": "vo1", "kind": "voiceover", "startMs": 0.0, "endMs": 8000.0, "gainDb": 0.0 }
            ],
            "legacyEditor": {
                "audioGainDb": -6.0,
                "aspectRatio": "16:9"
            }
        });

        let doc = parse_document_file(&raw.to_string()).expect("parse with audioGainDb");
        let legacy = doc.legacy_editor.as_ref().unwrap().as_object().unwrap();
        assert!(legacy.get("audioGainDb").is_none());
        assert!(legacy.get("outputGainDb").is_none());
        assert_eq!(legacy.get("aspectRatio"), Some(&serde_json::json!("16:9")));

        // Single-track clip gets -6 dB on voice, keeps others neutral (no spurious System sound).
        let sound = doc.timeline.clips[0].sound.as_ref().expect("clip sound migrated");
        let voice_db = crate::clip_sound::decibels(sound.voice.level).unwrap();
        assert!((voice_db + 6.0).abs() < 0.02, "voice_db={voice_db}");
        assert!(sound.others.is_neutral());
        let vols = crate::level_lane::clip_volumes(&doc, "c1");
        assert_eq!(vols.len(), 1);
        assert!((vols[0].gain_db + 6.0).abs() < 0.02);

        // Music track shifts by -6 dB (-3 -> -9 dB); voiceover stays 0 dB because it follows voice curve.
        let music = doc.audio_tracks.iter().find(|t| t.id == "t_music").unwrap();
        let vo = doc.audio_tracks.iter().find(|t| t.id == "t_vo").unwrap();
        assert!((music.gain_db + 9.0).abs() < 1e-6);
        assert!(vo.gain_db.abs() < 1e-6);

        // Live mix matches -6 dB on primary recording, -6 dB on voiceover, -9 dB on music.
        let mix = crate::audio_live::resolve_audio_mix(&doc, 2.0, false);
        let expected_neg6 = 10_f32.powf(-6.0 / 20.0);
        assert!((mix.primary_gain - expected_neg6).abs() < 1e-3, "primary={}", mix.primary_gain);

        // Saving and reloading is idempotent.
        let reloaded = parse_document_file(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(reloaded.timeline.clips[0].sound, doc.timeline.clips[0].sound);
        assert_eq!(reloaded.audio_tracks[0].gain_db, doc.audio_tracks[0].gain_db);
    }

    #[test]
    fn a_word_without_a_source_was_heard_in_the_recording() {
        let raw = serde_json::json!({
            "schemaVersion": 9,
            "project": { "id": "p", "title": "Two", "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z" },
            "assets": [{ "id": "v1", "kind": "video", "label": "a", "originalPath": "a.mp4", "durationSec": 5.0 }],
            "transcripts": [{ "assetId": "v1", "language": "fr",
                "segments": [{ "id": "s", "kind": "speech", "startSec": 1.0, "endSec": 2.0, "text": "Bonjour toi", "wordIds": ["w1", "w2"] }],
                "words": [
                    { "id": "w1", "segmentId": "s", "startSec": 1.0, "endSec": 1.5, "text": "Bonjour" },
                    { "id": "w2", "segmentId": "s", "startSec": 1.5, "endSec": 2.0, "text": "toi", "originalText": "moi", "source": "user" }
                ] }],
            "timeline": { "clips": [{
                "id": "c1", "assetId": "v1", "sourceStartSec": 0.0, "sourceEndSec": 5.0,
                "timelineStartSec": 0.0, "timelineEndSec": 5.0, "wordRefs": ["w1", "w2"], "origin": "user"
            }] }
        });
        let doc = parse_document_file(&raw.to_string()).unwrap();
        let sheet = crate::narration::Sheet::new(&doc);
        let voices: Vec<_> = sheet.pieces.iter().filter(|p| p.has_text).map(|p| p.has_voice).collect();
        assert_eq!(voices, [true, false]);
    }

    #[test]
    fn parse_drops_zero_legacy_gain_without_creating_clip_sound() {
        let raw = serde_json::json!({
            "schemaVersion": 9,
            "project": {
                "id": "proj_zero",
                "title": "Zero Gain",
                "createdAt": "2026-01-01T00:00:00Z",
                "updatedAt": "2026-01-01T00:00:00Z"
            },
            "assets": [{ "id": "v1", "kind": "video", "label": "clip.mp4", "originalPath": "clip.mp4", "durationSec": 5.0 }],
            "timeline": {
                "clips": [{
                    "id": "c1", "assetId": "v1", "sourceStartSec": 0.0, "sourceEndSec": 5.0,
                    "timelineStartSec": 0.0, "timelineEndSec": 5.0, "origin": "user"
                }]
            },
            "legacyEditor": { "audioGainDb": 0.0, "outputGainDb": 0.0 }
        });
        let doc = parse_document_file(&raw.to_string()).unwrap();
        assert!(doc.timeline.clips[0].sound.is_none());
        let legacy = doc.legacy_editor.as_ref().unwrap().as_object().unwrap();
        assert!(legacy.get("audioGainDb").is_none());
        assert!(legacy.get("outputGainDb").is_none());
    }
}
