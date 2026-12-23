//! The sound of a clip card: its real waveform, and a dotted guide where the
//! text still waits for a voice. Paint only, never a timeline region.
use super::TimelinePill;
use gtk4::cairo;
use openscreen_core::narration::SpeechSpan;

pub(super) fn paint(
    cr: &cairo::Context,
    clip: &TimelinePill,
    spans: &[SpeechSpan],
    rtl: bool,
    label_end: f64,
    right: f64,
) {
    let duration = clip.end_sec - clip.start_sec;
    let left = clip.x + if clip.width >= 44. { 38. } else { 4. };
    let first = spans.partition_point(|s| s.end_sec <= clip.start_sec);
    if duration <= 0.
        || right <= left
        || spans.get(first).is_none_or(|s| s.start_sec >= clip.end_sec)
    {
        return;
    }
    let baseline = clip.y + clip.height - 4.;
    let amplitude = clip.height - 8.;
    let scale = clip.width / duration;
    let x = |time| {
        let local = (time - clip.start_sec) * scale;
        clip.x + if rtl { clip.width - local } else { local }
    };

    let _ = cr.save();
    // Keep absolute timing under the duration label. Only its lower strip is free.
    let text_edge = label_end.clamp(left, right);
    let border = clip.y + 3.;
    let under_label = (clip.y + clip.height / 2. + 7.).min(baseline);
    cr.rectangle(
        left,
        under_label,
        text_edge - left,
        baseline - under_label + 1.,
    );
    cr.rectangle(text_edge, border, right - text_edge, baseline - border + 1.);
    cr.clip();
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_width(1.7);
    cr.set_dash(&[1., 3.], 0.);
    cr.set_source_rgba(1., 1., 1., 0.96);
    for span in spans[first..]
        .iter()
        .take_while(|s| s.start_sec < clip.end_sec)
    {
        let count = span.levels.len();
        if count < 2 {
            continue;
        }
        let x0 = x(span.start_sec);
        let step = (x(span.end_sec) - x0) / (count - 1) as f64;
        cr.new_sub_path();
        for (i, &level) in span.levels.iter().enumerate() {
            let point = x0 + step * i as f64;
            // Keep short passages visible under the label without moving
            // their timestamps or covering the pencil and trash controls.
            let height = if point <= text_edge {
                (baseline - under_label - 1.).max(0.)
            } else {
                amplitude
            };
            cr.line_to(point, baseline - height * f64::from(level));
        }
    }
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// The lower part of the card, under the label and the badges.
pub(super) fn wave(cr: &cairo::Context, clip: &TimelinePill, levels: &[f32], rtl: bool) {
    let n = levels.len();
    if n < 2 || clip.width <= 36. {
        return;
    }
    let (bottom, height) = (clip.y + clip.height, clip.height * 0.58);
    let point = |i: usize| {
        let i = i.min(n - 1);
        let along = clip.width * i as f64 / (n - 1) as f64;
        // A floor keeps a silent card readable as sound.
        let level = f64::from(levels[i]).clamp(0.08, 1.);
        let x = if rtl { clip.width - along } else { along };
        (clip.x + x, bottom - height * level)
    };
    let curve = || {
        let (x, y) = point(0);
        cr.line_to(x, y);
        for i in 0..n - 1 {
            // Catmull-Rom, held inside the box like the original waveform.
            let ((ax, ay), (bx, by)) = (point(i), point(i + 1));
            let (before, after) = (point(i.saturating_sub(1)).1, point(i + 2).1);
            let inside = |y: f64| y.clamp(bottom - height, bottom);
            let third = (bx - ax) / 6.;
            cr.curve_to(
                ax + third,
                inside(ay + (by - before) / 6.),
                bx - third,
                inside(by - (after - ay) / 6.),
                bx,
                by,
            );
        }
    };
    let _ = cr.save();
    let radius = super::pill_corner_radius(clip.lane, clip.width, clip.height);
    super::rounded_rect_path(cr, clip.x, clip.y, clip.width, clip.height, radius);
    cr.clip();
    cr.move_to(point(0).0, bottom);
    curve();
    cr.line_to(point(n - 1).0, bottom);
    cr.close_path();
    cr.set_source_rgba(0.043, 0.071, 0.125, 0.16);
    let _ = cr.fill();
    curve();
    cr.set_source_rgba(0.043, 0.071, 0.125, 0.5);
    cr.set_line_width(1.2);
    let _ = cr.stroke();
    let _ = cr.restore();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_state::TimelineTrackLane;

    #[test]
    fn speech_is_clipped_to_its_timed_region_and_mirrored_in_rtl() {
        let pill = TimelinePill {
            inserted: false,
            id: "c".into(),
            lane: TimelineTrackLane::Clip,
            label: "0:10".into(),
            start_sec: 5.,
            end_sec: 15.,
            x: 0.,
            y: 0.,
            width: 400.,
            height: 34.,
        };
        let spans = [SpeechSpan {
            start_sec: 8.,
            end_sec: 9.,
            levels: vec![0., 1., 0.],
        }];
        for rtl in [false, true] {
            let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 400, 34).unwrap();
            let cr = cairo::Context::new(&surface).unwrap();
            paint(&cr, &pill, &spans, rtl, 85., 365.);
            drop(cr);
            let pixels = surface.data().unwrap();
            let mut visible = 0;
            for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                if *pixel != [0; 4] {
                    let x = i % 400;
                    assert!(if rtl {
                        (239..=280).contains(&x)
                    } else {
                        (119..=160).contains(&x)
                    });
                    visible += 1;
                }
            }
            assert!(visible > 20);
        }
    }
}
