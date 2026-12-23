//! Direct2D Timeline Dock painter extracted from `win_gpu.rs`, faithful to Legacy OpenScreen v2.5.0
//! `V4Timeline.tsx` + `EditorShellV4.module.css`:
//! - Exact 48px toolbar (9 Lucide tools + 2 separators, 34px circular Play button, tabular timecode,
//!   borderless `Shift+Scroll Pan` / `Ctrl+Scroll Zoom` legend)
//! - `TICK_STEPS_SEC` + `MIN_LABEL_GAP_PX = 76` graduated ruler (`0:00`, `0:01`, ..., `0:12`, zero overlap)
//! - Candy gradient effect pills with Lucide icons (`MessageSquare`, `Clock`, `Scissors`, `ZoomIn`, `Music`)
//!   and dark ink `#0b1220`
//! - 66px mint candy clip cards with 30px edit-pencil badge + smooth Catmull-Rom `ID2D1PathGeometry` audio waveform
//! - 14px violet bottom pan/zoom scrollbar with end grips + map-pin violet playhead overshooting the toolbar rule.

use anyhow::Result;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE, D2D1_LAYER_PARAMETERS1, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use crate::lucide_data::VectorIcon;
use crate::theme::{RgbaColor, ThemeMode};
use crate::ui_model::{
    clip_delete_badge_rect, clip_edit_badge_rect, format_timecode, pill_resize_edge_hit,
    raw_timeline_duration_sec,
    ActiveDrag, EditorLayout, EditorPilotState, EditorWorkspaceMode, PillEdge, RectF,
    TimelinePillKind, TimelineToolKind, ZoomTrailKind,
};
use crate::win_gpu::{d2d_rect, FontFamilyKind, TextAlignKind, ZeroCopyGpuPipeline};

/// Exact "nice" ruler step ladder ported from `V4Timeline.tsx#TICK_STEPS_SEC`.
pub const TICK_STEPS_SEC: &[f64] = &[
    0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0,
    1800.0, 3600.0,
];
pub const MIN_LABEL_GAP_PX: f64 = 76.0;
pub const MINOR_PER_MAJOR: i32 = 5;

/// Pick the smallest nice step in `TICK_STEPS_SEC` such that major labels stay at least `76 px` apart.
pub fn choose_ruler_major_step(vis_span_sec: f64, track_width_px: f32) -> f64 {
    let span = vis_span_sec.max(0.05);
    let px_per_sec = (track_width_px.max(60.0) as f64) / span;
    for &step in TICK_STEPS_SEC {
        if step * px_per_sec >= MIN_LABEL_GAP_PX {
            return step;
        }
    }
    *TICK_STEPS_SEC.last().unwrap_or(&3600.0)
}

/// Format ruler tick label identically to `V4Timeline.tsx#fmtTick`:
/// whole seconds -> `M:SS` (`0:00`, `0:01`, ..., `0:12`); sub-second -> `M:SS.d` / `M:SS.dd`.
pub fn format_ruler_tick(sec: f64, step_sec: f64) -> String {
    let s_total = if !sec.is_finite() || sec < 0.0 {
        0.0
    } else {
        sec
    };
    let h = (s_total / 3600.0).floor() as u64;
    let m = ((s_total % 3600.0) / 60.0).floor() as u64;
    let s = s_total % 60.0;
    if h > 0 {
        return format!("{h}:{m:02}:{:02}", s.floor() as u64);
    }
    if step_sec < 0.5 {
        let whole = s.floor() as u64;
        let frac = ((s - whole as f64) * 100.0).round() as u64;
        if frac >= 100 {
            format!("{m}:{:02}.00", whole + 1)
        } else {
            format!("{m}:{whole:02}.{frac:02}")
        }
    } else if step_sec < 1.0 {
        let tenths = (s * 10.0).round() as u64;
        let whole = tenths / 10;
        let frac = tenths % 10;
        format!("{m}:{whole:02}.{frac}")
    } else {
        let rounded = s_total.round() as u64;
        let rm = rounded / 60;
        let rs = rounded % 60;
        format!("{rm}:{rs:02}")
    }
}

/// Mix `base` towards white by `white_weight` (approximating CSS `color-mix(in oklab, base p%, white)`).
fn candy_top_color(base: RgbaColor, white_weight: f32) -> RgbaColor {
    let w = white_weight.clamp(0.0, 1.0);
    RgbaColor {
        r: base.r + (1.0 - base.r) * w,
        g: base.g + (1.0 - base.g) * w,
        b: base.b + (1.0 - base.b) * w,
        a: base.a,
    }
}

/// Mix `base` toward neutral grey to match `.tlNavWindow[data-full] { filter: saturate(0.45); }`.
fn desaturate(c: RgbaColor, sat: f32) -> RgbaColor {
    let lum = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    RgbaColor {
        r: lum + (c.r - lum) * sat,
        g: lum + (c.g - lum) * sat,
        b: lum + (c.b - lum) * sat,
        a: c.a,
    }
}

mod level_lines;
mod speech_dots;

impl ZeroCopyGpuPipeline {
    pub(crate) unsafe fn draw_timeline_dock(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
    ) -> Result<()> {
        let tokens = state.tokens();
        let hover = state.hover_point;
        let is_hov = |r: RectF| hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
        let dark_ink = RgbaColor::from_hex(0x0b1220, 1.0);

        let surface_b = self.make_brush(tokens.surface)?;
        let s1_b = self.make_brush(tokens.surface_1)?;
        let s2_b = self.make_brush(tokens.surface_2)?;
        let border_b = self.make_brush(tokens.border)?;
        let rule_b = self.make_brush(tokens.shell_rule)?;
        let rule_soft_b = self.make_brush(tokens.shell_rule_soft)?;
        let border_soft_b = self.make_brush(tokens.border_soft)?;
        let playhead_b = self.make_brush(tokens.playhead)?;
        let play_circle_b = self.make_brush(tokens.fg)?;
        let tick_major_b = self.make_brush(tokens.border_hi)?;
        let tick_minor_b = self.make_brush(tokens.border)?;

        // Dock background + top rule (`y = timeline_dock.y`, 1px `--shell-rule`)
        self.d2d_context
            .FillRectangle(&d2d_rect(layout.timeline_dock), &surface_b);
        self.d2d_context.DrawLine(
            D2D_POINT_2F {
                x: 0.0,
                y: layout.timeline_dock.y + 0.5,
            },
            D2D_POINT_2F {
                x: layout.width,
                y: layout.timeline_dock.y + 0.5,
            },
            &rule_b,
            1.0,
            None,
        );

        // Toolbar bottom rule (`y = timeline_dock.y + 48.0`)
        if layout.timeline_toolbar_rect.height > 1.0 {
            let tb_bot = layout.timeline_dock.y + layout.timeline_toolbar_rect.height;
            self.d2d_context.DrawLine(
                D2D_POINT_2F {
                    x: 0.0,
                    y: tb_bot - 0.5,
                },
                D2D_POINT_2F {
                    x: layout.width,
                    y: tb_bot - 0.5,
                },
                &rule_soft_b,
                1.0,
                None,
            );
        }

        if state.mode == EditorWorkspaceMode::Edit {
            // Left Timeline Tool Icons matching V4Timeline.tsx (with 2 subtle vertical separators)
            for (idx, &(kind, rect)) in layout.timeline_tools.iter().enumerate() {
                if idx == 1 || kind == TimelineToolKind::ClearTimeline {
                    let sx = if layout.rtl {
                        rect.x + rect.width + 10.0
                    } else {
                        rect.x - 10.0
                    };
                    self.d2d_context.DrawLine(
                        D2D_POINT_2F {
                            x: sx,
                            y: rect.y + 6.0,
                        },
                        D2D_POINT_2F {
                            x: sx,
                            y: rect.y + rect.height - 6.0,
                        },
                        &border_b,
                        1.0,
                        None,
                    );
                }
                let over_clip = state.doc.timeline.clips.iter().any(|c| {
                    state.timeline_sec >= c.timeline_start_sec
                        && state.timeline_sec <= c.timeline_end_sec + 0.05
                });
                let can_split = state.doc.timeline.clips.iter().any(|c| {
                    state.timeline_sec > c.timeline_start_sec + 0.15
                        && state.timeline_sec < c.timeline_end_sec - 0.15
                });
                let disabled = (kind == TimelineToolKind::ChangeLayout && !over_clip)
                    || (kind == TimelineToolKind::SplitClip && !can_split);
                let voiceover_rec = kind == TimelineToolKind::AddAudio && state.voiceover_recording;
                let active = (kind == TimelineToolKind::AutoFocusAll && state.doc.auto_focus_all())
                    || (kind == TimelineToolKind::AutoEnhance && state.auto_enhance_popover_open)
                    || (kind == TimelineToolKind::AddAudio && state.add_audio_popover_open)
                    || (kind == TimelineToolKind::VolumeMode && state.volume_mode)
                    || (kind == TimelineToolKind::ChangeLayout && state.layout_change_popover_open);
                if voiceover_rec {
                    let rec_soft = self.make_brush(RgbaColor::from_hex(0xef4444, 0.20))?;
                    self.fill_round(rect, 8.0, &rec_soft);
                } else if active {
                    let soft = self.make_brush(tokens.accent_soft)?;
                    self.fill_round(rect, 8.0, &soft);
                } else if !disabled && is_hov(rect) {
                    self.fill_round(rect, 8.0, &s2_b);
                }
                let icon_col = if disabled {
                    tokens.muted.with_alpha(0.38)
                } else if voiceover_rec {
                    RgbaColor::from_hex(0xef4444, 1.0)
                } else if active {
                    tokens.brand
                } else {
                    tokens.muted
                };
                if kind == TimelineToolKind::SplitClip {
                    let cx = rect.x + rect.width * 0.5;
                    let cy = rect.y + rect.height * 0.5;
                    let ib = self.make_brush(icon_col)?;
                    // Two split clip halves + vertical blade divider
                    self.stroke_round(
                        RectF { x: cx - 7.0, y: cy - 4.5, width: 5.0, height: 9.0 },
                        1.5,
                        &ib,
                        1.35,
                    );
                    self.stroke_round(
                        RectF { x: cx + 2.0, y: cy - 4.5, width: 5.0, height: 9.0 },
                        1.5,
                        &ib,
                        1.35,
                    );
                    self.d2d_context.DrawLine(
                        D2D_POINT_2F { x: cx, y: cy - 7.5 },
                        D2D_POINT_2F { x: cx, y: cy + 7.5 },
                        &ib,
                        1.5,
                        None,
                    );
                } else {
                    let icon = match kind {
                        TimelineToolKind::AutoEnhance => VectorIcon::Wand2,
                        TimelineToolKind::AddTrim => VectorIcon::Scissors,
                        TimelineToolKind::SplitClip => VectorIcon::FoldVertical,
                        TimelineToolKind::AddAnnotation => VectorIcon::MessageSquare,
                        TimelineToolKind::AddAudio => {
                            if voiceover_rec {
                                VectorIcon::Mic
                            } else {
                                VectorIcon::AudioLines
                            }
                        }
                        TimelineToolKind::VolumeMode => VectorIcon::Spline,
                        TimelineToolKind::AddSpeed => VectorIcon::Clock,
                        TimelineToolKind::AddZoom => VectorIcon::ZoomIn,
                        TimelineToolKind::AutoFocusAll => VectorIcon::Crosshair,
                        TimelineToolKind::ChangeLayout => VectorIcon::PanelsTopLeft,
                        TimelineToolKind::ClearTimeline => VectorIcon::Eraser,
                    };
                    self.draw_vec_icon(
                        icon,
                        rect.x + rect.width * 0.5,
                        rect.y + rect.height * 0.5,
                        15.5,
                        icon_col,
                    );
                }
            }

            // Center Transport: 34px circular Play/Pause button + Geist tabular-nums timecode
            let play_cx = layout.transport_play_btn.x + layout.transport_play_btn.width * 0.5;
            let play_cy = layout.transport_play_btn.y + layout.transport_play_btn.height * 0.5;
            let play_r = layout.transport_play_btn.width * 0.5;
            self.d2d_context.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: play_cx,
                        y: play_cy,
                    },
                    radiusX: play_r,
                    radiusY: play_r,
                },
                &play_circle_b,
            );
            self.draw_vec_icon_filled(
                if state.playing {
                    VectorIcon::Pause
                } else {
                    VectorIcon::Play
                },
                play_cx + if state.playing { 0.0 } else { 1.0 },
                play_cy,
                14.0,
                tokens.bg,
            );

            // Split `<current> / <total>` in 13px Inter tabular-nums matching v2.5.0 `.timeReadout` (`x=660..789`)
            // The ruler and the Transcript retain their raw anchors so cuts
            // can be restored. Transport follows the actual playback clock.
            let (elapsed, total_dur) =
                openscreen_core::audio_live::transport_times(&state.doc, state.timeline_sec);
            let cur_str = format_timecode(elapsed);
            let tot_str = format_timecode(total_dur);
            let cur_w = self.measure_text_width(
                &cur_str,
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::UiTabular,
                &state.locale,
            );
            let slash_w = self.measure_text_width(
                " / ",
                13.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                FontFamilyKind::UiTabular,
                &state.locale,
            );
            let tc_r = layout.transport_timecode_rect;
            self.draw_text(
                &cur_str,
                RectF {
                    x: tc_r.x,
                    y: tc_r.y,
                    width: cur_w + 4.0,
                    height: tc_r.height,
                },
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::UiTabular,
                TextAlignKind::Natural,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            self.draw_text(
                " / ",
                RectF {
                    x: tc_r.x + cur_w,
                    y: tc_r.y,
                    width: slash_w + 4.0,
                    height: tc_r.height,
                },
                13.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                FontFamilyKind::UiTabular,
                TextAlignKind::Natural,
                tokens.meta,
                &state.locale,
            )?;
            self.draw_text(
                &tot_str,
                RectF {
                    x: tc_r.x + cur_w + slash_w,
                    y: tc_r.y,
                    width: (tc_r.width - cur_w - slash_w).max(40.0),
                    height: tc_r.height,
                },
                13.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::UiTabular,
                TextAlignKind::Natural,
                tokens.muted,
                &state.locale,
            )?;

            // Right-side Timeline Zoom controls (`-` | `1.0×` | `+`)
            if layout.timeline_zoom_out_btn.width > 0.0 {
                let z_out = layout.timeline_zoom_out_btn;
                let z_fit = layout.timeline_zoom_fit_btn;
                let z_in = layout.timeline_zoom_in_btn;
                for (zr, icon) in [(z_out, VectorIcon::Minus), (z_in, VectorIcon::Plus)] {
                    let hov = is_hov(zr);
                    self.fill_round(zr, 6.0, if hov { &s2_b } else { &s1_b });
                    self.stroke_round(zr, 6.0, &border_b, 1.0);
                    self.draw_vec_icon(
                        icon,
                        zr.x + zr.width * 0.5,
                        zr.y + zr.height * 0.5,
                        12.5,
                        if hov { tokens.fg_emphasis } else { tokens.muted },
                    );
                }
                let fit_hov = is_hov(z_fit);
                self.fill_round(z_fit, 6.0, if fit_hov { &s2_b } else { &s1_b });
                self.stroke_round(z_fit, 6.0, &border_b, 1.0);
                let z_lbl = if (state.timeline_zoom - 1.0).abs() < 0.05 {
                    state.tr_bi("timeline.zoom.fit", "Fit", "Ajuster").to_string()
                } else {
                    format!("{:.1}×", state.timeline_zoom)
                };
                self.draw_text(
                    &z_lbl,
                    z_fit,
                    11.0,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    FontFamilyKind::UiTabular,
                    TextAlignKind::Center,
                    if fit_hov { tokens.fg_emphasis } else { tokens.muted },
                    &state.locale,
                )?;
            }

            // Right Timeline Shortcut Hints: borderless bold `Shift+Scroll` muted `Pan`, bold `Ctrl+Scroll` muted `Zoom`
            // Gracefully hidden on compact viewports so transport timecode & zoom controls NEVER overlap.
            if layout.width >= 1240.0 && !layout.rtl {
                let hint_y = layout.timeline_dock.y + 14.0;
                let hint_h = 20.0;
                let zoom_lbl = state.tr("timeline.labels.zoom", "Zoom");
                let pan_lbl = state.tr("timeline.labels.pan", "Pan");
                let zoom_w = self.measure_text_width(
                    zoom_lbl,
                    12.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    &state.locale,
                );
                let ctrl_w = self.measure_text_width(
                    "Ctrl+Scroll",
                    12.0,
                    DWRITE_FONT_WEIGHT_BOLD,
                    FontFamilyKind::Ui,
                    &state.locale,
                );
                let pan_w = self.measure_text_width(
                    pan_lbl,
                    12.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    &state.locale,
                );
                let shift_w = self.measure_text_width(
                    "Shift+Scroll",
                    12.0,
                    DWRITE_FONT_WEIGHT_BOLD,
                    FontFamilyKind::Ui,
                    &state.locale,
                );

                let right_edge = if layout.timeline_zoom_out_btn.width > 0.0 {
                    layout.timeline_zoom_out_btn.x - 16.0
                } else {
                    layout.width - 21.0
                };
                let zoom_x = right_edge - zoom_w;
                let ctrl_x = zoom_x - 6.0 - ctrl_w;
                let pan_x = ctrl_x - 14.0 - pan_w;
                let shift_x = pan_x - 6.0 - shift_w;
                let min_hint_x =
                    layout.transport_timecode_rect.x + layout.transport_timecode_rect.width + 16.0;

                if shift_x >= min_hint_x {
                    self.draw_text(
                        "Shift+Scroll",
                        RectF {
                            x: shift_x,
                            y: hint_y,
                            width: shift_w + 4.0,
                            height: hint_h,
                        },
                        12.0,
                        DWRITE_FONT_WEIGHT_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.fg_emphasis,
                        &state.locale,
                    )?;
                    self.draw_text(
                        pan_lbl,
                        RectF {
                            x: pan_x,
                            y: hint_y,
                            width: pan_w + 4.0,
                            height: hint_h,
                        },
                        12.0,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.muted,
                        &state.locale,
                    )?;
                    self.draw_text(
                        "Ctrl+Scroll",
                        RectF {
                            x: ctrl_x,
                            y: hint_y,
                            width: ctrl_w + 4.0,
                            height: hint_h,
                        },
                        12.0,
                        DWRITE_FONT_WEIGHT_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.fg_emphasis,
                        &state.locale,
                    )?;
                    self.draw_text(
                        zoom_lbl,
                        RectF {
                            x: zoom_x,
                            y: hint_y,
                            width: zoom_w + 4.0,
                            height: hint_h,
                        },
                        12.0,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.muted,
                        &state.locale,
                    )?;
                }
            }
        } else {
            // Media mode timeline dock centered header + subtitle matching 07_mode_media
            self.draw_text(
                state.tr("timeline.toolbar.arrangeClips", "Arrange clips"),
                RectF {
                    x: 20.0,
                    y: layout.timeline_dock.y + 3.0,
                    width: layout.width - 40.0,
                    height: 20.0,
                },
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                tokens.fg,
                &state.locale,
            )?;
            self.draw_text(
                state.tr(
                    "timeline.toolbar.arrangeClipsHint",
                    "Drag clips below to reorder or drop new ones in",
                ),
                RectF {
                    x: 20.0,
                    y: layout.timeline_dock.y + 23.0,
                    width: layout.width - 40.0,
                    height: 18.0,
                },
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                tokens.muted,
                &state.locale,
            )?;
        }

        // ── Graduated Time Ruler (`V4Timeline.tsx#rulerTicks` + `TICK_STEPS_SEC`) ──
        let total_dur = raw_timeline_duration_sec(&state.doc).max(1.0);
        let vis_span = (total_dur / (state.timeline_zoom.max(1.0) as f64)).max(0.25);
        let max_scroll_s = (total_dur - vis_span).max(0.0);
        let scroll_s = (state.timeline_scroll_x as f64).clamp(0.0, max_scroll_s);
        let major_step = choose_ruler_major_step(vis_span, layout.scrub_track.width);
        let minor_step = major_step / (MINOR_PER_MAJOR as f64);
        let start_step = (scroll_s / minor_step).floor() as i32;
        let end_step = ((scroll_s + vis_span) / minor_step).ceil() as i32;

        // Ticks hang at exact v2.5.0 ruler baseline (`y = 568..591` on 1438x898).
        let tick_top_y = layout.scrub_track.y + 13.0;
        let ruler_bot_y = layout.scrub_track.y + layout.scrub_track.height;
        self.d2d_context.DrawLine(
            D2D_POINT_2F {
                x: layout.scrub_track.x,
                y: ruler_bot_y - 0.5,
            },
            D2D_POINT_2F {
                x: layout.scrub_track.x + layout.scrub_track.width,
                y: ruler_bot_y - 0.5,
            },
            &border_soft_b,
            1.0,
            None,
        );

        let mut last_label_right = f32::NEG_INFINITY;
        for step in start_step.max(0)..=end_step {
            let t = (step as f64) * minor_step;
            if t < scroll_s - 0.001 || t > scroll_s + vis_span + 0.001 {
                continue;
            }
            let f = ((t - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
            let tx = if layout.rtl {
                layout.scrub_track.x + (1.0 - f) * layout.scrub_track.width
            } else {
                layout.scrub_track.x + f * layout.scrub_track.width
            };
            let is_major = step % MINOR_PER_MAJOR == 0;
            let tick_h = if is_major { 9.0 } else { 5.0 };
            self.d2d_context.DrawLine(
                D2D_POINT_2F {
                    x: tx.round() + 0.5,
                    y: tick_top_y,
                },
                D2D_POINT_2F {
                    x: tx.round() + 0.5,
                    y: tick_top_y + tick_h,
                },
                if is_major { &tick_major_b } else { &tick_minor_b },
                1.0,
                None,
            );
            if is_major {
                let text = format_ruler_tick(t, major_step);
                let text_w = self.measure_text_width(
                    &text,
                    11.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::UiTabular,
                    &state.locale,
                );
                let lbl_w = (text_w + 4.0).max(26.0);
                let min_lx = layout.scrub_track.x - 10.0;
                let max_lx = layout.scrub_track.x + layout.scrub_track.width - lbl_w + 10.0;
                let lx = (tx - lbl_w * 0.5).clamp(min_lx, max_lx.max(min_lx));
                if lx >= last_label_right + 8.0 {
                    last_label_right = lx + lbl_w;
                    self.draw_text(
                        &text,
                        RectF {
                            x: lx,
                            y: tick_top_y + 11.0,
                            width: lbl_w,
                            height: 16.0,
                        },
                        11.0,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        FontFamilyKind::UiTabular,
                        TextAlignKind::Center,
                        tokens.meta,
                        &state.locale,
                    )?;
                }
            }
        }

        // A short dock scrolls underneath the fixed ruler and navigator. Always
        // pop the clip, including on an early return from DirectWrite or D2D.
        struct TrackClip<'a>(&'a windows::Win32::Graphics::Direct2D::ID2D1DeviceContext);
        impl Drop for TrackClip<'_> {
            fn drop(&mut self) {
                unsafe { self.0.PopAxisAlignedClip() };
            }
        }
        self.d2d_context.PushAxisAlignedClip(
            &d2d_rect(layout.track_viewport),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );
        let track_clip = TrackClip(&self.d2d_context);
        let reorder = crate::clip_reorder::Preview::render(state, layout, std::time::Instant::now());
        let segments = reorder.as_ref().map_or(&layout.layout_segments, |p| &p.layouts);
        let pills = reorder.as_ref().map_or(&layout.pills, |p| &p.pills);
        let levels = level_lines::following(layout, pills);

        // ── Lane Strips & Dynamic Empty Hints (Edit Mode, `#198.1`) ─────────
        if state.mode == EditorWorkspaceMode::Edit {
            let ann_hint = state.tr_annotation_hint();
            let spd_hint = state.tr_speed_hint();
            let trim_hint = state.tr_trim_hint();
            let zoom_hint = state.tr_zoom_hint();
            let aud_hint = state.tr_audio_hint();
            for (lane_r, hint_text, has_items) in [
                (
                    layout.lane_ann_rect,
                    Some(ann_hint.as_str()),
                    !state.doc.annotations.is_empty(),
                ),
                (
                    layout.lane_speed_rect,
                    Some(spd_hint.as_str()),
                    !state.doc.timeline.speed_ranges.is_empty(),
                ),
                (
                    layout.lane_trim_rect,
                    Some(trim_hint.as_str()),
                    !state.doc.timeline.trim_ranges.is_empty(),
                ),
                (
                    layout.lane_zoom_rect,
                    Some(zoom_hint.as_str()),
                    !state.doc.zoom_ranges.is_empty(),
                ),
                (
                    layout.lane_audio_rect,
                    Some(aud_hint.as_str()),
                    layout.pills.iter().any(|p| p.kind == TimelinePillKind::Audio),
                ),
            ] {
                if lane_r.height <= 0.0 { continue; }
                self.fill_round(lane_r, 8.0, &s1_b);
                if !has_items && layout.visible_track_rect(lane_r) == Some(lane_r) {
                    if let Some(hint) = hint_text {
                        // Centered strictly in the visible viewport span `[scrub_track.x .. +width]`
                        let vis_r = RectF {
                            x: layout.scrub_track.x,
                            y: lane_r.y,
                            width: layout.scrub_track.width,
                            height: lane_r.height,
                        };
                        self.draw_text(
                            hint,
                            vis_r,
                            12.0,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            tokens.meta,
                            &state.locale,
                        )?;
                    }
                }
            }

            // ── Conditional LayoutLane (`LayoutLane.tsx`, directly below Zoom lane) ─
            if let Some(lane_r) = layout.lane_layout_rect {
                self.fill_round(lane_r, 8.0, &s1_b);
                let seg_bg_b = self.make_brush(RgbaColor {
                    r: tokens.surface_2.r * 0.88 + tokens.brand.r * 0.12,
                    g: tokens.surface_2.g * 0.88 + tokens.brand.g * 0.12,
                    b: tokens.surface_2.b * 0.88 + tokens.brand.b * 0.12,
                    a: 1.0,
                })?;
                let seg_hov_b = self.make_brush(RgbaColor {
                    r: tokens.surface_2.r * 0.78 + tokens.brand.r * 0.22,
                    g: tokens.surface_2.g * 0.78 + tokens.brand.g * 0.22,
                    b: tokens.surface_2.b * 0.78 + tokens.brand.b * 0.22,
                    a: 1.0,
                })?;
                let seg_sel_b = self.make_brush(tokens.brand)?;
                let bound_b = self.make_brush(tokens.brand.with_alpha(0.85))?;
                let bound_hot_b = self.make_brush(tokens.fg_emphasis)?;
                for seg in segments {
                    let hov_seg = is_hov(seg.rect);
                    self.fill_round(seg.rect, 5.0, if hov_seg { &seg_hov_b } else { &seg_bg_b });
                    self.stroke_round(
                        seg.rect,
                        5.0,
                        if seg.selected { &seg_sel_b } else { &border_b },
                        if seg.selected { 1.8 } else { 1.0 },
                    );
                    let show_lbl = seg.rect.width > 110.0;
                    let mini_w = 23.0_f32;
                    let mini_h = 16.0_f32.min((seg.rect.height - 6.0).max(10.0));
                    let lbl = if show_lbl {
                        crate::ui_model::layout_preset_display_name(state, seg.preset)
                    } else {
                        String::new()
                    };
                    let lbl_w = if show_lbl {
                        self.measure_text_width(
                            &lbl,
                            11.0,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Ui,
                            &state.locale,
                        )
                        .min((seg.rect.width - mini_w - 20.0).max(0.0))
                    } else {
                        0.0
                    };
                    let group_w = if show_lbl { mini_w + 7.0 + lbl_w } else { mini_w };
                    if seg.rect.width >= mini_w + 6.0 {
                        let gx = seg.rect.x + ((seg.rect.width - group_w) * 0.5).max(3.0);
                        let mini_r = RectF {
                            x: gx,
                            y: seg.rect.y + (seg.rect.height - mini_h) * 0.5,
                            width: mini_w,
                            height: mini_h,
                        };
                        self.draw_layout_preset_mini(mini_r, seg.preset, 1.0)?;
                        if show_lbl && lbl_w > 6.0 {
                            self.draw_text(
                                &lbl,
                                RectF {
                                    x: gx + mini_w + 7.0,
                                    y: seg.rect.y,
                                    width: lbl_w + 6.0,
                                    height: seg.rect.height,
                                },
                                11.0,
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                tokens.fg,
                                &state.locale,
                            )?;
                        }
                    }
                }
                // Draw draggable boundary handles on top of adjacent segment edges
                for seg in segments {
                    if let Some(bh) = seg.boundary_handle {
                        let dragging_this = matches!(
                            &state.active_drag,
                            Some(ActiveDrag::LayoutBoundary { segment_id, .. }) if segment_id == &seg.id
                        );
                        let hot = dragging_this || is_hov(bh);
                        let bar_w = if hot { 3.0 } else { 2.0 };
                        let bar_h = 14.0_f32.min((bh.height - 4.0).max(8.0));
                        self.fill_round(
                            RectF {
                                x: bh.x + (bh.width - bar_w) * 0.5,
                                y: bh.y + (bh.height - bar_h) * 0.5,
                                width: bar_w,
                                height: bar_h,
                            },
                            1.0,
                            if hot { &bound_hot_b } else { &bound_b },
                        );
                    }
                }
            }
        }

        // ── Optical Zoom Transition & Chained-Pan Trails (`.zoomTrail`) ─────
        let cut_fill_b = self.make_brush(tokens.danger.with_alpha(0.28))?;
        let cut_hatch_b = self.make_brush(tokens.danger.with_alpha(0.55))?;
        // Transition links between clips are not valid during a reorder.
        for trail in layout.zoom_trails.iter().filter(|_| reorder.is_none()) {
            let bar_h = 14.0_f32.min((trail.rect.height).max(4.0));
            let bar_r = RectF {
                x: trail.rect.x,
                y: trail.rect.y + (trail.rect.height - bar_h) * 0.5,
                width: trail.rect.width,
                height: bar_h,
            };
            if bar_r.width > 2.0 {
                let stops = match trail.kind {
                    ZoomTrailKind::ZoomIn => [
                        (0.0_f32, tokens.zoom.with_alpha(0.0)),
                        (0.55, tokens.zoom.with_alpha(0.28)),
                        (1.0, tokens.zoom.with_alpha(0.55)),
                    ],
                    ZoomTrailKind::ZoomOut => [
                        (0.0_f32, tokens.zoom.with_alpha(0.55)),
                        (0.45, tokens.zoom.with_alpha(0.28)),
                        (1.0, tokens.zoom.with_alpha(0.0)),
                    ],
                    ZoomTrailKind::Pan => [
                        (0.0_f32, tokens.zoom.with_alpha(0.38)),
                        (0.50, tokens.zoom.with_alpha(0.42)),
                        (1.0, tokens.zoom.with_alpha(0.38)),
                    ],
                };
                if let Some(brush) = self.make_multi_gradient_brush(
                    D2D_POINT_2F {
                        x: bar_r.x,
                        y: bar_r.y,
                    },
                    D2D_POINT_2F {
                        x: bar_r.x + bar_r.width,
                        y: bar_r.y,
                    },
                    &stops,
                ) {
                    self.d2d_context.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: d2d_rect(bar_r),
                            radiusX: 7.0,
                            radiusY: 7.0,
                        },
                        &brush,
                    );
                }
            }

            if let Some(cut) = trail.cut_rect {
                let cut_bar = RectF {
                    x: cut.x,
                    y: bar_r.y,
                    width: cut.width,
                    height: bar_r.height,
                };
                self.d2d_context.PushAxisAlignedClip(
                    &d2d_rect(cut_bar),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                self.d2d_context
                    .FillRectangle(&d2d_rect(cut_bar), &cut_fill_b);
                let mut hx = cut_bar.x - cut_bar.height;
                while hx < cut_bar.x + cut_bar.width + cut_bar.height {
                    self.d2d_context.DrawLine(
                        D2D_POINT_2F {
                            x: hx,
                            y: cut_bar.y + cut_bar.height,
                        },
                        D2D_POINT_2F {
                            x: hx + cut_bar.height,
                            y: cut_bar.y,
                        },
                        &cut_hatch_b,
                        1.0,
                        None,
                    );
                    hx += 5.0;
                }
                self.d2d_context.PopAxisAlignedClip();
            }
        }

        // ── Candy Gradient Pills & 66px Clip Cards with Catmull-Rom Audio Waveform ─
        let audio_pink = match tokens.mode {
            ThemeMode::Dark => RgbaColor::from_hex(0xf472b6, 1.0),
            ThemeMode::Light => RgbaColor::from_hex(0xec4899, 1.0),
        };
        let clip_badge_b = self.make_brush(tokens.surface_hi)?;
        let clip_badge_hov_b = self.make_brush(RgbaColor::from_hex(0xffffff, 1.0))?;
        let wave_area_b = self.make_brush(RgbaColor::from_hex(0x0b1220, 0.16))?;
        let wave_line_b = self.make_brush(RgbaColor::from_hex(0x0b1220, 0.50))?;
        let others_area_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.38))?;
        let others_line_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.70))?;
        let handle_hot_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.94))?;
        let handle_band_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.24))?;
        let glow_alpha = if tokens.mode == ThemeMode::Dark {
            0.30
        } else {
            0.12
        };
        let output_gain = state.output_gain_linear().clamp(0.0, 4.0);

        // The script overlay follows the same raw-time projection as the playhead.
        // Its samples are visual guides only, independent of recorded PCM.
        let projection = state.transcript_projection.get(&state.doc, state.scene_dirty);
        let speech_brush = self.make_brush(RgbaColor::from_hex(0xffffff, 0.94))?;
        let speech_axis = speech_dots::Axis {
            viewport: layout.scrub_track,
            start: scroll_s,
            duration: vis_span,
            rtl: layout.rtl,
        };
        let volume_mode = state.volume_mode && state.mode == EditorWorkspaceMode::Edit;
        for pill in pills {
            if layout.visible_track_rect(pill.rect).is_none() {
                continue;
            }
            let synth_violet = match tokens.mode {
                ThemeMode::Dark => RgbaColor::from_hex(0x8b5cf6, 1.0),
                ThemeMode::Light => RgbaColor::from_hex(0x7c3aed, 1.0),
            };
            let base_col = match pill.kind {
                TimelinePillKind::Clip if pill.is_synth_speech => synth_violet,
                TimelinePillKind::Clip => tokens.brand,
                TimelinePillKind::Zoom => tokens.zoom,
                TimelinePillKind::Trim => tokens.danger,
                TimelinePillKind::Annotation => tokens.annotation,
                TimelinePillKind::Speed => tokens.speed,
                TimelinePillKind::Audio => audio_pink,
                TimelinePillKind::Layout => tokens.brand,
                TimelinePillKind::ShaderEffect => RgbaColor::from_hex(0xa855f7, 1.0),
            };
            let top_col = if pill.kind == TimelinePillKind::Clip && pill.is_synth_speech {
                match tokens.mode {
                    ThemeMode::Dark => RgbaColor::from_hex(0xc084fc, 1.0),
                    ThemeMode::Light => RgbaColor::from_hex(0xa78bfa, 1.0),
                }
            } else if pill.kind == TimelinePillKind::Clip {
                match tokens.mode {
                    ThemeMode::Dark => RgbaColor::from_hex(0x64c99c, 1.0),
                    ThemeMode::Light => RgbaColor::from_hex(0x6ee0ad, 1.0),
                }
            } else {
                candy_top_color(base_col, 0.28)
            };
            let bot_col = if pill.kind == TimelinePillKind::Clip && pill.is_synth_speech {
                match tokens.mode {
                    ThemeMode::Dark => RgbaColor::from_hex(0x7c3aed, 1.0),
                    ThemeMode::Light => RgbaColor::from_hex(0x6d28d9, 1.0),
                }
            } else if pill.kind == TimelinePillKind::Clip {
                match tokens.mode {
                    ThemeMode::Dark => RgbaColor::from_hex(0x1db982, 1.0),
                    ThemeMode::Light => RgbaColor::from_hex(0x16b37d, 1.0),
                }
            } else {
                base_col
            };
            let radius = if pill.kind == TimelinePillKind::Clip {
                12.0
            } else {
                8.0
            };

            let held = pill.kind == TimelinePillKind::Clip
                && reorder.as_ref().is_some_and(|p| p.dragged_id == pill.id);
            if held {
                for (spread, dy, alpha) in [(9., 7., 0.10), (5., 5., 0.14), (2., 3., 0.16)] {
                    let shadow = self.make_brush(RgbaColor::from_hex(0x000000, alpha))?;
                    self.fill_round(RectF {
                        x: pill.rect.x - spread,
                        y: pill.rect.y - spread + dy,
                        width: pill.rect.width + spread * 2.,
                        height: pill.rect.height + spread * 2.,
                    }, radius + spread, &shadow);
                }
            }
            // Soft colored drop glow matching CSS `--candy-glow` (`0 2px 12px rgba(16,185,129,0.25)`):
            // 2-layer emerald halo extends through the 6px inter-clip gap and 5px beneath clip cards.
            if pill.kind == TimelinePillKind::Clip {
                let outer_a = if tokens.mode == ThemeMode::Dark { 0.16 } else { 0.06 };
                let inner_a = if tokens.mode == ThemeMode::Dark { 0.10 } else { 0.05 };
                let outer_b = self.make_brush(base_col.with_alpha(outer_a))?;
                self.fill_round(
                    RectF {
                        x: pill.rect.x - 4.0,
                        y: pill.rect.y,
                        width: pill.rect.width + 8.0,
                        height: pill.rect.height + 5.0,
                    },
                    radius + 3.0,
                    &outer_b,
                );
                let inner_b = self.make_brush(base_col.with_alpha(inner_a))?;
                self.fill_round(
                    RectF {
                        x: pill.rect.x - 1.5,
                        y: pill.rect.y + 1.5,
                        width: pill.rect.width + 3.0,
                        height: pill.rect.height + 2.5,
                    },
                    radius + 1.0,
                    &inner_b,
                );
            } else {
                let glow_b = self.make_brush(base_col.with_alpha(glow_alpha * 0.5))?;
                self.fill_round(
                    RectF {
                        x: pill.rect.x,
                        y: pill.rect.y + 2.0,
                        width: pill.rect.width.max(2.0),
                        height: pill.rect.height,
                    },
                    radius,
                    &glow_b,
                );
            }

            // Candy vertical gradient fill
            if let Some(grad_b) = self.make_linear_gradient_brush(
                D2D_POINT_2F {
                    x: pill.rect.x,
                    y: pill.rect.y,
                },
                D2D_POINT_2F {
                    x: pill.rect.x,
                    y: pill.rect.y + pill.rect.height,
                },
                if held { top_col.with_alpha(0.90) } else { top_col },
                if held { bot_col.with_alpha(0.90) } else { bot_col },
            ) {
                self.d2d_context.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(pill.rect),
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &grad_b,
                );
            } else {
                let solid = self.make_brush(base_col)?;
                self.fill_round(pill.rect, radius, &solid);
            }

            // Selection halo ring (gap in surface color + colored outer ring)
            if pill.selected {
                let gap_b = self.make_brush(tokens.bg)?;
                let ring_b = self.make_brush(base_col)?;
                let outer_r = RectF {
                    x: pill.rect.x - 2.0,
                    y: pill.rect.y - 2.0,
                    width: pill.rect.width + 4.0,
                    height: pill.rect.height + 4.0,
                };
                self.stroke_round(outer_r, radius + 1.5, &gap_b, 2.0);
                self.stroke_round(
                    RectF {
                        x: pill.rect.x - 3.5,
                        y: pill.rect.y - 3.5,
                        width: pill.rect.width + 7.0,
                        height: pill.rect.height + 7.0,
                    },
                    radius + 2.5,
                    &ring_b,
                    1.8,
                );
            }

            if volume_mode && pill.kind == TimelinePillKind::Clip {
                self.draw_level_waves(state, &levels, pill, radius, output_gain)?;
                continue;
            }
            if pill.kind == TimelinePillKind::Clip {
                // The bottom 58% of the card: the voice stands up, the other sounds hang below it.
                if let Some(wave) = state.clip_waves.get(&pill.id).filter(|_| pill.rect.width > 36.0) {
                    let wave_h = pill.rect.height * 0.58;
                    let others_h = if wave.others.is_empty() { 0.0 } else { wave_h * 0.36 };
                    let wave_rect = RectF {
                        x: pill.rect.x,
                        y: pill.rect.y + pill.rect.height - wave_h,
                        width: pill.rect.width,
                        height: wave_h - others_h,
                    };
                    self.draw_catmull_rom_waveform(
                        pill.rect,
                        radius,
                        RectF { y: wave_rect.y + wave_rect.height + 1.0, height: others_h - 1.0, ..wave_rect },
                        &wave.others,
                        output_gain,
                        true,
                        &others_area_b,
                        &others_line_b,
                    );
                    self.draw_catmull_rom_waveform(
                        pill.rect,
                        radius,
                        wave_rect,
                        &wave.levels,
                        output_gain,
                        false,
                        &wave_area_b,
                        &wave_line_b,
                    );
                }

                let edit_badge = clip_edit_badge_rect(pill.rect);
                let trash_badge = clip_delete_badge_rect(pill.rect, pill.selected || pill.is_synth_speech);
                let room = pill.rect.width - 54. - if trash_badge.is_some() { 42. } else { 0. };
                let label_width = (pill.rect.width >= 88.).then(|| {
                    self.measure_text_width(&pill.label, 12., DWRITE_FONT_WEIGHT_MEDIUM, FontFamilyKind::UiTabular, &state.locale)
                }).filter(|width| width + 2. <= room);
                let reserve_left = edit_badge.map_or(0., |_| label_width.map_or(40., |w| 49. + w));
                let reserve_right = if trash_badge.is_some() { 40. } else { 0. };
                speech_axis.paint(projection.speech(), pill.rect, reserve_left, reserve_right, |x, y| {
                    self.d2d_context.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x, y },
                            radiusX: 1.15,
                            radiusY: 1.15,
                        },
                        &speech_brush,
                    );
                });

                // 30x30 circular raised Pencil badge (`x+8, y+8`) + `0:06.0` tabular-nums duration
                if let Some(badge_rect) = edit_badge {
                    let badge_cx = badge_rect.x + badge_rect.width * 0.5;
                    let badge_cy = badge_rect.y + badge_rect.height * 0.5;
                    let badge_r = badge_rect.width * 0.5;
                    let badge_hov = is_hov(badge_rect);
                    self.d2d_context.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: badge_cx,
                                y: badge_cy,
                            },
                            radiusX: badge_r,
                            radiusY: badge_r,
                        },
                        if badge_hov {
                            &clip_badge_hov_b
                        } else {
                            &clip_badge_b
                        },
                    );
                    self.d2d_context.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: badge_cx,
                                y: badge_cy,
                            },
                            radiusX: badge_r - 0.5,
                            radiusY: badge_r - 0.5,
                        },
                        &border_b,
                        1.0,
                        None,
                    );
                    self.draw_vec_icon(
                        VectorIcon::Pencil,
                        badge_cx,
                        badge_cy,
                        13.0,
                        if badge_hov {
                            tokens.brand
                        } else {
                            tokens.fg
                        },
                    );
                    if label_width.is_some() {
                        self.draw_text(
                            &pill.label,
                            RectF {
                                x: badge_rect.x + badge_rect.width + 8.0,
                                y: badge_rect.y,
                                width: room,
                                height: badge_rect.height,
                            },
                            12.0,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::UiTabular,
                            TextAlignKind::Natural,
                            if pill.is_synth_speech {
                                RgbaColor::from_hex(0xf8fafc, 1.0)
                            } else {
                                dark_ink
                            },
                            &state.locale,
                        )?;
                    }
                }
                // 30x30 circular raised Trash2 badge on selected clip card or atomic synth speech clip
                if let Some(del_rect) = trash_badge {
                    let del_cx = del_rect.x + del_rect.width * 0.5;
                    let del_cy = del_rect.y + del_rect.height * 0.5;
                    let del_r = del_rect.width * 0.5;
                    let del_hov = is_hov(del_rect);
                    let del_hov_b = self.make_brush(RgbaColor::from_hex(0xEF4444, 0.24))?;
                    self.d2d_context.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: del_cx, y: del_cy },
                            radiusX: del_r,
                            radiusY: del_r,
                        },
                        if del_hov { &del_hov_b } else { &clip_badge_b },
                    );
                    self.d2d_context.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: del_cx, y: del_cy },
                            radiusX: del_r - 0.5,
                            radiusY: del_r - 0.5,
                        },
                        &border_b,
                        1.0,
                        None,
                    );
                    self.draw_vec_icon(
                        VectorIcon::Trash2,
                        del_cx,
                        del_cy,
                        13.0,
                        if del_hov {
                            RgbaColor::from_hex(0xF87171, 1.0)
                        } else {
                            tokens.fg
                        },
                    );
                }
            } else if pill.kind == TimelinePillKind::Audio {
                let track_opt = state.doc.audio_tracks.iter().find(|a| a.id == pill.id);
                if let Some(track) = track_opt {
                    // Per-track Catmull-Rom waveform scaled perceptually by track gain & mute state (`AUD-4`, `DEF-4d`)
                    if let Some(peaks) = state.asset_waveform_peaks.get(&track.asset_id) {
                        if peaks.len() >= 2 && pill.rect.width > 24.0 {
                            let tr_gain = if track.muted {
                                0.22_f32
                            } else {
                                (10.0_f64.powf(track.gain_db / 20.0) as f32)
                                    .sqrt()
                                    .clamp(0.35, 1.45)
                            };
                            let wave_h = (pill.rect.height * 0.78).max(8.0);
                            let wave_rect = RectF {
                                x: pill.rect.x,
                                y: pill.rect.y + pill.rect.height - wave_h,
                                width: pill.rect.width,
                                height: wave_h,
                            };
                            let aud_wave_area_b = self.make_brush(dark_ink.with_alpha(0.28))?;
                            let aud_wave_line_b = self.make_brush(dark_ink.with_alpha(0.62))?;
                            let sliced_peaks = crate::pill_ops::slice_audio_waveform_peaks(
                                peaks,
                                track.offset_ms,
                                (track.end_ms - track.start_ms).max(10.0),
                                track.duration_sec,
                                track.loop_enabled,
                            );
                            self.draw_catmull_rom_waveform(
                                pill.rect,
                                radius,
                                wave_rect,
                                &sliced_peaks,
                                tr_gain,
                                false,
                                &aud_wave_area_b,
                                &aud_wave_line_b,
                            );
                        }
                    }

                    // Loop repeat tick marks (`audio-loop-mark`) when `loop_enabled` exceeds source duration
                    if track.loop_enabled && track.duration_sec > 0.25 {
                        let src_dur = track.duration_sec;
                        let span_s = ((track.end_ms - track.start_ms) / 1000.0).max(0.05);
                        let offset_s = (track.offset_ms as f64) / 1000.0;
                        let mut rep_s = src_dur - (offset_s % src_dur);
                        let tick_b = self.make_brush(dark_ink.with_alpha(0.55))?;
                        while rep_s < span_s - 0.05 {
                            let frac = (rep_s / span_s) as f32;
                            let rx = pill.rect.x + frac * pill.rect.width;
                            self.d2d_context.DrawLine(
                                D2D_POINT_2F { x: rx, y: pill.rect.y + 3.0 },
                                D2D_POINT_2F { x: rx, y: pill.rect.y + pill.rect.height - 3.0 },
                                &tick_b,
                                1.2,
                                None,
                            );
                            rep_s += src_dur;
                        }
                    }

                    // Dimmed ghost extent & `in -> out / length` readout during edge resize or Alt-slip (`AUD-4`)
                    let dragging_this = matches!(
                        &state.active_drag,
                        Some(ActiveDrag::TimelinePillResizeLeft { id, kind: TimelinePillKind::Audio, .. })
                        | Some(ActiveDrag::TimelinePillResizeRight { id, kind: TimelinePillKind::Audio, .. })
                        | Some(ActiveDrag::TimelineAudioSlip { id, .. })
                            if id == &pill.id
                    );
                    if dragging_this && track.duration_sec > 0.1 {
                        let src_dur = track.duration_sec;
                        let px_per_sec = (layout.scrub_track.width as f64 / vis_span.max(0.1)) as f32;
                        let off_s = (track.offset_ms as f64) / 1000.0;
                        let ghost_x = pill.rect.x - (off_s as f32) * px_per_sec;
                        let ghost_w = ((src_dur as f32) * px_per_sec).max(pill.rect.width);
                        let ghost_r = RectF {
                            x: ghost_x.max(layout.scrub_track.x),
                            y: pill.rect.y,
                            width: ghost_w
                                .min(
                                    layout.scrub_track.x + layout.scrub_track.width
                                        - ghost_x.max(layout.scrub_track.x),
                                )
                                .max(4.0),
                            height: pill.rect.height,
                        };
                        let ghost_b = self.make_brush(base_col.with_alpha(0.18))?;
                        self.fill_round(ghost_r, radius, &ghost_b);
                        let in_s = off_s;
                        let out_s = (off_s + (track.end_ms - track.start_ms) / 1000.0).min(src_dur);
                        let readout = format!(
                            "{} → {} / {}",
                            format_timecode(in_s),
                            format_timecode(out_s),
                            format_timecode(src_dur)
                        );
                        let badge_r = RectF {
                            x: pill.rect.x.clamp(
                                layout.scrub_track.x,
                                (layout.scrub_track.x + layout.scrub_track.width - 156.0)
                                    .max(layout.scrub_track.x),
                            ),
                            y: (pill.rect.y - 20.0).max(layout.scrub_track.y),
                            width: 156.0,
                            height: 18.0,
                        };
                        let bg_pill = self.make_brush(tokens.surface_2.with_alpha(0.95))?;
                        self.fill_round(badge_r, 5.0, &bg_pill);
                        self.draw_text(
                            &readout,
                            badge_r,
                            10.0,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::UiTabular,
                            TextAlignKind::Center,
                            tokens.fg_emphasis,
                            &state.locale,
                        )?;
                    }
                }
                if volume_mode {
                    // The speaker of the level line takes the place of the note.
                    self.draw_text_ellipsized(
                        &pill.label,
                        RectF {
                            x: pill.rect.x + if layout.rtl { 6.0 } else { 30.0 },
                            y: pill.rect.y + 1.0,
                            width: (pill.rect.width - 36.0).max(0.0),
                            height: 12.0,
                        },
                        9.0,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        dark_ink,
                        &state.locale,
                    )?;
                    continue;
                }
                if pill.rect.width >= 34.0 {
                    let icon = VectorIcon::Music;
                    self.draw_vec_icon(
                        icon,
                        pill.rect.x + 13.0,
                        pill.rect.y + pill.rect.height * 0.5,
                        12.0,
                        dark_ink,
                    );
                    let muted_prefix = if track_opt.is_some_and(|t| t.muted) {
                        "🔇 "
                    } else {
                        ""
                    };
                    let lbl = format!("{muted_prefix}{}", pill.label);
                    self.draw_text_ellipsized(
                        &lbl,
                        RectF {
                            x: pill.rect.x + 24.0,
                            y: pill.rect.y,
                            width: (pill.rect.width - 30.0).max(12.0),
                            height: pill.rect.height,
                        },
                        11.5,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        dark_ink,
                        &state.locale,
                    )?;
                }
            } else if pill.rect.width >= 34.0 {
                // Every effect pill gets its Lucide 12px icon + dark ink `#0b1220` label!
                let icon = match pill.kind {
                    TimelinePillKind::Annotation => VectorIcon::MessageSquare,
                    TimelinePillKind::Speed => VectorIcon::Clock,
                    TimelinePillKind::Trim => VectorIcon::Scissors,
                    TimelinePillKind::Zoom => VectorIcon::ZoomIn,
                    TimelinePillKind::Audio => VectorIcon::Music,
                    TimelinePillKind::Clip => VectorIcon::Film,
                    TimelinePillKind::Layout => VectorIcon::PanelsTopLeft,
                    TimelinePillKind::ShaderEffect => VectorIcon::Sparkles,
                };
                self.draw_vec_icon(
                    icon,
                    pill.rect.x + 13.0,
                    pill.rect.y + pill.rect.height * 0.5,
                    12.0,
                    dark_ink,
                );
                let use_tabular = matches!(
                    pill.kind,
                    TimelinePillKind::Zoom | TimelinePillKind::Trim | TimelinePillKind::Speed
                );
                let family = if use_tabular { FontFamilyKind::UiTabular } else { FontFamilyKind::Ui };
                let room = pill.rect.width - 30.0;
                let measured = self.measure_text_width(
                    &pill.label, 12., DWRITE_FONT_WEIGHT_SEMI_BOLD, family, &state.locale,
                );
                if room >= 16. && (!use_tabular || measured + 2. <= room) {
                    self.draw_text_ellipsized(
                        &pill.label,
                        RectF {
                            x: pill.rect.x + 24.0,
                            y: pill.rect.y,
                            width: room,
                            height: pill.rect.height,
                        },
                        12.0,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        family,
                        TextAlignKind::Natural,
                        dark_ink,
                        &state.locale,
                    )?;
                }
            }

            // Resize handles: ONLY visibly drawn when hovered or actively resized (matches v2.5.0 clean idle pills!)
            if pill.kind != TimelinePillKind::Clip {
                let hovered_edge = hover.and_then(|(hx, hy)| {
                    pill_resize_edge_hit(pill.rect, pill.kind, hx, hy)
                });
                let drag_left = matches!(
                    &state.active_drag,
                    Some(ActiveDrag::TimelinePillResizeLeft { id, kind, .. })
                        if id == &pill.id && *kind == pill.kind
                );
                let drag_right = matches!(
                    &state.active_drag,
                    Some(ActiveDrag::TimelinePillResizeRight { id, kind, .. })
                        if id == &pill.id && *kind == pill.kind
                );
                let left_hot = drag_left || hovered_edge == Some(PillEdge::Left);
                let right_hot = drag_right || hovered_edge == Some(PillEdge::Right);
                let roomy = pill.rect.width >= 20.0;

                if left_hot || right_hot {
                    let grip_h = (pill.rect.height - 8.0).clamp(10.0, 14.0);
                    let gy = pill.rect.y + (pill.rect.height - grip_h) * 0.5;
                    let (lx, rx) = if roomy {
                        (pill.rect.x + 3.5, pill.rect.x + pill.rect.width - 6.5)
                    } else {
                        (pill.rect.x - 5.5, pill.rect.x + pill.rect.width + 2.5)
                    };
                    if left_hot {
                        if roomy {
                            self.fill_round(
                                RectF {
                                    x: pill.rect.x,
                                    y: pill.rect.y,
                                    width: 8.0,
                                    height: pill.rect.height,
                                },
                                4.0,
                                &handle_band_b,
                            );
                        }
                        self.fill_round(
                            RectF {
                                x: lx,
                                y: gy,
                                width: 3.0,
                                height: grip_h,
                            },
                            1.5,
                            &handle_hot_b,
                        );
                    }
                    if right_hot {
                        if roomy {
                            self.fill_round(
                                RectF {
                                    x: pill.rect.x + pill.rect.width - 8.0,
                                    y: pill.rect.y,
                                    width: 8.0,
                                    height: pill.rect.height,
                                },
                                4.0,
                                &handle_band_b,
                            );
                        }
                        self.fill_round(
                            RectF {
                                x: rx,
                                y: gy,
                                width: 3.0,
                                height: grip_h,
                            },
                            1.5,
                            &handle_hot_b,
                        );
                    }
                }
            }
        }

        self.draw_level_lines(state, layout, pills, &levels)?;
        drop(track_clip);

        // ── Violet Playhead (`#6c55ff`) + 16×18 Map-Pin Head Overshooting Toolbar ─
        if state.mode == EditorWorkspaceMode::Edit {
            // Always derive playhead X directly from live `state.timeline_sec` in O(1) so
            // cached layouts during live playback and scrubbing never lag behind the playhead!
            let ph_x =
                crate::ui_model::compute_playhead_x(state, layout.scrub_track, layout.rtl).round();
            let head_w = 16.0_f32;
            let head_h = 18.0_f32;
            // Overshoots toolbar bottom border (`timeline_dock.y + 48.0`) upward by 4px (`y = 550..568`)
            let head_top = layout.timeline_dock.y + layout.timeline_toolbar_rect.height - 4.0;
            let head_bot = head_top + head_h;
            let stem_bot = layout.timeline_dock.y + layout.timeline_dock.height - 8.0;

            // Crisp 2px playhead stem matching v2.5.0 (`x=[20, 21]`, no 6px purple halo!)
            self.d2d_context.DrawLine(
                D2D_POINT_2F {
                    x: ph_x,
                    y: head_bot - 1.0,
                },
                D2D_POINT_2F {
                    x: ph_x,
                    y: stem_bot,
                },
                &playhead_b,
                2.0,
                None,
            );

            // Cached map-pin polygon head at origin `(0, 0)` translated via `SetTransform` (`WIN-P0-3`:
            // 0 `CreatePathGeometry` COM allocations per frame!).
            let head_geom = {
                let mut slot = self.playhead_head_geom.borrow_mut();
                if slot.is_none() {
                    if let Ok(geom) = self.d2d_factory.CreatePathGeometry() {
                        if let Ok(sink) = geom.Open() {
                            let x0 = -head_w * 0.5;
                            let x1 = head_w * 0.5;
                            let y_shoulder = head_h * 0.67;
                            let r = 3.5_f32;
                            sink.BeginFigure(
                                D2D_POINT_2F { x: x0 + r, y: 0.0 },
                                D2D1_FIGURE_BEGIN_FILLED,
                            );
                            sink.AddLine(D2D_POINT_2F { x: x1 - r, y: 0.0 });
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                                point1: D2D_POINT_2F { x: x1, y: 0.0 },
                                point2: D2D_POINT_2F { x: x1, y: 0.0 },
                                point3: D2D_POINT_2F { x: x1, y: r },
                            });
                            sink.AddLine(D2D_POINT_2F {
                                x: x1,
                                y: y_shoulder,
                            });
                            sink.AddLine(D2D_POINT_2F { x: 0.0, y: head_h });
                            sink.AddLine(D2D_POINT_2F {
                                x: x0,
                                y: y_shoulder,
                            });
                            sink.AddLine(D2D_POINT_2F { x: x0, y: r });
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                                point1: D2D_POINT_2F { x: x0, y: 0.0 },
                                point2: D2D_POINT_2F { x: x0, y: 0.0 },
                                point3: D2D_POINT_2F { x: x0 + r, y: 0.0 },
                            });
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                            if sink.Close().is_ok() {
                                *slot = Some(geom);
                            }
                        }
                    }
                }
                slot.clone()
            };
            if let Some(geom) = head_geom {
                let mut prev_xf = windows::Foundation::Numerics::Matrix3x2::identity();
                self.d2d_context.GetTransform(&mut prev_xf);
                let xf = windows::Foundation::Numerics::Matrix3x2 {
                    M11: prev_xf.M11,
                    M12: prev_xf.M12,
                    M21: prev_xf.M21,
                    M22: prev_xf.M22,
                    M31: prev_xf.M31 + ph_x * prev_xf.M11 + head_top * prev_xf.M21,
                    M32: prev_xf.M32 + ph_x * prev_xf.M12 + head_top * prev_xf.M22,
                };
                self.d2d_context.SetTransform(&xf);
                self.d2d_context.FillGeometry(&geom, &playhead_b, None);
                self.d2d_context.SetTransform(&prev_xf);
            }
        }

        // ── Bottom Pan/Zoom Navigator Scrollbar (`.tlNav`, sits ON TOP of playhead stem) ─
        if state.mode == EditorWorkspaceMode::Edit {
            let nav_h = 14.0_f32;
            let nav_y = layout.timeline_dock.y + layout.timeline_dock.height - 23.0;
            let nav_rect = RectF {
                x: layout.scrub_track.x,
                y: nav_y,
                width: layout.scrub_track.width,
                height: nav_h,
            };
            let groove_b = self.make_brush(tokens.fg.with_alpha(0.08))?;
            self.fill_round(
                RectF {
                    x: nav_rect.x,
                    y: nav_rect.y + 5.0,
                    width: nav_rect.width,
                    height: 4.0,
                },
                2.0,
                &groove_b,
            );
            let is_full = state.timeline_zoom <= 1.01;
            let thumb_w = crate::ui_model::safe_clamp_size(
                nav_rect.width / state.timeline_zoom.max(1.0),
                36.0,
                nav_rect.width,
            );
            let thumb_x = if max_scroll_s > 0.0 {
                nav_rect.x + ((scroll_s / max_scroll_s) as f32) * (nav_rect.width - thumb_w)
            } else {
                nav_rect.x
            };
            let thumb_rect = RectF {
                x: thumb_x,
                y: nav_rect.y,
                width: thumb_w,
                height: nav_h,
            };
            let base_nav = if is_full {
                desaturate(tokens.playhead, 0.50)
            } else {
                tokens.playhead
            };
            let top_nav = candy_top_color(base_nav, 0.28);
            // Subtle 2px violet drop shadow matching CSS `box-shadow: 0 2px 6px rgba(108,85,255,0.28)`
            let nav_shadow_b = self.make_brush(base_nav.with_alpha(0.24))?;
            self.fill_round(
                RectF {
                    x: thumb_rect.x + 1.0,
                    y: thumb_rect.y + 2.0,
                    width: (thumb_rect.width - 2.0).max(4.0),
                    height: thumb_rect.height,
                },
                7.0,
                &nav_shadow_b,
            );
            if let Some(grad_b) = self.make_linear_gradient_brush(
                D2D_POINT_2F {
                    x: thumb_rect.x,
                    y: thumb_rect.y,
                },
                D2D_POINT_2F {
                    x: thumb_rect.x,
                    y: thumb_rect.y + thumb_rect.height,
                },
                top_nav,
                base_nav,
            ) {
                self.d2d_context.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(thumb_rect),
                        radiusX: 7.0,
                        radiusY: 7.0,
                    },
                    &grad_b,
                );
            } else {
                let nb = self.make_brush(base_nav)?;
                self.fill_round(thumb_rect, 7.0, &nb);
            }
            // Crisp white 3×8px inner end-grips (`.tlNavGrip::before`)
            let grip_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.90))?;
            let gy = thumb_rect.y + (thumb_rect.height - 8.0) * 0.5;
            self.fill_round(
                RectF {
                    x: thumb_rect.x + 3.5,
                    y: gy,
                    width: 3.0,
                    height: 8.0,
                },
                1.5,
                &grip_b,
            );
            self.fill_round(
                RectF {
                    x: thumb_rect.x + thumb_rect.width - 7.5,
                    y: gy,
                    width: 3.0,
                    height: 8.0,
                },
                1.5,
                &grip_b,
            );
        }

        Ok(())
    }

    /// Render a smooth Catmull-Rom cubic Bezier audio waveform (`V4Timeline.tsx#waveformPaths`)
    /// clipped neatly inside `clip_rect`'s rounded bounds.
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_catmull_rom_waveform(
        &self,
        clip_rect: RectF,
        clip_radius: f32,
        wave_rect: RectF,
        peaks: &[f32],
        gain: f32,
        hanging: bool,
        area_brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
        line_brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ) {
        let n = peaks.len();
        if n < 2 || wave_rect.width < 4.0 || wave_rect.height < 4.0 {
            return;
        }
        let mut peaks_hash: u64 = 0xcbf2_9ce4_8422_2325;
        let step = (n / 32).max(1);
        for &pk in peaks.iter().step_by(step) {
            peaks_hash ^= (pk.to_bits() as u64) & 0xffff_ff00;
            peaks_hash = peaks_hash.wrapping_mul(0x100_0000_01b3);
        }
        let cache_key = crate::win_gpu::WaveformCacheKey {
            peaks_len: n,
            peaks_hash,
            wave_rect: [
                (wave_rect.x * 2.0).round() as i32,
                (wave_rect.y * 2.0).round() as i32,
                (wave_rect.width * 2.0).round() as i32,
                (wave_rect.height * 2.0).round() as i32,
            ],
            clip_rect: [
                (clip_rect.x * 2.0).round() as i32,
                (clip_rect.y * 2.0).round() as i32,
                (clip_rect.width * 2.0).round() as i32,
                (clip_rect.height * 2.0).round() as i32,
            ],
            radius_tenths: (clip_radius * 10.0).round() as i32,
            gain_tenths: (gain * 20.0).round() as i32,
        };

        let cached_geoms = {
            let mut guard = self.waveform_cache.borrow_mut();
            if let Some(hit) = guard.get(&cache_key) {
                Some(hit)
            } else {
                let ys: Vec<f32> = peaks
                    .iter()
                    .map(|&pk| {
                        let pct = (pk * gain).clamp(0.0, 1.0);
                        // A floor keeps a silent card readable as sound.
                        wave_rect.y + wave_rect.height * if hanging { pct } else { 1.0 - pct.max(0.08) }
                    })
                    .collect();
                let x_of = |i: f32| wave_rect.x + (i / ((n - 1) as f32)) * wave_rect.width;
                let y_of = |idx: isize| ys[idx.clamp(0, (n - 1) as isize) as usize];
                let clamp_y = |v: f32| v.clamp(wave_rect.y, wave_rect.y + wave_rect.height);

                if let (Ok(area_geom), Ok(line_geom), Ok(clip_geom)) = (
                    self.d2d_factory.CreatePathGeometry(),
                    self.d2d_factory.CreatePathGeometry(),
                    self.d2d_factory
                        .CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                            rect: d2d_rect(clip_rect),
                            radiusX: clip_radius,
                            radiusY: clip_radius,
                        }),
                ) {
                    if let (Ok(asink), Ok(lsink)) = (area_geom.Open(), line_geom.Open()) {
                        let bottom_y = wave_rect.y + if hanging { 0.0 } else { wave_rect.height };
                        let p0 = D2D_POINT_2F {
                            x: x_of(0.0),
                            y: ys[0],
                        };
                        asink.BeginFigure(
                            D2D_POINT_2F {
                                x: wave_rect.x,
                                y: bottom_y,
                            },
                            D2D1_FIGURE_BEGIN_FILLED,
                        );
                        asink.AddLine(p0);
                        lsink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);

                        for i in 0..(n - 1) {
                            let ii = i as isize;
                            let c1y = clamp_y(y_of(ii) + (y_of(ii + 1) - y_of(ii - 1)) / 6.0);
                            let c2y = clamp_y(y_of(ii + 1) - (y_of(ii + 2) - y_of(ii)) / 6.0);
                            let seg = D2D1_BEZIER_SEGMENT {
                                point1: D2D_POINT_2F {
                                    x: x_of(i as f32 + 1.0 / 6.0),
                                    y: c1y,
                                },
                                point2: D2D_POINT_2F {
                                    x: x_of(i as f32 + 5.0 / 6.0),
                                    y: c2y,
                                },
                                point3: D2D_POINT_2F {
                                    x: x_of((i + 1) as f32),
                                    y: ys[i + 1],
                                },
                            };
                            asink.AddBezier(&seg);
                            lsink.AddBezier(&seg);
                        }

                        asink.AddLine(D2D_POINT_2F {
                            x: wave_rect.x + wave_rect.width,
                            y: bottom_y,
                        });
                        asink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        lsink.EndFigure(D2D1_FIGURE_END_OPEN);

                        if asink.Close().is_ok() && lsink.Close().is_ok() {
                            guard.insert(crate::win_gpu::CachedWaveform {
                                key: cache_key,
                                area_geom: area_geom.clone(),
                                line_geom: line_geom.clone(),
                                clip_geom: clip_geom.clone(),
                            });
                            Some((area_geom, line_geom, clip_geom))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
        };

        if let Some((area_geom, line_geom, clip_geom)) = cached_geoms {
            let params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: D2D_RECT_F {
                    left: clip_rect.x,
                    top: clip_rect.y,
                    right: clip_rect.x + clip_rect.width,
                    bottom: clip_rect.y + clip_rect.height,
                },
                geometricMask: std::mem::ManuallyDrop::new(Some(clip_geom.into())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: windows::Foundation::Numerics::Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: Default::default(),
            };
            self.d2d_context.PushLayer(&params, None);
            self.d2d_context.FillGeometry(&area_geom, area_brush, None);
            self.d2d_context
                .DrawGeometry(&line_geom, line_brush, 1.5, None);
            self.d2d_context.PopLayer();
            let _ = std::mem::ManuallyDrop::into_inner(params.geometricMask);
            let _ = std::mem::ManuallyDrop::into_inner(params.opacityBrush);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ruler_ticks_match_v250_1s_spacing_on_12s_fixture_without_overlap() {
        // 12.0s fixture on 1438px canvas (`track_w = 1394px`) -> `pxPerSec = 116.2 >= 76` -> 1.0s step
        let step = choose_ruler_major_step(12.0, 1394.0);
        assert_eq!(step, 1.0);
        assert_eq!(format_ruler_tick(0.0, step), "0:00");
        assert_eq!(format_ruler_tick(1.0, step), "0:01");
        assert_eq!(format_ruler_tick(11.0, step), "0:11");
        assert_eq!(format_ruler_tick(12.0, step), "0:12");

        // Zoomed-in 3.0s span (`pxPerSec = 465`) -> 0.25s step formats with 2 decimals
        let zoomed_step = choose_ruler_major_step(3.0, 1394.0);
        assert_eq!(zoomed_step, 0.25);
        assert_eq!(format_ruler_tick(1.25, zoomed_step), "0:01.25");

        // Long 30-min recording (`pxPerSec = 0.77`) -> 120s step
        let long_step = choose_ruler_major_step(1800.0, 1394.0);
        assert_eq!(long_step, 120.0);
        assert_eq!(format_ruler_tick(600.0, long_step), "10:00");
    }

    #[test]
    fn playhead_needle_tracks_live_timeline_sec_on_cached_layout_during_scrub_and_playback() {
        let mut doc = openscreen_core::document::create_empty_document(
            "playhead-test",
            "Playhead Live Test",
            "2026-12-13T12:00:00Z",
        );
        doc.timeline.clips.push(openscreen_core::document::AxcutClip {
            id: "clip_1".into(),
            asset_id: "asset_1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(20.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 20.0,
            word_refs: Vec::new(),
            origin: openscreen_core::document::RegionOrigin::User,
            reason: "clip".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        let mut state =
            crate::ui_model::EditorPilotState::new(doc, crate::theme::ThemeMode::Dark, "en");
        let gpu = crate::win_gpu::ZeroCopyGpuPipeline::new().expect("ZeroCopyGpuPipeline::new");

        let w: u32 = 1280;
        let h: u32 = 800;
        let dpi: f32 = 96.0;
        // Cache layout at t = 1.0s (simulating warm cached_layout before scrub/playback).
        state.timeline_sec = 1.0;
        let cached_layout = crate::ui_model::compute_editor_layout(&state, w as f32, h as f32);
        let start_x = cached_layout.playhead_x.round() as u32;

        // Now advance state.timeline_sec to 10.0s mid-scrub WITHOUT rebuilding cached_layout!
        state.timeline_sec = 10.0;
        state.active_drag = Some(crate::ui_model::ActiveDrag::TimelineScrub);
        let expected_x =
            crate::ui_model::compute_playhead_x(&state, cached_layout.scrub_track, cached_layout.rtl)
                .round() as u32;
        assert!(
            expected_x > start_x + 300,
            "10.0s playhead must be well right of 1.0s ({expected_x} vs {start_x})"
        );

        let bgra = gpu
            .render_to_bgra_pixels_with_cached_layout(w, h, dpi, &state, &cached_layout, false)
            .expect("render with stale cached_layout during mid-scrub");

        // Sample the playhead stem band (`y = head_bot + 10 .. head_bot + 40`) for violet `#6c55ff`.
        let y_mid = (cached_layout.timeline_dock.y
            + cached_layout.timeline_toolbar_rect.height
            + 26.0)
            .round() as u32;
        let is_violet_at = |px: u32| -> bool {
            let mut hits = 0;
            for dx in -2_i32..=2_i32 {
                let x = (px as i32 + dx).clamp(0, w as i32 - 1) as u32;
                let idx = ((y_mid as usize) * (w as usize) + (x as usize)) * 4;
                let (b, g, r) = (bgra[idx], bgra[idx + 1], bgra[idx + 2]);
                if b > 180 && r > 70 && g < 130 {
                    hits += 1;
                }
            }
            hits > 0
        };

        assert!(
            is_violet_at(expected_x),
            "violet playhead stem must render at live t=10.0s x={expected_x} even with cached layout!"
        );
        assert!(
            !is_violet_at(start_x),
            "violet playhead stem must NOT stay frozen at old t=1.0s x={start_x}!"
        );

        // Also verify RTL coordinate math cleanly.
        let rtl_x =
            crate::ui_model::compute_playhead_x(&state, cached_layout.scrub_track, true);
        let expected_rtl = cached_layout.scrub_track.x + cached_layout.scrub_track.width * 0.5;
        assert!((rtl_x - expected_rtl).abs() < 1.0);
    }
}
