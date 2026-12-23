//! A visual guide to text that has no voice yet. A synchronized word shows its
//! real sound instead, see `clip_wave`.
//! Coordinates are raw timeline seconds. The timeline applies zoom and speed.
use super::{edits::estimate, AxcutDocument, Sheet, EPS};

#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechSpan {
    pub start_sec: f64,
    pub end_sec: f64,
    pub levels: Vec<f32>,
}

pub fn speech_preview(doc: &AxcutDocument) -> Vec<SpeechSpan> {
    Sheet::new(doc).speech_preview()
}

impl Sheet {
    pub fn speech_preview(&self) -> Vec<SpeechSpan> {
        self.pieces
            .iter()
            .filter_map(|piece| {
                if piece.gap() && piece.erased.is_some() && piece.audible {
                    // The voice under erased text still plays. The next generation silences it.
                    return Some(SpeechSpan {
                        start_sec: piece.time.start,
                        end_sec: piece.time.end,
                        levels: vec![0.; 2],
                    });
                }
                if !piece.has_text || piece.has_voice {
                    return None;
                }
                let word = self.slice(piece.range.clone());
                envelope(&word, piece.time.start, piece.time.end)
            })
            .collect()
    }
}

// One lobe per group of letters. Punctuation consumes time but has no
// amplitude. A fixed-size sample budget keeps the cost bounded per word.
fn envelope(text: &str, start: f64, limit: f64) -> Option<SpeechSpan> {
    let letters = text.chars().filter(|ch| ch.is_alphanumeric()).count();
    if letters == 0 || limit - start <= EPS {
        return None;
    }
    let duration = estimate(text).min(limit - start);
    let spoken = (letters as f64 * 0.08)
        .clamp(
            0.12,
            estimate(text.trim_end_matches(['.', ',', '?', '!', '…'])),
        )
        .min(duration);
    let mut levels = Vec::with_capacity(17);
    let lobes = letters.div_ceil(3).min(4) as f32;
    for i in 0..=16 {
        let phase = (duration * i as f64 / (16. * spoken)).min(1.) as f32;
        let level = if phase >= 1. {
            0.
        } else {
            let arc = (phase * std::f32::consts::PI).sin();
            let pulse = (phase * std::f32::consts::PI * lobes).sin().abs();
            arc * (0.32 + 0.68 * pulse)
        };
        levels.push(level);
    }
    Some(SpeechSpan {
        start_sec: start,
        end_sec: start + duration,
        levels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_is_visual_only_and_respects_the_interval() {
        assert!(envelope("  … ", 0., 1.).is_none());
        assert!(envelope("texte", 1., 1.).is_none());
        let word = envelope("été", 1., 1.2).unwrap();
        assert_eq!((word.start_sec, word.end_sec), (1., 1.2));
        assert_eq!(word.levels.first(), Some(&0.));
        assert_eq!(word.levels.last(), Some(&0.));
        assert!(word.levels.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(word.levels.iter().any(|v| *v > 0.5));
        assert_ne!(word.levels, envelope("bonjour", 1., 1.2).unwrap().levels);
        let pause = envelope("bonjour,", 0., 2.).unwrap();
        assert!(pause.levels[12..].iter().all(|v| *v == 0.));
    }
}
