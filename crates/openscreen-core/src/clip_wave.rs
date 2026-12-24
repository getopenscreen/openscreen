//! What each timeline card shows of its real sound, in two curves: the voice
//! (microphone, or the voice that replaced it) and the system sound. Added sounds
//! have theirs on their own pill. Estimated speech has its own guide in `narration::preview`.
use crate::audio_live::audible_narration;
use crate::document::{AxcutAsset, AxcutDocument};
use serde::Serialize;
use std::sync::Arc;

/// Peaks kept per second of a decoded file.
pub const PEAKS_PER_SEC: f64 = 50.;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipWave {
    pub clip_id: String,
    /// The voice, evenly spread over the card, from 0 to 1. Never empty.
    pub levels: Vec<f32>,
    /// The system sound, on the same scale. Empty when there are none.
    pub others: Vec<f32>,
}

/// The peaks of one file. A take recorded before its sounds were kept apart, like
/// an imported video, only has its mix: it is all `voice`.
#[derive(Debug, Clone, Default)]
pub struct Sounds {
    pub voice: Option<Arc<[f32]>>,
    pub system: Option<Arc<[f32]>>,
}

fn peak(file: &Option<Arc<[f32]>>, from_sec: f64, to_sec: f64) -> f32 {
    let index = |sec: f64| (sec.max(0.) * PEAKS_PER_SEC) as usize;
    let (from, to) = (index(from_sec), index(to_sec).max(index(from_sec) + 1));
    file.iter().flat_map(|p| p.iter().take(to).skip(from)).fold(0_f32, |a, b| a.max(*b))
}

/// The loudest moment of the timeline is full scale. False when nothing is heard.
fn level(waves: &mut [ClipWave], of: fn(&mut ClipWave) -> &mut Vec<f32>) -> bool {
    let crest = waves.iter_mut().flat_map(|w| of(w).iter()).fold(0_f32, |a, b| a.max(*b));
    if crest > 1e-4 {
        waves.iter_mut().flat_map(of).for_each(|v| *v = (*v / crest).min(1.));
    }
    crest > 1e-4
}

/// `peaks` returns a file's peaks from its start, or nothing without audio.
/// Quiet sounds stay legible: each curve has its own full scale. The level lines are not
/// in it, see [`crate::level_lane::LevelLane::wave`].
pub fn clip_waves(
    doc: &AxcutDocument,
    mut peaks: impl FnMut(&AxcutAsset) -> Sounds,
) -> Vec<ClipWave> {
    let mut of = |id: &str| doc.assets.iter().find(|a| a.id == id).map(&mut peaks).unwrap_or_default();
    // Text still waiting for its voice has the dotted guide to itself.
    let guide = crate::narration::speech_preview(doc);
    let mut waves = Vec::new();
    for clip in &doc.timeline.clips {
        let duration = clip.timeline_end_sec - clip.timeline_start_sec;
        if !duration.is_finite() || duration <= 0. {
            continue;
        }
        let recorded = of(&clip.asset_id);
        let voices: Vec<_> = audible_narration(doc, None)
            .filter(|(t, _)| t.clip_id.as_deref() == Some(clip.id.as_str()))
            .map(|(t, w)| (w, of(&t.asset_id).voice))
            .collect();
        // Dense enough to follow speech, capped for long recordings.
        let count = ((duration * 8.).round() as usize).clamp(20, 400);
        let step = duration / count as f64;
        let (levels, others): (Vec<f32>, Vec<f32>) = (0..count)
            .map(|i| {
                let at = clip.timeline_start_sec + (i as f64 + 0.5) * step;
                let around = |file: &Option<Arc<[f32]>>, sec: f64| peak(file, sec - step * 0.5, sec + step * 0.5);
                let voice = voices.iter().find(|(w, _)| w.raw.start_sec <= at && at < w.raw.end_sec);
                let muted = voice.is_some()
                    || doc.timeline.mute_ranges.iter().any(|m| m.start_sec <= at && at < m.end_sec);
                let source = clip.source_start_sec + at - clip.timeline_start_sec;
                let waiting = guide.get(guide.partition_point(|s| s.end_sec <= at)).is_some_and(|s| s.start_sec <= at);
                let spoken = match voice {
                    _ if waiting => 0.,
                    Some((w, file)) => around(file, w.wav_offset_sec + at - w.raw.start_sec),
                    None if muted => 0.,
                    None => around(&recorded.voice, source),
                };
                let other = if muted { 0. } else { around(&recorded.system, source) };
                (spoken, other)
            })
            .unzip();
        let silent = recorded.voice.is_none() && recorded.system.is_none() && voices.iter().all(|(_, p)| p.is_none());
        if silent && others.iter().all(|v| *v <= 1e-4) {
            continue;
        }
        waves.push(ClipWave { clip_id: clip.id.clone(), levels, others });
    }
    let spoken = level(&mut waves, |w| &mut w.levels);
    if !level(&mut waves, |w| &mut w.others) {
        if !spoken {
            return Vec::new();
        }
        waves.iter_mut().for_each(|w| w.others.clear());
    }
    waves
}

/// The curve of each added sound over its pill, under the id of its track. Each has its own
/// full scale, whatever part of the file is heard.
pub fn added_waves(doc: &AxcutDocument, mut peaks: impl FnMut(&AxcutAsset) -> Sounds) -> Vec<ClipWave> {
    doc.audio_tracks.iter().filter(|t| !crate::audio_live::is_narration(t)).filter_map(|track| {
        let duration = (track.end_ms - track.start_ms) / 1000.;
        let file = doc.assets.iter().find(|a| a.id == track.asset_id).map(&mut peaks)?.voice?;
        let crest = file.iter().fold(0_f32, |a, b| a.max(*b));
        if !duration.is_finite() || duration <= 0. || crest <= 1e-4 {
            return None;
        }
        let count = ((duration * 8.).round() as usize).clamp(20, 400);
        let step = duration / count as f64;
        let file = Some(file);
        let levels = (0..count).map(|i| {
            crate::clip_sound::track_source_at(track, duration, i as f64 * step)
                .map_or(0., |sec| (peak(&file, sec, sec + step) / crest).min(1.))
        }).collect();
        Some(ClipWave { clip_id: track.id.clone(), levels, others: Vec::new() })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_shows_its_own_source_and_the_voice_that_replaced_it() {
        let doc: AxcutDocument = serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": {"id":"p","title":"t","createdAt":"","updatedAt":""},
            "assets": [
                {"id":"rec","kind":"video","label":"","originalPath":"rec"},
                {"id":"voice","kind":"audio","label":"","originalPath":"voice"}
            ],
            "transcripts": [],
            "timeline": {"clips":[
                {"id":"a","assetId":"rec","sourceStartSec":2.0,"sourceEndSec":4.0,"timelineStartSec":0.0,"timelineEndSec":2.0,"wordRefs":[],"origin":"user","reason":""},
                {"id":"b","assetId":"rec","sourceStartSec":0.0,"sourceEndSec":2.0,"timelineStartSec":2.0,"timelineEndSec":4.0,"wordRefs":[],"origin":"user","reason":""}
            ]},
            "audioTracks": [{"id":"v","assetId":"voice","kind":"voiceover","trackId":"narration.generated","clipId":"b",
                "startMs":3000.0,"endMs":4000.0,"sourceStartSec":1.0,"sourceEndSec":2.0,"offsetMs":0,"durationSec":1.0}]
        })).unwrap();
        // The recording only speaks during its first second.
        let waves = clip_waves(&doc, |a| {
            Sounds {
                voice: Some(if a.id == "rec" { [[0.4; 50], [0.; 50], [0.; 50], [0.; 50]].concat() } else { vec![0.8; 50] }.into()),
                system: None,
            }
        });
        assert_eq!(waves.len(), 2);
        assert!(waves[0].levels.iter().all(|v| *v == 0.));
        let b = &waves[1].levels;
        assert!(b[..9].iter().all(|v| (*v - 0.5).abs() < 1e-6), "{b:?}");
        assert!(b[11..].iter().all(|v| *v == 1.), "{b:?}");
        assert!(waves.iter().all(|w| w.others.is_empty()));
        assert!(clip_waves(&doc, |_| Sounds::default()).is_empty());
    }

    #[test]
    fn only_the_system_sound_of_the_take_has_the_second_curve() {
        let doc: AxcutDocument = serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": {"id":"p","title":"t","createdAt":"","updatedAt":""},
            "assets": [
                {"id":"rec","kind":"video","label":"","originalPath":"rec","durationSec":4.0},
                {"id":"voice","kind":"audio","label":"","originalPath":"voice","durationSec":1.0},
                {"id":"song","kind":"audio","label":"","originalPath":"song","durationSec":1.0}
            ],
            "transcripts": [],
            "timeline": {"clips":[
                {"id":"a","assetId":"rec","sourceStartSec":0.0,"sourceEndSec":4.0,"timelineStartSec":0.0,"timelineEndSec":4.0,"wordRefs":[],"origin":"user","reason":""}
            ]},
            "audioTracks": [
                {"id":"v","assetId":"voice","kind":"voiceover","trackId":"narration.generated","clipId":"a",
                    "startMs":1000.0,"endMs":2000.0,"sourceStartSec":1.0,"sourceEndSec":2.0,"offsetMs":0,"durationSec":1.0},
                {"id":"m","assetId":"song","kind":"music","startMs":3000.0,"endMs":4000.0,
                    "sourceStartSec":0.0,"sourceEndSec":1.0,"offsetMs":0,"durationSec":1.0,"gainDb":0.0}
            ]
        })).unwrap();
        // The take holds a quiet microphone and a system sound that stops after 3 s.
        let waves = clip_waves(&doc, |a| match a.id.as_str() {
            "rec" => Sounds { voice: Some(vec![0.2; 200].into()), system: Some(vec![0.5; 150].into()) },
            "voice" => Sounds { voice: Some(vec![0.4; 50].into()), system: None },
            _ => Sounds { voice: Some(vec![1.; 50].into()), system: None },
        });
        let near = |v: &[f32], want: f32| assert!(v.iter().all(|x| (x - want).abs() < 1e-4), "{want}: {v:?}");
        let (voice, others) = (&waves[0].levels, &waves[0].others);
        assert_eq!((voice.len(), others.len()), (32, 32));
        near(&voice[1..7], 0.5);
        near(&voice[9..15], 1.);
        // The generated voice replaces the whole recording, system sound included.
        near(&others[1..7], 1.);
        near(&others[9..15], 0.);
        near(&others[17..23], 1.);
        near(&others[25..31], 0.);
    }

    #[test]
    fn an_added_sound_shows_the_part_that_its_pill_plays() {
        let mut doc: AxcutDocument = serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": {"id":"p","title":"t","createdAt":"","updatedAt":""},
            "assets": [{"id":"song","kind":"audio","label":"","originalPath":"song","durationSec":2.0}],
            "transcripts": [],
            "timeline": {"clips":[]},
            "audioTracks": [{"id":"m","assetId":"song","kind":"music","startMs":5000.0,"endMs":7000.0,
                "offsetMs":1000,"durationSec":2.0}]
        })).unwrap();
        // Quiet, then loud.
        let song = |_: &AxcutAsset| Sounds { voice: Some([[0.1; 50], [0.4; 50]].concat().into()), system: None };
        let wave = &added_waves(&doc, song)[0];
        assert_eq!(wave.clip_id, "m");
        let half = wave.levels.len() / 2;
        assert!(wave.levels[..half].iter().all(|v| *v == 1.), "{:?}", wave.levels);
        assert!(wave.levels[half..].iter().all(|v| *v == 0.), "{:?}", wave.levels);
        // As heard: a loop goes back to where the sound began, also in the second half of a cut.
        doc.audio_tracks[0].loop_enabled = true;
        assert!(added_waves(&doc, song)[0].levels.iter().all(|v| *v == 1.));
        doc.audio_tracks[0].loop_start_sec = Some(0.);
        let wave = &added_waves(&doc, song)[0];
        assert!(wave.levels[half + 1..].iter().all(|v| (*v - 0.25).abs() < 1e-6), "{:?}", wave.levels);
    }
}
