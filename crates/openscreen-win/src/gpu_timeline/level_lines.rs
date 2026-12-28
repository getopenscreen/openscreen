//! Paints the level lines and the strip of a clip card. Their geometry and gestures are in the core.
use super::*;
use crate::ui_model::{level_pill, TimelinePillRect};
use openscreen_core::{
    level_lane::{LevelEdit, LevelHint, LevelLane, LevelSound, LevelSpot},
};

fn point((x, y): (f64, f64)) -> D2D_POINT_2F {
    D2D_POINT_2F { x: x as f32, y: y as f32 }
}

/// Where the curve of a lane stands, on a card or a pill.
pub(super) fn wave_rect(lane: &LevelLane, card: RectF) -> RectF {
    let (top, bottom) = (lane.y_of(1.) as f32, lane.y_of(0.) as f32);
    RectF { y: top, height: bottom - top, ..card }
}

/// Radius of a keyframe, and of the one under the pointer.
const RING: f64 = 4.;
const RING_HOT: f64 = 6.;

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
        let mut holes: Vec<(f64, f64)> = rings.iter().filter_map(|&(cx, cy, r)| {
            let middle = ((cx - ax) * dx + (cy - ay) * dy) / len2;
            let away2 = (ax + middle * dx - cx).powi(2) + (ay + middle * dy - cy).powi(2);
            let half = ((r * r - away2) / len2).max(0.).sqrt();
            let (start, end) = (middle - half, middle + half);
            (half > 0. && end > 0. && start < 1.).then_some((start, end))
        }).collect();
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

/// The lanes, on their cards while a clip is being moved.
pub(super) fn following(state: &EditorPilotState, layout: &EditorLayout, pills: &[TimelinePillRect]) -> Vec<LevelLane> {
    let of = |pills: &[TimelinePillRect], lane: &LevelLane| {
        pills.iter().find(|p| level_pill(&lane.target) == (&p.id, p.kind)).map(|p| p.rect)
    };
    let mut lanes = layout.levels.clone();
    // The one being changed is drawn as it will be, its curve included.
    if let Some(ActiveDrag::Level(drag)) = &state.active_drag {
        if let Some(lane) = lanes.iter_mut().find(|l| l.target == drag.lane.target) {
            *lane = drag.lane.clone();
        }
    }
    for lane in &mut lanes {
        if let (Some(from), Some(to)) = (of(&layout.pills, lane), of(pills, lane)) {
            lane.rect.x += f64::from(to.x - from.x);
            lane.rect.y += f64::from(to.y - from.y);
        }
    }
    lanes
}

impl ZeroCopyGpuPipeline {
    /// The curves of a card stand up, each in its lane, as tall as they are played.
    pub(super) unsafe fn draw_level_waves(
        &self,
        state: &EditorPilotState,
        levels: &[LevelLane],
        pill: &TimelinePillRect,
        radius: f32,
        output_gain: f32,
    ) -> Result<()> {
        let wave = state.clip_waves.get(&pill.id);
        for lane in levels.iter().filter(|l| level_pill(&l.target) == (&pill.id, pill.kind)) {
            let system = lane.sound == LevelSound::System;
            let (ink, area, line) = match lane.sound {
                LevelSound::System => (0xffffff, 0.38, 0.60),
                LevelSound::Added => (0x0b1220, 0.28, 0.62),
                _ => (0x0b1220, 0.16, 0.40),
            };
            if system {
                let shade = self.make_brush(RgbaColor::from_hex(0x0b1220, 0.12))?;
                self.fill_round(RectF { y: lane.rect.y as f32, height: lane.rect.height as f32, ..pill.rect }, radius, &shade);
            }
            let Some(wave) = wave else { continue };
            self.draw_catmull_rom_waveform(
                pill.rect,
                radius,
                wave_rect(lane, pill.rect),
                &lane.wave_span(
                    if system { &wave.others } else { &wave.levels },
                    wave.start_frac,
                    wave.end_frac,
                ),
                output_gain,
                &self.make_brush(RgbaColor::from_hex(ink, area))?,
                &self.make_brush(RgbaColor::from_hex(ink, line))?,
            );
        }
        Ok(())
    }

    /// The strip of a card: how long it is, the handle, the pencil and the trash.
    pub(super) unsafe fn draw_clip_strip(
        &self,
        state: &EditorPilotState,
        pill: &TimelinePillRect,
        ink: RgbaColor,
        danger: RgbaColor,
    ) -> Result<()> {
        let height = openscreen_core::level_lane::clip_grip(pill.rect.height.into()) as f32;
        self.draw_strip(RectF { height, ..pill.rect }, 12.)?;
        let (edit, trash) = (clip_edit_badge_rect(pill.rect), clip_delete_badge_rect(pill.rect));
        let end = edit.map_or(pill.rect.x + pill.rect.width, |r| r.x);
        let hovered = |r: RectF| state.active_drag.is_none() && state.hover_point.is_some_and(|(x, y)| r.contains(x, y));
        for (icon, rect, hot) in [(VectorIcon::Pencil, edit, ink), (VectorIcon::Trash2, trash, danger)] {
            let Some(r) = rect else { continue };
            if hovered(r) {
                self.fill_round(r, 5., &self.make_brush(RgbaColor::from_hex(0xffffff, 0.45))?);
            }
            let color = if hovered(r) { hot } else { ink };
            self.draw_vec_icon(icon, r.x + r.width / 2., r.y + r.height / 2., 12., color);
        }
        let label = RectF { x: pill.rect.x + 9., y: pill.rect.y, width: end - pill.rect.x - 13., height };
        let width = self.measure_text_width(
            &pill.label, 11., DWRITE_FONT_WEIGHT_SEMI_BOLD, FontFamilyKind::UiTabular, &state.locale,
        );
        if width <= label.width {
            self.draw_text(
                &pill.label,
                label,
                11.,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::UiTabular,
                TextAlignKind::Natural,
                if pill.is_synth_speech { RgbaColor::from_hex(0xf8fafc, 1.) } else { ink },
                &state.locale,
            )?;
        }
        let middle = pill.rect.x + pill.rect.width / 2.;
        if middle - 16. < label.x + width || middle + 16. > end {
            return Ok(());
        }
        let dots = self.make_brush(ink.with_alpha(0.65))?;
        for row in [-2., 2.] {
            for column in -2..=2 {
                let at = D2D_POINT_2F { x: middle + column as f32 * 5., y: pill.rect.y + height / 2. + row };
                self.d2d_context.FillEllipse(&D2D1_ELLIPSE { point: at, radiusX: 1.2, radiusY: 1.2 }, &dots);
            }
        }
        Ok(())
    }

    /// Only the top corners are round, like those of the card.
    unsafe fn draw_strip(&self, strip: RectF, radius: f32) -> Result<()> {
        let shade = self.make_brush(RgbaColor::from_hex(0x0b1220, 0.22))?;
        self.d2d_context.PushAxisAlignedClip(&d2d_rect(strip), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        self.fill_round(RectF { height: strip.height + radius * 2., ..strip }, radius, &shade);
        self.d2d_context.PopAxisAlignedClip();
        Ok(())
    }

    /// The lines and the icons of the card under the pointer, then the level it aims at.
    pub(super) unsafe fn draw_level_lines(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
        pills: &[TimelinePillRect],
        levels: &[LevelLane],
    ) -> Result<()> {
        if !layout.levels_live {
            return Ok(());
        }
        let drag = match &state.active_drag {
            Some(ActiveDrag::Level(drag)) => Some(drag),
            _ => None,
        };
        let pointer = state.hover_point
            .filter(|(x, y)| state.active_drag.is_none() && state.open_dropdown.is_none() && layout.track_viewport.contains(*x, *y))
            .map(|(x, y)| (f64::from(x), f64::from(y)));
        for lane in levels {
            let Some(pill) = pills.iter().find(|p| level_pill(&lane.target) == (&p.id, p.kind)) else { continue };
            let shown = state.levels_shown(pill);
            if let Some(part) = state.level_stretch.as_ref().and_then(|s| lane.stretch_rect(s)) {
                let (x, y, width, height) = (part.x as f32, part.y as f32, part.width as f32, part.height as f32);
                let tint = self.make_brush(RgbaColor::from_hex(0x6c55ff, 0.38))?;
                self.d2d_context.FillRectangle(&d2d_rect(RectF { x, y, width, height }), &tint);
                let side = self.make_brush(RgbaColor::from_hex(0xffffff, 0.6))?;
                for x in [x, x + width] {
                    self.d2d_context.FillRectangle(&d2d_rect(RectF { x: x - 0.75, y, width: 1.5, height }), &side);
                }
            }
            let on_it = pointer.filter(|(x, y)| lane.contains(*x, *y));
            let hint = match drag {
                Some(drag) => drag.hint().filter(|_| drag.lane.target == lane.target),
                None => on_it.and_then(|(x, y)| lane.hint(x, y)),
            };
            if shown {
                self.draw_level_line(lane, on_it.is_some() || hint.is_some(), hint.as_ref())?;
            }
            // A muted sound keeps its icon, or it would look like a silent one.
            if shown || lane.line.muted {
                self.draw_level_icon(lane)?;
            }
            let Some(LevelHint { x, label, .. }) = hint else { continue };
            if drag.is_none() && state.level_stretch.is_some() {
                // The bar of the selection is there.
                continue;
            }
            // Above the lane, so that neither the pointer nor the line hides it.
            let width = self.measure_text_width(
                &label, 12., DWRITE_FONT_WEIGHT_SEMI_BOLD, FontFamilyKind::UiTabular, &state.locale,
            ) + 14.;
            let (left, right) = (lane.rect.x as f32, (lane.rect.x + lane.rect.width) as f32 - width);
            let badge = RectF {
                x: (x as f32 - width / 2.).min(right).max(left),
                y: lane.rect.y as f32 - 22.,
                width,
                height: 20.,
            };
            self.fill_round(badge, 6., &self.make_brush(RgbaColor::from_hex(0x212936, 1.))?);
            self.draw_text(
                &label,
                badge,
                12.,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::UiTabular,
                TextAlignKind::Center,
                RgbaColor::from_hex(0xffffff, 1.),
                &state.locale,
            )?;
        }
        Ok(())
    }

    /// The bar above the selected part of a line, and the sentence beside the tools.
    pub(super) unsafe fn draw_level_overlays(&self, state: &EditorPilotState, layout: &EditorLayout, muted: RgbaColor) -> Result<()> {
        let bar = state.level_stretch_bar(layout);
        if let (Some(first), Some(last)) = (bar.first(), bar.last()) {
            let box_ = RectF { x: first.rect.x - 3., y: first.rect.y - 3., width: last.rect.x + last.rect.width - first.rect.x + 6., height: first.rect.height + 6. };
            self.fill_round(box_, 9., &self.make_brush(RgbaColor::from_hex(0x212936, 1.))?);
            self.stroke_round(box_, 9., &self.make_brush(RgbaColor::from_hex(0xffffff, 0.14))?, 1.);
        }
        for button in &bar {
            let r = button.rect;
            if button.enabled && state.hover_point.is_some_and(|(x, y)| r.contains(x, y)) {
                self.fill_round(r, 6., &self.make_brush(RgbaColor::from_hex(0xffffff, 0.12))?);
            }
            let ink = RgbaColor::from_hex(0xffffff, if button.enabled { 1. } else { 0.38 });
            let icon = if matches!(button.edit, LevelEdit::MuteStretch { .. }) { 20. } else { 0. };
            if icon > 0. {
                self.draw_vec_icon(VectorIcon::VolumeX, r.x + 17., r.y + r.height / 2., 14., ink);
            }
            self.draw_text(
                &button.label,
                RectF { x: r.x + icon, width: r.width - icon, ..r },
                12.,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                ink,
                &state.locale,
            )?;
        }
        let Some(help) = state.level_help(layout) else { return Ok(()) };
        // Beside the tools, or beside the transport when there is more room.
        let mut taken: Vec<RectF> = layout.timeline_tools.iter().map(|t| t.1).collect();
        taken.extend([layout.transport_play_btn, layout.transport_timecode_rect, layout.timeline_zoom_out_btn, layout.timeline_zoom_in_btn]);
        taken.sort_by(|a, b| a.x.total_cmp(&b.x));
        let gaps = taken.windows(2).map(|r| (r[0].x + r[0].width + 14., r[1].x - 14.));
        let Some((start, end)) = gaps.max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0))) else { return Ok(()) };
        let bar = layout.timeline_toolbar_rect;
        self.draw_text_wrapped_center(
            &help,
            RectF { x: start, width: end - start, ..bar },
            12.,
            DWRITE_FONT_WEIGHT_NORMAL,
            muted,
            &state.locale,
        )
    }

    unsafe fn draw_level_line(&self, lane: &LevelLane, hovered: bool, hint: Option<&LevelHint>) -> Result<()> {
        let hot = |(x, y): (f64, f64)| hint.is_some_and(|h| h.spot != LevelSpot::Line && (h.x - x).hypot(h.y - y) < 4.);
        let rings: Vec<_> = lane.rings(hovered).into_iter()
            .map(|(x, y)| (x, y, if hot((x, y)) { RING_HOT } else { RING }))
            .collect();
        let (alpha, width) = if hint.is_some() { (0.85, 1.9) } else { (0.6, 1.5) };
        let ink = self.make_brush(RgbaColor::from_hex(0xffffff, alpha))?;
        for [from, to] in outside(&lane.path(), &rings) {
            self.d2d_context.DrawLine(point(from), point(to), &ink, width, None);
        }
        for (x, y, r) in rings {
            let ring = D2D1_ELLIPSE { point: point((x, y)), radiusX: r as f32, radiusY: r as f32 };
            if r == RING_HOT {
                self.d2d_context.FillEllipse(&ring, &self.make_brush(RgbaColor::from_hex(0xffffff, 0.22))?);
            }
            let ink = self.make_brush(RgbaColor::from_hex(0xffffff, if r == RING_HOT { 0.95 } else { 0.72 }))?;
            self.d2d_context.DrawEllipse(&ring, &ink, 1.5, None);
        }
        Ok(())
    }

    unsafe fn draw_level_icon(&self, lane: &LevelLane) -> Result<()> {
        let Some((x, y, r)) = lane.speaker() else { return Ok(()) };
        let r = r as f32;
        let disc = self.make_brush(RgbaColor::from_hex(0x0b1220, 0.84))?;
        self.d2d_context.FillEllipse(&D2D1_ELLIPSE { point: point((x, y)), radiusX: r, radiusY: r }, &disc);
        let icon = match (lane.sound, lane.line.muted) {
            (LevelSound::Voice, false) => VectorIcon::Mic,
            (LevelSound::Voice, true) => VectorIcon::MicOff,
            (_, false) => VectorIcon::Volume2,
            (_, true) => VectorIcon::VolumeX,
        };
        let color = if lane.line.muted { 0xfca5a5 } else { 0xebf5fa };
        self.draw_vec_icon(icon, x as f32, y as f32, r * 1.28, RgbaColor::from_hex(color, 1.));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_line_leaves_the_inside_of_a_ring_open() {
        let parts = super::outside(&[(0., 5.), (20., 5.), (20., 5.), (40., 5.)], &[(0., 5., 4.), (20., 5., 6.)]);
        assert_eq!(parts, [[(4., 5.), (14., 5.)], [(26., 5.), (40., 5.)]]);
        assert_eq!(super::outside(&[(0., 0.), (10., 0.)], &[(5., 9., 4.)]), [[(0., 0.), (10., 0.)]]);
        // Distant rings aligned with an earlier segment must never draw backwards segments.
        let collinear = super::outside(
            &[(0., 34.), (105., 34.), (200., 48.), (607., 36.), (970., 34.)],
            &[(105., 34., 4.), (200., 48., 4.), (607., 36., 4.), (970., 34., 4.)],
        );
        assert_eq!(collinear.len(), 4, "{collinear:?}");
        assert!(collinear.iter().all(|[a, b]| a.0 < b.0), "{collinear:?}");
        assert_eq!(collinear[0], [(0., 34.), (101., 34.)]);
    }
}
