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

use crate::audio_live::{edited_timeline_duration_sec, resolve_audio_mix, AudioMixerPlan};
use crate::document::AxcutDocument;
use crate::scene::{build_scene_description, SceneDescription, SceneOutput};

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
    let total_duration_sec = edited_timeline_duration_sec(doc);
    let total_frames = ((total_duration_sec * config.fps).ceil() as u64).max(1);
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
}
