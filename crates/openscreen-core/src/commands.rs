//! Shared editing command engine & bounded Undo/Redo stack (`openscreen-core`).
//!
//! Used uniformly by Windows (`openscreen-win`), macOS Swift (via C-ABI),
//! and Linux (`gtk4-rs`) so all platforms share identical timeline & document invariants.

use std::collections::VecDeque;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::document::{
    validate_document, AnnotationStyle, AnnotationType, AudioTrackKind, AxcutAnnotationRegion,
    AxcutAudioTrack, AxcutClip, AxcutDocument, AxcutRange, AxcutTrimRange, AxcutWord,
    AxcutZoomRegion, Point2D, RegionOrigin, ShaderEffectValue, Size2D, WordSource, ZoomFocus,
    ZoomFocusMode, ZoomSource,
};
use crate::store::next_unique_id;
use crate::timeline::resequence_clips;

pub const MAX_UNDO_HISTORY: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum DocumentCommand {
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
    InsertTtsWord {
        asset_id: String,
        #[serde(default)]
        after_word_id: Option<String>,
        text: String,
        start_sec: f64,
        end_sec: f64,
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
        let label = frame.label;
        self.undo_stack.push_back(HistoryFrame {
            label: label.clone(),
            snapshot: current,
        });
        Some(label)
    }
}

/// Apply one command directly without history tracking (used inside `CommandHistory::apply`).
pub fn apply_command_raw(
    doc: &mut AxcutDocument,
    cmd: DocumentCommand,
) -> Result<(String, Option<String>)> {
    match cmd {
        DocumentCommand::SplitClip {
            clip_id,
            at_timeline_sec,
        } => {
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
            let removed = doc.timeline.clips.remove(removed_idx);
            let rem_start = removed.timeline_start_sec;
            let rem_end = removed.timeline_end_sec;
            let rem_dur = (rem_end - rem_start).max(0.0);
            let rem_start_ms = rem_start * 1000.0;
            let rem_end_ms = rem_end * 1000.0;
            let rem_dur_ms = rem_dur * 1000.0;

            // Prune clip-scoped trims, zooms, and annotations anchored to the removed clip.
            // Keep source assets in `doc.assets` intact even if the last clip is removed.
            doc.timeline
                .trim_ranges
                .retain(|t| t.clip_id.as_deref() != Some(clip_id.as_str()));

            doc.zoom_ranges.retain_mut(|z| {
                if z.clip_id.as_deref() == Some(clip_id.as_str()) {
                    return false;
                }
                if doc.timeline.clips.is_empty() {
                    return false;
                }
                if z.start_ms >= rem_start_ms - 1e-3 && z.end_ms <= rem_end_ms + 1e-3 {
                    return false;
                }
                if z.start_ms >= rem_end_ms - 1e-3 {
                    z.start_ms = (z.start_ms - rem_dur_ms).max(0.0);
                    z.end_ms = (z.end_ms - rem_dur_ms).max(z.start_ms + 50.0);
                } else if z.end_ms > rem_start_ms {
                    z.end_ms = (z.end_ms - rem_dur_ms).max(z.start_ms + 50.0);
                }
                true
            });

            doc.annotations.retain_mut(|a| {
                if a.clip_id.as_deref() == Some(clip_id.as_str()) {
                    return false;
                }
                if doc.timeline.clips.is_empty() {
                    return false;
                }
                if a.start_ms >= rem_start_ms - 1e-3 && a.end_ms <= rem_end_ms + 1e-3 {
                    return false;
                }
                if a.start_ms >= rem_end_ms - 1e-3 {
                    a.start_ms = (a.start_ms - rem_dur_ms).max(0.0);
                    a.end_ms = (a.end_ms - rem_dur_ms).max(a.start_ms + 50.0);
                } else if a.end_ms > rem_start_ms {
                    a.end_ms = (a.end_ms - rem_dur_ms).max(a.start_ms + 50.0);
                }
                true
            });

            let ripple_ranges = |ranges: &mut Vec<crate::document::AxcutRange>, empty_clips: bool| {
                ranges.retain_mut(|r| {
                    if empty_clips {
                        return false;
                    }
                    if r.start_sec >= rem_start - 1e-4 && r.end_sec <= rem_end + 1e-4 {
                        return false;
                    }
                    if r.start_sec >= rem_end - 1e-4 {
                        r.start_sec = (r.start_sec - rem_dur).max(0.0);
                        r.end_sec = (r.end_sec - rem_dur).max(r.start_sec + 0.05);
                    } else if r.end_sec > rem_start {
                        r.end_sec = (r.end_sec - rem_dur).max(r.start_sec + 0.05);
                    }
                    r.end_sec > r.start_sec + 1e-3
                });
            };
            let empty_clips = doc.timeline.clips.is_empty();
            ripple_ranges(&mut doc.timeline.speed_ranges, empty_clips);
            ripple_ranges(&mut doc.timeline.mute_ranges, empty_clips);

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
                        !left.is_synth_speech()
                            && !right.is_synth_speech()
                            && left.asset_id == right.asset_id
                            && (left.resolved_source_end_sec() - right.source_start_sec).abs()
                                <= 0.05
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
                        if let Some(lrs) = doc.layout_regions.as_mut() {
                            for lr in lrs {
                                if lr.clip_id.as_deref() == Some(right.id.as_str()) {
                                    lr.clip_id = Some(left_id.clone());
                                }
                            }
                        }
                    }
                }
            }

            // Ripple-pack surviving clips contiguously on the timeline.
            doc.timeline.clips = resequence_clips(&doc.timeline.clips);
            Ok(("Delete clip".to_string(), None))
        }

        DocumentCommand::ReorderClip { clip_id, to_index } => {
            let Some(from_idx) = doc.timeline.clips.iter().position(|c| c.id == clip_id) else {
                bail!("clip `{clip_id}` not found");
            };
            if doc.timeline.clips[from_idx].is_synth_speech() {
                bail!("inserted speech clip `{clip_id}` is locked to its transcript anchor and cannot be reordered");
            }
            let target = to_index.min(doc.timeline.clips.len().saturating_sub(1));
            if from_idx == target {
                return Ok(("Reorder clip".to_string(), Some(clip_id)));
            }
            let clip = doc.timeline.clips.remove(from_idx);
            doc.timeline.clips.insert(target, clip);
            doc.timeline.clips = resequence_clips(&doc.timeline.clips);
            Ok(("Reorder clip".to_string(), Some(clip_id)))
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
            let anchored_clip_obj = clip_id
                .as_deref()
                .and_then(|cid| doc.timeline.clips.iter().find(|c| c.id == cid))
                .or_else(|| {
                    let s = start_ms / 1000.0;
                    doc.timeline
                        .clips
                        .iter()
                        .find(|c| s >= c.timeline_start_sec && s <= c.timeline_end_sec)
                });
            let anchored_clip = anchored_clip_obj.map(|c| c.id.clone()).or(clip_id);
            let (source_start_sec, source_end_sec) = if let Some(c) = anchored_clip_obj {
                let s0 = c.source_start_sec + ((start_ms / 1000.0) - c.timeline_start_sec).max(0.0);
                let max_src = c.resolved_source_end_sec();
                let s1 = (c.source_start_sec + ((end_ms / 1000.0) - c.timeline_start_sec)).min(max_src);
                if s1 > s0 + 0.01 {
                    (Some(s0), Some(s1))
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            };
            let zoom_id = next_unique_id("zoom");
            doc.zoom_ranges.push(AxcutZoomRegion {
                id: zoom_id.clone(),
                start_ms,
                end_ms,
                clip_id: anchored_clip,
                source_start_sec,
                source_end_sec,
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
            });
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
            doc.annotations.push(AxcutAnnotationRegion {
                id: ann_id.clone(),
                start_ms,
                end_ms,
                clip_id: None,
                source_start_sec: None,
                source_end_sec: None,
                kind,
                content: content.clone(),
                text_content: matches!(kind, AnnotationType::Text).then_some(content),
                image_content: None,
                space: None,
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
                figure_data: None,
                blur_data: None,
            });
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
                fade_in_ms: 0,
                fade_out_ms: 0,
                end_overflow_ms: None,
                muted: false,
                label: label.unwrap_or_else(|| "Audio Track".to_string()),
                origin: RegionOrigin::User,
            });
            Ok(("Add audio track".to_string(), Some(id)))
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
            let mut matched = false;
            let mut patch = |tr: &mut crate::document::AxcutTranscript| {
                if let Some(ref target) = asset_id {
                    if &tr.asset_id != target {
                        return;
                    }
                }
                if let Some(w) = tr.words.iter_mut().find(|w| w.id == word_id) {
                    if w.original_text.is_none() {
                        w.original_text = Some(w.text.clone());
                    }
                    w.text = text.clone();
                    w.source = Some(WordSource::User);
                    matched = true;
                }
                for seg in &mut tr.segments {
                    if !seg.word_ids.is_empty() {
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
                }
            };
            for tr in &mut doc.transcripts {
                patch(tr);
            }
            if let Some(tr) = &mut doc.transcript {
                patch(tr);
            }
            if !matched {
                bail!("transcript word `{word_id}` not found");
            }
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
            Ok(("Insert TTS word".to_string(), Some(new_word_id)))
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
                    id: "w1".into(),
                    segment_id: "seg_1".into(),
                    start_sec: 0.1,
                    end_sec: 0.5,
                    text: "helo".into(),
                    original_text: None,
                    source: None,
                },
                AxcutWord {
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
            },
        ];

        let mut hist = CommandHistory::default();
        // 1. ReorderClip MUST reject atomic inserted-speech clip!
        let err = hist
            .apply(
                &mut doc,
                DocumentCommand::ReorderClip {
                    clip_id: "c_synth".into(),
                    to_index: 0,
                },
            )
            .expect_err("inserted speech clips must not be reorderable");
        assert!(err.to_string().contains("cannot be reordered"));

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
}
