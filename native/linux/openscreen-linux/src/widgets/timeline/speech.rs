//! The sound of a clip card: its real waveform, and a dotted guide where the
//! text still waits for a voice. Paint only, never a timeline region.
use super::TimelinePill;
use gtk4::cairo;
use openscreen_core::narration::SpeechSpan;

/// Dotted speech guide, in the lane of the voice.
pub(super) fn paint(
    cr: &cairo::Context,
    clip: &TimelinePill,
    voice_y: (f64, f64),
    spans: &[SpeechSpan],
    rtl: bool,
) {
    let duration = clip.end_sec - clip.start_sec;
    let left = clip.x + 6.;
    let right = clip.x + clip.width - 6.;
    let first = spans.partition_point(|s| s.end_sec <= clip.start_sec);
    if duration <= 0.
        || right <= left
        || spans.get(first).is_none_or(|s| s.start_sec >= clip.end_sec)
    {
        return;
    }
    let (lane_y, lane_h) = voice_y;
    let baseline = lane_y + lane_h - 4.;
    let amplitude = (lane_h - 8.).max(2.);
    let scale = clip.width / duration;
    let x = |time| {
        let local = (time - clip.start_sec) * scale;
        clip.x + if rtl { clip.width - local } else { local }
    };

    let _ = cr.save();
    cr.rectangle(left, lane_y + 2., right - left, (lane_h - 4.).max(1.));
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
            cr.line_to(point, baseline - amplitude * f64::from(level));
        }
    }
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// `height` is negative for a curve that stands up from `base`.
/// `levels` are already ordered left-to-right for the span `(x, width)` (see `LevelLane::wave`).
pub(super) fn curve(
    cr: &cairo::Context,
    (x, width): (f64, f64),
    levels: &[f32],
    (base, height): (f64, f64),
    ((r, g, b), area, line): ((f64, f64, f64), f64, f64),
) {
    let n = levels.len();
    if n < 2 || width <= 0. {
        return;
    }
    let point = |i: usize| {
        let i = i.min(n - 1);
        let along = width * i as f64 / (n - 1) as f64;
        (x + along, base + height * f64::from(levels[i]).clamp(0., 1.))
    };
    let draw = || {
        let (px, py) = point(0);
        cr.line_to(px, py);
        for i in 0..n - 1 {
            // Catmull-Rom, held inside the box like the original waveform.
            let ((ax, ay), (bx, by)) = (point(i), point(i + 1));
            let (before, after) = (point(i.saturating_sub(1)).1, point(i + 2).1);
            let inside = |y: f64| y.clamp(base.min(base + height), base.max(base + height));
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
    cr.move_to(point(0).0, base);
    draw();
    cr.line_to(point(n - 1).0, base);
    cr.close_path();
    cr.set_source_rgba(r, g, b, area);
    let _ = cr.fill();
    draw();
    cr.set_source_rgba(r, g, b, line);
    cr.set_line_width(1.2);
    let _ = cr.stroke();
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
            paint(&cr, &pill, (0., 34.), &spans, rtl);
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
