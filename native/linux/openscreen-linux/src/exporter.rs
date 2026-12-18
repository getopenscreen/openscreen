//! The editor renders the native document, including all clips and narration.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use anyhow::Result;
use openscreen_core::document::AxcutDocument;
pub use openscreen_core::export::{
    build_export_plan, run_export_with_cancel, ExportConfig, ExportFormat, ExportPlan,
    ExportProgress, ExportQuality,
};

use crate::ui_state::{is_recording_muted, ExportDialogState, UiExportQuality};

fn quality_tier(quality: UiExportQuality) -> &'static str {
    match quality {
        UiExportQuality::P720 => "720p",
        UiExportQuality::P1080 => "1080p",
        UiExportQuality::Source => "source",
    }
}

pub fn dimensions_for(doc: &AxcutDocument, quality: UiExportQuality) -> (u32, u32) {
    // Unstyled Linux projects use the capture aspect. An explicit "auto"
    // is a different choice that accounts for the frame and its padding.
    let aspect = doc.legacy_editor.as_ref()
        .and_then(|editor| editor.get("aspectRatio"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("native");
    openscreen_core::scene::compute_export_dimensions(doc, quality_tier(quality), Some(aspect))
}

pub fn execute_native_export(doc:&AxcutDocument,settings:&ExportDialogState,cancel:std::sync::Arc<AtomicBool>,progress:impl FnMut(u64))->Result<bool>{
    use openscreen_app::native_export::{NativeExportRequest,export_project_native_cancellable,new_export_control};
    let config=settings.to_core_export_config(doc);
    if let Some(parent)=config.output_path.parent().filter(|p|!p.as_os_str().is_empty()){
        std::fs::create_dir_all(parent)?;
    }
    let req=NativeExportRequest{
        doc,format:if settings.format==ExportFormat::Gif{"gif"}else{"mp4"},
        width:config.width,height:config.height,fps:settings.fps.max(1),
        quality_tier:quality_tier(settings.quality),
        gif_loop:true,
        mute_recording:doc.legacy_editor.as_ref().and_then(|v|v.get("recordingMuted")).and_then(serde_json::Value::as_bool).unwrap_or_default(),
        out_path:&config.output_path,
    };
    Ok(export_project_native_cancellable(req,cancel,new_export_control(),progress)?.cancelled)
}

impl ExportDialogState {
    pub fn to_core_export_config(&self, doc: &AxcutDocument) -> ExportConfig {
        let (width, height) = dimensions_for(doc,self.quality);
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

    fn export_document() -> AxcutDocument {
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

        doc
    }

    #[test]
    fn small_source_preserves_aspect_and_honors_project_orientation() {
        let mut doc = export_document();
        doc.assets[0].video = Some(openscreen_core::document::AxcutAssetVideo {
            width: 320,
            height: 180,
            fps: 30.0,
            codec: "h264".into(),
        });
        assert_eq!(dimensions_for(&doc, UiExportQuality::Source), (320, 180));
        doc.legacy_editor = Some(serde_json::json!({"aspectRatio": "9:16"}));
        assert_eq!(dimensions_for(&doc, UiExportQuality::Source), (180, 320));
        assert_eq!(dimensions_for(&doc, UiExportQuality::P720), (720, 1280));
    }

    #[test]
    fn core_export_plan_and_pre_cancelled_runner() {
        let doc = export_document();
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
