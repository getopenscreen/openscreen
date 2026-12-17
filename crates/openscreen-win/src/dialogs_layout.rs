//! Modal dialog layout builders (Export, Settings, EditClip, ManageRecordings, Shortcuts, About).

use crate::ui_model::*;

pub(crate) struct DialogLayoutResult {
    pub(crate) panel: Option<RectF>,
    pub(crate) body_rect: Option<RectF>,
    pub(crate) content_height: f32,
    pub(crate) controls: Vec<PanelControl>,
    pub(crate) preview_rect: Option<RectF>,
    pub(crate) crop_rect: Option<RectF>,
    pub(crate) trim_track_rect: Option<RectF>,
    pub(crate) avatar_studio_track_rect: Option<RectF>,
    pub(crate) avatar_studio_scale_dur_sec: f64,
    pub(crate) avatar_studio_cue_rects: Vec<(usize, RectF)>,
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
            avatar_studio_track_rect: None,
            avatar_studio_scale_dur_sec: 1.0,
            avatar_studio_cue_rects: Vec::new(),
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
            avatar_studio_track_rect: None,
            avatar_studio_scale_dur_sec: 1.0,
            avatar_studio_cue_rects: Vec::new(),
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
        format!("{w} × {h} · Upscale")
    } else {
        format!("{w} × {h}")
    }
}

pub(crate) fn build_dialog_layout(state: &EditorPilotState, w: f32, h: f32) -> DialogLayoutResult {
    let mut ctrls = Vec::new();
    match state.dialog {
        ActiveDialog::None => DialogLayoutResult::simple(None, ctrls),
        ActiveDialog::Export => {
            // Exact v2.5.0 `20_dialog_export.png` in idle MP4 state: 960×392 at y=54.
            // Dynamically expands for GIF 2×2 sizes + Loop toggle, inline ProgressBlock,
            // Done card (+ First-Export GitHub Star callout), Error card, or CPU-WARP notice.
            let is_gif = state.export_format == "gif";
            let is_busy = state.export_is_busy();
            let gif_extra_h = if is_gif { 114.0_f32 } else { 0.0 };
            let cpu_banner_h = if state.export_used_cpu_compositor
                && state.export_phase != ExportPhase::Done
            {
                38.0_f32
            } else {
                0.0
            };
            let phase_extra_h = match state.export_phase {
                ExportPhase::Idle => 0.0,
                ExportPhase::Configuring | ExportPhase::Rendering | ExportPhase::Writing => 78.0,
                ExportPhase::Done => {
                    if state.export_star_prompt_visible {
                        182.0
                    } else {
                        102.0
                    }
                }
                ExportPhase::Error => 62.0,
            };
            let target_h = 392.0 + gif_extra_h + cpu_banner_h + phase_extra_h;
            let pw = 960.0_f32.min((w - 40.0).max(520.0));
            let ph = target_h.min((h - 32.0).max(360.0));
            let panel = RectF {
                x: ((w - pw) * 0.5).round(),
                y: 54.0_f32.min((h - ph - 12.0).max(12.0)).round(),
                width: pw,
                height: ph,
            };
            let ix = panel.x + 28.0;
            let iw = panel.width - 56.0;
            if !is_busy {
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
                    action: InspectorControlAction::CloseExportModal,
                });
            }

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
                ctrls.push(PanelControl {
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

            if is_gif {
                // Row 2 (GIF): 2×2 non-upscaling Size preset grid (`Original`/`Large`/`Medium`/`Small`)
                ctrls.push(PanelControl {
                    id: "dlg.gifSize.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr("dialogs.export.size", "Size").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 23.0;
                let (base_w, base_h) = openscreen_core::scene::compute_export_dimensions(
                    &state.doc,
                    "Source",
                    Some(&state.aspect_ratio),
                );
                let choices = openscreen_core::export::compute_gif_size_choices(base_w, base_h);
                let gw = (iw - 10.0) * 0.5;
                for (i, &(preset, cw, ch)) in choices.iter().enumerate() {
                    let col = i % 2;
                    let row = i / 2;
                    ctrls.push(PanelControl {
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
                y += 116.0;
            } else {
                // Row 2 (MP4): Quality (exact v2.5.0 label `"Quality"`, y=207, cards y=230..282)
                ctrls.push(PanelControl {
                    id: "dlg.q.hdr".into(),
                    rect: RectF { x: ix, y, width: iw, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: state.tr("dialogs.export.quality", "Quality").to_string(),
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
                    ctrls.push(PanelControl {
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
            }

            // Row 3: Frame rate (`24 | 30 | 60` for MP4, `10 | 15 | 20 | 30` for GIF)
            ctrls.push(PanelControl {
                id: "dlg.fps.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("dialogs.export.frameRate", "Frame rate").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 23.0;
            let fps_opts: &[u32] = if is_gif {
                &[10, 15, 20, 30]
            } else {
                &[24, 30, 60]
            };
            let n_fps = fps_opts.len() as f32;
            let fpw = (iw - (n_fps - 1.0) * 10.0) / n_fps;
            for (i, &fps) in fps_opts.iter().enumerate() {
                ctrls.push(PanelControl {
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

            if is_gif {
                // Loop GIF toggle + summary line (`15 FPS · Medium (W × H) · Loop on`)
                let (base_w, base_h) = openscreen_core::scene::compute_export_dimensions(
                    &state.doc,
                    "Source",
                    Some(&state.aspect_ratio),
                );
                let choices = openscreen_core::export::compute_gif_size_choices(base_w, base_h);
                let &(picked_preset, picked_w, picked_h) = choices
                    .iter()
                    .find(|&&(p, _, _)| p == state.export_gif_size)
                    .unwrap_or(&choices[2]);
                let summary = format!(
                    "{} FPS · {} ({picked_w} × {picked_h}) · {}",
                    state.export_fps,
                    picked_preset.label(),
                    if state.export_gif_loop { "Loop on" } else { "Loop off" }
                );
                ctrls.push(PanelControl {
                    id: "dlg.gifLoop".into(),
                    rect: RectF { x: ix, y, width: iw, height: 34.0 },
                    kind: PanelControlKind::ToggleRow,
                    label: state.tr("dialogs.export.loopGif", "Loop GIF").to_string(),
                    value_label: summary,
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
                y += 42.0;
            }

            // Inline Done / Star action buttons (cards themselves are drawn in `gpu_dialogs.rs`)
            let status_top_y = y + cpu_banner_h + 6.0;
            if state.export_phase == ExportPhase::Done {
                let btn_y = status_top_y + 52.0;
                ctrls.push(PanelControl {
                    id: "dlg.exportReveal".into(),
                    rect: RectF { x: ix + 16.0, y: btn_y, width: 132.0, height: 30.0 },
                    kind: PanelControlKind::PillButton,
                    label: state
                        .tr("dialogs.export.showInFolder", "Show in folder")
                        .to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::RevealExportFile,
                });
                ctrls.push(PanelControl {
                    id: "dlg.exportOpen".into(),
                    rect: RectF { x: ix + 158.0, y: btn_y, width: 92.0, height: 30.0 },
                    kind: PanelControlKind::PillButton,
                    label: state.tr("common.actions.open", "Open").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::OpenExportFile,
                });
                if state.export_star_prompt_visible {
                    let star_y = status_top_y + 102.0;
                    ctrls.push(PanelControl {
                        id: "dlg.exportStar".into(),
                        rect: RectF { x: ix + 16.0, y: star_y + 34.0, width: 148.0, height: 28.0 },
                        kind: PanelControlKind::ActionButton,
                        label: "★ Star on GitHub".into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ExportStarOnGithub,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.exportStarDismiss".into(),
                        rect: RectF { x: ix + 174.0, y: star_y + 34.0, width: 96.0, height: 28.0 },
                        kind: PanelControlKind::PillButton,
                        label: "No thanks".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::DismissExportStarPrompt,
                    });
                }
            }

            // Footer bottom-right: anchored to `panel.y + panel.height - 58.0`
            // (exact `panel.y + 334.0` when `panel.height == 392.0` for `20_dialog_export.png`!)
            let fy = panel.y + panel.height - 58.0;
            let confirm_w = 122.0_f32;
            let confirm_x = ix + iw - confirm_w;
            let cancel_w = if is_busy && state.export_cancel_pending {
                112.0
            } else {
                76.0
            };
            let cancel_x = confirm_x - 10.0 - cancel_w;
            if is_busy {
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
                let sec_lbl = if state.export_phase == ExportPhase::Done {
                    state.tr("common.actions.close", "Close")
                } else {
                    state.tr("common.actions.cancel", "Cancel")
                };
                ctrls.push(PanelControl {
                    id: "dlg.cancel".into(),
                    rect: RectF { x: cancel_x, y: fy, width: cancel_w, height: 34.0 },
                    kind: PanelControlKind::PillButton,
                    label: sec_lbl.to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::CloseExportModal,
                });
            }
            let export_lbl = match state.export_phase {
                ExportPhase::Configuring => "Starting…",
                ExportPhase::Rendering => "Rendering…",
                ExportPhase::Writing => "Saving…",
                _ if is_gif => state.tr("settings.export.gifButton", "Export GIF"),
                _ => "Export MP4",
            };
            ctrls.push(PanelControl {
                id: "dlg.confirm".into(),
                rect: RectF { x: confirm_x, y: fy, width: confirm_w, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: export_lbl.to_string(),
                value_label: String::new(),
                active: !is_busy,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::PrimaryIconButton(crate::lucide_data::VectorIcon::Download),
                action: if is_busy {
                    InspectorControlAction::None
                } else {
                    InspectorControlAction::DialogConfirmExport
                },
            });
            DialogLayoutResult::simple(Some(panel), ctrls)
        }
        ActiveDialog::Settings => {
            // Round 22: Clean, spacious 5-tab compartmentalized AI Settings modal
            // (`MCP | Chat AI | Transcription | Voice & Lip-Sync | Avatars`), ~696×660 px centered.
            let pw = 696.0_f32.min((w - 40.0).max(560.0));
            let ph = 660.0_f32.min((h - 40.0).max(500.0));
            let panel = RectF {
                x: ((w - pw) * 0.5).round(),
                y: ((h - ph) * 0.5).round().max(16.0),
                width: pw,
                height: ph,
            };
            let track_x = panel.x + 24.0;
            let track_w = panel.width - 48.0;
            let tab_y = panel.y + 84.0;
            let tab_h = 30.0_f32;
            let tab_pad = 4.0_f32;
            let tab_gap = 4.0_f32;
            let tab_inner_w = (track_w - tab_pad * 2.0 - tab_gap * 4.0).max(360.0);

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

            // Fixed 5-tab segmented bar right below modal header (weighted widths so
            // `Voice & Lip-Sync` and `Transcription` never clip while `MCP` stays compact).
            let active_tab = match state.settings_tab {
                SettingsTab::SafeStorageMigration => SettingsTab::Llm,
                other => other,
            };
            let tab_specs: [(&str, &str, SettingsTab, f32); 5] = [
                ("dlg.set.tab.mcp", "MCP", SettingsTab::Mcp, 0.14),
                ("dlg.set.tab.chat", "Chat AI", SettingsTab::Llm, 0.17),
                ("dlg.set.tab.transcription", "Transcription", SettingsTab::AudioStt, 0.22),
                ("dlg.set.tab.voice", "Voice & Lip-Sync", SettingsTab::TtsHeygen, 0.27),
                ("dlg.set.tab.avatars", "Avatars", SettingsTab::Avatars, 0.20),
            ];
            let mut tx = track_x + tab_pad;
            for (ti, (tab_id, tab_lbl, tab_kind, frac)) in tab_specs.into_iter().enumerate() {
                let tw = if ti == 4 {
                    (track_x + track_w - tab_pad - tx).max(70.0)
                } else {
                    (tab_inner_w * frac).round().max(64.0)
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
                y: panel.y + 132.0,
                width: panel.width - 40.0,
                height: (panel.height - 150.0).max(160.0),
            };
            // Generous 16px internal card padding
            let ix = body_rect.x + 16.0;
            let iw = (body_rect.width - 32.0).max(200.0);

            let mut body_ctrls = Vec::new();
            let start_y = body_rect.y + 14.0;
            let mut y = start_y;

            match active_tab {
                SettingsTab::Llm | SettingsTab::SafeStorageMigration => {
                    if state.settings_provider_detail_open {
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.back".into(),
                            rect: RectF { x: ix, y, width: 88.0, height: 30.0 },
                            kind: PanelControlKind::PillButton,
                            label: "← Back".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SettingsBackToProviders,
                        });
                        let prov_title =
                            openscreen_core::ai::get_provider_definition(&state.provider_id)
                                .map(|d| d.label)
                                .unwrap_or(&state.provider_id);
                        let connected = state.settings_api_key_status != "Not set";
                        let is_fal_detail = state.provider_id == "fal";
                        let get_fal_w = if is_fal_detail { 130.0_f32 } else { 0.0_f32 };
                        let title_w = if is_fal_detail {
                            (iw - 100.0 - get_fal_w - 8.0).max(150.0)
                        } else {
                            iw - 100.0
                        };
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.provTitle".into(),
                            rect: RectF {
                                x: ix + 100.0,
                                y: y + 4.0,
                                width: title_w,
                                height: 22.0,
                            },
                            kind: PanelControlKind::SectionHeader,
                            label: prov_title.to_string(),
                            value_label: if connected {
                                "Connected ✓".into()
                            } else {
                                "Not set".into()
                            },
                            active: connected,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        if is_fal_detail {
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.getFalKey".into(),
                                rect: RectF {
                                    x: ix + iw - get_fal_w,
                                    y,
                                    width: get_fal_w,
                                    height: 30.0,
                                },
                                kind: PanelControlKind::PillButton,
                                label: "Get fal.ai key ↗".into(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::OpenExternalUrl(
                                    "https://fal.ai/dashboard/keys",
                                ),
                            });
                        }
                        y += 44.0;

                        let key_preview = if state.settings_api_key_draft.is_empty() {
                            format!("{} (click & type/paste key)", state.settings_api_key_status)
                        } else {
                            let n = state.settings_api_key_draft.chars().count();
                            if n > 8 {
                                let head: String =
                                    state.settings_api_key_draft.chars().take(4).collect();
                                let tail: String =
                                    state.settings_api_key_draft.chars().skip(n - 4).collect();
                                format!("{head}...{tail} (unsaved)")
                            } else {
                                format!("{} (unsaved)", "*".repeat(n))
                            }
                        };
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.apiKey".into(),
                            rect: RectF { x: ix, y, width: iw, height: 36.0 },
                            kind: PanelControlKind::TextInput,
                            label: "API Key".into(),
                            value_label: key_preview,
                            active: state.focused_input == Some(InputFocusTarget::SettingsApiKey),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::FocusSettingsField(
                                InputFocusTarget::SettingsApiKey,
                            ),
                        });
                        y += 48.0;

                        body_ctrls.push(PanelControl {
                            id: "dlg.set.llmBaseUrl".into(),
                            rect: RectF { x: ix, y, width: iw, height: 36.0 },
                            kind: PanelControlKind::TextInput,
                            label: "Base URL".into(),
                            value_label: if state.llm_base_url.is_empty() {
                                openscreen_core::ai::get_provider_definition(&state.provider_id)
                                    .and_then(|d| d.base_url)
                                    .unwrap_or("http://127.0.0.1:11434/v1")
                                    .to_string()
                            } else {
                                state.llm_base_url.clone()
                            },
                            active: state.focused_input == Some(InputFocusTarget::SettingsBaseUrl),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::FocusSettingsField(
                                InputFocusTarget::SettingsBaseUrl,
                            ),
                        });
                        y += 48.0;

                        let has_model_list = !state.available_llm_models.is_empty();
                        let pick_w = if has_model_list { 76.0 } else { 0.0 };
                        let refresh_w = 88.0;
                        let model_input_w = (iw
                            - refresh_w
                            - pick_w
                            - if has_model_list { 14.0 } else { 8.0 })
                        .max(140.0);
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.llmModel".into(),
                            rect: RectF { x: ix, y, width: model_input_w, height: 36.0 },
                            kind: PanelControlKind::TextInput,
                            label: "Model".into(),
                            value_label: state.model_id.clone(),
                            active: state.focused_input == Some(InputFocusTarget::SettingsModel),
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::FocusSettingsField(
                                InputFocusTarget::SettingsModel,
                            ),
                        });
                        if has_model_list {
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.llmModelMenu".into(),
                                rect: RectF {
                                    x: ix + model_input_w + 6.0,
                                    y,
                                    width: pick_w,
                                    height: 36.0,
                                },
                                kind: PanelControlKind::PillButton,
                                label: "List".into(),
                                value_label: "▾".into(),
                                active: state
                                    .open_dropdown
                                    .as_ref()
                                    .is_some_and(|d| d.kind == DropdownKind::LlmModel),
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::OpenDropdown(DropdownKind::LlmModel),
                            });
                        }
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.refreshModels".into(),
                            rect: RectF { x: ix + iw - refresh_w, y, width: refresh_w, height: 36.0 },
                            kind: PanelControlKind::PillButton,
                            label: if state.settings_loading_models {
                                "Loading…".into()
                            } else {
                                "Models ↻".into()
                            },
                            value_label: String::new(),
                            active: state.settings_loading_models,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: if state.settings_loading_models {
                                InspectorControlAction::None
                            } else {
                                InspectorControlAction::RefreshLlmModels
                            },
                        });
                        y += 48.0;

                        if crate::settings_store::provider_supports_reasoning(&state.provider_id) {
                            let eff_lbl = crate::settings_store::REASONING_EFFORTS
                                .iter()
                                .find(|(k, _)| k.eq_ignore_ascii_case(&state.reasoning_effort))
                                .map(|(_, l)| *l)
                                .unwrap_or("Medium");
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.reasoningEffort".into(),
                                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                                kind: PanelControlKind::PillButton,
                                label: "Reasoning effort".into(),
                                value_label: format!("{eff_lbl} ▾"),
                                active: state
                                    .open_dropdown
                                    .as_ref()
                                    .is_some_and(|d| d.kind == DropdownKind::ReasoningEffort),
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::OpenDropdown(
                                    DropdownKind::ReasoningEffort,
                                ),
                            });
                            y += 46.0;
                        }

                        body_ctrls.push(PanelControl {
                            id: "dlg.set.edits".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::ToggleRow,
                            label: state
                                .tr("editor.providerSettings.allowAgentEdits", "Allow agent edits")
                                .to_string(),
                            value_label: if state.allow_agent_edits { "On" } else { "Off" }.into(),
                            active: state.allow_agent_edits,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::DialogToggleAgentEdits,
                        });
                        y += 48.0;

                        let bw = (iw - 18.0) / 4.0;
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.testLlm".into(),
                            rect: RectF { x: ix, y, width: bw, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: if state.settings_testing_llm {
                                "Testing…".into()
                            } else {
                                "Test Connection".into()
                            },
                            value_label: String::new(),
                            active: state.settings_testing_llm,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: if state.settings_testing_llm {
                                InspectorControlAction::None
                            } else {
                                InspectorControlAction::TestLlmConnection
                            },
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.clearKey".into(),
                            rect: RectF { x: ix + bw + 6.0, y, width: bw, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Clear Key".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ClearLlmApiKey,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.detailCancel".into(),
                            rect: RectF { x: ix + (bw + 6.0) * 2.0, y, width: bw, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Cancel".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SettingsBackToProviders,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.saveKey".into(),
                            rect: RectF { x: ix + (bw + 6.0) * 3.0, y, width: bw, height: 34.0 },
                            kind: PanelControlKind::ActionButton,
                            label: "Save".into(),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SaveLlmApiKey,
                        });
                        y += 48.0;

                        body_ctrls.push(PanelControl {
                            id: "dlg.set.llmStatus".into(),
                            rect: RectF { x: ix, y, width: iw, height: 22.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: if state.settings_status_line.is_empty() {
                                format!(
                                    "Vault: Windows Credential Manager · {}",
                                    state.settings_api_key_status
                                )
                            } else {
                                state.settings_status_line.clone()
                            },
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += 28.0;
                    } else {
                        // Featured unified `fal.ai (All-in-One)` card first + 2-col × 4-row grid of all 8 BYOK LLM providers
                        let vault = crate::vault::open_native_vault();
                        let card_gap = 12.0_f32;
                        let card_w = (iw - card_gap) * 0.5;
                        let card_h = 58.0_f32;
                        {
                            let pid = "fal";
                            let def = openscreen_core::ai::get_provider_definition(pid);
                            let plabel = def.map(|d| d.label).unwrap_or("fal.ai (All-in-One)");
                            let def_model = def
                                .map(|d| d.default_model)
                                .unwrap_or("google/gemini-4-hydrogen");
                            let shown_model =
                                if state.provider_id == pid && !state.model_id.is_empty() {
                                    state.model_id.clone()
                                } else {
                                    def_model.to_string()
                                };
                            let env_keys = def.map(|d| d.env_keys).unwrap_or(&["FAL_KEY", "FAL_API_KEY"]);
                            let connected = openscreen_core::secrets::resolve_provider_api_key(
                                vault.as_ref(),
                                pid,
                                env_keys,
                            )
                            .ok()
                            .and_then(|(s, _)| s)
                            .is_some();
                            let spec_idx = crate::settings_store::LLM_PROVIDER_SPECS
                                .iter()
                                .position(|(id, _)| *id == pid)
                                .unwrap_or(0);
                            let subtitle = if connected {
                                format!("{shown_model} · Shared with Voice & Avatar")
                            } else {
                                format!("{shown_model} · Chat AI + Voice Clone + PiP Lip-Sync")
                            };
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.llm.prov.fal".into(),
                                rect: RectF {
                                    x: ix,
                                    y,
                                    width: iw,
                                    height: card_h,
                                },
                                kind: PanelControlKind::PillButton,
                                label: plabel.to_string(),
                                value_label: if connected { "Connected ✓" } else { "API key" }.into(),
                                active: state.provider_id == pid && connected,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::ProviderCard {
                                    model: subtitle,
                                    connected,
                                },
                                action: InspectorControlAction::SettingsOpenProvider(spec_idx),
                            });
                            y += card_h + card_gap;
                        }
                        const LEGACY_PROVIDER_ORDER: &[&str] = &[
                            "anthropic",
                            "openai",
                            "google",
                            "mistral",
                            "openrouter",
                            "minimax",
                            "minimax-token-plan",
                            "openai-compatible",
                        ];
                        for (gi, &pid) in LEGACY_PROVIDER_ORDER.iter().enumerate() {
                            let col = gi % 2;
                            let row = gi / 2;
                            let def = openscreen_core::ai::get_provider_definition(pid);
                            let plabel = def.map(|d| d.label).unwrap_or(pid);
                            let def_model = def
                                .map(|d| {
                                    if d.default_model.is_empty() {
                                        "—"
                                    } else {
                                        d.default_model
                                    }
                                })
                                .unwrap_or("—");
                            let shown_model =
                                if state.provider_id == pid && !state.model_id.is_empty() {
                                    state.model_id.clone()
                                } else {
                                    def_model.to_string()
                                };
                            let env_keys = def.map(|d| d.env_keys).unwrap_or(&[]);
                            let connected = openscreen_core::secrets::resolve_provider_api_key(
                                vault.as_ref(),
                                pid,
                                env_keys,
                            )
                            .ok()
                            .and_then(|(s, _)| s)
                            .is_some();
                            let spec_idx = crate::settings_store::LLM_PROVIDER_SPECS
                                .iter()
                                .position(|(id, _)| *id == pid)
                                .unwrap_or(0);
                            body_ctrls.push(PanelControl {
                                id: format!("dlg.set.llm.prov.{pid}"),
                                rect: RectF {
                                    x: ix + (col as f32) * (card_w + card_gap),
                                    y: y + (row as f32) * (card_h + card_gap),
                                    width: card_w,
                                    height: card_h,
                                },
                                kind: PanelControlKind::PillButton,
                                label: plabel.to_string(),
                                value_label: if connected { "Connected ✓" } else { "API key" }.into(),
                                active: state.provider_id == pid && connected,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::ProviderCard {
                                    model: shown_model,
                                    connected,
                                },
                                action: InspectorControlAction::SettingsOpenProvider(spec_idx),
                            });
                        }
                        y += 4.0 * card_h + 3.0 * card_gap + 20.0;

                        body_ctrls.push(PanelControl {
                            id: "dlg.set.div.chat".into(),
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
                            id: "dlg.set.edits".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::ToggleRow,
                            label: state
                                .tr("editor.providerSettings.allowAgentEdits", "Allow agent edits")
                                .to_string(),
                            value_label: if state.allow_agent_edits { "On" } else { "Off" }.into(),
                            active: state.allow_agent_edits,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::DialogToggleAgentEdits,
                        });
                        y += 44.0;

                        body_ctrls.push(PanelControl {
                            id: "dlg.set.mig.apply".into(),
                            rect: RectF { x: ix, y, width: iw, height: 32.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Migrate Legacy Electron Keys".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::RunMigrationApply,
                        });
                        y += 42.0;
                    }
                }

                SettingsTab::TtsHeygen => {
                    // Tab 2 — Clean, independent `fal.ai` Voice & Avatar compartment (ElevenLabs/Kokoro/Piper hidden!)
                    let active_tts_id = crate::settings_store::TTS_PROVIDER_SPECS
                        [state.tts_provider_idx % crate::settings_store::TTS_PROVIDER_SPECS.len()]
                        .0;
                    let active_tts_lbl = crate::settings_store::TTS_PROVIDER_SPECS
                        [state.tts_provider_idx % crate::settings_store::TTS_PROVIDER_SPECS.len()]
                        .1;
                    let is_fal = active_tts_id == "fal";
                    let is_elevenlabs = active_tts_id == "elevenlabs";
                    let tts_connected = state.settings_tts_key_status != "Not set"
                        && !state.settings_tts_key_status.starts_with("Missing");

                    let docs_btn_w = if is_fal || is_elevenlabs { 114.0 } else { 0.0 };
                    let hdr_w = if docs_btn_w > 0.0 {
                        (iw - docs_btn_w - 8.0).max(160.0)
                    } else {
                        iw
                    };
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.tts.hdr".into(),
                        rect: RectF { x: ix, y, width: hdr_w, height: 26.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: active_tts_lbl.into(),
                        value_label: if tts_connected {
                            "Connected ✓".into()
                        } else {
                            "Not set".into()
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
                            label: "fal.ai Docs ↗".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::OpenExternalUrl("https://docs.fal.ai"),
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
                    y += 38.0;

                    if is_fal {
                        let tts_preview = if state.settings_tts_key_draft.is_empty() {
                            if tts_connected {
                                format!("{} · synced with Chat AI", state.settings_tts_key_status)
                            } else {
                                "Not set (click & paste fal.ai API key)".to_owned()
                            }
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

                        let bw3 = (iw - 16.0) / 3.0;
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.saveKey".into(),
                            rect: RectF { x: ix, y, width: bw3, height: 32.0 },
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
                            rect: RectF { x: ix + bw3 + 8.0, y, width: bw3, height: 32.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Clear Key".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ClearTtsApiKey,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.getKey".into(),
                            rect: RectF { x: ix + (bw3 + 8.0) * 2.0, y, width: bw3, height: 32.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Get key ↗".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::OpenExternalUrl(
                                "https://fal.ai/dashboard/keys",
                            ),
                        });
                        y += 46.0;

                        // Voice Model dropdown (`MiniMax Speech 2.8 HD (Studio)` default)
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.falVoiceModel".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Voice Model".into(),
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
                        y += 44.0;

                        // Concise 1-line note explaining voice cloning / preset behavior
                        let clone_note = match state.fal_voice_model.as_str() {
                            "chatterbox-multilingual" => {
                                "Zero-fee instant voice cloning from your recording on each speech insert."
                            }
                            "qwen3-tts-1.7b" => {
                                "Zero-fee speaker embedding extracted from your recording and cached per project."
                            }
                            "elevenlabs-v4-turbo" | "elevenlabs-v4" => {
                                "Preset ElevenLabs voice on fal.ai — ready immediately with zero cloning step."
                            }
                            _ => {
                                "Auto-clones your voice once and reuses it across projects (switch to Chatterbox/Qwen3 for zero-fee cloning)."
                            }
                        };
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.disclosure".into(),
                            rect: RectF { x: ix, y, width: iw, height: 40.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: clone_note.into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DashedNotice,
                            action: InspectorControlAction::None,
                        });
                        y += 48.0;

                        if state.has_any_cached_fal_voice_clone() {
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.tts.resetClone".into(),
                                rect: RectF { x: ix, y, width: iw, height: 32.0 },
                                kind: PanelControlKind::ActionButton,
                                label: "Reset cloned voice".into(),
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
                        y += 14.0;

                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.webcamHdr".into(),
                            rect: RectF { x: ix, y, width: iw, height: 24.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: "Webcam Lip-Sync".into(),
                            value_label: "Existing webcam · Video-to-Video".into(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::InlineSectionHeader,
                            action: InspectorControlAction::None,
                        });
                        y += 30.0;

                        // Persisted opt-in webcam lip-sync toggle
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.animatePip".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::ToggleRow,
                            label: "Animate webcam on insert".into(),
                            value_label: if state.transcript_insert_animate_pip {
                                "On · keeps active layout"
                            } else {
                                "Off · hides webcam"
                            }
                            .into(),
                            active: state.transcript_insert_animate_pip,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ToggleTranscriptInsertAnimatePip,
                        });
                        y += 44.0;

                        // Video Model dropdown (Pipeline A: Video-to-Video Sync Lipsync only)
                        let eff_video_model =
                            crate::settings_store::fal_normalize_lipsync_video_model(
                                &state.fal_video_model,
                            );
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.falVideoModel".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Video Model".into(),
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
                        y += 44.0;

                        // Resolution segmented row (`480p` | `720p` | `1080p`)
                        let lbl_w = 104.0_f32;
                        let seg_x = ix + lbl_w + 8.0;
                        let seg_gap = 6.0_f32;
                        let seg_w = ((iw - lbl_w - 8.0) - seg_gap * 2.0) / 3.0;
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.resLbl".into(),
                            rect: RectF { x: ix, y, width: lbl_w, height: 30.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: "Resolution".into(),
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
                        y += 40.0;

                        // Sync Mode segmented row (`Bounce` | `Loop` | `Cut off`) for Video-to-Video Sync Lipsync
                        let is_sync_lipsync =
                            crate::settings_store::fal_video_model_endpoint(eff_video_model).1;
                        if is_sync_lipsync {
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.tts.syncLbl".into(),
                                rect: RectF { x: ix, y, width: lbl_w, height: 30.0 },
                                kind: PanelControlKind::SectionHeader,
                                label: "Sync Mode".into(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::None,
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
                                    label: mode_lbl.into(),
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
                            y += 34.0;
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
                                    height: 18.0,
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
                            y += 24.0;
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
                            format!("{} (click & paste API key)", state.settings_tts_key_status)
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

                        // Persisted opt-in PiP webcam animation toggle (`Off` = hide webcam, `On` = creatify-aurora-2 · 720p)
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.tts.animatePip".into(),
                            rect: RectF { x: ix, y, width: iw, height: 34.0 },
                            kind: PanelControlKind::ToggleRow,
                            label: "Animate webcam on insert (PiP)".into(),
                            value_label: if state.transcript_insert_animate_pip {
                                "On · creatify-aurora-2 (720p)"
                            } else {
                                "Off · hides webcam"
                            }
                            .into(),
                            active: state.transcript_insert_animate_pip,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::ToggleTranscriptInsertAnimatePip,
                        });
                        y += 42.0;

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

                    let (w_name, _, w_size) = crate::settings_store::WHISPER_MODEL_SPECS
                        [state.whisper_model_idx % crate::settings_store::WHISPER_MODEL_SPECS.len()];
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.whisper".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: format!("Active Model: {w_name} ({w_size})"),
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

                    for (wi, &(mname, hint, msize)) in
                        crate::settings_store::WHISPER_MODEL_SPECS.iter().enumerate()
                    {
                        let installed = crate::settings_store::resolve_installed_whisper_model(
                            &state.settings_dir,
                            Some(&format!("{hint}.bin")),
                        )
                        .is_some_and(|p| {
                            p.file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| n.to_ascii_lowercase().contains(hint))
                        });
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.set.whisper.row.{wi}"),
                            rect: RectF { x: ix, y, width: iw - 102.0, height: 32.0 },
                            kind: PanelControlKind::PillButton,
                            label: format!("{mname} · {msize}"),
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
                    y += 8.0;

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

                SettingsTab::Avatars => {
                    // Tab 5 — Clean 2-state Personal Avatar Studio (`Not set` vs `Ready ✓`,
                    // plus live 15s `Recording`) + Pipeline B (From-Scratch) settings.
                    let av = &state.avatar_profile;
                    let has_portrait = av.has_portrait();
                    let has_voice = av.has_voice_sample();
                    let is_recording = state.avatar_capture_recording;
                    let is_ready = !is_recording && has_portrait;
                    let is_fr = state.locale.to_ascii_lowercase().starts_with("fr");
                    let status_badge = if is_recording {
                        format!(
                            "Recording {:.0}s / {:.0}s",
                            state.avatar_capture_elapsed_sec.min(
                                crate::avatar_store::AVATAR_CAPTURE_TARGET_SEC
                            ),
                            crate::avatar_store::AVATAR_CAPTURE_TARGET_SEC
                        )
                    } else if is_ready {
                        if is_fr {
                            "Prêt ✓".into()
                        } else {
                            "Ready ✓".into()
                        }
                    } else if is_fr {
                        "Non configuré".into()
                    } else {
                        "Not set".into()
                    };
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.av.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 24.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "My Avatar".into(),
                        value_label: status_badge,
                        active: is_ready || is_recording,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 34.0;

                    if state.avatar_capture_error && !is_recording {
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.captureError".into(),
                            rect: RectF { x: ix, y, width: iw, height: 62.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: state.avatar_status_msg.clone(),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DashedNotice,
                            action: InspectorControlAction::None,
                        });
                        y += 70.0;
                    }
                    // Use the same device IDs and selection actions as the recording panel.
                    // Once capture starts the live devices are locked for the whole take.
                    if !is_recording {
                        for (id, label, name, fallback, kind) in [
                            (
                                "dlg.set.av.camera",
                                if is_fr { "Caméra" } else { "Camera" },
                                state.rec_cam_devices.get(state.rec_cam_device_idx),
                                if is_fr { "Aucune caméra détectée" } else { "No camera found" },
                                DropdownKind::RecCamDevice,
                            ),
                            (
                                "dlg.set.av.mic",
                                if is_fr { "Micro" } else { "Microphone" },
                                state.rec_mic_devices.get(state.rec_mic_device_idx),
                                if is_fr { "Aucun micro détecté" } else { "No microphone found" },
                                DropdownKind::RecMicDevice,
                            ),
                        ] {
                            body_ctrls.push(PanelControl {
                                id: id.into(),
                                rect: RectF { x: ix, y, width: iw, height: 34.0 },
                                kind: PanelControlKind::PillButton,
                                label: label.into(),
                                value_label: format!("{} ▾", name.map_or(fallback, String::as_str)),
                                active: state.open_dropdown.as_ref().is_some_and(|d| d.kind == kind),
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::OpenDropdown(kind),
                            });
                            y += 42.0;
                        }
                    }

                    // Studio row: Left 144×144 live camera / portrait frame + Right state-specific column
                    let frame_sz = 144.0_f32;
                    let col_x = ix + frame_sz + 16.0;
                    let col_w = (iw - frame_sz - 16.0).max(200.0);
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.av.preview".into(),
                        rect: RectF { x: ix, y, width: frame_sz, height: frame_sz },
                        kind: PanelControlKind::SectionHeader,
                        label: av.portrait_path.clone().unwrap_or_default(),
                        value_label: if is_recording {
                            format!(
                                "● 0:{:02} / 0:15",
                                (state.avatar_capture_elapsed_sec.floor() as u32).min(15)
                            )
                        } else if is_ready {
                            "✓".into()
                        } else {
                            String::new()
                        },
                        active: is_recording,
                        slider_frac: if is_recording {
                            (state.avatar_capture_elapsed_sec
                                / crate::avatar_store::AVATAR_CAPTURE_TARGET_SEC)
                                .clamp(0.0, 1.0)
                        } else if is_ready {
                            1.0
                        } else {
                            0.0
                        },
                        swatch_colors: None,
                        visual: ControlVisual::AvatarStudioFrame,
                        action: InspectorControlAction::None,
                    });

                    if is_recording {
                        // State B — Active 15s guided capture (camera + mic)
                        let script_prompt =
                            crate::avatar_store::avatar_capture_script_for_locale(&state.locale);
                        let script_box_lbl = if is_fr {
                            format!("Lisez à voix haute (~15 s) :\n« {script_prompt} »")
                        } else {
                            format!("Read aloud (~15s):\n\"{script_prompt}\"")
                        };
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.script".into(),
                            rect: RectF { x: col_x, y, width: col_w, height: 78.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: script_box_lbl,
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DashedNotice,
                            action: InspectorControlAction::None,
                        });
                        let btn_y = y + 86.0;
                        let stop_w = (col_w - 86.0).max(120.0);
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.stop".into(),
                            rect: RectF { x: col_x, y: btn_y, width: stop_w, height: 32.0 },
                            kind: PanelControlKind::ActionButton,
                            label: format!(
                                "■ Stop & Save ({:.0}s)",
                                state.avatar_capture_elapsed_sec.max(0.0)
                            ),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::AvatarStopGuidedCapture,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.cancel".into(),
                            rect: RectF { x: col_x + stop_w + 8.0, y: btn_y, width: 78.0, height: 32.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Cancel".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::AvatarCancelGuidedCapture,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.readiness".into(),
                            rect: RectF { x: col_x, y: y + 124.0, width: col_w, height: 20.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: if is_fr {
                                "Regardez la caméra et parlez naturellement…"
                            } else {
                                "Look at the camera and read naturally…"
                            }
                            .into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += frame_sz + 18.0;
                    } else if is_ready {
                        // State C — Clean, unmistakable Ready card (ZERO upload clutter!)
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.readyTitle".into(),
                            rect: RectF { x: col_x, y: y + 4.0, width: col_w, height: 24.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: if is_fr {
                                "✓ Votre avatar est prêt"
                            } else {
                                "✓ Your avatar is ready"
                            }
                            .into(),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::InlineSectionHeader,
                            action: InspectorControlAction::None,
                        });
                        let readiness_lbl = if has_voice {
                            if let Some(d) = av.voice_duration_sec {
                                if is_fr {
                                    format!("✓ Portrait enregistré  ·  ✓ Voix ({d:.1} s)")
                                } else {
                                    format!("✓ Portrait saved  ·  ✓ Voice sample ({d:.1}s)")
                                }
                            } else if is_fr {
                                "✓ Portrait enregistré  ·  ✓ Voix enregistrée".into()
                            } else {
                                "✓ Portrait saved  ·  ✓ Voice sample saved".into()
                            }
                        } else if is_fr {
                            "✓ Portrait enregistré  ·  Voix par défaut".into()
                        } else {
                            "✓ Portrait saved  ·  Using preset voice".into()
                        };
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.readiness".into(),
                            rect: RectF { x: col_x, y: y + 32.0, width: col_w, height: 20.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: readiness_lbl,
                            value_label: String::new(),
                            active: has_voice,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.readySub".into(),
                            rect: RectF { x: col_x, y: y + 54.0, width: col_w, height: 38.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: if is_fr {
                                "Enregistré localement et réutilisable sur tous vos projets et via MCP. Supprimez-le ou refaites une prise pour le remplacer."
                            } else {
                                "Saved locally and reused across all projects and MCP. Re-record or delete to replace it."
                            }
                            .into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });

                        let btn_y = y + 106.0;
                        if has_voice {
                            // Full avatar ready (recorded or both imported): Re-record | Delete ONLY
                            let half_w = (col_w - 8.0) / 2.0;
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.av.rec".into(),
                                rect: RectF { x: col_x, y: btn_y, width: half_w, height: 34.0 },
                                kind: PanelControlKind::PillButton,
                                label: if is_fr {
                                    "Refaire (15 s)"
                                } else {
                                    "Re-record (15s)"
                                }
                                .into(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::AvatarStartGuidedCapture,
                            });
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.av.clear".into(),
                                rect: RectF {
                                    x: col_x + half_w + 8.0,
                                    y: btn_y,
                                    width: half_w,
                                    height: 34.0,
                                },
                                kind: PanelControlKind::ActionButton,
                                label: if is_fr {
                                    "Supprimer"
                                } else {
                                    "Delete Avatar"
                                }
                                .into(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::DangerOutline,
                                action: InspectorControlAction::AvatarClearProfile,
                            });
                        } else {
                            // Portrait-only manual import: allow adding a voice file without feeling trapped
                            let third_w = (col_w - 16.0) / 3.0;
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.av.importVoice".into(),
                                rect: RectF { x: col_x, y: btn_y, width: third_w, height: 34.0 },
                                kind: PanelControlKind::PillButton,
                                label: if is_fr { "Ajouter voix…" } else { "Add Voice…" }.into(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::AvatarImportVoice,
                            });
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.av.rec".into(),
                                rect: RectF {
                                    x: col_x + third_w + 8.0,
                                    y: btn_y,
                                    width: third_w,
                                    height: 34.0,
                                },
                                kind: PanelControlKind::PillButton,
                                label: if is_fr { "Refaire" } else { "Re-record" }.into(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::AvatarStartGuidedCapture,
                            });
                            body_ctrls.push(PanelControl {
                                id: "dlg.set.av.clear".into(),
                                rect: RectF {
                                    x: col_x + (third_w + 8.0) * 2.0,
                                    y: btn_y,
                                    width: third_w,
                                    height: 34.0,
                                },
                                kind: PanelControlKind::ActionButton,
                                label: if is_fr { "Supprimer" } else { "Delete" }.into(),
                                value_label: String::new(),
                                active: false,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::DangerOutline,
                                action: InspectorControlAction::AvatarClearProfile,
                            });
                        }
                        y += frame_sz + 18.0;
                    } else {
                        // State A — Not set: guided 15s capture primary CTA + manual file import fallback
                        let script_prompt =
                            crate::avatar_store::avatar_capture_script_for_locale(&state.locale);
                        let script_box_lbl = if is_fr {
                            format!("Lisez à voix haute (~15 s) :\n« {script_prompt} »")
                        } else {
                            format!("Read aloud (~15s):\n\"{script_prompt}\"")
                        };
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.script".into(),
                            rect: RectF { x: col_x, y, width: col_w, height: 78.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: script_box_lbl,
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::DashedNotice,
                            action: InspectorControlAction::None,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.rec".into(),
                            rect: RectF { x: col_x, y: y + 86.0, width: col_w, height: 32.0 },
                            kind: PanelControlKind::ActionButton,
                            label: if is_fr {
                                "● Enregistrer mon avatar (15 s)"
                            } else {
                                "● Record Avatar (15s)"
                            }
                            .into(),
                            value_label: String::new(),
                            active: true,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::AvatarStartGuidedCapture,
                        });
                        let readiness_lbl = if has_voice {
                            if let Some(d) = av.voice_duration_sec {
                                format!("○ Portrait missing  ·  ✓ Voice sample ({d:.1}s)")
                            } else {
                                "○ Portrait missing  ·  ✓ Voice sample ready".into()
                            }
                        } else {
                            "○ Portrait missing  ·  ○ Voice sample (captured together)".into()
                        };
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.readiness".into(),
                            rect: RectF { x: col_x, y: y + 124.0, width: col_w, height: 20.0 },
                            kind: PanelControlKind::SectionHeader,
                            label: readiness_lbl,
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::None,
                        });
                        y += frame_sz + 14.0;

                        // Manual file import fallback ONLY while avatar is not yet configured
                        let bw2 = (iw - 8.0) / 2.0;
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.importPhoto".into(),
                            rect: RectF { x: ix, y, width: bw2, height: 32.0 },
                            kind: PanelControlKind::PillButton,
                            label: "Import Photo…".into(),
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::AvatarImportPortrait,
                        });
                        body_ctrls.push(PanelControl {
                            id: "dlg.set.av.importVoice".into(),
                            rect: RectF { x: ix + bw2 + 8.0, y, width: bw2, height: 32.0 },
                            kind: PanelControlKind::PillButton,
                            label: if has_voice {
                                "Replace Voice…".into()
                            } else {
                                "Import Voice…".into()
                            },
                            value_label: String::new(),
                            active: false,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::AvatarImportVoice,
                        });
                        y += 44.0;
                    }

                    // Divider + Pipeline B (From-Scratch Photo Avatar) quality settings
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.av.div".into(),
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
                    y += 14.0;

                    body_ctrls.push(PanelControl {
                        id: "dlg.set.av.genHdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 24.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "From-Scratch Generation".into(),
                        value_label: "Photo Avatar · Image-to-Video".into(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::InlineSectionHeader,
                        action: InspectorControlAction::None,
                    });
                    y += 30.0;

                    let eff_av_model =
                        crate::settings_store::fal_normalize_avatar_model(&av.avatar_model);
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.av.model".into(),
                        rect: RectF { x: ix, y, width: iw, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Avatar Model".into(),
                        value_label: format!(
                            "{} ▾",
                            crate::settings_store::fal_avatar_model_label(eff_av_model)
                        ),
                        active: state
                            .open_dropdown
                            .as_ref()
                            .is_some_and(|d| d.kind == DropdownKind::SettingsFalAvatarModel),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::OpenDropdown(
                            DropdownKind::SettingsFalAvatarModel,
                        ),
                    });
                    y += 44.0;

                    // Resolution segmented pills (`480p` | `720p` | `1080p` default!)
                    let lbl_w = 104.0_f32;
                    let seg_x = ix + lbl_w + 8.0;
                    let seg_gap = 6.0_f32;
                    let seg_w = ((iw - lbl_w - 8.0) - seg_gap * 2.0) / 3.0;
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.av.resLbl".into(),
                        rect: RectF { x: ix, y, width: lbl_w, height: 30.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "Resolution".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    for (ri, &res) in crate::settings_store::FAL_VIDEO_RESOLUTIONS.iter().enumerate() {
                        body_ctrls.push(PanelControl {
                            id: format!("dlg.set.av.res.{res}"),
                            rect: RectF {
                                x: seg_x + (ri as f32) * (seg_w + seg_gap),
                                y,
                                width: seg_w,
                                height: 30.0,
                            },
                            kind: PanelControlKind::SegmentedTab,
                            label: res.into(),
                            value_label: String::new(),
                            active: av.avatar_resolution == res,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SelectAvatarResolution(res.to_owned()),
                        });
                    }
                    y += 40.0;

                    let footer_note = if !state.avatar_capture_error && !state.avatar_status_msg.is_empty() {
                        state.avatar_status_msg.clone()
                    } else if has_portrait {
                        "Ready for MCP — ask Claude or Codex to generate demos with your avatar."
                            .into()
                    } else {
                        "Once recorded or imported, Claude & Codex can generate talking intros/demos via MCP."
                            .into()
                    };
                    body_ctrls.push(PanelControl {
                        id: "dlg.set.av.mcpHint".into(),
                        rect: RectF { x: ix, y, width: iw, height: 22.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: footer_note,
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 28.0;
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
            let panel_h = 824.0_f32.min((h - 32.0).max(540.0));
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
            let mut y = panel.y + 92.0;

            // Exact v2.5.0 16:9 Clip Preview Frame (`636×356` at y=144..500)
            let avail_preview_h = (panel_h - 468.0).clamp(160.0, 356.0);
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
            let trim_y = (panel.y + 550.0).max(preview_rect.y + preview_rect.height + 90.0);
            // Align Play/Pause button cleanly on the top stat header row (`trim_y - 62 .. trim_y - 36`),
            // giving 16px vertical clearance above the `0:00.0 .. <dur>` mono labels at `trim_y - 20` (`DEF-R14-2`).
            ctrls.push(PanelControl {
                id: "dlg.clip.play".into(),
                rect: RectF { x: ix + iw - 84.0, y: trim_y - 62.0, width: 84.0, height: 26.0 },
                kind: PanelControlKind::PillButton,
                label: if state.edit_clip_playing { "Pause" } else { "Play" }.into(),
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
            // inline `Ratio` label + 7 pills (`Free`..`21:9`) + inline `Rotation` label + `0°`/`180°`
            let ratios: &[(&str, Option<f32>)] = &[
                ("Free", None),
                ("16:9", Some(16.0 / 9.0)),
                ("9:16", Some(9.0 / 16.0)),
                ("1:1", Some(1.0)),
                ("4:3", Some(4.0 / 3.0)),
                ("3:4", Some(3.0 / 4.0)),
                ("21:9", Some(21.0 / 9.0)),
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
                ("dlg.clip.x", "X (px)", EditClipCropField::X, &state.edit_clip_crop_x_draft, px_x),
                ("dlg.clip.y", "Y (px)", EditClipCropField::Y, &state.edit_clip_crop_y_draft, px_y),
                ("dlg.clip.w", "Width (px)", EditClipCropField::W, &state.edit_clip_crop_w_draft, px_w),
                ("dlg.clip.h", "Height (px)", EditClipCropField::H, &state.edit_clip_crop_h_draft, px_h),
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
                rect: RectF { x: ix, y: fy, width: 68.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.reset", "Reset").into(),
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
                avatar_studio_track_rect: None,
                avatar_studio_scale_dur_sec: 1.0,
                avatar_studio_cue_rects: Vec::new(),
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
                    active: true,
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
                    active: true,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DangerOutline,
                    action: InspectorControlAction::None,
                });
                y += 32.0;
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
            let panel_h = 764.0_f32.min((h - 32.0).max(520.0));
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
            y += 28.0;
            for (i, &sc_act) in crate::shortcuts_store::ShortcutActionId::all().iter().enumerate() {
                let capturing = state.capturing_shortcut == Some(sc_act);
                let modified = active_sc.is_modified(sc_act);
                let keycap = if capturing {
                    "Press key...".to_owned()
                } else {
                    active_sc.binding_for(sc_act).format_keycap()
                };
                let row_w = if modified { iw - 30.0 } else { iw };
                body_ctrls.push(PanelControl {
                    id: format!("dlg.sc.{i}"),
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
                        id: format!("dlg.sc.oneReset.{i}"),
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
                y += 42.0;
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
            let panel = RectF {
                x: ((w - 460.0) * 0.5).round(),
                y: ((h - 320.0) * 0.5).round(),
                width: 460.0,
                height: 320.0,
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
                action: InspectorControlAction::AboutOpenUrl("https://github.com/siddharthvaddem/openscreen"),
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
                rect: RectF { x: ix, y: fy, width: 120.0, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: "Copy info".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::AboutCopyInfo,
            });
            ctrls.push(PanelControl {
                id: "dlg.about.close".into(),
                rect: RectF { x: ix + iw - 108.0, y: fy, width: 108.0, height: 34.0 },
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
                label: format!(
                    "{} ({})",
                    state.tr("editor.rec.screens", "Screens"),
                    displays.len()
                ),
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
                label: format!(
                    "{} ({})",
                    state.tr("editor.rec.windows", "Windows"),
                    windows.len()
                ),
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
        ActiveDialog::UnsavedChanges => {
            // CHK-1 & F5-1: Unsaved/busy confirmation modal
            let panel = RectF {
                x: ((w - 460.0) * 0.5).round(),
                y: ((h - 216.0) * 0.5).round(),
                width: 460.0,
                height: 216.0,
            };
            let ix = panel.x + 24.0;
            let iw = panel.width - 48.0;
            let body_msg = if state.export_is_busy() {
                "An export is still running. Discarding now will cancel it and lose unsaved edits."
            } else {
                "You have unsaved changes in this project. Save before continuing?"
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
                rect: RectF { x: ix + iw - 238.0, y: fy, width: 92.0, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: "Discard".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::DangerOutline,
                action: InspectorControlAction::UnsavedDiscard,
            });
            ctrls.push(PanelControl {
                id: "dlg.unsaved.save".into(),
                rect: RectF { x: ix + iw - 138.0, y: fy, width: 138.0, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: "Save & continue".into(),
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
                    let del_w = 60.0;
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
                        label: "Open".into(),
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
                        label: if entry.is_currently_open { "Open" } else { "Delete" }.into(),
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
            let panel = RectF {
                x: ((w - 460.0) * 0.5).round(),
                y: ((h - 270.0) * 0.5).round(),
                width: 460.0,
                height: 270.0,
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
                label: "Copy your sk_... key immediately (shown once), paste it in Voice & Avatar, and click Save Key.".into(),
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

            // Fixed footer actions: Back to Voice & Avatar + Close
            let fy = panel.y + panel.height - 46.0;
            ctrls.push(PanelControl {
                id: "dlg.elg.back".into(),
                rect: RectF { x: ix, y: fy, width: 204.0, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: "Back to Voice & Avatar".into(),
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
        ActiveDialog::AvatarScriptStudio => {
            // Round 26 — Spacious near-fullscreen per-clip Avatar Script Timeline Studio modal:
            // live clip preview + selected speech cue editor + interactive drag/drop clip timeline
            // with dynamically duration-sized speech pills and visual Idle Loop bands.
            let is_fr = state.locale.to_ascii_lowercase().starts_with("fr");
            let panel_w = (w - 44.0).clamp(840.0, 1480.0).min((w - 16.0).max(600.0));
            let panel_h = (h - 40.0).clamp(600.0, 960.0).min((h - 16.0).max(520.0));
            let panel = RectF {
                x: ((w - panel_w) * 0.5).round(),
                y: ((h - panel_h) * 0.5).round(),
                width: panel_w.round(),
                height: panel_h.round(),
            };
            let ix = panel.x + 26.0;
            let iw = panel.width - 52.0;

            // Top-right Close button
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

            let clip_dur = state.avatar_studio_clip_dur_sec.max(1.0);
            let max_cue_end = state
                .avatar_studio_cues
                .iter()
                .map(AvatarStudioCueDraft::estimated_end_sec)
                .fold(0.0_f64, f64::max);
            let scale_dur = clip_dur.max(max_cue_end + 0.5).max(2.0);

            // Footer geometry (pinned cleanly to bottom of modal)
            let footer_h = 58.0;
            let footer_y = panel.y + panel.height - footer_h;

            // Bottom Interactive Clip Timeline block (`148px` tall above footer)
            let timeline_block_h = 148.0;
            let tl_y = footer_y - timeline_block_h - 12.0;

            let add_lbl = if is_fr {
                format!("+ Ajouter parole à {}", format_timecode(state.avatar_studio_playhead_sec))
            } else {
                format!("+ Add speech at {}", format_timecode(state.avatar_studio_playhead_sec))
            };
            let add_w = 196.0_f32;
            ctrls.push(PanelControl {
                id: "dlg.avst.tlHdr".into(),
                rect: RectF {
                    x: ix,
                    y: tl_y + 4.0,
                    width: (iw - add_w - 12.0).max(160.0),
                    height: 20.0,
                },
                kind: PanelControlKind::SectionHeader,
                label: if is_fr {
                    "Timeline avatar du clip"
                } else {
                    "Clip Avatar Timeline"
                }
                .into(),
                value_label: if is_fr {
                    "Glissez les pilules · double-clic sur Idle pour ajouter"
                } else {
                    "Drag pills to place · double-click Idle gap to add"
                }
                .into(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::InlineSectionHeader,
                action: InspectorControlAction::None,
            });
            ctrls.push(PanelControl {
                id: "dlg.avst.addCue".into(),
                rect: RectF {
                    x: ix + iw - add_w,
                    y: tl_y,
                    width: add_w,
                    height: 28.0,
                },
                kind: PanelControlKind::PillButton,
                label: add_lbl,
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::AvatarStudioAddCueAtPlayhead,
            });

            let track_rect = RectF {
                x: ix,
                y: tl_y + 34.0,
                width: iw,
                height: 108.0,
            };
            let lane_y = track_rect.y + 26.0;
            let lane_h = track_rect.height - 26.0;
            let mut cue_rects: Vec<(usize, RectF)> = Vec::with_capacity(state.avatar_studio_cues.len());
            for (ci, cue) in state.avatar_studio_cues.iter().enumerate() {
                let x0 = track_rect.x + ((cue.start_sec / scale_dur) as f32) * track_rect.width;
                let w_est = ((cue.estimated_dur_sec() / scale_dur) as f32) * track_rect.width;
                let pw = w_est.clamp(46.0, (track_rect.x + track_rect.width - x0).max(46.0));
                let px = x0.min(track_rect.x + track_rect.width - pw).max(track_rect.x);
                cue_rects.push((
                    ci,
                    RectF {
                        x: px.round(),
                        y: (lane_y + 10.0).round(),
                        width: pw.round(),
                        height: (lane_h - 20.0).round(),
                    },
                ));
            }

            // Middle 2-Column Split Area (`panel.y + 84 .. tl_y - 16`)
            let mid_y = panel.y + 84.0;
            let mid_h = (tl_y - mid_y - 16.0).max(180.0);
            let col_gap = 20.0_f32;
            let left_w = ((iw - col_gap) * 0.56).round();
            let right_x = ix + left_w + col_gap;
            let right_w = (iw - left_w - col_gap).max(260.0);

            // Left column: 16:9 clip video preview + compact transport row
            let transport_h = 34.0;
            let avail_pv_h = (mid_h - transport_h - 10.0).max(120.0);
            let aspect = 16.0_f32 / 9.0_f32;
            let (pv_w, pv_h) = if left_w / avail_pv_h > aspect {
                (avail_pv_h * aspect, avail_pv_h)
            } else {
                (left_w, (left_w / aspect).min(avail_pv_h))
            };
            let preview_rect = RectF {
                x: (ix + (left_w - pv_w) * 0.5).round(),
                y: (mid_y + (avail_pv_h - pv_h) * 0.5).round(),
                width: pv_w.round(),
                height: pv_h.round(),
            };
            let tr_y = mid_y + avail_pv_h + 10.0;
            ctrls.push(PanelControl {
                id: "dlg.avst.play".into(),
                rect: RectF { x: ix, y: tr_y, width: 88.0, height: 28.0 },
                kind: PanelControlKind::PillButton,
                label: if state.avatar_studio_playing { "Pause" } else { "Play" }.into(),
                value_label: String::new(),
                active: state.avatar_studio_playing,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::AvatarStudioTogglePlay,
            });
            let active_cue_badge = match state.avatar_studio_active_cue_at(state.avatar_studio_playhead_sec) {
                Some(i) => {
                    if is_fr {
                        format!("🎙 Parole · Bloc {}", i + 1)
                    } else {
                        format!("🎙 Speaking · Cue {}", i + 1)
                    }
                }
                None => {
                    if is_fr {
                        "😌 Boucle Idle (silence)".to_owned()
                    } else {
                        "😌 Idle Loop (silent)".to_owned()
                    }
                }
            };
            ctrls.push(PanelControl {
                id: "dlg.avst.tc".into(),
                rect: RectF {
                    x: ix + 98.0,
                    y: tr_y + 4.0,
                    width: (left_w - 98.0).max(120.0),
                    height: 20.0,
                },
                kind: PanelControlKind::SectionHeader,
                label: format!(
                    "{} / {}",
                    format_timecode(state.avatar_studio_playhead_sec),
                    format_timecode(clip_dur)
                ),
                value_label: active_cue_badge,
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });

            // Right column: Selected Speech Cue Editor compartment
            let ex = right_x + 16.0;
            let ew = (right_w - 32.0).max(200.0);
            let sel_cue = state
                .avatar_studio_selected_idx
                .and_then(|i| state.avatar_studio_cues.get(i).map(|c| (i, c)));
            if let Some((sel_i, cue)) = sel_cue {
                let est_dur = cue.estimated_dur_sec();
                let del_w = 30.0_f32;
                ctrls.push(PanelControl {
                    id: "dlg.avst.cueHdr".into(),
                    rect: RectF {
                        x: ex,
                        y: mid_y + 14.0,
                        width: (ew - del_w - 8.0).max(120.0),
                        height: 22.0,
                    },
                    kind: PanelControlKind::SectionHeader,
                    label: if is_fr {
                        format!("Bloc de parole #{}", sel_i + 1)
                    } else {
                        format!("Speech Cue #{}", sel_i + 1)
                    },
                    value_label: format!("~{est_dur:.1}s"),
                    active: true,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::InlineSectionHeader,
                    action: InspectorControlAction::None,
                });
                ctrls.push(PanelControl {
                    id: "dlg.avst.delCue".into(),
                    rect: RectF {
                        x: ex + ew - del_w,
                        y: mid_y + 11.0,
                        width: del_w,
                        height: 28.0,
                    },
                    kind: PanelControlKind::ActionButton,
                    label: String::new(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DangerOutline,
                    action: InspectorControlAction::AvatarStudioDeleteSelectedCue,
                });

                // Start time nudge & snap row
                let row_y = mid_y + 48.0;
                let snap_w = if is_fr { 112.0 } else { 96.0 };
                ctrls.push(PanelControl {
                    id: "dlg.avst.startLbl".into(),
                    rect: RectF { x: ex, y: row_y + 5.0, width: 48.0, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: if is_fr { "Début" } else { "Start" }.into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                ctrls.push(PanelControl {
                    id: "dlg.avst.nudgeM".into(),
                    rect: RectF { x: ex + 50.0, y: row_y, width: 46.0, height: 28.0 },
                    kind: PanelControlKind::PillButton,
                    label: "-0.5s".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::AvatarStudioNudgeSelectedStart(-0.5),
                });
                ctrls.push(PanelControl {
                    id: "dlg.avst.startVal".into(),
                    rect: RectF { x: ex + 100.0, y: row_y + 5.0, width: 52.0, height: 18.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: format_timecode(cue.start_sec),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                ctrls.push(PanelControl {
                    id: "dlg.avst.nudgeP".into(),
                    rect: RectF { x: ex + 154.0, y: row_y, width: 46.0, height: 28.0 },
                    kind: PanelControlKind::PillButton,
                    label: "+0.5s".into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::AvatarStudioNudgeSelectedStart(0.5),
                });
                ctrls.push(PanelControl {
                    id: "dlg.avst.snap".into(),
                    rect: RectF { x: ex + ew - snap_w, y: row_y, width: snap_w, height: 28.0 },
                    kind: PanelControlKind::PillButton,
                    label: if is_fr { "À la lecture" } else { "At playhead" }.into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::AvatarStudioSnapSelectedToPlayhead,
                });

                // Spacious multiline DirectWrite `<textarea>` — typing resizes the pill live!
                let ta_y = mid_y + 88.0;
                let ta_h = (mid_h - 140.0).max(76.0);
                ctrls.push(PanelControl {
                    id: "dlg.avst.text".into(),
                    rect: RectF { x: ex, y: ta_y, width: ew, height: ta_h },
                    kind: PanelControlKind::TextInput,
                    label: if is_fr {
                        "Tapez ce que votre avatar doit dire dans ce bloc… (la taille de la pilule s'adapte en direct)"
                    } else {
                        "Type what your avatar should say in this cue… (pill width updates live as you type)"
                    }
                    .into(),
                    value_label: cue.text.clone(),
                    active: state.focused_input == Some(InputFocusTarget::AvatarStudioCueText),
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::FocusSettingsField(
                        InputFocusTarget::AvatarStudioCueText,
                    ),
                });

                let note_y = ta_y + ta_h + 10.0;
                let overflow_sec = (max_cue_end - clip_dur).max(0.0);
                let note_txt = if !state.avatar_studio_error.is_empty() {
                    state.avatar_studio_error.clone()
                } else if overflow_sec > 0.1 {
                    if is_fr {
                        format!(
                            "Dépasse le clip de +{overflow_sec:.1}s — la dernière image écran sera figée proprement."
                        )
                    } else {
                        format!(
                            "Extends +{overflow_sec:.1}s past clip — final screen frame will hold smoothly."
                        )
                    }
                } else if state.avatar_profile.has_idle_loop() {
                    if is_fr {
                        "Boucle Idle prête ✓ — comble automatiquement les silences autour des blocs."
                            .to_owned()
                    } else {
                        "Idle Loop ready ✓ — automatically fills silent gaps around your speech cues."
                            .to_owned()
                    }
                } else if is_fr {
                    "La boucle Idle sera générée 1 seule fois puis réutilisée gratuitement."
                        .to_owned()
                } else {
                    "Reusable Idle Loop will be generated once on first render, then reused at $0."
                        .to_owned()
                };
                ctrls.push(PanelControl {
                    id: "dlg.avst.note".into(),
                    rect: RectF { x: ex, y: note_y, width: ew, height: 30.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: note_txt,
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
            } else {
                ctrls.push(PanelControl {
                    id: "dlg.avst.emptyCue".into(),
                    rect: RectF { x: ex, y: mid_y + 40.0, width: ew, height: 60.0 },
                    kind: PanelControlKind::SectionHeader,
                    label: if is_fr {
                        "Aucun bloc de parole — cliquez sur « + Ajouter parole » ou double-cliquez sur la timeline."
                    } else {
                        "No speech cues yet — click “+ Add speech” or double-click anywhere on the timeline."
                    }
                    .into(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::DashedNotice,
                    action: InspectorControlAction::None,
                });
            }

            // Footer summary + Cancel + Generate Avatar Cam
            let non_empty_cues = state
                .avatar_studio_cues
                .iter()
                .filter(|c| !c.text.trim().is_empty())
                .count();
            let total_speech_sec: f64 = state
                .avatar_studio_cues
                .iter()
                .filter(|c| !c.text.trim().is_empty())
                .map(AvatarStudioCueDraft::estimated_dur_sec)
                .sum();
            let effective_span_sec = clip_dur.max(max_cue_end);
            let idle_sec = (effective_span_sec - total_speech_sec).max(0.0);
            let stats_lbl = if is_fr {
                format!(
                    "{non_empty_cues} bloc(s) · ~{total_speech_sec:.1}s parole · ~{idle_sec:.1}s Idle · {} {}",
                    crate::settings_store::fal_avatar_model_label(&state.avatar_profile.avatar_model),
                    state.avatar_profile.avatar_resolution
                )
            } else {
                format!(
                    "{non_empty_cues} cue(s) · ~{total_speech_sec:.1}s speech · ~{idle_sec:.1}s Idle · {} {}",
                    crate::settings_store::fal_avatar_model_label(&state.avatar_profile.avatar_model),
                    state.avatar_profile.avatar_resolution
                )
            };
            let gen_w = 216.0_f32;
            let cancel_w = 96.0_f32;
            let fy = footer_y + 12.0;
            ctrls.push(PanelControl {
                id: "dlg.avst.stats".into(),
                rect: RectF {
                    x: ix,
                    y: fy + 7.0,
                    width: (iw - gen_w - cancel_w - 24.0).max(160.0),
                    height: 20.0,
                },
                kind: PanelControlKind::SectionHeader,
                label: stats_lbl,
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            ctrls.push(PanelControl {
                id: "dlg.avst.cancel".into(),
                rect: RectF {
                    x: ix + iw - gen_w - cancel_w - 10.0,
                    y: fy,
                    width: cancel_w,
                    height: 34.0,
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
            let can_gen = non_empty_cues > 0 && !state.layout_avatar_busy;
            ctrls.push(PanelControl {
                id: "dlg.avst.generate".into(),
                rect: RectF {
                    x: ix + iw - gen_w,
                    y: fy,
                    width: gen_w,
                    height: 34.0,
                },
                kind: PanelControlKind::ActionButton,
                label: if is_fr {
                    "✨ Générer caméra avatar"
                } else {
                    "✨ Generate Avatar Cam"
                }
                .into(),
                value_label: String::new(),
                active: can_gen,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: if can_gen {
                    InspectorControlAction::AvatarStudioGenerate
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
                crop_rect: None,
                trim_track_rect: None,
                avatar_studio_track_rect: Some(track_rect),
                avatar_studio_scale_dur_sec: scale_dur,
                avatar_studio_cue_rects: cue_rects,
            }
        }
    }
}

