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
    AudioTrackKind, AxcutDocument, AxcutTranscript, AxcutTranscriptSegment, AxcutTrimRange,
    AxcutWord, RegionOrigin, TranscriptSegmentKind, WordSource,
};
use openscreen_core::secrets::SecretString;
use openscreen_core::store::next_unique_id;
use openscreen_core::stt::WhisperServerConfig;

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
            if w.end_sec < win_start || w.start_sec > win_end {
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
            if seg.end_sec < win_start || seg.start_sec > win_end {
                continue;
            }
            let parts: Vec<&str> = seg.text.split_whitespace().collect();
            let count = parts.len().max(1);
            let span = (seg.end_sec - seg.start_sec).max(0.05);
            for (idx, part) in parts.into_iter().enumerate() {
                let s0 = seg.start_sec + span * (idx as f64 / count as f64);
                let s1 = seg.start_sec + span * ((idx + 1) as f64 / count as f64);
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
}
