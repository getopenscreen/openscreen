//! FFmpeg CLI export pipeline backed by `openscreen_core::scene::SceneDescription`
//! and `openscreen_core::audio_live::AudioMixerPlan`, with live progress parsing and cancellation.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use openscreen_core::audio_live::{edited_timeline_duration_sec, resolve_audio_mix, AudioMixerPlan};
use openscreen_core::document::AxcutDocument;
use openscreen_core::scene::SceneDescription;

use crate::ui_state::{ExportDialogState, ExportFormat, ExportQuality};

#[derive(Debug, Clone, PartialEq)]
pub struct ExportCommandPlan {
    pub args: Vec<String>,
    pub scene: SceneDescription,
    pub audio_plan: AudioMixerPlan,
    pub total_duration_sec: f64,
}

/// Build an FFmpeg CLI command plan from `ExportDialogState`, `AxcutDocument`, and
/// `SceneDescription` + `AudioMixerPlan`.
pub fn build_ffmpeg_export_plan(
    state: &ExportDialogState,
    doc: &AxcutDocument,
) -> Result<ExportCommandPlan> {
    let scene = state.build_scene_for_export(doc);
    if scene.clips.is_empty() {
        bail!("Nothing to export: timeline has no playable clips");
    }
    let primary_clip = &scene.clips[0];
    let total_duration_sec = edited_timeline_duration_sec(doc).max(0.1);
    let mute_recording = doc
        .legacy_editor
        .as_ref()
        .and_then(|v| v.get("recordingMuted"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let audio_plan = resolve_audio_mix(doc, 0.0, mute_recording);

    let (w, h) = state.target_dimensions();
    let fps = scene.output.fps.unwrap_or(state.fps as f64).round() as u32;
    let crf = match state.quality {
        ExportQuality::P720 => "22",
        ExportQuality::P1080 => "18",
        ExportQuality::Source => "14",
    };

    let mut args = vec![
        "-y".to_string(),
        "-progress".to_string(),
        "pipe:1".to_string(),
        "-ss".to_string(),
        format!("{:.3}", primary_clip.source_start_sec),
        "-t".to_string(),
        format!("{:.3}", total_duration_sec),
        "-i".to_string(),
        primary_clip.screen_path.clone(),
    ];

    match state.format {
        ExportFormat::Mp4 => {
            args.extend([
                "-vf".to_string(),
                format!("scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,fps={fps}"),
                "-c:v".to_string(),
                "libx264".to_string(),
                "-preset".to_string(),
                "medium".to_string(),
                "-crf".to_string(),
                crf.to_string(),
                "-pix_fmt".to_string(),
                "yuv420p".to_string(),
            ]);
            if audio_plan.primary_muted || !primary_clip.has_audio {
                args.push("-an".to_string());
            } else {
                args.extend([
                    "-c:a".to_string(),
                    "aac".to_string(),
                    "-b:a".to_string(),
                    "192k".to_string(),
                ]);
            }
        }
        ExportFormat::Gif => {
            let gif_fps = fps.min(25);
            args.extend([
                "-vf".to_string(),
                format!(
                    "fps={gif_fps},scale={w}:-1:flags=lanczos,split[s0][s1];[s0]palettegen[p];[s1][p]paletteuse"
                ),
                "-loop".to_string(),
                if state.gif_loop { "0" } else { "-1" }.to_string(),
            ]);
        }
    }

    args.push(state.output_path.clone());

    Ok(ExportCommandPlan {
        args,
        scene,
        audio_plan,
        total_duration_sec,
    })
}

/// Run `ffmpeg` with `-progress pipe:1`, reporting `[0..=100]` progress and honoring `cancel`.
pub fn run_ffmpeg_export<F>(
    plan: &ExportCommandPlan,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(u8),
{
    let mut child = Command::new("ffmpeg")
        .args(&plan.args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to spawn ffmpeg for export (ensure ffmpeg is installed on PATH)")?;

    let total_us = (plan.total_duration_sec * 1_000_000.0).max(1.0);
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(out) = plan.args.last() {
                    let _ = std::fs::remove_file(out);
                }
                bail!("Export cancelled by user");
            }
            if let Some(val) = line.strip_prefix("out_time_us=") {
                if let Ok(us) = val.trim().parse::<f64>() {
                    let pct = ((us / total_us) * 100.0).clamp(0.0, 99.0) as u8;
                    on_progress(pct);
                }
            } else if line.trim() == "progress=end" {
                on_progress(100);
            }
        }
    }

    let status = child.wait()?;
    if !status.success() {
        bail!("ffmpeg exited with status {status}");
    }
    on_progress(100);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutClip, RegionOrigin,
    };

    #[test]
    fn ffmpeg_export_planner_builds_mp4_and_gif_commands() {
        let mut doc = create_empty_document("exp", "Export", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "recording.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(15.0),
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
            source_end_sec: Some(15.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 15.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
        });

        let mp4_state = ExportDialogState::default();
        let mp4_plan = build_ffmpeg_export_plan(&mp4_state, &doc).unwrap();
        assert!(mp4_plan.args.contains(&"libx264".to_string()));
        assert!(mp4_plan.args.contains(&"recording.mp4".to_string()));
        assert!(!mp4_plan.audio_plan.primary_muted);

        let gif_state = ExportDialogState {
            format: ExportFormat::Gif,
            quality: ExportQuality::P720,
            fps: 30,
            gif_loop: true,
            output_path: "demo.gif".into(),
            progress_pct: 0,
            exporting: false,
        };
        let gif_plan = build_ffmpeg_export_plan(&gif_state, &doc).unwrap();
        assert!(gif_plan.args.iter().any(|a| a.contains("palettegen")));
        assert!(gif_plan.args.contains(&"demo.gif".to_string()));
    }
}
