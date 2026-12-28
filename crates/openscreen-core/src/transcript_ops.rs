//! Occurrence-aware transcript projection and clip split propagation.
use crate::document::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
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
    #[serde(default)]
    pub retake_requested: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_requested: Option<bool>,
    #[serde(default)]
    pub from_recording: bool,
    pub script: bool,
    #[serde(default)]
    pub keep_voice: bool,
}

fn is_filler_text(raw: &str) -> bool {
    let norm: String = raw
        .trim()
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_ascii_lowercase();
    FILLER_TOKENS.contains(&norm.as_str())
}

pub fn covers_occurrence(trim: &AxcutTrimRange, asset_id: &str, clip_id: Option<&str>) -> bool {
    match trim.clip_id.as_deref() {
        Some(id) => Some(id) == clip_id,
        None => trim.asset_id == asset_id,
    }
}

fn collect_trims_for_clip<'a>(
    doc: &'a AxcutDocument,
    asset_id: &str,
    clip_id: Option<&str>,
) -> Vec<&'a AxcutTrimRange> {
    doc.timeline
        .trim_ranges
        .iter()
        .filter(|t| covers_occurrence(t, asset_id, clip_id))
        .collect()
}

fn word_overlaps_trim(trims: &[&AxcutTrimRange], start_sec: f64, end_sec: f64) -> bool {
    let mid = (start_sec + end_sec) * 0.5;
    trims.iter().any(|t| mid >= t.start_sec && mid < t.end_sec)
}

fn find_transcript<'a>(doc: &'a AxcutDocument, asset_id: &str) -> Option<&'a AxcutTranscript> {
    let from_vec = doc.transcripts.iter().find(|t| t.asset_id == asset_id);
    if from_vec.is_some() || doc.schema_version >= 4 {
        return from_vec;
    }
    doc.transcript.as_ref().filter(|t| t.asset_id == asset_id)
}

/// A picture split assigns a word to just one occurrence (DEF-R16-1).
/// A legacy voice mixed at 1x can stop mid-word when the next piece starts.
#[derive(Clone, Copy)]
pub(crate) enum WordWindow {
    Recording(f64, f64),
    Voiceover(crate::timeline::Interval),
}

impl WordWindow {
    pub(crate) fn bounds(self) -> (f64, f64) {
        match self {
            Self::Recording(a, b) => (a, b),
            Self::Voiceover(span) => (span.start_sec, span.end_sec),
        }
    }

    pub(crate) fn includes(self, start: f64, end: f64) -> bool {
        match self {
            Self::Recording(a, b) => (a..b).contains(&(0.5 * (start + end))),
            Self::Voiceover(span) => start < span.end_sec && end > span.start_sec,
        }
    }
}

fn append_transcript_words(
    doc: &AxcutDocument,
    transcript: &AxcutTranscript,
    clip_id: Option<&str>,
    window: WordWindow,
    tl_offset: f64,
    out: &mut Vec<TranscriptWordItem>,
) {
    let (win_start, win_end) = window.bounds();
    let trims = collect_trims_for_clip(doc, &transcript.asset_id, clip_id);
    if !transcript.words.is_empty() {
        let first = out.len();
        for w in &transcript.words {
            if !window.includes(w.start_sec, w.end_sec) {
                continue;
            }
            let edited = w
                .original_text
                .as_deref()
                .is_some_and(|orig| orig != w.text.as_str());
            let tl_s = tl_offset + (w.start_sec - win_start).max(0.0);
            let tl_e = tl_offset + (w.end_sec - win_start).max(0.0);
            out.push(TranscriptWordItem {
                word_id: w.id.clone(),
                segment_id: w.segment_id.clone(),
                asset_id: transcript.asset_id.clone(),
                clip_id: clip_id.map(ToOwned::to_owned),
                is_filler: is_filler_text(&w.text),
                is_synth: w.source == Some(WordSource::Synth),
                retake_requested: w.source == Some(WordSource::Retake),
                camera_requested: w.camera_requested,
                keep_voice: w.keep_voice,
                // Typing the recorded word again also returns to the recording.
                from_recording: w.source == Some(WordSource::Asr)
                    || (w.source == Some(WordSource::Script)
                        && w.original_text.as_deref() == Some(w.text.as_str())),
                script: w.source == Some(WordSource::Script),
                trimmed: word_overlaps_trim(&trims, w.start_sec, w.end_sec),
                edited,
                text: w.text.clone(),
                start_sec: w.start_sec,
                end_sec: w.end_sec,
                timeline_start_sec: tl_s,
                timeline_end_sec: tl_e,
            });
        }
        out[first..].sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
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
                if !window.includes(s0, s1) {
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
                    retake_requested: false,
                    camera_requested: None,
                    keep_voice: false,
                    from_recording: true,
                    script: false,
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

    if lane == "voiceover" {
        let kept = crate::timeline::kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges);
        let speeds = crate::audio_live::doc_speed_spans(doc);
        let raw = |out| crate::timeline::playback_to_raw_in_spans(&kept, out, &speeds);
        for piece in crate::audio_live::voiceover_pieces(doc, &kept, &speeds) {
            let Some(tr) = find_transcript(doc, &piece.track.asset_id) else { continue };
            let first = out.len();
            append_transcript_words(
                doc, tr, Some(&piece.track.id), WordWindow::Voiceover(piece.source),
                piece.start_sec, &mut out,
            );
            let stop = piece.start_sec + (piece.source.end_sec - piece.source.start_sec);
            for word in &mut out[first..] {
                word.timeline_start_sec = raw(word.timeline_start_sec);
                word.timeline_end_sec = raw(word.timeline_end_sec.min(stop));
            }
        }
        out.retain(|w| w.timeline_end_sec > w.timeline_start_sec);
        out.sort_by(|a, b| a.timeline_start_sec.total_cmp(&b.timeline_start_sec));
        return out;
    }

    let mut clips: Vec<_> = doc.timeline.clips.iter().collect();
    clips.sort_by(|a, b| a.timeline_start_sec.total_cmp(&b.timeline_start_sec));
    for clip in &clips {
        if let Some(tr) = find_transcript(doc, &clip.asset_id) {
            let s0 = clip.source_start_sec;
            let s1 = clip
                .source_end_sec
                .unwrap_or(s0 + (clip.timeline_end_sec - clip.timeline_start_sec).max(3600.0));
            append_transcript_words(
                doc,
                tr,
                Some(&clip.id),
                WordWindow::Recording(s0, s1),
                clip.timeline_start_sec,
                &mut out,
            );
        }
    }

    // An empty (or completely erased) timeline occurrence is still a valid
    // document. Do not bring back words belonging to unused assets.
    if clips.is_empty() && (doc.schema_version < 4 || doc.assets.is_empty()) {
        let mut seen_assets = HashSet::new();
        for tr in &doc.transcripts {
            if seen_assets.insert(tr.asset_id.as_str()) {
                append_transcript_words(doc, tr, None, WordWindow::Recording(0., 1e9), 0., &mut out);
            }
        }
        if out.is_empty() && doc.schema_version < 4 {
            if let Some(tr) = doc.transcript.as_ref() {
                append_transcript_words(doc, tr, None, WordWindow::Recording(0., 1e9), 0., &mut out);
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
        .any(|t| crate::audio_live::is_legacy_voiceover(t) && !t.loop_enabled && !t.muted)
}

/// Fan out clip-anchored regions across a split (`left_id` -> `left_id` + `right_id`)
/// and re-derive ruler timestamps after a timeline shift of `delta_sec` at `insert_ruler_sec`.
pub fn fan_out_and_rederive_regions(
    doc: &mut AxcutDocument,
    split_ids: Option<(&str, &str, f64)>,
    insert_ruler_sec: f64,
    delta_sec: f64,
) {
    if let Some((left_id, right_id, split_src)) = split_ids {
        crate::timeline::split_clip_links(doc, left_id, right_id, split_src, insert_ruler_sec);
    }

    crate::timeline::pills::rederive_region_times(doc);
    for ranges in [
        &mut doc.timeline.speed_ranges,
        &mut doc.timeline.mute_ranges,
        &mut doc.timeline.caption_ranges,
    ] {
        // A newly inserted clip must not inherit the speed or mute of its neighbours.
        let mut tails = Vec::new();
        for r in ranges.iter_mut() {
            if delta_sec > 0.
                && r.start_sec < insert_ruler_sec - 1e-7
                && r.end_sec > insert_ruler_sec + 1e-7
            {
                let mut tail = r.clone();
                tail.start_sec = insert_ruler_sec + delta_sec;
                tail.end_sec += delta_sec;
                tails.push(tail);
                r.end_sec = insert_ruler_sec;
            } else if r.start_sec >= insert_ruler_sec - 1e-7 {
                r.start_sec = (r.start_sec + delta_sec).max(0.0);
                r.end_sec = (r.end_sec + delta_sec).max(r.start_sec);
            } else if r.end_sec > insert_ruler_sec + 1e-7 {
                r.end_sec = (r.end_sec + delta_sec).max(r.start_sec);
            }
        }
        ranges.extend(tails);
    }
    crate::timeline::pills::sync_speed_cache(doc);
    // A sound placed after the insertion keeps the frames it was placed on. One that
    // already plays there goes on, as a single bed even when stored in fragments.
    let before = |t: &AxcutAudioTrack| t.start_ms < insert_ruler_sec * 1000. - 1e-4;
    let playing: Vec<_> = doc
        .audio_tracks
        .iter()
        .filter(|t| t.kind != AudioTrackKind::Voiceover && before(t))
        .filter_map(|t| t.track_id.clone())
        .collect();
    for take in &mut doc.audio_tracks {
        if !before(take) && !take.track_id.as_ref().is_some_and(|id| playing.contains(id)) {
            take.start_ms = (take.start_ms + delta_sec * 1000.).max(0.);
            take.end_ms = (take.end_ms + delta_sec * 1000.).max(take.start_ms);
        }
    }
}

/// Collect every remaining uncut `[silence]` pill across the film (`#1807`), ready to apply
/// in ONE atomic undoable step (`DocumentCommand::RemoveAllTranscriptSilences`).
///
/// Uses the canonical V3 `narration::Sheet` projection so each coalesced uncut silence run
/// on a transcribed clip matches the exact `[silence]` pill shown in the Transcript pane.
/// Clips with no spoken words at all (untranscribed takes) are left untouched.
pub fn collect_transcript_silence_cuts(
    doc: &AxcutDocument,
) -> Vec<crate::silence_detect::AudioSilenceCut> {
    use crate::narration::{source, Sheet, EPS, PAUSE_SEC};
    use crate::silence_detect::{merge_close_cuts, AudioSilenceCut};
    use crate::timeline::{subtract_interval, trim_applies_to_clip, Interval};

    let sheet = Sheet::new(doc);
    // Only cut silences from clips that actually carry spoken words.
    let mut clips_with_words = HashSet::new();
    for piece in &sheet.pieces {
        if piece.word.is_some() {
            clips_with_words.insert(piece.clip);
        }
    }
    if clips_with_words.is_empty() {
        return Vec::new();
    }

    // Coalesce consecutive 1-second gap pieces on the same clip into one silence pill span.
    let mut raw_spans: Vec<(usize, f64, f64)> = Vec::new();
    for piece in &sheet.pieces {
        if !piece.gap() || piece.erased.is_some() || !clips_with_words.contains(&piece.clip) {
            continue;
        }
        if let Some(last) = raw_spans.last_mut() {
            if last.0 == piece.clip && (piece.time.start - last.2).abs() <= 1e-3 {
                last.2 = piece.time.end;
                continue;
            }
        }
        raw_spans.push((piece.clip, piece.time.start, piece.time.end));
    }

    // Map each coalesced silence to clip-local source time, merge close cuts, and never empty a clip.
    let mut by_clip: std::collections::BTreeMap<usize, Vec<(f64, f64)>> =
        std::collections::BTreeMap::new();
    for (clip_idx, tl_start, tl_end) in raw_spans {
        if tl_end - tl_start < PAUSE_SEC - EPS {
            continue;
        }
        let Some(clip) = doc.timeline.clips.get(clip_idx) else {
            continue;
        };
        let s0 = source(clip, tl_start);
        let s1 = source(clip, tl_end);
        if s1 > s0 + EPS {
            by_clip.entry(clip_idx).or_default().push((s0, s1));
        }
    }

    let mut cuts = Vec::new();
    for (clip_idx, spans) in by_clip {
        let Some(clip) = doc.timeline.clips.get(clip_idx) else {
            continue;
        };
        let asset = doc.assets.iter().find(|a| a.id == clip.asset_id);
        let fps = asset.and_then(|a| a.video.as_ref()).map(|v| v.fps);
        let clip_start = clip.source_start_sec;
        let clip_end = clip.resolved_source_end_sec();
        let existing: Vec<Interval> = doc
            .timeline
            .trim_ranges
            .iter()
            .filter(|t| trim_applies_to_clip(t, clip))
            .map(|t| Interval {
                start_sec: t.start_sec,
                end_sec: t.end_sec,
            })
            .collect();
        let mut neighbours = existing.clone();
        let mut placed: Vec<Interval> = Vec::new();
        for (s0, s1) in spans {
            let mut all_nb = neighbours.clone();
            all_nb.extend_from_slice(&placed);
            let merged = merge_close_cuts(
                Interval {
                    start_sec: s0,
                    end_sec: s1,
                },
                &all_nb,
                fps,
            );
            let clamped = Interval {
                start_sec: merged.start_sec.max(clip_start),
                end_sec: merged.end_sec.min(clip_end),
            };
            if clamped.end_sec > clamped.start_sec + EPS {
                placed.push(clamped);
            }
        }
        // Safety guard: never empty a clip completely.
        let mut kept = vec![Interval {
            start_sec: clip_start,
            end_sec: clip_end,
        }];
        for &c in existing.iter().chain(placed.iter()) {
            kept = subtract_interval(&kept, c);
        }
        let kept_sec: f64 = kept.iter().map(|s| s.end_sec - s.start_sec).sum();
        let min_kept = 2.0 / fps.filter(|f| f.is_finite() && *f > 0.0).unwrap_or(30.0);
        if kept_sec < min_kept - EPS {
            continue;
        }
        neighbours.extend_from_slice(&placed);
        for iv in placed {
            cuts.push(AudioSilenceCut {
                asset_id: clip.asset_id.clone(),
                clip_id: Some(clip.id.clone()),
                start_sec: iv.start_sec,
                end_sec: iv.end_sec,
                reason: format!(
                    "Skip silence {:.0}ms-{:.0}ms.",
                    iv.start_sec * 1000.0,
                    iv.end_sec * 1000.0
                ),
            });
        }
    }
    cuts
}

/// Number of remaining uncut `[silence]` pills in the film (`#1807`).
pub fn count_transcript_silences(doc: &AxcutDocument) -> usize {
    collect_transcript_silence_cuts(doc).len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_transcript_silence_cuts_counts_and_skips_already_trimmed_silences() {
        let mut doc = create_empty_document("tr_sil", "Silences", "2026-12-28T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "rec".into(),
            kind: AssetKind::Video,
            label: "rec".into(),
            original_path: "/rec.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(6.0),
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
        doc.timeline.clips.push(AxcutClip {
            id: "clip_1".into(),
            asset_id: "rec".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(6.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 6.0,
            word_refs: vec!["w1".into(), "w2".into()],
            origin: RegionOrigin::User,
            reason: String::new(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        // Words at 0..1 and 3..4 -> two silences: [1..3] and [4..6].
        doc.transcripts.push(AxcutTranscript {
            asset_id: "rec".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: Vec::new(),
            words: vec![
                AxcutWord {
                    id: "w1".into(),
                    segment_id: "s".into(),
                    start_sec: 0.0,
                    end_sec: 1.0,
                    text: "Hello".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                },
                AxcutWord {
                    id: "w2".into(),
                    segment_id: "s".into(),
                    start_sec: 3.0,
                    end_sec: 4.0,
                    text: "World".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                },
            ],
        });

        let cuts = collect_transcript_silence_cuts(&doc);
        assert_eq!(cuts.len(), 2, "{cuts:?}");
        assert!((cuts[0].start_sec - 1.0).abs() < 1e-6 && (cuts[0].end_sec - 3.0).abs() < 1e-6);
        assert!((cuts[1].start_sec - 4.0).abs() < 1e-6 && (cuts[1].end_sec - 6.0).abs() < 1e-6);
        assert_eq!(count_transcript_silences(&doc), 2);

        // Once [1..3] is already trimmed, only [4..6] remains.
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: "trim_1".into(),
            asset_id: "rec".into(),
            clip_id: Some("clip_1".into()),
            start_sec: 1.0,
            end_sec: 3.0,
            reason: "silence".into(),
            origin: RegionOrigin::User,
        });
        let rem = collect_transcript_silence_cuts(&doc);
        assert_eq!(rem.len(), 1, "{rem:?}");
        assert!((rem[0].start_sec - 4.0).abs() < 1e-6 && (rem[0].end_sec - 6.0).abs() < 1e-6);
    }
}
