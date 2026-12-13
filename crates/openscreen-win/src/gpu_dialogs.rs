//! Modal dialog & interactive Edit Clip Direct2D overlay painters extracted from win_gpu.rs.

use anyhow::Result;
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, ID2D1SolidColorBrush, D2D1_ELLIPSE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use crate::bitmap_cache::draw_fitted_frame_bitmap;
use crate::lucide_data::VectorIcon;
use crate::theme::RgbaColor;
use crate::ui_model::{
    format_timecode, hit_test_crop_handles, hit_test_edit_clip_trim, ActiveDialog, ActiveDrag,
    EditClipTrimHandle, EditorLayout, EditorPilotState, RectF,
};
use crate::win_gpu::{d2d_rect, FontFamilyKind, TextAlignKind, ZeroCopyGpuPipeline};

impl ZeroCopyGpuPipeline {
    pub(crate) unsafe fn draw_dialog_overlay(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
        surface_b: &ID2D1SolidColorBrush,
        border_hi_b: &ID2D1SolidColorBrush,
    ) -> Result<()> {
        if let Some(dialog_rect) = layout.dialog_panel {
            let tokens = state.tokens();
            // Backdrop dim
            let dim_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.58))?;
            self.d2d_context.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: layout.width,
                    bottom: layout.height,
                },
                &dim_b,
            );
            self.fill_round(dialog_rect, 16.0, surface_b);
            self.stroke_round(dialog_rect, 16.0, border_hi_b, 1.0);

            let (dlg_title, dlg_subtitle, title_icon): (&str, Option<String>, Option<VectorIcon>) =
                match state.dialog {
                    ActiveDialog::Export => (
                        state.tr("editor.topbar.export", "Export"),
                        Some(
                            state
                                .tr("dialogs.export.subtitle", "Save your edit as a video or a GIF")
                                .to_string(),
                        ),
                        None,
                    ),
                    ActiveDialog::Settings => (
                        "AI settings",
                        Some(
                            "Choose a provider. Your keys are stored securely on this computer."
                                .to_string(),
                        ),
                        None,
                    ),
                    ActiveDialog::EditClip => {
                        let fname = state
                            .editing_clip_id
                            .as_deref()
                            .and_then(|cid| state.doc.timeline.clips.iter().find(|c| c.id == cid))
                            .or_else(|| state.doc.timeline.clips.first())
                            .and_then(|c| state.doc.assets.iter().find(|a| a.id == c.asset_id))
                            .map(|a| a.label.clone())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "screen.mp4".to_string());
                        (
                            state.tr_bi("editor.editClipDialog.title", "Edit clip", "Éditer le clip"),
                            Some(fname),
                            None,
                        )
                    }
                    ActiveDialog::ManageRecordings => (
                        state.tr("editor.recordingsDialog.title", "Manage recordings"),
                        None,
                        None,
                    ),
                    ActiveDialog::Shortcuts => (
                        state.tr("common.actions.shortcuts", "Keyboard Shortcuts"),
                        None,
                        Some(VectorIcon::Keyboard),
                    ),
                    ActiveDialog::About => (
                        state.tr("common.actions.about", "About OpenScreen"),
                        None,
                        None,
                    ),
                    ActiveDialog::RecordSourcePicker => (
                        state.tr("editor.rec.selectSource", "Choose what to record"),
                        None,
                        None,
                    ),
                    ActiveDialog::ChatHistory => ("Chat history", None, Some(VectorIcon::Clock)),
                    ActiveDialog::None => ("", None, None),
                };

            let is_compact_title = matches!(state.dialog, ActiveDialog::Shortcuts | ActiveDialog::ChatHistory);
            let title_sz = if is_compact_title { 14.5 } else { 18.0 };
            let title_y = if is_compact_title { dialog_rect.y + 22.0 } else { dialog_rect.y + 24.0 };
            let tx = if let Some(icon) = title_icon {
                self.draw_vec_icon(
                    icon,
                    dialog_rect.x + 32.0,
                    title_y + 13.0,
                    16.0,
                    tokens.brand,
                );
                dialog_rect.x + 48.0
            } else {
                dialog_rect.x + 28.0
            };
            self.draw_text(
                dlg_title,
                RectF {
                    x: tx,
                    y: title_y,
                    width: (dialog_rect.width - 90.0).max(120.0),
                    height: 26.0,
                },
                title_sz,
                if is_compact_title { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_BOLD },
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            if let Some(sub) = dlg_subtitle {
                self.draw_text(
                    &sub,
                    RectF {
                        x: dialog_rect.x + 28.0,
                        y: dialog_rect.y + 52.0,
                        width: (dialog_rect.width - 80.0).max(120.0),
                        height: 20.0,
                    },
                    12.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.muted,
                    &state.locale,
                )?;
            }

            if state.dialog == ActiveDialog::EditClip {
                self.draw_edit_clip_canvas(state, layout)?;
            }

            if let Some(body_r) = layout.dialog_body_rect {
                // Separate fixed chrome (close button + footer) from clipped scrollable body controls
                let mut fixed_ctrls = Vec::new();
                let mut body_ctrls = Vec::new();
                for ctrl in &layout.dialog_controls {
                    let is_fixed = ctrl.id == "dlg.closeX"
                        || ctrl.id.starts_with("dlg.sc.reset")
                        || ctrl.id.starts_with("dlg.sc.cancel")
                        || ctrl.id.starts_with("dlg.sc.save")
                        || ctrl.id.starts_with("dlg.ch.")
                        || ctrl.id.starts_with("src.tab.")
                        || ctrl.id == "src.cancel"
                        || ctrl.id == "src.refresh";
                    if is_fixed {
                        fixed_ctrls.push(ctrl.clone());
                    } else {
                        body_ctrls.push(ctrl.clone());
                    }
                }
                self.draw_panel_controls(state, &fixed_ctrls)?;
                self.d2d_context.PushAxisAlignedClip(
                    &d2d_rect(body_r),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                let body_res = self.draw_panel_controls(state, &body_ctrls);
                self.d2d_context.PopAxisAlignedClip();
                body_res?;

                if layout.dialog_content_height > body_r.height + 2.0 {
                    let max_s = (layout.dialog_content_height - body_r.height).max(1.0);
                    let thumb_h = crate::ui_model::safe_clamp_size(
                        (body_r.height / layout.dialog_content_height.max(1.0)) * body_r.height,
                        28.0,
                        body_r.height,
                    );
                    let frac = (state.dialog_scroll_y / max_s).clamp(0.0, 1.0);
                    let thumb_y = body_r.y + frac * (body_r.height - thumb_h);
                    let thumb_b = self.make_brush(tokens.border_hi.with_alpha(0.65))?;
                    self.fill_round(
                        RectF {
                            x: body_r.x + body_r.width - 7.0,
                            y: thumb_y,
                            width: 4.0,
                            height: thumb_h,
                        },
                        2.0,
                        &thumb_b,
                    );
                }
            } else {
                self.draw_panel_controls(state, &layout.dialog_controls)?;
            }
        }

        Ok(())
    }

    pub(crate) unsafe fn draw_edit_clip_canvas(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
    ) -> Result<()> {
        let tokens = state.tokens();
        let Some(pv) = layout.edit_clip_preview_rect else {
            return Ok(());
        };
        // 1. Dark letterboxed clip preview stage
        let pv_bg = self.make_brush(RgbaColor::from_hex(0x070a0f, 1.0))?;
        let pv_card = self.make_brush(RgbaColor::from_hex(0x131b26, 1.0))?;
        let pv_inner = self.make_brush(RgbaColor::from_hex(0x1b2636, 0.96))?;
        let pv_brd = self.make_brush(tokens.border_hi)?;
        self.fill_round(pv, 10.0, &pv_bg);
        self.stroke_round(pv, 10.0, &pv_brd, 1.0);

        // Real decoded video frame inside `pv` (falls back to schematic window only if unavailable)
        let active_clip_path = state
            .editing_clip_id
            .as_deref()
            .and_then(|cid| state.doc.timeline.clips.iter().find(|c| c.id == cid))
            .or_else(|| state.doc.timeline.clips.first())
            .and_then(|c| state.doc.assets.iter().find(|a| a.id == c.asset_id))
            .map(|a| a.original_path.as_str());
        let mut drew_real_frame = false;
        if let Some(vid_path) = active_clip_path {
            let mut cache = self.bitmap_cache.borrow_mut();
            if let Some(bmp) = cache.get_video_frame_bitmap(
                &self.d2d_context,
                vid_path,
                state.edit_clip_playhead_sec,
                960,
                540,
            ) {
                draw_fitted_frame_bitmap(
                    &self.d2d_context,
                    bmp,
                    pv,
                    8.0,
                    state.edit_clip_rotation_deg.into(),
                    false,
                    false,
                );
                drew_real_frame = true;
            }
        }
        if !drew_real_frame {
            // Simulated video frame fallback when no file video frame could be decoded
            let frame_pad = 8.0_f32;
            let frame_r = RectF {
                x: pv.x + frame_pad,
                y: pv.y + frame_pad,
                width: (pv.width - frame_pad * 2.0).max(24.0),
                height: (pv.height - frame_pad * 2.0).max(24.0),
            };
            self.fill_round(frame_r, 6.0, &pv_card);
            let hdr_y = if state.edit_clip_rotation_deg == 180 {
                frame_r.y + frame_r.height - 22.0
            } else {
                frame_r.y
            };
            self.fill_round(
                RectF { x: frame_r.x, y: hdr_y, width: frame_r.width, height: 22.0 },
                4.0,
                &pv_inner,
            );
            for (i, hex) in [0xff5f57_u32, 0xfebc2e, 0x28c840].iter().enumerate() {
                let b = self.make_brush(RgbaColor::from_hex(*hex, 0.9))?;
                self.d2d_context.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: frame_r.x + 12.0 + (i as f32) * 11.0,
                            y: hdr_y + 11.0,
                        },
                        radiusX: 3.5,
                        radiusY: 3.5,
                    },
                    &b,
                );
            }
            let body_y = if state.edit_clip_rotation_deg == 180 {
                frame_r.y + 12.0
            } else {
                frame_r.y + 34.0
            };
            let card_box = RectF {
                x: frame_r.x + frame_r.width * 0.14,
                y: body_y,
                width: frame_r.width * 0.72,
                height: (frame_r.height - 48.0).max(48.0),
            };
            self.fill_round(card_box, 8.0, &pv_inner);
            let clip_lbl = state
                .editing_clip_id
                .as_deref()
                .unwrap_or("clip");
            self.draw_text(
                &format!(
                    "{} · {} · {}°",
                    clip_lbl,
                    format_timecode(state.edit_clip_playhead_sec),
                    state.edit_clip_rotation_deg
                ),
                card_box,
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Mono,
                TextAlignKind::Center,
                RgbaColor::from_hex(0xe2e8f0, 0.92),
                &state.locale,
            )?;
        }

        // 2. Interactive 8-handle Crop Overlay inside `pv`
        if let Some(crop_r) = layout.edit_clip_crop_rect {
            let active_handle = match state.active_drag {
                Some(ActiveDrag::EditClipCrop { handle, .. }) => Some(handle),
                _ => state
                    .hover_point
                    .and_then(|(hx, hy)| hit_test_crop_handles(crop_r, hx, hy, false)),
            };
            // Exact v2.5.0 `18_edit_clip_open.png`: omit black `1920 × 1080` pill badge inside preview
            self.draw_crop_box_overlay(pv, crop_r, active_handle, false, None)?;
        }

        // 3. Three left-aligned stat columns + endpoints + Interactive Visual Trim Track (`18_edit_clip_open.png`)
        if let Some(tr) = layout.edit_clip_trim_track_rect {
            let orig = state.edit_clip_orig_dur_sec.max(0.5);
            let start = state.edit_clip_source_start_sec;
            let end = state.edit_clip_source_end_sec;
            let final_dur = (end - start).max(0.0);

            let stat_y = tr.y - 64.0;
            for (offset_x, col_w, val_str, lbl_str) in [
                (0.0_f32, 96.0_f32, format_timecode(orig), "Original duration"),
                (
                    102.0_f32,
                    104.0_f32,
                    format!("{}–{}", format_timecode(start), format_timecode(end)),
                    "Trim range",
                ),
                (212.0_f32, 96.0_f32, format_timecode(final_dur), "Final duration"),
            ] {
                let cx = tr.x + offset_x;
                self.draw_text(
                    &val_str,
                    RectF { x: cx, y: stat_y, width: col_w, height: 18.0 },
                    13.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::UiTabular,
                    TextAlignKind::Natural,
                    tokens.fg_emphasis,
                    &state.locale,
                )?;
                self.draw_text(
                    lbl_str,
                    RectF { x: cx, y: stat_y + 18.0, width: col_w, height: 16.0 },
                    11.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.muted,
                    &state.locale,
                )?;
            }

            // `0:00.0` left .. `0:12.0` right above trim track
            self.draw_text(
                &format_timecode(0.0),
                RectF { x: tr.x, y: tr.y - 20.0, width: 72.0, height: 16.0 },
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Mono,
                TextAlignKind::Natural,
                tokens.muted,
                &state.locale,
            )?;
            self.draw_text(
                &format_timecode(orig),
                RectF { x: tr.x + tr.width - 72.0, y: tr.y - 20.0, width: 72.0, height: 16.0 },
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Mono,
                TextAlignKind::Trailing,
                tokens.muted,
                &state.locale,
            )?;

            let groove_b = self.make_brush(if tokens.mode == crate::theme::ThemeMode::Dark {
                RgbaColor::from_hex(0x242930, 1.0)
            } else {
                tokens.surface_2
            })?;
            let kept_b = self.make_brush(tokens.brand)?;
            let kept_glow_b = self.make_brush(tokens.brand.with_alpha(
                if tokens.mode == crate::theme::ThemeMode::Dark { 0.16 } else { 0.08 },
            ))?;
            let knob_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.96))?;
            let ph_b = self.make_brush(tokens.playhead)?;

            self.fill_round(tr, 8.0, &groove_b);

            let sf = (start / orig).clamp(0.0, 1.0) as f32;
            let ef = (end / orig).clamp(0.0, 1.0) as f32;
            let pf = (state.edit_clip_playhead_sec / orig).clamp(0.0, 1.0) as f32;

            let sx = tr.x + sf * tr.width;
            let ex = tr.x + ef * tr.width;
            let px = tr.x + pf * tr.width;

            // Solid mint gradient kept bar matching `18_edit_clip_open.png` & `19_edit_clip_dragged.png`
            let kept_r = RectF {
                x: sx,
                y: tr.y,
                width: (ex - sx).max(8.0),
                height: tr.height,
            };
            self.fill_round(
                RectF {
                    x: kept_r.x,
                    y: kept_r.y + 3.0,
                    width: kept_r.width,
                    height: kept_r.height,
                },
                8.0,
                &kept_glow_b,
            );
            if let Some(lg) = self.make_linear_gradient_brush(
                D2D_POINT_2F { x: kept_r.x, y: kept_r.y },
                D2D_POINT_2F { x: kept_r.x, y: kept_r.y + kept_r.height },
                RgbaColor::from_hex(0x64c99c, 1.0),
                RgbaColor::from_hex(0x1db982, 1.0),
            ) {
                self.d2d_context.FillRoundedRectangle(
                    &windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT {
                        rect: d2d_rect(kept_r),
                        radiusX: 8.0,
                        radiusY: 8.0,
                    },
                    &lg,
                );
            } else {
                self.fill_round(kept_r, 8.0, &kept_b);
            }

            // Draggable Start & End white vertical grips
            let trim_hover = state.hover_point.and_then(|(hx, hy)| {
                hit_test_edit_clip_trim(tr, start, end, orig, hx, hy)
            });
            let active_trim = match state.active_drag {
                Some(ActiveDrag::EditClipTrim { handle, .. }) => Some(handle),
                _ => trim_hover,
            };
            for (kind, gx) in [
                (EditClipTrimHandle::Start, sx + 4.0),
                (EditClipTrimHandle::End, ex - 10.0),
            ] {
                let is_hi = active_trim == Some(kind);
                let grip_r = RectF {
                    x: crate::ui_model::safe_clamp_pos(gx, tr.x + 2.0, tr.x + tr.width - 8.0),
                    y: tr.y + 6.0,
                    width: if is_hi { 5.0 } else { 4.0 },
                    height: tr.height - 12.0,
                };
                self.fill_round(grip_r, 2.0, &knob_b);
            }

            // Clean 2px playhead needle inside trim track (no protruding circle matching `18_edit_clip_open.png`)
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: px, y: tr.y + 1.0 },
                D2D_POINT_2F { x: px, y: tr.y + tr.height - 1.0 },
                &ph_b,
                2.0,
                None,
            );
        }
        Ok(())
    }

}
