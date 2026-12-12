//! Zero-copy Windows compositor live controller (`--features compositor-bridge`).
//!
//! Bridges `ZeroCopyGpuPipeline`'s shared `ID3D11Device` (`Gpu::from_existing`),
//! `openscreen_compositor::pipeline_windows::Decoder` (hardware D3D11VA / software fallback),
//! `openscreen_compositor::compositor::Compositor::compose_frame` + `present_to_surface`, and
//! `openscreen_core::audio_live::MasterAvClock` for direct GPU-to-swapchain
//! playback without CPU frame readback.

use std::path::Path;

use anyhow::{bail, Result};
use openscreen_compositor::compositor::Compositor;
use openscreen_compositor::config::Cfg;
use openscreen_compositor::cursor::CursorTrack;
use openscreen_compositor::d3d::{Backend, Gpu};
use openscreen_compositor::export_control::ExportControl;
use openscreen_compositor::frame_geometry::{live_params_from_scene, webcam_is_real};
use openscreen_compositor::gif_export::{export_gif_cancellable, GifExportParams};
use openscreen_compositor::pipeline_windows::{
    run_composited_multi_cancellable, ClipSource, Decoder, ExportCodec, ExportParams,
};
use openscreen_compositor::scene::Scene;
use openscreen_compositor::surface_target::{
    LiveSurfaceTarget, SurfacePresentOutcome, SwapChainTarget,
};
use openscreen_core::audio_live::{AudioMixerPlan, MasterAvClock};
use openscreen_core::document::AxcutDocument;
use openscreen_core::scene::{
    build_scene_description, SceneBackground, SceneCursorSprite, SceneDescription, SceneOutput,
};
use openscreen_core::surface::ViewportRect;
use openscreen_core::timeline::{resolve_native_position, resolve_playback_segments};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;

pub use crate::settings_store::{
    ensure_onnx_runtime_env, onnx_segmentation_ready,
    resolve_bundled_asset_path as resolve_scene_asset_path, resolve_cursor_sprite_entries,
    resolve_onnx_runtime_dll, resolve_selfie_segmentation_model,
};

/// Resolve wallpaper, clip paths, cursor sprites, and selfie-segmentation ONNX model paths
/// in-place before deserializing into `openscreen_compositor::scene::Scene`.
pub fn resolve_scene_assets_in_place(scene_desc: &mut SceneDescription) {
    if let SceneBackground::Image { ref mut path, .. } = scene_desc.background {
        *path = resolve_scene_asset_path(path);
    }
    for clip in &mut scene_desc.clips {
        clip.screen_path = resolve_scene_asset_path(&clip.screen_path);
        if !clip.webcam_path.is_empty() {
            clip.webcam_path = resolve_scene_asset_path(&clip.webcam_path);
        }
    }
    if scene_desc.cursor.cursor_sprites.is_empty() {
        for entry in resolve_cursor_sprite_entries(&scene_desc.cursor.theme) {
            scene_desc.cursor.cursor_sprites.insert(
                entry.state.to_owned(),
                SceneCursorSprite {
                    path: entry.path,
                    hotspot_x: entry.hotspot_x,
                    hotspot_y: entry.hotspot_y,
                    sculpt: entry.sculpt,
                    glass: entry.glass,
                },
            );
        }
    } else {
        for sprite in scene_desc.cursor.cursor_sprites.values_mut() {
            sprite.path = resolve_scene_asset_path(&sprite.path);
        }
    }
    if let Some(eff) = scene_desc.webcam_effect.as_mut() {
        if eff.mode != "none" {
            let needs_model = eff
                .model_path
                .as_deref()
                .is_none_or(|p| !Path::new(p).is_file());
            if needs_model {
                if let Some(model) = resolve_selfie_segmentation_model() {
                    eff.model_path = Some(model.to_string_lossy().into_owned());
                }
            }
            if let Some(SceneBackground::Image { ref mut path, .. }) = eff.background {
                *path = resolve_scene_asset_path(path);
            }
        }
    }
}

/// Live zero-copy playback session bound to a shared `ID3D11Device`.
pub struct CompositorLiveSession {
    gpu: Gpu,
    compositor: Option<Compositor>,
    clock: MasterAvClock,
    width: u32,
    height: u32,
    cfg: Cfg,
    screen_path: Option<String>,
    screen_decoder: Option<Decoder>,
    webcam_path: Option<String>,
    webcam_decoder: Option<Decoder>,
    scene_synced: bool,
    has_composed_frame: bool,
    anim_time_override_sec: Option<f64>,
}

impl CompositorLiveSession {
    pub fn new(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        used_warp_fallback: bool,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let _ = ensure_onnx_runtime_env();
        let backend = if used_warp_fallback {
            Backend::Cpu
        } else {
            Backend::Hardware
        };
        let gpu = Gpu::from_existing(device, context, backend)?;
        let (norm_w, norm_h) = Compositor::normalize_render_size(width, height);
        let compositor = Compositor::new_sized(&gpu, norm_w, norm_h)?;
        Ok(Self {
            gpu,
            compositor: Some(compositor),
            clock: MasterAvClock::default(),
            width: norm_w,
            height: norm_h,
            cfg: Cfg::c8(),
            screen_path: None,
            screen_decoder: None,
            webcam_path: None,
            webcam_decoder: None,
            scene_synced: false,
            has_composed_frame: false,
            anim_time_override_sec: None,
        })
    }

    pub fn play(&mut self) {
        self.clock.playing = true;
    }

    pub fn pause(&mut self) {
        self.clock.playing = false;
    }

    pub fn is_playing(&self) -> bool {
        self.clock.playing
    }

    pub fn set_mute_recording(&mut self, mute: bool) {
        self.clock.mute_recording = mute;
    }

    pub fn timeline_sec(&self) -> f64 {
        self.clock.timeline_sec
    }

    pub fn render_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn is_scene_synced(&self) -> bool {
        self.scene_synced
    }

    pub fn has_composed_frame(&self) -> bool {
        self.has_composed_frame
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let (norm_w, norm_h) = Compositor::normalize_render_size(width, height);
        if norm_w == self.width && norm_h == self.height {
            return Ok(());
        }
        let Some(comp) = self.compositor.take() else {
            bail!("CompositorLiveSession compositor missing during resize");
        };
        let resized = comp.resized(norm_w, norm_h)?;
        self.compositor = Some(resized);
        self.width = norm_w;
        self.height = norm_h;
        self.scene_synced = false;
        Ok(())
    }

    pub fn sync_document(&mut self, doc: &AxcutDocument, fps: f64) -> Result<()> {
        let Some(comp) = self.compositor.as_ref() else {
            bail!("CompositorLiveSession compositor missing");
        };
        let mut scene_desc = build_scene_description(
            doc,
            SceneOutput {
                width: self.width,
                height: self.height,
                fps: Some(fps.max(1.0)),
            },
        );
        resolve_scene_assets_in_place(&mut scene_desc);
        let json = serde_json::to_string(&scene_desc)?;
        let scene = Scene::from_json(&json)?;
        let mut lp = live_params_from_scene(&scene);
        lp.has_webcam = self.webcam_decoder.is_some();
        self.cfg.cursor = scene.cursor.show;
        self.cfg.bg_blur = scene.effects.blur;
        self.cfg.mblur_n = if scene.effects.motion_blur > 0.01 {
            8
        } else {
            1
        };
        comp.set_live_params(lp);
        comp.set_scene(Some(scene));
        self.scene_synced = true;
        Ok(())
    }

    pub fn seek(&mut self, doc: &AxcutDocument, timeline_sec: f64) {
        self.clock.seek(timeline_sec, doc);
        self.apply_clock_to_compositor(doc);
    }

    pub fn set_anim_time_override(&mut self, anim_sec: Option<f64>) {
        self.anim_time_override_sec = anim_sec;
    }

    pub fn present_to_rtv(
        &mut self,
        doc: &AxcutDocument,
        dt_sec: f64,
        viewport: ViewportRect,
        rtv: ID3D11RenderTargetView,
        swap_chain: Option<IDXGISwapChain1>,
    ) -> Result<(SurfacePresentOutcome, AudioMixerPlan)> {
        let audio_plan = self.clock.advance(dt_sec, doc);
        if !self.scene_synced {
            if let Err(err) = self.sync_document(doc, 60.0) {
                eprintln!("[compositor-bridge] sync_document failed: {err:#}");
            }
        }
        let _ = self.compose_active_frame(doc);
        let Some(comp) = self.compositor.as_ref() else {
            bail!("CompositorLiveSession compositor missing");
        };
        let target = LiveSurfaceTarget::SwapChain(SwapChainTarget {
            width: self.width,
            height: self.height,
            viewport_x: viewport.x,
            viewport_y: viewport.y,
            viewport_w: viewport.width,
            viewport_h: viewport.height,
            rtv: Some(rtv),
            swap_chain,
        });
        let outcome = comp.present_to_surface(&target)?;
        Ok((outcome, audio_plan))
    }

    fn compose_active_frame(&mut self, doc: &AxcutDocument) -> Result<bool> {
        let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
        let pos = resolve_native_position(self.clock.timeline_sec, &visible, &doc.timeline.clips);
        let (clip, source_time_sec) = match pos {
            Some(p) => (p.clip, p.source_time_sec),
            None => match doc.timeline.clips.first() {
                Some(c) => (c.clone(), c.source_start_sec),
                None => {
                    self.has_composed_frame = false;
                    return Ok(false);
                }
            },
        };
        let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) else {
            self.has_composed_frame = false;
            return Ok(false);
        };
        let screen_file = resolve_scene_asset_path(&asset.original_path);
        if !Path::new(&screen_file).is_file() {
            self.screen_decoder = None;
            self.screen_path = None;
            self.webcam_decoder = None;
            self.webcam_path = None;
            self.has_composed_frame = false;
            return Ok(false);
        }

        if self.screen_path.as_deref() != Some(screen_file.as_str())
            || self.screen_decoder.is_none()
        {
            self.screen_decoder = Some(unsafe { Decoder::open(&screen_file, &self.gpu)? });
            self.screen_path = Some(screen_file.clone());
            if let Some(comp) = self.compositor.as_ref() {
                let cursor_path = format!("{screen_file}.cursor.json");
                if Path::new(&cursor_path).is_file() {
                    if let Ok(track) = CursorTrack::load(&cursor_path, 0.0, 24.0 * 3600.0) {
                        comp.set_cursor(track);
                    }
                }
            }
        }

        let cam_file = asset
            .camera_track
            .as_ref()
            .filter(|c| c.visible && !c.source_path.trim().is_empty())
            .map(|c| resolve_scene_asset_path(&c.source_path))
            .filter(|p| webcam_is_real(p, &screen_file) && Path::new(p).is_file());
        match cam_file {
            Some(ref cam_path) => {
                if self.webcam_path.as_deref() != Some(cam_path.as_str())
                    || self.webcam_decoder.is_none()
                {
                    self.webcam_decoder = unsafe { Decoder::open(cam_path, &self.gpu).ok() };
                    self.webcam_path = Some(cam_path.clone());
                }
            }
            None => {
                self.webcam_decoder = None;
                self.webcam_path = None;
            }
        }

        let (fps, sf) = {
            let sdec = self
                .screen_decoder
                .as_mut()
                .expect("screen decoder initialized");
            unsafe {
                let frame = sdec.seek_to_or_last(source_time_sec)?;
                (sdec.fps(), frame)
            }
        };
        if sf.is_null() {
            self.has_composed_frame = false;
            return Ok(false);
        }

        let wf = if let Some(wdec) = self.webcam_decoder.as_mut() {
            let offset_sec = asset
                .camera_track
                .as_ref()
                .map_or(0.0, |c| c.offset_ms as f64 / 1000.0);
            let wt = (source_time_sec - offset_sec).max(0.0);
            let frame = unsafe { wdec.seek_to_or_last(wt)? };
            if frame.is_null() {
                sf
            } else {
                frame
            }
        } else {
            sf
        };

        self.apply_clock_to_compositor(doc);
        let Some(comp) = self.compositor.as_ref() else {
            self.has_composed_frame = false;
            return Ok(false);
        };
        comp.set_has_webcam(self.webcam_decoder.is_some());
        let frame_idx = (source_time_sec * fps.max(1.0)).round().max(0.0) as f32;
        unsafe {
            comp.compose_frame(sf as *const _, wf as *const _, frame_idx, &self.cfg)?;
        }
        self.has_composed_frame = true;
        Ok(true)
    }

    fn apply_clock_to_compositor(&self, doc: &AxcutDocument) {
        let Some(comp) = self.compositor.as_ref() else {
            return;
        };
        let t = self.clock.timeline_sec;
        let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
        let source_t = resolve_native_position(t, &visible, &doc.timeline.clips)
            .map(|p| p.source_time_sec as f32);
        let programme_t = self.anim_time_override_sec.unwrap_or(t);
        comp.set_timeline_time(Some(t as f32));
        comp.set_programme_time(Some(programme_t as f32));
        comp.set_cursor_time(source_t.or(Some(t as f32)));
    }
}

/// Export the current `AxcutDocument` natively to MP4/MOV or GIF via `openscreen-compositor`
/// with zero-copy D3D11VA hardware decode/encode when available (falling back cleanly to WARP/CPU).
pub fn export_project_video(
    doc: &AxcutDocument,
    format: &str,
    width: u32,
    height: u32,
    fps: u32,
    out_path: &Path,
    progress: impl FnMut(u64),
) -> Result<String> {
    export_project_video_cancellable(
        doc,
        format,
        width,
        height,
        fps,
        out_path,
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_project_video_cancellable(
    doc: &AxcutDocument,
    format: &str,
    width: u32,
    height: u32,
    fps: u32,
    out_path: &Path,
    cancel_flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    mut progress: impl FnMut(u64),
) -> Result<String> {
    use std::sync::atomic::Ordering;
    let _ = ensure_onnx_runtime_env();
    let gpu = Gpu::create_backend(Backend::Hardware, false)
        .or_else(|_| Gpu::create_backend(Backend::Cpu, false))?;
    let (norm_w, norm_h) = Compositor::normalize_render_size(width.max(320), height.max(240));
    let comp = Compositor::new_sized(&gpu, norm_w, norm_h)?;

    let mut scene_desc = build_scene_description(
        doc,
        SceneOutput {
            width: norm_w,
            height: norm_h,
            fps: Some(fps.max(1) as f64),
        },
    );
    resolve_scene_assets_in_place(&mut scene_desc);

    let clips: Vec<ClipSource> = scene_desc
        .clips
        .iter()
        .filter(|c| Path::new(&c.screen_path).is_file())
        .map(|c| ClipSource {
            screen: c.screen_path.clone(),
            webcam: c.webcam_path.clone(),
            source_start_sec: c.source_start_sec,
            source_end_sec: c.source_end_sec,
            webcam_offset_sec: c.webcam_offset_sec,
            has_audio: c.has_audio,
        })
        .collect();
    if clips.is_empty() {
        bail!("No readable video files to export in this project");
    }

    let json = serde_json::to_string(&scene_desc)?;
    let scene = Scene::from_json(&json)?;
    let has_webcam = clips
        .iter()
        .any(|c| webcam_is_real(&c.webcam, &c.screen) && Path::new(&c.webcam).is_file());
    let mut lp = live_params_from_scene(&scene);
    lp.has_webcam = has_webcam;
    let mut cfg = Cfg::c8();
    cfg.cursor = scene.cursor.show;
    cfg.bg_blur = scene.effects.blur;
    cfg.mblur_n = if scene.effects.motion_blur > 0.01 {
        8
    } else {
        1
    };
    comp.set_live_params(lp);
    comp.set_scene(Some(scene));

    let cursor_path = format!("{}.cursor.json", clips[0].screen);
    if Path::new(&cursor_path).is_file() {
        if let Ok(track) = CursorTrack::load(&cursor_path, 0.0, 24.0 * 3600.0) {
            comp.set_cursor(track);
        }
    }

    let export_ctrl = ExportControl::default();
    let mut progress_with_cancel = |frames: u64| {
        if cancel_flag.load(Ordering::Relaxed) {
            let _ = export_ctrl.cancel();
        }
        progress(frames);
    };

    let out_str = out_path.to_string_lossy().into_owned();
    if format.eq_ignore_ascii_case("gif") {
        let params = GifExportParams {
            width: Some(norm_w),
            height: Some(norm_h),
            fps: Some(fps.clamp(5, 30)),
            loop_count: None,
            dither: true,
        };
        let stats = export_gif_cancellable(
            &clips,
            out_path,
            &gpu,
            &comp,
            &cfg,
            &params,
            &mut progress_with_cancel,
            &export_ctrl,
        )?;
        Ok(format!(
            "Exported {} GIF frames ({:.1}s) -> {}",
            stats.frames, stats.video_duration_s, out_str
        ))
    } else {
        let params = ExportParams {
            width: norm_w,
            height: norm_h,
            fps: Some(fps.clamp(1, 120)),
            codec: ExportCodec::H264,
            bit_rate: None,
        };
        let stats = run_composited_multi_cancellable(
            &clips,
            &out_str,
            &gpu,
            &comp,
            &cfg,
            &params,
            &mut progress_with_cancel,
            &export_ctrl,
        )?;
        Ok(format!(
            "Exported {} frames ({:.1}s @ {:.1} fps) -> {}",
            stats.frames, stats.video_duration_s, stats.fps, out_str
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutClip, AxcutZoomRegion, RegionOrigin,
        ZoomFocus,
    };
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT,
    };
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    fn sample_bridge_doc() -> AxcutDocument {
        let mut doc = create_empty_document("win_bridge", "Bridge Smoke", "2026-12-12T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(5.0),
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
            source_end_sec: Some(5.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 5.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
        });
        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "z1".into(),
            start_ms: 200.0,
            end_ms: 2000.0,
            clip_id: Some("c1".into()),
            source_start_sec: Some(0.2),
            source_end_sec: Some(2.0),
            depth: 2,
            focus: ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: None,
            rotation_preset: None,
            custom_scale: None,
            source: None,
            hide_cursor: None,
        });
        doc
    }

    #[test]
    fn compositor_live_session_plays_seeks_resizes_and_presents_zero_copy() {
        let mut device = None;
        let mut context = None;
        let mut used_warp = false;
        let levels = [D3D_FEATURE_LEVEL_11_0];
        let hw = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        if hw.is_err() || device.is_none() {
            used_warp = true;
            unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            }
            .expect("WARP D3D11 device");
        }
        let device = device.expect("device");
        let context = context.expect("context");

        let mut session = CompositorLiveSession::new(device.clone(), context, used_warp, 960, 540)
            .expect("CompositorLiveSession::new");
        let doc = sample_bridge_doc();
        session.resize(1280, 720).expect("resize");
        assert_eq!(session.render_size(), (1280, 720));

        session.sync_document(&doc, 60.0).expect("sync_document");
        session.seek(&doc, 0.5);
        assert!((session.timeline_sec() - 0.5).abs() < 1e-6);

        session.play();
        assert!(session.is_playing());

        let td = D3D11_TEXTURE2D_DESC {
            Width: 1280,
            Height: 720,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe { device.CreateTexture2D(&td, None, Some(&mut tex)) }.expect("CreateTexture2D");
        let tex = tex.expect("texture");
        let mut rtv = None;
        unsafe { device.CreateRenderTargetView(&tex, None, Some(&mut rtv)) }.expect("CreateRTV");
        let rtv = rtv.expect("rtv");

        let vp = ViewportRect {
            x: 100.0,
            y: 60.0,
            width: 800.0,
            height: 450.0,
            scale: 1.0,
        };
        let (outcome, audio_plan) = session
            .present_to_rtv(&doc, 0.25, vp, rtv, None)
            .expect("present_to_rtv");
        assert!(outcome.zero_copy);
        assert_eq!(outcome.presented_width, 1280);
        assert_eq!(outcome.presented_height, 720);
        assert!((audio_plan.timeline_sec - 0.75).abs() < 1e-5);

        session.pause();
        assert!(!session.is_playing());
    }

    #[test]
    fn scene_with_webcam_effect_and_crop_roundtrips_into_compositor_scene() {
        let mut doc = sample_bridge_doc();
        doc.legacy_editor = Some(serde_json::json!({
            "webcamLayoutPreset": "picture-in-picture",
            "webcamMirrored": true,
            "webcamReactiveZoom": true,
            "webcamMaskShape": "square",
            "webcamRoundness": 0.9,
            "webcamAnchor": "bottom-left",
            "webcamBackgroundMode": "transparent",
            "webcamBlurIntensity": 0.6,
            "webcamCropRegion": { "x": 0.125, "y": 0.125, "width": 0.5, "height": 0.5 }
        }));

        let mut desc = build_scene_description(
            &doc,
            SceneOutput {
                width: 1280,
                height: 720,
                fps: Some(60.0),
            },
        );
        resolve_scene_assets_in_place(&mut desc);
        let fx = desc.webcam_effect.as_ref().expect("webcam_effect present");
        assert_eq!(fx.mode, "transparent");
        assert!(
            fx.model_path
                .as_deref()
                .is_some_and(|p| p.ends_with("selfie_segmentation_landscape.onnx")),
            "expected resolved selfie segmentation onnx path, got {:?}",
            fx.model_path
        );

        let json = serde_json::to_string(&desc).expect("serialize scene");
        let parsed = Scene::from_json(&json).expect("compositor Scene::from_json");
        assert_eq!(parsed.layout.preset, "picture-in-picture");
        assert!(parsed.layout.webcam_mirror);
        let crop = parsed.layout.webcam_crop.expect("parsed webcam_crop");
        assert!((crop.width - 0.5).abs() < 1e-5);
        assert_eq!(parsed.effects.webcam_shadow, Some(0.0));
        assert_eq!(
            parsed.webcam_effect.as_ref().map(|e| e.mode.as_str()),
            Some("transparent")
        );
    }

    #[test]
    fn onnx_selfie_segmentation_runs_when_runtime_available() {
        let ort = ensure_onnx_runtime_env();
        let model = resolve_selfie_segmentation_model()
            .expect("selfie_segmentation_landscape.onnx should exist in public/mediapipe");
        let Some(ort_path) = ort else {
            eprintln!("skipping ONNX inference test: onnxruntime.dll not found on host");
            return;
        };
        assert!(ort_path.is_file());
        let mut seg = openscreen_compositor::segmentation::Segmenter::load(&model)
            .expect("Segmenter::load with ORT_DYLIB_PATH");
        let w = openscreen_compositor::segmentation::MODEL_WIDTH as usize;
        let h = openscreen_compositor::segmentation::MODEL_HEIGHT as usize;
        // Synthetic portrait frame (bright center oval on dark background)
        let mut rgb = vec![16_u8; w * h * 3];
        for y in (h / 4)..(h * 3 / 4) {
            for x in (w / 3)..(w * 2 / 3) {
                let i = (y * w + x) * 3;
                rgb[i] = 220;
                rgb[i + 1] = 185;
                rgb[i + 2] = 165;
            }
        }
        let mask = seg.run(&rgb).expect("Segmenter::run");
        assert_eq!(mask.len(), w * h);
        eprintln!(
            "ONNX selfie segmentation succeeded ({}x{}, {} bytes mask via {})",
            w,
            h,
            mask.len(),
            ort_path.display()
        );
    }
}
