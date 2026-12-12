//! Real Windows GPU zero-copy pipeline:
//! Single shared `ID3D11Device` -> HLSL 3D preview shader -> `DirectComposition` +
//! `IDXGISwapChain1` -> `Direct2D` (`ID2D1DeviceContext`) -> `DirectWrite` (`IDWriteTextLayout`).

use anyhow::{Context, Result};
use windows::core::{w, Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{BOOL, HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    ID2D1SolidColorBrush, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_OPTIONS,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_ROUNDED_RECT, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    ID3DBlob, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_WRITE_DISCARD,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC,
    D3D11_VIEWPORT,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_HIT_TEST_METRICS, DWRITE_READING_DIRECTION_LEFT_TO_RIGHT,
    DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

use openscreen_core::ffi_abi::{OsGpuBackend, OsGpuSurfaceDesc};
use openscreen_core::surface::validate_zero_copy_surface;

use crate::theme::{is_rtl_locale, RgbaColor};
use crate::ui_model::{
    compute_editor_layout, ActiveDialog, EditorLayout, EditorPilotState, EditorWorkspaceMode,
    TimelinePillKind,
};

/// Zero-copy HLSL 3D perspective preview & focus-vignette shader compiled at runtime via `D3DCompile`.
const PILOT_PREVIEW_HLSL: &str = r#"
cbuffer PreviewParams : register(b0) {
    float4 viewportNorm; // (x, y, w, h) in [0, 1]
    float4 zoomParams;   // (focusCx, focusCy, scale, timeSec)
    float4 accentColor;  // v4.css brand mint
};

struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VSOut VSMain(uint vid : SV_VertexID) {
    float2 pos[4] = {
        float2(-1.0,  1.0),
        float2( 1.0,  1.0),
        float2(-1.0, -1.0),
        float2( 1.0, -1.0)
    };
    float2 uv[4] = {
        float2(0.0, 0.0),
        float2(1.0, 0.0),
        float2(0.0, 1.0),
        float2(1.0, 1.0)
    };
    VSOut o;
    o.pos = float4(pos[vid], 0.0, 1.0);
    o.uv = uv[vid];
    return o;
}

float4 PSMain(VSOut input) : SV_TARGET {
    float2 local = (input.uv - viewportNorm.xy) / max(viewportNorm.zw, float2(0.001, 0.001));
    if (local.x < 0.0 || local.x > 1.0 || local.y < 0.0 || local.y > 1.0) {
        return float4(0.039, 0.051, 0.071, 1.0); // #0a0d12 stage canvas
    }
    // Simulated 3D zoom & slight tilt transform inside preview frame without CPU readback.
    float2 centered = (local - zoomParams.xy) / max(zoomParams.z, 1.0) + zoomParams.xy;
    float grid = 0.04 * (sin(centered.x * 40.0 + zoomParams.w) * cos(centered.y * 24.0));
    float dist = distance(local, zoomParams.xy);
    float3 base = lerp(float3(0.09, 0.12, 0.17), accentColor.rgb, 0.12 + max(0.0, grid));
    float vignette = saturate(1.0 - dist * 0.45);
    return float4(base * vignette, 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct PreviewConstants {
    viewport_norm: [f32; 4],
    zoom_params: [f32; 4],
    accent_color: [f32; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextHitTestResult {
    pub rtl: bool,
    pub layout_width: f32,
    pub layout_height: f32,
    pub text_position: u32,
    pub is_trailing_hit: bool,
    pub is_inside: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OffscreenRenderSummary {
    pub width: u32,
    pub height: u32,
    pub used_warp_fallback: bool,
    pub zero_copy_valid: bool,
    pub rtl_hit_test: TextHitTestResult,
    pub ltr_hit_test: TextHitTestResult,
}

/// Shared single-device GPU context hosting D3D11, Direct2D, DirectWrite, DirectComposition,
/// and the compiled HLSL preview shader.
pub struct ZeroCopyGpuPipeline {
    pub d3d_device: ID3D11Device,
    pub d3d_context: ID3D11DeviceContext,
    pub dxgi_device: IDXGIDevice,
    pub d2d_factory: ID2D1Factory1,
    pub d2d_device: ID2D1Device,
    pub d2d_context: ID2D1DeviceContext,
    pub dwrite_factory: IDWriteFactory,
    pub dcomp_device: IDCompositionDevice,
    pub used_warp_fallback: bool,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cbuffer: ID3D11Buffer,
    #[cfg(feature = "compositor-bridge")]
    compositor_session: std::cell::RefCell<Option<crate::compositor_bridge::CompositorLiveSession>>,
}

pub struct DirectCompositionPresenter {
    pub target: IDCompositionTarget,
    pub visual: IDCompositionVisual,
    pub swap_chain: IDXGISwapChain1,
    pub width: u32,
    pub height: u32,
}

impl ZeroCopyGpuPipeline {
    pub fn new() -> Result<Self> {
        let mut device = None;
        let mut context = None;
        let mut used_warp_fallback = false;
        let levels = [D3D_FEATURE_LEVEL_11_0];

        let hw_res = unsafe {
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
        if hw_res.is_err() || device.is_none() {
            used_warp_fallback = true;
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
            .context("D3D11CreateDevice WARP fallback failed")?;
        }

        let d3d_device = device.context("missing ID3D11Device")?;
        let d3d_context = context.context("missing ID3D11DeviceContext")?;
        let dxgi_device: IDXGIDevice = d3d_device.cast()?;

        let d2d_factory: ID2D1Factory1 = unsafe {
            D2D1CreateFactory(
                D2D1_FACTORY_TYPE_SINGLE_THREADED,
                Some(&D2D1_FACTORY_OPTIONS::default()),
            )
        }
        .context("D2D1CreateFactory failed")?;
        let d2d_device = unsafe { d2d_factory.CreateDevice(&dxgi_device) }
            .context("ID2D1Factory1::CreateDevice failed")?;
        let d2d_context = unsafe { d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
            .context("ID2D1Device::CreateDeviceContext failed")?;

        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .context("DWriteCreateFactory failed")?;

        let dcomp_device: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi_device) }
            .context("DCompositionCreateDevice failed")?;

        let vs_blob = compile_hlsl("VSMain\0", "vs_5_0\0")?;
        let ps_blob = compile_hlsl("PSMain\0", "ps_5_0\0")?;
        let mut vs = None;
        let mut ps = None;
        unsafe {
            d3d_device.CreateVertexShader(
                std::slice::from_raw_parts(
                    vs_blob.GetBufferPointer() as *const u8,
                    vs_blob.GetBufferSize(),
                ),
                None,
                Some(&mut vs),
            )?;
            d3d_device.CreatePixelShader(
                std::slice::from_raw_parts(
                    ps_blob.GetBufferPointer() as *const u8,
                    ps_blob.GetBufferSize(),
                ),
                None,
                Some(&mut ps),
            )?;
        }

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<PreviewConstants>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: windows::Win32::Graphics::Direct3D11::D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut cbuffer = None;
        unsafe { d3d_device.CreateBuffer(&cb_desc, None, Some(&mut cbuffer)) }?;

        Ok(Self {
            d3d_device,
            d3d_context,
            dxgi_device,
            d2d_factory,
            d2d_device,
            d2d_context,
            dwrite_factory,
            dcomp_device,
            used_warp_fallback,
            vs: vs.context("missing VS")?,
            ps: ps.context("missing PS")?,
            cbuffer: cbuffer.context("missing constant buffer")?,
            #[cfg(feature = "compositor-bridge")]
            compositor_session: std::cell::RefCell::new(None),
        })
    }

    /// Attach a zero-copy `DirectComposition` swapchain visual to `hwnd`.
    pub fn attach_hwnd(
        &self,
        hwnd: HWND,
        width: u32,
        height: u32,
    ) -> Result<DirectCompositionPresenter> {
        let adapter = unsafe { self.dxgi_device.GetAdapter() }?;
        let factory: IDXGIFactory2 = unsafe { adapter.GetParent() }?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width.max(1),
            Height: height.max(1),
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: BOOL(0),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let swap_chain = unsafe { factory.CreateSwapChainForComposition(&self.d3d_device, &desc, None) }?;
        let target = unsafe { self.dcomp_device.CreateTargetForHwnd(hwnd, true) }?;
        let visual = unsafe { self.dcomp_device.CreateVisual() }?;
        unsafe {
            visual.SetContent(&swap_chain)?;
            target.SetRoot(&visual)?;
            self.dcomp_device.Commit()?;
        }

        let gpu_desc = OsGpuSurfaceDesc {
            backend: OsGpuBackend::D3D11,
            width: width.max(1),
            height: height.max(1),
            scale_factor: 1.0,
            native_handle: swap_chain.as_raw(),
            device_handle: self.d3d_device.as_raw(),
        };
        validate_zero_copy_surface(&gpu_desc).map_err(anyhow::Error::msg)?;

        Ok(DirectCompositionPresenter {
            target,
            visual,
            swap_chain,
            width: width.max(1),
            height: height.max(1),
        })
    }

    /// Render one editor frame directly into `presenter`'s DXGI swapchain and `Present(1, 0)`.
    pub fn render_to_presenter(
        &self,
        presenter: &DirectCompositionPresenter,
        state: &EditorPilotState,
    ) -> Result<EditorLayout> {
        let backbuffer: ID3D11Texture2D = unsafe { presenter.swap_chain.GetBuffer(0) }?;
        let layout = self.render_to_texture(&backbuffer, presenter.width, presenter.height, state)?;
        unsafe {
            presenter.swap_chain.Present(1, DXGI_PRESENT(0)).ok()?;
            self.dcomp_device.Commit()?;
        }
        Ok(layout)
    }

    /// Render the full 3D HLSL preview + Direct2D chrome + DirectWrite text onto any D3D11 BGRA texture
    /// (shared between live swapchain presentation and headless visual harness tests).
    pub fn render_to_texture(
        &self,
        target_tex: &ID3D11Texture2D,
        width: u32,
        height: u32,
        state: &EditorPilotState,
    ) -> Result<EditorLayout> {
        let layout = compute_editor_layout(state, width as f32, height as f32);
        let tokens = state.tokens();

        let mut rtv = None;
        unsafe {
            self.d3d_device
                .CreateRenderTargetView(target_tex, None, Some(&mut rtv))?;
        }
        let rtv = rtv.context("missing RTV")?;

        #[cfg(feature = "compositor-bridge")]
        let composited_via_bridge = {
            let mut guard = self.compositor_session.borrow_mut();
            if guard.is_none() {
                if let Ok(session) = crate::compositor_bridge::CompositorLiveSession::new(
                    self.d3d_device.clone(),
                    self.d3d_context.clone(),
                    self.used_warp_fallback,
                    width.max(2),
                    height.max(2),
                ) {
                    *guard = Some(session);
                }
            }
            if let Some(session) = guard.as_mut() {
                let _ = session.resize(width.max(2), height.max(2));
                let _ = session.sync_document(&state.document, 60.0);
                session.seek(&state.document, state.timeline_sec);
                let vp = openscreen_core::surface::ViewportRect {
                    x: layout.viewport.x,
                    y: layout.viewport.y,
                    width: layout.viewport.width,
                    height: layout.viewport.height,
                    scale: 1.0,
                };
                session
                    .present_to_rtv(&state.document, 0.0, vp, rtv.clone(), None)
                    .is_ok()
            } else {
                false
            }
        };
        #[cfg(not(feature = "compositor-bridge"))]
        let composited_via_bridge = false;

        if !composited_via_bridge {
            let consts = PreviewConstants {
                viewport_norm: [
                    layout.viewport.x / width.max(1) as f32,
                    layout.viewport.y / height.max(1) as f32,
                    layout.viewport.width / width.max(1) as f32,
                    layout.viewport.height / height.max(1) as f32,
                ],
                zoom_params: [0.5, 0.5, 1.25, state.timeline_sec as f32],
                accent_color: tokens.brand.to_array(),
            };

            unsafe {
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.d3d_context.Map(&self.cbuffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
                std::ptr::copy_nonoverlapping(&consts, mapped.pData as *mut PreviewConstants, 1);
                self.d3d_context.Unmap(&self.cbuffer, 0);

                let vp = D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: width as f32,
                    Height: height as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                };
                self.d3d_context.RSSetViewports(Some(&[vp]));
                self.d3d_context.OMSetRenderTargets(Some(&[Some(rtv)]), None);
                self.d3d_context.IASetInputLayout(None);
                self.d3d_context
                    .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                self.d3d_context.VSSetShader(&self.vs, None);
                self.d3d_context.PSSetShader(&self.ps, None);
                self.d3d_context.PSSetConstantBuffers(0, Some(&[Some(self.cbuffer.clone())]));
                self.d3d_context.Draw(4, 0);
                self.d3d_context.OMSetRenderTargets(None, None);
            }
        }

        // Direct2D + DirectWrite overlay drawing onto the EXACT SAME GPU texture (`IDXGISurface`).
        let dxgi_surface: IDXGISurface = target_tex.cast()?;
        let bmp_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let d2d_target: ID2D1Bitmap1 =
            unsafe { self.d2d_context.CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&bmp_props)) }?;

        unsafe {
            self.d2d_context.SetTarget(&d2d_target);
            self.d2d_context.BeginDraw();

            let surface_brush = self.make_brush(tokens.surface)?;
            let surface1_brush = self.make_brush(tokens.surface_1)?;
            let surface2_brush = self.make_brush(tokens.surface_2)?;
            let border_brush = self.make_brush(tokens.border)?;
            let brand_brush = self.make_brush(tokens.brand)?;
            let zoom_brush = self.make_brush(tokens.zoom)?;
            let ann_brush = self.make_brush(tokens.annotation)?;
            let speed_brush = self.make_brush(tokens.speed)?;
            let danger_brush = self.make_brush(tokens.danger)?;
            let playhead_brush = self.make_brush(tokens.playhead)?;
            let fg_brush = self.make_brush(tokens.fg)?;

            // Chrome panels
            self.d2d_context.FillRectangle(&d2d_rect(layout.titlebar), &surface_brush);
            self.d2d_context.FillRectangle(&d2d_rect(layout.rail), &surface1_brush);
            self.d2d_context.FillRectangle(&d2d_rect(layout.inspector), &surface_brush);
            self.d2d_context.FillRectangle(&d2d_rect(layout.timeline_dock), &surface_brush);
            self.d2d_context
                .DrawRectangle(&d2d_rect(layout.timeline_dock), &border_brush, 1.0, None);

            // EditorTopBar buttons (Media / Edit / Rec, Theme, Locale, Settings, Export)
            for (rect, active) in [
                (layout.mode_media_btn, state.mode == EditorWorkspaceMode::Media),
                (layout.mode_edit_btn, state.mode == EditorWorkspaceMode::Edit),
                (layout.mode_rec_btn, state.mode == EditorWorkspaceMode::Rec),
                (layout.theme_btn, false),
                (layout.locale_btn, false),
                (layout.settings_btn, state.dialog == ActiveDialog::Settings),
                (layout.export_btn, state.dialog == ActiveDialog::Export),
            ] {
                self.d2d_context.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(rect),
                        radiusX: 6.0,
                        radiusY: 6.0,
                    },
                    if active { &brand_brush } else { &surface2_brush },
                );
            }

            // 6 FloatingInspector facets + TranscriptPane + ChatStripPanel containers
            for &(facet, rect) in &layout.inspector_facet_btns {
                self.d2d_context.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(rect),
                        radiusX: 4.0,
                        radiusY: 4.0,
                    },
                    if facet == state.facet { &brand_brush } else { &surface1_brush },
                );
            }
            self.d2d_context
                .FillRectangle(&d2d_rect(layout.transcript_rect), &surface1_brush);
            self.d2d_context
                .FillRectangle(&d2d_rect(layout.chat_rect), &surface1_brush);
            self.d2d_context.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_rect(layout.chat_send_btn),
                    radiusX: 5.0,
                    radiusY: 5.0,
                },
                &brand_brush,
            );

            // Transport buttons & scrub track
            self.d2d_context.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_rect(layout.transport_play_btn),
                    radiusX: 6.0,
                    radiusY: 6.0,
                },
                &brand_brush,
            );
            self.d2d_context.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_rect(layout.transport_mute_btn),
                    radiusX: 6.0,
                    radiusY: 6.0,
                },
                &surface1_brush,
            );
            self.d2d_context.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_rect(layout.scrub_track),
                    radiusX: 4.0,
                    radiusY: 4.0,
                },
                &surface1_brush,
            );

            // Multi-lane Timeline pills (`v4.css`: clip=brand, zoom=blue, trim=danger, annotation=amber, speed=orange)
            for pill in &layout.pills {
                let brush = match pill.kind {
                    TimelinePillKind::Clip => &brand_brush,
                    TimelinePillKind::Zoom => &zoom_brush,
                    TimelinePillKind::Trim => &danger_brush,
                    TimelinePillKind::Annotation => &ann_brush,
                    TimelinePillKind::Speed => &speed_brush,
                };
                self.d2d_context.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(pill.rect),
                        radiusX: 6.0,
                        radiusY: 6.0,
                    },
                    brush,
                );
            }

            // Playhead cursor (`#6c55ff`)
            self.d2d_context.DrawLine(
                D2D_POINT_2F {
                    x: layout.playhead_x,
                    y: layout.scrub_track.y - 4.0,
                },
                D2D_POINT_2F {
                    x: layout.playhead_x,
                    y: layout.timeline_dock.y + layout.timeline_dock.height - 8.0,
                },
                &playhead_brush,
                2.0,
                None,
            );

            // Title, TranscriptPane, and ChatStripPanel rendered via DirectWrite (`IDWriteTextLayout`)
            let text_layout = self.create_text_layout(
                &state.doc.project.title,
                &state.locale,
                14.0,
                layout.inspector.width - 24.0,
                28.0,
            )?;
            self.d2d_context.DrawTextLayout(
                D2D_POINT_2F {
                    x: layout.inspector.x + 12.0,
                    y: layout.inspector.y + 10.0,
                },
                &text_layout,
                &fg_brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );

            let transcript_preview = state
                .doc
                .transcript
                .as_ref()
                .map(|t| {
                    t.words
                        .iter()
                        .take(30)
                        .map(|w| w.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Transcript (DirectWrite RTL/LTR + IME ready)".into());
            let transcript_dw = self.create_text_layout(
                &transcript_preview,
                &state.locale,
                12.0,
                layout.transcript_rect.width - 12.0,
                layout.transcript_rect.height - 12.0,
            )?;
            self.d2d_context.DrawTextLayout(
                D2D_POINT_2F {
                    x: layout.transcript_rect.x + 6.0,
                    y: layout.transcript_rect.y + 6.0,
                },
                &transcript_dw,
                &fg_brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );

            let chat_body = format!(
                "{}\n> {}",
                state.chat_messages.last().map(String::as_str).unwrap_or(""),
                state.ime.display_text()
            );
            let chat_dw = self.create_text_layout(
                &chat_body,
                &state.locale,
                12.0,
                layout.chat_rect.width - 12.0,
                layout.chat_rect.height - 12.0,
            )?;
            self.d2d_context.DrawTextLayout(
                D2D_POINT_2F {
                    x: layout.chat_rect.x + 6.0,
                    y: layout.chat_rect.y + 6.0,
                },
                &chat_dw,
                &fg_brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );

            if let Some(dialog_rect) = layout.dialog_panel {
                self.d2d_context.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(dialog_rect),
                        radiusX: 10.0,
                        radiusY: 10.0,
                    },
                    &surface2_brush,
                );
                self.d2d_context
                    .DrawRectangle(&d2d_rect(dialog_rect), &border_brush, 1.5, None);
                let title = match state.dialog {
                    ActiveDialog::Export => format!("Export ({} / {} fps)", state.export_format, state.export_fps),
                    ActiveDialog::Settings => format!("Settings (tab: {:?}, safeStorage migration)", state.settings_tab),
                    ActiveDialog::None => String::new(),
                };
                let dlg_dw = self.create_text_layout(
                    &title,
                    &state.locale,
                    14.0,
                    dialog_rect.width - 24.0,
                    40.0,
                )?;
                self.d2d_context.DrawTextLayout(
                    D2D_POINT_2F {
                        x: dialog_rect.x + 12.0,
                        y: dialog_rect.y + 12.0,
                    },
                    &dlg_dw,
                    &fg_brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
            }

            self.d2d_context
                .EndDraw(None, None)
                .context("ID2D1DeviceContext::EndDraw failed")?;
            self.d2d_context.SetTarget(None);
        }

        Ok(layout)
    }

    pub fn create_text_layout(
        &self,
        text: &str,
        locale: &str,
        font_size: f32,
        max_w: f32,
        max_h: f32,
    ) -> Result<IDWriteTextLayout> {
        let wide_locale: Vec<u16> = locale.encode_utf16().chain(Some(0)).collect();
        let format: IDWriteTextFormat = unsafe {
            self.dwrite_factory.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font_size,
                PCWSTR(wide_locale.as_ptr()),
            )
        }?;

        let wide_text: Vec<u16> = text.encode_utf16().collect();
        let layout: IDWriteTextLayout = unsafe {
            self.dwrite_factory
                .CreateTextLayout(&wide_text, &format, max_w.max(1.0), max_h.max(1.0))
        }?;

        let rtl = is_rtl_locale(locale);
        unsafe {
            layout.SetReadingDirection(if rtl {
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            } else {
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            })?;
            layout.SetTextAlignment(if rtl {
                DWRITE_TEXT_ALIGNMENT_TRAILING
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            })?;
        }
        Ok(layout)
    }

    /// Measure and hit-test a transcript/chat string using `IDWriteTextLayout` (LTR & RTL).
    pub fn measure_and_hittest_text(
        &self,
        text: &str,
        locale: &str,
        probe_x: f32,
        probe_y: f32,
    ) -> Result<TextHitTestResult> {
        let layout = self.create_text_layout(text, locale, 14.0, 280.0, 200.0)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        let mut hit_metrics = DWRITE_HIT_TEST_METRICS::default();
        let mut is_trailing = BOOL(0);
        let mut is_inside = BOOL(0);

        unsafe {
            layout.GetMetrics(&mut metrics)?;
            layout.HitTestPoint(
                probe_x,
                probe_y,
                &mut is_trailing,
                &mut is_inside,
                &mut hit_metrics,
            )?;
        }

        Ok(TextHitTestResult {
            rtl: is_rtl_locale(locale),
            layout_width: metrics.width,
            layout_height: metrics.height,
            text_position: hit_metrics.textPosition,
            is_trailing_hit: is_trailing.as_bool(),
            is_inside: is_inside.as_bool(),
        })
    }

    /// Run an offscreen D3D11 + HLSL + Direct2D + DirectWrite visual & hit-test pass (no HWND needed).
    pub fn run_offscreen_smoke(&self, state: &EditorPilotState) -> Result<OffscreenRenderSummary> {
        let width = 1280u32;
        let height = 720u32;
        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe {
            self.d3d_device
                .CreateTexture2D(&tex_desc, None, Some(&mut tex))?;
        }
        let tex = tex.context("missing offscreen render texture")?;
        self.render_to_texture(&tex, width, height, state)?;

        let zero_copy_desc = OsGpuSurfaceDesc {
            backend: OsGpuBackend::D3D11,
            width,
            height,
            scale_factor: 1.0,
            native_handle: tex.as_raw(),
            device_handle: self.d3d_device.as_raw(),
        };
        let zero_copy_valid = validate_zero_copy_surface(&zero_copy_desc).is_ok();

        let ltr_hit_test = self.measure_and_hittest_text("Hello OpenScreen world", "en", 18.0, 8.0)?;
        let rtl_hit_test = self.measure_and_hittest_text("مرحبا بكم في أوبن سكرين", "ar", 260.0, 8.0)?;

        Ok(OffscreenRenderSummary {
            width,
            height,
            used_warp_fallback: self.used_warp_fallback,
            zero_copy_valid,
            rtl_hit_test,
            ltr_hit_test,
        })
    }

    fn make_brush(&self, c: RgbaColor) -> Result<ID2D1SolidColorBrush> {
        Ok(unsafe {
            self.d2d_context.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: c.r,
                    g: c.g,
                    b: c.b,
                    a: c.a,
                },
                None,
            )
        }?)
    }
}

fn d2d_rect(r: crate::ui_model::RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.width,
        bottom: r.y + r.height,
    }
}

fn compile_hlsl(entry_nul: &str, target_nul: &str) -> Result<ID3DBlob> {
    let mut code = None;
    let mut err = None;
    let hr = unsafe {
        D3DCompile(
            PILOT_PREVIEW_HLSL.as_ptr().cast(),
            PILOT_PREVIEW_HLSL.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry_nul.as_ptr()),
            PCSTR(target_nul.as_ptr()),
            0,
            0,
            &mut code,
            Some(&mut err),
        )
    };
    if let Err(e) = hr {
        let msg = err
            .map(|b| unsafe {
                std::str::from_utf8(std::slice::from_raw_parts(
                    b.GetBufferPointer() as *const u8,
                    b.GetBufferSize(),
                ))
                .unwrap_or("")
                .to_string()
            })
            .unwrap_or_default();
        anyhow::bail!("D3DCompile failed ({entry_nul}): {e} {msg}");
    }
    code.context("D3DCompile returned null code blob")
}
