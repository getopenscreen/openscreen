//! Pure domain math & style helpers shared across Windows, Linux, and macOS frontends.
//!
//! Zero I/O, zero platform dependencies, zero per-frame allocation. Every formula mirrors
//! the canonical v2.5 specification (`gradientBuilder.ts`, `outputFormat.ts`, `projectDefaults.ts`)
//! and approved V3 refinements (`orbit` zoom auto-focus, free-aspect `0.15` webcam crop).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::{
    AxcutAsset, AxcutClip, AxcutDocument, AxcutZoomRegion, LayoutPreset, Rotation3DPreset,
    ZoomFocusMode,
};
use crate::scene::{auto_format_aspect, parse_aspect_ratio_token, SceneFrame};

/// Fallback output frame when a document has no usable asset dimensions at all.
const FALLBACK_OUTPUT_DIMS: (u32, u32) = (1920, 1080);

/// Minimum normalized width/height for free-aspect webcam cropping (`0.15`).
pub const WEBCAM_FREE_MIN_CROP_SIZE: f64 = 0.15;

/// Canonical default `webcamRoundness` for `"square"` mask shape (`projectDefaults.ts`).
pub const DEFAULT_WEBCAM_ROUNDNESS_SQUARE: f64 = 0.7;

/// Canonical default `webcamRoundness` for `"rectangle"` mask shape (`projectDefaults.ts`).
pub const DEFAULT_WEBCAM_ROUNDNESS_RECTANGLE: f64 = 0.4;

/// Normalize a 3-digit or 6-digit hex color string (with or without leading `#`)
/// to canonical lowercase `"#rrggbb"`.
pub fn normalize_hex(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let body = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if body.len() == 3 && body.chars().all(|c| c.is_ascii_hexdigit()) {
        let mut out = String::with_capacity(7);
        out.push('#');
        for ch in body.chars() {
            let lc = ch.to_ascii_lowercase();
            out.push(lc);
            out.push(lc);
        }
        Some(out)
    } else if body.len() == 6 && body.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("#{}", body.to_ascii_lowercase()))
    } else {
        None
    }
}

fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let norm = normalize_hex(hex)?;
    let n = u32::from_str_radix(&norm[1..], 16).ok()?;
    Some((
        ((n >> 16) & 0xff) as u8,
        ((n >> 8) & 0xff) as u8,
        (n & 0xff) as u8,
    ))
}

fn parse_hex_u32(hex: &str) -> Option<u32> {
    let norm = normalize_hex(hex)?;
    u32::from_str_radix(&norm[1..], 16).ok()
}

fn rgb_to_hex(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// A CSS colour (`#rgb`, `#rrggbb`, `rgb()`, `rgba()`) as `#rrggbb`, opacity dropped: what a colour
/// picker shows for it. `None` for `transparent` and anything unreadable.
pub fn opaque_hex(css: &str) -> Option<String> {
    let css = css.trim();
    if css.starts_with('#') {
        return normalize_hex(css);
    }
    let (name, rest) = css.split_once('(')?;
    if !matches!(name.trim(), "rgb" | "rgba") {
        return None;
    }
    let mut channels = rest.trim_end_matches(')').split(',').map(|c| c.trim().parse::<f32>().ok());
    let mut channel = || channels.next().flatten().map(|v| v.round().clamp(0.0, 255.0) as u8);
    let (r, g, b) = (channel()?, channel()?, channel()?);
    let alpha = channels.next().flatten().unwrap_or(1.0);
    (alpha > 0.0).then(|| rgb_to_hex(r, g, b))
}

fn hex_to_hsl(hex: &str) -> (f32, f32, f32) {
    let (r8, g8, b8) = parse_hex_rgb(hex).unwrap_or((16, 185, 129));
    let r = r8 as f32 / 255.0;
    let g = g8 as f32 / 255.0;
    let b = b8 as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-6 {
        return (0.0, 0.0, l * 100.0);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if (max - r).abs() <= 1e-6 {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) * 60.0
    } else if (max - g).abs() <= 1e-6 {
        ((b - r) / d + 2.0) * 60.0
    } else {
        ((r - g) / d + 4.0) * 60.0
    };
    (
        h.rem_euclid(360.0),
        (s * 100.0).clamp(0.0, 100.0),
        (l * 100.0).clamp(0.0, 100.0),
    )
}

fn hsl_to_hex(h: f32, s: f32, l: f32) -> String {
    let h = h.rem_euclid(360.0);
    let sat = (s / 100.0).clamp(0.0, 1.0);
    let lig = (l / 100.0).clamp(0.0, 1.0);
    let a = sat * lig.min(1.0 - lig);
    let ch = |k: f32| -> u8 {
        let p = (k + h / 30.0).rem_euclid(12.0);
        let v = lig - a * (p - 3.0).min(9.0 - p).clamp(-1.0, 1.0);
        (v * 255.0).round().clamp(0.0, 255.0) as u8
    };
    rgb_to_hex(ch(0.0), ch(8.0), ch(4.0))
}

/// Exact v2.5 `oneColorGradient` (`src/lib/gradientBuilder.ts:10-22`):
/// `135deg`, lightness clamped to `[35, 85]`, `+18°` hue turn, `±12` lightness step.
pub fn one_color_gradient(hex: &str) -> String {
    const ANGLE_DEG: i32 = 135;
    const L_MIN: f32 = 35.0;
    const L_MAX: f32 = 85.0;
    const HUE_TURN: f32 = 18.0;
    const LIGHTNESS_STEP: f32 = 12.0;

    let (h, s, l) = hex_to_hsl(hex);
    let from = l.clamp(L_MIN, L_MAX);
    let to = if from - LIGHTNESS_STEP >= L_MIN {
        from - LIGHTNESS_STEP
    } else {
        from + LIGHTNESS_STEP
    };
    format!(
        "linear-gradient({ANGLE_DEG}deg, {}, {})",
        hsl_to_hex(h, s, from),
        hsl_to_hex((h + HUE_TURN).rem_euclid(360.0), s, to)
    )
}

/// Parsed CSS `linear-gradient(...)` angle (degrees in `[0, 360)`) and first/last RGB stops.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradientStops {
    pub angle_deg: f32,
    pub start_rgb: u32,
    pub end_rgb: u32,
}

/// Parse a CSS `linear-gradient(...)` angle (default `135.0`) and first/last hex color stops.
pub fn parse_css_gradient_stops_and_angle(css: &str) -> Option<GradientStops> {
    let trimmed = css.trim();
    let inner = trimmed
        .strip_prefix("linear-gradient(")
        .and_then(|s| s.strip_suffix(')'))?;
    let mut angle_deg = 135.0_f32;
    let mut stops = Vec::new();
    for (idx, part) in inner.split(',').enumerate() {
        let p = part.trim();
        if idx == 0 && !p.starts_with('#') {
            let lower = p.to_ascii_lowercase();
            if let Some(d) = lower
                .strip_suffix("deg")
                .and_then(|s| s.trim().parse::<f32>().ok())
            {
                if d.is_finite() {
                    angle_deg = d.rem_euclid(360.0);
                    continue;
                }
            }
        }
        if let Some(tok) = p.split_whitespace().next() {
            if tok.starts_with('#') {
                if let Some(u) = parse_hex_u32(tok) {
                    stops.push(u);
                }
            }
        }
    }
    if stops.len() >= 2 {
        Some(GradientStops {
            angle_deg,
            start_rgb: stops[0],
            end_rgb: *stops.last().unwrap_or(&stops[0]),
        })
    } else {
        None
    }
}

/// Exact v2.5 `gradientSeedColor` (`src/lib/gradientBuilder.ts:25-28`):
/// returns the lowercase `#rrggbb` of the gradient's first hex stop.
pub fn gradient_seed_color(css: &str) -> Option<String> {
    let parsed = parse_css_gradient_stops_and_angle(css)?;
    Some(format!("#{:06x}", parsed.start_rgb))
}

/// One distinct reduced native shape present on the timeline (`collectNativeFormats`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeFormatEntry {
    pub token: String,
    pub ratio: f64,
    pub width: u32,
    pub height: u32,
    pub clip_count: usize,
}

/// Whether the format can be filled with a cursor-following window, and if not, why.
/// Exact mirror of v2.5 `src/lib/ai-edition/document/outputFormat.ts:229`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FormatFillAvailability {
    None,
    Mixed,
    Layout,
    Frame,
    Available,
}

impl FormatFillAvailability {
    pub const fn is_available(self) -> bool {
        matches!(self, Self::Available)
    }
}

/// Combined output-format summary returned by [`os_document_output_format_info_json`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputFormatInfo {
    pub native_formats: Vec<NativeFormatEntry>,
    pub auto_dims: Option<(u32, u32)>,
    pub format_fill_availability: FormatFillAvailability,
    pub is_auto_available: bool,
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a.max(1)
}

fn to_even_px(value: f64) -> u32 {
    (((value / 2.0).round() * 2.0) as i64).max(2) as u32
}

fn to_aspect_ratio_token(width: u32, height: u32) -> Option<String> {
    if width == 0 || height == 0 {
        return None;
    }
    let g = gcd(width, height);
    Some(format!("{}:{}", width / g, height / g))
}

fn clip_effective_dims(
    clip: &AxcutClip,
    assets_by_id: &HashMap<&str, &AxcutAsset>,
) -> Option<(u32, u32)> {
    let asset = assets_by_id.get(clip.asset_id.as_str())?;
    let video = asset.video.as_ref()?;
    if video.width == 0 || video.height == 0 {
        return None;
    }
    let (cw, ch) = match clip.crop_region {
        Some(crop) => (
            if crop.width.is_finite() {
                crop.width.clamp(0.01, 1.0)
            } else {
                1.0
            },
            if crop.height.is_finite() {
                crop.height.clamp(0.01, 1.0)
            } else {
                1.0
            },
        ),
        None => (1.0, 1.0),
    };
    Some((
        to_even_px(video.width as f64 * cw),
        to_even_px(video.height as f64 * ch),
    ))
}

fn clip_has_camera(clip: &AxcutClip, assets_by_id: &HashMap<&str, &AxcutAsset>) -> bool {
    if let Some(meta) = clip.inserted_speech.as_ref() {
        return meta.has_generated_webcam();
    }
    assets_by_id
        .get(clip.asset_id.as_str())
        .and_then(|a| a.camera_track.as_ref())
        .is_some_and(|ct| ct.visible && !ct.source_path.trim().is_empty())
}

fn resolve_clip_layout_preset(
    clip: &AxcutClip,
    assets_by_id: &HashMap<&str, &AxcutAsset>,
    doc_preset: &str,
) -> &'static str {
    if let Some(forced) = clip.forced_layout_preset() {
        return forced.as_str();
    }
    if !clip_has_camera(clip, assets_by_id) {
        return LayoutPreset::NoWebcam.as_str();
    }
    match doc_preset.trim().to_ascii_lowercase().as_str() {
        "dual-frame" => LayoutPreset::DualFrame.as_str(),
        "vertical-stack" => LayoutPreset::VerticalStack.as_str(),
        "camera-only" => LayoutPreset::CameraOnly.as_str(),
        "no-webcam" => LayoutPreset::NoWebcam.as_str(),
        _ => LayoutPreset::PictureInPicture.as_str(),
    }
}

fn is_block_layout_preset(preset: &str) -> bool {
    matches!(preset, "dual-frame" | "vertical-stack")
}

fn parse_frame_token(raw: &str) -> SceneFrame {
    match raw.trim().to_ascii_lowercase().as_str() {
        "window" => SceneFrame::Window,
        "window-light" => SceneFrame::WindowLight,
        "window-dark" => SceneFrame::WindowDark,
        "laptop" => SceneFrame::Laptop,
        "phone" => SceneFrame::Phone,
        "monitor" => SceneFrame::Monitor,
        _ => SceneFrame::None,
    }
}

fn doc_aspect_ratio_token(doc: &AxcutDocument) -> String {
    doc.legacy_editor
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|m| m.get("aspectRatio"))
        .and_then(Value::as_str)
        .unwrap_or("auto")
        .trim()
        .to_ascii_lowercase()
}

fn doc_layout_preset(doc: &AxcutDocument) -> String {
    let legacy = doc.legacy_editor.as_ref().and_then(Value::as_object);
    let show_webcam = legacy
        .and_then(|m| m.get("showWebcam"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    legacy
        .and_then(|m| m.get("webcamLayoutPreset"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_else(|| {
            if show_webcam {
                LayoutPreset::PictureInPicture.as_str().to_owned()
            } else {
                LayoutPreset::NoWebcam.as_str().to_owned()
            }
        })
}

fn doc_frame(doc: &AxcutDocument) -> SceneFrame {
    doc.legacy_editor
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|m| m.get("frame"))
        .and_then(Value::as_str)
        .map(parse_frame_token)
        .unwrap_or(SceneFrame::None)
}

fn doc_padding_pct(doc: &AxcutDocument) -> f32 {
    doc.legacy_editor
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|m| m.get("padding"))
        .and_then(Value::as_f64)
        .unwrap_or(50.0)
        .clamp(0.0, 100.0) as f32
}

/// Enumerate distinct effective (post-crop) native shapes across timeline clips,
/// ordered by most clips first, then largest pixel area, then token lexicographically.
pub fn collect_native_formats(doc: &AxcutDocument) -> Vec<NativeFormatEntry> {
    let assets_by_id: HashMap<&str, &AxcutAsset> =
        doc.assets.iter().map(|a| (a.id.as_str(), a)).collect();
    let mut by_token: HashMap<String, NativeFormatEntry> = HashMap::new();

    for clip in &doc.timeline.clips {
        let Some((width, height)) = clip_effective_dims(clip, &assets_by_id) else {
            continue;
        };
        let Some(token) = to_aspect_ratio_token(width, height) else {
            continue;
        };
        if let Some(existing) = by_token.get_mut(&token) {
            existing.clip_count += 1;
            if (width as u64) * (height as u64)
                > (existing.width as u64) * (existing.height as u64)
            {
                existing.width = width;
                existing.height = height;
            }
        } else {
            by_token.insert(
                token.clone(),
                NativeFormatEntry {
                    token,
                    ratio: width as f64 / height as f64,
                    width,
                    height,
                    clip_count: 1,
                },
            );
        }
    }

    let mut out: Vec<NativeFormatEntry> = by_token.into_values().collect();
    out.sort_by(|a, b| {
        b.clip_count
            .cmp(&a.clip_count)
            .then_with(|| {
                ((b.width as u64) * (b.height as u64)).cmp(&((a.width as u64) * (a.height as u64)))
            })
            .then_with(|| a.token.cmp(&b.token))
    });
    out
}

/// Whether `"auto"` format is offered (exact v2.5 `isAutoFormatAvailable`):
/// every clip with known dimensions must share the same effective ratio and resolved layout.
pub fn is_auto_format_available(doc: &AxcutDocument) -> bool {
    let assets_by_id: HashMap<&str, &AxcutAsset> =
        doc.assets.iter().map(|a| (a.id.as_str(), a)).collect();
    let doc_preset = doc_layout_preset(doc);
    let mut compositions: HashSet<String> = HashSet::new();

    for clip in &doc.timeline.clips {
        let Some((w, h)) = clip_effective_dims(clip, &assets_by_id) else {
            continue;
        };
        let token = to_aspect_ratio_token(w, h).unwrap_or_default();
        let layout = resolve_clip_layout_preset(clip, &assets_by_id, &doc_preset);
        compositions.insert(format!("{token}|{layout}"));
    }
    compositions.len() <= 1
}

/// Compute the even-pixel output dimensions resolved by `"auto"` framing (`outputFormat.ts`).
/// Returns `None` if no clip or asset has usable positive dimensions.
pub fn auto_format_dims(doc: &AxcutDocument) -> Option<(u32, u32)> {
    let assets_by_id: HashMap<&str, &AxcutAsset> =
        doc.assets.iter().map(|a| (a.id.as_str(), a)).collect();

    let mut largest: Option<(u32, u32)> = None;
    let mut first: Option<(&AxcutClip, (u32, u32))> = None;

    for clip in &doc.timeline.clips {
        let Some(dims) = clip_effective_dims(clip, &assets_by_id) else {
            continue;
        };
        let area = (dims.0 as u64) * (dims.1 as u64);
        if largest.is_none_or(|b| area > (b.0 as u64) * (b.1 as u64)) {
            largest = Some(dims);
        }
        if first.is_none_or(|(fc, _)| clip.timeline_start_sec < fc.timeline_start_sec) {
            first = Some((clip, dims));
        }
    }

    let reference = largest.or_else(|| {
        doc.assets
            .iter()
            .filter_map(|a| a.video.as_ref())
            .filter(|v| v.width > 0 && v.height > 0)
            .max_by_key(|v| (v.width as u64) * (v.height as u64))
            .map(|v| (v.width, v.height))
    })?;

    let ref_dims = if reference.0 > 0 && reference.1 > 0 {
        reference
    } else {
        FALLBACK_OUTPUT_DIMS
    };

    let doc_preset = doc_layout_preset(doc);
    let preset = first
        .map(|(fc, _)| resolve_clip_layout_preset(fc, &assets_by_id, &doc_preset))
        .unwrap_or(LayoutPreset::NoWebcam.as_str());
    let screen_dims = first.map(|(_, d)| d).unwrap_or(ref_dims);
    let ratio = auto_format_aspect(
        (screen_dims.0 as f32, screen_dims.1 as f32),
        preset,
        doc_frame(doc),
        doc_padding_pct(doc),
    ) as f64;
    if !ratio.is_finite() || ratio <= 0.0 {
        return None;
    }

    let long_side = to_even_px(ref_dims.0.max(ref_dims.1) as f64);
    let (w, h) = if ratio >= 1.0 {
        (long_side, to_even_px(long_side as f64 / ratio))
    } else {
        (to_even_px(long_side as f64 * ratio), long_side)
    };
    Some((w, h))
}

/// Exact v2.5 `formatFillAvailability` gating (`outputFormat.ts:231-257`):
/// requires a fixed aspect ratio, a single distinct effective clip shape across the timeline,
/// relative aspect diff >= 1%, non-block camera layout, and `frame == "none"`.
pub fn format_fill_availability(doc: &AxcutDocument) -> FormatFillAvailability {
    let aspect_token = doc_aspect_ratio_token(doc);
    if aspect_token.is_empty() || aspect_token == "auto" || aspect_token == "native" {
        return FormatFillAvailability::None;
    }
    let Some(target_ratio) = parse_aspect_ratio_token(&aspect_token) else {
        return FormatFillAvailability::None;
    };
    if !target_ratio.is_finite() || target_ratio <= 0.0 {
        return FormatFillAvailability::None;
    }

    let assets_by_id: HashMap<&str, &AxcutAsset> =
        doc.assets.iter().map(|a| (a.id.as_str(), a)).collect();
    let doc_preset = doc_layout_preset(doc);
    let mut shapes: HashSet<String> = HashSet::new();
    let mut block_layout = false;

    for clip in &doc.timeline.clips {
        let Some((w, h)) = clip_effective_dims(clip, &assets_by_id) else {
            continue;
        };
        if let Some(tok) = to_aspect_ratio_token(w, h) {
            shapes.insert(tok);
        }
        let preset = resolve_clip_layout_preset(clip, &assets_by_id, &doc_preset);
        if is_block_layout_preset(preset) {
            block_layout = true;
        }
    }

    if shapes.len() > 1 {
        return FormatFillAvailability::Mixed;
    }
    let Some(shape) = shapes.into_iter().next() else {
        return FormatFillAvailability::None;
    };
    let Some(shape_ratio) = parse_aspect_ratio_token(&shape) else {
        return FormatFillAvailability::None;
    };
    // Within 1%: e.g. 1366x768 reads as 16:9 to the eye.
    if ((shape_ratio / target_ratio) - 1.0).abs() < 0.01 {
        return FormatFillAvailability::None;
    }
    if block_layout {
        return FormatFillAvailability::Layout;
    }
    if doc_frame(doc) != SceneFrame::None {
        return FormatFillAvailability::Frame;
    }
    FormatFillAvailability::Available
}

/// Build the full [`OutputFormatInfo`] snapshot for `doc`.
pub fn output_format_info(doc: &AxcutDocument) -> OutputFormatInfo {
    OutputFormatInfo {
        native_formats: collect_native_formats(doc),
        auto_dims: auto_format_dims(doc),
        format_fill_availability: format_fill_availability(doc),
        is_auto_available: is_auto_format_available(doc),
    }
}

/// Apply a 3D zoom rotation preset, enforcing approved V3 refinement `v3_zoom_orbit_auto_focus`:
/// selecting `Orbit` always switches `focus_mode` to `Some(ZoomFocusMode::Auto)`.
pub fn apply_zoom_rotation_preset(zoom: &mut AxcutZoomRegion, preset: Option<Rotation3DPreset>) {
    zoom.rotation_preset = preset;
    if preset == Some(Rotation3DPreset::Orbit) {
        zoom.focus_mode = Some(ZoomFocusMode::Auto);
    }
}

/// Normalized free-aspect webcam crop rectangle (`[0, 1]` on both axes).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NormalizedCropRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Default for NormalizedCropRect {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        }
    }
}

/// Eight interactive handles for free-aspect webcam crop resizing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CropHandle {
    N,
    S,
    E,
    W,
    Nw,
    Ne,
    Sw,
    Se,
}

/// Clamp a free-aspect webcam crop rectangle into `[0, 1]` with minimum side [`WEBCAM_FREE_MIN_CROP_SIZE`].
pub fn clamp_free_webcam_crop(rect: NormalizedCropRect) -> NormalizedCropRect {
    let w = if rect.width.is_finite() {
        rect.width.clamp(WEBCAM_FREE_MIN_CROP_SIZE, 1.0)
    } else {
        1.0
    };
    let h = if rect.height.is_finite() {
        rect.height.clamp(WEBCAM_FREE_MIN_CROP_SIZE, 1.0)
    } else {
        1.0
    };
    let x = if rect.x.is_finite() {
        rect.x.clamp(0.0, (1.0 - w).max(0.0))
    } else {
        0.0
    };
    let y = if rect.y.is_finite() {
        rect.y.clamp(0.0, (1.0 - h).max(0.0))
    } else {
        0.0
    };
    NormalizedCropRect {
        x,
        y,
        width: w,
        height: h,
    }
}

/// Resize a free-aspect webcam crop rectangle by `(dx, dy)` using the specified handle,
/// keeping the opposite edge(s) anchored and enforcing [`WEBCAM_FREE_MIN_CROP_SIZE`].
pub fn resize_free_webcam_crop(
    start: NormalizedCropRect,
    handle: CropHandle,
    dx: f64,
    dy: f64,
) -> NormalizedCropRect {
    let s = clamp_free_webcam_crop(start);
    let dx = if dx.is_finite() { dx } else { 0.0 };
    let dy = if dy.is_finite() { dy } else { 0.0 };
    let min_sz = WEBCAM_FREE_MIN_CROP_SIZE;

    let mut x1 = s.x;
    let mut y1 = s.y;
    let mut x2 = s.x + s.width;
    let mut y2 = s.y + s.height;

    match handle {
        CropHandle::W | CropHandle::Nw | CropHandle::Sw => {
            x1 = (x1 + dx).clamp(0.0, (x2 - min_sz).max(0.0));
        }
        CropHandle::E | CropHandle::Ne | CropHandle::Se => {
            x2 = (x2 + dx).clamp((x1 + min_sz).min(1.0), 1.0);
        }
        CropHandle::N | CropHandle::S => {}
    }

    match handle {
        CropHandle::N | CropHandle::Nw | CropHandle::Ne => {
            y1 = (y1 + dy).clamp(0.0, (y2 - min_sz).max(0.0));
        }
        CropHandle::S | CropHandle::Sw | CropHandle::Se => {
            y2 = (y2 + dy).clamp((y1 + min_sz).min(1.0), 1.0);
        }
        CropHandle::E | CropHandle::W => {}
    }

    clamp_free_webcam_crop(NormalizedCropRect {
        x: x1,
        y: y1,
        width: x2 - x1,
        height: y2 - y1,
    })
}

/// Pan a free-aspect webcam crop rectangle inside `[0, 1]` without changing its dimensions.
pub fn pan_free_webcam_crop(start: NormalizedCropRect, dx: f64, dy: f64) -> NormalizedCropRect {
    let s = clamp_free_webcam_crop(start);
    let dx = if dx.is_finite() { dx } else { 0.0 };
    let dy = if dy.is_finite() { dy } else { 0.0 };
    NormalizedCropRect {
        x: (s.x + dx).clamp(0.0, (1.0 - s.width).max(0.0)),
        y: (s.y + dy).clamp(0.0, (1.0 - s.height).max(0.0)),
        width: s.width,
        height: s.height,
    }
}

fn default_roundness_for_mask_shape(shape: &str) -> f64 {
    if shape.trim().eq_ignore_ascii_case("rectangle") {
        DEFAULT_WEBCAM_ROUNDNESS_RECTANGLE
    } else {
        DEFAULT_WEBCAM_ROUNDNESS_SQUARE
    }
}

/// Returns the updated `webcamRoundness` when switching mask shape:
/// preserves user-tuned values and follows the new shape's default if `current_roundness`
/// still matches `old_shape`'s default (exact v2.5 `RightPanes.tsx:2990-2993`).
pub fn resolve_webcam_roundness_for_shape(
    old_shape: &str,
    new_shape: &str,
    current_roundness: f64,
) -> f64 {
    let clamped = if current_roundness.is_finite() {
        current_roundness.clamp(0.0, 1.0)
    } else {
        default_roundness_for_mask_shape(old_shape)
    };
    let old_default = default_roundness_for_mask_shape(old_shape);
    if (clamped - old_default).abs() < 1e-6 {
        default_roundness_for_mask_shape(new_shape)
    } else {
        clamped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{
        create_empty_document, AxcutAssetVideo, AxcutCameraTrack, AxcutClipCropRegion,
        RegionOrigin, ZoomFocus,
    };

    fn make_doc_with_clips(clips: Vec<(u32, u32, Option<AxcutClipCropRegion>, bool)>) -> AxcutDocument {
        let mut doc = create_empty_document("fmt", "Format Test", "2026-12-20T00:00:00Z");
        for (idx, (w, h, crop, has_cam)) in clips.into_iter().enumerate() {
            let aid = format!("asset_{idx}");
            doc.assets.push(AxcutAsset {
                id: aid.clone(),
                kind: crate::document::AssetKind::Video,
                label: aid.clone(),
                original_path: format!("/tmp/{aid}.mp4"),
                proxy_path: None,
                waveform_path: None,
                duration_sec: Some(10.0),
                size_bytes: None,
                video: Some(AxcutAssetVideo {
                    codec: "h264".to_string(),
                    width: w,
                    height: h,
                    fps: 60.0,
                }),
                audio: None,
                transcription_failure: None,
                camera_track: has_cam.then(|| AxcutCameraTrack {
                    source_path: format!("/tmp/{aid}_cam.mp4"),
                    offset_ms: 0,
                    visible: true,
                    width: Some(1280),
                    height: Some(720),
                    ..Default::default()
                }),
            });
            doc.timeline.clips.push(AxcutClip {
                id: format!("clip_{idx}"),
                asset_id: aid,
                source_start_sec: 0.0,
                source_end_sec: Some(10.0),
                timeline_start_sec: idx as f64 * 10.0,
                timeline_end_sec: (idx + 1) as f64 * 10.0,
                word_refs: Vec::new(),
                origin: RegionOrigin::User,
                reason: String::new(),
                crop_region: crop,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
        }
        doc
    }

    #[test]
    fn opaque_hex_reads_every_stored_colour() {
        assert_eq!(opaque_hex("#ABC").as_deref(), Some("#aabbcc"));
        assert_eq!(opaque_hex("rgba(10,13,18,0.76)").as_deref(), Some("#0a0d12"));
        assert_eq!(opaque_hex("rgba(0, 0, 0, 0)"), None);
        assert_eq!(opaque_hex("transparent"), None);
    }

    #[test]
    fn normalize_hex_handles_3_and_6_digit_and_rejects_invalid() {
        assert_eq!(normalize_hex("#ABC"), Some("#aabbcc".to_string()));
        assert_eq!(normalize_hex(" 10B981 "), Some("#10b981".to_string()));
        assert_eq!(normalize_hex("#0000"), None);
        assert_eq!(normalize_hex("zzzzzz"), None);
    }

    #[test]
    fn one_color_gradient_matches_v25_band_and_angle() {
        let g_mid = one_color_gradient("#3b82f6");
        let parsed = parse_css_gradient_stops_and_angle(&g_mid).expect("valid gradient");
        assert_eq!(parsed.angle_deg, 135.0);
        assert_ne!(parsed.start_rgb, parsed.end_rgb);
        assert_eq!(gradient_seed_color(&g_mid), Some(format!("#{:06x}", parsed.start_rgb)));

        // Pure black clamps up to L=35% and steps UP by 12% to L=47% (never black/white).
        let g_dark = one_color_gradient("#000000");
        assert_eq!(g_dark, "linear-gradient(135deg, #595959, #787878)");

        // Pure white clamps down to L=85% and steps DOWN by 12% to L=73%.
        let g_light = one_color_gradient("#ffffff");
        assert_eq!(g_light, "linear-gradient(135deg, #d9d9d9, #bababa)");
    }

    #[test]
    fn parse_css_gradient_handles_angle_and_positions() {
        let p = parse_css_gradient_stops_and_angle("linear-gradient(45deg, #ff0000 0%, #00ff00 50%, #00f 100%)")
            .expect("parsed");
        assert_eq!(p.angle_deg, 45.0);
        assert_eq!(p.start_rgb, 0xff0000);
        assert_eq!(p.end_rgb, 0x0000ff);
        assert_eq!(parse_css_gradient_stops_and_angle("#123456"), None);
        assert_eq!(gradient_seed_color("not-a-gradient"), None);
    }

    #[test]
    fn collect_native_formats_dedupes_and_respects_crop() {
        let doc = make_doc_with_clips(vec![
            (1920, 1080, None, false),
            (3840, 2160, None, false),
            (
                1920,
                1080,
                Some(AxcutClipCropRegion {
                    x: 0.25,
                    y: 0.0,
                    width: 0.5,
                    height: 1.0,
                }),
                false,
            ),
        ]);
        let formats = collect_native_formats(&doc);
        assert_eq!(formats.len(), 2);
        assert_eq!(formats[0].token, "16:9");
        assert_eq!(formats[0].clip_count, 2);
        assert_eq!((formats[0].width, formats[0].height), (3840, 2160));
        assert_eq!(formats[1].token, "8:9");
        assert_eq!(formats[1].clip_count, 1);
    }

    #[test]
    fn format_fill_availability_matrix_matches_v25() {
        // Auto -> None
        let mut doc = make_doc_with_clips(vec![(1920, 1080, None, true)]);
        doc.legacy_editor = Some(serde_json::json!({ "aspectRatio": "auto", "frame": "none" }));
        assert_eq!(format_fill_availability(&doc), FormatFillAvailability::None);

        // 16:9 recording in 16:9 frame -> None (within 1%)
        doc.legacy_editor = Some(serde_json::json!({ "aspectRatio": "16:9", "frame": "none" }));
        assert_eq!(format_fill_availability(&doc), FormatFillAvailability::None);

        // 1366x768 in 16:9 -> None (within 1%)
        let mut laptop = make_doc_with_clips(vec![(1366, 768, None, false)]);
        laptop.legacy_editor = Some(serde_json::json!({ "aspectRatio": "16:9", "frame": "none" }));
        assert_eq!(format_fill_availability(&laptop), FormatFillAvailability::None);

        // 16:9 in 9:16, no frame, PiP -> Available
        doc.legacy_editor = Some(serde_json::json!({
            "aspectRatio": "9:16",
            "frame": "none",
            "webcamLayoutPreset": "picture-in-picture"
        }));
        assert_eq!(format_fill_availability(&doc), FormatFillAvailability::Available);
        assert!(format_fill_availability(&doc).is_available());

        // Block layout -> Layout
        doc.legacy_editor = Some(serde_json::json!({
            "aspectRatio": "9:16",
            "frame": "none",
            "webcamLayoutPreset": "vertical-stack"
        }));
        assert_eq!(format_fill_availability(&doc), FormatFillAvailability::Layout);

        // Device frame -> Frame
        doc.legacy_editor = Some(serde_json::json!({
            "aspectRatio": "9:16",
            "frame": "laptop",
            "webcamLayoutPreset": "picture-in-picture"
        }));
        assert_eq!(format_fill_availability(&doc), FormatFillAvailability::Frame);

        // Mixed shapes -> Mixed
        let mut mixed = make_doc_with_clips(vec![(1920, 1080, None, false), (1080, 1920, None, false)]);
        mixed.legacy_editor = Some(serde_json::json!({ "aspectRatio": "1:1", "frame": "none" }));
        assert_eq!(format_fill_availability(&mixed), FormatFillAvailability::Mixed);
        assert!(!is_auto_format_available(&mixed));
    }

    #[test]
    fn auto_format_dims_returns_even_dimensions() {
        let mut doc = make_doc_with_clips(vec![(1920, 1080, None, false)]);
        // Default padding=50% expands the frame around 16:9 while keeping even dimensions.
        let (pw, ph) = auto_format_dims(&doc).expect("padded dims");
        assert_eq!(pw % 2, 0);
        assert_eq!(ph % 2, 0);
        assert_eq!(pw, 1920);
        assert!(ph >= 1080);

        // Zero padding preserves the clip's exact 1920x1080 ratio.
        doc.legacy_editor = Some(serde_json::json!({ "padding": 0 }));
        let (w, h) = auto_format_dims(&doc).expect("unpadded dims");
        assert_eq!((w, h), (1920, 1080));
    }

    #[test]
    fn orbit_rotation_preset_forces_auto_focus_mode() {
        let mut zoom = AxcutZoomRegion {
            id: "z1".to_string(),
            start_ms: 0.0,
            end_ms: 1000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            depth: 2,
            focus: ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: Some(ZoomFocusMode::Manual),
            rotation_preset: None,
            custom_scale: None,
            source: None,
            hide_cursor: None,
        };
        apply_zoom_rotation_preset(&mut zoom, Some(Rotation3DPreset::Left));
        assert_eq!(zoom.rotation_preset, Some(Rotation3DPreset::Left));
        assert_eq!(zoom.focus_mode, Some(ZoomFocusMode::Manual));

        apply_zoom_rotation_preset(&mut zoom, Some(Rotation3DPreset::Orbit));
        assert_eq!(zoom.rotation_preset, Some(Rotation3DPreset::Orbit));
        assert_eq!(zoom.focus_mode, Some(ZoomFocusMode::Auto));
    }

    #[test]
    fn free_webcam_crop_supports_independent_edges_min_15_and_pan() {
        let full = NormalizedCropRect::default();
        let east = resize_free_webcam_crop(full, CropHandle::E, -0.5, 0.0);
        assert!((east.width - 0.5).abs() < 1e-9);
        assert!((east.height - 1.0).abs() < 1e-9);

        let north = resize_free_webcam_crop(east, CropHandle::N, 0.0, 0.25);
        assert!((north.y - 0.25).abs() < 1e-9);
        assert!((north.height - 0.75).abs() < 1e-9);

        let clamped_min = resize_free_webcam_crop(full, CropHandle::Se, -0.95, -0.95);
        assert!((clamped_min.width - WEBCAM_FREE_MIN_CROP_SIZE).abs() < 1e-9);
        assert!((clamped_min.height - WEBCAM_FREE_MIN_CROP_SIZE).abs() < 1e-9);

        let panned = pan_free_webcam_crop(clamped_min, 5.0, -5.0);
        assert!((panned.x - (1.0 - WEBCAM_FREE_MIN_CROP_SIZE)).abs() < 1e-9);
        assert_eq!(panned.y, 0.0);
    }

    #[test]
    fn resolve_webcam_roundness_follows_untouched_default_and_preserves_custom() {
        assert_eq!(resolve_webcam_roundness_for_shape("square", "rectangle", 0.7), 0.4);
        assert_eq!(resolve_webcam_roundness_for_shape("rectangle", "square", 0.4), 0.7);
        assert_eq!(resolve_webcam_roundness_for_shape("square", "rectangle", 0.25), 0.25);
        assert_eq!(resolve_webcam_roundness_for_shape("rectangle", "square", 0.92), 0.92);
        assert_eq!(resolve_webcam_roundness_for_shape("square", "rectangle", 2.0), 1.0);
    }
}
