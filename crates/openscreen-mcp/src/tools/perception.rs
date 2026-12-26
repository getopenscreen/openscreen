//! Multimodal visual perception, cursor telemetry, audio measurement, and audio
//! export MCP tools (`getFrames`, `getContactSheet`, `getBeforeAfter`,
//! `getCursorTrack`, `getAudioReport`, `exportAudio`).
//!
//! Backed by `ctx.perception` (`McpPerceptionBackend`), implemented in
//! `openscreen-app` over `frame_extract`, `contact_sheet`, `audio_report`, and
//! `cursor_track`. Never fabricates placeholder frames or fake measurements.

use std::path::Path;

use anyhow::{bail, ensure, Context, Result};
use openscreen_core::document::AxcutDocument;
use serde_json::{json, Value};

use super::document_view::{probe_cursor_sidecar, CursorProbeResult};
use super::{
    consent_refusal, project_id_property, resolve_project_id, McpBeforeAfterPair,
    McpCallToolResult, McpContactSheetTile, McpContent, McpCoreContext, McpExtractedFrame,
    McpFrameRegion, McpPerceptionBackend, McpToolAnnotations, McpToolDefinition,
};

pub const PERCEPTION_TOOL_NAMES: &[&str] = &[
    "getFrames",
    "getContactSheet",
    "getBeforeAfter",
    "getCursorTrack",
    "getAudioReport",
    "exportAudio",
];

pub const MAX_FRAMES: usize = 12;
pub const MAX_SHEET_FRAMES: usize = 36;
pub const MAX_PAIRS: usize = 6;
pub const DEFAULT_FRAME_WIDTH: u32 = 1280;
pub const FULL_FRAME_WIDTH: u32 = 16_384;
const SHEET_WIDTH: u32 = 1280;
const SHEET_GAP: u32 = 2;
const END_MARGIN_SEC: f64 = 1.0 / 60.0;

fn region_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "x": { "type": "number", "minimum": 0, "maximum": 1 },
            "y": { "type": "number", "minimum": 0, "maximum": 1 },
            "width": { "type": "number", "exclusiveMinimum": 0, "maximum": 1 },
            "height": { "type": "number", "exclusiveMinimum": 0, "maximum": 1 }
        },
        "required": ["x", "y", "width", "height"],
        "description": "Only this part of each frame, as fractions of the frame from its top-left corner."
    })
}

pub(super) fn definitions() -> [McpToolDefinition; 6] {
    let project_id = project_id_property();
    let read = McpToolAnnotations {
        read_only_hint: true,
        destructive_hint: false,
        open_world_hint: false,
    };
    let write = McpToolAnnotations {
        read_only_hint: false,
        destructive_hint: false,
        open_world_hint: false,
    };

    [
        McpToolDefinition {
            name: "getFrames",
            description: "Render or extract still JPEG frames (up to 12 per call) as multimodal MCP image blocks. Omit `projectId` to inspect the live open project, pass `projectId` for a stored project (times in ruler seconds), or pass `path` for a local video file (times in file seconds). Pass `region` to crop at full resolution for reading small UI text.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "path": { "type": "string", "description": "Absolute path to a local video file (mutually exclusive with projectId)." },
                    "atSec": {
                        "type": "array",
                        "items": { "type": "number", "minimum": 0 },
                        "maxItems": MAX_FRAMES,
                        "description": "Explicit timestamps in seconds (ruler seconds for a project, file seconds for `path`)."
                    },
                    "count": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_FRAMES,
                        "default": 6,
                        "description": "Number of evenly spaced frames when `atSec` is omitted."
                    },
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "minimum": 0 },
                    "region": region_schema(),
                    "maxWidth": { "type": "integer", "minimum": 64, "maximum": 3840, "default": DEFAULT_FRAME_WIDTH }
                }
            }),
            annotations: read.clone(),
        },
        McpToolDefinition {
            name: "getContactSheet",
            description: "Render up to 36 frames of a project or video file into a single 1280px-wide timestamped JPEG contact sheet returned as a multimodal MCP image block.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "path": { "type": "string", "description": "Absolute path to a local video file (mutually exclusive with projectId)." },
                    "atSec": {
                        "type": "array",
                        "items": { "type": "number", "minimum": 0 },
                        "maxItems": MAX_SHEET_FRAMES
                    },
                    "count": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_SHEET_FRAMES,
                        "default": 12
                    },
                    "columns": {
                        "type": "integer",
                        "minimum": 2,
                        "maximum": 6,
                        "description": "Frames per row (default 4 for <=12, 5 for <=24, 6 beyond)."
                    },
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "minimum": 0 },
                    "region": region_schema()
                }
            }),
            annotations: read.clone(),
        },
        McpToolDefinition {
            name: "getBeforeAfter",
            description: "Compare up to 6 moments of the current project against a saved checkpoint (`checkpointId`, or latest checkpoint if omitted) as a 2-column paired JPEG sheet (left: checkpoint, right: current) plus per-moment `changedRegion` pixel-diff metadata.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "checkpointId": { "type": "string", "description": "Checkpoint ID from createCheckpoint (defaults to the project's latest checkpoint)." },
                    "atSec": {
                        "type": "array",
                        "items": { "type": "number", "minimum": 0 },
                        "maxItems": MAX_PAIRS
                    },
                    "count": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_PAIRS,
                        "default": 4
                    },
                    "startSec": { "type": "number", "minimum": 0 },
                    "endSec": { "type": "number", "minimum": 0 },
                    "region": region_schema(),
                    "columns": { "type": "integer", "minimum": 2, "maximum": 2, "default": 2 }
                }
            }),
            annotations: read.clone(),
        },
        McpToolDefinition {
            name: "getCursorTrack",
            description: "Read and Douglas-Peucker reduce the recorded pointer track (`.cursor.json`) for an asset (defaults to primaryAssetId). Honestly distinguishes `reason: \"no-sidecar\"` from `reason: \"unavailable\"`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "assetId": { "type": "string", "minLength": 1 },
                    "maxPoints": { "type": "integer", "minimum": 1, "maximum": 2000, "default": 400 }
                }
            }),
            annotations: read.clone(),
        },
        McpToolDefinition {
            name: "getAudioReport",
            description: "Measure integrated loudness (ITU-R BS.1770-4 LUFS), 4x oversampled true peak (dBTP), RMS (dBFS), duration, and silence spans (>= 0.5s under -60 dBFS) on the project's rendered audio mix (or a soloed `audioId` track), or on any local audio/video `path`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "path": { "type": "string", "description": "Absolute path to a local audio/video file to measure directly." },
                    "audioId": { "type": "string", "description": "Optional imported audio track ID to measure soloed." }
                }
            }),
            annotations: read,
        },
        McpToolDefinition {
            name: "exportAudio",
            description: "Render and export a project's mixed audio (or one soloed `audioId` track) atomically to a new absolute `.wav`, `.mp3`, `.m4a`, `.aac`, `.flac`, or `.ogg` file. Requires MCP edits enabled.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "outputPath": { "type": "string", "minLength": 1, "description": "Absolute unused destination path ending in .wav, .mp3, .m4a, .aac, .flac, or .ogg." },
                    "path": { "type": "string", "minLength": 1, "description": "Alias for `outputPath`." },
                    "format": { "type": "string", "enum": ["wav", "mp3", "m4a", "aac", "flac", "ogg"] },
                    "audioId": { "type": "string", "description": "Optional imported audio track ID to export soloed." }
                }
            }),
            annotations: write,
        },
    ]
}

pub(super) fn call(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    match name {
        "getFrames" => get_frames(ctx, args),
        "getContactSheet" => get_contact_sheet(ctx, args),
        "getBeforeAfter" => get_before_after(ctx, args),
        "getCursorTrack" => get_cursor_track(ctx, args),
        "getAudioReport" => get_audio_report(ctx, args),
        "exportAudio" => export_audio(ctx, name, args),
        _ => bail!("Unknown perception MCP tool `{name}`"),
    }
}

fn require_perception(ctx: &McpCoreContext) -> Result<&dyn McpPerceptionBackend> {
    ctx.perception.as_deref().context(
        "Perception backend is unavailable in this host. Run through openscreen-mcp, openscreen-cli mcp, or the OpenScreen desktop app.",
    )
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let s = v
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("`{key}` must be a string"))?
                .trim();
            Ok((!s.is_empty()).then_some(s))
        }
    }
}

fn opt_finite(args: &Value, key: &str) -> Result<Option<f64>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let n = v
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("`{key}` must be a number"))?;
            ensure!(n.is_finite(), "`{key}` must be finite");
            Ok(Some(n))
        }
    }
}

fn parse_at_sec(args: &Value, max_items: usize) -> Result<Option<Vec<f64>>> {
    let Some(val) = args.get("atSec") else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let arr = val
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("`atSec` must be an array of non-negative numbers"))?;
    ensure!(!arr.is_empty(), "`atSec` must not be empty");
    ensure!(
        arr.len() <= max_items,
        "`atSec` supports at most {max_items} timestamps (got {})",
        arr.len()
    );
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let n = item
            .as_f64()
            .ok_or_else(|| anyhow::anyhow!("every entry in `atSec` must be a number"))?;
        ensure!(n.is_finite() && n >= 0.0, "`atSec` timestamps must be finite and >= 0");
        out.push(n);
    }
    Ok(Some(out))
}

fn parse_region(args: &Value) -> Result<Option<McpFrameRegion>> {
    let Some(val) = args.get("region") else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let r: McpFrameRegion = serde_json::from_value(val.clone())
        .context("`region` must be an object with numeric { x, y, width, height }")?;
    ensure!(
        r.x.is_finite()
            && r.y.is_finite()
            && r.width.is_finite()
            && r.height.is_finite()
            && (0.0..=1.0).contains(&r.x)
            && (0.0..=1.0).contains(&r.y)
            && r.width > 0.0
            && r.width <= 1.0
            && r.height > 0.0
            && r.height <= 1.0,
        "`region` must have x/y in [0, 1] and width/height in (0, 1]"
    );
    Ok(Some(r))
}

fn parse_span(args: &Value, has_at_sec: bool) -> Result<(Option<f64>, Option<f64>)> {
    let start_sec = opt_finite(args, "startSec")?;
    let end_sec = opt_finite(args, "endSec")?;
    if let Some(s) = start_sec {
        ensure!(s >= 0.0, "`startSec` must be >= 0");
    }
    if let Some(e) = end_sec {
        ensure!(e >= 0.0, "`endSec` must be >= 0");
    }
    if has_at_sec && (start_sec.is_some() || end_sec.is_some()) {
        bail!("Pass `atSec`, or `startSec`/`endSec` with `count`, not both.");
    }
    if let (Some(s), Some(e)) = (start_sec, end_sec) {
        ensure!(e > s, "`endSec` ({e}) must be greater than `startSec` ({s}).");
    }
    Ok((start_sec, end_sec))
}

fn parse_count(args: &Value, default: usize, max_count: usize) -> Result<usize> {
    let Some(val) = args.get("count") else {
        return Ok(default);
    };
    if val.is_null() {
        return Ok(default);
    }
    let n = val
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("`count` must be a positive integer"))?
        as usize;
    ensure!(
        (1..=max_count).contains(&n),
        "`count` must be between 1 and {max_count} (got {n})"
    );
    Ok(n)
}

pub(crate) fn compute_frame_times(
    duration_sec: f64,
    at_sec: Option<&[f64]>,
    count: usize,
    start_sec: Option<f64>,
    end_sec: Option<f64>,
) -> Vec<f64> {
    let dur = if duration_sec.is_finite() {
        duration_sec.max(0.0)
    } else {
        0.0
    };
    let last = (dur - END_MARGIN_SEC).max(0.0);
    if let Some(times) = at_sec {
        return times
            .iter()
            .map(|&t| if t.is_finite() { t.max(0.0).min(last) } else { 0.0 })
            .collect();
    }
    if count == 0 {
        return Vec::new();
    }
    if start_sec.is_none() && end_sec.is_none() {
        return (0..count)
            .map(|i| (((i as f64 + 0.5) * dur) / (count as f64)).min(last).max(0.0))
            .collect();
    }
    let from = start_sec
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
        .max(0.0)
        .min(last);
    let to = end_sec
        .filter(|v| v.is_finite())
        .unwrap_or(last)
        .max(0.0)
        .min(last)
        .max(from);
    if count == 1 {
        return vec![(from + to) * 0.5];
    }
    (0..count)
        .map(|i| from + ((to - from) * (i as f64)) / ((count - 1) as f64))
        .collect()
}

fn ruler_end_sec(doc: &AxcutDocument) -> f64 {
    doc.timeline
        .clips
        .iter()
        .map(|c| c.timeline_end_sec)
        .fold(0.0_f64, f64::max)
}

fn tile_width_for(columns: usize) -> u32 {
    let cols = columns.max(1) as u32;
    SHEET_WIDTH.saturating_sub(SHEET_GAP.saturating_mul(cols - 1)) / cols
}

/// Standard RFC 4648 base64 encoder (zero external dependencies).
pub(crate) fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= input.len() {
        let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8) | (input[i + 2] as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
        i += 3;
    }
    let rem = input.len() - i;
    if rem == 1 {
        let n = (input[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push('=');
    }
    out
}

#[allow(clippy::large_enum_variant)]
enum FrameTarget {
    Project { doc: AxcutDocument, ruler_end: f64 },
    VideoFile { path: std::path::PathBuf, duration_sec: Option<f64> },
}

fn resolve_frame_target(
    ctx: &McpCoreContext,
    perception: &dyn McpPerceptionBackend,
    args: &Value,
) -> Result<FrameTarget> {
    let explicit_project_id = opt_str(args, "projectId")?;
    let explicit_path = opt_str(args, "path")?;
    if explicit_project_id.is_some() && explicit_path.is_some() {
        bail!("Pass either `projectId` or `path`, not both.");
    }
    if let Some(p_str) = explicit_path {
        let p = Path::new(p_str);
        ensure!(p.is_absolute(), "The video `path` must be absolute, got \"{p_str}\".");
        ensure!(p.is_file(), "Video file not found: \"{p_str}\".");
        let dur = perception.probe_media(p).and_then(|m| m.duration_sec);
        return Ok(FrameTarget::VideoFile {
            path: p.to_path_buf(),
            duration_sec: dur,
        });
    }
    let project_id = resolve_project_id(ctx, args)?;
    let doc = ctx.read_project(&project_id)?;
    let ruler_end = ruler_end_sec(&doc);
    Ok(FrameTarget::Project { doc, ruler_end })
}

fn render_target_frames(
    perception: &dyn McpPerceptionBackend,
    target: &FrameTarget,
    at_sec: Option<&[f64]>,
    count: usize,
    start_sec: Option<f64>,
    end_sec: Option<f64>,
    render_width: u32,
) -> Result<(String, bool, Vec<McpExtractedFrame>)> {
    match target {
        FrameTarget::Project { doc, ruler_end } => {
            ensure!(
                !doc.timeline.clips.is_empty(),
                "This project's timeline has no clip to show."
            );
            let times = match at_sec {
                Some(ts) => ts.iter().map(|&t| t.min(*ruler_end).max(0.0)).collect(),
                None => compute_frame_times(*ruler_end, None, count, start_sec, end_sec),
            };
            let frames = perception.render_project_frames(doc, &times, render_width)?;
            ensure!(
                !frames.is_empty(),
                "No frames could be rendered from project `{}`.",
                doc.project.id
            );
            let intro = format!(
                "{} frame(s) rendered from project \"{}\" (ruler duration {:.2}s).",
                frames.len(),
                doc.project.title,
                ruler_end
            );
            Ok((intro, true, frames))
        }
        FrameTarget::VideoFile { path, duration_sec } => {
            let times = match at_sec {
                Some(ts) => {
                    if let Some(dur) = *duration_sec {
                        compute_frame_times(dur, Some(ts), ts.len(), None, None)
                    } else {
                        ts.to_vec()
                    }
                }
                None => {
                    let dur = duration_sec.ok_or_else(|| {
                        anyhow::anyhow!(
                            "Could not probe duration of \"{}\"; pass explicit `atSec` timestamps.",
                            path.display()
                        )
                    })?;
                    compute_frame_times(dur, None, count, start_sec, end_sec)
                }
            };
            let frames = perception.extract_video_file_frames(path, &times, render_width)?;
            ensure!(
                !frames.is_empty(),
                "No frames could be extracted from \"{}\".",
                path.display()
            );
            let intro = match duration_sec {
                Some(dur) => format!(
                    "{} frame(s) extracted from {} (duration {:.2}s).",
                    frames.len(),
                    path.display(),
                    dur
                ),
                None => format!("{} frame(s) extracted from {}.", frames.len(), path.display()),
            };
            Ok((intro, false, frames))
        }
    }
}

fn get_frames(ctx: &McpCoreContext, args: &Value) -> Result<McpCallToolResult> {
    let perception = require_perception(ctx)?;
    let at_sec = parse_at_sec(args, MAX_FRAMES)?;
    let (start_sec, end_sec) = parse_span(args, at_sec.is_some())?;
    let count = parse_count(args, 6, MAX_FRAMES)?;
    let region = parse_region(args)?;
    let max_width = match args.get("maxWidth") {
        None | Some(Value::Null) => DEFAULT_FRAME_WIDTH,
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("`maxWidth` must be an integer"))?
                as u32;
            ensure!(
                (64..=3840).contains(&n),
                "`maxWidth` must be between 64 and 3840"
            );
            n
        }
    };

    let target = resolve_frame_target(ctx, perception, args)?;
    let render_width = if region.is_some() {
        FULL_FRAME_WIDTH
    } else {
        max_width
    };
    let (intro, is_project, frames) = render_target_frames(
        perception,
        &target,
        at_sec.as_deref(),
        count,
        start_sec,
        end_sec,
        render_width,
    )?;

    let mut content = Vec::with_capacity(1 + frames.len() * 2);
    content.push(McpContent::text(intro));
    for f in frames {
        let jpeg = if let Some(ref reg) = region {
            perception.crop_jpeg(&f.jpeg, reg, max_width)?
        } else {
            f.jpeg
        };
        let caption = if is_project {
            format!("{:.2}s on the ruler ({}x{})", f.sec, f.width, f.height)
        } else {
            format!("{:.2}s ({}x{})", f.sec, f.width, f.height)
        };
        content.push(McpContent::text(caption));
        content.push(McpContent::image(base64_encode(&jpeg), "image/jpeg"));
    }

    Ok(McpCallToolResult::ok_contents(content))
}

fn get_contact_sheet(ctx: &McpCoreContext, args: &Value) -> Result<McpCallToolResult> {
    let perception = require_perception(ctx)?;
    let at_sec = parse_at_sec(args, MAX_SHEET_FRAMES)?;
    let (start_sec, end_sec) = parse_span(args, at_sec.is_some())?;
    let count = parse_count(args, 12, MAX_SHEET_FRAMES)?;
    let region = parse_region(args)?;
    let wanted = at_sec.as_ref().map_or(count, Vec::len);
    let columns = match args.get("columns") {
        None | Some(Value::Null) => {
            if wanted > 24 {
                6
            } else if wanted > 12 {
                5
            } else {
                4
            }
        }
        Some(v) => {
            let c = v
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("`columns` must be an integer between 2 and 6"))?
                as usize;
            ensure!((2..=6).contains(&c), "`columns` must be between 2 and 6");
            c
        }
    };

    let tile_width = tile_width_for(columns);
    let render_width = if region.is_some() {
        FULL_FRAME_WIDTH
    } else {
        tile_width
    };
    let target = resolve_frame_target(ctx, perception, args)?;
    let (intro, _is_project, frames) = render_target_frames(
        perception,
        &target,
        at_sec.as_deref(),
        count,
        start_sec,
        end_sec,
        render_width,
    )?;

    let mut tiles = Vec::with_capacity(frames.len());
    let mut labels = Vec::with_capacity(frames.len());
    for f in frames {
        let jpeg = if let Some(ref reg) = region {
            perception.crop_jpeg(&f.jpeg, reg, tile_width)?
        } else {
            f.jpeg
        };
        let label = format!("{:.2}s", f.sec);
        labels.push(label.clone());
        tiles.push(McpContactSheetTile {
            jpeg: Some(jpeg),
            label,
        });
    }

    let (sheet_jpeg, width, height) = perception.compose_contact_sheet(&tiles, columns)?;
    let summary = format!(
        "{intro} Contact sheet {width}x{height}, {columns} across, in reading order: {}.",
        labels.join(", ")
    );
    Ok(McpCallToolResult::ok_contents(vec![
        McpContent::text(summary),
        McpContent::image(base64_encode(&sheet_jpeg), "image/jpeg"),
    ]))
}

fn get_before_after(ctx: &McpCoreContext, args: &Value) -> Result<McpCallToolResult> {
    let perception = require_perception(ctx)?;
    let project_id = resolve_project_id(ctx, args)?;
    let checkpoint_id = opt_str(args, "checkpointId")?;
    let at_sec = parse_at_sec(args, MAX_PAIRS)?;
    let (start_sec, end_sec) = parse_span(args, at_sec.is_some())?;
    let count = parse_count(args, 4, MAX_PAIRS)?;
    let region = parse_region(args)?;

    let current = ctx.read_project(&project_id)?;
    let Some(before) = ctx.store.read_checkpoint(&project_id, checkpoint_id)? else {
        bail!(
            "No checkpoint found for project `{project_id}`{}. Call `createCheckpoint` first.",
            checkpoint_id
                .map(|id| format!(" (checkpointId `{id}`)"))
                .unwrap_or_default()
        );
    };

    let before_end = ruler_end_sec(&before);
    let current_end = ruler_end_sec(&current);
    let max_end = before_end.max(current_end);
    ensure!(
        max_end > 0.0,
        "Neither the checkpoint nor the current project has any clips to compare."
    );

    let times = match at_sec {
        Some(ts) => ts.into_iter().map(|t| t.min(max_end).max(0.0)).collect(),
        None => compute_frame_times(max_end, None, count, start_sec, end_sec),
    };

    let tile_width = tile_width_for(2);
    let render_width = if region.is_some() {
        FULL_FRAME_WIDTH
    } else {
        tile_width
    };

    let render_side = |doc: &AxcutDocument, end: f64| -> Result<Vec<Option<Vec<u8>>>> {
        if doc.timeline.clips.is_empty() || end <= 0.0 {
            return Ok(vec![None; times.len()]);
        }
        let in_range_idx: Vec<usize> = times
            .iter()
            .enumerate()
            .filter(|(_, &t)| t <= end + 1e-6)
            .map(|(i, _)| i)
            .collect();
        if in_range_idx.is_empty() {
            return Ok(vec![None; times.len()]);
        }
        let query_times: Vec<f64> = in_range_idx
            .iter()
            .map(|&i| times[i].min((end - END_MARGIN_SEC).max(0.0)))
            .collect();
        let rendered = perception.render_project_frames(doc, &query_times, render_width)?;
        let mut out = vec![None; times.len()];
        for (&slot, frame) in in_range_idx.iter().zip(rendered) {
            out[slot] = Some(frame.jpeg);
        }
        Ok(out)
    };

    let before_frames = render_side(&before, before_end)?;
    let after_frames = render_side(&current, current_end)?;

    let pairs: Vec<McpBeforeAfterPair> = times
        .iter()
        .enumerate()
        .map(|(i, &sec)| McpBeforeAfterPair {
            sec,
            before_jpeg: before_frames[i].clone(),
            after_jpeg: after_frames[i].clone(),
        })
        .collect();

    let sheet = perception.compose_before_after_sheet(&pairs, region.as_ref())?;
    let intro = format!(
        "{} moment(s) of project \"{}\", one per row: left = checkpoint, right = current ({}x{}).",
        pairs.len(),
        current.project.title,
        sheet.width,
        sheet.height
    );
    let metadata = serde_json::to_string(&json!({
        "projectId": project_id,
        "checkpointId": checkpoint_id,
        "width": sheet.width,
        "height": sheet.height,
        "moments": sheet.moments,
    }))?;

    Ok(McpCallToolResult::ok_contents(vec![
        McpContent::text(intro),
        McpContent::text(metadata),
        McpContent::image(base64_encode(&sheet.jpeg), "image/jpeg"),
    ]))
}

fn get_cursor_track(ctx: &McpCoreContext, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let asset_id = opt_str(args, "assetId")?;
    let max_points = match args.get("maxPoints") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("`maxPoints` must be a positive integer"))?
                as usize;
            ensure!(
                (1..=2000).contains(&n),
                "`maxPoints` must be between 1 and 2000"
            );
            Some(n)
        }
    };

    let doc = ctx.read_project(&project_id)?;
    if let Some(perception) = ctx.perception.as_deref() {
        let val = perception.read_document_cursor_track(&doc, asset_id, max_points)?;
        return McpCallToolResult::ok_json(&val);
    }

    // Pure-core fallback when no perception host is attached: honest `no-sidecar` vs `unavailable`.
    let resolved_id = asset_id
        .or(doc.project.primary_asset_id.as_deref())
        .or_else(|| doc.assets.first().map(|a| a.id.as_str()))
        .ok_or_else(|| anyhow::anyhow!("Project has no assets — no cursor track to read."))?;
    let asset = doc
        .assets
        .iter()
        .find(|a| a.id == resolved_id)
        .ok_or_else(|| anyhow::anyhow!("Unknown asset: {resolved_id}"))?;
    match probe_cursor_sidecar(asset) {
        CursorProbeResult::Ok { samples } => {
            let cap = max_points.unwrap_or(400);
            let step = (samples.len().div_ceil(cap)).max(1);
            let points: Vec<Value> = samples
                .iter()
                .step_by(step)
                .map(|s| {
                    json!({
                        "atSec": (s.time_ms / 1000.0 * 100.0).round() / 100.0,
                        "cx": (s.cx * 1000.0).round() / 1000.0,
                        "cy": (s.cy * 1000.0).round() / 1000.0,
                        "kind": s.interaction_type.as_deref().filter(|k| *k != "move"),
                    })
                })
                .collect();
            McpCallToolResult::ok_json(&json!({
                "available": true,
                "assetId": asset.id,
                "sampleCount": samples.len(),
                "pointCount": points.len(),
                "points": points,
            }))
        }
        CursorProbeResult::NoSidecar => McpCallToolResult::ok_json(&json!({
            "available": false,
            "reason": "no-sidecar",
            "assetId": asset.id,
            "note": "Checked: this asset has no cursor-telemetry sidecar.",
        })),
        CursorProbeResult::Unavailable => McpCallToolResult::ok_json(&json!({
            "available": false,
            "reason": "unavailable",
            "assetId": asset.id,
            "note": "Cursor telemetry could not be inspected for this asset.",
        })),
    }
}

fn get_audio_report(ctx: &McpCoreContext, args: &Value) -> Result<McpCallToolResult> {
    let perception = require_perception(ctx)?;
    let explicit_project_id = opt_str(args, "projectId")?;
    let explicit_path = opt_str(args, "path")?;
    let audio_id = opt_str(args, "audioId")?;

    if explicit_project_id.is_some() && explicit_path.is_some() {
        bail!("Pass either `projectId` or `path`, not both.");
    }
    if explicit_path.is_some() && audio_id.is_some() {
        bail!("`audioId` applies to a project, not a standalone file `path`.");
    }

    if let Some(p_str) = explicit_path {
        let p = Path::new(p_str);
        ensure!(p.is_absolute(), "The audio/media `path` must be absolute, got \"{p_str}\".");
        ensure!(p.is_file(), "Audio/media file not found: \"{p_str}\".");
        let report = perception.measure_media_audio(p)?;
        return McpCallToolResult::ok_json(&report);
    }

    let project_id = resolve_project_id(ctx, args)?;
    let doc = ctx.read_project(&project_id)?;
    let report = perception.measure_document_audio(&doc, audio_id)?;
    McpCallToolResult::ok_json(&report)
}

fn export_audio(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    if !ctx.edits_enabled() {
        return consent_refusal(name);
    }
    let perception = require_perception(ctx)?;
    let project_id = resolve_project_id(ctx, args)?;
    let out_str = opt_str(args, "outputPath")?
        .or(opt_str(args, "path")?)
        .ok_or_else(|| anyhow::anyhow!("missing required string argument `outputPath`"))?;
    let out_path = Path::new(out_str);
    ensure!(
        out_path.is_absolute(),
        "Choose an absolute `outputPath`, got \"{out_str}\"."
    );
    ensure!(
        !out_path.exists(),
        "Choose an unused destination `outputPath` (\"{out_str}\" already exists)."
    );

    let ext_from_path = out_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let format = opt_str(args, "format")?
        .map(|s| s.trim_start_matches('.').to_ascii_lowercase())
        .unwrap_or(ext_from_path);
    ensure!(
        matches!(format.as_str(), "wav" | "mp3" | "m4a" | "aac" | "flac" | "ogg"),
        "Unsupported audio format \"{format}\". Choose wav, mp3, m4a, aac, flac, or ogg."
    );

    let audio_id = opt_str(args, "audioId")?;
    let doc = ctx.read_project(&project_id)?;
    ensure!(
        !doc.assets
            .iter()
            .any(|a| Path::new(&a.original_path) == out_path),
        "Refusing to overwrite a project source file."
    );

    perception.export_audio_track_file(&doc, out_path, &format, audio_id)?;
    let bytes = std::fs::metadata(out_path).map(|m| m.len()).unwrap_or(0);
    McpCallToolResult::ok_json(&json!({
        "ok": true,
        "projectId": project_id,
        "path": out_str,
        "outputPath": out_str,
        "format": format,
        "bytes": bytes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc_4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert!(base64_encode(&[0xff, 0xd8, 0xff, 0xe0]).starts_with("/9j/"));
    }
}
