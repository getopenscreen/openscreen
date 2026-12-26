//! Media management, 3-OS live screen capture routing, and synthetic pointer
//! track tools (`importMedia`, `removeMedia`, `listSources`, `startRecording`,
//! `stopRecording`, `waitForRecording`, `setPointerTrack`).
//!
//! Mirrors `electron/mcp/project-tools.ts` and `electron/mcp/media-tools.ts`.
//! In pure headless stdio mode (`ctx.live_capture.is_none()`), capture tools
//! return a structured `desktop_app_required` error — never fake success.

use std::path::Path;

use anyhow::{bail, ensure, Result};
use openscreen_core::document::{AssetKind, AxcutAsset, AxcutAssetVideo, AxcutDocument};
use openscreen_core::store::{
    document_with_asset, document_without_asset, next_unique_id, write_file_atomic,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::document_view::CursorSidecarSample;
use super::editing::plan_auto_zooms_for_clip;
use super::{
    apply_project_mutation, consent_refusal, project_id_property, require_str, resolve_project_id,
    McpCallToolResult, McpCoreContext, McpToolAnnotations, McpToolDefinition,
};

pub const MEDIA_TOOL_NAMES: &[&str] = &[
    "importMedia",
    "removeMedia",
    "listSources",
    "startRecording",
    "stopRecording",
    "waitForRecording",
    "setPointerTrack",
];

const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mov", "m4v", "webm", "mkv", "avi", "wmv"];
const AUDIO_EXTENSIONS: &[&str] = &["mp3", "wav", "m4a", "aac", "flac", "ogg", "oga", "opus", "webm"];
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp"];

pub const DEFAULT_HOLD_SEC: f64 = 5.0;
pub const MIN_HOLD_SEC: f64 = 0.5;
pub const MAX_HOLD_SEC: f64 = 60.0;

const POINTER_STEP_MS: f64 = 33.0;
const POINTER_TRAVEL_MS: f64 = 600.0;
const CLICK_HOLD_MS: f64 = 80.0;

pub(super) fn definitions() -> [McpToolDefinition; 7] {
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
    let destructive = McpToolAnnotations {
        read_only_hint: false,
        destructive_hint: true,
        open_world_hint: false,
    };

    [
        McpToolDefinition {
            name: "importMedia",
            description: "Import a local video (.mp4, .mov, .m4v, .webm, .mkv, .avi, .wmv), audio (.mp3, .wav, .m4a, .aac, .flac, .ogg, .oga, .opus, .webm), or image (.png, .jpg, .jpeg, .webp — converted via FFmpeg into a silent `holdSec`-second MP4 clip) into the project's assets without placing it on the timeline. Sets `primaryAssetId` for video/image assets when none is set yet.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "path": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Absolute path to the local video, audio, or image file."
                    },
                    "holdSec": {
                        "type": "number",
                        "minimum": MIN_HOLD_SEC,
                        "maximum": MAX_HOLD_SEC,
                        "default": DEFAULT_HOLD_SEC,
                        "description": "For image imports only: duration in seconds of the generated silent still MP4 clip."
                    },
                    "kind": {
                        "type": "string",
                        "enum": ["video", "audio"],
                        "description": "Override inferred asset kind (e.g. pass \"audio\" for an audio-only .webm)."
                    },
                    "label": {
                        "type": "string",
                        "description": "Display label in the project's media list (defaults to filename)."
                    }
                },
                "required": ["path"]
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "removeMedia",
            description: "Remove an unused media asset (`assetId`) from the project without deleting the file on disk. Refuses while any timeline clip or audio track still references it.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "assetId": { "type": "string", "minLength": 1 }
                },
                "required": ["assetId"]
            }),
            annotations: destructive.clone(),
        },
        McpToolDefinition {
            name: "listSources",
            description: "List displays, windows, microphones, and cameras available for live screen capture in the running OpenScreen desktop app.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
            annotations: read.clone(),
        },
        McpToolDefinition {
            name: "startRecording",
            description: "Start a live screen recording of a window or display (with optional system audio, microphone, webcam, and editable cursor telemetry) in the running OpenScreen desktop app.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "window": { "type": "string", "description": "Case-insensitive substring of the window title to capture (takes precedence over `display`)." },
                    "display": { "type": "integer", "minimum": 0, "default": 0, "description": "Display index from listSources." },
                    "systemAudio": { "type": "boolean", "default": false },
                    "microphone": { "type": ["boolean", "string"], "description": "true for default mic, false to disable, or substring of a microphone name." },
                    "camera": { "type": ["boolean", "string"], "description": "true for selected camera, false to disable, or substring of a camera name." },
                    "cursor": { "type": "string", "enum": ["editable-overlay", "system"], "default": "editable-overlay" }
                }
            }),
            annotations: write.clone(),
        },
        McpToolDefinition {
            name: "stopRecording",
            description: "Stop the active live screen recording in the OpenScreen desktop app and turn the take into an editable project (returning projectId, videoPath, durationSec, recordingStartedAt, and autoZooms).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Optional project title for the finished take." }
                }
            }),
            annotations: write,
        },
        McpToolDefinition {
            name: "waitForRecording",
            description: "Wait for an active recording in the OpenScreen desktop app (including one started manually by the user) to finish saving and return its project metadata. Never starts or stops capture.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "timeoutSec": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 3600,
                        "default": 300
                    }
                }
            }),
            annotations: read,
        },
        McpToolDefinition {
            name: "setPointerTrack",
            description: "Generate and atomically write a `<video>.cursor.json` pointer telemetry sidecar from scripted pointer events (`at`, `x`, `y`, optional `click`), and plan click-clustered auto-zooms on the new track.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": project_id,
                    "assetId": { "type": "string", "minLength": 1, "description": "Optional asset ID; defaults to primaryAssetId." },
                    "videoPath": { "type": "string", "minLength": 1, "description": "Optional override path to the take video file." },
                    "events": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "at": { "type": "number", "description": "Timestamp in ms on the same clock as `recordingStartedAt` (or ms from start when recordingStartedAt = 0)." },
                                "x": { "type": "number", "minimum": 0, "maximum": 1 },
                                "y": { "type": "number", "minimum": 0, "maximum": 1 },
                                "click": { "type": "boolean" }
                            },
                            "required": ["at", "x", "y"]
                        }
                    },
                    "recordingStartedAt": {
                        "type": "number",
                        "description": "Epoch ms of the video's first frame (defaults to the session's recorded start time if captured via stopRecording; pass 0 for video-relative ms)."
                    }
                },
                "required": ["events"]
            }),
            annotations: destructive,
        },
    ]
}

pub(super) fn call(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    match name {
        "importMedia" => import_media(ctx, name, args),
        "removeMedia" => remove_media(ctx, name, args),
        "listSources" => list_sources(ctx),
        "startRecording" => start_recording(ctx, name, args),
        "stopRecording" => stop_recording(ctx, args),
        "waitForRecording" => wait_for_recording(ctx, args),
        "setPointerTrack" => set_pointer_track(ctx, name, args),
        _ => bail!("Unknown media MCP tool `{name}`"),
    }
}

fn desktop_app_required_err(tool: &str) -> Result<McpCallToolResult> {
    McpCallToolResult::err_json(&json!({
        "error": "desktop_app_required",
        "tool": tool,
        "message": format!(
            "`{tool}` requires the running OpenScreen desktop app for live screen capture. Launch OpenScreen desktop (which exposes its live capture bridge over the local app channel and loopback HTTP MCP server)."
        )
    }))
}

fn extension_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn is_image_ext(ext: &str) -> bool {
    IMAGE_EXTENSIONS.contains(&ext)
}

fn is_video_ext(ext: &str) -> bool {
    VIDEO_EXTENSIONS.contains(&ext)
}

fn is_audio_ext(ext: &str) -> bool {
    AUDIO_EXTENSIONS.contains(&ext)
}

fn import_media(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let path_str = require_str(args, "path")?.trim();
    let file_path = Path::new(path_str);
    ensure!(
        file_path.is_absolute(),
        "The path must be absolute, got \"{path_str}\"."
    );
    ensure!(file_path.is_file(), "No file at \"{path_str}\".");

    let ext = extension_lower(file_path);
    let explicit_kind = args
        .get("kind")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    let hold_sec_arg = match args.get("holdSec") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n = v
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("`holdSec` must be a number"))?;
            ensure!(
                n.is_finite() && (MIN_HOLD_SEC..=MAX_HOLD_SEC).contains(&n),
                "`holdSec` must be between {MIN_HOLD_SEC} and {MAX_HOLD_SEC} seconds"
            );
            Some(n)
        }
    };
    let explicit_label = args
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let is_image = explicit_kind.as_deref() != Some("audio") && is_image_ext(&ext);
    if hold_sec_arg.is_some() && !is_image {
        bail!("`holdSec` is for an image import only.");
    }

    let label = explicit_label.unwrap_or_else(|| {
        file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("media")
            .to_owned()
    });

    if is_image {
        let hold_sec = hold_sec_arg.unwrap_or(DEFAULT_HOLD_SEC);
        let perception = ctx.perception.as_deref().ok_or_else(|| {
            anyhow::anyhow!("Image import requires the native media host (FFmpeg) to build a silent still MP4 clip.")
        })?;
        // Check consent before invoking FFmpeg so a disabled edits switch never writes disk files.
        if !ctx.edits_enabled() {
            return consent_refusal(name);
        }
        let still = perception.make_still_clip(file_path, hold_sec)?;
        let asset_id = next_unique_id("asset");
        let asset = AxcutAsset {
            id: asset_id.clone(),
            kind: AssetKind::Video,
            label: label.clone(),
            original_path: still.path.clone(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(still.duration_sec),
            size_bytes: Some(still.size_bytes),
            video: Some(AxcutAssetVideo {
                codec: "h264".into(),
                width: still.width,
                height: still.height,
                fps: 30.0,
            }),
            audio: None,
            transcription_failure: None,
            camera_track: None,
        };
        return apply_project_mutation(ctx, name, &project_id, true, |doc| {
            let updated = document_with_asset(doc.clone(), asset);
            let primary = updated.project.primary_asset_id.clone();
            *doc = updated;
            Ok(json!({
                "ok": true,
                "assetId": asset_id,
                "kind": "video",
                "still": true,
                "label": label,
                "durationSec": still.duration_sec,
                "width": still.width,
                "height": still.height,
                "path": still.path,
                "primaryAssetId": primary,
            }))
        });
    }

    // Video or audio asset import
    let resolved_kind = match explicit_kind.as_deref() {
        Some("audio") => {
            ensure!(
                is_audio_ext(&ext),
                "Unsupported audio extension \".{ext}\". Supported: .mp3, .wav, .m4a, .aac, .flac, .ogg, .oga, .opus, .webm."
            );
            AssetKind::Audio
        }
        Some("video") => {
            ensure!(
                is_video_ext(&ext),
                "Unsupported video extension \".{ext}\". Supported: .mp4, .mov, .m4v, .webm, .mkv, .avi, .wmv. Image: .png, .jpg, .jpeg, .webp."
            );
            AssetKind::Video
        }
        Some(other) => bail!("Unsupported `kind` \"{other}\"; expected \"video\" or \"audio\"."),
        None => {
            if is_audio_ext(&ext) && !is_video_ext(&ext) {
                AssetKind::Audio
            } else if is_video_ext(&ext) {
                AssetKind::Video
            } else {
                bail!(
                    "Unsupported media extension \".{ext}\". Video: .mp4, .mov, .m4v, .webm, .mkv, .avi, .wmv. Audio: .mp3, .wav, .m4a, .aac, .flac, .ogg, .oga, .opus, .webm. Image: .png, .jpg, .jpeg, .webp."
                );
            }
        }
    };

    let size_bytes = std::fs::metadata(file_path).ok().map(|m| m.len());
    let probed = ctx
        .perception
        .as_deref()
        .and_then(|p| p.probe_media(file_path));
    let duration_sec = probed
        .as_ref()
        .and_then(|p| p.duration_sec)
        .filter(|d| d.is_finite() && *d > 0.0);
    let video_meta = if resolved_kind == AssetKind::Video {
        probed
            .as_ref()
            .filter(|p| p.width > 0 && p.height > 0)
            .map(|p| AxcutAssetVideo {
                codec: p.codec.clone(),
                width: p.width,
                height: p.height,
                fps: p.fps,
            })
    } else {
        None
    };
    let audio_meta = probed.and_then(|p| p.audio);

    let asset_id = next_unique_id("asset");
    let kind_str = if resolved_kind == AssetKind::Audio {
        "audio"
    } else {
        "video"
    };
    let asset = AxcutAsset {
        id: asset_id.clone(),
        kind: resolved_kind,
        label: label.clone(),
        original_path: path_str.to_owned(),
        proxy_path: None,
        waveform_path: None,
        duration_sec,
        size_bytes,
        video: video_meta,
        audio: audio_meta,
        transcription_failure: None,
        camera_track: None,
    };

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let updated = document_with_asset(doc.clone(), asset);
        let primary = updated.project.primary_asset_id.clone();
        *doc = updated;
        Ok(json!({
            "ok": true,
            "assetId": asset_id,
            "kind": kind_str,
            "label": label,
            "durationSec": duration_sec,
            "primaryAssetId": primary,
        }))
    })
}

fn remove_media(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let asset_id = require_str(args, "assetId")?.to_owned();

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        if !doc.assets.iter().any(|a| a.id == asset_id) {
            bail!(
                "Unknown asset: {asset_id}. `getCurrentDocument` lists the project's assets."
            );
        }
        let clips: Vec<&str> = doc
            .timeline
            .clips
            .iter()
            .filter(|c| c.asset_id == asset_id)
            .map(|c| c.id.as_str())
            .collect();
        let tracks: Vec<&str> = doc
            .audio_tracks
            .iter()
            .filter(|t| t.asset_id == asset_id)
            .map(|t| t.id.as_str())
            .collect();
        if !clips.is_empty() || !tracks.is_empty() {
            let mut uses = Vec::new();
            if !clips.is_empty() {
                uses.push(format!("clips {} (removeClip)", clips.join(", ")));
            }
            if !tracks.is_empty() {
                uses.push(format!(
                    "audio tracks {} (removeModifier)",
                    tracks.join(", ")
                ));
            }
            bail!(
                "Asset {asset_id} is still on the timeline, so nothing was removed. Remove its {} first.",
                uses.join(" and its ")
            );
        }
        let updated = document_without_asset(doc.clone(), &asset_id);
        let primary = updated.project.primary_asset_id.clone();
        *doc = updated;
        Ok(json!({
            "ok": true,
            "removed": asset_id,
            "primaryAssetId": primary,
        }))
    })
}

fn list_sources(ctx: &McpCoreContext) -> Result<McpCallToolResult> {
    let Some(host) = ctx.live_capture.as_deref() else {
        return desktop_app_required_err("listSources");
    };
    let sources = host.list_sources()?;
    McpCallToolResult::ok_json(&sources)
}

fn start_recording(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    if !ctx.edits_enabled() {
        return consent_refusal(name);
    }
    let Some(host) = ctx.live_capture.as_deref() else {
        return desktop_app_required_err("startRecording");
    };
    let result = host.start_recording(args)?;
    McpCallToolResult::ok_json(&result)
}

fn remember_take_start(ctx: &McpCoreContext, result: &Value) {
    let Some(video_path) = result.get("videoPath").and_then(Value::as_str) else {
        return;
    };
    let Some(started_at) = result.get("recordingStartedAt").and_then(Value::as_f64) else {
        return;
    };
    if !video_path.is_empty() && started_at.is_finite() {
        if let Ok(mut map) = ctx.recording_starts.lock() {
            map.insert(video_path.to_owned(), started_at);
        }
    }
}

fn ensure_take_checkpoint(ctx: &McpCoreContext, result: &mut Value) {
    let Some(obj) = result.as_object_mut() else {
        return;
    };
    if obj.get("checkpointId").and_then(Value::as_str).is_some() {
        return;
    }
    let Some(pid) = obj
        .get("projectId")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
    else {
        return;
    };
    if let Ok(doc) = ctx.read_project(&pid) {
        if let Ok(summary) = ctx
            .store
            .create_checkpoint(&doc, Some("recording".to_owned()))
        {
            obj.insert("checkpointId".into(), json!(summary.checkpoint_id));
        }
    }
}

fn stop_recording(ctx: &McpCoreContext, args: &Value) -> Result<McpCallToolResult> {
    let Some(host) = ctx.live_capture.as_deref() else {
        return desktop_app_required_err("stopRecording");
    };
    let title = args
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut result = host.stop_recording(title)?;
    remember_take_start(ctx, &result);
    ensure_take_checkpoint(ctx, &mut result);
    McpCallToolResult::ok_json(&result)
}

fn wait_for_recording(ctx: &McpCoreContext, args: &Value) -> Result<McpCallToolResult> {
    let Some(host) = ctx.live_capture.as_deref() else {
        return desktop_app_required_err("waitForRecording");
    };
    let timeout_sec = match args.get("timeoutSec") {
        None | Some(Value::Null) => 300_u64,
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("`timeoutSec` must be an integer between 1 and 3600"))?;
            ensure!(
                (1..=3600).contains(&n),
                "`timeoutSec` must be between 1 and 3600"
            );
            n
        }
    };
    let mut result = host.wait_for_recording(timeout_sec * 1000)?;
    remember_take_start(ctx, &result);
    ensure_take_checkpoint(ctx, &mut result);
    McpCallToolResult::ok_json(&result)
}

#[derive(Debug, Clone, Deserialize)]
struct PointerEventInput {
    at: f64,
    x: f64,
    y: f64,
    #[serde(default)]
    click: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct GeneratedCursorSample {
    time_ms: i64,
    cx: f64,
    cy: f64,
    visible: bool,
    asset_id: Option<String>,
    cursor_type: Option<String>,
    interaction_type: &'static str,
}

fn generate_pointer_samples(
    events: &[PointerEventInput],
    started_at: f64,
    duration_ms: f64,
) -> Vec<GeneratedCursorSample> {
    if events.is_empty() {
        return Vec::new();
    }
    let mut sorted = events.to_vec();
    sorted.sort_by(|a, b| a.at.total_cmp(&b.at));

    let make = |t: f64, cx: f64, cy: f64, kind: &'static str| GeneratedCursorSample {
        time_ms: t.round() as i64,
        cx,
        cy,
        visible: true,
        asset_id: None,
        cursor_type: None,
        interaction_type: kind,
    };

    let mut samples = Vec::new();
    let mut from_t = 0.0_f64;
    let mut from_x = sorted[0].x;
    let mut from_y = sorted[0].y;

    for ev in &sorted {
        let t = (ev.at - started_at).max(from_t).min(duration_ms);
        let glide_start = from_t.max(t - POINTER_TRAVEL_MS);
        let mut s = from_t;
        while s < glide_start {
            samples.push(make(s, from_x, from_y, "move"));
            s += POINTER_STEP_MS;
        }
        let span = (t - glide_start).max(1e-6);
        let mut s = glide_start;
        while s < t {
            let k = ((s - glide_start) / span).clamp(0.0, 1.0);
            let eased = if k < 0.5 {
                2.0 * k * k
            } else {
                1.0 - (-2.0 * k + 2.0).powi(2) / 2.0
            };
            samples.push(make(
                s,
                from_x + (ev.x - from_x) * eased,
                from_y + (ev.y - from_y) * eased,
                "move",
            ));
            s += POINTER_STEP_MS;
        }
        samples.push(make(t, ev.x, ev.y, if ev.click { "click" } else { "move" }));
        if ev.click {
            samples.push(make((t + CLICK_HOLD_MS).min(duration_ms), ev.x, ev.y, "mouseup"));
        }
        from_t = if ev.click {
            (t + CLICK_HOLD_MS).min(duration_ms)
        } else {
            t
        };
        from_x = ev.x;
        from_y = ev.y;
    }

    let mut s = from_t + POINTER_STEP_MS;
    while s <= duration_ms {
        samples.push(make(s, from_x, from_y, "move"));
        s += POINTER_STEP_MS;
    }
    samples
}

fn resolve_pointer_asset<'a>(
    doc: &'a AxcutDocument,
    explicit_asset_id: Option<&str>,
    explicit_video_path: Option<&str>,
) -> Result<&'a AxcutAsset> {
    if let Some(aid) = explicit_asset_id {
        return doc
            .assets
            .iter()
            .find(|a| a.id == aid)
            .ok_or_else(|| anyhow::anyhow!("Unknown asset `{aid}`."));
    }
    if let Some(vp) = explicit_video_path {
        if let Some(found) = doc.assets.iter().find(|a| a.original_path == vp) {
            return Ok(found);
        }
    }
    if let Some(pid) = doc.project.primary_asset_id.as_deref() {
        if let Some(found) = doc.assets.iter().find(|a| a.id == pid) {
            return Ok(found);
        }
    }
    doc.assets
        .iter()
        .find(|a| a.kind == AssetKind::Video)
        .ok_or_else(|| anyhow::anyhow!("This project has no video asset to attach a pointer track to."))
}

fn set_pointer_track(ctx: &McpCoreContext, name: &str, args: &Value) -> Result<McpCallToolResult> {
    let project_id = resolve_project_id(ctx, args)?;
    let explicit_asset_id = args
        .get("assetId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let explicit_video_path = args
        .get("videoPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let recording_started_at = match args.get("recordingStartedAt") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n = v
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("`recordingStartedAt` must be a number"))?;
            ensure!(n.is_finite(), "`recordingStartedAt` must be finite");
            Some(n)
        }
    };

    let raw_events = args
        .get("events")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| anyhow::anyhow!("`events` must be a non-empty array"))?;
    let mut events = Vec::with_capacity(raw_events.len());
    for item in raw_events {
        let ev: PointerEventInput = serde_json::from_value(item.clone())?;
        ensure!(
            ev.at.is_finite()
                && ev.x.is_finite()
                && ev.y.is_finite()
                && (0.0..=1.0).contains(&ev.x)
                && (0.0..=1.0).contains(&ev.y),
            "each pointer event must have finite `at` and normalized `x`/`y` in [0, 1]"
        );
        events.push(ev);
    }

    apply_project_mutation(ctx, name, &project_id, true, |doc| {
        let asset = resolve_pointer_asset(
            doc,
            explicit_asset_id.as_deref(),
            explicit_video_path.as_deref(),
        )?
        .clone();
        let target_video = explicit_video_path
            .as_deref()
            .unwrap_or(asset.original_path.as_str())
            .trim();
        ensure!(
            !target_video.is_empty(),
            "Asset `{}` has no video file path on disk.",
            asset.id
        );
        let duration_sec = asset
            .duration_sec
            .or_else(|| {
                doc.timeline
                    .clips
                    .iter()
                    .filter(|c| c.asset_id == asset.id)
                    .map(|c| c.resolved_source_end_sec())
                    .fold(None, |acc, v| Some(acc.map_or(v, |a: f64| a.max(v))))
            })
            .filter(|d| d.is_finite() && *d > 0.0)
            .ok_or_else(|| anyhow::anyhow!("Video asset `{}` has unknown duration.", asset.id))?;

        let started_at = recording_started_at
            .or_else(|| {
                ctx.recording_starts
                    .lock()
                    .ok()
                    .and_then(|map| map.get(target_video).copied())
            })
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "This video's start time is unknown. Pass `recordingStartedAt` (epoch ms of the first frame, or 0 if event `at` values are milliseconds into the video)."
                )
            })?;

        let samples = generate_pointer_samples(&events, started_at, duration_sec * 1000.0);
        let sidecar = json!({
            "version": 2,
            "provider": "native",
            "samples": samples,
            "assets": [],
        });
        let sidecar_path = std::path::PathBuf::from(format!("{target_video}.cursor.json"));
        let bytes = serde_json::to_vec_pretty(&sidecar)?;
        write_file_atomic(&sidecar_path, &bytes)?;

        // Plan auto-zooms on the new clicks for clips backed by this asset, keeping clear of existing zooms.
        let mut planned = Vec::new();
        if let Some(perception) = ctx.perception.as_deref() {
            for clip in doc.timeline.clips.iter().filter(|c| c.asset_id == asset.id) {
                let dur_ms = ((clip.timeline_end_sec - clip.timeline_start_sec).max(0.0)) * 1000.0;
                planned.extend(perception.plan_auto_zooms_for_clip(
                    &sidecar_path,
                    dur_ms,
                    &clip.id,
                    clip.timeline_start_sec,
                    clip.source_start_sec,
                ));
            }
        } else {
            let core_samples: Vec<CursorSidecarSample> = samples
                .iter()
                .map(|s| CursorSidecarSample {
                    time_ms: s.time_ms as f64,
                    cx: s.cx,
                    cy: s.cy,
                    visible: Some(s.visible),
                    interaction_type: Some(s.interaction_type.to_owned()),
                })
                .collect();
            for clip in doc.timeline.clips.iter().filter(|c| c.asset_id == asset.id) {
                planned.extend(plan_auto_zooms_for_clip(&core_samples, clip));
            }
        }

        let mut added = 0usize;
        for cand in planned {
            let overlaps = doc
                .zoom_ranges
                .iter()
                .any(|z| z.start_ms < cand.end_ms && z.end_ms > cand.start_ms);
            if !overlaps {
                doc.zoom_ranges.push(cand);
                added += 1;
            }
        }

        let mut out = Map::new();
        out.insert("ok".into(), json!(true));
        out.insert("assetId".into(), json!(asset.id));
        out.insert(
            "sidecarPath".into(),
            json!(sidecar_path.to_string_lossy().as_ref()),
        );
        out.insert("samples".into(), json!(samples.len()));
        out.insert("autoZoomsAdded".into(), json!(added));
        Ok(Value::Object(out))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{create_empty_document, AxcutClip, RegionOrigin};
    use openscreen_core::store::ProjectStore;

    #[test]
    fn headless_capture_tools_return_structured_desktop_app_required_error() {
        let dir = std::env::temp_dir().join(format!("os_mcp_cap_{}", next_unique_id("c")));
        let ctx = McpCoreContext::new(ProjectStore::new(&dir), true);

        for tool in ["listSources", "startRecording", "stopRecording", "waitForRecording"] {
            let res = call(&ctx, tool, &json!({})).unwrap();
            assert!(res.is_error, "{tool} must fail cleanly without desktop capture host");
            let val: Value = serde_json::from_str(&res.first_text()).unwrap();
            assert_eq!(val["error"], "desktop_app_required");
        }
    }

    #[test]
    fn import_remove_media_and_set_pointer_track_roundtrip() {
        let dir = std::env::temp_dir().join(format!("os_mcp_media_{}", next_unique_id("m")));
        std::fs::create_dir_all(&dir).unwrap();
        let store = ProjectStore::new(dir.join("projects"));
        let doc = create_empty_document("p_med", "Media Test", "2026-12-26T00:00:00Z");
        store.save_project(doc).unwrap();
        let ctx = McpCoreContext::new(ProjectStore::new(dir.join("projects")), true);
        let _ = crate::tools::call_tool(&ctx, "createCheckpoint", &json!({ "projectId": "p_med" }));

        let fake_vid = dir.join("clip.mp4");
        let fake_aud = dir.join("music.mp3");
        std::fs::write(&fake_vid, b"stub-mp4").unwrap();
        std::fs::write(&fake_aud, b"stub-mp3").unwrap();

        // Import audio first -> does NOT claim primaryAssetId
        let imp_aud = call(
            &ctx,
            "importMedia",
            &json!({ "projectId": "p_med", "path": fake_aud.to_string_lossy() }),
        )
        .unwrap();
        assert!(!imp_aud.is_error, "{}", imp_aud.first_text());
        let aud_val: Value = serde_json::from_str(&imp_aud.first_text()).unwrap();
        assert_eq!(aud_val["kind"], "audio");
        assert!(aud_val["primaryAssetId"].is_null());

        // Import video -> claims primaryAssetId
        let imp_vid = call(
            &ctx,
            "importMedia",
            &json!({ "projectId": "p_med", "path": fake_vid.to_string_lossy() }),
        )
        .unwrap();
        assert!(!imp_vid.is_error, "{}", imp_vid.first_text());
        let vid_val: Value = serde_json::from_str(&imp_vid.first_text()).unwrap();
        let vid_id = vid_val["assetId"].as_str().unwrap().to_owned();
        assert_eq!(vid_val["primaryAssetId"], vid_id);

        // Put video on timeline, then removeMedia must refuse!
        let mut loaded = store.get_project("p_med").unwrap();
        loaded.assets.iter_mut().find(|a| a.id == vid_id).unwrap().duration_sec = Some(12.0);
        loaded.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: vid_id.clone(),
            source_start_sec: 0.0,
            source_end_sec: Some(12.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 12.0,
            word_refs: vec![],
            origin: RegionOrigin::User,
            reason: "take".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        store.save_project(loaded).unwrap();

        let ref_err = call(
            &ctx,
            "removeMedia",
            &json!({ "projectId": "p_med", "assetId": vid_id }),
        );
        assert!(ref_err.is_err(), "removeMedia must refuse asset still referenced by a clip");

        // Removing unused audio succeeds and keeps disk file intact.
        let aud_id = aud_val["assetId"].as_str().unwrap();
        let rem_aud = call(
            &ctx,
            "removeMedia",
            &json!({ "projectId": "p_med", "assetId": aud_id }),
        )
        .unwrap();
        assert!(!rem_aud.is_error);
        assert!(fake_aud.is_file(), "removeMedia must never delete files on disk");

        // setPointerTrack writes atomic .cursor.json and plans click zooms!
        let ptr = call(
            &ctx,
            "setPointerTrack",
            &json!({
                "projectId": "p_med",
                "recordingStartedAt": 0,
                "events": [
                    { "at": 4000, "x": 0.3, "y": 0.4, "click": true },
                    { "at": 4700, "x": 0.34, "y": 0.44, "click": true }
                ]
            }),
        )
        .unwrap();
        assert!(!ptr.is_error, "{}", ptr.first_text());
        let ptr_val: Value = serde_json::from_str(&ptr.first_text()).unwrap();
        assert!(ptr_val["samples"].as_u64().unwrap() > 100);
        assert_eq!(ptr_val["autoZoomsAdded"], 1);
        assert!(Path::new(&format!("{}.cursor.json", fake_vid.display())).is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
