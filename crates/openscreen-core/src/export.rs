//! Native headless export planner & FFmpeg process runner (`openscreen-core`).
//!
//! Combines `SceneDescription` + `AudioMixerPlan` into an executable `ExportPlan`
//! for MP4, MOV, and GIF outputs with cancellation support.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::audio_live::{resolve_audio_mix, total_programme_duration_sec_for_doc, AudioMixerPlan};
use crate::document::AxcutDocument;
use crate::scene::{build_scene_description, SceneDescription, SceneOutput};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GifSizePreset {
    Original,
    Large,
    #[default]
    Medium,
    Small,
}

impl GifSizePreset {
    pub fn id(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Large => "large",
            Self::Medium => "medium",
            Self::Small => "small",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Large => "Large",
            Self::Medium => "Medium",
            Self::Small => "Small",
        }
    }

    pub fn max_long_edge(self) -> Option<u32> {
        match self {
            Self::Original => None,
            Self::Large => Some(960),
            Self::Medium => Some(640),
            Self::Small => Some(480),
        }
    }
}

/// Non-upscaling 2×2 GIF size choices matching v2.5.0 `ExportDialog.tsx` `gifSizeChoices` (`EXP-6`).
pub fn compute_gif_size_choices(base_w: u32, base_h: u32) -> Vec<(GifSizePreset, u32, u32)> {
    let bw = base_w.max(2);
    let bh = base_h.max(2);
    let long_edge = bw.max(bh);
    let mut out = Vec::new();
    for preset in [
        GifSizePreset::Original,
        GifSizePreset::Large,
        GifSizePreset::Medium,
        GifSizePreset::Small,
    ] {
        let (w, h) = match preset.max_long_edge() {
            None => ((bw / 2).max(1) * 2, (bh / 2).max(1) * 2),
            Some(cap) => {
                if long_edge <= cap {
                    // Never upscale a GIF beyond its base dimensions; skip duplicate non-Original presets.
                    continue;
                }
                let scale = (cap as f64) / (long_edge as f64);
                let nw = (((bw as f64 * scale).round() as u32) / 2).max(1) * 2;
                let nh = (((bh as f64 * scale).round() as u32) / 2).max(1) * 2;
                (nw, nh)
            }
        };
        out.push((preset, w, h));
    }
    out
}

/// Speed- and trim-adjusted output duration matching v2.5.0 `ExportDialog.tsx` (`EXP-2`).
pub fn speed_adjusted_output_duration_sec(doc: &AxcutDocument) -> f64 {
    total_programme_duration_sec_for_doc(doc)
}

/// Exact output frame count `ceil((P - 0.001) * fps)` matching v2.5.0 `outputFrameCount` (`EXP-2`).
pub fn speed_adjusted_output_frame_count(doc: &AxcutDocument, fps: f64) -> u64 {
    output_frame_count(speed_adjusted_output_duration_sec(doc), fps)
}

fn output_frame_count(dur: f64, fps: f64) -> u64 {
    if dur <= 0.0 || !fps.is_finite() || fps <= 0.0 {
        return 0;
    }
    (((dur - 0.001).max(0.0) * fps).ceil() as u64).max(1)
}

/// Sanitize a project title into a safe OS export filename (`EXP-9`, `ExportDialog.tsx:337-341`).
pub fn sanitize_export_filename(title: &str, ext: &str) -> String {
    let clean: String = title
        .trim()
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            c if c.is_control() => ' ',
            other => other,
        })
        .collect::<String>()
        .trim()
        .trim_matches('.')
        .to_string();
    let stem = if clean.is_empty() {
        "openscreen-export".to_string()
    } else {
        clean.chars().take(80).collect()
    };
    let clean_ext = ext.trim_start_matches('.');
    format!("{stem}.{clean_ext}")
}

/// Bits per pixel per frame matching v2.5.0 `mp4ExportSettings.ts` (`BITS_PER_PIXEL = 0.15`).
const V25_MP4_BITS_PER_PIXEL: f64 = 0.15;
/// Floor for tiny outputs matching v2.5.0 `mp4ExportSettings.ts` (`MIN_BITRATE = 2_000_000`).
const MIN_MP4_BITRATE_BPS: u64 = 2_000_000;

/// Quality-tier target MP4 bitrate (bps) matching v2.5.0 `calculateMp4ExportSettings` (`EXP-9`, `EXP-P1-1`).
///
/// v2.5 resolution tiers (`"720p"`/`"medium"`, `"1080p"`/`"good"`, `"source"`) as well as `"high"`
/// and `"master"` compute `round(width * height * fps * 0.15)` with a `2_000_000` bps floor
/// (1080p60 = 18.66 Mbps, 1080p30 = 9.33 Mbps, 4K60 = 74.65 Mbps — no artificial 60 Mbps cap).
/// Lower explicit quality tiers (`"draft"`/`"480p"`/`"low"`, `"balanced"`) scale below `0.15` bpp,
/// and tier names are matched case-insensitively.
pub fn target_mp4_bitrate_bps(width: u32, height: u32, fps: f64, quality_tier: &str) -> u64 {
    let pixels = (width as f64) * (height as f64);
    let fps_clamped = if fps.is_finite() {
        fps.clamp(1.0, 240.0)
    } else {
        30.0
    };
    let tier = quality_tier.trim().to_ascii_lowercase();
    let bpp = match tier.as_str() {
        "480p" | "draft" | "low" => 0.075,
        "balanced" => 0.12,
        "720p" | "medium" | "1080p" | "good" | "high" | "source" | "master" => {
            V25_MP4_BITS_PER_PIXEL
        }
        _ => V25_MP4_BITS_PER_PIXEL,
    };
    let raw = (pixels * fps_clamped * bpp).round();
    if !raw.is_finite() || raw <= 0.0 {
        return MIN_MP4_BITRATE_BPS;
    }
    (raw as u64).max(MIN_MP4_BITRATE_BPS)
}

/// True when the exported MP4 has no audible tracks (recording muted AND all aux tracks muted/absent, `EXP-9`).
pub fn export_is_silent(doc: &AxcutDocument, mute_recording: bool) -> bool {
    let aux_audible = doc.audio_tracks.iter().any(|t| !t.muted);
    mute_recording && !aux_audible
}

/// True when `target_w × target_h` exceeds the smallest effective clip dimensions (`EXP-10`, `wouldUpscale`).
pub fn would_upscale_export(target_w: u32, target_h: u32, doc: &AxcutDocument) -> bool {
    let mut min_w = u32::MAX;
    let mut min_h = u32::MAX;
    for clip in &doc.timeline.clips {
        if let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) {
            if let Some(v) = &asset.video {
                if v.width > 0 && v.height > 0 {
                    let cw = clip.crop_region.map_or(1.0, |c| c.width.clamp(0.05, 1.0));
                    let ch = clip.crop_region.map_or(1.0, |c| c.height.clamp(0.05, 1.0));
                    let ew = ((v.width as f64) * cw).round() as u32;
                    let eh = ((v.height as f64) * ch).round() as u32;
                    min_w = min_w.min(ew);
                    min_h = min_h.min(eh);
                }
            }
        }
    }
    if min_w == u32::MAX || min_h == u32::MAX {
        return false;
    }
    target_w > min_w + 2 || target_h > min_h + 2
}

/// Format seconds as `HH:MM:SS` matching v2.5.0 export completion toast (`EXP-3`, `EXP-11`).
pub fn format_hms(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

/// Format elapsed seconds concisely (`3.2s` or `1m 14s`) for Done cards and progress ETA (`EXP-2`, `EXP-3`).
pub fn format_elapsed_short(secs: f64) -> String {
    let s = secs.max(0.0);
    if s < 60.0 {
        format!("{s:.1}s")
    } else {
        let total = s.round() as u64;
        format!("{}m {}s", total / 60, total % 60)
    }
}

// ---------------------------------------------------------------------------
// Optional "Made with OpenScreen" export credit & Share on X (PR #1702)
// ---------------------------------------------------------------------------

/// Brand text placed in the bottom-right corner when the user opts into the export credit.
pub const MADE_WITH_CREDIT_TEXT: &str = "Made with OpenScreen";
/// Duration of the credit in seconds of the exported video.
pub const MADE_WITH_CREDIT_SECONDS: f64 = 3.0;
/// Stable synthetic annotation id — never written to the project file on disk.
pub const MADE_WITH_CREDIT_ID: &str = "openscreen-made-with-credit";

const CREDIT_FONT_SIZE: f64 = 26.0;
const CREDIT_BOX_HEIGHT: f64 = 48.0;
const CREDIT_BOX_WIDTH: f64 = (MADE_WITH_CREDIT_TEXT.len() as f64) * CREDIT_FONT_SIZE * 0.56 + 40.0;
const CREDIT_MARGIN: f64 = 28.0;
const CREDIT_REFERENCE_HEIGHT: f64 = 1080.0;

fn url_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            other => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

/// Referral link tagged with `ref=made-with` and `utm_source`.
pub fn made_with_link(source: &str) -> String {
    format!(
        "https://getopenscreen.com/?ref=made-with&utm_source={}",
        url_encode_component(source)
    )
}

/// Prefilled X share copy (the user attaches the exported video file in the composer).
pub fn made_with_share_text() -> String {
    format!("\u{1F3AC} {MADE_WITH_CREDIT_TEXT} {}", made_with_link("app-x"))
}

/// Prefilled X intent URL opened by the export completion card's "Share on X" button.
pub fn made_with_share_url() -> String {
    format!(
        "https://x.com/intent/post?text={}",
        url_encode_component(&made_with_share_text())
    )
}

/// Raw timeline second where an output window of `output_sec` ending at `end_sec` starts,
/// walking backwards through `speed_spans` and never crossing below `floor_sec` (`#1702`).
pub fn raw_start_for_output_window(
    end_sec: f64,
    floor_sec: f64,
    output_sec: f64,
    speed_spans: &[crate::timeline::SpeedSpan],
) -> f64 {
    if !end_sec.is_finite() || !floor_sec.is_finite() || end_sec <= floor_sec || output_sec <= 0.0 {
        return floor_sec.min(end_sec);
    }
    let mut edges: Vec<f64> = speed_spans
        .iter()
        .flat_map(|r| [r.start_sec, r.end_sec])
        .filter(|&edge| edge > floor_sec && edge < end_sec)
        .collect();
    edges.sort_by(|a, b| b.total_cmp(a));
    edges.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    edges.push(floor_sec);

    let mut cursor = end_sec;
    let mut left = output_sec;
    for edge in edges {
        if edge >= cursor {
            continue;
        }
        let mid = 0.5 * (cursor + edge);
        let speed = speed_spans
            .iter()
            .find(|r| mid >= r.start_sec && mid < r.end_sec && r.speed > 0.0)
            .map(|r| crate::timeline::clamp_playback_speed(r.speed))
            .unwrap_or(1.0);
        let piece = (cursor - edge) / speed;
        if piece >= left {
            return (cursor - left * speed).max(floor_sec);
        }
        left -= piece;
        cursor = edge;
    }
    floor_sec
}

fn resolve_credit_aspect(doc: &AxcutDocument) -> f64 {
    let raw = doc
        .legacy_editor
        .as_ref()
        .and_then(|v| v.as_object())
        .and_then(|m| m.get("aspectRatio"))
        .and_then(|v| v.as_str())
        .unwrap_or("auto");
    let preset = match raw.trim() {
        "16:9" => Some(16.0 / 9.0),
        "9:16" => Some(9.0 / 16.0),
        "1:1" => Some(1.0),
        "4:3" => Some(4.0 / 3.0),
        "4:5" => Some(4.0 / 5.0),
        "16:10" => Some(16.0 / 10.0),
        "10:16" => Some(10.0 / 16.0),
        _ => None,
    };
    if let Some(ar) = preset {
        return ar;
    }
    for clip in &doc.timeline.clips {
        if let Some(v) = doc
            .assets
            .iter()
            .find(|a| a.id == clip.asset_id)
            .and_then(|a| a.video.as_ref())
        {
            if v.width > 0 && v.height > 0 {
                let cw = clip.crop_region.map_or(1.0, |c| c.width.clamp(0.05, 1.0));
                let ch = clip.crop_region.map_or(1.0, |c| c.height.clamp(0.05, 1.0));
                let ew = (v.width as f64) * cw;
                let eh = (v.height as f64) * ch;
                if matches!(clip.rotation.unwrap_or(0) % 360, 90 | 270) {
                    return eh / ew.max(1.0);
                }
                return ew / eh.max(1.0);
            }
        }
    }
    16.0 / 9.0
}

/// Return a clone of `doc` carrying the optional "Made with OpenScreen" text annotation
/// over the last 3 exported seconds of its last kept segment (`#1702` Preview == Export SSOT).
/// Never mutates the original document; returns an unchanged clone if the timeline is empty.
pub fn with_made_with_credit(doc: &AxcutDocument) -> AxcutDocument {
    use crate::document::{
        AnnotationStyle, AnnotationType, AxcutAnnotationRegion, FontStyleKind, FontWeightKind,
        Point2D, Size2D, TextAlignKind, TextAnimationKind, TextDecorationKind,
    };

    let visible = crate::scene::resolve_visible_clips(doc);
    let Some(last) = visible.last() else {
        return doc.clone();
    };
    let raw_clip = doc
        .timeline
        .clips
        .iter()
        .find(|c| c.id == last.id || last.id.starts_with(&format!("{}_seg", c.id)))
        .or_else(|| {
            doc.timeline.clips.iter().rev().find(|c| {
                c.asset_id == last.asset_id
                    && last.source_start_sec >= c.source_start_sec - 1e-4
                    && last.resolved_source_end_sec() <= c.resolved_source_end_sec() + 1e-4
            })
        });
    let Some(raw_clip) = raw_clip else {
        return doc.clone();
    };
    let source_end_sec = last.resolved_source_end_sec();
    let Some(segment_span) = crate::timeline::anchored_to_raw_span_sec(
        &raw_clip.id,
        last.source_start_sec,
        source_end_sec,
        &doc.timeline.clips,
    ) else {
        return doc.clone();
    };
    let speeds = crate::audio_live::doc_speed_spans(doc);
    let raw_start_sec = raw_start_for_output_window(
        segment_span.end_sec,
        segment_span.start_sec,
        MADE_WITH_CREDIT_SECONDS,
        &speeds,
    );
    let source_start_sec = last.source_start_sec + (raw_start_sec - segment_span.start_sec);
    if !source_end_sec.is_finite()
        || !source_start_sec.is_finite()
        || source_end_sec <= source_start_sec + 1e-6
    {
        return doc.clone();
    }
    let Some(span) = crate::timeline::anchored_to_raw_span_sec(
        &raw_clip.id,
        source_start_sec,
        source_end_sec,
        &doc.timeline.clips,
    ) else {
        return doc.clone();
    };

    let aspect = resolve_credit_aspect(doc);
    let frame_width = CREDIT_REFERENCE_HEIGHT
        * if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            16.0 / 9.0
        };
    let width = ((CREDIT_BOX_WIDTH / frame_width) * 100.0).min(90.0);
    let height = (CREDIT_BOX_HEIGHT / CREDIT_REFERENCE_HEIGHT) * 100.0;
    let margin_x = (CREDIT_MARGIN / frame_width) * 100.0;
    let margin_y = (CREDIT_MARGIN / CREDIT_REFERENCE_HEIGHT) * 100.0;

    let mut out = doc.clone();
    out.annotations.retain(|a| a.id != MADE_WITH_CREDIT_ID);
    let z_index = out
        .annotations
        .iter()
        .map(|a| a.z_index.saturating_add(1))
        .max()
        .unwrap_or(0);
    out.annotations.push(AxcutAnnotationRegion {
        id: MADE_WITH_CREDIT_ID.to_owned(),
        start_ms: (span.start_sec * 1000.0).round(),
        end_ms: (span.end_sec * 1000.0).round(),
        clip_id: Some(raw_clip.id.clone()),
        source_start_sec: Some(source_start_sec),
        source_end_sec: Some(source_end_sec),
        kind: AnnotationType::Text,
        content: MADE_WITH_CREDIT_TEXT.to_owned(),
        text_content: Some(MADE_WITH_CREDIT_TEXT.to_owned()),
        image_content: None,
        space: Some("frame".to_owned()),
        position: Point2D {
            x: (100.0 - width - margin_x).max(0.0),
            y: (100.0 - height - margin_y).max(0.0),
        },
        size: Size2D { width, height },
        style: AnnotationStyle {
            color: "#ffffff".to_owned(),
            background_color: "rgba(0, 0, 0, 0.55)".to_owned(),
            last_background_color: None,
            font_size: CREDIT_FONT_SIZE,
            font_family: "Inter".to_owned(),
            font_weight: FontWeightKind::Bold,
            font_style: FontStyleKind::Normal,
            text_decoration: TextDecorationKind::None,
            text_align: TextAlignKind::Center,
            text_animation: Some(TextAnimationKind::Fade),
        },
        z_index,
        figure_data: None,
        blur_data: None,
        annotation_source: None,
    });
    out
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    #[default]
    Mp4,
    Mov,
    Gif,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportQuality {
    Draft,
    #[default]
    Balanced,
    High,
    Master,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportConfig {
    #[serde(default = "default_w")]
    pub width: u32,
    #[serde(default = "default_h")]
    pub height: u32,
    #[serde(default = "default_fps")]
    pub fps: f64,
    #[serde(default)]
    pub format: ExportFormat,
    #[serde(default)]
    pub quality: ExportQuality,
    pub output_path: PathBuf,
    #[serde(default)]
    pub mute_recording: bool,
    #[serde(default)]
    pub ffmpeg_binary: Option<PathBuf>,
}

fn default_w() -> u32 {
    1920
}
fn default_h() -> u32 {
    1080
}
fn default_fps() -> f64 {
    60.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProgress {
    pub stage: String,
    pub frames_done: u64,
    pub frames_total: u64,
    pub percent: f64,
    pub elapsed_ms: u64,
    pub cancelled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPlan {
    pub output_path: PathBuf,
    pub ffmpeg_binary: PathBuf,
    pub ffmpeg_args: Vec<String>,
    pub total_duration_sec: f64,
    pub total_frames: u64,
    pub scene: SceneDescription,
    pub initial_audio_mix: AudioMixerPlan,
}

/// Compile a deterministic FFmpeg export plan from an `AxcutDocument` and [`ExportConfig`].
pub fn build_export_plan(doc: &AxcutDocument, config: &ExportConfig) -> Result<ExportPlan> {
    if config.width == 0 || config.height == 0 || !config.fps.is_finite() || config.fps <= 0.0 {
        bail!("invalid export resolution/fps: {}x{} @ {} fps", config.width, config.height, config.fps);
    }

    let scene = build_scene_description(
        doc,
        SceneOutput {
            width: config.width,
            height: config.height,
            fps: Some(config.fps),
        },
    );
    let total_duration_sec = speed_adjusted_output_duration_sec(doc);
    let total_frames = output_frame_count(total_duration_sec, config.fps).max(1);
    let initial_audio_mix = resolve_audio_mix(doc, 0.0, config.mute_recording);

    let primary = doc
        .project
        .primary_asset_id
        .as_deref()
        .and_then(|pid| doc.assets.iter().find(|a| a.id == pid))
        .or_else(|| doc.assets.first());
    let input_path = primary
        .map(|a| a.original_path.clone())
        .unwrap_or_else(|| "input.mp4".to_string());

    let ffmpeg_binary = config
        .ffmpeg_binary
        .clone()
        .unwrap_or_else(|| PathBuf::from("ffmpeg"));

    let mut args = vec![
        "-y".to_string(),
        "-i".to_string(),
        input_path,
        "-vf".to_string(),
        format!(
            "scale={}:{}:force_original_aspect_ratio=decrease,pad={}:{}:(ow-iw)/2:(oh-ih)/2",
            config.width, config.height, config.width, config.height
        ),
        "-r".to_string(),
        format!("{:.3}", config.fps),
    ];

    match config.format {
        ExportFormat::Gif => {
            args.extend([
                "-loop".to_string(),
                "0".to_string(),
                "-f".to_string(),
                "gif".to_string(),
            ]);
        }
        ExportFormat::Mp4 | ExportFormat::Mov => {
            let (crf, preset) = match config.quality {
                ExportQuality::Draft => ("28", "veryfast"),
                ExportQuality::Balanced => ("21", "medium"),
                ExportQuality::High => ("17", "slow"),
                ExportQuality::Master => ("12", "slow"),
            };
            args.extend([
                "-c:v".to_string(),
                "libx264".to_string(),
                "-preset".to_string(),
                preset.to_string(),
                "-crf".to_string(),
                crf.to_string(),
                "-pix_fmt".to_string(),
                "yuv420p".to_string(),
            ]);
            if config.mute_recording || initial_audio_mix.primary_muted {
                args.push("-an".to_string());
            } else {
                args.extend(["-c:a".to_string(), "aac".to_string(), "-b:a".to_string(), "192k".to_string()]);
            }
            if config.format == ExportFormat::Mp4 {
                args.extend(["-movflags".to_string(), "+faststart".to_string()]);
            }
        }
    }

    args.push(config.output_path.to_string_lossy().into_owned());

    Ok(ExportPlan {
        output_path: config.output_path.clone(),
        ffmpeg_binary,
        ffmpeg_args: args,
        total_duration_sec,
        total_frames,
        scene,
        initial_audio_mix,
    })
}

/// Execute an [`ExportPlan`] via FFmpeg while polling `cancel` so native UI dialogs can abort cleanly.
pub fn run_export_with_cancel(
    plan: &ExportPlan,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(&ExportProgress),
) -> Result<ExportProgress> {
    let started = Instant::now();
    if cancel.load(Ordering::Relaxed) {
        let p = ExportProgress {
            stage: "cancelled".into(),
            frames_done: 0,
            frames_total: plan.total_frames,
            percent: 0.0,
            elapsed_ms: 0,
            cancelled: true,
        };
        on_progress(&p);
        return Ok(p);
    }

    on_progress(&ExportProgress {
        stage: "starting".into(),
        frames_done: 0,
        frames_total: plan.total_frames,
        percent: 0.0,
        elapsed_ms: 0,
        cancelled: false,
    });

    let mut child = Command::new(&plan.ffmpeg_binary)
        .args(&plan.ffmpeg_args)
        .spawn()
        .with_context(|| format!("failed to start {}", plan.ffmpeg_binary.display()))?;

    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let p = ExportProgress {
                stage: "cancelled".into(),
                frames_done: 0,
                frames_total: plan.total_frames,
                percent: 0.0,
                elapsed_ms: started.elapsed().as_millis() as u64,
                cancelled: true,
            };
            on_progress(&p);
            return Ok(p);
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                bail!("ffmpeg export exited with {status}");
            }
            let p = ExportProgress {
                stage: "completed".into(),
                frames_done: plan.total_frames,
                frames_total: plan.total_frames,
                percent: 100.0,
                elapsed_ms: started.elapsed().as_millis() as u64,
                cancelled: false,
            };
            on_progress(&p);
            return Ok(p);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{create_empty_document, AssetKind, AxcutAsset, AxcutClip, RegionOrigin};

    #[test]
    fn builds_mp4_and_gif_export_plans_and_honors_cancellation() {
        let mut doc = create_empty_document("exp_p", "Export Demo", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "demo.mp4".into(),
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
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let mp4 = build_export_plan(
            &doc,
            &ExportConfig {
                width: 1920,
                height: 1080,
                fps: 60.0,
                format: ExportFormat::Mp4,
                quality: ExportQuality::High,
                output_path: PathBuf::from("out.mp4"),
                mute_recording: false,
                ffmpeg_binary: None,
            },
        )
        .unwrap();
        assert_eq!(mp4.total_frames, 720);
        assert!(mp4.ffmpeg_args.contains(&"libx264".to_string()));
        assert!(mp4.ffmpeg_args.contains(&"+faststart".to_string()));

        let gif = build_export_plan(
            &doc,
            &ExportConfig {
                width: 800,
                height: 450,
                fps: 15.0,
                format: ExportFormat::Gif,
                quality: ExportQuality::Draft,
                output_path: PathBuf::from("out.gif"),
                mute_recording: true,
                ffmpeg_binary: None,
            },
        )
        .unwrap();
        assert_eq!(gif.total_frames, 180);
        assert!(gif.ffmpeg_args.contains(&"gif".to_string()));

        // Pre-cancelled export never spawns ffmpeg and reports cancelled=true.
        let cancel = AtomicBool::new(true);
        let mut last = None;
        let res = run_export_with_cancel(&mp4, &cancel, |p| last = Some(p.clone())).unwrap();
        assert!(res.cancelled);
        assert_eq!(last.unwrap().stage, "cancelled");
    }

    #[test]
    fn round13a_export_gif_sizes_speed_frames_sanitize_silence_and_upscale() {
        // 1. Non-upscaling 2x2 GIF size presets (`EXP-6`)
        let choices_hd = compute_gif_size_choices(1920, 1080);
        assert_eq!(choices_hd.len(), 4);
        assert_eq!(choices_hd[0], (GifSizePreset::Original, 1920, 1080));
        assert_eq!(choices_hd[1], (GifSizePreset::Large, 960, 540));
        assert_eq!(choices_hd[2], (GifSizePreset::Medium, 640, 360));
        assert_eq!(choices_hd[3], (GifSizePreset::Small, 480, 270));
        // Small source must NEVER be upscaled!
        let choices_small = compute_gif_size_choices(400, 300);
        for (_, w, h) in &choices_small {
            assert!(*w <= 400 && *h <= 300, "GIF preset upscaled source: {w}x{h}");
        }

        // 2. Speed-adjusted output duration & frame count (`EXP-2`)
        let mut doc = create_empty_document("exp13", "My: Demo / Video*", "2026-12-13T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "demo.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
            size_bytes: None,
            video: Some(crate::document::AxcutAssetVideo {
                codec: "h264".into(),
                width: 1280,
                height: 720,
                fps: 60.0,
            }),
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
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        // 4 seconds at 2x speed -> 2s output + 6s at 1x -> 8.0s total!
        doc.timeline.speed_ranges.push(crate::document::AxcutRange {
            start_sec: 2.0,
            end_sec: 6.0,
            reason: "2.0x".into(),
        });
        let adj_dur = speed_adjusted_output_duration_sec(&doc);
        assert!((adj_dur - 8.0).abs() < 0.01, "expected 8.0s got {adj_dur}");
        assert_eq!(speed_adjusted_output_frame_count(&doc, 30.0), 240);
        let config = ExportConfig {
            width: 1280,
            height: 720,
            fps: 30.0,
            format: ExportFormat::Mp4,
            quality: ExportQuality::High,
            output_path: PathBuf::from("speed.mp4"),
            mute_recording: false,
            ffmpeg_binary: None,
        };
        let plan = build_export_plan(&doc, &config).unwrap();
        assert_eq!(plan.total_frames, 240);
        assert_eq!(plan.total_duration_sec, 8.0);

        // A 10 s recording with the middle 8 s at 16× renders 75 frames at 30 fps.
        doc.timeline.speed_ranges[0] = crate::document::AxcutRange {
            start_sec: 1.0,
            end_sec: 9.0,
            reason: "16x".into(),
        };
        let plan = build_export_plan(&doc, &config).unwrap();
        assert_eq!(plan.total_frames, 75);
        assert_eq!(plan.total_duration_sec, 2.5);

        // 3. Filename sanitization, silence detection, bitrate tiers, upscale detection (`EXP-9`, `EXP-10`, `EXP-11`)
        let fname = sanitize_export_filename("My: Demo / Video*", "mp4");
        assert!(fname.ends_with(".mp4"));
        assert!(!fname.contains(':') && !fname.contains('/') && !fname.contains('*'));
        assert!(export_is_silent(&doc, true));
        assert!(would_upscale_export(1920, 1080, &doc));
        assert!(!would_upscale_export(1280, 720, &doc));
        assert!(
            target_mp4_bitrate_bps(1920, 1080, 60.0, "Source")
                > target_mp4_bitrate_bps(1280, 720, 30.0, "720p")
        );
        assert_eq!(format_elapsed_short(4.26), "4.3s");
    }

    #[test]
    fn target_mp4_bitrate_matches_v25_formula_and_is_case_insensitive() {
        // Exact v2.5 `width * height * fps * 0.15` parity (mp4ExportSettings.ts).
        assert_eq!(target_mp4_bitrate_bps(1920, 1080, 60.0, "1080p"), 18_662_400);
        assert_eq!(target_mp4_bitrate_bps(1920, 1080, 30.0, "1080p"), 9_331_200);
        assert_eq!(target_mp4_bitrate_bps(1280, 720, 60.0, "720p"), 8_294_400);
        assert_eq!(target_mp4_bitrate_bps(1280, 720, 30.0, "720p"), 4_147_200);
        // 4K60 must NOT be artificially clamped at 60 Mbps (v2.5 = 74.65 Mbps).
        assert_eq!(target_mp4_bitrate_bps(3840, 2160, 60.0, "source"), 74_649_600);
        assert_eq!(target_mp4_bitrate_bps(3840, 2160, 60.0, "Source"), 74_649_600);
        // Tiny outputs keep the 2 Mbps floor.
        assert_eq!(target_mp4_bitrate_bps(320, 180, 24.0, "source"), 2_000_000);

        // Case-insensitive resolution across all quality tier labels.
        for (upper, lower) in [
            ("Source", "source"),
            ("SOURCE", "source"),
            ("  Master ", "master"),
            ("High", "high"),
            ("Balanced", "balanced"),
            ("Draft", "draft"),
            ("720P", "720p"),
            ("1080P", "1080p"),
        ] {
            assert_eq!(
                target_mp4_bitrate_bps(1920, 1080, 60.0, upper),
                target_mp4_bitrate_bps(1920, 1080, 60.0, lower),
                "case mismatch between {upper:?} and {lower:?}"
            );
        }

        // Explicit quality tiers stay monotonically ordered at fixed dimensions.
        let draft = target_mp4_bitrate_bps(1920, 1080, 60.0, "draft");
        let balanced = target_mp4_bitrate_bps(1920, 1080, 60.0, "balanced");
        let high = target_mp4_bitrate_bps(1920, 1080, 60.0, "high");
        let master = target_mp4_bitrate_bps(1920, 1080, 60.0, "master");
        assert!(draft < balanced && balanced < high && high == master);
    }

    #[test]
    fn made_with_credit_spans_last_3_exported_seconds_across_trims_and_speeds() {
        let mut doc = crate::document::create_empty_document("cr", "Credit", "2026-12-28T00:00:00Z");
        doc.assets.push(crate::document::AxcutAsset {
            id: "a1".into(),
            kind: crate::document::AssetKind::Video,
            label: "take.mp4".into(),
            original_path: "/tmp/take.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(20.0),
            size_bytes: None,
            video: Some(crate::document::AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 60.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(crate::document::AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(20.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 20.0,
            word_refs: Vec::new(),
            origin: crate::document::RegionOrigin::User,
            reason: String::new(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let credited = with_made_with_credit(&doc);
        assert!(doc.annotations.is_empty(), "original document must stay untouched");
        let ann = credited
            .annotations
            .iter()
            .find(|a| a.id == MADE_WITH_CREDIT_ID)
            .expect("credit annotation");
        assert_eq!(ann.content, MADE_WITH_CREDIT_TEXT);
        assert_eq!(ann.space.as_deref(), Some("frame"));
        assert!((ann.source_start_sec.unwrap() - 17.0).abs() < 1e-6);
        assert!((ann.source_end_sec.unwrap() - 20.0).abs() < 1e-6);
        assert!(ann.position.x > 50.0 && ann.position.y > 80.0);

        // Trimmed end [15..20] -> credit lands on [12..15].
        let mut trimmed = doc.clone();
        trimmed.timeline.trim_ranges.push(crate::document::AxcutTrimRange {
            id: "t1".into(),
            asset_id: "a1".into(),
            clip_id: Some("c1".into()),
            start_sec: 15.0,
            end_sec: 20.0,
            reason: String::new(),
            origin: crate::document::RegionOrigin::User,
        });
        let trim_ann = &with_made_with_credit(&trimmed).annotations[0];
        assert!((trim_ann.source_start_sec.unwrap() - 12.0).abs() < 1e-3);
        assert!((trim_ann.source_end_sec.unwrap() - 15.0).abs() < 1e-3);

        // 2x speed over [14..20] -> 6 raw seconds = 3 exported seconds!
        let mut fast = doc.clone();
        fast.legacy_editor = Some(serde_json::json!({
            "speedRegions": [{ "startMs": 14000, "endMs": 20000, "speed": 2.0 }]
        }));
        let fast_ann = &with_made_with_credit(&fast).annotations[0];
        assert!((fast_ann.source_start_sec.unwrap() - 14.0).abs() < 1e-6);
        assert!((fast_ann.source_end_sec.unwrap() - 20.0).abs() < 1e-6);

        // Share URL points to x.com with ref=made-with&utm_source=app-x.
        let url = made_with_share_url();
        assert!(url.starts_with("https://x.com/intent/post?text="));
        assert!(url.contains("ref%3Dmade-with"));
        assert!(url.contains("utm_source%3Dapp-x"));
    }

    #[test]
    fn made_with_credit_targets_last_clip_when_multiple_clips_share_same_asset() {
        let mut doc = crate::document::create_empty_document("cr2", "Dup", "2026-12-28T00:00:00Z");
        doc.assets.push(crate::document::AxcutAsset {
            id: "a1".into(),
            kind: crate::document::AssetKind::Video,
            label: "take.mp4".into(),
            original_path: "/tmp/take.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(8.0),
            size_bytes: None,
            video: Some(crate::document::AxcutAssetVideo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                fps: 60.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(crate::document::AxcutClip {
            id: "clip_1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(8.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 8.0,
            word_refs: Vec::new(),
            origin: crate::document::RegionOrigin::User,
            reason: String::new(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.timeline.clips.push(crate::document::AxcutClip {
            id: "clip_2".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(3.0),
            timeline_start_sec: 8.0,
            timeline_end_sec: 11.0,
            word_refs: Vec::new(),
            origin: crate::document::RegionOrigin::User,
            reason: String::new(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let credited = with_made_with_credit(&doc);
        let ann = credited
            .annotations
            .iter()
            .find(|a| a.id == MADE_WITH_CREDIT_ID)
            .expect("credit annotation");
        assert_eq!(ann.clip_id.as_deref(), Some("clip_2"));
        assert!((ann.source_start_sec.unwrap() - 0.0).abs() < 1e-6);
        assert!((ann.source_end_sec.unwrap() - 3.0).abs() < 1e-6);
        assert!((ann.start_ms - 8_000.0).abs() < 1e-3);
        assert!((ann.end_ms - 11_000.0).abs() < 1e-3);
    }
}
