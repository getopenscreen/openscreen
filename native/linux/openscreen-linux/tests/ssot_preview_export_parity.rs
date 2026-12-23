//! Real Linux CI `Preview == Export` pixel-parity test suite.
//!
//! Renders a kitchen-sink OpenScreen document (3D Zoom `orbit`, 3D Cursor, Motion Blur,
//! Off-Menu `shader_effects`, Device Frame, Webcam PiP, Mosaic + Text Annotations, and Captions)
//! through BOTH:
//! - Live Preview (`openscreen_linux::compositor_bridge::render_document_frame_rgba_with_gpu` and
//!   `AsyncCompositorWorker`), and
//! - Native Export (`openscreen_app::openscreen_compositor::compositor::Compositor::compose_frame`).
//!
//! Asserts pixel-level parity across the full frame plus real Off-Menu WGSL shader pixel impact.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use openscreen_app::openscreen_compositor::compositor::Compositor;
use openscreen_app::openscreen_compositor::config::Cfg;
use openscreen_app::openscreen_compositor::cursor::CursorTrack;
use openscreen_app::openscreen_compositor::d3d::Gpu;
use openscreen_app::openscreen_compositor::frame_geometry::live_params_from_scene;
use openscreen_app::openscreen_compositor::pipeline_linux::Decoder;
use openscreen_app::openscreen_compositor::scene::Scene;
use openscreen_app::scene_assets::resolve_scene_assets_for_document;
use openscreen_core::audio_live::project_doc_raw_to_programme_sec;
use openscreen_core::captions::{write_caption_settings, CaptionSettings};
use openscreen_core::document::{
    create_empty_document, AnnotationStyle, AnnotationType, AssetKind, AxcutAnnotationRegion,
    AxcutAsset, AxcutAssetVideo, AxcutCameraTrack, AxcutClip, AxcutDocument, AxcutShaderEffect,
    AxcutShaderEffectRange, AxcutTranscript, AxcutWord, AxcutZoomRegion, BlurColor, BlurData,
    BlurShape, BlurType, FontStyleKind, FontWeightKind, Point2D, RegionOrigin, Rotation3DPreset,
    ShaderEffectParam, ShaderEffectTarget, ShaderEffectValue, Size2D, TextAlignKind,
    TextDecorationKind, WordSource, ZoomFocus,
};
use openscreen_core::perf_telemetry::PerfTelemetry;
use openscreen_core::scene::{build_scene_description, SceneOutput};
use openscreen_core::store::next_unique_id;

use openscreen_linux::compositor_bridge::{self, CompositedFramePayload};

const TEST_W: u32 = 320;
const TEST_H: u32 = 180;
const TEST_FPS: f64 = 30.0;
const SAMPLE_SEC: f64 = 1.0;

/// Off-Menu WGSL shader (contract 1) applying a deterministic teal-tinted inversion so we can
/// prove the shader pipeline executes identically in both Preview and Export.
const OFFMENU_SHADER_WGSL: &str = r#"
fn effect(uv: vec2<f32>) -> vec4<f32> {
    let c = frame(uv);
    let mix_amt = clamp(params.strength, 0.0, 1.0);
    let inv = vec3<f32>(1.0 - c.r, c.g * 0.85 + 0.15, 1.0 - c.b * 0.5);
    return vec4<f32>(mix(c.rgb, inv, mix_amt), c.a);
}
"#;

struct TempMediaFixture {
    dir: PathBuf,
    screen_path: PathBuf,
    webcam_path: PathBuf,
    cursor_path: PathBuf,
}

impl Drop for TempMediaFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn generate_synthetic_mp4(path: &Path, lavfi_src: &str, w: u32, h: u32) -> bool {
    let filter = format!("{lavfi_src}=size={w}x{h}:rate=30:duration=2");
    for codec in ["libx264", "mpeg4"] {
        let mut cmd = Command::new("ffmpeg");
        // Strip custom LGPL SDK LD_LIBRARY_PATH so system `/usr/bin/ffmpeg` uses matching system libs.
        cmd.env_remove("LD_LIBRARY_PATH")
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                &filter,
                "-c:v",
                codec,
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ])
            .arg(path);
        if let Ok(status) = cmd.status() {
            if status.success() && std::fs::metadata(path).is_ok_and(|m| m.len() > 256) {
                return true;
            }
        }
    }
    false
}

fn build_temp_media_fixture() -> Option<TempMediaFixture> {
    let dir = std::env::temp_dir().join(format!(
        "openscreen_linux_ssot_parity_{}",
        next_unique_id("px")
    ));
    std::fs::create_dir_all(&dir).ok()?;
    let screen_path = dir.join("screen.mp4");
    let webcam_path = dir.join("webcam.mp4");
    let cursor_path = dir.join("screen.cursor.json");

    if !generate_synthetic_mp4(&screen_path, "testsrc2", 320, 180) {
        let _ = std::fs::remove_dir_all(&dir);
        return None;
    }
    if !generate_synthetic_mp4(&webcam_path, "smptebars", 160, 90) {
        let _ = std::fs::remove_dir_all(&dir);
        return None;
    }

    let cursor_json = serde_json::json!({
        "samples": [
            { "timeMs": 0.0, "cx": 0.25, "cy": 0.30, "visible": true, "cursorType": "arrow" },
            { "timeMs": 500.0, "cx": 0.42, "cy": 0.44, "visible": true, "cursorType": "arrow" },
            { "timeMs": 1000.0, "cx": 0.52, "cy": 0.48, "visible": true, "interactionType": "click", "cursorType": "pointer" },
            { "timeMs": 1500.0, "cx": 0.65, "cy": 0.58, "visible": true, "cursorType": "arrow" },
            { "timeMs": 2000.0, "cx": 0.72, "cy": 0.62, "visible": true, "cursorType": "arrow" }
        ]
    });
    std::fs::write(&cursor_path, cursor_json.to_string()).ok()?;

    Some(TempMediaFixture {
        dir,
        screen_path,
        webcam_path,
        cursor_path,
    })
}

fn build_kitchen_sink_document(fix: &TempMediaFixture, include_shader_fx: bool) -> AxcutDocument {
    let mut doc = create_empty_document("linux_ssot_parity", "SSOT Parity", "2026-01-01T00:00:00Z");
    doc.assets.push(AxcutAsset {
        id: "asset_screen".into(),
        kind: AssetKind::Video,
        label: "Screen".into(),
        original_path: fix.screen_path.to_string_lossy().into_owned(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(2.0),
        size_bytes: None,
        video: Some(AxcutAssetVideo {
            codec: "h264".into(),
            width: 320,
            height: 180,
            fps: TEST_FPS,
        }),
        audio: None,
        transcription_failure: None,
        camera_track: Some(AxcutCameraTrack {
            source_path: fix.webcam_path.to_string_lossy().into_owned(),
            start_ms: 0.0,
            offset_ms: 0,
            visible: true,
            width: Some(160),
            height: Some(90),
            ..AxcutCameraTrack::default()
        }),
    });
    doc.timeline.clips.push(AxcutClip {
        id: "clip_1".into(),
        asset_id: "asset_screen".into(),
        source_start_sec: 0.0,
        source_end_sec: Some(2.0),
        timeline_start_sec: 0.0,
        timeline_end_sec: 2.0,
        word_refs: vec!["w1".into(), "w2".into()],
        origin: RegionOrigin::System,
        reason: "Kitchen sink clip".into(),
        crop_region: None,
        rotation: None,
        inserted_speech: None,
        sound: None,
    });

    // 1. 3D Zoom (`orbit`)
    doc.zoom_ranges.push(AxcutZoomRegion {
        id: "zoom_3d_orbit".into(),
        start_ms: 200.0,
        end_ms: 1800.0,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        depth: 2,
        focus: ZoomFocus { cx: 0.48, cy: 0.50 },
        focus_mode: None,
        rotation_preset: Some(Rotation3DPreset::Orbit),
        custom_scale: Some(1.65),
        source: None,
        hide_cursor: Some(false),
    });

    // 2. Mosaic/Blur annotation + Text annotation
    doc.annotations.push(AxcutAnnotationRegion {
        id: "ann_mosaic".into(),
        start_ms: 0.0,
        end_ms: 2000.0,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        kind: AnnotationType::Blur,
        content: String::new(),
        text_content: None,
        image_content: None,
        space: None,
        position: Point2D { x: 14.0, y: 16.0 },
        size: Size2D {
            width: 24.0,
            height: 20.0,
        },
        style: AnnotationStyle {
            color: "#ffffff".into(),
            background_color: "transparent".into(),
            last_background_color: None,
            font_size: 20.0,
            font_family: "Inter".into(),
            font_weight: FontWeightKind::Bold,
            font_style: FontStyleKind::Normal,
            text_decoration: TextDecorationKind::None,
            text_align: TextAlignKind::Center,
            text_animation: None,
        },
        z_index: 1,
        annotation_source: None,
        figure_data: None,
        blur_data: Some(BlurData {
            kind: BlurType::Mosaic,
            shape: BlurShape::Rectangle,
            color: BlurColor::White,
            intensity: 0.8,
            block_size: 12.0,
            freehand_points: None,
        }),
    });
    doc.annotations.push(AxcutAnnotationRegion {
        id: "ann_text".into(),
        start_ms: 0.0,
        end_ms: 2000.0,
        clip_id: None,
        source_start_sec: None,
        source_end_sec: None,
        kind: AnnotationType::Text,
        content: "SSOT".into(),
        text_content: Some("SSOT".into()),
        image_content: None,
        space: None,
        position: Point2D { x: 56.0, y: 14.0 },
        size: Size2D {
            width: 28.0,
            height: 16.0,
        },
        style: AnnotationStyle {
            color: "#ffffff".into(),
            background_color: "#0f172a".into(),
            last_background_color: None,
            font_size: 24.0,
            font_family: "Inter".into(),
            font_weight: FontWeightKind::Bold,
            font_style: FontStyleKind::Normal,
            text_decoration: TextDecorationKind::None,
            text_align: TextAlignKind::Center,
            text_animation: None,
        },
        z_index: 2,
        annotation_source: None,
        figure_data: None,
        blur_data: None,
    });

    // 3. Timed transcript cues for burned-in Captions
    doc.transcript = Some(AxcutTranscript {
        asset_id: "asset_screen".into(),
        language: "en".into(),
        source_dsl_path: None,
        source_json_path: None,
        segments: Vec::new(),
        words: vec![
            AxcutWord {
                fragment_of: None,
                id: "w1".into(),
                segment_id: "seg1".into(),
                start_sec: 0.4,
                end_sec: 1.1,
                text: "Preview".into(),
                original_text: None,
                source: Some(WordSource::Asr),
                camera_requested: None,
                keep_voice: false,
            },
            AxcutWord {
                fragment_of: None,
                id: "w2".into(),
                segment_id: "seg1".into(),
                start_sec: 1.1,
                end_sec: 1.8,
                text: "Export".into(),
                original_text: None,
                source: Some(WordSource::Asr),
                camera_requested: None,
                keep_voice: false,
            },
        ],
    });

    // 4. Canonical legacy_editor settings (0..1 blur/motionBlur, 3D Cursor, Laptop Frame, Webcam PiP, Captions)
    doc.legacy_editor = Some(serde_json::json!({
        "wallpaper": "linear-gradient(135deg, #1d4ed8, #10b981)",
        "padding": 40.0,
        "borderRadius": 14.0,
        "shadowIntensity": 0.6,
        "backgroundBlur": 0.25,
        "motionBlurAmount": 0.40,
        "frame": "laptop",
        "frameTheme": "dark",
        "aspectRatio": "16:9",
        "showWebcam": true,
        "webcamLayoutPreset": "picture-in-picture",
        "webcamAnchor": "bottom-right",
        "webcamMaskShape": "circle",
        "webcamSizePreset": 24.0,
        "webcamShadowIntensity": 0.6,
        "cursorShow": true,
        "cursorModel3d": true,
        "cursorTheme": "default",
        "cursorSize": 3.0,
        "cursorSmoothing": 0.3,
        "cursorClickBounce": 1.0
    }));
    write_caption_settings(
        &mut doc,
        &CaptionSettings {
            enabled: true,
            ..CaptionSettings::default()
        },
    );

    // 5. Off-Menu WGSL shader effect + active range
    if include_shader_fx {
        doc.shader_effects = Some(vec![AxcutShaderEffect {
            id: "fx_ssot_tint".into(),
            name: "SSOT Invert Tint".into(),
            description: "Deterministic contrast & inversion shader for Preview==Export parity"
                .into(),
            contract: 1,
            code: OFFMENU_SHADER_WGSL.into(),
            params: vec![ShaderEffectParam::Number {
                name: "strength".into(),
                label: "Strength".into(),
                default: 0.75,
                min: 0.0,
                max: 1.0,
            }],
            image: None,
            origin: RegionOrigin::Agent,
            cost: None,
        }]);
        doc.shader_effect_ranges = Some(vec![AxcutShaderEffectRange {
            id: "fxr_ssot_1".into(),
            start_ms: 0.0,
            end_ms: 2000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            effect_id: "fx_ssot_tint".into(),
            values: HashMap::from([("strength".into(), ShaderEffectValue::Number(0.75))]),
            animate: None,
            target: ShaderEffectTarget::Image,
        }]);
    }

    doc
}

/// Render the exact same frame directly through `Compositor` export parameters (`native_export.rs` contract).
fn render_export_reference_rgba(
    gpu: &Gpu,
    doc: &AxcutDocument,
    fix: &TempMediaFixture,
    sec: f64,
) -> (u32, u32, Vec<u8>) {
    let comp = Compositor::new_sized(gpu, TEST_W, TEST_H).expect("export compositor");
    comp.set_shader_fx_blocking(true);

    let mut scene_desc = build_scene_description(
        doc,
        SceneOutput {
            width: TEST_W,
            height: TEST_H,
            fps: Some(TEST_FPS),
        },
    );
    resolve_scene_assets_for_document(doc, &mut scene_desc);
    let json = serde_json::to_string(&scene_desc).expect("serialize scene");
    let full_scene = Scene::from_json(&json).expect("parse compositor scene");

    let mut cfg = Cfg::c8();
    cfg.cursor = full_scene.cursor.show;
    cfg.bg_blur = full_scene.effects.blur;
    cfg.mblur_n = if full_scene.effects.motion_blur > 0.01 {
        8
    } else {
        1
    };

    let mut lp = live_params_from_scene(&full_scene);
    lp.has_webcam = true;
    comp.set_live_params(lp);

    let clip_scene = full_scene.for_clip_window(0, 0.0, 2.0);
    comp.set_scene(Some(clip_scene));

    let raw_cursor =
        CursorTrack::load(&fix.cursor_path.to_string_lossy(), 0.0, 24.0 * 3600.0).expect("cursor");
    let breaks: Vec<f32> = full_scene
        .cursor_breaks(0)
        .map(|b| b.active_set().to_vec())
        .unwrap_or_default();
    comp.set_cursor(raw_cursor.smoothed_with_breaks(full_scene.cursor.smoothing, &breaks));

    let mut sdec =
        Decoder::open_for_export(&fix.screen_path.to_string_lossy(), gpu).expect("screen decoder");
    let mut wdec =
        Decoder::open_for_export(&fix.webcam_path.to_string_lossy(), gpu).expect("webcam decoder");
    let (fps, sf, wf) = unsafe {
        let sf = sdec.seek_to_or_last(sec).expect("seek screen");
        let wf = wdec.seek_to_or_last(sec).expect("seek webcam");
        (sdec.fps().clamp(1.0, 240.0), sf, wf)
    };
    assert!(
        !sf.is_null() && !wf.is_null(),
        "decoded frames must be non-null"
    );

    let programme_t = project_doc_raw_to_programme_sec(doc, sec);
    comp.set_timeline_time(Some(sec as f32));
    comp.set_programme_time(Some(programme_t as f32));
    comp.set_cursor_time(Some(sec as f32));
    comp.set_has_webcam(true);

    let frame_idx = (sec * fps).round().max(0.0) as f32;
    unsafe {
        comp.compose_frame(sf as *const _, wf as *const _, frame_idx, &cfg)
            .expect("export compose_frame");
        comp.readback_direct().expect("export readback_direct")
    }
}

fn rgb_diff_stats(a: &[u8], b: &[u8]) -> (f64, u8) {
    assert_eq!(a.len(), b.len());
    let mut sum: u64 = 0;
    let mut max_d: u8 = 0;
    let mut channels: u64 = 0;
    for (pa, pb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()) {
        for c in 0..3 {
            let d = pa[c].abs_diff(pb[c]);
            sum += u64::from(d);
            max_d = max_d.max(d);
            channels += 1;
        }
    }
    let mean = if channels > 0 {
        sum as f64 / channels as f64
    } else {
        0.0
    };
    (mean, max_d)
}

fn has_non_trivial_image_variance(rgba: &[u8]) -> bool {
    let mut min_luma = 255u8;
    let mut max_luma = 0u8;
    for px in rgba.as_chunks::<4>().0 {
        let luma = ((u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2])) / 3) as u8;
        min_luma = min_luma.min(luma);
        max_luma = max_luma.max(luma);
    }
    max_luma.saturating_sub(min_luma) >= 24
}

#[test]
fn linux_preview_matches_export_pixels_on_kitchen_sink_scene() {
    let Ok(gpu) = Gpu::create_auto(false) else {
        // Host has neither hardware Vulkan nor Mesa lavapipe ICD.
        return;
    };
    let Some(fix) = build_temp_media_fixture() else {
        // Host has no `ffmpeg` binary to synthesize test clips.
        return;
    };

    let doc_with_fx = build_kitchen_sink_document(&fix, true);
    let doc_no_fx = build_kitchen_sink_document(&fix, false);

    let (pw, ph, preview_rgba) = compositor_bridge::render_document_frame_rgba_with_gpu(
        &gpu,
        &doc_with_fx,
        SAMPLE_SEC,
        TEST_W,
        TEST_H,
    )
    .expect("preview render")
    .expect("preview frame present");
    let (ew, eh, export_rgba) = render_export_reference_rgba(&gpu, &doc_with_fx, &fix, SAMPLE_SEC);

    assert_eq!((pw, ph), (TEST_W, TEST_H));
    assert_eq!((ew, eh), (TEST_W, TEST_H));
    assert_eq!(preview_rgba.len(), (TEST_W * TEST_H * 4) as usize);
    assert!(
        has_non_trivial_image_variance(&preview_rgba),
        "composited preview frame must not be blank or uniform"
    );

    // 1. Strict SSOT pixel parity: Preview == Export across the entire kitchen-sink scene.
    let (mean_diff, max_diff) = rgb_diff_stats(&preview_rgba, &export_rgba);
    assert!(
        mean_diff <= 1.0 && max_diff <= 2,
        "Linux Preview != Export pixel parity failure: mean_abs_diff={mean_diff:.4}, max_diff={max_diff}"
    );

    // 2. Prove the Off-Menu WGSL shader actually rendered in Preview (distinct from shader-off).
    let (_, _, preview_no_fx) = compositor_bridge::render_document_frame_rgba_with_gpu(
        &gpu, &doc_no_fx, SAMPLE_SEC, TEST_W, TEST_H,
    )
    .expect("preview without shader_fx")
    .expect("frame without shader_fx");
    let (fx_delta_mean, _) = rgb_diff_stats(&preview_rgba, &preview_no_fx);
    assert!(
        fx_delta_mean > 15.0,
        "Off-Menu WGSL shader_effects must visibly alter composited pixels (got mean_delta={fx_delta_mean:.2})"
    );
}

#[test]
fn linux_compositor_bridge_live_worker_delivers_composited_frame_matching_export() {
    let Ok(gpu) = Gpu::create_auto(false) else {
        return;
    };
    let Some(fix) = build_temp_media_fixture() else {
        return;
    };

    let doc = build_kitchen_sink_document(&fix, true);
    let (_, _, export_rgba) = render_export_reference_rgba(&gpu, &doc, &fix, SAMPLE_SEC);

    let worker = compositor_bridge::AsyncCompositorWorker::spawn(PerfTelemetry::disabled());
    worker.sync_document(&doc, SAMPLE_SEC, TEST_W, TEST_H, TEST_W, TEST_H);

    // Wait for the background worker to finish async WGSL compilation and emit a matching SSOT frame.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut saw_any_frame = false;
    let mut matched_export = false;
    let mut last_diff = (f64::INFINITY, u8::MAX);

    while Instant::now() < deadline {
        if let Some(frame) = worker.take_latest_frame() {
            saw_any_frame = true;
            assert_eq!((frame.width, frame.height), (TEST_W, TEST_H));
            assert!(
                frame.footage_quad.is_some(),
                "SSOT frame must carry Compositor::footage_quad() for gizmo alignment"
            );
            assert!(
                frame.has_webcam,
                "kitchen-sink clip must report active webcam"
            );
            match frame.payload {
                CompositedFramePayload::Dmabuf { lease, stride, .. } => {
                    assert!(lease.fd() >= 0, "DMA-BUF fd must be valid");
                    assert!(stride >= TEST_W * 4, "DMA-BUF stride must cover RGBA row");
                    // Exercise automatic Path A -> Path B downgrade so we can verify RGBA pixels too.
                    worker.disable_dmabuf();
                }
                CompositedFramePayload::RgbaCpu { rgba } => {
                    let (mean, max_d) = rgb_diff_stats(&rgba, &export_rgba);
                    last_diff = (mean, max_d);
                    if mean <= 1.0 && max_d <= 2 {
                        matched_export = true;
                        break;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    assert!(saw_any_frame, "AsyncCompositorWorker never emitted a frame");
    assert!(
        matched_export,
        "AsyncCompositorWorker live preview failed to converge to Export pixels (last mean_diff={:.4}, max_diff={})",
        last_diff.0,
        last_diff.1
    );
}
