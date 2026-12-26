//! Caption settings, non-destructive per-segment translations, and transcript-derived
//! caption cues aligned with `src/lib/ai-edition/captions/`.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::document::{AxcutClip, AxcutDocument, AxcutTranscript};
use crate::scene::{SceneAnnotation, SceneAnnotationText};
use crate::transcript_ops::WordWindow;

pub const CAPTION_FONT_SIZE_MIN: f32 = 16.0;
pub const CAPTION_FONT_SIZE_MAX: f32 = 140.0;
pub const CAPTION_PLATE_OPACITY_MIN: f32 = 0.4;
pub const CAPTION_PLATE_OPACITY_MAX: f32 = 0.9;
pub const CAPTION_INSET_X_MAX: f32 = 25.0;
pub const CAPTION_INSET_Y_MAX: f32 = 50.0;
pub const CAPTION_WORDS_PER_LINE_MIN: usize = 1;
pub const CAPTION_WORDS_PER_LINE_MAX: usize = 12;
pub const CAPTION_Z_INDEX_BASE: i32 = 100_000;

const CAPTION_REFERENCE_FRAME_HEIGHT: f32 = 1080.0;
const CAPTION_LINE_HEIGHT_EM: f32 = 1.5;
const CAPTION_PLATE_PAD_Y_EM: f32 = 0.1;
const CAPTION_BOX_LINES: f32 = 3.0;
const CAPTION_LANDSCAPE_ASPECT: f32 = 1.5;

pub const CAPTION_STYLE_NAMES: &[&str] = &["classic", "bold", "minimal", "light"];
pub const VOCABULARY_MAX_CHARS: usize = 600;
const UNIT_BREAK_GAP_SEC: f64 = 0.6;
const UNIT_MAX_WORDS: usize = 40;
const MIN_TEXT_CONTRAST: f64 = 4.5;
const TEXT_PALETTE: &[&str] = &[
    "#ffffff", "#fde047", "#86efac", "#7dd3fc", "#111111", "#1d4ed8", "#b91c1c", "#166534",
];

fn default_font_size() -> f32 {
    48.0
}
fn default_font_family() -> String {
    "Inter".to_owned()
}
fn default_font_weight() -> String {
    "bold".to_owned()
}
fn default_color() -> String {
    "#ffffff".to_owned()
}
fn default_true() -> bool {
    true
}
fn default_bg_color() -> String {
    "#000000".to_owned()
}
fn default_bg_opacity() -> f32 {
    0.55
}
fn default_anchor_v() -> String {
    "bottom".to_owned()
}
fn default_anchor_h() -> String {
    "center".to_owned()
}
fn default_inset_x() -> f32 {
    10.0
}
fn default_inset_y() -> f32 {
    1.5
}
fn default_min_words() -> usize {
    2
}
fn default_max_words() -> usize {
    7
}
fn default_caption_lane() -> String {
    "recording".to_owned()
}

/// Persistent caption appearance and derivation settings (`legacyEditor.captions`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default = "default_caption_lane")]
    pub caption_lane: String,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    #[serde(default = "default_font_family")]
    pub font_family: String,
    #[serde(default = "default_font_weight")]
    pub font_weight: String,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default = "default_true")]
    pub background_enabled: bool,
    #[serde(default = "default_bg_color")]
    pub background_color: String,
    #[serde(default = "default_bg_opacity")]
    pub background_opacity: f32,
    #[serde(default = "default_anchor_v")]
    pub anchor_v: String,
    #[serde(default = "default_inset_y")]
    pub inset_y: f32,
    #[serde(default = "default_anchor_h")]
    pub anchor_h: String,
    #[serde(default = "default_inset_x")]
    pub inset_x: f32,
    #[serde(default = "default_min_words")]
    pub min_words_per_line: usize,
    #[serde(default = "default_max_words")]
    pub max_words_per_line: usize,
}

impl Default for CaptionSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            language: None,
            caption_lane: default_caption_lane(),
            font_size: default_font_size(),
            font_family: default_font_family(),
            font_weight: default_font_weight(),
            color: default_color(),
            background_enabled: true,
            background_color: default_bg_color(),
            background_opacity: default_bg_opacity(),
            anchor_v: default_anchor_v(),
            inset_y: default_inset_y(),
            anchor_h: default_anchor_h(),
            inset_x: default_inset_x(),
            min_words_per_line: default_min_words(),
            max_words_per_line: default_max_words(),
        }
    }
}

impl CaptionSettings {
    pub fn clamped(mut self) -> Self {
        self.font_size = self
            .font_size
            .clamp(CAPTION_FONT_SIZE_MIN, CAPTION_FONT_SIZE_MAX);
        self.background_opacity = self
            .background_opacity
            .clamp(CAPTION_PLATE_OPACITY_MIN, CAPTION_PLATE_OPACITY_MAX);
        self.inset_x = self.inset_x.clamp(0.0, CAPTION_INSET_X_MAX);
        self.inset_y = self.inset_y.clamp(0.0, CAPTION_INSET_Y_MAX);
        let min_w = self
            .min_words_per_line
            .clamp(CAPTION_WORDS_PER_LINE_MIN, CAPTION_WORDS_PER_LINE_MAX);
        let max_w = self
            .max_words_per_line
            .clamp(min_w, CAPTION_WORDS_PER_LINE_MAX);
        self.min_words_per_line = min_w;
        self.max_words_per_line = max_w;
        if self.anchor_v != "top" {
            self.anchor_v = "bottom".to_owned();
        }
        if !matches!(self.anchor_h.as_str(), "left" | "center" | "right") {
            self.anchor_h = "center".to_owned();
        }
        if self.caption_lane != "voiceover" {
            self.caption_lane = "recording".to_owned();
        }
        if self
            .language
            .as_deref()
            .is_some_and(|l| l.trim().is_empty())
        {
            self.language = None;
        }
        self
    }

    pub fn active_style_id(&self) -> Option<&'static str> {
        for &style_id in CAPTION_STYLE_NAMES {
            let mut candidate = self.clone();
            apply_named_caption_style(&mut candidate, style_id);
            if candidate.font_family.eq_ignore_ascii_case(&self.font_family)
                && candidate.font_weight == self.font_weight
                && (candidate.font_size - self.font_size).abs() < 0.25
                && candidate.color.eq_ignore_ascii_case(&self.color)
                && candidate.background_enabled == self.background_enabled
                && candidate
                    .background_color
                    .eq_ignore_ascii_case(&self.background_color)
                && (candidate.background_opacity - self.background_opacity).abs() < 0.02
            {
                return Some(style_id);
            }
        }
        None
    }

    pub fn background_css(&self) -> String {
        if !self.background_enabled {
            return "transparent".to_owned();
        }
        let raw = self.background_color.trim().trim_start_matches('#');
        if raw.len() == 6 {
            if let (Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&raw[0..2], 16),
                u8::from_str_radix(&raw[2..4], 16),
                u8::from_str_radix(&raw[4..6], 16),
            ) {
                return format!(
                    "rgba({r}, {g}, {b}, {:.2})",
                    self.background_opacity
                        .clamp(CAPTION_PLATE_OPACITY_MIN, CAPTION_PLATE_OPACITY_MAX)
                );
            }
        }
        format!(
            "rgba(0, 0, 0, {:.2})",
            self.background_opacity
                .clamp(CAPTION_PLATE_OPACITY_MIN, CAPTION_PLATE_OPACITY_MAX)
        )
    }
}

pub fn apply_named_caption_style(settings: &mut CaptionSettings, style_id: &str) {
    match style_id.trim().to_ascii_lowercase().as_str() {
        "bold" => {
            settings.font_family = "Oswald".to_owned();
            settings.font_weight = "bold".to_owned();
            settings.font_size = 60.0;
            settings.color = "#fde047".to_owned();
            settings.background_enabled = true;
            settings.background_color = "#000000".to_owned();
            settings.background_opacity = 0.85;
        }
        "minimal" => {
            settings.font_family = "Inter".to_owned();
            settings.font_weight = "normal".to_owned();
            settings.font_size = 40.0;
            settings.color = "#ffffff".to_owned();
            settings.background_enabled = true;
            settings.background_color = "#000000".to_owned();
            settings.background_opacity = 0.4;
        }
        "light" | "karaoke" => {
            settings.font_family = "Inter".to_owned();
            settings.font_weight = "bold".to_owned();
            settings.font_size = 48.0;
            settings.color = "#111111".to_owned();
            settings.background_enabled = true;
            settings.background_color = "#ffffff".to_owned();
            settings.background_opacity = 0.9;
        }
        _ => {
            // "classic"
            settings.font_family = "Inter".to_owned();
            settings.font_weight = "bold".to_owned();
            settings.font_size = 48.0;
            settings.color = "#ffffff".to_owned();
            settings.background_enabled = true;
            settings.background_color = "#000000".to_owned();
            settings.background_opacity = 0.55;
        }
    }
}

/// Named caption plate matching `captionPlateOf` in v2.5 (`none`, `dark`, `light`, `custom`).
pub fn caption_plate_of(settings: &CaptionSettings) -> &'static str {
    if !settings.background_enabled {
        return "none";
    }
    let color = settings.background_color.trim().to_ascii_lowercase();
    if color == "#000000" {
        "dark"
    } else if color == "#ffffff" {
        "light"
    } else {
        "custom"
    }
}

fn parse_rgb_hex(raw: &str) -> Option<(u8, u8, u8)> {
    let s = raw.trim().strip_prefix('#')?;
    if s.len() == 6 {
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        Some((r, g, b))
    } else if s.len() == 3 {
        let mut chars = s.chars();
        let d = |c: char| -> Option<u8> {
            let v = c.to_digit(16)? as u8;
            Some(v * 17)
        };
        Some((d(chars.next()?)?, d(chars.next()?)?, d(chars.next()?)?))
    } else {
        None
    }
}

fn relative_luminance((r, g, b): (u8, u8, u8)) -> f64 {
    let ch = |v: u8| {
        let c = f64::from(v) / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
}

fn contrast_ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Ensure caption text color meets WCAG 2 AA contrast against `plate_hex` (`textForPlate`).
pub fn text_color_for_plate(current_color: &str, plate_hex: &str) -> String {
    let Some(bg) = parse_rgb_hex(plate_hex) else {
        return current_color.to_owned();
    };
    if let Some(fg) = parse_rgb_hex(current_color) {
        if contrast_ratio(fg, bg) >= MIN_TEXT_CONTRAST {
            return current_color.to_owned();
        }
    }
    TEXT_PALETTE
        .iter()
        .copied()
        .max_by(|a, b| {
            let ra = parse_rgb_hex(a).map_or(0.0, |c| contrast_ratio(c, bg));
            let rb = parse_rgb_hex(b).map_or(0.0, |c| contrast_ratio(c, bg));
            ra.total_cmp(&rb)
        })
        .unwrap_or("#ffffff")
        .to_owned()
}

/// Apply a named caption plate (`none`, `dark`, `light`), adjusting text color for legibility.
pub fn apply_caption_plate(settings: &mut CaptionSettings, plate: &str) {
    match plate.trim().to_ascii_lowercase().as_str() {
        "none" => {
            settings.background_enabled = false;
        }
        "light" => {
            settings.background_enabled = true;
            settings.background_color = "#ffffff".to_owned();
            settings.color = text_color_for_plate(&settings.color, "#ffffff");
        }
        _ => {
            // "dark"
            settings.background_enabled = true;
            settings.background_color = "#000000".to_owned();
            settings.color = text_color_for_plate(&settings.color, "#000000");
        }
    }
}

/// A phrase-level translatable caption unit (`captionTranslationUnits` in v2.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionTranslationUnit {
    pub id: String,
    pub segment_ids: Vec<String>,
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
}

fn ends_sentence(text: &str) -> bool {
    let trimmed = text
        .trim_end()
        .trim_end_matches(['"', '\'', '\u{201d}', '\u{2019}', ')', ']']);
    trimmed.ends_with(['.', '!', '?', '\u{2026}', '\u{3002}', '\u{ff01}', '\u{ff1f}'])
}

/// Group a transcript's non-empty segments into stable phrase-level translation units (`u:<firstSegId>`).
pub fn caption_translation_units(transcript: &AxcutTranscript) -> Vec<CaptionTranslationUnit> {
    let mut segments: Vec<&crate::document::AxcutTranscriptSegment> = transcript
        .segments
        .iter()
        .filter(|s| !s.text.trim().is_empty())
        .collect();
    segments.sort_by(|a, b| {
        a.start_sec
            .total_cmp(&b.start_sec)
            .then_with(|| a.end_sec.total_cmp(&b.end_sec))
    });

    let mut units = Vec::new();
    let mut current: Option<CaptionTranslationUnit> = None;
    let mut word_count: usize = 0;

    for seg in segments {
        let text = seg.text.trim();
        let seg_words = text.split_whitespace().count();
        let should_start_new = match &current {
            None => true,
            Some(cur) => seg.start_sec - cur.end_sec >= UNIT_BREAK_GAP_SEC,
        };
        if should_start_new {
            if let Some(done) = current.take() {
                units.push(done);
            }
            current = Some(CaptionTranslationUnit {
                id: format!("u:{}", seg.id),
                segment_ids: vec![seg.id.clone()],
                start_sec: seg.start_sec,
                end_sec: seg.end_sec,
                text: text.to_owned(),
            });
            word_count = seg_words;
            continue;
        }
        if let Some(cur) = current.as_mut() {
            cur.segment_ids.push(seg.id.clone());
            cur.end_sec = cur.end_sec.max(seg.end_sec);
            cur.text.push(' ');
            cur.text.push_str(text);
            word_count += seg_words;
            if ends_sentence(&cur.text) || word_count >= UNIT_MAX_WORDS {
                if let Some(done) = current.take() {
                    units.push(done);
                }
                word_count = 0;
            }
        }
    }
    if let Some(done) = current {
        units.push(done);
    }
    units
}

/// Translation coverage `(translated, total)` for one asset and language layer.
pub fn translation_coverage(
    transcript: &AxcutTranscript,
    translations: &BTreeMap<String, CaptionTranslation>,
    language: &str,
) -> (usize, usize) {
    let units = caption_translation_units(transcript);
    let total = units.len();
    let done = translations
        .get(language)
        .and_then(|tr| tr.by_asset.get(&transcript.asset_id));
    let translated = units
        .iter()
        .filter(|u| {
            done.and_then(|m| m.get(&u.id))
                .is_some_and(|text| !text.trim().is_empty())
        })
        .count();
    (translated, total)
}

/// Non-destructive per-language translation entry stored in `legacyEditor.captionTranslations`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionTranslation {
    pub language: String,
    pub label: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// `assetId -> (segmentId -> translated text)`.
    #[serde(default)]
    pub by_asset: BTreeMap<String, BTreeMap<String, String>>,
}

pub fn read_caption_settings(doc: &AxcutDocument) -> CaptionSettings {
    let legacy = doc.legacy_editor.as_ref().and_then(Value::as_object);
    let raw = legacy
        .and_then(|m| m.get("captions").or_else(|| m.get("captionSettings")))
        .cloned();
    match raw.and_then(|v| serde_json::from_value::<CaptionSettings>(v).ok()) {
        Some(s) => s.clamped(),
        None => CaptionSettings::default(),
    }
}

pub fn write_caption_settings(doc: &mut AxcutDocument, settings: &CaptionSettings) {
    let clamped = settings.clone().clamped();
    let root = doc
        .legacy_editor
        .get_or_insert_with(|| Value::Object(Map::new()));
    if !root.is_object() {
        *root = Value::Object(Map::new());
    }
    if let Some(obj) = root.as_object_mut() {
        if let Ok(val) = serde_json::to_value(clamped) {
            obj.insert("captions".to_owned(), val);
        }
    }
}

pub fn read_caption_translations(doc: &AxcutDocument) -> BTreeMap<String, CaptionTranslation> {
    let Some(raw) = doc
        .legacy_editor
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|m| m.get("captionTranslations"))
    else {
        return BTreeMap::new();
    };
    serde_json::from_value::<BTreeMap<String, CaptionTranslation>>(raw.clone()).unwrap_or_default()
}

pub fn write_caption_translation(
    doc: &mut AxcutDocument,
    language: &str,
    label: &str,
    asset_id: &str,
    segments: BTreeMap<String, String>,
    model: Option<String>,
) {
    let mut map = read_caption_translations(doc);
    let entry = map
        .entry(language.to_owned())
        .or_insert_with(|| CaptionTranslation {
            language: language.to_owned(),
            label: label.to_owned(),
            updated_at: String::new(),
            model: None,
            by_asset: BTreeMap::new(),
        });
    entry.label = label.to_owned();
    entry.model = model;
    entry.updated_at = crate::store::now_iso8601();
    let asset_map = entry.by_asset.entry(asset_id.to_owned()).or_default();
    for (k, v) in segments {
        asset_map.insert(k, v);
    }
    store_translations_map(doc, &map);
}

pub fn delete_caption_translation(doc: &mut AxcutDocument, language: &str) {
    let mut map = read_caption_translations(doc);
    map.remove(language);
    store_translations_map(doc, &map);
    let mut settings = read_caption_settings(doc);
    if settings.language.as_deref() == Some(language) {
        settings.language = None;
        write_caption_settings(doc, &settings);
    }
}

fn store_translations_map(doc: &mut AxcutDocument, map: &BTreeMap<String, CaptionTranslation>) {
    let root = doc
        .legacy_editor
        .get_or_insert_with(|| Value::Object(Map::new()));
    if !root.is_object() {
        *root = Value::Object(Map::new());
    }
    if let Some(obj) = root.as_object_mut() {
        if let Ok(val) = serde_json::to_value(map) {
            obj.insert("captionTranslations".to_owned(), val);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CaptionBoxRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub vertical_align: String,
}

pub fn caption_box_rect(settings: &CaptionSettings, aspect_value: f32) -> CaptionBoxRect {
    let col_width: f32 = if aspect_value >= CAPTION_LANDSCAPE_ASPECT {
        68.0
    } else {
        90.0
    };
    let inset_y = settings.inset_y.clamp(0.0, CAPTION_INSET_Y_MAX);
    let inset_x = settings.inset_x.clamp(0.0, CAPTION_INSET_X_MAX);
    let lines = CAPTION_BOX_LINES * CAPTION_LINE_HEIGHT_EM;
    let plate = if settings.background_enabled {
        2.0 * CAPTION_PLATE_PAD_Y_EM
    } else {
        0.0
    };
    let capacity_pct = ((settings.font_size.clamp(12.0, 200.0) * (lines + plate))
        / CAPTION_REFERENCE_FRAME_HEIGHT)
        * 100.0;
    let height = capacity_pct.clamp(10.0, (100.0 - inset_y).max(10.0));
    let width = if settings.anchor_h == "center" {
        col_width
    } else {
        col_width.min(100.0 - inset_x)
    };
    let x = match settings.anchor_h.as_str() {
        "left" => inset_x,
        "right" => 100.0 - inset_x - width,
        _ => (100.0 - width) * 0.5,
    };
    let y = if settings.anchor_v == "top" {
        inset_y
    } else {
        100.0 - inset_y - height
    };
    CaptionBoxRect {
        x,
        y,
        width,
        height,
        vertical_align: settings.anchor_v.clone(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CaptionCue {
    pub id: String,
    pub clip_index: Option<usize>,
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
}

#[derive(Debug, Clone)]
struct TimedToken {
    clip_index: Option<usize>,
    start_sec: f64,
    end_sec: f64,
    text: String,
}

fn collect_transcript_map(doc: &AxcutDocument) -> HashMap<&str, &AxcutTranscript> {
    let mut map = HashMap::new();
    for t in &doc.transcripts {
        map.insert(t.asset_id.as_str(), t);
    }
    if doc.schema_version < 4 {
        if let Some(t) = doc.transcript.as_ref() {
            map.entry(t.asset_id.as_str()).or_insert(t);
        }
    }
    map
}

fn segment_words_match_text(
    transcript: &AxcutTranscript,
    seg: &crate::document::AxcutTranscriptSegment,
) -> bool {
    let mut seg_words = transcript
        .words
        .iter()
        .filter(|w| w.segment_id == seg.id)
        .peekable();
    if seg_words.peek().is_none() {
        return true;
    }
    let mut seg_tokens = seg.text.split_whitespace();
    let mut word_tokens = seg_words.flat_map(|w| w.text.split_whitespace());
    loop {
        match (seg_tokens.next(), word_tokens.next()) {
            (Some(a), Some(b)) if a == b => continue,
            (None, None) => return true,
            _ => return false,
        }
    }
}

fn transcript_tokens_for_window(
    transcript: &AxcutTranscript,
    translations: &BTreeMap<String, CaptionTranslation>,
    lang: Option<&str>,
    window: WordWindow,
    clip_index: Option<usize>,
    timeline_offset_sec: f64,
) -> Vec<TimedToken> {
    let translated_segs = lang
        .and_then(|code| translations.get(code))
        .and_then(|tr| tr.by_asset.get(&transcript.asset_id));

    let (win_start_sec, win_end_sec) = window.bounds();
    let visible = |a, b| window.includes(a, b);
    let tokens_for_segment = |out: &mut Vec<TimedToken>, text: &str, a: f64, b: f64| {
        let count = text.split_whitespace().count().max(1) as f64;
        let step = (b - a).max(0.05) / count;
        for (i, word) in text.split_whitespace().enumerate() {
            let start = a + i as f64 * step;
            let end = start + step;
            if visible(start, end) {
                out.push(TimedToken {
                    clip_index,
                    start_sec: start.max(win_start_sec) + timeline_offset_sec,
                    end_sec: end.min(win_end_sec) + timeline_offset_sec,
                    text: word.to_owned(),
                });
            }
        }
    };
    let mut out = Vec::new();
    if let Some(tr_map) = translated_segs {
        // Emit unit-level translations (`u:<firstSegId>`) first, then legacy per-segment
        // translations (`seg.id`), falling back word-by-word for untranslated passages.
        let mut covered_segments = std::collections::HashSet::new();
        let seg_by_id: HashMap<&str, &crate::document::AxcutTranscriptSegment> = transcript
            .segments
            .iter()
            .map(|s| (s.id.as_str(), s))
            .collect();
        for unit in caption_translation_units(transcript) {
            if let Some(tr_text) = tr_map.get(&unit.id) {
                let text = tr_text.trim();
                let words_ok = unit.segment_ids.iter().all(|sid| {
                    seg_by_id
                        .get(sid.as_str())
                        .is_none_or(|s| segment_words_match_text(transcript, s))
                });
                if text.is_empty()
                    || unit.end_sec <= win_start_sec
                    || unit.start_sec >= win_end_sec
                    || !words_ok
                {
                    continue;
                }
                for sid in unit.segment_ids {
                    covered_segments.insert(sid);
                }
                tokens_for_segment(&mut out, text, unit.start_sec, unit.end_sec);
            }
        }
        for seg in &transcript.segments {
            if covered_segments.contains(seg.id.as_str()) {
                continue;
            }
            if let Some(tr_text) = tr_map.get(&seg.id) {
                let text = tr_text.trim();
                if text.is_empty()
                    || seg.end_sec <= win_start_sec
                    || seg.start_sec >= win_end_sec
                    || !segment_words_match_text(transcript, seg)
                {
                    continue;
                }
                covered_segments.insert(seg.id.clone());
                tokens_for_segment(&mut out, text, seg.start_sec, seg.end_sec);
            }
        }
        for word in &transcript.words {
            if covered_segments.contains(word.segment_id.as_str()) {
                continue;
            }
            let text = word.text.trim();
            if text.is_empty() || !visible(word.start_sec, word.end_sec) {
                continue;
            }
            out.push(TimedToken {
                clip_index,
                start_sec: word.start_sec.max(win_start_sec) + timeline_offset_sec,
                end_sec: word.end_sec.min(win_end_sec) + timeline_offset_sec,
                text: text.to_owned(),
            });
        }
        out.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
        return out;
    }

    if !transcript.words.is_empty() {
        for word in &transcript.words {
            let text = word.text.trim();
            if text.is_empty() || !visible(word.start_sec, word.end_sec) {
                continue;
            }
            out.push(TimedToken {
                clip_index,
                start_sec: word.start_sec.max(win_start_sec) + timeline_offset_sec,
                end_sec: word.end_sec.min(win_end_sec) + timeline_offset_sec,
                text: text.to_owned(),
            });
        }
    } else {
        for seg in &transcript.segments {
            let text = seg.text.trim();
            if text.is_empty()
                || seg.end_sec <= win_start_sec
                || seg.start_sec >= win_end_sec
            {
                continue;
            }
            tokens_for_segment(&mut out, text, seg.start_sec, seg.end_sec);
        }
    }
    out.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    out
}

fn caption_clips(doc: &AxcutDocument) -> Vec<AxcutClip> {
    let clips = crate::scene::resolve_visible_clips(doc);
    if clips.is_empty() {
        // A transcript-only document may have no video on disk. A fully
        // trimmed clip must still stay hidden.
        crate::timeline::resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges)
    } else {
        clips
    }
}

pub fn derive_caption_cues(doc: &AxcutDocument, settings: &CaptionSettings) -> Vec<CaptionCue> {
    let settings = settings.clone().clamped();
    let transcripts = collect_transcript_map(doc);
    if transcripts.is_empty() {
        return Vec::new();
    }
    let translations = read_caption_translations(doc);
    let lang = settings.language.as_deref();
    let mut cues = Vec::new();

    if settings.caption_lane == "voiceover" && crate::transcript_ops::has_voiceover_lane(doc) {
        let kept = crate::timeline::kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges);
        let speeds = crate::audio_live::doc_speed_spans(doc);
        let raw = |out| crate::timeline::playback_to_raw_in_spans(&kept, out, &speeds);
        for piece in crate::audio_live::voiceover_pieces(doc, &kept, &speeds) {
            let Some(tr) = transcripts.get(piece.track.asset_id.as_str()) else { continue };
            let tokens = transcript_tokens_for_window(
                tr, &translations, lang, WordWindow::Voiceover(piece.source),
                None, piece.start_sec - piece.source.start_sec,
            );
            let first = cues.len();
            append_caption_lines(tokens, &settings, &mut cues);
            let stop = piece.start_sec + (piece.source.end_sec - piece.source.start_sec);
            for cue in &mut cues[first..] {
                cue.start_sec = raw(cue.start_sec);
                cue.end_sec = raw(cue.end_sec.min(stop));
            }
        }
        cues.retain(|c| c.end_sec > c.start_sec);
        cues.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    } else {
        for (idx, clip) in caption_clips(doc).iter().enumerate() {
            let Some(tr) = transcripts.get(clip.asset_id.as_str()) else { continue };
            let start = clip.source_start_sec;
            let end = clip.source_end_sec
                .unwrap_or(start + (clip.timeline_end_sec - clip.timeline_start_sec).max(0.1));
            // Already clipped by occurrence. Reapplying source-wide trims
            // would also hide that word on every duplicate.
            let tokens = transcript_tokens_for_window(
                tr, &translations, lang, WordWindow::Recording(start, end), Some(idx), 0.,
            );
            append_caption_lines(tokens, &settings, &mut cues);
        }
    }

    // Fix slight overlaps within the same clip_index.
    for i in 1..cues.len() {
        if cues[i - 1].clip_index == cues[i].clip_index && cues[i - 1].end_sec > cues[i].start_sec {
            cues[i - 1].end_sec = cues[i].start_sec.max(cues[i - 1].start_sec + 0.02);
        }
    }
    cues
}

fn append_caption_lines(
    tokens: Vec<TimedToken>, settings: &CaptionSettings, cues: &mut Vec<CaptionCue>,
) {
    const PAUSE_BREAK_SEC: f64 = 0.28;
    let max_words = settings.max_words_per_line.max(1);
    let min_words = settings.min_words_per_line.clamp(1, max_words);
    let mut bucket: Vec<TimedToken> = Vec::new();

    let flush = |bucket: &mut Vec<TimedToken>, cues: &mut Vec<CaptionCue>| {
        if bucket.is_empty() {
            return;
        }
        let first = bucket.first().unwrap();
        let last = bucket.last().unwrap();
        let text = bucket
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        cues.push(CaptionCue {
            id: format!("cap_cue_{}", cues.len() + 1),
            clip_index: first.clip_index,
            start_sec: first.start_sec.max(0.0),
            end_sec: last.end_sec.max(first.start_sec + 0.05),
            text,
        });
        bucket.clear();
    };

    for tok in tokens {
        if let Some(prev) = bucket.last() {
            let pause = tok.start_sec - prev.end_sec;
            let ends_sentence = prev.text.ends_with(['.', '!', '?']) && bucket.len() >= min_words;
            if pause > PAUSE_BREAK_SEC || bucket.len() >= max_words || ends_sentence {
                flush(&mut bucket, cues);
            }
        }
        bucket.push(tok);
    }
    flush(&mut bucket, cues);
}

/// Unanchored legacy cues live on the ruler. Assign each overlap to the
/// actual clip occurrence so an identical source on a duplicate stays clear.
pub(crate) fn scene_caption_cues(
    doc: &AxcutDocument, settings: &CaptionSettings, visible: &[AxcutClip],
) -> Vec<CaptionCue> {
    let cues = derive_caption_cues(doc, settings);
    if cues.iter().all(|c| c.clip_index.is_some()) {
        return cues;
    }
    let mut result = Vec::new();
    for (i, clip) in visible.iter().enumerate() {
        let span = crate::timeline::segment_raw_span_sec(clip, &doc.timeline.clips);
        for cue in &cues {
            let start = span.start_sec.max(cue.start_sec);
            let end = span.end_sec.min(cue.end_sec);
            if end > start {
                result.push(CaptionCue {
                    id: format!("{}_{}", cue.id, i),
                    clip_index: Some(i),
                    start_sec: clip.source_start_sec + (start - span.start_sec),
                    end_sec: clip.source_start_sec + (end - span.start_sec),
                    text: cue.text.clone(),
                });
            }
        }
    }
    result
}

/// Live previews address the raw ruler. Scene annotations use the original
/// source-local cues instead, since the renderer already applies each edit.
pub fn raw_caption_cues(doc: &AxcutDocument, settings: &CaptionSettings) -> Vec<CaptionCue> {
    let mut cues = derive_caption_cues(doc, settings);
    let windows: Vec<_> = caption_clips(doc)
        .iter()
        .map(|clip| {
            let span = crate::timeline::segment_raw_span_sec(clip, &doc.timeline.clips);
            (span.start_sec - clip.source_start_sec, span.end_sec)
        })
        .collect();
    for cue in &mut cues {
        if let Some(&(offset, end)) = cue.clip_index.and_then(|i| windows.get(i)) {
            cue.start_sec += offset;
            cue.end_sec = (cue.end_sec + offset).min(end);
        }
    }
    cues
}

pub fn caption_cues_to_scene_annotations(
    cues: &[CaptionCue],
    settings: &CaptionSettings,
    aspect_value: f32,
) -> Vec<SceneAnnotation> {
    let settings = settings.clone().clamped();
    if !settings.enabled || cues.is_empty() {
        return Vec::new();
    }
    let box_rect = caption_box_rect(&settings, aspect_value);
    let bg_css = settings.background_css();
    let font_size_rel = settings.font_size / CAPTION_REFERENCE_FRAME_HEIGHT;

    cues.iter()
        .enumerate()
        .map(|(idx, cue)| SceneAnnotation {
            id: cue.id.clone(),
            clip_index: cue.clip_index,
            start_sec: cue.start_sec,
            end_sec: cue.end_sec,
            kind: "text".to_owned(),
            space: Some("frame".to_owned()),
            x: (box_rect.x / 100.0).clamp(0.0, 1.0),
            y: (box_rect.y / 100.0).clamp(0.0, 1.0),
            w: (box_rect.width / 100.0).clamp(0.05, 1.0),
            h: (box_rect.height / 100.0).clamp(0.05, 1.0),
            z_index: CAPTION_Z_INDEX_BASE + idx as i32,
            animation: None,
            text: Some(SceneAnnotationText {
                content: cue.text.clone(),
                color: settings.color.clone(),
                background_color: bg_css.clone(),
                font_size_rel,
                font_family: settings.font_family.clone(),
                font_weight: settings.font_weight.clone(),
                font_style: "normal".to_owned(),
                text_decoration: "none".to_owned(),
                text_align: settings.anchor_h.clone(),
                vertical_align: Some(box_rect.vertical_align.clone()),
                animation: None,
            }),
            image_path: None,
            figure: None,
            blur: None,
        })
        .collect()
}

pub fn active_caption_cue_at(cues: &[CaptionCue], doc_sec: f64) -> Option<&CaptionCue> {
    cues.iter()
        .find(|c| doc_sec >= c.start_sec && doc_sec <= c.end_sec)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleFormat {
    Srt,
    Vtt,
}

/// Format seconds as an SRT (`HH:MM:SS,mmm`) or WebVTT (`HH:MM:SS.mmm`) timestamp.
pub fn format_subtitle_timestamp(sec: f64, fmt: SubtitleFormat) -> String {
    let clamped_ms = if sec.is_finite() && sec > 0.0 {
        (sec * 1000.0).round() as u64
    } else {
        0
    };
    let hours = clamped_ms / 3_600_000;
    let mins = (clamped_ms / 60_000) % 60;
    let secs = (clamped_ms / 1_000) % 60;
    let millis = clamped_ms % 1_000;
    let sep = match fmt {
        SubtitleFormat::Srt => ',',
        SubtitleFormat::Vtt => '.',
    };
    format!("{hours:02}:{mins:02}:{secs:02}{sep}{millis:03}")
}

/// Serialize the document's active captions into a valid SRT or WebVTT file.
///
/// Honors `lang` override (or `read_caption_settings(doc).language`), skips trimmed words,
/// and projects multi-clip cues onto contiguous timeline seconds.
pub fn format_subtitle_file(doc: &AxcutDocument, lang: Option<&str>, fmt: SubtitleFormat) -> String {
    let mut settings = read_caption_settings(doc);
    if let Some(code) = lang {
        let trimmed = code.trim();
        settings.language = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
    }
    let cues = raw_caption_cues(doc, &settings);
    // Resolve the cut list once for the file. The same projection as the
    // transport handles partial speed regions, repeated takes and legacy data.
    let kept = crate::timeline::kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges);
    let speeds = crate::audio_live::doc_speed_spans(doc);
    let playback = |raw| crate::timeline::playback_position_and_duration(&kept, raw, &speeds).0;

    let mut out = String::new();
    if fmt == SubtitleFormat::Vtt {
        out.push_str("WEBVTT\n\n");
    }
    let mut number = 0;
    for cue in cues {
        let start_sec = playback(cue.start_sec);
        let end_sec = playback(cue.end_sec);
        if (end_sec * 1000.).round() <= (start_sec * 1000.).round() {
            continue;
        }
        if fmt == SubtitleFormat::Srt {
            number += 1;
            out.push_str(&format!("{number}\n"));
        }
        out.push_str(&format!(
            "{} --> {}\n{}\n\n",
            format_subtitle_timestamp(start_sec, fmt),
            format_subtitle_timestamp(end_sec, fmt),
            cue.text.trim()
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{
        create_empty_document, AxcutAsset, AxcutClip, AxcutTranscriptSegment, AxcutTrimRange, AxcutWord,
        RegionOrigin, TranscriptSegmentKind,
    };

    fn sample_doc_with_transcript() -> AxcutDocument {
        let mut doc = create_empty_document("cap_test", "Captions", "2026-12-12T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: crate::document::AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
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
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "Take".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.transcripts.push(AxcutTranscript {
            asset_id: "a1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "seg1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.5,
                end_sec: 3.0,
                text: "Hello world from native captions".into(),
                word_ids: vec!["w1".into(), "w2".into(), "w3".into(), "w4".into(), "w5".into()],
            }],
            words: vec![
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w1".into(), segment_id: "seg1".into(), start_sec: 0.5, end_sec: 0.9, text: "Hello".into(), original_text: None, source: None },
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w2".into(), segment_id: "seg1".into(), start_sec: 0.95, end_sec: 1.3, text: "world".into(), original_text: None, source: None },
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w3".into(), segment_id: "seg1".into(), start_sec: 1.35, end_sec: 1.7, text: "from".into(), original_text: None, source: None },
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w4".into(), segment_id: "seg1".into(), start_sec: 1.75, end_sec: 2.2, text: "native".into(), original_text: None, source: None },
                AxcutWord { fragment_of: None, keep_voice: false, camera_requested: None, id: "w5".into(), segment_id: "seg1".into(), start_sec: 2.25, end_sec: 2.9, text: "captions".into(), original_text: None, source: None },
            ],
        });
        doc
    }

    #[test]
    fn caption_cues_respect_trims_and_translations_and_scene_annotations() {
        let mut doc = sample_doc_with_transcript();
        let mut settings = CaptionSettings {
            enabled: true,
            max_words_per_line: 3,
            ..Default::default()
        };
        write_caption_settings(&mut doc, &settings);

        let cues = derive_caption_cues(&doc, &settings);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "Hello world from");
        assert_eq!(cues[1].text, "native captions");

        // Adding a translation substitutes text without modifying the transcript SSOT.
        let mut segs = BTreeMap::new();
        segs.insert("seg1".to_owned(), "Bonjour monde entier".to_owned());
        write_caption_translation(&mut doc, "fr", "Français", "a1", segs, Some("gpt".into()));
        settings.language = Some("fr".to_owned());
        write_caption_settings(&mut doc, &settings);

        let fr_cues = derive_caption_cues(&doc, &settings);
        assert_eq!(fr_cues.len(), 1);
        assert_eq!(fr_cues[0].text, "Bonjour monde entier");

        let anns = caption_cues_to_scene_annotations(&fr_cues, &settings, 16.0 / 9.0);
        assert_eq!(anns.len(), 1);
        assert_eq!(anns[0].space.as_deref(), Some("frame"));
        assert_eq!(anns[0].kind, "text");
        assert_eq!(anns[0].text.as_ref().unwrap().content, "Bonjour monde entier");
    }

    #[test]
    fn captions_and_srt_follow_the_trimmed_occurrence_and_compressed_clock() {
        let mut doc = sample_doc_with_transcript();
        let mut copy = doc.timeline.clips[0].clone();
        copy.id = "c2".into();
        copy.timeline_start_sec = 10.;
        copy.timeline_end_sec = 20.;
        doc.timeline.clips.push(copy);
        doc.timeline.trim_ranges.push(crate::document::AxcutTrimRange {
            id: "trim1".into(),
            asset_id: "a1".into(),
            clip_id: Some(doc.timeline.clips[0].id.clone()),
            start_sec: 0.,
            end_sec: 1.35,
            reason: "cut".into(),
            origin: RegionOrigin::User,
        });
        let srt = format_subtitle_file(&doc, None, SubtitleFormat::Srt);
        assert_eq!(srt.matches("Hello").count(), 1);
        assert!(srt.contains("00:00:09,150 -->"), "{srt}");
        let hello_occurrences = |project: &AxcutDocument| {
            derive_caption_cues(project, &CaptionSettings::default())
                .into_iter()
                .filter(|cue| cue.text.contains("Hello"))
                .map(|cue| cue.clip_index)
                .collect::<Vec<_>>()
        };
        assert_eq!(hello_occurrences(&doc), [Some(1)]);
        doc.timeline.trim_ranges[0].clip_id = Some("c2".into());
        assert_eq!(hello_occurrences(&doc), [Some(0)]);
        let vtt = format_subtitle_file(&doc, None, SubtitleFormat::Vtt);
        assert_eq!(vtt.matches("Hello").count(), 1);
        assert!(vtt.contains("00:00:00.500 -->"), "{vtt}");
        doc.timeline.trim_ranges[0].clip_id = None;
        doc.timeline.trim_ranges[0].end_sec = 10.;
        assert!(derive_caption_cues(&doc, &CaptionSettings::default()).is_empty());
        assert!(format_subtitle_file(&doc, None, SubtitleFormat::Srt).is_empty());
    }

    #[test]
    fn legacy_voiceover_captions_follow_speech_while_the_screen_speeds_up() {
        // v2.5.0 #1657. Recorded words follow the picture. Independent
        // voiceovers are mixed at 1x, even when both use the same timestamps.
        let mut doc = sample_doc_with_transcript();
        let mut speech = doc.transcripts[0].clone();
        speech.asset_id = "aud".into();
        speech.words.truncate(1);
        speech.words[0].start_sec = 4.;
        speech.words[0].end_sec = 6.;
        doc.transcripts.push(speech);
        doc.audio_tracks = serde_json::from_value(serde_json::json!([{
            "id":"old","assetId":"aud","kind":"voiceover","startMs":0,"endMs":9000,"durationSec":9
        }])).unwrap();
        doc.timeline.speed_ranges.push(crate::document::AxcutRange {
            start_sec: 0., end_sec: 6., reason: "2.00×".into(),
        });
        let settings = CaptionSettings {
            enabled: true, caption_lane: "voiceover".into(), ..Default::default()
        };
        write_caption_settings(&mut doc, &settings);
        let srt = format_subtitle_file(&doc, None, SubtitleFormat::Srt);
        assert!(srt.contains("00:00:04,000 --> 00:00:06,000"), "{srt}");
        let preview = raw_caption_cues(&doc, &settings);
        assert!(active_caption_cue_at(&preview, 5.).is_none());
        assert_eq!(active_caption_cue_at(&preview, 8.).unwrap().text, "Hello");
        let scene = crate::scene::build_scene_description(
            &doc, crate::scene::SceneOutput { width: 640, height: 360, fps: Some(30.) },
        );
        assert_eq!(scene.annotations.len(), 1);
        let cue = &scene.annotations[0];
        assert_eq!((cue.clip_index, cue.start_sec, cue.end_sec), (Some(0), 7., 9.));
    }

    #[test]
    fn legacy_take_skips_a_cut_and_uses_the_file_offset_across_clip_anchors() {
        let mut doc = sample_doc_with_transcript();
        let mut copy = doc.timeline.clips[0].clone();
        doc.timeline.clips[0].source_end_sec = Some(5.);
        doc.timeline.clips[0].timeline_end_sec = 5.;
        copy.id = "copy".into();
        copy.timeline_start_sec = 5.;
        copy.source_end_sec = Some(5.);
        doc.timeline.clips.push(copy);
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: "gap".into(), asset_id: "a1".into(), clip_id: Some("c1".into()),
            start_sec: 2., end_sec: 3., reason: "cut".into(), origin: RegionOrigin::User,
        });
        doc.timeline.speed_ranges.push(crate::document::AxcutRange {
            start_sec: 0., end_sec: 5., reason: "2.00×".into(),
        });
        let mut track = doc.assets[0].clone();
        track.id = "old".into();
        track.original_path = "take.wav".into();
        doc.assets.push(track);
        doc.audio_tracks = serde_json::from_value(serde_json::json!([
            {"id":"a","trackId":"vo","clipId":"c1","assetId":"old","kind":"voiceover",
             "startMs":0,"endMs":5000,"sourceStartSec":0,"sourceEndSec":5,"offsetMs":500,"fadeInMs":100},
            {"id":"b","trackId":"vo","clipId":"copy","assetId":"old","kind":"voiceover",
             "startMs":5000,"endMs":9500,"sourceStartSec":0,"sourceEndSec":4.5,"offsetMs":5500,"fadeOutMs":100}
        ])).unwrap();
        let mut tr = doc.transcripts[0].clone();
        tr.asset_id = "old".into();
        tr.words.truncate(4);
        for (word, (start, end)) in tr.words.iter_mut().zip([
            (1.25, 1.75), (2., 2.4), (2.8, 3.2), (4.75, 5.75),
        ]) {
            word.start_sec = start;
            word.end_sec = end;
        }
        doc.transcripts.push(tr);
        let settings = CaptionSettings {
            enabled: true, caption_lane: "voiceover".into(), ..Default::default()
        };
        write_caption_settings(&mut doc, &settings);
        // The first piece ends at output 1.0, truncating Hello. The take
        // resumes at file 3.5 and does not restart at the duplicate's head.
        let srt = format_subtitle_file(&doc, None, SubtitleFormat::Srt);
        assert_eq!(srt, "1\n00:00:00,750 --> 00:00:01,000\nHello\n\n2\n00:00:02,250 --> 00:00:03,250\nnative\n\n");
        let preview = raw_caption_cues(&doc, &settings);
        assert_eq!(active_caption_cue_at(&preview, 5.5).unwrap().text, "native");
        let words = crate::transcript_ops::build_transcript_words(&doc, "voiceover");
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].text, "Hello");
        assert_eq!(words[0].timeline_start_sec, 1.5);
        assert_eq!(words[1].timeline_start_sec, 5.25);
        let mix = crate::audio_live::resolve_audio_mix(&doc, 5.5, true);
        assert_eq!(mix.tracks.len(), 1);
        assert_eq!(mix.tracks[0].source_time_sec, 5.);
        let scene = crate::scene::build_scene_description(
            &doc, crate::scene::SceneOutput { width: 640, height: 360, fps: Some(30.) },
        );
        assert_eq!(scene.annotations[1].clip_index, Some(2));
        assert_eq!(scene.annotations[1].start_sec, 0.25);
        let tracks: Vec<_> = scene.audio_tracks.iter().map(|t| {
            (t.start_sec, t.trim_start_sec, t.trim_end_sec, t.fade_in_sec, t.fade_out_sec)
        }).collect();
        assert_eq!(tracks, [(0., 0.5, Some(1.5), 0.1, 0.), (1., 3.5, Some(10.), 0., 0.1)]);
    }

    #[test]
    fn subtitles_follow_speeds_across_cuts_and_duplicate_occurrences() {
        let mut doc = sample_doc_with_transcript();
        let mut copy = doc.timeline.clips[0].clone();
        copy.id = "second".into();
        copy.timeline_start_sec = 10.;
        copy.timeline_end_sec = 20.;
        doc.timeline.clips.push(copy);
        doc.timeline.trim_ranges.push(AxcutTrimRange {
            id: "gap".into(), asset_id: "a1".into(), clip_id: Some("c1".into()),
            start_sec: 4., end_sec: 6., reason: "cut".into(), origin: RegionOrigin::User,
        });
        doc.timeline.speed_ranges.push(crate::document::AxcutRange {
            start_sec: 0., end_sec: 10., reason: "2.00×".into(),
        });
        let preview = raw_caption_cues(&doc, &CaptionSettings::default());
        assert_eq!(preview.len(), 2);
        assert_eq!(preview[1].start_sec, 10.5);
        assert!(active_caption_cue_at(&preview, 8.5).is_none());
        assert!(active_caption_cue_at(&preview, 10.5).is_some());
        let srt = format_subtitle_file(&doc, None, SubtitleFormat::Srt);
        assert!(srt.contains("00:00:00,250 --> 00:00:01,450"), "{srt}");
        assert!(srt.contains("00:00:04,500 --> 00:00:06,900"), "{srt}");
        // Legacy imports can carry speed regions only in the editor settings.
        doc.timeline.speed_ranges.clear();
        doc.legacy_editor = Some(serde_json::json!({"speedRegions":[
            {"startMs": 0, "endMs": 10000, "speed": 2.0},
            {"startMs": 11000, "endMs": 12000, "speed": 0.5}
        ]}));
        let vtt = format_subtitle_file(&doc, None, SubtitleFormat::Vtt);
        assert!(vtt.contains("00:00:00.250 --> 00:00:01.450"), "{vtt}");
        assert!(vtt.contains("00:00:04.500 --> 00:00:07.900"), "{vtt}");
    }

    #[test]
    fn format_subtitle_file_exports_valid_srt_and_vtt_with_language() {
        let mut doc = sample_doc_with_transcript();
        let settings = CaptionSettings {
            enabled: true,
            max_words_per_line: 3,
            ..Default::default()
        };
        write_caption_settings(&mut doc, &settings);

        let srt = format_subtitle_file(&doc, None, SubtitleFormat::Srt);
        assert!(srt.starts_with("1\n00:00:00,500 --> 00:00:01,700\nHello world from\n\n"));
        assert!(srt.contains("2\n00:00:01,750 --> 00:00:02,900\nnative captions\n\n"));

        let vtt = format_subtitle_file(&doc, None, SubtitleFormat::Vtt);
        assert!(vtt.starts_with("WEBVTT\n\n00:00:00.500 --> 00:00:01.700\nHello world from\n\n"));
        assert!(vtt.contains("00:00:01.750 --> 00:00:02.900\nnative captions\n\n"));

        let mut segs = BTreeMap::new();
        segs.insert("seg1".to_owned(), "Hola mundo".to_owned());
        write_caption_translation(&mut doc, "es", "Español", "a1", segs, None);
        let es_srt = format_subtitle_file(&doc, Some("es"), SubtitleFormat::Srt);
        assert!(es_srt.contains("Hola mundo"));
    }

    #[test]
    fn direct_word_edit_immediately_overrides_stale_segment_translation_in_captions() {
        let mut doc = sample_doc_with_transcript();
        let mut settings = CaptionSettings {
            enabled: true,
            language: Some("fr".to_owned()),
            max_words_per_line: 8,
            ..Default::default()
        };
        write_caption_settings(&mut doc, &settings);
        let mut segs = BTreeMap::new();
        segs.insert("seg1".to_owned(), "Bonjour monde entier".to_owned());
        write_caption_translation(&mut doc, "fr", "Français", "a1", segs, None);

        let before = derive_caption_cues(&doc, &settings);
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].text, "Bonjour monde entier");

        // Direct word edit without rebuilding segment.text or touching translations:
        // live caption derivation MUST reflect the edited transcript immediately.
        doc.transcripts[0].words[1].text = "galaxie".to_owned();
        let visible = caption_clips(&doc);
        let after = derive_caption_cues(&doc, &settings);
        let scene_after = scene_caption_cues(&doc, &settings, &visible);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].text, "Hello galaxie from native captions");
        assert_eq!(scene_after, after);

        // Erasing a word directly also updates immediately (split at the resulting pause).
        doc.transcripts[0].words.remove(2);
        let after_delete = derive_caption_cues(&doc, &settings);
        let joined = after_delete
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(joined, "Hello galaxie native captions");
        assert_eq!(scene_caption_cues(&doc, &settings, &visible), after_delete);

        // Switching back to original language stays in sync as well.
        settings.language = None;
        let orig_joined = derive_caption_cues(&doc, &settings)
            .into_iter()
            .map(|c| c.text)
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(orig_joined, "Hello galaxie native captions");
    }

    #[test]
    fn caption_plate_contrast_and_unit_level_translations_roundtrip() {
        let mut settings = CaptionSettings::default();
        assert_eq!(caption_plate_of(&settings), "dark");
        apply_caption_plate(&mut settings, "light");
        assert_eq!(caption_plate_of(&settings), "light");
        assert_eq!(settings.background_color, "#ffffff");
        // White text on light plate must automatically switch to a high-contrast dark color.
        assert_ne!(settings.color.to_ascii_lowercase(), "#ffffff");
        apply_caption_plate(&mut settings, "none");
        assert_eq!(caption_plate_of(&settings), "none");
        assert!(!settings.background_enabled);

        let mut doc = sample_doc_with_transcript();
        let units = caption_translation_units(&doc.transcripts[0]);
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].id, "u:seg1");

        let mut map = BTreeMap::new();
        map.insert(units[0].id.clone(), "Bonjour depuis les sous-titres".to_owned());
        write_caption_translation(&mut doc, "fr", "Français", "a1", map, None);
        let trs = read_caption_translations(&doc);
        assert!(!trs["fr"].updated_at.is_empty());
        assert_eq!(translation_coverage(&doc.transcripts[0], &trs, "fr"), (1, 1));

        let cues = derive_caption_cues(
            &doc,
            &CaptionSettings {
                enabled: true,
                language: Some("fr".to_owned()),
                max_words_per_line: 8,
                ..Default::default()
            },
        );
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "Bonjour depuis les sous-titres");
    }
}
