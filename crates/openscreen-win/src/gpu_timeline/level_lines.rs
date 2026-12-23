//! Volume mode: paints the level lines. Their geometry and gestures are in the core.
use super::*;
use crate::ui_model::TimelinePillRect;
use openscreen_core::{
    clip_sound::Curve,
    level_lane::{LevelLane, LevelTarget},
};

fn point((x, y): (f64, f64)) -> D2D_POINT_2F {
    D2D_POINT_2F { x: x as f32, y: y as f32 }
}

/// The part of a curve that covers what is on screen.
fn seen<'a>(curve: &'a [f32], lane: &LevelLane) -> &'a [f32] {
    let last = curve.len().saturating_sub(1) as f64;
    let at = |sec: f64| (sec - lane.edges[0]) / (lane.edges[1] - lane.edges[0]).max(1e-9) * last;
    let from = at(lane.seen[0]).floor().clamp(0., last) as usize;
    let to = at(lane.seen[1]).ceil().clamp(0., last) as usize;
    curve.get(from..=to).unwrap_or_default()
}

impl ZeroCopyGpuPipeline {
    /// Both curves of a card stand up in volume mode, so that up is louder on each.
    pub(super) unsafe fn draw_level_waves(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
        pill: &TimelinePillRect,
        radius: f32,
        output_gain: f32,
    ) -> Result<()> {
        let wave = state.clip_waves.get(&pill.id);
        for lane in &layout.levels {
            let LevelTarget::Clip { clip_id, curve } = &lane.target else { continue };
            if clip_id != &pill.id {
                continue;
            }
            let (top, bottom) = (lane.y_of(1.) as f32, lane.y_of(0.) as f32);
            let (ink, area, line) = match curve {
                Curve::Voice => (0x0b1220, 0.16, 0.40),
                Curve::Others => {
                    let shade = self.make_brush(RgbaColor::from_hex(0x0b1220, 0.12))?;
                    let r = lane.rect;
                    self.fill_round(
                        RectF { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 },
                        radius,
                        &shade,
                    );
                    (0xffffff, 0.38, 0.60)
                }
            };
            let Some(wave) = wave else { continue };
            let levels = if *curve == Curve::Voice { &wave.levels } else { &wave.others };
            self.draw_catmull_rom_waveform(
                pill.rect,
                radius,
                RectF { y: top, height: bottom - top, ..pill.rect },
                seen(levels, lane),
                output_gain,
                false,
                &self.make_brush(RgbaColor::from_hex(ink, area))?,
                &self.make_brush(RgbaColor::from_hex(ink, line))?,
            );
        }
        Ok(())
    }

    /// Every line, then the point and the level under the pointer.
    pub(super) unsafe fn draw_level_lines(&self, state: &EditorPilotState, layout: &EditorLayout) -> Result<()> {
        let drag = match &state.active_drag {
            Some(ActiveDrag::Level(drag)) => Some(drag),
            _ => None,
        };
        let pointer = state.hover_point.map(|(x, y)| (f64::from(x), f64::from(y)));
        for lane in &layout.levels {
            let lane = drag.map(|d| &d.lane).filter(|d| d.target == lane.target).unwrap_or(lane);
            let aimed = match drag {
                Some(drag) => drag.lane.target == lane.target,
                None => pointer.is_some_and(|(x, y)| lane.contains(x, y)),
            };
            self.draw_level_line(lane, aimed)?;
            let Some((x, _)) = pointer.filter(|(x, y)| aimed && !lane.on_speaker(*x, *y)) else { continue };
            let x = x.clamp(lane.rect.x, lane.rect.x + lane.rect.width);
            let level = lane.line.level_at(lane.sec_at_x(x));
            if !lane.line.muted {
                self.draw_level_dot((x, lane.y_of(level)), 5.5)?;
            }
            let label = LevelLane::label(if lane.line.muted { 0. } else { level });
            // Above the lane, so that neither the pointer nor the line hides it.
            let width = self.measure_text_width(
                &label, 11., DWRITE_FONT_WEIGHT_BOLD, FontFamilyKind::UiTabular, &state.locale,
            ) + 14.;
            let (left, right) = (lane.rect.x as f32, (lane.rect.x + lane.rect.width) as f32 - width);
            let badge = RectF {
                x: (x as f32 - width / 2.).min(right).max(left),
                y: lane.rect.y as f32 - 22.,
                width,
                height: 19.,
            };
            self.fill_round(badge, 6., &self.make_brush(RgbaColor::from_hex(0x212936, 0.96))?);
            self.draw_text(
                &label,
                badge,
                11.,
                DWRITE_FONT_WEIGHT_BOLD,
                FontFamilyKind::UiTabular,
                TextAlignKind::Center,
                RgbaColor::from_hex(0xffffff, 1.),
                &state.locale,
            )?;
        }
        Ok(())
    }

    unsafe fn draw_level_line(&self, lane: &LevelLane, aimed: bool) -> Result<()> {
        let path = lane.path();
        for (color, alpha, width) in [(0x0b1220, 0.45, 3.6), (0xffffff, if aimed { 1. } else { 0.8 }, 1.8)] {
            let brush = self.make_brush(RgbaColor::from_hex(color, alpha))?;
            for ends in path.windows(2) {
                self.d2d_context.DrawLine(point(ends[0]), point(ends[1]), &brush, width, None);
            }
        }
        for key in lane.keys() {
            self.draw_level_dot(key, 3.5)?;
        }
        if let Some((x, y, r)) = lane.speaker() {
            let r = r as f32;
            let disc = self.make_brush(RgbaColor::from_hex(0x0b1220, 0.82))?;
            self.d2d_context.FillEllipse(&D2D1_ELLIPSE { point: point((x, y)), radiusX: r, radiusY: r }, &disc);
            let (icon, color) = if lane.line.muted {
                (VectorIcon::VolumeX, 0xfca5a5)
            } else {
                (VectorIcon::Volume2, 0xebf5fa)
            };
            self.draw_vec_icon(icon, x as f32, y as f32, r * 1.25, RgbaColor::from_hex(color, 1.));
        }
        Ok(())
    }

    unsafe fn draw_level_dot(&self, at: (f64, f64), r: f32) -> Result<()> {
        let dot = D2D1_ELLIPSE { point: point(at), radiusX: r, radiusY: r };
        self.d2d_context.FillEllipse(&dot, &self.make_brush(RgbaColor::from_hex(0xffffff, 1.))?);
        let ring = self.make_brush(RgbaColor::from_hex(0x0b1220, 0.7))?;
        self.d2d_context.DrawEllipse(&dot, &ring, 1.2, None);
        Ok(())
    }
}
