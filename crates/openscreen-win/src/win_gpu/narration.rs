use super::*;
use crate::{
    narration::{Action, Mode},
    narration_view::Decoration as D,
};
use ControlVisual as Visual;
use InspectorControlAction::Narration as Act;
use TextAlignKind::{Center, Natural, Trailing};

fn passage_color(status: &str) -> RgbaColor {
    let hex = match status {
        "voiceGap" => 0xf5a454,
        "cameraGap" => 0xbd98ff,
        _ => 0x73afff,
    };
    RgbaColor::from_hex(hex, 1.)
}

impl ZeroCopyGpuPipeline {
    pub(super) unsafe fn draw_narration_control(
        &self,
        state: &EditorPilotState,
        ctl: &PanelControl,
    ) -> Result<bool> {
        if !matches!(
            ctl.visual,
            Visual::Narration(_)
                | Visual::ProseWord {
                    offset: Some(_),
                    ..
                }
        ) && !matches!(ctl.action, Act(Action::Place(_)))
        {
            return Ok(false);
        }
        let t = state.tokens();
        let generated_voice = RgbaColor::from_hex(
            if t.mode == ThemeMode::Dark {
                0xc4a3ff
            } else {
                0x763dcc
            },
            1.,
        );
        let n = &state.narration;
        // The advanced review shows the same prose with its own selection.
        let review = ctl.id.starts_with("tr.adv.");
        let focused = review || n.focused;
        let sel = if review {
            state.transcript_review.selection()
        } else {
            n.selection()
        };
        let r = ctl.rect;
        let cy = r.y + r.height * 0.5;
        let locale = state.locale.as_str();
        let hovered = state.hover_point.is_some_and(|(x, y)| r.contains(x, y));
        let fill = |rect, color, round| -> Result<()> {
            let brush = self.make_brush(color)?;
            self.fill_round(rect, round, &brush);
            Ok(())
        };
        let rule = |x, y, w, h, col| {
            fill(
                RectF {
                    x,
                    y,
                    width: w,
                    height: h,
                },
                col,
                0.,
            )
        };
        let normal = DWRITE_FONT_WEIGHT_NORMAL;
        let bold = DWRITE_FONT_WEIGHT_SEMI_BOLD;
        // Measure the actual localized glyphs, including fallback fonts and DPI.
        let label = |text: &str, rc: RectF, size: f32, weight, align, color| {
            let measured = self.measure_text_width(text, size, weight, FontFamilyKind::Ui, locale);
            let font = (size * (rc.width - 6.) / measured.max(1.)).clamp(size.min(10.), size);
            self.draw_text_ellipsized(
                text,
                rc,
                font,
                weight,
                FontFamilyKind::Ui,
                align,
                color,
                locale,
            )
        };
        match ctl.visual {
            Visual::Narration(D::InsertBackground) => {
                fill(r, generated_voice.with_alpha(0.13), 0.)?;
            }
            Visual::Narration(D::InlineGap(offset)) => {
                if focused && sel.contains(&offset) {
                    fill(r, t.brand.with_alpha(0.24), 2.)?;
                }
                if ctl.active && !review && focused && !state.playing && sel.is_empty() {
                    let x = if n.caret > offset {
                        r.x + r.width - 1.
                    } else {
                        r.x
                    };
                    rule(x, cy - 9., 1.4, 18., t.brand)?;
                }
            }
            Visual::Narration(D::Playhead) => {
                rule(r.x, r.y, r.width, r.height, t.fg_emphasis.with_alpha(0.65))?;
                rule(r.x - 1.5, r.y, 4., 1.5, t.fg_emphasis)?;
            }
            Visual::Narration(D::Footer) => {
                fill(r, t.surface.with_alpha(1.), 0.)?;
                rule(r.x, r.y, r.width, 1., t.border_hi)?;
            }
            Visual::Narration(D::Progress) => {
                let Some(p) = &n.generation else {
                    return Ok(true);
                };
                let fr = locale.starts_with("fr");
                let elapsed = p.started.elapsed();
                let sec = elapsed.as_secs();
                let spin = elapsed.as_secs_f32() * std::f32::consts::TAU;
                let cell = |x, y, width, height| RectF {
                    x: r.x + x,
                    y: r.y + y,
                    width,
                    height,
                };
                for i in 0..10 {
                    let a = spin + std::f32::consts::TAU * i as f32 / 10.;
                    fill(
                        cell(8. + a.cos() * 7., 11.5 + a.sin() * 7., 3., 3.),
                        t.brand.with_alpha(0.15 + 0.09 * i as f32),
                        1.5,
                    )?;
                }
                let right = if p.cancelling { r.width } else { r.width - 80. };
                label(
                    p.title(fr),
                    cell(26., 0., right - 74., 26.),
                    13.,
                    bold,
                    Natural,
                    t.fg_emphasis,
                )?;
                label(
                    &format!("{:02}:{:02}", sec / 60, sec % 60),
                    cell(right - 48., 0., 48., 26.),
                    12.,
                    normal,
                    Trailing,
                    t.fg_2,
                )?;
                let count = p.count(fr);
                let count_width = if count.is_empty() { 0. } else { 90. };
                label(
                    &p.detail(fr),
                    cell(0., 27., r.width - count_width, 20.),
                    12.,
                    normal,
                    Natural,
                    t.fg_2,
                )?;
                if !count.is_empty() {
                    label(
                        &count,
                        cell(r.width - count_width, 27., count_width, 20.),
                        11.,
                        normal,
                        Trailing,
                        t.muted,
                    )?;
                }
                let stride = (r.width + 5.) / p.stages.len() as f32;
                let mut upcoming = false;
                for (i, stage) in p.stages.iter().enumerate() {
                    let x = stride * i as f32;
                    let current = *stage == p.stage();
                    let color = if upcoming {
                        t.border_hi
                    } else if current {
                        t.brand
                    } else {
                        t.brand.with_alpha(0.48)
                    };
                    fill(cell(x, 55., stride - 5., 3.), color, 1.5)?;
                    if current && !p.cancelling {
                        let shift = 0.5 - 0.5 * (spin * 0.52).cos();
                        fill(
                            cell(x + shift * (stride - 24.), 55., 19., 3.),
                            t.fg_emphasis.with_alpha(0.55),
                            1.5,
                        )?;
                    }
                    label(
                        stage.label(fr),
                        cell(x, 62., stride - 5., 19.),
                        11.,
                        if current { bold } else { normal },
                        Center,
                        if current { t.brand } else { t.muted },
                    )?;
                    upcoming |= current;
                }
            }
            Visual::Narration(D::Menu) => {
                fill(
                    RectF { y: r.y + 3., ..r },
                    RgbaColor::from_hex(0x000000, 0.15),
                    10.,
                )?;
                fill(r, t.border_hi.with_alpha(1.), 10.)?;
                fill(
                    RectF {
                        x: r.x + 1.,
                        y: r.y + 1.,
                        width: r.width - 2.,
                        height: r.height - 2.,
                    },
                    t.surface_2.with_alpha(1.),
                    9.,
                )?;
            }

            Visual::Narration(D::RestoreCut) => {
                fill(
                    r,
                    t.danger.with_alpha(if hovered { 0.26 } else { 0.12 }),
                    5.,
                )?;
                self.draw_vec_icon(VectorIcon::Trash2, r.x + r.width * 0.5, cy, 14., t.danger);
            }
            Visual::Narration(D::CutText) => {
                self.draw_text(
                    &ctl.label,
                    r,
                    13.,
                    normal,
                    FontFamilyKind::Ui,
                    Natural,
                    t.muted,
                    locale,
                )?;
                rule(r.x, cy, r.width, 1., t.muted)?;
            }
            Visual::Narration(D::Row { .. }) => {}
            Visual::Narration(D::Heading) => {
                label(&ctl.label, r, 12.5, bold, Natural, t.fg_emphasis)?;
            }
            Visual::Narration(D::Hint) => {
                label(&ctl.label, r, 12., normal, Natural, t.muted)?;
            }
            Visual::Narration(D::Mark(status)) => {
                rule(r.x, r.y, r.width, r.height, passage_color(status))?;
            }
            Visual::Narration(D::Legend(status)) => {
                rule(r.x, cy, 16., 2., passage_color(status))?;
                label(
                    &ctl.label,
                    RectF { x: r.x + 22., width: r.width - 22., ..r },
                    12.,
                    normal,
                    Natural,
                    t.fg_2,
                )?;
            }
            Visual::Narration(D::Primary) if matches!(ctl.action, Act(Action::Generate)) => {
                fill(
                    r,
                    if hovered {
                        t.brand.with_alpha(0.86)
                    } else {
                        t.brand
                    },
                    7.,
                )?;
                self.draw_vec_icon(VectorIcon::Sparkles, r.x + 15., cy, 15., t.accent_on);
                if r.width > 40. {
                    let end = if ctl.value_label.is_empty() { 4. } else { 25. };
                    label(
                        &ctl.label,
                        RectF {
                            x: r.x + 24.,
                            width: r.width - 24. - end,
                            ..r
                        },
                        12.,
                        bold,
                        Center,
                        t.accent_on,
                    )?;
                    if !ctl.value_label.is_empty() {
                        let badge = RectF {
                            x: r.x + r.width - 24.,
                            y: cy - 9.,
                            width: 20.,
                            height: 18.,
                        };
                        fill(badge, t.accent_on.with_alpha(0.12), 4.)?;
                        label(&ctl.value_label, badge, 10.5, bold, Center, t.accent_on)?;
                    }
                }
            }
            Visual::Narration(D::Take) => {
                fill(r, t.fg.with_alpha(0.05), 7.)?;
                let color = if ctl.active { t.danger } else { t.muted };
                self.draw_vec_icon(VectorIcon::Mic, r.x + 18., r.y + 19., 15., color);
                label(&ctl.label, RectF { x: r.x + 33., y: r.y + 9., width: r.width - 41., height: 20. }, 12.5, bold, Natural, t.fg_emphasis)?;
                if !ctl.active {
                    return Ok(true);
                }
                let track = RectF { x: r.x + 12., y: r.y + 37., width: r.width - 24., height: 5. };
                fill(track, t.fg.with_alpha(0.10), 2.5)?;
                self.draw_text_wrapped_center(
                    &ctl.value_label,
                    RectF { x: r.x + 8., y: r.y + 45., width: r.width - 16., height: 34. },
                    11.5,
                    normal,
                    t.muted,
                    locale,
                )?;
                if ctl.slider_frac > 0. {
                    fill(RectF { width: (track.width * ctl.slider_frac.sqrt()).max(5.), ..track }, t.brand, 2.5)?;
                }
            }
            Visual::Narration(D::Tool) if matches!(ctl.action, Act(Action::Record)) => {
                fill(r, t.fg.with_alpha(if hovered { 0.12 } else { 0.065 }), 6.)?;
                let text = self.measure_text_width(&ctl.label, 12., bold, FontFamilyKind::Ui, locale);
                if r.width < text + 32. {
                    self.draw_vec_icon(VectorIcon::Mic, r.x + r.width * 0.5, cy, 15., t.fg);
                } else {
                    let x = r.x + (r.width - text - 20.) * 0.5;
                    self.draw_vec_icon(VectorIcon::Mic, x + 7., cy, 15., t.fg);
                    label(&ctl.label, RectF { x: x + 20., width: text + 2., ..r }, 12., bold, Natural, t.fg)?;
                }
            }
            Visual::Narration(D::Tool | D::Primary) => {
                let primary = matches!(ctl.visual, Visual::Narration(D::Primary));
                let enabled = ctl.action != InspectorControlAction::None;
                let (bg, color) = if primary {
                    (t.brand.with_alpha(if hovered { 0.86 } else { 1. }), t.accent_on)
                } else if ctl.active {
                    (t.brand.with_alpha(0.24), t.brand)
                } else if !enabled {
                    (t.fg.with_alpha(0.03), t.muted.with_alpha(0.55))
                } else {
                    (t.fg.with_alpha(if hovered { 0.12 } else { 0.065 }), t.fg)
                };
                fill(r, bg, 6.)?;
                label(&ctl.label, r, 12., bold, Center, color)?;
            }
            Visual::Narration(D::Note) => {
                self.draw_text_wrapped_center(
                    &ctl.label,
                    r,
                    11.5,
                    normal,
                    if ctl.active { t.warn } else { t.muted },
                    locale,
                )?;
            }
            Visual::ProseWord {
                offset: Some(offset),
                blanked,
                ..
            } => {
                let color = t.fg_emphasis;
                let advance = |i: usize| {
                    let prefix = &ctl.label
                        [..crate::ui_model::char_to_byte_idx(&ctl.label, i.saturating_sub(offset))];
                    (r.x + 1.
                        + self.measure_text_width(prefix, 13., normal, FontFamilyKind::Ui, locale))
                    .min(r.x + r.width)
                };
                let end = offset + ctl.label.chars().count();
                if focused && sel.start < end && sel.end > offset {
                    let left = advance(sel.start);
                    let right = if sel.end > end {
                        r.x + r.width + 3.
                    } else {
                        advance(sel.end)
                    };
                    rule(
                        left,
                        cy - 10.,
                        (right - left).max(1.),
                        20.,
                        t.brand.with_alpha(0.27),
                    )?;
                }
                if ctl.active && !review && focused && !state.playing && sel.is_empty()
                {
                    let x = advance(n.caret);
                    if n.mode == Mode::Overtype && n.caret < end {
                        let w = (advance(n.caret + 1) - x).max(3.);
                        rule(x, cy - 9., w, 18., t.brand.with_alpha(0.23))?;
                        rule(x, cy + 8., w, 1.5, t.brand)?;
                    } else {
                        rule(
                            x,
                            cy - 9.,
                            1.4,
                            18.,
                            if n.mode == Mode::Insert {
                                t.warn
                            } else {
                                t.brand
                            },
                        )?;
                    }
                }
                self.draw_text(
                    if blanked { "···" } else { &ctl.label },
                    RectF {
                        x: r.x + 1.,
                        width: r.width + 2.,
                        ..r
                    },
                    13.,
                    normal,
                    FontFamilyKind::Ui,
                    Natural,
                    color,
                    locale,
                )?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
