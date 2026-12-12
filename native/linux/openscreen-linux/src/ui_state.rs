//! Headless GTK-independent editor state, V4Timeline multi-track geometry,
//! 6-facet FloatingInspector + selection state, TranscriptPane word model,
//! ChatStripPanel Markdown & AI agent integration, ExportDialog, and PreferencesDialog models.

use std::collections::HashSet;

use anyhow::Result;
use openscreen_core::ai::{
    apply_compaction, budget_snapshot, compaction_split_index, run_agent_loop, AgentLoopConfig,
    AgentRunResult, AgentTransport, ChatMessage, ChatRole, CompactionBudget, DEFAULT_BUDGET_TOKENS,
};
use openscreen_core::audio_live::{
    edited_timeline_duration_sec, resolve_audio_mix, AudioMixerPlan, MasterAvClock,
};
use openscreen_core::document::{
    AxcutDocument, AxcutTrimRange, AxcutWord, LayoutPreset, RegionOrigin, WordSource,
};
use openscreen_core::scene::{build_scene_description, SceneDescription, SceneOutput};
use openscreen_core::store::{next_unique_id, now_iso8601};
use openscreen_core::timeline::coalesced_trim_groups;
use serde::{Deserialize, Serialize};

use crate::i18n::LocaleCatalog;
use crate::secrets_linux::LinuxPreferencesBundle;
use crate::theme::ThemeMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EditorMode {
    Media,
    Edit,
    Rec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InspectorFacet {
    Effects,
    Layout,
    Audio,
    Cursor,
    Transcript,
    Captions,
}

impl InspectorFacet {
    pub const ALL: [Self; 6] = [
        Self::Effects,
        Self::Layout,
        Self::Audio,
        Self::Cursor,
        Self::Transcript,
        Self::Captions,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Effects => "effects",
            Self::Layout => "layout",
            Self::Audio => "audio",
            Self::Cursor => "cursor",
            Self::Transcript => "transcript",
            Self::Captions => "captions",
        }
    }

    pub fn title_key(self) -> &'static str {
        match self {
            Self::Effects => "settings.effects.title",
            Self::Layout => "settings.layout.title",
            Self::Audio => "settings.audio.title",
            Self::Cursor => "settings.cursor.title",
            Self::Transcript => "settings.transcript.title",
            Self::Captions => "settings.captions.title",
        }
    }

    pub fn icon_name(self) -> &'static str {
        match self {
            Self::Effects => "preferences-other-symbolic",
            Self::Layout => "camera-web-symbolic",
            Self::Audio => "audio-volume-high-symbolic",
            Self::Cursor => "input-mouse-symbolic",
            Self::Transcript => "text-x-generic-symbolic",
            Self::Captions => "media-view-subtitles-symbolic",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimelineSelection {
    Clip(String),
    Zoom(String),
    Trim(String),
    Speed(usize),
    Annotation(String),
    AudioTrack(String),
    LayoutRegion(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineTrackLane {
    Clip,
    Zoom,
    Trim,
    Speed,
    Annotation,
    AudioTrack,
    Layout,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimelinePill {
    pub id: String,
    pub lane: TimelineTrackLane,
    pub label: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct V4TimelineModel {
    pub duration_sec: f64,
    pub timeline_sec: f64,
    pub zoom_px_per_sec: f64,
    pub scroll_sec: f64,
    pub rtl: bool,
    pub pills: Vec<TimelinePill>,
}

impl V4TimelineModel {
    pub fn build(
        doc: &AxcutDocument,
        timeline_sec: f64,
        width_px: f64,
        rtl: bool,
        zoom_factor: f64,
    ) -> Self {
        let duration_sec = edited_timeline_duration_sec(doc).max(1.0);
        let usable_w = (width_px - 32.0).max(120.0);
        let zoom_px_per_sec = (usable_w / duration_sec) * zoom_factor.clamp(0.5, 8.0);
        let mut pills = Vec::new();

        let to_x = |sec: f64| -> f64 {
            let clamped = (sec / duration_sec).clamp(0.0, 1.0);
            if rtl {
                16.0 + (1.0 - clamped) * usable_w
            } else {
                16.0 + clamped * usable_w
            }
        };

        let make_span_x = |s: f64, e: f64| -> (f64, f64) {
            let x1 = to_x(s);
            let x2 = to_x(e);
            let left = x1.min(x2);
            let w = (x1 - x2).abs().max(8.0);
            (left, w)
        };

        // Lane 0: Clips (y = 36)
        for c in &doc.timeline.clips {
            let (x, w) = make_span_x(c.timeline_start_sec, c.timeline_end_sec);
            pills.push(TimelinePill {
                id: c.id.clone(),
                lane: TimelineTrackLane::Clip,
                label: if c.reason.is_empty() {
                    c.id.clone()
                } else {
                    c.reason.clone()
                },
                start_sec: c.timeline_start_sec,
                end_sec: c.timeline_end_sec,
                x,
                y: 36.0,
                width: w,
                height: 30.0,
            });
        }

        // Lane 1: Zoom (y = 72)
        for z in &doc.zoom_ranges {
            let s = z.start_ms / 1000.0;
            let e = z.end_ms / 1000.0;
            let (x, w) = make_span_x(s, e);
            pills.push(TimelinePill {
                id: z.id.clone(),
                lane: TimelineTrackLane::Zoom,
                label: format!("Zoom {}x", z.depth),
                start_sec: s,
                end_sec: e,
                x,
                y: 72.0,
                width: w,
                height: 24.0,
            });
        }

        // Lane 2: Trim (y = 102)
        for tr in coalesced_trim_groups(&doc.timeline.trim_ranges, 0.001) {
            let (x, w) = make_span_x(tr.start_sec, tr.end_sec);
            pills.push(TimelinePill {
                id: tr.id.clone(),
                lane: TimelineTrackLane::Trim,
                label: "Trim".to_string(),
                start_sec: tr.start_sec,
                end_sec: tr.end_sec,
                x,
                y: 102.0,
                width: w,
                height: 22.0,
            });
        }

        // Lane 3: Speed (y = 130)
        for (idx, sp) in doc.timeline.speed_ranges.iter().enumerate() {
            let (x, w) = make_span_x(sp.start_sec, sp.end_sec);
            pills.push(TimelinePill {
                id: format!("speed_{idx}"),
                lane: TimelineTrackLane::Speed,
                label: if sp.reason.is_empty() {
                    "Speed".to_string()
                } else {
                    sp.reason.clone()
                },
                start_sec: sp.start_sec,
                end_sec: sp.end_sec,
                x,
                y: 130.0,
                width: w,
                height: 22.0,
            });
        }

        // Lane 4: Annotations (y = 158)
        for ann in &doc.annotations {
            let s = ann.start_ms / 1000.0;
            let e = ann.end_ms / 1000.0;
            let (x, w) = make_span_x(s, e);
            pills.push(TimelinePill {
                id: ann.id.clone(),
                lane: TimelineTrackLane::Annotation,
                label: ann
                    .text_content
                    .clone()
                    .unwrap_or_else(|| ann.content.clone()),
                start_sec: s,
                end_sec: e,
                x,
                y: 158.0,
                width: w,
                height: 22.0,
            });
        }

        // Lane 5: Audio tracks (y = 186)
        for tr in &doc.audio_tracks {
            let s = tr.start_ms / 1000.0;
            let e = tr.end_ms / 1000.0;
            let (x, w) = make_span_x(s, e);
            pills.push(TimelinePill {
                id: tr.id.clone(),
                lane: TimelineTrackLane::AudioTrack,
                label: tr.label.clone(),
                start_sec: s,
                end_sec: e,
                x,
                y: 186.0,
                width: w,
                height: 22.0,
            });
        }

        // Lane 6: Layout regions (y = 214)
        if let Some(layout_regions) = &doc.layout_regions {
            for lr in layout_regions {
                let s = lr.start_ms / 1000.0;
                let e = lr.end_ms / 1000.0;
                let (x, w) = make_span_x(s, e);
                pills.push(TimelinePill {
                    id: lr.id.clone(),
                    lane: TimelineTrackLane::Layout,
                    label: lr.preset.as_str().to_string(),
                    start_sec: s,
                    end_sec: e,
                    x,
                    y: 214.0,
                    width: w,
                    height: 20.0,
                });
            }
        }

        Self {
            duration_sec,
            timeline_sec: timeline_sec.clamp(0.0, duration_sec),
            zoom_px_per_sec,
            scroll_sec: 0.0,
            rtl,
            pills,
        }
    }

    pub fn playhead_x(&self, width_px: f64) -> f64 {
        let usable_w = (width_px - 32.0).max(120.0);
        let frac = (self.timeline_sec / self.duration_sec).clamp(0.0, 1.0);
        if self.rtl {
            16.0 + (1.0 - frac) * usable_w
        } else {
            16.0 + frac * usable_w
        }
    }

    pub fn sec_from_x(&self, x: f64, width_px: f64) -> f64 {
        let usable_w = (width_px - 32.0).max(120.0);
        let raw_frac = ((x - 16.0) / usable_w).clamp(0.0, 1.0);
        let frac = if self.rtl { 1.0 - raw_frac } else { raw_frac };
        frac * self.duration_sec
    }

    pub fn hit_test_pill(&self, x: f64, y: f64) -> Option<&TimelinePill> {
        self.pills
            .iter()
            .rev()
            .find(|p| x >= p.x && x <= p.x + p.width && y >= p.y && y <= p.y + p.height)
    }
}

/// Word view inside `TranscriptPane`.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptWordItem {
    pub id: String,
    pub text: String,
    pub original_text: Option<String>,
    pub start_sec: f64,
    pub end_sec: f64,
    pub is_cut: bool,
    pub is_corrected: bool,
}

pub fn extract_transcript_words(doc: &AxcutDocument) -> Vec<TranscriptWordItem> {
    let mut words: Vec<&AxcutWord> = Vec::new();
    if let Some(t) = &doc.transcript {
        words.extend(t.words.iter());
    }
    for t in &doc.transcripts {
        words.extend(t.words.iter());
    }

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for w in words {
        if !seen.insert(w.id.clone()) {
            continue;
        }
        let mid = (w.start_sec + w.end_sec) * 0.5;
        let is_cut = doc
            .timeline
            .trim_ranges
            .iter()
            .any(|tr| mid >= tr.start_sec && mid <= tr.end_sec);
        let is_corrected = w
            .original_text
            .as_deref()
            .is_some_and(|orig| orig != w.text);
        out.push(TranscriptWordItem {
            id: w.id.clone(),
            text: w.text.clone(),
            original_text: w.original_text.clone(),
            start_sec: w.start_sec,
            end_sec: w.end_sec,
            is_cut,
            is_corrected,
        });
    }
    out.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    out
}

pub fn toggle_word_cut(doc: &mut AxcutDocument, word_id: &str) -> bool {
    let items = extract_transcript_words(doc);
    let Some(item) = items.into_iter().find(|w| w.id == word_id) else {
        return false;
    };
    if item.is_cut {
        let mid = (item.start_sec + item.end_sec) * 0.5;
        doc.timeline
            .trim_ranges
            .retain(|tr| !(mid >= tr.start_sec && mid <= tr.end_sec));
    } else {
        let asset_id = doc
            .assets
            .first()
            .map(|a| a.id.clone())
            .unwrap_or_else(|| "primary".to_string());
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: next_unique_id("trim"),
            asset_id,
            clip_id: doc.timeline.clips.first().map(|c| c.id.clone()),
            start_sec: item.start_sec,
            end_sec: item.end_sec,
            reason: format!("cut-word:{}", item.text),
            origin: RegionOrigin::User,
        });
    }
    true
}

pub fn correct_transcript_word(doc: &mut AxcutDocument, word_id: &str, new_text: &str) -> bool {
    let trimmed = new_text.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut updated = false;
    let mut patch_words = |words: &mut Vec<AxcutWord>| {
        for w in words.iter_mut() {
            if w.id == word_id {
                if w.original_text.is_none() {
                    w.original_text = Some(w.text.clone());
                }
                w.text = trimmed.to_string();
                w.source = Some(WordSource::User);
                updated = true;
            }
        }
    };
    if let Some(t) = &mut doc.transcript {
        patch_words(&mut t.words);
    }
    for t in &mut doc.transcripts {
        patch_words(&mut t.words);
    }
    updated
}

/// Escape text for Pango markup and render a transcript paragraph with cut-word strikethrough.
pub fn transcript_to_pango_markup(words: &[TranscriptWordItem]) -> String {
    let mut out = String::new();
    for (idx, w) in words.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let escaped = gtk4::glib::markup_escape_text(&w.text);
        if w.is_cut {
            out.push_str("<span strikethrough=\"true\" alpha=\"50%\">");
            out.push_str(&escaped);
            out.push_str("</span>");
        } else if w.is_corrected {
            out.push_str("<span underline=\"single\" foreground=\"#10b981\">");
            out.push_str(&escaped);
            out.push_str("</span>");
        } else {
            out.push_str(&escaped);
        }
    }
    out
}

/// Lightweight Markdown parser converting assistant messages into Pango-safe blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownBlock {
    Heading { level: u8, text: String },
    Bullet(String),
    CodeBlock(String),
    Paragraph(String),
}

pub fn parse_markdown_blocks(md: &str) -> Vec<MarkdownBlock> {
    let mut blocks = Vec::new();
    let mut in_code = false;
    let mut code_buf = Vec::new();

    for line in md.lines() {
        let trimmed = line.trim_end();
        if trimmed.starts_with("```") {
            if in_code {
                blocks.push(MarkdownBlock::CodeBlock(code_buf.join("\n")));
                code_buf.clear();
                in_code = false;
            } else {
                in_code = true;
            }
            continue;
        }
        if in_code {
            code_buf.push(trimmed.to_string());
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("### ") {
            blocks.push(MarkdownBlock::Heading {
                level: 3,
                text: rest.to_string(),
            });
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            blocks.push(MarkdownBlock::Heading {
                level: 2,
                text: rest.to_string(),
            });
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            blocks.push(MarkdownBlock::Heading {
                level: 1,
                text: rest.to_string(),
            });
        } else if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            blocks.push(MarkdownBlock::Bullet(rest.to_string()));
        } else {
            blocks.push(MarkdownBlock::Paragraph(trimmed.to_string()));
        }
    }
    if in_code && !code_buf.is_empty() {
        blocks.push(MarkdownBlock::CodeBlock(code_buf.join("\n")));
    }
    blocks
}

pub fn markdown_to_pango_markup(md: &str) -> String {
    let blocks = parse_markdown_blocks(md);
    let mut lines = Vec::with_capacity(blocks.len());
    for block in blocks {
        match block {
            MarkdownBlock::Heading { level, text } => {
                let esc = gtk4::glib::markup_escape_text(&text);
                let size = match level {
                    1 => "large",
                    2 => "medium",
                    _ => "small",
                };
                lines.push(format!("<span weight=\"bold\" size=\"{size}\">{esc}</span>"));
            }
            MarkdownBlock::Bullet(text) => {
                let esc = inline_markdown_to_pango(&text);
                lines.push(format!("• {esc}"));
            }
            MarkdownBlock::CodeBlock(code) => {
                let esc = gtk4::glib::markup_escape_text(&code);
                lines.push(format!("<tt>{esc}</tt>"));
            }
            MarkdownBlock::Paragraph(text) => {
                lines.push(inline_markdown_to_pango(&text));
            }
        }
    }
    lines.join("\n")
}

fn inline_markdown_to_pango(text: &str) -> String {
    let escaped = gtk4::glib::markup_escape_text(text).to_string();
    // Convert `code` spans safely
    let mut out = String::with_capacity(escaped.len());
    let mut in_tick = false;
    for ch in escaped.chars() {
        if ch == '`' {
            out.push_str(if in_tick { "</tt>" } else { "<tt>" });
            in_tick = !in_tick;
        } else {
            out.push(ch);
        }
    }
    if in_tick {
        out.push_str("</tt>");
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Mp4,
    Gif,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportQuality {
    P720,
    P1080,
    Source,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportDialogState {
    pub format: ExportFormat,
    pub quality: ExportQuality,
    pub fps: u32,
    pub gif_loop: bool,
    pub output_path: String,
    pub progress_pct: u8,
    pub exporting: bool,
}

impl Default for ExportDialogState {
    fn default() -> Self {
        Self {
            format: ExportFormat::Mp4,
            quality: ExportQuality::P1080,
            fps: 60,
            gif_loop: true,
            output_path: "export.mp4".to_string(),
            progress_pct: 0,
            exporting: false,
        }
    }
}

impl ExportDialogState {
    pub fn target_dimensions(&self) -> (u32, u32) {
        match self.quality {
            ExportQuality::P720 => (1280, 720),
            ExportQuality::P1080 => (1920, 1080),
            ExportQuality::Source => (2560, 1440),
        }
    }

    pub fn build_scene_for_export(&self, doc: &AxcutDocument) -> SceneDescription {
        let (w, h) = self.target_dimensions();
        let output = SceneOutput {
            width: w,
            height: h,
            fps: self.fps as f64,
            crf: match self.quality {
                ExportQuality::P720 => 22,
                ExportQuality::P1080 => 18,
                ExportQuality::Source => 14,
            },
        };
        build_scene_description(doc, output)
    }
}

/// Complete Linux Editor state shared across HeaderBar, Preview, Inspector, Timeline,
/// Transcript, Chat, and Dialogs.
pub struct LinuxEditorState {
    pub doc: AxcutDocument,
    pub mode: EditorMode,
    pub theme: ThemeMode,
    pub locale: LocaleCatalog,
    pub dirty: bool,
    pub chat_open: bool,
    pub inspector_open: bool,
    pub active_facet: InspectorFacet,
    pub selection: Option<TimelineSelection>,
    pub clock: MasterAvClock,
    pub timeline_zoom: f64,
    pub chat_messages: Vec<ChatMessage>,
    pub layout_preset: LayoutPreset,
    pub preferences: LinuxPreferencesBundle,
    pub export: ExportDialogState,
}

impl LinuxEditorState {
    pub fn new(doc: AxcutDocument, theme: ThemeMode, locale_code: &str) -> Self {
        Self {
            doc,
            mode: EditorMode::Edit,
            theme,
            locale: LocaleCatalog::load_default(locale_code),
            dirty: false,
            chat_open: true,
            inspector_open: true,
            active_facet: InspectorFacet::Effects,
            selection: None,
            clock: MasterAvClock::default(),
            timeline_zoom: 1.0,
            chat_messages: Vec::new(),
            layout_preset: LayoutPreset::PictureInPicture,
            preferences: LinuxPreferencesBundle::default(),
            export: ExportDialogState::default(),
        }
    }

    pub fn set_locale(&mut self, locale_code: &str) {
        self.locale = LocaleCatalog::load_default(locale_code);
    }

    pub fn select_facet(&mut self, facet: InspectorFacet) {
        self.selection = None;
        self.active_facet = facet;
        self.inspector_open = true;
    }

    pub fn timeline_model(&self, width_px: f64) -> V4TimelineModel {
        V4TimelineModel::build(
            &self.doc,
            self.clock.timeline_sec,
            width_px,
            self.locale.rtl,
            self.timeline_zoom,
        )
    }

    pub fn audio_plan(&self) -> AudioMixerPlan {
        resolve_audio_mix(&self.doc, self.clock.timeline_sec, self.clock.mute_recording)
    }

    pub fn chat_budget(&self) -> CompactionBudget {
        budget_snapshot(&self.chat_messages, DEFAULT_BUDGET_TOKENS)
    }

    pub fn compact_chat(&mut self, summary: impl Into<String>) -> bool {
        let Some(split) = compaction_split_index(&self.chat_messages) else {
            return false;
        };
        self.chat_messages = apply_compaction(
            &self.chat_messages,
            split,
            summary.into(),
            now_iso8601(),
        );
        true
    }

    pub fn run_ai_prompt(
        &mut self,
        prompt: &str,
        config: &AgentLoopConfig,
        transport: &mut dyn AgentTransport,
    ) -> Result<AgentRunResult> {
        let result = run_agent_loop(&self.doc, &self.chat_messages, prompt, config, transport)?;
        self.doc = result.after.clone();
        self.chat_messages = result.final_history.clone();
        if result.mutated {
            self.dirty = true;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::ai::{ModelTurnOutput, MockWireTransport};
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutClip, AxcutTranscript, AxcutZoomRegion,
        ZoomFocus,
    };

    fn sample_doc() -> AxcutDocument {
        let mut doc = create_empty_document("linux_ed", "Linux Editor", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(12.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(12.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 12.0,
            word_refs: vec!["w1".into(), "w2".into()],
            origin: RegionOrigin::System,
            reason: "Clip 1".into(),
            crop_region: None,
            rotation: None,
        });
        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "z1".into(),
            start_ms: 2000.0,
            end_ms: 5000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(2.0),
            source_end_sec: Some(5.0),
            depth: 2,
            focus: ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: None,
            rotation_preset: None,
            custom_scale: None,
            source: None,
            hide_cursor: None,
        });
        doc.transcript = Some(AxcutTranscript {
            asset_id: "a1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: Vec::new(),
            words: vec![
                AxcutWord {
                    id: "w1".into(),
                    segment_id: "s1".into(),
                    start_sec: 1.0,
                    end_sec: 1.6,
                    text: "Hello".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                },
                AxcutWord {
                    id: "w2".into(),
                    segment_id: "s1".into(),
                    start_sec: 1.7,
                    end_sec: 2.3,
                    text: "world".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                },
            ],
        });
        doc
    }

    #[test]
    fn six_facets_timeline_transcript_markdown_export_and_ai_loop() {
        assert_eq!(InspectorFacet::ALL.len(), 6);
        let mut state = LinuxEditorState::new(sample_doc(), ThemeMode::Dark, "ar");
        assert!(state.locale.rtl);

        // RTL timeline reverses seek coordinates
        let tl = state.timeline_model(1032.0);
        assert!(tl.rtl);
        assert!(tl.pills.len() >= 2);
        let seek_left = tl.sec_from_x(16.0 + 250.0, 1032.0);
        assert!((seek_left - 9.0).abs() < 0.05);

        // Transcript cut + restore + word correction
        assert!(toggle_word_cut(&mut state.doc, "w1"));
        let words = extract_transcript_words(&state.doc);
        assert!(words[0].is_cut);
        assert!(correct_transcript_word(&mut state.doc, "w2", "Wayland"));
        let markup = transcript_to_pango_markup(&extract_transcript_words(&state.doc));
        assert!(markup.contains("strikethrough=\"true\""));
        assert!(markup.contains("Wayland"));

        // Markdown to Pango markup
        let md = "## Summary\n- Cut `silence` cleanly\n```rust\nlet x = 1;\n```";
        let pango_md = markdown_to_pango_markup(md);
        assert!(pango_md.contains("<tt>silence</tt>"));
        assert!(pango_md.contains("• Cut"));

        // Export scene description
        let scene = state.export.build_scene_for_export(&state.doc);
        assert_eq!(scene.output.width, 1920);
        assert_eq!(scene.clips.len(), 1);

        // AI AgentLoop integration
        let mut mock = MockWireTransport::from_turns([ModelTurnOutput {
            text: "Done!".into(),
            tool_calls: Vec::new(),
            usage: None,
            raw_sse: None,
        }]);
        let res = state
            .run_ai_prompt("Tighten pauses", &AgentLoopConfig::default(), &mut mock)
            .unwrap();
        assert_eq!(res.answer, "Done!");
        assert_eq!(state.chat_messages.len(), 2);
    }
}
