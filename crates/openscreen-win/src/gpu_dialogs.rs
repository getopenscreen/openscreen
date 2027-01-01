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
    SharePhase,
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
            let is_export_result_overlay =
                state.dialog == ActiveDialog::Export && state.export_phase != ExportPhase::Idle;
            // Backdrop dim
            let dim_b = self.make_brush(RgbaColor::from_hex(
                0x000000,
                if is_export_result_overlay { 0.45 } else { 0.58 },
            ))?;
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

            // Layered depth: when showing the focused Export result overlay, keep the real
            // Export & Share modal visibly framed underneath behind a second soft dim scrim so
            // closing the result modal naturally returns to Export & Share.
            if is_export_result_overlay {
                let underlay = crate::dialogs_layout::build_export_configure_layout(
                    state,
                    layout.width,
                    layout.height,
                    true,
                );
                if let Some(bg_rect) = underlay.panel {
                    self.fill_round(bg_rect, r_modal, surface_b);
                    self.stroke_fluent_specular_border(
                        bg_rect,
                        r_modal,
                        &tokens,
                        state.accessibility,
                        false,
                    )?;
                    let fr = state.locale.starts_with("fr");
                    self.draw_text(
                        if fr { "Exporter et partager" } else { "Export & Share" },
                        RectF {
                            x: bg_rect.x + 28.0,
                            y: bg_rect.y + 24.0,
                            width: bg_rect.width - 80.0,
                            height: 26.0,
                        },
                        18.0,
                        DWRITE_FONT_WEIGHT_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.fg_emphasis,
                        &state.locale,
                    )?;
                    self.draw_text(
                        if fr {
                            "Enregistrez ou partagez votre montage en vidéo ou en GIF"
                        } else {
                            "Save or share your edit as a video or a GIF"
                        },
                        RectF {
                            x: bg_rect.x + 28.0,
                            y: bg_rect.y + 52.0,
                            width: bg_rect.width - 80.0,
                            height: 18.0,
                        },
                        12.5,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.muted,
                        &state.locale,
                    )?;
                    self.draw_panel_controls_passive(state, &underlay.controls)?;
                    let scrim2 = self.make_brush(RgbaColor::from_hex(0x04070d, 0.54))?;
                    self.d2d_context.FillRectangle(
                        &D2D_RECT_F {
                            left: 0.0,
                            top: 0.0,
                            right: layout.width,
                            bottom: layout.height,
                        },
                        &scrim2,
                    );
                    let shadow_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.44))?;
                    self.fill_round(
                        RectF {
                            x: dialog_rect.x - 4.0,
                            y: dialog_rect.y + 10.0,
                            width: dialog_rect.width + 8.0,
                            height: dialog_rect.height + 6.0,
                        },
                        r_modal + 3.0,
                        &shadow_b,
                    );
                }
            }

            self.fill_round(dialog_rect, r_modal, surface_b);
            self.stroke_fluent_specular_border(
                dialog_rect,
                r_modal,
                &tokens,
                state.accessibility,
                true,
            )?;

            let settings_header = (state.dialog == ActiveDialog::Settings)
                .then(|| crate::dialogs_layout::settings_dialog_header_layout(state, dialog_rect));

            let (dlg_title, dlg_subtitle, title_icon): (&str, Option<String>, Option<VectorIcon>) =
                match state.dialog {
                    ActiveDialog::Export => {
                        let fr = state.locale.starts_with("fr");
                        let is_gif = state.export_format == "gif";
                        match state.export_phase {
                            ExportPhase::Configuring
                            | ExportPhase::Rendering
                            | ExportPhase::Writing => {
                                let dest = state
                                    .export_pending_destination
                                    .unwrap_or(state.export_destination);
                                let busy_title = match dest {
                                    openscreen_app::sharing::ExportDestination::GoogleDrive => {
                                        if fr {
                                            "Rendu pour Google Drive…"
                                        } else {
                                            "Rendering for Google Drive…"
                                        }
                                    }
                                    openscreen_app::sharing::ExportDestination::YouTubeUnlisted => {
                                        if fr {
                                            "Rendu pour YouTube…"
                                        } else {
                                            "Rendering for YouTube…"
                                        }
                                    }
                                    openscreen_app::sharing::ExportDestination::CopyClipboard => {
                                        if is_gif {
                                            if fr { "Préparation du GIF…" } else { "Preparing GIF to copy…" }
                                        } else if fr {
                                            "Préparation de la copie…"
                                        } else {
                                            "Preparing video to copy…"
                                        }
                                    }
                                    openscreen_app::sharing::ExportDestination::LocalFile => {
                                        if is_gif {
                                            if fr { "Export du GIF…" } else { "Exporting GIF…" }
                                        } else if fr {
                                            "Export de la vidéo…"
                                        } else {
                                            "Exporting MP4…"
                                        }
                                    }
                                };
                                (
                                    busy_title,
                                    Some(state.export_active_summary_badge()),
                                    None,
                                )
                            }
                            ExportPhase::Error => (
                                if fr { "Échec de l'export" } else { "Export failed" },
                                Some(state.export_active_summary_badge()),
                                None,
                            ),
                            ExportPhase::Done => {
                                let done_title = match state.export_destination {
                                    openscreen_app::sharing::ExportDestination::GoogleDrive => {
                                        if state.share_is_busy() {
                                            if fr { "Envoi vers Google Drive…" } else { "Uploading to Google Drive…" }
                                        } else if state.share_phase == SharePhase::Error {
                                            if fr { "Échec de l'envoi Google Drive" } else { "Google Drive upload failed" }
                                        } else if fr {
                                            "Partagé sur Google Drive"
                                        } else {
                                            "Shared on Google Drive"
                                        }
                                    }
                                    openscreen_app::sharing::ExportDestination::YouTubeUnlisted => {
                                        if state.share_is_busy() {
                                            if fr { "Envoi vers YouTube…" } else { "Uploading to YouTube…" }
                                        } else if state.share_phase == SharePhase::Error {
                                            if fr { "Échec de l'envoi YouTube" } else { "YouTube upload failed" }
                                        } else if fr {
                                            "Envoyé sur YouTube (Non répertorié)"
                                        } else {
                                            "Uploaded to YouTube (Unlisted)"
                                        }
                                    }
                                    openscreen_app::sharing::ExportDestination::CopyClipboard => {
                                        if state.export_copy_failed {
                                            if fr { "Copie dans le presse-papiers impossible" } else { "Clipboard copy failed" }
                                        } else if is_gif {
                                            if fr { "GIF copié dans le presse-papiers" } else { "GIF copied to clipboard" }
                                        } else if fr {
                                            "Vidéo copiée dans le presse-papiers"
                                        } else {
                                            "Video copied to clipboard"
                                        }
                                    }
                                    openscreen_app::sharing::ExportDestination::LocalFile => {
                                        if fr { "Export terminé" } else { "Export complete" }
                                    }
                                };
                                (
                                    done_title,
                                    Some(state.export_done_summary_badge()),
                                    None,
                                )
                            }
                            ExportPhase::Idle => (
                                if fr {
                                    "Exporter et partager"
                                } else {
                                    "Export & Share"
                                },
                                Some(
                                    if fr {
                                        "Enregistrez ou partagez votre montage en vidéo ou en GIF"
                                    } else {
                                        "Save or share your edit as a video or a GIF"
                                    }
                                    .to_string(),
                                ),
                                None,
                            ),
                        }
                    }
                    ActiveDialog::Settings => (
                        if state.locale.starts_with("fr") { "Paramètres" } else { "Settings" },
                        None,
                        Some(VectorIcon::Settings),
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
            if let Some(ref hdr) = settings_header {
                self.draw_text_wrapped_top(
                    &hdr.subtitle,
                    hdr.subtitle_rect,
                    12.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    tokens.muted,
                    &state.locale,
                )?;
            } else if let Some(sub) = dlg_subtitle {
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
                let track_r = settings_header
                    .as_ref()
                    .map(|h| h.track_rect)
                    .unwrap_or(RectF {
                        x: dialog_rect.x + 24.0,
                        y: dialog_rect.y + 80.0,
                        width: (dialog_rect.width - 48.0).max(200.0),
                        height: 38.0,
                    });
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
                } else if state.dialog == ActiveDialog::Settings
                    && state.settings_tab == crate::ui_model::SettingsTab::Sharing
                {
                    let max_s = (layout.dialog_content_height - body_r.height).max(0.0);
                    let scroll_y = state.dialog_scroll_y.clamp(0.0, max_s);
                    self.draw_settings_sharing_extras(state, body_r, scroll_y)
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
        // MP4: 91 + 64 + 23 + 67 + 23 + 45 + 42 (credit) = 355
        // GIF (2 size rows): 91 + 64 + 23 + 45 + 23 + 116 + 36 + 26 + 42 (credit) = 466
        let mut y = panel.y + crate::dialogs_layout::export_status_anchor_y_for_state(state) - scroll_y;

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
            ExportPhase::Idle => {
                if state.can_reuse_current_export() {
                    let fr = state.locale.starts_with("fr");
                    let banner = RectF { x: ix, y: card_y, width: iw, height: 32.0 };
                    let bg = self.make_brush(tokens.brand.with_alpha(0.10))?;
                    let brd = self.make_brush(tokens.brand.with_alpha(0.45))?;
                    self.fill_round(banner, 8.0, &bg);
                    self.stroke_round(banner, 8.0, &brd, 1.0);
                    let yt_enabled =
                        openscreen_app::sharing::is_youtube_share_enabled() && !is_gif;
                    let msg = if yt_enabled {
                        if fr {
                            format!(
                                "✓ Rendu identique prêt ({}) — Copier, Drive et YouTube réutilisent ce fichier sans ré-encoder",
                                state.export_done_summary_badge()
                            )
                        } else {
                            format!(
                                "✓ Matching render ready ({}) — Copy, Drive & YouTube skip re-rendering",
                                state.export_done_summary_badge()
                            )
                        }
                    } else if fr {
                        format!(
                            "✓ Rendu identique prêt ({}) — Copier et Drive réutilisent ce fichier sans ré-encoder",
                            state.export_done_summary_badge()
                        )
                    } else {
                        format!(
                            "✓ Matching render ready ({}) — Copy & Drive skip re-rendering",
                            state.export_done_summary_badge()
                        )
                    };
                    self.draw_text_ellipsized(
                        &msg,
                        RectF {
                            x: banner.x + 12.0,
                            y: banner.y + 7.0,
                            width: banner.width - 24.0,
                            height: 18.0,
                        },
                        11.5,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.brand,
                        &state.locale,
                    )?;
                }
            }
            ExportPhase::Configuring | ExportPhase::Rendering | ExportPhase::Writing => {
                let card = RectF { x: ix, y: card_y, width: iw, height: 76.0 };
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
                let pending_dest = state
                    .export_pending_destination
                    .unwrap_or(state.export_destination);
                let step_prefix = if pending_dest.share_provider().is_some() {
                    if fr { "Étape 1/2 · " } else { "Step 1/2 · " }
                } else {
                    ""
                };
                let phase_lbl_owned: String = if state.export_cancel_pending {
                    if fr {
                        "Annulation de l’export…".to_string()
                    } else {
                        "Cancelling export…".to_string()
                    }
                } else {
                    let base = match state.export_phase {
                        ExportPhase::Configuring => {
                            state.tr("editor.exportDialog.starting", "Getting ready…")
                        }
                        ExportPhase::Rendering => {
                            if is_gif {
                                state.tr("editor.exportDialog.renderingGif", "Rendering GIF…")
                            } else {
                                state.tr("editor.exportDialog.renderingFrames", "Rendering video…")
                            }
                        }
                        ExportPhase::Writing => {
                            state.tr("editor.exportDialog.writingFile", "Finalizing file…")
                        }
                        _ => "",
                    };
                    format!("{step_prefix}{base}")
                };
                let phase_lbl = phase_lbl_owned.as_str();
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
                let fr = state.locale.starts_with("fr");
                let card_h = crate::dialogs_layout::export_done_card_height(state);
                let card = RectF { x: ix, y: card_y, width: iw, height: card_h };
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
                let short_meta = if size_str.is_empty() {
                    video_hms.clone()
                } else {
                    format!("{video_hms} · {size_str}")
                };

                match state.export_destination {
                    openscreen_app::sharing::ExportDestination::GoogleDrive
                    | openscreen_app::sharing::ExportDestination::YouTubeUnlisted => {
                        let prov_lbl = match state.export_destination {
                            openscreen_app::sharing::ExportDestination::YouTubeUnlisted => {
                                if fr { "YouTube (Non répertorié)" } else { "YouTube (Unlisted)" }
                            }
                            _ => "Google Drive",
                        };
                        let (card_bg, card_brd) = if state.share_phase == SharePhase::Error {
                            (
                                RgbaColor::from_hex(0xef4444, 0.12),
                                RgbaColor::from_hex(0xef4444, 0.55),
                            )
                        } else if state.share_phase == SharePhase::Done {
                            (tokens.brand.with_alpha(0.11), tokens.brand.with_alpha(0.55))
                        } else {
                            (tokens.surface_2, tokens.border_hi)
                        };
                        let bg = self.make_brush(card_bg)?;
                        let brd = self.make_brush(card_brd)?;
                        self.fill_round(card, 10.0, &bg);
                        self.stroke_round(card, 10.0, &brd, 1.0);

                        match state.share_phase {
                            SharePhase::Authorizing | SharePhase::Uploading | SharePhase::Idle => {
                                let pct = if state.share_total_bytes > 0 {
                                    ((state.share_uploaded_bytes as f64
                                        / state.share_total_bytes as f64)
                                        * 100.0)
                                        .clamp(0.0, 100.0) as f32
                                } else {
                                    0.0
                                };
                                let status_msg = if state.share_phase == SharePhase::Authorizing {
                                    if fr {
                                        format!("Connexion à {prov_lbl} dans votre navigateur…")
                                    } else {
                                        format!("Sign in to {prov_lbl} in your browser…")
                                    }
                                } else if state.share_total_bytes > 0 {
                                    if fr {
                                        format!("Envoi vers {prov_lbl}… {pct:.0}%")
                                    } else {
                                        format!("Uploading to {prov_lbl}… {pct:.0}%")
                                    }
                                } else if fr {
                                    format!("Préparation de l'envoi vers {prov_lbl}…")
                                } else {
                                    format!("Preparing upload to {prov_lbl}…")
                                };
                                self.draw_text(
                                    &status_msg,
                                    RectF {
                                        x: card.x + 16.0,
                                        y: card.y + 14.0,
                                        width: (card.width - 170.0).max(160.0),
                                        height: 18.0,
                                    },
                                    13.0,
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    FontFamilyKind::Ui,
                                    TextAlignKind::Natural,
                                    tokens.fg_emphasis,
                                    &state.locale,
                                )?;
                                self.draw_text(
                                    &short_meta,
                                    RectF {
                                        x: card.x + card.width - 160.0,
                                        y: card.y + 15.0,
                                        width: 144.0,
                                        height: 16.0,
                                    },
                                    11.5,
                                    DWRITE_FONT_WEIGHT_MEDIUM,
                                    FontFamilyKind::UiTabular,
                                    TextAlignKind::Trailing,
                                    tokens.muted,
                                    &state.locale,
                                )?;
                                let track = RectF {
                                    x: card.x + 16.0,
                                    y: card.y + 46.0,
                                    width: (card.width - 32.0).max(20.0),
                                    height: 8.0,
                                };
                                let track_bg = self.make_brush(tokens.border)?;
                                let fill_b = self.make_brush(tokens.brand)?;
                                self.fill_round(track, 4.0, &track_bg);
                                let fill_w = if state.share_phase == SharePhase::Authorizing
                                    || state.share_total_bytes == 0
                                {
                                    track.width * 0.22
                                } else {
                                    (track.width * (pct / 100.0)).max(6.0)
                                };
                                self.fill_round(
                                    RectF {
                                        x: track.x,
                                        y: track.y,
                                        width: fill_w,
                                        height: track.height,
                                    },
                                    4.0,
                                    &fill_b,
                                );
                                let sub_note = if fr {
                                    "Envoi direct depuis votre ordinateur — aucun serveur OpenScreen"
                                } else {
                                    "Uploading directly from your computer — zero OpenScreen server"
                                };
                                self.draw_text(
                                    sub_note,
                                    RectF {
                                        x: card.x + 16.0,
                                        y: card.y + 66.0,
                                        width: card.width - 32.0,
                                        height: 16.0,
                                    },
                                    11.0,
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                    FontFamilyKind::Ui,
                                    TextAlignKind::Natural,
                                    tokens.muted,
                                    &state.locale,
                                )?;
                            }
                            SharePhase::Done => {
                                let copied_hdr = if fr {
                                    "✓ Lien copié dans le presse-papiers"
                                } else {
                                    "✓ Link copied to clipboard"
                                };
                                self.draw_text(
                                    copied_hdr,
                                    RectF {
                                        x: card.x + 16.0,
                                        y: card.y + 12.0,
                                        width: (card.width - 170.0).max(160.0),
                                        height: 18.0,
                                    },
                                    13.0,
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    FontFamilyKind::Ui,
                                    TextAlignKind::Natural,
                                    tokens.brand,
                                    &state.locale,
                                )?;
                                self.draw_text(
                                    &short_meta,
                                    RectF {
                                        x: card.x + card.width - 160.0,
                                        y: card.y + 13.0,
                                        width: 144.0,
                                        height: 16.0,
                                    },
                                    11.5,
                                    DWRITE_FONT_WEIGHT_MEDIUM,
                                    FontFamilyKind::UiTabular,
                                    TextAlignKind::Trailing,
                                    tokens.muted,
                                    &state.locale,
                                )?;
                                if let Some(ref url) = state.share_url {
                                    self.draw_text_ellipsized(
                                        url,
                                        RectF {
                                            x: card.x + 16.0,
                                            y: card.y + 34.0,
                                            width: card.width - 32.0,
                                            height: 18.0,
                                        },
                                        12.5,
                                        DWRITE_FONT_WEIGHT_MEDIUM,
                                        FontFamilyKind::Ui,
                                        TextAlignKind::Natural,
                                        tokens.fg_emphasis,
                                        &state.locale,
                                    )?;
                                }
                            }
                            SharePhase::Error => {
                                let err_hdr = if fr {
                                    format!("Impossible d'envoyer vers {prov_lbl}")
                                } else {
                                    format!("Couldn't upload to {prov_lbl}")
                                };
                                self.draw_text(
                                    &err_hdr,
                                    RectF {
                                        x: card.x + 16.0,
                                        y: card.y + 12.0,
                                        width: card.width - 32.0,
                                        height: 18.0,
                                    },
                                    13.0,
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    FontFamilyKind::Ui,
                                    TextAlignKind::Natural,
                                    RgbaColor::from_hex(0xf87171, 1.0),
                                    &state.locale,
                                )?;
                                let msg = state
                                    .share_error_message
                                    .as_deref()
                                    .unwrap_or("Upload failed");
                                self.draw_text_wrapped_top(
                                    msg,
                                    RectF {
                                        x: card.x + 16.0,
                                        y: card.y + 34.0,
                                        width: card.width - 32.0,
                                        height: 32.0,
                                    },
                                    11.5,
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                    tokens.fg,
                                    &state.locale,
                                )?;
                            }
                        }
                    }
                    openscreen_app::sharing::ExportDestination::CopyClipboard => {
                        let accent = if state.export_copy_failed {
                            tokens.danger
                        } else {
                            tokens.brand
                        };
                        let bg = self.make_brush(accent.with_alpha(0.11))?;
                        let brd = self.make_brush(accent.with_alpha(0.55))?;
                        self.fill_round(card, 10.0, &bg);
                        self.stroke_round(card, 10.0, &brd, 1.0);

                        let hdr = if state.export_copy_failed {
                            if fr {
                                "Fichier prêt — impossible d'accéder au presse-papiers, cliquez sur Copier à nouveau"
                            } else {
                                "File ready — clipboard busy, click Copy again"
                            }
                        } else if fr {
                            "✓ Prêt à coller (Ctrl+V) dans Slack, Discord, Mail, GitHub…"
                        } else {
                            "✓ Ready to paste (Ctrl+V) into Slack, Discord, Mail, GitHub…"
                        };
                        self.draw_text(
                            hdr,
                            RectF {
                                x: card.x + 16.0,
                                y: card.y + 11.0,
                                width: (card.width - 170.0).max(160.0),
                                height: 18.0,
                            },
                            12.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            accent,
                            &state.locale,
                        )?;
                        self.draw_text(
                            &short_meta,
                            RectF {
                                x: card.x + card.width - 160.0,
                                y: card.y + 12.0,
                                width: 144.0,
                                height: 16.0,
                            },
                            11.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::UiTabular,
                            TextAlignKind::Trailing,
                            tokens.muted,
                            &state.locale,
                        )?;
                        self.draw_text_ellipsized(
                            &format!(
                                "{} {path_str}",
                                state.tr("editor.exportDialog.savedTo", "Saved to")
                            ),
                            RectF {
                                x: card.x + 16.0,
                                y: card.y + 32.0,
                                width: card.width - 32.0,
                                height: 16.0,
                            },
                            11.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.muted,
                            &state.locale,
                        )?;
                    }
                    openscreen_app::sharing::ExportDestination::LocalFile => {
                        let bg = self.make_brush(tokens.brand.with_alpha(0.11))?;
                        let brd = self.make_brush(tokens.brand.with_alpha(0.55))?;
                        self.fill_round(card, 10.0, &bg);
                        self.stroke_round(card, 10.0, &brd, 1.0);

                        let of_label = if is_gif {
                            if fr { "de GIF exporté en" } else { "of GIF exported in" }
                        } else {
                            state.tr("editor.exportDialog.exportedVideoOf", "of video exported in")
                        };
                        let recap_str = format!("{video_hms} {of_label} {wall_hms}");
                        let meta_str = if size_str.is_empty() {
                            recap_str
                        } else {
                            format!("{recap_str} · {size_str}")
                        };

                        let rtl = crate::theme::is_rtl_locale(&state.locale);
                        let title_w = (card.width * 0.34 - 16.0).max(120.0);
                        let meta_w = (card.width - title_w - 40.0).max(120.0);
                        let (title_r, meta_r) = if rtl {
                            (
                                RectF {
                                    x: card.x + card.width - 16.0 - title_w,
                                    y: card.y + 11.0,
                                    width: title_w,
                                    height: 18.0,
                                },
                                RectF {
                                    x: card.x + 16.0,
                                    y: card.y + 12.0,
                                    width: meta_w,
                                    height: 16.0,
                                },
                            )
                        } else {
                            (
                                RectF {
                                    x: card.x + 16.0,
                                    y: card.y + 11.0,
                                    width: title_w,
                                    height: 18.0,
                                },
                                RectF {
                                    x: card.x + card.width - 16.0 - meta_w,
                                    y: card.y + 12.0,
                                    width: meta_w,
                                    height: 16.0,
                                },
                            )
                        };
                        self.draw_text(
                            if is_gif {
                                state.tr("editor.exportDialog.exportedGif", "GIF exported")
                            } else {
                                state.tr("editor.exportDialog.exportedVideo", "Video exported")
                            },
                            title_r,
                            13.0,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.brand,
                            &state.locale,
                        )?;
                        self.draw_text(
                            &meta_str,
                            meta_r,
                            11.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::UiTabular,
                            TextAlignKind::Trailing,
                            tokens.muted,
                            &state.locale,
                        )?;
                        self.draw_text_ellipsized(
                            &format!(
                                "{} {path_str}",
                                state.tr("editor.exportDialog.savedTo", "Saved to")
                            ),
                            RectF {
                                x: card.x + 16.0,
                                y: card.y + 32.0,
                                width: card.width - 32.0,
                                height: 16.0,
                            },
                            11.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.fg,
                            &state.locale,
                        )?;
                    }
                }

                if state.export_star_prompt_visible {
                    let star_card = RectF {
                        x: ix,
                        y: card_y + crate::dialogs_layout::export_done_star_offset_y(state),
                        width: iw,
                        height: 70.0,
                    };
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
                let fr = state.locale.starts_with("fr");
                let card = RectF { x: ix, y: card_y, width: iw, height: 84.0 };
                let bg = self.make_brush(RgbaColor::from_hex(0xef4444, 0.12))?;
                let brd = self.make_brush(RgbaColor::from_hex(0xef4444, 0.55))?;
                self.fill_round(card, 10.0, &bg);
                self.stroke_round(card, 10.0, &brd, 1.0);
                self.draw_text(
                    if fr { "L'export a échoué" } else { "Export failed" },
                    RectF { x: card.x + 14.0, y: card.y + 10.0, width: card.width - 28.0, height: 18.0 },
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
                self.draw_text_wrapped_top(
                    msg,
                    RectF { x: card.x + 14.0, y: card.y + 32.0, width: card.width - 28.0, height: 42.0 },
                    11.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    tokens.fg,
                    &state.locale,
                )?;
            }
        }
        Ok(())
    }

    /// Draws the Google account link status & privacy card inside `Settings -> Sharing`.
    unsafe fn draw_settings_sharing_extras(
        &self,
        state: &EditorPilotState,
        body_rect: RectF,
        scroll_y: f32,
    ) -> Result<()> {
        let tokens = state.tokens();
        let fr = state.locale.starts_with("fr");
        let show_youtube = openscreen_app::sharing::is_youtube_share_enabled()
            || state.share_google_youtube_connected;
        let ix = body_rect.x + 16.0;
        let iw = (body_rect.width - 32.0).max(200.0);
        let card_y = body_rect.y + 14.0 + 32.0 - scroll_y;
        let card = RectF { x: ix, y: card_y, width: iw, height: 112.0 };

        let (bg_col, brd_col) = if state.share_google_connected {
            (tokens.brand.with_alpha(0.09), tokens.brand.with_alpha(0.45))
        } else {
            (tokens.surface_2, tokens.border_hi)
        };
        let bg = self.make_brush(bg_col)?;
        let brd = self.make_brush(brd_col)?;
        self.fill_round(card, 10.0, &bg);
        self.stroke_round(card, 10.0, &brd, 1.0);

        let drive_state = if state.share_google_drive_connected {
            if fr { "Lié ✓" } else { "Linked ✓" }
        } else if fr {
            "Non lié"
        } else {
            "Not linked"
        };
        let dest_status = if show_youtube {
            let yt_lbl = if fr { "YouTube (Non répertorié)" } else { "YouTube (Unlisted)" };
            let yt_state = if state.share_google_youtube_connected {
                if fr { "Lié ✓" } else { "Linked ✓" }
            } else if fr {
                "Non lié"
            } else {
                "Not linked"
            };
            format!("Google Drive: {drive_state}  ·  {yt_lbl}: {yt_state}")
        } else {
            format!("Google Drive: {drive_state}")
        };

        if state.share_google_connected {
            let mut perms = Vec::new();
            if state.share_google_drive_connected {
                perms.push("Google Drive");
            }
            if state.share_google_youtube_connected {
                perms.push(if fr { "YouTube (Non répertorié)" } else { "YouTube (Unlisted)" });
            }
            let title = if perms.is_empty() {
                if fr {
                    "OpenScreen est lié à votre compte Google"
                } else {
                    "OpenScreen is linked to your Google account"
                }
                .to_string()
            } else if fr {
                format!("Lié pour : {}", perms.join(" · "))
            } else {
                format!("Linked for: {}", perms.join(" · "))
            };
            self.draw_text(
                &title,
                RectF { x: card.x + 14.0, y: card.y + 11.0, width: card.width - 28.0, height: 18.0 },
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.brand,
                &state.locale,
            )?;
            self.draw_text_ellipsized(
                &dest_status,
                RectF { x: card.x + 14.0, y: card.y + 32.0, width: card.width - 28.0, height: 16.0 },
                11.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg,
                &state.locale,
            )?;
            let body = if fr {
                "Les jetons OAuth restent stockés localement dans le coffre-fort Windows (aucun serveur OpenScreen). Dissocier coupe uniquement l'accès d'OpenScreen sans vous déconnecter de Google dans votre navigateur."
            } else {
                "OAuth tokens stay locally in Windows Credential Manager (zero OpenScreen server). Unlinking removes OpenScreen's access only — it never signs you out of Google in your browser."
            };
            self.draw_text_wrapped_top(
                body,
                RectF { x: card.x + 14.0, y: card.y + 52.0, width: card.width - 28.0, height: 52.0 },
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                tokens.muted,
                &state.locale,
            )?;
        } else {
            let title = if fr {
                "Aucun compte Google lié"
            } else {
                "No Google account linked"
            };
            self.draw_text(
                title,
                RectF { x: card.x + 14.0, y: card.y + 11.0, width: card.width - 28.0, height: 18.0 },
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            self.draw_text_ellipsized(
                &dest_status,
                RectF { x: card.x + 14.0, y: card.y + 32.0, width: card.width - 28.0, height: 16.0 },
                11.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg,
                &state.locale,
            )?;
            let body = if show_youtube {
                if fr {
                    "La connexion s'effectue automatiquement la première fois que vous partagez une vidéo vers Google Drive ou YouTube depuis Exporter et partager. Vos vidéos partent directement de votre PC vers votre compte."
                } else {
                    "Sign-in happens automatically the first time you share a video to Google Drive or YouTube from Export & Share. Uploads go directly from your computer to your account."
                }
            } else if fr {
                "La connexion s'effectue automatiquement la première fois que vous partagez une vidéo vers Google Drive depuis Exporter et partager. Vos vidéos partent directement de votre PC vers votre compte."
            } else {
                "Sign-in happens automatically the first time you share a video to Google Drive from Export & Share. Uploads go directly from your computer to your account."
            };
            self.draw_text_wrapped_top(
                body,
                RectF { x: card.x + 14.0, y: card.y + 52.0, width: card.width - 28.0, height: 52.0 },
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                tokens.muted,
                &state.locale,
            )?;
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
                tokens.mode.clip_highlight(),
                tokens.brand,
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
