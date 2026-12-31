//! The editor renders the native document, including all clips and narration.

use std::ffi::CString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(test)]
use std::sync::Arc;
use std::sync::OnceLock;

use anyhow::Result;
use openscreen_core::document::AxcutDocument;
pub use openscreen_core::export::{
    build_export_plan, run_export_with_cancel, ExportConfig, ExportFormat, ExportPlan,
    ExportProgress, ExportQuality,
};

use crate::ui_state::{
    effective_export_doc, is_recording_muted, ExportDialogState, UiExportQuality, UiGifSize,
    UiVideoCodec,
};

static ACTIVE_EXPORT_SESSIONS: AtomicUsize = AtomicUsize::new(0);

/// Returns `true` while any native export session is actively running (`EXP-P0-1`).
pub fn is_export_active() -> bool {
    ACTIVE_EXPORT_SESSIONS.load(Ordering::Acquire) > 0
}

#[derive(Debug)]
enum ExportCounterRef {
    Global(&'static AtomicUsize),
    #[cfg(test)]
    Local(Arc<AtomicUsize>),
}

impl ExportCounterRef {
    fn as_atomic(&self) -> &AtomicUsize {
        match self {
            Self::Global(a) => a,
            #[cfg(test)]
            Self::Local(a) => a.as_ref(),
        }
    }
}

/// Process-wide RAII guard marking an active export session (`EXP-P0-1`).
///
/// While at least one guard is held, live preview frame clocks, video decode workers,
/// and background audio prefetch suspend so export gets 100% of CPU/GPU bandwidth,
/// automatically restoring on finish, cancel, error, or panic unwind.
#[derive(Debug)]
pub struct ExportSessionGuard {
    counter: Option<ExportCounterRef>,
}

impl ExportSessionGuard {
    pub fn begin() -> Self {
        ACTIVE_EXPORT_SESSIONS.fetch_add(1, Ordering::AcqRel);
        Self {
            counter: Some(ExportCounterRef::Global(&ACTIVE_EXPORT_SESSIONS)),
        }
    }

    #[cfg(test)]
    fn begin_with(counter: Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self {
            counter: Some(ExportCounterRef::Local(counter)),
        }
    }
}

impl Drop for ExportSessionGuard {
    fn drop(&mut self) {
        if let Some(counter) = self.counter.take() {
            let atomic = counter.as_atomic();
            let mut current = atomic.load(Ordering::Acquire);
            while current > 0 {
                match atomic.compare_exchange_weak(
                    current,
                    current - 1,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => break,
                    Err(actual) => current = actual,
                }
            }
        }
    }
}

fn quality_tier(quality: UiExportQuality) -> &'static str {
    match quality {
        UiExportQuality::P720 => "720p",
        UiExportQuality::P1080 => "1080p",
        UiExportQuality::Source => "source",
    }
}

/// Returns `true` when the linked FFmpeg runtime exposes at least one Linux HEVC (H.265)
/// encoder (`hevc_vaapi`, `hevc_nvenc`, or LGPL software `libkvazaar`).
pub fn hevc_export_supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        const HEVC_ENCODERS: [&str; 3] = ["hevc_vaapi", "hevc_nvenc", "libkvazaar"];
        HEVC_ENCODERS.iter().any(|name| {
            CString::new(*name).ok().is_some_and(|c| {
                // SAFETY: `avcodec_find_encoder_by_name` is a read-only registry lookup over a
                // valid NUL-terminated C string.
                !unsafe {
                    openscreen_app::openscreen_compositor::ffi::avcodec_find_encoder_by_name(
                        c.as_ptr(),
                    )
                }
                .is_null()
            })
        })
    })
}

pub fn dimensions_for(doc: &AxcutDocument, quality: UiExportQuality) -> (u32, u32) {
    // Match `openscreen_core::scene::resolve_document_aspect_ratio` and Live Preview:
    // unset `aspectRatio` defaults to `"auto"` so Preview and Export canvas dimensions agree.
    let aspect = doc
        .legacy_editor
        .as_ref()
        .and_then(|editor| editor.get("aspectRatio"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("auto");
    openscreen_core::scene::compute_export_dimensions(doc, quality_tier(quality), Some(aspect))
}

pub fn gif_dimensions_for(doc: &AxcutDocument, size: UiGifSize) -> (u32, u32) {
    let (src_w, src_h) = dimensions_for(doc, UiExportQuality::Source);
    let max_h: u32 = match size {
        UiGifSize::Small => 480,
        UiGifSize::Medium => 720,
        UiGifSize::Large => 1080,
        UiGifSize::Original => return (src_w, src_h),
    };
    if src_h <= max_h || src_h == 0 {
        return (src_w, src_h);
    }
    let scale = max_h as f64 / src_h as f64;
    let w = (((src_w as f64 * scale).round() as u32).max(2) / 2) * 2;
    let h = ((max_h.max(2)) / 2) * 2;
    (w.max(2), h.max(2))
}

pub fn execute_native_export_with_stats(
    doc: &AxcutDocument,
    settings: &ExportDialogState,
    cancel: std::sync::Arc<AtomicBool>,
    progress: impl FnMut(u64),
) -> Result<openscreen_app::native_export::NativeExportOutcome> {
    use openscreen_app::native_export::{
        export_project_native_cancellable, new_export_control, NativeExportRequest,
    };
    let _export_guard = ExportSessionGuard::begin();
    let effective_doc = effective_export_doc(doc, settings.export_credit);
    let doc = effective_doc.as_ref();
    let config = settings.to_core_export_config(doc);
    if let Some(parent) = config
        .output_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let fps = if settings.format == ExportFormat::Gif {
        settings.gif_fps.max(1)
    } else {
        settings.fps.max(1)
    };
    let use_hevc = settings.codec == UiVideoCodec::Hevc && hevc_export_supported();
    let req = NativeExportRequest {
        doc,
        format: if settings.format == ExportFormat::Gif {
            "gif"
        } else if settings.format == ExportFormat::Mov {
            if use_hevc {
                "mov-hevc"
            } else {
                "mov"
            }
        } else if use_hevc {
            "hevc"
        } else {
            "mp4"
        },
        width: config.width,
        height: config.height,
        fps,
        quality_tier: quality_tier(settings.quality),
        gif_loop: settings.gif_loop,
        mute_recording: config.mute_recording,
        out_path: &config.output_path,
    };
    export_project_native_cancellable(req, cancel, new_export_control(), progress)
}

pub fn execute_native_export(
    doc: &AxcutDocument,
    settings: &ExportDialogState,
    cancel: std::sync::Arc<AtomicBool>,
    progress: impl FnMut(u64),
) -> Result<bool> {
    Ok(execute_native_export_with_stats(doc, settings, cancel, progress)?.cancelled)
}

impl ExportDialogState {
    pub fn to_core_export_config(&self, doc: &AxcutDocument) -> ExportConfig {
        let (width, height) = if self.format == ExportFormat::Gif {
            gif_dimensions_for(doc, self.gif_size)
        } else {
            dimensions_for(doc, self.quality)
        };
        let quality = match self.quality {
            UiExportQuality::P720 => ExportQuality::Balanced,
            UiExportQuality::P1080 => ExportQuality::High,
            UiExportQuality::Source => ExportQuality::Master,
        };
        let fps = if self.format == ExportFormat::Gif {
            self.gif_fps.max(1) as f64
        } else {
            self.fps.max(1) as f64
        };
        ExportConfig {
            width,
            height,
            fps,
            format: self.format,
            quality,
            output_path: PathBuf::from(&self.output_path),
            mute_recording: is_recording_muted(doc),
            ffmpeg_binary: None,
        }
    }

    pub fn build_core_export_plan(&self, doc: &AxcutDocument) -> Result<ExportPlan> {
        let effective_doc = effective_export_doc(doc, self.export_credit);
        let cfg = self.to_core_export_config(effective_doc.as_ref());
        let mut plan = build_export_plan(effective_doc.as_ref(), &cfg)?;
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
            sound: None,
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
        // Unset `aspectRatio` matches Core & Live Preview `"auto"` (no Preview-vs-Export drift).
        assert_eq!(
            dimensions_for(&doc, UiExportQuality::Source),
            openscreen_core::scene::compute_export_dimensions(&doc, "source", Some("auto"))
        );
        // Explicit `"native"` preserves raw source pixel aspect 1:1.
        doc.legacy_editor = Some(serde_json::json!({"aspectRatio": "native"}));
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
            codec: UiVideoCodec::H264,
            quality: UiExportQuality::P720,
            fps: 24,
            gif_fps: 20,
            gif_size: UiGifSize::Medium,
            gif_loop: true,
            export_credit: false,
            output_path: "demo.gif".into(),
            progress_pct: 0,
            exporting: false,
            ..ExportDialogState::default()
        };
        let gif_plan = gif_state.build_core_export_plan(&doc).unwrap();
        assert!(gif_plan.ffmpeg_args.contains(&"gif".to_string()));

        // #1702: Optional "Made with OpenScreen" credit augments export scene without mutating doc.
        let credit_state = ExportDialogState {
            export_credit: true,
            ..ExportDialogState::default()
        };
        let credit_plan = credit_state.build_core_export_plan(&doc).unwrap();
        assert!(credit_plan.scene.annotations.iter().any(|a| {
            a.text.as_ref().map(|t| t.content.as_str())
                == Some(openscreen_core::export::MADE_WITH_CREDIT_TEXT)
        }));
        assert!(
            doc.annotations.is_empty(),
            "export_credit must never mutate the saved project document"
        );

        let cancel = AtomicBool::new(true);
        let progress = execute_core_export(&mp4_plan, &cancel, |_| {}).unwrap();
        assert!(progress.cancelled);
        assert_eq!(progress.stage, "cancelled");
    }

    #[test]
    fn export_session_guard_tracks_active_exports_and_restores_on_drop() {
        let counter = Arc::new(AtomicUsize::new(0));
        assert_eq!(counter.load(Ordering::Acquire), 0);
        {
            let _g1 = ExportSessionGuard::begin_with(Arc::clone(&counter));
            assert_eq!(counter.load(Ordering::Acquire), 1);
            {
                let _g2 = ExportSessionGuard::begin_with(Arc::clone(&counter));
                assert_eq!(counter.load(Ordering::Acquire), 2);
            }
            assert_eq!(counter.load(Ordering::Acquire), 1);
        }
        assert_eq!(counter.load(Ordering::Acquire), 0);
    }
}
