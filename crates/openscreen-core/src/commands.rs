//! Shared editing command engine & bounded Undo/Redo stack (`openscreen-core`).
//!
//! Used uniformly by Windows (`openscreen-win`), macOS Swift (via C-ABI),
//! and Linux (`gtk4-rs`) so all platforms share identical timeline & document invariants.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::document::{
    AxcutClipCropRegion,
    validate_document, AnnotationStyle, AnnotationType, ArrowDirection, AudioTrackKind,
    AxcutAnnotationRegion, AxcutAudioTrack, AxcutClip, AxcutDocument, AxcutRange,
    AxcutShaderEffect, AxcutShaderEffectRange, AxcutTrimRange, AxcutWord, AxcutZoomRegion,
    BlurColor, BlurData, BlurShape, BlurType, CameraAnchor, FigureData, LayoutPreset, Point2D,
    RegionOrigin,
    Rotation3DPreset, ShaderEffectCost, ShaderEffectImage, ShaderEffectKeyframe, ShaderEffectParam,
    ShaderEffectTarget, ShaderEffectValue, Size2D, WordSource, ZoomFocus, ZoomFocusMode,
    ZoomSource,
};
use crate::store::next_unique_id;
use crate::timeline::{pills, resequence_clips, SpanBounds};

pub const MAX_UNDO_HISTORY: usize = 100;

fn deserialize_double_option<'de, T, D>(deserializer: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<T>::deserialize(deserializer)?))
}

/// Partial patch applied by [`DocumentCommand::UpdateZoomRegion`].
/// Omitted fields remain unchanged; explicit JSON `null` clears nullable fields.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoomRegionPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<ZoomFocus>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub focus_mode: Option<Option<ZoomFocusMode>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub rotation_preset: Option<Option<Rotation3DPreset>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub custom_scale: Option<Option<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub source: Option<Option<ZoomSource>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub hide_cursor: Option<Option<bool>>,
}

/// Partial patch applied by [`DocumentCommand::UpdateAnnotation`].
/// Omitted fields remain unchanged; explicit JSON `null` clears nullable fields.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub text_content: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub image_content: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub space: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<Point2D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Size2D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<AnnotationStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_index: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub figure_data: Option<Option<FigureData>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub blur_data: Option<Option<BlurData>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum DocumentCommand {
    /// Transcript V3. Offsets refer to the current projected Unicode sheet.
    EditNarration { edit: crate::narration_dsl::NarrationEdit },
    #[serde(rename_all = "camelCase")]
    SplitClip {
        clip_id: String,
        at_timeline_sec: f64,
    },
    #[serde(rename_all = "camelCase")]
    TrimClip {
        #[serde(default)]
        asset_id: Option<String>,
        #[serde(default)]
        clip_id: Option<String>,
        start_sec: f64,
        end_sec: f64,
        #[serde(default)]
        reason: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    DeleteClip { clip_id: String },
    /// Change the part, crop and rotation of one clip, moving everything after it.
    #[serde(rename_all = "camelCase")]
    EditClip {
        clip_id: String,
        source_start_sec: f64,
        source_end_sec: f64,
        #[serde(default)]
        crop_region: Option<AxcutClipCropRegion>,
        #[serde(default)]
        rotation: Option<u16>,
    },
    /// Paste an item copied with [`crate::region_clipboard::copy`].
    #[serde(rename_all = "camelCase")]
    PasteRegion {
        region: crate::region_clipboard::CopiedRegion,
        at_sec: f64,
    },
    #[serde(rename_all = "camelCase")]
    ReorderClip { clip_id: String, to_index: usize },
    #[serde(rename_all = "camelCase")]
    AddZoomRegion {
        start_ms: f64,
        end_ms: f64,
        #[serde(default = "default_zoom_depth")]
        depth: u8,
        #[serde(default = "default_center")]
        cx: f64,
        #[serde(default = "default_center")]
        cy: f64,
        #[serde(default)]
        clip_id: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    AddAnnotation {
        kind: AnnotationType,
        start_ms: f64,
        end_ms: f64,
        content: String,
        #[serde(default = "default_ann_pos")]
        x: f64,
        #[serde(default = "default_ann_pos")]
        y: f64,
        #[serde(default = "default_ann_w")]
        width: f64,
        #[serde(default = "default_ann_h")]
        height: f64,
    },
    /// Put an annotation in the box its kind belongs to (the frame, or the footage for a blur)
    /// without moving it on screen. See [`crate::annotation_space::reanchor`].
    #[serde(rename_all = "camelCase")]
    ReanchorAnnotation { id: String, at_sec: f64 },
    /// Keep the shape of the annotations when the frame changes aspect ratio.
    #[serde(rename_all = "camelCase")]
    RefitAnnotations { from_aspect: f32, to_aspect: f32 },
    #[serde(rename_all = "camelCase")]
    AddAudioTrack {
        asset_id: String,
        start_ms: f64,
        end_ms: f64,
        #[serde(default)]
        kind: AudioTrackKind,
        #[serde(default)]
        gain_db: f64,
        #[serde(default)]
        label: Option<String>,
    },
    /// The two level lines of a clip. `None` goes back to the recorded volume.
    #[serde(rename_all = "camelCase")]
    SetClipSound {
        clip_id: String,
        #[serde(default)]
        sound: Option<crate::clip_sound::ClipSound>,
    },
    /// The level line of an added sound, on every fragment of its pill.
    #[serde(rename_all = "camelCase")]
    SetTrackLine {
        track_id: String,
        line: crate::clip_sound::LevelLine,
    },
    #[serde(rename_all = "camelCase")]
    ToggleMuteRecording {
        start_sec: f64,
        end_sec: f64,
        #[serde(default)]
        reason: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    UpdateTranscriptWord {
        #[serde(default)]
        asset_id: Option<String>,
        word_id: String,
        text: String,
    },
    #[serde(rename_all = "camelCase")]
    UpdateShaderEffect {
        #[serde(default)]
        range_id: Option<String>,
        effect_id: String,
        param_key: String,
        value: ShaderEffectValue,
    },
    #[serde(rename_all = "camelCase")]
    AddShaderEffect {
        start_ms: f64,
        end_ms: f64,
        #[serde(default)]
        effect_id: Option<String>,
        #[serde(default)]
        definition: Option<AxcutShaderEffect>,
        #[serde(default)]
        values: HashMap<String, ShaderEffectValue>,
        #[serde(default)]
        animate: Option<HashMap<String, Vec<ShaderEffectKeyframe>>>,
        #[serde(default)]
        target: ShaderEffectTarget,
    },
    #[serde(rename_all = "camelCase")]
    UpdateShaderEffectRange {
        range_id: String,
        #[serde(default)]
        start_ms: Option<f64>,
        #[serde(default)]
        end_ms: Option<f64>,
        #[serde(default)]
        values: Option<HashMap<String, ShaderEffectValue>>,
        #[serde(default)]
        animate: Option<HashMap<String, Vec<ShaderEffectKeyframe>>>,
        #[serde(default)]
        target: Option<ShaderEffectTarget>,
    },
    #[serde(rename_all = "camelCase")]
    UpdateShaderEffectDefinition {
        effect_id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        code: Option<String>,
        #[serde(default)]
        params: Option<Vec<ShaderEffectParam>>,
        #[serde(default)]
        image: Option<Option<ShaderEffectImage>>,
        #[serde(default)]
        cost: Option<ShaderEffectCost>,
    },
    #[serde(rename_all = "camelCase")]
    RemoveShaderEffectRange { range_id: String },
    #[serde(rename_all = "camelCase")]
    InsertTtsWord {
        asset_id: String,
        #[serde(default)]
        after_word_id: Option<String>,
        text: String,
        start_sec: f64,
        end_sec: f64,
    },
    #[serde(rename_all = "camelCase")]
    MoveOrResizeZoomRegion {
        id: String,
        start_ms: f64,
        end_ms: f64,
    },
    #[serde(rename_all = "camelCase")]
    MoveOrResizeAnnotation {
        id: String,
        start_ms: f64,
        end_ms: f64,
    },
    #[serde(rename_all = "camelCase")]
    MoveOrResizeSpeedRange {
        index: usize,
        start_sec: f64,
        end_sec: f64,
    },
    #[serde(rename_all = "camelCase")]
    MoveOrResizeTrimRange {
        id: String,
        start_sec: f64,
        end_sec: f64,
    },
    #[serde(rename_all = "camelCase")]
    AddLayoutChange {
        time_sec: f64,
        preset: LayoutPreset,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pip_anchor: Option<CameraAnchor>,
    },
    #[serde(rename_all = "camelCase")]
    SetLayoutPreset {
        id: String,
        preset: LayoutPreset,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pip_anchor: Option<CameraAnchor>,
    },
    #[serde(rename_all = "camelCase")]
    MoveLayoutBoundary {
        id: String,
        time_sec: f64,
    },
    #[serde(rename_all = "camelCase")]
    RemoveLayoutChange {
        id: String,
    },
    #[serde(rename_all = "camelCase")]
    UpdateZoomRegion {
        id: String,
        #[serde(default)]
        sibling_ids: Vec<String>,
        patch: ZoomRegionPatch,
    },
    #[serde(rename_all = "camelCase")]
    RemoveZoomRegion { id: String },
    #[serde(rename_all = "camelCase")]
    UpdateAnnotation {
        id: String,
        #[serde(default)]
        sibling_ids: Vec<String>,
        patch: AnnotationPatch,
    },
    #[serde(rename_all = "camelCase")]
    RemoveAnnotation { id: String },
    #[serde(rename_all = "camelCase")]
    SetSpeedRangeMultiplier { index: usize, speed: f64 },
    #[serde(rename_all = "camelCase")]
    RemoveSpeedRange { index: usize },
    #[serde(rename_all = "camelCase")]
    RemoveTrimRange { id: String },
    /// Remove all remaining uncut `[silence]` pills in the transcript in 1 atomic undo step (`#1807`).
    RemoveAllTranscriptSilences,
    /// Apply pure-audio detected silence cuts as trim ranges in 1 atomic undo step (`#1721`).
    #[serde(rename_all = "camelCase")]
    ApplyAudioSilenceCuts {
        cuts: Vec<crate::silence_detect::AudioSilenceCut>,
    },
    #[serde(rename_all = "camelCase")]
    AddTimelineMarker {
        asset_id: String,
        t_ms: f64,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        color: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    UpdateTimelineMarker {
        id: String,
        #[serde(default)]
        t_ms: Option<f64>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_double_option"
        )]
        label: Option<Option<String>>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_double_option"
        )]
        color: Option<Option<String>>,
    },
    #[serde(rename_all = "camelCase")]
    RemoveTimelineMarker { id: String },
    #[serde(rename_all = "camelCase")]
    SetKeystrokeSettings {
        settings: crate::keystrokes::KeystrokeOverlaySettings,
    },
    #[serde(rename_all = "camelCase")]
    SetLegacyEditorKeys {
        patch: BTreeMap<String, Option<serde_json::Value>>,
    },
}

fn default_zoom_depth() -> u8 {
    2
}
fn default_center() -> f64 {
    0.5
}
fn default_ann_pos() -> f64 {
    20.0
}
fn default_ann_w() -> f64 {
    30.0
}
fn default_ann_h() -> f64 {
    15.0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandOutcome {
    pub label: String,
    pub created_id: Option<String>,
    pub can_undo: bool,
    pub can_redo: bool,
}

#[derive(Debug, Clone)]
struct HistoryFrame {
    label: String,
    snapshot: AxcutDocument,
}

/// Bounded Undo/Redo history for `AxcutDocument` editing commands.
#[derive(Debug)]
pub struct CommandHistory {
    capacity: usize,
    undo_stack: VecDeque<HistoryFrame>,
    redo_stack: Vec<HistoryFrame>,
}

impl Default for CommandHistory {
    fn default() -> Self {
        Self::new(MAX_UNDO_HISTORY)
    }
}

impl CommandHistory {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_labels(&self) -> Vec<String> {
        self.undo_stack.iter().map(|f| f.label.clone()).collect()
    }

    /// Validate and apply `cmd` atomically to `doc`, pushing previous state to undo history.
    pub fn apply(&mut self, doc: &mut AxcutDocument, cmd: DocumentCommand) -> Result<CommandOutcome> {
        let mut next = doc.clone();
        let (label, created_id) = apply_command_raw(&mut next, cmd)?;
        validate_document(&next).context("post-command document validation failed")?;

        let prev = std::mem::replace(doc, next);
        while self.undo_stack.len() >= self.capacity {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(HistoryFrame {
            label: label.clone(),
            snapshot: prev,
        });
        self.redo_stack.clear();

        Ok(CommandOutcome {
            label,
            created_id,
            can_undo: self.can_undo(),
            can_redo: self.can_redo(),
        })
    }

    /// Record a pre-mutation `snapshot` on the undo stack for direct modal edits (e.g. `EditClip`).
    pub fn push_snapshot(&mut self, label: impl Into<String>, snapshot: AxcutDocument) {
        while self.undo_stack.len() >= self.capacity {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(HistoryFrame {
            label: label.into(),
            snapshot,
        });
        self.redo_stack.clear();
    }

    /// Undo the latest command, returning its label if successful.
    pub fn undo(&mut self, doc: &mut AxcutDocument) -> Option<String> {
        let frame = self.undo_stack.pop_back()?;
        let current = std::mem::replace(doc, frame.snapshot);
        keep_voice_spans(doc, &current);
        let label = frame.label;
        self.redo_stack.push(HistoryFrame {
            label: label.clone(),
            snapshot: current,
        });
        Some(label)
    }

    /// Re-apply the most recently undone command, returning its label if successful.
    pub fn redo(&mut self, doc: &mut AxcutDocument) -> Option<String> {
        let frame = self.redo_stack.pop()?;
        let current = std::mem::replace(doc, frame.snapshot);
        keep_voice_spans(doc, &current);
        let label = frame.label;
        self.undo_stack.push_back(HistoryFrame {
            label: label.clone(),
            snapshot: current,
        });
        Some(label)
    }
}

/// What was heard in the recordings is not an edit: no undo forgets it.
fn keep_voice_spans(doc: &mut AxcutDocument, current: &AxcutDocument) {
    if doc.voice_spans != current.voice_spans || doc.spoken_voices != current.spoken_voices {
        let known = crate::stt::Voices { spans: current.voice_spans.clone(), words: current.spoken_voices.clone() };
        crate::stt::learn(doc, known);
    }
}

/// A split and a duplicate can both share an asset. Only the latter
/// repeats a word at the same source position. Match sync_clip_words.
fn word_occurrence<'a>(
    doc: &'a AxcutDocument,
    asset_id: &str,
    start_sec: f64,
    end_sec: f64,
) -> Result<Option<&'a AxcutClip>> {
    let midpoint = 0.5 * (start_sec + end_sec);
    let mut clips = doc.timeline.clips.iter().filter(|clip| {
        clip.asset_id == asset_id
            && clip.source_start_sec <= midpoint
            && midpoint < clip.resolved_source_end_sec()
    });
    let selected = clips.next();
    if clips.next().is_some() {
        bail!("This word is shared. Specify clipId to edit a single occurrence.");
    }
    Ok(selected)
}

fn sync_asset_words(doc: &mut AxcutDocument, asset_id: &str) {
    if let Some(tr) = doc.transcripts.iter().chain(&doc.transcript).find(|tr| tr.asset_id == asset_id) {
        for clip in doc.timeline.clips.iter_mut().filter(|c| c.asset_id == asset_id) {
            crate::timeline::sync_clip_words(clip, tr);
        }
    }
}

/// Two halves that play what the track played. Volume keyframes are in file time, so both keep them.
fn split_audio_track(doc: &mut AxcutDocument, i: usize, at_sec: f64) -> Result<String> {
    let track = doc.audio_tracks[i].clone();
    let at_ms = at_sec * 1000.;
    if !(track.start_ms + 1. < at_ms && at_ms < track.end_ms - 1.) {
        bail!("split point {at_sec:.3}s must lie strictly inside the sound");
    }
    let speeds = crate::audio_live::doc_speed_spans(doc);
    let place = |raw_ms: f64, speeds: &[_]| {
        crate::timeline::project_raw_timeline_sec_to_playback(
            &doc.timeline.clips, &doc.timeline.trim_ranges, raw_ms / 1000., speeds)
    };
    let played = (place(at_ms, &speeds) - place(track.start_ms, &speeds)).max(0.);
    let whole = place(track.end_ms, &[]) - place(track.start_ms, &[])
        + track.end_overflow_ms.unwrap_or(0) as f64 / 1000.;
    // A sound lasts as long as its pill without speed changes, so under one the pill alone
    // is too long or too short for its half.
    let last = |start_ms: f64, end_ms: f64, wanted: f64| {
        let has = |end: f64| place(end, &[]) - place(start_ms, &[]);
        if wanted >= has(end_ms) {
            let more = ((wanted - has(end_ms)) * 1000.).round() as u64;
            return (end_ms, (more > 0).then_some(more));
        }
        let (mut lo, mut hi) = (start_ms, end_ms);
        for _ in 0..40 {
            let mid = (lo + hi) / 2.;
            if has(mid) < wanted { lo = mid } else { hi = mid }
        }
        (hi, None)
    };
    let left_end = last(track.start_ms, at_ms, played);
    let right_end = last(at_ms, track.end_ms, (whole - played).max(0.));
    let from = track.source_start_sec.unwrap_or(track.offset_ms as f64 / 1000.);
    let id = next_unique_id("audio");
    let mut right = AxcutAudioTrack {
        id: id.clone(),
        track_id: track.track_id.as_ref().map(|_| id.clone()),
        start_ms: at_ms,
        loop_start_sec: track.loop_enabled.then(|| track.loop_start_sec.unwrap_or(from)),
        fade_in_ms: 0,
        end_ms: right_end.0,
        end_overflow_ms: right_end.1,
        ..track
    };
    match &mut right.source_start_sec {
        Some(start) => *start = from + played,
        None => right.offset_ms = ((from + played) * 1000.).round() as u64,
    }
    let left = &mut doc.audio_tracks[i];
    (left.end_ms, left.end_overflow_ms) = left_end;
    left.fade_out_ms = 0;
    doc.audio_tracks.insert(i + 1, right);
    Ok(id)
}

/// What a split at `at_sec` cuts: the selected sound when the playhead is in it, or the clip there.
pub fn split_target<'a>(doc: &'a AxcutDocument, selected: Option<&str>, at_sec: f64) -> Option<&'a str> {
    let inside = |from: f64, to: f64| at_sec > from + 0.05 && at_sec < to - 0.05;
    let sound = doc.audio_tracks.iter()
        .find(|t| Some(t.id.as_str()) == selected && inside(t.start_ms / 1000., t.end_ms / 1000.));
    sound.map(|t| t.id.as_str()).or_else(|| {
        let clip = doc.timeline.clips.iter().find(|c| inside(c.timeline_start_sec, c.timeline_end_sec));
        clip.map(|c| c.id.as_str())
    })
}

/// Apply one command directly without history tracking (used inside `CommandHistory::apply`).
pub fn apply_command_raw(
    doc: &mut AxcutDocument,
    cmd: DocumentCommand,
) -> Result<(String, Option<String>)> {
    match cmd {
        DocumentCommand::EditNarration { edit } => {
            crate::narration::edit(doc, edit)?;
            Ok(("Edit narration".into(), None))
        }
        DocumentCommand::SplitClip {
            clip_id,
            at_timeline_sec,
        } => {
            if let Some(i) = doc.audio_tracks.iter().position(|t| t.id == clip_id) {
                let right = split_audio_track(doc, i, at_timeline_sec)?;
                return Ok(("Split audio".into(), Some(right)));
            }
            let idx = doc
                .timeline
                .clips
                .iter()
                .position(|c| c.id == clip_id)
                .ok_or_else(|| anyhow::anyhow!("clip `{clip_id}` not found"))?;
            let clip = doc.timeline.clips[idx].clone();
            if at_timeline_sec <= clip.timeline_start_sec + 1e-3
                || at_timeline_sec >= clip.timeline_end_sec - 1e-3
            {
                bail!(
                    "split point {at_timeline_sec:.3}s must lie strictly inside clip [{:.3}, {:.3}]",
                    clip.timeline_start_sec,
                    clip.timeline_end_sec
                );
            }
            pills::prepare_clip_edit(doc);
            let ratio = (at_timeline_sec - clip.timeline_start_sec)
                / (clip.timeline_end_sec - clip.timeline_start_sec);
            let src_end = clip.resolved_source_end_sec();
            let split_src = clip.source_start_sec + ratio * (src_end - clip.source_start_sec);

            let first = AxcutClip {
                source_end_sec: Some(split_src),
                timeline_end_sec: at_timeline_sec,
                ..clip.clone()
            };
            let second_id = next_unique_id("clip");
            let second = AxcutClip {
                id: second_id.clone(),
                source_start_sec: split_src,
                source_end_sec: Some(src_end),
                timeline_start_sec: at_timeline_sec,
                timeline_end_sec: clip.timeline_end_sec,
                word_refs: Vec::new(),
                ..clip
            };
            doc.timeline.clips.splice(idx..=idx, [first, second]);
            doc.timeline.clips = resequence_clips(&doc.timeline.clips);
            crate::timeline::split_clip_links(doc, &clip_id, &second_id, split_src, at_timeline_sec);
            pills::rederive_region_times(doc);
            pills::sync_speed_cache(doc);
            Ok(("Split clip".to_string(), Some(second_id)))
        }

        DocumentCommand::TrimClip {
            asset_id,
            clip_id,
            start_sec,
            end_sec,
            reason,
        } => {
            if !start_sec.is_finite()
                || !end_sec.is_finite()
                || start_sec < 0.0
                || end_sec <= start_sec
            {
                bail!("invalid trim range [{start_sec}, {end_sec}]");
            }
            if clip_id.is_none() && asset_id.is_none() && !doc.timeline.clips.is_empty() {
                let trim_id = next_unique_id("trim");
                let trim = AxcutTrimRange {
                    id: trim_id.clone(),
                    asset_id: String::new(),
                    clip_id: None,
                    start_sec,
                    end_sec,
                    reason: reason.unwrap_or_else(|| "Trim".to_string()),
                    origin: RegionOrigin::User,
                };
                let parts = pills::trim_fragments(
                    &doc.timeline.clips,
                    &trim,
                    SpanBounds { start: start_sec, end: end_sec },
                );
                if parts.is_empty() {
                    bail!("trim is outside the timeline");
                }
                doc.timeline.trim_ranges.extend(parts);
                return Ok(("Trim clip".to_string(), Some(trim_id)));
            }
            let resolved_asset = asset_id
                .or_else(|| {
                    clip_id.as_deref().and_then(|cid| {
                        doc.timeline
                            .clips
                            .iter()
                            .find(|c| c.id == cid)
                            .map(|c| c.asset_id.clone())
                    })
                })
                .or_else(|| doc.project.primary_asset_id.clone())
                .or_else(|| doc.assets.first().map(|a| a.id.clone()))
                .ok_or_else(|| anyhow::anyhow!("cannot determine assetId for trim"))?;

            let trim_id = next_unique_id("trim");
            doc.timeline.trim_ranges.push(AxcutTrimRange {
                id: trim_id.clone(),
                asset_id: resolved_asset,
                clip_id,
                start_sec,
                end_sec,
                reason: reason.unwrap_or_else(|| "Trim".to_string()),
                origin: RegionOrigin::User,
            });
            Ok(("Trim clip".to_string(), Some(trim_id)))
        }

        DocumentCommand::DeleteClip { clip_id } => {
            let Some(removed_idx) = doc.timeline.clips.iter().position(|c| c.id == clip_id) else {
                bail!("clip `{clip_id}` not found");
            };
            pills::prepare_clip_edit(doc);
            let previous = doc.timeline.clips.clone();
            let removed = doc.timeline.clips.remove(removed_idx);
            let rem_start = removed.timeline_start_sec;
            let rem_end = removed.timeline_end_sec;
            let rem_dur = (rem_end - rem_start).max(0.0);
            let rem_start_ms = rem_start * 1000.0;
            let rem_end_ms = rem_end * 1000.0;
            let rem_dur_ms = rem_dur * 1000.0;

            doc.timeline.erased_narration.retain(|e| e.clip_id != clip_id);
            // Prune clip-scoped trims, zooms, and annotations anchored to the removed clip.
            // Keep source assets in `doc.assets` intact even if the last clip is removed.
            doc.timeline
                .trim_ranges
                .retain(|t| t.clip_id.as_deref() != Some(clip_id.as_str()));

            let ripple = |sec: f64| sec.min(rem_start) + (sec - rem_end).max(0.);
            let ripple_ms = |ms: f64| ms.min(rem_start_ms) + (ms - rem_end_ms).max(0.);
            let empty = doc.timeline.clips.is_empty();
            macro_rules! ripple_regions {
                ($regions:expr) => {
                    $regions.retain_mut(|r| {
                        if empty || r.clip_id.as_deref() == Some(clip_id.as_str()) {
                            return false;
                        }
                        if r.clip_id.is_some()
                            && r.source_start_sec.is_some()
                            && r.source_end_sec.is_some()
                        {
                            return true;
                        }
                        r.start_ms = ripple_ms(r.start_ms);
                        r.end_ms = ripple_ms(r.end_ms);
                        r.end_ms > r.start_ms
                    })
                };
            }
            ripple_regions!(doc.zoom_ranges);
            ripple_regions!(doc.annotations);
            if let Some(layouts) = &mut doc.layout_regions {
                ripple_regions!(layouts);
            }
            if let Some(effects) = &mut doc.shader_effect_ranges {
                ripple_regions!(effects);
            }
            for ranges in [
                &mut doc.timeline.speed_ranges,
                &mut doc.timeline.mute_ranges,
                &mut doc.timeline.caption_ranges,
            ] {
                ranges.retain_mut(|r| {
                    r.start_sec = ripple(r.start_sec);
                    r.end_sec = ripple(r.end_sec);
                    !empty && r.end_sec > r.start_sec
                });
            }
            let packed = resequence_clips(&doc.timeline.clips);
            pills::follow_clips(&mut doc.audio_tracks, &previous, &packed, false);
            doc.audio_tracks.retain_mut(|take| {
                if take.kind != AudioTrackKind::Voiceover {
                    return true;
                }
                if take.clip_id.as_deref() == Some(clip_id.as_str()) {
                    return false;
                }
                if take.start_ms >= rem_end_ms - 1e-4 {
                    take.start_ms = (take.start_ms - rem_dur_ms).max(0.);
                    take.end_ms = (take.end_ms - rem_dur_ms).max(take.start_ms);
                }
                true
            });

            // If we deleted an atomic inserted-speech clip, prune its synthetic asset/transcript
            // and cleanly rejoin contiguous left/right halves back into one uninterrupted clip.
            if removed.is_synth_speech() {
                let synth_asset_id = removed.asset_id.clone();
                if !doc.timeline.clips.iter().any(|c| c.asset_id == synth_asset_id) {
                    doc.assets.retain(|a| a.id != synth_asset_id);
                    doc.transcripts.retain(|t| t.asset_id != synth_asset_id);
                    if doc
                        .transcript
                        .as_ref()
                        .is_some_and(|t| t.asset_id == synth_asset_id)
                    {
                        doc.transcript = None;
                    }
                }
                if removed_idx > 0 && removed_idx < doc.timeline.clips.len() {
                    let left_idx = removed_idx - 1;
                    let right_idx = removed_idx;
                    let can_rejoin = {
                        let left = &doc.timeline.clips[left_idx];
                        let right = &doc.timeline.clips[right_idx];
                        left.is_synth_speech() == right.is_synth_speech()
                            && left.asset_id == right.asset_id
                            && (left.resolved_source_end_sec() - right.source_start_sec).abs() <= 1e-7
                            && left.crop_region == right.crop_region
                            && left.rotation == right.rotation
                    };
                    if can_rejoin {
                        let right = doc.timeline.clips.remove(right_idx);
                        let left_id = doc.timeline.clips[left_idx].id.clone();
                        doc.timeline.clips[left_idx].source_end_sec = right.source_end_sec;
                        let joined_len = (right.resolved_source_end_sec()
                            - doc.timeline.clips[left_idx].source_start_sec)
                            .max(0.001);
                        doc.timeline.clips[left_idx].timeline_end_sec =
                            doc.timeline.clips[left_idx].timeline_start_sec + joined_len;
                        if let Some(tr) = doc.transcripts.iter().find(|t| t.asset_id == right.asset_id) {
                            crate::timeline::sync_clip_words(&mut doc.timeline.clips[left_idx], tr);
                        } else {
                            doc.timeline.clips[left_idx].word_refs.extend(right.word_refs);
                        }
                        // Re-anchor clip-scoped regions from `right.id` back onto `left_id`.
                        for t in &mut doc.timeline.trim_ranges {
                            if t.clip_id.as_deref() == Some(right.id.as_str()) {
                                t.clip_id = Some(left_id.clone());
                            }
                        }
                        for z in &mut doc.zoom_ranges {
                            if z.clip_id.as_deref() == Some(right.id.as_str()) {
                                z.clip_id = Some(left_id.clone());
                            }
                        }
                        for a in &mut doc.annotations {
                            if a.clip_id.as_deref() == Some(right.id.as_str()) {
                                a.clip_id = Some(left_id.clone());
                            }
                        }
                        for item in doc.audio_tracks.iter_mut().filter(|a| a.kind == AudioTrackKind::Voiceover) {
                            if item.clip_id.as_deref() == Some(right.id.as_str()) {
                                item.clip_id = Some(left_id.clone());
                            }
                        }
                        for item in doc.shader_effect_ranges.iter_mut().flatten() {
                            if item.clip_id.as_deref() == Some(right.id.as_str()) {
                                item.clip_id = Some(left_id.clone());
                            }
                        }
                        if let Some(lrs) = doc.layout_regions.as_mut() {
                            for lr in lrs {
                                if lr.clip_id.as_deref() == Some(right.id.as_str()) {
                                    lr.clip_id = Some(left_id.clone());
                                }
                            }
                        }
                        crate::narration::rejoin_word_fragments(doc, &left_id)?;
                    }
                }
            }

            // Ripple-pack surviving clips contiguously on the timeline.
            doc.timeline.clips = resequence_clips(&doc.timeline.clips);
            pills::rederive_region_times(doc);
            pills::sync_speed_cache(doc);
            Ok(("Delete clip".to_string(), None))
        }

        DocumentCommand::ReorderClip { clip_id, to_index } => {
            let Some(from_idx) = doc.timeline.clips.iter().position(|c| c.id == clip_id) else {
                bail!("clip `{clip_id}` not found");
            };
            let target = to_index.min(doc.timeline.clips.len().saturating_sub(1));
            if from_idx == target {
                return Ok(("Reorder clip".to_string(), Some(clip_id)));
            }
            pills::prepare_clip_edit(doc);
            let clip = doc.timeline.clips.remove(from_idx);
            doc.timeline.clips.insert(target, clip);
            let packed = resequence_clips(&doc.timeline.clips);
            let previous = std::mem::replace(&mut doc.timeline.clips, packed);
            pills::follow_clips(&mut doc.audio_tracks, &previous, &doc.timeline.clips, true);
            pills::reanchor_clip_links(doc, &previous);
            Ok(("Reorder clip".to_string(), Some(clip_id)))
        }

        DocumentCommand::EditClip {
            clip_id,
            source_start_sec,
            source_end_sec,
            crop_region,
            rotation,
        } => {
            if !source_start_sec.is_finite() || !source_end_sec.is_finite() {
                bail!("invalid clip range [{source_start_sec}, {source_end_sec}]");
            }
            let Some(idx) = doc.timeline.clips.iter().position(|c| c.id == clip_id) else {
                bail!("clip `{clip_id}` not found");
            };
            pills::prepare_clip_edit(doc);
            let previous = doc.timeline.clips.clone();
            let clip = &mut doc.timeline.clips[idx];
            let start = source_start_sec.max(0.0);
            let end = source_end_sec.max(start + 0.2);
            // Resequencing keeps the ruler length, so set it from the new source range.
            clip.source_start_sec = start;
            clip.source_end_sec = Some(end);
            clip.timeline_end_sec = clip.timeline_start_sec + (end - start);
            clip.crop_region = crop_region;
            clip.rotation = rotation;
            doc.timeline.clips = resequence_clips(&doc.timeline.clips);
            pills::follow_clips(&mut doc.audio_tracks, &previous, &doc.timeline.clips, false);
            pills::reanchor_clip_links(doc, &previous);
            Ok(("Edit clip".to_string(), Some(clip_id)))
        }

        DocumentCommand::PasteRegion { region, at_sec } => {
            let Some(id) = crate::region_clipboard::paste(doc, region, at_sec) else {
                bail!("nothing can be pasted at {at_sec}");
            };
            Ok(("Paste region".to_string(), Some(id)))
        }

        DocumentCommand::AddZoomRegion {
            start_ms,
            end_ms,
            depth,
            cx,
            cy,
            clip_id,
        } => {
            if !start_ms.is_finite() || !end_ms.is_finite() || start_ms < 0.0 || end_ms <= start_ms
            {
                bail!("invalid zoom range [{start_ms}, {end_ms}]");
            }
            let zoom_id = next_unique_id("zoom");
            let zoom = AxcutZoomRegion {
                id: zoom_id.clone(),
                start_ms,
                end_ms,
                clip_id,
                source_start_sec: None,
                source_end_sec: None,
                depth: depth.clamp(1, 6),
                focus: ZoomFocus {
                    cx: cx.clamp(0.0, 1.0),
                    cy: cy.clamp(0.0, 1.0),
                },
                focus_mode: Some(ZoomFocusMode::Manual),
                rotation_preset: None,
                custom_scale: None,
                source: Some(ZoomSource::Manual),
                hide_cursor: None,
            };
            let parts = pills::region_fragments(&doc.timeline.clips, &zoom, SpanBounds {
                start: start_ms/1000., end: end_ms/1000.
            });
            if parts.is_empty() {
                doc.zoom_ranges.push(zoom);
            } else {
                doc.zoom_ranges.extend(parts);
            }
            Ok(("Add zoom".to_string(), Some(zoom_id)))
        }

        DocumentCommand::AddAnnotation {
            kind,
            start_ms,
            end_ms,
            content,
            x,
            y,
            width,
            height,
        } => {
            if !start_ms.is_finite() || !end_ms.is_finite() || start_ms < 0.0 || end_ms <= start_ms
            {
                bail!("invalid annotation range [{start_ms}, {end_ms}]");
            }
            let ann_id = next_unique_id("ann");
            let next_z = doc
                .annotations
                .iter()
                .map(|a| a.z_index)
                .max()
                .unwrap_or(0)
                + 1;
            let annotation = AxcutAnnotationRegion {
                id: ann_id.clone(),
                start_ms,
                end_ms,
                clip_id: None,
                source_start_sec: None,
                source_end_sec: None,
                kind,
                content: content.clone(),
                text_content: matches!(kind, AnnotationType::Text).then(|| content.clone()),
                image_content: matches!(kind, AnnotationType::Image).then_some(content),
                space: crate::annotation_space::default_space(kind),
                position: Point2D {
                    x: x.clamp(0.0, 100.0),
                    y: y.clamp(0.0, 100.0),
                },
                size: Size2D {
                    width: width.clamp(1.0, 100.0),
                    height: height.clamp(1.0, 100.0),
                },
                style: AnnotationStyle {
                    color: "#ffffff".into(),
                    background_color: "transparent".into(),
                    last_background_color: None,
                    font_size: 24.0,
                    font_family: "Geist".into(),
                    font_weight: Default::default(),
                    font_style: Default::default(),
                    text_decoration: Default::default(),
                    text_align: Default::default(),
                    text_animation: None,
                },
                z_index: next_z,
                annotation_source: None,
                figure_data: matches!(kind, AnnotationType::Figure).then(|| FigureData {
                    arrow_direction: ArrowDirection::Right,
                    color: "#34B27B".into(),
                    stroke_width: 4.0,
                }),
                blur_data: matches!(kind, AnnotationType::Blur).then(|| BlurData {
                    kind: BlurType::Mosaic,
                    shape: BlurShape::Rectangle,
                    color: BlurColor::White,
                    intensity: 12.0,
                    block_size: 12.0,
                    freehand_points: None,
                }),
            };
            let parts = pills::region_fragments(&doc.timeline.clips, &annotation, SpanBounds {
                start: start_ms/1000., end: end_ms/1000.
            });
            if parts.is_empty() {
                doc.annotations.push(annotation);
            } else {
                doc.annotations.extend(parts);
            }
            Ok(("Add annotation".to_string(), Some(ann_id)))
        }

        DocumentCommand::AddAudioTrack {
            asset_id,
            start_ms,
            end_ms,
            kind,
            gain_db,
            label,
        } => {
            if !start_ms.is_finite() || !end_ms.is_finite() || start_ms < 0.0 || end_ms <= start_ms
            {
                bail!("invalid audio track range [{start_ms}, {end_ms}]");
            }
            let id = next_unique_id("aud");
            doc.audio_tracks.push(AxcutAudioTrack {
                id: id.clone(),
                track_id: None,
                start_ms,
                end_ms,
                clip_id: None,
                source_start_sec: Some(0.0),
                source_end_sec: Some((end_ms - start_ms) / 1000.0),
                asset_id,
                kind,
                duration_sec: (end_ms - start_ms) / 1000.0,
                offset_ms: 0,
                gain_db: gain_db.clamp(-60.0, 12.0),
                loop_enabled: false,
                loop_start_sec: None,
                fade_in_ms: 0,
                fade_out_ms: 0,
                end_overflow_ms: None,
                muted: false,
                label: label.unwrap_or_else(|| "Audio Track".to_string()),
                origin: RegionOrigin::User,
                level_keys: Vec::new(),
            });
            Ok(("Add audio track".to_string(), Some(id)))
        }

        DocumentCommand::SetClipSound { clip_id, sound } => {
            let clip = doc.timeline.clips.iter_mut().find(|c| c.id == clip_id)
                .with_context(|| format!("clip `{clip_id}` not found"))?;
            clip.sound = sound.and_then(crate::clip_sound::ClipSound::stored);
            Ok(("Change clip volume".to_string(), Some(clip_id)))
        }
        DocumentCommand::SetTrackLine { track_id, line } => {
            let group = doc.audio_tracks.iter().find(|t| t.id == track_id)
                .with_context(|| format!("audio track `{track_id}` not found"))?
                .track_id.clone().filter(|g| !g.is_empty());
            for track in doc.audio_tracks.iter_mut()
                .filter(|t| t.id == track_id || (group.is_some() && t.track_id == group))
            {
                crate::clip_sound::set_track_line(track, line.clone());
            }
            Ok(("Change sound volume".to_string(), Some(track_id)))
        }
        DocumentCommand::ToggleMuteRecording {
            start_sec,
            end_sec,
            reason,
        } => {
            if !start_sec.is_finite()
                || !end_sec.is_finite()
                || start_sec < 0.0
                || end_sec <= start_sec
            {
                bail!("invalid mute range [{start_sec}, {end_sec}]");
            }
            if let Some(pos) = doc.timeline.mute_ranges.iter().position(|r| {
                (r.start_sec - start_sec).abs() < 1e-3 && (r.end_sec - end_sec).abs() < 1e-3
            }) {
                doc.timeline.mute_ranges.remove(pos);
                Ok(("Unmute recording range".to_string(), None))
            } else {
                doc.timeline.mute_ranges.push(AxcutRange {
                    start_sec,
                    end_sec,
                    reason: reason.unwrap_or_else(|| "Muted".to_string()),
                });
                Ok(("Mute recording range".to_string(), None))
            }
        }

        DocumentCommand::UpdateTranscriptWord {
            asset_id,
            word_id,
            text,
        } => {
            // Duplicating a clip keeps word IDs stable. Never use an ambiguous
            // word ID to patch every occurrence, even in a legacy command.
            let mut candidates = doc.transcripts.iter().chain(&doc.transcript)
                .filter(|tr| asset_id.as_ref().is_none_or(|id| &tr.asset_id == id))
                .filter_map(|tr| {
                    let word = tr.words.iter().find(|w| w.id == word_id)?;
                    Some((&tr.asset_id, word))
                });
            let (id, word) = candidates.next()
                .with_context(|| format!("transcript word `{word_id}` not found"))?;
            if candidates.any(|(other, _)| other != id) {
                bail!("Ambiguous transcript word. Specify its clip or asset.");
            }
            let target = id.clone();
            let inserted = word_occurrence(doc, &target, word.start_sec, word.end_sec)?
                .is_some_and(AxcutClip::is_synth_speech);
            for tr in doc.transcripts.iter_mut().chain(&mut doc.transcript)
                .filter(|tr| tr.asset_id == target)
            {
                let Some(w) = tr.words.iter_mut().find(|w| w.id == word_id) else { continue };
                if !inserted && !matches!(w.source, Some(WordSource::Synth | WordSource::Retake)) {
                    w.original_text.get_or_insert_with(|| w.text.clone());
                    w.source = Some(WordSource::User);
                }
                w.text.clone_from(&text);
                for seg in &mut tr.segments {
                    if seg.word_ids.iter().any(|id| id == &word_id) {
                        seg.text = seg.word_ids.iter()
                            .filter_map(|wid| tr.words.iter().find(|w| w.id == *wid))
                            .map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
                    }
                }
            }
            sync_asset_words(doc, &target);
            Ok(("Update transcript word".to_string(), Some(word_id)))
        }

        DocumentCommand::UpdateShaderEffect {
            range_id,
            effect_id,
            param_key,
            value,
        } => {
            let ranges = doc
                .shader_effect_ranges
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("document has no shaderEffectRanges"))?;
            let range = ranges
                .iter_mut()
                .find(|r| match &range_id {
                    Some(rid) => &r.id == rid && r.effect_id == effect_id,
                    None => r.effect_id == effect_id,
                })
                .ok_or_else(|| anyhow::anyhow!("shader effect range `{effect_id}` not found"))?;
            range.values.insert(param_key, value);
            let rid = range.id.clone();
            Ok(("Update shader effect".to_string(), Some(rid)))
        }

        DocumentCommand::AddShaderEffect {
            start_ms,
            end_ms,
            effect_id,
            definition,
            values,
            animate,
            target,
        } => {
            if !start_ms.is_finite() || !end_ms.is_finite() || start_ms < 0.0 || end_ms <= start_ms
            {
                bail!("invalid shader effect range [{start_ms}, {end_ms}]");
            }
            let (resolved_effect_id, created_def) = match (effect_id, definition) {
                (Some(_), Some(_)) | (None, None) => {
                    bail!("provide either `effectId` or `definition`, not both");
                }
                (Some(eid), None) => {
                    let exists = doc
                        .shader_effects
                        .as_ref()
                        .is_some_and(|list| list.iter().any(|e| e.id == eid));
                    if !exists {
                        bail!("unknown shader effect `{eid}`");
                    }
                    (eid, None)
                }
                (None, Some(mut def)) => {
                    if def.id.trim().is_empty() {
                        def.id = next_unique_id("fx");
                    }
                    if def.contract == 0 {
                        def.contract = 1;
                    }
                    let id = def.id.clone();
                    (id, Some(def))
                }
            };
            let existing_ranges = doc.shader_effect_ranges.as_deref().unwrap_or(&[]);
            if let Some(conflict) = existing_ranges
                .iter()
                .find(|r| r.start_ms < end_ms - 0.5 && r.end_ms > start_ms + 0.5)
            {
                bail!(
                    "shader effect range [{start_ms}, {end_ms}] overlaps existing range `{}`",
                    conflict.id
                );
            }
            let range_id = next_unique_id("fxr");
            let base = AxcutShaderEffectRange {
                id: range_id.clone(),
                start_ms,
                end_ms,
                clip_id: None,
                source_start_sec: None,
                source_end_sec: None,
                effect_id: resolved_effect_id,
                values,
                animate: animate.filter(|m| !m.is_empty()),
                target,
            };
            let parts = pills::region_fragments(
                &doc.timeline.clips,
                &base,
                SpanBounds {
                    start: start_ms / 1000.0,
                    end: end_ms / 1000.0,
                },
            );
            if !doc.timeline.clips.is_empty() && parts.is_empty() {
                bail!("shader effect range [{start_ms}, {end_ms}] covers no playable clip");
            }
            if let Some(def) = created_def {
                doc.shader_effects.get_or_insert_with(Vec::new).push(def);
            }
            let ranges = doc.shader_effect_ranges.get_or_insert_with(Vec::new);
            let created_id = if parts.is_empty() {
                ranges.push(base);
                range_id
            } else {
                let first_id = parts[0].id.clone();
                ranges.extend(parts);
                first_id
            };
            Ok(("Add shader effect".to_string(), Some(created_id)))
        }

        DocumentCommand::UpdateShaderEffectRange {
            range_id,
            start_ms,
            end_ms,
            values,
            animate,
            target,
        } => {
            let ranges = doc
                .shader_effect_ranges
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("document has no shaderEffectRanges"))?;
            let pill = pills::region_pills(ranges)
                .into_iter()
                .find(|p| p.ids.iter().any(|id| id == &range_id))
                .ok_or_else(|| anyhow::anyhow!("shader effect range `{range_id}` not found"))?;
            let pill_ids: HashSet<String> = pill.ids.iter().cloned().collect();
            let cur_start = (pill.start * 1000.0).round();
            let cur_end = (pill.end * 1000.0).round();
            let new_start = start_ms.unwrap_or(cur_start);
            let new_end = end_ms.unwrap_or(cur_end);
            if !new_start.is_finite()
                || !new_end.is_finite()
                || new_start < 0.0
                || new_end <= new_start
            {
                bail!("invalid shader effect range [{new_start}, {new_end}]");
            }
            if let Some(conflict) = ranges.iter().find(|r| {
                !pill_ids.contains(&r.id)
                    && r.start_ms < new_end - 0.5
                    && r.end_ms > new_start + 0.5
            }) {
                bail!(
                    "shader effect range [{new_start}, {new_end}] overlaps existing range `{}`",
                    conflict.id
                );
            }
            let mut template = pill.member;
            if let Some(vals) = values {
                for (k, v) in vals {
                    template.values.insert(k, v);
                }
            }
            if let Some(anim) = animate {
                let mut merged = template.animate.unwrap_or_default();
                for (k, track) in anim {
                    if track.is_empty() {
                        merged.remove(&k);
                    } else {
                        merged.insert(k, track);
                    }
                }
                template.animate = (!merged.is_empty()).then_some(merged);
            }
            if let Some(t) = target {
                template.target = t;
            }
            let moved = start_ms.is_some() || end_ms.is_some();
            if moved {
                template.start_ms = new_start;
                template.end_ms = new_end;
                let parts = pills::region_fragments(
                    &doc.timeline.clips,
                    &template,
                    SpanBounds {
                        start: new_start / 1000.0,
                        end: new_end / 1000.0,
                    },
                );
                if !doc.timeline.clips.is_empty() && parts.is_empty() {
                    bail!("shader effect range [{new_start}, {new_end}] covers no playable clip");
                }
                ranges.retain(|r| !pill_ids.contains(&r.id));
                if parts.is_empty() {
                    let id = template.id.clone();
                    ranges.push(template);
                    return Ok(("Update shader effect range".to_string(), Some(id)));
                }
                let first_id = parts[0].id.clone();
                ranges.extend(parts);
                return Ok(("Update shader effect range".to_string(), Some(first_id)));
            }
            for r in ranges.iter_mut().filter(|r| pill_ids.contains(&r.id)) {
                r.values.clone_from(&template.values);
                r.animate.clone_from(&template.animate);
                r.target = template.target;
            }
            Ok(("Update shader effect range".to_string(), Some(range_id)))
        }

        DocumentCommand::UpdateShaderEffectDefinition {
            effect_id,
            name,
            description,
            code,
            params,
            image,
            cost,
        } => {
            let effects = doc
                .shader_effects
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("document has no shaderEffects"))?;
            let effect = effects
                .iter_mut()
                .find(|e| e.id == effect_id)
                .ok_or_else(|| anyhow::anyhow!("shader effect `{effect_id}` not found"))?;
            if let Some(n) = name {
                effect.name = n;
            }
            if let Some(d) = description {
                effect.description = d;
            }
            if let Some(c) = code {
                effect.code = c;
            }
            let new_params = params.clone();
            if let Some(p) = params {
                effect.params = p;
            }
            if let Some(img) = image {
                effect.image = img;
            }
            if let Some(c) = cost {
                effect.cost = Some(c);
            }
            if let Some(valid_params) = new_params {
                let valid_names: HashSet<String> =
                    valid_params.iter().map(|p| p.name().to_owned()).collect();
                for r in doc
                    .shader_effect_ranges
                    .iter_mut()
                    .flatten()
                    .filter(|r| r.effect_id == effect_id)
                {
                    r.values.retain(|k, _| valid_names.contains(k));
                    if let Some(anim) = &mut r.animate {
                        anim.retain(|k, _| valid_names.contains(k));
                        if anim.is_empty() {
                            r.animate = None;
                        }
                    }
                }
            }
            Ok((
                "Update shader effect definition".to_string(),
                Some(effect_id),
            ))
        }

        DocumentCommand::RemoveShaderEffectRange { range_id } => {
            let removed = doc
                .shader_effect_ranges
                .as_mut()
                .is_some_and(|ranges| pills::remove_region_pill(ranges, &range_id));
            if !removed {
                bail!("shader effect range `{range_id}` not found");
            }
            crate::ai::prune_unused_shader_effects(doc);
            Ok(("Remove shader effect".to_string(), Some(range_id)))
        }

        DocumentCommand::InsertTtsWord {
            asset_id,
            after_word_id,
            text,
            start_sec,
            end_sec,
        } => {
            if !start_sec.is_finite()
                || !end_sec.is_finite()
                || start_sec < 0.0
                || end_sec <= start_sec
            {
                bail!("invalid TTS word span [{start_sec}, {end_sec}]");
            }
            word_occurrence(doc, &asset_id, start_sec, end_sec)?;
            let new_word_id = next_unique_id("tts_w");
            let mut inserted = false;

            let mut apply_to = |tr: &mut crate::document::AxcutTranscript| {
                if tr.asset_id != asset_id {
                    return;
                }
                let seg_id = after_word_id
                    .as_deref()
                    .and_then(|aid| tr.words.iter().find(|w| w.id == aid))
                    .map(|w| w.segment_id.clone())
                    .or_else(|| tr.segments.first().map(|s| s.id.clone()))
                    .unwrap_or_else(|| "seg_1".to_string());

                let word = AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: new_word_id.clone(),
                    segment_id: seg_id.clone(),
                    start_sec,
                    end_sec,
                    text: text.clone(),
                    original_text: None,
                    source: Some(WordSource::Synth),
                };

                if let Some(after_id) = after_word_id.as_deref() {
                    if let Some(pos) = tr.words.iter().position(|w| w.id == after_id) {
                        tr.words.insert(pos + 1, word);
                    } else {
                        tr.words.push(word);
                    }
                } else {
                    tr.words.push(word);
                }

                if let Some(seg) = tr.segments.iter_mut().find(|s| s.id == seg_id) {
                    if let Some(after_id) = after_word_id.as_deref() {
                        if let Some(pos) = seg.word_ids.iter().position(|id| id == after_id) {
                            seg.word_ids.insert(pos + 1, new_word_id.clone());
                        } else {
                            seg.word_ids.push(new_word_id.clone());
                        }
                    } else {
                        seg.word_ids.push(new_word_id.clone());
                    }
                    let joined: Vec<&str> = seg
                        .word_ids
                        .iter()
                        .filter_map(|wid| tr.words.iter().find(|w| &w.id == wid))
                        .map(|w| w.text.as_str())
                        .collect();
                    if !joined.is_empty() {
                        seg.text = joined.join(" ");
                    }
                }
                inserted = true;
            };

            for tr in &mut doc.transcripts {
                apply_to(tr);
            }
            if let Some(tr) = &mut doc.transcript {
                apply_to(tr);
            }
            if !inserted {
                bail!("no transcript found for asset `{asset_id}`");
            }
            sync_asset_words(doc, &asset_id);
            Ok(("Insert TTS word".to_string(), Some(new_word_id)))
        }

        DocumentCommand::MoveOrResizeZoomRegion {
            id,
            start_ms,
            end_ms,
        } => {
            if !start_ms.is_finite() || !end_ms.is_finite() || start_ms < 0.0 || end_ms <= start_ms
            {
                bail!("invalid zoom range [{start_ms}, {end_ms}]");
            }
            let primary_id = pills::replace_region(
                &mut doc.zoom_ranges,
                &doc.timeline.clips,
                &id,
                SpanBounds {
                    start: start_ms / 1000.0,
                    end: end_ms / 1000.0,
                },
                true,
            )?;
            Ok(("Move or resize zoom".to_string(), Some(primary_id)))
        }

        DocumentCommand::MoveOrResizeAnnotation {
            id,
            start_ms,
            end_ms,
        } => {
            if !start_ms.is_finite() || !end_ms.is_finite() || start_ms < 0.0 || end_ms <= start_ms
            {
                bail!("invalid annotation range [{start_ms}, {end_ms}]");
            }
            let primary_id = pills::replace_region(
                &mut doc.annotations,
                &doc.timeline.clips,
                &id,
                SpanBounds {
                    start: start_ms / 1000.0,
                    end: end_ms / 1000.0,
                },
                false,
            )?;
            Ok(("Move or resize annotation".to_string(), Some(primary_id)))
        }

        DocumentCommand::MoveOrResizeSpeedRange {
            index,
            start_sec,
            end_sec,
        } => {
            if !start_sec.is_finite()
                || !end_sec.is_finite()
                || start_sec < 0.0
                || end_sec <= start_sec
            {
                bail!("invalid speed range [{start_sec}, {end_sec}]");
            }
            if doc.timeline.speed_ranges.is_empty() {
                doc.timeline.speed_ranges = crate::audio_live::doc_speed_spans(doc)
                    .into_iter()
                    .map(|sp| AxcutRange {
                        start_sec: sp.start_sec,
                        end_sec: sp.end_sec,
                        reason: format!("{}×", sp.speed),
                    })
                    .collect();
            }
            if index >= doc.timeline.speed_ranges.len() {
                bail!("speed range index {index} out of bounds");
            }
            let target_id = format!("speed_{index}");
            let groups = pills::speed_pills(&doc.timeline.speed_ranges);
            let Some(pill) = groups.iter().find(|g| g.ids.iter().any(|x| x == &target_id)) else {
                bail!("speed range `{target_id}` not found");
            };
            let total_dur = crate::timeline::total_virtual_duration(&doc.timeline.clips);
            let desired = SpanBounds {
                start: start_sec.max(0.0),
                end: if total_dur > 0.0 {
                    end_sec.min(total_dur)
                } else {
                    end_sec
                },
            };
            let walls: Vec<SpanBounds> = groups
                .iter()
                .filter(|g| !g.ids.iter().any(|x| x == &target_id))
                .map(|g| SpanBounds {
                    start: g.start,
                    end: g.end,
                })
                .collect();
            let span = crate::timeline::clamp_span_against_neighbours(
                desired,
                &walls,
                SpanBounds {
                    start: pill.start,
                    end: pill.end,
                },
            );
            if span.end <= span.start {
                bail!("speed range [{start_sec}, {end_sec}] collapsed against bounds or neighbour");
            }
            let mut indices: Vec<usize> = pill
                .ids
                .iter()
                .filter_map(|s| s.strip_prefix("speed_").and_then(|n| n.parse().ok()))
                .collect();
            indices.sort_unstable();
            let Some((&primary_idx, others)) = indices.split_first() else {
                bail!("speed range `{target_id}` not found");
            };
            for &i in others.iter().rev() {
                doc.timeline.speed_ranges.remove(i);
            }
            let range = &mut doc.timeline.speed_ranges[primary_idx];
            range.start_sec = span.start;
            range.end_sec = span.end;
            pills::sync_speed_cache(doc);
            Ok((
                "Move or resize speed range".to_string(),
                Some(format!("speed_{primary_idx}")),
            ))
        }

        DocumentCommand::MoveOrResizeTrimRange {
            id,
            start_sec,
            end_sec,
        } => {
            if !start_sec.is_finite()
                || !end_sec.is_finite()
                || start_sec < 0.0
                || end_sec <= start_sec
            {
                bail!("invalid trim range [{start_sec}, {end_sec}]");
            }
            if doc.timeline.trim_ranges.iter().any(|t| t.clip_id.is_none()) {
                pills::prepare_clip_edit(doc);
            }
            let groups = pills::trim_pills(doc);
            let Some(pill) = groups.iter().find(|g| g.ids.iter().any(|x| x == &id)) else {
                bail!("trim range `{id}` not found");
            };
            let mut template = doc
                .timeline
                .trim_ranges
                .iter()
                .find(|t| t.id == id)
                .or_else(|| {
                    doc.timeline
                        .trim_ranges
                        .iter()
                        .find(|t| pill.ids.contains(&t.id))
                })
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("trim range `{id}` not found"))?;
            let total_dur = crate::timeline::total_virtual_duration(&doc.timeline.clips);
            let desired = SpanBounds {
                start: start_sec.max(0.0),
                end: if total_dur > 0.0 {
                    end_sec.min(total_dur)
                } else {
                    end_sec
                },
            };
            let walls: Vec<SpanBounds> = groups
                .iter()
                .filter(|g| !g.ids.iter().any(|x| x == &id))
                .map(|g| SpanBounds {
                    start: g.start,
                    end: g.end,
                })
                .collect();
            let span = crate::timeline::clamp_span_against_neighbours(
                desired,
                &walls,
                SpanBounds {
                    start: pill.start,
                    end: pill.end,
                },
            );
            if span.end <= span.start {
                bail!("trim range [{start_sec}, {end_sec}] collapsed against bounds or neighbour");
            }
            template.id = id.clone();
            let parts = pills::trim_fragments(&doc.timeline.clips, &template, span);
            if total_dur > 0.0 && parts.is_empty() {
                bail!("trim range [{start_sec}, {end_sec}] covers no playable clip");
            }
            let pill_ids: HashSet<String> = pill.ids.iter().cloned().collect();
            let mut affected_clips = std::collections::BTreeSet::new();
            doc.timeline.trim_ranges.retain(|t| {
                if !pill_ids.contains(&t.id) {
                    return true;
                }
                if let Some(cid) = &t.clip_id {
                    affected_clips.insert(cid.clone());
                }
                false
            });
            let primary_id = if parts.is_empty() {
                template.start_sec = span.start;
                template.end_sec = span.end;
                let tid = template.id.clone();
                doc.timeline.trim_ranges.push(template);
                tid
            } else {
                let first_id = parts[0].id.clone();
                doc.timeline.trim_ranges.extend(parts);
                first_id
            };
            for cid in affected_clips {
                let _ = crate::narration::rejoin_word_fragments(doc, &cid);
            }
            Ok(("Move or resize trim".to_string(), Some(primary_id)))
        }

        DocumentCommand::AddLayoutChange {
            time_sec,
            preset,
            pip_anchor,
        } => {
            if !time_sec.is_finite() || time_sec < 0.0 {
                bail!("invalid layout change time {time_sec}");
            }
            let next = crate::layout_regions::add_layout_change_with_anchor(
                doc,
                time_sec,
                preset,
                pip_anchor,
            );
            let runs = crate::layout_regions::layout_runs(&next);
            let created_id = runs
                .iter()
                .find(|r| time_sec >= r.start && time_sec < r.end)
                .or_else(|| runs.last().filter(|r| (time_sec - r.end).abs() <= 0.05))
                .and_then(|r| r.ids.first().cloned());
            *doc = next;
            Ok(("Add layout change".to_string(), created_id))
        }

        DocumentCommand::SetLayoutPreset {
            id,
            preset,
            pip_anchor,
        } => {
            let runs = crate::layout_regions::layout_runs(doc);
            if !runs.iter().any(|r| r.ids.iter().any(|x| x == &id)) {
                bail!("layout region `{id}` not found");
            }
            let next = crate::layout_regions::set_layout_segment(doc, &id, preset, pip_anchor);
            *doc = next;
            Ok(("Set layout preset".to_string(), Some(id)))
        }

        DocumentCommand::MoveLayoutBoundary { id, time_sec } => {
            if !time_sec.is_finite() || time_sec < 0.0 {
                bail!("invalid layout boundary time {time_sec}");
            }
            let runs = crate::layout_regions::layout_runs(doc);
            if !runs.iter().any(|r| r.ids.iter().any(|x| x == &id)) {
                bail!("layout region `{id}` not found");
            }
            let next = crate::layout_regions::move_layout_boundary(doc, &id, time_sec);
            *doc = next;
            Ok(("Move layout boundary".to_string(), Some(id)))
        }

        DocumentCommand::RemoveLayoutChange { id } => {
            let runs = crate::layout_regions::layout_runs(doc);
            if !runs.iter().any(|r| r.ids.iter().any(|x| x == &id)) {
                bail!("layout region `{id}` not found");
            }
            let next = crate::layout_regions::remove_layout_change(doc, &id);
            *doc = next;
            Ok(("Remove layout change".to_string(), Some(id)))
        }

        DocumentCommand::UpdateZoomRegion {
            id,
            sibling_ids,
            patch,
        } => {
            let mut targets: HashSet<&str> = HashSet::with_capacity(sibling_ids.len() + 1);
            targets.insert(id.as_str());
            for sib in &sibling_ids {
                targets.insert(sib.as_str());
            }
            let mut matched = false;
            for z in &mut doc.zoom_ranges {
                if !targets.contains(z.id.as_str()) {
                    continue;
                }
                matched = true;
                if let Some(depth) = patch.depth {
                    z.depth = depth.clamp(1, 6);
                }
                if let Some(focus) = patch.focus {
                    if focus.cx.is_finite() && focus.cy.is_finite() {
                        z.focus = ZoomFocus {
                            cx: focus.cx.clamp(0.0, 1.0),
                            cy: focus.cy.clamp(0.0, 1.0),
                        };
                    }
                }
                if let Some(focus_mode) = patch.focus_mode {
                    z.focus_mode = focus_mode;
                }
                if let Some(rotation_preset) = patch.rotation_preset {
                    crate::style_math::apply_zoom_rotation_preset(z, rotation_preset);
                }
                if let Some(custom_scale) = patch.custom_scale {
                    z.custom_scale = custom_scale.filter(|s| s.is_finite() && *s > 0.0);
                }
                if let Some(source) = patch.source {
                    z.source = source;
                }
                if let Some(hide_cursor) = patch.hide_cursor {
                    z.hide_cursor = hide_cursor;
                }
            }
            if !matched {
                bail!("zoom region `{id}` not found");
            }
            Ok(("Update zoom region".to_string(), Some(id)))
        }

        DocumentCommand::RemoveZoomRegion { id } => {
            if !pills::remove_region_pill(&mut doc.zoom_ranges, &id) {
                bail!("zoom region `{id}` not found");
            }
            Ok(("Remove zoom region".to_string(), Some(id)))
        }

        DocumentCommand::UpdateAnnotation {
            id,
            sibling_ids,
            patch,
        } => {
            let mut targets: HashSet<&str> = HashSet::with_capacity(sibling_ids.len() + 1);
            targets.insert(id.as_str());
            for sib in &sibling_ids {
                targets.insert(sib.as_str());
            }
            let mut matched = false;
            for ann in &mut doc.annotations {
                if !targets.contains(ann.id.as_str()) {
                    continue;
                }
                matched = true;
                if let Some(content) = &patch.content {
                    ann.content = content.clone();
                }
                if let Some(text_content) = &patch.text_content {
                    ann.text_content = text_content.clone();
                }
                if let Some(image_content) = &patch.image_content {
                    ann.image_content = image_content.clone();
                }
                if let Some(space) = &patch.space {
                    ann.space = space.clone();
                }
                if let Some(position) = patch.position {
                    ann.position = position;
                }
                if let Some(size) = patch.size {
                    ann.size = size;
                }
                if let Some(style) = &patch.style {
                    ann.style = style.clone();
                }
                if let Some(z_index) = patch.z_index {
                    ann.z_index = z_index;
                }
                if let Some(figure_data) = &patch.figure_data {
                    ann.figure_data = figure_data.clone();
                }
                if let Some(blur_data) = &patch.blur_data {
                    ann.blur_data = blur_data.clone();
                }
            }
            if !matched {
                bail!("annotation `{id}` not found");
            }
            Ok(("Update annotation".to_string(), Some(id)))
        }

        DocumentCommand::ReanchorAnnotation { id, at_sec } => {
            crate::annotation_space::reanchor(doc, &id, at_sec);
            Ok(("Update annotation".to_string(), Some(id)))
        }

        DocumentCommand::RefitAnnotations { from_aspect, to_aspect } => {
            crate::annotation_space::refit(doc, from_aspect, to_aspect);
            Ok(("Update annotation".to_string(), None))
        }

        DocumentCommand::RemoveAnnotation { id } => {
            if !pills::remove_region_pill(&mut doc.annotations, &id) {
                bail!("annotation `{id}` not found");
            }
            Ok(("Remove annotation".to_string(), Some(id)))
        }

        DocumentCommand::SetSpeedRangeMultiplier { index, speed } => {
            if !speed.is_finite() || !(0.25..=16.0).contains(&speed) {
                bail!("invalid speed multiplier {speed}");
            }
            if doc.timeline.speed_ranges.is_empty() {
                doc.timeline.speed_ranges = crate::audio_live::doc_speed_spans(doc)
                    .into_iter()
                    .map(|sp| AxcutRange {
                        start_sec: sp.start_sec,
                        end_sec: sp.end_sec,
                        reason: format!("{}x", sp.speed),
                    })
                    .collect();
            }
            let Some(range) = doc.timeline.speed_ranges.get_mut(index) else {
                bail!("speed range index {index} out of bounds");
            };
            range.reason = format!("{speed}x");
            Ok(("Set speed multiplier".to_string(), None))
        }

        DocumentCommand::RemoveSpeedRange { index } => {
            if doc.timeline.speed_ranges.is_empty() {
                doc.timeline.speed_ranges = crate::audio_live::doc_speed_spans(doc)
                    .into_iter()
                    .map(|sp| AxcutRange {
                        start_sec: sp.start_sec,
                        end_sec: sp.end_sec,
                        reason: format!("{}x", sp.speed),
                    })
                    .collect();
            }
            if index >= doc.timeline.speed_ranges.len() {
                bail!("speed range index {index} out of bounds");
            }
            doc.timeline.speed_ranges.remove(index);
            Ok(("Remove speed range".to_string(), None))
        }

        DocumentCommand::RemoveTrimRange { id } => {
            if !pills::remove_trim_pill(doc, &id) {
                bail!("trim range `{id}` not found");
            }
            Ok(("Remove trim range".to_string(), Some(id)))
        }

        DocumentCommand::AddTimelineMarker {
            asset_id,
            t_ms,
            label,
            color,
        } => {
            let Some(norm_ms) = crate::markers::normalize_marker_ms(t_ms) else {
                bail!("invalid marker timestamp {t_ms}");
            };
            let resolved_asset = if !asset_id.trim().is_empty() {
                asset_id
            } else {
                doc.project
                    .primary_asset_id
                    .clone()
                    .or_else(|| doc.assets.first().map(|a| a.id.clone()))
                    .context("no asset available for timeline marker")?
            };
            let id = next_unique_id("mkr");
            doc.markers.push(crate::markers::AxcutTimelineMarker {
                id: id.clone(),
                asset_id: resolved_asset,
                t_ms: norm_ms,
                label: label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                color: color
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            });
            doc.markers.sort_by(|a, b| a.t_ms.total_cmp(&b.t_ms));
            Ok(("Add timeline marker".to_string(), Some(id)))
        }

        DocumentCommand::UpdateTimelineMarker {
            id,
            t_ms,
            label,
            color,
        } => {
            // Materialize any legacy markers before mutating so Undo/Redo stays consistent.
            if !doc.markers.iter().any(|m| m.id == id) {
                let merged = crate::markers::collect_document_markers(doc);
                if merged.iter().any(|m| m.id == id) {
                    doc.markers = merged;
                    if let Some(map) = doc.legacy_editor.as_mut().and_then(|v| v.as_object_mut()) {
                        map.remove("timelineMarkers");
                    }
                }
            }
            let Some(marker) = doc.markers.iter_mut().find(|m| m.id == id) else {
                bail!("timeline marker `{id}` not found");
            };
            if let Some(ms) = t_ms {
                let Some(norm_ms) = crate::markers::normalize_marker_ms(ms) else {
                    bail!("invalid marker timestamp {ms}");
                };
                marker.t_ms = norm_ms;
            }
            if let Some(next_label) = label {
                marker.label = next_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            if let Some(next_color) = color {
                marker.color = next_color
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            doc.markers.sort_by(|a, b| a.t_ms.total_cmp(&b.t_ms));
            Ok(("Update timeline marker".to_string(), Some(id)))
        }

        DocumentCommand::RemoveTimelineMarker { id } => {
            if !doc.markers.iter().any(|m| m.id == id) {
                let merged = crate::markers::collect_document_markers(doc);
                if merged.iter().any(|m| m.id == id) {
                    doc.markers = merged;
                    if let Some(map) = doc.legacy_editor.as_mut().and_then(|v| v.as_object_mut()) {
                        map.remove("timelineMarkers");
                    }
                }
            }
            let before = doc.markers.len();
            doc.markers.retain(|m| m.id != id);
            if doc.markers.len() == before {
                bail!("timeline marker `{id}` not found");
            }
            Ok(("Remove timeline marker".to_string(), Some(id)))
        }

        DocumentCommand::SetKeystrokeSettings { settings } => {
            crate::keystrokes::write_keystroke_settings(doc, &settings);
            Ok(("Update keystroke overlay settings".to_string(), None))
        }

        DocumentCommand::RemoveAllTranscriptSilences => {
            let cuts = crate::transcript_ops::collect_transcript_silence_cuts(doc);
            let trims = crate::silence_detect::silence_cuts_to_trim_ranges(&cuts);
            if trims.is_empty() {
                bail!("no remaining transcript silences to remove");
            }
            let count = trims.len();
            let first_id = trims.first().map(|t| t.id.clone());
            doc.timeline.trim_ranges.extend(trims);
            Ok((format!("Remove all silences ({count})"), first_id))
        }

        DocumentCommand::ApplyAudioSilenceCuts { cuts } => {
            let trims = crate::silence_detect::silence_cuts_to_trim_ranges(&cuts);
            if trims.is_empty() {
                bail!("no audio silence cuts to apply");
            }
            let count = trims.len();
            let first_id = trims.first().map(|t| t.id.clone());
            doc.timeline.trim_ranges.extend(trims);
            Ok((format!("Cut audio silences ({count})"), first_id))
        }

        DocumentCommand::SetLegacyEditorKeys { patch } => {
            let entry = doc
                .legacy_editor
                .get_or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
            let Some(map) = entry.as_object_mut() else {
                bail!("legacyEditor must be a JSON object");
            };
            for (k, v_opt) in patch {
                match v_opt {
                    Some(v) => {
                        map.insert(k, v);
                    }
                    None => {
                        map.remove(&k);
                    }
                }
            }
            Ok(("Update editor settings".to_string(), None))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutTranscript, AxcutTranscriptSegment,
        TranscriptSegmentKind,
    };

    fn fixture_doc() -> AxcutDocument {
        let mut doc = create_empty_document("cmd_p", "Command Test", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(20.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.project.primary_asset_id = Some("a1".into());
        doc.timeline.clips.push(AxcutClip {
            id: "clip_1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(20.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 20.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        let tr = AxcutTranscript {
            asset_id: "a1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "seg_1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.0,
                end_sec: 2.0,
                text: "helo world".into(),
                word_ids: vec!["w1".into(), "w2".into()],
            }],
            words: vec![
                AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w1".into(),
                    segment_id: "seg_1".into(),
                    start_sec: 0.1,
                    end_sec: 0.5,
                    text: "helo".into(),
                    original_text: None,
                    source: None,
                },
                AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: "w2".into(),
                    segment_id: "seg_1".into(),
                    start_sec: 0.6,
                    end_sec: 1.0,
                    text: "world".into(),
                    original_text: None,
                    source: None,
                },
            ],
        };
        doc.transcripts.push(tr.clone());
        doc.transcript = Some(tr);
        doc
    }

    #[test]
    fn narration_dsl_is_a_single_undoable_command() {
        let mut doc = fixture_doc();
        let original = doc.clone();
        let mut history = CommandHistory::default();
        let wire = serde_json::json!({
            "type": "editNarration",
            "edit": {"op": "duplicate", "clipId": "clip_1"}
        });
        let cmd: DocumentCommand = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&cmd).unwrap(), wire);
        history.apply(&mut doc, cmd).unwrap();
        assert_eq!(doc.timeline.clips.len(), 2);
        let duplicated = doc.clone();
        history.undo(&mut doc).unwrap();
        assert_eq!(doc, original);
        history.redo(&mut doc).unwrap();
        assert_eq!(doc, duplicated);
    }

    #[test]
    fn duplicating_a_clip_leaves_its_music_alone() {
        let mut doc = fixture_doc();
        for kind in ["music", "voiceover"] {
            doc.audio_tracks.push(serde_json::from_value(serde_json::json!({
                "id": kind, "assetId": "a1", "kind": kind, "clipId": "clip_1",
                "startMs": 0, "endMs": 500, "durationSec": 0.5
            })).unwrap());
        }
        crate::narration_clips::duplicate_clip(&mut doc, "clip_1").unwrap();
        let count = |kind| doc.audio_tracks.iter().filter(|t| t.kind == kind).count();
        assert_eq!((count(AudioTrackKind::Music), count(AudioTrackKind::Voiceover)), (1, 2));
    }

    #[test]
    fn ambiguous_caption_and_tts_commands_leave_duplicates_untouched() {
        let mut doc = fixture_doc();
        crate::narration_clips::duplicate_clip(&mut doc, "clip_1").unwrap();
        let original = doc.clone();
        for edit in [
            DocumentCommand::UpdateTranscriptWord {
                asset_id: Some("a1".into()),
                word_id: "w1".into(),
                text: "hello".into(),
            },
            DocumentCommand::InsertTtsWord {
                asset_id: "a1".into(),
                after_word_id: Some("w1".into()),
                text: "dear".into(),
                start_sec: 0.51,
                end_sec: 0.59,
            },
        ] {
            let error = apply_command_raw(&mut doc, edit).unwrap_err();
            assert!(error.to_string().contains("clip"));
            assert_eq!(doc, original);
        }
    }

    #[test]
    fn source_wide_legacy_cut_is_editable_at_every_occurrence_after_reorder() {
        let mut doc = fixture_doc();
        let duplicate = AxcutClip {
            id: "dup".into(),
            timeline_start_sec: 20.,
            timeline_end_sec: 40.,
            ..doc.timeline.clips[0].clone()
        };
        doc.timeline.clips.push(duplicate);
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: "legacy".into(),
            asset_id: "a1".into(),
            clip_id: None,
            start_sec: 4.,
            end_sec: 6.,
            reason: "legacy".into(),
            origin: RegionOrigin::User,
        });
        apply_command_raw(
            &mut doc,
            DocumentCommand::ReorderClip { clip_id: "dup".into(), to_index: 0 },
        ).unwrap();
        let groups = pills::trim_pills(&doc);
        assert_eq!(groups.len(), 2);
        assert_eq!((groups[0].start, groups[1].start), (4., 24.));
        assert_eq!(groups[1].ids, ["legacy"]);
        assert!(pills::remove_trim_pill(&mut doc, &groups[0].ids[0]));
        assert_eq!(doc.timeline.trim_ranges.len(), 1);
        assert_eq!(doc.timeline.trim_ranges[0].clip_id.as_deref(), Some("clip_1"));
    }

    #[test]
    fn splitting_keeps_one_speed_pill_and_refreshes_both_legacy_anchors() {
        let mut doc = fixture_doc();
        doc.timeline.speed_ranges.push(AxcutRange {
            start_sec: 6.,
            end_sec: 12.,
            reason: "2×".into(),
        });
        let (_, second) = apply_command_raw(
            &mut doc,
            DocumentCommand::SplitClip { clip_id: "clip_1".into(), at_timeline_sec: 8. },
        ).unwrap();
        assert_eq!(pills::speed_pills(&doc.timeline.speed_ranges).len(), 1);
        let rows = doc.legacy_editor.as_ref().unwrap()["speedRegions"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["clipId"], "clip_1");
        assert_eq!(rows[0]["sourceEndSec"], 8.);
        assert_eq!(rows[1]["clipId"], second.unwrap());
        assert_eq!(rows[1]["sourceStartSec"], 8.);
        assert_eq!(rows[1]["endMs"], 12000.);
    }

    #[test]
    fn undo_redo_and_all_editing_commands() {
        let mut doc = fixture_doc();
        let mut hist = CommandHistory::default();

        // 1. Split clip at 8s -> 2 contiguous clips
        let o1 = hist
            .apply(
                &mut doc,
                DocumentCommand::SplitClip {
                    clip_id: "clip_1".into(),
                    at_timeline_sec: 8.0,
                },
            )
            .unwrap();
        assert!(o1.can_undo);
        assert_eq!(doc.timeline.clips.len(), 2);
        assert!((doc.timeline.clips[0].timeline_end_sec - 8.0).abs() < 1e-6);

        // 2. Undo split -> back to 1 clip, then Redo -> 2 clips
        assert_eq!(hist.undo(&mut doc).as_deref(), Some("Split clip"));
        assert_eq!(doc.timeline.clips.len(), 1);
        assert!(hist.can_redo());
        assert_eq!(hist.redo(&mut doc).as_deref(), Some("Split clip"));
        assert_eq!(doc.timeline.clips.len(), 2);

        // 3. Add zoom, annotation, audio track, mute range, word edit, TTS word
        hist.apply(
            &mut doc,
            DocumentCommand::AddZoomRegion {
                start_ms: 1000.0,
                end_ms: 4000.0,
                depth: 3,
                cx: 0.5,
                cy: 0.5,
                clip_id: None,
            },
        )
        .unwrap();
        assert_eq!(doc.zoom_ranges.len(), 1);
        assert_eq!(doc.zoom_ranges[0].clip_id.as_deref(), Some("clip_1"));

        hist.apply(
            &mut doc,
            DocumentCommand::AddAnnotation {
                kind: AnnotationType::Text,
                start_ms: 500.0,
                end_ms: 3000.0,
                content: "Step 1".into(),
                x: 20.0,
                y: 20.0,
                width: 30.0,
                height: 15.0,
            },
        )
        .unwrap();
        assert_eq!(doc.annotations.len(), 1);

        hist.apply(
            &mut doc,
            DocumentCommand::ToggleMuteRecording {
                start_sec: 2.0,
                end_sec: 3.0,
                reason: None,
            },
        )
        .unwrap();
        assert_eq!(doc.timeline.mute_ranges.len(), 1);

        hist.apply(
            &mut doc,
            DocumentCommand::UpdateTranscriptWord {
                asset_id: Some("a1".into()),
                word_id: "w1".into(),
                text: "hello".into(),
            },
        )
        .unwrap();
        hist.apply(
            &mut doc,
            DocumentCommand::InsertTtsWord {
                asset_id: "a1".into(),
                after_word_id: Some("w1".into()),
                text: "dear".into(),
                start_sec: 0.51,
                end_sec: 0.59,
            },
        )
        .unwrap();
        assert_eq!(doc.transcript.as_ref().unwrap().segments[0].text, "hello dear world");
    }

    #[test]
    fn delete_clip_prunes_scoped_regions_ripples_and_preserves_assets() {
        let mut doc = create_empty_document("del_clip", "Delete Clip", "2026-12-13T00:00:00Z");
        for i in 1..=2 {
            doc.assets.push(AxcutAsset {
                id: format!("a{i}"),
                kind: AssetKind::Video,
                label: format!("take{i}.mp4"),
                original_path: format!("take{i}.mp4"),
                proxy_path: None,
                waveform_path: None,
                duration_sec: Some(5.0),
                size_bytes: None,
                video: None,
                audio: None,
                transcription_failure: None,
                camera_track: None,
            });
            doc.timeline.clips.push(AxcutClip {
                id: format!("c{i}"),
                asset_id: format!("a{i}"),
                source_start_sec: 0.0,
                source_end_sec: Some(5.0),
                timeline_start_sec: ((i - 1) * 5) as f64,
                timeline_end_sec: (i * 5) as f64,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: format!("clip {i}"),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
        }
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: "tr1".into(),
            asset_id: "a1".into(),
            clip_id: Some("c1".into()),
            start_sec: 1.0,
            end_sec: 2.0,
            reason: "trim".into(),
            origin: RegionOrigin::User,
        });
        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "z1".into(),
            start_ms: 1000.0,
            end_ms: 2000.0,
            depth: 2,
            custom_scale: None,
            focus: ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: None,
            rotation_preset: None,
            clip_id: Some("c1".into()),
            source_start_sec: Some(1.0),
            source_end_sec: Some(2.0),
            hide_cursor: None,
            source: Some(ZoomSource::Manual),
        });
        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "z2".into(),
            start_ms: 6000.0,
            end_ms: 7500.0,
            depth: 2,
            custom_scale: None,
            focus: ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: None,
            rotation_preset: None,
            clip_id: Some("c2".into()),
            source_start_sec: Some(1.0),
            source_end_sec: Some(2.5),
            hide_cursor: None,
            source: Some(ZoomSource::Manual),
        });
        doc.timeline.speed_ranges.push(crate::document::AxcutRange {
            start_sec: 1.0,
            end_sec: 2.0,
            reason: "2.00×".into(),
        });
        doc.timeline.speed_ranges.push(crate::document::AxcutRange {
            start_sec: 6.0,
            end_sec: 8.0,
            reason: "1.50×".into(),
        });

        let mut hist = CommandHistory::default();
        hist.apply(&mut doc, DocumentCommand::DeleteClip { clip_id: "c1".into() })
            .unwrap();
        // Remaining clip rippled to 0..5, c1-scoped regions pruned, c2-scoped regions shifted left by 5s, assets preserved.
        assert_eq!(doc.timeline.clips.len(), 1);
        assert_eq!(doc.timeline.clips[0].id, "c2");
        assert!((doc.timeline.clips[0].timeline_start_sec - 0.0).abs() < 1e-6);
        assert!((doc.timeline.clips[0].timeline_end_sec - 5.0).abs() < 1e-6);
        assert!(doc.timeline.trim_ranges.is_empty());
        assert_eq!(doc.zoom_ranges.len(), 1);
        assert_eq!(doc.zoom_ranges[0].id, "z2");
        assert!((doc.zoom_ranges[0].start_ms - 1000.0).abs() < 1e-3);
        assert_eq!(doc.timeline.speed_ranges.len(), 1);
        assert!((doc.timeline.speed_ranges[0].start_sec - 1.0).abs() < 1e-6);
        assert_eq!(doc.assets.len(), 2, "source assets stay in Media Library");

        // Deleting the LAST clip leaves timeline empty while preserving assets, and Undo restores it cleanly.
        hist.apply(&mut doc, DocumentCommand::DeleteClip { clip_id: "c2".into() })
            .unwrap();
        assert!(doc.timeline.clips.is_empty());
        assert!(doc.zoom_ranges.is_empty());
        assert!(doc.timeline.speed_ranges.is_empty());
        assert_eq!(doc.assets.len(), 2);

        assert!(hist.undo(&mut doc).is_some());
        assert_eq!(doc.timeline.clips.len(), 1);
        assert!(hist.undo(&mut doc).is_some());
        assert_eq!(doc.timeline.clips.len(), 2);
    }

    #[test]
    fn reorder_clip_resequences_timeline_and_roundtrips_undo_redo() {
        let mut doc = create_empty_document("reorder", "Reorder", "2026-12-13T00:00:00Z");
        for (i, dur) in [(1usize, 3.0_f64), (2, 5.0), (3, 2.0)] {
            doc.assets.push(AxcutAsset {
                id: format!("a{i}"),
                kind: AssetKind::Video,
                label: format!("clip{i}.mp4"),
                original_path: format!("clip{i}.mp4"),
                proxy_path: None,
                waveform_path: None,
                duration_sec: Some(dur),
                size_bytes: None,
                video: None,
                audio: None,
                transcription_failure: None,
                camera_track: None,
            });
            let start = doc
                .timeline
                .clips
                .last()
                .map(|c| c.timeline_end_sec)
                .unwrap_or(0.0);
            doc.timeline.clips.push(AxcutClip {
                id: format!("c{i}"),
                asset_id: format!("a{i}"),
                source_start_sec: 0.0,
                source_end_sec: Some(dur),
                timeline_start_sec: start,
                timeline_end_sec: start + dur,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: format!("clip {i}"),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
        }

        let mut hist = CommandHistory::default();
        // Move c3 (2s) to index 0 -> [c3 (0..2), c1 (2..5), c2 (5..10)]
        hist.apply(
            &mut doc,
            DocumentCommand::ReorderClip {
                clip_id: "c3".into(),
                to_index: 0,
            },
        )
        .unwrap();
        let ids: Vec<&str> = doc.timeline.clips.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["c3", "c1", "c2"]);
        assert!((doc.timeline.clips[0].timeline_start_sec - 0.0).abs() < 1e-6);
        assert!((doc.timeline.clips[0].timeline_end_sec - 2.0).abs() < 1e-6);
        assert!((doc.timeline.clips[1].timeline_start_sec - 2.0).abs() < 1e-6);
        assert!((doc.timeline.clips[1].timeline_end_sec - 5.0).abs() < 1e-6);
        assert!((doc.timeline.clips[2].timeline_start_sec - 5.0).abs() < 1e-6);
        assert!((doc.timeline.clips[2].timeline_end_sec - 10.0).abs() < 1e-6);

        // Undo restores [c1, c2, c3] and Redo reapplies [c3, c1, c2]
        assert!(hist.undo(&mut doc).is_some());
        let ids_undo: Vec<&str> = doc.timeline.clips.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids_undo, vec!["c1", "c2", "c3"]);
        assert!(hist.redo(&mut doc).is_some());
        let ids_redo: Vec<&str> = doc.timeline.clips.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids_redo, vec!["c3", "c1", "c2"]);
    }

    #[test]
    fn round15_inserted_speech_clip_is_non_draggable_and_delete_rejoins_halves() {
        use crate::document::{
            AxcutAsset, InsertedSpeechMeta, InsertedSpeechMode, InsertedWebcamMode,
        };
        let mut doc = create_empty_document("r15_cmd", "Synth Guard", "2026-12-14T00:00:00Z");
        doc.assets.push(AxcutAsset {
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
            camera_track: None,
        });
        doc.assets.push(AxcutAsset {
            id: "ext:synth_1".into(),
            kind: crate::document::AssetKind::Video,
            label: "Synth".into(),
            original_path: "synth.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(2.5),
            size_bytes: None,
            video: None,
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
                source_end_sec: Some(2.5),
                timeline_start_sec: 4.0,
                timeline_end_sec: 6.5,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: "AI Speech".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: Some(InsertedSpeechMeta {
                    text: "Inserted line".into(),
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
                timeline_start_sec: 6.5,
                timeline_end_sec: 12.5,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: "Right".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            },
        ];

        let mut hist = CommandHistory::default();
        // 1. An inserted clip moves like any other and takes its voice along.
        doc.audio_tracks.push(
            serde_json::from_value(serde_json::json!({
                "id":"v","assetId":"ext:synth_1","kind":"voiceover","trackId":"narration.generated",
                "clipId":"c_synth","startMs":4000.0,"endMs":6500.0,"sourceStartSec":0.0,
                "sourceEndSec":2.5,"offsetMs":0,"durationSec":2.5
            }))
            .unwrap(),
        );
        hist.apply(
            &mut doc,
            DocumentCommand::ReorderClip { clip_id: "c_synth".into(), to_index: 0 },
        )
        .unwrap();
        assert_eq!(doc.timeline.clips[0].id, "c_synth");
        assert_eq!((doc.audio_tracks[0].start_ms, doc.audio_tracks[0].end_ms), (0.0, 2500.0));
        hist.undo(&mut doc).unwrap();
        assert_eq!(doc.timeline.clips[1].id, "c_synth");
        assert_eq!(doc.audio_tracks[0].start_ms, 4000.0);

        // 2. DeleteClip removes synth clip + ext asset AND rejoins c1a + c1b in ONE Undo step!
        hist.apply(
            &mut doc,
            DocumentCommand::DeleteClip {
                clip_id: "c_synth".into(),
            },
        )
        .unwrap();
        assert_eq!(doc.timeline.clips.len(), 1);
        assert_eq!(doc.timeline.clips[0].id, "c1a");
        assert!((doc.timeline.clips[0].source_start_sec - 0.0).abs() < 1e-6);
        assert!((doc.timeline.clips[0].resolved_source_end_sec() - 10.0).abs() < 1e-6);
        assert!((doc.timeline.clips[0].timeline_end_sec - 10.0).abs() < 1e-6);
        assert!(!doc.assets.iter().any(|a| a.id == "ext:synth_1"));

        // Undo restores all 3 clips cleanly in one step!
        assert!(hist.undo(&mut doc).is_some());
        assert_eq!(doc.timeline.clips.len(), 3);
        assert!(doc.timeline.clips[1].is_synth_speech());
    }

    #[test]
    fn move_or_resize_zoom_updates_source_anchors_preserves_fields_and_scene_renders_only_new_time() {
        use crate::document::Rotation3DPreset;
        use crate::scene::{build_scene_description, SceneOutput};

        let mut doc = fixture_doc();
        // Split into 2 clips: clip_1 [0..10s] (src 0..10) and clip_2 [10..20s] (src 10..20).
        let mut hist = CommandHistory::default();
        let split_out = hist
            .apply(
                &mut doc,
                DocumentCommand::SplitClip {
                    clip_id: "clip_1".into(),
                    at_timeline_sec: 10.0,
                },
            )
            .unwrap();
        let clip_2_id = split_out.created_id.unwrap();

        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "z_custom".into(),
            start_ms: 1000.0,
            end_ms: 3000.0,
            clip_id: Some("clip_1".into()),
            source_start_sec: Some(1.0),
            source_end_sec: Some(3.0),
            depth: 4,
            custom_scale: Some(2.75),
            focus: ZoomFocus { cx: 0.25, cy: 0.75 },
            focus_mode: Some(ZoomFocusMode::Auto),
            rotation_preset: Some(Rotation3DPreset::Orbit),
            source: Some(ZoomSource::Manual),
            hide_cursor: Some(true),
        });

        // Wire JSON round-trip check
        let wire = serde_json::json!({
            "type": "moveOrResizeZoomRegion",
            "id": "z_custom",
            "startMs": 12000.0,
            "endMs": 15500.0
        });
        let cmd: DocumentCommand = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&cmd).unwrap(), wire);

        let out = hist.apply(&mut doc, cmd).unwrap();
        assert_eq!(out.created_id.as_deref(), Some("z_custom"));
        assert_eq!(doc.zoom_ranges.len(), 1);
        let z = &doc.zoom_ranges[0];
        assert_eq!(z.id, "z_custom");
        assert!((z.start_ms - 12000.0).abs() < 1e-3);
        assert!((z.end_ms - 15500.0).abs() < 1e-3);
        assert_eq!(z.clip_id.as_deref(), Some(clip_2_id.as_str()));
        assert!((z.source_start_sec.unwrap() - 12.0).abs() < 1e-6);
        assert!((z.source_end_sec.unwrap() - 15.5).abs() < 1e-6);
        // All zoom metadata preserved
        assert_eq!(z.depth, 4);
        assert_eq!(z.custom_scale, Some(2.75));
        assert!((z.focus.cx - 0.25).abs() < 1e-9 && (z.focus.cy - 0.75).abs() < 1e-9);
        assert_eq!(z.focus_mode, Some(ZoomFocusMode::Auto));
        assert_eq!(z.rotation_preset, Some(Rotation3DPreset::Orbit));
        assert_eq!(z.hide_cursor, Some(true));

        // Scene renders zoom ONLY on clip 1 (new time 12.0..15.5s), NOT at old time 1.0..3.0s!
        let scene = build_scene_description(
            &doc,
            SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(30.0),
            },
        );
        assert_eq!(scene.zoom_regions.len(), 1);
        assert_eq!(scene.zoom_regions[0].clip_index, Some(1));
        assert!((scene.zoom_regions[0].start_sec - 12.0).abs() < 1e-3);
        assert!((scene.zoom_regions[0].end_sec - 15.5).abs() < 1e-3);
        assert!((scene.zoom_regions[0].scale - 2.75).abs() < 1e-3);
        assert!(scene.zoom_regions[0].hide_cursor);
    }

    #[test]
    fn canonical_layout_commands_split_update_move_and_remove_without_prefix_leak() {
        let mut doc = create_empty_document("lay_cmd", "Layout Cmds", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
            size_bytes: None,
            video: None,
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
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.legacy_editor = Some(serde_json::json!({
            "webcamLayoutPreset": "picture-in-picture"
        }));

        let mut hist = CommandHistory::default();
        let add_wire = serde_json::json!({
            "type": "addLayoutChange",
            "timeSec": 3.0,
            "preset": "camera-only"
        });
        let add_cmd: DocumentCommand = serde_json::from_value(add_wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&add_cmd).unwrap(), add_wire);

        let added = hist.apply(&mut doc, add_cmd).unwrap();
        let cam_id = added.created_id.expect("active run primary id at t=3s");

        let runs = crate::layout_regions::layout_runs(&doc);
        assert_eq!(runs.len(), 2);
        assert!((runs[0].start - 0.0).abs() < 1e-3 && (runs[0].end - 3.0).abs() < 1e-3);
        assert_eq!(
            runs[0].member.preset,
            LayoutPreset::PictureInPicture,
            "[0..3s] MUST stay picture-in-picture, never turn into camera-only"
        );
        assert!((runs[1].start - 3.0).abs() < 1e-3 && (runs[1].end - 10.0).abs() < 1e-3);
        assert_eq!(runs[1].member.preset, LayoutPreset::CameraOnly);
        assert_eq!(runs[1].ids[0], cam_id);

        // SetLayoutPreset on second segment
        let set_wire = serde_json::json!({
            "type": "setLayoutPreset",
            "id": cam_id,
            "preset": "dual-frame"
        });
        let set_cmd: DocumentCommand = serde_json::from_value(set_wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&set_cmd).unwrap(), set_wire);
        hist.apply(&mut doc, set_cmd).unwrap();
        assert_eq!(crate::layout_regions::layout_at(&doc, 5.0), LayoutPreset::DualFrame);
        assert_eq!(
            crate::layout_regions::layout_at(&doc, 1.0),
            LayoutPreset::PictureInPicture
        );

        // MoveLayoutBoundary to 6.0s
        let move_wire = serde_json::json!({
            "type": "moveLayoutBoundary",
            "id": cam_id,
            "timeSec": 6.0
        });
        let move_cmd: DocumentCommand = serde_json::from_value(move_wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&move_cmd).unwrap(), move_wire);
        hist.apply(&mut doc, move_cmd).unwrap();
        let moved_runs = crate::layout_regions::layout_runs(&doc);
        assert!((moved_runs[0].end - 6.0).abs() < 1e-3);
        assert!((moved_runs[1].start - 6.0).abs() < 1e-3);

        // RemoveLayoutChange merges back into picture-in-picture across [0..10s]
        let rm_wire = serde_json::json!({
            "type": "removeLayoutChange",
            "id": cam_id
        });
        let rm_cmd: DocumentCommand = serde_json::from_value(rm_wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&rm_cmd).unwrap(), rm_wire);
        hist.apply(&mut doc, rm_cmd).unwrap();
        assert!(doc.layout_regions.is_none());
        assert_eq!(
            crate::layout_regions::layout_at(&doc, 5.0),
            LayoutPreset::PictureInPicture
        );

        // Positioned PiP round-trip & Undo/Redo (#1627)
        let pip_add_wire = serde_json::json!({
            "type": "addLayoutChange",
            "timeSec": 3.0,
            "preset": "picture-in-picture",
            "pipAnchor": "top-right"
        });
        let pip_add_cmd: DocumentCommand = serde_json::from_value(pip_add_wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&pip_add_cmd).unwrap(), pip_add_wire);
        let pip_res = hist.apply(&mut doc, pip_add_cmd).unwrap();
        let pip_id = pip_res.created_id.expect("pip-tr id");
        let runs = crate::layout_regions::layout_runs(&doc);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].member.pip_anchor, Some(CameraAnchor::BottomRight));
        assert_eq!(runs[1].member.pip_anchor, Some(CameraAnchor::TopRight));

        let pip_set_wire = serde_json::json!({
            "type": "setLayoutPreset",
            "id": pip_id,
            "preset": "picture-in-picture",
            "pipAnchor": "top-left"
        });
        let pip_set_cmd: DocumentCommand = serde_json::from_value(pip_set_wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&pip_set_cmd).unwrap(), pip_set_wire);
        hist.apply(&mut doc, pip_set_cmd).unwrap();
        assert_eq!(
            crate::layout_regions::layout_runs(&doc)[1].member.pip_anchor,
            Some(CameraAnchor::TopLeft)
        );

        // Undo restores TopRight, Redo restores TopLeft
        hist.undo(&mut doc).unwrap();
        assert_eq!(
            crate::layout_regions::layout_runs(&doc)[1].member.pip_anchor,
            Some(CameraAnchor::TopRight)
        );
        hist.redo(&mut doc).unwrap();
        assert_eq!(
            crate::layout_regions::layout_runs(&doc)[1].member.pip_anchor,
            Some(CameraAnchor::TopLeft)
        );
    }

    #[test]
    fn reorder_clip_moves_clip_anchored_zoom_annotation_and_layout_pills_with_clip() {
        use crate::scene::{build_scene_description, SceneOutput};

        let mut doc = create_empty_document("reorder_pills", "Reorder Pills", "2026-01-01T00:00:00Z");
        for (i, dur) in [(1usize, 4.0_f64), (2, 6.0)] {
            doc.assets.push(AxcutAsset {
                id: format!("a{i}"),
                kind: AssetKind::Video,
                label: format!("clip{i}.mp4"),
                original_path: format!("clip{i}.mp4"),
                proxy_path: None,
                waveform_path: None,
                duration_sec: Some(dur),
                size_bytes: None,
                video: None,
                audio: None,
                transcription_failure: None,
                camera_track: None,
            });
        }
        doc.timeline.clips = vec![
            AxcutClip {
                id: "c1".into(),
                asset_id: "a1".into(),
                source_start_sec: 0.0,
                source_end_sec: Some(4.0),
                timeline_start_sec: 0.0,
                timeline_end_sec: 4.0,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: "c1".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            },
            AxcutClip {
                id: "c2".into(),
                asset_id: "a2".into(),
                source_start_sec: 0.0,
                source_end_sec: Some(6.0),
                timeline_start_sec: 4.0,
                timeline_end_sec: 10.0,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: "c2".into(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            },
        ];

        // Add zoom on c1 [1..3s], annotation on c1 [0.5..2.5s], layout change at 5s on c2.
        let mut hist = CommandHistory::default();
        let z_out = hist
            .apply(
                &mut doc,
                DocumentCommand::AddZoomRegion {
                    start_ms: 1000.0,
                    end_ms: 3000.0,
                    depth: 3,
                    cx: 0.5,
                    cy: 0.5,
                    clip_id: None,
                },
            )
            .unwrap();
        let z_id = z_out.created_id.unwrap();

        // Imported audio: "hit" lies on c2, "bed" runs from c1 into c2.
        let mut sounds = doc.clone();
        for (label, start_ms, end_ms) in [("hit", 5000., 7000.), ("bed", 1000., 9000.)] {
            let track = DocumentCommand::AddAudioTrack {
                asset_id: "s".into(),
                start_ms,
                end_ms,
                kind: AudioTrackKind::Music,
                gain_db: 0.,
                label: Some(label.into()),
            };
            apply_command_raw(&mut sounds, track).unwrap();
        }
        let after = |json: &str| {
            let mut d = sounds.clone();
            apply_command_raw(&mut d, serde_json::from_str(json).unwrap()).unwrap();
            let spans = d.audio_tracks.iter().map(|t| (t.label.clone(), t.start_ms, t.end_ms));
            spans.collect::<Vec<_>>()
        };
        let hit = |a, b| ("hit".to_string(), a, b);
        let bed = |a, b| ("bed".to_string(), a, b);
        assert_eq!(
            after(r#"{"type":"reorderClip","clipId":"c2","toIndex":0}"#),
            [hit(1000., 3000.), bed(1000., 9000.)]
        );
        assert_eq!(after(r#"{"type":"deleteClip","clipId":"c2"}"#), [bed(1000., 9000.)]);
        assert_eq!(
            after(r#"{"type":"deleteClip","clipId":"c1"}"#),
            [hit(1000., 3000.), bed(0., 8000.)]
        );
        assert_eq!(
            after(r#"{"type":"editClip","clipId":"c1","sourceStartSec":0,"sourceEndSec":3}"#)[0],
            hit(4000., 6000.)
        );

        // Shortening the clip clamps its zoom and pulls the next clip back.
        let mut edited = doc.clone();
        let shorten = r#"{"type":"editClip","clipId":"c1","sourceStartSec":2.5,"sourceEndSec":3.5}"#;
        CommandHistory::default()
            .apply(&mut edited, serde_json::from_str(shorten).unwrap())
            .unwrap();
        let (c1, c2) = (&edited.timeline.clips[0], &edited.timeline.clips[1]);
        assert_eq!((c1.timeline_end_sec, c2.timeline_start_sec), (1.0, 1.0));
        let zoom = &edited.zoom_ranges[0];
        assert_eq!((zoom.start_ms, zoom.end_ms), (0.0, 500.0));

        // Copy and paste goes through the same JSON on every platform.
        let mut pasted = doc.clone();
        let (region, _) = crate::region_clipboard::copy(&pasted, &z_id).unwrap();
        let json = serde_json::json!({ "type": "pasteRegion", "region": region, "atSec": 5.0 });
        let out = CommandHistory::default()
            .apply(&mut pasted, serde_json::from_value(json).unwrap())
            .unwrap();
        let copy = &pasted.zoom_ranges[1];
        assert_eq!((copy.start_ms, copy.end_ms, copy.depth), (5000.0, 7000.0, 3));
        assert_eq!((copy.clip_id.as_deref(), out.created_id.as_ref()), (Some("c2"), Some(&copy.id)));

        // Touching regions share a pill, but each half is its own edit.
        let speed = |start_sec, end_sec| crate::document::AxcutRange {
            start_sec,
            end_sec,
            reason: "2×".into(),
        };
        pasted.timeline.speed_ranges = vec![speed(1.0, 2.0), speed(2.0, 3.0)];
        assert_eq!(pills::speed_pills(&pasted.timeline.speed_ranges).len(), 1);
        assert_eq!(pills::member_at(&pasted, "speed_0", 2.5), "speed_1");
        assert_eq!(pills::member_at(&pasted, "speed_0", 1.5), "speed_0");

        hist.apply(
            &mut doc,
            DocumentCommand::AddAnnotation {
                kind: AnnotationType::Text,
                start_ms: 500.0,
                end_ms: 2500.0,
                content: "Badge".into(),
                x: 10.0,
                y: 10.0,
                width: 20.0,
                height: 10.0,
            },
        )
        .unwrap();
        hist.apply(
            &mut doc,
            DocumentCommand::AddLayoutChange {
                time_sec: 5.0,
                preset: LayoutPreset::CameraOnly,
                pip_anchor: None,
            },
        )
        .unwrap();

        // Reorder c2 to index 0 -> [c2 (0..6s), c1 (6..10s)]
        hist.apply(
            &mut doc,
            DocumentCommand::ReorderClip {
                clip_id: "c2".into(),
                to_index: 0,
            },
        )
        .unwrap();

        // c1 is now at [6..10s], so c1-anchored zoom MUST move from [1..3s] to [7..9s]!
        let z = doc.zoom_ranges.iter().find(|r| r.id == z_id).unwrap();
        assert_eq!(z.clip_id.as_deref(), Some("c1"));
        assert!((z.source_start_sec.unwrap() - 1.0).abs() < 1e-6);
        assert!((z.source_end_sec.unwrap() - 3.0).abs() < 1e-6);
        assert!((z.start_ms - 7000.0).abs() < 1e-3);
        assert!((z.end_ms - 9000.0).abs() < 1e-3);

        // c1-anchored annotation moved from [0.5..2.5s] to [6.5..8.5s]
        assert!((doc.annotations[0].start_ms - 6500.0).abs() < 1e-3);
        assert!((doc.annotations[0].end_ms - 8500.0).abs() < 1e-3);

        // c2-anchored CameraOnly layout (src 1..6s) moved from [5..10s] to [1..6s]!
        assert_eq!(
            crate::layout_regions::layout_at(&doc, 3.0),
            LayoutPreset::CameraOnly
        );
        assert_eq!(
            crate::layout_regions::layout_at(&doc, 8.0),
            LayoutPreset::PictureInPicture
        );

        // Scene resolver agrees 100% with ruler: zoom is on clip_index 1 (c1), source 1..3s!
        let scene = build_scene_description(
            &doc,
            SceneOutput {
                width: 1920,
                height: 1080,
                fps: Some(30.0),
            },
        );
        assert_eq!(scene.zoom_regions.len(), 1);
        assert_eq!(scene.zoom_regions[0].clip_index, Some(1));
        assert!((scene.zoom_regions[0].start_sec - 1.0).abs() < 1e-3);
        assert!((scene.zoom_regions[0].end_sec - 3.0).abs() < 1e-3);
    }

    #[test]
    fn move_or_resize_annotation_speed_and_trim_reanchor_canonically() {
        let mut doc = fixture_doc();
        let mut hist = CommandHistory::default();
        let split_out = hist
            .apply(
                &mut doc,
                DocumentCommand::SplitClip {
                    clip_id: "clip_1".into(),
                    at_timeline_sec: 10.0,
                },
            )
            .unwrap();
        let clip_2_id = split_out.created_id.unwrap();

        let ann_id = hist
            .apply(
                &mut doc,
                DocumentCommand::AddAnnotation {
                    kind: AnnotationType::Text,
                    start_ms: 1000.0,
                    end_ms: 3000.0,
                    content: "Callout".into(),
                    x: 15.0,
                    y: 25.0,
                    width: 40.0,
                    height: 12.0,
                },
            )
            .unwrap()
            .created_id
            .unwrap();
        hist.apply(
            &mut doc,
            DocumentCommand::MoveOrResizeAnnotation {
                id: ann_id.clone(),
                start_ms: 11000.0,
                end_ms: 14000.0,
            },
        )
        .unwrap();
        assert_eq!(doc.annotations.len(), 1);
        assert_eq!(doc.annotations[0].clip_id.as_deref(), Some(clip_2_id.as_str()));
        assert!((doc.annotations[0].start_ms - 11000.0).abs() < 1e-3);
        assert!((doc.annotations[0].source_start_sec.unwrap() - 11.0).abs() < 1e-6);
        assert_eq!(doc.annotations[0].content, "Callout");

        // Speed range move updates both timeline.speed_ranges and legacy speedRegions source anchors
        doc.timeline.speed_ranges.push(AxcutRange {
            start_sec: 1.0,
            end_sec: 4.0,
            reason: "2.00×".into(),
        });
        hist.apply(
            &mut doc,
            DocumentCommand::MoveOrResizeSpeedRange {
                index: 0,
                start_sec: 8.0,
                end_sec: 13.0,
            },
        )
        .unwrap();
        assert!((doc.timeline.speed_ranges[0].start_sec - 8.0).abs() < 1e-6);
        assert!((doc.timeline.speed_ranges[0].end_sec - 13.0).abs() < 1e-6);
        let rows = doc.legacy_editor.as_ref().unwrap()["speedRegions"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 2, "straddling speed range ventilates across both clips");
        assert_eq!(rows[0]["clipId"], "clip_1");
        assert_eq!(rows[0]["sourceStartSec"], 8.0);
        assert_eq!(rows[0]["sourceEndSec"], 10.0);
        assert_eq!(rows[1]["clipId"], clip_2_id);
        assert_eq!(rows[1]["sourceStartSec"], 10.0);
        assert_eq!(rows[1]["sourceEndSec"], 13.0);

        // Trim range move re-anchors across clips
        let trim_id = hist
            .apply(
                &mut doc,
                DocumentCommand::TrimClip {
                    asset_id: None,
                    clip_id: None,
                    start_sec: 2.0,
                    end_sec: 4.0,
                    reason: Some("Trim".into()),
                },
            )
            .unwrap()
            .created_id
            .unwrap();
        hist.apply(
            &mut doc,
            DocumentCommand::MoveOrResizeTrimRange {
                id: trim_id.clone(),
                start_sec: 12.0,
                end_sec: 15.0,
            },
        )
        .unwrap();
        assert_eq!(doc.timeline.trim_ranges.len(), 1);
        assert_eq!(doc.timeline.trim_ranges[0].id, trim_id);
        assert_eq!(
            doc.timeline.trim_ranges[0].clip_id.as_deref(),
            Some(clip_2_id.as_str())
        );
        assert!((doc.timeline.trim_ranges[0].start_sec - 12.0).abs() < 1e-6);
        assert!((doc.timeline.trim_ranges[0].end_sec - 15.0).abs() < 1e-6);
    }

    #[test]
    fn ssot_update_remove_and_legacy_editor_commands_roundtrip_with_undo() {
        let mut doc = fixture_doc();
        let mut hist = CommandHistory::default();

        // Add & update zoom (including Orbit -> Auto focus invariant + explicit JSON null clear)
        let zoom_id = hist
            .apply(
                &mut doc,
                DocumentCommand::AddZoomRegion {
                    start_ms: 500.0,
                    end_ms: 2500.0,
                    depth: 2,
                    cx: 0.4,
                    cy: 0.6,
                    clip_id: None,
                },
            )
            .unwrap()
            .created_id
            .unwrap();

        let update_cmd: DocumentCommand = serde_json::from_value(serde_json::json!({
            "type": "updateZoomRegion",
            "id": zoom_id,
            "patch": {
                "depth": 4,
                "focusMode": "manual",
                "rotationPreset": "orbit"
            }
        }))
        .unwrap();
        hist.apply(&mut doc, update_cmd).unwrap();
        assert_eq!(doc.zoom_ranges[0].depth, 4);
        assert_eq!(doc.zoom_ranges[0].rotation_preset, Some(Rotation3DPreset::Orbit));
        assert_eq!(doc.zoom_ranges[0].focus_mode, Some(ZoomFocusMode::Auto));

        let clear_rot: DocumentCommand = serde_json::from_value(serde_json::json!({
            "type": "updateZoomRegion",
            "id": zoom_id,
            "patch": { "rotationPreset": null }
        }))
        .unwrap();
        hist.apply(&mut doc, clear_rot).unwrap();
        assert_eq!(doc.zoom_ranges[0].rotation_preset, None);
        assert_eq!(doc.zoom_ranges[0].depth, 4);

        hist.apply(
            &mut doc,
            DocumentCommand::RemoveZoomRegion {
                id: zoom_id.clone(),
            },
        )
        .unwrap();
        assert!(doc.zoom_ranges.is_empty());
        assert!(hist.undo(&mut doc).is_some());
        assert_eq!(doc.zoom_ranges.len(), 1);

        // Add, update & remove annotation
        let ann_id = hist
            .apply(
                &mut doc,
                DocumentCommand::AddAnnotation {
                    kind: AnnotationType::Text,
                    start_ms: 1000.0,
                    end_ms: 3000.0,
                    content: "Hello".into(),
                    x: 10.0,
                    y: 20.0,
                    width: 30.0,
                    height: 10.0,
                },
            )
            .unwrap()
            .created_id
            .unwrap();
        hist.apply(
            &mut doc,
            DocumentCommand::UpdateAnnotation {
                id: ann_id.clone(),
                sibling_ids: vec![],
                patch: AnnotationPatch {
                    content: Some("Updated".into()),
                    z_index: Some(7),
                    ..Default::default()
                },
            },
        )
        .unwrap();
        assert_eq!(doc.annotations[0].content, "Updated");
        assert_eq!(doc.annotations[0].z_index, 7);
        hist.apply(&mut doc, DocumentCommand::RemoveAnnotation { id: ann_id })
            .unwrap();
        assert!(doc.annotations.is_empty());

        // Speed range set & remove
        doc.timeline.speed_ranges.push(AxcutRange {
            start_sec: 1.0,
            end_sec: 3.0,
            reason: "1.5x".into(),
        });
        hist.apply(
            &mut doc,
            DocumentCommand::SetSpeedRangeMultiplier {
                index: 0,
                speed: 2.0,
            },
        )
        .unwrap();
        assert_eq!(doc.timeline.speed_ranges[0].reason, "2x");
        hist.apply(&mut doc, DocumentCommand::RemoveSpeedRange { index: 0 })
            .unwrap();
        assert!(doc.timeline.speed_ranges.is_empty());

        // Trim range remove
        let trim_id = hist
            .apply(
                &mut doc,
                DocumentCommand::TrimClip {
                    asset_id: None,
                    clip_id: None,
                    start_sec: 0.5,
                    end_sec: 1.5,
                    reason: Some("Cut".into()),
                },
            )
            .unwrap()
            .created_id
            .unwrap();
        hist.apply(&mut doc, DocumentCommand::RemoveTrimRange { id: trim_id })
            .unwrap();
        assert!(doc.timeline.trim_ranges.is_empty());

        // Legacy editor key set & delete via None
        let mut patch = BTreeMap::new();
        patch.insert("aspectRatio".into(), Some(serde_json::json!("9:16")));
        patch.insert("frame".into(), Some(serde_json::json!("laptop")));
        hist.apply(&mut doc, DocumentCommand::SetLegacyEditorKeys { patch })
            .unwrap();
        assert_eq!(
            doc.legacy_editor.as_ref().unwrap().get("aspectRatio"),
            Some(&serde_json::json!("9:16"))
        );
        let mut del_patch = BTreeMap::new();
        del_patch.insert("frame".into(), None);
        hist.apply(
            &mut doc,
            DocumentCommand::SetLegacyEditorKeys { patch: del_patch },
        )
        .unwrap();
        assert!(doc.legacy_editor.as_ref().unwrap().get("frame").is_none());
        assert!(hist.undo(&mut doc).is_some());
        assert_eq!(
            doc.legacy_editor.as_ref().unwrap().get("frame"),
            Some(&serde_json::json!("laptop"))
        );
    }

    #[test]
    fn remove_all_transcript_silences_and_audio_cuts_are_single_undo_steps() {
        let mut doc = fixture_doc();
        // fixture_doc has clip [0..20] and words at [0.1..0.5] and [0.6..1.0],
        // leaving a long trailing silence [1.0..20.0]. Add a word at [5.0..6.0] so there are 2 silences.
        for tr in doc.transcripts.iter_mut().chain(doc.transcript.iter_mut()) {
            tr.words.push(AxcutWord {
                fragment_of: None,
                keep_voice: false,
                camera_requested: None,
                id: "w3".into(),
                segment_id: "seg_1".into(),
                start_sec: 5.0,
                end_sec: 6.0,
                text: "later".into(),
                original_text: None,
                source: Some(WordSource::Asr),
            });
        }
        assert_eq!(crate::transcript_ops::count_transcript_silences(&doc), 2);

        let before = doc.clone();
        let mut hist = CommandHistory::default();
        let outcome = hist
            .apply(&mut doc, DocumentCommand::RemoveAllTranscriptSilences)
            .unwrap();
        assert!(outcome.can_undo);
        assert_eq!(doc.timeline.trim_ranges.len(), 2);
        assert_eq!(crate::transcript_ops::count_transcript_silences(&doc), 0);

        // One undo step restores both silences at once.
        assert!(hist.undo(&mut doc).is_some());
        assert_eq!(doc, before);
        assert_eq!(crate::transcript_ops::count_transcript_silences(&doc), 2);

        // ApplyAudioSilenceCuts also groups multiple cuts into 1 atomic undo step.
        let audio_cuts = vec![
            crate::silence_detect::AudioSilenceCut {
                asset_id: "a1".into(),
                clip_id: Some("clip_1".into()),
                start_sec: 2.0,
                end_sec: 4.5,
                reason: "Silence".into(),
            },
            crate::silence_detect::AudioSilenceCut {
                asset_id: "a1".into(),
                clip_id: Some("clip_1".into()),
                start_sec: 8.0,
                end_sec: 12.0,
                reason: "Silence".into(),
            },
        ];
        hist.apply(
            &mut doc,
            DocumentCommand::ApplyAudioSilenceCuts { cuts: audio_cuts },
        )
        .unwrap();
        assert_eq!(doc.timeline.trim_ranges.len(), 2);
        assert!(hist.undo(&mut doc).is_some());
        assert!(doc.timeline.trim_ranges.is_empty());
    }

    #[test]
    fn a_split_sound_plays_like_the_whole_one() {
        let doc: AxcutDocument = serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": {"id": "p", "title": "p", "createdAt": "", "updatedAt": "", "primaryAssetId": "v"},
            "assets": [
                {"id": "v", "kind": "video", "label": "v", "originalPath": "v.mp4", "durationSec": 20.0},
                {"id": "s", "kind": "audio", "label": "s", "originalPath": "s.wav", "durationSec": 9.0}],
            "timeline": {
                "clips": [{"id": "c", "assetId": "v", "sourceStartSec": 0.0, "sourceEndSec": 20.0,
                    "timelineStartSec": 0.0, "timelineEndSec": 20.0, "wordRefs": [], "origin": "user", "reason": ""}],
                "trimRanges": [{"id": "t", "assetId": "v", "startSec": 3.0, "endSec": 4.0, "reason": "", "origin": "user"}],
                "speedRanges": [{"id": "x", "startSec": 5.0, "endSec": 6.0, "speed": 2.0, "origin": "user"}]},
            "audioTracks": [{"id": "a", "startMs": 1000.0, "endMs": 9000.0, "assetId": "s", "kind": "music",
                "durationSec": 9.0, "offsetMs": 500, "gainDb": -3.0,
                "levelKeys": [{"sourceSec": 1.0, "level": 0.2}, {"sourceSec": 6.0, "level": 0.8}]}]
        }))
        .unwrap();
        let target = |selected, at| split_target(&doc, selected, at);
        assert_eq!([target(Some("a"), 2.), target(Some("a"), 9.5), target(None, 2.), target(None, 20.)],
            [Some("a"), Some("c"), Some("c"), None]);
        for looped in [false, true] {
            let mut whole = doc.clone();
            if looped {
                whole.audio_tracks[0].loop_enabled = true;
                whole.audio_tracks[0].source_end_sec = Some(2.5);
            }
            let mut cut = whole.clone();
            for at in [7.25, 8.0] {
                let last = cut.audio_tracks.last().unwrap().id.clone();
                let split = DocumentCommand::SplitClip { clip_id: last, at_timeline_sec: at };
                assert!(apply_command_raw(&mut cut, split).unwrap().1.is_some());
            }
            assert_eq!(cut.audio_tracks.len(), 3);
            let live = |d: &AxcutDocument, at: f64| {
                let t = crate::audio_live::resolve_audio_mix(d, at, false).tracks;
                assert!(t.len() < 2);
                t.first().map(|t| (t.source_time_sec, t.gain as f64))
            };
            // What the export plays: file, moment of the file and level at a moment of the video.
            let exported = |d: &AxcutDocument, at: f64| {
                let scene = serde_json::to_value(crate::scene::build_scene_description(
                    d, crate::scene::SceneOutput { width: 1280, height: 720, fps: Some(30.) })).unwrap();
                let hits: Vec<_> = scene["audioTracks"].as_array().unwrap().iter().filter_map(|t| {
                    let (start, from) = (t["startSec"].as_f64()?, t["trimStartSec"].as_f64()?);
                    let file = from + at - start;
                    (from <= file && file < t["trimEndSec"].as_f64()? - 2e-3).then_some((file, 0.))
                }).collect();
                assert!(hits.len() < 2, "{hits:?}");
                hits.first().copied()
            };
            for i in 0..200 {
                let at = i as f64 * 0.05 + 0.013;
                for (a, b) in [(live(&whole, at), live(&cut, at)), (exported(&whole, at), exported(&cut, at))] {
                    let near = match (a, b) {
                        (Some(a), Some(b)) => (a.0 - b.0).abs() < 2e-3 && (a.1 - b.1).abs() < 2e-3,
                        (a, b) => a == b,
                    };
                    assert!(near, "loop {looped} at {at}: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn timeline_markers_and_keystroke_settings_support_undo_redo() {
        let mut doc = fixture_doc();
        let mut hist = CommandHistory::default();

        let id = hist
            .apply(
                &mut doc,
                DocumentCommand::AddTimelineMarker {
                    asset_id: "a1".into(),
                    t_ms: 2500.0,
                    label: Some("Mistake".into()),
                    color: Some("#f59e0b".into()),
                },
            )
            .unwrap()
            .created_id
            .unwrap();
        assert_eq!(doc.markers.len(), 1);
        assert_eq!(doc.markers[0].label.as_deref(), Some("Mistake"));

        hist.apply(
            &mut doc,
            DocumentCommand::UpdateTimelineMarker {
                id: id.clone(),
                t_ms: Some(3000.0),
                label: Some(Some("Edited flag".into())),
                color: None,
            },
        )
        .unwrap();
        assert_eq!(doc.markers[0].t_ms, 3000.0);
        assert_eq!(doc.markers[0].label.as_deref(), Some("Edited flag"));

        hist.apply(&mut doc, DocumentCommand::RemoveTimelineMarker { id: id.clone() })
            .unwrap();
        assert!(doc.markers.is_empty());

        // Undo removal -> marker returns
        assert!(hist.undo(&mut doc).is_some());
        assert_eq!(doc.markers.len(), 1);
        assert_eq!(doc.markers[0].label.as_deref(), Some("Edited flag"));
        // Undo edit -> original label & timestamp return
        assert!(hist.undo(&mut doc).is_some());
        assert_eq!(doc.markers[0].t_ms, 2500.0);
        assert_eq!(doc.markers[0].label.as_deref(), Some("Mistake"));
        // Redo edit -> edited values return
        assert!(hist.redo(&mut doc).is_some());
        assert_eq!(doc.markers[0].t_ms, 3000.0);

        // Keystroke overlay settings Undo/Redo (non-destructive)
        let ks = crate::keystrokes::KeystrokeOverlaySettings {
            show_keystrokes: true,
            position: crate::keystrokes::KeystrokePosition::TopCenter,
            size: crate::keystrokes::KeystrokeSize::Large,
            theme: crate::keystrokes::KeystrokeTheme::Light,
        };
        hist.apply(&mut doc, DocumentCommand::SetKeystrokeSettings { settings: ks.clone() })
            .unwrap();
        assert_eq!(crate::keystrokes::read_keystroke_settings(&doc), ks);
        assert!(hist.undo(&mut doc).is_some());
        assert!(!crate::keystrokes::read_keystroke_settings(&doc).show_keystrokes);
    }
}
