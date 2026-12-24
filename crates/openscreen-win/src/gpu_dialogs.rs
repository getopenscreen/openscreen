//! Modal dialog & interactive Edit Clip Direct2D overlay painters extracted from win_gpu.rs.

use anyhow::Result;
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use crate::lucide_data::VectorIcon;
use crate::theme::RgbaColor;
use crate::ui_model::{
    format_timecode, hit_test_crop_handles, hit_test_edit_clip_trim, ActiveDialog, ActiveDrag,
    EditClipTrimHandle, EditorLayout, EditorPilotState, ExportPhase, RectF,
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
            let r_modal = state.design_profile().radii.panel;
            let _ = border_hi_b;
            self.fill_round(dialog_rect, r_modal, surface_b);
            self.stroke_fluent_specular_border(
                dialog_rect,
                r_modal,
                &tokens,
                state.accessibility,
                true,
            )?;

            let (dlg_title, dlg_subtitle, title_icon): (&str, Option<String>, Option<VectorIcon>) =
                match state.dialog {
                    ActiveDialog::Export => (
                        state.tr("editor.topbar.export", "Export"),
                        Some(
                            state
                                .tr("editor.exportDialog.subtitle", "Save your edit as a video or a GIF")
                                .to_string(),
                        ),
                        None,
                    ),
                    ActiveDialog::Settings => (
                        if state.locale.starts_with("fr") { "Paramètres IA" } else { "AI Settings" },
                        Some(
                            match state.settings_tab {
                                crate::ui_model::SettingsTab::Llm
                                | crate::ui_model::SettingsTab::SafeStorageMigration => {
                                    "Choose your AI chat provider and model. Keys stay encrypted on this device."
                                }
                                crate::ui_model::SettingsTab::VoiceLipSync => {
                                    if let Some(need) = crate::narration_media::setup_needed(state) {
                                        crate::narration_media::hint(need, state)
                                    } else if state.locale.starts_with("fr") {
                                        "Le lip-sync utilise la caméra du clip ou, si elle manque, votre vidéo de référence."
                                    } else {
                                        "Lip-sync uses the clip’s camera first, then your reference video if the clip has no camera."
                                    }
                                }
                                crate::ui_model::SettingsTab::AudioStt => {
                                    "Local Whisper speech-to-text models, default language, and custom terms."
                                }
                                crate::ui_model::SettingsTab::Mcp => {
                                    "Connect Claude Code, Codex, and local MCP clients over loopback HTTP."
                                }
                            }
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
                        state.tr("shortcuts.title", "Keyboard Shortcuts"),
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
                    ActiveDialog::TranscriptReview => (
                        crate::transcript_review::title(state), None, None,
                    ),
                    ActiveDialog::UnsavedChanges => (
                        state.tr("dialogs.unsavedChanges.title", "Unsaved changes"), None, None,
                    ),
                    ActiveDialog::OpenProject => ("Open project", None, Some(VectorIcon::FolderOpen)),
                    ActiveDialog::NewProject => ("New project", None, None),
                    ActiveDialog::ElevenLabsSetupGuide => (
                        "ElevenLabs API Key Setup",
                        Some("Create a scoped key with the exact permissions OpenScreen uses.".to_string()),
                        None,
                    ),
                    ActiveDialog::AvatarScriptStudio => {
                        let is_fr = state.locale.to_ascii_lowercase().starts_with("fr");
                        let clip_label = state
                            .avatar_studio_clip_id
                            .as_deref()
                            .and_then(|cid| state.doc.timeline.clips.iter().find(|c| c.id == cid))
                            .and_then(|c| state.doc.assets.iter().find(|a| a.id == c.asset_id))
                            .map(|a| {
                                std::path::Path::new(&a.original_path)
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or(&a.label)
                                    .to_owned()
                            })
                            .unwrap_or_else(|| "Clip".to_owned());
                        let sub = if is_fr {
                            format!(
                                "{clip_label} ({}) · Placez vos blocs de parole — les silences sont comblés par votre boucle Idle.",
                                format_timecode(state.avatar_studio_clip_dur_sec)
                            )
                        } else {
                            format!(
                                "{clip_label} ({}) · Place speech cues on the clip timeline — silent gaps automatically fill with your Idle Loop.",
                                format_timecode(state.avatar_studio_clip_dur_sec)
                            )
                        };
                        (
                            if is_fr {
                                "Timeline Script Avatar"
                            } else {
                                "Avatar Script Timeline"
                            },
                            Some(sub),
                            Some(VectorIcon::Sparkles),
                        )
                    }
                    ActiveDialog::None => ("", None, None),
                };

            let is_compact_title = matches!(
                state.dialog,
                ActiveDialog::Shortcuts
                    | ActiveDialog::ChatHistory
                    | ActiveDialog::UnsavedChanges
                    | ActiveDialog::NewProject
            );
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
            } else if state.dialog == ActiveDialog::AvatarScriptStudio {
                self.draw_avatar_script_studio_canvas(state, layout, dialog_rect)?;
            } else if state.dialog == ActiveDialog::Export {
                if let Some(body_r) = layout.dialog_body_rect {
                    if layout.dialog_content_height > body_r.height + 2.0 {
                        let div_y = dialog_rect.y + dialog_rect.height - 66.0;
                        let div_b = self.make_brush(tokens.border)?;
                        self.d2d_context.DrawLine(
                            D2D_POINT_2F { x: dialog_rect.x + 20.0, y: div_y },
                            D2D_POINT_2F { x: dialog_rect.x + dialog_rect.width - 20.0, y: div_y },
                            &div_b,
                            1.0,
                            None,
                        );
                    }
                }
            } else if state.dialog == ActiveDialog::Settings {
                // Sleek segmented 4-tab bar track behind `dlg.set.tab.*`
                let track_r = RectF {
                    x: dialog_rect.x + 24.0,
                    y: dialog_rect.y + 80.0,
                    width: (dialog_rect.width - 48.0).max(200.0),
                    height: 38.0,
                };
                let track_bg = self.make_brush(tokens.surface_2)?;
                let track_bd = self.make_brush(tokens.border)?;
                self.fill_round(track_r, 11.0, &track_bg);
                self.stroke_round(track_r, 11.0, &track_bd, 1.0);
                // Subtle framed content compartment card behind scrollable tab body
                if let Some(body_r) = layout.dialog_body_rect {
                    let card_r = RectF {
                        x: dialog_rect.x + 20.0,
                        y: body_r.y - 2.0,
                        width: (dialog_rect.width - 40.0).max(200.0),
                        height: (body_r.height + 4.0).max(120.0),
                    };
                    let card_bg = self.make_brush(tokens.surface_2.with_alpha(0.32))?;
                    self.fill_round(card_r, 12.0, &card_bg);
                    self.stroke_round(card_r, 12.0, &track_bd, 1.0);
                }
            } else if state.dialog == ActiveDialog::ElevenLabsSetupGuide {
                let div_y = dialog_rect.y + dialog_rect.height - 56.0;
                let div_b = self.make_brush(tokens.border)?;
                self.d2d_context.DrawLine(
                    D2D_POINT_2F { x: dialog_rect.x + 20.0, y: div_y },
                    D2D_POINT_2F { x: dialog_rect.x + dialog_rect.width - 20.0, y: div_y },
                    &div_b,
                    1.0,
                    None,
                );
            }

            if let Some(body_r) = layout.dialog_body_rect {
                // Separate fixed chrome (close button + tab bar + footer) from clipped scrollable body controls
                let mut fixed_ctrls = Vec::new();
                let mut body_ctrls = Vec::new();
                for ctrl in &layout.dialog_controls {
                    if crate::ui_model::is_dialog_fixed_control(&ctrl.id) {
                        fixed_ctrls.push(ctrl.clone());
                    } else {
                        body_ctrls.push(ctrl.clone());
                    }
                }
                self.d2d_context.PushAxisAlignedClip(
                    &d2d_rect(body_r),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                let extras_res = if state.dialog == ActiveDialog::Export {
                    let max_s = (layout.dialog_content_height - body_r.height).max(0.0);
                    let scroll_y = state.dialog_scroll_y.clamp(0.0, max_s);
                    self.draw_export_dialog_extras(state, dialog_rect, scroll_y)
                } else {
                    Ok(())
                };
                let body_res = self.draw_panel_controls(state, &body_ctrls);
                self.d2d_context.PopAxisAlignedClip();
                extras_res?;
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
                // Last, so a menu floating over the body covers its text.
                self.draw_panel_controls(state, &fixed_ctrls)?;
            } else {
                self.draw_panel_controls(state, &layout.dialog_controls)?;
            }

            if state.dialog == ActiveDialog::Settings && state.settings_sync_help_open {
                let anchor = layout
                    .dialog_controls
                    .iter()
                    .find(|c| c.id == "dlg.set.tts.syncHelp")
                    .map(|c| c.rect);
                let pop = crate::ui_model::settings_sync_help_popover_rect(dialog_rect, anchor);
                let sh_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.36))?;
                self.fill_round(
                    RectF { x: pop.x + 2.0, y: pop.y + 6.0, width: pop.width, height: pop.height },
                    10.0,
                    &sh_b,
                );
                let bg = self.make_brush(tokens.surface_1)?;
                let brd = self.make_brush(tokens.brand.with_alpha(0.60))?;
                self.fill_round(pop, 10.0, &bg);
                self.stroke_round(pop, 10.0, &brd, 1.2);
                let fr = state.locale.starts_with("fr");
                let title = if fr {
                    "Modes de synchronisation webcam"
                } else {
                    "Webcam sync modes"
                };
                let body = if fr {
                    "Aller-retour : lit la webcam d'avant en arrière si la voix est plus longue (recommandé).\nBoucle : répète le clip webcam depuis le début.\nArrêt : coupe à la durée la plus courte sans boucler."
                } else {
                    "Bounce: plays your webcam forward and back when speech is longer (recommended).\nLoop: repeats the webcam segment from the start.\nCut off: stops at the shorter duration without looping."
                };
                self.draw_text(
                    title,
                    RectF { x: pop.x + 12.0, y: pop.y + 10.0, width: pop.width - 24.0, height: 18.0 },
                    12.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.fg_emphasis,
                    &state.locale,
                )?;
                self.draw_text(
                    body,
                    RectF { x: pop.x + 12.0, y: pop.y + 32.0, width: pop.width - 24.0, height: pop.height - 40.0 },
                    11.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.muted,
                    &state.locale,
                )?;
            }
        }

        Ok(())
    }

    pub(crate) unsafe fn draw_export_dialog_extras(
        &self,
        state: &EditorPilotState,
        panel: RectF,
        scroll_y: f32,
    ) -> Result<()> {
        let tokens = state.tokens();
        let ix = panel.x + 28.0;
        let iw = panel.width - 56.0;
        let is_gif = state.export_format == "gif";
        // Match exact vertical cursor in `dialogs_layout.rs` via shared anchor helper:
        // MP4: 91 + 64 + 23 + 67 + 23 + 45 = 313
        // GIF: 91 + 64 + 23 + 45 + 23 + 116 + 36 + 26 = 424
        let mut y = panel.y + crate::dialogs_layout::export_status_anchor_y(is_gif) - scroll_y;

        if state.export_used_cpu_compositor && state.export_phase != ExportPhase::Done {
            let banner_r = RectF { x: ix, y, width: iw, height: 30.0 };
            let bg = self.make_brush(RgbaColor::from_hex(0xf59e0b, 0.14))?;
            let brd = self.make_brush(RgbaColor::from_hex(0xf59e0b, 0.50))?;
            self.fill_round(banner_r, 8.0, &bg);
            self.stroke_round(banner_r, 8.0, &brd, 1.0);
            self.draw_text(
                "Using CPU software compositor (WARP fallback) — export may take longer.",
                RectF { x: banner_r.x + 12.0, y: banner_r.y + 6.0, width: banner_r.width - 24.0, height: 18.0 },
                11.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                RgbaColor::from_hex(0xfbbf24, 0.96),
                &state.locale,
            )?;
            y += 38.0;
        }

        let card_y = y + 6.0;
        match state.export_phase {
            ExportPhase::Idle => {}
            ExportPhase::Configuring | ExportPhase::Rendering | ExportPhase::Writing => {
                let card = RectF { x: ix, y: card_y, width: iw, height: 68.0 };
                let bg = self.make_brush(tokens.surface_2)?;
                let brd = self.make_brush(tokens.border_hi)?;
                self.fill_round(card, 10.0, &bg);
                self.stroke_round(card, 10.0, &brd, 1.0);

                let total = state.export_total_frames.max(1);
                let cur = state.export_current_frame.min(total);
                let pct = match state.export_phase {
                    ExportPhase::Configuring => 0.0_f32,
                    ExportPhase::Writing => 99.0_f32,
                    ExportPhase::Rendering => {
                        ((cur as f64 / total as f64) * 100.0).clamp(0.0, 99.0) as f32
                    }
                    _ => 0.0,
                };
                let fr = state.locale.starts_with("fr");
                let phase_lbl = if state.export_cancel_pending {
                    if fr { "Annulation de l’export…" } else { "Cancelling export…" }
                } else {
                    match state.export_phase {
                        ExportPhase::Configuring => state.tr("editor.exportDialog.starting", "Getting ready…"),
                        ExportPhase::Rendering => {
                            if is_gif {
                                state.tr("editor.exportDialog.renderingGif", "Rendering GIF…")
                            } else {
                                state.tr("editor.exportDialog.renderingFrames", "Rendering video…")
                            }
                        }
                        ExportPhase::Writing => state.tr("editor.exportDialog.writingFile", "Finalizing file…"),
                        _ => "",
                    }
                };
                self.draw_text(
                    phase_lbl,
                    RectF { x: card.x + 14.0, y: card.y + 10.0, width: card.width - 90.0, height: 18.0 },
                    12.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.fg_emphasis,
                    &state.locale,
                )?;
                self.draw_text(
                    &format!("{pct:.0}%"),
                    RectF { x: card.x + card.width - 74.0, y: card.y + 10.0, width: 60.0, height: 18.0 },
                    12.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::UiTabular,
                    TextAlignKind::Trailing,
                    tokens.brand,
                    &state.locale,
                )?;

                // 8px progress track + brand fill
                let track = RectF {
                    x: card.x + 14.0,
                    y: card.y + 33.0,
                    width: (card.width - 28.0).max(20.0),
                    height: 8.0,
                };
                let track_bg = self.make_brush(tokens.border)?;
                let fill_b = self.make_brush(tokens.brand)?;
                self.fill_round(track, 4.0, &track_bg);
                let fill_w = (track.width * (pct / 100.0).clamp(0.0, 1.0)).max(if pct > 0.5 { 6.0 } else { 0.0 });
                if fill_w > 0.5 {
                    self.fill_round(
                        RectF { x: track.x, y: track.y, width: fill_w, height: track.height },
                        4.0,
                        &fill_b,
                    );
                }

                // Detail + ETA row
                let detail = if state.export_phase == ExportPhase::Configuring {
                    state.tr("editor.exportDialog.preparingEncoder", "Preparing timeline and encoder…").to_string()
                } else if state.export_phase == ExportPhase::Writing {
                    let elapsed = openscreen_core::export::format_elapsed_short(state.export_elapsed_sec);
                    if fr {
                        format!("{total} images · Durée du rendu {elapsed}")
                    } else {
                        format!("Frame {total} of {total} · Elapsed {elapsed}")
                    }
                } else if cur > 0 && state.export_elapsed_sec >= 0.4 {
                    let fps_rate = (cur as f64) / state.export_elapsed_sec.max(0.05);
                    let rem_frames = total.saturating_sub(cur) as f64;
                    let eta_s = if fps_rate > 0.01 { rem_frames / fps_rate } else { 0.0 };
                    if eta_s < 1.5 {
                        if fr {
                            format!("{cur} / {total} images · Presque terminé")
                        } else {
                            format!("Frame {cur} of {total} · Almost done")
                        }
                    } else {
                        state.tr("editor.exportDialog.framesEta", "Frame {{current}} of {{total}} · about {{eta}}s left")
                            .replace("{{current}}", &cur.to_string())
                            .replace("{{total}}", &total.to_string())
                            .replace("{{eta}}", &format!("{eta_s:.0}"))
                    }
                } else {
                    format!("{cur} / {total} · {}", state.tr("editor.exportDialog.starting", "Getting ready…"))
                };
                self.draw_text(
                    &detail,
                    RectF { x: card.x + 14.0, y: card.y + 46.0, width: card.width - 28.0, height: 16.0 },
                    11.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::UiTabular,
                    TextAlignKind::Natural,
                    tokens.muted,
                    &state.locale,
                )?;
            }
            ExportPhase::Done => {
                let card = RectF { x: ix, y: card_y, width: iw, height: 92.0 };
                let bg = self.make_brush(RgbaColor::from_hex(0x10b981, 0.11))?;
                let brd = self.make_brush(tokens.brand.with_alpha(0.55))?;
                self.fill_round(card, 10.0, &bg);
                self.stroke_round(card, 10.0, &brd, 1.0);

                let path_str = state
                    .export_last_output_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| "export.mp4".into());
                let size_str = if state.export_output_bytes >= 1024 * 1024 {
                    format!("{:.1} MB", (state.export_output_bytes as f64) / (1024.0 * 1024.0))
                } else if state.export_output_bytes > 0 {
                    format!("{:.0} KB", (state.export_output_bytes as f64) / 1024.0)
                } else {
                    String::new()
                };
                let video_hms = crate::dialogs_layout::format_hms(state.export_video_duration_s);
                let wall_hms = crate::dialogs_layout::format_hms(state.export_elapsed_sec);
                let of_label = if is_gif {
                    if state.locale.starts_with("fr") {
                        "de GIF exporté en"
                    } else {
                        "of GIF exported in"
                    }
                } else {
                    state.tr("editor.exportDialog.exportedVideoOf", "of video exported in")
                };
                let recap_str = format!("{video_hms} {of_label} {wall_hms}");
                let meta_str = if size_str.is_empty() {
                    recap_str
                } else {
                    format!("{recap_str} · {size_str}")
                };

                self.draw_text(
                    if is_gif {state.tr("editor.exportDialog.exportedGif","GIF exported")} else {state.tr("editor.exportDialog.exportedVideo","Video exported")},
                    RectF { x: card.x + 16.0, y: card.y + 10.0, width: card.width * 0.36, height: 18.0 },
                    13.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.brand,
                    &state.locale,
                )?;
                self.draw_text(
                    &meta_str,
                    RectF { x: card.x + card.width * 0.34, y: card.y + 11.0, width: card.width * 0.66 - 16.0, height: 16.0 },
                    11.5,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    FontFamilyKind::UiTabular,
                    TextAlignKind::Trailing,
                    tokens.muted,
                    &state.locale,
                )?;
                self.draw_text(
                    &format!("{} {path_str}",state.tr("editor.exportDialog.savedTo","Saved to")),
                    RectF { x: card.x + 16.0, y: card.y + 30.0, width: card.width - 32.0, height: 16.0 },
                    11.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.fg,
                    &state.locale,
                )?;

                if state.export_star_prompt_visible {
                    let star_card = RectF { x: ix, y: card_y + 102.0, width: iw, height: 70.0 };
                    let sbg = self.make_brush(tokens.surface_2)?;
                    let sbrd = self.make_brush(tokens.border_hi)?;
                    self.fill_round(star_card, 10.0, &sbg);
                    self.stroke_round(star_card, 10.0, &sbrd, 1.0);
                    self.draw_text(
                        state.tr("editor.exportDialog.starPrompt","OpenScreen is free and MIT licensed. A star on GitHub helps other people find it."),
                        RectF { x: star_card.x + 16.0, y: star_card.y + 10.0, width: star_card.width - 32.0, height: 18.0 },
                        12.0,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.fg_emphasis,
                        &state.locale,
                    )?;
                }
            }
            ExportPhase::Error => {
                let card = RectF { x: ix, y: card_y, width: iw, height: 52.0 };
                let bg = self.make_brush(RgbaColor::from_hex(0xef4444, 0.12))?;
                let brd = self.make_brush(RgbaColor::from_hex(0xef4444, 0.55))?;
                self.fill_round(card, 10.0, &bg);
                self.stroke_round(card, 10.0, &brd, 1.0);
                self.draw_text(
                    "Export failed",
                    RectF { x: card.x + 14.0, y: card.y + 8.0, width: card.width - 28.0, height: 18.0 },
                    12.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    RgbaColor::from_hex(0xf87171, 1.0),
                    &state.locale,
                )?;
                let msg = state
                    .export_error_message
                    .as_deref()
                    .unwrap_or("An error occurred during export.");
                self.draw_text(
                    msg,
                    RectF { x: card.x + 14.0, y: card.y + 28.0, width: card.width - 28.0, height: 18.0 },
                    11.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.fg,
                    &state.locale,
                )?;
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

        // Zero-copy D3D11VA decoded clip frame from `AsyncVideoWorker` (rotation already applied on GPU, `#201`).
        let mut drew_real_frame = false;
        if let Some(bmp) = self.latest_edit_clip_d2d_bitmap() {
            self.bitmap_cache
                .borrow_mut()
                .draw_fitted_frame(&self.d2d_context, &bmp, pv, 8.0, 0, false, false);
            drew_real_frame = true;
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
            // Native Windows caption glyphs (minimize, maximize, close) on the right edge.
            let win_btn_col = tokens.muted.with_alpha(0.85);
            let win_btn_w = 20.0_f32;
            let right_edge = frame_r.x + frame_r.width - 4.0;
            for (i, glyph) in ["\u{2014}", "\u{25A1}", "\u{00D7}"].iter().enumerate() {
                let bx = right_edge - ((3 - i) as f32) * win_btn_w;
                self.draw_text(
                    glyph,
                    RectF { x: bx, y: hdr_y, width: win_btn_w, height: 22.0 },
                    9.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Center,
                    win_btn_col,
                    &state.locale,
                )?;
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
            let col = (tr.width - 96.).max(216.) / 3.;
            for (offset_x, col_w, val_str, lbl_str) in [
                (0.0_f32, col - 6., format_timecode(orig), state.tr("editor.editClipDialog.originalDuration", "Original duration")),
                (
                    col,
                    col - 6.,
                    format!("{}–{}", format_timecode(start), format_timecode(end)),
                    state.tr("editor.editClipDialog.trimRange", "Trim range"),
                ),
                (2. * col, col - 6., format_timecode(final_dur), state.tr("editor.editClipDialog.duration", "Final duration")),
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

    pub(crate) unsafe fn draw_avatar_script_studio_canvas(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
        dialog_rect: RectF,
    ) -> Result<()> {
        let tokens = state.tokens();
        let is_fr = state.locale.to_ascii_lowercase().starts_with("fr");
        let ix = dialog_rect.x + 26.0;
        let iw = dialog_rect.width - 52.0;
        let footer_y = dialog_rect.y + dialog_rect.height - 58.0;
        let tl_y = footer_y - 148.0 - 12.0;
        let mid_y = dialog_rect.y + 84.0;
        let mid_h = (tl_y - mid_y - 16.0).max(180.0);
        let col_gap = 20.0_f32;
        let left_w = ((iw - col_gap) * 0.56).round();
        let right_x = ix + left_w + col_gap;
        let right_w = (iw - left_w - col_gap).max(260.0);

        let border_b = self.make_brush(tokens.border)?;
        let border_hi_b = self.make_brush(tokens.border_hi)?;

        // 1. Elevated compartment card behind the right-column Speech Cue Editor + footer divider
        let editor_card = RectF {
            x: right_x,
            y: mid_y,
            width: right_w,
            height: mid_h,
        };
        let card_bg = self.make_brush(tokens.surface_2.with_alpha(0.45))?;
        self.fill_round(editor_card, 12.0, &card_bg);
        self.stroke_round(editor_card, 12.0, &border_b, 1.0);

        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: dialog_rect.x + 20.0, y: footer_y },
            D2D_POINT_2F { x: dialog_rect.x + dialog_rect.width - 20.0, y: footer_y },
            &border_b,
            1.0,
            None,
        );

        // 2. Left-column 16:9 live clip preview + mini Avatar PiP state badge (Speaking vs Idle)
        let active_cue = state.avatar_studio_active_cue_at(state.avatar_studio_playhead_sec);
        if let Some(pv) = layout.edit_clip_preview_rect {
            let pv_bg = self.make_brush(RgbaColor::from_hex(0x070a0f, 1.0))?;
            let pv_card = self.make_brush(RgbaColor::from_hex(0x131b26, 1.0))?;
            self.fill_round(pv, 10.0, &pv_bg);
            self.stroke_round(pv, 10.0, &border_hi_b, 1.0);

            let mut drew_real_frame = false;
            if let Some(bmp) = self.latest_edit_clip_d2d_bitmap() {
                self.bitmap_cache
                    .borrow_mut()
                    .draw_fitted_frame(&self.d2d_context, &bmp, pv, 8.0, 0, false, false);
                drew_real_frame = true;
            }
            if !drew_real_frame {
                let inner = RectF {
                    x: pv.x + 8.0,
                    y: pv.y + 8.0,
                    width: (pv.width - 16.0).max(24.0),
                    height: (pv.height - 16.0).max(24.0),
                };
                self.fill_round(inner, 6.0, &pv_card);
                self.draw_text(
                    &format!(
                        "{} · {}",
                        if is_fr { "Aperçu du clip" } else { "Clip preview" },
                        format_timecode(state.avatar_studio_playhead_sec)
                    ),
                    inner,
                    13.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Mono,
                    TextAlignKind::Center,
                    RgbaColor::from_hex(0xe2e8f0, 0.85),
                    &state.locale,
                )?;
            }

            // Bottom-right mini Avatar PiP preview badge showing live Speaking vs Idle state
            let pip_sz = (pv.width * 0.19).clamp(60.0, 92.0).round();
            let pip_r = RectF {
                x: pv.x + pv.width - pip_sz - 14.0,
                y: pv.y + pv.height - pip_sz - 14.0,
                width: pip_sz,
                height: pip_sz,
            };
            let pip_bg = self.make_brush(RgbaColor::from_hex(0x0f172a, 0.92))?;
            self.fill_round(pip_r, 12.0, &pip_bg);
            let mut drew_portrait = false;
            if let Some(pp) = state.avatar_profile.portrait_path.as_deref() {
                if !pp.trim().is_empty() {
                    let mut cache = self.bitmap_cache.borrow_mut();
                    if let Some(bmp) = cache
                        .get_file_bitmap(&self.d2d_context, std::path::Path::new(pp))
                        .cloned()
                    {
                        cache.draw_rounded_cover(&self.d2d_context, &bmp, pip_r, 12.0);
                        drew_portrait = true;
                    }
                }
            }
            if !drew_portrait {
                self.draw_vec_icon(
                    VectorIcon::Camera,
                    pip_r.x + pip_r.width * 0.5,
                    pip_r.y + pip_r.height * 0.44,
                    22.0,
                    if active_cue.is_some() { tokens.brand } else { tokens.muted },
                );
            }
            let ring_col = if active_cue.is_some() {
                tokens.brand
            } else {
                RgbaColor::from_hex(0x94a3b8, 0.72)
            };
            let ring_b = self.make_brush(ring_col)?;
            self.stroke_round(
                pip_r,
                12.0,
                &ring_b,
                if active_cue.is_some() { 2.5 } else { 1.5 },
            );
            let tag_r = RectF {
                x: pip_r.x + 5.0,
                y: pip_r.y + pip_r.height - 20.0,
                width: pip_r.width - 10.0,
                height: 15.0,
            };
            let tag_bg = self.make_brush(if active_cue.is_some() {
                tokens.brand.with_alpha(0.88)
            } else {
                RgbaColor::from_hex(0x0f172a, 0.84)
            })?;
            self.fill_round(tag_r, 5.0, &tag_bg);
            let tag_txt = if active_cue.is_some() {
                if is_fr { "PAROLE" } else { "SPEAKING" }
            } else {
                "IDLE"
            };
            self.draw_text(
                tag_txt,
                tag_r,
                9.0,
                DWRITE_FONT_WEIGHT_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                if active_cue.is_some() {
                    tokens.accent_on
                } else {
                    RgbaColor::from_hex(0xcbd5e1, 0.92)
                },
                &state.locale,
            )?;
        }

        // 3. Bottom Interactive Clip Avatar Timeline (ruler + Idle Loop bands + dynamic speech pills + playhead)
        if let Some(tr) = layout.avatar_studio_track_rect {
            let scale_dur = layout.avatar_studio_scale_dur_sec.max(1.0);
            let clip_dur = state.avatar_studio_clip_dur_sec.max(1.0);
            let ruler_h = 26.0_f32;
            let lane_y = tr.y + ruler_h;
            let lane_h = (tr.height - ruler_h).max(40.0);

            let track_bg = self.make_brush(tokens.surface_2)?;
            self.fill_round(tr, 10.0, &track_bg);
            self.stroke_round(tr, 10.0, &border_b, 1.0);

            // Ruler header background & separator
            let ruler_bg = self.make_brush(tokens.surface_1.with_alpha(0.75))?;
            self.fill_round(
                RectF { x: tr.x + 1.0, y: tr.y + 1.0, width: tr.width - 2.0, height: ruler_h - 1.0 },
                9.0,
                &ruler_bg,
            );
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: tr.x + 1.0, y: lane_y },
                D2D_POINT_2F { x: tr.x + tr.width - 1.0, y: lane_y },
                &border_b,
                1.0,
                None,
            );

            // Adaptive ruler timecode ticks
            let step_sec: f64 = if scale_dur <= 10.0 {
                1.0
            } else if scale_dur <= 24.0 {
                2.0
            } else if scale_dur <= 60.0 {
                5.0
            } else if scale_dur <= 140.0 {
                10.0
            } else {
                30.0
            };
            let tick_b = self.make_brush(tokens.border_hi.with_alpha(0.75))?;
            let mut t = 0.0_f64;
            let mut guard = 0_u32;
            while t <= scale_dur + 0.001 && guard < 120 {
                guard += 1;
                let tx = tr.x + ((t / scale_dur) as f32) * tr.width;
                self.d2d_context.DrawLine(
                    D2D_POINT_2F { x: tx, y: lane_y - 6.0 },
                    D2D_POINT_2F { x: tx, y: lane_y },
                    &tick_b,
                    1.0,
                    None,
                );
                if tx + 34.0 <= tr.x + tr.width {
                    self.draw_text(
                        &format_timecode(t),
                        RectF { x: tx + 4.0, y: tr.y + 4.0, width: 44.0, height: 16.0 },
                        10.0,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::UiTabular,
                        TextAlignKind::Natural,
                        tokens.muted,
                        &state.locale,
                    )?;
                }
                t += step_sec;
            }

            // Overflow tint past original clip duration (when speech extends past screen EOF)
            if scale_dur > clip_dur + 0.05 {
                let end_x = tr.x + ((clip_dur / scale_dur) as f32) * tr.width;
                let ov_r = RectF {
                    x: end_x,
                    y: lane_y + 1.0,
                    width: (tr.x + tr.width - end_x - 1.0).max(0.0),
                    height: lane_h - 2.0,
                };
                let ov_b = self.make_brush(RgbaColor::from_hex(0xf59e0b, 0.10))?;
                let ov_line = self.make_brush(RgbaColor::from_hex(0xf59e0b, 0.65))?;
                self.d2d_context.FillRectangle(&d2d_rect(ov_r), &ov_b);
                self.d2d_context.DrawLine(
                    D2D_POINT_2F { x: end_x, y: tr.y + 2.0 },
                    D2D_POINT_2F { x: end_x, y: tr.y + tr.height - 2.0 },
                    &ov_line,
                    1.5,
                    None,
                );
            }

            // Visual Idle Loop bands filling every silent gap before / between / after speech pills
            let mut spans: Vec<(f32, f32)> = layout
                .avatar_studio_cue_rects
                .iter()
                .map(|(_, r)| (r.x, r.x + r.width))
                .collect();
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));

            let lane_pad_y = lane_y + 14.0;
            let idle_h = (lane_h - 28.0).max(24.0);
            let idle_fill = self.make_brush(RgbaColor::from_hex(0x64748b, 0.14))?;
            let idle_brd = self.make_brush(RgbaColor::from_hex(0x64748b, 0.34))?;
            let mut cursor_x = tr.x + 6.0;
            let track_right = tr.x + tr.width - 6.0;
            let mut gaps: Vec<(f32, f32)> = Vec::new();
            for (sx, ex) in &spans {
                if *sx - cursor_x >= 10.0 {
                    gaps.push((cursor_x, (*sx - 3.0).max(cursor_x)));
                }
                cursor_x = cursor_x.max(*ex + 3.0);
            }
            if track_right - cursor_x >= 10.0 {
                gaps.push((cursor_x, track_right));
            }
            for (gx0, gx1) in gaps {
                let gw = gx1 - gx0;
                if gw < 8.0 {
                    continue;
                }
                let gr = RectF { x: gx0, y: lane_pad_y, width: gw, height: idle_h };
                self.fill_round(gr, 7.0, &idle_fill);
                self.stroke_round(gr, 7.0, &idle_brd, 1.0);
                if gw >= 36.0 {
                    let lbl = if gw >= 84.0 {
                        if is_fr { "Boucle Idle" } else { "Idle Loop" }
                    } else {
                        "Idle"
                    };
                    self.draw_text_ellipsized(
                        lbl,
                        RectF { x: gr.x + 4.0, y: gr.y, width: gr.width - 8.0, height: gr.height },
                        10.5,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::Ui,
                        TextAlignKind::Center,
                        tokens.muted,
                        &state.locale,
                    )?;
                }
            }

            // Dynamically duration-sized Speech Pills (grow/shrink live as text changes!)
            for &(ci, pr) in &layout.avatar_studio_cue_rects {
                let Some(cue) = state.avatar_studio_cues.get(ci) else {
                    continue;
                };
                let is_sel = state.avatar_studio_selected_idx == Some(ci);
                let is_hov = state.hover_point.is_some_and(|(hx, hy)| pr.contains(hx, hy));
                let fill_alpha = if is_sel {
                    0.28
                } else if is_hov {
                    0.20
                } else {
                    0.14
                };
                let pill_fill = self.make_brush(tokens.brand.with_alpha(fill_alpha))?;
                let pill_brd = self.make_brush(if is_sel {
                    tokens.brand
                } else if is_hov {
                    tokens.brand.with_alpha(0.82)
                } else {
                    tokens.brand.with_alpha(0.55)
                })?;
                self.fill_round(pr, 8.0, &pill_fill);
                self.stroke_round(pr, 8.0, &pill_brd, if is_sel { 1.75 } else { 1.0 });

                // Crisp left accent bar inside each speech pill
                let accent_b = self.make_brush(tokens.brand)?;
                self.fill_round(
                    RectF {
                        x: pr.x + 3.0,
                        y: pr.y + 6.0,
                        width: 3.0,
                        height: (pr.height - 12.0).max(8.0),
                    },
                    1.5,
                    &accent_b,
                );

                let tx = pr.x + 10.0;
                let tw = (pr.width - 14.0).max(16.0);
                let est = cue.estimated_dur_sec();
                let top_lbl = if tw >= 110.0 {
                    format!("#{} · {} · ~{est:.1}s", ci + 1, format_timecode(cue.start_sec))
                } else {
                    format!("#{} · ~{est:.1}s", ci + 1)
                };
                self.draw_text_ellipsized(
                    &top_lbl,
                    RectF { x: tx, y: pr.y + 7.0, width: tw, height: 17.0 },
                    10.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::UiTabular,
                    TextAlignKind::Natural,
                    if is_sel { tokens.fg_emphasis } else { tokens.brand },
                    &state.locale,
                )?;

                let snippet = cue.text.split_whitespace().collect::<Vec<_>>().join(" ");
                let body_lbl = if snippet.is_empty() {
                    if is_fr { "Texte vide…" } else { "Type speech…" }.to_owned()
                } else {
                    format!("“{snippet}”")
                };
                self.draw_text_ellipsized(
                    &body_lbl,
                    RectF { x: tx, y: pr.y + 27.0, width: tw, height: (pr.height - 32.0).max(16.0) },
                    11.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    if snippet.is_empty() { tokens.muted } else { tokens.fg_emphasis },
                    &state.locale,
                )?;
            }

            // Crisp Playhead Needle spanning ruler + lane
            let ph_frac = (state.avatar_studio_playhead_sec / scale_dur).clamp(0.0, 1.0) as f32;
            let ph_x = (tr.x + ph_frac * tr.width).clamp(tr.x + 1.0, tr.x + tr.width - 1.0);
            let ph_b = self.make_brush(RgbaColor::from_hex(0xa78bfa, 0.98))?;
            self.fill_round(
                RectF { x: ph_x - 5.0, y: tr.y + 1.0, width: 10.0, height: 7.0 },
                3.0,
                &ph_b,
            );
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: ph_x, y: tr.y + 6.0 },
                D2D_POINT_2F { x: ph_x, y: tr.y + tr.height - 1.0 },
                &ph_b,
                2.0,
                None,
            );
        }

        Ok(())
    }

}
