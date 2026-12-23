//! Dotted speech guide. Clip bounds exclude the timecode, action badges and
//! rounded edges. The projection is evaluated once per visible word.
use crate::ui_model::RectF;
use openscreen_core::narration::SpeechSpan;

pub(super) struct Axis {
    pub viewport: RectF,
    pub start: f64,
    pub duration: f64,
    pub rtl: bool,
}

impl Axis {
    pub fn paint(
        &self,
        spans: &[SpeechSpan],
        card: RectF,
        reserve_left: f32,
        reserve_right: f32,
        mut dot: impl FnMut(f32, f32),
    ) {
        let left = (card.x + 6.).max(self.viewport.x);
        let right = (card.x + card.width - 6.).min(self.viewport.x + self.viewport.width);
        let base = card.y + card.height - 6.;
        let top = card.y + 6.;
        if right <= left || base <= top || self.viewport.width <= 0. {
            return;
        }
        let px = self.viewport.width as f64 / self.duration;
        let origin = if self.rtl {
            self.viewport.x + self.viewport.width
        } else {
            self.viewport.x
        };
        let scale = if self.rtl { -px } else { px };
        let a = self.start + (left - origin) as f64 / scale;
        let b = self.start + (right - origin) as f64 / scale;
        let first = spans.partition_point(|s| s.end_sec <= a.min(b));
        let height = (base - top).min(20.);
        for span in spans[first..].iter().take_while(|s| s.start_sec < a.max(b)) {
            let from = origin + ((span.start_sec - self.start) * scale) as f32;
            let width = ((span.end_sec - span.start_sec) * scale) as f32;
            if width.abs() < 1. || span.levels.len() < 2 {
                continue;
            }
            let mut x = left.max(from.min(from + width));
            let end = right.min(from.max(from + width));
            while x <= end {
                let t = ((x - from) / width).clamp(0., 1.) * (span.levels.len() - 1) as f32;
                let i = (t as usize).min(span.levels.len() - 2);
                let level = span.levels[i] + (span.levels[i + 1] - span.levels[i]) * (t - i as f32);
                // Keep the entire height in the open part of short cards.
                // Compress only the dots directly below a badge or timecode.
                let available =
                    if x < card.x + reserve_left || x > card.x + card.width - reserve_right {
                        height.min((base - card.y - 39.).max(0.))
                    } else {
                        height
                    };
                dot(x, base - available * level);
                x += 3.8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_cards_keep_peaks_outside_the_label() {
        let card = RectF {
            x: 0.,
            y: 0.,
            width: 200.,
            height: 48.,
        };
        let axis = Axis {
            viewport: card,
            start: 0.,
            duration: 1.,
            rtl: false,
        };
        let spans = [SpeechSpan {
            start_sec: 0.,
            end_sec: 1.,
            levels: vec![1., 1.],
        }];
        let mut points = vec![];
        axis.paint(&spans, card, 90., 40., |x, y| points.push((x, y)));
        assert!(points
            .iter()
            .any(|&(x, y)| (90. ..160.).contains(&x) && y < 25.));
        assert!(points
            .iter()
            .all(|&(x, y)| (90. ..=160.).contains(&x) || y >= 39.));
    }

    #[test]
    fn speech_guide_tracks_zoom_and_stays_inside_each_card() {
        let viewport = RectF {
            x: 0.,
            y: 0.,
            width: 400.,
            height: 66.,
        };
        let spans = [SpeechSpan {
            start_sec: 1.5,
            end_sec: 2.,
            levels: vec![0., 1., 0.],
        }];
        for rtl in [false, true] {
            let axis = Axis {
                viewport,
                start: 1.,
                duration: 2.,
                rtl,
            };
            let mut dots = Vec::new();
            let card = RectF {
                x: if rtl { 200. } else { 0. },
                width: 200.,
                ..viewport
            };
            axis.paint(&spans, card, 40., 0., |x, y| dots.push((x, y)));
            assert!(dots.len() > 12);
            assert!(dots.iter().any(|&(_, y)| y < 43.));
            assert!(dots.iter().all(|&(x, y)| x >= card.x + 6.
                && x <= card.x + 194.
                && (40. ..=60.).contains(&y)));
            let empty = RectF {
                x: 200. - card.x,
                ..card
            };
            axis.paint(&spans, empty, 40., 0., |_, _| {
                panic!("speech leaked into adjacent clip")
            });
        }
    }
}
