//! Modal dialog layout builders (Export, Settings, EditClip, ManageRecordings, Shortcuts, About).

use crate::ui_model::*;

pub(crate) struct DialogLayoutResult {
    pub(crate) panel: Option<RectF>,
    pub(crate) controls: Vec<PanelControl>,
    pub(crate) preview_rect: Option<RectF>,
    pub(crate) crop_rect: Option<RectF>,
    pub(crate) trim_track_rect: Option<RectF>,
}

impl DialogLayoutResult {
    fn simple(panel: Option<RectF>, controls: Vec<PanelControl>) -> Self {
        Self {
            panel,
            controls,
            preview_rect: None,
            crop_rect: None,
            trim_track_rect: None,
        }
    }
}

pub(crate) fn build_dialog_layout(state: &EditorPilotState, w: f32, h: f32) -> DialogLayoutResult {
    let mut ctrls = Vec::new();
    match state.dialog {
        ActiveDialog::None => DialogLayoutResult::simple(None, ctrls),
        ActiveDialog::Export => {
            let panel = RectF {
                x: (w - 480.0) * 0.5,
                y: (h - 410.0) * 0.5,
                width: 480.0,
                height: 410.0,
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
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            let mut y = panel.y + 42.0;
            ctrls.push(PanelControl {
                id: "dlg.exp.sub".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state
                    .tr("dialogs.export.subtitle", "Save your edit as a video or a GIF")
                    .to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 28.0;

            ctrls.push(PanelControl {
                id: "dlg.fmt.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 20.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("dialogs.export.format", "Format").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 24.0;
            let bw = (iw - 12.0) / 3.0;
            for (i, &fmt) in ["mp4", "gif", "mov"].iter().enumerate() {
                ctrls.push(PanelControl {
                    id: format!("dlg.fmt.{fmt}"),
                    rect: RectF { x: ix + (i as f32) * (bw + 6.0), y, width: bw, height: 32.0 },
                    kind: PanelControlKind::PillButton,
                    label: fmt.to_ascii_uppercase(),
                    value_label: String::new(),
                    active: state.export_format == fmt,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::DialogSelectFormat(fmt),
                });
            }
            y += 42.0;

            let (src_w, src_h) = state
                .doc
                .assets
                .first()
                .and_then(|a| a.video.as_ref())
                .filter(|v| v.width > 0 && v.height > 0)
                .map(|v| (v.width, v.height))
                .unwrap_or((1920, 1080));
            let res_dims = match state.export_quality.as_str() {
                "720p" => "1280×720".to_string(),
                "Source" => format!("{src_w}×{src_h}"),
                _ => "1920×1080".to_string(),
            };
            ctrls.push(PanelControl {
                id: "dlg.q.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 20.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("settings.exportQuality.title", "Quality").to_string(),
                value_label: res_dims,
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 24.0;
            let qw = (iw - 12.0) / 3.0;
            for (i, &q) in ["720p", "1080p", "Source"].iter().enumerate() {
                ctrls.push(PanelControl {
                    id: format!("dlg.q.{q}"),
                    rect: RectF { x: ix + (i as f32) * (qw + 6.0), y, width: qw, height: 32.0 },
                    kind: PanelControlKind::PillButton,
                    label: q.into(),
                    value_label: String::new(),
                    active: state.export_quality == q,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::DialogSelectQuality(q),
                });
            }
            y += 42.0;

            ctrls.push(PanelControl {
                id: "dlg.fps.hdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 20.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("dialogs.export.frameRate", "Frame rate").to_string(),
                value_label: format!("{} fps", state.export_fps),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 24.0;
            for (i, &fps) in [24_u32, 30, 60].iter().enumerate() {
                ctrls.push(PanelControl {
                    id: format!("dlg.fps.{fps}"),
                    rect: RectF { x: ix + (i as f32) * (qw + 6.0), y, width: qw, height: 32.0 },
                    kind: PanelControlKind::PillButton,
                    label: format!("{fps} fps"),
                    value_label: String::new(),
                    active: state.export_fps == fps,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::DialogSelectFps(fps),
                });
            }
            y = panel.y + panel.height - 54.0;
            if state.export_running {
                ctrls.push(PanelControl {
                    id: "dlg.cancelExport".into(),
                    rect: RectF { x: ix, y, width: 136.0, height: 36.0 },
                    kind: PanelControlKind::PillButton,
                    label: "Cancel export".into(),
                    value_label: String::new(),
                    active: true,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::CancelExport,
                });
            } else {
                ctrls.push(PanelControl {
                    id: "dlg.cancel".into(),
                    rect: RectF { x: ix, y, width: 100.0, height: 36.0 },
                    kind: PanelControlKind::PillButton,
                    label: state.tr("common.actions.cancel", "Cancel").to_string(),
                    value_label: String::new(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::DialogCancel,
                });
                if state.export_last_output_path.is_some() {
                    ctrls.push(PanelControl {
                        id: "dlg.exportReveal".into(),
                        rect: RectF { x: ix + 108.0, y, width: 118.0, height: 36.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Show file".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::RevealExportFile,
                    });
                }
            }
            ctrls.push(PanelControl {
                id: "dlg.confirm".into(),
                rect: RectF { x: ix + iw - 154.0, y, width: 154.0, height: 36.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("editor.topbar.export", "Export").to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogConfirmExport,
            });
            DialogLayoutResult::simple(Some(panel), ctrls)
        }
        ActiveDialog::Settings => {
            let panel = RectF {
                x: (w - 580.0) * 0.5,
                y: (h - 520.0) * 0.5,
                width: 580.0,
                height: 520.0,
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
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            let mut y = panel.y + 54.0;
            let tw = (iw - 16.0) / 5.0;
            for (i, (tab, lbl)) in [
                (SettingsTab::Llm, "AI / LLM"),
                (SettingsTab::AudioStt, "Transcription"),
                (SettingsTab::TtsHeygen, "TTS & HeyGen"),
                (SettingsTab::Mcp, "MCP Server"),
                (SettingsTab::SafeStorageMigration, "Migration"),
            ]
            .iter()
            .enumerate()
            {
                ctrls.push(PanelControl {
                    id: format!("dlg.set.tab.{i}"),
                    rect: RectF { x: ix + (i as f32) * (tw + 4.0), y, width: tw, height: 28.0 },
                    kind: PanelControlKind::SegmentedTab,
                    label: (*lbl).into(),
                    value_label: String::new(),
                    active: state.settings_tab == *tab,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::DialogSettingsTab(*tab),
                });
            }
            y += 38.0;
            match state.settings_tab {
                SettingsTab::Llm => {
                    let vault = crate::vault::open_native_vault();
                    let pw = (iw - 10.0) / 3.0;
                    for (pi, &(pid, plabel)) in crate::settings_store::LLM_PROVIDER_SPECS.iter().enumerate() {
                        let col = pi % 3;
                        let row = pi / 3;
                        let env_keys = openscreen_core::ai::get_provider_definition(pid)
                            .map(|d| d.env_keys)
                            .unwrap_or(&[]);
                        let connected = openscreen_core::secrets::resolve_provider_api_key(
                            vault.as_ref(),
                            pid,
                            env_keys,
                        )
                        .ok()
                        .and_then(|(s, _)| s)
                        .is_some();
                        ctrls.push(PanelControl {
                            id: format!("dlg.set.llm.prov.{pi}"),
                            rect: RectF {
                                x: ix + (col as f32) * (pw + 5.0),
                                y: y + (row as f32) * 32.0,
                                width: pw,
                                height: 27.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: plabel.into(),
                            value_label: if connected { "Connected" } else { "API key" }.into(),
                            active: state.llm_provider_idx == pi,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SelectLlmProvider(pi),
                        });
                    }
                    y += 70.0;

                    ctrls.push(PanelControl {
                        id: "dlg.set.llmModel".into(),
                        rect: RectF { x: ix, y, width: iw - 94.0, height: 32.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Model".into(),
                        value_label: state.model_id.clone(),
                        active: state.focused_input == Some(InputFocusTarget::SettingsModel),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(InputFocusTarget::SettingsModel),
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.refreshModels".into(),
                        rect: RectF { x: ix + iw - 88.0, y, width: 88.0, height: 32.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Models ↻".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::RefreshLlmModels,
                    });
                    y += 36.0;
                    if !state.available_llm_models.is_empty() {
                        let mw3 = (iw - 12.0) / 3.0;
                        for (mi, mname) in state.available_llm_models.iter().take(3).enumerate() {
                            let short: String = mname.chars().take(20).collect();
                            ctrls.push(PanelControl {
                                id: format!("dlg.set.modelPick.{mi}"),
                                rect: RectF { x: ix + (mi as f32) * (mw3 + 6.0), y, width: mw3, height: 22.0 },
                                kind: PanelControlKind::PillButton,
                                label: short,
                                value_label: String::new(),
                                active: state.model_id == *mname,
                                slider_frac: 0.0,
                                swatch_colors: None,
                                visual: ControlVisual::Default,
                                action: InspectorControlAction::SelectLlmModel(mname.clone()),
                            });
                        }
                        y += 26.0;
                    }

                    ctrls.push(PanelControl {
                        id: "dlg.set.llmBaseUrl".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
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
                        action: InspectorControlAction::FocusSettingsField(InputFocusTarget::SettingsBaseUrl),
                    });
                    y += 38.0;

                    let key_preview = if state.settings_api_key_draft.is_empty() {
                        format!("{} (click & type/paste key)", state.settings_api_key_status)
                    } else {
                        let n = state.settings_api_key_draft.chars().count();
                        if n > 8 {
                            let head: String = state.settings_api_key_draft.chars().take(4).collect();
                            let tail: String = state.settings_api_key_draft.chars().skip(n - 4).collect();
                            format!("{head}...{tail} (unsaved)")
                        } else {
                            format!("{} (unsaved)", "*".repeat(n))
                        }
                    };
                    ctrls.push(PanelControl {
                        id: "dlg.set.apiKey".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::TextInput,
                        label: "API Key".into(),
                        value_label: key_preview,
                        active: state.focused_input == Some(InputFocusTarget::SettingsApiKey),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(InputFocusTarget::SettingsApiKey),
                    });
                    y += 38.0;

                    let bw = (iw - 12.0) / 3.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.saveKey".into(),
                        rect: RectF { x: ix, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state.tr_bi("common.actions.saveKey", "Save Key", "Enregistrer clé").into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SaveLlmApiKey,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.clearKey".into(),
                        rect: RectF { x: ix + bw + 6.0, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr_bi("common.actions.clear", "Clear Key", "Effacer clé").into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ClearLlmApiKey,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.testLlm".into(),
                        rect: RectF { x: ix + (bw + 6.0) * 2.0, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr_bi("editor.providerSettings.test", "Test Connection", "Tester connexion").into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::TestLlmConnection,
                    });
                    y += 38.0;

                    ctrls.push(PanelControl {
                        id: "dlg.set.edits".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: state.tr("editor.providerSettings.allowAgentEdits", "Allow agent edits (MCP)").to_string(),
                        value_label: if state.allow_agent_edits { "On" } else { "Off" }.into(),
                        active: state.allow_agent_edits,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::DialogToggleAgentEdits,
                    });
                    y += 38.0;
                    ctrls.push(PanelControl {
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
                }
                SettingsTab::AudioStt => {
                    ctrls.push(PanelControl {
                        id: "dlg.set.whisper".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::PillButton,
                        label: format!("Whisper STT Model: {}", WHISPER_MODELS[state.whisper_model_idx]),
                        value_label: "Switch".into(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CycleWhisperModel,
                    });
                    y += 38.0;
                    let lw = (iw - 30.0) / 7.0;
                    for (li, &lang) in crate::settings_store::STT_LANGUAGE_CODES.iter().enumerate() {
                        ctrls.push(PanelControl {
                            id: format!("dlg.set.stt.lang.{lang}"),
                            rect: RectF {
                                x: ix + (li as f32) * (lw + 5.0),
                                y,
                                width: lw,
                                height: 26.0,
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
                    y += 34.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.autotranscribe".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: "Auto-transcribe on import".into(),
                        value_label: if state.auto_transcribe_import { "On" } else { "Off" }.into(),
                        active: state.auto_transcribe_import,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleAutoTranscribe,
                    });
                    y += 38.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.voiceEnhance".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: "Studio AI Voice Enhance (RNNoise / Loudness)".into(),
                        value_label: if state.voice_enhance_enabled { "On" } else { "Off" }.into(),
                        active: state.voice_enhance_enabled,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleVoiceEnhance,
                    });
                    y += 40.0;
                    let bw = (iw - 8.0) * 0.5;
                    ctrls.push(PanelControl {
                        id: "dlg.set.stt.probe".into(),
                        rect: RectF { x: ix, y, width: bw, height: 32.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr_bi("stt.checkRuntime", "Check Whisper Runtime", "Vérifier Whisper").into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ProbeSttRuntime,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.stt.run".into(),
                        rect: RectF { x: ix + bw + 8.0, y, width: bw, height: 32.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state.tr_bi("stt.transcribeNow", "Transcribe Active Clip", "Transcrire le clip").into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::TranscribeActiveClip,
                    });
                    y += 40.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.sttStatus".into(),
                        rect: RectF { x: ix, y, width: iw, height: 22.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: format!("STT: {}", state.stt_status),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                }
                SettingsTab::TtsHeygen => {
                    ctrls.push(PanelControl {
                        id: "dlg.set.tts.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 18.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "Transcript Voice & HeyGen Providers".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 22.0;
                    let pw = (iw - 12.0) / 3.0;
                    for (pi, &pname) in TTS_PROVIDERS.iter().enumerate() {
                        let col = pi % 3;
                        let row = pi / 3;
                        ctrls.push(PanelControl {
                            id: format!("dlg.set.tts.prov.{pi}"),
                            rect: RectF {
                                x: ix + (col as f32) * (pw + 6.0),
                                y: y + (row as f32) * 32.0,
                                width: pw,
                                height: 27.0,
                            },
                            kind: PanelControlKind::PillButton,
                            label: pname.into(),
                            value_label: String::new(),
                            active: state.tts_provider_idx == pi,
                            slider_frac: 0.0,
                            swatch_colors: None,
                            visual: ControlVisual::Default,
                            action: InspectorControlAction::SelectTtsProvider(pi),
                        });
                    }
                    y += 70.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.tts.voice".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Voice / Avatar ID".into(),
                        value_label: state.tts_voice.clone(),
                        active: state.focused_input == Some(InputFocusTarget::SettingsTtsVoice),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(InputFocusTarget::SettingsTtsVoice),
                    });
                    y += 38.0;
                    let tts_preview = if state.settings_tts_key_draft.is_empty() {
                        format!("{} (click & type/paste key)", state.settings_tts_key_status)
                    } else {
                        let n = state.settings_tts_key_draft.chars().count();
                        if n > 8 {
                            let head: String = state.settings_tts_key_draft.chars().take(4).collect();
                            let tail: String = state.settings_tts_key_draft.chars().skip(n - 4).collect();
                            format!("{head}...{tail} (unsaved)")
                        } else {
                            format!("{} (unsaved)", "*".repeat(n))
                        }
                    };
                    ctrls.push(PanelControl {
                        id: "dlg.set.tts.key".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Provider API Key".into(),
                        value_label: tts_preview,
                        active: state.focused_input == Some(InputFocusTarget::SettingsTtsApiKey),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(InputFocusTarget::SettingsTtsApiKey),
                    });
                    y += 38.0;
                    let bw = (iw - 12.0) / 3.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.tts.saveKey".into(),
                        rect: RectF { x: ix, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::ActionButton,
                        label: state.tr_bi("common.actions.saveKey", "Save Key", "Enregistrer clé").into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::SaveTtsApiKey,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.tts.clearKey".into(),
                        rect: RectF { x: ix + bw + 6.0, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr_bi("common.actions.clear", "Clear Key", "Effacer clé").into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ClearTtsApiKey,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.tts.test".into(),
                        rect: RectF { x: ix + (bw + 6.0) * 2.0, y, width: bw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: state.tr_bi("tts.testVoice", "Test Voiceover", "Tester voix off").into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::TestTtsVoice,
                    });
                    y += 38.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.muteOrig".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: state.tr("settings.audio.muteRecording", "Mute original recording").to_string(),
                        value_label: if state.mute_recording { "On" } else { "Off" }.into(),
                        active: state.mute_recording,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleMuteRecording,
                    });
                    y += 38.0;
                    if !state.settings_status_line.is_empty() {
                        ctrls.push(PanelControl {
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
                    }
                }
                SettingsTab::Mcp => {
                    let st = &state.mcp_status;
                    let badge = if st.running {
                        format!("Running on {}", st.url)
                    } else if let Some(err) = &st.error {
                        format!("Error: {err}")
                    } else {
                        "Stopped (off)".into()
                    };
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 20.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.tr("settings.mcp.title", "Local MCP HTTP Server").to_string(),
                        value_label: if st.running { "Running" } else if st.error.is_some() { "Error" } else { "Off" }.into(),
                        active: st.running,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 24.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.enable".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: "Enable local MCP server".into(),
                        value_label: if st.enabled { "On" } else { "Off" }.into(),
                        active: st.enabled,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleMcpServer,
                    });
                    y += 38.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.edits".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::ToggleRow,
                        label: "Allow MCP project edits".into(),
                        value_label: if st.allow_edits { "Allowed" } else { "Read-only" }.into(),
                        active: st.allow_edits,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleMcpAllowEdits,
                    });
                    y += 38.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.port".into(),
                        rect: RectF { x: ix, y, width: iw - 94.0, height: 32.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Port".into(),
                        value_label: state.mcp_port_draft.clone(),
                        active: state.focused_input == Some(InputFocusTarget::McpPortInput),
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::FocusSettingsField(InputFocusTarget::McpPortInput),
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.portApply".into(),
                        rect: RectF { x: ix + iw - 88.0, y, width: 88.0, height: 32.0 },
                        kind: PanelControlKind::ActionButton,
                        label: "Apply".into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ApplyMcpPort,
                    });
                    y += 38.0;
                    let tok_disp = if state.mcp_show_token && !st.token.is_empty() {
                        st.token.clone()
                    } else {
                        crate::mcp_runtime::mask_token(&st.token).to_owned()
                    };
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.tok".into(),
                        rect: RectF { x: ix, y, width: iw - 196.0, height: 30.0 },
                        kind: PanelControlKind::TextInput,
                        label: "Token".into(),
                        value_label: tok_disp,
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ToggleMcpShowToken,
                    });
                    for (bi, (bid, blbl, act)) in [
                        ("show", if state.mcp_show_token { "Hide" } else { "Show" }, InspectorControlAction::ToggleMcpShowToken),
                        ("copy", "Copy", InspectorControlAction::CopyMcpToken),
                        ("regen", "Regen", InspectorControlAction::RegenerateMcpToken),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        ctrls.push(PanelControl {
                            id: format!("dlg.set.mcp.tok.{bid}"),
                            rect: RectF { x: ix + iw - 190.0 + (bi as f32) * 64.0, y, width: 60.0, height: 30.0 },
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
                    y += 36.0;
                    let hw = (iw - 8.0) * 0.5;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.copyClaude".into(),
                        rect: RectF { x: ix, y, width: hw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Copy Claude Code cmd".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CopyMcpClaudeCmd,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.copyCodex".into(),
                        rect: RectF { x: ix + hw + 8.0, y, width: hw, height: 30.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Copy Codex CLI cmd".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::CopyMcpCodexCmd,
                    });
                    y += 36.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mcp.status".into(),
                        rect: RectF { x: ix, y, width: iw, height: 22.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: badge,
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                }
                SettingsTab::SafeStorageMigration => {
                    ctrls.push(PanelControl {
                        id: "dlg.set.mig.hdr".into(),
                        rect: RectF { x: ix, y, width: iw, height: 20.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: "Electron safeStorage -> Windows DPAPI Vault".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                    y += 28.0;
                    let bw = (iw - 8.0) * 0.5;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mig.dry".into(),
                        rect: RectF { x: ix, y, width: bw, height: 32.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Scan Electron Store (Dry Run)".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::RunMigrationDryRun,
                    });
                    ctrls.push(PanelControl {
                        id: "dlg.set.mig.apply".into(),
                        rect: RectF { x: ix + bw + 8.0, y, width: bw, height: 32.0 },
                        kind: PanelControlKind::ActionButton,
                        label: "Migrate Keys to Native Vault".into(),
                        value_label: String::new(),
                        active: true,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::RunMigrationApply,
                    });
                    y += 42.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mig.vault".into(),
                        rect: RectF { x: ix, y, width: iw, height: 32.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Verify Windows Credential Manager Vault".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::VerifyNativeVault,
                    });
                    y += 40.0;
                    ctrls.push(PanelControl {
                        id: "dlg.set.mig.status".into(),
                        rect: RectF { x: ix, y, width: iw, height: 22.0 },
                        kind: PanelControlKind::SectionHeader,
                        label: state.migration_status.clone(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::None,
                    });
                }
            }
            let close_y = panel.y + panel.height - 48.0;
            ctrls.push(PanelControl {
                id: "dlg.set.mcpQuickStatus".into(),
                rect: RectF { x: ix, y: close_y, width: iw - 134.0, height: 34.0 },
                kind: PanelControlKind::SectionHeader,
                label: if state.mcp_status.running {
                    format!("MCP: {}", state.mcp_status.url)
                } else {
                    "MCP server off".into()
                },
                value_label: if state.mcp_status.allow_edits {
                    "Edits On".into()
                } else {
                    "Read-only".into()
                },
                active: state.mcp_status.running,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            ctrls.push(PanelControl {
                id: "dlg.set.close".into(),
                rect: RectF { x: ix + iw - 120.0, y: close_y, width: 120.0, height: 34.0 },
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
        ActiveDialog::EditClip => {
            let panel_w = (w - 40.0).clamp(520.0, 720.0);
            let panel_h = (h - 32.0).clamp(510.0, 620.0);
            let panel = RectF {
                x: (w - panel_w) * 0.5,
                y: (h - panel_h) * 0.5,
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
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            let mut y = panel.y + 46.0;

            if state.doc.timeline.clips.len() > 1 {
                let n = state.doc.timeline.clips.len().min(5);
                let cw = (iw - ((n as f32 - 1.0) * 6.0)) / (n as f32);
                for (ci, clip) in state.doc.timeline.clips.iter().take(5).enumerate() {
                    let selected = state.editing_clip_id.as_deref() == Some(clip.id.as_str());
                    ctrls.push(PanelControl {
                        id: format!("dlg.clip.pick.{ci}"),
                        rect: RectF {
                            x: ix + (ci as f32) * (cw + 6.0),
                            y,
                            width: cw,
                            height: 26.0,
                        },
                        kind: PanelControlKind::PillButton,
                        label: format!("Clip {}", ci + 1),
                        value_label: String::new(),
                        active: selected,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::EditClipSelectClip(clip.id.clone()),
                    });
                }
                y += 32.0;
            }

            // Visual Clip Preview Frame (`previewBoxStyle` in Modals.tsx)
            let avail_preview_h = (panel.y + panel.height - 256.0 - y).clamp(120.0, 224.0);
            let raw_vw = state.edit_clip_video_w.max(1) as f32;
            let raw_vh = state.edit_clip_video_h.max(1) as f32;
            let eff_aspect = if state.edit_clip_rotation_deg == 90 || state.edit_clip_rotation_deg == 270 {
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
                x: ix + (iw - pv_w) * 0.5,
                y: y + (avail_preview_h - pv_h) * 0.5,
                width: pv_w,
                height: pv_h,
            };
            let crop_rect = RectF {
                x: preview_rect.x + state.edit_clip_crop_x * preview_rect.width,
                y: preview_rect.y + state.edit_clip_crop_y * preview_rect.height,
                width: (state.edit_clip_crop_w * preview_rect.width).max(16.0),
                height: (state.edit_clip_crop_h * preview_rect.height).max(16.0),
            };
            y += avail_preview_h + 10.0;

            let orig = state.edit_clip_orig_dur_sec.max(0.5);
            let start = state.edit_clip_source_start_sec;
            let end = state.edit_clip_source_end_sec;
            let final_dur = (end - start).max(0.0);
            ctrls.push(PanelControl {
                id: "dlg.clip.summary".into(),
                rect: RectF { x: ix, y, width: iw, height: 20.0 },
                kind: PanelControlKind::SectionHeader,
                label: format!(
                    "{} {} · {} {}–{}",
                    state.tr_bi("editor.editClipDialog.original", "Original", "Original"),
                    format_timecode(orig),
                    state.tr_bi("editor.editClipDialog.trimRange", "Trim", "Coupe"),
                    format_timecode(start),
                    format_timecode(end),
                ),
                value_label: format!(
                    "{} {}",
                    state.tr_bi("editor.editClipDialog.final", "Final", "Final"),
                    format_timecode(final_dur),
                ),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 24.0;

            // Interactive Visual Trim Track (`styles.editClipTrack` in Modals.tsx)
            let trim_track_rect = RectF { x: ix, y, width: iw, height: 38.0 };
            y += 46.0;

            // Crop Ratio + Rotation pills row
            let left_w = iw * 0.66;
            let right_w = iw - left_w - 12.0;
            let ratios: &[(&str, Option<f32>)] = &[
                ("Free", None),
                ("16:9", Some(16.0 / 9.0)),
                ("16:10", Some(16.0 / 10.0)),
                ("4:3", Some(4.0 / 3.0)),
                ("3:4", Some(3.0 / 4.0)),
                ("1:1", Some(1.0)),
                ("9:16", Some(9.0 / 16.0)),
                ("21:9", Some(21.0 / 9.0)),
            ];
            let r_btn_w = (left_w - ((ratios.len() as f32 - 1.0) * 3.0)) / (ratios.len() as f32);
            for (ri, &(lbl, ratio_opt)) in ratios.iter().enumerate() {
                let is_active = match (state.edit_clip_crop_ratio, ratio_opt) {
                    (None, None) => true,
                    (Some(a), Some(b)) => (a - b).abs() < 0.02,
                    _ => false,
                };
                ctrls.push(PanelControl {
                    id: format!("dlg.clip.ratio.{ri}"),
                    rect: RectF {
                        x: ix + (ri as f32) * (r_btn_w + 3.0),
                        y,
                        width: r_btn_w,
                        height: 28.0,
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

            let rot_x = ix + left_w + 12.0;
            let rot_btn_w = (right_w - 12.0) / 4.0;
            for (ri, &deg) in [0_u16, 90, 180, 270].iter().enumerate() {
                ctrls.push(PanelControl {
                    id: format!("dlg.clip.rot.{deg}"),
                    rect: RectF {
                        x: rot_x + (ri as f32) * (rot_btn_w + 4.0),
                        y,
                        width: rot_btn_w,
                        height: 28.0,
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
            y += 34.0;

            // Live 4 aligned numeric boxes (`X (px)`, `Y (px)`, `Width (px)`, `Height (px)`)
            let px_x = (state.edit_clip_crop_x * raw_vw).round() as i32;
            let px_y = (state.edit_clip_crop_y * raw_vh).round() as i32;
            let px_w = (state.edit_clip_crop_w * raw_vw).round().max(1.0) as i32;
            let px_h = (state.edit_clip_crop_h * raw_vh).round().max(1.0) as i32;
            let nw = (iw - 24.0) / 4.0;
            for (ni, (cid, lbl, val)) in [
                ("dlg.clip.x", "X (px)", format!("{px_x}")),
                ("dlg.clip.y", "Y (px)", format!("{px_y}")),
                ("dlg.clip.w", "Width (px)", format!("{px_w}")),
                ("dlg.clip.h", "Height (px)", format!("{px_h}")),
            ]
            .iter()
            .enumerate()
            {
                ctrls.push(PanelControl {
                    id: (*cid).into(),
                    rect: RectF {
                        x: ix + (ni as f32) * (nw + 8.0),
                        y,
                        width: nw,
                        height: 30.0,
                    },
                    kind: PanelControlKind::TextInput,
                    label: (*lbl).into(),
                    value_label: val.clone(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
            }

            let fy = panel.y + panel.height - 48.0;
            let fw = (iw - 24.0) / 4.0;
            ctrls.push(PanelControl {
                id: "dlg.clip.split".into(),
                rect: RectF { x: ix, y: fy, width: fw, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr_bi("timeline.toolbar.split", "Split", "Diviser").into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::EditClipSplitAtPlayhead,
            });
            ctrls.push(PanelControl {
                id: "dlg.clip.reset".into(),
                rect: RectF { x: ix + fw + 8.0, y: fy, width: fw, height: 34.0 },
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
                rect: RectF { x: ix + (fw + 8.0) * 2.0, y: fy, width: fw, height: 34.0 },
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
                rect: RectF { x: ix + (fw + 8.0) * 3.0, y: fy, width: fw, height: 34.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr_bi("common.actions.apply", "Apply", "Appliquer").into(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::EditClipApply,
            });
            DialogLayoutResult {
                panel: Some(panel),
                controls: ctrls,
                preview_rect: Some(preview_rect),
                crop_rect: Some(crop_rect),
                trim_track_rect: Some(trim_track_rect),
            }
        }
        ActiveDialog::ManageRecordings => {
            let panel = RectF {
                x: (w - 640.0) * 0.5,
                y: (h - 500.0) * 0.5,
                width: 640.0,
                height: 500.0,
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
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            let mut y = panel.y + 46.0;
            let dir_str = state.effective_recordings_dir().display().to_string();
            let short_dir: String = dir_str
                .chars()
                .rev()
                .take(40)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            ctrls.push(PanelControl {
                id: "dlg.mr.dir".into(),
                rect: RectF { x: ix, y, width: iw - 230.0, height: 28.0 },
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
                    rect: RectF { x: bx0 + (bi as f32) * 76.0, y, width: 70.0, height: 28.0 },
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
            y += 38.0;
            if state.recordings_entries.is_empty() {
                ctrls.push(PanelControl {
                    id: "dlg.mr.empty".into(),
                    rect: RectF { x: ix, y: y + 18.0, width: iw, height: 34.0 },
                    kind: PanelControlKind::PillButton,
                    label: state
                        .tr_bi(
                            "editor.recordingsDialog.empty",
                            "No recordings or projects found in folder",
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
            } else {
                for (ri, entry) in state.recordings_entries.iter().take(8).enumerate() {
                    let size_lbl = crate::recordings_store::format_bytes_human(entry.size_bytes);
                    let row_w = iw - 208.0;
                    ctrls.push(PanelControl {
                        id: format!("dlg.mr.item.{ri}"),
                        rect: RectF { x: ix, y, width: row_w, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: entry.name.clone(),
                        value_label: size_lbl,
                        active: entry.is_project,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ManageRecOpen(entry.path.clone()),
                    });
                    ctrls.push(PanelControl {
                        id: format!("dlg.mr.open.{ri}"),
                        rect: RectF { x: ix + row_w + 6.0, y, width: 62.0, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Open".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ManageRecOpen(entry.path.clone()),
                    });
                    ctrls.push(PanelControl {
                        id: format!("dlg.mr.rev.{ri}"),
                        rect: RectF { x: ix + row_w + 74.0, y, width: 62.0, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Reveal".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ManageRecReveal(entry.path.clone()),
                    });
                    ctrls.push(PanelControl {
                        id: format!("dlg.mr.del.{ri}"),
                        rect: RectF { x: ix + row_w + 142.0, y, width: 64.0, height: 34.0 },
                        kind: PanelControlKind::PillButton,
                        label: "Trash".into(),
                        value_label: String::new(),
                        active: false,
                        slider_frac: 0.0,
                        swatch_colors: None,
                        visual: ControlVisual::Default,
                        action: InspectorControlAction::ManageRecDelete(entry.path.clone()),
                    });
                    y += 40.0;
                }
            }
            let fy = panel.y + panel.height - 48.0;
            ctrls.push(PanelControl {
                id: "dlg.mr.reset".into(),
                rect: RectF { x: ix, y: fy, width: 156.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: "Reset folder".into(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::RecResetFolder,
            });
            ctrls.push(PanelControl {
                id: "dlg.mr.close".into(),
                rect: RectF { x: ix + iw - 108.0, y: fy, width: 108.0, height: 32.0 },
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
        ActiveDialog::Shortcuts => {
            let panel_h = (h - 40.0).clamp(520.0, 620.0);
            let panel = RectF {
                x: (w - 520.0) * 0.5,
                y: (h - panel_h) * 0.5,
                width: 520.0,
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
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            let mut y = panel.y + 46.0;
            ctrls.push(PanelControl {
                id: "dlg.sc.cfgHdr".into(),
                rect: RectF { x: ix, y, width: iw, height: 18.0 },
                kind: PanelControlKind::SectionHeader,
                label: state.tr("shortcuts.configurable", "Configurable (click row to rebind)").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            y += 22.0;
            for (i, &sc_act) in crate::shortcuts_store::ShortcutActionId::all().iter().enumerate() {
                let capturing = state.capturing_shortcut == Some(sc_act);
                let keycap = if capturing {
                    "Press key...".to_owned()
                } else {
                    state.shortcuts.binding_for(sc_act).format_keycap()
                };
                ctrls.push(PanelControl {
                    id: format!("dlg.sc.{i}"),
                    rect: RectF { x: ix, y, width: iw, height: 26.0 },
                    kind: PanelControlKind::KeycapRow,
                    label: sc_act.label().into(),
                    value_label: keycap,
                    active: capturing,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::ShortcutBeginCapture(sc_act),
                });
                y += 28.0;
            }
            y += 4.0;
            ctrls.push(PanelControl {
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
            y += 22.0;
            for (i, (desc, k)) in [("Undo", "Ctrl + Z"), ("Redo", "Ctrl + Y")].iter().enumerate() {
                ctrls.push(PanelControl {
                    id: format!("dlg.sc.fix.{i}"),
                    rect: RectF { x: ix, y, width: iw, height: 26.0 },
                    kind: PanelControlKind::KeycapRow,
                    label: (*desc).into(),
                    value_label: (*k).into(),
                    active: false,
                    slider_frac: 0.0,
                    swatch_colors: None,
                    visual: ControlVisual::Default,
                    action: InspectorControlAction::None,
                });
                y += 28.0;
            }
            let fy = panel.y + panel.height - 48.0;
            ctrls.push(PanelControl {
                id: "dlg.sc.reset".into(),
                rect: RectF { x: ix, y: fy, width: 152.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("shortcuts.reset", "Reset to defaults").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::ShortcutsResetDefaults,
            });
            ctrls.push(PanelControl {
                id: "dlg.sc.cancel".into(),
                rect: RectF { x: ix + iw - 196.0, y: fy, width: 92.0, height: 32.0 },
                kind: PanelControlKind::PillButton,
                label: state.tr("common.actions.cancel", "Cancel").to_string(),
                value_label: String::new(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            ctrls.push(PanelControl {
                id: "dlg.sc.save".into(),
                rect: RectF { x: ix + iw - 96.0, y: fy, width: 96.0, height: 32.0 },
                kind: PanelControlKind::ActionButton,
                label: state.tr("common.actions.save", "Save").to_string(),
                value_label: String::new(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            DialogLayoutResult::simple(Some(panel), ctrls)
        }
        ActiveDialog::About => {
            let panel = RectF {
                x: (w - 420.0) * 0.5,
                y: (h - 240.0) * 0.5,
                width: 420.0,
                height: 240.0,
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
                visual: ControlVisual::Default,
                action: InspectorControlAction::DialogCancel,
            });
            ctrls.push(PanelControl {
                id: "dlg.about.desc".into(),
                rect: RectF { x: ix, y: panel.y + 64.0, width: iw, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: "Win32 + D3D11 + DirectComposition + Rust".into(),
                value_label: "2.5.0".into(),
                active: true,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            ctrls.push(PanelControl {
                id: "dlg.about.mcp".into(),
                rect: RectF { x: ix, y: panel.y + 108.0, width: iw, height: 34.0 },
                kind: PanelControlKind::PillButton,
                label: "Zero-Copy GPU Preview & MCP Server Ready".into(),
                value_label: "wgc-capture".into(),
                active: false,
                slider_frac: 0.0,
                swatch_colors: None,
                visual: ControlVisual::Default,
                action: InspectorControlAction::None,
            });
            ctrls.push(PanelControl {
                id: "dlg.about.close".into(),
                rect: RectF { x: ix + iw - 120.0, y: panel.y + panel.height - 52.0, width: 120.0, height: 34.0 },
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
    }
}

