use super::*;
use crate::{
    narration::{Action, Mode, RestoreKind, VoiceRestore},
    narration_view::Decoration as D,
};
use ControlVisual as Visual;
use InspectorControlAction::Narration as Act;
use TextAlignKind::{Center, Natural, Trailing};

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
            Visual::Narration(D::RestoreMarker(kind)) => {
                let (tint, icon) = match kind {
                    RestoreKind::Narration(VoiceRestore::Original) => {
                        (t.brand, VectorIcon::Volume2)
                    }
                    RestoreKind::Narration(VoiceRestore::RemoveGenerated) => {
                        (generated_voice, VectorIcon::Volume2)
                    }
                    RestoreKind::Cuts => (t.danger, VectorIcon::Scissors),
                    RestoreKind::Camera => (RgbaColor::from_hex(0x779FFF, 1.), VectorIcon::Camera),
                };
                fill(r, tint.with_alpha(if hovered { 0.26 } else { 0.12 }), 5.)?;
                self.draw_vec_icon(
                    if hovered { VectorIcon::Undo2 } else { icon },
                    r.x + r.width * 0.5,
                    cy,
                    (r.width - 4.).min(14.),
                    tint,
                );
            }
            Visual::Narration(D::Clip) => {
                fill(
                    RectF {
                        y: cy - 8.,
                        height: 16.,
                        ..r
                    },
                    if ctl.active { t.warn } else { t.fg }.with_alpha(0.10),
                    4.,
                )?;
                self.draw_text(
                    &ctl.label,
                    r,
                    10.,
                    bold,
                    FontFamilyKind::UiTabular,
                    Center,
                    if ctl.active { t.warn } else { t.muted },
                    locale,
                )?;
            }
            Visual::Narration(D::Row { gutter, .. }) => {
                if !ctl.label.is_empty() {
                    let g = gutter as f32;
                    let color = t.muted;
                    self.draw_text(
                        &ctl.label,
                        RectF {
                            x: r.x + 17.,
                            width: (g - 24.).max(16.),
                            ..r
                        },
                        10.4,
                        normal,
                        FontFamilyKind::UiTabular,
                        Trailing,
                        color,
                        locale,
                    )?;
                    rule(r.x + g - 3., r.y, 1., r.height, t.border_soft)?;
                    rule(r.x + g - 6., cy, 3., 1., color)?;
                    rule(
                        r.x + g,
                        r.y + r.height - 0.8,
                        r.width - g,
                        0.8,
                        t.border_soft,
                    )?;
                }
            }
            Visual::Narration(D::Meter) => {
                fill(
                    RectF {
                        x: r.x,
                        y: cy - 4.,
                        width: 8.,
                        height: 8.,
                    },
                    t.danger,
                    4.,
                )?;
                let text_w = (r.width * 0.6).min(157.);
                label(
                    &ctl.label,
                    RectF {
                        x: r.x + 12.,
                        width: text_w - 14.,
                        ..r
                    },
                    12.,
                    bold,
                    Natural,
                    t.fg_emphasis,
                )?;
                let width = r.width - text_w;
                let count = (width / 6.).floor().clamp(12., 36.);
                let cell = width / count;
                let lit = (ctl.slider_frac * count).ceil() as usize;
                for i in 0..count as usize {
                    let color = if i >= lit {
                        t.border_hi.with_alpha(0.7)
                    } else if i as f32 / count >= 0.9 {
                        t.danger
                    } else if i as f32 / count >= 0.72 {
                        t.warn
                    } else {
                        t.brand
                    };
                    fill(
                        RectF {
                            x: r.x + text_w + i as f32 * cell,
                            y: cy - 6.,
                            width: (cell - 2.).max(1.),
                            height: 12.,
                        },
                        color,
                        1.5,
                    )?;
                }
            }
            Visual::Narration(D::Shortcut) => {
                let cut = matches!(ctl.action, Act(Action::Cut));
                let icon = if cut {
                    VectorIcon::Scissors
                } else {
                    VectorIcon::VolumeX
                };
                let color = if hovered && cut { t.danger } else { t.fg_2 };
                rule(r.x, cy - 9., 1., 18., t.border_hi)?;
                if hovered {
                    fill(
                        RectF {
                            x: r.x + 2.,
                            width: r.width - 4.,
                            ..r
                        },
                        color.with_alpha(0.10),
                        5.,
                    )?;
                }
                let keys = if cut { "Ctrl + ⌫" } else { "⌫" };
                let key_w = (if cut { 51_f32 } else { 23_f32 }).min(r.width - 3.);
                let icon_w = if r.width >= key_w + 18. { 19. } else { 0. };
                let start = r.x + (r.width - key_w - icon_w) * 0.5;
                if icon_w > 0. {
                    self.draw_vec_icon(icon, start + 7., cy, 14., color);
                }
                let key = RectF {
                    x: start + icon_w,
                    width: key_w,
                    y: cy - 9.,
                    height: 18.,
                };
                fill(key, t.fg.with_alpha(0.08), 4.)?;
                label(keys, key, 11., bold, Center, color)?;
            }
            Visual::Narration(D::Heading) => {
                let title = ctl.id == "tr.review";
                label(
                    &ctl.label,
                    r,
                    if title { 13. } else { 11.5 },
                    bold,
                    if title { Center } else { Natural },
                    if title { t.fg_emphasis } else { t.muted },
                )?;
            }
            Visual::Narration(D::Complete) => {
                let icon = match ctl.action {
                    Act(Action::ReincludeVoice | Action::ReincludeCamera) => VectorIcon::RotateCcw,
                    _ if ctl.active => VectorIcon::Plus,
                    _ => VectorIcon::Check,
                };
                let color = if ctl.active { t.fg_emphasis } else { t.muted };
                fill(
                    r,
                    t.fg.with_alpha(if hovered && ctl.active { 0.14 } else { 0.06 }),
                    6.,
                )?;
                let text_w =
                    self.measure_text_width(&ctl.label, 12., bold, FontFamilyKind::Ui, locale);
                let x = r.x + ((r.width - text_w - 16.) * 0.5).max(3.);
                self.draw_vec_icon(icon, x + 6., cy, 12., color);
                label(
                    &ctl.label,
                    RectF {
                        x: x + 15.,
                        width: r.x + r.width - x - 15.,
                        ..r
                    },
                    12.,
                    bold,
                    Natural,
                    color,
                )?;
            }
            Visual::Narration(D::Choice) => {
                let pill = RectF {
                    x: r.x + 1.5,
                    y: r.y + 2.,
                    width: (r.width - 3.).max(1.),
                    height: (r.height - 4.).max(1.),
                };
                if ctl.active {
                    fill(
                        pill,
                        t.brand.with_alpha(if hovered { 0.28 } else { 0.22 }),
                        6.,
                    )?;
                    let border = self.make_brush(
                        t.brand.with_alpha(if hovered { 0.85 } else { 0.65 }),
                    )?;
                    self.stroke_round_crisp(pill, 6., &border);
                } else if hovered {
                    fill(pill, t.fg.with_alpha(0.08), 6.)?;
                    let border = self.make_brush(t.border_hi.with_alpha(0.65))?;
                    self.stroke_round_crisp(pill, 6., &border);
                }
                let text_color = if ctl.active {
                    t.brand
                } else if hovered {
                    t.fg_emphasis
                } else {
                    t.fg_2
                };
                let icon_color = if ctl.active {
                    t.brand
                } else if hovered {
                    t.fg_2
                } else {
                    t.muted
                };
                let camera = matches!(ctl.action, Act(Action::RetakeCamera));
                let compact = pill.width < if camera { 72. } else { 52. };
                let icon = if camera {
                    VectorIcon::Camera
                } else {
                    VectorIcon::AudioLines
                };
                if compact {
                    self.draw_vec_icon(icon, pill.x + pill.width * 0.5, cy, 15., icon_color);
                    if ctl.active {
                        self.draw_vec_icon(
                            VectorIcon::Check,
                            pill.x + pill.width - 7.,
                            pill.y + 7.,
                            9.,
                            t.brand,
                        );
                    }
                    return Ok(true);
                }
                let show_check = ctl.active && pill.width >= if camera { 80. } else { 64. };
                let left_icon = if ctl.active && !show_check {
                    VectorIcon::Check
                } else {
                    icon
                };
                self.draw_vec_icon(left_icon, pill.x + 12., cy, 14., icon_color);
                let right_pad = if show_check { 18. } else { 4. };
                if show_check {
                    self.draw_vec_icon(
                        VectorIcon::Check,
                        pill.x + pill.width - 10.,
                        cy,
                        11.,
                        t.brand,
                    );
                }
                label(
                    &ctl.label,
                    RectF {
                        x: pill.x + 21.,
                        width: (pill.width - 21. - right_pad).max(12.),
                        ..pill
                    },
                    12.,
                    bold,
                    Center,
                    text_color,
                )?;
            }
            Visual::Narration(D::Segment) => {
                let first = matches!(ctl.action, Act(Action::Mode(Mode::Insert)));
                let tint = if first { t.warn } else { t.brand };
                if first {
                    fill(
                        RectF {
                            width: r.width * 2.,
                            ..r
                        },
                        t.fg.with_alpha(0.058),
                        7.,
                    )?;
                }
                if ctl.active || hovered {
                    fill(
                        RectF {
                            x: r.x + 2.,
                            y: r.y + 2.,
                            width: r.width - 4.,
                            height: r.height - 4.,
                        },
                        if ctl.active {
                            tint.with_alpha(0.17)
                        } else {
                            t.fg.with_alpha(0.06)
                        },
                        5.,
                    )?;
                }
                label(
                    &ctl.label,
                    r,
                    12.,
                    bold,
                    Center,
                    if ctl.active { tint } else { t.fg_2 },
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
            Visual::Narration(D::Tool | D::Primary) => {
                let primary = matches!(ctl.visual, Visual::Narration(D::Primary));
                let stop = matches!(ctl.action, Act(Action::Stop));
                let bg = if stop {
                    t.danger.with_alpha(0.16)
                } else if primary {
                    if hovered {
                        t.brand.with_alpha(0.86)
                    } else {
                        t.brand
                    }
                } else if hovered {
                    t.fg.with_alpha(0.12)
                } else {
                    t.fg.with_alpha(0.065)
                };
                fill(r, bg, 6.)?;
                let color = if stop {
                    t.danger
                } else if primary {
                    t.accent_on
                } else {
                    t.fg
                };
                let icon = match ctl.action {
                    Act(Action::Mic) => {
                        self.draw_vec_icon(VectorIcon::Mic, r.x + 16., cy, 15., color);
                        if r.width >= 80. {
                            let key = RectF {
                                x: r.x + 28.,
                                y: cy - 9.,
                                width: r.width - 35.,
                                height: 18.,
                            };
                            fill(key, t.fg.with_alpha(0.08), 4.)?;
                            label(&ctl.value_label, key, 11., bold, Center, t.fg_2)?;
                        }
                        return Ok(true);
                    }
                    Act(Action::Stop) => Some(VectorIcon::Square),
                    Act(Action::Listen) => Some(if ctl.active {
                        VectorIcon::Square
                    } else {
                        VectorIcon::Play
                    }),
                    _ => None,
                };
                if let Some(icon) = icon {
                    let narrow = r.width < 60.;
                    let label_w =
                        self.measure_text_width(&ctl.label, 12., bold, FontFamilyKind::Ui, locale);
                    let x = if narrow {
                        r.x + r.width * 0.5
                    } else {
                        r.x + ((r.width - label_w - 7.) * 0.5).max(15.)
                    };
                    self.draw_vec_icon(icon, x, cy, 14., color);
                    if !narrow {
                        label(
                            &ctl.label,
                            RectF {
                                x: x + 13.,
                                width: (r.x + r.width - x - 15.).min(label_w + 8.),
                                ..r
                            },
                            12.,
                            bold,
                            Center,
                            color,
                        )?;
                    }
                } else {
                    label(&ctl.label, r, 12., bold, Center, color)?;
                }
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
            Visual::SilencePill { .. } => {
                let Act(Action::Place(index)) = ctl.action else {
                    return Ok(false);
                };
                if n.focused && n.selection().contains(&index) {
                    fill(r, t.brand.with_alpha(0.22), 3.)?;
                }
                let col = t.muted.with_alpha(0.48);
                let mut x = r.x + 6.;
                while x < r.x + r.width - 3. {
                    fill(
                        RectF {
                            x,
                            y: cy - 1.,
                            width: 2.,
                            height: 2.,
                        },
                        col,
                        1.,
                    )?;
                    x += 11.;
                }
                if ctl.active && n.focused {
                    rule(
                        r.x + 2.,
                        cy - 8.,
                        1.5,
                        16.,
                        if n.mode == Mode::Insert {
                            t.warn
                        } else {
                            t.brand
                        },
                    )?;
                }
            }
            Visual::ProseWord {
                offset: Some(offset),
                pending_camera,
                edited,
                synth,
                blanked,
                ..
            } => {
                let color = if synth {
                    generated_voice
                } else if edited {
                    t.brand
                } else {
                    t.fg_emphasis
                };
                if pending_camera {
                    rule(
                        r.x,
                        cy + 10.,
                        r.width,
                        1.5,
                        RgbaColor::from_hex(0x779FFF, 0.93),
                    )?;
                }
                let advance = |i: usize| {
                    let prefix = &ctl.label
                        [..crate::ui_model::char_to_byte_idx(&ctl.label, i.saturating_sub(offset))];
                    (r.x + 1.
                        + self.measure_text_width(prefix, 13., normal, FontFamilyKind::Ui, locale))
                    .min(r.x + r.width)
                };
                let end = offset + ctl.label.chars().count();
                let sel = n.selection();
                if n.focused && sel.start < end && sel.end > offset {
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
                if ctl.active && n.focused && !state.playing && !n.recording && n.caret == n.anchor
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
