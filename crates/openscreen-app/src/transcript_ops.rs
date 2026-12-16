//! Transcript word-stream operations (`TranscriptPane` parity), filler/silence
//! cutting, Whisper server auto-start, and LLM caption translation.

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use openscreen_core::ai::{build_wire_request, AgentTransport, ChatMessage, ChatRole};
use openscreen_core::ai_http::{HttpsSseTransport, HttpsTransportConfig};
use openscreen_core::document::{
    AssetKind, AudioTrackKind, AxcutAsset, AxcutAssetAudio, AxcutAudioTrack, AxcutCameraTrack,
    AxcutClip, AxcutDocument, AxcutTranscript, AxcutTranscriptSegment, AxcutTrimRange, AxcutWord,
    InsertedSpeechMeta, InsertedSpeechMode, InsertedWebcamMode, RegionOrigin,
    TranscriptSegmentKind, WordSource,
};
use openscreen_core::secrets::SecretString;
use openscreen_core::store::next_unique_id;
use openscreen_core::stt::WhisperServerConfig;
use openscreen_core::timeline::resequence_clips;

use crate::settings_store::{
    probe_stt_runtime, resolve_installed_vad_model, resolve_installed_whisper_model,
};

const FILLER_TOKENS: &[&str] = &[
    "um", "uh", "erm", "er", "ah", "hmm", "euh", "heu", "ben", "bah", "quoi",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptWordItem {
    pub word_id: String,
    pub segment_id: String,
    pub asset_id: String,
    pub clip_id: Option<String>,
    pub text: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub timeline_start_sec: f64,
    pub timeline_end_sec: f64,
    pub trimmed: bool,
    pub edited: bool,
    pub is_filler: bool,
    pub is_synth: bool,
}

fn is_filler_text(raw: &str) -> bool {
    let norm: String = raw
        .trim()
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_ascii_lowercase();
    FILLER_TOKENS.contains(&norm.as_str())
}

fn collect_trims_for_asset<'a>(
    doc: &'a AxcutDocument,
    asset_id: &str,
) -> Vec<&'a AxcutTrimRange> {
    doc.timeline
        .trim_ranges
        .iter()
        .filter(|t| t.asset_id == asset_id)
        .collect()
}

fn word_overlaps_trim(trims: &[&AxcutTrimRange], start_sec: f64, end_sec: f64) -> bool {
    let mid = (start_sec + end_sec) * 0.5;
    trims.iter().any(|t| mid >= t.start_sec && mid <= t.end_sec)
}

fn find_transcript<'a>(doc: &'a AxcutDocument, asset_id: &str) -> Option<&'a AxcutTranscript> {
    let from_vec = doc.transcripts.iter().find(|t| t.asset_id == asset_id);
    if from_vec.is_some() || doc.schema_version >= 4 {
        return from_vec;
    }
    doc.transcript.as_ref().filter(|t| t.asset_id == asset_id)
}

fn append_transcript_words(
    doc: &AxcutDocument,
    transcript: &AxcutTranscript,
    clip_id: Option<&str>,
    win_start: f64,
    win_end: f64,
    tl_offset: f64,
    out: &mut Vec<TranscriptWordItem>,
) {
    let trims = collect_trims_for_asset(doc, &transcript.asset_id);
    if !transcript.words.is_empty() {
        let mut sorted = transcript.words.clone();
        sorted.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
        for w in sorted {
            // Half-open midpoint partition `[win_start, win_end)` ensures a word ending/starting
            // right on a clip split boundary belongs to at most ONE clip (`DEF-R16-1`).
            let mid = 0.5 * (w.start_sec + w.end_sec);
            if mid < win_start || mid >= win_end {
                continue;
            }
            let edited = w
                .original_text
                .as_deref()
                .is_some_and(|orig| orig != w.text.as_str());
            let tl_s = tl_offset + (w.start_sec - win_start).max(0.0);
            let tl_e = tl_offset + (w.end_sec - win_start).max(0.0);
            out.push(TranscriptWordItem {
                word_id: w.id,
                segment_id: w.segment_id,
                asset_id: transcript.asset_id.clone(),
                clip_id: clip_id.map(ToOwned::to_owned),
                is_filler: is_filler_text(&w.text),
                is_synth: w.source == Some(WordSource::Synth),
                trimmed: word_overlaps_trim(&trims, w.start_sec, w.end_sec),
                edited,
                text: w.text,
                start_sec: w.start_sec,
                end_sec: w.end_sec,
                timeline_start_sec: tl_s,
                timeline_end_sec: tl_e,
            });
        }
    } else {
        for seg in &transcript.segments {
            if seg.end_sec <= win_start || seg.start_sec >= win_end {
                continue;
            }
            let parts: Vec<&str> = seg.text.split_whitespace().collect();
            let count = parts.len().max(1);
            let span = (seg.end_sec - seg.start_sec).max(0.05);
            for (idx, part) in parts.into_iter().enumerate() {
                let s0 = seg.start_sec + span * (idx as f64 / count as f64);
                let s1 = seg.start_sec + span * ((idx + 1) as f64 / count as f64);
                let mid = 0.5 * (s0 + s1);
                if mid < win_start || mid >= win_end {
                    continue;
                }
                let tl_s = tl_offset + (s0 - win_start).max(0.0);
                let tl_e = tl_offset + (s1 - win_start).max(0.0);
                out.push(TranscriptWordItem {
                    word_id: format!("{}_w{}", seg.id, idx),
                    segment_id: seg.id.clone(),
                    asset_id: transcript.asset_id.clone(),
                    clip_id: clip_id.map(ToOwned::to_owned),
                    is_filler: is_filler_text(part),
                    is_synth: false,
                    trimmed: word_overlaps_trim(&trims, s0, s1),
                    edited: false,
                    text: part.to_owned(),
                    start_sec: s0,
                    end_sec: s1,
                    timeline_start_sec: tl_s,
                    timeline_end_sec: tl_e,
                });
            }
        }
    }
}

/// Build the continuous word stream shown in the Transcript pane (`recording` or `voiceover`).
pub fn build_transcript_words(doc: &AxcutDocument, lane: &str) -> Vec<TranscriptWordItem> {
    let mut out = Vec::new();
    let mut seen_assets = HashSet::new();

    if lane == "voiceover" {
        for track in doc
            .audio_tracks
            .iter()
            .filter(|t| t.kind == AudioTrackKind::Voiceover && !t.muted)
        {
            if let Some(tr) = find_transcript(doc, &track.asset_id) {
                let s0 = track.source_start_sec.unwrap_or(0.0);
                let s1 = track
                    .source_end_sec
                    .unwrap_or(s0 + track.duration_sec.max(3600.0));
                seen_assets.insert(tr.asset_id.clone());
                append_transcript_words(
                    doc,
                    tr,
                    Some(&track.id),
                    s0,
                    s1,
                    track.start_ms / 1000.0,
                    &mut out,
                );
            }
        }
        return out;
    }

    let mut clips = doc.timeline.clips.clone();
    clips.sort_by(|a, b| a.timeline_start_sec.total_cmp(&b.timeline_start_sec));
    for clip in &clips {
        if let Some(tr) = find_transcript(doc, &clip.asset_id) {
            let s0 = clip.source_start_sec;
            let s1 = clip
                .source_end_sec
                .unwrap_or(s0 + (clip.timeline_end_sec - clip.timeline_start_sec).max(3600.0));
            seen_assets.insert(tr.asset_id.clone());
            append_transcript_words(
                doc,
                tr,
                Some(&clip.id),
                s0,
                s1,
                clip.timeline_start_sec,
                &mut out,
            );
        }
    }

    if out.is_empty() {
        for tr in &doc.transcripts {
            if seen_assets.insert(tr.asset_id.clone()) {
                append_transcript_words(doc, tr, None, 0.0, 1e9, 0.0, &mut out);
            }
        }
        if out.is_empty() && doc.schema_version < 4 {
            if let Some(tr) = doc.transcript.as_ref() {
                append_transcript_words(doc, tr, None, 0.0, 1e9, 0.0, &mut out);
            }
        }
    }
    out
}

pub fn active_cue_word_id(words: &[TranscriptWordItem], playhead_sec: f64) -> Option<&str> {
    words
        .iter()
        .find(|w| {
            !w.trimmed && playhead_sec >= w.timeline_start_sec && playhead_sec <= w.timeline_end_sec
        })
        .map(|w| w.word_id.as_str())
}

pub fn has_voiceover_lane(doc: &AxcutDocument) -> bool {
    doc.audio_tracks
        .iter()
        .any(|t| t.kind == AudioTrackKind::Voiceover && !t.muted)
}

/// Non-destructively cut or restore a word via `timeline.trim_ranges`.
pub fn toggle_trim_for_word(doc: &mut AxcutDocument, word: &TranscriptWordItem) -> bool {
    let mid = (word.start_sec + word.end_sec) * 0.5;
    let before = doc.timeline.trim_ranges.len();
    doc.timeline.trim_ranges.retain(|t| {
        !(t.asset_id == word.asset_id && mid >= t.start_sec && mid <= t.end_sec)
    });
    if doc.timeline.trim_ranges.len() < before {
        return true;
    }
    let start = word.start_sec.max(0.0);
    let end = word.end_sec.max(start + 0.08);
    doc.timeline.trim_ranges.push(AxcutTrimRange {
        id: next_unique_id("trim"),
        asset_id: word.asset_id.clone(),
        clip_id: word.clip_id.clone(),
        start_sec: start,
        end_sec: end,
        reason: format!("Transcript cut: {}", word.text),
        origin: RegionOrigin::User,
    });
    true
}

/// Cut a multi-word selection as one merged non-destructive `AxcutTrimRange` (or restore if all trimmed).
pub fn trim_word_span(doc: &mut AxcutDocument, words: &[TranscriptWordItem]) -> bool {
    let Some(first) = words.first() else {
        return false;
    };
    let all_trimmed = words.iter().all(|w| w.trimmed);
    let asset_id = first.asset_id.clone();
    let clip_id = first.clip_id.clone();
    let start = words
        .iter()
        .map(|w| w.start_sec)
        .fold(f64::INFINITY, f64::min)
        .max(0.0);
    let end = words
        .iter()
        .map(|w| w.end_sec)
        .fold(0.0_f64, f64::max)
        .max(start + 0.08);
    if all_trimmed {
        let before = doc.timeline.trim_ranges.len();
        doc.timeline.trim_ranges.retain(|t| {
            !(t.asset_id == asset_id && t.end_sec >= start - 0.02 && t.start_sec <= end + 0.02)
        });
        return doc.timeline.trim_ranges.len() < before;
    }
    doc.timeline.trim_ranges.push(AxcutTrimRange {
        id: next_unique_id("trim"),
        asset_id,
        clip_id,
        start_sec: start,
        end_sec: end,
        reason: "Transcript cut".to_owned(),
        origin: RegionOrigin::User,
    });
    true
}

/// Cut ONLY kept (`!w.trimmed`) words from `selected_ids`, applying a `0.04 s` inward
/// `breatheCut` safety margin against adjacent kept words so neighboring phonemes aren't clipped.
/// Never restores already-cut words (restore is explicit via the chip or Undo).
pub fn cut_kept_words_with_breathe(
    doc: &mut AxcutDocument,
    all_words: &[TranscriptWordItem],
    selected_ids: &[String],
) -> bool {
    const BREATHE_SEC: f64 = 0.04;
    if selected_ids.is_empty() || all_words.is_empty() {
        return false;
    }
    let sel_set: HashSet<&str> = selected_ids.iter().map(|s| s.as_str()).collect();
    let mut changed = false;
    let mut i = 0usize;
    while i < all_words.len() {
        let w = &all_words[i];
        if !sel_set.contains(w.word_id.as_str()) || w.trimmed {
            i += 1;
            continue;
        }
        // Extend contiguous kept selected run within the same asset & clip.
        let run_start_idx = i;
        let asset_id = w.asset_id.clone();
        let clip_id = w.clip_id.clone();
        let mut run_end_idx = i;
        while run_end_idx + 1 < all_words.len() {
            let nxt = &all_words[run_end_idx + 1];
            if sel_set.contains(nxt.word_id.as_str())
                && !nxt.trimmed
                && nxt.asset_id == asset_id
                && nxt.clip_id == clip_id
            {
                run_end_idx += 1;
            } else {
                break;
            }
        }

        let mut start = all_words[run_start_idx..=run_end_idx]
            .iter()
            .map(|x| x.start_sec)
            .fold(f64::INFINITY, f64::min)
            .max(0.0);
        let mut end = all_words[run_start_idx..=run_end_idx]
            .iter()
            .map(|x| x.end_sec)
            .fold(0.0_f64, f64::max)
            .max(start + 0.04);

        // Apply `breatheCut` (`0.04 s` inward margin) against immediately adjacent KEPT words.
        if run_start_idx > 0 {
            let prev = &all_words[run_start_idx - 1];
            if prev.asset_id == asset_id && !prev.trimmed {
                let target_start = (prev.end_sec + BREATHE_SEC).max(start);
                if end - target_start >= 0.04 {
                    start = target_start;
                }
            }
        }
        if run_end_idx + 1 < all_words.len() {
            let next = &all_words[run_end_idx + 1];
            if next.asset_id == asset_id && !next.trimmed {
                let target_end = (next.start_sec - BREATHE_SEC).min(end);
                if target_end - start >= 0.04 {
                    end = target_end;
                }
            }
        }

        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: next_unique_id("trim"),
            asset_id,
            clip_id,
            start_sec: start,
            end_sec: end.max(start + 0.04),
            reason: if run_start_idx == run_end_idx {
                format!("Transcript cut: {}", all_words[run_start_idx].text)
            } else {
                "Transcript cut".to_owned()
            },
            origin: RegionOrigin::User,
        });
        changed = true;
        i = run_end_idx + 1;
    }
    changed
}

/// Toggle a non-destructive trim range covering an inline silence gap `[start_sec, end_sec]`.
pub fn toggle_trim_span(
    doc: &mut AxcutDocument,
    asset_id: &str,
    start_sec: f64,
    end_sec: f64,
    reason: &str,
) -> bool {
    if end_sec <= start_sec + 0.04 {
        return false;
    }
    let mid = (start_sec + end_sec) * 0.5;
    let before = doc.timeline.trim_ranges.len();
    doc.timeline.trim_ranges.retain(|t| {
        !(t.asset_id == asset_id && mid >= t.start_sec && mid <= t.end_sec)
    });
    if doc.timeline.trim_ranges.len() < before {
        return true;
    }
    doc.timeline.trim_ranges.push(AxcutTrimRange {
        id: next_unique_id("trim"),
        asset_id: asset_id.to_owned(),
        clip_id: doc
            .timeline
            .clips
            .iter()
            .find(|c| {
                c.asset_id == asset_id
                    && start_sec >= c.source_start_sec - 0.05
                    && start_sec <= c.resolved_source_end_sec() + 0.05
            })
            .map(|c| c.id.clone()),
        start_sec: start_sec.max(0.0),
        end_sec,
        reason: reason.to_owned(),
        origin: RegionOrigin::User,
    });
    true
}

fn revert_transcript_word_in(tr: &mut AxcutTranscript, word_id: &str) -> bool {
    let mut touched_seg: Option<String> = None;
    for w in &mut tr.words {
        if w.id == word_id {
            if let Some(orig) = w.original_text.take() {
                w.text = orig;
                w.source = Some(WordSource::Asr);
                touched_seg = Some(w.segment_id.clone());
            }
            break;
        }
    }
    if let Some(seg_id) = touched_seg {
        let joined = tr
            .words
            .iter()
            .filter(|w| w.segment_id == seg_id)
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(seg) = tr.segments.iter_mut().find(|s| s.id == seg_id) {
            seg.text = joined;
        }
        return true;
    }
    false
}

pub fn revert_word_text(doc: &mut AxcutDocument, asset_id: &str, word_id: &str) -> bool {
    let mut changed = false;
    for tr in &mut doc.transcripts {
        if tr.asset_id == asset_id && revert_transcript_word_in(tr, word_id) {
            changed = true;
        }
    }
    if doc.schema_version < 4 {
        if let Some(tr) = doc.transcript.as_mut() {
            if tr.asset_id == asset_id && revert_transcript_word_in(tr, word_id) {
                changed = true;
            }
        }
    }
    changed
}

fn update_transcript_word_in(tr: &mut AxcutTranscript, word_id: &str, new_text: &str) -> bool {
    let mut changed = false;
    let mut touched_seg: Option<String> = None;
    for w in &mut tr.words {
        if w.id == word_id {
            if w.original_text.is_none() {
                w.original_text = Some(w.text.clone());
            }
            w.text = new_text.to_owned();
            w.source = Some(WordSource::User);
            touched_seg = Some(w.segment_id.clone());
            changed = true;
            break;
        }
    }
    if let Some(seg_id) = touched_seg {
        let joined = tr
            .words
            .iter()
            .filter(|w| w.segment_id == seg_id && !w.text.trim().is_empty())
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(seg) = tr.segments.iter_mut().find(|s| s.id == seg_id) {
            seg.text = joined;
        }
    }
    changed
}

pub fn set_word_text(
    doc: &mut AxcutDocument,
    asset_id: &str,
    word_id: &str,
    raw_text: &str,
) -> bool {
    let clean = raw_text.trim();
    let mut changed = false;
    for tr in &mut doc.transcripts {
        if tr.asset_id == asset_id && update_transcript_word_in(tr, word_id, clean) {
            changed = true;
        }
    }
    if let Some(tr) = doc.transcript.as_mut() {
        if tr.asset_id == asset_id && update_transcript_word_in(tr, word_id, clean) {
            changed = true;
        }
    }
    changed
}

fn insert_word_into_transcript(
    tr: &mut AxcutTranscript,
    anchor_word_id: Option<&str>,
    text: &str,
) -> Option<String> {
    let clean = text.trim();
    if clean.is_empty() {
        return None;
    }
    let anchor_idx = anchor_word_id
        .and_then(|aid| tr.words.iter().position(|w| w.id == aid))
        .unwrap_or_else(|| tr.words.len().saturating_sub(1));
    let (seg_id, start_sec, end_sec) = if let Some(anchor) = tr.words.get(anchor_idx) {
        (anchor.segment_id.clone(), anchor.end_sec, anchor.end_sec + 0.35)
    } else {
        let seg_id = tr
            .segments
            .first()
            .map(|s| s.id.clone())
            .unwrap_or_else(|| next_unique_id("seg"));
        (seg_id, 0.0, 0.4)
    };
    let new_id = next_unique_id("word_synth");
    let word = AxcutWord {
        id: new_id.clone(),
        segment_id: seg_id.clone(),
        start_sec,
        end_sec,
        text: clean.to_owned(),
        original_text: None,
        source: Some(WordSource::Synth),
    };
    let insert_at = if tr.words.is_empty() {
        0
    } else {
        (anchor_idx + 1).min(tr.words.len())
    };
    tr.words.insert(insert_at, word);
    if let Some(seg) = tr.segments.iter_mut().find(|s| s.id == seg_id) {
        seg.word_ids.push(new_id.clone());
        seg.end_sec = seg.end_sec.max(end_sec);
        seg.text = tr
            .words
            .iter()
            .filter(|w| w.segment_id == seg_id)
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
    } else {
        tr.segments.push(AxcutTranscriptSegment {
            id: seg_id,
            kind: TranscriptSegmentKind::Speech,
            start_sec,
            end_sec,
            text: clean.to_owned(),
            word_ids: vec![new_id.clone()],
        });
    }
    Some(new_id)
}

pub fn insert_synth_word(
    doc: &mut AxcutDocument,
    asset_id: &str,
    anchor_word_id: Option<&str>,
    text: &str,
) -> Option<String> {
    if let Some(tr) = doc.transcripts.iter_mut().find(|t| t.asset_id == asset_id) {
        return insert_word_into_transcript(tr, anchor_word_id, text);
    }
    if let Some(tr) = doc.transcript.as_mut().filter(|t| t.asset_id == asset_id) {
        return insert_word_into_transcript(tr, anchor_word_id, text);
    }
    None
}

/// Side relative to an anchor word where new inserted speech should be spliced.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InsertSpeechSide {
    Before,
    #[default]
    After,
}

#[derive(Debug, Clone)]
pub struct SpliceInsertedSpeechInput {
    pub text: String,
    pub provider: String,
    pub voice_id: String,
    pub mode: InsertedSpeechMode,
    pub webcam_mode: InsertedWebcamMode,
    pub clip_media_path: String,
    pub audio_path: Option<String>,
    pub animated_webcam_path: Option<String>,
    pub duration_sec: f64,
    pub host_asset_id: Option<String>,
    pub anchor_word_id: Option<String>,
    pub side: InsertSpeechSide,
    pub caption_lane: String,
    pub language: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpliceInsertedSpeechOutcome {
    pub clip_id: String,
    pub asset_id: String,
    pub word_ids: Vec<String>,
    pub timeline_start_sec: f64,
    pub duration_sec: f64,
    pub split_source_sec: f64,
    pub host_asset_id: String,
}

fn short_speech_label(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= 36 {
        trimmed.to_owned()
    } else {
        let prefix: String = trimmed.chars().take(35).collect();
        format!("{prefix}…")
    }
}

fn build_synth_transcript(
    asset_id: &str,
    text: &str,
    duration_sec: f64,
    language: &str,
) -> (AxcutTranscript, Vec<String>) {
    let dur = duration_sec.max(0.2);
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let seg_id = next_unique_id("seg_synth");
    let mut words = Vec::with_capacity(tokens.len());
    let mut word_ids = Vec::with_capacity(tokens.len());

    if !tokens.is_empty() {
        let weights: Vec<f64> = tokens
            .iter()
            .map(|t| (t.chars().count().max(1)) as f64)
            .collect();
        let total_w: f64 = weights.iter().sum::<f64>().max(1.0);
        let mut cursor = 0.0_f64;
        for (tok, w) in tokens.iter().zip(weights.iter()) {
            let span = dur * (*w / total_w);
            let s0 = cursor;
            let s1 = (cursor + span).min(dur);
            cursor = s1;
            let wid = next_unique_id("word_synth");
            word_ids.push(wid.clone());
            words.push(AxcutWord {
                id: wid,
                segment_id: seg_id.clone(),
                start_sec: s0,
                end_sec: s1.max(s0 + 0.02),
                text: (*tok).to_owned(),
                original_text: None,
                source: Some(WordSource::Synth),
            });
        }
    }

    let transcript = AxcutTranscript {
        asset_id: asset_id.to_owned(),
        language: if language.trim().is_empty() {
            "en".to_owned()
        } else {
            language.trim().to_owned()
        },
        source_dsl_path: None,
        source_json_path: None,
        segments: vec![AxcutTranscriptSegment {
            id: seg_id,
            kind: TranscriptSegmentKind::Speech,
            start_sec: 0.0,
            end_sec: dur,
            text: text.trim().to_owned(),
            word_ids: word_ids.clone(),
        }],
        words,
    };
    (transcript, word_ids)
}

#[allow(clippy::too_many_arguments)]
fn rederive_anchored_span_ms(
    clips: &[AxcutClip],
    clip_id: Option<&str>,
    src_start: Option<f64>,
    src_end: Option<f64>,
    fallback_start_ms: f64,
    fallback_end_ms: f64,
    insert_ruler_sec: f64,
    delta_sec: f64,
) -> (f64, f64) {
    if let (Some(cid), Some(ss), Some(se)) = (clip_id, src_start, src_end) {
        if let Some(c) = clips.iter().find(|c| c.id == cid) {
            let c_s0 = c.source_start_sec;
            let c_s1 = c.resolved_source_end_sec();
            let clamped_s = ss.clamp(c_s0, c_s1);
            let clamped_e = se.clamp(clamped_s, c_s1);
            let ns = (c.timeline_start_sec + (clamped_s - c_s0)) * 1000.0;
            let ne = (c.timeline_start_sec + (clamped_e - c_s0)) * 1000.0;
            return (ns.max(0.0), ne.max(ns + 10.0));
        }
    }
    let split_ms = insert_ruler_sec * 1000.0;
    let delta_ms = delta_sec * 1000.0;
    if fallback_start_ms >= split_ms - 1.0 {
        let ns = (fallback_start_ms + delta_ms).max(0.0);
        let ne = (fallback_end_ms + delta_ms).max(ns + 10.0);
        (ns, ne)
    } else if fallback_end_ms > split_ms + 1.0 {
        (fallback_start_ms, (fallback_end_ms + delta_ms).max(fallback_start_ms + 10.0))
    } else {
        (fallback_start_ms, fallback_end_ms)
    }
}

/// Fan out clip-anchored regions across a split (`left_id` -> `left_id` + `right_id`)
/// and re-derive ruler timestamps after a timeline shift of `delta_sec` at `insert_ruler_sec`.
fn fan_out_and_rederive_regions(
    doc: &mut AxcutDocument,
    split_ids: Option<(&str, &str, f64)>,
    insert_ruler_sec: f64,
    delta_sec: f64,
) {
    if let Some((left_id, right_id, split_src)) = split_ids {
        // Fan out trims anchored to `left_id`.
        let mut extra_trims = Vec::new();
        for t in &mut doc.timeline.trim_ranges {
            if t.clip_id.as_deref() == Some(left_id) {
                if t.start_sec >= split_src - 1e-4 {
                    t.clip_id = Some(right_id.to_owned());
                } else if t.end_sec > split_src + 1e-4 {
                    let mut right_t = t.clone();
                    right_t.id = next_unique_id("trim");
                    right_t.clip_id = Some(right_id.to_owned());
                    right_t.start_sec = split_src;
                    t.end_sec = split_src;
                    extra_trims.push(right_t);
                }
            }
        }
        doc.timeline.trim_ranges.extend(extra_trims);

        // Fan out zooms anchored to `left_id`.
        let mut extra_zooms = Vec::new();
        for z in &mut doc.zoom_ranges {
            if z.clip_id.as_deref() == Some(left_id) {
                if let (Some(ss), Some(se)) = (z.source_start_sec, z.source_end_sec) {
                    if ss >= split_src - 1e-4 {
                        z.clip_id = Some(right_id.to_owned());
                    } else if se > split_src + 1e-4 {
                        let mut rz = z.clone();
                        rz.id = next_unique_id("zoom");
                        rz.clip_id = Some(right_id.to_owned());
                        rz.source_start_sec = Some(split_src);
                        z.source_end_sec = Some(split_src);
                        extra_zooms.push(rz);
                    }
                }
            }
        }
        doc.zoom_ranges.extend(extra_zooms);

        // Fan out annotations anchored to `left_id`.
        let mut extra_ann = Vec::new();
        for a in &mut doc.annotations {
            if a.clip_id.as_deref() == Some(left_id) {
                if let (Some(ss), Some(se)) = (a.source_start_sec, a.source_end_sec) {
                    if ss >= split_src - 1e-4 {
                        a.clip_id = Some(right_id.to_owned());
                    } else if se > split_src + 1e-4 {
                        let mut ra = a.clone();
                        ra.id = next_unique_id("ann");
                        ra.clip_id = Some(right_id.to_owned());
                        ra.source_start_sec = Some(split_src);
                        a.source_end_sec = Some(split_src);
                        extra_ann.push(ra);
                    }
                }
            }
        }
        doc.annotations.extend(extra_ann);

        // Fan out existing user layout regions (NEVER inserting new LayoutLane pills!).
        if let Some(lrs) = doc.layout_regions.as_mut() {
            let mut extra_lr = Vec::new();
            for lr in lrs.iter_mut() {
                if lr.clip_id.as_deref() == Some(left_id) {
                    if let (Some(ss), Some(se)) = (lr.source_start_sec, lr.source_end_sec) {
                        if ss >= split_src - 1e-4 {
                            lr.clip_id = Some(right_id.to_owned());
                        } else if se > split_src + 1e-4 {
                            let mut rlr = lr.clone();
                            rlr.id = next_unique_id("layout");
                            rlr.clip_id = Some(right_id.to_owned());
                            rlr.source_start_sec = Some(split_src);
                            lr.source_end_sec = Some(split_src);
                            extra_lr.push(rlr);
                        }
                    }
                }
            }
            lrs.extend(extra_lr);
        }
    }

    let clips_snapshot = doc.timeline.clips.clone();
    for z in &mut doc.zoom_ranges {
        let (ns, ne) = rederive_anchored_span_ms(
            &clips_snapshot,
            z.clip_id.as_deref(),
            z.source_start_sec,
            z.source_end_sec,
            z.start_ms,
            z.end_ms,
            insert_ruler_sec,
            delta_sec,
        );
        z.start_ms = ns;
        z.end_ms = ne;
    }
    for a in &mut doc.annotations {
        let (ns, ne) = rederive_anchored_span_ms(
            &clips_snapshot,
            a.clip_id.as_deref(),
            a.source_start_sec,
            a.source_end_sec,
            a.start_ms,
            a.end_ms,
            insert_ruler_sec,
            delta_sec,
        );
        a.start_ms = ns;
        a.end_ms = ne;
    }
    if let Some(lrs) = doc.layout_regions.as_mut() {
        for lr in lrs.iter_mut() {
            let (ns, ne) = rederive_anchored_span_ms(
                &clips_snapshot,
                lr.clip_id.as_deref(),
                lr.source_start_sec,
                lr.source_end_sec,
                lr.start_ms,
                lr.end_ms,
                insert_ruler_sec,
                delta_sec,
            );
            lr.start_ms = ns;
            lr.end_ms = ne;
        }
    }
    for r in &mut doc.timeline.speed_ranges {
        if r.start_sec >= insert_ruler_sec - 1e-4 {
            r.start_sec = (r.start_sec + delta_sec).max(0.0);
            r.end_sec = (r.end_sec + delta_sec).max(r.start_sec + 0.05);
        } else if r.end_sec > insert_ruler_sec + 1e-4 {
            r.end_sec = (r.end_sec + delta_sec).max(r.start_sec + 0.05);
        }
    }
    for r in &mut doc.timeline.mute_ranges {
        if r.start_sec >= insert_ruler_sec - 1e-4 {
            r.start_sec = (r.start_sec + delta_sec).max(0.0);
            r.end_sec = (r.end_sec + delta_sec).max(r.start_sec + 0.05);
        } else if r.end_sec > insert_ruler_sec + 1e-4 {
            r.end_sec = (r.end_sec + delta_sec).max(r.start_sec + 0.05);
        }
    }
}

/// Splice ONE atomic inserted-speech clip into the Main Clip Track (`[Clip A] [✨ AI Speech] [Clip B]`)
/// — or split & shift a voiceover take when `caption_lane == "voiceover"`.
/// Never creates a new timeline lane and never mutates `doc.layout_regions` (`LayoutLane`);
/// `openscreen_core::scene::build_scene_description` compiles the forced internal layout
/// (`NoWebcam` or `PictureInPicture`) directly from `clip.inserted_speech`.
pub fn splice_inserted_speech_clip(
    doc: &mut AxcutDocument,
    input: SpliceInsertedSpeechInput,
) -> Result<SpliceInsertedSpeechOutcome> {
    let clean_text = input.text.trim().to_owned();
    if clean_text.is_empty() {
        bail!("inserted speech text cannot be empty");
    }
    let dur = input.duration_sec.max(0.25);

    if input.caption_lane == "voiceover" {
        let synth_asset_id = format!("ext:{}", next_unique_id("synth"));
        let audio_file = input
            .audio_path
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| input.clip_media_path.clone());
        doc.assets.push(AxcutAsset {
            id: synth_asset_id.clone(),
            kind: AssetKind::Audio,
            label: short_speech_label(&clean_text),
            original_path: audio_file,
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(dur),
            size_bytes: None,
            video: None,
            audio: Some(AxcutAssetAudio {
                codec: "pcm_s16le".into(),
                sample_rate: 48_000,
                channels: 2,
            }),
            transcription_failure: None,
            camera_track: None,
        });
        let (tr, word_ids) =
            build_synth_transcript(&synth_asset_id, &clean_text, dur, &input.language);
        doc.transcripts.push(tr);

        let vo_words = build_transcript_words(doc, "voiceover");
        let anchor = input
            .anchor_word_id
            .as_deref()
            .and_then(|aid| vo_words.iter().find(|w| w.word_id == aid));
        let (insert_ms, host_asset_id, split_src) = if let Some(w) = anchor {
            let ms = match input.side {
                InsertSpeechSide::Before => w.timeline_start_sec * 1000.0,
                InsertSpeechSide::After => w.timeline_end_sec * 1000.0,
            };
            let s = match input.side {
                InsertSpeechSide::Before => w.start_sec,
                InsertSpeechSide::After => w.end_sec,
            };
            (ms, w.asset_id.clone(), s)
        } else {
            let end_ms = doc
                .audio_tracks
                .iter()
                .filter(|t| t.kind == AudioTrackKind::Voiceover)
                .map(|t| t.end_ms)
                .fold(0.0_f64, f64::max);
            (
                end_ms,
                input.host_asset_id.clone().unwrap_or_default(),
                end_ms / 1000.0,
            )
        };

        let dur_ms = dur * 1000.0;
        // Split any overlapping voiceover track at `insert_ms` and shift downstream takes right.
        let mut split_right: Vec<AxcutAudioTrack> = Vec::new();
        for t in &mut doc.audio_tracks {
            if t.kind != AudioTrackKind::Voiceover {
                continue;
            }
            if t.start_ms >= insert_ms - 1.0 {
                t.start_ms += dur_ms;
                t.end_ms += dur_ms;
            } else if t.end_ms > insert_ms + 20.0 {
                let cut_offset_sec = ((insert_ms - t.start_ms) / 1000.0).max(0.0);
                let orig_src_start = t.source_start_sec.unwrap_or(0.0);
                let orig_src_end = t.source_end_sec.unwrap_or(t.duration_sec);
                let split_at = (orig_src_start + cut_offset_sec).min(orig_src_end);
                let mut right = t.clone();
                right.id = next_unique_id("voiceover");
                right.start_ms = insert_ms + dur_ms;
                right.end_ms = t.end_ms + dur_ms;
                right.source_start_sec = Some(split_at);
                right.source_end_sec = Some(orig_src_end);
                t.end_ms = insert_ms;
                t.source_end_sec = Some(split_at);
                split_right.push(right);
            }
        }
        let track_id = next_unique_id("voiceover_synth");
        doc.audio_tracks.push(AxcutAudioTrack {
            id: track_id.clone(),
            track_id: Some("voiceover".into()),
            start_ms: insert_ms,
            end_ms: insert_ms + dur_ms,
            clip_id: None,
            source_start_sec: Some(0.0),
            source_end_sec: Some(dur),
            asset_id: synth_asset_id.clone(),
            kind: AudioTrackKind::Voiceover,
            duration_sec: dur,
            offset_ms: 0,
            gain_db: 0.0,
            loop_enabled: false,
            fade_in_ms: 30,
            fade_out_ms: 40,
            end_overflow_ms: None,
            muted: false,
            label: format!("AI Speech: {}", short_speech_label(&clean_text)),
            origin: RegionOrigin::User,
        });
        doc.audio_tracks.extend(split_right);
        doc.audio_tracks
            .sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));

        return Ok(SpliceInsertedSpeechOutcome {
            clip_id: track_id,
            asset_id: synth_asset_id,
            word_ids,
            timeline_start_sec: insert_ms / 1000.0,
            duration_sec: dur,
            split_source_sec: split_src,
            host_asset_id,
        });
    }

    // Recording lane: resolve host clip and cut source time.
    if doc.timeline.clips.is_empty() {
        bail!("project has no timeline clips to splice inserted speech into");
    }
    let rec_words = build_transcript_words(doc, "recording");
    let anchor = input
        .anchor_word_id
        .as_deref()
        .and_then(|aid| rec_words.iter().find(|w| w.word_id == aid));

    let (host_clip_idx, t_src) = if let Some(w) = anchor {
        let cut = match input.side {
            InsertSpeechSide::Before => w.start_sec,
            InsertSpeechSide::After => w.end_sec,
        };
        let idx = w
            .clip_id
            .as_deref()
            .and_then(|cid| doc.timeline.clips.iter().position(|c| c.id == cid))
            .or_else(|| {
                doc.timeline.clips.iter().position(|c| {
                    c.asset_id == w.asset_id
                        && cut >= c.source_start_sec - 0.05
                        && cut <= c.resolved_source_end_sec() + 0.05
                })
            })
            .unwrap_or_else(|| doc.timeline.clips.len() - 1);
        (idx, cut)
    } else if let Some(aid) = input.host_asset_id.as_deref() {
        let idx = doc
            .timeline
            .clips
            .iter()
            .rposition(|c| c.asset_id == aid && !c.is_synth_speech())
            .unwrap_or_else(|| doc.timeline.clips.len() - 1);
        let end_src = doc.timeline.clips[idx].resolved_source_end_sec();
        (idx, end_src)
    } else {
        let idx = doc
            .timeline
            .clips
            .iter()
            .rposition(|c| !c.is_synth_speech())
            .unwrap_or_else(|| doc.timeline.clips.len() - 1);
        let end_src = doc.timeline.clips[idx].resolved_source_end_sec();
        (idx, end_src)
    };

    let host_clip = doc.timeline.clips[host_clip_idx].clone();
    let host_asset = doc.assets.iter().find(|a| a.id == host_clip.asset_id).cloned();
    let host_video = host_asset.as_ref().and_then(|a| a.video.clone());
    let host_cam_dims = host_asset
        .as_ref()
        .and_then(|a| a.camera_track.as_ref())
        .map(|ct| (ct.width, ct.height));

    let synth_asset_id = format!("ext:{}", next_unique_id("synth"));
    // Pure SSOT: camera stream exists iff a generated lip-sync video path is supplied.
    let clean_webcam_path = input
        .animated_webcam_path
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty());
    let effective_webcam_mode = if clean_webcam_path.is_some() {
        InsertedWebcamMode::AnimatePip
    } else {
        InsertedWebcamMode::HideWebcam
    };
    let camera_track = clean_webcam_path.as_deref().map(|p| AxcutCameraTrack {
        source_path: p.to_owned(),
        start_ms: 0.0,
        offset_ms: 0,
        visible: true,
        width: host_cam_dims.and_then(|d| d.0),
        height: host_cam_dims.and_then(|d| d.1),
        ..Default::default()
    });

    doc.assets.push(AxcutAsset {
        id: synth_asset_id.clone(),
        kind: AssetKind::Video,
        label: short_speech_label(&clean_text),
        original_path: input.clip_media_path,
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(dur),
        size_bytes: None,
        video: host_video,
        audio: (input.mode == InsertedSpeechMode::Voice).then(|| AxcutAssetAudio {
            codec: "aac".into(),
            sample_rate: 48_000,
            channels: 2,
        }),
        transcription_failure: None,
        camera_track,
    });

    let (synth_tr, word_ids) =
        build_synth_transcript(&synth_asset_id, &clean_text, dur, &input.language);
    doc.transcripts.push(synth_tr);

    let synth_clip_id = next_unique_id("clip_synth");
    let synth_clip = AxcutClip {
        id: synth_clip_id.clone(),
        asset_id: synth_asset_id.clone(),
        source_start_sec: 0.0,
        source_end_sec: Some(dur),
        timeline_start_sec: 0.0,
        timeline_end_sec: dur,
        word_refs: word_ids.clone(),
        origin: RegionOrigin::User,
        reason: format!("AI Speech ({})", input.provider),
        crop_region: None,
        rotation: None,
        inserted_speech: Some(InsertedSpeechMeta {
            text: clean_text,
            provider: input.provider,
            voice_id: input.voice_id,
            mode: input.mode,
            webcam_mode: effective_webcam_mode,
            parent_source_asset_id: host_clip.asset_id.clone(),
            split_source_sec: t_src,
            animated_webcam_path: clean_webcam_path,
        }),
    };

    let c_s0 = host_clip.source_start_sec;
    let c_s1 = host_clip.resolved_source_end_sec();
    let clamped_cut = t_src.clamp(c_s0, c_s1);

    let split_ids: Option<(String, String, f64)> = if host_clip.is_synth_speech() {
        // Insert adjacent to an existing synth clip without splitting it.
        let insert_idx = match input.side {
            InsertSpeechSide::Before => host_clip_idx,
            InsertSpeechSide::After => host_clip_idx + 1,
        };
        doc.timeline.clips.insert(insert_idx, synth_clip);
        None
    } else if clamped_cut <= c_s0 + 0.02 {
        doc.timeline.clips.insert(host_clip_idx, synth_clip);
        None
    } else if clamped_cut >= c_s1 - 0.02 {
        doc.timeline.clips.insert(host_clip_idx + 1, synth_clip);
        None
    } else {
        let right_id = next_unique_id("clip");
        let left_len = (clamped_cut - c_s0).max(0.001);
        let right_len = (c_s1 - clamped_cut).max(0.001);
        let left = AxcutClip {
            source_end_sec: Some(clamped_cut),
            timeline_start_sec: host_clip.timeline_start_sec,
            timeline_end_sec: host_clip.timeline_start_sec + left_len,
            ..host_clip.clone()
        };
        let right = AxcutClip {
            id: right_id.clone(),
            source_start_sec: clamped_cut,
            source_end_sec: Some(c_s1),
            timeline_start_sec: 0.0,
            timeline_end_sec: right_len,
            word_refs: Vec::new(),
            ..host_clip.clone()
        };
        let left_id = left.id.clone();
        doc.timeline
            .clips
            .splice(host_clip_idx..=host_clip_idx, [left, synth_clip, right]);
        Some((left_id, right_id, clamped_cut))
    };

    doc.timeline.clips = resequence_clips(&doc.timeline.clips);
    let timeline_start_sec = doc
        .timeline
        .clips
        .iter()
        .find(|c| c.id == synth_clip_id)
        .map(|c| c.timeline_start_sec)
        .unwrap_or(0.0);

    let split_ref = split_ids
        .as_ref()
        .map(|(l, r, s)| (l.as_str(), r.as_str(), *s));
    fan_out_and_rederive_regions(doc, split_ref, timeline_start_sec, dur);

    Ok(SpliceInsertedSpeechOutcome {
        clip_id: synth_clip_id,
        asset_id: synth_asset_id,
        word_ids,
        timeline_start_sec,
        duration_sec: dur,
        split_source_sec: clamped_cut,
        host_asset_id: host_clip.asset_id,
    })
}

/// Update an existing atomic inserted-speech clip in place (re-generated voice, updated text,
/// subtitle-only switch, or attaching an opt-in `AnimatePip` continuity webcam clip).
#[allow(clippy::too_many_arguments)]
pub fn replace_inserted_speech_clip(
    doc: &mut AxcutDocument,
    clip_id: &str,
    new_text: &str,
    provider: &str,
    voice_id: &str,
    mode: InsertedSpeechMode,
    webcam_mode: InsertedWebcamMode,
    clip_media_path: Option<&str>,
    animated_webcam_path: Option<String>,
    new_duration_sec: f64,
) -> Result<SpliceInsertedSpeechOutcome> {
    let clean_text = new_text.trim().to_owned();
    if clean_text.is_empty() {
        bail!("inserted speech text cannot be empty");
    }
    let dur = new_duration_sec.max(0.25);
    let idx = doc
        .timeline
        .clips
        .iter()
        .position(|c| c.id == clip_id && c.is_synth_speech())
        .ok_or_else(|| anyhow::anyhow!("inserted speech clip `{clip_id}` not found"))?;

    let old_dur = (doc.timeline.clips[idx].timeline_end_sec
        - doc.timeline.clips[idx].timeline_start_sec)
        .max(0.0);
    let old_start = doc.timeline.clips[idx].timeline_start_sec;
    let synth_asset_id = doc.timeline.clips[idx].asset_id.clone();
    let old_meta = doc.timeline.clips[idx]
        .inserted_speech
        .clone()
        .expect("is_synth_speech checked");
    let host_cam_dims = doc
        .assets
        .iter()
        .find(|a| a.id == old_meta.parent_source_asset_id)
        .and_then(|a| a.camera_track.as_ref())
        .map(|ct| (ct.width, ct.height));

    // Pure SSOT & atomic voice + lip-sync invariant:
    // NEVER carry over a stale `old_meta.animated_webcam_path` or `asset.camera_track` when
    // replacing speech — voice and lip-sync ALWAYS bind atomically as one regenerated pair!
    let _ = webcam_mode;
    let effective_webcam_path = animated_webcam_path
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty());
    let effective_webcam_mode = if effective_webcam_path.is_some() {
        InsertedWebcamMode::AnimatePip
    } else {
        InsertedWebcamMode::HideWebcam
    };
    if let Some(asset) = doc.assets.iter_mut().find(|a| a.id == synth_asset_id) {
        asset.label = short_speech_label(&clean_text);
        if let Some(mp) = clip_media_path.filter(|s| !s.trim().is_empty()) {
            asset.original_path = mp.to_owned();
        }
        asset.duration_sec = Some(dur);
        asset.audio = (mode == InsertedSpeechMode::Voice).then(|| AxcutAssetAudio {
            codec: "aac".into(),
            sample_rate: 48_000,
            channels: 2,
        });
        asset.camera_track = effective_webcam_path.as_deref().map(|p| AxcutCameraTrack {
            source_path: p.to_owned(),
            start_ms: 0.0,
            offset_ms: 0,
            visible: true,
            width: host_cam_dims.and_then(|d| d.0),
            height: host_cam_dims.and_then(|d| d.1),
            ..Default::default()
        });
    }

    let lang = doc
        .transcripts
        .iter()
        .find(|t| t.asset_id == synth_asset_id)
        .map(|t| t.language.clone())
        .unwrap_or_else(|| "en".into());
    let (new_tr, word_ids) = build_synth_transcript(&synth_asset_id, &clean_text, dur, &lang);
    if let Some(existing) = doc
        .transcripts
        .iter_mut()
        .find(|t| t.asset_id == synth_asset_id)
    {
        *existing = new_tr;
    } else {
        doc.transcripts.push(new_tr);
    }

    let clip = &mut doc.timeline.clips[idx];
    clip.source_start_sec = 0.0;
    clip.source_end_sec = Some(dur);
    clip.timeline_end_sec = clip.timeline_start_sec + dur;
    clip.word_refs = word_ids.clone();
    clip.reason = format!("AI Speech ({provider})");
    clip.inserted_speech = Some(InsertedSpeechMeta {
        text: clean_text,
        provider: provider.to_owned(),
        voice_id: voice_id.to_owned(),
        mode,
        webcam_mode: effective_webcam_mode,
        parent_source_asset_id: old_meta.parent_source_asset_id.clone(),
        split_source_sec: old_meta.split_source_sec,
        animated_webcam_path: effective_webcam_path,
    });

    doc.timeline.clips = resequence_clips(&doc.timeline.clips);
    let delta = dur - old_dur;
    if delta.abs() > 1e-4 {
        fan_out_and_rederive_regions(doc, None, old_start + old_dur, delta);
    }

    let timeline_start_sec = doc
        .timeline
        .clips
        .iter()
        .find(|c| c.id == clip_id)
        .map(|c| c.timeline_start_sec)
        .unwrap_or(old_start);
    Ok(SpliceInsertedSpeechOutcome {
        clip_id: clip_id.to_owned(),
        asset_id: synth_asset_id,
        word_ids,
        timeline_start_sec,
        duration_sec: dur,
        split_source_sec: old_meta.split_source_sec,
        host_asset_id: old_meta.parent_source_asset_id,
    })
}

/// Remove an atomic inserted-speech clip (by clip id or its synthetic asset id), prune its
/// synthetic asset/transcript, ripple downstream regions left, and cleanly rejoin contiguous
/// `Clip A + Clip B` back into one uninterrupted clip.
pub fn remove_inserted_speech_clip(doc: &mut AxcutDocument, clip_or_asset_id: &str) -> bool {
    let Some(removed_idx) = doc.timeline.clips.iter().position(|c| {
        c.is_synth_speech()
            && (c.id == clip_or_asset_id || c.asset_id == clip_or_asset_id)
    }) else {
        return false;
    };
    let removed = doc.timeline.clips.remove(removed_idx);
    let rem_start = removed.timeline_start_sec;
    let rem_dur = (removed.timeline_end_sec - removed.timeline_start_sec).max(0.0);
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

    doc.timeline
        .trim_ranges
        .retain(|t| t.clip_id.as_deref() != Some(removed.id.as_str()));
    doc.zoom_ranges
        .retain(|z| z.clip_id.as_deref() != Some(removed.id.as_str()));
    doc.annotations
        .retain(|a| a.clip_id.as_deref() != Some(removed.id.as_str()));
    if let Some(lrs) = doc.layout_regions.as_mut() {
        lrs.retain(|lr| lr.clip_id.as_deref() != Some(removed.id.as_str()));
    }

    // Rejoin contiguous `Clip A + Clip B` into one uninterrupted clip.
    if removed_idx > 0 && removed_idx < doc.timeline.clips.len() {
        let left_idx = removed_idx - 1;
        let right_idx = removed_idx;
        let can_rejoin = {
            let left = &doc.timeline.clips[left_idx];
            let right = &doc.timeline.clips[right_idx];
            !left.is_synth_speech()
                && !right.is_synth_speech()
                && left.asset_id == right.asset_id
                && (left.resolved_source_end_sec() - right.source_start_sec).abs() <= 0.05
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

    doc.timeline.clips = resequence_clips(&doc.timeline.clips);
    fan_out_and_rederive_regions(doc, None, rem_start + rem_dur, -rem_dur);
    true
}

/// Placement mode for a from-scratch Pipeline B talking-avatar video clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvatarClipPlacement {
    /// Append as a standalone full-frame presenter clip at the end of the timeline.
    AppendClip,
    /// Prepend as a standalone full-frame presenter clip at the start of the timeline.
    PrependClip,
    /// Attach as `camera_track` overlay on an existing screen-only clip so Layout controls it.
    CameraOverlay,
}

#[derive(Debug, Clone)]
pub struct AttachAvatarClipOutcome {
    pub clip_id: String,
    pub asset_id: String,
    pub word_ids: Vec<String>,
    pub timeline_start_sec: f64,
    pub duration_sec: f64,
}

/// Attach a from-scratch generated talking-avatar video into `doc`:
/// - `AppendClip` / `PrependClip`: adds a real standalone video clip with pre-aligned transcript
///   words so captions & transcript work immediately (zero Whisper wait).
/// - `CameraOverlay`: attaches the avatar video as `asset.camera_track` on `target_clip_id` (or the
///   first non-synth clip) so the Layout layer controls PiP / Fullscreen / Split agnostically,
///   attaches the synced WAV voiceover track when `audio_path` is provided (since `camera_track` is
///   video-only in the mixer), and ensures `webcamLayoutPreset` is not stuck on `no-webcam`.
#[allow(clippy::too_many_arguments)]
pub fn attach_generated_avatar_clip_to_doc(
    doc: &mut AxcutDocument,
    video_path: &str,
    audio_path: Option<&str>,
    script: &str,
    duration_sec: f64,
    width: u32,
    height: u32,
    fps: f64,
    language: &str,
    placement: AvatarClipPlacement,
    target_clip_id: Option<&str>,
) -> Result<AttachAvatarClipOutcome> {
    let dur = duration_sec.max(0.35);
    let clean_text = script.trim().to_owned();
    let vpath = video_path.trim().to_owned();
    if vpath.is_empty() {
        bail!("avatar video path cannot be empty");
    }

    if placement == AvatarClipPlacement::CameraOverlay {
        let clip_idx = target_clip_id
            .and_then(|cid| doc.timeline.clips.iter().position(|c| c.id == cid))
            .or_else(|| doc.timeline.clips.iter().position(|c| !c.is_synth_speech()))
            .ok_or_else(|| anyhow::anyhow!("no target clip found for cameraOverlay placement"))?;
        let target_cid = doc.timeline.clips[clip_idx].id.clone();
        let target_aid = doc.timeline.clips[clip_idx].asset_id.clone();
        let tl_start = doc.timeline.clips[clip_idx].timeline_start_sec;
        let clean_audio = audio_path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        // Snapshot existing transcript for `target_aid` before mutating `doc.assets`.
        let existing_tr = doc
            .transcripts
            .iter()
            .find(|t| t.asset_id == target_aid)
            .cloned()
            .or_else(|| {
                doc.transcript
                    .as_ref()
                    .filter(|t| t.asset_id == target_aid)
                    .cloned()
            });

        let mut synced_word_ids = Vec::new();
        let new_avatar_tr = if clean_audio.is_some() && !clean_text.is_empty() {
            let (tr, wids) = build_synth_transcript(&target_aid, &clean_text, dur, language);
            synced_word_ids = wids;
            Some(tr)
        } else {
            None
        };

        // Pure SSOT camera source attachment: preserves filmed `recorded_source_path` +
        // `recorded_transcript` and binds generated narration WAV + transcript directly onto
        // `camera_track` (zero orphan voiceover pills; switching back to Recorded restores all!).
        let asset = doc
            .assets
            .iter_mut()
            .find(|a| a.id == target_aid)
            .ok_or_else(|| anyhow::anyhow!("target asset `{target_aid}` not found"))?;
        let cam = asset.camera_track.get_or_insert_with(AxcutCameraTrack::default);
        if let Some(ref av_tr) = new_avatar_tr {
            if cam.recorded_transcript.is_none()
                && cam.active_source == openscreen_core::document::CameraTrackSource::Recorded
            {
                cam.recorded_transcript = existing_tr;
            }
            cam.avatar_transcript = Some(av_tr.clone());
        }
        cam.set_avatar_source(
            vpath,
            clean_audio,
            Some(width.max(320)),
            Some(height.max(180)),
        );

        // Sync `doc.transcripts` (and legacy `doc.transcript`) immediately so the Transcript panel
        // AND burned-in Captions reflect the newly generated avatar script right away!
        if let Some(av_tr) = new_avatar_tr {
            if let Some(slot) = doc.transcripts.iter_mut().find(|t| t.asset_id == target_aid) {
                *slot = av_tr.clone();
            } else {
                doc.transcripts.push(av_tr.clone());
            }
            if doc
                .transcript
                .as_ref()
                .is_none_or(|t| t.asset_id == target_aid)
            {
                doc.transcript = Some(av_tr);
            }
            // Drop any legacy Round 23 orphan `ext:avatar_vo_*` voiceover pills so old audio
            // never layers underneath the SSOT `camera_track.avatar_audio_path`.
            doc.audio_tracks
                .retain(|t| !t.asset_id.starts_with("ext:avatar_vo_"));
        }

        // Make sure the newly attached camera source is visible if layout was stuck on `no-webcam`.
        let legacy = doc
            .legacy_editor
            .get_or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
        if let Some(map) = legacy.as_object_mut() {
            map.insert("showWebcam".into(), serde_json::Value::Bool(true));
            let is_hidden = map
                .get("webcamLayoutPreset")
                .and_then(serde_json::Value::as_str)
                .is_none_or(|p| p == openscreen_core::document::LayoutPreset::NoWebcam.as_str());
            if is_hidden {
                map.insert(
                    "webcamLayoutPreset".into(),
                    serde_json::Value::String(
                        openscreen_core::document::LayoutPreset::PictureInPicture
                            .as_str()
                            .into(),
                    ),
                );
            }
        }
        return Ok(AttachAvatarClipOutcome {
            clip_id: target_cid,
            asset_id: target_aid,
            word_ids: synced_word_ids,
            timeline_start_sec: tl_start,
            duration_sec: dur,
        });
    }

    let asset_id = format!("ext:{}", next_unique_id("avatar"));
    let clip_id = next_unique_id("clip_avatar");
    let (tr, word_ids) = build_synth_transcript(&asset_id, &clean_text, dur, language);
    doc.assets.push(AxcutAsset {
        id: asset_id.clone(),
        kind: AssetKind::Video,
        label: short_speech_label(if clean_text.is_empty() {
            "AI Avatar"
        } else {
            &clean_text
        }),
        original_path: vpath,
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(dur),
        size_bytes: std::fs::metadata(video_path).ok().map(|m| m.len()),
        video: Some(openscreen_core::document::AxcutAssetVideo {
            codec: "h264".into(),
            width: width.max(320),
            height: height.max(180),
            fps: fps.clamp(15.0, 60.0),
        }),
        audio: Some(AxcutAssetAudio {
            codec: "aac".into(),
            sample_rate: 48_000,
            channels: 2,
        }),
        transcription_failure: None,
        camera_track: None,
    });
    doc.transcripts.push(tr);

    let new_clip = AxcutClip {
        id: clip_id.clone(),
        asset_id: asset_id.clone(),
        source_start_sec: 0.0,
        source_end_sec: Some(dur),
        timeline_start_sec: 0.0,
        timeline_end_sec: dur,
        word_refs: word_ids.clone(),
        origin: RegionOrigin::Agent,
        reason: "AI Avatar (From Scratch)".into(),
        crop_region: None,
        rotation: None,
        inserted_speech: None,
    };

    match placement {
        AvatarClipPlacement::PrependClip => {
            doc.timeline.clips.insert(0, new_clip);
            doc.timeline.clips = resequence_clips(&doc.timeline.clips);
            fan_out_and_rederive_regions(doc, None, 0.0, dur);
        }
        AvatarClipPlacement::AppendClip | AvatarClipPlacement::CameraOverlay => {
            doc.timeline.clips.push(new_clip);
            doc.timeline.clips = resequence_clips(&doc.timeline.clips);
        }
    }
    let tl_start = doc
        .timeline
        .clips
        .iter()
        .find(|c| c.id == clip_id)
        .map(|c| c.timeline_start_sec)
        .unwrap_or(0.0);

    Ok(AttachAvatarClipOutcome {
        clip_id,
        asset_id,
        word_ids,
        timeline_start_sec: tl_start,
        duration_sec: dur,
    })
}

/// Build a multi-segment `AxcutTranscript` aligned to exact timed speech cues `[(start, end, text)]`
/// so burned-in Captions and Transcript words appear ONLY during spoken cues and stay silent
/// during Idle Loop gaps.
pub fn build_multi_cue_transcript(
    asset_id: &str,
    cues: &[(f64, f64, String)],
    language: &str,
) -> (AxcutTranscript, Vec<String>) {
    let mut segments = Vec::new();
    let mut words = Vec::new();
    let mut word_ids = Vec::new();

    for (ci, (start_sec, end_sec, text)) in cues.iter().enumerate() {
        let clean = text.trim();
        if clean.is_empty() {
            continue;
        }
        let s0 = start_sec.max(0.0);
        let s1 = end_sec.max(s0 + 0.35);
        let tokens: Vec<&str> = clean.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        let seg_id = next_unique_id(&format!("seg_av{ci}"));
        let total_chars: usize = tokens.iter().map(|t| t.chars().count().max(1)).sum();
        let dur = (s1 - s0).max(0.35);
        let mut cur = s0;
        let mut seg_wids = Vec::with_capacity(tokens.len());
        for (wi, tok) in tokens.iter().enumerate() {
            let wid = next_unique_id(&format!("wav{ci}_{wi}"));
            let frac = (tok.chars().count().max(1) as f64) / (total_chars.max(1) as f64);
            let w_end = if wi + 1 == tokens.len() {
                s1
            } else {
                (cur + dur * frac).min(s1)
            };
            words.push(AxcutWord {
                id: wid.clone(),
                segment_id: seg_id.clone(),
                start_sec: cur,
                end_sec: w_end.max(cur + 0.04),
                text: (*tok).to_owned(),
                original_text: None,
                source: Some(WordSource::Synth),
            });
            seg_wids.push(wid.clone());
            word_ids.push(wid);
            cur = w_end;
        }
        segments.push(AxcutTranscriptSegment {
            id: seg_id,
            kind: TranscriptSegmentKind::Speech,
            start_sec: s0,
            end_sec: s1,
            text: clean.to_owned(),
            word_ids: seg_wids,
        });
    }

    (
        AxcutTranscript {
            asset_id: asset_id.to_owned(),
            language: language.to_owned(),
            source_dsl_path: None,
            source_json_path: None,
            segments,
            words,
        },
        word_ids,
    )
}

/// Attach a composed per-clip multi-cue AI Avatar timeline (`video_path` + `audio_path` + exact
/// timed `cues`) onto `target_clip_id`'s SSOT `camera_track`, syncing `doc.transcripts`,
/// persisting `avatar_cues`, extending the clip cleanly if speech runs past screen EOF, and
/// preserving the original filmed webcam + mic + transcript for instant `Recorded ↔ Avatar` switching!
#[allow(clippy::too_many_arguments)]
pub fn attach_generated_avatar_timeline_to_doc(
    doc: &mut AxcutDocument,
    video_path: &str,
    audio_path: &str,
    cues: &[(f64, f64, String)],
    total_duration_sec: f64,
    width: u32,
    height: u32,
    language: &str,
    target_clip_id: Option<&str>,
) -> Result<AttachAvatarClipOutcome> {
    let vpath = video_path.trim().to_owned();
    let apath = audio_path.trim().to_owned();
    if vpath.is_empty() {
        bail!("avatar timeline video path cannot be empty");
    }
    let clip_idx = target_clip_id
        .and_then(|cid| doc.timeline.clips.iter().position(|c| c.id == cid))
        .or_else(|| doc.timeline.clips.iter().position(|c| !c.is_synth_speech()))
        .ok_or_else(|| anyhow::anyhow!("no target clip found for avatar timeline"))?;

    let target_cid = doc.timeline.clips[clip_idx].id.clone();
    let target_aid = doc.timeline.clips[clip_idx].asset_id.clone();
    let clip_src_start = doc.timeline.clips[clip_idx].source_start_sec;
    let clip_cur_dur = (doc.timeline.clips[clip_idx].timeline_end_sec
        - doc.timeline.clips[clip_idx].timeline_start_sec)
        .max(0.5);
    let final_dur = total_duration_sec.max(clip_cur_dur);

    // If the avatar cues extend past the clip's current duration, extend this clip cleanly so the
    // compositor holds the final screen frame rather than cutting the avatar mid-sentence.
    if final_dur > clip_cur_dur + 0.08 {
        let delta = final_dur - clip_cur_dur;
        let clip = &mut doc.timeline.clips[clip_idx];
        clip.timeline_end_sec += delta;
        clip.source_end_sec = Some(clip.resolved_source_end_sec() + delta);
        doc.timeline.clips = resequence_clips(&doc.timeline.clips);
    }
    let tl_start = doc
        .timeline
        .clips
        .iter()
        .find(|c| c.id == target_cid)
        .map(|c| c.timeline_start_sec)
        .unwrap_or(0.0);

    // Offset cue timestamps by `clip_src_start` so transcript words align in asset-source seconds.
    let asset_cues: Vec<(f64, f64, String)> = cues
        .iter()
        .map(|(s, e, t)| (clip_src_start + s.max(0.0), clip_src_start + e.max(*s + 0.35), t.clone()))
        .collect();
    let (new_tr, word_ids) = build_multi_cue_transcript(&target_aid, &asset_cues, language);

    let existing_tr = doc
        .transcripts
        .iter()
        .find(|t| t.asset_id == target_aid)
        .cloned()
        .or_else(|| {
            doc.transcript
                .as_ref()
                .filter(|t| t.asset_id == target_aid)
                .cloned()
        });

    let stored_cues: Vec<openscreen_core::document::AxcutAvatarCue> = cues
        .iter()
        .enumerate()
        .map(|(i, (s, e, t))| openscreen_core::document::AxcutAvatarCue {
            id: next_unique_id(&format!("av_cue_{}", i + 1)),
            start_sec: s.max(0.0),
            end_sec: e.max(*s + 0.35),
            text: t.clone(),
        })
        .collect();

    let asset = doc
        .assets
        .iter_mut()
        .find(|a| a.id == target_aid)
        .ok_or_else(|| anyhow::anyhow!("target asset `{target_aid}` not found"))?;
    let cam = asset.camera_track.get_or_insert_with(AxcutCameraTrack::default);
    if cam.recorded_transcript.is_none()
        && cam.active_source == openscreen_core::document::CameraTrackSource::Recorded
    {
        cam.recorded_transcript = existing_tr;
    }
    cam.avatar_transcript = Some(new_tr.clone());
    cam.avatar_cues = stored_cues;
    cam.set_avatar_source(
        vpath,
        (!apath.is_empty()).then_some(apath),
        Some(width.max(320)),
        Some(height.max(180)),
    );

    if let Some(slot) = doc.transcripts.iter_mut().find(|t| t.asset_id == target_aid) {
        *slot = new_tr.clone();
    } else {
        doc.transcripts.push(new_tr.clone());
    }
    if doc
        .transcript
        .as_ref()
        .is_none_or(|t| t.asset_id == target_aid)
    {
        doc.transcript = Some(new_tr);
    }
    doc.audio_tracks
        .retain(|t| !t.asset_id.starts_with("ext:avatar_vo_"));

    let legacy = doc
        .legacy_editor
        .get_or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    if let Some(map) = legacy.as_object_mut() {
        map.insert("showWebcam".into(), serde_json::Value::Bool(true));
        let is_hidden = map
            .get("webcamLayoutPreset")
            .and_then(serde_json::Value::as_str)
            .is_none_or(|p| p == openscreen_core::document::LayoutPreset::NoWebcam.as_str());
        if is_hidden {
            map.insert(
                "webcamLayoutPreset".into(),
                serde_json::Value::String(
                    openscreen_core::document::LayoutPreset::PictureInPicture
                        .as_str()
                        .into(),
                ),
            );
        }
    }

    Ok(AttachAvatarClipOutcome {
        clip_id: target_cid,
        asset_id: target_aid,
        word_ids,
        timeline_start_sec: tl_start,
        duration_sec: final_dur,
    })
}

/// Atomically switch an asset's SSOT camera source (`Recorded` <-> `Avatar`), keeping video,
/// override mic/avatar audio, AND `doc.transcripts` / captions 100% synchronized.
/// Returns `Some(had_avatar_audio)` if switched, `None` if no switch occurred.
pub fn switch_asset_camera_source(
    doc: &mut AxcutDocument,
    asset_idx: usize,
    target: openscreen_core::document::CameraTrackSource,
) -> Option<bool> {
    let asset_id = doc.assets.get(asset_idx)?.id.clone();
    let current_tr = doc
        .transcripts
        .iter()
        .find(|t| t.asset_id == asset_id)
        .cloned();

    let (had_av_audio, next_tr) = {
        let cam = doc.assets.get_mut(asset_idx)?.camera_track.as_mut()?;
        if !cam.switch_source(target) {
            return None;
        }
        let next_tr = match target {
            openscreen_core::document::CameraTrackSource::Recorded => {
                if let Some(rec_tr) = cam.recorded_transcript.clone() {
                    if let Some(cur) = current_tr {
                        cam.avatar_transcript = Some(cur);
                    }
                    Some(rec_tr)
                } else {
                    None
                }
            }
            openscreen_core::document::CameraTrackSource::Avatar => {
                if let Some(av_tr) = cam.avatar_transcript.clone() {
                    if let Some(cur) = current_tr {
                        cam.recorded_transcript = Some(cur);
                    }
                    Some(av_tr)
                } else {
                    None
                }
            }
        };
        (cam.avatar_audio_path.is_some(), next_tr)
    };

    if let Some(tr) = next_tr {
        if let Some(slot) = doc.transcripts.iter_mut().find(|t| t.asset_id == asset_id) {
            *slot = tr.clone();
        } else {
            doc.transcripts.push(tr.clone());
        }
        if doc
            .transcript
            .as_ref()
            .is_some_and(|t| t.asset_id == asset_id)
        {
            doc.transcript = Some(tr);
        }
    }
    Some(had_av_audio)
}

/// Add non-destructive `AxcutTrimRange` entries for speech gaps >= `min_gap_sec`.
pub fn cut_silences(doc: &mut AxcutDocument, min_gap_sec: f64) -> usize {
    let words = build_transcript_words(doc, "recording");
    if words.len() < 2 {
        return 0;
    }
    let mut added = 0usize;
    let pad = 0.08;
    for pair in words.windows(2) {
        let prev = &pair[0];
        let next = &pair[1];
        if prev.asset_id != next.asset_id {
            continue;
        }
        let gap = next.start_sec - prev.end_sec;
        if gap >= min_gap_sec {
            let s0 = (prev.end_sec + pad).max(0.0);
            let s1 = (next.start_sec - pad).max(s0);
            if s1 - s0 >= 0.15 {
                let already = doc.timeline.trim_ranges.iter().any(|t| {
                    t.asset_id == prev.asset_id
                        && t.start_sec <= s0 + 0.05
                        && t.end_sec >= s1 - 0.05
                });
                if !already {
                    doc.timeline.trim_ranges.push(AxcutTrimRange {
                        id: next_unique_id("trim_sil"),
                        asset_id: prev.asset_id.clone(),
                        clip_id: prev.clip_id.clone(),
                        start_sec: s0,
                        end_sec: s1,
                        reason: "Auto-cut silence".to_owned(),
                        origin: RegionOrigin::Agent,
                    });
                    added += 1;
                }
            }
        }
    }
    added
}

/// Add non-destructive `AxcutTrimRange` entries for all detected untrimmed filler words.
pub fn cut_fillers(doc: &mut AxcutDocument) -> usize {
    let words = build_transcript_words(doc, "recording");
    let mut added = 0usize;
    for w in words {
        if w.is_filler && !w.trimmed {
            doc.timeline.trim_ranges.push(AxcutTrimRange {
                id: next_unique_id("trim_fil"),
                asset_id: w.asset_id,
                clip_id: w.clip_id,
                start_sec: w.start_sec.max(0.0),
                end_sec: w.end_sec.max(w.start_sec + 0.08),
                reason: format!("Filler cut: {}", w.text),
                origin: RegionOrigin::Agent,
            });
            added += 1;
        }
    }
    added
}

/// Fast non-blocking loopback HTTP `GET /` readiness check (250ms connect + 400ms read timeout, `STT-1`).
pub fn whisper_server_is_up(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
    if stream
        .write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut buf = [0u8; 64];
    let n = stream.read(&mut buf).unwrap_or(0);
    if n == 0 {
        return false;
    }
    let head = String::from_utf8_lossy(&buf[..n]);
    head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200")
}

/// Running local `whisper-stt-server` handle with dynamic loopback port & GPU/CPU backend tag (`STT-4`).
pub struct ManagedWhisperServer {
    pub child: Child,
    pub port: u16,
    pub cpu_fallback: bool,
}

impl Drop for ManagedWhisperServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Spawn `whisper-stt-server` on an ephemeral free loopback port using the exact `--model` /
/// `--vad-model` / `--host` / `--port` / `--threads` contract (`electron/native/whisper-stt/src/main.cpp:339`),
/// with automatic `--cpu` retry if Vulkan/GPU init fails and instant cancel support (`STT-1`, `STT-4`).
pub fn spawn_managed_whisper_server(
    config_or_models_dir: &Path,
    preferred_model_hint: Option<&str>,
    cancel: &AtomicBool,
) -> Result<ManagedWhisperServer> {
    let probe = probe_stt_runtime(config_or_models_dir);
    let Some(bin) = probe.server_bin else {
        bail!("whisper-stt-server not found on PATH or runtime dir");
    };
    let model_path = resolve_installed_whisper_model(config_or_models_dir, preferred_model_hint)
        .context("No ggml-*.bin Whisper model downloaded in stt-models dir")?;
    let vad_path = resolve_installed_vad_model(config_or_models_dir);
    let threads = std::thread::available_parallelism()
        .map(|n| (n.get() / 2).max(1) as u32)
        .unwrap_or(4);

    let mut last_err: Option<anyhow::Error> = None;
    for cpu_fallback in [false, true] {
        if cancel.load(Ordering::Relaxed) {
            bail!("Transcription cancelled");
        }
        let listener = TcpListener::bind("127.0.0.1:0")
            .context("failed to bind ephemeral loopback port for whisper-stt-server")?;
        let port = listener.local_addr()?.port();
        drop(listener);

        let cfg = WhisperServerConfig {
            binary_path: bin.clone(),
            model_path: model_path.clone(),
            vad_model_path: vad_path.clone(),
            host: "127.0.0.1".to_string(),
            port,
            threads: Some(threads),
            no_gpu: cpu_fallback,
        };
        let args = cfg.build_spawn_args();
        let mut cmd = Command::new(&bin);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to launch {}", bin.display()))?;

        // Drain stderr on a tiny helper thread so child never deadlocks on a full pipe and errors are captured.
        let stderr_tail = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        if let Some(mut se) = child.stderr.take() {
            let tail_ref = std::sync::Arc::clone(&stderr_tail);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = se.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let chunk = String::from_utf8_lossy(&buf[..n]);
                    if let Ok(mut g) = tail_ref.lock() {
                        g.push_str(&chunk);
                        if g.len() > 2048 {
                            let trim_at = g.len() - 2048;
                            let safe_start = g
                                .char_indices()
                                .find(|(i, _)| *i >= trim_at)
                                .map(|(i, _)| i)
                                .unwrap_or(0);
                            g.drain(..safe_start);
                        }
                    }
                }
            });
        }

        let deadline = Instant::now() + Duration::from_secs(30);
        let mut started_ok = false;
        let mut early_exit_err: Option<anyhow::Error> = None;
        while Instant::now() < deadline {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                bail!("Transcription cancelled");
            }
            if let Ok(Some(status)) = child.try_wait() {
                let tail = stderr_tail
                    .lock()
                    .map(|g| g.trim().to_string())
                    .unwrap_or_default();
                early_exit_err = Some(anyhow::anyhow!(
                    "whisper-stt-server exited early ({status}){}",
                    if tail.is_empty() {
                        String::new()
                    } else {
                        format!(": {tail}")
                    }
                ));
                break;
            }
            if whisper_server_is_up(port) {
                started_ok = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(180));
        }

        if started_ok {
            return Ok(ManagedWhisperServer {
                child,
                port,
                cpu_fallback,
            });
        }
        let _ = child.kill();
        let _ = child.wait();
        let err = early_exit_err.unwrap_or_else(|| {
            let tail = stderr_tail
                .lock()
                .map(|g| g.trim().to_string())
                .unwrap_or_default();
            anyhow::anyhow!(
                "whisper-stt-server did not listen on 127.0.0.1:{port} within 30s{}",
                if tail.is_empty() {
                    String::new()
                } else {
                    format!(": {tail}")
                }
            )
        });
        last_err = Some(err);
        if cpu_fallback {
            break;
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("failed to start whisper-stt-server")))
}

/// Legacy wrapper kept for callers passing a persistent `Option<Child>` slot; delegates to
/// `spawn_managed_whisper_server` (`STT-4`).
pub fn ensure_whisper_server_running(
    config_or_models_dir: &Path,
    managed_child: &mut Option<Child>,
) -> Result<u16> {
    let cancel = AtomicBool::new(false);
    let mut srv = spawn_managed_whisper_server(config_or_models_dir, None, &cancel)?;
    let port = srv.port;
    // Transfer child ownership out of ManagedWhisperServer so Drop doesn't kill it immediately.
    let dummy = Command::new(if cfg!(windows) { "cmd" } else { "true" })
        .args(if cfg!(windows) { &["/C", "exit", "0"][..] } else { &[][..] })
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let real_child = std::mem::replace(&mut srv.child, dummy);
    *managed_child = Some(real_child);
    Ok(port)
}

/// Translate transcript segments into `target_lang_label` via the configured LLM provider.
pub fn translate_segments_via_llm(
    provider_id: &str,
    model: &str,
    base_url_override: Option<&str>,
    api_key: SecretString,
    target_lang_label: &str,
    segments: &[(String, String)],
) -> Result<BTreeMap<String, String>> {
    if segments.is_empty() {
        bail!("No transcript segments to translate");
    }
    let cfg = HttpsTransportConfig::for_provider(provider_id, api_key, base_url_override)?;
    let mut transport = HttpsSseTransport::new(cfg);

    let payload = serde_json::json!(segments
        .iter()
        .map(|(id, text)| serde_json::json!({ "id": id, "text": text }))
        .collect::<Vec<_>>());

    let sys = format!(
        "You are a concise subtitle translator. Translate every JSON item's `text` into {target_lang_label}. \
         Reply ONLY with a single raw JSON object mapping each `id` to its translated string, with no markdown fences."
    );
    let user_msg = ChatMessage {
        id: next_unique_id("tr_req"),
        role: ChatRole::User,
        content: payload.to_string(),
        created_at: "2026-12-12T00:00:00Z".to_owned(),
        tool_calls: Vec::new(),
        tool_call_id: None,
    };
    let (_, body) = build_wire_request(provider_id, model, &sys, &[user_msg], &[], None, true)?;
    let turn = transport.complete_turn(&body)?;
    let cleaned = turn
        .text
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    let parsed: BTreeMap<String, String> = serde_json::from_str(cleaned)
        .with_context(|| format!("LLM translation did not return valid JSON map: {cleaned}"))?;
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{create_empty_document, AxcutAsset, AxcutClip};

    fn sample_doc() -> AxcutDocument {
        let mut doc = create_empty_document("tr_test", "Transcript", "2026-12-12T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: openscreen_core::document::AssetKind::Video,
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
            origin: RegionOrigin::User,
            reason: "Take".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
        });
        doc.transcripts.push(AxcutTranscript {
            asset_id: "a1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "s1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.5,
                end_sec: 4.5,
                text: "Um hello world".into(),
                word_ids: vec!["w1".into(), "w2".into(), "w3".into()],
            }],
            words: vec![
                AxcutWord {
                    id: "w1".into(),
                    segment_id: "s1".into(),
                    start_sec: 0.5,
                    end_sec: 0.8,
                    text: "Um".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                },
                AxcutWord {
                    id: "w2".into(),
                    segment_id: "s1".into(),
                    start_sec: 0.9,
                    end_sec: 1.3,
                    text: "hello".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                },
                AxcutWord {
                    id: "w3".into(),
                    segment_id: "s1".into(),
                    start_sec: 3.1,
                    end_sec: 3.6,
                    text: "world".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                },
            ],
        });
        doc
    }

    #[test]
    fn transcript_trim_edit_insert_and_smart_cuts_work() {
        let mut doc = sample_doc();
        let words = build_transcript_words(&doc, "recording");
        assert_eq!(words.len(), 3);
        assert!(words[0].is_filler);
        assert!(!words[1].trimmed);

        // Trim word 2 then restore it
        assert!(toggle_trim_for_word(&mut doc, &words[1]));
        assert!(build_transcript_words(&doc, "recording")[1].trimmed);
        let words_after = build_transcript_words(&doc, "recording");
        assert!(toggle_trim_for_word(&mut doc, &words_after[1]));
        assert!(!build_transcript_words(&doc, "recording")[1].trimmed);

        // Inline word text edit
        assert!(set_word_text(&mut doc, "a1", "w2", "bonjour"));
        assert_eq!(doc.transcripts[0].words[1].text, "bonjour");
        assert!(doc.transcripts[0].segments[0].text.contains("bonjour"));

        // Insert synth word
        let synth = insert_synth_word(&mut doc, "a1", Some("w3"), "today");
        assert!(synth.is_some());
        assert_eq!(doc.transcripts[0].words.len(), 4);

        // Cut fillers & silences (>= 1.2s gap between w2 and w3)
        assert_eq!(cut_fillers(&mut doc), 1);
        assert_eq!(cut_silences(&mut doc, 1.0), 1);
        assert_eq!(doc.timeline.trim_ranges.len(), 2);
    }

    #[test]
    fn round15_splice_replace_remove_inserted_speech_clip_and_voiceover_lane() {
        let mut doc = sample_doc();
        // Add a clip-anchored zoom after word w2 (at 3.0..5.0s) so we verify fan-out + shift!
        doc.zoom_ranges.push(openscreen_core::document::AxcutZoomRegion {
            id: "z1".into(),
            start_ms: 3000.0,
            end_ms: 5000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(3.0),
            source_end_sec: Some(5.0),
            depth: 2,
            focus: openscreen_core::document::ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: Some(openscreen_core::document::ZoomFocusMode::Manual),
            rotation_preset: None,
            custom_scale: None,
            source: Some(openscreen_core::document::ZoomSource::Manual),
            hide_cursor: None,
        });

        // 1. Splice inserted speech after w2 (`end_sec = 1.3s`)
        let outcome = splice_inserted_speech_clip(
            &mut doc,
            SpliceInsertedSpeechInput {
                text: "Let me show export presets".into(),
                provider: "gemini".into(),
                voice_id: "Kore".into(),
                mode: InsertedSpeechMode::Voice,
                webcam_mode: InsertedWebcamMode::HideWebcam,
                clip_media_path: "synth_1.mp4".into(),
                audio_path: Some("synth_1.wav".into()),
                animated_webcam_path: None,
                duration_sec: 3.0,
                host_asset_id: None,
                anchor_word_id: Some("w2".into()),
                side: InsertSpeechSide::After,
                caption_lane: "recording".into(),
                language: "en".into(),
            },
        )
        .unwrap();

        // Must produce 3 clips: [c1 (0..1.3), c_synth (1.3..4.3), c_right (4.3..13.0)]
        assert_eq!(doc.timeline.clips.len(), 3);
        assert!(!doc.timeline.clips[0].is_synth_speech());
        assert!(doc.timeline.clips[1].is_synth_speech());
        assert!(!doc.timeline.clips[2].is_synth_speech());
        assert!((doc.timeline.clips[1].timeline_start_sec - 1.3).abs() < 1e-4);
        assert!((doc.timeline.clips[1].timeline_end_sec - 4.3).abs() < 1e-4);
        assert!((doc.timeline.clips[2].timeline_end_sec - 13.0).abs() < 1e-4);
        assert!(doc.layout_regions.is_none(), "ZERO LayoutLane pollution allowed!");
        assert!(doc.audio_tracks.is_empty(), "ZERO AudioLane pill allowed for Main Clip insert!");
        assert_eq!(outcome.word_ids.len(), 5);
        // Downstream zoom z1 must now anchor to right clip and start at 3.0 + 3.0 = 6.0s (6000ms)!
        assert_eq!(
            doc.zoom_ranges[0].clip_id.as_deref(),
            Some(doc.timeline.clips[2].id.as_str())
        );
        assert!((doc.zoom_ranges[0].start_ms - 6000.0).abs() < 5.0);

        // 2. Replace inserted speech with longer duration (5.0s) + AnimatePip
        let rep = replace_inserted_speech_clip(
            &mut doc,
            &outcome.clip_id,
            "A noticeably longer spoken sentence here now",
            "elevenlabs",
            "JBFqnCBsd6RMkjVDRZzb",
            InsertedSpeechMode::Voice,
            InsertedWebcamMode::AnimatePip,
            Some("synth_2.mp4"),
            Some("bridge.mp4".into()),
            5.0,
        )
        .unwrap();
        assert!((rep.duration_sec - 5.0).abs() < 1e-4);
        assert!((doc.timeline.clips[2].timeline_end_sec - 15.0).abs() < 1e-4);
        assert!((doc.zoom_ranges[0].start_ms - 8000.0).abs() < 5.0);
        assert_eq!(
            doc.timeline.clips[1]
                .inserted_speech
                .as_ref()
                .unwrap()
                .webcam_mode,
            InsertedWebcamMode::AnimatePip
        );
        assert_eq!(
            doc.timeline.clips[1]
                .inserted_speech
                .as_ref()
                .unwrap()
                .animated_webcam_path
                .as_deref(),
            Some("bridge.mp4")
        );

        // 2b. Atomic voice + lip-sync invariant: regenerating with a new voice + NEW lip-sync
        //     replaces BOTH, and regenerating with NO lip-sync clears any stale webcam track so a
        //     desynchronized previous lip-sync video can NEVER survive!
        let _ = replace_inserted_speech_clip(
            &mut doc,
            &outcome.clip_id,
            "Freshly updated voice and synced lips",
            "fal",
            "voice_clone_1",
            InsertedSpeechMode::Voice,
            InsertedWebcamMode::AnimatePip,
            Some("synth_3.mp4"),
            Some("bridge_v2.mp4".into()),
            4.2,
        )
        .unwrap();
        let synth_asset_id = doc.timeline.clips[1].asset_id.clone();
        assert_eq!(
            doc.timeline.clips[1]
                .inserted_speech
                .as_ref()
                .unwrap()
                .animated_webcam_path
                .as_deref(),
            Some("bridge_v2.mp4")
        );
        assert_eq!(
            doc.assets
                .iter()
                .find(|a| a.id == synth_asset_id)
                .unwrap()
                .camera_track
                .as_ref()
                .map(|c| c.source_path.as_str()),
            Some("bridge_v2.mp4")
        );
        let _ = replace_inserted_speech_clip(
            &mut doc,
            &outcome.clip_id,
            "Audio only regeneration clears stale webcam",
            "fal",
            "voice_clone_1",
            InsertedSpeechMode::Voice,
            InsertedWebcamMode::HideWebcam,
            Some("synth_4.mp4"),
            None,
            3.5,
        )
        .unwrap();
        assert!(
            doc.timeline.clips[1]
                .inserted_speech
                .as_ref()
                .unwrap()
                .animated_webcam_path
                .is_none(),
            "stale lip-sync path MUST be cleared when regenerated without webcam video"
        );
        assert!(
            doc.assets
                .iter()
                .find(|a| a.id == synth_asset_id)
                .unwrap()
                .camera_track
                .is_none(),
            "stale asset.camera_track MUST be cleared when regenerated without webcam video"
        );
        assert_eq!(
            doc.timeline.clips[1]
                .inserted_speech
                .as_ref()
                .unwrap()
                .webcam_mode,
            InsertedWebcamMode::HideWebcam
        );
        assert!(doc.timeline.clips[1].forced_layout_preset().is_some());

        // 3. Remove inserted speech clip -> rejoins c1 + right half cleanly back to 10.0s!
        assert!(remove_inserted_speech_clip(&mut doc, &outcome.clip_id));
        assert_eq!(doc.timeline.clips.len(), 1);
        assert!((doc.timeline.clips[0].timeline_end_sec - 10.0).abs() < 1e-4);
        assert_eq!(doc.zoom_ranges[0].clip_id.as_deref(), Some("c1"));
        assert!((doc.zoom_ranges[0].start_ms - 3000.0).abs() < 5.0);
        assert!(!doc.assets.iter().any(|a| a.id == outcome.asset_id));

        // 4. Voiceover lane splice does NOT lengthen video clips!
        doc.audio_tracks.push(AxcutAudioTrack {
            id: "vo1".into(),
            track_id: Some("voiceover".into()),
            start_ms: 0.0,
            end_ms: 4000.0,
            clip_id: None,
            source_start_sec: Some(0.0),
            source_end_sec: Some(4.0),
            asset_id: "vo_a1".into(),
            kind: AudioTrackKind::Voiceover,
            duration_sec: 4.0,
            offset_ms: 0,
            gain_db: 0.0,
            loop_enabled: false,
            fade_in_ms: 0,
            fade_out_ms: 0,
            end_overflow_ms: None,
            muted: false,
            label: "Voiceover 1".into(),
            origin: RegionOrigin::User,
        });
        let vo_out = splice_inserted_speech_clip(
            &mut doc,
            SpliceInsertedSpeechInput {
                text: "Extra voiceover note".into(),
                provider: "gemini".into(),
                voice_id: "Kore".into(),
                mode: InsertedSpeechMode::Voice,
                webcam_mode: InsertedWebcamMode::HideWebcam,
                clip_media_path: "vo_synth.wav".into(),
                audio_path: Some("vo_synth.wav".into()),
                animated_webcam_path: None,
                duration_sec: 2.0,
                host_asset_id: Some("vo_a1".into()),
                anchor_word_id: None,
                side: InsertSpeechSide::After,
                caption_lane: "voiceover".into(),
                language: "en".into(),
            },
        )
        .unwrap();
        assert_eq!(doc.timeline.clips.len(), 1);
        assert!((doc.timeline.clips[0].timeline_end_sec - 10.0).abs() < 1e-4);
        assert_eq!(doc.audio_tracks.len(), 2);
        assert!((vo_out.timeline_start_sec - 4.0).abs() < 1e-4);
    }

    #[test]
    fn round16_def1_split_boundary_word_never_duplicated_across_adjacent_clips() {
        let mut doc = create_empty_document("r16_def1", "Split Boundary", "2026-12-15T16:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: openscreen_core::document::AssetKind::Video,
            label: "Screen".into(),
            original_path: "demo.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(19.2),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            timeline_start_sec: 0.0,
            timeline_end_sec: 19.2,
            source_start_sec: 0.0,
            source_end_sec: Some(19.2),
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Take".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
        });
        doc.transcripts.push(AxcutTranscript {
            asset_id: "a1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "s1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.0,
                end_sec: 19.2,
                text: "Hello welcome to this demo".into(),
                word_ids: vec![
                    "w1".into(),
                    "w2".into(),
                    "w3".into(),
                    "w4".into(),
                    "w5".into(),
                ],
            }],
            words: vec![
                AxcutWord {
                    id: "w1".into(),
                    segment_id: "s1".into(),
                    text: "Hello".into(),
                    original_text: None,
                    start_sec: 0.0,
                    end_sec: 3.0,
                    source: Some(WordSource::Asr),
                },
                AxcutWord {
                    id: "w2".into(),
                    segment_id: "s1".into(),
                    text: "welcome".into(),
                    original_text: None,
                    start_sec: 6.0,
                    end_sec: 9.3,
                    source: Some(WordSource::Asr),
                },
                AxcutWord {
                    id: "w3".into(),
                    segment_id: "s1".into(),
                    text: "to".into(),
                    original_text: None,
                    start_sec: 9.3,
                    end_sec: 9.6,
                    source: Some(WordSource::Asr),
                },
                AxcutWord {
                    id: "w4".into(),
                    segment_id: "s1".into(),
                    text: "this".into(),
                    original_text: None,
                    start_sec: 9.6,
                    end_sec: 10.2,
                    source: Some(WordSource::Asr),
                },
                AxcutWord {
                    id: "w5".into(),
                    segment_id: "s1".into(),
                    text: "demo".into(),
                    original_text: None,
                    start_sec: 15.0,
                    end_sec: 19.2,
                    source: Some(WordSource::Asr),
                },
            ],
        });

        let outcome = splice_inserted_speech_clip(
            &mut doc,
            SpliceInsertedSpeechInput {
                text: "c'est super".into(),
                provider: "elevenlabs".into(),
                voice_id: "v_adeline".into(),
                mode: InsertedSpeechMode::Voice,
                webcam_mode: InsertedWebcamMode::HideWebcam,
                clip_media_path: "synth_1.mp4".into(),
                audio_path: Some("synth_1.mp3".into()),
                animated_webcam_path: None,
                duration_sec: 1.9,
                host_asset_id: Some("a1".into()),
                anchor_word_id: Some("w3".into()),
                side: InsertSpeechSide::After,
                caption_lane: "recording".into(),
                language: "fr".into(),
            },
        )
        .unwrap();

        assert_eq!(doc.timeline.clips.len(), 3);
        let words = build_transcript_words(&doc, "recording");
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["Hello", "welcome", "to", "c'est", "super", "this", "demo"],
            "Boundary word 'to' [9.3..9.6] must appear ONCE (in Clip 1A only), never duplicated in Clip 1B"
        );
        assert_eq!(
            words.iter().filter(|w| w.text == "to").count(),
            1,
            "'to' must appear exactly once"
        );
        assert_eq!(
            words
                .iter()
                .find(|w| w.text == "to")
                .and_then(|w| w.clip_id.as_deref()),
            Some("c1")
        );
        assert_eq!(
            words
                .iter()
                .find(|w| w.text == "c'est")
                .and_then(|w| w.clip_id.as_deref()),
            Some(outcome.clip_id.as_str())
        );
        assert_eq!(
            words
                .iter()
                .find(|w| w.text == "this")
                .and_then(|w| w.clip_id.as_deref()),
            Some(doc.timeline.clips[2].id.as_str())
        );
    }
}
