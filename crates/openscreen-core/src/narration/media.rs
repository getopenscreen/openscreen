//! Deferred narration media. The editor and the renderer read the same clip-local
//! ranges. Only an explicit confirmation in the shell may start paid work.
use crate::{
    audio_live::{is_generated_narration, is_narration, GENERATED_NARRATION, NARRATION as LANE},
    document::{
        AssetKind, AudioTrackKind, AxcutAsset, AxcutAudioTrack, AxcutClip, AxcutDocument,
        AxcutRange, AxcutWord, ErasedNarration, RegionOrigin, WordSource,
    },
    store::next_unique_id,
};
use anyhow::{ensure, Context, Result};
use std::path::Path;
const EPS: f64 = 0.000_001;

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub clip_id: String,
    /// Half-open interval on this occurrence's source, never programme time.
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// True for new narration or an explicit voice retake, never inferred from spelling.
    pub voice: bool,
    pub camera: bool,
    pub has_voice: bool,
    pub missing_camera: bool,
    pub missing_voice: bool,
}

pub fn on_clip(track: &AxcutAudioTrack, clip_id: &str) -> bool {
    is_narration(track) && track.clip_id.as_deref() == Some(clip_id)
}

pub fn raw_span(doc: &AxcutDocument, id: &str, a: f64, b: f64) -> Option<(f64, f64)> {
    let c = doc.timeline.clips.iter().find(|c| c.id == id)?;
    let base = c.timeline_start_sec - c.source_start_sec;
    (a.is_finite()
        && b.is_finite()
        && a >= c.source_start_sec - EPS
        && b <= c.resolved_source_end_sec() + EPS
        && b > a + EPS)
        .then_some((
            (a + base).max(c.timeline_start_sec),
            (b + base).min(c.timeline_end_sec),
        ))
}

/// Undo a voice render without touching the microphone or the recording.
pub fn restore_voice(doc: &mut AxcutDocument, clip_id: &str, start: f64, end: f64) {
    clear_takes(doc, clip_id, start, end, true);
}

/// A hold has no source transcript. Only a word its voice says can supply one,
/// whoever says it. Older projects also archived intermediate typed drafts, which carry
/// the text they came from.
pub fn is_original(clip: &AxcutClip, entry: &ErasedNarration) -> bool {
    let draft = entry.word.source == Some(WordSource::Script) || entry.word.original_text.is_some();
    entry.clip_id == clip.id
        && (!clip.is_synth_speech()
            || entry.takes.iter().any(|t| {
                is_narration(t)
                    && !(draft && is_generated_narration(t))
                    && t.source_start_sec
                        .is_some_and(|a| a < entry.word.end_sec - EPS)
                    && t.source_end_sec
                        .is_some_and(|b| b > entry.word.start_sec + EPS)
            }))
}

/// The first edit saves the source word and its audio references, in
/// occurrence-local time. An overtype or later erasure cannot replace the
/// original with a draft, even if its word ID or segmentation changed.
pub fn remember_word(doc: &mut AxcutDocument, clip: &AxcutClip, group: &str, word: AxcutWord) {
    let end = word.end_sec;
    remember_audio_span(doc, clip, group, word, end);
}

pub(super) fn remember_audio_span(
    doc: &mut AxcutDocument,
    clip: &AxcutClip,
    group: &str,
    mut word: AxcutWord,
    audio_end: f64,
) {
    word.start_sec = word.start_sec.max(clip.source_start_sec);
    word.end_sec = word.end_sec.min(clip.resolved_source_end_sec());
    let b = audio_end.max(word.end_sec).min(clip.resolved_source_end_sec());
    // A previous spelling correction may have archived just the word.
    // Append only the newly covered interval to the rightmost original.
    let saved = doc.timeline.erased_narration.iter_mut()
        .filter(|e| {
            is_original(clip, e)
                && e.word.start_sec < word.end_sec - EPS
                && e.word.end_sec > word.start_sec + EPS
        })
        .max_by(|l, r| l.word.end_sec.total_cmp(&r.word.end_sec));
    let a = if let Some(e) = saved.as_ref() {
        let end = e.audio_end_sec.unwrap_or(e.word.end_sec);
        if b <= end + EPS || (e.word.end_sec - word.end_sec).abs() > EPS {
            return;
        }
        end
    } else {
        word.start_sec
    };
    let base = clip.timeline_start_sec - clip.source_start_sec;
    let mut previous_mutes: Vec<_> = doc
        .timeline
        .mute_ranges
        .iter()
        .filter(|m| m.reason == LANE && m.end_sec > base + a && m.start_sec < base + b)
        .map(|m| AxcutRange {
            start_sec: (m.start_sec - base).max(a),
            end_sec: (m.end_sec - base).min(b),
            reason: LANE.to_owned(),
        })
        .collect();
    let takes: Vec<_> = doc
        .audio_tracks
        .iter()
        .filter(|t| {
            on_clip(t, &clip.id)
                && t.source_start_sec.is_some_and(|start| start < b - EPS)
                && t.source_end_sec.is_some_and(|end| end > a + EPS)
        })
        .cloned()
        .collect();
    if let Some(entry) = saved {
        entry.audio_end_sec = Some(b);
        entry.previous_mutes.append(&mut previous_mutes);
        for take in takes {
            if !entry.takes.iter().any(|t| t.id == take.id) {
                entry.takes.push(take);
            }
        }
        return;
    }
    let entry = ErasedNarration {
        clip_id: clip.id.clone(),
        group_id: group.to_owned(),
        audio_end_sec: (b > word.end_sec + EPS).then_some(b),
        word,
        takes,
        previous_mutes,
    };
    // Text typed in a silence never had a voice to bring back.
    let typed = entry.word.source == Some(WordSource::Script) && entry.word.original_text.as_deref() == Some("");
    if is_original(clip, &entry) && !(typed && entry.takes.is_empty()) {
        doc.timeline.erased_narration.push(entry);
    }
}

pub fn restore_erased_audio(doc: &mut AxcutDocument, clip: &AxcutClip, erased: ErasedNarration) {
    let a = erased.word.start_sec;
    let b = erased.audio_end_sec.unwrap_or(erased.word.end_sec)
        .max(erased.word.end_sec)
        .min(clip.resolved_source_end_sec());
    // Drop a replacement only within this original interval. Keep the
    // snapshot in the document until the saved WAV references are rebound.
    let mut current = doc.audio_tracks.iter().filter(|t| {
        on_clip(t, &clip.id)
            && t.source_start_sec.is_some_and(|start| start < b - EPS)
            && t.source_end_sec.is_some_and(|end| end > a + EPS)
    });
    let unchanged = current.by_ref().eq(erased.takes.iter());
    if !unchanged {
        clear_takes(doc, &clip.id, a, b, false);
    }
    let base = clip.timeline_start_sec - clip.source_start_sec;
    let mut add = Vec::new();
    doc.timeline.mute_ranges.retain_mut(|m| {
        if m.reason != LANE || m.start_sec >= base + b - EPS || m.end_sec <= base + a + EPS {
            return true;
        }
        if m.end_sec > base + b + EPS {
            add.push(AxcutRange {
                start_sec: base + b,
                ..m.clone()
            });
        }
        m.end_sec = base + a;
        m.start_sec < m.end_sec - EPS
    });
    for m in erased.previous_mutes {
        let start = m.start_sec.max(a);
        let end = m.end_sec.min(b);
        if end > start + EPS {
            add.push(AxcutRange {
                start_sec: base + start,
                end_sec: base + end,
                reason: LANE.to_owned(),
            });
        }
    }
    doc.timeline.mute_ranges.extend(add);
    if unchanged {
        return;
    }
    for mut t in erased.takes {
        let (Some(from), Some(to)) = (t.source_start_sec, t.source_end_sec) else {
            continue;
        };
        let mut start = a.max(from);
        let mut end = b.min(to);
        if end <= start + EPS || !is_narration(&t) || !doc.assets.iter().any(|x| x.id == t.asset_id)
        {
            continue;
        }
        // Rejoin adjacent slices of this saved take. Leaving a separate WAV
        // seek per restored word introduces an audible discontinuity when
        // the word boundary falls between two integer milliseconds.
        let offset_at = |at: f64| t.offset_ms.saturating_add(((at - from) * 1000.).round() as u64);
        doc.audio_tracks.retain(|part| {
            let (Some(x), Some(y)) = (part.source_start_sec, part.source_end_sec) else {
                return true;
            };
            let adjacent = (y - start).abs() <= EPS || (x - end).abs() <= EPS;
            if !adjacent || x < from - EPS || y > to + EPS || !on_clip(part, &clip.id) {
                return true;
            }
            // Compare all playback settings, including edits made after the
            // erase. A fade is tied to a fragment's own edge.
            let expected = AxcutAudioTrack {
                id: part.id.clone(),
                clip_id: part.clip_id.clone(),
                start_ms: part.start_ms,
                end_ms: part.end_ms,
                source_start_sec: Some(x),
                source_end_sec: Some(y),
                offset_ms: offset_at(x),
                ..t.clone()
            };
            if part != &expected || part.fade_in_ms != 0 || part.fade_out_ms != 0 {
                return true;
            }
            start = start.min(x);
            end = end.max(y);
            false
        });
        t.id = next_unique_id("voice");
        t.clip_id = Some(clip.id.clone());
        t.offset_ms = offset_at(start);
        t.source_start_sec = Some(start);
        t.source_end_sec = Some(end);
        t.start_ms = (base + start) * 1000.;
        t.end_ms = (base + end) * 1000.;
        doc.audio_tracks.push(t);
    }
}

pub fn silence(doc: &mut AxcutDocument, clip_id: &str, start: f64, end: f64) {
    clear_takes(doc, clip_id, start, end, false);
    let Some((mut from, mut until)) = raw_span(doc, clip_id, start, end) else {
        return;
    };
    // Never merge across a clip boundary. Later ripples need each occurrence's
    // original anchors, even when two adjacent clips carry the same asset.
    let host = doc.timeline.clips.iter().find(|c| c.id == clip_id).unwrap();
    doc.timeline.mute_ranges.retain(|m| {
        if m.reason == LANE
            && m.start_sec >= host.timeline_start_sec - EPS
            && m.end_sec <= host.timeline_end_sec + EPS
            && m.end_sec >= from - EPS
            && m.start_sec <= until + EPS
        {
            from = from.min(m.start_sec);
            until = until.max(m.end_sec);
            false
        } else {
            true
        }
    });
    doc.timeline.mute_ranges.push(AxcutRange {
        start_sec: from,
        end_sec: until,
        reason: LANE.to_owned(),
    });
}

/// Cut the takes of a clip in two at this time, without a sound lost.
pub fn split_takes(doc: &mut AxcutDocument, clip_id: &str, at: f64) {
    let mut right = Vec::new();
    for track in doc.audio_tracks.iter_mut().filter(|t| on_clip(t, clip_id)) {
        let (Some(a), Some(b)) = (track.source_start_sec, track.source_end_sec) else { continue };
        if a < at - EPS && b > at + EPS {
            let mut tail = track.clone();
            tail.id = next_unique_id("voice");
            tail.source_start_sec = Some(at);
            tail.start_ms = track.start_ms + (at - a) * 1000.;
            tail.offset_ms += ((at - a) * 1000.).round() as u64;
            track.source_end_sec = Some(at);
            track.end_ms = tail.start_ms;
            right.push(tail);
        }
    }
    doc.audio_tracks.extend(right);
}

/// Remove just the selected part of a previous take. Right fragments keep
/// their WAV offset, so editing the middle never restarts the take at zero.
pub(super) fn clear_takes(doc: &mut AxcutDocument, clip_id: &str, start: f64, end: f64, generated_only: bool) {
    let Some((from, until)) = raw_span(doc, clip_id, start, end) else {
        return;
    };
    let mut right = Vec::new();
    let mut removed = Vec::new();
    doc.audio_tracks.retain_mut(|track| {
        if !on_clip(track, clip_id) || (generated_only && !is_generated_narration(track)) {
            return true;
        }
        let (Some(a), Some(b)) = (track.source_start_sec, track.source_end_sec) else {
            return true;
        };
        if b <= start + EPS || a >= end - EPS {
            return true;
        }
        if b > end + EPS {
            let mut tail = track.clone();
            tail.id = next_unique_id("voice");
            tail.start_ms = until * 1000.;
            tail.source_start_sec = Some(end);
            tail.offset_ms = tail
                .offset_ms
                .saturating_add(((end - a) * 1000.).round() as u64);
            right.push(tail);
        }
        if a < start - EPS {
            track.end_ms = from * 1000.;
            track.source_end_sec = Some(start);
            true
        } else {
            removed.push(track.asset_id.clone());
            false
        }
    });
    doc.audio_tracks.extend(right);
    if !removed.is_empty() {
        doc.assets.retain(|a| {
            a.kind != AssetKind::Audio
                || !removed.contains(&a.id)
                || doc.audio_tracks.iter().any(|t| t.asset_id == a.id)
                || doc
                    .timeline
                    .erased_narration
                    .iter()
                    .any(|e| e.takes.iter().any(|t| t.asset_id == a.id))
                || doc.timeline.clips.iter().any(|c| c.asset_id == a.id)
                || doc.transcripts.iter().any(|t| t.asset_id == a.id)
        });
    }
}

/// A microphone take and a generated WAV have exactly the same playback
/// semantics. The source interval indexes the *screen*, offset_ms the WAV.
pub fn bind_take(
    doc: &mut AxcutDocument,
    clip_id: &str,
    start: f64,
    end: f64,
    path: &Path,
    offset_ms: u64,
) -> Result<()> {
    attach(doc, clip_id, start..end, path, offset_ms, LANE)
}

pub fn attach(
    doc: &mut AxcutDocument,
    clip_id: &str,
    span: std::ops::Range<f64>,
    path: &Path,
    offset_ms: u64,
    lane: &str,
) -> Result<()> {
    let (start, end) = (span.start, span.end);
    let (a, b) = raw_span(doc, clip_id, start, end).context("Plage de narration hors du clip.")?;
    let source = path.to_string_lossy();
    ensure!(!source.is_empty(), "Fichier de narration manquant.");
    if doc.audio_tracks.iter().any(|t| {
        on_clip(t, clip_id)
            && t.track_id.as_deref() == Some(lane)
            && !t.muted
            && t.offset_ms == offset_ms
            && t.source_start_sec == Some(start)
            && t.source_end_sec == Some(end)
            && doc
                .assets
                .iter()
                .any(|x| x.id == t.asset_id && x.original_path == source)
    }) {
        return Ok(());
    }
    if lane == GENERATED_NARRATION {
        restore_voice(doc, clip_id, start, end);
    } else {
        clear_takes(doc, clip_id, start, end, false);
    }
    let duration = offset_ms as f64 / 1000. + end - start;
    let asset_id = if let Some(asset) = doc
        .assets
        .iter_mut()
        .find(|x| x.kind == AssetKind::Audio && x.original_path == source)
    {
        asset.duration_sec = Some(asset.duration_sec.unwrap_or_default().max(duration));
        asset.id.clone()
    } else {
        let id = next_unique_id("narration");
        doc.assets.push(AxcutAsset {
            id: id.clone(),
            kind: AssetKind::Audio,
            label: "Narration".to_owned(),
            original_path: source.into_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(duration),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        id
    };
    doc.audio_tracks.push(AxcutAudioTrack {
        id: next_unique_id("voice"),
        track_id: Some(lane.to_owned()),
        clip_id: Some(clip_id.to_owned()),
        asset_id,
        source_start_sec: Some(start),
        source_end_sec: Some(end),
        start_ms: a * 1000.,
        end_ms: b * 1000.,
        duration_sec: duration,
        offset_ms,
        kind: AudioTrackKind::Voiceover,
        gain_db: 0.,
        fade_in_ms: 0,
        fade_out_ms: 0,
        muted: false,
        loop_enabled: false,
        loop_start_sec: None,
        end_overflow_ms: None,
        origin: RegionOrigin::User,
        label: "Narration".to_owned(),
        level_keys: Vec::new(),
    });
    Ok(())
}
