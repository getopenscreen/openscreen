//! Linux export adapter delegating 1:1 to `openscreen_core::export`
//! (`ExportConfig`, `ExportPlan`, `ExportProgress`, `build_export_plan`, `run_export_with_cancel`).

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use anyhow::Result;
use openscreen_core::document::AxcutDocument;
pub use openscreen_core::export::{
    build_export_plan, run_export_with_cancel, ExportConfig, ExportFormat, ExportPlan,
    ExportProgress, ExportQuality,
};

use crate::ui_state::{is_recording_muted, ExportDialogState, UiExportQuality};

impl ExportDialogState {
    pub fn to_core_export_config(&self, doc: &AxcutDocument) -> ExportConfig {
        let (width, height) = self.target_dimensions();
        let quality = match self.quality {
            UiExportQuality::P720 => ExportQuality::Balanced,
            UiExportQuality::P1080 => ExportQuality::High,
            UiExportQuality::Source => ExportQuality::Master,
        };
        ExportConfig {
            width,
            height,
            fps: self.fps.max(1) as f64,
            format: self.format,
            quality,
            output_path: PathBuf::from(&self.output_path),
            mute_recording: is_recording_muted(doc),
            ffmpeg_binary: None,
        }
    }

    pub fn build_core_export_plan(&self, doc: &AxcutDocument) -> Result<ExportPlan> {
        let cfg = self.to_core_export_config(doc);
        let mut plan = build_export_plan(doc, &cfg)?;
        openscreen_app::scene_assets::resolve_scene_assets_in_place(&mut plan.scene);
        Ok(plan)
    }
}

pub fn execute_core_export<F>(
    plan: &ExportPlan,
    cancel: &AtomicBool,
    on_progress: F,
) -> Result<ExportProgress>
where
    F: FnMut(&ExportProgress),
{
    run_export_with_cancel(plan, cancel, on_progress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutClip, RegionOrigin,
    };

    #[test]
    fn core_export_plan_and_pre_cancelled_runner() {
        let mut doc = create_empty_document("exp_core", "Export Core", "2026-01-01T00:00:00Z");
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
            inserted_speech: None,
        });

        let mp4_state = ExportDialogState::default();
        let mp4_plan = mp4_state.build_core_export_plan(&doc).unwrap();
        assert!(mp4_plan.ffmpeg_args.contains(&"libx264".to_string()));
        assert!(mp4_plan.ffmpeg_args.contains(&"+faststart".to_string()));
        assert!(!mp4_plan.initial_audio_mix.primary_muted);

        let gif_state = ExportDialogState {
            format: ExportFormat::Gif,
            quality: UiExportQuality::P720,
            fps: 24,
            output_path: "demo.gif".into(),
            progress_pct: 0,
            exporting: false,
        };
        let gif_plan = gif_state.build_core_export_plan(&doc).unwrap();
        assert!(gif_plan.ffmpeg_args.contains(&"gif".to_string()));

        let cancel = AtomicBool::new(true);
        let progress = execute_core_export(&mp4_plan, &cancel, |_| {}).unwrap();
        assert!(progress.cancelled);
        assert_eq!(progress.stage, "cancelled");
    }
}
