//! Paints the level lines, stretch selection bar, and clip top strip.
//! Their geometry and gestures are in the core (`openscreen_core::level_lane`).
use crate::i18n::LocaleCatalog;
use crate::icons::paint_lucide;
use crate::ui_state::{TimelinePill, TimelineTrackLane, V4TimelineModel};
use gtk4::{cairo, prelude::*};
use openscreen_app::lucide_data::VectorIcon;
use openscreen_core::{
    clip_wave::ClipWave,
    document::AxcutDocument,
    level_lane::{
        clip_grip, clip_lanes, track_lane, LevelDrag, LevelEdit, LevelHelp, LevelHint, LevelLane,
        LevelSound, LevelSpot, LevelStretch, LevelTarget, Rect,
    },
};
use std::{cell::RefCell, f64::consts::TAU, rc::Rc};

const INK: (f64, f64, f64) = (0.043, 0.071, 0.125);
/// Radius of a keyframe ring, and of the one under the pointer.
const RING: f64 = 4.;
const RING_HOT: f64 = 6.;

/// A button of the floating bar above the selected part of a level line.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct StretchButton {
    pub edit: LevelEdit,
    pub label: String,
    pub enabled: bool,
    pub rect: Rect,
}

pub(super) fn pill_of(target: &LevelTarget) -> (&str, TimelineTrackLane) {
    match target {
        LevelTarget::Clip { clip_id, .. } => (clip_id.as_str(), TimelineTrackLane::Clip),
        LevelTarget::Track { track_id } => (track_id.as_str(), TimelineTrackLane::AudioTrack),
    }
}

/// `left` and `width` are the part of the timeline on screen.
pub(super) fn lanes(
    doc: &AxcutDocument,
    model: &V4TimelineModel,
    (left, width): (f64, f64),
) -> Vec<LevelLane> {
    let others = |id: &str| model.waves.iter().any(|w| w.clip_id == id && !w.others.is_empty());
    model
        .pills
        .iter()
        .flat_map(|pill| {
            let (mut from, mut to) = (pill.x.max(left), (pill.x + pill.width).min(left + width));
            if to <= from {
                // Off screen, or not drawn yet: the whole card.
                (from, to) = (pill.x, pill.x + pill.width);
            }
            let rect = Rect { x: from, y: pill.y, width: to - from, height: pill.height };
            let along = |x: f64| (x - pill.x) / pill.width.max(1.);
            let part = if model.rtl {
                [1. - along(to), 1. - along(from)]
            } else {
                [along(from), along(to)]
            };
            let lanes = match pill.lane {
                TimelineTrackLane::Clip => {
                    clip_lanes(doc, &pill.id, rect, others(&pill.id), model.rtl)
                }
                TimelineTrackLane::AudioTrack => {
                    track_lane(doc, &pill.id, rect, model.rtl).into_iter().collect()
                }
                _ => Vec::new(),
            };
            lanes.into_iter().map(move |l| l.showing(part)).collect::<Vec<_>>()
        })
        .collect()
}

pub(super) fn lane_at(model: &V4TimelineModel, x: f64, y: f64) -> Option<&LevelLane> {
    model.levels.iter().find(|l| l.contains(x, y))
}

pub(super) fn cursor(spot: LevelSpot) -> &'static str {
    match spot {
        LevelSpot::Speaker => "pointer",
        LevelSpot::Line | LevelSpot::End => "ns-resize",
        LevelSpot::Key => "move",
        LevelSpot::Side => "ew-resize",
        LevelSpot::Add => "crosshair",
    }
}

/// What a level line changes, as the tooltips, menu title, and Audio tab call it.
pub(super) fn level_name(
    doc: &AxcutDocument,
    lane: &LevelLane,
    catalog: &LocaleCatalog,
) -> String {
    match (lane.sound, &lane.target) {
        (LevelSound::Added, LevelTarget::Track { track_id }) => doc
            .audio_tracks
            .iter()
            .find(|t| &t.id == track_id)
            .map(|t| t.label.trim())
            .filter(|l| !l.is_empty())
            .unwrap_or("Audio")
            .to_owned(),
        (LevelSound::Voice, _) => catalog.t_or("settings.audio.voice", "Voice"),
        (LevelSound::System, _) => catalog.t_or("settings.audio.systemSound", "System sound"),
        _ => catalog.t_or("settings.audio.clipSound", "Clip sound"),
    }
}

/// Whether the lines and the icons of a card show: only under the pointer, during a
/// gesture on it, while its curve menu is open, or while a part of it is selected.
pub(super) fn levels_shown(
    pill: &TimelinePill,
    drag: Option<&LevelDrag>,
    stretch: Option<&LevelStretch>,
    menu_target: Option<&LevelTarget>,
    pointer: Option<(f64, f64)>,
) -> bool {
    let on = |target: &LevelTarget| pill_of(target) == (pill.id.as_str(), pill.lane);
    if let Some(drag) = drag {
        return on(&drag.lane.target);
    }
    if let Some(target) = menu_target {
        return on(target);
    }
    stretch.is_some_and(|s| on(&s.target))
        || pointer.is_some_and(|(x, y)| {
            x >= pill.x
                && x <= pill.x + pill.width
                && y >= pill.y
                && y <= pill.y + pill.height
        })
}

/// The bar above the selected part of a line.
pub(super) fn stretch_bar(
    model: &V4TimelineModel,
    stretch: Option<&LevelStretch>,
    view: (f64, f64),
    drag_active: bool,
    menu_open: bool,
    catalog: &LocaleCatalog,
) -> Vec<StretchButton> {
    if drag_active || menu_open {
        return Vec::new();
    }
    let Some(stretch) = stretch else { return Vec::new() };
    let Some((lane, part)) = model
        .levels
        .iter()
        .find_map(|lane| Some((lane, lane.stretch_rect(stretch)?)))
    else {
        return Vec::new();
    };
    let secs = stretch.secs;
    let mut buttons: Vec<_> = [
        (LevelEdit::MuteStretch { secs }, "mute", "Mute", true),
        (LevelEdit::LowerStretch { secs }, "lower", "Lower", true),
        (
            LevelEdit::RestoreStretch { secs },
            "restore",
            "Restore",
            lane.stretch_changed(stretch),
        ),
    ]
    .into_iter()
    .map(|(edit, key, fallback, enabled)| {
        let label = catalog.t_or(&format!("timeline.volume.{key}"), fallback);
        let units: f64 = label
            .chars()
            .map(|c| if c > '\u{2e80}' { 13.0 } else { 7.2 })
            .sum();
        let icon = if matches!(edit, LevelEdit::MuteStretch { .. }) {
            20.0
        } else {
            0.0
        };
        StretchButton {
            edit,
            label,
            enabled,
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: units + 20.0 + icon,
                height: 26.0,
            },
        }
    })
    .collect();
    let total_w: f64 = buttons.iter().map(|b| b.rect.width).sum();
    let (view_x, view_w) = if view.1 > 1.0 {
        view
    } else {
        (0.0, (part.x + part.width + 100.0).max(total_w + 16.0))
    };
    let middle = part.x + part.width / 2.0;
    let mut x = (middle - total_w / 2.0)
        .min(view_x + view_w - total_w - 4.0)
        .max(view_x + 4.0);
    let y = (lane.rect.y - 36.0).max(4.0);
    for button in &mut buttons {
        button.rect.x = x;
        button.rect.y = y;
        x += button.rect.width;
    }
    buttons
}

/// The sentence beside the timeline tools: what the pointer can do here.
pub(super) fn help(
    doc: &AxcutDocument,
    model: &V4TimelineModel,
    drag: Option<&LevelDrag>,
    stretch: Option<&LevelStretch>,
    pointer: Option<(f64, f64)>,
    menu_open: bool,
    catalog: &LocaleCatalog,
) -> Option<String> {
    if menu_open {
        return None;
    }
    let (help_kind, lane) = if let Some(drag) = drag {
        (drag.help(), Some(&drag.lane))
    } else {
        let (px, py) = pointer?;
        let lane = lane_at(model, px, py);
        let on_curve = lane.and_then(|l| l.help(stretch, px, py));
        let on_card = || {
            model.pills.iter().any(|p| {
                matches!(p.lane, TimelineTrackLane::Clip | TimelineTrackLane::AudioTrack)
                    && px >= p.x
                    && px <= p.x + p.width
                    && py >= p.y
                    && py <= p.y + p.height
            })
        };
        (on_curve.or_else(|| on_card().then_some(LevelHelp::Move))?, lane)
    };
    let fallback = match help_kind {
        LevelHelp::Line => "{{name}}: drag to raise or lower the level",
        LevelHelp::Stretch => "Drag the line inside the selection to change only that part",
        LevelHelp::Point => "Drag to move the point, right-click to delete it",
        LevelHelp::Add => "Drag to select a part to mute, click to add a point",
        LevelHelp::Release => "Release to mute or lower this part",
        LevelHelp::Side => "Drag to adjust the selection",
        LevelHelp::Mute => "{{name}}: click to mute",
        LevelHelp::Unmute => "{{name}}: click to unmute",
        LevelHelp::Muted => "Click the icon to unmute",
        LevelHelp::Cancel => "Esc to cancel",
        LevelHelp::Move => "Drag to move",
    };
    let name = lane.map(|l| level_name(doc, l, catalog)).unwrap_or_default();
    Some(
        catalog
            .t_or(&format!("timeline.volume.help.{}", help_kind.key()), fallback)
            .replace("{{name}}", &name),
    )
}

/// The menu of a curve, titled so that it is never taken for the menu of the clip.
/// False when the menu of the clip should open.
#[allow(clippy::too_many_arguments)]
pub(super) fn menu(
    area: &gtk4::DrawingArea,
    lane: LevelLane,
    (x, y): (f64, f64),
    doc: &Rc<RefCell<AxcutDocument>>,
    stretch_slot: &Rc<RefCell<Option<LevelStretch>>>,
    menu_target: &Rc<RefCell<Option<LevelTarget>>>,
    edit: &Rc<dyn Fn(super::TimelineEdit)>,
) -> bool {
    let entries = lane.menu(x, y);
    if entries.is_empty() {
        return false;
    }
    stretch_slot.replace(None);
    menu_target.replace(Some(lane.target.clone()));
    area.queue_draw();

    let catalog = super::catalog();
    let menu = gtk4::Popover::new();
    crate::theme::set_default_cursor(&menu);
    menu.set_parent(area);
    menu.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    let buttons = gtk4::Box::new(gtk4::Orientation::Vertical, 4);

    let title_text = catalog
        .t_or("timeline.volume.title", "Volume, {{name}}")
        .replace("{{name}}", &level_name(&doc.borrow(), &lane, &catalog));
    let heading = gtk4::Label::new(Some(&title_text));
    heading.add_css_class("caption");
    heading.add_css_class("openscreen-muted");
    heading.set_xalign(0.0);
    heading.set_margin_start(8);
    heading.set_margin_end(8);
    heading.set_margin_top(4);
    heading.set_margin_bottom(2);
    buttons.append(&heading);
    buttons.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    for entry in entries {
        let (key, fallback) = match entry {
            LevelEdit::SelectStretch { .. } => ("selectStretch", "Select a part to mute"),
            LevelEdit::AddPoint { .. } => ("addPoint", "Add a volume point here"),
            LevelEdit::RemovePoint { .. } => ("deletePoint", "Delete this volume point"),
            LevelEdit::RemoveAllPoints => ("clearPoints", "Delete all volume points"),
            LevelEdit::MuteStretch { .. }
            | LevelEdit::LowerStretch { .. }
            | LevelEdit::RestoreStretch { .. } => continue,
        };
        let button = gtk4::Button::with_label(
            &catalog.t_or(&format!("timeline.volume.{key}"), fallback),
        );
        button.add_css_class("flat");
        super::set_interactive_cursor(&button);
        let (lane, doc, edit, stretch_slot, area_ref, weak) = (
            lane.clone(),
            Rc::clone(doc),
            Rc::clone(edit),
            Rc::clone(stretch_slot),
            area.clone(),
            menu.downgrade(),
        );
        button.connect_clicked(move |_| {
            if let Some(menu) = weak.upgrade() {
                menu.popdown();
            }
            if let LevelEdit::SelectStretch { secs } = entry {
                stretch_slot.replace(Some(LevelStretch {
                    target: lane.target.clone(),
                    secs,
                }));
                area_ref.queue_draw();
            } else {
                let command = lane.clone().edited(entry).command(&doc.borrow());
                edit(super::TimelineEdit::Command(Box::new(command)));
            }
        });
        buttons.append(&button);
    }
    menu.set_child(Some(&buttons));
    let menu_target_c = Rc::clone(menu_target);
    let area_c = area.clone();
    menu.connect_closed(move |menu| {
        menu_target_c.replace(None);
        menu.unparent();
        area_c.queue_draw();
    });
    menu.popup();
    true
}

/// The line, without what falls inside the rings.
fn outside(path: &[(f64, f64)], rings: &[(f64, f64, f64)]) -> Vec<[(f64, f64); 2]> {
    let mut out = Vec::new();
    for ends in path.windows(2) {
        let ((ax, ay), (bx, by)) = (ends[0], ends[1]);
        let (dx, dy) = (bx - ax, by - ay);
        let len2 = dx * dx + dy * dy;
        if len2 < 1e-9 {
            continue;
        }
        let mut holes: Vec<(f64, f64)> = rings
            .iter()
            .filter_map(|&(cx, cy, r)| {
                let middle = ((cx - ax) * dx + (cy - ay) * dy) / len2;
                let away2 = (ax + middle * dx - cx).powi(2) + (ay + middle * dy - cy).powi(2);
                let half = ((r * r - away2) / len2).max(0.).sqrt();
                let (start, end) = (middle - half, middle + half);
                (half > 0. && end > 0. && start < 1.).then_some((start, end))
            })
            .collect();
        holes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let at = |t: f64| (ax + t * dx, ay + t * dy);
        let mut from = 0.;
        for (start, end) in holes {
            if from >= 1. {
                break;
            }
            if start > from {
                out.push([at(from), at(start.min(1.))]);
            }
            from = end.max(from);
        }
        if from < 1. {
            out.push([at(from), at(1.)]);
        }
    }
    out
}

/// The curves of a card stand up, each in its lane, as tall as they are played.
pub(super) fn waves(
    cr: &cairo::Context,
    pill: &TimelinePill,
    wave: Option<&ClipWave>,
    model: &V4TimelineModel,
    drag: Option<&LevelDrag>,
) {
    let _ = cr.save();
    super::rounded_rect_path(
        cr,
        pill.x,
        pill.y,
        pill.width,
        pill.height,
        super::pill_corner_radius(pill.lane, pill.width, pill.height),
    );
    cr.clip();
    for lane in model
        .levels
        .iter()
        .filter(|l| pill_of(&l.target) == (pill.id.as_str(), pill.lane))
    {
        let lane = drag
            .map(|d| &d.lane)
            .filter(|d| d.target == lane.target)
            .unwrap_or(lane);
        let system = lane.sound == LevelSound::System;
        let (r, floor) = (lane.rect, lane.y_of(0.));
        let color = if system {
            cr.set_source_rgba(INK.0, INK.1, INK.2, 0.12);
            cr.rectangle(pill.x, r.y, pill.width, r.height);
            let _ = cr.fill();
            ((1., 1., 1.), 0.38, 0.60)
        } else if lane.sound == LevelSound::Added {
            (INK, 0.28, 0.62)
        } else {
            (INK, 0.16, 0.40)
        };
        let Some(wave) = wave else { continue };
        let peaks = if system { &wave.others } else { &wave.levels };
        if peaks.is_empty() {
            continue;
        }
        let [edge_from, edge_to] = lane.edges;
        let edge_span = (edge_to - edge_from).max(1e-9);
        let sf = f64::from(wave.start_frac).clamp(0.0, 1.0);
        let ef = f64::from(wave.end_frac).clamp(sf, 1.0);
        let wave_from = edge_from + sf * edge_span;
        let wave_to = (edge_from + ef * edge_span).max(wave_from + 1e-9);
        let draw_from = wave_from.max(lane.seen[0]);
        let draw_to = wave_to.min(lane.seen[1]);
        if draw_to <= draw_from {
            continue;
        }
        let scaled = lane.wave_span(peaks, wave.start_frac, wave.end_frac);
        let x0 = lane.x_of(draw_from);
        let x1 = lane.x_of(draw_to);
        let (draw_x, draw_w) = (x0.min(x1), (x1 - x0).abs());
        super::speech::curve(
            cr,
            (draw_x, draw_w),
            &scaled,
            (floor, lane.y_of(1.) - floor),
            color,
        );
    }
    let _ = cr.restore();
}

/// The strip on top of a clip card: its duration, the handle dots, the pencil and the trash.
pub(super) fn draw_clip_strip(
    cr: &cairo::Context,
    pill: &TimelinePill,
    pointer: Option<(f64, f64)>,
    drag_active: bool,
) {
    let height = clip_grip(pill.height);
    let radius = super::pill_corner_radius(pill.lane, pill.width, pill.height);

    // Top-rounded translucent dark strip.
    let _ = cr.save();
    cr.rectangle(pill.x, pill.y, pill.width, height);
    cr.clip();
    super::rounded_rect_path(cr, pill.x, pill.y, pill.width, height + radius * 2., radius);
    cr.set_source_rgba(INK.0, INK.1, INK.2, 0.22);
    let _ = cr.fill();
    let _ = cr.restore();

    let edit_rect = super::clip_pencil_badge_rect(pill);
    let trash_rect = super::clip_trash_badge_rect(pill);
    let end = edit_rect.map_or(pill.x + pill.width, |r| r.0);
    let hovered = |r: (f64, f64, f64, f64)| {
        !drag_active
            && pointer.is_some_and(|(x, y)| x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3)
    };

    for (icon, rect, hot) in [
        (VectorIcon::Pencil, edit_rect, "#0b1220"),
        (VectorIcon::Trash2, trash_rect, "#dc2626"),
    ] {
        let Some(r) = rect else { continue };
        if hovered(r) {
            super::rounded_rect_path(cr, r.0, r.1, r.2, r.3, 5.);
            cr.set_source_rgba(1., 1., 1., 0.45);
            let _ = cr.fill();
        }
        let color = if hovered(r) { hot } else { "#0b1220" };
        paint_lucide(cr, icon, r.0 + r.2 * 0.5, r.1 + r.3 * 0.5, 12., color);
    }

    // Duration label on left of strip.
    let label_x = pill.x + 9.;
    let label_room = (end - pill.x - 13.).max(0.);
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(11.);
    let text_w = cr.text_extents(&pill.label).map_or(0., |e| e.x_advance());
    if text_w <= label_room && label_room > 4. {
        if pill.inserted {
            cr.set_source_rgba(0.97, 0.98, 0.99, 1.0);
        } else {
            cr.set_source_rgba(INK.0, INK.1, INK.2, 0.92);
        }
        cr.move_to(label_x, pill.y + height * 0.5 + 3.8);
        let _ = cr.show_text(&pill.label);
    }

    // Drag handle dots in center of strip when there is room.
    let middle = pill.x + pill.width / 2.;
    if middle - 16. >= label_x + text_w && middle + 16. <= end {
        cr.set_source_rgba(INK.0, INK.1, INK.2, 0.65);
        for row in [-2., 2.] {
            for column in -2..=2 {
                cr.arc(
                    middle + f64::from(column) * 5.,
                    pill.y + height / 2. + row,
                    1.2,
                    0.,
                    TAU,
                );
                let _ = cr.fill();
            }
        }
    }
}

/// The lines and icons of the card under the pointer, the selected stretch and its bar,
/// and the level readout under the pointer.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    cr: &cairo::Context,
    model: &V4TimelineModel,
    drag: Option<&LevelDrag>,
    stretch: Option<&LevelStretch>,
    menu_target: Option<&LevelTarget>,
    pointer: Option<(f64, f64)>,
    view: (f64, f64),
    catalog: &LocaleCatalog,
) {
    let active_pointer = pointer.filter(|_| drag.is_none() && menu_target.is_none());

    for lane in &model.levels {
        let Some(pill) = model
            .pills
            .iter()
            .find(|p| pill_of(&lane.target) == (p.id.as_str(), p.lane))
        else {
            continue;
        };
        let lane = drag
            .map(|d| &d.lane)
            .filter(|d| d.target == lane.target)
            .unwrap_or(lane);
        let shown = levels_shown(pill, drag, stretch, menu_target, pointer);

        // Selected stretch highlight.
        if let Some(part) = stretch.and_then(|s| lane.stretch_rect(s)) {
            cr.set_source_rgba(0.424, 0.333, 1.0, 0.38);
            cr.rectangle(part.x, part.y, part.width, part.height);
            let _ = cr.fill();
            cr.set_source_rgba(1., 1., 1., 0.6);
            for sx in [part.x, part.x + part.width] {
                cr.rectangle(sx - 0.75, part.y, 1.5, part.height);
                let _ = cr.fill();
            }
        }

        let on_it = active_pointer.filter(|&(x, y)| lane.contains(x, y));
        let hint = match drag {
            Some(drag) => drag.hint().filter(|_| drag.lane.target == lane.target),
            None => on_it.and_then(|(x, y)| lane.hint(x, y)),
        };

        if shown {
            line(cr, lane, on_it.is_some() || hint.is_some(), hint.as_ref());
        }
        // A muted sound keeps its icon, or it would look like a silent one.
        if shown || lane.line.muted {
            icon(cr, lane);
        } else if pill.lane == TimelineTrackLane::AudioTrack && pill.width >= 34.0 {
            paint_lucide(cr, VectorIcon::Music, pill.x + 15., (lane.rect.y + pill.y + pill.height) * 0.5, 12., "#0b1220");
        }
        // While a part is selected, its bar is there instead.
        if let Some(LevelHint { x, label: text, .. }) = hint.filter(|_| drag.is_some() || stretch.is_none()) {
            readout(cr, lane, x, &text);
        }
    }

    // Floating stretch action bar (Mute / Lower / Restore).
    let bar = stretch_bar(model, stretch, view, drag.is_some(), menu_target.is_some(), catalog);
    if let (Some(first), Some(last)) = (bar.first(), bar.last()) {
        let bx = first.rect.x - 3.;
        let by = first.rect.y - 3.;
        let bw = last.rect.x + last.rect.width - first.rect.x + 6.;
        let bh = first.rect.height + 6.;
        super::rounded_rect_path(cr, bx, by, bw, bh, 9.);
        cr.set_source_rgba(0.129, 0.161, 0.212, 1.0);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(1., 1., 1., 0.14);
        cr.set_line_width(1.);
        let _ = cr.stroke();
    }
    for button in &bar {
        let r = button.rect;
        if button.enabled
            && active_pointer.is_some_and(|(x, y)| {
                x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height
            })
        {
            super::rounded_rect_path(cr, r.x, r.y, r.width, r.height, 6.);
            cr.set_source_rgba(1., 1., 1., 0.12);
            let _ = cr.fill();
        }
        let alpha = if button.enabled { 1. } else { 0.38 };
        let icon_pad = if matches!(button.edit, LevelEdit::MuteStretch { .. }) {
            paint_lucide(cr, VectorIcon::VolumeX, r.x + 17., r.y + r.height / 2., 14., "#ffffff");
            20.
        } else {
            0.
        };
        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(12.);
        cr.set_source_rgba(1., 1., 1., alpha);
        if let Ok(ext) = cr.text_extents(&button.label) {
            let tx = r.x + icon_pad + ((r.width - icon_pad) - ext.x_advance()) * 0.5;
            let ty = r.y + r.height * 0.5 + ext.height() * 0.36;
            cr.move_to(tx, ty);
            let _ = cr.show_text(&button.label);
        }
    }
}

fn line(cr: &cairo::Context, lane: &LevelLane, hovered: bool, hint: Option<&LevelHint>) {
    let hot = |(x, y): (f64, f64)| {
        hint.is_some_and(|h| h.spot != LevelSpot::Line && (h.x - x).hypot(h.y - y) < 4.)
    };
    let rings: Vec<_> = lane
        .rings(hovered)
        .into_iter()
        .map(|(x, y)| (x, y, if hot((x, y)) { RING_HOT } else { RING }))
        .collect();
    let (alpha, width) = if hint.is_some() { (0.85, 1.9) } else { (0.6, 1.5) };
    let _ = cr.save();
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_source_rgba(1., 1., 1., alpha);
    cr.set_line_width(width);
    for [from, to] in outside(&lane.path(), &rings) {
        cr.move_to(from.0, from.1);
        cr.line_to(to.0, to.1);
    }
    let _ = cr.stroke();
    for (x, y, r) in rings {
        let is_hot = (r - RING_HOT).abs() < 0.1;
        cr.new_path();
        cr.arc(x, y, r, 0., TAU);
        if is_hot {
            cr.set_source_rgba(1., 1., 1., 0.22);
            let _ = cr.fill_preserve();
        }
        cr.set_source_rgba(1., 1., 1., if is_hot { 0.95 } else { 0.72 });
        cr.set_line_width(1.5);
        let _ = cr.stroke();
    }
    let _ = cr.restore();
}

fn icon(cr: &cairo::Context, lane: &LevelLane) {
    let Some((cx, cy, r)) = lane.speaker() else { return };
    cr.new_path();
    cr.arc(cx, cy, r, 0., TAU);
    cr.set_source_rgba(INK.0, INK.1, INK.2, 0.84);
    let _ = cr.fill();
    let icon = match (lane.sound, lane.line.muted) {
        (LevelSound::Voice, false) => VectorIcon::Mic,
        (LevelSound::Voice, true) => VectorIcon::MicOff,
        (_, false) => VectorIcon::Volume2,
        (_, true) => VectorIcon::VolumeX,
    };
    paint_lucide(cr, icon, cx, cy, r * 1.28, if lane.line.muted { "#fca5a5" } else { "#ebf5fa" });
}

/// Above the lane, so that neither the pointer nor the line hides it.
fn readout(cr: &cairo::Context, lane: &LevelLane, x: f64, text: &str) {
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(12.);
    let width = cr.text_extents(text).map_or(44., |e| e.x_advance()) + 14.;
    let left = (x - width / 2.)
        .min((lane.rect.x + lane.rect.width - width).max(lane.rect.x))
        .max(lane.rect.x.min(x - 4.));
    let top = (lane.rect.y - 22.).max(2.);
    super::rounded_rect_path(cr, left, top, width, 20., 6.);
    cr.set_source_rgba(0.129, 0.161, 0.212, 1.0);
    let _ = cr.fill();
    cr.set_source_rgb(1., 1., 1.);
    cr.move_to(left + 7., top + 14.);
    let _ = cr.show_text(text);
    cr.new_path();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::timeline::fit_lanes;
    use openscreen_core::document::{create_empty_document, AxcutClip, RegionOrigin};

    #[test]
    fn the_line_leaves_the_inside_of_a_ring_open() {
        let parts = super::outside(
            &[(0., 5.), (20., 5.), (20., 5.), (40., 5.)],
            &[(0., 5., 4.), (20., 5., 6.)],
        );
        assert_eq!(parts, [[(4., 5.), (14., 5.)], [(26., 5.), (40., 5.)]]);
        assert_eq!(
            super::outside(&[(0., 0.), (10., 0.)], &[(5., 9., 4.)]),
            [[(0., 0.), (10., 0.)]]
        );
        let collinear = super::outside(
            &[(0., 34.), (105., 34.), (200., 48.), (607., 36.), (970., 34.)],
            &[(105., 34., 4.), (200., 48., 4.), (607., 36., 4.), (970., 34., 4.)],
        );
        assert_eq!(collinear.len(), 4, "{collinear:?}");
        assert!(collinear.iter().all(|[a, b]| a.0 < b.0), "{collinear:?}");
        assert_eq!(collinear[0], [(0., 34.), (101., 34.)]);
    }

    #[test]
    fn every_sound_has_a_level_line_with_hover_visibility_stretch_bar_and_help() {
        let mut doc = create_empty_document("vol_test", "Vol", "2026-01-01T00:00:00Z");
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "test".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.audio_tracks.push(
            serde_json::from_value(serde_json::json!({
                "id": "m1",
                "assetId": "a1",
                "startMs": 0.0,
                "endMs": 6000.0,
                "label": "Music"
            }))
            .unwrap(),
        );
        let mut model = V4TimelineModel::build(&doc, 0.0, 1000.0, false, 1.0);
        fit_lanes(&mut model, 260.0);
        model.levels = lanes(&doc, &model, (0.0, 1000.0));
        assert_eq!(model.levels.len(), 2);

        let catalog = LocaleCatalog::load_default("en");
        for lane in &model.levels {
            let (id, kind) = pill_of(&lane.target);
            let pill = model
                .pills
                .iter()
                .find(|p| p.id == id && p.lane == kind)
                .expect("pill for lane");
            let x = lane.rect.x + lane.rect.width * 0.5;
            let beside = lane.rect.y + 3.0;
            let on_line = lane.y_of(0.5);
            let strip_y = pill.y + 2.0;

            assert!(!levels_shown(pill, None, None, None, Some((1.0, 1.0))));
            assert!(levels_shown(pill, None, None, None, Some((x, strip_y))));
            assert_eq!(
                help(&doc, &model, None, None, Some((x, strip_y)), false, &catalog).as_deref(),
                Some("Drag to move")
            );
            assert_eq!(cursor(lane.spot(x, beside).unwrap()), "crosshair");
            assert_eq!(cursor(lane.spot(x, on_line).unwrap()), "ns-resize");
        }

        // Dragging beside a line selects a stretch and builds Mute / Lower / Restore above it.
        let lane = model.levels[0].clone();
        let (from, to, y) = (
            lane.rect.x + lane.rect.width * 0.3,
            lane.rect.x + lane.rect.width * 0.6,
            lane.rect.y + 3.0,
        );
        let mut drag = LevelDrag::press(lane.clone(), None, from, y).unwrap();
        drag.moved(to, y);
        let stretch = drag.stretch.clone().expect("stretch selected");
        let bar = stretch_bar(&model, Some(&stretch), (0.0, 1000.0), false, false, &catalog);
        assert_eq!(bar.len(), 3);
        assert_eq!(
            bar.iter().map(|b| b.enabled).collect::<Vec<_>>(),
            vec![true, true, false]
        );
        assert!(bar.iter().all(|b| b.rect.y + b.rect.height < lane.rect.y));
        assert!(matches!(bar[0].edit, LevelEdit::MuteStretch { .. }));
        assert!(matches!(bar[1].edit, LevelEdit::LowerStretch { .. }));
        assert!(matches!(bar[2].edit, LevelEdit::RestoreStretch { .. }));
    }
}
