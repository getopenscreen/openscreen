//! Pure-Rust editor & HUD UI layout, hit-testing, UIA accessibility tree, and IME composition state.

use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use openscreen_core::ai::{run_agent_loop, AgentLoopConfig, AgentTransport, ChatMessage};
use openscreen_core::audio_live::{edited_timeline_duration_sec, resolve_audio_mix, AudioMixerPlan};
use openscreen_core::commands::{CommandHistory, CommandOutcome, DocumentCommand};
use openscreen_core::document::AxcutDocument;
use openscreen_core::export::{build_export_plan, ExportConfig, ExportFormat, ExportPlan, ExportQuality};
use openscreen_core::stt::{
    normalize_whisper_inference, parse_backend, SttTiming, SttTranscribeResponse, SttTransport,
};
use openscreen_core::surface::{
    compute_preview_viewport, hit_test_overlays, project_overlays_at_time, OverlayHitBox,
    ViewportRect,
};

use crate::theme::{is_rtl_locale, ThemeMode, ThemeTokens};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RectF {
    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.width && py >= self.y && py <= self.y + self.height
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelinePillRect {
    pub id: String,
    pub kind: TimelinePillKind,
    pub label: String,
    pub rect: RectF,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TimelinePillKind {
    Clip,
    Zoom,
    Trim,
    Annotation,
    Speed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EditorWorkspaceMode {
    Media,
    #[default]
    Edit,
    Rec,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InspectorFacet {
    #[default]
    Clip,
    Zoom,
    Trim,
    Annotation,
    Audio,
    Effects,
}

pub const ALL_INSPECTOR_FACETS: [InspectorFacet; 6] = [
    InspectorFacet::Clip,
    InspectorFacet::Zoom,
    InspectorFacet::Trim,
    InspectorFacet::Annotation,
    InspectorFacet::Audio,
    InspectorFacet::Effects,
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SettingsTab {
    #[default]
    Llm,
    AudioStt,
    TtsHeygen,
    SafeStorageMigration,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActiveDialog {
    #[default]
    None,
    Export,
    Settings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorLayout {
    pub width: f32,
    pub height: f32,
    pub rtl: bool,
    pub titlebar: RectF,
    pub mode_media_btn: RectF,
    pub mode_edit_btn: RectF,
    pub mode_rec_btn: RectF,
    pub theme_btn: RectF,
    pub locale_btn: RectF,
    pub settings_btn: RectF,
    pub export_btn: RectF,
    pub rail: RectF,
    pub stage: RectF,
    pub viewport: ViewportRect,
    pub inspector: RectF,
    pub inspector_facet_btns: Vec<(InspectorFacet, RectF)>,
    pub transcript_rect: RectF,
    pub chat_rect: RectF,
    pub chat_send_btn: RectF,
    pub timeline_dock: RectF,
    pub transport_play_btn: RectF,
    pub transport_mute_btn: RectF,
    pub scrub_track: RectF,
    pub playhead_x: f32,
    pub pills: Vec<TimelinePillRect>,
    pub overlays: Vec<OverlayHitBox>,
    pub dialog_panel: Option<RectF>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HudPilotState {
    pub visible: bool,
    pub recording: bool,
    pub content_protection_enabled: bool,
    pub mic_enabled: bool,
    pub system_audio_enabled: bool,
    pub camera_enabled: bool,
    pub bounds: RectF,
    pub record_btn: RectF,
    pub studio_btn: RectF,
}

impl HudPilotState {
    pub fn bottom_centered(screen_w: f32, screen_h: f32, content_protection_enabled: bool) -> Self {
        let bar_w = 460.0_f32;
        let bar_h = 52.0_f32;
        let x = ((screen_w - bar_w) * 0.5).max(0.0);
        let y = (screen_h - bar_h - 24.0).max(0.0);
        Self {
            visible: true,
            recording: false,
            content_protection_enabled,
            mic_enabled: true,
            system_audio_enabled: true,
            camera_enabled: false,
            bounds: RectF {
                x,
                y,
                width: bar_w,
                height: bar_h,
            },
            record_btn: RectF {
                x: x + 220.0,
                y: y + 8.0,
                width: 36.0,
                height: 36.0,
            },
            studio_btn: RectF {
                x: x + 268.0,
                y: y + 10.0,
                width: 84.0,
                height: 32.0,
            },
        }
    }

    /// Click-through HUD rule: only points over interactive controls lift `WS_EX_TRANSPARENT`.
    pub fn hit_test_interactive(&self, px: f32, py: f32) -> bool {
        self.visible && (self.record_btn.contains(px, py) || self.studio_btn.contains(px, py))
    }
}

pub struct EditorPilotState {
    pub doc: AxcutDocument,
    pub history: CommandHistory,
    pub theme: ThemeMode,
    pub locale: String,
    pub mode: EditorWorkspaceMode,
    pub facet: InspectorFacet,
    pub dialog: ActiveDialog,
    pub settings_tab: SettingsTab,
    pub timeline_sec: f64,
    pub playing: bool,
    pub mute_recording: bool,
    pub selected_id: Option<String>,
    pub provider_id: String,
    pub model_id: String,
    pub allow_agent_edits: bool,
    pub chat_history: Vec<ChatMessage>,
    pub chat_messages: Vec<String>,
    pub export_format: String,
    pub export_fps: u32,
    pub ime: ImeCompositionState,
}

impl EditorPilotState {
    pub fn new(doc: AxcutDocument, theme: ThemeMode, locale: impl Into<String>) -> Self {
        Self {
            doc,
            history: CommandHistory::default(),
            theme,
            locale: locale.into(),
            mode: EditorWorkspaceMode::Edit,
            facet: InspectorFacet::Clip,
            dialog: ActiveDialog::None,
            settings_tab: SettingsTab::Llm,
            timeline_sec: 0.0,
            playing: false,
            mute_recording: false,
            selected_id: None,
            provider_id: "openai".into(),
            model_id: "gpt-4o".into(),
            allow_agent_edits: true,
            chat_history: Vec::new(),
            chat_messages: vec!["Assistant ready (openscreen-core AI + DirectWrite).".into()],
            export_format: "mp4".into(),
            export_fps: 60,
            ime: ImeCompositionState::default(),
        }
    }

    pub fn tokens(&self) -> ThemeTokens {
        ThemeTokens::for_mode(self.theme)
    }

    pub fn audio_plan(&self) -> AudioMixerPlan {
        resolve_audio_mix(&self.doc, self.timeline_sec, self.mute_recording)
    }

    pub fn apply_command(&mut self, cmd: DocumentCommand) -> Result<CommandOutcome> {
        self.history.apply(&mut self.doc, cmd)
    }

    pub fn undo(&mut self) -> Option<String> {
        self.history.undo(&mut self.doc)
    }

    pub fn redo(&mut self) -> Option<String> {
        self.history.redo(&mut self.doc)
    }

    /// Execute one chat/agent turn over any [`AgentTransport`] (`HttpsSseTransport` or mock),
    /// updating `doc`, `chat_history`, and `chat_messages`.
    pub fn trigger_chat_turn(
        &mut self,
        prompt: &str,
        transport: &mut dyn AgentTransport,
    ) -> Result<String> {
        self.chat_messages.push(format!("User: {prompt}"));
        let cfg = AgentLoopConfig {
            provider_id: self.provider_id.clone(),
            model: self.model_id.clone(),
            allow_agent_edits: self.allow_agent_edits,
            reasoning_effort: None,
            max_turns: 8,
        };
        let res = run_agent_loop(&self.doc, &self.chat_history, prompt, &cfg, transport)?;
        if res.mutated {
            self.doc = res.after;
        }
        self.chat_history = res.final_history;
        let reply = res.answer;
        self.chat_messages.push(format!("Assistant: {reply}"));
        Ok(reply)
    }

    /// Build the active FFmpeg export plan for the `ExportDialog` state.
    pub fn build_current_export_plan(&self, output_path: PathBuf) -> Result<ExportPlan> {
        let format = match self.export_format.to_ascii_lowercase().as_str() {
            "gif" => ExportFormat::Gif,
            "mov" => ExportFormat::Mov,
            _ => ExportFormat::Mp4,
        };
        build_export_plan(
            &self.doc,
            &ExportConfig {
                width: 1920,
                height: 1080,
                fps: self.export_fps.max(1) as f64,
                format,
                quality: ExportQuality::High,
                output_path,
                mute_recording: self.mute_recording,
                ffmpeg_binary: None,
            },
        )
    }

    /// Transcribe an audio/WAV file via [`SttTransport`] (`TcpWhisperTransport`) and align with VAD.
    pub fn transcribe_via_stt(
        &self,
        wav_path: PathBuf,
        wav_bytes: &[u8],
        language: Option<&str>,
        transport: &dyn SttTransport,
    ) -> Result<SttTranscribeResponse> {
        let fname = wav_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("audio.wav");
        let raw = transport.infer(
            wav_bytes,
            fname,
            language,
            self.doc.project.vocabulary.as_deref(),
        )?;
        Ok(normalize_whisper_inference(
            wav_path,
            parse_backend(None),
            raw,
            None,
            self.doc.assets.first().and_then(|a| a.duration_sec),
            SttTiming::default(),
        ))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum UiControlHit {
    SetMode(EditorWorkspaceMode),
    ToggleTheme,
    CycleLocale,
    OpenDialog(ActiveDialog),
    SelectFacet(InspectorFacet),
    SendChat,
    PlayPause,
    MuteToggle,
    ScrubToSec(f64),
    TimelinePill { id: String, kind: TimelinePillKind },
    Overlay(String),
}

pub fn compute_editor_layout(state: &EditorPilotState, width: f32, height: f32) -> EditorLayout {
    let tokens = state.tokens();
    let w = width.max(640.0);
    let h = height.max(480.0);
    let rtl = is_rtl_locale(&state.locale);

    let titlebar = RectF {
        x: 0.0,
        y: 0.0,
        width: w,
        height: tokens.titlebar_h,
    };
    let mode_media_btn = RectF { x: 12.0, y: 5.0, width: 62.0, height: 24.0 };
    let mode_edit_btn = RectF { x: 80.0, y: 5.0, width: 56.0, height: 24.0 };
    let mode_rec_btn = RectF { x: 142.0, y: 5.0, width: 54.0, height: 24.0 };

    let export_btn = RectF { x: w - 82.0, y: 5.0, width: 70.0, height: 24.0 };
    let settings_btn = RectF { x: w - 160.0, y: 5.0, width: 72.0, height: 24.0 };
    let locale_btn = RectF { x: w - 222.0, y: 5.0, width: 56.0, height: 24.0 };
    let theme_btn = RectF { x: w - 284.0, y: 5.0, width: 56.0, height: 24.0 };

    let body_top = tokens.titlebar_h;
    let body_h = (h - tokens.titlebar_h - tokens.bottom_h).max(160.0);

    let (rail, stage, inspector) = if rtl {
        let inspector = RectF {
            x: 0.0,
            y: body_top,
            width: tokens.inspector_w,
            height: body_h,
        };
        let rail = RectF {
            x: w - tokens.rail_w,
            y: body_top,
            width: tokens.rail_w,
            height: body_h,
        };
        let stage = RectF {
            x: tokens.inspector_w,
            y: body_top,
            width: (w - tokens.inspector_w - tokens.rail_w).max(160.0),
            height: body_h,
        };
        (rail, stage, inspector)
    } else {
        let rail = RectF {
            x: 0.0,
            y: body_top,
            width: tokens.rail_w,
            height: body_h,
        };
        let inspector = RectF {
            x: w - tokens.inspector_w,
            y: body_top,
            width: tokens.inspector_w,
            height: body_h,
        };
        let stage = RectF {
            x: tokens.rail_w,
            y: body_top,
            width: (w - tokens.rail_w - tokens.inspector_w).max(160.0),
            height: body_h,
        };
        (rail, stage, inspector)
    };

    let rel_vp = compute_preview_viewport(stage.width, stage.height, 1920.0, 1080.0, 16.0);
    let viewport = ViewportRect {
        x: stage.x + rel_vp.x,
        y: stage.y + rel_vp.y,
        width: rel_vp.width,
        height: rel_vp.height,
        scale: rel_vp.scale,
    };
    let overlays = project_overlays_at_time(&state.doc, state.timeline_sec, viewport);

    let timeline_dock = RectF {
        x: 0.0,
        y: body_top + body_h,
        width: w,
        height: tokens.bottom_h,
    };

    let transport_play_btn = RectF {
        x: 16.0,
        y: timeline_dock.y + 10.0,
        width: 72.0,
        height: 28.0,
    };
    let transport_mute_btn = RectF {
        x: 96.0,
        y: timeline_dock.y + 10.0,
        width: 72.0,
        height: 28.0,
    };
    let scrub_track = RectF {
        x: 16.0,
        y: timeline_dock.y + 48.0,
        width: (w - 32.0).max(100.0),
        height: 24.0,
    };

    let total_dur = edited_timeline_duration_sec(&state.doc).max(1.0);
    let frac = (state.timeline_sec / total_dur).clamp(0.0, 1.0) as f32;
    let playhead_x = if rtl {
        scrub_track.x + (1.0 - frac) * scrub_track.width
    } else {
        scrub_track.x + frac * scrub_track.width
    };

    let mut pills = Vec::new();
    let lane_clip_y = timeline_dock.y + 84.0;
    for clip in &state.doc.timeline.clips {
        let s = (clip.timeline_start_sec / total_dur).clamp(0.0, 1.0) as f32;
        let e = (clip.timeline_end_sec / total_dur).clamp(0.0, 1.0) as f32;
        pills.push(TimelinePillRect {
            id: clip.id.clone(),
            kind: TimelinePillKind::Clip,
            label: clip.reason.clone(),
            rect: RectF {
                x: scrub_track.x + s * scrub_track.width,
                y: lane_clip_y,
                width: ((e - s) * scrub_track.width).max(6.0),
                height: 36.0,
            },
        });
    }

    let lane_zoom_y = timeline_dock.y + 128.0;
    for zoom in &state.doc.zoom_ranges {
        let s = ((zoom.start_ms / 1000.0) / total_dur).clamp(0.0, 1.0) as f32;
        let e = ((zoom.end_ms / 1000.0) / total_dur).clamp(0.0, 1.0) as f32;
        pills.push(TimelinePillRect {
            id: zoom.id.clone(),
            kind: TimelinePillKind::Zoom,
            label: format!("Zoom {}x", zoom.depth),
            rect: RectF {
                x: scrub_track.x + s * scrub_track.width,
                y: lane_zoom_y,
                width: ((e - s) * scrub_track.width).max(6.0),
                height: 28.0,
            },
        });
    }

    let lane_ann_y = timeline_dock.y + 162.0;
    for ann in &state.doc.annotations {
        let s = ((ann.start_ms / 1000.0) / total_dur).clamp(0.0, 1.0) as f32;
        let e = ((ann.end_ms / 1000.0) / total_dur).clamp(0.0, 1.0) as f32;
        pills.push(TimelinePillRect {
            id: ann.id.clone(),
            kind: TimelinePillKind::Annotation,
            label: ann.content.clone(),
            rect: RectF {
                x: scrub_track.x + s * scrub_track.width,
                y: lane_ann_y,
                width: ((e - s) * scrub_track.width).max(6.0),
                height: 22.0,
            },
        });
    }
    for (idx, tr) in state.doc.timeline.trim_ranges.iter().enumerate() {
        let s = (tr.start_sec / total_dur).clamp(0.0, 1.0) as f32;
        let e = (tr.end_sec / total_dur).clamp(0.0, 1.0) as f32;
        pills.push(TimelinePillRect {
            id: tr.id.clone(),
            kind: TimelinePillKind::Trim,
            label: format!("Trim {}", idx + 1),
            rect: RectF {
                x: scrub_track.x + s * scrub_track.width,
                y: lane_clip_y + 2.0,
                width: ((e - s) * scrub_track.width).max(4.0),
                height: 32.0,
            },
        });
    }

    let facet_w = ((inspector.width - 16.0) / 6.0).max(32.0);
    let inspector_facet_btns: Vec<(InspectorFacet, RectF)> = ALL_INSPECTOR_FACETS
        .iter()
        .enumerate()
        .map(|(i, &facet)| {
            (
                facet,
                RectF {
                    x: inspector.x + 8.0 + (i as f32) * facet_w,
                    y: inspector.y + 42.0,
                    width: facet_w - 4.0,
                    height: 24.0,
                },
            )
        })
        .collect();
    let transcript_rect = RectF {
        x: inspector.x + 10.0,
        y: inspector.y + 74.0,
        width: (inspector.width - 20.0).max(80.0),
        height: ((inspector.height - 160.0) * 0.5).max(48.0),
    };
    let chat_rect = RectF {
        x: inspector.x + 10.0,
        y: transcript_rect.y + transcript_rect.height + 8.0,
        width: (inspector.width - 20.0).max(80.0),
        height: (inspector.height - transcript_rect.height - 130.0).max(48.0),
    };
    let chat_send_btn = RectF {
        x: inspector.x + inspector.width - 74.0,
        y: inspector.y + inspector.height - 34.0,
        width: 64.0,
        height: 26.0,
    };

    let dialog_panel = match state.dialog {
        ActiveDialog::None => None,
        ActiveDialog::Export | ActiveDialog::Settings => Some(RectF {
            x: (w - 460.0) * 0.5,
            y: (h - 320.0) * 0.5,
            width: 460.0,
            height: 320.0,
        }),
    };

    EditorLayout {
        width: w,
        height: h,
        rtl,
        titlebar,
        mode_media_btn,
        mode_edit_btn,
        mode_rec_btn,
        theme_btn,
        locale_btn,
        settings_btn,
        export_btn,
        rail,
        stage,
        viewport,
        inspector,
        inspector_facet_btns,
        transcript_rect,
        chat_rect,
        chat_send_btn,
        timeline_dock,
        transport_play_btn,
        transport_mute_btn,
        scrub_track,
        playhead_x,
        pills,
        overlays,
        dialog_panel,
    }
}

pub fn hit_test_editor_ui(
    state: &EditorPilotState,
    layout: &EditorLayout,
    px: f32,
    py: f32,
) -> Option<UiControlHit> {
    if layout.mode_media_btn.contains(px, py) {
        return Some(UiControlHit::SetMode(EditorWorkspaceMode::Media));
    }
    if layout.mode_edit_btn.contains(px, py) {
        return Some(UiControlHit::SetMode(EditorWorkspaceMode::Edit));
    }
    if layout.mode_rec_btn.contains(px, py) {
        return Some(UiControlHit::SetMode(EditorWorkspaceMode::Rec));
    }
    if layout.theme_btn.contains(px, py) {
        return Some(UiControlHit::ToggleTheme);
    }
    if layout.locale_btn.contains(px, py) {
        return Some(UiControlHit::CycleLocale);
    }
    if layout.settings_btn.contains(px, py) {
        let next = if state.dialog == ActiveDialog::Settings {
            ActiveDialog::None
        } else {
            ActiveDialog::Settings
        };
        return Some(UiControlHit::OpenDialog(next));
    }
    if layout.export_btn.contains(px, py) {
        let next = if state.dialog == ActiveDialog::Export {
            ActiveDialog::None
        } else {
            ActiveDialog::Export
        };
        return Some(UiControlHit::OpenDialog(next));
    }
    for &(facet, rect) in &layout.inspector_facet_btns {
        if rect.contains(px, py) {
            return Some(UiControlHit::SelectFacet(facet));
        }
    }
    if layout.chat_send_btn.contains(px, py) {
        return Some(UiControlHit::SendChat);
    }
    if layout.transport_play_btn.contains(px, py) {
        return Some(UiControlHit::PlayPause);
    }
    if layout.transport_mute_btn.contains(px, py) {
        return Some(UiControlHit::MuteToggle);
    }
    if layout.scrub_track.contains(px, py) {
        let raw_frac = ((px - layout.scrub_track.x) / layout.scrub_track.width).clamp(0.0, 1.0);
        let frac = if layout.rtl { 1.0 - raw_frac } else { raw_frac } as f64;
        let sec = frac * edited_timeline_duration_sec(&state.doc).max(1.0);
        return Some(UiControlHit::ScrubToSec(sec));
    }
    for pill in layout.pills.iter().rev() {
        if pill.rect.contains(px, py) {
            return Some(UiControlHit::TimelinePill {
                id: pill.id.clone(),
                kind: pill.kind,
            });
        }
    }
    if let Some(overlay) = hit_test_overlays(&layout.overlays, px, py) {
        return Some(UiControlHit::Overlay(overlay.id.clone()));
    }
    None
}

// ---------------------------------------------------------------------------
// Invariant (2a): Windows UI Automation (UIA) Tree Contract across 18 Locales
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiaRole {
    Window,
    Button,
    Slider,
    Pane,
    Text,
    ListItem,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiAutomationNode {
    pub automation_id: String,
    pub role: UiaRole,
    pub name: String,
    pub locale: String,
    pub rtl: bool,
    pub bounds: RectF,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default)]
    pub children: Vec<UiAutomationNode>,
}

pub fn build_uia_tree(state: &EditorPilotState, layout: &EditorLayout) -> UiAutomationNode {
    let mut timeline_children = vec![
        UiAutomationNode {
            automation_id: "transport.playPause".into(),
            role: UiaRole::Button,
            name: if state.playing { "Pause" } else { "Play" }.into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.transport_play_btn,
            value: Some(if state.playing { "playing" } else { "paused" }.into()),
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "transport.mute".into(),
            role: UiaRole::Button,
            name: if state.mute_recording {
                "Unmute recording"
            } else {
                "Mute recording"
            }
            .into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.transport_mute_btn,
            value: Some(state.mute_recording.to_string()),
            children: Vec::new(),
        },
        UiAutomationNode {
            automation_id: "timeline.scrub".into(),
            role: UiaRole::Slider,
            name: "Playhead".into(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: layout.scrub_track,
            value: Some(format!("{:.2}s", state.timeline_sec)),
            children: Vec::new(),
        },
    ];

    for pill in &layout.pills {
        timeline_children.push(UiAutomationNode {
            automation_id: format!("timeline.pill.{}", pill.id),
            role: UiaRole::ListItem,
            name: pill.label.clone(),
            locale: state.locale.clone(),
            rtl: layout.rtl,
            bounds: pill.rect,
            value: None,
            children: Vec::new(),
        });
    }

    UiAutomationNode {
        automation_id: "openscreen.editor.root".into(),
        role: UiaRole::Window,
        name: state.doc.project.title.clone(),
        locale: state.locale.clone(),
        rtl: layout.rtl,
        bounds: RectF {
            x: 0.0,
            y: 0.0,
            width: layout.width,
            height: layout.height,
        },
        value: None,
        children: vec![
            UiAutomationNode {
                automation_id: "openscreen.stage".into(),
                role: UiaRole::Pane,
                name: "Compositor Preview Viewport".into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.stage,
                value: None,
                children: Vec::new(),
            },
            UiAutomationNode {
                automation_id: "openscreen.inspector".into(),
                role: UiaRole::Pane,
                name: "Transcript & Inspector".into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.inspector,
                value: Some(state.ime.display_text()),
                children: Vec::new(),
            },
            UiAutomationNode {
                automation_id: "openscreen.timeline".into(),
                role: UiaRole::Pane,
                name: "Timeline".into(),
                locale: state.locale.clone(),
                rtl: layout.rtl,
                bounds: layout.timeline_dock,
                value: None,
                children: timeline_children,
            },
        ],
    }
}

// ---------------------------------------------------------------------------
// Invariant (2b): Win32 IME Composition State (CJK & RTL input)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImeCompositionState {
    pub committed: String,
    pub composing: String,
    pub cursor_utf16: usize,
    pub active: bool,
}

impl ImeCompositionState {
    pub fn start_composition(&mut self) {
        self.active = true;
        self.composing.clear();
    }

    pub fn update_composition(&mut self, comp_str: &str, cursor_utf16: usize) {
        self.active = true;
        self.composing = comp_str.to_string();
        self.cursor_utf16 = cursor_utf16;
    }

    pub fn commit_result(&mut self, result_str: &str) {
        self.committed.push_str(result_str);
        self.composing.clear();
        self.cursor_utf16 = self.committed.encode_utf16().count();
    }

    pub fn end_composition(&mut self) {
        self.active = false;
        self.composing.clear();
    }

    pub fn push_char(&mut self, ch: char) {
        if ch == '\x08' {
            self.committed.pop();
        } else if !ch.is_control() {
            self.committed.push(ch);
        }
        self.cursor_utf16 = self.committed.encode_utf16().count();
    }

    pub fn display_text(&self) -> String {
        if self.composing.is_empty() {
            self.committed.clone()
        } else {
            format!("{}{}", self.committed, self.composing)
        }
    }
}
