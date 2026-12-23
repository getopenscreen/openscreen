//! Volume mode: paints the level lines. Their geometry and gestures are in the core.
use crate::i18n::LocaleCatalog;
use crate::ui_state::{TimelinePill, TimelineTrackLane, V4TimelineModel};
use gtk4::cairo;
use openscreen_core::{
    clip_sound::Curve,
    clip_wave::ClipWave,
    document::AxcutDocument,
    level_lane::{clip_lanes, track_lane, LevelDrag, LevelLane, LevelTarget, Rect},
};
use std::f64::consts::TAU;

const INK: (f64, f64, f64) = (0.043, 0.071, 0.125);

pub(super) fn tooltip(catalog: &LocaleCatalog) -> String {
    let tip = catalog.t_or(
        "timeline.buttons.volumeMode",
        "Adjust volume on the timeline: click a curve to set its level, drag to add a keyframe",
    );
    format!("{tip} (L)")
}

/// `left` and `width` are the part of the timeline on screen.
pub(super) fn lanes(doc: &AxcutDocument, model: &V4TimelineModel, (left, width): (f64, f64)) -> Vec<LevelLane> {
    let others = |id: &str| model.waves.iter().any(|w| w.clip_id == id && !w.others.is_empty());
    model.pills.iter().flat_map(|pill| {
        let (mut from, mut to) = (pill.x.max(left), (pill.x + pill.width).min(left + width));
        if to <= from {
            // Off screen, or not drawn yet: the whole card.
            (from, to) = (pill.x, pill.x + pill.width);
        }
        let rect = Rect { x: from, y: pill.y, width: to - from, height: pill.height };
        let along = |x: f64| (x - pill.x) / pill.width.max(1.);
        let part = if model.rtl { [1. - along(to), 1. - along(from)] } else { [along(from), along(to)] };
        let lanes = match pill.lane {
            TimelineTrackLane::Clip => clip_lanes(doc, &pill.id, rect, others(&pill.id), model.rtl),
            TimelineTrackLane::AudioTrack => track_lane(doc, &pill.id, rect, model.rtl).into_iter().collect(),
            _ => Vec::new(),
        };
        lanes.into_iter().map(move |l| l.showing(part)).collect::<Vec<_>>()
    }).collect()
}

pub(super) fn lane_at(model: &V4TimelineModel, x: f64, y: f64) -> Option<&LevelLane> {
    model.levels.iter().flatten().find(|l| l.contains(x, y))
}

/// Both curves of a card stand up in volume mode, so that up is louder on each.
pub(super) fn waves(cr: &cairo::Context, pill: &TimelinePill, wave: Option<&ClipWave>, model: &V4TimelineModel) {
    let _ = cr.save();
    super::rounded_rect_path(cr, pill.x, pill.y, pill.width, pill.height,
        super::pill_corner_radius(pill.lane, pill.width, pill.height));
    cr.clip();
    for lane in model.levels.iter().flatten() {
        let LevelTarget::Clip { clip_id, curve } = &lane.target else { continue };
        if clip_id != &pill.id {
            continue;
        }
        let (r, floor) = (lane.rect, lane.y_of(0.));
        let (levels, color) = match curve {
            Curve::Voice => (wave.map(|w| &w.levels), (INK, 0.16, 0.4)),
            Curve::Others => {
                cr.set_source_rgba(INK.0, INK.1, INK.2, 0.12);
                cr.rectangle(pill.x, r.y, pill.width, r.height);
                let _ = cr.fill();
                (wave.map(|w| &w.others), ((1., 1., 1.), 0.38, 0.6))
            }
        };
        if let Some(levels) = levels {
            super::speech::curve(cr, pill, levels, model.rtl, (floor, lane.y_of(1.) - floor, 0.), color);
        }
    }
    let _ = cr.restore();
}

/// Every line, then the point and the level under the pointer.
pub(super) fn draw(cr: &cairo::Context, model: &V4TimelineModel, drag: Option<&LevelDrag>, pointer: Option<(f64, f64)>) {
    for lane in model.levels.iter().flatten() {
        let lane = drag.map(|d| &d.lane).filter(|d| d.target == lane.target).unwrap_or(lane);
        let aimed = match drag {
            Some(drag) => drag.lane.target == lane.target,
            None => pointer.is_some_and(|(x, y)| lane.contains(x, y)),
        };
        line(cr, lane, aimed);
        if let Some((x, _)) = pointer.filter(|(x, y)| aimed && !lane.on_speaker(*x, *y)) {
            let x = x.clamp(lane.rect.x, lane.rect.x + lane.rect.width);
            let level = lane.line.level_at(lane.sec_at_x(x));
            if !lane.line.muted {
                dot(cr, (x, lane.y_of(level)), 5.5);
            }
            label(cr, lane, x, &LevelLane::label(if lane.line.muted { 0. } else { level }));
        }
    }
}

fn line(cr: &cairo::Context, lane: &LevelLane, aimed: bool) {
    let _ = cr.save();
    cr.set_line_join(cairo::LineJoin::Round);
    for ((r, g, b, a), width) in [((INK.0, INK.1, INK.2, 0.45), 3.6), ((1., 1., 1., if aimed { 1. } else { 0.8 }), 1.8)] {
        for (x, y) in lane.path() {
            cr.line_to(x, y);
        }
        cr.set_source_rgba(r, g, b, a);
        cr.set_line_width(width);
        let _ = cr.stroke();
    }
    let _ = cr.restore();
    for key in lane.keys() {
        dot(cr, key, 3.5);
    }
    let Some((cx, cy, r)) = lane.speaker() else { return };
    cr.set_source_rgba(INK.0, INK.1, INK.2, 0.82);
    cr.arc(cx, cy, r, 0., TAU);
    let _ = cr.fill();
    if lane.line.muted {
        cr.set_source_rgb(0.99, 0.65, 0.65);
    } else {
        cr.set_source_rgb(0.92, 0.96, 0.98);
    }
    let u = r / 9.;
    cr.move_to(cx - 5. * u, cy - 1.6 * u);
    for (dx, dy) in [(-3., -1.6), (-0.4, -4.), (-0.4, 4.), (-3., 1.6), (-5., 1.6)] {
        cr.line_to(cx + dx * u, cy + dy * u);
    }
    cr.close_path();
    let _ = cr.fill();
    cr.set_line_width(1.3);
    if lane.line.muted {
        for side in [-1.7, 1.7] {
            cr.move_to(cx + 1.6 * u, cy - side * u);
            cr.line_to(cx + 5. * u, cy + side * u);
        }
    } else {
        for wave in [2.6, 5.] {
            cr.new_sub_path();
            cr.arc(cx + 0.2 * u, cy, wave * u, -0.8, 0.8);
        }
    }
    let _ = cr.stroke();
}

fn dot(cr: &cairo::Context, (x, y): (f64, f64), r: f64) {
    cr.new_path();
    cr.arc(x, y, r, 0., TAU);
    cr.set_source_rgb(1., 1., 1.);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(INK.0, INK.1, INK.2, 0.7);
    cr.set_line_width(1.2);
    let _ = cr.stroke();
}

/// Above the lane, so that neither the pointer nor the line hides it.
fn label(cr: &cairo::Context, lane: &LevelLane, x: f64, text: &str) {
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(11.);
    let width = cr.text_extents(text).map_or(40., |e| e.x_advance()) + 14.;
    let left = (x - width / 2.).clamp(lane.rect.x.min(x - 4.), (lane.rect.x + lane.rect.width - width).max(lane.rect.x));
    let top = lane.rect.y - 22.;
    super::rounded_rect_path(cr, left, top, width, 19., 6.);
    cr.set_source_rgba(0.13, 0.16, 0.21, 0.96);
    let _ = cr.fill();
    cr.set_source_rgb(1., 1., 1.);
    cr.move_to(left + 7., top + 13.5);
    let _ = cr.show_text(text);
    cr.new_path();
}
