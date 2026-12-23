//! What each timeline card shows of its real sound: the recording, or the voice
//! that replaced it. Estimated speech has its own guide in `narration::preview`.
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
    /// Evenly spread over the card, from 0 to 1. Never empty.
    pub levels: Vec<f32>,
}

/// `peaks` returns a file's peaks from its start, or nothing without audio.
/// Quiet recordings stay legible: the loudest moment of the timeline is full scale.
pub fn clip_waves(
    doc: &AxcutDocument,
    mut peaks: impl FnMut(&AxcutAsset) -> Option<Arc<[f32]>>,
) -> Vec<ClipWave> {
    let mut of = |id: &str| doc.assets.iter().find(|a| a.id == id).and_then(&mut peaks);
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
            .map(|(t, w)| (w, of(&t.asset_id)))
            .collect();
        if recorded.is_none() && voices.iter().all(|(_, p)| p.is_none()) {
            continue;
        }
        // Dense enough to follow speech, capped for long recordings.
        let count = ((duration * 8.).round() as usize).clamp(20, 400);
        let step = duration / count as f64;
        let levels = (0..count)
            .map(|i| {
                let at = clip.timeline_start_sec + (i as f64 + 0.5) * step;
                if guide.get(guide.partition_point(|s| s.end_sec <= at)).is_some_and(|s| s.start_sec <= at) {
                    return 0.;
                }
                let voice = voices.iter().find(|(w, _)| w.raw.start_sec <= at && at < w.raw.end_sec);
                let (file, source) = match voice {
                    Some((w, file)) => (file, w.wav_offset_sec + at - w.raw.start_sec),
                    None if doc.timeline.mute_ranges.iter().any(|m| m.start_sec <= at && at < m.end_sec) => return 0.,
                    None => (&recorded, clip.source_start_sec + at - clip.timeline_start_sec),
                };
                let index = |sec: f64| (sec.max(0.) * PEAKS_PER_SEC) as usize;
                let (from, to) = (index(source - step * 0.5), index(source + step * 0.5).max(index(source - step * 0.5) + 1));
                file.iter().flat_map(|p| p.iter().take(to).skip(from)).fold(0_f32, |a, b| a.max(*b))
            })
            .collect();
        waves.push(ClipWave { clip_id: clip.id.clone(), levels });
    }
    let crest = waves.iter().flat_map(|w| &w.levels).fold(0_f32, |a, b| a.max(*b));
    if crest <= 1e-4 {
        return Vec::new();
    }
    waves.iter_mut().flat_map(|w| &mut w.levels).for_each(|v| *v = (*v / crest).min(1.));
    waves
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
            Some(if a.id == "rec" { [[0.4; 50], [0.; 50], [0.; 50], [0.; 50]].concat() } else { vec![0.8; 50] }.into())
        });
        assert_eq!(waves.len(), 2);
        assert!(waves[0].levels.iter().all(|v| *v == 0.));
        let b = &waves[1].levels;
        assert!(b[..9].iter().all(|v| (*v - 0.5).abs() < 1e-6), "{b:?}");
        assert!(b[11..].iter().all(|v| *v == 1.), "{b:?}");
        assert!(clip_waves(&doc, |_| None).is_empty());
    }
}
