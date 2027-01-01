//! Modal dialog layout builders (Export, Settings, EditClip, ManageRecordings, Shortcuts, About).

use crate::ui_model::*;

mod voice_reference;

pub(crate) struct DialogLayoutResult {
    pub(crate) panel: Option<RectF>,
    pub(crate) body_rect: Option<RectF>,
    pub(crate) content_height: f32,
    pub(crate) controls: Vec<PanelControl>,
    pub(crate) preview_rect: Option<RectF>,
    pub(crate) crop_rect: Option<RectF>,
    pub(crate) trim_track_rect: Option<RectF>,
}

impl DialogLayoutResult {
    fn simple(panel: Option<RectF>, controls: Vec<PanelControl>) -> Self {
        Self {
            panel,
            body_rect: None,
            content_height: 0.0,
            controls,
            preview_rect: None,
            crop_rect: None,
            trim_track_rect: None,
        }
    }

    fn scrollable(
        panel: RectF,
        body_rect: RectF,
        content_height: f32,
        controls: Vec<PanelControl>,
    ) -> Self {
        Self {
            panel: Some(panel),
            body_rect: Some(body_rect),
            content_height,
            controls,
            preview_rect: None,
            crop_rect: None,
            trim_track_rect: None,
        }
    }
}

fn format_export_dims(state: &EditorPilotState, quality: &str) -> String {
    let (w, h) = openscreen_core::scene::compute_export_dimensions(
        &state.doc,
        quality,
        Some(&state.aspect_ratio),
    );
    if openscreen_core::export::would_upscale_export(w, h, &state.doc) {
        let hint = if state.locale.starts_with("fr") { "Agrandissement" } else { "Upscale" };
        format!("{w} × {h} · {hint}")
    } else {
        format!("{w} × {h}")
    }
}

/// Format duration/wall-time as `hh:mm:ss` (matching v2.5 `ExportDialog.tsx`'s `formatHms`).
pub(crate) fn format_hms(total_seconds: f64) -> String {
    let s = if total_seconds.is_finite() {
        total_seconds.max(0.0).round() as u64
    } else {
        0
    };
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    format!("{h:02}:{m:02}:{sec:02}")
}

/// Shared vertical offset inside the Export modal where the inline status card
/// (CPU notice / progress bar / Done / Error) begins, matching `build_dialog_layout`.
/// Includes +42px for the `dlg.exportCredit` toggle row above the status card:
/// - MP4: 91 + 64 + 23 + 67 + 23 + 45 + 42 = 355.0
/// - GIF (2 size rows): 91 + 64 + 23 + 45 + 23 + 116 + 36 + 26 + 42 = 466.0
pub(crate) const fn export_status_anchor_y(is_gif: bool) -> f32 {
    if is_gif { 466.0 } else { 355.0 }
}

/// Exact status-card anchor offset for the active Export modal state, accounting for
/// the Option C dedicated Done view (which hides editable render settings) and
/// non-upscaling GIF exports whose size preset grid collapses to a single row.
pub(crate) fn export_status_anchor_y_for_state(state: &EditorPilotState) -> f32 {
    if state.export_phase != ExportPhase::Idle {
        return 86.0;
    }
    let is_gif = state.export_format == "gif";
    if !is_gif {
        return export_status_anchor_y(false);
    }
    let (gif_base_w, gif_base_h) = openscreen_core::scene::compute_export_dimensions(
        &state.doc,
        "Source",
        Some(&state.aspect_ratio),
    );
    let gif_choices = openscreen_core::export::compute_gif_size_choices(gif_base_w, gif_base_h);
    let size_rows = gif_choices.len().div_ceil(2).max(1);
    export_status_anchor_y(true) - (2usize.saturating_sub(size_rows) as f32) * 56.0
}

/// Height of the single focused card rendered inside the unified 620px floating Export overlay
/// (covers Rendering, Writing, Error, Uploading, and Done uniformly across all 4 destinations).
pub(crate) fn export_overlay_card_height(state: &EditorPilotState) -> f32 {
    match state.export_phase {
        ExportPhase::Idle => 0.0,
        ExportPhase::Configuring | ExportPhase::Rendering | ExportPhase::Writing => 76.0,
        ExportPhase::Error => 84.0,
        ExportPhase::Done => export_done_card_height(state),
    }
}

/// Height of the single focused result card shown in Export View 3 (`Done`),
/// tailored to the destination the user already chose on View 1.
pub(crate) fn export_done_card_height(state: &EditorPilotState) -> f32 {
    match state.export_destination {
        openscreen_app::sharing::ExportDestination::GoogleDrive
        | openscreen_app::sharing::ExportDestination::YouTubeUnlisted => {
            if state.share_phase == SharePhase::Error {
                114.0
            } else {
                104.0
            }
        }
        openscreen_app::sharing::ExportDestination::CopyClipboard
        | openscreen_app::sharing::ExportDestination::LocalFile => 96.0,
    }
}

/// Vertical offset from `card_y` where the optional GitHub Star prompt starts (below the result card).
pub(crate) fn export_done_star_offset_y(state: &EditorPilotState) -> f32 {
    export_done_card_height(state) + 12.0
}

pub(crate) fn build_export_configure_layout(
    state: &EditorPilotState,
    w: f32,
    h: f32,
    as_underlay: bool,
) -> DialogLayoutResult {
    build_export_dialog_layout_with_youtube(
        state,
        w,
        h,
        as_underlay,
        openscreen_app::sharing::is_youtube_share_enabled(),
    )
}

pub(crate) fn build_export_dialog_layout_with_youtube(
    state: &EditorPilotState,
    w: f32,
    h: f32,
    force_configure_underlay: bool,
    youtube_share_enabled: bool,
) -> DialogLayoutResult {
    let mut ctrls = Vec::new();
    {
        {
            let fr = state.locale.starts_with("fr");
            let is_gif = state.export_format == "gif";
            let is_overlay = !force_configure_underlay && state.export_phase != ExportPhase::Idle;
            let is_done = is_overlay && state.export_phase == ExportPhase::Done;
            let is_busy = !force_configure_underlay && state.export_is_busy();
            let share_busy = !force_configure_underlay && state.share_is_busy();
            let effective_phase = if force_configure_underlay {
                ExportPhase::Idle
            } else {
                state.export_phase
            };
            let reuse_cached = !is_overlay && !is_busy && state.can_reuse_current_export();

            let cpu_banner_h = if state.export_used_cpu_compositor && !is_done {
                38.0_f32
            } else {
                0.0
            };
            let target_h = if is_overlay {
                let card_h = export_overlay_card_height(state);
                let star_h = if is_done && state.export_star_prompt_visible { 82.0 } else { 0.0 };
                // Header (92) + optional CPU notice + single focused card + optional Star + footer (76)
                92.0 + cpu_banner_h + card_h + star_h + 76.0
            } else {
                let gif_extra_h = if is_gif { 138.0_f32 } else { 0.0 };
                let phase_extra_h = if reuse_cached { 42.0 } else { 0.0 };
                434.0 + gif_extra_h + cpu_banner_h + phase_extra_h
            };

            let (pw, ph, panel_y) = if is_overlay {
                let underlay = build_export_dialog_layout_with_youtube(
                    state,
                    w,
                    h,
                    true,
                    youtube_share_enabled,
                );
                let bg = underlay.panel.unwrap_or(RectF {
                    x: ((w - 960.0) * 0.5).max(20.0),
                    y: 54.0,
                    width: 960.0_f32.min(w - 40.0),
                    height: 434.0,
                });
                let pw = 620.0_f32.min((w - 64.0).max(460.0));
                let ph = target_h.min((h - 48.0).max(220.0));
                let py = (bg.y + (bg.height - ph) * 0.5)
                    .round()
                    .clamp(56.0, (h - ph - 16.0).max(56.0));
                (pw, ph, py)
            } else {
                let pw = 960.0_f32.min((w - 40.0).max(520.0));
                let ph = target_h.min((h - 32.0).max(340.0));
                let py = 54.0_f32.min((h - ph - 12.0).max(12.0)).round();
                (pw, ph, py)
            };
            let panel = RectF {
                x: ((w - pw) * 0.5).round(),
                y: panel_y,
                width: pw,
                height: ph,
            };
            let ix = panel.x + 28.0;
            let iw = panel.width - 56.0;
            let body_top = panel.y + 84.0;
            let body_rect = RectF {
                x: panel.x + 1.0,
                y: body_top,
                width: panel.width - 2.0,
                height: (panel.height - 84.0 - 66.0).max(96.0),
            };
            let mut body_ctrls = Vec::new();
            if !is_busy && !share_busy {
                ctrls.push(PanelControl {
                    id: "dlg.closeX".into(),
                    rect: RectF {
                        x: panel.x + panel.width - 44.0,
                        y: panel.y + 18.0,
                        width: 28.0,
                        height: 28.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: "×".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::GhostButton,
                    action: if is_overlay {
                        InspectorControlAction::DialogEditExportSettings
                    } else {
                        InspectorControlAction::CloseExportModal
                    },
                });
            }

            let content_h = if is_overlay {
                let card_y = panel.y + export_status_anchor_y_for_state(state) + cpu_banner_h + 6.0;
                let card_h = export_overlay_card_height(state);
                let btn_y = card_y + card_h - 42.0;

                if is_done {

                match state.export_destination {
                    openscreen_app::sharing::ExportDestination::GoogleDrive
                    | openscreen_app::sharing::ExportDestination::YouTubeUnlisted => {
                        if state.share_phase == SharePhase::Done && state.share_url.is_some() {
                            let mut bx = ix + 16.0;
                            let url_copied =
                                state.export_copy_feedback == Some(ExportCopyFeedback::ShareUrl);
                            let copy_link_base = if fr { "Copier le lien" } else { "Copy link" };
                            let copy_link_lbl = if url_copied {
                                if fr { "✓ Lien copié !" } else { "✓ Link copied!" }
                            } else {
                                copy_link_base
                            };
                            let copy_w = (crate::ui_model::button_label_width(copy_link_base)
                                + 24.0)
                                .clamp(108.0, 152.0);
                            body_ctrls.push(PanelControl {
                                id: "dlg.exportCopyShareUrl".into(),
                                rect: RectF {
                                    x: bx,
                                    y: btn_y,
                                    width: copy_w,
                                    height: 30.0,
                                },
                                kind: PanelControlKind::PillButton,
                                label: copy_link_lbl.to_string(),
                                value_label: String::new(),
                                active: url_copied,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::CopySharedUrl,
                            });
                            bx += copy_w + 10.0;

                            let open_link_lbl = if fr { "Ouvrir le lien" } else { "Open link" };
                            let open_w = (crate::ui_model::button_label_width(open_link_lbl)
                                + 24.0)
                                .clamp(102.0, 144.0);
                            body_ctrls.push(PanelControl {
                                id: "dlg.exportOpenShareUrl".into(),
                                rect: RectF {
                                    x: bx,
                                    y: btn_y,
                                    width: open_w,
                                    height: 30.0,
                                },
                                kind: PanelControlKind::PillButton,
                                label: open_link_lbl.to_string(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::OpenSharedUrl,
                            });
                        } else if state.share_phase == SharePhase::Error {
                            let retry_provider = match state.export_destination {
                                openscreen_app::sharing::ExportDestination::YouTubeUnlisted => {
                                    openscreen_app::sharing::ShareProvider::YouTubeUnlisted
                                }
                                _ => openscreen_app::sharing::ShareProvider::GoogleDrive,
                            };
                            let mut bx = ix + 16.0;
                            let retry_lbl = if fr { "Réessayer" } else { "Retry" };
                            let retry_w =
                                (crate::ui_model::button_label_width(retry_lbl) + 26.0)
                                    .clamp(92.0, 132.0);
                            body_ctrls.push(PanelControl {
                                id: "dlg.exportRetryShare".into(),
                                rect: RectF {
                                    x: bx,
                                    y: btn_y,
                                    width: retry_w,
                                    height: 30.0,
                                },
                                kind: PanelControlKind::PillButton,
                                label: retry_lbl.to_string(),
                                value_label: String::new(),
                                active: true,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::ShareExportToProvider(
                                    retry_provider,
                                ),
                            });
                            bx += retry_w + 10.0;

                            if state.share_oauth_missing {
                                let import_lbl = if fr {
                                    "Importer JSON OAuth…"
                                } else {
                                    "Import OAuth JSON…"
                                };
                                let import_w = (crate::ui_model::button_label_width(import_lbl)
                                    + 22.0)
                                    .clamp(142.0, 186.0);
                                body_ctrls.push(PanelControl {
                                    id: "dlg.exportImportOAuthJson".into(),
                                    rect: RectF {
                                        x: bx,
                                        y: btn_y,
                                        width: import_w,
                                        height: 30.0,
                                    },
                                    kind: PanelControlKind::PillButton,
                                    label: import_lbl.to_string(),
                                    value_label: String::new(),
                                    active: false,
                                    slider_frac: 0.0,
                                    swatch_colors: None,
                                    visual: ControlVisual::Default,
                                    action: InspectorControlAction::ImportGoogleOAuthJson,
                                });
                            }
                        }
                    }
                    openscreen_app::sharing::ExportDestination::CopyClipboard => {
                        let mut bx = ix + 16.0;
                        let video_copied =
                            state.export_copy_feedback == Some(ExportCopyFeedback::VideoFile);
                        let copy_base = if fr {
                            "Copier à nouveau (Ctrl+V)"
                        } else {
                            "Copy again (Ctrl+V)"
                        };
                        let copy_lbl = if video_copied {
                            if fr { "✓ Copié ! (Ctrl+V)" } else { "✓ Copied! (Ctrl+V)" }
                        } else {
                            copy_base
                        };
                        let copy_w = (crate::ui_model::button_label_width(copy_base) + 24.0)
                            .clamp(154.0, iw.max(300.0) * 0.40);
                        body_ctrls.push(PanelControl {
                            id: "dlg.exportCopyFile".into(),
                            rect: RectF {
                                x: bx,
                                y: btn_y,
                                width: copy_w,
                                height: 30.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: copy_lbl.to_string(),
                            value_label: String::new(),
                            active: video_copied,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::CopyExportFile,
                        });
                        bx += copy_w + 10.0;

                        let reveal =
                            state.tr("editor.exportDialog.showInFolder", "Show in folder");
                        let reveal_w = (crate::ui_model::button_label_width(reveal) + 22.0)
                            .clamp(124.0, iw.max(300.0) * 0.34);
                        body_ctrls.push(PanelControl {
                            id: "dlg.exportReveal".into(),
                            rect: RectF {
                                x: bx,
                                y: btn_y,
                                width: reveal_w,
                                height: 30.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: reveal.to_string(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::RevealExportFile,
                        });
                    }
                    openscreen_app::sharing::ExportDestination::LocalFile => {
                        let reveal =
                            state.tr("editor.exportDialog.showInFolder", "Show in folder");
                        let reveal_w = (crate::ui_model::button_label_width(reveal) + 18.)
                            .clamp(118., iw.max(300.) * 0.28);
                        let mut bx = ix + 16.0;
                        body_ctrls.push(PanelControl {
                            id: "dlg.exportReveal".into(),
                            rect: RectF { x: bx, y: btn_y, width: reveal_w, height: 30.0 },
                            kind: PanelControlKind::PillButton,
                            label: reveal.to_string(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::RevealExportFile,
                        });
                        bx += reveal_w + 8.0;
                        let copy_base_lbl =
                            state.tr("editor.contextMenu.copyFilePath", "Copy file path");
                        let copy_w = (crate::ui_model::button_label_width(copy_base_lbl) + 18.)
                            .clamp(108., iw.max(300.) * 0.25);
                        let path_copied =
                            state.export_copy_feedback == Some(ExportCopyFeedback::FilePath);
                        let copy_lbl = if path_copied {
                            if fr { "✓ Chemin copié !" } else { "✓ Path copied!" }
                        } else {
                            copy_base_lbl
                        };
                        body_ctrls.push(PanelControl {
                            id: "dlg.exportCopyPath".into(),
                            rect: RectF { x: bx, y: btn_y, width: copy_w, height: 30.0 },
                            kind: PanelControlKind::PillButton,
                            label: copy_lbl.to_string(),
                            value_label: String::new(),
                            active: path_copied,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::CopyExportFilePath,
                        });
                        bx += copy_w + 8.0;
                        let open_lbl = state.tr("common.actions.open", "Open");
                        let open_w =
                            (crate::ui_model::button_label_width(open_lbl) + 22.).clamp(66.0, 92.0);
                        body_ctrls.push(PanelControl {
                            id: "dlg.exportOpen".into(),
                            rect: RectF { x: bx, y: btn_y, width: open_w, height: 30.0 },
                            kind: PanelControlKind::PillButton,
                            label: open_lbl.to_string(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::OpenExportFile,
                        });
                        bx += open_w + 8.0;
                        let video_copied =
                            state.export_copy_feedback == Some(ExportCopyFeedback::VideoFile);
                        let copy_vid_base = if fr { "Copier (Ctrl+V)" } else { "Copy (Ctrl+V)" };
                        let copy_vid_lbl = if video_copied {
                            if fr { "✓ Copié !" } else { "✓ Copied!" }
                        } else {
                            copy_vid_base
                        };
                        let avail_w = (ix + iw - 16.0 - bx).max(106.0);
                        let copy_vid_w = (crate::ui_model::button_label_width(copy_vid_base) + 20.)
                            .clamp(106., avail_w);
                        body_ctrls.push(PanelControl {
                            id: "dlg.exportCopyFile".into(),
                            rect: RectF { x: bx, y: btn_y, width: copy_vid_w, height: 30.0 },
                            kind: PanelControlKind::PillButton,
                            label: copy_vid_lbl.to_string(),
                            value_label: String::new(),
                            active: video_copied,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::CopyExportFile,
                        });
                    }
                }

                }

                if is_done && state.export_star_prompt_visible {
                    let star_y = card_y + export_done_star_offset_y(state);
                    let star = format!(
                        "★ {}",
                        state.tr("common.actions.starOnGithub", "Star on GitHub")
                    );
                    let star_w = (crate::ui_model::button_label_width(&star) + 20.)
                        .clamp(148., iw.max(300.) * 0.58);
                    let dismiss =
                        state.tr("editor.exportDialog.starPromptNoThanks", "No thanks");
                    body_ctrls.push(PanelControl {
                        id: "dlg.exportStar".into(),
                        rect: RectF {
                            x: ix + 16.0,
                            y: star_y + 34.0,
                            width: star_w,
                            height: 28.0,
                        },
                        kind: PanelControlKind::ActionButton,
                        label: star,
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ExportStarOnGithub,
                    });
                    body_ctrls.push(PanelControl {
                        id: "dlg.exportStarDismiss".into(),
                        rect: RectF {
                            x: ix + 26.0 + star_w,
                            y: star_y + 34.0,
                            width: (crate::ui_model::button_label_width(dismiss) + 20.)
                                .clamp(96., (iw - star_w - 36.).max(96.)),
                            height: 28.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: dismiss.to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::DismissExportStarPrompt,
                    });
                }

                let star_h = if is_done && state.export_star_prompt_visible { 82.0 } else { 0.0 };
                (card_y + card_h + star_h - body_top + 10.0).max(0.0)
            } else {
                // View 1 (Configure) & View 2 (Rendering / Error):
                // Row 1: 2 equal Format cards (`MP4` | `GIF`) at exact Legacy y=143..187
                let mut y = panel.y + 91.0;
                let fw = (iw - 10.0) * 0.5;
                for (i, &(fmt, label, icon)) in [
                    ("mp4", "MP4", crate::lucide_data::VectorIcon::Film),
                    ("gif", "GIF", crate::lucide_data::VectorIcon::Download),
                ]
                .iter()
                .enumerate()
                {
                    body_ctrls.push(PanelControl {
                        id: format!("dlg.fmt.{fmt}"),
                        rect: RectF {
                            x: ix + (i as f32) * (fw + 10.0),
                            y,
                            width: fw,
                            height: 44.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: label.into(),
                        value_label: String::new(),
                        active: state.export_format == fmt,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::ExportFormatCard(icon),
                        action: if is_busy {
                            InspectorControlAction::None
                        } else {
                            InspectorControlAction::DialogSelectFormat(fmt)
                        },
                    });
                }
                y += 64.0;

                let (gif_base_w, gif_base_h) = openscreen_core::scene::compute_export_dimensions(
                    &state.doc,
                    "Source",
                    Some(&state.aspect_ratio),
                );
                let gif_choices =
                    openscreen_core::export::compute_gif_size_choices(gif_base_w, gif_base_h);
                if is_gif {
                    body_ctrls.push(PanelControl {
                        id: "dlg.fps.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("editor.exportDialog.frameRate", "Frame rate").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 23.0;
                    let fps_opts: &[u32] = &[15, 20, 25, 30];
                    let n_fps = fps_opts.len() as f32;
                    let fpw = (iw - (n_fps - 1.0) * 10.0) / n_fps;
                    for (i, &fps) in fps_opts.iter().enumerate() {
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.fps.{fps}"),
                            rect: RectF {
                                x: ix + (i as f32) * (fpw + 10.0),
                                y,
                                width: fpw,
                                height: 35.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: format!("{fps}"),
                            value_label: String::new(),
                            active: state.export_fps == fps,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: if is_busy {
                                InspectorControlAction::None
                            } else {
                                InspectorControlAction::DialogSelectFps(fps)
                            },
                        });
                    }
                    y += 45.0;

                    body_ctrls.push(PanelControl {
                        id: "dlg.gifSize.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("editor.exportDialog.size", "Size").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 23.0;
                    let gw = (iw - 10.0) * 0.5;
                    for (i, &(preset, cw, ch)) in gif_choices.iter().enumerate() {
                        let col = i % 2;
                        let row = i / 2;
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.gifSize.{}", preset.id()),
                            rect: RectF {
                                x: ix + (col as f32) * (gw + 10.0),
                                y: y + (row as f32) * 56.0,
                                width: gw,
                                height: 48.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: preset.label().into(),
                            value_label: format!("{cw} × {ch}"),
                            active: state.export_gif_size == preset,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::ExportQualityCard,
                            action: if is_busy {
                                InspectorControlAction::None
                            } else {
                                InspectorControlAction::SetExportGifSize(preset)
                            },
                        });
                    }
                    let size_rows = gif_choices.len().div_ceil(2).max(1);
                    y += (size_rows as f32) * 56.0 + 4.0;

                    let (picked_preset, picked_w, picked_h) = gif_choices
                        .iter()
                        .copied()
                        .find(|&(p, _, _)| p == state.export_gif_size)
                        .or_else(|| gif_choices.last().copied())
                        .unwrap_or((
                            openscreen_core::export::GifSizePreset::Original,
                            gif_base_w,
                            gif_base_h,
                        ));
                    let summary = format!(
                        "{} FPS · {} ({picked_w} × {picked_h}) · {}",
                        state.export_fps,
                        picked_preset.label(),
                        if state.export_gif_loop { "Loop on" } else { "Loop off" }
                    );
                    body_ctrls.push(PanelControl {
                        id: "dlg.gifLoop".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: state.tr("editor.exportDialog.loopGif", "Loop GIF").to_string(),
                        value_label: summary.clone(),
                        active: state.export_gif_loop,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: if is_busy {
                            InspectorControlAction::None
                        } else {
                            InspectorControlAction::ToggleExportGifLoop
                        },
                    });
                    y += 36.0;
                    body_ctrls.push(PanelControl {
                        id: "dlg.gifSummary".into(),
                        rect: RectF { x: ix, y, width: iw, height: 20.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: summary,
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 26.0;
                } else {
                    body_ctrls.push(PanelControl {
                        id: "dlg.q.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("editor.exportDialog.quality", "Quality").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 23.0;
                    let quality_opts: [(&str, String); 3] = [
                        ("720p", format_export_dims(state, "720p")),
                        ("1080p", format_export_dims(state, "1080p")),
                        ("Source", format_export_dims(state, "Source")),
                    ];
                    let qw = (iw - 20.0) / 3.0;
                    for (i, (q, dims)) in quality_opts.iter().enumerate() {
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.q.{q}"),
                            rect: RectF {
                                x: ix + (i as f32) * (qw + 10.0),
                                y,
                                width: qw,
                                height: 52.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: (*q).into(),
                            value_label: dims.clone(),
                            active: state.export_quality == *q,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::ExportQualityCard,
                            action: if is_busy {
                                InspectorControlAction::None
                            } else {
                                InspectorControlAction::DialogSelectQuality(q)
                            },
                        });
                    }
                    y += 67.0;

                    body_ctrls.push(PanelControl {
                        id: "dlg.fps.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("editor.exportDialog.frameRate", "Frame rate").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 23.0;
                    let fps_opts: &[u32] = &[24, 30, 60];
                    let n_fps = fps_opts.len() as f32;
                    let fpw = (iw - (n_fps - 1.0) * 10.0) / n_fps;
                    for (i, &fps) in fps_opts.iter().enumerate() {
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.fps.{fps}"),
                            rect: RectF {
                                x: ix + (i as f32) * (fpw + 10.0),
                                y,
                                width: fpw,
                                height: 35.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: format!("{fps}"),
                            value_label: String::new(),
                            active: state.export_fps == fps,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: if is_busy {
                                InspectorControlAction::None
                            } else {
                                InspectorControlAction::DialogSelectFps(fps)
                            },
                        });
                    }
                    y += 45.0;
                }

                // Optional "Made with OpenScreen" end-credit toggle (`#1702`, OFF by default, persisted)
                body_ctrls.push(PanelControl {
                    id: "dlg.exportCredit".into(),
                    rect: RectF { x: ix, y, width: iw, height: 34.0 },
                    kind: PanelControlKind::ToggleRow,
                    label: state
                        .tr(
                            "editor.exportDialog.madeWithCredit",
                            "“Made with OpenScreen” credit",
                        )
                        .to_string(),
                    value_label: if state.export_credit { "On" } else { "Off" }.into(),
                    active: state.export_credit,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: if is_busy {
                        InspectorControlAction::None
                    } else {
                        InspectorControlAction::ToggleExportCredit
                    },
                });
                y += 42.0;

                let status_top_y = y + cpu_banner_h + 6.0;
                let phase_extra_h = match effective_phase {
                    ExportPhase::Idle => {
                        if reuse_cached {
                            38.0
                        } else {
                            0.0
                        }
                    }
                    ExportPhase::Configuring | ExportPhase::Rendering | ExportPhase::Writing => {
                        76.0
                    }
                    ExportPhase::Error => 60.0,
                    ExportPhase::Done => 0.0,
                };
                (status_top_y + phase_extra_h - body_top + 6.0).max(0.0)
            };

            let max_scroll = (content_h - body_rect.height).max(0.0);
            let scroll = if force_configure_underlay {
                0.0
            } else {
                state.dialog_scroll_y.clamp(0.0, max_scroll)
            };
            if scroll > 0.0 {
                for c in &mut body_ctrls {
                    c.rect.y -= scroll;
                }
            }
            ctrls.extend(body_ctrls);

            // Footer: anchored to `panel.y + panel.height - 58.0`
            let fy = panel.y + panel.height - 58.0;
            if is_overlay {
                // Unified floating overlay footer:
                // - Rendering/Writing: single right-aligned `Cancel` (`CancelExport`)
                // - Uploading: single right-aligned `Cancel` (`CancelShareUpload`)
                // - Error: single right-aligned `Close` (returns to Export & Share)
                // - Done: single right-aligned green `Done` (returns to Export & Share)
                if is_busy {
                    let cancel_lbl = if state.export_cancel_pending {
                        if fr { "Annulation…" } else { "Cancelling…" }
                    } else {
                        state.tr("common.actions.cancel", "Cancel")
                    };
                    let cancel_w =
                        (crate::ui_model::button_label_width(cancel_lbl) + 28.0).clamp(88.0, 148.0);
                    ctrls.push(PanelControl {
                        id: "dlg.cancelExport".into(),
                        rect: RectF {
                            x: ix + iw - cancel_w,
                            y: fy,
                            width: cancel_w,
                            height: 34.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: cancel_lbl.to_string(),
                        value_label: String::new(),
                        active: !state.export_cancel_pending,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: if state.export_cancel_pending {
                            InspectorControlAction::None
                        } else {
                            InspectorControlAction::CancelExport
                        },
                    });
                } else if share_busy {
                    let cancel_lbl = state.tr("common.actions.cancel", "Cancel");
                    let cancel_w =
                        (crate::ui_model::button_label_width(cancel_lbl) + 28.0).clamp(88.0, 140.0);
                    ctrls.push(PanelControl {
                        id: "dlg.exportCancelShare".into(),
                        rect: RectF {
                            x: ix + iw - cancel_w,
                            y: fy,
                            width: cancel_w,
                            height: 34.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: cancel_lbl.to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CancelShareUpload,
                    });
                } else if state.export_phase == ExportPhase::Error {
                    let close_lbl = if fr { "Fermer" } else { "Close" };
                    let close_w =
                        (crate::ui_model::button_label_width(close_lbl) + 32.0).clamp(96.0, 140.0);
                    ctrls.push(PanelControl {
                        id: "dlg.cancel".into(),
                        rect: RectF {
                            x: ix + iw - close_w,
                            y: fy,
                            width: close_w,
                            height: 34.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: close_lbl.to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::DialogEditExportSettings,
                    });
                } else {
                    let close_lbl = if fr { "Terminé" } else { "Done" };
                    let close_w =
                        (crate::ui_model::button_label_width(close_lbl) + 32.0).clamp(96.0, 140.0);
                    ctrls.push(PanelControl {
                        id: "dlg.cancel".into(),
                        rect: RectF {
                            x: ix + iw - close_w,
                            y: fy,
                            width: close_w,
                            height: 34.0,
                        },
                        kind: PanelControlKind::ActionButton,
                        label: close_lbl.to_string(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::DialogEditExportSettings,
                    });
                }
            } else {
                // View 1 & View 2 footer:
                // - Idle/Error: `Cancel` on the left, and 4 direct 1-click destination buttons on
                //   the right: `[ Copy (Ctrl+V) ] [ Google Drive ] [ YouTube (Unlisted) ] [ Export MP4 ]`
                //   (YouTube hidden in GIF mode).
                // - Busy: `Cancel` + disabled status CTA (`Rendering…` / `Saving…`).
                let export_lbl = match effective_phase {
                    ExportPhase::Configuring => {
                        state.tr("editor.exportDialog.starting", "Starting…")
                    }
                    ExportPhase::Rendering => {
                        state.tr("editor.exportDialog.rendering", "Rendering…")
                    }
                    ExportPhase::Writing => state.tr("editor.exportDialog.saving", "Saving…"),
                    _ if is_gif => state.tr("editor.exportDialog.exportGif", "Export GIF"),
                    _ => state.tr("editor.exportDialog.exportMp4", "Export MP4"),
                };
                let confirm_w = (crate::ui_model::button_label_width(export_lbl) + 42.)
                    .clamp(122., iw.max(300.) * 0.36);
                let confirm_x = ix + iw - confirm_w;

                if is_busy {
                    let cancel_w = if state.export_cancel_pending {
                        112.0
                    } else {
                        76.0
                    };
                    let cancel_x = confirm_x - 10.0 - cancel_w;
                    ctrls.push(PanelControl {
                        id: "dlg.cancelExport".into(),
                        rect: RectF { x: cancel_x, y: fy, width: cancel_w, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: if state.export_cancel_pending {
                            "Cancelling…".into()
                        } else {
                            state.tr("common.actions.cancel", "Cancel").to_string()
                        },
                        value_label: String::new(),
                        active: !state.export_cancel_pending,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: if state.export_cancel_pending {
                            InspectorControlAction::None
                        } else {
                            InspectorControlAction::CancelExport
                        },
                    });
                } else {
                    let gap = 8.0;
                    let mut right_edge = confirm_x - gap;

                    if !is_gif && youtube_share_enabled {
                        let yt_lbl = if iw >= 760.0 {
                            if fr {
                                "YouTube (Non répertorié)"
                            } else {
                                "YouTube (Unlisted)"
                            }
                        } else {
                            "YouTube"
                        };
                        let yt_w = (crate::ui_model::button_label_width(yt_lbl) + 22.0)
                            .clamp(84.0, 196.0);
                        let yt_x = right_edge - yt_w;
                        ctrls.push(PanelControl {
                            id: "dlg.exportActionYouTube".into(),
                            rect: RectF { x: yt_x, y: fy, width: yt_w, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: yt_lbl.to_string(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::DialogExportToDestination(
                                openscreen_app::sharing::ExportDestination::YouTubeUnlisted,
                            ),
                        });
                        right_edge = yt_x - gap;
                    }

                    let drive_lbl = if iw >= 640.0 { "Google Drive" } else { "Drive" };
                    let drive_w = (crate::ui_model::button_label_width(drive_lbl) + 22.0)
                        .clamp(72.0, 140.0);
                    let drive_x = right_edge - drive_w;
                    ctrls.push(PanelControl {
                        id: "dlg.exportActionDrive".into(),
                        rect: RectF { x: drive_x, y: fy, width: drive_w, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: drive_lbl.to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::DialogExportToDestination(
                            openscreen_app::sharing::ExportDestination::GoogleDrive,
                        ),
                    });
                    right_edge = drive_x - gap;

                    let copy_lbl = if iw >= 700.0 {
                        if fr {
                            "Copier (Ctrl+V)"
                        } else {
                            "Copy (Ctrl+V)"
                        }
                    } else if fr {
                        "Copier"
                    } else {
                        "Copy"
                    };
                    let copy_w = (crate::ui_model::button_label_width(copy_lbl) + 22.0)
                        .clamp(72.0, 156.0);
                    let copy_x = right_edge - copy_w;
                    ctrls.push(PanelControl {
                        id: "dlg.exportActionCopy".into(),
                        rect: RectF { x: copy_x, y: fy, width: copy_w, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: copy_lbl.to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::DialogExportToDestination(
                            openscreen_app::sharing::ExportDestination::CopyClipboard,
                        ),
                    });

                    // Left side: Cancel
                    let cancel_lbl = state.tr("common.actions.cancel", "Cancel");
                    let cancel_w =
                        (crate::ui_model::button_label_width(cancel_lbl) + 22.0).clamp(72.0, 96.0);
                    ctrls.push(PanelControl {
                        id: "dlg.cancel".into(),
                        rect: RectF { x: ix, y: fy, width: cancel_w, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: cancel_lbl.to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CloseExportModal,
                    });
                }

                ctrls.push(PanelControl {
                    id: "dlg.confirm".into(),
                    rect: RectF { x: confirm_x, y: fy, width: confirm_w, height: 34.0 },
                    kind: PanelControlKind::ActionButton,
                    label: export_lbl.to_string(),
                    value_label: String::new(),
                    active: !is_busy,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::PrimaryIconButton(
                        crate::lucide_data::VectorIcon::Download,
                    ),
                    action: if is_busy {
                        InspectorControlAction::None
                    } else {
                        InspectorControlAction::DialogConfirmExport
                    },
                });
            }
            DialogLayoutResult::scrollable(panel, body_rect, content_h, ctrls)
        }
    }
}

pub(crate) fn build_dialog_layout(state: &EditorPilotState, w: f32, h: f32) -> DialogLayoutResult {
    let mut ctrls = Vec::new();
    match state.dialog {
        ActiveDialog::None => DialogLayoutResult::simple(None, ctrls),
        ActiveDialog::Export => build_export_dialog_layout_with_youtube(
            state,
            w,
            h,
            false,
            openscreen_app::sharing::is_youtube_share_enabled(),
        ),
        ActiveDialog::Settings => {
            let pw = 696.0_f32.min((w - 40.0).max(480.0));
            let ph = 660.0_f32.min((h - 40.0).max(440.0));
            let panel = RectF {
                x: ((w - pw) * 0.5).round(),
                y: ((h - ph) * 0.5).round().max(16.0),
                width: pw,
                height: ph,
            };
            let header = settings_dialog_header_layout(state, panel);
            let track_x = header.track_rect.x;
            let track_w = header.track_rect.width;
            let tab_y = header.tab_y;
            let tab_h = 30.0_f32;
            let tab_pad = 4.0_f32;
            let tab_gap = 4.0_f32;
            let tab_inner_w = (track_w - tab_pad * 2.0 - tab_gap * 5.0).max(360.0);

            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF {
                    x: panel.x + panel.width - 44.0,
                    y: panel.y + 18.0,
                    width: 28.0,
                    height: 28.0,
                },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GhostButton,
                action: InspectorControlAction::DialogCancel,
            });

            // Keep the voice reference and generation settings together.
            let fr = state.locale.starts_with("fr");
            let tr = |en: &'static str, french: &'static str| if fr { french } else { en };
            let active_tab = match state.settings_tab {
                SettingsTab::SafeStorageMigration => SettingsTab::Llm,
                other => other,
            };
            let tab_specs = [
                ("dlg.set.tab.mcp", "MCP", SettingsTab::Mcp, 0.08),
                ("dlg.set.tab.chat", tr("ACP Harness", "Harnais ACP"), SettingsTab::Llm, 0.17),
                ("dlg.set.tab.transcription", "Transcription", SettingsTab::AudioStt, 0.175),
                (
                    "dlg.set.tab.voice",
                    tr(
                        "Voice, Lip-Sync & Translation",
                        "Voix, Lip-Sync & Traduction",
                    ),
                    SettingsTab::VoiceLipSync,
                    0.325,
                ),
                (
                    "dlg.set.tab.sharing",
                    tr("Sharing", "Partage"),
                    SettingsTab::Sharing,
                    0.115,
                ),
                (
                    "dlg.set.tab.hotkeys",
                    tr("Hotkeys", "Raccourcis"),
                    SettingsTab::Hotkeys,
                    0.135,
                ),
            ];
            let mut tx = track_x + tab_pad;
            for (ti, (tab_id, tab_lbl, tab_kind, frac)) in tab_specs.into_iter().enumerate() {
                let tw = if ti + 1 == tab_specs.len() {
                    (track_x + track_w - tab_pad - tx).max(64.0)
                } else {
                    (tab_inner_w * frac).round().max(52.0)
                };
                ctrls.push(PanelControl {
                    id: tab_id.into(),
                    rect: RectF {
                        x: tx,
                        y: tab_y,
                        width: tw,
                        height: tab_h,
                    },
                    kind: PanelControlKind::SegmentedTab,
                    label: tab_lbl.into(),
                    value_label: String::new(),
                    active: active_tab == tab_kind,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::DialogSettingsTab(tab_kind),
                });
                tx += tw + tab_gap;
            }

            let body_rect = RectF {
                x: panel.x + 20.0,
                y: header.body_top,
                width: panel.width - 40.0,
                height: (panel.y + panel.height - header.body_top - 18.0).max(160.0),
            };
            // Generous 16px internal card padding
            let ix = body_rect.x + 16.0;
            let iw = (body_rect.width - 32.0).max(200.0);

            let mut body_ctrls = Vec::new();
            let start_y = body_rect.y + 14.0;
            let mut y = start_y;

            match active_tab {
                SettingsTab::Llm | SettingsTab::SafeStorageMigration => {
                    y = layout_acp_harness_panel(state, &mut body_ctrls, "dlg.set.acp", ix, y, iw, false);
                }

                SettingsTab::VoiceLipSync => {
                    y = voice_reference::layout(state, &mut body_ctrls, ix, y, iw);
                    let active_tts_id = crate::settings_store::TTS_PROVIDER_SPECS
                        [state.tts_provider_idx % crate::settings_store::TTS_PROVIDER_SPECS.len()]
                        .0;
                    let active_tts_lbl = crate::settings_store::TTS_PROVIDER_SPECS
                        [state.tts_provider_idx % crate::settings_store::TTS_PROVIDER_SPECS.len()]
                        .1;
                    let is_fal = active_tts_id == "fal";
                    let is_elevenlabs = active_tts_id == "elevenlabs";
                    let tts_connected = state.settings_tts_key_status.is_ok();
                    let key_status = match &state.settings_tts_key_status {
                        Ok(label) | Err(label) => label,
                    };

                    let docs_btn_w = if is_fal || is_elevenlabs { 114.0 } else { 0.0 };
                    let get_key_w = if is_fal { 116.0 } else { 0.0 };
                    let hdr_w = if docs_btn_w > 0.0 {
                        (iw - docs_btn_w - get_key_w - 8.0).max(160.0)
                    } else {
                        iw
                    };
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.tts.hdr".into(),
                        rect: RectF { x: ix, y, width: hdr_w, height: 26.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: active_tts_lbl.into(),
                        value_label: if tts_connected {
                            tr("Connected ✓", "Connecté ✓").into()
                        } else {
                            if state.transcript_review.resume {
                                tr("Key required", "Clé requise").into()
                            } else {
                                tr("Not set", "Non configuré").into()
                            }
                        },
                        active: tts_connected,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    if is_fal {
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.docs".into(),
                            rect: RectF {
                                x: ix + iw - docs_btn_w,
                                y,
                                width: docs_btn_w,
                                height: 26.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: tr("fal.ai Docs ↗", "Documentation ↗").into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::OpenExternalUrl("https://docs.fal.ai"),
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.getKey".into(),
                            rect: RectF { x: ix + iw - docs_btn_w - get_key_w, y, width: get_key_w - 6.0, height: 26.0 },
                            kind: PanelControlKind::PillButton,
                            label: tr("Get key ↗", "Obtenir une clé ↗").into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::OpenExternalUrl(
                                "https://fal.ai/dashboard/keys",
                            ),
                        });
                    } else if is_elevenlabs {
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.docs".into(),
                            rect: RectF {
                                x: ix + iw - docs_btn_w,
                                y,
                                width: docs_btn_w,
                                height: 26.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: "Get key ↗".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::OpenExternalUrl(
                                "https://elevenlabs.io/app/developers/api-keys",
                            ),
                        });
                    }
                    y += 32.0;

                    if is_fal {
                        let tts_preview = if state.settings_tts_key_draft.is_empty() {
                            if tts_connected {
                                format!("{} · {}", key_status, tr("shared with Chat AI", "partagée avec Chat IA"))
                            } else {
                                tr("Paste your fal.ai API key", "Collez votre clé fal.ai").to_owned()
                            }
                        } else {
                            let n = state.settings_tts_key_draft.chars().count();
                            if n > 8 {
                                let head: String =
                                    state.settings_tts_key_draft.chars().take(4).collect();
                                let tail: String =
                                    state.settings_tts_key_draft.chars().skip(n - 4).collect();
                                format!("{head}...{tail} ({})", tr("unsaved", "à enregistrer"))
                            } else {
                                format!("{} ({})", "*".repeat(n), tr("unsaved", "à enregistrer"))
                            }
                        };
                        let key_btn_w = 86.0;
                        let key_width = iw - (key_btn_w + 6.0) * 2.0;
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.key".into(),
                            rect: RectF { x: ix, y, width: key_width, height: 34.0 },
                            kind: PanelControlKind::TextInput,
                            label: tr("API Key", "Clé API").into(),
                            value_label: tts_preview,
                            active: state.focused_input
                                == Some(InputFocusTarget::SettingsTtsApiKey),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::FocusSettingsField(
                                InputFocusTarget::SettingsTtsApiKey,
                            ),
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.saveKey".into(),
                            rect: RectF { x: ix + key_width + 6.0, y, width: key_btn_w, height: 34.0 },
                            kind: PanelControlKind::ActionButton,
                            label: tr("Save Key", "Valider").into(),
                            value_label: String::new(),
                            active: !state.settings_tts_key_draft.is_empty(),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SaveTtsApiKey,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.clearKey".into(),
                            rect: RectF { x: ix + iw - key_btn_w, y, width: key_btn_w, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: tr("Clear Key", "Effacer").into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ClearTtsApiKey,
                        });
                        y += 40.0;

                        if tts_connected {
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.tts.falSharedNote".into(),
                                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                                kind: PanelControlKind::SectionHeader,
                                label: tr(
                                    "Used for Voice, Lip-Sync, Caption Translation & optional OpenCode + fal.ai. Paid media always asks for confirmation.",
                                    "Utilisée pour Voix, Lip-Sync, Traduction et OpenCode + fal.ai. Les médias payants demandent toujours confirmation.",
                                )
                                .into(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::None,
                            });
                            y += 36.0;
                        }

                        // Voice Model dropdown (`MiniMax Speech 2.8 HD (Studio)` default)
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.falVoiceModel".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: tr("Voice Model", "Modèle de voix").into(),
                            value_label: format!(
                                "{} ▾",
                                crate::settings_store::fal_voice_model_label(
                                    &state.fal_voice_model
                                )
                            ),
                            active: state
                                .open_dropdown
                                .as_ref()
                                .is_some_and(|d| d.kind == DropdownKind::SettingsFalVoiceModel),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::OpenDropdown(
                                DropdownKind::SettingsFalVoiceModel,
                            ),
                        });
                        y += 40.0;

                        // Concise 1-line note explaining voice cloning / preset behavior
                        let clone_note = match state.fal_voice_model.as_str() {
                            "chatterbox-multilingual" => tr(
                                "Each request uses your voice sample.", "Chaque demande utilise votre échantillon de voix."),
                            "qwen3-tts-1.7b" => tr(
                                "Your voice is cached after the first request.", "Votre voix est mémorisée après la première demande."),
                            "elevenlabs-v4-turbo" | "elevenlabs-v4" => tr(
                                "This model uses a preset voice.", "Ce modèle utilise une voix prédéfinie."),
                            _ => tr(
                                "Your voice is cloned on first use and reused across projects.",
                                "Votre voix est clonée à la première génération, puis réutilisée dans vos projets."),
                        };
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.disclosure".into(),
                            rect: RectF { x: ix, y, width: iw, height: 18.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: clone_note.into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += 26.0;

                        if state.has_any_cached_fal_voice_clone() {
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.tts.resetClone".into(),
                                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                                kind: PanelControlKind::ActionButton,
                                label: tr("Reset cloned voice", "Réinitialiser la voix clonée").into(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::DangerOutline,
                                action: InspectorControlAction::ResetProjectVoiceClone,
                            });
                            y += 42.0;
                        }

                        // Clear Webcam Lip-Sync divider + section header
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.div.webcam".into(),
                            rect: RectF { x: ix, y, width: iw, height: 1.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: String::new(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DividerLine,
                            action: InspectorControlAction::None,
                        });
                        y += 6.0;

                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.webcamHdr".into(),
                            rect: RectF { x: ix, y, width: iw, height: 24.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: tr("Webcam Lip-Sync", "Lip-sync").into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::InlineSectionHeader,
                            action: InspectorControlAction::None,
                        });
                        y += 28.0;

                        // Video Model dropdown (Pipeline A: Video-to-Video Sync Lipsync only)
                        let eff_video_model =
                            crate::settings_store::fal_normalize_lipsync_video_model(
                                &state.fal_video_model,
                            );
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.falVideoModel".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: tr("Video Model", "Modèle vidéo").into(),
                            value_label: format!(
                                "{} ▾",
                                crate::settings_store::fal_video_model_label(eff_video_model)
                            ),
                            active: state
                                .open_dropdown
                                .as_ref()
                                .is_some_and(|d| d.kind == DropdownKind::SettingsFalVideoModel),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::OpenDropdown(
                                DropdownKind::SettingsFalVideoModel,
                            ),
                        });
                        y += 38.0;

                        // Resolution segmented row (`480p` | `720p` | `1080p`)
                        let lbl_w = 112.0_f32;
                        let seg_x = ix + lbl_w + 8.0;
                        let seg_gap = 6.0_f32;
                        let seg_w = ((iw - lbl_w - 8.0) - seg_gap * 2.0) / 3.0;
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.resLbl".into(),
                            rect: RectF { x: ix, y, width: lbl_w, height: 30.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: tr("Resolution", "Résolution").into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        for (ri, &res) in crate::settings_store::FAL_VIDEO_RESOLUTIONS.iter().enumerate() {
                            body_ctrls.push(PanelControl {
                                id: format!("dlg.set.tts.res.{res}"),
                                rect: RectF {
                                    x: seg_x + (ri as f32) * (seg_w + seg_gap),
                                    y,
                                    width: seg_w,
                                    height: 30.0,
                                },
                                kind: PanelControlKind::SegmentedTab,
                                label: res.into(),
                                value_label: String::new(),
                                active: state.fal_video_resolution == res,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SelectFalVideoResolution(
                                    res.to_owned(),
                                ),
                            });
                        }
                        y += 34.0;

                        // Sync Mode segmented row (`Bounce` | `Loop` | `Cut off`) for Video-to-Video Sync Lipsync
                        let is_sync_lipsync =
                            crate::settings_store::fal_video_model_endpoint(eff_video_model).1;
                        if is_sync_lipsync {
                            let sync_lbl_w = (lbl_w - 26.0).max(60.0);
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.tts.syncLbl".into(),
                                rect: RectF { x: ix, y, width: sync_lbl_w, height: 30.0 },
                                kind: PanelControlKind::SectionHeader,
                                label: tr("Sync Mode", "Si la voix dépasse").into(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::None,
                            });
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.tts.syncHelp".into(),
                                rect: RectF {
                                    x: ix + sync_lbl_w + 2.0,
                                    y: y + 4.0,
                                    width: 22.0,
                                    height: 22.0,
                                },
                                kind: PanelControlKind::PillButton,
                                label: String::new(),
                                value_label: String::new(),
                                active: state.settings_sync_help_open,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::GhostIconButton(
                                    crate::lucide_data::VectorIcon::HelpCircle,
                                ),
                                action: InspectorControlAction::ToggleSettingsSyncHelp,
                            });
                            for (si, &(mode_id, mode_lbl)) in
                                crate::settings_store::FAL_LIPSYNC_MODES.iter().enumerate()
                            {
                                body_ctrls.push(PanelControl {
                                    id: format!("dlg.set.tts.sync.{mode_id}"),
                                    rect: RectF {
                                        x: seg_x + (si as f32) * (seg_w + seg_gap),
                                        y,
                                        width: seg_w,
                                        height: 30.0,
                                    },
                                    kind: PanelControlKind::SegmentedTab,
                                    label: match mode_id {
                                        "loop" => tr(mode_lbl, "Boucle"),
                                        "cut_off" => tr(mode_lbl, "Arrêt"),
                                        _ => tr(mode_lbl, "Aller-retour"),
                                    }.into(),
                                    value_label: String::new(),
                                    active: state.fal_lipsync_mode == mode_id,
                                    slider_frac: 0.0,
                                    swatch_colors: None,
                                    visual: ControlVisual::Default,
                                    action: InspectorControlAction::SelectFalLipsyncMode(
                                        mode_id.to_owned(),
                                    ),
                                });
                            }
                            y += 32.0;
                            let sync_hint = match state.fal_lipsync_mode.as_str() {
                                "loop" => state.tr_bi(
                                    "settings.tts.syncLoopHint",
                                    "Repeats the webcam segment from the start when speech is longer.",
                                    "Répète le segment webcam depuis le début si la phrase est plus longue.",
                                ),
                                "cut_off" => state.tr_bi(
                                    "settings.tts.syncCutoffHint",
                                    "Stops at the shorter duration between audio and webcam (no loop).",
                                    "Coupe à la durée la plus courte entre audio et webcam (sans boucle).",
                                ),
                                _ => state.tr_bi(
                                    "settings.tts.syncBounceHint",
                                    "Plays webcam forward & back smoothly when speech is longer.",
                                    "Lit la webcam en aller-retour fluide si la phrase est plus longue.",
                                ),
                            };
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.tts.syncHint".into(),
                                rect: RectF {
                                    x: seg_x,
                                    y,
                                    width: iw - lbl_w - 8.0,
                                    height: 20.0,
                                },
                                kind: PanelControlKind::SectionHeader,
                                label: sync_hint.to_string(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::None,
                            });
                            y += 26.0;
                        }

                        if !state.settings_status_line.is_empty() {
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.tts.status".into(),
                                rect: RectF { x: ix, y, width: iw, height: 22.0 },
                                kind: PanelControlKind::SectionHeader,
                                label: state.settings_status_line.clone(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::None,
                            });
                            y += 28.0;
                        }
                    } else if is_elevenlabs {
                        let tts_preview = if state.settings_tts_key_draft.is_empty() {
                            format!("{} (click & paste API key)", key_status)
                        } else {
                            let n = state.settings_tts_key_draft.chars().count();
                            if n > 8 {
                                let head: String =
                                    state.settings_tts_key_draft.chars().take(4).collect();
                                let tail: String =
                                    state.settings_tts_key_draft.chars().skip(n - 4).collect();
                                format!("{head}...{tail} (unsaved)")
                            } else {
                                format!("{} (unsaved)", "*".repeat(n))
                            }
                        };
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.key".into(),
                            rect: RectF { x: ix, y, width: iw, height: 36.0 },
                            kind: PanelControlKind::TextInput,
                            label: "API Key".into(),
                            value_label: tts_preview,
                            active: state.focused_input
                                == Some(InputFocusTarget::SettingsTtsApiKey),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::FocusSettingsField(
                                InputFocusTarget::SettingsTtsApiKey,
                            ),
                        });
                        y += 46.0;

                        let bw2 = (iw - 8.0) / 2.0;
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.saveKey".into(),
                            rect: RectF { x: ix, y, width: bw2, height: 32.0 },
                            kind: PanelControlKind::ActionButton,
                            label: "Save Key".into(),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SaveTtsApiKey,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.clearKey".into(),
                            rect: RectF { x: ix + bw2 + 8.0, y, width: bw2, height: 32.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Clear Key".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ClearTtsApiKey,
                        });
                        y += 42.0;

                        // Crisp 1-line live Plan & Permissions diagnostic pill (`#314`)
                        if state.elevenlabs_key_caps_loading
                            || state.elevenlabs_key_caps.is_some()
                            || tts_connected
                        {
                            let (caps_label, caps_is_err) = if state.elevenlabs_key_caps_loading {
                                ("Checking ElevenLabs plan & permissions…".to_owned(), false)
                            } else if let Some(caps) = state.elevenlabs_key_caps.as_ref() {
                                (caps.summary_line(), !caps.valid_key)
                            } else {
                                ("Key saved in device vault".to_owned(), false)
                            };
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.tts.caps".into(),
                                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                                kind: PanelControlKind::SectionHeader,
                                label: caps_label,
                                value_label: String::new(),
                                active: caps_is_err,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::DashedNotice,
                                action: InspectorControlAction::None,
                            });
                            y += 42.0;
                        } else {
                            y += 4.0;
                        }

                        // Model selector (`eleven_v4_turbo` default + verified live models)
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.modelPick".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: "TTS Model".into(),
                            value_label: format!(
                                "{} ▾",
                                crate::settings_store::elevenlabs_model_label(
                                    &state.elevenlabs_model_id
                                )
                            ),
                            active: state
                                .open_dropdown
                                .as_ref()
                                .is_some_and(|d| d.kind == DropdownKind::SettingsElevenLabsModel),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::OpenDropdown(
                                DropdownKind::SettingsElevenLabsModel,
                            ),
                        });
                        y += 46.0;

                        // Default Voice dropdown (`Auto-clone from recording` + real GET /v1/voices + Refresh ↻)
                        let ref_w = 104.0_f32;
                        let pick_w = (iw - ref_w - 8.0).max(160.0);
                        let voice_lbl = state.voice_display_label("elevenlabs", &state.tts_voice);
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.voicePick".into(),
                            rect: RectF { x: ix, y, width: pick_w, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: if state.elevenlabs_voices_loading {
                                "Loading ElevenLabs voices…".into()
                            } else {
                                "Default Voice".into()
                            },
                            value_label: if state.elevenlabs_voices_loading {
                                String::new()
                            } else {
                                format!("{voice_lbl} ▾")
                            },
                            active: state
                                .open_dropdown
                                .as_ref()
                                .is_some_and(|d| d.kind == DropdownKind::SettingsTtsVoice),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::OpenDropdown(
                                DropdownKind::SettingsTtsVoice,
                            ),
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.refreshVoices".into(),
                            rect: RectF { x: ix + pick_w + 8.0, y, width: ref_w, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: if state.elevenlabs_voices_loading {
                                "Syncing…".into()
                            } else {
                                "Refresh ↻".into()
                            },
                            value_label: String::new(),
                            active: state.elevenlabs_voices_loading,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: if state.elevenlabs_voices_loading {
                                InspectorControlAction::None
                            } else {
                                InspectorControlAction::RefreshElevenLabsVoices
                            },
                        });
                        y += 46.0;

                        // Honest auto-clone disclosure card
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.disclosure".into(),
                            rect: RectF { x: ix, y, width: iw, height: 38.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: "Auto-clones speaker voice from your recording when inserting speech (cached per project).".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DashedNotice,
                            action: InspectorControlAction::None,
                        });
                        y += 48.0;

                        // Clone voice from recording + conditional Reset project clone
                        let has_cached_clone = state.cached_auto_cloned_voice_id().is_some();
                        if has_cached_clone {
                            let half = (iw - 10.0) * 0.5;
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.tts.cloneVoice".into(),
                                rect: RectF { x: ix, y, width: half, height: 32.0 },
                                kind: PanelControlKind::ActionButton,
                                label: if state.voice_clone_busy {
                                    "Cloning voice…".into()
                                } else {
                                    "Clone voice from recording".into()
                                },
                                value_label: String::new(),
                                active: !state.voice_clone_busy && !state.doc.assets.is_empty(),
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::PrimaryIconButton(
                                    crate::lucide_data::VectorIcon::Mic,
                                ),
                                action: if state.voice_clone_busy {
                                    InspectorControlAction::None
                                } else {
                                    InspectorControlAction::CloneVoiceFromRecording
                                },
                            });
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.tts.resetClone".into(),
                                rect: RectF { x: ix + half + 10.0, y, width: half, height: 32.0 },
                                kind: PanelControlKind::ActionButton,
                                label: "Reset project clone".into(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::DangerOutline,
                                action: InspectorControlAction::ResetProjectVoiceClone,
                            });
                        } else {
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.tts.cloneVoice".into(),
                                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                                kind: PanelControlKind::ActionButton,
                                label: if state.voice_clone_busy {
                                    "Cloning voice from recording…".into()
                                } else {
                                    "Clone voice from recording".into()
                                },
                                value_label: String::new(),
                                active: !state.voice_clone_busy && !state.doc.assets.is_empty(),
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::PrimaryIconButton(
                                    crate::lucide_data::VectorIcon::Mic,
                                ),
                                action: if state.voice_clone_busy {
                                    InspectorControlAction::None
                                } else {
                                    InspectorControlAction::CloneVoiceFromRecording
                                },
                            });
                        }
                        y += 44.0;

                        // Custom Voice ID input (for power users pasting a voice ID directly)
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.voice".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::TextInput,
                            label: "Voice ID".into(),
                            value_label: state.tts_voice.clone(),
                            active: state.focused_input == Some(InputFocusTarget::SettingsTtsVoice),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::FocusSettingsField(
                                InputFocusTarget::SettingsTtsVoice,
                            ),
                        });
                        y += 46.0;
                    } else {
                        // Local offline engine (Kokoro / Piper) configuration
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.voice".into(),
                            rect: RectF { x: ix, y, width: iw, height: 36.0 },
                            kind: PanelControlKind::TextInput,
                            label: "Local Voice / Model ID".into(),
                            value_label: state.tts_voice.clone(),
                            active: state.focused_input == Some(InputFocusTarget::SettingsTtsVoice),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::FocusSettingsField(
                                InputFocusTarget::SettingsTtsVoice,
                            ),
                        });
                        y += 46.0;
                    }

                    // Only show engine selector when >1 TTS engine is enabled (`#314` ElevenLabs-only focus).
                    let enabled_tts = crate::settings_store::enabled_tts_provider_specs();
                    if enabled_tts.len() > 1 {
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.div.ttsEngines".into(),
                            rect: RectF { x: ix, y, width: iw, height: 1.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: String::new(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DividerLine,
                            action: InspectorControlAction::None,
                        });
                        y += 16.0;

                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.enginesHdr".into(),
                            rect: RectF { x: ix, y, width: iw, height: 20.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: "Voice engine (cloud & local offline)".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += 28.0;

                        let cols_tts = enabled_tts.len().clamp(1, 3);
                        let pw3 = (iw - 10.0 * ((cols_tts - 1) as f32)) / (cols_tts as f32);
                        for (slot, (canon_idx, _pid, pname, _, _)) in enabled_tts.iter().enumerate() {
                            let col = slot % 3;
                            let row = slot / 3;
                            body_ctrls.push(PanelControl {
                                id: format!("dlg.set.tts.prov.{canon_idx}"),
                                rect: RectF {
                                    x: ix + (col as f32) * (pw3 + 10.0),
                                    y: y + (row as f32) * 38.0,
                                    width: pw3,
                                    height: 32.0,
                                },
                                kind: PanelControlKind::PillButton,
                                label: (*pname).into(),
                                value_label: String::new(),
                                active: state.tts_provider_idx == *canon_idx,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SelectTtsProvider(*canon_idx),
                            });
                        }
                        let tts_rows = enabled_tts.len().div_ceil(3).max(1);
                        y += (tts_rows as f32) * 38.0 + 10.0;
                    }
                }

                SettingsTab::AudioStt => {
                    // Tab 3 — Clean Local Whisper Transcription compartment
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.tr.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 22.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "Local Whisper".into(),
                        value_label: state.stt_backend_label.clone(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 32.0;

                    body_ctrls.push(PanelControl {
                        id: "dlg.set.autotranscribe".into(),
                        rect: RectF { x: ix, y, width: iw, height: 36.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: "Automatic transcription".into(),
                        value_label: if state.auto_transcribe_import { "On" } else { "Off" }.into(),
                        active: state.auto_transcribe_import,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleAutoTranscribe,
                    });
                    y += 48.0;

                    let active_entry = &openscreen_core::stt::WHISPER_DOWNLOAD_CATALOG
                        [state.whisper_model_idx % openscreen_core::stt::WHISPER_DOWNLOAD_CATALOG.len()];
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.whisper".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: format!("Active Model: {} ({})", active_entry.display_name, active_entry.size_label),
                        value_label: "▾".into(),
                        active: state
                            .open_dropdown
                            .as_ref()
                            .is_some_and(|d| d.kind == DropdownKind::WhisperModel),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::OpenDropdown(DropdownKind::WhisperModel),
                    });
                    y += 44.0;

                    for (wi, entry) in
                        openscreen_core::stt::WHISPER_DOWNLOAD_CATALOG.iter().enumerate()
                    {
                        let installed = crate::settings_store::resolve_installed_whisper_model(
                            &state.settings_dir,
                            Some(entry.target_filename),
                        )
                        .is_some_and(|p| {
                            p.file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| {
                                    n.to_ascii_lowercase().starts_with(entry.filename_prefix)
                                })
                        });
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.set.whisper.row.{wi}"),
                            rect: RectF { x: ix, y, width: iw - 102.0, height: 32.0 },
                            kind: PanelControlKind::PillButton,
                            label: format!("{} · {}", entry.display_name, entry.size_label),
                            value_label: if installed {
                                "✓ Installed"
                            } else {
                                "Not installed"
                            }
                            .into(),
                            active: state.whisper_model_idx == wi,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SelectWhisperModel(wi),
                        });
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.set.whisper.act.{wi}"),
                            rect: RectF { x: ix + iw - 94.0, y, width: 94.0, height: 32.0 },
                            kind: PanelControlKind::PillButton,
                            label: if installed { "Delete" } else { "Download" }.into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: if installed {
                                ControlVisual::DangerOutline
                            } else {
                                ControlVisual::Default
                            },
                            action: if installed {
                                InspectorControlAction::DeleteWhisperModel(wi)
                            } else {
                                InspectorControlAction::DownloadWhisperModel(wi)
                            },
                        });
                        y += 38.0;
                    }
                    // Silero VAD voice-activity detector row
                    let vad_installed =
                        crate::settings_store::resolve_installed_vad_model(&state.settings_dir)
                            .is_some();
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.vad.row".into(),
                        rect: RectF { x: ix, y, width: iw - 102.0, height: 32.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Silero VAD · 885 KB".into(),
                        value_label: if vad_installed {
                            "✓ Installed"
                        } else {
                            "Not installed"
                        }
                        .into(),
                        active: vad_installed,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.vad.act".into(),
                        rect: RectF { x: ix + iw - 94.0, y, width: 94.0, height: 32.0 },
                        kind: PanelControlKind::PillButton,
                        label: if vad_installed { "Delete" } else { "Download" }.into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: if vad_installed {
                            ControlVisual::DangerOutline
                        } else {
                            ControlVisual::Default
                        },
                        action: if vad_installed {
                            InspectorControlAction::DeleteSileroVad
                        } else {
                            InspectorControlAction::DownloadSileroVad
                        },
                    });
                    y += 42.0;

                    body_ctrls.push(PanelControl {
                        id: "dlg.set.stt.langHdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 20.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "Default transcription language".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 26.0;

                    let lw = (iw - 36.0) / 7.0;
                    for (li, &lang) in crate::settings_store::STT_LANGUAGE_CODES.iter().enumerate() {
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.set.stt.lang.{lang}"),
                            rect: RectF {
                                x: ix + (li as f32) * (lw + 6.0),
                                y,
                                width: lw,
                                height: 28.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: lang.to_ascii_uppercase(),
                            value_label: String::new(),
                            active: state.stt_language.eq_ignore_ascii_case(lang),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SelectSttLanguage(lang),
                        });
                    }
                    y += 40.0;

                    body_ctrls.push(PanelControl {
                        id: "dlg.set.stt.vocab".into(),
                        rect: RectF { x: ix, y, width: iw, height: 36.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Names and terms".into(),
                        value_label: if state.stt_vocabulary.is_empty() {
                            "Comma-separated names, acronyms, product terms…".into()
                        } else {
                            state.stt_vocabulary.clone()
                        },
                        active: state.focused_input == Some(InputFocusTarget::SttVocabulary),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(
                            InputFocusTarget::SttVocabulary,
                        ),
                    });
                    y += 46.0;

                    // Only show compact live progress + Cancel while a model download or transcription is running.
                    if state.stt_phase != SttPhase::Idle {
                        let stt_info = format!(
                            "{} ({:.0}%)",
                            if state.stt_progress_label.is_empty() {
                                "Transcribing…"
                            } else {
                                &state.stt_progress_label
                            },
                            state.stt_progress_pct.clamp(0.0, 100.0)
                        );
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.stt.status".into(),
                            rect: RectF { x: ix, y, width: iw - 108.0, height: 32.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: stt_info,
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.stt.cancel".into(),
                            rect: RectF { x: ix + iw - 100.0, y, width: 100.0, height: 32.0 },
                            kind: PanelControlKind::ActionButton,
                            label: "Cancel".into(),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DangerOutline,
                            action: InspectorControlAction::CancelSttTranscription,
                        });
                        y += 42.0;
                    }
                }

                SettingsTab::Mcp => {
                    // Tab 4 — Clean MCP HTTP Server compartment
                    let st = &state.mcp_status;
                    let mcp_port = state
                        .mcp_port_draft
                        .trim()
                        .parse::<u16>()
                        .unwrap_or(st.port);
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.mcp.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 24.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "MCP HTTP Server".into(),
                        value_label: if st.running {
                            format!("Running · 127.0.0.1:{}", st.port)
                        } else if st.error.is_some() {
                            "Error".into()
                        } else {
                            "Stopped".into()
                        },
                        active: st.running,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 32.0;

                    body_ctrls.push(PanelControl {
                        id: "dlg.set.mcp.enable".into(),
                        rect: RectF { x: ix, y, width: iw, height: 36.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: "Enable MCP server (127.0.0.1 loopback)".into(),
                        value_label: if st.enabled { "On" } else { "Off" }.into(),
                        active: st.enabled,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleMcpServer,
                    });
                    y += 46.0;

                    body_ctrls.push(PanelControl {
                        id: "dlg.set.mcp.edits".into(),
                        rect: RectF { x: ix, y, width: iw, height: 36.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: "Allow MCP clients to edit projects, record and export".into(),
                        value_label: if st.allow_edits { "Allowed" } else { "Read-only" }.into(),
                        active: st.allow_edits,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleMcpAllowEdits,
                    });
                    y += 48.0;

                    body_ctrls.push(PanelControl {
                        id: "dlg.set.mcp.port".into(),
                        rect: RectF { x: ix, y, width: iw - 96.0, height: 34.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Port".into(),
                        value_label: state.mcp_port_draft.clone(),
                        active: state.focused_input == Some(InputFocusTarget::McpPortInput),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(
                            InputFocusTarget::McpPortInput,
                        ),
                    });
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.mcp.portApply".into(),
                        rect: RectF { x: ix + iw - 88.0, y, width: 88.0, height: 34.0 },
                        kind: PanelControlKind::ActionButton,
                        label: "Apply".into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ApplyMcpPort,
                    });
                    y += 46.0;

                    let tok_disp = if state.mcp_show_token && !st.token.is_empty() {
                        st.token.clone()
                    } else {
                        crate::mcp_runtime::mask_token(&st.token).to_owned()
                    };
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.mcp.tok".into(),
                        rect: RectF { x: ix, y, width: iw - 196.0, height: 34.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Access Token".into(),
                        value_label: tok_disp,
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleMcpShowToken,
                    });
                    for (bi, (bid, blbl, act)) in [
                        (
                            "show",
                            if state.mcp_show_token { "Hide" } else { "Show" },
                            InspectorControlAction::ToggleMcpShowToken,
                        ),
                        ("copy", "Copy", InspectorControlAction::CopyMcpToken),
                        ("regen", "Regen", InspectorControlAction::RegenerateMcpToken),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.set.mcp.tok.{bid}"),
                            rect: RectF {
                                x: ix + iw - 190.0 + (bi as f32) * 64.0,
                                y,
                                width: 60.0,
                                height: 34.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: blbl.into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: act,
                        });
                    }
                    y += 48.0;

                    body_ctrls.push(PanelControl {
                        id: "dlg.set.mcp.cliHdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 20.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "Quick Connect Commands".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 28.0;

                    let claude_snippet = format!(
                        "claude mcp add --transport http openscreen http://127.0.0.1:{mcp_port}/mcp"
                    );
                    let codex_snippet = format!(
                        "codex mcp add openscreen --url http://127.0.0.1:{mcp_port}/mcp"
                    );
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.mcp.claudeSnippet".into(),
                        rect: RectF { x: ix, y, width: iw - 122.0, height: 36.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Claude Code".into(),
                        value_label: claude_snippet,
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CopyMcpClaudeCmd,
                    });
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.mcp.copyClaude".into(),
                        rect: RectF { x: ix + iw - 114.0, y, width: 114.0, height: 36.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Copy".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CopyMcpClaudeCmd,
                    });
                    y += 46.0;

                    body_ctrls.push(PanelControl {
                        id: "dlg.set.mcp.codexSnippet".into(),
                        rect: RectF { x: ix, y, width: iw - 122.0, height: 36.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Codex CLI".into(),
                        value_label: codex_snippet,
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CopyMcpCodexCmd,
                    });
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.mcp.copyCodex".into(),
                        rect: RectF { x: ix + iw - 114.0, y, width: 114.0, height: 36.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Copy".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CopyMcpCodexCmd,
                    });
                    y += 46.0;
                }

                SettingsTab::Sharing => {
                    // Tab 5 — Connected accounts for direct Google Drive / YouTube sharing (zero OpenScreen server)
                    let show_youtube = openscreen_app::sharing::is_youtube_share_enabled()
                        || state.share_google_youtube_connected;
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.share.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 24.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: if show_youtube {
                            tr(
                                "Google Account (Drive & YouTube)",
                                "Compte Google (Drive & YouTube)",
                            )
                        } else {
                            tr(
                                "Google Account (Google Drive)",
                                "Compte Google (Google Drive)",
                            )
                        }
                        .into(),
                        value_label: if state.share_google_connected {
                            tr("Linked ✓", "Lié ✓").into()
                        } else {
                            tr("Not linked", "Non lié").into()
                        },
                        active: state.share_google_connected,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    // Reserve space for the status & privacy card drawn by `gpu_dialogs::draw_settings_sharing_extras`
                    y += 156.0;

                    let mut bx = ix;
                    if state.share_google_connected {
                        let disc_lbl = tr(
                            "Unlink Google from OpenScreen",
                            "Dissocier Google d'OpenScreen",
                        );
                        let disc_w = (crate::ui_model::button_label_width(disc_lbl) + 26.0)
                            .clamp(210.0, iw * 0.56);
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.share.disconnect".into(),
                            rect: RectF { x: bx, y, width: disc_w, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: disc_lbl.into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DangerOutline,
                            action: InspectorControlAction::DisconnectGoogleShare,
                        });
                        bx += disc_w + 10.0;
                    }

                    let perms_lbl = tr("Google permissions ↗", "Accès Google ↗");
                    let perms_w = (crate::ui_model::button_label_width(perms_lbl) + 24.0)
                        .clamp(146.0, (ix + iw - bx).max(146.0));
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.share.googlePerms".into(),
                        rect: RectF { x: bx, y, width: perms_w, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: perms_lbl.into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::OpenExternalUrl(
                            "https://myaccount.google.com/permissions",
                        ),
                    });
                    y += 48.0;
                }

                SettingsTab::Hotkeys => {
                    // Tab 5 — Configurable Global Recording Hotkeys (#1809)
                    let active_sc = state.shortcuts_draft.as_ref().unwrap_or(&state.shortcuts);
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.hotkeys.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 22.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: tr(
                            "Global Recording Hotkeys",
                            "Raccourcis globaux d'enregistrement",
                        )
                        .into(),
                        value_label: tr(
                            "Work while OpenScreen is in the background",
                            "Actifs en arrière-plan",
                        )
                        .into(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 30.0;

                    if let Some(ref err_msg) = state.shortcut_conflict_error {
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.hotkeys.err".into(),
                            rect: RectF { x: ix, y, width: iw, height: 28.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: err_msg.clone(),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DangerOutline,
                            action: InspectorControlAction::None,
                        });
                        y += 34.0;
                    }
                    if let Some((_, other_act, _)) = state.shortcut_pending_swap {
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.hotkeys.swapPrompt".into(),
                            rect: RectF { x: ix, y, width: iw - 132.0, height: 28.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: format!("⚠ Already used by {}", other_act.label()),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DangerOutline,
                            action: InspectorControlAction::None,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.hotkeys.swapOk".into(),
                            rect: RectF { x: ix + iw - 126.0, y, width: 58.0, height: 28.0 },
                            kind: PanelControlKind::ActionButton,
                            label: tr("Swap", "Échanger").into(),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ShortcutsSwapConflict,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.hotkeys.swapNo".into(),
                            rect: RectF { x: ix + iw - 62.0, y, width: 62.0, height: 28.0 },
                            kind: PanelControlKind::PillButton,
                            label: state.tr("common.actions.cancel", "Cancel").to_string(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ShortcutsCancelConflict,
                        });
                        y += 36.0;
                    }

                    for (i, &sc_act) in
                        crate::shortcuts_store::ShortcutActionId::global_actions().iter().enumerate()
                    {
                        let capturing = state.capturing_shortcut == Some(sc_act);
                        let modified = active_sc.is_modified(sc_act);
                        let keycap = if capturing {
                            tr("Press key…", "Appuyez sur une touche…").to_owned()
                        } else {
                            active_sc.binding_for(sc_act).format_keycap()
                        };
                        let row_w = if modified { iw - 32.0 } else { iw };
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.set.hotkeys.{i}"),
                            rect: RectF { x: ix, y, width: row_w, height: 36.0 },
                            kind: PanelControlKind::KeycapRow,
                            label: sc_act.label().into(),
                            value_label: keycap,
                            active: capturing,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ShortcutBeginCapture(sc_act),
                        });
                        if modified {
                            body_ctrls.push(PanelControl {
                                id: format!("dlg.set.hotkeys.oneReset.{i}"),
                                rect: RectF {
                                    x: ix + iw - 28.0,
                                    y: y + 5.0,
                                    width: 26.0,
                                    height: 26.0,
                                },
                                kind: PanelControlKind::PillButton,
                                label: "↺".into(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::ResetIconButton,
                                action: InspectorControlAction::ShortcutsResetSingle(sc_act),
                            });
                        }
                        y += 44.0;
                    }

                    y += 10.0;
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.hotkeys.reset".into(),
                        rect: RectF { x: ix, y, width: 158.0, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr("shortcuts.reset", "Reset to defaults").to_string(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::GhostIconButton(
                            crate::lucide_data::VectorIcon::RotateCcw,
                        ),
                        action: InspectorControlAction::ShortcutsResetGlobalDefaults,
                    });
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.hotkeys.save".into(),
                        rect: RectF { x: ix + iw - 104.0, y, width: 104.0, height: 34.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state.tr("common.actions.save", "Save").to_string(),
                        value_label: String::new(),
                        active: state.shortcuts_draft.is_some(),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ShortcutsSaveDraft,
                    });
                    y += 42.0;
                }

            }

            let content_h = (y - start_y + 18.0).max(0.0);
            let max_scroll = (content_h - body_rect.height).max(0.0);
            let scroll = state.dialog_scroll_y.clamp(0.0, max_scroll);
            if scroll > 0.0 {
                for c in &mut body_ctrls {
                    c.rect.y -= scroll;
                }
            }
            ctrls.extend(body_ctrls);
            DialogLayoutResult::scrollable(panel, body_rect, content_h, ctrls)
        }
        ActiveDialog::EditClip => {
            // Exact v2.5.0 `18_edit_clip_open.png`: 720×824 centered modal at y=52
            let panel_w = 720.0_f32.min((w - 40.0).max(520.0));
            let panel_h = 824.0_f32.min((h - 32.0).max(460.0));
            let panel = RectF {
                x: ((w - panel_w) * 0.5).round(),
                y: 52.0_f32.min((h - panel_h - 12.0).max(12.0)).round(),
                width: panel_w,
                height: panel_h,
            };
            let ix = panel.x + 28.0;
            let iw = panel.width - 56.0;
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF {
                    x: panel.x + panel.width - 44.0,
                    y: panel.y + 18.0,
                    width: 28.0,
                    height: 28.0,
                },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GhostButton,
                action: InspectorControlAction::DialogCancel,
            });
            let multi_clip = state.doc.timeline.clips.len() > 1;
            let mut y = panel.y + 92.0;

            // Multi-clip switcher pill bar when the project has > 1 clip (`dlg.edit_clip.full`).
            // Single-clip projects preserve the exact `y = panel.y + 92.0` (144px) preview layout.
            if multi_clip {
                let clips = &state.doc.timeline.clips;
                let switcher_y = panel.y + 80.0;
                let pill_h = 28.0_f32;
                let gap = 6.0_f32;
                let min_pill_w = 78.0_f32;
                let max_visible = (((iw + gap) / (min_pill_w + gap)).floor() as usize)
                    .max(1)
                    .min(clips.len());
                let active_idx = state
                    .editing_clip_id
                    .as_deref()
                    .and_then(|cid| clips.iter().position(|c| c.id == cid))
                    .unwrap_or(0);
                let start_idx = if clips.len() <= max_visible {
                    0
                } else {
                    active_idx
                        .saturating_sub(max_visible / 2)
                        .min(clips.len() - max_visible)
                };
                let end_idx = (start_idx + max_visible).min(clips.len());
                let vis_count = (end_idx - start_idx).max(1) as f32;
                let pill_w = ((iw - gap * (vis_count - 1.0)) / vis_count).clamp(min_pill_w, 168.0);
                for (slot, clip_idx) in (start_idx..end_idx).enumerate() {
                    let clip = &clips[clip_idx];
                    let is_active = state.editing_clip_id.as_deref() == Some(clip.id.as_str())
                        || (state.editing_clip_id.is_none() && clip_idx == 0);
                    let asset_label = state
                        .doc
                        .assets
                        .iter()
                        .find(|a| a.id == clip.asset_id)
                        .map(|a| a.label.as_str())
                        .unwrap_or("");
                    let max_chars = (((pill_w - 16.0) / 6.8).floor() as usize).max(6);
                    let raw_label = if pill_w >= 116.0 && !asset_label.trim().is_empty() {
                        format!("{}. {}", clip_idx + 1, asset_label.trim())
                    } else {
                        format!("Clip {}", clip_idx + 1)
                    };
                    let label = if raw_label.chars().count() > max_chars {
                        let mut truncated: String = raw_label
                            .chars()
                            .take(max_chars.saturating_sub(1))
                            .collect();
                        truncated.push('…');
                        truncated
                    } else {
                        raw_label
                    };
                    ctrls.push(PanelControl {
                        id: format!("dlg.clip.switch.{clip_idx}"),
                        rect: RectF {
                            x: ix + (slot as f32) * (pill_w + gap),
                            y: switcher_y,
                            width: pill_w,
                            height: pill_h,
                        },
                        kind: PanelControlKind::PillButton,
                        label,
                        value_label: String::new(),
                        active: is_active,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::EditClipSelectClip(clip.id.clone()),
                    });
                }
                y = panel.y + 116.0;
            }

            // Exact v2.5.0 16:9 Clip Preview Frame (`636×356` at y=144..500; shifts cleanly when multi-clip bar shows)
            let avail_preview_h = if multi_clip {
                (panel_h - 492.0).clamp(72.0, 332.0)
            } else {
                (panel_h - 468.0).clamp(72.0, 356.0)
            };
            let raw_vw = state.edit_clip_video_w.max(1) as f32;
            let raw_vh = state.edit_clip_video_h.max(1) as f32;
            let eff_aspect =
                if state.edit_clip_rotation_deg == 90 || state.edit_clip_rotation_deg == 270 {
                    (raw_vh / raw_vw).max(0.2)
                } else {
                    (raw_vw / raw_vh).max(0.2)
                };
            let (pv_w, pv_h) = if iw / avail_preview_h > eff_aspect {
                (avail_preview_h * eff_aspect, avail_preview_h)
            } else {
                (iw, (iw / eff_aspect).min(avail_preview_h))
            };
            let preview_rect = RectF {
                x: (ix + (iw - pv_w) * 0.5).round(),
                y: (y + (avail_preview_h - pv_h) * 0.5).round(),
                width: pv_w.round(),
                height: pv_h.round(),
            };
            let crop_rect = RectF {
                x: preview_rect.x + state.edit_clip_crop_x * preview_rect.width,
                y: preview_rect.y + state.edit_clip_crop_y * preview_rect.height,
                width: (state.edit_clip_crop_w * preview_rect.width).max(16.0),
                height: (state.edit_clip_crop_h * preview_rect.height).max(16.0),
            };

            // Interactive Visual Trim Track at exact Legacy y=602..638 (36px height; stats drawn left-aligned above)
            // Reserve the ratio, crop and footer rows from the bottom. A fixed
            // y left the fields underneath Apply on a 1024 × 768 desktop.
            let trim_y = panel.y + panel.height - 274.0;
            // Align Play/Pause button cleanly on the top stat header row (`trim_y - 62 .. trim_y - 36`),
            // giving 16px vertical clearance above the `0:00.0 .. <dur>` mono labels at `trim_y - 20` (`DEF-R14-2`).
            ctrls.push(PanelControl {
                id: "dlg.clip.play".into(),
                rect: RectF { x: ix + iw - 84.0, y: trim_y - 62.0, width: 84.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: if state.edit_clip_playing {
                    state.tr("editor.transport.pause", "Pause")
                } else {
                    state.tr("editor.transport.play", "Play")
                }.into(),
                value_label: String::new(),
                active: state.edit_clip_playing,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::EditClipTogglePlay,
            });
            let trim_track_rect = RectF { x: ix, y: trim_y, width: iw, height: 36.0 };
            y = trim_y + 71.0;

            // Exact v2.5.0 single horizontal row (`y=673..704`):
            // inline `Ratio` label + Free + canonical aspect presets + inline `Rotation` label + `0°`/`180°`
            let ratios: &[(&str, Option<f32>)] = &[
                (state.tr("settings.crop.free", "Free"), None),
                ("16:9", Some(16.0 / 9.0)),
                ("9:16", Some(9.0 / 16.0)),
                ("1:1", Some(1.0)),
                ("4:3", Some(4.0 / 3.0)),
                ("4:5", Some(4.0 / 5.0)),
                ("16:10", Some(16.0 / 10.0)),
                ("10:16", Some(10.0 / 16.0)),
            ];
            let ratio_lbl_w = 40.0_f32;
            let rot_lbl_w = 56.0_f32;
            let rot_pill_w = 42.0_f32;
            let rot_block_w = rot_lbl_w + rot_pill_w * 2.0 + 10.0;
            let pills_area_w = (iw - ratio_lbl_w - rot_block_w - 14.0).max(240.0);
            let r_btn_w = (pills_area_w - ((ratios.len() as f32 - 1.0) * 6.0)) / (ratios.len() as f32);
            ctrls.push(PanelControl {
                id: "dlg.clip.ratioHdr".into(),
                rect: RectF { x: ix, y: y + 6.0, width: ratio_lbl_w, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: "Ratio".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            let cur_crop_ar =
                (state.edit_clip_crop_w * raw_vw) / (state.edit_clip_crop_h * raw_vh).max(1.0);
            let inferred_ratio_idx = ratios
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, &(_, r_opt))| r_opt.is_some_and(|r| (cur_crop_ar - r).abs() < 0.03))
                .map(|(i, _)| i)
                .unwrap_or(0);
            for (ri, &(lbl, ratio_opt)) in ratios.iter().enumerate() {
                let is_active = match state.edit_clip_crop_ratio {
                    Some(a) => ratio_opt.is_some_and(|b| (a - b).abs() < 0.02),
                    None => ri == inferred_ratio_idx,
                };
                ctrls.push(PanelControl {
                    id: format!("dlg.clip.ratio.{ri}"),
                    rect: RectF {
                        x: ix + ratio_lbl_w + (ri as f32) * (r_btn_w + 6.0),
                        y,
                        width: r_btn_w,
                        height: 30.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: lbl.into(),
                    value_label: String::new(),
                    active: is_active,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::EditClipSetCropRatio(ratio_opt),
                });
            }

            let rot_x = ix + iw - rot_block_w;
            ctrls.push(PanelControl {
                id: "dlg.clip.rotHdr".into(),
                rect: RectF { x: rot_x, y: y + 6.0, width: rot_lbl_w, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: "Rotation".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            for (ri, &deg) in [0_u16, 180].iter().enumerate() {
                ctrls.push(PanelControl {
                    id: format!("dlg.clip.rot.{deg}"),
                    rect: RectF {
                        x: rot_x + rot_lbl_w + (ri as f32) * (rot_pill_w + 6.0),
                        y,
                        width: rot_pill_w,
                        height: 30.0,
                    },
                    kind: PanelControlKind::PillButton,
                    label: format!("{deg}°"),
                    value_label: String::new(),
                    active: state.edit_clip_rotation_deg == deg,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::EditClipSetRotation(deg),
                });
            }
            y += 42.0;

            // Live 4 editable inline-labeled numeric boxes (`X (px) [0]  Y (px) [0]  Width (px) [1920]  Height (px) [1080]`, `F6-2`)
            let px_x = (state.edit_clip_crop_x * raw_vw).round() as i32;
            let px_y = (state.edit_clip_crop_y * raw_vh).round() as i32;
            let px_w = (state.edit_clip_crop_w * raw_vw).round().max(1.0) as i32;
            let px_h = (state.edit_clip_crop_h * raw_vh).round().max(1.0) as i32;
            let nw = (iw - 30.0) / 4.0;
            let crop_fields = [
                ("dlg.clip.x", state.tr("settings.crop.x", "X (px)"), EditClipCropField::X, &state.edit_clip_crop_x_draft, px_x),
                ("dlg.clip.y", state.tr("settings.crop.y", "Y (px)"), EditClipCropField::Y, &state.edit_clip_crop_y_draft, px_y),
                ("dlg.clip.w", state.tr("settings.crop.width", "Width (px)"), EditClipCropField::W, &state.edit_clip_crop_w_draft, px_w),
                ("dlg.clip.h", state.tr("settings.crop.height", "Height (px)"), EditClipCropField::H, &state.edit_clip_crop_h_draft, px_h),
            ];
            for (ni, (cid, lbl, field, draft, live_px)) in crop_fields.iter().enumerate() {
                let target = InputFocusTarget::EditClipCropField(*field);
                let is_focused = state.focused_input == Some(target);
                let bx = ix + (ni as f32) * (nw + 10.0);
                ctrls.push(PanelControl {
                    id: (*cid).into(),
                    rect: RectF { x: bx, y, width: nw, height: 30.0 },
                    kind: PanelControlKind::TextInput,
                    label: (*lbl).into(),
                    value_label: if is_focused {
                        (*draft).clone()
                    } else {
                        format!("{live_px}")
                    },
                    active: is_focused,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::InlineLabeledInput,
                    action: InspectorControlAction::FocusSettingsField(target),
                });
            }

            // Footer (`y=784..816`): left `Reset`, right `Cancel` + dirty-gated `[Pencil] Apply`
            let fy = panel.y + panel.height - 92.0;
            let is_dirty = state.edit_clip_is_dirty();
            ctrls.push(PanelControl {
                id: "dlg.clip.reset".into(),
                rect: RectF { x: ix, y: fy, width: 118.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("editor.editClipDialog.reset", "Reset").into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::EditClipReset,
            });
            ctrls.push(PanelControl {
                id: "dlg.clip.cancel".into(),
                rect: RectF { x: ix + iw - 166.0, y: fy, width: 72.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.cancel", "Cancel").into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            ctrls.push(PanelControl {
                id: "dlg.clip.apply".into(),
                rect: RectF { x: ix + iw - 86.0, y: fy, width: 86.0, height: 32.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr_bi("common.actions.apply", "Apply", "Appliquer").into(),
                value_label: String::new(),
                active: is_dirty,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::PrimaryIconButton(crate::lucide_data::VectorIcon::Pencil),
                action: if is_dirty {
                    InspectorControlAction::EditClipApply
                } else {
                    InspectorControlAction::None
                },
            });
            DialogLayoutResult {
                panel: Some(panel),
                body_rect: None,
                content_height: 0.0,
                controls: ctrls,
                preview_rect: Some(preview_rect),
                crop_rect: Some(crop_rect),
                trim_track_rect: Some(trim_track_rect),
            }
        }
        ActiveDialog::ManageRecordings => {
            // F10-2 & F10-3: Full scrollable recordings manager with sidecars, project cross-refs,
            // open-project lock, multi-select, and safe inline Recycle Bin confirmation.
            let panel_w = 680.0_f32.min((w - 40.0).max(500.0));
            let panel_h = 560.0_f32.min((h - 40.0).max(400.0));
            let panel = RectF {
                x: ((w - panel_w) * 0.5).round(),
                y: ((h - panel_h) * 0.5).round(),
                width: panel_w,
                height: panel_h,
            };
            let ix = panel.x + 22.0;
            let iw = panel.width - 44.0;
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF { x: panel.x + panel.width - 38.0, y: panel.y + 12.0, width: 26.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GhostButton,
                action: InspectorControlAction::DialogCancel,
            });

            let dir_str = state.effective_recordings_dir().display().to_string();
            let short_dir: String = dir_str
                .chars()
                .rev()
                .take(40)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            let top_y = panel.y + 52.0;
            ctrls.push(PanelControl {
                id: "dlg.mr.dir".into(),
                rect: RectF { x: ix, y: top_y, width: iw - 230.0, height: 28.0 },
                kind: PanelControlKind::PillButton,
                label: "Folder".into(),
                value_label: short_dir,
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::RecChangeFolder,
            });
            let bx0 = ix + iw - 224.0;
            for (bi, (bid, lbl, act)) in [
                ("chg", "Change", InspectorControlAction::RecChangeFolder),
                ("opn", "Open", InspectorControlAction::RecOpenFolder),
                ("ref", "Refresh", InspectorControlAction::ManageRecRefresh),
            ]
            .into_iter()
            .enumerate()
            {
                ctrls.push(PanelControl {
                    id: format!("dlg.mr.{bid}"),
                    rect: RectF { x: bx0 + (bi as f32) * 76.0, y: top_y, width: 70.0, height: 28.0 },
                    kind: PanelControlKind::PillButton,
                    label: lbl.into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: act,
                });
            }

            // Selection toolbar row (fixed above scrollable list)
            let bar_y = top_y + 34.0;
            let total_bytes: u64 = state.managed_recordings.iter().map(|b| b.total_size_bytes).sum();
            let selected_bytes: u64 = state
                .managed_recordings
                .iter()
                .filter(|b| state.managed_recordings_selected.contains(&b.primary_path))
                .map(|b| b.total_size_bytes)
                .sum();
            ctrls.push(PanelControl {
                id: "dlg.mr.selUnused".into(),
                rect: RectF { x: ix, y: bar_y, width: 112.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: "Select unused".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ManageRecSelectUnused,
            });
            ctrls.push(PanelControl {
                id: "dlg.mr.selAll".into(),
                rect: RectF { x: ix + 118.0, y: bar_y, width: 88.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: "Select all".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ManageRecSelectAll,
            });
            ctrls.push(PanelControl {
                id: "dlg.mr.selStats".into(),
                rect: RectF { x: ix + 216.0, y: bar_y + 3.0, width: iw - 216.0, height: 20.0 },
                kind: PanelControlKind::SectionHeader,
                label: format!(
                    "{} recordings · {} total",
                    state.managed_recordings.len(),
                    crate::recordings_store::format_bytes_human(total_bytes)
                ),
                value_label: if state.managed_recordings_selected.is_empty() {
                    String::new()
                } else {
                    format!(
                        "{} selected ({})",
                        state.managed_recordings_selected.len(),
                        crate::recordings_store::format_bytes_human(selected_bytes)
                    )
                },
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });

            let body_rect = RectF {
                x: panel.x + 1.0,
                y: bar_y + 34.0,
                width: panel.width - 2.0,
                height: (panel.height - (bar_y + 34.0 - panel.y) - 60.0).max(120.0),
            };
            let mut body_ctrls = Vec::new();
            let start_y = body_rect.y + 4.0;
            let mut y = start_y;

            if let Some(ref err_msg) = state.managed_recordings_error {
                body_ctrls.push(PanelControl {
                    id: "dlg.mr.err".into(),
                    rect: RectF { x: ix, y, width: iw, height: 28.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: err_msg.clone(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DangerOutline,
                    action: InspectorControlAction::None,
                });
                y += 34.0;
            }
            if !state.managed_recordings_corrupt.is_empty() {
                body_ctrls.push(PanelControl {
                    id: "dlg.mr.corrupt".into(),
                    rect: RectF { x: ix, y, width: iw, height: 26.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: format!(
                        "⚠ {} unreadable project file(s) skipped: {}",
                        state.managed_recordings_corrupt.len(),
                        state.managed_recordings_corrupt.join(", ")
                    ),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DangerOutline,
                    action: InspectorControlAction::None,
                });
                y += 32.0;
            }

            if state.managed_recordings_confirm_delete {
                let mut users: Vec<&str> = state
                    .managed_recordings
                    .iter()
                    .filter(|b| state.managed_recordings_selected.contains(&b.primary_path))
                    .flat_map(|b| b.used_by.iter().map(String::as_str))
                    .collect();
                users.sort_unstable();
                users.dedup();
                if !users.is_empty() {
                    body_ctrls.push(PanelControl {
                        id: "dlg.mr.users".into(),
                        rect: RectF { x: ix, y, width: iw, height: 28.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: format!("Selection used by {}", users.join(", ")),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::DangerOutline,
                        action: InspectorControlAction::None,
                    });
                    y += 34.0;
                }
            }
            if state.managed_recordings.is_empty() && state.managed_recordings_error.is_none() {
                body_ctrls.push(PanelControl {
                    id: "dlg.mr.empty".into(),
                    rect: RectF { x: ix, y: y + 12.0, width: iw, height: 34.0 },
                    kind: PanelControlKind::PillButton,
                    label: state
                        .tr_bi(
                            "editor.recordingsDialog.empty",
                            "No recordings found in folder",
                            "Aucun enregistrement trouvé dans le dossier",
                        )
                        .to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ManageRecRefresh,
                });
                y += 52.0;
            } else {
                for (ri, bundle) in state.managed_recordings.iter().enumerate() {
                    let checked = state
                        .managed_recordings_selected
                        .contains(&bundle.primary_path);
                    let size_lbl = crate::recordings_store::format_bytes_human(bundle.total_size_bytes);
                    let mut meta_parts = vec![size_lbl];
                    if !bundle.sidecars.is_empty() {
                        meta_parts.push(format!("+{} sidecar", bundle.sidecars.len()));
                    }
                    if bundle.in_open_project {
                        meta_parts.push("In open project".into());
                    } else if !bundle.used_by.is_empty() {
                        meta_parts.push(format!("Used by {}", bundle.used_by.join(", ")));
                    } else {
                        meta_parts.push("Unused".into());
                    }
                    let check_w = 30.0;
                    let open_w = 56.0;
                    let rev_w = 60.0;
                    let main_w = (iw - check_w - open_w - rev_w - 18.0).max(160.0);
                    body_ctrls.push(PanelControl {
                        id: format!("dlg.mr.chk.{ri}"),
                        rect: RectF { x: ix, y, width: check_w, height: 36.0 },
                        kind: PanelControlKind::PillButton,
                        label: if bundle.in_open_project {
                            "🔒"
                        } else if checked {
                            "☑"
                        } else {
                            "☐"
                        }
                        .into(),
                        value_label: String::new(),
                        active: checked,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: if bundle.in_open_project {
                            InspectorControlAction::None
                        } else {
                            InspectorControlAction::ManageRecToggleSelect(bundle.primary_path.clone())
                        },
                    });
                    body_ctrls.push(PanelControl {
                        id: format!("dlg.mr.item.{ri}"),
                        rect: RectF { x: ix + check_w + 6.0, y, width: main_w, height: 36.0 },
                        kind: PanelControlKind::PillButton,
                        label: bundle.name.clone(),
                        value_label: meta_parts.join(" · "),
                        active: checked,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: if bundle.in_open_project {
                            InspectorControlAction::None
                        } else {
                            InspectorControlAction::ManageRecToggleSelect(bundle.primary_path.clone())
                        },
                    });
                    body_ctrls.push(PanelControl {
                        id: format!("dlg.mr.open.{ri}"),
                        rect: RectF { x: ix + check_w + main_w + 12.0, y, width: open_w, height: 36.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Open".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ManageRecOpen(bundle.primary_path.clone()),
                    });
                    body_ctrls.push(PanelControl {
                        id: format!("dlg.mr.rev.{ri}"),
                        rect: RectF {
                            x: ix + check_w + main_w + open_w + 18.0,
                            y,
                            width: rev_w,
                            height: 36.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: "Reveal".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ManageRecReveal(bundle.primary_path.clone()),
                    });
                    y += 42.0;
                }
            }

            let content_h = (y - start_y + 10.0).max(0.0);
            let max_scroll = (content_h - body_rect.height).max(0.0);
            let scroll = state.dialog_scroll_y.clamp(0.0, max_scroll);
            if scroll > 0.0 {
                for c in &mut body_ctrls {
                    c.rect.y -= scroll;
                }
            }
            ctrls.extend(body_ctrls);

            let fy = panel.y + panel.height - 48.0;
            if state.managed_recordings_confirm_delete && !state.managed_recordings_selected.is_empty() {
                ctrls.push(PanelControl {
                    id: "dlg.mr.cancelDel".into(),
                    rect: RectF { x: ix, y: fy, width: 96.0, height: 32.0 },
                    kind: PanelControlKind::PillButton,
                    label: "Cancel".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ManageRecCancelDelete,
                });
                ctrls.push(PanelControl {
                    id: "dlg.mr.confirmDel".into(),
                    rect: RectF { x: ix + 104.0, y: fy, width: 280.0, height: 32.0 },
                    kind: PanelControlKind::ActionButton,
                    label: format!(
                        "Move {} to Recycle Bin ({})",
                        state.managed_recordings_selected.len(),
                        crate::recordings_store::format_bytes_human(selected_bytes)
                    ),
                    value_label: String::new(),
                    active: true,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DangerOutline,
                    action: InspectorControlAction::ManageRecConfirmDelete,
                });
            } else {
                ctrls.push(PanelControl {
                    id: "dlg.mr.reset".into(),
                    rect: RectF { x: ix, y: fy, width: 124.0, height: 32.0 },
                    kind: PanelControlKind::PillButton,
                    label: "Reset folder".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::RecResetFolder,
                });
                if !state.managed_recordings_selected.is_empty() {
                    ctrls.push(PanelControl {
                        id: "dlg.mr.delSel".into(),
                        rect: RectF { x: ix + 132.0, y: fy, width: 224.0, height: 32.0 },
                        kind: PanelControlKind::ActionButton,
                        label: format!(
                            "Delete {} ({})",
                            state.managed_recordings_selected.len(),
                            crate::recordings_store::format_bytes_human(selected_bytes)
                        ),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::DangerOutline,
                        action: InspectorControlAction::ManageRecRequestDeleteSelected,
                    });
                }
            }
            ctrls.push(PanelControl {
                id: "dlg.mr.close".into(),
                rect: RectF { x: ix + iw - 96.0, y: fy, width: 96.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.close", "Close").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            DialogLayoutResult::scrollable(panel, body_rect, content_h, ctrls)
        }
        ActiveDialog::Shortcuts => {
            // Exact v2.5.0 `22_dialog_shortcuts.png`: 420×764 centered modal at y=66..830
            // F7-1..F7-3: Draft state, fixed/configurable conflict banner + Swap, full FIXED_SHORTCUTS, per-row Reset.
            let active_sc = state.shortcuts_draft.as_ref().unwrap_or(&state.shortcuts);
            let panel_w = 420.0_f32.min((w - 40.0).max(360.0));
            let panel_h = 764.0_f32.min((h - 32.0).max(420.0));
            let panel = RectF {
                x: ((w - panel_w) * 0.5).round(),
                y: 66.0_f32.min((h - panel_h - 12.0).max(12.0)).round(),
                width: panel_w,
                height: panel_h,
            };
            let ix = panel.x + 24.0;
            let iw = panel.width - 48.0;
            let body_rect = RectF {
                x: panel.x + 1.0,
                y: panel.y + 58.0,
                width: panel.width - 2.0,
                height: (panel.height - 130.0).max(120.0),
            };
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF {
                    x: panel.x + panel.width - 42.0,
                    y: panel.y + 18.0,
                    width: 28.0,
                    height: 28.0,
                },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GhostButton,
                action: InspectorControlAction::ShortcutsCancelDraft,
            });

            let mut body_ctrls = Vec::new();
            let start_y = body_rect.y + 4.0;
            let mut y = start_y;

            if let Some(ref err_msg) = state.shortcut_conflict_error {
                body_ctrls.push(PanelControl {
                    id: "dlg.sc.err".into(),
                    rect: RectF { x: ix, y, width: iw, height: 28.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: err_msg.clone(),
                    value_label: String::new(),
                    active: true,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DangerOutline,
                    action: InspectorControlAction::None,
                });
                y += 34.0;
            }
            if let Some((_, other_act, _)) = state.shortcut_pending_swap {
                body_ctrls.push(PanelControl {
                    id: "dlg.sc.swapPrompt".into(),
                    rect: RectF { x: ix, y, width: iw - 132.0, height: 28.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: format!("⚠ Already used by {}", other_act.label()),
                    value_label: String::new(),
                    active: true,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DangerOutline,
                    action: InspectorControlAction::None,
                });
                body_ctrls.push(PanelControl {
                    id: "dlg.sc.swapOk".into(),
                    rect: RectF { x: ix + iw - 126.0, y, width: 58.0, height: 28.0 },
                    kind: PanelControlKind::ActionButton,
                    label: "Swap".into(),
                    value_label: String::new(),
                    active: true,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ShortcutsSwapConflict,
                });
                body_ctrls.push(PanelControl {
                    id: "dlg.sc.swapNo".into(),
                    rect: RectF { x: ix + iw - 62.0, y, width: 62.0, height: 28.0 },
                    kind: PanelControlKind::PillButton,
                    label: "Cancel".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ShortcutsCancelConflict,
                });
                y += 36.0;
            }

            body_ctrls.push(PanelControl {
                id: "dlg.sc.globalHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state
                    .tr("shortcuts.globalRecording", "Recording & Global")
                    .to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 26.0;
            let mut row_idx = 0usize;
            for &sc_act in crate::shortcuts_store::ShortcutActionId::global_actions() {
                let capturing = state.capturing_shortcut == Some(sc_act);
                let modified = active_sc.is_modified(sc_act);
                let keycap = if capturing {
                    "Press key...".to_owned()
                } else {
                    active_sc.binding_for(sc_act).format_keycap()
                };
                let row_w = if modified { iw - 30.0 } else { iw };
                body_ctrls.push(PanelControl {
                    id: format!("dlg.sc.{row_idx}"),
                    rect: RectF { x: ix, y, width: row_w, height: 34.0 },
                    kind: PanelControlKind::KeycapRow,
                    label: sc_act.label().into(),
                    value_label: keycap,
                    active: capturing,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ShortcutBeginCapture(sc_act),
                });
                if modified {
                    body_ctrls.push(PanelControl {
                        id: format!("dlg.sc.oneReset.{row_idx}"),
                        rect: RectF { x: ix + iw - 26.0, y: y + 4.0, width: 26.0, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: "↺".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::ResetIconButton,
                        action: InspectorControlAction::ShortcutsResetSingle(sc_act),
                    });
                }
                row_idx += 1;
                y += 40.0;
            }
            y += 8.0;

            body_ctrls.push(PanelControl {
                id: "dlg.sc.cfgHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("shortcuts.configurable", "Configurable").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 26.0;
            for &sc_act in crate::shortcuts_store::ShortcutActionId::editor_actions() {
                let capturing = state.capturing_shortcut == Some(sc_act);
                let modified = active_sc.is_modified(sc_act);
                let keycap = if capturing {
                    "Press key...".to_owned()
                } else {
                    active_sc.binding_for(sc_act).format_keycap()
                };
                let row_w = if modified { iw - 30.0 } else { iw };
                body_ctrls.push(PanelControl {
                    id: format!("dlg.sc.{row_idx}"),
                    rect: RectF { x: ix, y, width: row_w, height: 34.0 },
                    kind: PanelControlKind::KeycapRow,
                    label: sc_act.label().into(),
                    value_label: keycap,
                    active: capturing,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ShortcutBeginCapture(sc_act),
                });
                if modified {
                    body_ctrls.push(PanelControl {
                        id: format!("dlg.sc.oneReset.{row_idx}"),
                        rect: RectF { x: ix + iw - 26.0, y: y + 4.0, width: 26.0, height: 26.0 },
                        kind: PanelControlKind::PillButton,
                        label: "↺".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::ResetIconButton,
                        action: InspectorControlAction::ShortcutsResetSingle(sc_act),
                    });
                }
                row_idx += 1;
                y += 40.0;
            }
            y += 12.0;
            body_ctrls.push(PanelControl {
                id: "dlg.sc.fixHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("shortcuts.fixed", "Fixed").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 26.0;
            for (i, &(desc, k)) in crate::shortcuts_store::FIXED_SHORTCUTS.iter().enumerate() {
                body_ctrls.push(PanelControl {
                    id: format!("dlg.sc.fix.{i}"),
                    rect: RectF { x: ix, y, width: iw, height: 32.0 },
                    kind: PanelControlKind::KeycapRow,
                    label: desc.into(),
                    value_label: k.into(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 40.0;
            }

            let content_h = (y - start_y + 10.0).max(0.0);
            let max_scroll = (content_h - body_rect.height).max(0.0);
            let scroll = state.dialog_scroll_y.clamp(0.0, max_scroll);
            if scroll > 0.0 {
                for c in &mut body_ctrls {
                    c.rect.y -= scroll;
                }
            }
            ctrls.extend(body_ctrls);

            let fy = panel.y + panel.height - 56.0;
            ctrls.push(PanelControl {
                id: "dlg.sc.reset".into(),
                rect: RectF { x: ix, y: fy, width: 138.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("shortcuts.reset", "Reset to defaults").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GhostIconButton(crate::lucide_data::VectorIcon::RotateCcw),
                action: InspectorControlAction::ShortcutsResetDefaults,
            });
            ctrls.push(PanelControl {
                id: "dlg.sc.cancel".into(),
                rect: RectF { x: ix + iw - 138.0, y: fy, width: 68.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.cancel", "Cancel").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GhostButton,
                action: InspectorControlAction::ShortcutsCancelDraft,
            });
            ctrls.push(PanelControl {
                id: "dlg.sc.save".into(),
                rect: RectF { x: ix + iw - 62.0, y: fy, width: 62.0, height: 32.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("common.actions.save", "Save").to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ShortcutsSaveDraft,
            });
            DialogLayoutResult::scrollable(panel, body_rect, content_h, ctrls)
        }
        ActiveDialog::About => {
            // F11-2: Real About dialog with CARGO_PKG_VERSION, Windows/arch, GPU backend, MIT copyright,
            // clickable website & GitHub links, and Copy button.
            let pw = 460.0_f32.min((w - 40.0).max(320.0));
            let ph = 320.0_f32.min((h - 40.0).max(260.0));
            let panel = RectF {
                x: ((w - pw) * 0.5).round(),
                y: ((h - ph) * 0.5).round().max(16.0),
                width: pw,
                height: ph,
            };
            let ix = panel.x + 24.0;
            let iw = panel.width - 48.0;
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF { x: panel.x + panel.width - 38.0, y: panel.y + 14.0, width: 26.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GhostButton,
                action: InspectorControlAction::DialogCancel,
            });
            ctrls.push(PanelControl {
                id: "dlg.about.version".into(),
                rect: RectF { x: ix, y: panel.y + 62.0, width: iw, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: format!("OpenScreen Native ({}/{})", std::env::consts::OS, std::env::consts::ARCH),
                value_label: format!("v{}", crate::settings_store::APP_VERSION),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            ctrls.push(PanelControl {
                id: "dlg.about.gpu".into(),
                rect: RectF { x: ix, y: panel.y + 104.0, width: iw, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: "Renderer & Compositor".into(),
                value_label: state.gpu_backend_label.clone(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            let hw = (iw - 10.0) * 0.5;
            ctrls.push(PanelControl {
                id: "dlg.about.web".into(),
                rect: RectF { x: ix, y: panel.y + 148.0, width: hw, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: "getopenscreen.com".into(),
                value_label: "↗".into(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::AboutOpenUrl("https://getopenscreen.com"),
            });
            ctrls.push(PanelControl {
                id: "dlg.about.github".into(),
                rect: RectF { x: ix + hw + 10.0, y: panel.y + 148.0, width: hw, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: "GitHub Repository".into(),
                value_label: "↗".into(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::AboutOpenUrl("https://github.com/getopenscreen/openscreen"),
            });
            ctrls.push(PanelControl {
                id: "dlg.about.license".into(),
                rect: RectF { x: ix, y: panel.y + 194.0, width: iw, height: 22.0 },
                kind: PanelControlKind::SectionHeader,
                label: "© OpenScreen Contributors · Released under the MIT License".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            let fy = panel.y + panel.height - 50.0;
            ctrls.push(PanelControl {
                id: "dlg.about.copy".into(),
                rect: RectF { x: ix, y: fy, width: 104.0, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.copy", "Copy info").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::AboutCopyInfo,
            });
            ctrls.push(PanelControl {
                id: "dlg.about.diagnostics".into(),
                rect: RectF { x: ix + 112.0, y: fy, width: 146.0, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: state
                    .tr("common.actions.saveDiagnostics", "Save Diagnostics")
                    .to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::AboutSaveDiagnostics,
            });
            ctrls.push(PanelControl {
                id: "dlg.about.close".into(),
                rect: RectF { x: ix + iw - 96.0, y: fy, width: 96.0, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("common.actions.close", "Close").to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            DialogLayoutResult::simple(Some(panel), ctrls)
        }
        ActiveDialog::RecordSourcePicker => {
            // Exact v2.5.0 `SourceModal` (`660×540` centered visual display & window picker)
            let pw = 660.0_f32.min((w - 40.0).max(440.0));
            let ph = 540.0_f32.min((h - 40.0).max(380.0));
            let panel = RectF {
                x: (w - pw) * 0.5,
                y: (h - ph) * 0.5,
                width: pw,
                height: ph,
            };
            let ix = panel.x + 22.0;
            let iw = panel.width - 44.0;
            // Header Refresh + Close buttons
            ctrls.push(PanelControl {
                id: "src.refresh".into(),
                rect: RectF {
                    x: panel.x + panel.width - 72.0,
                    y: panel.y + 12.0,
                    width: 28.0,
                    height: 28.0,
                },
                kind: PanelControlKind::ActionButton,
                label: state.tr("common.actions.refresh", "Refresh").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::InlineActionBadge(
                    crate::lucide_data::VectorIcon::RefreshCw,
                ),
                action: InspectorControlAction::RefreshRecordSources,
            });
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF {
                    x: panel.x + panel.width - 38.0,
                    y: panel.y + 12.0,
                    width: 28.0,
                    height: 28.0,
                },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });

            let displays: Vec<(usize, &DisplaySourceOption)> = state
                .rec_sources
                .iter()
                .enumerate()
                .filter(|(_, s)| s.source_type != "window")
                .collect();
            let windows: Vec<(usize, &DisplaySourceOption)> = state
                .rec_sources
                .iter()
                .enumerate()
                .filter(|(_, s)| s.source_type == "window")
                .collect();

            let tab_y = panel.y + 54.0;
            let tab_w = 138.0_f32;
            ctrls.push(PanelControl {
                id: "src.tab.screens".into(),
                rect: RectF { x: ix, y: tab_y, width: tab_w, height: 32.0 },
                kind: PanelControlKind::SegmentedTab,
                label: state.tr("editor.rec.sourceModal.screens", "Screens ({{count}})")
                    .replace("{{count}}", &displays.len().to_string()),
                value_label: String::new(),
                active: state.rec_source_modal_tab != "windows",
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetRecordSourceModalTab("screens"),
            });
            ctrls.push(PanelControl {
                id: "src.tab.windows".into(),
                rect: RectF { x: ix + tab_w + 8.0, y: tab_y, width: tab_w, height: 32.0 },
                kind: PanelControlKind::SegmentedTab,
                label: state.tr("editor.rec.sourceModal.windows", "Windows ({{count}})")
                    .replace("{{count}}", &windows.len().to_string()),
                value_label: String::new(),
                active: state.rec_source_modal_tab == "windows",
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::SetRecordSourceModalTab("windows"),
            });

            let active_list = if state.rec_source_modal_tab == "windows" {
                &windows
            } else {
                &displays
            };
            let grid_y = tab_y + 46.0;
            let grid_max_y = panel.y + panel.height - 56.0;
            let body_rect = RectF {
                x: panel.x + 12.0,
                y: grid_y - 4.0,
                width: (panel.width - 24.0).max(120.0),
                height: (grid_max_y - grid_y + 4.0).max(80.0),
            };
            let gap = 14.0_f32;
            let card_w = (iw - gap) * 0.5;
            let card_h = 166.0_f32;
            let total_rows = active_list.len().div_ceil(2);
            let content_height = if total_rows == 0 {
                80.0
            } else {
                (total_rows as f32) * (card_h + gap) + 8.0
            };
            let max_scroll = (content_height - body_rect.height).max(0.0);
            let scroll_y = state.dialog_scroll_y.clamp(0.0, max_scroll);

            if active_list.is_empty() {
                ctrls.push(PanelControl {
                    id: "src.empty".into(),
                    rect: RectF { x: ix, y: grid_y + 40.0, width: iw, height: 40.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state
                        .tr(
                            "editor.rec.noSourcesFound",
                            "No capture sources found in this category. Click Refresh to rescan.",
                        )
                        .to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DashedNotice,
                    action: InspectorControlAction::None,
                });
            } else {
                for (ci, &(orig_idx, src)) in active_list.iter().enumerate() {
                    let col = ci % 2;
                    let row = ci / 2;
                    let cy = grid_y + (row as f32) * (card_h + gap) - scroll_y;
                    let is_sel = state.rec_source_chosen && state.rec_source_idx == orig_idx;
                    let short_name = src
                        .label
                        .split(" · ")
                        .next()
                        .unwrap_or(&src.label)
                        .to_string();
                    ctrls.push(PanelControl {
                        id: format!("src.item.{}", src.id),
                        rect: RectF {
                            x: ix + (col as f32) * (card_w + gap),
                            y: cy,
                            width: card_w,
                            height: card_h,
                        },
                        kind: PanelControlKind::PillButton,
                        label: short_name,
                        value_label: format!("{}×{}", src.width, src.height),
                        active: is_sel,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::SourceThumbCard {
                            is_window: src.source_type == "window",
                            resolution: format!("{}×{}", src.width, src.height),
                        },
                        action: InspectorControlAction::SelectRecordSourceById(src.id.clone()),
                    });
                }
            }

            ctrls.push(PanelControl {
                id: "src.cancel".into(),
                rect: RectF {
                    x: panel.x + panel.width - 114.0,
                    y: panel.y + panel.height - 46.0,
                    width: 92.0,
                    height: 32.0,
                },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.cancel", "Cancel").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });

            DialogLayoutResult::scrollable(panel, body_rect, content_height, ctrls)
        }
        ActiveDialog::ChatHistory => {
            let pw = 460.0_f32.min((w - 40.0).max(360.0));
            let ph = 440.0_f32.min((h - 40.0).max(320.0));
            let panel = RectF {
                x: ((w - pw) * 0.5).round(),
                y: ((h - ph) * 0.5).round(),
                width: pw,
                height: ph,
            };
            let ix = panel.x + 22.0;
            let iw = panel.width - 44.0;
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF {
                    x: panel.x + panel.width - 42.0,
                    y: panel.y + 16.0,
                    width: 28.0,
                    height: 28.0,
                },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            let mut y = panel.y + 64.0;
            for (si, sess) in state.chat_sessions.sessions.iter().take(7).enumerate() {
                let active = sess.id == state.chat_sessions.active_session_id;
                let msg_cnt = format!("{} msgs", sess.messages.len());
                ctrls.push(PanelControl {
                    id: format!("dlg.ch.sess.{si}"),
                    rect: RectF { x: ix, y, width: iw - 42.0, height: 38.0 },
                    kind: PanelControlKind::PillButton,
                    label: sess.title.clone(),
                    value_label: msg_cnt,
                    active,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ChatSelectSession(sess.id.clone()),
                });
                ctrls.push(PanelControl {
                    id: format!("dlg.ch.del.{si}"),
                    rect: RectF { x: ix + iw - 36.0, y, width: 36.0, height: 38.0 },
                    kind: PanelControlKind::PillButton,
                    label: "×".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ChatDeleteSession(sess.id.clone()),
                });
                y += 44.0;
            }
            let fy = panel.y + panel.height - 50.0;
            ctrls.push(PanelControl {
                id: "dlg.ch.new".into(),
                rect: RectF { x: ix, y: fy, width: 120.0, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: "+ New chat".into(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ChatNewConversation,
            });
            ctrls.push(PanelControl {
                id: "dlg.ch.close".into(),
                rect: RectF { x: ix + iw - 92.0, y: fy, width: 92.0, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.close", "Close").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            DialogLayoutResult::simple(Some(panel), ctrls)
        }
        ActiveDialog::TranscriptReview => {
            let (panel, body, controls) = crate::transcript_review::dialog(state, w, h);
            match body {
                Some((frame, content)) => {
                    DialogLayoutResult::scrollable(panel, frame, content, controls)
                }
                None => DialogLayoutResult::simple(Some(panel), controls),
            }
        }
        ActiveDialog::UnsavedChanges => {
            // CHK-1 & F5-1: Unsaved/busy confirmation modal
            let pw = 460.0_f32.min((w - 40.0).max(320.0));
            let ph = 216.0_f32.min((h - 40.0).max(180.0));
            let panel = RectF {
                x: ((w - pw) * 0.5).round(),
                y: ((h - ph) * 0.5).round().max(16.0),
                width: pw,
                height: ph,
            };
            let ix = panel.x + 24.0;
            let iw = panel.width - 48.0;
            let body_msg = if state.export_is_busy() {
                "An export is still running. Discarding now will cancel it and lose unsaved edits."
            } else {
                state.tr("dialogs.unsavedChanges.message", "You have unsaved changes.")
            };
            ctrls.push(PanelControl {
                id: "dlg.unsaved.msg".into(),
                rect: RectF { x: ix, y: panel.y + 66.0, width: iw, height: 48.0 },
                kind: PanelControlKind::SectionHeader,
                label: body_msg.into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            let fy = panel.y + panel.height - 52.0;
            ctrls.push(PanelControl {
                id: "dlg.unsaved.cancel".into(),
                rect: RectF { x: ix, y: fy, width: 88.0, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.cancel", "Cancel").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::UnsavedCancel,
            });
            ctrls.push(PanelControl {
                id: "dlg.unsaved.discard".into(),
                rect: RectF { x: ix + iw - 292.0, y: fy, width: 100.0, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("dialogs.unsavedChanges.modal.discard", "Discard").into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::DangerOutline,
                action: InspectorControlAction::UnsavedDiscard,
            });
            ctrls.push(PanelControl {
                id: "dlg.unsaved.save".into(),
                rect: RectF { x: ix + iw - 184.0, y: fy, width: 184.0, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("dialogs.unsavedChanges.modal.saveAndContinue", "Save & continue").into(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::UnsavedSaveContinue,
            });
            DialogLayoutResult::simple(Some(panel), ctrls)
        }
        ActiveDialog::OpenProject => {
            // F5-3: Open Project modal with search, ↑↓/Enter nav, inline delete + Recycle Bin toggle + Browse
            let panel_w = 580.0_f32.min((w - 40.0).max(440.0));
            let panel_h = 540.0_f32.min((h - 40.0).max(380.0));
            let panel = RectF {
                x: ((w - panel_w) * 0.5).round(),
                y: ((h - panel_h) * 0.5).round(),
                width: panel_w,
                height: panel_h,
            };
            let ix = panel.x + 22.0;
            let iw = panel.width - 44.0;
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF { x: panel.x + panel.width - 38.0, y: panel.y + 14.0, width: 26.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GhostButton,
                action: InspectorControlAction::DialogCancel,
            });
            ctrls.push(PanelControl {
                id: "dlg.op.search".into(),
                rect: RectF { x: ix, y: panel.y + 54.0, width: iw, height: 32.0 },
                kind: PanelControlKind::TextInput,
                label: "Search".into(),
                value_label: if state.open_project_search.is_empty() {
                    "Filter projects by name…".into()
                } else {
                    state.open_project_search.clone()
                },
                active: state.focused_input == Some(InputFocusTarget::OpenProjectSearch),
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::FocusSettingsField(InputFocusTarget::OpenProjectSearch),
            });

            let body_rect = RectF {
                x: panel.x + 1.0,
                y: panel.y + 96.0,
                width: panel.width - 2.0,
                height: (panel.height - 156.0).max(120.0),
            };
            let q = state.open_project_search.trim().to_ascii_lowercase();
            let filtered: Vec<&crate::recordings_store::OpenProjectEntry> = state
                .open_project_entries
                .iter()
                .filter(|p| {
                    q.is_empty()
                        || p.title.to_ascii_lowercase().contains(&q)
                        || p.path.to_string_lossy().to_ascii_lowercase().contains(&q)
                })
                .collect();

            let mut body_ctrls = Vec::new();
            let start_y = body_rect.y + 4.0;
            let mut y = start_y;
            if let Some(err) = &state.open_project_error {
                body_ctrls.push(PanelControl {
                    id: "dlg.op.err".into(),
                    rect: RectF { x: ix, y, width: iw, height: 28.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: err.clone(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DangerOutline,
                    action: InspectorControlAction::None,
                });
                y += 34.0;
            }
            if filtered.is_empty() {
                body_ctrls.push(PanelControl {
                    id: "dlg.op.empty".into(),
                    rect: RectF { x: ix, y: y + 10.0, width: iw, height: 34.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: "No saved projects found. Use Browse files to open a .openscreen project.".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 50.0;
            } else {
                for (fi, entry) in filtered.iter().enumerate() {
                    let is_sel = fi == state.open_project_selected_idx.min(filtered.len().saturating_sub(1));
                    let confirming = state.open_project_confirm_delete_path.as_ref() == Some(&entry.path);
                    let meta = if entry.is_currently_open {
                        format!("{} · Currently open", crate::recordings_store::format_bytes_human(entry.size_bytes))
                    } else {
                        crate::recordings_store::format_bytes_human(entry.size_bytes)
                    };
                    let open_w = 58.0;
                    let del_w = 66.0;
                    let main_w = (iw - open_w - del_w - 12.0).max(180.0);
                    body_ctrls.push(PanelControl {
                        id: format!("dlg.op.row.{fi}"),
                        rect: RectF { x: ix, y, width: main_w, height: 36.0 },
                        kind: PanelControlKind::PillButton,
                        label: entry.title.clone(),
                        value_label: meta,
                        active: is_sel,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::OpenProjectSelect(fi),
                    });
                    body_ctrls.push(PanelControl {
                        id: format!("dlg.op.open.{fi}"),
                        rect: RectF { x: ix + main_w + 6.0, y, width: open_w, height: 36.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state.tr_bi("common.actions.open", "Open", "Ouvrir").into(),
                        value_label: String::new(),
                        active: is_sel,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::OpenProjectConfirm(entry.path.clone()),
                    });
                    body_ctrls.push(PanelControl {
                        id: format!("dlg.op.del.{fi}"),
                        rect: RectF { x: ix + main_w + open_w + 12.0, y, width: del_w, height: 36.0 },
                        kind: PanelControlKind::PillButton,
                        label: if entry.is_currently_open {
                            state.tr_bi("dialogs.openProject.current", "Current", "Actuel")
                        } else {
                            state.tr_bi("common.actions.delete", "Delete", "Supprimer")
                        }
                        .into(),
                        value_label: String::new(),
                        active: confirming,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: if entry.is_currently_open {
                            ControlVisual::Default
                        } else {
                            ControlVisual::DangerOutline
                        },
                        action: if entry.is_currently_open {
                            InspectorControlAction::None
                        } else {
                            InspectorControlAction::OpenProjectRequestDelete(entry.path.clone())
                        },
                    });
                    y += 42.0;

                    if confirming && !entry.is_currently_open {
                        if !entry.owned_recordings.is_empty() {
                            let rec_lbl = format!(
                                "Also move its recordings to the Recycle Bin ({})",
                                crate::recordings_store::format_bytes_human(entry.owned_recordings_bytes)
                            );
                            body_ctrls.push(PanelControl {
                                id: format!("dlg.op.delRecs.{fi}"),
                                rect: RectF { x: ix + 8.0, y, width: iw - 16.0, height: 30.0 },
                                kind: PanelControlKind::ToggleRow,
                                label: rec_lbl,
                                value_label: if state.open_project_delete_recordings { "On" } else { "Off" }.into(),
                                active: state.open_project_delete_recordings,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::OpenProjectToggleDeleteRecs,
                            });
                            y += 34.0;
                        }
                        if entry.shared_recordings_count > 0 {
                            body_ctrls.push(PanelControl {
                                id: format!("dlg.op.shared.{fi}"),
                                rect: RectF { x: ix + 8.0, y, width: iw - 16.0, height: 20.0 },
                                kind: PanelControlKind::SectionHeader,
                                label: format!(
                                    "{} recording(s) shared with other projects will be kept.",
                                    entry.shared_recordings_count
                                ),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::None,
                            });
                            y += 24.0;
                        }
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.op.delCancel.{fi}"),
                            rect: RectF { x: ix + 8.0, y, width: 84.0, height: 28.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Cancel".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::OpenProjectCancelDelete,
                        });
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.op.delOk.{fi}"),
                            rect: RectF { x: ix + 98.0, y, width: 152.0, height: 28.0 },
                            kind: PanelControlKind::ActionButton,
                            label: "Delete project".into(),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DangerOutline,
                            action: InspectorControlAction::OpenProjectConfirmDelete(entry.path.clone()),
                        });
                        y += 36.0;
                    }
                }
            }

            let content_h = (y - start_y + 10.0).max(0.0);
            let max_scroll = (content_h - body_rect.height).max(0.0);
            let scroll = state.dialog_scroll_y.clamp(0.0, max_scroll);
            if scroll > 0.0 {
                for c in &mut body_ctrls {
                    c.rect.y -= scroll;
                }
            }
            ctrls.extend(body_ctrls);

            let fy = panel.y + panel.height - 48.0;
            ctrls.push(PanelControl {
                id: "dlg.op.browse".into(),
                rect: RectF { x: ix, y: fy, width: 132.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: "Browse files…".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::OpenProjectBrowse,
            });
            ctrls.push(PanelControl {
                id: "dlg.op.cancel".into(),
                rect: RectF { x: ix + iw - 92.0, y: fy, width: 92.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.cancel", "Cancel").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            DialogLayoutResult::scrollable(panel, body_rect, content_h, ctrls)
        }
        ActiveDialog::NewProject => {
            // F5-3: New Project modal with project title input + Import Media / Screen Recording starting points
            let pw = 460.0_f32.min((w - 40.0).max(320.0));
            let ph = 270.0_f32.min((h - 40.0).max(220.0));
            let panel = RectF {
                x: ((w - pw) * 0.5).round(),
                y: ((h - ph) * 0.5).round().max(16.0),
                width: pw,
                height: ph,
            };
            let ix = panel.x + 24.0;
            let iw = panel.width - 48.0;
            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF { x: panel.x + panel.width - 38.0, y: panel.y + 14.0, width: 26.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GhostButton,
                action: InspectorControlAction::DialogCancel,
            });
            ctrls.push(PanelControl {
                id: "dlg.np.title".into(),
                rect: RectF { x: ix, y: panel.y + 62.0, width: iw, height: 34.0 },
                kind: PanelControlKind::TextInput,
                label: "Project title".into(),
                value_label: if state.new_project_title_draft.is_empty() {
                    "Untitled Project".into()
                } else {
                    state.new_project_title_draft.clone()
                },
                active: state.focused_input == Some(InputFocusTarget::NewProjectTitle),
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::FocusSettingsField(InputFocusTarget::NewProjectTitle),
            });
            let hw = (iw - 12.0) * 0.5;
            ctrls.push(PanelControl {
                id: "dlg.np.media".into(),
                rect: RectF { x: ix, y: panel.y + 114.0, width: hw, height: 76.0 },
                kind: PanelControlKind::PillButton,
                label: "Import media".into(),
                value_label: "Start from video or images".into(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::ExportQualityCard,
                action: InspectorControlAction::NewProjectCreateMedia,
            });
            ctrls.push(PanelControl {
                id: "dlg.np.record".into(),
                rect: RectF { x: ix + hw + 12.0, y: panel.y + 114.0, width: hw, height: 76.0 },
                kind: PanelControlKind::PillButton,
                label: "Screen recording".into(),
                value_label: "Capture display or window".into(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::ExportQualityCard,
                action: InspectorControlAction::NewProjectCreateRecord,
            });
            ctrls.push(PanelControl {
                id: "dlg.np.cancel".into(),
                rect: RectF { x: ix + iw - 92.0, y: panel.y + panel.height - 50.0, width: 92.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.cancel", "Cancel").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            DialogLayoutResult::simple(Some(panel), ctrls)
        }
        ActiveDialog::ElevenLabsSetupGuide => {
            // Round 17 (`#314`): Dedicated visual ElevenLabs API Key Setup Guide modal (~660x640, scrollable)
            let panel_w = 660.0_f32.min((w - 40.0).max(480.0));
            let panel_h = 640.0_f32.min((h - 40.0).max(460.0));
            let panel = RectF {
                x: ((w - panel_w) * 0.5).round(),
                y: ((h - panel_h) * 0.5).round(),
                width: panel_w,
                height: panel_h,
            };
            let ix = panel.x + 28.0;
            let iw = panel.width - 56.0;
            let gw = (iw - 12.0).max(320.0);

            ctrls.push(PanelControl {
                id: "dlg.closeX".into(),
                rect: RectF {
                    x: panel.x + panel.width - 44.0,
                    y: panel.y + 18.0,
                    width: 28.0,
                    height: 28.0,
                },
                kind: PanelControlKind::PillButton,
                label: "×".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GhostButton,
                action: InspectorControlAction::DialogCancel,
            });

            let body_top = panel.y + 82.0;
            let footer_h = 56.0;
            let body_rect = RectF {
                x: panel.x + 18.0,
                y: body_top,
                width: panel.width - 36.0,
                height: (panel.height - 82.0 - footer_h).max(180.0),
            };

            let mut body_ctrls: Vec<PanelControl> = Vec::new();
            let start_y = body_top + 6.0;
            let mut y = start_y;

            // Step 1 — Open ElevenLabs API Keys
            body_ctrls.push(PanelControl {
                id: "dlg.elg.s1.hdr".into(),
                rect: RectF { x: ix, y, width: gw, height: 22.0 },
                kind: PanelControlKind::SectionHeader,
                label: "Step 1 — Open ElevenLabs API Keys".into(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 24.0;
            body_ctrls.push(PanelControl {
                id: "dlg.elg.s1.desc".into(),
                rect: RectF { x: ix, y, width: gw, height: 20.0 },
                kind: PanelControlKind::SectionHeader,
                label: "Sign in to ElevenLabs, go to Developers -> API Keys, and click + Create Key.".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 26.0;
            body_ctrls.push(PanelControl {
                id: "dlg.elg.openUrl".into(),
                rect: RectF { x: ix, y, width: gw, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: "Open elevenlabs.io/app/developers/api-keys ↗".into(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::OpenExternalUrl(
                    "https://elevenlabs.io/app/developers/api-keys",
                ),
            });
            y += 44.0;

            let img1_h = (gw * (420.0 / 1120.0)).round().clamp(140.0, 240.0);
            body_ctrls.push(PanelControl {
                id: "dlg.elg.img1".into(),
                rect: RectF { x: ix, y, width: gw, height: img1_h },
                kind: PanelControlKind::SectionHeader,
                label: "ElevenLabs Developers -> API Keys (+ Create Key)".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GuideImage(0),
                action: InspectorControlAction::None,
            });
            y += img1_h + 18.0;

            // Step 2 — Enable required permissions
            body_ctrls.push(PanelControl {
                id: "dlg.elg.s2.hdr".into(),
                rect: RectF { x: ix, y, width: gw, height: 22.0 },
                kind: PanelControlKind::SectionHeader,
                label: "Step 2 — Enable these permissions".into(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 28.0;

            let img2_h = (gw * (620.0 / 1120.0)).round().clamp(210.0, 350.0);
            body_ctrls.push(PanelControl {
                id: "dlg.elg.img2".into(),
                rect: RectF { x: ix, y, width: gw, height: img2_h },
                kind: PanelControlKind::SectionHeader,
                label: "ElevenLabs Create API Key permissions checklist".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::GuideImage(1),
                action: InspectorControlAction::None,
            });
            y += img2_h + 14.0;

            let quick_refs: [(&str, &str, bool); 4] = [
                ("Text to Speech", "Access · Required", true),
                ("Voices", "Read & Write · Unlocks Auto-Clone", true),
                ("User", "Read · Recommended (Plan & credits)", false),
                ("Image & Video", "Access · Optional (Pro plan+ PiP Avatar)", false),
            ];
            for (ri, (perm, desc, req)) in quick_refs.iter().enumerate() {
                body_ctrls.push(PanelControl {
                    id: format!("dlg.elg.ref.{ri}"),
                    rect: RectF { x: ix, y, width: gw, height: 26.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: (*perm).into(),
                    value_label: (*desc).into(),
                    active: *req,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 28.0;
            }
            y += 12.0;

            // Step 3 — Paste & Save
            body_ctrls.push(PanelControl {
                id: "dlg.elg.s3.hdr".into(),
                rect: RectF { x: ix, y, width: gw, height: 22.0 },
                kind: PanelControlKind::SectionHeader,
                label: "Step 3 — Paste & Save".into(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 26.0;
            body_ctrls.push(PanelControl {
                id: "dlg.elg.s3.note".into(),
                rect: RectF { x: ix, y, width: gw, height: 48.0 },
                kind: PanelControlKind::SectionHeader,
                label: "Copy your sk_... key immediately (shown once), paste it in Voice & Lip-Sync, and click Save Key.".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::DashedNotice,
                action: InspectorControlAction::None,
            });
            y += 56.0;

            let content_h = (y - start_y + 12.0).max(0.0);
            let max_scroll = (content_h - body_rect.height).max(0.0);
            let scroll = state.dialog_scroll_y.clamp(0.0, max_scroll);
            if scroll > 0.0 {
                for c in &mut body_ctrls {
                    c.rect.y -= scroll;
                }
            }
            ctrls.extend(body_ctrls);

            // Fixed footer actions: Back to Voice & Lip-Sync + Close
            let fy = panel.y + panel.height - 46.0;
            ctrls.push(PanelControl {
                id: "dlg.elg.back".into(),
                rect: RectF { x: ix, y: fy, width: 204.0, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: "Back to Voice & Lip-Sync".into(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::OpenVoiceSettings,
            });
            ctrls.push(PanelControl {
                id: "dlg.elg.close".into(),
                rect: RectF { x: ix + iw - 96.0, y: fy, width: 96.0, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.close", "Close").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            DialogLayoutResult::scrollable(panel, body_rect, content_h, ctrls)
        }
    }
}

/// Conservative word-and-path-aware wrapped line count estimator matching DirectWrite's
/// `DWRITE_WORD_WRAPPING_WRAP` behavior (breaks on whitespace, `/`, `\`, and `-`, and splits
/// long unbroken tokens across lines).
pub(crate) fn estimate_wrapped_lines(
    text: &str,
    available_width: f32,
    avg_char_width: f32,
    max_lines: usize,
) -> usize {
    if text.trim().is_empty() || max_lines == 0 {
        return 0;
    }
    let cpl = (available_width / avg_char_width.max(1.0))
        .floor()
        .max(12.0) as usize;
    let mut total_lines = 0usize;
    for raw_line in text.split('\n') {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            total_lines += 1;
            continue;
        }
        let mut cur_len = 0usize;
        let mut line_count = 1usize;
        let mut chunk_len = 0usize;
        let mut pending_space = false;

        let flush_chunk = |cur_len: &mut usize,
                           line_count: &mut usize,
                           len: usize,
                           has_leading_space: bool| {
            if len == 0 {
                return;
            }
            let space = usize::from(has_leading_space && *cur_len > 0);
            if *cur_len > 0 && *cur_len + space + len > cpl {
                *line_count += 1;
                *cur_len = 0;
            } else {
                *cur_len += space;
            }
            if len > cpl {
                let extra = (len - 1) / cpl;
                *line_count += extra;
                *cur_len = len - extra * cpl;
            } else {
                *cur_len += len;
            }
        };

        for ch in trimmed.chars() {
            if ch.is_whitespace() {
                if chunk_len > 0 {
                    flush_chunk(&mut cur_len, &mut line_count, chunk_len, pending_space);
                    chunk_len = 0;
                }
                pending_space = true;
            } else {
                chunk_len += 1;
                if matches!(ch, '/' | '\\' | '-') {
                    flush_chunk(&mut cur_len, &mut line_count, chunk_len, pending_space);
                    chunk_len = 0;
                    pending_space = false;
                }
            }
        }
        if chunk_len > 0 {
            flush_chunk(&mut cur_len, &mut line_count, chunk_len, pending_space);
        }
        total_lines += line_count;
    }
    total_lines.clamp(1, max_lines)
}

/// Dynamic height for `ControlVisual::AcpStatusBanner` (11.5px title at `y + 5..21`,
/// 10.8px wrapped subtitle at `y + 21` inside `(width - 20)` with clip height `(height - 24)`).
pub(crate) fn acp_status_banner_height(
    subtitle: &str,
    banner_width: f32,
    min_height: f32,
) -> f32 {
    let text_w = (banner_width - 20.0).max(40.0);
    // 10.8px Geist Normal averages ~5.25px/char; 6.0px/char gives ~14% safety margin for wide glyphs.
    let lines = estimate_wrapped_lines(subtitle, text_w, 6.0, 6);
    if lines == 0 {
        return min_height.max(32.0);
    }
    // Header (22px) + wrapped subtitle lines (16px/line vs ~14.8px Geist line height) + bottom pad (8px).
    let needed = 22.0 + (lines as f32) * 16.0 + 8.0;
    needed.max(min_height)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SettingsDialogHeaderLayout {
    pub subtitle: String,
    pub subtitle_rect: RectF,
    pub subtitle_lines: usize,
    pub track_rect: RectF,
    pub tab_y: f32,
    pub body_top: f32,
}

pub(crate) fn settings_dialog_subtitle(state: &EditorPilotState) -> String {
    let fr = state.locale.starts_with("fr");
    match state.settings_tab {
        SettingsTab::Llm | SettingsTab::SafeStorageMigration => {
            if fr {
                "Connectez OpenCode, Claude Code, Codex ou tout agent ACP via OpenScreen Live MCP."
            } else {
                "Connect OpenCode, Claude Code, Codex, or any ACP agent via OpenScreen Live MCP."
            }
            .to_string()
        }
        SettingsTab::VoiceLipSync => {
            if let Some(need) = crate::narration_media::setup_needed(state) {
                crate::narration_media::hint(need, state)
            } else if fr {
                "Clé fal.ai pour Voix, Lip-Sync & Traduction des sous-titres. Le lip-sync utilise la caméra du clip ou votre vidéo de référence."
            } else {
                "fal.ai key for Voice, Lip-Sync & Caption Translation. Lip-sync uses the clip’s camera first, then your reference video."
            }
            .to_string()
        }
        SettingsTab::AudioStt => {
            "Local Whisper speech-to-text models, default language, and custom terms.".to_string()
        }
        SettingsTab::Mcp => {
            "Connect Claude Code, Codex, and local MCP clients over loopback HTTP.".to_string()
        }
        SettingsTab::Sharing => {
            let show_youtube = openscreen_app::sharing::is_youtube_share_enabled()
                || state.share_google_youtube_connected;
            if show_youtube {
                if fr {
                    "Gérez la liaison entre OpenScreen et votre compte Google Drive / YouTube (aucun serveur OpenScreen)."
                } else {
                    "Manage the link between OpenScreen and your Google Drive / YouTube account (zero OpenScreen server)."
                }
            } else if fr {
                "Gérez la liaison entre OpenScreen et votre compte Google Drive (aucun serveur OpenScreen)."
            } else {
                "Manage the link between OpenScreen and your Google Drive account (zero OpenScreen server)."
            }
            .to_string()
        }
        SettingsTab::Hotkeys => {
            if fr {
                "Configurez les raccourcis globaux d'enregistrement et de repères actifs en arrière-plan."
            } else {
                "Configure global recording and marker hotkeys that work while OpenScreen is in the background."
            }
            .to_string()
        }
    }
}

/// Shared SSOT header geometry for `ActiveDialog::Settings` so `dialogs_layout` and `gpu_dialogs`
/// agree on wrapped subtitle height, tab track position, and scrollable body top.
pub(crate) fn settings_dialog_header_layout(
    state: &EditorPilotState,
    panel: RectF,
) -> SettingsDialogHeaderLayout {
    let subtitle = settings_dialog_subtitle(state);
    let sub_w = (panel.width - 56.0).max(120.0);
    // 12.5px Geist Normal measures ~6.08px/char; 6.4px/char ensures clean wrapping before right edge.
    let subtitle_lines = estimate_wrapped_lines(&subtitle, sub_w, 6.4, 2).max(1);
    let (sub_y, sub_h, track_y, tab_y, body_top) = if subtitle_lines >= 2 {
        (
            panel.y + 50.0,
            36.0,
            panel.y + 92.0,
            panel.y + 96.0,
            panel.y + 144.0,
        )
    } else {
        (
            panel.y + 52.0,
            20.0,
            panel.y + 80.0,
            panel.y + 84.0,
            panel.y + 132.0,
        )
    };
    SettingsDialogHeaderLayout {
        subtitle,
        subtitle_rect: RectF {
            x: panel.x + 28.0,
            y: sub_y,
            width: sub_w,
            height: sub_h,
        },
        subtitle_lines,
        track_rect: RectF {
            x: panel.x + 24.0,
            y: track_y,
            width: (panel.width - 48.0).max(200.0),
            height: 38.0,
        },
        tab_y,
        body_top,
    }
}

/// Shared SSOT layout builder for BOTH the **AI Settings -> ACP Harness** tab (`compact = false`)
/// and the inline **Chat Panel ACP Setup Wizard** (`compact = true`).
pub(crate) fn layout_acp_harness_panel(
    state: &EditorPilotState,
    out: &mut Vec<PanelControl>,
    prefix: &str,
    ix: f32,
    start_y: f32,
    iw: f32,
    compact: bool,
) -> f32 {
    use crate::acp_ui::{
        classify_harness_badge, AcpBadgeKind, AcpBannerTone, AcpConnectionPhase,
    };

    let fr = state.locale.starts_with("fr");
    let tr = |en: &'static str, french: &'static str| if fr { french } else { en };
    let mut y = start_y;
    let is_connected = state.acp.phase == AcpConnectionPhase::Connected;
    let is_connecting = state.acp.phase == AcpConnectionPhase::Connecting;
    let active_hid = state.acp.active_harness_id.as_deref();

    // 1. Header & top toolbar
    if compact {
        out.push(PanelControl {
            id: format!("{prefix}.title"),
            rect: RectF { x: ix, y, width: iw, height: 22.0 },
            kind: PanelControlKind::SectionHeader,
            label: tr("Connect an AI Agent (ACP)", "Connecter un agent IA (ACP)").into(),
            value_label: if is_connected {
                tr("Connected", "Connecté").into()
            } else if is_connecting {
                tr("Connecting…", "Connexion…").into()
            } else {
                String::new()
            },
            active: is_connected,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::None,
        });
        y += 26.0;

        let sub_txt = tr(
            "Pick an ACP agent below to edit this project live.",
            "Choisissez un agent ACP ci-dessous pour éditer ce projet en direct.",
        );
        let sub_h = acp_status_banner_height(sub_txt, iw, 38.0);
        out.push(PanelControl {
            id: format!("{prefix}.subtitle"),
            rect: RectF { x: ix, y, width: iw, height: sub_h },
            kind: PanelControlKind::SectionHeader,
            label: tr("OpenScreen Live MCP", "OpenScreen Live MCP").into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::AcpStatusBanner {
                tone: AcpBannerTone::Info,
                subtitle: sub_txt.into(),
            },
            action: InspectorControlAction::None,
        });
        y += sub_h + 6.0;
    } else {
        let reg_w = 148.0_f32;
        let chk_w = 96.0_f32;
        let hdr_w = (iw - reg_w - chk_w - 14.0).max(140.0);
        out.push(PanelControl {
            id: format!("{prefix}.hdr"),
            rect: RectF { x: ix, y: y + 3.0, width: hdr_w, height: 24.0 },
            kind: PanelControlKind::SectionHeader,
            label: tr("ACP Harness", "Harnais ACP").into(),
            value_label: if is_connected {
                format!("✓ {}", state.acp.active_harness_label())
            } else if is_connecting {
                tr("Connecting…", "Connexion…").into()
            } else {
                tr("Not connected", "Non connecté").into()
            },
            active: is_connected,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::None,
        });
        out.push(PanelControl {
            id: format!("{prefix}.recheckTop"),
            rect: RectF { x: ix + iw - reg_w - chk_w - 6.0, y, width: chk_w, height: 28.0 },
            kind: PanelControlKind::PillButton,
            label: tr("Check again", "Revérifier").into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::AcpRecheckHarnesses,
        });
        out.push(PanelControl {
            id: format!("{prefix}.registryTop"),
            rect: RectF { x: ix + iw - reg_w, y, width: reg_w, height: 28.0 },
            kind: PanelControlKind::PillButton,
            label: if state.acp.registry_loading {
                tr("Loading…", "Chargement…").into()
            } else {
                tr("Browse ACP Registry", "Registre ACP").into()
            },
            value_label: String::new(),
            active: state.acp.registry_open,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: if state.acp.registry_loading {
                InspectorControlAction::None
            } else {
                InspectorControlAction::AcpBrowseRegistry
            },
        });
        y += 38.0;
    }

    // 2. Featured 1st-class OpenCode card (zero Node.js, fal.ai toggle, managed install)
    let oc_entry = state.acp.harness_entry("opencode");
    let oc_badge = oc_entry
        .map(|e| classify_harness_badge(&e.status, fr))
        .unwrap_or_else(|| {
            classify_harness_badge(
                &openscreen_acp::HarnessDetectionStatus::NotInstalled {
                    install_steps_for_os: Vec::new(),
                    supports_managed_download: true,
                },
                fr,
            )
        });
    let oc_selected = state.acp.selected_harness_id.eq_ignore_ascii_case("opencode");
    let oc_connected = is_connected && active_hid == Some("opencode");
    let oc_card_h = if compact { 54.0_f32 } else { 62.0_f32 };
    let oc_tagline = oc_entry
        .map(|e| e.tagline.clone())
        .unwrap_or_else(|| "Zero-Node native ACP agent with 1-click fal.ai key support".into());
    out.push(PanelControl {
        id: format!("{prefix}.card.opencode"),
        rect: RectF { x: ix, y, width: iw, height: oc_card_h },
        kind: PanelControlKind::PillButton,
        label: "OpenCode".into(),
        value_label: oc_badge.label.clone(),
        active: oc_selected,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::AcpHarnessCard {
            tagline: oc_tagline,
            badge_kind: oc_badge.kind,
            badge_label: oc_badge.label.clone(),
            selected: oc_selected,
            connected: oc_connected,
        },
        action: InspectorControlAction::AcpSelectHarness("opencode".into()),
    });
    y += oc_card_h + 6.0;

    // OpenCode fal.ai key toggle + vault presence indicator
    let fal_present = state.fal_key_saved || state.acp.detection.has_fal_key;
    let fal_btn_w = if !fal_present {
        if compact { 88.0_f32 } else { 126.0_f32 }
    } else {
        0.0_f32
    };
    let fal_toggle_w = if fal_btn_w > 0.0 {
        (iw - fal_btn_w - 6.0).max(120.0)
    } else {
        iw
    };
    out.push(PanelControl {
        id: format!("{prefix}.opencodeFal"),
        rect: RectF { x: ix, y, width: fal_toggle_w, height: 32.0 },
        kind: PanelControlKind::ToggleRow,
        label: if compact {
            tr("Use my fal.ai key", "Utiliser ma clé fal.ai").into()
        } else {
            tr("Use my fal.ai key with OpenCode", "Utiliser ma clé fal.ai avec OpenCode").into()
        },
        value_label: if fal_present {
            if state.acp.config.use_fal_with_opencode {
                tr("On · Vault ✓", "Oui · Coffre ✓").into()
            } else {
                tr("Off · Vault ✓", "Non · Coffre ✓").into()
            }
        } else {
            tr("No key", "Aucune clé").into()
        },
        active: state.acp.config.use_fal_with_opencode,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::AcpToggleUseFalWithOpenCode,
    });
    if fal_btn_w > 0.0 {
        out.push(PanelControl {
            id: format!("{prefix}.openFalVoice"),
            rect: RectF { x: ix + iw - fal_btn_w, y, width: fal_btn_w, height: 32.0 },
            kind: PanelControlKind::PillButton,
            label: if compact {
                tr("Add key →", "Clé fal →").into()
            } else {
                tr("Add fal.ai key →", "Clé fal.ai →").into()
            },
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::AcpOpenFalVoiceSettings,
        });
    }
    y += 38.0;

    // Opt-in Managed OpenCode Install button & progress/status
    if oc_badge.kind == AcpBadgeKind::NotInstalled || state.acp.installing_opencode {
        out.push(PanelControl {
            id: format!("{prefix}.installOpencode"),
            rect: RectF { x: ix, y, width: iw, height: 32.0 },
            kind: if oc_selected {
                PanelControlKind::ActionButton
            } else {
                PanelControlKind::PillButton
            },
            label: if state.acp.installing_opencode {
                tr("Installing OpenCode…", "Installation d’OpenCode…").into()
            } else {
                tr(
                    "Install OpenCode (managed, no Node.js)",
                    "Installer OpenCode (géré, sans Node.js)",
                )
                .into()
            },
            value_label: String::new(),
            active: oc_selected && !state.acp.installing_opencode,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: if state.acp.installing_opencode {
                InspectorControlAction::None
            } else {
                InspectorControlAction::AcpInstallManagedOpenCode
            },
        });
        y += 38.0;
    }
    if let Some(ref err) = state.acp.install_error {
        let err_h = acp_status_banner_height(err, iw, 44.0);
        out.push(PanelControl {
            id: format!("{prefix}.installErr"),
            rect: RectF { x: ix, y, width: iw, height: err_h },
            kind: PanelControlKind::SectionHeader,
            label: tr("OpenCode install failed", "Échec installation OpenCode").into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::AcpStatusBanner {
                tone: AcpBannerTone::Error,
                subtitle: err.clone(),
            },
            action: InspectorControlAction::None,
        });
        y += err_h + 6.0;
    } else if let Some(ref st) = state.acp.install_status {
        let st_h = acp_status_banner_height(st, iw, 40.0);
        out.push(PanelControl {
            id: format!("{prefix}.installStatus"),
            rect: RectF { x: ix, y, width: iw, height: st_h },
            kind: PanelControlKind::SectionHeader,
            label: "OpenCode".into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::AcpStatusBanner {
                tone: if state.acp.installing_opencode {
                    AcpBannerTone::Info
                } else {
                    AcpBannerTone::Success
                },
                subtitle: st.clone(),
            },
            action: InspectorControlAction::None,
        });
        y += st_h + 6.0;
    }

    // 3. Remaining Harnesses: Claude Code, Codex, Antigravity, DeepSeek Harness, Custom ACP
    const OTHER_HARNESSES: &[&str] = &[
        "claude-code",
        "codex",
        "antigravity",
        "deepseek-harness",
        "custom",
    ];
    let card_gap = if compact { 6.0_f32 } else { 10.0_f32 };
    let card_h = if compact { 48.0_f32 } else { 56.0_f32 };
    if compact {
        for &hid in OTHER_HARNESSES {
            if let Some(entry) = state.acp.harness_entry(hid) {
                let badge = classify_harness_badge(&entry.status, fr);
                let selected = state.acp.selected_harness_id.eq_ignore_ascii_case(hid);
                let connected = is_connected && active_hid == Some(hid);
                out.push(PanelControl {
                    id: format!("{prefix}.card.{hid}"),
                    rect: RectF { x: ix, y, width: iw, height: card_h },
                    kind: PanelControlKind::PillButton,
                    label: entry.label.clone(),
                    value_label: badge.label.clone(),
                    active: selected,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::AcpHarnessCard {
                        tagline: entry.tagline.clone(),
                        badge_kind: badge.kind,
                        badge_label: badge.label,
                        selected,
                        connected,
                    },
                    action: InspectorControlAction::AcpSelectHarness(hid.to_string()),
                });
                y += card_h + card_gap;
            }
        }
    } else {
        let card_w = (iw - card_gap) * 0.5;
        for (gi, &hid) in OTHER_HARNESSES.iter().enumerate() {
            if let Some(entry) = state.acp.harness_entry(hid) {
                let badge = classify_harness_badge(&entry.status, fr);
                let selected = state.acp.selected_harness_id.eq_ignore_ascii_case(hid);
                let connected = is_connected && active_hid == Some(hid);
                let is_last_full = gi == OTHER_HARNESSES.len() - 1;
                let (cx, cy, cw) = if is_last_full {
                    (ix, y + 2.0 * (card_h + card_gap), iw)
                } else {
                    let col = gi % 2;
                    let row = gi / 2;
                    (
                        ix + (col as f32) * (card_w + card_gap),
                        y + (row as f32) * (card_h + card_gap),
                        card_w,
                    )
                };
                out.push(PanelControl {
                    id: format!("{prefix}.card.{hid}"),
                    rect: RectF { x: cx, y: cy, width: cw, height: card_h },
                    kind: PanelControlKind::PillButton,
                    label: entry.label.clone(),
                    value_label: badge.label.clone(),
                    active: selected,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::AcpHarnessCard {
                        tagline: entry.tagline.clone(),
                        badge_kind: badge.kind,
                        badge_label: badge.label,
                        selected,
                        connected,
                    },
                    action: InspectorControlAction::AcpSelectHarness(hid.to_string()),
                });
            }
        }
        y += 3.0 * card_h + 2.0 * card_gap + 12.0;
    }

    // 4. Custom ACP command + args inputs when Custom is selected
    if state.acp.selected_harness_id.eq_ignore_ascii_case("custom") {
        out.push(PanelControl {
            id: format!("{prefix}.customCmd"),
            rect: RectF { x: ix, y, width: iw, height: 34.0 },
            kind: PanelControlKind::TextInput,
            label: tr("Command", "Commande").into(),
            value_label: if state.acp.custom_command_draft.is_empty() {
                tr("e.g. opencode.exe or C:\\path\\agent.exe", "ex. opencode.exe").into()
            } else {
                state.acp.custom_command_draft.clone()
            },
            active: state.focused_input == Some(InputFocusTarget::AcpCustomCommand),
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::FocusSettingsField(InputFocusTarget::AcpCustomCommand),
        });
        y += 40.0;

        out.push(PanelControl {
            id: format!("{prefix}.customArgs"),
            rect: RectF { x: ix, y, width: iw, height: 34.0 },
            kind: PanelControlKind::TextInput,
            label: tr("Args", "Args").into(),
            value_label: if state.acp.custom_args_draft.is_empty() {
                tr("e.g. acp --stdio", "ex. acp --stdio").into()
            } else {
                state.acp.custom_args_draft.clone()
            },
            active: state.focused_input == Some(InputFocusTarget::AcpCustomArgs),
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::FocusSettingsField(InputFocusTarget::AcpCustomArgs),
        });
        y += 40.0;

        out.push(PanelControl {
            id: format!("{prefix}.saveCustom"),
            rect: RectF { x: ix, y, width: iw, height: 30.0 },
            kind: PanelControlKind::PillButton,
            label: tr("Save & Check Command", "Enregistrer et vérifier").into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::AcpSaveCustomHarness,
        });
        y += 36.0;
    }

    // 5. Granular Diagnostics box for the currently selected harness
    if let Some(sel) = state.acp.selected_entry() {
        let badge = classify_harness_badge(&sel.status, fr);
        match badge.kind {
            AcpBadgeKind::Ready => {
                let diag_h = acp_status_banner_height(&badge.detail, iw, 42.0);
                out.push(PanelControl {
                    id: format!("{prefix}.diag"),
                    rect: RectF { x: ix, y, width: iw, height: diag_h },
                    kind: PanelControlKind::SectionHeader,
                    label: format!("{} · {}", sel.label, badge.label),
                    value_label: String::new(),
                    active: true,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::AcpStatusBanner {
                        tone: AcpBannerTone::Success,
                        subtitle: badge.detail,
                    },
                    action: InspectorControlAction::None,
                });
                y += diag_h + 6.0;
            }
            AcpBadgeKind::MissingAdapter => {
                let detail_line = if badge.install_steps.is_empty() {
                    badge.detail
                } else {
                    format!("{} {}", badge.detail, badge.install_steps.join(" "))
                };
                let diag_h = acp_status_banner_height(
                    &detail_line,
                    iw,
                    if compact { 76.0 } else { 58.0 },
                );
                out.push(PanelControl {
                    id: format!("{prefix}.diag"),
                    rect: RectF { x: ix, y, width: iw, height: diag_h },
                    kind: PanelControlKind::SectionHeader,
                    label: format!("{} · {}", sel.label, badge.label),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::AcpStatusBanner {
                        tone: AcpBannerTone::Warning,
                        subtitle: detail_line,
                    },
                    action: InspectorControlAction::None,
                });
                y += diag_h + 6.0;

                out.push(PanelControl {
                    id: format!("{prefix}.copyInstall"),
                    rect: RectF { x: ix, y, width: iw, height: 28.0 },
                    kind: PanelControlKind::PillButton,
                    label: tr("Copy adapter install command", "Copier la commande d’installation")
                        .into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::AcpCopyInstallCommand,
                });
                y += 34.0;
            }
            AcpBadgeKind::NotInstalled => {
                let steps_txt = if badge.install_steps.is_empty() {
                    badge.detail
                } else {
                    badge.install_steps.join(" · ")
                };
                let diag_h = acp_status_banner_height(
                    &steps_txt,
                    iw,
                    if compact { 72.0 } else { 58.0 },
                );
                out.push(PanelControl {
                    id: format!("{prefix}.diag"),
                    rect: RectF { x: ix, y, width: iw, height: diag_h },
                    kind: PanelControlKind::SectionHeader,
                    label: format!("{} · {}", sel.label, badge.label),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::AcpStatusBanner {
                        tone: AcpBannerTone::Info,
                        subtitle: steps_txt,
                    },
                    action: InspectorControlAction::None,
                });
                y += diag_h + 6.0;

                if !badge.install_steps.is_empty() && !sel.id.eq_ignore_ascii_case("custom") {
                    out.push(PanelControl {
                        id: format!("{prefix}.copyInstall"),
                        rect: RectF { x: ix, y, width: iw, height: 28.0 },
                        kind: PanelControlKind::PillButton,
                        label: tr("Copy Windows install command", "Copier la commande Windows")
                            .into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::AcpCopyInstallCommand,
                    });
                    y += 34.0;
                }
            }
            AcpBadgeKind::SandboxBlocked => {
                let diag_h = acp_status_banner_height(
                    &badge.detail,
                    iw,
                    if compact { 76.0 } else { 64.0 },
                );
                out.push(PanelControl {
                    id: format!("{prefix}.diag"),
                    rect: RectF { x: ix, y, width: iw, height: diag_h },
                    kind: PanelControlKind::SectionHeader,
                    label: format!("{} · {}", sel.label, badge.label),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::AcpStatusBanner {
                        tone: AcpBannerTone::Warning,
                        subtitle: badge.detail,
                    },
                    action: InspectorControlAction::None,
                });
                y += diag_h + 6.0;

                if badge.suggest_external_mcp_http {
                    out.push(PanelControl {
                        id: format!("{prefix}.copyMcpSnippet"),
                        rect: RectF { x: ix, y, width: iw, height: 30.0 },
                        kind: PanelControlKind::ActionButton,
                        label: tr(
                            "Copy Live MCP HTTP snippet",
                            "Copier la connexion Live MCP HTTP",
                        )
                        .into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::AcpCopyLiveMcpSnippet,
                    });
                    y += 36.0;
                }
            }
        }
    }

    // 6. Opt-in ACP Registry browser (button in compact wizard; results list in both)
    if compact {
        out.push(PanelControl {
            id: format!("{prefix}.registry"),
            rect: RectF { x: ix, y, width: iw, height: 28.0 },
            kind: PanelControlKind::PillButton,
            label: if state.acp.registry_loading {
                tr("Fetching ACP Registry…", "Chargement du registre…").into()
            } else {
                tr("Browse ACP Registry", "Parcourir le registre ACP").into()
            },
            value_label: String::new(),
            active: state.acp.registry_open,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: if state.acp.registry_loading {
                InspectorControlAction::None
            } else {
                InspectorControlAction::AcpBrowseRegistry
            },
        });
        y += 34.0;
    }
    if state.acp.registry_open {
        if state.acp.registry_loading {
            out.push(PanelControl {
                id: format!("{prefix}.regLoading"),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::SectionHeader,
                label: tr("ACP Registry", "Registre ACP").into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::AcpStatusBanner {
                    tone: AcpBannerTone::Info,
                    subtitle: tr("Loading official ACP agent catalog…", "Chargement du catalogue…")
                        .into(),
                },
                action: InspectorControlAction::None,
            });
            y += 40.0;
        } else if let Some(ref err) = state.acp.registry_error {
            let err_h = acp_status_banner_height(err, iw, 44.0);
            out.push(PanelControl {
                id: format!("{prefix}.regErr"),
                rect: RectF { x: ix, y, width: iw, height: err_h },
                kind: PanelControlKind::SectionHeader,
                label: tr("ACP Registry error", "Erreur Registre ACP").into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::AcpStatusBanner {
                    tone: AcpBannerTone::Error,
                    subtitle: err.clone(),
                },
                action: InspectorControlAction::None,
            });
            y += err_h + 6.0;
        } else if state.acp.registry_agents.is_empty() {
            out.push(PanelControl {
                id: format!("{prefix}.regEmpty"),
                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                kind: PanelControlKind::SectionHeader,
                label: tr("ACP Registry", "Registre ACP").into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::AcpStatusBanner {
                    tone: AcpBannerTone::Info,
                    subtitle: tr("No agents returned.", "Aucun agent trouvé.").into(),
                },
                action: InspectorControlAction::None,
            });
            y += 40.0;
        } else {
            for (ridx, agent) in state.acp.registry_agents.iter().take(8).enumerate() {
                let cmd_preview = if agent.args.is_empty() {
                    agent.command.clone()
                } else {
                    format!("{} {}", agent.command, agent.args.join(" "))
                };
                out.push(PanelControl {
                    id: format!("{prefix}.reg.{ridx}"),
                    rect: RectF { x: ix, y, width: iw, height: 32.0 },
                    kind: PanelControlKind::PillButton,
                    label: agent.name.clone(),
                    value_label: cmd_preview,
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::AcpSelectRegistryAgent(ridx),
                });
                y += 36.0;
            }
        }
    }

    // 7. Live editing permission toggle (`allow_openscreen_edits`, default true)
    out.push(PanelControl {
        id: format!("{prefix}.allowEdits"),
        rect: RectF { x: ix, y, width: iw, height: 34.0 },
        kind: PanelControlKind::ToggleRow,
        label: tr("Allow OpenScreen edits", "Autoriser les éditions OpenScreen").into(),
        value_label: if state.acp.config.allow_openscreen_edits {
            tr("On", "Oui").into()
        } else {
            tr("Read-only", "Lecture seule").into()
        },
        active: state.acp.config.allow_openscreen_edits,
        slider_frac: 0.0,
        swatch_colors: None,
        visual: ControlVisual::Default,
        action: InspectorControlAction::AcpToggleAllowEdits,
    });
    y += 42.0;

    // 8. Connection error banner (if any) + quick OpenCode + fal.ai shortcut on auth/quota error
    if let Some(ref err) = state.acp.connection_error {
        let err_h = acp_status_banner_height(err, iw, 50.0);
        out.push(PanelControl {
            id: format!("{prefix}.connErr"),
            rect: RectF { x: ix, y, width: iw, height: err_h },
            kind: PanelControlKind::SectionHeader,
            label: tr("Connection failed", "Échec de connexion").into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::AcpStatusBanner {
                tone: AcpBannerTone::Error,
                subtitle: err.clone(),
            },
            action: InspectorControlAction::None,
        });
        y += err_h + 6.0;
        if state.acp.auth_banner.is_some() {
            out.push(PanelControl {
                id: format!("{prefix}.connSwitchFal"),
                rect: RectF { x: ix, y, width: iw, height: 30.0 },
                kind: PanelControlKind::ActionButton,
                label: tr(
                    "Switch to OpenCode + fal.ai",
                    "Passer à OpenCode + fal.ai",
                )
                .into(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::AcpSwitchToOpenCodeFal,
            });
            y += 36.0;
        }
    }

    // 9. Action row: Check again | Connect | Disconnect / Change harness
    let show_disconnect = is_connected || is_connecting;
    if compact {
        let chk_w = (iw * 0.42).clamp(84.0, 120.0);
        let conn_w = (iw - chk_w - 6.0).max(84.0);
        out.push(PanelControl {
            id: format!("{prefix}.recheck"),
            rect: RectF { x: ix, y, width: chk_w, height: 34.0 },
            kind: PanelControlKind::PillButton,
            label: tr("Check again", "Revérifier").into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::AcpRecheckHarnesses,
        });
        out.push(PanelControl {
            id: format!("{prefix}.connect"),
            rect: RectF { x: ix + chk_w + 6.0, y, width: conn_w, height: 34.0 },
            kind: PanelControlKind::ActionButton,
            label: if is_connecting {
                tr("Connecting…", "Connexion…").into()
            } else {
                tr("Connect", "Connecter").into()
            },
            value_label: String::new(),
            active: state.acp.selected_is_ready() && !is_connecting,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: if is_connecting {
                InspectorControlAction::None
            } else {
                InspectorControlAction::AcpConnect
            },
        });
        y += 40.0;
        if show_disconnect {
            out.push(PanelControl {
                id: format!("{prefix}.disconnect"),
                rect: RectF { x: ix, y, width: iw, height: 30.0 },
                kind: PanelControlKind::PillButton,
                label: tr("Disconnect / Change harness", "Déconnecter / Changer").into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::DangerOutline,
                action: InspectorControlAction::AcpDisconnect,
            });
            y += 36.0;
        }
    } else if show_disconnect {
        let bw = (iw - 12.0) / 3.0;
        out.push(PanelControl {
            id: format!("{prefix}.recheck"),
            rect: RectF { x: ix, y, width: bw, height: 34.0 },
            kind: PanelControlKind::PillButton,
            label: tr("Check again", "Revérifier").into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::AcpRecheckHarnesses,
        });
        out.push(PanelControl {
            id: format!("{prefix}.disconnect"),
            rect: RectF { x: ix + bw + 6.0, y, width: bw, height: 34.0 },
            kind: PanelControlKind::PillButton,
            label: tr("Disconnect / Change", "Déconnecter / Changer").into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::DangerOutline,
            action: InspectorControlAction::AcpDisconnect,
        });
        out.push(PanelControl {
            id: format!("{prefix}.connect"),
            rect: RectF { x: ix + (bw + 6.0) * 2.0, y, width: bw, height: 34.0 },
            kind: PanelControlKind::ActionButton,
            label: if is_connecting {
                tr("Connecting…", "Connexion…").into()
            } else if is_connected
                && active_hid.is_some_and(|a| a.eq_ignore_ascii_case(&state.acp.selected_harness_id))
            {
                tr("Reconnect", "Reconnecter").into()
            } else {
                tr("Connect", "Connecter").into()
            },
            value_label: String::new(),
            active: state.acp.selected_is_ready() && !is_connecting,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: if is_connecting {
                InspectorControlAction::None
            } else {
                InspectorControlAction::AcpConnect
            },
        });
        y += 42.0;
    } else {
        let bw = (iw - 8.0) * 0.5;
        out.push(PanelControl {
            id: format!("{prefix}.recheck"),
            rect: RectF { x: ix, y, width: bw, height: 34.0 },
            kind: PanelControlKind::PillButton,
            label: tr("Check again", "Revérifier").into(),
            value_label: String::new(),
            active: false,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::AcpRecheckHarnesses,
        });
        out.push(PanelControl {
            id: format!("{prefix}.connect"),
            rect: RectF { x: ix + bw + 8.0, y, width: bw, height: 34.0 },
            kind: PanelControlKind::ActionButton,
            label: tr("Connect", "Connecter").into(),
            value_label: String::new(),
            active: state.acp.selected_is_ready(),
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::AcpConnect,
        });
        y += 42.0;
    }

    // 10. Status line (live MCP endpoint / status feedback — never exposes tokens)
    let status_txt = if let Some(ref mcp_url) = state.acp.active_mcp_url {
        format!(
            "{} · Live MCP: {mcp_url}",
            state.acp.active_harness_label()
        )
    } else if let Some(ref msg) = state.acp.status_message {
        msg.clone()
    } else if !state.settings_status_line.is_empty() {
        state.settings_status_line.clone()
    } else {
        String::new()
    };
    if !status_txt.is_empty() {
        out.push(PanelControl {
            id: format!("{prefix}.status"),
            rect: RectF { x: ix, y, width: iw, height: 22.0 },
            kind: PanelControlKind::SectionHeader,
            label: status_txt,
            value_label: String::new(),
            active: is_connected,
            slider_frac: 0.0,
            swatch_colors: None,
            visual: ControlVisual::Default,
            action: InspectorControlAction::None,
        });
        y += 28.0;
    }

    y
}


