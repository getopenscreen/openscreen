//! Modal dialog & interactive Edit Clip Direct2D overlay painters extracted from win_gpu.rs.

use anyhow::Result;
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{ID2D1SolidColorBrush, D2D1_ELLIPSE};
use windows::Win32::Graphics::DirectWrite::{DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_SEMI_BOLD};

use crate::bitmap_cache::draw_fitted_frame_bitmap;
use crate::theme::RgbaColor;
use crate::ui_model::{
    format_timecode, hit_test_crop_handles, hit_test_edit_clip_trim, ActiveDialog, ActiveDrag,
    EditClipTrimHandle, EditorLayout, EditorPilotState, RectF,
};
use crate::win_gpu::{FontFamilyKind, TextAlignKind, ZeroCopyGpuPipeline};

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
            let dim_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.56))?;
            self.d2d_context.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: layout.width,
                    bottom: layout.height,
                },
                &dim_b,
            );
            self.fill_round(dialog_rect, 14.0, surface_b);
            self.stroke_round(dialog_rect, 14.0, border_hi_b, 1.25);

            let dlg_title = match state.dialog {
                ActiveDialog::Export => {
                    if state.export_format == "gif" {
                        state.tr("settings.export.gifButton", "Export GIF")
                    } else {
                        state.tr("settings.export.videoButton", "Export Video")
                    }
                }
                ActiveDialog::Settings => state.tr("editor.providerSettings.title", "Settings"),
                ActiveDialog::EditClip => {
                    state.tr_bi("editor.editClipDialog.title", "Edit clip", "Éditer le clip")
                }
                ActiveDialog::ManageRecordings => {
                    state.tr("editor.recordingsDialog.title", "Manage recordings")
                }
                ActiveDialog::Shortcuts => state.tr("common.actions.shortcuts", "Keyboard Shortcuts"),
                ActiveDialog::About => state.tr("common.actions.about", "About OpenScreen"),
                ActiveDialog::None => "",
            };
            self.draw_text(
                dlg_title,
                RectF {
                    x: dialog_rect.x + 22.0,
                    y: dialog_rect.y + 14.0,
                    width: dialog_rect.width - 44.0,
                    height: 28.0,
                },
                15.0,
                DWRITE_FONT_WEIGHT_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            if state.dialog == ActiveDialog::EditClip {
                self.draw_edit_clip_canvas(state, layout)?;
            }
            self.draw_panel_controls(state, &layout.dialog_controls)?;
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
            let px_w = (state.edit_clip_crop_w * (state.edit_clip_video_w.max(1) as f32))
                .round()
                .max(1.0) as i32;
            let px_h = (state.edit_clip_crop_h * (state.edit_clip_video_h.max(1) as f32))
                .round()
                .max(1.0) as i32;
            let badge = format!("{px_w} × {px_h}");
            self.draw_crop_box_overlay(pv, crop_r, active_handle, false, Some(&badge))?;
        }

        // 3. Interactive Visual Trim Track (`styles.editClipTrack`)
        if let Some(tr) = layout.edit_clip_trim_track_rect {
            let s1_b = self.make_brush(tokens.surface_1)?;
            let groove_b = self.make_brush(RgbaColor::from_hex(0x0b0f16, 1.0))?;
            let excl_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.56))?;
            let kept_b = self.make_brush(tokens.brand.with_alpha(0.24))?;
            let brand_b = self.make_brush(tokens.brand)?;
            let knob_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.95))?;

            self.fill_round(tr, 8.0, &groove_b);
            self.stroke_round(tr, 8.0, &pv_brd, 1.0);

            let orig = state.edit_clip_orig_dur_sec.max(0.5);
            let sf = (state.edit_clip_source_start_sec / orig).clamp(0.0, 1.0) as f32;
            let ef = (state.edit_clip_source_end_sec / orig).clamp(0.0, 1.0) as f32;
            let pf = (state.edit_clip_playhead_sec / orig).clamp(0.0, 1.0) as f32;

            let sx = tr.x + sf * tr.width;
            let ex = tr.x + ef * tr.width;
            let px = tr.x + pf * tr.width;

            // Subtle time ticks inside groove
            for i in 1..10 {
                let tx = tr.x + (i as f32 / 10.0) * tr.width;
                self.d2d_context.DrawLine(
                    D2D_POINT_2F { x: tx, y: tr.y + tr.height - 9.0 },
                    D2D_POINT_2F { x: tx, y: tr.y + tr.height - 2.0 },
                    &s1_b,
                    1.0,
                    None,
                );
            }

            // Excluded trim bands before `start` and after `end`
            if sx > tr.x + 2.0 {
                self.fill_round(
                    RectF { x: tr.x, y: tr.y, width: sx - tr.x, height: tr.height },
                    6.0,
                    &excl_b,
                );
            }
            if ex < tr.x + tr.width - 2.0 {
                self.fill_round(
                    RectF {
                        x: ex,
                        y: tr.y,
                        width: tr.x + tr.width - ex,
                        height: tr.height,
                    },
                    6.0,
                    &excl_b,
                );
            }

            // Highlighted emerald kept range + top/bottom border
            let kept_r = RectF {
                x: sx,
                y: tr.y + 1.0,
                width: (ex - sx).max(8.0),
                height: tr.height - 2.0,
            };
            self.fill_round(kept_r, 4.0, &kept_b);
            self.stroke_round(kept_r, 4.0, &brand_b, 1.5);

            // Draggable Start & End grips (with highlight when hovered/dragged)
            let trim_hover = state.hover_point.and_then(|(hx, hy)| {
                hit_test_edit_clip_trim(
                    tr,
                    state.edit_clip_source_start_sec,
                    state.edit_clip_source_end_sec,
                    orig,
                    hx,
                    hy,
                )
            });
            let active_trim = match state.active_drag {
                Some(ActiveDrag::EditClipTrim { handle, .. }) => Some(handle),
                _ => trim_hover,
            };
            for (kind, gx) in [
                (EditClipTrimHandle::Start, sx - 5.0),
                (EditClipTrimHandle::End, ex - 5.0),
            ] {
                let is_hi = active_trim == Some(kind);
                let grip_r = RectF {
                    x: gx.clamp(tr.x - 4.0, tr.x + tr.width - 6.0),
                    y: tr.y + 2.0,
                    width: 10.0,
                    height: tr.height - 4.0,
                };
                self.fill_round(
                    grip_r,
                    4.0,
                    if is_hi { &knob_b } else { &brand_b },
                );
                let tick_col = if is_hi { tokens.accent_on } else { tokens.fg_emphasis };
                let tick_b = self.make_brush(tick_col)?;
                self.d2d_context.DrawLine(
                    D2D_POINT_2F { x: grip_r.x + 5.0, y: grip_r.y + 8.0 },
                    D2D_POINT_2F { x: grip_r.x + 5.0, y: grip_r.y + grip_r.height - 8.0 },
                    &tick_b,
                    1.5,
                    None,
                );
            }

            // White playhead needle at `edit_clip_playhead_sec`
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: px, y: tr.y + 1.0 },
                D2D_POINT_2F { x: px, y: tr.y + tr.height - 1.0 },
                &knob_b,
                2.0,
                None,
            );
            self.d2d_context.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: px, y: tr.y + 4.0 },
                    radiusX: 3.5,
                    radiusY: 3.5,
                },
                &knob_b,
            );
        }
        Ok(())
    }

}
