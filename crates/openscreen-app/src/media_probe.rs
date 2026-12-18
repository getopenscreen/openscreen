//! Local media inspection for native capture and legacy document loading.
//! The core migration stays deterministic and never spawns FFmpeg.
use crate::settings_store;
use openscreen_core::{
    document::{AssetKind, AxcutAssetAudio, AxcutAssetVideo, AxcutDocument},
    timeline::pills,
};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, PartialEq)]
pub struct ProbedMediaInfo {
    pub duration_sec: Option<f64>,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
    pub has_audio: bool,
    pub audio: Option<AxcutAssetAudio>,
}

/// Parse `ffmpeg -hide_banner -i <file>` stderr for real duration, resolution, fps, codec, and audio.
pub fn parse_ffmpeg_probe_output(stderr: &str) -> Option<ProbedMediaInfo> {
    let mut duration_sec = None;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut fps = 0.0_f64;
    let mut codec = "h264".to_string();
    let mut audio = None;

    for line in stderr.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Duration:") {
            let tok = rest.split(',').next().unwrap_or("").trim();
            let parts: Vec<&str> = tok.split(':').collect();
            if parts.len() == 3 {
                if let (Ok(h), Ok(m), Ok(s)) = (
                    parts[0].parse::<f64>(),
                    parts[1].parse::<f64>(),
                    parts[2].parse::<f64>(),
                ) {
                    let dur = h * 3600.0 + m * 60.0 + s;
                    if dur.is_finite() && dur > 0.0 {
                        duration_sec = Some(dur);
                    }
                }
            }
        }
        if t.contains("Video:") {
            if let Some(after) = t.split("Video:").nth(1) {
                if let Some(c) = after.trim().split([' ', ',']).next() {
                    if !c.is_empty() {
                        codec = c.to_string();
                    }
                }
                for seg in after.split(',') {
                    let s = seg.trim();
                    if width == 0 {
                        let first_word = s.split_whitespace().next().unwrap_or("");
                        if let Some((ws, hs)) = first_word.split_once('x') {
                            if let (Ok(w), Ok(h)) = (ws.parse::<u32>(), hs.parse::<u32>()) {
                                if w >= 64 && h >= 64 {
                                    width = w;
                                    height = h;
                                }
                            }
                        }
                    }
                    if let Some(fps_tok) = s.strip_suffix(" fps") {
                        if let Ok(v) = fps_tok.trim().parse::<f64>() {
                            if v > 0.0 && v <= 240.0 {
                                fps = v;
                            }
                        }
                    }
                }
            }
        }
        if let Some((_, stream)) = t.split_once("Audio:") {
            let mut fields = stream.trim().split(',').map(str::trim);
            let codec = fields
                .next()
                .and_then(|v| v.split_whitespace().next())
                .unwrap_or("unknown");
            let sample_rate = fields
                .next()
                .and_then(|s| s.strip_suffix(" Hz"))
                .and_then(|s| s.parse().ok())
                .unwrap_or_default();
            let channels = match fields.next().unwrap_or_default() {
                "mono" => 1,
                "stereo" => 2,
                name if name.starts_with("5.1") => 6,
                name if name.starts_with("7.1") => 8,
                _ => 0,
            };
            audio.get_or_insert_with(|| AxcutAssetAudio {
                codec: codec.into(),
                sample_rate,
                channels,
            });
        }
    }

    if duration_sec.is_none() && width == 0 {
        return None;
    }
    Some(ProbedMediaInfo {
        duration_sec,
        width,
        height,
        fps: if fps > 0.0 { fps } else { 60.0 },
        codec,
        has_audio: audio.is_some(),
        audio,
    })
}

pub fn probe_media_metadata(path: &Path) -> Option<ProbedMediaInfo> {
    if !path.is_file() {
        return None;
    }
    let ffmpeg =
        settings_store::resolve_ffmpeg_executable().or_else(settings_store::find_ffmpeg_binary)?;
    let mut cmd = Command::new(ffmpeg);
    settings_store::configure_hidden_command(&mut cmd);
    cmd.args([
        "-hide_banner",
        "-nostdin",
        "-protocol_whitelist",
        "file",
        "-i",
    ])
    .arg(path);
    let output = cmd.output().ok()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_ffmpeg_probe_output(&stderr)
}

/// A legacy single-recording project has no clip duration until a host
/// reads the file. Only resolve that empty clip. In particular a real
/// trimmed recording or a multiclip timeline must keep its exact bounds.
/// Offline media can be relinked and probed on the next load.
pub fn resolve_legacy_duration(doc: &mut AxcutDocument) {
    let [clip] = doc.timeline.clips.as_mut_slice() else {
        return;
    };
    if clip.source_start_sec != 0.
        || clip.timeline_start_sec != 0.
        || clip.timeline_end_sec > 0.
        || clip.source_end_sec.is_some_and(|t| t > 0.)
    {
        return;
    }
    let Some(asset) = doc
        .assets
        .iter_mut()
        .find(|a| a.id == clip.asset_id && a.kind == AssetKind::Video)
    else {
        return;
    };
    let probe = probe_media_metadata(Path::new(&asset.original_path));
    let Some(duration) = probe
        .as_ref()
        .and_then(|p| p.duration_sec)
        .or(asset.duration_sec)
        .filter(|t| t.is_finite() && *t > 0.)
    else {
        return;
    };
    asset.duration_sec = Some(duration);
    if let Some(p) = probe {
        if p.width > 0 && p.height > 0 {
            asset.video = Some(AxcutAssetVideo {
                width: p.width,
                height: p.height,
                fps: p.fps,
                codec: p.codec,
            });
        }
        if asset.audio.is_none() {
            asset.audio = p.audio;
        }
    }
    clip.source_end_sec = Some(duration);
    clip.timeline_end_sec = duration;
    pills::prepare_clip_edit(doc);
    pills::rederive_region_times(doc);
}
