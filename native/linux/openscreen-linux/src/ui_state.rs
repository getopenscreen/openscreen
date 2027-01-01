//! Headless GTK-independent editor state, V4Timeline multi-track geometry,
//! 6-facet FloatingInspector + selection state, TranscriptPane word model,
//! ChatStripPanel Markdown & AI agent integration, ExportDialog, and PreferencesDialog models.

use std::collections::HashSet;

use anyhow::Result;
use openscreen_app::presets_store::StylePresetAppearance;
use openscreen_app::transcript_ops::{
    build_transcript_words, cut_fillers as app_cut_fillers, cut_silences as app_cut_silences,
    revert_word_text as app_revert_word_text, set_word_text as app_set_word_text,
    toggle_trim_for_word as app_toggle_trim_for_word,
};
use openscreen_core::ai::{
    apply_compaction, budget_snapshot, compaction_split_index, ChatMessage, CompactionBudget,
    DEFAULT_BUDGET_TOKENS,
};
use openscreen_core::audio_live::{
    edited_timeline_duration_sec, resolve_audio_mix, transport_clock_readout, AudioMixerPlan,
    MasterAvClock, TransportClockMode, TransportClockReadout,
};
use openscreen_core::commands::{CommandHistory, CommandOutcome, DocumentCommand};
use openscreen_core::document::{
    AnnotationType, AxcutClip, AxcutClipCropRegion, AxcutDocument, AxcutWord, LayoutPreset,
    WordSource,
};
use openscreen_core::export::ExportFormat;
use openscreen_core::region_clipboard::CopiedRegion;
use openscreen_core::scene::{build_scene_description, SceneDescription, SceneOutput};
use openscreen_core::store::now_iso8601;
use openscreen_core::timeline::pills as timeline_pills;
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
    ShaderEffect(String),
    Marker(String),
}

impl TimelineSelection {
    pub fn region_id(&self) -> String {
        match self {
            Self::Speed(index) => format!("speed_{index}"),
            Self::Clip(id)
            | Self::Zoom(id)
            | Self::Trim(id)
            | Self::Annotation(id)
            | Self::AudioTrack(id)
            | Self::LayoutRegion(id)
            | Self::ShaderEffect(id)
            | Self::Marker(id) => id.clone(),
        }
    }

    fn speed(id: &str) -> Self {
        Self::Speed(id.trim_start_matches("speed_").parse().unwrap_or_default())
    }

    /// The region of the clicked pill that is drawn at `sec`.
    pub fn at(self, doc: &AxcutDocument, sec: f64) -> Self {
        let member = |id: &str| timeline_pills::member_at(doc, id, sec);
        match self {
            Self::Speed(_) => Self::speed(&member(&self.region_id())),
            Self::Zoom(id) => Self::Zoom(member(&id)),
            other => other,
        }
    }

    pub fn pasted(region: &CopiedRegion, id: String) -> Self {
        match region {
            CopiedRegion::Clip(_) => Self::Clip(id),
            CopiedRegion::Zoom(_) => Self::Zoom(id),
            CopiedRegion::Annotation(_) => Self::Annotation(id),
            CopiedRegion::Speed(_) => Self::speed(&id),
            CopiedRegion::Trim(_) => Self::Trim(id),
            CopiedRegion::AudioTrack(_) => Self::AudioTrack(id),
        }
    }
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
    ShaderEffect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimelinePill {
    pub id: String,
    pub lane: TimelineTrackLane,
    /// A clip inserted from the transcript.
    pub inserted: bool,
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
    /// Projected mid-recording timeline markers anchored on the ruler (PR #1575).
    pub markers: Vec<openscreen_core::markers::ProjectedTimelineMarker>,
    /// Computed with the static timeline, never during playhead motion.
    pub speech: std::sync::Arc<[openscreen_core::narration::SpeechSpan]>,
    pub waves: std::sync::Arc<[openscreen_core::clip_wave::ClipWave]>,
    /// The level lines of every clip and added sound.
    pub levels: Vec<openscreen_core::level_lane::LevelLane>,
}

/// Raw un-trimmed clip span of the timeline (e.g. 12.0s for two 6s clips, matching v2.5.0 ruler).
pub fn timeline_span_duration_sec(doc: &AxcutDocument) -> f64 {
    let raw_clip_end = doc
        .timeline
        .clips
        .iter()
        .map(|c| c.timeline_end_sec)
        .fold(0.0_f64, f64::max);
    if raw_clip_end > 0.01 {
        raw_clip_end
    } else {
        edited_timeline_duration_sec(doc).max(1.0)
    }
}

fn fmt_pill_time(sec: f64) -> String {
    let s = sec.max(0.0);
    let mins = (s / 60.0).floor() as u64;
    let rem = s - (mins as f64) * 60.0;
    format!("{mins}:{rem:04.1}")
}

impl V4TimelineModel {
    pub fn build(
        doc: &AxcutDocument,
        timeline_sec: f64,
        width_px: f64,
        rtl: bool,
        zoom_factor: f64,
    ) -> Self {
        let duration_sec = timeline_span_duration_sec(doc).max(1.0);
        let margin_x = 20.0;
        let usable_w = (width_px - margin_x * 2.0).max(120.0);
        let zoom_px_per_sec = (usable_w / duration_sec) * zoom_factor.clamp(0.5, 8.0);
        let mut pills = Vec::new();

        let to_x = |sec: f64| -> f64 {
            let clamped = (sec / duration_sec).clamp(0.0, 1.0);
            if rtl {
                margin_x + (1.0 - clamped) * usable_w
            } else {
                margin_x + clamped * usable_w
            }
        };

        let make_span_x = |s: f64, e: f64| -> (f64, f64) {
            let x1 = to_x(s);
            let x2 = to_x(e);
            let left = x1.min(x2);
            let w = (x1 - x2).abs().max(8.0);
            (left, w)
        };

        // Exact v2.5.0 DrawingArea vertical layout (total height = 342px: 42px ruler + 300px tracks):
        // Calibrated to +/-0 px against 02_editor_dark.png pixel bands
        // Lane 0 (y = 87, h = 22): Annotations (amber)
        for pill in timeline_pills::region_pills(&doc.annotations) {
            let ann = &pill.member;
            let s = pill.start;
            let e = pill.end;
            let (x, w) = make_span_x(s, e);
            pills.push(TimelinePill {
                inserted: false,
                id: ann.id.clone(),
                lane: TimelineTrackLane::Annotation,
                label: ann
                    .text_content
                    .clone()
                    .unwrap_or_else(|| ann.content.clone()),
                start_sec: s,
                end_sec: e,
                x,
                y: 90.0,
                width: w,
                height: 22.0,
            });
        }

        // Lane 1 (y = 119, h = 22): Speed (orange)
        for pill in timeline_pills::speed_pills(&doc.timeline.speed_ranges) {
            let (x, w) = make_span_x(pill.start, pill.end);
            let multiplier = pill.identity.parse::<f64>().unwrap_or(1.).max(0.25);
            let effective = (pill.end - pill.start) / multiplier;
            pills.push(TimelinePill {
                inserted: false,
                id: pill.ids[0].clone(),
                lane: TimelineTrackLane::Speed,
                label: format!("{multiplier:.1}× · {}", fmt_pill_time(effective)),
                start_sec: pill.start,
                end_sec: pill.end,
                x,
                y: 119.0,
                width: w,
                height: 22.0,
            });
        }

        // Lane 2 (y = 148, h = 22): Trim (red)
        for tr in timeline_pills::trim_pills(doc) {
            let (x, w) = make_span_x(tr.start, tr.end);
            pills.push(TimelinePill {
                inserted: false,
                id: tr
                    .ids
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "trim".to_string()),
                lane: TimelineTrackLane::Trim,
                label: fmt_pill_time(tr.end - tr.start),
                start_sec: tr.start,
                end_sec: tr.end,
                x,
                y: 148.0,
                width: w,
                height: 22.0,
            });
        }

        // Lane 3 (y = 176, h = 22): Zoom (blue)
        for pill in timeline_pills::region_pills(&doc.zoom_ranges) {
            let z = &pill.member;
            let s = pill.start;
            let e = pill.end;
            let (x, w) = make_span_x(s, e);
            let factor = openscreen_core::scene::effective_zoom_scale(z.depth, z.custom_scale);
            pills.push(TimelinePill {
                inserted: false,
                id: z.id.clone(),
                lane: TimelineTrackLane::Zoom,
                label: format!("{factor:.2}×"),
                start_sec: s,
                end_sec: e,
                x,
                y: 176.0,
                width: w,
                height: 22.0,
            });
        }

        // Lane 4 (y = 204, h = 22): Audio tracks
        // Imported music and sounds only. Every voice, old takes included, is
        // handled in the Transcript tab.
        for tr in doc
            .audio_tracks
            .iter()
            .filter(|t| t.kind == openscreen_core::document::AudioTrackKind::Music)
        {
            let s = tr.start_ms / 1000.0;
            let e = tr.end_ms / 1000.0;
            let (x, w) = make_span_x(s, e);
            pills.push(TimelinePill {
                inserted: false,
                id: tr.id.clone(),
                lane: TimelineTrackLane::AudioTrack,
                label: tr.label.clone(),
                start_sec: s,
                end_sec: e,
                x,
                y: 204.0,
                width: w,
                height: 22.0,
            });
        }

        // Lane 5 (y = 235, h = 22): Layout regions (if any)
        if doc.layout_regions.as_ref().is_some_and(|v| !v.is_empty()) {
            for pill in openscreen_core::layout_regions::layout_runs(doc) {
                let lr = &pill.member;
                let s = pill.start;
                let e = pill.end;
                let (x, w) = make_span_x(s, e);
                let eff_anchor = openscreen_core::layout_regions::effective_pip_anchor(doc, lr);
                let label = openscreen_core::layout_regions::LayoutTile::from_preset_and_anchor(
                    lr.preset,
                    eff_anchor,
                )
                .map(|t| t.as_str())
                .unwrap_or_else(|| lr.preset.as_str())
                .to_string();
                pills.push(TimelinePill {
                    inserted: false,
                    id: pill
                        .ids
                        .first()
                        .cloned()
                        .unwrap_or_else(|| lr.id.clone()),
                    lane: TimelineTrackLane::Layout,
                    label,
                    start_sec: s,
                    end_sec: e,
                    x,
                    y: 235.0,
                    width: w,
                    height: 22.0,
                });
            }
        }

        // Lane 6 (y = 264, h = 22): Off-Menu Shader Effect ranges (if any)
        if let Some(fx_ranges) = &doc.shader_effect_ranges {
            let fx_defs = doc.shader_effects.as_deref().unwrap_or(&[]);
            for range in fx_ranges {
                let s = (range.start_ms / 1000.0).max(0.0);
                let e = (range.end_ms / 1000.0).max(s + 0.05);
                let (x, w) = make_span_x(s, e);
                let label = fx_defs
                    .iter()
                    .find(|d| d.id == range.effect_id)
                    .map(|d| d.name.clone())
                    .unwrap_or_else(|| range.effect_id.clone());
                pills.push(TimelinePill {
                    inserted: false,
                    id: range.id.clone(),
                    lane: TimelineTrackLane::ShaderEffect,
                    label,
                    start_sec: s,
                    end_sec: e,
                    x,
                    y: 264.0,
                    width: w,
                    height: 22.0,
                });
            }
        }

        // Bottom Primary Clip Track (y = 240, h = 66, 3px gap inset) matching v2.5.0 02_editor_dark.png (y=796..861)
        for c in &doc.timeline.clips {
            let (raw_x, raw_w) = make_span_x(c.timeline_start_sec, c.timeline_end_sec);
            let inset = if doc.timeline.clips.len() > 1 {
                3.0
            } else {
                0.0
            };
            let x = raw_x + inset;
            let w = (raw_w - inset * 2.0).max(16.0);
            let dur = (c.timeline_end_sec - c.timeline_start_sec).max(0.0);
            pills.push(TimelinePill {
                inserted: c.is_synth_speech(),
                id: c.id.clone(),
                lane: TimelineTrackLane::Clip,
                label: fmt_pill_time(dur),
                start_sec: c.timeline_start_sec,
                end_sec: c.timeline_end_sec,
                x,
                y: 240.0,
                width: w,
                height: 66.0,
            });
        }

        Self {
            duration_sec,
            timeline_sec: timeline_sec.clamp(0.0, duration_sec),
            zoom_px_per_sec,
            scroll_sec: 0.0,
            rtl,
            pills,
            markers: openscreen_core::markers::project_timeline_markers(doc),
            speech: openscreen_core::narration::speech_preview(doc).into(),
            waves: Vec::new().into(),
            levels: Vec::new(),
        }
    }

    pub fn marker_x(&self, raw_sec: f64, width_px: f64) -> f64 {
        let margin_x = 20.0;
        let usable_w = (width_px - margin_x * 2.0).max(120.0);
        let frac = (raw_sec / self.duration_sec).clamp(0.0, 1.0);
        if self.rtl {
            margin_x + (1.0 - frac) * usable_w
        } else {
            margin_x + frac * usable_w
        }
    }

    pub fn playhead_x(&self, width_px: f64) -> f64 {
        let margin_x = 20.0;
        let usable_w = (width_px - margin_x * 2.0).max(120.0);
        let frac = (self.timeline_sec / self.duration_sec).clamp(0.0, 1.0);
        if self.rtl {
            margin_x + (1.0 - frac) * usable_w
        } else {
            margin_x + frac * usable_w
        }
    }

    pub fn sec_from_x(&self, x: f64, width_px: f64) -> f64 {
        let margin_x = 20.0;
        let usable_w = (width_px - margin_x * 2.0).max(120.0);
        let raw_frac = ((x - margin_x) / usable_w).clamp(0.0, 1.0);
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
    let app_words = build_transcript_words(doc, "main");
    if !app_words.is_empty() {
        return app_words
            .into_iter()
            .map(|w| TranscriptWordItem {
                id: w.word_id,
                text: w.text,
                original_text: None,
                start_sec: w.start_sec,
                end_sec: w.end_sec,
                is_cut: w.trimmed,
                is_corrected: w.edited,
            })
            .collect();
    }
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

pub fn cut_transcript_fillers(doc: &mut AxcutDocument) -> usize {
    app_cut_fillers(doc)
}

pub fn cut_transcript_silences(doc: &mut AxcutDocument, min_gap_sec: f64) -> usize {
    app_cut_silences(doc, min_gap_sec)
}

pub fn revert_transcript_word(doc: &mut AxcutDocument, asset_id: &str, word_id: &str) -> bool {
    app_revert_word_text(doc, asset_id, word_id)
}

pub fn edit_transcript_word_via_app(
    doc: &mut AxcutDocument,
    asset_id: &str,
    word_id: &str,
    new_text: &str,
) -> bool {
    app_set_word_text(doc, asset_id, word_id, new_text)
}

pub fn toggle_transcript_word_trim_via_app(
    doc: &mut AxcutDocument,
    word: &openscreen_app::transcript_ops::TranscriptWordItem,
) -> bool {
    app_toggle_trim_for_word(doc, word)
}

fn shadow_level_to_intensity(level: openscreen_app::style_types::ShadowLevelKind) -> f64 {
    level.intensity()
}

fn shadow_intensity_to_level(intensity: f64) -> openscreen_app::style_types::ShadowLevelKind {
    openscreen_app::style_types::ShadowLevelKind::from_intensity(intensity)
}

/// Apply a `StylePresetAppearance` directly into `doc.legacy_editor` using strictly canonical
/// `openscreen_core::scene` keys and units (`0.0..1.0` blur/motionBlur, numeric `shadowIntensity`,
/// `cursorSmoothing`, `cursorClickBounce`, `cursorModel3d`, `webcamBackgroundMode`).
pub fn apply_style_preset_to_doc(doc: &mut AxcutDocument, style: &StylePresetAppearance) {
    let editor = doc
        .legacy_editor
        .get_or_insert_with(|| serde_json::json!({}));
    if let Some(obj) = editor.as_object_mut() {
        obj.remove("wallpaperGradient");
        obj.insert("padding".into(), serde_json::json!(style.padding_pct));
        obj.insert("borderRadius".into(), serde_json::json!(style.roundness_px));
        obj.insert(
            "shadowIntensity".into(),
            serde_json::json!(shadow_level_to_intensity(style.shadow_level)),
        );
        let ratio_str = if style.aspect_ratio.eq_ignore_ascii_case("auto") {
            "auto".to_string()
        } else {
            style.aspect_ratio.clone()
        };
        obj.insert("aspectRatio".into(), serde_json::json!(ratio_str));
        obj.insert("wallpaper".into(), serde_json::json!(style.wallpaper_value));
        let frame_val = match style.frame_style {
            openscreen_app::style_types::FrameStyleKind::Window
            | openscreen_app::style_types::FrameStyleKind::Browser => "window",
            openscreen_app::style_types::FrameStyleKind::Laptop => "laptop",
            openscreen_app::style_types::FrameStyleKind::Phone => "phone",
            openscreen_app::style_types::FrameStyleKind::None => "none",
        };
        obj.insert("frame".into(), serde_json::json!(frame_val));
        let frame_theme_val = match style.frame_theme {
            openscreen_app::style_types::FrameThemeKind::Light => "light",
            openscreen_app::style_types::FrameThemeKind::Dark => "dark",
        };
        obj.insert("frameTheme".into(), serde_json::json!(frame_theme_val));
        let motion_val = match style.wallpaper_motion {
            openscreen_app::style_types::WallpaperMotionKind::None => "none",
            openscreen_app::style_types::WallpaperMotionKind::Drift => "drift",
            openscreen_app::style_types::WallpaperMotionKind::Aurora => "aurora",
            openscreen_app::style_types::WallpaperMotionKind::Waves => "waves",
        };
        obj.insert("wallpaperMotion".into(), serde_json::json!(motion_val));
        let bg_blur_norm = (f64::from(style.bg_blur_pct) / 100.0).clamp(0.0, 1.0);
        obj.insert("backgroundBlur".into(), serde_json::json!(bg_blur_norm));
        let motion_blur_norm = (f64::from(style.motion_blur_pct) / 100.0).clamp(0.0, 1.0);
        obj.insert(
            "motionBlurAmount".into(),
            serde_json::json!(motion_blur_norm),
        );
        if let Some(cp) = style.lut_custom_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            obj.insert(
                "lutPreset".into(),
                serde_json::json!(openscreen_core::lut::LUT_PRESET_CUSTOM),
            );
            obj.insert("lutCustomPath".into(), serde_json::json!(cp));
        } else {
            let preset = style
                .lut_preset
                .as_deref()
                .filter(|id| openscreen_core::lut::is_builtin_lut_id(id))
                .unwrap_or(openscreen_core::lut::LUT_PRESET_NONE);
            obj.insert("lutPreset".into(), serde_json::json!(preset));
            obj.remove("lutCustomPath");
        }
        obj.insert(
            "lutIntensity".into(),
            serde_json::json!(f64::from(style.lut_intensity.clamp(0.0, 1.0))),
        );

        let cam_preset_val = style.cam_preset.as_str();
        obj.insert(
            "webcamLayoutPreset".into(),
            serde_json::json!(cam_preset_val),
        );
        obj.insert(
            "showWebcam".into(),
            serde_json::json!(cam_preset_val != "no-webcam"),
        );
        let cam_shape_val = match style.cam_shape {
            openscreen_app::style_types::CamMaskShape::Rectangle => "rectangle",
            openscreen_app::style_types::CamMaskShape::Square => "square",
        };
        obj.insert("webcamMaskShape".into(), serde_json::json!(cam_shape_val));
        obj.insert(
            "webcamAnchor".into(),
            serde_json::json!(style.cam_anchor.as_str()),
        );
        obj.insert(
            "webcamSizePreset".into(),
            serde_json::json!(style.cam_size_pct),
        );
        obj.insert(
            "webcamBackgroundMode".into(),
            serde_json::json!(style.cam_bg_mode.as_str()),
        );
        obj.insert(
            "webcamShadowIntensity".into(),
            serde_json::json!(shadow_level_to_intensity(style.cam_shadow)),
        );

        let cursor_size_mult = if style.cursor_size > 10.0 {
            (f64::from(style.cursor_size) / 50.0).clamp(0.5, 6.0)
        } else {
            f64::from(style.cursor_size).clamp(0.5, 6.0)
        };
        obj.insert("cursorSize".into(), serde_json::json!(cursor_size_mult));
        obj.insert("cursorTheme".into(), serde_json::json!(style.cursor_theme));
        obj.insert(
            "cursorSmoothing".into(),
            serde_json::json!(if style.cursor_smooth { 0.3 } else { 0.0 }),
        );
        obj.insert("cursorModel3d".into(), serde_json::json!(style.cursor_3d));
        obj.insert(
            "cursorClickBounce".into(),
            serde_json::json!(if style.click_bounce { 1.0 } else { 0.0 }),
        );
        obj.insert(
            "cursorClickImpact".into(),
            serde_json::json!(style.click_impact),
        );
        if let Some(lp) = style.loudness_preset {
            obj.insert("loudnessPreset".into(), serde_json::json!(lp.as_str()));
            match lp.target_lufs() {
                Some(lufs) => {
                    obj.insert("loudnessTargetLufs".into(), serde_json::json!(lufs));
                }
                None => {
                    obj.insert("loudnessTargetLufs".into(), serde_json::Value::Null);
                }
            }
        }
    }
}

/// Extract current `StylePresetAppearance` from `doc.legacy_editor` for saving new presets.
pub fn extract_style_preset_from_doc(doc: &AxcutDocument) -> StylePresetAppearance {
    let mut style = openscreen_app::presets_store::builtin_style_presets()
        .into_iter()
        .next()
        .map(|e| e.appearance)
        .unwrap_or(StylePresetAppearance {
            wallpaper_value: "wallpaper-1".to_string(),
            wallpaper_motion: openscreen_app::style_types::WallpaperMotionKind::None,
            bg_blur_pct: 0.0,
            aspect_ratio: "16:9".to_string(),
            frame_style: openscreen_app::style_types::FrameStyleKind::None,
            frame_theme: openscreen_app::style_types::FrameThemeKind::Dark,
            shadow_level: openscreen_app::style_types::ShadowLevelKind::Medium,
            padding_pct: 40.0,
            roundness_px: 16.0,
            motion_blur_pct: 0.0,
            cam_preset: openscreen_app::style_types::CamLayoutPreset::PictureInPicture,
            cam_shape: openscreen_app::style_types::CamMaskShape::Square,
            cam_anchor: openscreen_app::style_types::CamAnchorKind::BottomRight,
            cam_size_pct: 22.0,
            cam_bg_mode: openscreen_app::style_types::CamBackgroundMode::None,
            cam_shadow: openscreen_app::style_types::ShadowLevelKind::Medium,
            cursor_theme: "default".to_string(),
            cursor_size: 3.6,
            cursor_smooth: true,
            cursor_3d: false,
            click_bounce: true,
            click_impact: false,
            loudness_preset: None,
            lut_preset: None,
            lut_custom_path: None,
            lut_intensity: openscreen_core::lut::DEFAULT_LUT_INTENSITY,
        });
    if let Some(obj) = doc.legacy_editor.as_ref().and_then(|v| v.as_object()) {
        if let Some(p) = obj.get("padding").and_then(|v| v.as_f64()) {
            style.padding_pct = p as f32;
        }
        if let Some(r) = obj.get("borderRadius").and_then(|v| v.as_f64()) {
            style.roundness_px = r as f32;
        }
        if let Some(sh) = obj.get("shadowIntensity").and_then(|v| v.as_f64()) {
            style.shadow_level = shadow_intensity_to_level(sh);
        }
        if let Some(ar) = obj.get("aspectRatio").and_then(|v| v.as_str()) {
            style.aspect_ratio = ar.to_string();
        }
        if let Some(w) = obj.get("wallpaper").and_then(|v| v.as_str()) {
            style.wallpaper_value = w.to_string();
        }
        if let Some(f) = obj
            .get("frame")
            .or_else(|| obj.get("frameStyle"))
            .and_then(|v| v.as_str())
        {
            style.frame_style = match f {
                "window" | "browser" => openscreen_app::style_types::FrameStyleKind::Window,
                "laptop" => openscreen_app::style_types::FrameStyleKind::Laptop,
                "phone" => openscreen_app::style_types::FrameStyleKind::Phone,
                "monitor" => openscreen_app::style_types::FrameStyleKind::Browser,
                _ => openscreen_app::style_types::FrameStyleKind::None,
            };
        }
        if let Some(ft) = obj.get("frameTheme").and_then(|v| v.as_str()) {
            style.frame_theme = if ft.eq_ignore_ascii_case("light") {
                openscreen_app::style_types::FrameThemeKind::Light
            } else {
                openscreen_app::style_types::FrameThemeKind::Dark
            };
        }
        if let Some(m) = obj.get("wallpaperMotion").and_then(|v| v.as_str()) {
            style.wallpaper_motion = match m {
                "drift" => openscreen_app::style_types::WallpaperMotionKind::Drift,
                "aurora" => openscreen_app::style_types::WallpaperMotionKind::Aurora,
                "waves" => openscreen_app::style_types::WallpaperMotionKind::Waves,
                _ => openscreen_app::style_types::WallpaperMotionKind::None,
            };
        }
        if let Some(b) = obj.get("backgroundBlur").and_then(|v| v.as_f64()) {
            style.bg_blur_pct = if b > 1.0 {
                b.clamp(0.0, 100.0) as f32
            } else {
                (b * 100.0).clamp(0.0, 100.0) as f32
            };
        }
        if let Some(mb) = obj.get("motionBlurAmount").and_then(|v| v.as_f64()) {
            style.motion_blur_pct = if mb > 1.0 {
                mb.clamp(0.0, 100.0) as f32
            } else {
                (mb * 100.0).clamp(0.0, 100.0) as f32
            };
        }
        if let Some(cp) = obj.get("webcamLayoutPreset").and_then(|v| v.as_str()) {
            style.cam_preset = openscreen_app::style_types::CamLayoutPreset::from_key(cp);
        }
        if let Some(sh) = obj.get("webcamMaskShape").and_then(|v| v.as_str()) {
            style.cam_shape = if matches!(sh, "rectangle" | "original") {
                openscreen_app::style_types::CamMaskShape::Rectangle
            } else {
                openscreen_app::style_types::CamMaskShape::Square
            };
        }
        if let Some(anchor) = obj.get("webcamAnchor").and_then(|v| v.as_str()) {
            style.cam_anchor = openscreen_app::style_types::CamAnchorKind::from_key(anchor);
        }
        if let Some(sz) = obj.get("webcamSizePreset").and_then(|v| v.as_f64()) {
            style.cam_size_pct = sz as f32;
        }
        if let Some(mode) = obj.get("webcamBackgroundMode").and_then(|v| v.as_str()) {
            style.cam_bg_mode = openscreen_app::style_types::CamBackgroundMode::from_key(mode);
        }
        if let Some(wsh) = obj.get("webcamShadowIntensity").and_then(|v| v.as_f64()) {
            style.cam_shadow = shadow_intensity_to_level(wsh);
        }
        if let Some(cs) = obj.get("cursorSize").and_then(|v| v.as_f64()) {
            style.cursor_size = cs as f32;
        }
        if let Some(ct) = obj.get("cursorTheme").and_then(|v| v.as_str()) {
            style.cursor_theme = ct.to_string();
        }
        if let Some(sm) = obj.get("cursorSmoothing").and_then(|v| v.as_f64()) {
            style.cursor_smooth = sm > 0.01;
        } else if let Some(sm) = obj.get("cursorSmooth").and_then(|v| v.as_bool()) {
            style.cursor_smooth = sm;
        }
        if let Some(c3d) = obj
            .get("cursorModel3d")
            .or_else(|| obj.get("cursor3d"))
            .and_then(|v| v.as_bool())
        {
            style.cursor_3d = c3d;
        }
        if let Some(cb) = obj.get("cursorClickBounce").and_then(|v| v.as_f64()) {
            style.click_bounce = cb > 0.01;
        } else if let Some(cb) = obj.get("cursorClickBounce").and_then(|v| v.as_bool()) {
            style.click_bounce = cb;
        }
        if let Some(ci) = obj.get("cursorClickImpact").and_then(|v| v.as_bool()) {
            style.click_impact = ci;
        }
    }
    if let Some(lut) = openscreen_core::lut::read_color_lut_settings(
        doc.legacy_editor.as_ref().and_then(|v| v.as_object()),
        doc.color_lut.as_ref(),
    ) {
        style.lut_preset = Some(lut.canonical_preset_id());
        style.lut_custom_path = lut.resolved_custom_path().map(ToOwned::to_owned);
        style.lut_intensity = lut.effective_intensity();
    } else {
        style.lut_preset = None;
        style.lut_custom_path = None;
        style.lut_intensity = openscreen_core::lut::DEFAULT_LUT_INTENSITY;
    }
    style.loudness_preset = Some(doc.loudness_preset());
    style
}

/// Helper to set a single key inside `doc.legacy_editor`.
pub fn set_legacy_editor_field(doc: &mut AxcutDocument, key: &str, value: serde_json::Value) {
    let editor = doc
        .legacy_editor
        .get_or_insert_with(|| serde_json::json!({}));
    if let Some(obj) = editor.as_object_mut() {
        obj.insert(key.to_string(), value);
    }
}

/// Remove a key from `doc.legacy_editor` if present.
pub fn remove_legacy_editor_field(doc: &mut AxcutDocument, key: &str) {
    if let Some(obj) = doc.legacy_editor.as_mut().and_then(|v| v.as_object_mut()) {
        obj.remove(key);
    }
}

/// Rename `doc.project.title` with Undo history support.
pub fn rename_project_with_history(
    history: &mut CommandHistory,
    doc: &mut AxcutDocument,
    new_title: &str,
) -> bool {
    let trimmed = new_title.trim();
    if trimmed.is_empty() || doc.project.title == trimmed {
        return false;
    }
    let before = doc.clone();
    doc.project.title = trimmed.to_string();
    doc.project.updated_at = now_iso8601();
    history.push_snapshot("Rename project", before);
    true
}

/// Save `doc` atomically to a specific `.openscreen` file path.
pub fn save_document_to_path(doc: &mut AxcutDocument, path: &std::path::Path) -> Result<()> {
    doc.project.updated_at = now_iso8601();
    let bytes = serde_json::to_vec_pretty(doc)?;
    openscreen_core::store::write_file_atomic(path, &bytes)
}

/// Atomically apply crop, rotation, and optional source trim in/out to a clip with Undo history.
pub fn apply_clip_edit_with_history(
    history: &mut CommandHistory,
    doc: &mut AxcutDocument,
    clip_id: &str,
    display: AxcutClipCropRegion,
    turned: bool,
    trim_range: Option<(f64, f64)>,
) -> bool {
    let before = doc.clone();
    if !set_clip_crop_region(doc, clip_id, display, turned) {
        return false;
    }
    if let Some((start_sec, end_sec)) = trim_range {
        let clip = doc.timeline.clips.iter().find(|c| c.id == clip_id);
        let edit = clip.map(|clip| DocumentCommand::EditClip {
            clip_id: clip_id.to_owned(),
            source_start_sec: start_sec,
            source_end_sec: end_sec,
            crop_region: clip.crop_region,
            rotation: clip.rotation,
        });
        if edit.is_none_or(|edit| CommandHistory::default().apply(doc, edit).is_err()) {
            *doc = before;
            return false;
        }
    }
    if *doc == before {
        return false;
    }
    history.push_snapshot("Edit clip", before);
    true
}

pub(crate) const FULL_FRAME: AxcutClipCropRegion = AxcutClipCropRegion {
    x: 0.0,
    y: 0.0,
    width: 1.0,
    height: 1.0,
};

/// Clip edits and handles are relative to the picture the user sees.
pub(crate) fn display_crop(clip: &AxcutClip) -> AxcutClipCropRegion {
    clip.crop_region
        .unwrap_or(FULL_FRAME)
        .rotated(clip.rotation.unwrap_or_default())
}

/// The crop and rotation are applied atomically to the selected occurrence.
pub fn set_clip_crop_region(
    doc: &mut AxcutDocument,
    clip_id: &str,
    display: AxcutClipCropRegion,
    turned: bool,
) -> bool {
    let Some(clip) = doc.timeline.clips.iter_mut().find(|c| c.id == clip_id) else {
        return false;
    };
    let AxcutClipCropRegion {
        x,
        y,
        width,
        height,
    } = display;
    if ![x, y, width, height].iter().all(|n| n.is_finite()) || width <= 0.0 || height <= 0.0 {
        return false;
    }
    // A half turn is its own inverse. A full frame needs no crop in the document.
    clip.rotation = turned.then_some(180);
    let source = display.rotated(clip.rotation.unwrap_or_default());
    clip.crop_region = (source != FULL_FRAME).then_some(source);
    true
}

pub fn toggle_word_cut_with_history(
    history: &mut CommandHistory,
    doc: &mut AxcutDocument,
    word_id: &str,
) -> Result<bool> {
    let items = extract_transcript_words(doc);
    let Some(item) = items.into_iter().find(|w| w.id == word_id) else {
        return Ok(false);
    };
    if item.is_cut {
        let mid = (item.start_sec + item.end_sec) * 0.5;
        doc.timeline
            .trim_ranges
            .retain(|tr| !(mid >= tr.start_sec && mid <= tr.end_sec));
        Ok(true)
    } else {
        let asset_id = doc.assets.first().map(|a| a.id.clone());
        history.apply(
            doc,
            DocumentCommand::TrimClip {
                asset_id,
                clip_id: doc.timeline.clips.first().map(|c| c.id.clone()),
                start_sec: item.start_sec,
                end_sec: item.end_sec,
                reason: Some(format!("cut-word:{}", item.text)),
            },
        )?;
        Ok(true)
    }
}

pub fn correct_transcript_word_with_history(
    history: &mut CommandHistory,
    doc: &mut AxcutDocument,
    word_id: &str,
    new_text: &str,
) -> Result<bool> {
    let trimmed = new_text.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }
    history.apply(
        doc,
        DocumentCommand::UpdateTranscriptWord {
            asset_id: None,
            word_id: word_id.to_string(),
            text: trimmed.to_string(),
        },
    )?;
    Ok(true)
}

pub fn toggle_word_cut(doc: &mut AxcutDocument, word_id: &str) -> bool {
    let mut scratch = CommandHistory::default();
    toggle_word_cut_with_history(&mut scratch, doc, word_id).unwrap_or(false)
}

pub fn correct_transcript_word(doc: &mut AxcutDocument, word_id: &str, new_text: &str) -> bool {
    let mut scratch = CommandHistory::default();
    if correct_transcript_word_with_history(&mut scratch, doc, word_id, new_text).unwrap_or(false) {
        return true;
    }
    // Fallback if transcript only had `source: None` or partial state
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
            out.push_str("<span underline=\"single\" foreground=\"");
            out.push_str(crate::theme::BRAND_HEX);
            out.push_str("\">");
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
                lines.push(format!(
                    "<span weight=\"bold\" size=\"{size}\">{esc}</span>"
                ));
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

pub type EditCommand = DocumentCommand;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiExportQuality {
    P720,
    P1080,
    Source,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiVideoCodec {
    #[default]
    H264,
    Hevc,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiGifSize {
    Small,
    #[default]
    Medium,
    Large,
    Original,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportDialogState {
    pub format: ExportFormat,
    #[serde(default)]
    pub codec: UiVideoCodec,
    pub quality: UiExportQuality,
    pub fps: u32,
    #[serde(default = "default_gif_fps")]
    pub gif_fps: u32,
    #[serde(default)]
    pub gif_size: UiGifSize,
    #[serde(default = "default_gif_loop")]
    pub gif_loop: bool,
    #[serde(default)]
    pub export_credit: bool,
    pub output_path: String,
    pub progress_pct: u8,
    pub exporting: bool,
    #[serde(skip)]
    pub last_render_fingerprint: Option<openscreen_app::sharing::ExportRenderFingerprint>,
    #[serde(skip)]
    pub last_render_path: Option<std::path::PathBuf>,
    #[serde(skip)]
    pub last_render_file_stamp: Option<(u64, u128)>,
    #[serde(skip)]
    pub last_render_video_duration_ms: u64,
    #[serde(skip)]
    pub last_render_wall_ms: u64,
}

fn default_gif_fps() -> u32 {
    20
}

fn default_gif_loop() -> bool {
    true
}

impl Default for ExportDialogState {
    fn default() -> Self {
        Self {
            format: ExportFormat::Mp4,
            codec: UiVideoCodec::H264,
            quality: UiExportQuality::P1080,
            fps: 60,
            gif_fps: 20,
            gif_size: UiGifSize::Medium,
            gif_loop: true,
            export_credit: false,
            output_path: "export.mp4".to_string(),
            progress_pct: 0,
            exporting: false,
            last_render_fingerprint: None,
            last_render_path: None,
            last_render_file_stamp: None,
            last_render_video_duration_ms: 0,
            last_render_wall_ms: 0,
        }
    }
}

/// Compute a render-relevant document content hash ignoring non-visual save timestamps
/// (`project.updated_at` / `project.created_at`) so autosaves do not spuriously invalidate
/// the smart export cache when reopening Export & Share.
pub fn compute_export_doc_fingerprint(doc: &AxcutDocument) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut hasher = DefaultHasher::new();
    if let Ok(mut val) = serde_json::to_value(doc) {
        if let Some(proj) = val.get_mut("project").and_then(|v| v.as_object_mut()) {
            proj.remove("updated_at");
            proj.remove("updatedAt");
            proj.remove("created_at");
            proj.remove("createdAt");
        }
        if let Ok(raw) = serde_json::to_string(&val) {
            raw.hash(&mut hasher);
            return hasher.finish();
        }
    }
    if let Ok(raw) = serde_json::to_string(doc) {
        raw.hash(&mut hasher);
    }
    hasher.finish()
}

/// Return `doc` augmented with the optional "Made with OpenScreen" end credit when `export_credit`
/// is enabled, without ever mutating or saving the synthetic credit in the project document (`#1702`).
pub fn effective_export_doc(
    doc: &AxcutDocument,
    export_credit: bool,
) -> std::borrow::Cow<'_, AxcutDocument> {
    if export_credit {
        std::borrow::Cow::Owned(openscreen_core::export::with_made_with_credit(doc))
    } else {
        std::borrow::Cow::Borrowed(doc)
    }
}

impl ExportDialogState {
    pub fn target_dimensions(&self) -> (u32, u32) {
        match self.quality {
            UiExportQuality::P720 => (1280, 720),
            UiExportQuality::P1080 => (1920, 1080),
            UiExportQuality::Source => (2560, 1440),
        }
    }

    pub fn current_render_fingerprint(
        &self,
        doc: &AxcutDocument,
    ) -> openscreen_app::sharing::ExportRenderFingerprint {
        let format = match self.format {
            ExportFormat::Gif => "gif".to_string(),
            ExportFormat::Mov => "mov".to_string(),
            ExportFormat::Mp4 => {
                if self.codec == UiVideoCodec::Hevc && crate::exporter::hevc_export_supported() {
                    "mp4 (hevc)".to_string()
                } else {
                    "mp4".to_string()
                }
            }
        };
        let quality = match self.quality {
            UiExportQuality::P720 => "720p".to_string(),
            UiExportQuality::P1080 => "1080p".to_string(),
            UiExportQuality::Source => "Source".to_string(),
        };
        let fps = if self.format == ExportFormat::Gif {
            self.gif_fps
        } else {
            self.fps
        };
        let gif_size_id = match self.gif_size {
            UiGifSize::Small => "small".to_string(),
            UiGifSize::Medium => "medium".to_string(),
            UiGifSize::Large => "large".to_string(),
            UiGifSize::Original => "original".to_string(),
        };
        let aspect_ratio = doc
            .legacy_editor
            .as_ref()
            .and_then(|v| v.get("aspectRatio"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("auto")
            .to_string();
        openscreen_app::sharing::ExportRenderFingerprint {
            doc_fingerprint: compute_export_doc_fingerprint(doc),
            format,
            quality,
            fps,
            gif_size_id,
            gif_loop: self.gif_loop,
            aspect_ratio,
            mute_recording: is_recording_muted(doc),
            include_credit: self.export_credit,
        }
    }

    pub fn can_reuse_render(&self, doc: &AxcutDocument) -> bool {
        openscreen_app::sharing::can_reuse_export_verified(
            &self.current_render_fingerprint(doc),
            self.last_render_fingerprint.as_ref(),
            self.last_render_path.as_deref(),
            self.last_render_file_stamp,
        )
    }

    pub fn record_completed_render(
        &mut self,
        fingerprint: openscreen_app::sharing::ExportRenderFingerprint,
        path: std::path::PathBuf,
        video_duration_s: f64,
        wall_s: f64,
    ) {
        self.last_render_file_stamp = openscreen_app::sharing::file_identity_stamp(&path);
        self.last_render_fingerprint = Some(fingerprint);
        self.last_render_path = Some(path);
        self.last_render_video_duration_ms = (video_duration_s.max(0.0) * 1000.0).round() as u64;
        self.last_render_wall_ms = (wall_s.max(0.0) * 1000.0).round() as u64;
    }

    pub fn build_scene_for_export(&self, doc: &AxcutDocument) -> SceneDescription {
        let effective = effective_export_doc(doc, self.export_credit);
        let (w, h) = self.target_dimensions();
        let output = SceneOutput {
            width: w,
            height: h,
            fps: Some(self.fps as f64),
        };
        build_scene_description(effective.as_ref(), output)
    }
}

// Older GTK builds stored the inspector switch as a whole-timeline range.
// Passage-level mutes belong to the timeline and must survive the switch.
fn legacy_recording_mute(range: &openscreen_core::document::AxcutRange, duration: f64) -> bool {
    range.reason == "Mute recording"
        && range.start_sec.abs() < 1e-3
        && (range.end_sec - duration).abs() < 1e-3
}

pub fn is_recording_muted(doc: &AxcutDocument) -> bool {
    let duration = timeline_span_duration_sec(doc).max(1.0);
    let legacy_bool_muted = doc
        .legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .is_some_and(|m| {
            m.get("audioMuted")
                .or_else(|| m.get("recordingMuted"))
                .or_else(|| m.get("muted"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        });
    openscreen_core::scene::recording_muted(doc)
        || legacy_bool_muted
        || doc
            .timeline
            .mute_ranges
            .iter()
            .any(|r| legacy_recording_mute(r, duration))
}

pub fn toggle_mute_recording(doc: &mut AxcutDocument) -> Result<bool> {
    let muted = !is_recording_muted(doc);
    let duration = timeline_span_duration_sec(doc).max(1.0);
    let editor = doc
        .legacy_editor
        .get_or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("Invalid editor settings"))?;
    editor.remove("muteRecording");
    editor.insert("recordingMuted".into(), muted.into());
    doc.timeline
        .mute_ranges
        .retain(|r| !legacy_recording_mute(r, duration));
    Ok(muted)
}

pub fn toggle_mute_recording_with_history(
    history: &mut CommandHistory,
    doc: &mut AxcutDocument,
) -> Result<bool> {
    let before = doc.clone();
    let muted = toggle_mute_recording(doc)?;
    history.push_snapshot(
        if muted {
            "Mute recording"
        } else {
            "Unmute recording"
        },
        before,
    );
    Ok(muted)
}

pub fn split_clip_with_history(
    history: &mut CommandHistory,
    doc: &mut AxcutDocument,
    selected: Option<&str>,
    timeline_sec: f64,
) -> Result<Option<CommandOutcome>> {
    let target = openscreen_core::commands::split_target(doc, selected, timeline_sec);
    let Some(clip_id) = target.map(str::to_owned) else {
        return Ok(None);
    };
    let outcome = history.apply(
        doc,
        DocumentCommand::SplitClip {
            clip_id,
            at_timeline_sec: timeline_sec,
        },
    )?;
    Ok(Some(outcome))
}

pub fn add_trim_with_history(
    history: &mut CommandHistory,
    doc: &mut AxcutDocument,
    start_sec: f64,
    end_sec: f64,
) -> Result<CommandOutcome> {
    let lo = start_sec.min(end_sec).max(0.0);
    let hi = start_sec.max(end_sec).max(lo + 0.25);
    history.apply(
        doc,
        DocumentCommand::TrimClip {
            // The core fans out raw spans to clip-local fragments.
            asset_id: None,
            clip_id: None,
            start_sec: lo,
            end_sec: hi,
            reason: Some("user-trim".to_string()),
        },
    )
}

pub fn add_zoom_with_history(
    history: &mut CommandHistory,
    doc: &mut AxcutDocument,
    start_sec: f64,
    end_sec: f64,
    depth: u8,
    cx: f64,
    cy: f64,
) -> Result<CommandOutcome> {
    let lo = start_sec.min(end_sec).max(0.0);
    let hi = start_sec.max(end_sec).max(lo + 0.5);
    history.apply(
        doc,
        DocumentCommand::AddZoomRegion {
            start_ms: lo * 1000.0,
            end_ms: hi * 1000.0,
            depth,
            cx,
            cy,
            clip_id: None,
        },
    )
}

pub fn add_text_annotation_with_history(
    history: &mut CommandHistory,
    doc: &mut AxcutDocument,
    start_sec: f64,
    end_sec: f64,
    text: &str,
    x_pct: f64,
    y_pct: f64,
) -> Result<CommandOutcome> {
    let lo = start_sec.min(end_sec).max(0.0);
    let hi = start_sec.max(end_sec).max(lo + 1.0);
    history.apply(
        doc,
        DocumentCommand::AddAnnotation {
            kind: AnnotationType::Text,
            start_ms: lo * 1000.0,
            end_ms: hi * 1000.0,
            content: text.to_string(),
            x: x_pct,
            y: y_pct,
            width: 28.0,
            height: 12.0,
        },
    )
}

pub fn move_zoom_focus(doc: &mut AxcutDocument, zoom_id: &str, cx: f64, cy: f64) -> bool {
    if let Some(z) = doc.zoom_ranges.iter_mut().find(|z| z.id == zoom_id) {
        z.focus.cx = cx.clamp(0.0, 1.0);
        z.focus.cy = cy.clamp(0.0, 1.0);
        return true;
    }
    false
}

/// Complete Linux Editor state shared across HeaderBar, Preview, Inspector, Timeline,
/// Transcript, Chat, and Dialogs.
pub struct LinuxEditorState {
    pub doc: AxcutDocument,
    pub history: CommandHistory,
    pub mode: EditorMode,
    pub theme: ThemeMode,
    pub locale: LocaleCatalog,
    pub dirty: bool,
    pub chat_open: bool,
    pub inspector_open: bool,
    pub active_facet: InspectorFacet,
    pub selection: Option<TimelineSelection>,
    pub clock: MasterAvClock,
    pub transport_clock: TransportClockMode,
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
            history: CommandHistory::default(),
            mode: EditorMode::Edit,
            theme,
            locale: LocaleCatalog::load_default(locale_code),
            dirty: false,
            chat_open: true,
            inspector_open: true,
            active_facet: InspectorFacet::Effects,
            selection: None,
            clock: MasterAvClock::default(),
            transport_clock: TransportClockMode::Timeline,
            timeline_zoom: 1.0,
            chat_messages: Vec::new(),
            layout_preset: LayoutPreset::PictureInPicture,
            preferences: LinuxPreferencesBundle::default(),
            export: ExportDialogState::default(),
        }
    }

    pub fn apply_command(&mut self, cmd: DocumentCommand) -> Result<CommandOutcome> {
        let outcome = self.history.apply(&mut self.doc, cmd)?;
        self.dirty = true;
        Ok(outcome)
    }

    pub fn undo(&mut self) -> Option<String> {
        let label = self.history.undo(&mut self.doc)?;
        self.dirty = true;
        Some(label)
    }

    pub fn redo(&mut self) -> Option<String> {
        let label = self.history.redo(&mut self.doc)?;
        self.dirty = true;
        Some(label)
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
            false,
            self.timeline_zoom,
        )
    }

    pub fn toggle_transport_clock(&mut self) -> TransportClockMode {
        self.transport_clock = self.transport_clock.toggled();
        self.transport_clock
    }

    pub fn transport_clock_readout(&self) -> TransportClockReadout {
        transport_clock_readout(&self.doc, self.clock.timeline_sec, self.transport_clock)
    }

    pub fn audio_plan(&self) -> AudioMixerPlan {
        resolve_audio_mix(
            &self.doc,
            self.clock.timeline_sec,
            self.clock.mute_recording,
        )
    }

    pub fn chat_budget(&self) -> CompactionBudget {
        budget_snapshot(&self.chat_messages, DEFAULT_BUDGET_TOKENS)
    }

    pub fn compact_chat(&mut self, summary: impl Into<String>) -> bool {
        let Some(split) = compaction_split_index(&self.chat_messages) else {
            return false;
        };
        self.chat_messages =
            apply_compaction(&self.chat_messages, split, summary.into(), now_iso8601());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutClip, AxcutTranscript, AxcutZoomRegion,
        RegionOrigin, ZoomFocus,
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
            inserted_speech: None,
            sound: None,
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
                    fragment_of: None,
                    id: "w1".into(),
                    segment_id: "s1".into(),
                    start_sec: 1.0,
                    end_sec: 1.6,
                    text: "Hello".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                    camera_requested: None,
                    keep_voice: false,
                },
                AxcutWord {
                    fragment_of: None,
                    id: "w2".into(),
                    segment_id: "s1".into(),
                    start_sec: 1.7,
                    end_sec: 2.3,
                    text: "world".into(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                    camera_requested: None,
                    keep_voice: false,
                },
            ],
        });
        doc
    }

    #[test]
    fn turned_clip_crop_moves_in_display_space_only_on_the_selected_copy() {
        let mut doc = sample_doc();
        let mut upright = doc.timeline.clips[0].clone();
        upright.crop_region = Some(AxcutClipCropRegion {
            x: 0.1,
            y: 0.2,
            width: 0.5,
            height: 0.3,
        });
        let mut turned = upright.clone();
        turned.id = "turned".into();
        turned.rotation = Some(180);
        doc.timeline.clips = vec![turned, upright.clone()];

        let shown = display_crop(&doc.timeline.clips[0]);
        assert!((shown.x - 0.4).abs() < 1e-9);
        assert!((shown.y - 0.5).abs() < 1e-9);
        assert_eq!(display_crop(&upright), upright.crop_region.unwrap());

        // The 2.5 editor moves a turned crop one step right and down.
        let moved = AxcutClipCropRegion {
            x: 0.41,
            y: 0.51,
            ..shown
        };
        assert!(set_clip_crop_region(&mut doc, "turned", moved, true));
        let stored = doc.timeline.clips[0].crop_region.unwrap();
        assert!((stored.x - 0.09).abs() < 1e-9, "{stored:?}");
        assert!((stored.y - 0.19).abs() < 1e-9);
        assert_eq!(doc.timeline.clips[1], upright);
        let reopened = display_crop(&doc.timeline.clips[0]);
        assert!((reopened.x - 0.41).abs() < 1e-9);
        assert!((reopened.y - 0.51).abs() < 1e-9);
        assert_eq!((reopened.width, reopened.height), (0.5, 0.3));

        // Toggling the orientation keeps the same pixels of the same source.
        let upright_view = reopened.rotated(180);
        assert!(set_clip_crop_region(
            &mut doc,
            "turned",
            upright_view,
            false
        ));
        assert_eq!(doc.timeline.clips[0].rotation, None);
        assert_eq!(doc.timeline.clips[0].crop_region.unwrap(), stored);
        assert!(set_clip_crop_region(&mut doc, "turned", FULL_FRAME, true));
        assert_eq!(doc.timeline.clips[0].rotation, Some(180));
        assert_eq!(doc.timeline.clips[0].crop_region, None);
    }

    #[test]
    fn narration_does_not_create_detached_audio_pills() {
        use openscreen_core::audio_live::{GENERATED_NARRATION, NARRATION};
        use openscreen_core::document::{AudioTrackKind, AxcutAudioTrack};
        let mut doc = sample_doc();
        for lane in ["legacy", NARRATION, GENERATED_NARRATION] {
            doc.audio_tracks.push(AxcutAudioTrack {
                id: lane.into(),
                track_id: Some(lane.into()),
                asset_id: "a1".into(),
                clip_id: Some("c1".into()),
                source_start_sec: Some(0.),
                source_end_sec: Some(1.),
                start_ms: 0.,
                end_ms: 1000.,
                kind: AudioTrackKind::Voiceover,
                duration_sec: 1.,
                offset_ms: 0,
                gain_db: 0.,
                loop_enabled: false,
                loop_start_sec: None,
                fade_in_ms: 0,
                fade_out_ms: 0,
                end_overflow_ms: None,
                muted: false,
                label: lane.into(),
                origin: RegionOrigin::User,
                level_keys: Vec::new(),
            });
        }
        let model = V4TimelineModel::build(&doc, 0., 1000., false, 1.);
        let ids: Vec<_> = model
            .pills
            .iter()
            .filter(|p| p.lane == TimelineTrackLane::AudioTrack)
            .map(|p| p.id.as_str())
            .collect();
        assert!(ids.is_empty(), "voices belong to Transcript: {ids:?}");
    }

    #[test]
    fn preview_resolves_the_visible_segment_after_a_cut_and_a_clip_change() {
        use crate::video_player::resolve_media_source_at;
        let mut doc = sample_doc();
        // These paths only need to exist for the resolver, no video decoder runs here.
        let first = std::env::current_exe().unwrap();
        let second = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        doc.assets[0].original_path = first.to_string_lossy().into_owned();
        let mut asset = doc.assets[0].clone();
        asset.id = "a2".into();
        asset.original_path = second.to_string_lossy().into_owned();
        doc.assets.push(asset);
        let mut clip = doc.timeline.clips[0].clone();
        clip.id = "c2".into();
        clip.asset_id = "a2".into();
        clip.timeline_start_sec = 12.;
        clip.timeline_end_sec = 24.;
        doc.timeline.clips.push(clip);
        doc.timeline
            .trim_ranges
            .push(openscreen_core::document::AxcutTrimRange {
                id: "cut".into(),
                asset_id: "a1".into(),
                clip_id: Some("c1".into()),
                start_sec: 2.,
                end_sec: 3.,
                reason: "test".into(),
                origin: RegionOrigin::User,
            });
        let (media, time) = resolve_media_source_at(&doc, 5.).unwrap();
        assert_eq!((media.screen_path, time), (first, 5.));
        let (media, time) = resolve_media_source_at(&doc, 17.).unwrap();
        assert_eq!((media.screen_path, time), (second, 5.));
    }

    #[test]
    fn six_facets_timeline_transcript_markdown_export_and_ai_loop() {
        assert_eq!(InspectorFacet::ALL.len(), 6);
        let mut state = LinuxEditorState::new(sample_doc(), ThemeMode::Dark, "ar");
        assert!(state.locale.rtl);

        // Chronological timeline stays strictly LTR even in RTL locales (`I18N-RTL-FA`).
        let tl = state.timeline_model(1032.0);
        assert!(!tl.rtl);
        assert!(tl.pills.len() >= 2);
        let seek_left = tl.sec_from_x(20.0 + 248.0, 1032.0);
        assert!((seek_left - 3.0).abs() < 0.05);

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

        // Export scene description (cutting w1 [1.0..1.6] splits the 12s clip into 2 segments)
        let scene = state.export.build_scene_for_export(&state.doc);
        assert_eq!(scene.output.width, 1920);
        assert_eq!(scene.clips.len(), 2);
    }

    #[test]
    fn recording_mute_follows_the_document_without_erasing_local_ranges() {
        let mut doc = sample_doc();
        let clean = doc.clone();
        let mut history = CommandHistory::default();
        let muted_at = |d: &AxcutDocument, t| resolve_audio_mix(d, t, false).primary_muted;
        let local = openscreen_core::document::AxcutRange {
            start_sec: 1.0,
            end_sec: 2.0,
            reason: "Passage".into(),
        };
        doc.timeline.mute_ranges.push(local.clone());
        assert!(!is_recording_muted(&doc));
        assert!(muted_at(&doc, 1.5));
        assert!(!muted_at(&doc, 3.0));

        for key in ["recordingMuted", "muteRecording"] {
            doc.legacy_editor = Some(serde_json::json!({ (key): true }));
            assert!(is_recording_muted(&doc));
            assert!(muted_at(&doc, 3.0));
            assert!(!toggle_mute_recording_with_history(&mut history, &mut doc).unwrap());
            assert!(!muted_at(&doc, 3.0));
            assert!(muted_at(&doc, 1.5));
            assert!(toggle_mute_recording_with_history(&mut history, &mut doc).unwrap());
            let saved = serde_json::to_string(&doc).unwrap();
            let reopened: AxcutDocument = serde_json::from_str(&saved).unwrap();
            assert_eq!(reopened.timeline.mute_ranges, vec![local.clone()]);
            assert!(muted_at(&reopened, 3.0));
            assert!(!muted_at(&clean, 3.0));
            history.undo(&mut doc).unwrap();
            assert!(!muted_at(&doc, 3.0));
            history.redo(&mut doc).unwrap();
            assert!(muted_at(&doc, 3.0));
        }

        // Earlier GTK builds recorded a whole-ruler mute as a range.
        doc.legacy_editor = None;
        doc.timeline
            .mute_ranges
            .push(openscreen_core::document::AxcutRange {
                start_sec: 0.0,
                end_sec: 12.0,
                reason: "Mute recording".into(),
            });
        assert!(is_recording_muted(&doc));
        assert!(!toggle_mute_recording_with_history(&mut history, &mut doc).unwrap());
        assert_eq!(doc.timeline.mute_ranges, vec![local]);
        assert!(!muted_at(&doc, 3.0));
    }

    #[test]
    fn command_history_undo_redo_and_timeline_edit_actions() {
        let mut doc = sample_doc();
        let mut hist = CommandHistory::default();
        assert!(!hist.can_undo());

        // Split clip at 5.0s via openscreen_core::commands::DocumentCommand::SplitClip
        assert!(split_clip_with_history(&mut hist, &mut doc, None, 5.0)
            .unwrap()
            .is_some());
        assert_eq!(doc.timeline.clips.len(), 2);
        assert!(hist.can_undo());

        // Add trim, zoom, annotation, muteRecording via CommandHistory
        add_trim_with_history(&mut hist, &mut doc, 1.0, 2.5).unwrap();
        add_zoom_with_history(&mut hist, &mut doc, 3.0, 6.0, 3, 0.25, 0.75).unwrap();
        add_text_annotation_with_history(&mut hist, &mut doc, 2.0, 4.0, "Tip", 20.0, 30.0).unwrap();
        assert!(toggle_mute_recording_with_history(&mut hist, &mut doc).unwrap());
        assert!(is_recording_muted(&doc));

        // Undo restores pre-mute state, Redo reapplies
        assert!(hist.undo(&mut doc).is_some());
        assert!(!is_recording_muted(&doc));
        assert!(hist.redo(&mut doc).is_some());
        assert!(is_recording_muted(&doc));
        // A single edit across a split leaves a source-anchored fragment on
        // each clip. Undo/redo must retain both and the previous zoom.
        assert_eq!(doc.zoom_ranges.len(), 3);
        let fragments: Vec<_> = doc.zoom_ranges.iter().filter(|z| z.depth == 3).collect();
        assert_eq!(fragments.len(), 2);
        for (index, (start, end)) in [(3000., 5000.), (5000., 6000.)].into_iter().enumerate() {
            let part = fragments[index];
            assert_eq!(part.clip_id.as_ref(), Some(&doc.timeline.clips[index].id));
            assert_eq!((part.start_ms, part.end_ms), (start, end));
        }
    }

    #[test]
    fn style_preset_writes_canonical_core_keys_with_zero_dead_keys_and_unit_scalars() {
        let mut doc = sample_doc();
        set_legacy_editor_field(
            &mut doc,
            "wallpaperGradient",
            serde_json::json!({ "angleDeg": 90.0, "stops": ["#000000", "#ffffff"] }),
        );
        let style = StylePresetAppearance {
            wallpaper_value: "/wallpapers/wallpaper3.jpg".to_string(),
            wallpaper_motion: openscreen_app::style_types::WallpaperMotionKind::Aurora,
            bg_blur_pct: 50.0,
            aspect_ratio: "Auto".to_string(),
            frame_style: openscreen_app::style_types::FrameStyleKind::Browser,
            frame_theme: openscreen_app::style_types::FrameThemeKind::Light,
            shadow_level: openscreen_app::style_types::ShadowLevelKind::Strong,
            padding_pct: 36.0,
            roundness_px: 18.0,
            motion_blur_pct: 40.0,
            cam_preset: openscreen_app::style_types::CamLayoutPreset::DualFrame,
            cam_shape: openscreen_app::style_types::CamMaskShape::Rectangle,
            cam_anchor: openscreen_app::style_types::CamAnchorKind::TopLeft,
            cam_size_pct: 28.0,
            cam_bg_mode: openscreen_app::style_types::CamBackgroundMode::Transparent,
            cam_shadow: openscreen_app::style_types::ShadowLevelKind::Light,
            cursor_theme: "prism-glow".to_string(),
            cursor_size: 3.2,
            cursor_smooth: true,
            cursor_3d: true,
            click_bounce: true,
            click_impact: true,
            loudness_preset: None,
            lut_preset: Some("teal-orange".to_string()),
            lut_custom_path: None,
            lut_intensity: 0.85,
        };
        apply_style_preset_to_doc(&mut doc, &style);
        let le = doc.legacy_editor.as_ref().unwrap().as_object().unwrap();

        // Canonical keys & types
        assert!(le.get("wallpaperGradient").is_none());
        assert_eq!(le["aspectRatio"], "auto");
        assert_eq!(le["frame"], "window");
        assert_eq!(le["frameTheme"], "light");
        assert_eq!(le["wallpaperMotion"], "aurora");
        assert!((le["backgroundBlur"].as_f64().unwrap() - 0.5).abs() < 1e-6);
        assert!((le["motionBlurAmount"].as_f64().unwrap() - 0.4).abs() < 1e-6);
        assert!((le["shadowIntensity"].as_f64().unwrap() - 0.9).abs() < 1e-6);
        assert_eq!(le["webcamLayoutPreset"], "dual-frame");
        assert_eq!(le["webcamMaskShape"], "rectangle");
        assert_eq!(le["webcamAnchor"], "top-left");
        assert_eq!(le["webcamBackgroundMode"], "transparent");
        assert!((le["webcamShadowIntensity"].as_f64().unwrap() - 0.3).abs() < 1e-6);
        assert_eq!(le["cursorTheme"], "prism-glow");
        assert_eq!(le["cursorModel3d"], true);
        assert!((le["cursorSmoothing"].as_f64().unwrap() - 0.3).abs() < 1e-6);
        assert!((le["cursorClickBounce"].as_f64().unwrap() - 1.0).abs() < 1e-6);
        assert_eq!(le["cursorClickImpact"], true);

        // Zero dead/wrong keys
        for dead in [
            "shadowLevel",
            "frameStyle",
            "motionBlur",
            "cameraPreset",
            "cameraShape",
            "cameraSize",
            "cameraBackgroundMode",
            "cursorSmooth",
        ] {
            assert!(
                le.get(dead).is_none(),
                "dead preset key `{dead}` must not be written"
            );
        }

        // Round-trip extraction matches canonical values
        let extracted = extract_style_preset_from_doc(&doc);
        assert_eq!(extracted.shadow_level, style.shadow_level);
        assert_eq!(extracted.cam_bg_mode, style.cam_bg_mode);
        assert_eq!(extracted.cam_anchor, style.cam_anchor);
        assert!(extracted.cursor_3d);
        assert!(extracted.cursor_smooth);
        assert!(extracted.click_bounce);
        assert!((extracted.bg_blur_pct - 50.0).abs() < 1e-4);
        assert!((extracted.motion_blur_pct - 40.0).abs() < 1e-4);
    }

    #[test]
    fn cursor_size_min_is_half_and_default_stays_3_6() {
        let mut doc = create_empty_document("p_cur", "Cursor Range", "2026-01-01T00:00:00Z");
        let mut style = extract_style_preset_from_doc(&doc);

        style.cursor_size = 3.6;
        apply_style_preset_to_doc(&mut doc, &style);
        assert!(
            (doc.legacy_editor.as_ref().unwrap()["cursorSize"]
                .as_f64()
                .unwrap()
                - 3.6)
                .abs()
                < 1e-5
        );
        assert!((extract_style_preset_from_doc(&doc).cursor_size - 3.6).abs() < 1e-5);

        style.cursor_size = 0.5;
        apply_style_preset_to_doc(&mut doc, &style);
        assert!(
            (doc.legacy_editor.as_ref().unwrap()["cursorSize"]
                .as_f64()
                .unwrap()
                - 0.5)
                .abs()
                < 1e-6
        );
        assert!((extract_style_preset_from_doc(&doc).cursor_size - 0.5).abs() < 1e-5);

        style.cursor_size = 0.1;
        apply_style_preset_to_doc(&mut doc, &style);
        assert!(
            (doc.legacy_editor.as_ref().unwrap()["cursorSize"]
                .as_f64()
                .unwrap()
                - 0.5)
                .abs()
                < 1e-6
        );

        // Legacy >10.0 px scale (25 px / 50 = 0.5x) also clamps cleanly to 0.5..=6.0.
        style.cursor_size = 25.0;
        apply_style_preset_to_doc(&mut doc, &style);
        assert!(
            (doc.legacy_editor.as_ref().unwrap()["cursorSize"]
                .as_f64()
                .unwrap()
                - 0.5)
                .abs()
                < 1e-6
        );

        style.cursor_size = 9.0;
        apply_style_preset_to_doc(&mut doc, &style);
        assert!(
            (doc.legacy_editor.as_ref().unwrap()["cursorSize"]
                .as_f64()
                .unwrap()
                - 6.0)
                .abs()
                < 1e-6
        );
    }

    #[test]
    fn export_render_fingerprint_reuses_unchanged_and_invalidates_on_setting_or_doc_change() {
        let mut doc = sample_doc();
        let mut state = ExportDialogState::default();
        let tmp = std::env::temp_dir().join(format!(
            "os_linux_fp_{}.mp4",
            openscreen_core::store::next_unique_id("fp")
        ));
        std::fs::write(&tmp, b"fake mp4").unwrap();

        let fp = state.current_render_fingerprint(&doc);
        assert!(!state.can_reuse_render(&doc));

        state.record_completed_render(fp.clone(), tmp.clone(), 12.0, 2.5);
        assert!(state.can_reuse_render(&doc));

        // Non-visual autosave timestamp updates must NOT invalidate cache.
        doc.project.updated_at = "2026-12-31T23:59:59Z".to_string();
        assert!(state.can_reuse_render(&doc));

        // Toggling Made with OpenScreen credit invalidates cache immediately.
        state.export_credit = true;
        assert!(!state.can_reuse_render(&doc));
        state.export_credit = false;
        assert!(state.can_reuse_render(&doc));

        // Changing quality or FPS invalidates cache immediately.
        state.quality = UiExportQuality::P720;
        assert!(!state.can_reuse_render(&doc));
        state.quality = UiExportQuality::P1080;
        assert!(state.can_reuse_render(&doc));

        // Visual document mutation invalidates cache immediately.
        doc.timeline.clips[0].timeline_end_sec = 9.5;
        assert!(!state.can_reuse_render(&doc));

        let _ = std::fs::remove_file(&tmp);
    }
}
