//! Zero-copy Windows compositor live controller (`--features compositor-bridge`).
//!
//! Bridges `ZeroCopyGpuPipeline`'s shared `ID3D11Device` (`Gpu::from_existing`),
//! `openscreen_compositor::compositor::Compositor::present_to_surface`, and
//! `openscreen_core::audio_live::MasterAvClock` for direct GPU-to-swapchain
//! playback without CPU frame readback.

use anyhow::{bail, Result};
use openscreen_compositor::compositor::Compositor;
use openscreen_compositor::d3d::{Backend, Gpu};
use openscreen_compositor::scene::Scene;
use openscreen_compositor::surface_target::{
    LiveSurfaceTarget, SurfacePresentOutcome, SwapChainTarget,
};
use openscreen_core::audio_live::{AudioMixerPlan, MasterAvClock};
use openscreen_core::document::AxcutDocument;
use openscreen_core::scene::{build_scene_description, SceneOutput};
use openscreen_core::surface::ViewportRect;
use openscreen_core::timeline::{resolve_native_position, resolve_playback_segments};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;

/// Live zero-copy playback session bound to a shared `ID3D11Device`.
pub struct CompositorLiveSession {
    _gpu: Gpu,
    compositor: Option<Compositor>,
    clock: MasterAvClock,
    width: u32,
    height: u32,
}

impl CompositorLiveSession {
    pub fn new(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        used_warp_fallback: bool,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let backend = if used_warp_fallback {
            Backend::Cpu
        } else {
            Backend::Hardware
        };
        let gpu = Gpu::from_existing(device, context, backend)?;
        let (norm_w, norm_h) = Compositor::normalize_render_size(width, height);
        let compositor = Compositor::new_sized(&gpu, norm_w, norm_h)?;
        Ok(Self {
            _gpu: gpu,
            compositor: Some(compositor),
            clock: MasterAvClock::default(),
            width: norm_w,
            height: norm_h,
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
        Ok(())
    }

    pub fn sync_document(&mut self, doc: &AxcutDocument, fps: f64) -> Result<()> {
        let Some(comp) = self.compositor.as_ref() else {
            bail!("CompositorLiveSession compositor missing");
        };
        let scene_desc = build_scene_description(
            doc,
            SceneOutput {
                width: self.width,
                height: self.height,
                fps: Some(fps.max(1.0)),
            },
        );
        let json = serde_json::to_string(&scene_desc)?;
        let scene = Scene::from_json(&json)?;
        comp.set_scene(Some(scene));
        Ok(())
    }

    pub fn seek(&mut self, doc: &AxcutDocument, timeline_sec: f64) {
        self.clock.seek(timeline_sec, doc);
        self.apply_clock_to_compositor(doc);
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
        self.apply_clock_to_compositor(doc);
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

    fn apply_clock_to_compositor(&self, doc: &AxcutDocument) {
        let Some(comp) = self.compositor.as_ref() else {
            return;
        };
        let t = self.clock.timeline_sec;
        let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
        let source_t = resolve_native_position(t, &visible, &doc.timeline.clips)
            .map(|p| p.source_time_sec as f32);
        comp.set_timeline_time(Some(t as f32));
        comp.set_programme_time(Some(t as f32));
        comp.set_cursor_time(source_t.or(Some(t as f32)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutClip, AxcutZoomRegion, Point2D,
        RegionOrigin, Size2D, ZoomFocus,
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
            video: Some(Size2D {
                width: 1920.0,
                height: 1080.0,
            }),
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
        doc.timeline.zoom_regions.push(AxcutZoomRegion {
            id: "z1".into(),
            clip_id: Some("c1".into()),
            start_sec: 0.2,
            end_sec: 2.0,
            depth: 2,
            focus: Point2D { cx: 0.5, cy: 0.5 },
            focus_mode: ZoomFocus::Center,
            origin: RegionOrigin::User,
            reason: "focus".into(),
            transition_duration_ms: Some(300.0),
            zoom_curve: None,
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
}
