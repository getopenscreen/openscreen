//! Real Windows GPU zero-copy pipeline:
//! Single shared `ID3D11Device` -> HLSL Studio backdrop shader -> `DirectComposition` +
//! `IDXGISwapChain1` -> `Direct2D` (`ID2D1DeviceContext`) -> `DirectWrite` (`IDWriteTextLayout`).

use anyhow::{Context, Result};
use windows::core::{w, Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{BOOL, HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    ID2D1LinearGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_COMBINE_MODE_EXCLUDE,
    D2D1_DASH_STYLE_DASH, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES1,
};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    ID3DBlob, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    ID3D11PixelShader, ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_MAP_WRITE_DISCARD, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_USAGE_STAGING,
    D3D11_VIEWPORT,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

use openscreen_core::audio_live::edited_timeline_duration_sec;
use openscreen_core::ffi_abi::{OsGpuBackend, OsGpuSurfaceDesc};
use openscreen_core::surface::validate_zero_copy_surface;

use crate::bitmap_cache::{
    draw_fitted_frame_bitmap, draw_rounded_cover_bitmap, resolve_public_dir, BitmapCache,
};
use crate::icons::{
    draw_icon_at, draw_icon_filled_at, round_stroke_style, IconPlacement,
};
use crate::lucide_data::VectorIcon;
use crate::theme::{is_rtl_locale, RgbaColor, ThemeMode};
use crate::ui_model::{
    clip_edit_badge_rect, compute_editor_layout, format_timecode, format_timecode_pair,
    hit_test_crop_handles, hit_test_edit_clip_trim, pill_resize_edge_hit,
    raw_timeline_duration_sec, webcam_crop_region_from_framing, ActiveDialog, ActiveDrag,
    AppMenuAction, CamBackgroundMode, CamLayoutPreset, CamMaskShape, ControlVisual,
    CropHandleKind, EditClipTrimHandle, EditorLayout, EditorPilotState, EditorWorkspaceMode,
    FrameStyleKind, HudPilotState, InputFocusTarget, InspectorFacet, PanelControlKind, PillEdge,
    RectF, ShadowLevelKind, TimelinePillKind, TimelineToolKind,
    ZoomTrailKind, BG_PRESETS,
};

/// Zero-copy HLSL canvas & Studio gradient backdrop shader compiled at runtime via `D3DCompile`.
const PILOT_PREVIEW_HLSL: &str = r#"
cbuffer PreviewParams : register(b0) {
    float4 viewportNorm; // (x, y, w, h) in [0, 1]
    float4 bgColor;      // app canvas color (--bg)
    float4 gradColorA;   // studio gradient primary
    float4 gradColorB;   // studio gradient secondary
    float4 animParams;   // (roundNorm, blurAmount, timeSec, aspect)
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

float sdRoundedBox(float2 p, float2 b, float r) {
    float2 q = abs(p) - b + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}

float4 PSMain(VSOut input) : SV_TARGET {
    // App window background with subtle top radial glow matching v4.css (--bg-grad)
    float glow = exp(-length((input.uv - float2(0.5, 0.0)) * float2(1.2, 2.2)) * 1.8);
    float3 canvas = bgColor.rgb + float3(0.03, 0.036, 0.052) * glow;

    if (viewportNorm.z <= 0.001 || viewportNorm.w <= 0.001) {
        return float4(canvas, 1.0);
    }

    float2 local = (input.uv - viewportNorm.xy) / viewportNorm.zw;
    if (local.x < 0.0 || local.x > 1.0 || local.y < 0.0 || local.y > 1.0) {
        return float4(canvas, 1.0);
    }

    // Clip to rounded studio frame (14px outer radius)
    float aspect = max(animParams.w, 0.25);
    float2 centered = (local - 0.5) * float2(aspect, 1.0);
    float dist = sdRoundedBox(centered, float2(aspect * 0.5, 0.5), 0.035);
    float mask = 1.0 - smoothstep(-0.004, 0.004, dist);

    // Smooth diagonal mesh gradient + organic aurora blend
    float wave = 0.08 * sin(local.x * 4.2 + local.y * 3.1 + animParams.z * 0.4);
    float diag = saturate(local.x * 0.55 + local.y * 0.45 + wave);
    float3 midAccent = lerp(gradColorA.rgb, gradColorB.rgb, diag);
    float3 warmHi = float3(0.95, 0.72, 0.36);
    float cornerGlow = saturate(1.0 - length(local - float2(0.18, 0.86)) * 1.45) * 0.28;
    float3 studio = lerp(midAccent, warmHi, cornerGlow);

    float3 outColor = lerp(canvas, studio, mask);
    return float4(outColor, 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct PreviewConstants {
    viewport_norm: [f32; 4],
    bg_color: [f32; 4],
    grad_a: [f32; 4],
    grad_b: [f32; 4],
    anim_params: [f32; 4],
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

#[derive(Clone, Copy)]
enum TextWrapMode {
    SingleLineCenter,
    WrapCenter,
    WrapTop,
}

#[derive(Clone, Copy)]
enum FontFamilyKind {
    Ui,
    Mono,
}

#[derive(Clone, Copy)]
enum TextAlignKind {
    Natural,
    Center,
    Trailing,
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
    stroke_style: Option<ID2D1StrokeStyle>,
    dashed_stroke_style: Option<ID2D1StrokeStyle>,
    bitmap_cache: std::cell::RefCell<BitmapCache>,
    public_dir: Option<std::path::PathBuf>,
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

impl DirectCompositionPresenter {
    /// Resize the composition swapchain cleanly (must release all D2D/RTV references first!).
    pub fn resize(&mut self, gpu: &ZeroCopyGpuPipeline, width: u32, height: u32) -> Result<()> {
        let new_w = width.max(2);
        let new_h = height.max(2);
        if new_w == self.width && new_h == self.height {
            return Ok(());
        }
        unsafe {
            gpu.d2d_context.SetTarget(None);
            gpu.d3d_context.OMSetRenderTargets(None, None);
            gpu.d3d_context.Flush();
            self.swap_chain
                .ResizeBuffers(2, new_w, new_h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))
                .context("IDXGISwapChain1::ResizeBuffers failed")?;
            gpu.dcomp_device.Commit()?;
        }
        self.width = new_w;
        self.height = new_h;
        Ok(())
    }
}

impl ZeroCopyGpuPipeline {
    pub fn new() -> Result<Self> {
        let mut device = None;
        let mut context = None;
        let mut used_warp_fallback = false;
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];

        let hw_res = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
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
        if let Ok(mt) = d3d_context.cast::<ID3D11Multithread>() {
            unsafe {
                let _ = mt.SetMultithreadProtected(true);
            }
        }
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

        let stroke_style = round_stroke_style(&d2d_factory);
        let dashed_props = D2D1_STROKE_STYLE_PROPERTIES1 {
            dashStyle: D2D1_DASH_STYLE_DASH,
            ..Default::default()
        };
        let dashed_stroke_style = unsafe { d2d_factory.CreateStrokeStyle(&dashed_props, None) }
            .ok()
            .map(Into::into);
        let public_dir = resolve_public_dir(None);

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
            stroke_style,
            dashed_stroke_style,
            bitmap_cache: std::cell::RefCell::new(BitmapCache::default()),
            public_dir,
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
            Width: width.max(2),
            Height: height.max(2),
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
        let swap_chain =
            unsafe { factory.CreateSwapChainForComposition(&self.d3d_device, &desc, None) }?;
        let target = unsafe { self.dcomp_device.CreateTargetForHwnd(hwnd, true) }?;
        let visual = unsafe { self.dcomp_device.CreateVisual() }?;
        unsafe {
            visual.SetContent(&swap_chain)?;
            target.SetRoot(&visual)?;
            self.dcomp_device.Commit()?;
        }

        let gpu_desc = OsGpuSurfaceDesc {
            backend: OsGpuBackend::D3D11,
            width: width.max(2),
            height: height.max(2),
            scale_factor: 1.0,
            native_handle: swap_chain.as_raw(),
            device_handle: self.d3d_device.as_raw(),
        };
        validate_zero_copy_surface(&gpu_desc).map_err(anyhow::Error::msg)?;

        Ok(DirectCompositionPresenter {
            target,
            visual,
            swap_chain,
            width: width.max(2),
            height: height.max(2),
        })
    }

    /// Render one editor frame directly into `presenter`'s DXGI swapchain and `Present(1, 0)`.
    pub fn render_to_presenter(
        &self,
        presenter: &DirectCompositionPresenter,
        state: &EditorPilotState,
        dpi: f32,
    ) -> Result<EditorLayout> {
        let backbuffer: ID3D11Texture2D = unsafe { presenter.swap_chain.GetBuffer(0) }?;
        let layout =
            self.render_to_texture(&backbuffer, presenter.width, presenter.height, dpi, state)?;
        unsafe {
            presenter.swap_chain.Present(1, DXGI_PRESENT(0)).ok()?;
            self.dcomp_device.Commit()?;
        }
        Ok(layout)
    }

    /// Render the full 3D HLSL preview + Direct2D chrome + DirectWrite text onto any D3D11 BGRA texture.
    pub fn render_to_texture(
        &self,
        target_tex: &ID3D11Texture2D,
        width_px: u32,
        height_px: u32,
        dpi: f32,
        state: &EditorPilotState,
    ) -> Result<EditorLayout> {
        let scale = (dpi / 96.0).max(1.0);
        let logical_w = width_px.max(2) as f32 / scale;
        let logical_h = height_px.max(2) as f32 / scale;
        let layout = compute_editor_layout(state, logical_w, logical_h);
        let tokens = state.tokens();

        let mut rtv = None;
        unsafe {
            self.d3d_device
                .CreateRenderTargetView(target_tex, None, Some(&mut rtv))?;
        }
        let rtv = rtv.context("missing RTV")?;

        #[cfg(feature = "compositor-bridge")]
        let composited_via_bridge = if state.mode == EditorWorkspaceMode::Edit
            && !state.doc.timeline.clips.is_empty()
        {
            let vp_w = (layout.viewport.width * scale).round().max(2.0) as u32;
            let vp_h = (layout.viewport.height * scale).round().max(2.0) as u32;
            let mut guard = self.compositor_session.borrow_mut();
            if guard.is_none() {
                if let Ok(session) = crate::compositor_bridge::CompositorLiveSession::new(
                    self.d3d_device.clone(),
                    self.d3d_context.clone(),
                    self.used_warp_fallback,
                    vp_w,
                    vp_h,
                ) {
                    *guard = Some(session);
                }
            }
            if let Some(session) = guard.as_mut() {
                if let Err(err) = session.resize(vp_w, vp_h) {
                    eprintln!("[compositor-bridge] resize({vp_w}x{vp_h}) failed: {err:#}");
                }
                if state.scene_dirty || !session.is_scene_synced() {
                    if let Err(err) = session.sync_document(&state.doc, 60.0) {
                        eprintln!("[compositor-bridge] sync_document failed: {err:#}");
                    }
                }
                if !state.playing
                    && state.wallpaper_motion != crate::ui_model::WallpaperMotionKind::None
                {
                    session.set_anim_time_override(Some(state.wallpaper_anim_sec));
                } else {
                    session.set_anim_time_override(None);
                }
                session.seek(&state.doc, state.timeline_sec);
                let vp = openscreen_core::surface::ViewportRect {
                    x: layout.viewport.x * scale,
                    y: layout.viewport.y * scale,
                    width: layout.viewport.width * scale,
                    height: layout.viewport.height * scale,
                    scale,
                };
                // Clear full target background first so outer chrome margins match theme.bg
                unsafe {
                    let c = tokens.bg.to_array();
                    self.d3d_context.ClearRenderTargetView(&rtv, &c);
                }
                let ok = match session.present_to_rtv(&state.doc, 0.0, vp, rtv.clone(), None) {
                    Ok(_) => session.has_composed_frame(),
                    Err(err) => {
                        eprintln!("[compositor-bridge] present_to_rtv failed: {err:#}");
                        false
                    }
                };
                unsafe {
                    self.d3d_context.OMSetRenderTargets(None, None);
                }
                ok
            } else {
                false
            }
        } else {
            false
        };
        #[cfg(not(feature = "compositor-bridge"))]
        let composited_via_bridge = false;

        if !composited_via_bridge {
            let (def_a, def_b, _) = BG_PRESETS[state.bg_preset_idx % BG_PRESETS.len()];
            let (grad_a, grad_b) = parse_wallpaper_gradient_colors(&state.wallpaper_value)
                .unwrap_or_else(|| {
                    (
                        RgbaColor::from_hex(def_a, 1.0).to_array(),
                        RgbaColor::from_hex(def_b, 1.0).to_array(),
                    )
                });
            let vp_norm = if state.mode == EditorWorkspaceMode::Edit {
                [
                    layout.viewport.x / logical_w.max(1.0),
                    layout.viewport.y / logical_h.max(1.0),
                    layout.viewport.width / logical_w.max(1.0),
                    layout.viewport.height / logical_h.max(1.0),
                ]
            } else {
                [0.0, 0.0, 0.0, 0.0]
            };
            let consts = PreviewConstants {
                viewport_norm: vp_norm,
                bg_color: tokens.bg.to_array(),
                grad_a,
                grad_b,
                anim_params: [
                    state.roundness_px / 32.0,
                    state.bg_blur_pct / 100.0,
                    state.timeline_sec as f32,
                    layout.viewport.width / layout.viewport.height.max(1.0),
                ],
            };

            unsafe {
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.d3d_context
                    .Map(&self.cbuffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
                std::ptr::copy_nonoverlapping(&consts, mapped.pData as *mut PreviewConstants, 1);
                self.d3d_context.Unmap(&self.cbuffer, 0);

                let vp = D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: width_px as f32,
                    Height: height_px as f32,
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
                self.d3d_context
                    .PSSetConstantBuffers(0, Some(&[Some(self.cbuffer.clone())]));
                self.d3d_context.Draw(4, 0);
                self.d3d_context.OMSetRenderTargets(None, None);
            }
        }

        // Direct2D + DirectWrite overlay drawing onto the EXACT SAME GPU texture (`IDXGISurface`)
        // using logical DIP coordinates with the live monitor DPI applied.
        let dxgi_surface: IDXGISurface = target_tex.cast()?;
        let bmp_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: dpi,
            dpiY: dpi,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let d2d_target: ID2D1Bitmap1 = unsafe {
            self.d2d_context
                .CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&bmp_props))
        }?;

        unsafe {
            self.d2d_context.SetDpi(dpi, dpi);
            self.d2d_context.SetTarget(&d2d_target);
            self.d2d_context.BeginDraw();

            self.draw_editor_scene(state, &layout, composited_via_bridge)?;

            self.d2d_context
                .EndDraw(None, None)
                .context("ID2D1DeviceContext::EndDraw failed")?;
            self.d2d_context.SetTarget(None);
        }

        Ok(layout)
    }

    unsafe fn draw_editor_scene(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
        has_live_video_frame: bool,
    ) -> Result<()> {
        let tokens = state.tokens();
        let hover = state.hover_point;
        let is_hov = |r: RectF| hover.is_some_and(|(hx, hy)| r.contains(hx, hy));

        let surface_b = self.make_brush(tokens.surface)?;
        let surface1_b = self.make_brush(tokens.surface_1)?;
        let surface2_b = self.make_brush(tokens.surface_2)?;
        let surface3_b = self.make_brush(tokens.surface_3)?;
        let border_b = self.make_brush(tokens.border)?;
        let border_hi_b = self.make_brush(tokens.border_hi)?;
        let brand_b = self.make_brush(tokens.brand)?;
        let accent_soft_b = self.make_brush(tokens.accent_soft)?;
        let accent_border_b = self.make_brush(tokens.accent_border)?;
        let fg_b = self.make_brush(tokens.fg)?;
        let fg_emp_b = self.make_brush(tokens.fg_emphasis)?;
        let muted_b = self.make_brush(tokens.muted)?;
        let accent_on_b = self.make_brush(tokens.accent_on)?;
        let playhead_b = self.make_brush(tokens.playhead)?;
        let zoom_b = self.make_brush(tokens.zoom)?;
        let ann_b = self.make_brush(tokens.annotation)?;
        let speed_b = self.make_brush(tokens.speed)?;
        let danger_b = self.make_brush(tokens.danger)?;
        let warn_b = self.make_brush(tokens.warn)?;

        // ── 1. Center Stage Content (Edit / Media / Rec) ────────────────────
        match state.mode {
            EditorWorkspaceMode::Edit => {
                if has_live_video_frame {
                    // Clip outer preview viewport corners to 10px rounded frame matching Electron Preview.tsx
                    let vp_r = RectF {
                        x: layout.viewport.x,
                        y: layout.viewport.y,
                        width: layout.viewport.width,
                        height: layout.viewport.height,
                    };
                    if let (Ok(outer), Ok(rounded), Ok(mask)) = (
                        self.d2d_factory.CreateRectangleGeometry(&d2d_rect(vp_r)),
                        self.d2d_factory.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                            rect: d2d_rect(vp_r),
                            radiusX: 10.0,
                            radiusY: 10.0,
                        }),
                        self.d2d_factory.CreatePathGeometry(),
                    ) {
                        if let Ok(sink) = mask.Open() {
                            let _ = outer.CombineWithGeometry(
                                &rounded,
                                D2D1_COMBINE_MODE_EXCLUDE,
                                None,
                                0.25,
                                &sink,
                            );
                            let _ = sink.Close();
                            let bg_b = self.make_brush(tokens.bg)?;
                            self.d2d_context.FillGeometry(&mask, &bg_b, None);
                        }
                    }
                } else {
                    self.draw_studio_preview_card(state, layout)?;
                }
                if let Some(zf) = layout.zoom_focus_box_rect {
                    let z_fill = self.make_brush(tokens.brand.with_alpha(0.09))?;
                    self.fill_round(zf, 6.0, &z_fill);
                    self.stroke_round(zf, 6.0, &brand_b, 1.5);
                    let arm = 10.0_f32.min(zf.width * 0.25).min(zf.height * 0.25);
                    for (cx, cy, sx, sy) in [
                        (zf.x, zf.y, 1.0_f32, 1.0_f32),
                        (zf.x + zf.width, zf.y, -1.0, 1.0),
                        (zf.x, zf.y + zf.height, 1.0, -1.0),
                        (zf.x + zf.width, zf.y + zf.height, -1.0, -1.0),
                    ] {
                        self.d2d_context.DrawLine(
                            D2D_POINT_2F { x: cx, y: cy },
                            D2D_POINT_2F { x: cx + sx * arm, y: cy },
                            &brand_b,
                            2.4,
                            None,
                        );
                        self.d2d_context.DrawLine(
                            D2D_POINT_2F { x: cx, y: cy },
                            D2D_POINT_2F { x: cx, y: cy + sy * arm },
                            &brand_b,
                            2.4,
                            None,
                        );
                    }
                    let mid_x = zf.x + zf.width * 0.5;
                    let mid_y = zf.y + zf.height * 0.5;
                    self.d2d_context.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: mid_x, y: mid_y },
                            radiusX: 7.0,
                            radiusY: 7.0,
                        },
                        &brand_b,
                        1.5,
                        None,
                    );
                    self.d2d_context.DrawLine(
                        D2D_POINT_2F { x: mid_x - 11.0, y: mid_y },
                        D2D_POINT_2F { x: mid_x + 11.0, y: mid_y },
                        &brand_b,
                        1.2,
                        None,
                    );
                    self.d2d_context.DrawLine(
                        D2D_POINT_2F { x: mid_x, y: mid_y - 11.0 },
                        D2D_POINT_2F { x: mid_x, y: mid_y + 11.0 },
                        &brand_b,
                        1.2,
                        None,
                    );
                }
            }
            EditorWorkspaceMode::Media => {
                self.draw_media_stage(state, layout)?;
            }
            EditorWorkspaceMode::Rec => {
                self.draw_rec_stage(state, layout)?;
            }
        }

        // ── 2. TopBar (`48px`) ──────────────────────────────────────────────
        self.d2d_context.FillRectangle(&d2d_rect(layout.topbar), &surface_b);
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: 0.0, y: layout.topbar.height },
            D2D_POINT_2F { x: layout.width, y: layout.topbar.height },
            &border_b,
            1.0,
            None,
        );

        // Chat toggle icon button (Edit mode only, matching EditorTopBar.tsx)
        if layout.chat_toggle_btn.width > 0.0 {
            if state.chat_open {
                self.fill_round(layout.chat_toggle_btn, 8.0, &accent_soft_b);
                self.stroke_round(layout.chat_toggle_btn, 8.0, &accent_border_b, 1.0);
            } else if is_hov(layout.chat_toggle_btn) {
                self.fill_round(layout.chat_toggle_btn, 8.0, &surface2_b);
            }
            self.draw_vec_icon(
                VectorIcon::PanelLeft,
                layout.chat_toggle_btn.x + layout.chat_toggle_btn.width * 0.5,
                layout.chat_toggle_btn.y + layout.chat_toggle_btn.height * 0.5,
                16.5,
                if state.chat_open { tokens.brand } else { tokens.muted },
            );
            let sep_x = if layout.rtl {
                layout.chat_toggle_btn.x - 4.0
            } else {
                layout.chat_toggle_btn.x + layout.chat_toggle_btn.width + 4.0
            };
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: sep_x, y: 15.0 },
                D2D_POINT_2F { x: sep_x, y: 33.0 },
                &border_b,
                1.0,
                None,
            );
        }

        // Brand button (Real embedded `openscreen-mark.png` + "OpenScreen" + ChevronDown)
        if state.app_menu_open || is_hov(layout.brand_menu_btn) {
            self.fill_round(layout.brand_menu_btn, 8.0, &surface1_b);
        }
        {
            let mut cache = self.bitmap_cache.borrow_mut();
            if let Some(logo_bmp) = cache.get_brand_logo(&self.d2d_context) {
                let logo_x = if layout.rtl {
                    layout.brand_menu_btn.x + layout.brand_menu_btn.width - 25.0
                } else {
                    layout.brand_menu_btn.x + 5.0
                };
                draw_rounded_cover_bitmap(
                    &self.d2d_context,
                    logo_bmp,
                    RectF {
                        x: logo_x,
                        y: layout.brand_menu_btn.y + 5.0,
                        width: 20.0,
                        height: 20.0,
                    },
                    4.0,
                );
            }
        }
        self.draw_text(
            "OpenScreen",
            RectF {
                x: layout.brand_menu_btn.x + if layout.rtl { 16.0 } else { 30.0 },
                y: layout.brand_menu_btn.y,
                width: layout.brand_menu_btn.width - 46.0,
                height: layout.brand_menu_btn.height,
            },
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            tokens.fg_emphasis,
            &state.locale,
        )?;
        self.draw_vec_icon(
            VectorIcon::ChevronDown,
            if layout.rtl {
                layout.brand_menu_btn.x + 12.0
            } else {
                layout.brand_menu_btn.x + layout.brand_menu_btn.width - 11.0
            },
            layout.brand_menu_btn.y + layout.brand_menu_btn.height * 0.5,
            13.0,
            tokens.muted,
        );
        let brand_sep_x = if layout.rtl {
            layout.brand_menu_btn.x - 4.0
        } else {
            layout.brand_menu_btn.x + layout.brand_menu_btn.width + 4.0
        };
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: brand_sep_x, y: 15.0 },
            D2D_POINT_2F { x: brand_sep_x, y: 33.0 },
            &border_b,
            1.0,
            None,
        );

        // Project Title + Save Status Dot (highlights ring when editing title)
        if state.focused_input == Some(InputFocusTarget::ProjectTitle) {
            self.fill_round(layout.project_badge_rect, 7.0, &surface1_b);
            self.stroke_round(layout.project_badge_rect, 7.0, &brand_b, 1.0);
        }
        self.draw_text(
            &state.doc.project.title,
            RectF {
                x: if layout.rtl {
                    layout.project_badge_rect.x + 14.0
                } else {
                    layout.project_badge_rect.x + 4.0
                },
                y: layout.project_badge_rect.y,
                width: layout.project_badge_rect.width - 18.0,
                height: layout.project_badge_rect.height,
            },
            12.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            tokens.fg_2,
            &state.locale,
        )?;
        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: if layout.rtl {
                        layout.project_badge_rect.x + 6.0
                    } else {
                        layout.project_badge_rect.x + layout.project_badge_rect.width - 6.0
                    },
                    y: layout.project_badge_rect.y + layout.project_badge_rect.height * 0.5,
                },
                radiusX: 3.5,
                radiusY: 3.5,
            },
            if state.dirty { &warn_b } else { &brand_b },
        );

        // Centered Mode Switcher (`Media | Edit | Rec`) matching v4.css (.modeSwitch)
        self.fill_round(layout.mode_switch_bg, 11.0, &surface1_b);
        self.stroke_round(layout.mode_switch_bg, 11.0, &border_b, 1.0);
        for (rect, active, label) in [
            (
                layout.mode_media_btn,
                state.mode == EditorWorkspaceMode::Media,
                state.tr("editor.topbar.modes.media", "Media"),
            ),
            (
                layout.mode_edit_btn,
                state.mode == EditorWorkspaceMode::Edit,
                state.tr("editor.topbar.modes.edit", "Edit"),
            ),
            (
                layout.mode_rec_btn,
                state.mode == EditorWorkspaceMode::Rec,
                state.tr("editor.topbar.modes.rec", "Record"),
            ),
        ] {
            if active {
                self.fill_round(rect, 8.0, &surface3_b);
                self.stroke_round(rect, 8.0, &border_hi_b, 1.0);
            } else if is_hov(rect) {
                self.fill_round(rect, 8.0, &surface2_b);
            }
            self.draw_text(
                label,
                rect,
                12.5,
                if active {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_MEDIUM
                },
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                if active { tokens.fg_emphasis } else { tokens.muted },
                &state.locale,
            )?;
        }

        // Right cluster matching Electron EditorTopBar.tsx: Undo, Redo, SwatchBook Presets, Export
        for (btn, icon, enabled) in [
            (layout.undo_btn, VectorIcon::Undo2, true),
            (layout.redo_btn, VectorIcon::Redo2, true),
        ] {
            if is_hov(btn) && enabled {
                self.fill_round(btn, 8.0, &surface2_b);
            }
            self.draw_vec_icon(
                icon,
                btn.x + btn.width * 0.5,
                btn.y + btn.height * 0.5,
                15.5,
                if enabled { tokens.fg_2 } else { tokens.muted },
            );
        }

        // Presets button with real SwatchBook Lucide icon (RTL-aware)
        if is_hov(layout.presets_btn) {
            self.fill_round(layout.presets_btn, 8.0, &surface2_b);
        }
        let presets_icon_x = if layout.rtl {
            layout.presets_btn.x + layout.presets_btn.width - 14.0
        } else {
            layout.presets_btn.x + 14.0
        };
        let presets_text_x = if layout.rtl {
            layout.presets_btn.x + 4.0
        } else {
            layout.presets_btn.x + 25.0
        };
        self.draw_vec_icon(
            VectorIcon::SwatchBook,
            presets_icon_x,
            layout.presets_btn.y + layout.presets_btn.height * 0.5,
            14.5,
            tokens.fg_2,
        );
        self.draw_text(
            state.tr("settings.stylePresets.button", "Presets"),
            RectF {
                x: presets_text_x,
                y: layout.presets_btn.y,
                width: layout.presets_btn.width - 28.0,
                height: layout.presets_btn.height,
            },
            12.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            tokens.fg_2,
            &state.locale,
        )?;

        // Export CTA button (`#10b981` fill + `#0a0d12` ink + Download icon)
        let export_hover = is_hov(layout.export_btn);
        let export_fill = if export_hover {
            self.make_brush(tokens.brand_lo)?
        } else {
            self.make_brush(tokens.brand)?
        };
        self.fill_round(layout.export_btn, 9.0, &export_fill);
        self.draw_vec_icon(
            VectorIcon::Download,
            if layout.rtl {
                layout.export_btn.x + layout.export_btn.width - 16.0
            } else {
                layout.export_btn.x + 16.0
            },
            layout.export_btn.y + layout.export_btn.height * 0.5,
            14.0,
            tokens.accent_on,
        );
        self.draw_text(
            state.tr("editor.topbar.export", "Export"),
            RectF {
                x: if layout.rtl {
                    layout.export_btn.x + 4.0
                } else {
                    layout.export_btn.x + 26.0
                },
                y: layout.export_btn.y,
                width: layout.export_btn.width - 30.0,
                height: layout.export_btn.height,
            },
            12.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            tokens.accent_on,
            &state.locale,
        )?;

        // Native frameless Win32 caption buttons (Minimize / Maximize-Restore / Close)
        let cap_stroke_b = self.make_brush(tokens.fg_2)?;
        let cap_close_hover_b = self.make_brush(RgbaColor::from_hex(0xEF4444, 1.0))?;
        let cap_white_b = self.make_brush(RgbaColor::from_hex(0xFFFFFF, 1.0))?;

        // Minimize (—)
        if is_hov(layout.win_min_btn) {
            self.d2d_context
                .FillRectangle(&d2d_rect(layout.win_min_btn), &surface2_b);
        }
        let min_cx = layout.win_min_btn.x + layout.win_min_btn.width * 0.5;
        let min_cy = layout.win_min_btn.y + layout.win_min_btn.height * 0.5;
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: min_cx - 5.0, y: min_cy },
            D2D_POINT_2F { x: min_cx + 5.0, y: min_cy },
            &cap_stroke_b,
            1.15,
            None,
        );

        // Maximize / Restore (□ / ❐)
        if is_hov(layout.win_max_btn) {
            self.d2d_context
                .FillRectangle(&d2d_rect(layout.win_max_btn), &surface2_b);
        }
        let max_cx = layout.win_max_btn.x + layout.win_max_btn.width * 0.5;
        let max_cy = layout.win_max_btn.y + layout.win_max_btn.height * 0.5;
        if state.window_maximized {
            let front = RectF {
                x: max_cx - 5.0,
                y: max_cy - 3.0,
                width: 8.0,
                height: 8.0,
            };
            self.d2d_context.DrawRectangle(&d2d_rect(front), &cap_stroke_b, 1.15, None);
            let bx0 = max_cx - 2.5;
            let by0 = max_cy - 5.0;
            let bx1 = max_cx + 5.0;
            let by1 = max_cy + 2.5;
            self.d2d_context.DrawLine(D2D_POINT_2F { x: bx0, y: max_cy - 3.0 }, D2D_POINT_2F { x: bx0, y: by0 }, &cap_stroke_b, 1.15, None);
            self.d2d_context.DrawLine(D2D_POINT_2F { x: bx0, y: by0 }, D2D_POINT_2F { x: bx1, y: by0 }, &cap_stroke_b, 1.15, None);
            self.d2d_context.DrawLine(D2D_POINT_2F { x: bx1, y: by0 }, D2D_POINT_2F { x: bx1, y: by1 }, &cap_stroke_b, 1.15, None);
            self.d2d_context.DrawLine(D2D_POINT_2F { x: max_cx + 3.0, y: by1 }, D2D_POINT_2F { x: bx1, y: by1 }, &cap_stroke_b, 1.15, None);
        } else {
            self.d2d_context.DrawRectangle(
                &d2d_rect(RectF {
                    x: max_cx - 4.5,
                    y: max_cy - 4.5,
                    width: 9.0,
                    height: 9.0,
                }),
                &cap_stroke_b,
                1.15,
                None,
            );
        }

        // Close (×) with Windows 11 red hover fill
        let close_hov = is_hov(layout.win_close_btn);
        if close_hov {
            self.d2d_context
                .FillRectangle(&d2d_rect(layout.win_close_btn), &cap_close_hover_b);
        }
        let close_b = if close_hov { &cap_white_b } else { &cap_stroke_b };
        let cl_cx = layout.win_close_btn.x + layout.win_close_btn.width * 0.5;
        let cl_cy = layout.win_close_btn.y + layout.win_close_btn.height * 0.5;
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: cl_cx - 4.5, y: cl_cy - 4.5 },
            D2D_POINT_2F { x: cl_cx + 4.5, y: cl_cy + 4.5 },
            close_b,
            1.2,
            None,
        );
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: cl_cx + 4.5, y: cl_cy - 4.5 },
            D2D_POINT_2F { x: cl_cx - 4.5, y: cl_cy + 4.5 },
            close_b,
            1.2,
            None,
        );

        // ── 3. Collapsible Left ChatStripPanel ─────────────────────────────
        if let Some(chat_box) = layout.chat_panel {
            self.draw_chat_panel(state, layout, chat_box)?;
        }

        // ── 4. Right FloatingInspector & 48px Vertical Icon Rail ───────────
        if state.mode == EditorWorkspaceMode::Edit {
            self.draw_floating_inspector(state, layout)?;
        }

        // ── 5. Bottom V4Timeline Dock (Edit & Media modes) ─────────────────
        if layout.timeline_dock.height > 10.0 {
            self.draw_timeline_dock(state, layout)?;
        }

        // ── 6. Floating AppMenu & Modals ───────────────────────────────────
        if let Some(menu_rect) = layout.app_menu_panel {
            self.fill_round(menu_rect, 11.0, &surface_b);
            self.stroke_round(menu_rect, 11.0, &border_hi_b, 1.0);
            for (act, lbl, r, sep_after) in &layout.app_menu_items {
                if is_hov(*r) {
                    self.fill_round(*r, 7.0, &surface2_b);
                }
                let item_icon = match act {
                    AppMenuAction::NewProject => VectorIcon::FolderPlus,
                    AppMenuAction::OpenProject => VectorIcon::FolderOpen,
                    AppMenuAction::ManageRecordings => VectorIcon::HardDrive,
                    AppMenuAction::SaveProject => VectorIcon::Save,
                    AppMenuAction::OpenShortcuts => VectorIcon::Keyboard,
                    AppMenuAction::OpenSettings => VectorIcon::Sparkles,
                    AppMenuAction::ToggleNotes => VectorIcon::FileText,
                    AppMenuAction::ToggleTheme => {
                        if state.theme == ThemeMode::Dark {
                            VectorIcon::Sun
                        } else {
                            VectorIcon::Moon
                        }
                    }
                    AppMenuAction::CycleLocale => VectorIcon::Languages,
                    AppMenuAction::ShowAbout => VectorIcon::Info,
                    AppMenuAction::SaveDiagnostics => VectorIcon::LifeBuoy,
                    AppMenuAction::StarOnGithub => VectorIcon::Star,
                    AppMenuAction::OpenExport => VectorIcon::Download,
                    AppMenuAction::CloseMenu => VectorIcon::Close,
                };
                self.draw_vec_icon(
                    item_icon,
                    if layout.rtl {
                        r.x + r.width - 14.0
                    } else {
                        r.x + 14.0
                    },
                    r.y + r.height * 0.5,
                    14.5,
                    tokens.muted,
                );
                self.draw_text(
                    lbl,
                    RectF {
                        x: r.x + if layout.rtl { 8.0 } else { 30.0 },
                        y: r.y,
                        width: r.width - 38.0,
                        height: r.height,
                    },
                    12.5,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.fg,
                    &state.locale,
                )?;
                if *sep_after {
                    let sy = r.y + r.height + 5.0;
                    self.d2d_context.DrawLine(
                        D2D_POINT_2F { x: menu_rect.x + 10.0, y: sy },
                        D2D_POINT_2F { x: menu_rect.x + menu_rect.width - 10.0, y: sy },
                        &border_b,
                        1.0,
                        None,
                    );
                }
            }
        }

        if let Some(pm_rect) = layout.presets_menu_panel {
            self.fill_round(pm_rect, 11.0, &surface_b);
            self.stroke_round(pm_rect, 11.0, &border_hi_b, 1.0);
            self.draw_text(
                state.tr("settings.stylePresets.title", "Style presets"),
                RectF {
                    x: pm_rect.x + 14.0,
                    y: pm_rect.y + 8.0,
                    width: pm_rect.width - 28.0,
                    height: 18.0,
                },
                12.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            self.draw_panel_controls(state, &layout.presets_controls)?;
        }

        if let Some(dialog_rect) = layout.dialog_panel {
            // Backdrop dim
            let dim_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.56))?;
            self.d2d_context.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: layout.width,
                    bottom: layout.height,
                },
                &dim_b,
            );
            self.fill_round(dialog_rect, 14.0, &surface_b);
            self.stroke_round(dialog_rect, 14.0, &border_hi_b, 1.25);

            let dlg_title = match state.dialog {
                ActiveDialog::Export => {
                    if state.export_format == "gif" {
                        state.tr("settings.export.gifButton", "Export GIF")
                    } else {
                        state.tr("settings.export.videoButton", "Export Video")
                    }
                }
                ActiveDialog::Settings => state.tr("editor.providerSettings.title", "Settings"),
                ActiveDialog::EditClip => {
                    state.tr_bi("editor.editClipDialog.title", "Edit clip", "Éditer le clip")
                }
                ActiveDialog::ManageRecordings => {
                    state.tr("editor.recordingsDialog.title", "Manage recordings")
                }
                ActiveDialog::Shortcuts => state.tr("common.actions.shortcuts", "Keyboard Shortcuts"),
                ActiveDialog::About => state.tr("common.actions.about", "About OpenScreen"),
                ActiveDialog::None => "",
            };
            self.draw_text(
                dlg_title,
                RectF {
                    x: dialog_rect.x + 22.0,
                    y: dialog_rect.y + 14.0,
                    width: dialog_rect.width - 44.0,
                    height: 28.0,
                },
                15.0,
                DWRITE_FONT_WEIGHT_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            if state.dialog == ActiveDialog::EditClip {
                self.draw_edit_clip_canvas(state, layout)?;
            }
            self.draw_panel_controls(state, &layout.dialog_controls)?;
        }

        let _ = (&muted_b, &fg_b, &fg_emp_b, &accent_on_b, &playhead_b, &zoom_b, &ann_b, &speed_b, &danger_b);
        Ok(())
    }

    unsafe fn draw_studio_preview_card(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
    ) -> Result<()> {
        let tokens = state.tokens();
        let vp = layout.viewport;
        let vp_r = RectF {
            x: vp.x,
            y: vp.y,
            width: vp.width,
            height: vp.height,
        };

        // Always render the user's selected wallpaper (Image, Gradient, or Solid Color) even when no video is active.
        let wp_trimmed = state.wallpaper_value.trim();
        if let Some((col_a, col_b)) = parse_wallpaper_gradient_colors(wp_trimmed) {
            if wp_trimmed.starts_with('#') {
                let b = self.make_brush(RgbaColor {
                    r: col_a[0],
                    g: col_a[1],
                    b: col_a[2],
                    a: 1.0,
                })?;
                self.fill_round(vp_r, 10.0, &b);
            } else if let Some(lg_brush) = self.make_linear_gradient_brush(
                D2D_POINT_2F { x: vp_r.x, y: vp_r.y },
                D2D_POINT_2F {
                    x: vp_r.x + vp_r.width,
                    y: vp_r.y + vp_r.height,
                },
                RgbaColor {
                    r: col_a[0],
                    g: col_a[1],
                    b: col_a[2],
                    a: 1.0,
                },
                RgbaColor {
                    r: col_b[0],
                    g: col_b[1],
                    b: col_b[2],
                    a: 1.0,
                },
            ) {
                self.d2d_context.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(vp_r),
                        radiusX: 10.0,
                        radiusY: 10.0,
                    },
                    &lg_brush,
                );
            }
        } else if !wp_trimmed.is_empty() {
            let resolved = crate::settings_store::resolve_bundled_asset_path(wp_trimmed);
            let mut cache = self.bitmap_cache.borrow_mut();
            if let Some(bmp) =
                cache.get_file_bitmap(&self.d2d_context, std::path::Path::new(&resolved))
            {
                draw_rounded_cover_bitmap(&self.d2d_context, bmp, vp_r, 10.0);
            }
        }
        if state.bg_blur_pct > 1.0 {
            let wash = self.make_brush(
                tokens
                    .surface
                    .with_alpha((state.bg_blur_pct / 100.0 * 0.45).clamp(0.05, 0.5)),
            )?;
            self.fill_round(vp_r, 10.0, &wash);
        }

        let pad_frac = (state.padding_pct / 100.0).clamp(0.02, 0.24);
        let pad_x = vp.width * pad_frac;
        let pad_y = vp.height * pad_frac;

        // Active zoom factor smoothly interpolated from `doc.zoom_ranges` at `timeline_sec`
        let active_zoom = state.doc.zoom_ranges.iter().find(|z| {
            let t_ms = state.timeline_sec * 1000.0;
            t_ms >= z.start_ms && t_ms <= z.end_ms
        });
        let zoom_scale = active_zoom
            .map(|z| z.custom_scale.unwrap_or(1.0 + (z.depth as f64) * 0.4) as f32)
            .unwrap_or(1.0);

        let active_clip = state
            .doc
            .timeline
            .clips
            .iter()
            .find(|c| {
                state.timeline_sec >= c.timeline_start_sec
                    && state.timeline_sec <= c.timeline_end_sec
            })
            .or_else(|| state.doc.timeline.clips.first());
        let eff_crop = if state.dialog == ActiveDialog::EditClip {
            Some((
                state.edit_clip_crop_x,
                state.edit_clip_crop_y,
                state.edit_clip_crop_w,
                state.edit_clip_crop_h,
            ))
        } else {
            active_clip.and_then(|c| {
                c.crop_region.as_ref().map(|r| {
                    (
                        r.x as f32,
                        r.y as f32,
                        r.width as f32,
                        r.height as f32,
                    )
                })
            })
        };
        let eff_rot = if state.dialog == ActiveDialog::EditClip {
            state.edit_clip_rotation_deg
        } else {
            active_clip.and_then(|c| c.rotation).unwrap_or(0)
        };

        let mut win_w =
            ((vp.width - pad_x * 2.0) * (0.94 + (zoom_scale - 1.0) * 0.14)).min(vp.width - 12.0);
        let mut win_h =
            ((vp.height - pad_y * 2.0) * (0.94 + (zoom_scale - 1.0) * 0.14)).min(vp.height - 12.0);
        if eff_rot == 90 || eff_rot == 270 {
            let swapped_w = (win_h * 0.92).min(vp.width - 20.0);
            let swapped_h = (win_w * 0.72).min(vp.height - 20.0);
            win_w = swapped_w.max(180.0);
            win_h = swapped_h.max(140.0);
        }
        let win_rect = RectF {
            x: vp.x + (vp.width - win_w) * 0.5,
            y: vp.y + (vp.height - win_h) * 0.5,
            width: win_w,
            height: win_h,
        };

        // Elevation shadow behind recorded app card
        let shadow_alpha = match state.shadow_level {
            ShadowLevelKind::None => 0.0,
            ShadowLevelKind::Light => 0.22,
            ShadowLevelKind::Medium => 0.40,
            ShadowLevelKind::Strong => 0.60,
        };
        if shadow_alpha > 0.0 {
            let sh_b = self.make_brush(RgbaColor::from_hex(0x000000, shadow_alpha))?;
            self.fill_round(
                RectF {
                    x: win_rect.x + 2.0,
                    y: win_rect.y + 8.0,
                    width: win_rect.width,
                    height: win_rect.height,
                },
                state.roundness_px + 2.0,
                &sh_b,
            );
        }

        // Application window card inside preview stage
        let app_bg = self.make_brush(RgbaColor::from_hex(0x0e131b, 0.96))?;
        let app_chrome = self.make_brush(RgbaColor::from_hex(0x161d29, 1.0))?;
        let app_card = self.make_brush(RgbaColor::from_hex(0x1a2230, 0.92))?;
        let app_border = self.make_brush(RgbaColor::from_hex(0xffffff, 0.12))?;
        let rad = state.roundness_px.clamp(0.0, 28.0);
        self.fill_round(win_rect, rad, &app_bg);
        self.stroke_round(win_rect, rad, &app_border, 1.0);

        if state.frame_style != FrameStyleKind::None && win_rect.height > 110.0 {
            // Subtle macOS/Win window header bar
            let hdr = RectF {
                x: win_rect.x,
                y: win_rect.y,
                width: win_rect.width,
                height: 28.0,
            };
            self.fill_round(hdr, rad.min(10.0), &app_chrome);
            for (i, hex) in [0xff5f57_u32, 0xfebc2e, 0x28c840].iter().enumerate() {
                let b = self.make_brush(RgbaColor::from_hex(*hex, 0.95))?;
                self.d2d_context.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: win_rect.x + 16.0 + (i as f32) * 14.0,
                            y: win_rect.y + 14.0,
                        },
                        radiusX: 4.5,
                        radiusY: 4.5,
                    },
                    &b,
                );
            }
            self.draw_text(
                &state.doc.project.title,
                RectF {
                    x: win_rect.x + 68.0,
                    y: win_rect.y,
                    width: win_rect.width - 136.0,
                    height: 28.0,
                },
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Mono,
                TextAlignKind::Center,
                RgbaColor::from_hex(0x94a3b8, 1.0),
                &state.locale,
            )?;
        }

        // Centered content card inside the simulated screen capture
        let inner_w = (win_rect.width * 0.72).clamp(180.0, win_rect.width - 28.0);
        let inner_h = (win_rect.height * 0.50).max(86.0);
        let inner = RectF {
            x: win_rect.x + (win_rect.width - inner_w) * 0.5,
            y: win_rect.y + (win_rect.height - inner_h) * 0.5 + 8.0,
            width: inner_w,
            height: inner_h,
        };
        self.fill_round(inner, 10.0, &app_card);
        self.stroke_round(inner, 10.0, &app_border, 1.0);

        let badge_lbl = match (eff_crop, eff_rot) {
            (Some((cx, cy, cw, ch)), deg) if cw < 0.998 || ch < 0.998 || cx > 0.002 || cy > 0.002 || deg != 0 => {
                format!(
                    "{}  ·  {}  ·  {:.2}×  ·  Crop {:.0}%  ·  {}°",
                    state.doc.project.title,
                    state.aspect_ratio,
                    zoom_scale,
                    cw * ch * 100.0,
                    deg
                )
            }
            _ => format!(
                "{}  ·  {}  ·  {:.2}×",
                state.doc.project.title, state.aspect_ratio, zoom_scale
            ),
        };
        self.draw_text(
            &badge_lbl,
            RectF {
                x: inner.x + 18.0,
                y: inner.y + 16.0,
                width: inner.width - 36.0,
                height: 20.0,
            },
            10.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            FontFamilyKind::Mono,
            TextAlignKind::Natural,
            tokens.brand,
            &state.locale,
        )?;
        self.draw_text(
            state.tr("editor.preview.videoPreview", "Video preview"),
            RectF {
                x: inner.x + 18.0,
                y: inner.y + 40.0,
                width: inner.width - 36.0,
                height: 32.0,
            },
            20.0,
            DWRITE_FONT_WEIGHT_BOLD,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            RgbaColor::from_hex(0xf8fafc, 1.0),
            &state.locale,
        )?;
        let time_info = format_timecode_pair(
            state.timeline_sec,
            edited_timeline_duration_sec(&state.doc),
        );
        self.draw_text(
            &time_info,
            RectF {
                x: inner.x + 18.0,
                y: inner.y + 76.0,
                width: inner.width - 36.0,
                height: 22.0,
            },
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            FontFamilyKind::Mono,
            TextAlignKind::Natural,
            RgbaColor::from_hex(0x94a3b8, 1.0),
            &state.locale,
        )?;

        // Simulated recorded cursor (if cursor_visible)
        if state.cursor_visible {
            let cx = active_zoom.map_or(0.54, |z| z.focus.cx as f32);
            let cy = active_zoom.map_or(0.56, |z| z.focus.cy as f32);
            let cur_x = win_rect.x + cx * win_rect.width;
            let cur_y = win_rect.y + cy * win_rect.height;
            let cur_sz = 18.0 * (state.cursor_size_pct / 100.0);
            self.draw_vec_icon(VectorIcon::MousePointer2,
                cur_x,
                cur_y,
                cur_sz,
                RgbaColor::from_hex(0xffffff, 0.96),
            );
        }

        // Camera Layout / PiP / Dual / Stack / Camera-Only overlay
        let cam_preset = state.cam_layout_preset;
        let show_cam = cam_preset != CamLayoutPreset::NoWebcam && state.cam_pip_enabled;
        if show_cam {
            let pip_rect = match cam_preset {
                CamLayoutPreset::CameraOnly => win_rect,
                CamLayoutPreset::DualFrame => RectF {
                    x: win_rect.x + win_rect.width * 0.64,
                    y: win_rect.y + 32.0,
                    width: win_rect.width * 0.34,
                    height: win_rect.height - 46.0,
                },
                CamLayoutPreset::VerticalStack => RectF {
                    x: win_rect.x + 12.0,
                    y: win_rect.y + win_rect.height * 0.64,
                    width: win_rect.width - 24.0,
                    height: win_rect.height * 0.33,
                },
                CamLayoutPreset::PictureInPicture | CamLayoutPreset::NoWebcam => {
                    let frac = (state.cam_size_pct / 100.0).clamp(0.12, 0.50);
                    let reactive = if state.cam_reactive_zoom && zoom_scale > 1.05 {
                        0.72
                    } else {
                        1.0
                    };
                    let mut pip_w = (win_rect.width * frac * reactive).clamp(56.0, win_rect.width * 0.48);
                    let mut pip_h = if state.cam_mask_shape == CamMaskShape::Square {
                        pip_w
                    } else {
                        pip_w * 0.66
                    };
                    if pip_h > win_rect.height * 0.46 {
                        pip_h = win_rect.height * 0.46;
                        if state.cam_mask_shape == CamMaskShape::Square {
                            pip_w = pip_h;
                        }
                    }
                    let margin = 14.0;
                    let top_pad = if state.frame_style != FrameStyleKind::None { 34.0 } else { margin };
                    let (ax, ay) = state.cam_anchor.fractions();
                    let px = win_rect.x + margin + ax * (win_rect.width - pip_w - margin * 2.0).max(0.0);
                    let py = win_rect.y + top_pad + ay * (win_rect.height - pip_h - top_pad - margin).max(0.0);
                    RectF { x: px, y: py, width: pip_w, height: pip_h }
                }
            };
            let cam_radius = match cam_preset {
                CamLayoutPreset::PictureInPicture => {
                    (pip_rect.width.min(pip_rect.height) * 0.5) * (state.cam_roundness_pct / 100.0).clamp(0.0, 1.0)
                }
                _ => 10.0,
            };
            // Drop shadow behind camera bubble (omitted in Transparent / Remove mode, matching Electron)
            if cam_preset == CamLayoutPreset::PictureInPicture
                && state.cam_bg_mode != CamBackgroundMode::Transparent
            {
                let sh_alpha = match state.cam_shadow_level {
                    ShadowLevelKind::None => 0.0,
                    ShadowLevelKind::Light => 0.24,
                    ShadowLevelKind::Medium => 0.42,
                    ShadowLevelKind::Strong => 0.62,
                };
                if sh_alpha > 0.0 {
                    let sh_b = self.make_brush(RgbaColor::from_hex(0x000000, sh_alpha))?;
                    self.fill_round(
                        RectF {
                            x: pip_rect.x + 2.0,
                            y: pip_rect.y + 6.0,
                            width: pip_rect.width,
                            height: pip_rect.height,
                        },
                        cam_radius,
                        &sh_b,
                    );
                }
            }
            // Bubble fill according to AI background mode
            match state.cam_bg_mode {
                CamBackgroundMode::None => {
                    let pip_bg = self.make_brush(RgbaColor::from_hex(0x111827, 0.94))?;
                    self.fill_round(pip_rect, cam_radius, &pip_bg);
                    let pip_ring = self.make_brush(RgbaColor::from_hex(0xffffff, 0.16))?;
                    self.stroke_round(pip_rect, cam_radius, &pip_ring, 1.25);
                }
                CamBackgroundMode::Blur => {
                    let pip_bg = self.make_brush(RgbaColor::from_hex(0x1e293b, 0.82))?;
                    self.fill_round(pip_rect, cam_radius, &pip_bg);
                    let glow = self.make_brush(RgbaColor::from_hex(0x38bdf8, 0.14))?;
                    self.fill_round(
                        RectF {
                            x: pip_rect.x + 6.0,
                            y: pip_rect.y + 6.0,
                            width: (pip_rect.width - 12.0).max(8.0),
                            height: (pip_rect.height - 12.0).max(8.0),
                        },
                        (cam_radius - 4.0).max(2.0),
                        &glow,
                    );
                    let pip_ring = self.make_brush(tokens.brand.with_alpha(0.55))?;
                    self.stroke_round(pip_rect, cam_radius, &pip_ring, 1.25);
                }
                CamBackgroundMode::Custom => {
                    let hex_u32 = u32::from_str_radix(state.cam_custom_bg.trim_start_matches('#'), 16)
                        .unwrap_or(0x10b981);
                    let pip_bg = self.make_brush(RgbaColor::from_hex(hex_u32, 0.95))?;
                    self.fill_round(pip_rect, cam_radius, &pip_bg);
                    let pip_ring = self.make_brush(RgbaColor::from_hex(0xffffff, 0.25))?;
                    self.stroke_round(pip_rect, cam_radius, &pip_ring, 1.25);
                }
                CamBackgroundMode::Transparent => {
                    // Transparent AI cutout: no opaque backdrop! Subtle dashed studio guide only
                    let guide = self.make_brush(tokens.brand.with_alpha(0.45))?;
                    self.d2d_context.DrawRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: d2d_rect(pip_rect),
                            radiusX: cam_radius,
                            radiusY: cam_radius,
                        },
                        &guide,
                        1.0,
                        self.dashed_stroke_style.as_ref(),
                    );
                }
            }
            // Render camera person silhouette respecting crop zoom/pan & mirror
            let [_, _, cw, _] = webcam_crop_region_from_framing(
                state.cam_crop_size,
                state.cam_crop_pan_x,
                state.cam_crop_pan_y,
            );
            let person_scale = (1.0 / cw.max(0.33)).clamp(1.0, 2.2);
            let cx = pip_rect.x
                + pip_rect.width
                    * (0.5
                        + (0.5 - state.cam_crop_pan_x)
                            * 0.18
                            * if state.cam_mirror { -1.0 } else { 1.0 });
            let cy = pip_rect.y + pip_rect.height * (0.54 + (0.5 - state.cam_crop_pan_y) * 0.14);
            let head_r = (pip_rect.width.min(pip_rect.height) * 0.15 * person_scale).min(pip_rect.height * 0.24);
            let body_w = (head_r * 2.5).min(pip_rect.width * 0.72);
            let body_h = (head_r * 1.9).min(pip_rect.height * 0.42);
            let subj_col = if state.cam_bg_mode == CamBackgroundMode::Custom {
                RgbaColor::from_hex(0x0f172a, 0.92)
            } else {
                RgbaColor::from_hex(0xe2e8f0, 0.94)
            };
            let subj_b = self.make_brush(subj_col)?;
            self.d2d_context.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy - head_r * 0.65 },
                    radiusX: head_r,
                    radiusY: head_r,
                },
                &subj_b,
            );
            self.fill_round(
                RectF {
                    x: cx - body_w * 0.5,
                    y: cy + head_r * 0.4,
                    width: body_w,
                    height: body_h,
                },
                body_h * 0.48,
                &subj_b,
            );
        }

        // Live Caption overlay derived via SSOT `openscreen_core::captions`
        if state.caption_settings.enabled || state.captions_enabled {
            let mut cap_cfg = state.caption_settings.clone();
            cap_cfg.enabled = true;
            let cues = openscreen_core::captions::derive_caption_cues(&state.doc, &cap_cfg);
            if let Some(cue) =
                openscreen_core::captions::active_caption_cue_at(&cues, state.timeline_sec)
            {
                let aspect = win_rect.width / win_rect.height.max(1.0);
                let cbox = openscreen_core::captions::caption_box_rect(&cap_cfg, aspect);
                let box_r = RectF {
                    x: win_rect.x + (cbox.x / 100.0) * win_rect.width,
                    y: win_rect.y + (cbox.y / 100.0) * win_rect.height,
                    width: ((cbox.width / 100.0) * win_rect.width).clamp(120.0, win_rect.width - 16.0),
                    height: ((cbox.height / 100.0) * win_rect.height).clamp(24.0, win_rect.height * 0.45),
                };
                if cap_cfg.background_enabled {
                    let bg_rgba = parse_hex_color_token(&cap_cfg.background_color)
                        .unwrap_or([0.02, 0.03, 0.04, 1.0]);
                    let cap_bg = self.make_brush(RgbaColor {
                        r: bg_rgba[0],
                        g: bg_rgba[1],
                        b: bg_rgba[2],
                        a: cap_cfg.background_opacity.clamp(0.1, 0.98),
                    })?;
                    self.fill_round(box_r, 8.0, &cap_bg);
                }
                let fg_rgba =
                    parse_hex_color_token(&cap_cfg.color).unwrap_or([1.0, 1.0, 1.0, 1.0]);
                let fg_col = RgbaColor {
                    r: fg_rgba[0],
                    g: fg_rgba[1],
                    b: fg_rgba[2],
                    a: 1.0,
                };
                let font_px = ((cap_cfg.font_size / 48.0) * 14.0).clamp(11.0, 32.0);
                let weight = if cap_cfg.font_weight.eq_ignore_ascii_case("bold") {
                    DWRITE_FONT_WEIGHT_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_MEDIUM
                };
                let align = match cap_cfg.anchor_h.as_str() {
                    "left" => TextAlignKind::Natural,
                    "right" => TextAlignKind::Trailing,
                    _ => TextAlignKind::Center,
                };
                self.draw_text(
                    &cue.text,
                    RectF {
                        x: box_r.x + 10.0,
                        y: box_r.y + 4.0,
                        width: (box_r.width - 20.0).max(40.0),
                        height: (box_r.height - 8.0).max(16.0),
                    },
                    font_px,
                    weight,
                    FontFamilyKind::Ui,
                    align,
                    fg_col,
                    &state.locale,
                )?;
            }
        }

        // Status toast pill (if any action banner triggered)
        if let Some(msg) = &state.status_banner {
            let toast_r = RectF {
                x: vp.x + (vp.width - 280.0) * 0.5,
                y: vp.y + 8.0,
                width: 280.0,
                height: 26.0,
            };
            let tbg = self.make_brush(tokens.surface_1.with_alpha(0.95))?;
            let tbrd = self.make_brush(tokens.accent_border)?;
            self.fill_round(toast_r, 8.0, &tbg);
            self.stroke_round(toast_r, 8.0, &tbrd, 1.0);
            self.draw_text(
                msg,
                toast_r,
                11.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                tokens.brand,
                &state.locale,
            )?;
        }

        Ok(())
    }

    unsafe fn draw_chat_panel(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
        box_rect: RectF,
    ) -> Result<()> {
        let tokens = state.tokens();
        let panel_b = self.make_brush(tokens.surface)?;
        let card_b = self.make_brush(tokens.surface_1)?;
        let border_b = self.make_brush(tokens.border)?;
        let accent_soft_b = self.make_brush(tokens.accent_soft)?;
        let brand_b = self.make_brush(tokens.brand)?;

        self.d2d_context.FillRectangle(&d2d_rect(box_rect), &panel_b);
        let edge_x = if layout.rtl {
            box_rect.x
        } else {
            box_rect.x + box_rect.width
        };
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: edge_x, y: box_rect.y },
            D2D_POINT_2F { x: edge_x, y: box_rect.y + box_rect.height },
            &border_b,
            1.0,
            None,
        );

        // Header (Context budget pill + toolbar icons + session strip)
        let hdr_pill = RectF {
            x: box_rect.x + 12.0,
            y: box_rect.y + 8.0,
            width: 112.0,
            height: 22.0,
        };
        let s2_b = self.make_brush(tokens.surface_2)?;
        let hov_pt = state.hover_point;
        let is_chat_hov = |r: RectF| hov_pt.is_some_and(|(hx, hy)| r.contains(hx, hy));
        self.fill_round(hdr_pill, 11.0, &s2_b);
        self.draw_text(
            &state.chat_sessions.active_budget_label(),
            hdr_pill,
            10.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Mono,
            TextAlignKind::Center,
            tokens.muted,
            &state.locale,
        )?;
        for (r, icon) in [
            (layout.chat_summarize_btn, VectorIcon::Sparkles),
            (layout.chat_settings_btn, VectorIcon::Settings),
            (layout.chat_history_btn, VectorIcon::Clock),
            (layout.chat_new_btn, VectorIcon::Plus),
            (layout.chat_close_btn, VectorIcon::Close),
        ] {
            if is_chat_hov(r) {
                self.fill_round(r, 6.0, &s2_b);
            }
            self.draw_vec_icon(
                icon,
                r.x + r.width * 0.5,
                r.y + r.height * 0.5,
                13.5,
                tokens.muted,
            );
        }
        self.draw_panel_controls(state, &layout.chat_controls)?;

        // Onboarding card when no provider key is set yet (`Bring your own AI`)
        if state.settings_api_key_status == "Not set" && state.chat_history.is_empty() {
            let ob_card = RectF {
                x: layout.chat_messages_rect.x,
                y: layout.chat_messages_rect.y,
                width: layout.chat_messages_rect.width,
                height: 158.0_f32.min(layout.chat_messages_rect.height),
            };
            self.fill_round(ob_card, 12.0, &card_b);
            self.stroke_round(ob_card, 12.0, &border_b, 1.0);
            self.draw_vec_icon(
                VectorIcon::Sparkles,
                ob_card.x + 22.0,
                ob_card.y + 22.0,
                16.0,
                tokens.brand,
            );
            self.draw_text(
                state.tr("editor.chat.byokTitle", "Bring your own AI"),
                RectF {
                    x: ob_card.x + 36.0,
                    y: ob_card.y + 12.0,
                    width: ob_card.width - 48.0,
                    height: 22.0,
                },
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            self.draw_text_wrapped_center(
                state.tr(
                    "editor.chat.byokSubtitle",
                    "Connect Gemini, OpenAI, Claude, Mistral, or Ollama in AI Settings.",
                ),
                RectF {
                    x: ob_card.x + 14.0,
                    y: ob_card.y + 42.0,
                    width: ob_card.width - 28.0,
                    height: 58.0,
                },
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                tokens.muted,
                &state.locale,
            )?;
            let ob_btn = layout.chat_onboarding_btn;
            if ob_btn.y + ob_btn.height <= ob_card.y + ob_card.height {
                self.fill_round(ob_btn, 8.0, &brand_b);
                self.draw_text(
                    state.tr("editor.chat.openAiSettings", "Open AI settings"),
                    ob_btn,
                    12.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Center,
                    tokens.accent_on,
                    &state.locale,
                )?;
            }
        } else {
            // Conversation message cards (dynamically measured so no multi-line message clips)
            let mut msg_y = layout.chat_messages_rect.y;
            let max_msg_y = layout.chat_messages_rect.y + layout.chat_messages_rect.height;
            for msg in state.chat_messages.iter().rev().take(6).rev() {
                let text_w = (layout.chat_messages_rect.width - 20.0).max(40.0);
                let measured = self.create_styled_text_layout(
                    msg,
                    &state.locale,
                    12.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    TextWrapMode::WrapTop,
                    text_w,
                    320.0,
                )?;
                let mut metrics = DWRITE_TEXT_METRICS::default();
                measured.GetMetrics(&mut metrics)?;
                let bubble_h = (metrics.height + 16.0).max(40.0);
                if msg_y + bubble_h > max_msg_y {
                    break;
                }
                let bubble = RectF {
                    x: layout.chat_messages_rect.x,
                    y: msg_y,
                    width: layout.chat_messages_rect.width,
                    height: bubble_h,
                };
                self.fill_round(bubble, 10.0, &card_b);
                self.stroke_round(bubble, 10.0, &border_b, 1.0);
                let text_brush = self.make_brush(tokens.fg)?;
                self.d2d_context.DrawTextLayout(
                    D2D_POINT_2F {
                        x: bubble.x + 10.0,
                        y: bubble.y + 8.0,
                    },
                    &measured,
                    &text_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
                msg_y += bubble_h + 8.0;
            }
        }
        let _ = &accent_soft_b;

        // Composer input box
        self.fill_round(layout.chat_input_rect, 11.0, &card_b);
        self.stroke_round(layout.chat_input_rect, 11.0, &border_b, 1.0);
        let typed = state.ime.display_text();
        let placeholder = state.tr("editor.chat.composerPlaceholder", "Describe the edit you want.");
        let input_txt = if typed.is_empty() { placeholder } else { &typed };
        let input_col = if typed.is_empty() { tokens.muted } else { tokens.fg };
        self.draw_text(
            input_txt,
            RectF {
                x: layout.chat_input_rect.x + 12.0,
                y: layout.chat_input_rect.y + 8.0,
                width: layout.chat_input_rect.width - 24.0,
                height: 28.0,
            },
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            input_col,
            &state.locale,
        )?;
        // Provider badge bottom-left inside composer
        self.draw_text(
            &format!("≡ {}", state.model_id),
            RectF {
                x: layout.chat_input_rect.x + 10.0,
                y: layout.chat_input_rect.y + 38.0,
                width: layout.chat_input_rect.width - 60.0,
                height: 22.0,
            },
            11.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Mono,
            TextAlignKind::Natural,
            tokens.muted,
            &state.locale,
        )?;
        self.fill_round(layout.chat_send_btn, 7.0, &brand_b);
        self.draw_vec_icon(VectorIcon::Send,
            layout.chat_send_btn.x + layout.chat_send_btn.width * 0.5,
            layout.chat_send_btn.y + layout.chat_send_btn.height * 0.5,
            13.5,
            tokens.accent_on,
        );
        Ok(())
    }

    unsafe fn draw_floating_inspector(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
    ) -> Result<()> {
        let tokens = state.tokens();
        let hover = state.hover_point;
        let is_hov = |r: RectF| hover.is_some_and(|(hx, hy)| r.contains(hx, hy));

        let surface_b = self.make_brush(tokens.surface.with_alpha(0.96))?;
        let surface2_b = self.make_brush(tokens.surface_2)?;
        let border_b = self.make_brush(tokens.border)?;
        let accent_soft_b = self.make_brush(tokens.accent_soft)?;
        let accent_border_b = self.make_brush(tokens.accent_border)?;

        // Rightmost 48px vertical floating facet rail
        self.fill_round(layout.rail, 14.0, &surface_b);
        self.stroke_round(layout.rail, 14.0, &border_b, 1.0);
        for &(facet, rect) in &layout.inspector_facet_btns {
            let active = state.inspector_open && state.selected_id.is_none() && state.facet == facet;
            if active {
                self.fill_round(rect, 9.0, &accent_soft_b);
                self.stroke_round(rect, 9.0, &accent_border_b, 1.0);
            } else if is_hov(rect) {
                self.fill_round(rect, 9.0, &surface2_b);
            }
            let icon = match facet {
                InspectorFacet::Effects => VectorIcon::SlidersHorizontal,
                InspectorFacet::Layout => VectorIcon::Camera,
                InspectorFacet::Audio => VectorIcon::AudioLines,
                InspectorFacet::Cursor => VectorIcon::MousePointer2,
                InspectorFacet::Transcript => VectorIcon::FileText,
            };
            self.draw_vec_icon(icon,
                rect.x + rect.width * 0.5,
                rect.y + rect.height * 0.5,
                16.5,
                if active { tokens.brand } else { tokens.muted },
            );
        }
        // Subtle separator above Edit Clip icon
        self.d2d_context.DrawLine(
            D2D_POINT_2F {
                x: layout.rail.x + 10.0,
                y: layout.rail_edit_clip_btn.y - 6.0,
            },
            D2D_POINT_2F {
                x: layout.rail.x + layout.rail.width - 10.0,
                y: layout.rail_edit_clip_btn.y - 6.0,
            },
            &border_b,
            1.0,
            None,
        );
        let edit_clip_active = state.dialog == ActiveDialog::EditClip;
        if edit_clip_active {
            self.fill_round(layout.rail_edit_clip_btn, 9.0, &accent_soft_b);
            self.stroke_round(layout.rail_edit_clip_btn, 9.0, &accent_border_b, 1.0);
        } else if is_hov(layout.rail_edit_clip_btn) {
            self.fill_round(layout.rail_edit_clip_btn, 9.0, &surface2_b);
        }
        self.draw_vec_icon(VectorIcon::Pencil,
            layout.rail_edit_clip_btn.x + layout.rail_edit_clip_btn.width * 0.5,
            layout.rail_edit_clip_btn.y + layout.rail_edit_clip_btn.height * 0.5,
            15.0,
            if edit_clip_active || is_hov(layout.rail_edit_clip_btn) {
                tokens.brand
            } else {
                tokens.muted
            },
        );

        // Adjacent 300px Floating Inspector Card
        if layout.inspector.width > 10.0 {
            self.fill_round(layout.inspector, 14.0, &surface_b);
            self.stroke_round(layout.inspector, 14.0, &border_b, 1.0);

            let (hdr_icon, hdr_title) = if let Some(sel) = state.selected_id.as_deref() {
                if state.doc.audio_tracks.iter().any(|a| a.id == sel) {
                    (
                        VectorIcon::AudioLines,
                        state.tr_bi("timeline.audio.voiceover", "Voiceover", "Voix off"),
                    )
                } else if state.doc.zoom_ranges.iter().any(|z| z.id == sel) {
                    (
                        VectorIcon::ZoomIn,
                        state.tr("settings.zoom.level", "Zoom"),
                    )
                } else if state.doc.annotations.iter().any(|a| a.id == sel) {
                    (
                        VectorIcon::MessageSquare,
                        state.tr("settings.annotations.title", "Annotation"),
                    )
                } else if state.doc.timeline.trim_ranges.iter().any(|t| t.id == sel) {
                    (VectorIcon::Scissors, state.tr("timeline.tools.trim", "Trim"))
                } else if sel.starts_with("speed_") {
                    (VectorIcon::Clock, state.tr("timeline.tools.speed", "Speed"))
                } else {
                    (VectorIcon::Film, state.tr("settings.clip.title", "Clip"))
                }
            } else {
                match state.facet {
                    InspectorFacet::Effects => (
                        VectorIcon::SlidersHorizontal,
                        state.tr("settings.effects.title", "Composition"),
                    ),
                    InspectorFacet::Layout => (
                        VectorIcon::Camera,
                        state.tr("settings.layout.title", "Camera layout"),
                    ),
                    InspectorFacet::Audio => (
                        VectorIcon::AudioLines,
                        state.tr("settings.audio.title", "Audio"),
                    ),
                    InspectorFacet::Cursor => (
                        VectorIcon::MousePointer2,
                        state.tr("settings.cursor.title", "Cursor"),
                    ),
                    InspectorFacet::Transcript => (
                        VectorIcon::FileText,
                        state.tr("settings.transcript.title", "Transcript"),
                    ),
                }
            };
            self.draw_vec_icon(
                hdr_icon,
                layout.inspector.x + 22.0,
                layout.inspector.y + 22.0,
                15.0,
                tokens.muted,
            );
            self.draw_text(
                hdr_title,
                RectF {
                    x: layout.inspector.x + 36.0,
                    y: layout.inspector.y + 10.0,
                    width: (layout.inspector.width - 102.0).max(40.0),
                    height: 24.0,
                },
                13.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            if state.help_popover_open || is_hov(layout.inspector_help_btn) {
                self.fill_round(layout.inspector_help_btn, 6.0, &surface2_b);
            }
            self.draw_vec_icon(
                VectorIcon::HelpCircle,
                layout.inspector_help_btn.x + layout.inspector_help_btn.width * 0.5,
                layout.inspector_help_btn.y + layout.inspector_help_btn.height * 0.5,
                14.5,
                if state.help_popover_open {
                    tokens.brand
                } else {
                    tokens.muted
                },
            );
            if is_hov(layout.inspector_collapse_btn) {
                self.fill_round(layout.inspector_collapse_btn, 6.0, &surface2_b);
            }
            self.draw_vec_icon(
                if layout.rtl {
                    VectorIcon::ChevronLeft
                } else {
                    VectorIcon::ChevronRight
                },
                layout.inspector_collapse_btn.x + layout.inspector_collapse_btn.width * 0.5,
                layout.inspector_collapse_btn.y + layout.inspector_collapse_btn.height * 0.5,
                14.0,
                tokens.muted,
            );

            self.d2d_context.PushAxisAlignedClip(
                &d2d_rect(layout.inspector_body_rect),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
            let draw_res = self.draw_panel_controls(state, &layout.inspector_controls);
            self.d2d_context.PopAxisAlignedClip();
            draw_res?;

            if layout.inspector_content_height > layout.inspector_body_rect.height {
                let body_h = layout.inspector_body_rect.height.max(1.0);
                let max_s = (layout.inspector_content_height - body_h).max(1.0);
                let thumb_h = ((body_h / layout.inspector_content_height) * body_h).clamp(24.0, body_h);
                let frac = (state.inspector_scroll_y / max_s).clamp(0.0, 1.0);
                let thumb_y = layout.inspector_body_rect.y + frac * (body_h - thumb_h);
                let thumb_b = self.make_brush(tokens.border_hi.with_alpha(0.75))?;
                self.fill_round(
                    RectF {
                        x: layout.inspector_body_rect.x + layout.inspector_body_rect.width - 5.0,
                        y: thumb_y,
                        width: 3.5,
                        height: thumb_h,
                    },
                    1.75,
                    &thumb_b,
                );
            }

            if state.help_popover_open {
                let help_r = RectF {
                    x: layout.inspector.x + 14.0,
                    y: layout.inspector.y + 44.0,
                    width: (layout.inspector.width - 28.0).max(120.0),
                    height: 68.0,
                };
                let pop_b = self.make_brush(tokens.surface_2)?;
                let brd_b = self.make_brush(tokens.border_hi)?;
                self.fill_round(help_r, 9.0, &pop_b);
                self.stroke_round(help_r, 9.0, &brd_b, 1.0);
                self.draw_text_wrapped_center(
                    state.tr(
                        "settings.effects.help",
                        "Customize wallpaper, aspect ratio, frame style, shadow, and motion blur.",
                    ),
                    RectF {
                        x: help_r.x + 10.0,
                        y: help_r.y + 6.0,
                        width: help_r.width - 20.0,
                        height: help_r.height - 12.0,
                    },
                    11.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    tokens.fg_2,
                    &state.locale,
                )?;
            }
        }

        Ok(())
    }

    unsafe fn draw_panel_controls(
        &self,
        state: &EditorPilotState,
        controls: &[crate::ui_model::PanelControl],
    ) -> Result<()> {
        let tokens = state.tokens();
        let hover = state.hover_point;
        let is_hov = |r: RectF| hover.is_some_and(|(hx, hy)| r.contains(hx, hy));

        let s1_b = self.make_brush(tokens.surface_1)?;
        let s2_b = self.make_brush(tokens.surface_2)?;
        let s3_b = self.make_brush(tokens.surface_3)?;
        let border_b = self.make_brush(tokens.border)?;
        let brand_b = self.make_brush(tokens.brand)?;
        let accent_soft_b = self.make_brush(tokens.accent_soft)?;
        let accent_brd_b = self.make_brush(tokens.accent_border)?;
        let knob_b = self.make_brush(RgbaColor::from_hex(0xffffff, 1.0))?;

        for ctrl in controls {
            match ctrl.kind {
                PanelControlKind::SectionHeader => {
                    self.draw_text(
                        &ctrl.label,
                        ctrl.rect,
                        12.0,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.fg_2,
                        &state.locale,
                    )?;
                    if !ctrl.value_label.is_empty() {
                        self.draw_text(
                            &ctrl.value_label,
                            ctrl.rect,
                            11.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Mono,
                            TextAlignKind::Trailing,
                            tokens.muted,
                            &state.locale,
                        )?;
                    }
                }
                PanelControlKind::SegmentedTab | PanelControlKind::PillButton => {
                    let hov = is_hov(ctrl.rect);
                    let fill = if ctrl.active {
                        &accent_soft_b
                    } else if hov {
                        &s2_b
                    } else {
                        &s1_b
                    };
                    let brd = if ctrl.active { &accent_brd_b } else { &border_b };
                    self.fill_round(ctrl.rect, 8.0, fill);
                    self.stroke_round(ctrl.rect, 8.0, brd, 1.0);
                    if let ControlVisual::FrameTile(icon) = ctrl.visual {
                        self.draw_vec_icon(
                            icon,
                            ctrl.rect.x + ctrl.rect.width * 0.5,
                            ctrl.rect.y + ctrl.rect.height * 0.5,
                            18.0,
                            if ctrl.active {
                                tokens.brand
                            } else {
                                tokens.fg_2
                            },
                        );
                    } else if let ControlVisual::CamShape(shape) = ctrl.visual {
                        let icon_col = if ctrl.active { tokens.brand } else { tokens.fg_2 };
                        let icon_b = self.make_brush(icon_col)?;
                        let box_s = 13.0_f32;
                        let box_w = if shape == CamMaskShape::Rectangle { 18.0 } else { box_s };
                        let sx = ctrl.rect.x + 12.0;
                        let sy = ctrl.rect.y + (ctrl.rect.height - box_s) * 0.5;
                        self.stroke_round(
                            RectF { x: sx, y: sy, width: box_w, height: box_s },
                            if shape == CamMaskShape::Square { 5.0 } else { 2.5 },
                            &icon_b,
                            1.5,
                        );
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: sx + box_w + 6.0,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - (box_w + 22.0)).max(20.0),
                                height: ctrl.rect.height,
                            },
                            11.5,
                            if ctrl.active { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_MEDIUM },
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            if ctrl.active { tokens.fg_emphasis } else { tokens.fg_2 },
                            &state.locale,
                        )?;
                    } else if !ctrl.value_label.is_empty() {
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 10.0,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width * 0.56).max(32.0),
                                height: ctrl.rect.height,
                            },
                            11.5,
                            if ctrl.active {
                                DWRITE_FONT_WEIGHT_SEMI_BOLD
                            } else {
                                DWRITE_FONT_WEIGHT_MEDIUM
                            },
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            if ctrl.active {
                                tokens.fg_emphasis
                            } else {
                                tokens.fg_2
                            },
                            &state.locale,
                        )?;
                        let badge_col = if ctrl.value_label == "Connected" {
                            tokens.brand
                        } else {
                            tokens.muted
                        };
                        self.draw_text(
                            &ctrl.value_label,
                            RectF {
                                x: ctrl.rect.x + 10.0,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - 20.0).max(20.0),
                                height: ctrl.rect.height,
                            },
                            10.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Mono,
                            TextAlignKind::Trailing,
                            badge_col,
                            &state.locale,
                        )?;
                    } else {
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 6.0,
                                y: ctrl.rect.y,
                                width: ctrl.rect.width - 12.0,
                                height: ctrl.rect.height,
                            },
                            11.5,
                            if ctrl.active {
                                DWRITE_FONT_WEIGHT_SEMI_BOLD
                            } else {
                                DWRITE_FONT_WEIGHT_MEDIUM
                            },
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            if ctrl.active {
                                tokens.fg_emphasis
                            } else {
                                tokens.fg_2
                            },
                            &state.locale,
                        )?;
                    }
                }
                PanelControlKind::ActionButton => {
                    if matches!(ctrl.visual, ControlVisual::DangerOutline) {
                        let dsoft = self.make_brush(tokens.danger_soft)?;
                        let dbrd = self.make_brush(tokens.danger)?;
                        self.fill_round(ctrl.rect, 9.0, &dsoft);
                        self.stroke_round(ctrl.rect, 9.0, &dbrd, 1.0);
                        self.draw_vec_icon(
                            VectorIcon::Trash2,
                            ctrl.rect.x + 18.0,
                            ctrl.rect.y + ctrl.rect.height * 0.5,
                            13.5,
                            tokens.danger,
                        );
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 26.0,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - 32.0).max(20.0),
                                height: ctrl.rect.height,
                            },
                            12.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            tokens.danger,
                            &state.locale,
                        )?;
                    } else {
                        self.fill_round(ctrl.rect, 9.0, &brand_b);
                        self.draw_text(
                            &ctrl.label,
                            ctrl.rect,
                            12.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            tokens.accent_on,
                            &state.locale,
                        )?;
                    }
                }
                PanelControlKind::Swatch => {
                    match &ctrl.visual {
                        ControlVisual::UploadPlus => {
                            self.fill_round(ctrl.rect, 5.0, &s1_b);
                            self.d2d_context.DrawRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: d2d_rect(ctrl.rect),
                                    radiusX: 5.0,
                                    radiusY: 5.0,
                                },
                                &border_b,
                                1.0,
                                self.dashed_stroke_style.as_ref(),
                            );
                            self.draw_vec_icon(
                                VectorIcon::ImagePlus,
                                ctrl.rect.x + ctrl.rect.width * 0.5,
                                ctrl.rect.y + ctrl.rect.height * 0.5,
                                14.0,
                                tokens.muted,
                            );
                        }
                        ControlVisual::WallpaperThumb(num) => {
                            let mut drew_bmp = false;
                            if let Some(ref pub_dir) = self.public_dir {
                                let mut cache = self.bitmap_cache.borrow_mut();
                                if let Some(bmp) = cache.get_wallpaper_thumb(
                                    &self.d2d_context,
                                    pub_dir,
                                    *num,
                                ) {
                                    draw_rounded_cover_bitmap(&self.d2d_context, bmp, ctrl.rect, 5.0);
                                    drew_bmp = true;
                                }
                            }
                            if !drew_bmp {
                                self.fill_round(ctrl.rect, 5.0, &s2_b);
                            }
                        }
                        ControlVisual::CustomImage(path) => {
                            let mut drew_bmp = false;
                            {
                                let mut cache = self.bitmap_cache.borrow_mut();
                                if let Some(bmp) = cache.get_file_bitmap(
                                    &self.d2d_context,
                                    std::path::Path::new(path),
                                ) {
                                    draw_rounded_cover_bitmap(&self.d2d_context, bmp, ctrl.rect, 5.0);
                                    drew_bmp = true;
                                }
                            }
                            if !drew_bmp {
                                self.fill_round(ctrl.rect, 5.0, &s2_b);
                            }
                        }
                        ControlVisual::GradientSwatch(c1, c2) => {
                            let col_a = RgbaColor::from_hex(*c1, 1.0);
                            let col_b = RgbaColor::from_hex(*c2, 1.0);
                            if let Some(lg_brush) = self.make_linear_gradient_brush(
                                D2D_POINT_2F {
                                    x: ctrl.rect.x,
                                    y: ctrl.rect.y,
                                },
                                D2D_POINT_2F {
                                    x: ctrl.rect.x + ctrl.rect.width,
                                    y: ctrl.rect.y + ctrl.rect.height,
                                },
                                col_a,
                                col_b,
                            ) {
                                self.d2d_context.FillRoundedRectangle(
                                    &D2D1_ROUNDED_RECT {
                                        rect: d2d_rect(ctrl.rect),
                                        radiusX: 5.0,
                                        radiusY: 5.0,
                                    },
                                    &lg_brush,
                                );
                            }
                        }
                        ControlVisual::SolidSwatch(hex) => {
                            let b = self.make_brush(RgbaColor::from_hex(*hex, 1.0))?;
                            self.fill_round(ctrl.rect, 5.0, &b);
                        }
                        ControlVisual::CursorThemeThumb(theme_id) => {
                            self.fill_round(ctrl.rect, 6.0, &s2_b);
                            let mut drew_sprite = false;
                            if let Some(ref pub_dir) = self.public_dir {
                                let mut cache = self.bitmap_cache.borrow_mut();
                                if let Some(bmp) = cache.get_cursor_sprite(
                                    &self.d2d_context,
                                    pub_dir,
                                    theme_id,
                                    "arrow",
                                ) {
                                    let icon_r = RectF {
                                        x: ctrl.rect.x + (ctrl.rect.width - 20.0) * 0.5,
                                        y: ctrl.rect.y + 4.0,
                                        width: 20.0,
                                        height: 20.0,
                                    };
                                    draw_fitted_frame_bitmap(
                                        &self.d2d_context,
                                        bmp,
                                        icon_r,
                                        0.0,
                                        0,
                                        false,
                                        false,
                                    );
                                    drew_sprite = true;
                                }
                            }
                            if !drew_sprite {
                                self.draw_vec_icon(
                                    VectorIcon::MousePointer2,
                                    ctrl.rect.x + ctrl.rect.width * 0.5,
                                    ctrl.rect.y + 15.0,
                                    16.0,
                                    tokens.fg_2,
                                );
                            }
                            self.draw_text(
                                &ctrl.label,
                                RectF {
                                    x: ctrl.rect.x + 2.0,
                                    y: ctrl.rect.y + ctrl.rect.height - 16.0,
                                    width: (ctrl.rect.width - 4.0).max(16.0),
                                    height: 14.0,
                                },
                                9.5,
                                if ctrl.active {
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                                } else {
                                    DWRITE_FONT_WEIGHT_NORMAL
                                },
                                FontFamilyKind::Ui,
                                TextAlignKind::Center,
                                if ctrl.active { tokens.brand } else { tokens.muted },
                                &state.locale,
                            )?;
                        }
                        _ => {
                            let [c1, c2] = ctrl.swatch_colors.unwrap_or([0x334155, 0x0f172a]);
                            let b1 = self.make_brush(RgbaColor::from_hex(c1, 1.0))?;
                            let b2 = self.make_brush(RgbaColor::from_hex(c2, 1.0))?;
                            self.fill_round(ctrl.rect, 5.0, &b1);
                            let inner_diag = RectF {
                                x: ctrl.rect.x + ctrl.rect.width * 0.42,
                                y: ctrl.rect.y + 3.0,
                                width: ctrl.rect.width * 0.54,
                                height: ctrl.rect.height - 6.0,
                            };
                            self.fill_round(inner_diag, 4.0, &b2);
                        }
                    }
                    if ctrl.active {
                        self.stroke_round(ctrl.rect, 5.0, &brand_b, 2.0);
                    } else if is_hov(ctrl.rect) {
                        self.stroke_round(ctrl.rect, 5.0, &knob_b, 1.0);
                    }
                }
                PanelControlKind::Slider => {
                    let top_r = RectF {
                        x: ctrl.rect.x,
                        y: ctrl.rect.y,
                        width: ctrl.rect.width,
                        height: 18.0,
                    };
                    self.draw_text(
                        &ctrl.label,
                        top_r,
                        12.0,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.fg_2,
                        &state.locale,
                    )?;
                    self.draw_text(
                        &ctrl.value_label,
                        top_r,
                        11.5,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::Mono,
                        TextAlignKind::Trailing,
                        tokens.muted,
                        &state.locale,
                    )?;
                    let ty = ctrl.rect.y + 25.0;
                    let track = RectF {
                        x: ctrl.rect.x,
                        y: ty,
                        width: ctrl.rect.width,
                        height: 4.0,
                    };
                    self.fill_round(track, 2.0, &s3_b);
                    let fill_w = (track.width * ctrl.slider_frac.clamp(0.0, 1.0)).max(6.0);
                    self.fill_round(
                        RectF {
                            x: track.x,
                            y: track.y,
                            width: fill_w,
                            height: 4.0,
                        },
                        2.0,
                        &brand_b,
                    );
                    self.d2d_context.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: track.x + fill_w,
                                y: ty + 2.0,
                            },
                            radiusX: 6.0,
                            radiusY: 6.0,
                        },
                        &knob_b,
                    );
                }
                PanelControlKind::ToggleRow => {
                    if is_hov(ctrl.rect) {
                        self.fill_round(ctrl.rect, 8.0, &s1_b);
                    }
                    self.draw_text_wrapped_center(
                        &ctrl.label,
                        RectF {
                            x: ctrl.rect.x + 6.0,
                            y: ctrl.rect.y,
                            width: (ctrl.rect.width - 84.0).max(60.0),
                            height: ctrl.rect.height,
                        },
                        11.8,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        tokens.fg,
                        &state.locale,
                    )?;
                    let pill = RectF {
                        x: ctrl.rect.x + ctrl.rect.width - 72.0,
                        y: ctrl.rect.y + (ctrl.rect.height - 24.0) * 0.5,
                        width: 68.0,
                        height: 24.0,
                    };
                    self.fill_round(pill, 7.0, if ctrl.active { &accent_soft_b } else { &s2_b });
                    self.stroke_round(
                        pill,
                        7.0,
                        if ctrl.active { &accent_brd_b } else { &border_b },
                        1.0,
                    );
                    self.draw_text(
                        &ctrl.value_label,
                        pill,
                        11.0,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Center,
                        if ctrl.active { tokens.brand } else { tokens.muted },
                        &state.locale,
                    )?;
                }
                PanelControlKind::WordChip => {
                    let hov = is_hov(ctrl.rect);
                    let trimmed = ctrl.value_label.contains("TRIM|");
                    let synth = ctrl.value_label.contains("SYNTH|");
                    let selected = ctrl.value_label.contains("SEL|") || ctrl.active;
                    let trim_bg = self.make_brush(RgbaColor::from_hex(0x7f1d1d, 0.35))?;
                    let trim_brd = self.make_brush(RgbaColor::from_hex(0xef4444, 0.55))?;
                    let synth_brd = self.make_brush(RgbaColor::from_hex(0xf59e0b, 0.85))?;
                    self.fill_round(
                        ctrl.rect,
                        6.0,
                        if trimmed {
                            &trim_bg
                        } else if selected {
                            &accent_soft_b
                        } else if hov {
                            &s2_b
                        } else {
                            &s1_b
                        },
                    );
                    self.stroke_round(
                        ctrl.rect,
                        6.0,
                        if selected {
                            &brand_b
                        } else if trimmed {
                            &trim_brd
                        } else if synth {
                            &synth_brd
                        } else {
                            &border_b
                        },
                        if selected { 1.6 } else { 1.0 },
                    );
                    let txt_col = if trimmed {
                        RgbaColor::from_hex(0xfca5a5, 0.88)
                    } else if synth {
                        RgbaColor::from_hex(0xfcd34d, 1.0)
                    } else if selected {
                        tokens.fg_emphasis
                    } else {
                        tokens.fg
                    };
                    self.draw_text(
                        &ctrl.label,
                        ctrl.rect,
                        11.5,
                        if selected {
                            DWRITE_FONT_WEIGHT_SEMI_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_NORMAL
                        },
                        FontFamilyKind::Ui,
                        TextAlignKind::Center,
                        txt_col,
                        &state.locale,
                    )?;
                    if trimmed {
                        let strike_y = ctrl.rect.y + ctrl.rect.height * 0.5;
                        self.d2d_context.DrawLine(
                            D2D_POINT_2F { x: ctrl.rect.x + 4.0, y: strike_y },
                            D2D_POINT_2F { x: ctrl.rect.x + ctrl.rect.width - 4.0, y: strike_y },
                            &trim_brd,
                            1.2,
                            None,
                        );
                    }
                }
                PanelControlKind::TextInput => {
                    let hov = is_hov(ctrl.rect);
                    self.fill_round(
                        ctrl.rect,
                        8.0,
                        if ctrl.active || hov { &s2_b } else { &s1_b },
                    );
                    self.stroke_round(
                        ctrl.rect,
                        8.0,
                        if ctrl.active { &brand_b } else { &border_b },
                        if ctrl.active { 1.5 } else { 1.0 },
                    );
                    let lbl_w = if ctrl.rect.width < 180.0 {
                        (ctrl.rect.width * 0.58).max(46.0)
                    } else {
                        112.0_f32.min(ctrl.rect.width * 0.36)
                    };
                    self.draw_text(
                        &ctrl.label,
                        RectF {
                            x: ctrl.rect.x + 10.0,
                            y: ctrl.rect.y,
                            width: lbl_w - 8.0,
                            height: ctrl.rect.height,
                        },
                        11.0,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.muted,
                        &state.locale,
                    )?;
                    let val_txt = if ctrl.active {
                        format!("{}|", ctrl.value_label)
                    } else {
                        ctrl.value_label.clone()
                    };
                    self.draw_text(
                        &val_txt,
                        RectF {
                            x: ctrl.rect.x + lbl_w,
                            y: ctrl.rect.y,
                            width: (ctrl.rect.width - lbl_w - 10.0).max(20.0),
                            height: ctrl.rect.height,
                        },
                        11.5,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::Mono,
                        if ctrl.rect.width < 180.0 {
                            TextAlignKind::Trailing
                        } else {
                            TextAlignKind::Natural
                        },
                        if ctrl.active {
                            tokens.fg_emphasis
                        } else {
                            tokens.fg
                        },
                        &state.locale,
                    )?;
                }
                PanelControlKind::KeycapRow => {
                    self.draw_text(
                        &ctrl.label,
                        RectF {
                            x: ctrl.rect.x + 2.0,
                            y: ctrl.rect.y,
                            width: (ctrl.rect.width * 0.56).max(80.0),
                            height: ctrl.rect.height,
                        },
                        12.0,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.fg,
                        &state.locale,
                    )?;
                    let parts: Vec<&str> = ctrl
                        .value_label
                        .split(" + ")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    let mut rx = ctrl.rect.x + ctrl.rect.width;
                    for (pi, part) in parts.iter().rev().enumerate() {
                        let kw = ((part.chars().count() as f32) * 7.4 + 14.0).clamp(24.0, 96.0);
                        rx -= kw;
                        let kr = RectF {
                            x: rx,
                            y: ctrl.rect.y + 2.0,
                            width: kw,
                            height: ctrl.rect.height - 4.0,
                        };
                        self.fill_round(
                            kr,
                            5.0,
                            if ctrl.active { &accent_soft_b } else { &s2_b },
                        );
                        self.stroke_round(
                            kr,
                            5.0,
                            if ctrl.active { &brand_b } else { &border_b },
                            1.0,
                        );
                        self.draw_text(
                            part,
                            kr,
                            10.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Mono,
                            TextAlignKind::Center,
                            tokens.fg_emphasis,
                            &state.locale,
                        )?;
                        if pi + 1 < parts.len() {
                            rx -= 12.0;
                            self.draw_text(
                                "+",
                                RectF { x: rx, y: ctrl.rect.y, width: 12.0, height: ctrl.rect.height },
                                10.5,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Center,
                                tokens.muted,
                                &state.locale,
                            )?;
                        }
                    }
                }
                PanelControlKind::LayoutPresetTile => {
                    let hov = is_hov(ctrl.rect);
                    self.fill_round(
                        ctrl.rect,
                        8.0,
                        if ctrl.active {
                            &accent_soft_b
                        } else if hov {
                            &s2_b
                        } else {
                            &s1_b
                        },
                    );
                    self.stroke_round(
                        ctrl.rect,
                        8.0,
                        if ctrl.active { &brand_b } else { &border_b },
                        if ctrl.active { 1.5 } else { 1.0 },
                    );
                    let scheme_r = RectF {
                        x: ctrl.rect.x + (ctrl.rect.width - 26.0) * 0.5,
                        y: ctrl.rect.y + 6.0,
                        width: 26.0,
                        height: 17.0,
                    };
                    let fg_col = if ctrl.active { tokens.brand } else { tokens.fg_2 };
                    let scheme_b = self.make_brush(fg_col)?;
                    self.stroke_round(scheme_r, 3.0, &scheme_b, 1.2);
                    if let ControlVisual::CamPreset(preset) = ctrl.visual {
                        match preset {
                            CamLayoutPreset::PictureInPicture => {
                                self.fill_round(
                                    RectF {
                                        x: scheme_r.x + 14.0,
                                        y: scheme_r.y + 8.0,
                                        width: 9.0,
                                        height: 6.5,
                                    },
                                    2.5,
                                    &scheme_b,
                                );
                            }
                            CamLayoutPreset::DualFrame => {
                                self.fill_round(
                                    RectF {
                                        x: scheme_r.x + 15.0,
                                        y: scheme_r.y + 2.5,
                                        width: 8.5,
                                        height: 12.0,
                                    },
                                    1.5,
                                    &scheme_b,
                                );
                            }
                            CamLayoutPreset::VerticalStack => {
                                self.fill_round(
                                    RectF {
                                        x: scheme_r.x + 2.5,
                                        y: scheme_r.y + 9.5,
                                        width: 21.0,
                                        height: 5.5,
                                    },
                                    1.5,
                                    &scheme_b,
                                );
                            }
                            CamLayoutPreset::CameraOnly => {
                                self.fill_round(
                                    RectF {
                                        x: scheme_r.x + 2.0,
                                        y: scheme_r.y + 2.0,
                                        width: scheme_r.width - 4.0,
                                        height: scheme_r.height - 4.0,
                                    },
                                    2.0,
                                    &scheme_b,
                                );
                            }
                            CamLayoutPreset::NoWebcam => {
                                self.d2d_context.DrawLine(
                                    D2D_POINT_2F { x: scheme_r.x + 4.0, y: scheme_r.y + 14.0 },
                                    D2D_POINT_2F { x: scheme_r.x + 22.0, y: scheme_r.y + 3.0 },
                                    &scheme_b,
                                    1.3,
                                    None,
                                );
                            }
                        }
                    }
                    self.draw_text(
                        &ctrl.label,
                        RectF {
                            x: ctrl.rect.x + 2.0,
                            y: ctrl.rect.y + 25.0,
                            width: ctrl.rect.width - 4.0,
                            height: 16.0,
                        },
                        9.8,
                        if ctrl.active {
                            DWRITE_FONT_WEIGHT_SEMI_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_MEDIUM
                        },
                        FontFamilyKind::Ui,
                        TextAlignKind::Center,
                        if ctrl.active { tokens.fg_emphasis } else { tokens.muted },
                        &state.locale,
                    )?;
                }
                PanelControlKind::CamBgModeTile => {
                    let hov = is_hov(ctrl.rect);
                    self.fill_round(
                        ctrl.rect,
                        8.0,
                        if ctrl.active {
                            &accent_soft_b
                        } else if hov {
                            &s2_b
                        } else {
                            &s1_b
                        },
                    );
                    self.stroke_round(
                        ctrl.rect,
                        8.0,
                        if ctrl.active { &brand_b } else { &border_b },
                        if ctrl.active { 1.5 } else { 1.0 },
                    );
                    let icon_col = if ctrl.active { tokens.brand } else { tokens.fg_2 };
                    let icon_b = self.make_brush(icon_col)?;
                    let box_r = RectF {
                        x: ctrl.rect.x + (ctrl.rect.width - 22.0) * 0.5,
                        y: ctrl.rect.y + 6.0,
                        width: 22.0,
                        height: 18.0,
                    };
                    if let ControlVisual::CamBgMode(mode) = ctrl.visual {
                        match mode {
                            CamBackgroundMode::None => {
                                self.stroke_round(box_r, 4.0, &icon_b, 1.25);
                                self.d2d_context.DrawLine(
                                    D2D_POINT_2F { x: box_r.x + 4.0, y: box_r.y + 14.0 },
                                    D2D_POINT_2F { x: box_r.x + 18.0, y: box_r.y + 4.0 },
                                    &icon_b,
                                    1.25,
                                    None,
                                );
                            }
                            CamBackgroundMode::Transparent => {
                                // Mini 4x3 transparency checkerboard + cutout silhouette dot
                                let dark_c = self.make_brush(RgbaColor::from_hex(0x334155, 0.9))?;
                                let light_c = self.make_brush(RgbaColor::from_hex(0x64748b, 0.9))?;
                                let cw = box_r.width / 4.0;
                                let ch = box_r.height / 3.0;
                                for r in 0..3 {
                                    for c in 0..4 {
                                        self.d2d_context.FillRectangle(
                                            &D2D_RECT_F {
                                                left: box_r.x + (c as f32) * cw,
                                                top: box_r.y + (r as f32) * ch,
                                                right: box_r.x + ((c + 1) as f32) * cw,
                                                bottom: box_r.y + ((r + 1) as f32) * ch,
                                            },
                                            if (r + c) % 2 == 0 { &dark_c } else { &light_c },
                                        );
                                    }
                                }
                                self.d2d_context.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: D2D_POINT_2F {
                                            x: box_r.x + box_r.width * 0.5,
                                            y: box_r.y + box_r.height * 0.48,
                                        },
                                        radiusX: 4.0,
                                        radiusY: 4.5,
                                    },
                                    &knob_b,
                                );
                            }
                            CamBackgroundMode::Blur => {
                                let outer = self.make_brush(icon_col.with_alpha(0.28))?;
                                self.fill_round(box_r, 4.0, &outer);
                                self.d2d_context.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: D2D_POINT_2F {
                                            x: box_r.x + box_r.width * 0.5,
                                            y: box_r.y + box_r.height * 0.5,
                                        },
                                        radiusX: 5.5,
                                        radiusY: 5.5,
                                    },
                                    &icon_b,
                                );
                            }
                            CamBackgroundMode::Custom => {
                                let hex_u32 = u32::from_str_radix(
                                    state.cam_custom_bg.trim_start_matches('#'),
                                    16,
                                )
                                .unwrap_or(0x10b981);
                                let cb = self.make_brush(RgbaColor::from_hex(hex_u32, 0.95))?;
                                self.fill_round(box_r, 4.0, &cb);
                                self.d2d_context.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: D2D_POINT_2F {
                                            x: box_r.x + box_r.width * 0.5,
                                            y: box_r.y + box_r.height * 0.5,
                                        },
                                        radiusX: 4.0,
                                        radiusY: 4.5,
                                    },
                                    &knob_b,
                                );
                            }
                        }
                    }
                    self.draw_text(
                        &ctrl.label,
                        RectF {
                            x: ctrl.rect.x + 2.0,
                            y: ctrl.rect.y + 26.0,
                            width: ctrl.rect.width - 4.0,
                            height: 16.0,
                        },
                        10.0,
                        if ctrl.active {
                            DWRITE_FONT_WEIGHT_SEMI_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_MEDIUM
                        },
                        FontFamilyKind::Ui,
                        TextAlignKind::Center,
                        if ctrl.active { tokens.fg_emphasis } else { tokens.muted },
                        &state.locale,
                    )?;
                }
                PanelControlKind::AnchorCell => {
                    let hov = is_hov(ctrl.rect);
                    self.fill_round(
                        ctrl.rect,
                        6.0,
                        if ctrl.active {
                            &accent_soft_b
                        } else if hov {
                            &s2_b
                        } else {
                            &s1_b
                        },
                    );
                    self.stroke_round(
                        ctrl.rect,
                        6.0,
                        if ctrl.active { &brand_b } else { &border_b },
                        if ctrl.active { 1.5 } else { 1.0 },
                    );
                    let (ax, ay) = if let ControlVisual::CamAnchor(anc) = ctrl.visual {
                        anc.fractions()
                    } else {
                        (0.5, 0.5)
                    };
                    let dot_x = ctrl.rect.x + 8.0 + ax * (ctrl.rect.width - 16.0);
                    let dot_y = ctrl.rect.y + 6.0 + ay * (ctrl.rect.height - 12.0);
                    let dot_b = self.make_brush(if ctrl.active { tokens.brand } else { tokens.muted })?;
                    self.d2d_context.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: dot_x, y: dot_y },
                            radiusX: if ctrl.active { 3.8 } else { 2.8 },
                            radiusY: if ctrl.active { 3.8 } else { 2.8 },
                        },
                        &dot_b,
                    );
                }
                PanelControlKind::WebcamFramingBox => {
                    self.draw_webcam_framing_widget(state, ctrl)?;
                }
            }
        }
        Ok(())
    }

    unsafe fn draw_webcam_framing_widget(
        &self,
        state: &EditorPilotState,
        ctrl: &crate::ui_model::PanelControl,
    ) -> Result<()> {
        let tokens = state.tokens();
        let r = ctrl.rect;
        // 16:9 simulated camera background reflecting active AI background mode
        match state.cam_bg_mode {
            CamBackgroundMode::Transparent => {
                let d_b = self.make_brush(RgbaColor::from_hex(0x1f2937, 1.0))?;
                let l_b = self.make_brush(RgbaColor::from_hex(0x334155, 1.0))?;
                let cols = 12_usize;
                let rows = 6_usize;
                let cw = r.width / cols as f32;
                let ch = r.height / rows as f32;
                for row in 0..rows {
                    for col in 0..cols {
                        self.d2d_context.FillRectangle(
                            &D2D_RECT_F {
                                left: r.x + (col as f32) * cw,
                                top: r.y + (row as f32) * ch,
                                right: r.x + ((col + 1) as f32) * cw,
                                bottom: r.y + ((row + 1) as f32) * ch,
                            },
                            if (row + col) % 2 == 0 { &d_b } else { &l_b },
                        );
                    }
                }
            }
            CamBackgroundMode::Blur => {
                let bg = self.make_brush(RgbaColor::from_hex(0x151e2c, 1.0))?;
                self.fill_round(r, 8.0, &bg);
                let halo1 = self.make_brush(RgbaColor::from_hex(0x38bdf8, 0.16))?;
                let halo2 = self.make_brush(RgbaColor::from_hex(0x818cf8, 0.12))?;
                self.d2d_context.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: r.x + r.width * 0.25, y: r.y + r.height * 0.35 },
                        radiusX: 36.0,
                        radiusY: 28.0,
                    },
                    &halo1,
                );
                self.d2d_context.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: r.x + r.width * 0.78, y: r.y + r.height * 0.65 },
                        radiusX: 34.0,
                        radiusY: 26.0,
                    },
                    &halo2,
                );
            }
            CamBackgroundMode::Custom => {
                let hex_u32 = u32::from_str_radix(state.cam_custom_bg.trim_start_matches('#'), 16)
                    .unwrap_or(0x10b981);
                let bg = self.make_brush(RgbaColor::from_hex(hex_u32, 0.92))?;
                self.fill_round(r, 8.0, &bg);
            }
            CamBackgroundMode::None => {
                let bg = self.make_brush(RgbaColor::from_hex(0x0b1018, 1.0))?;
                self.fill_round(r, 8.0, &bg);
            }
        }

        // Real webcam video frame inside WebcamFraming (falls back to stylized silhouette if absent)
        let webcam_src = state.doc.assets.iter().find_map(|a| {
            a.camera_track
                .as_ref()
                .filter(|c| c.visible && !c.source_path.trim().is_empty())
                .map(|c| (c.source_path.as_str(), c.offset_ms as f64 / 1000.0))
        });
        let mut drew_real_webcam = false;
        if let Some((cam_path, offset_sec)) = webcam_src {
            let wt = (state.timeline_sec - offset_sec).max(0.0);
            let mut cache = self.bitmap_cache.borrow_mut();
            if let Some(bmp) = cache.get_video_frame_bitmap(&self.d2d_context, cam_path, wt, 480, 270) {
                draw_fitted_frame_bitmap(&self.d2d_context, bmp, r, 8.0, 0, state.cam_mirror, true);
                if state.cam_bg_mode != CamBackgroundMode::None {
                    let tint = match state.cam_bg_mode {
                        CamBackgroundMode::Transparent => RgbaColor::from_hex(0x10b981, 0.14),
                        CamBackgroundMode::Blur => RgbaColor::from_hex(0x38bdf8, 0.14),
                        CamBackgroundMode::Custom => RgbaColor::from_hex(0x10b981, 0.16),
                        CamBackgroundMode::None => RgbaColor::from_hex(0x000000, 0.0),
                    };
                    let tint_b = self.make_brush(tint)?;
                    self.fill_round(r, 8.0, &tint_b);
                }
                drew_real_webcam = true;
            }
        }
        if !drew_real_webcam {
            // Camera subject silhouette fallback when no video file is decoded
            let mirror_dx = if state.cam_mirror { -10.0 } else { 10.0 };
            let cx = r.x + r.width * 0.5 + mirror_dx * 0.3;
            let cy = r.y + r.height * 0.56;
            let head_col = if state.cam_bg_mode == CamBackgroundMode::Custom {
                RgbaColor::from_hex(0x0f172a, 0.88)
            } else {
                RgbaColor::from_hex(0xe2e8f0, 0.92)
            };
            let subj_b = self.make_brush(head_col)?;
            self.d2d_context.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy - 16.0 },
                    radiusX: 14.0,
                    radiusY: 15.0,
                },
                &subj_b,
            );
            self.fill_round(
                RectF {
                    x: cx - 26.0,
                    y: cy + 3.0,
                    width: 52.0,
                    height: 36.0,
                },
                16.0,
                &subj_b,
            );
        }

        let [nx, ny, nw, nh] = webcam_crop_region_from_framing(
            state.cam_crop_size,
            state.cam_crop_pan_x,
            state.cam_crop_pan_y,
        );
        let crop_r = RectF {
            x: r.x + nx * r.width,
            y: r.y + ny * r.height,
            width: (nw * r.width).max(16.0),
            height: (nh * r.height).max(10.0),
        };
        let hover_handle = state
            .hover_point
            .and_then(|(hx, hy)| hit_test_crop_handles(crop_r, hx, hy, true));
        let active_handle = match state.active_drag {
            Some(ActiveDrag::WebcamFraming { handle, .. }) => Some(handle),
            _ => hover_handle,
        };
        self.draw_crop_box_overlay(r, crop_r, active_handle, true, None)?;

        let border_b = self.make_brush(tokens.border)?;
        self.stroke_round(r, 8.0, &border_b, 1.0);

        // Hint pill at bottom of WebcamFraming box
        let hint_r = RectF {
            x: r.x + 6.0,
            y: r.y + r.height - 19.0,
            width: (r.width - 12.0).max(40.0),
            height: 15.0,
        };
        let hint_bg = self.make_brush(RgbaColor::from_hex(0x05070b, 0.72))?;
        self.fill_round(hint_r, 4.0, &hint_bg);
        self.draw_text(
            &ctrl.label,
            hint_r,
            9.2,
            DWRITE_FONT_WEIGHT_NORMAL,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            RgbaColor::from_hex(0xcbd5e1, 0.96),
            &state.locale,
        )?;
        Ok(())
    }

    unsafe fn draw_crop_box_overlay(
        &self,
        outer: RectF,
        crop: RectF,
        active_handle: Option<CropHandleKind>,
        corners_only: bool,
        badge_text: Option<&str>,
    ) -> Result<()> {
        let scrim_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.60))?;
        // Top, bottom, left, right scrim strips outside crop rectangle
        if crop.y > outer.y {
            self.d2d_context.FillRectangle(
                &D2D_RECT_F {
                    left: outer.x,
                    top: outer.y,
                    right: outer.x + outer.width,
                    bottom: crop.y,
                },
                &scrim_b,
            );
        }
        if crop.y + crop.height < outer.y + outer.height {
            self.d2d_context.FillRectangle(
                &D2D_RECT_F {
                    left: outer.x,
                    top: crop.y + crop.height,
                    right: outer.x + outer.width,
                    bottom: outer.y + outer.height,
                },
                &scrim_b,
            );
        }
        if crop.x > outer.x {
            self.d2d_context.FillRectangle(
                &D2D_RECT_F {
                    left: outer.x,
                    top: crop.y,
                    right: crop.x,
                    bottom: crop.y + crop.height,
                },
                &scrim_b,
            );
        }
        if crop.x + crop.width < outer.x + outer.width {
            self.d2d_context.FillRectangle(
                &D2D_RECT_F {
                    left: crop.x + crop.width,
                    top: crop.y,
                    right: outer.x + outer.width,
                    bottom: crop.y + crop.height,
                },
                &scrim_b,
            );
        }

        // Subtle rule-of-thirds grid inside active crop
        if !corners_only {
            let grid_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.16))?;
            for k in [1.0_f32 / 3.0, 2.0 / 3.0] {
                let gx = crop.x + crop.width * k;
                self.d2d_context.DrawLine(
                    D2D_POINT_2F { x: gx, y: crop.y },
                    D2D_POINT_2F { x: gx, y: crop.y + crop.height },
                    &grid_b,
                    0.8,
                    None,
                );
                let gy = crop.y + crop.height * k;
                self.d2d_context.DrawLine(
                    D2D_POINT_2F { x: crop.x, y: gy },
                    D2D_POINT_2F { x: crop.x + crop.width, y: gy },
                    &grid_b,
                    0.8,
                    None,
                );
            }
        }

        // Crisp 1.5px white border
        let white_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.92))?;
        let active_b = self.make_brush(RgbaColor::from_hex(0x10b981, 1.0))?;
        self.d2d_context
            .DrawRectangle(&d2d_rect(crop), &white_b, 1.5, None);

        // 4 Corner L-brackets
        let leg = if corners_only {
            11.0_f32.min(crop.width * 0.3).min(crop.height * 0.3)
        } else {
            16.0_f32.min(crop.width * 0.3).min(crop.height * 0.3)
        };
        let x1 = crop.x;
        let y1 = crop.y;
        let x2 = crop.x + crop.width;
        let y2 = crop.y + crop.height;
        let draw_corner = |kind: CropHandleKind, cx: f32, cy: f32, dx: f32, dy: f32| {
            let b = if active_handle == Some(kind) { &active_b } else { &white_b };
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: cx, y: cy },
                D2D_POINT_2F { x: cx + dx * leg, y: cy },
                b,
                3.0,
                None,
            );
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: cx, y: cy },
                D2D_POINT_2F { x: cx, y: cy + dy * leg },
                b,
                3.0,
                None,
            );
        };
        draw_corner(CropHandleKind::Nw, x1, y1, 1.0, 1.0);
        draw_corner(CropHandleKind::Ne, x2, y1, -1.0, 1.0);
        draw_corner(CropHandleKind::Sw, x1, y2, 1.0, -1.0);
        draw_corner(CropHandleKind::Se, x2, y2, -1.0, -1.0);

        // 4 Centered Edge Bars (for EditClip full 8-handle crop)
        if !corners_only {
            let bar_len_x = 24.0_f32.min((crop.width - 28.0).max(8.0));
            let bar_len_y = 24.0_f32.min((crop.height - 28.0).max(8.0));
            for (kind, br) in [
                (
                    CropHandleKind::N,
                    RectF { x: (x1 + x2 - bar_len_x) * 0.5, y: y1 - 2.0, width: bar_len_x, height: 4.0 },
                ),
                (
                    CropHandleKind::S,
                    RectF { x: (x1 + x2 - bar_len_x) * 0.5, y: y2 - 2.0, width: bar_len_x, height: 4.0 },
                ),
                (
                    CropHandleKind::W,
                    RectF { x: x1 - 2.0, y: (y1 + y2 - bar_len_y) * 0.5, width: 4.0, height: bar_len_y },
                ),
                (
                    CropHandleKind::E,
                    RectF { x: x2 - 2.0, y: (y1 + y2 - bar_len_y) * 0.5, width: 4.0, height: bar_len_y },
                ),
            ] {
                let b = if active_handle == Some(kind) { &active_b } else { &white_b };
                self.fill_round(br, 2.0, b);
            }
        }

        if let Some(badge) = badge_text {
            let bw = (badge.len() as f32 * 6.5 + 16.0).clamp(72.0, crop.width - 12.0);
            if bw >= 52.0 && crop.height >= 28.0 {
                let br = RectF {
                    x: crop.x + 8.0,
                    y: crop.y + 8.0,
                    width: bw,
                    height: 18.0,
                };
                let bbg = self.make_brush(RgbaColor::from_hex(0x05070b, 0.80))?;
                self.fill_round(br, 5.0, &bbg);
                self.draw_text(
                    badge,
                    br,
                    10.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Mono,
                    TextAlignKind::Center,
                    RgbaColor::from_hex(0xf8fafc, 1.0),
                    "en",
                )?;
            }
        }
        Ok(())
    }

    unsafe fn draw_edit_clip_canvas(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
    ) -> Result<()> {
        let tokens = state.tokens();
        let Some(pv) = layout.edit_clip_preview_rect else {
            return Ok(());
        };
        // 1. Dark letterboxed clip preview stage
        let pv_bg = self.make_brush(RgbaColor::from_hex(0x070a0f, 1.0))?;
        let pv_card = self.make_brush(RgbaColor::from_hex(0x131b26, 1.0))?;
        let pv_inner = self.make_brush(RgbaColor::from_hex(0x1b2636, 0.96))?;
        let pv_brd = self.make_brush(tokens.border_hi)?;
        self.fill_round(pv, 10.0, &pv_bg);
        self.stroke_round(pv, 10.0, &pv_brd, 1.0);

        // Real decoded video frame inside `pv` (falls back to schematic window only if unavailable)
        let active_clip_path = state
            .editing_clip_id
            .as_deref()
            .and_then(|cid| state.doc.timeline.clips.iter().find(|c| c.id == cid))
            .or_else(|| state.doc.timeline.clips.first())
            .and_then(|c| state.doc.assets.iter().find(|a| a.id == c.asset_id))
            .map(|a| a.original_path.as_str());
        let mut drew_real_frame = false;
        if let Some(vid_path) = active_clip_path {
            let mut cache = self.bitmap_cache.borrow_mut();
            if let Some(bmp) = cache.get_video_frame_bitmap(
                &self.d2d_context,
                vid_path,
                state.edit_clip_playhead_sec,
                960,
                540,
            ) {
                draw_fitted_frame_bitmap(
                    &self.d2d_context,
                    bmp,
                    pv,
                    8.0,
                    state.edit_clip_rotation_deg.into(),
                    false,
                    false,
                );
                drew_real_frame = true;
            }
        }
        if !drew_real_frame {
            // Simulated video frame fallback when no file video frame could be decoded
            let frame_pad = 8.0_f32;
            let frame_r = RectF {
                x: pv.x + frame_pad,
                y: pv.y + frame_pad,
                width: (pv.width - frame_pad * 2.0).max(24.0),
                height: (pv.height - frame_pad * 2.0).max(24.0),
            };
            self.fill_round(frame_r, 6.0, &pv_card);
            let hdr_y = if state.edit_clip_rotation_deg == 180 {
                frame_r.y + frame_r.height - 22.0
            } else {
                frame_r.y
            };
            self.fill_round(
                RectF { x: frame_r.x, y: hdr_y, width: frame_r.width, height: 22.0 },
                4.0,
                &pv_inner,
            );
            for (i, hex) in [0xff5f57_u32, 0xfebc2e, 0x28c840].iter().enumerate() {
                let b = self.make_brush(RgbaColor::from_hex(*hex, 0.9))?;
                self.d2d_context.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: frame_r.x + 12.0 + (i as f32) * 11.0,
                            y: hdr_y + 11.0,
                        },
                        radiusX: 3.5,
                        radiusY: 3.5,
                    },
                    &b,
                );
            }
            let body_y = if state.edit_clip_rotation_deg == 180 {
                frame_r.y + 12.0
            } else {
                frame_r.y + 34.0
            };
            let card_box = RectF {
                x: frame_r.x + frame_r.width * 0.14,
                y: body_y,
                width: frame_r.width * 0.72,
                height: (frame_r.height - 48.0).max(48.0),
            };
            self.fill_round(card_box, 8.0, &pv_inner);
            let clip_lbl = state
                .editing_clip_id
                .as_deref()
                .unwrap_or("clip");
            self.draw_text(
                &format!(
                    "{} · {} · {}°",
                    clip_lbl,
                    format_timecode(state.edit_clip_playhead_sec),
                    state.edit_clip_rotation_deg
                ),
                card_box,
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Mono,
                TextAlignKind::Center,
                RgbaColor::from_hex(0xe2e8f0, 0.92),
                &state.locale,
            )?;
        }

        // 2. Interactive 8-handle Crop Overlay inside `pv`
        if let Some(crop_r) = layout.edit_clip_crop_rect {
            let active_handle = match state.active_drag {
                Some(ActiveDrag::EditClipCrop { handle, .. }) => Some(handle),
                _ => state
                    .hover_point
                    .and_then(|(hx, hy)| hit_test_crop_handles(crop_r, hx, hy, false)),
            };
            let px_w = (state.edit_clip_crop_w * (state.edit_clip_video_w.max(1) as f32))
                .round()
                .max(1.0) as i32;
            let px_h = (state.edit_clip_crop_h * (state.edit_clip_video_h.max(1) as f32))
                .round()
                .max(1.0) as i32;
            let badge = format!("{px_w} × {px_h}");
            self.draw_crop_box_overlay(pv, crop_r, active_handle, false, Some(&badge))?;
        }

        // 3. Interactive Visual Trim Track (`styles.editClipTrack`)
        if let Some(tr) = layout.edit_clip_trim_track_rect {
            let s1_b = self.make_brush(tokens.surface_1)?;
            let groove_b = self.make_brush(RgbaColor::from_hex(0x0b0f16, 1.0))?;
            let excl_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.56))?;
            let kept_b = self.make_brush(tokens.brand.with_alpha(0.24))?;
            let brand_b = self.make_brush(tokens.brand)?;
            let knob_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.95))?;

            self.fill_round(tr, 8.0, &groove_b);
            self.stroke_round(tr, 8.0, &pv_brd, 1.0);

            let orig = state.edit_clip_orig_dur_sec.max(0.5);
            let sf = (state.edit_clip_source_start_sec / orig).clamp(0.0, 1.0) as f32;
            let ef = (state.edit_clip_source_end_sec / orig).clamp(0.0, 1.0) as f32;
            let pf = (state.edit_clip_playhead_sec / orig).clamp(0.0, 1.0) as f32;

            let sx = tr.x + sf * tr.width;
            let ex = tr.x + ef * tr.width;
            let px = tr.x + pf * tr.width;

            // Subtle time ticks inside groove
            for i in 1..10 {
                let tx = tr.x + (i as f32 / 10.0) * tr.width;
                self.d2d_context.DrawLine(
                    D2D_POINT_2F { x: tx, y: tr.y + tr.height - 9.0 },
                    D2D_POINT_2F { x: tx, y: tr.y + tr.height - 2.0 },
                    &s1_b,
                    1.0,
                    None,
                );
            }

            // Excluded trim bands before `start` and after `end`
            if sx > tr.x + 2.0 {
                self.fill_round(
                    RectF { x: tr.x, y: tr.y, width: sx - tr.x, height: tr.height },
                    6.0,
                    &excl_b,
                );
            }
            if ex < tr.x + tr.width - 2.0 {
                self.fill_round(
                    RectF {
                        x: ex,
                        y: tr.y,
                        width: tr.x + tr.width - ex,
                        height: tr.height,
                    },
                    6.0,
                    &excl_b,
                );
            }

            // Highlighted emerald kept range + top/bottom border
            let kept_r = RectF {
                x: sx,
                y: tr.y + 1.0,
                width: (ex - sx).max(8.0),
                height: tr.height - 2.0,
            };
            self.fill_round(kept_r, 4.0, &kept_b);
            self.stroke_round(kept_r, 4.0, &brand_b, 1.5);

            // Draggable Start & End grips (with highlight when hovered/dragged)
            let trim_hover = state.hover_point.and_then(|(hx, hy)| {
                hit_test_edit_clip_trim(
                    tr,
                    state.edit_clip_source_start_sec,
                    state.edit_clip_source_end_sec,
                    orig,
                    hx,
                    hy,
                )
            });
            let active_trim = match state.active_drag {
                Some(ActiveDrag::EditClipTrim { handle, .. }) => Some(handle),
                _ => trim_hover,
            };
            for (kind, gx) in [
                (EditClipTrimHandle::Start, sx - 5.0),
                (EditClipTrimHandle::End, ex - 5.0),
            ] {
                let is_hi = active_trim == Some(kind);
                let grip_r = RectF {
                    x: gx.clamp(tr.x - 4.0, tr.x + tr.width - 6.0),
                    y: tr.y + 2.0,
                    width: 10.0,
                    height: tr.height - 4.0,
                };
                self.fill_round(
                    grip_r,
                    4.0,
                    if is_hi { &knob_b } else { &brand_b },
                );
                let tick_col = if is_hi { tokens.accent_on } else { tokens.fg_emphasis };
                let tick_b = self.make_brush(tick_col)?;
                self.d2d_context.DrawLine(
                    D2D_POINT_2F { x: grip_r.x + 5.0, y: grip_r.y + 8.0 },
                    D2D_POINT_2F { x: grip_r.x + 5.0, y: grip_r.y + grip_r.height - 8.0 },
                    &tick_b,
                    1.5,
                    None,
                );
            }

            // White playhead needle at `edit_clip_playhead_sec`
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: px, y: tr.y + 1.0 },
                D2D_POINT_2F { x: px, y: tr.y + tr.height - 1.0 },
                &knob_b,
                2.0,
                None,
            );
            self.d2d_context.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: px, y: tr.y + 4.0 },
                    radiusX: 3.5,
                    radiusY: 3.5,
                },
                &knob_b,
            );
        }
        Ok(())
    }

    unsafe fn draw_media_stage(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
    ) -> Result<()> {
        let tokens = state.tokens();
        let s1_b = self.make_brush(tokens.surface_1)?;
        let surface_b = self.make_brush(tokens.surface)?;
        let border_b = self.make_brush(tokens.border)?;
        let warn_b = self.make_brush(tokens.warn)?;

        // Search box
        self.fill_round(layout.media_search_rect, 10.0, &s1_b);
        self.stroke_round(layout.media_search_rect, 10.0, &border_b, 1.0);
        self.draw_vec_icon(VectorIcon::Search,
            layout.media_search_rect.x + 18.0,
            layout.media_search_rect.y + 18.0,
            15.0,
            tokens.muted,
        );
        self.draw_text(
            state.tr("editor.mediaStage.searchPlaceholder", "Search media..."),
            RectF {
                x: layout.media_search_rect.x + 34.0,
                y: layout.media_search_rect.y,
                width: layout.media_search_rect.width - 44.0,
                height: layout.media_search_rect.height,
            },
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            tokens.muted,
            &state.locale,
        )?;

        // Asset cards
        for (idx, (id, label, card)) in layout.media_cards.iter().enumerate() {
            let selected = state.selected_id.as_deref() == Some(id.as_str());
            self.fill_round(*card, 12.0, &surface_b);
            let thumb = RectF {
                x: card.x + 1.0,
                y: card.y + 1.0,
                width: card.width - 2.0,
                height: 88.0,
            };
            let grad_hex = [0xfb7185_u32, 0x10b981, 0xfbbf24, 0x38bdf8][idx % 4];
            let thumb_b = self.make_brush(RgbaColor::from_hex(grad_hex, 0.92))?;
            self.fill_round(thumb, 11.0, &thumb_b);
            self.draw_vec_icon(VectorIcon::Film,
                thumb.x + thumb.width * 0.5,
                thumb.y + thumb.height * 0.5,
                26.0,
                RgbaColor::from_hex(0xffffff, 0.95),
            );
            let brd = if selected {
                self.make_brush(tokens.brand)?
            } else {
                self.make_brush(tokens.border)?
            };
            self.stroke_round(*card, 12.0, &brd, if selected { 1.5 } else { 1.0 });

            self.draw_text(
                label,
                RectF {
                    x: card.x + 12.0,
                    y: card.y + 96.0,
                    width: card.width - 34.0,
                    height: 20.0,
                },
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            let meta = state
                .doc
                .assets
                .iter()
                .find(|a| a.id == *id)
                .map(|a| {
                    let dur_s = a.duration_sec.map(format_timecode).unwrap_or_else(|| "0:00.0".into());
                    if let Some(sz) = a.size_bytes {
                        let mb = (sz as f64 / (1024.0 * 1024.0)).max(0.1);
                        if mb >= 10.0 {
                            format!("{dur_s} · {:.0} MB", mb)
                        } else {
                            format!("{dur_s} · {:.1} MB", mb)
                        }
                    } else {
                        dur_s
                    }
                })
                .unwrap_or_else(|| "0:00.0".into());
            self.draw_text(
                &meta,
                RectF {
                    x: card.x + 12.0,
                    y: card.y + 116.0,
                    width: card.width - 24.0,
                    height: 16.0,
                },
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                FontFamilyKind::Mono,
                TextAlignKind::Natural,
                tokens.muted,
                &state.locale,
            )?;
            if state.doc.transcript.is_some() || !state.doc.transcripts.is_empty() {
                let badge_r = RectF {
                    x: card.x + 12.0,
                    y: card.y + card.height - 20.0,
                    width: 102.0,
                    height: 15.0,
                };
                let tr_bg = self.make_brush(tokens.accent_soft)?;
                self.fill_round(badge_r, 4.0, &tr_bg);
                self.draw_text(
                    state.tr("editor.mediaStage.transcriptReady", "Transcript ready"),
                    badge_r,
                    9.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Center,
                    tokens.brand,
                    &state.locale,
                )?;
            } else {
                self.d2d_context.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: card.x + card.width - 14.0,
                            y: card.y + 116.0,
                        },
                        radiusX: 4.0,
                        radiusY: 4.0,
                    },
                    &warn_b,
                );
            }
        }

        // Import media dashed dropzone button
        self.fill_round(layout.media_import_btn, 10.0, &s1_b);
        self.stroke_round(layout.media_import_btn, 10.0, &border_b, 1.0);
        self.draw_text(
            &format!("+  {}", state.tr("editor.mediaStage.importMedia", "Import media")),
            layout.media_import_btn,
            13.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            tokens.fg_2,
            &state.locale,
        )?;
        self.draw_text(
            state.tr(
                "editor.mediaStage.hint",
                "Drag & drop videos or click Import media to add clips to your project.",
            ),
            RectF {
                x: layout.media_import_btn.x,
                y: layout.media_import_btn.y + layout.media_import_btn.height + 10.0,
                width: layout.media_import_btn.width,
                height: 20.0,
            },
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            tokens.muted,
            &state.locale,
        )?;
        Ok(())
    }

    unsafe fn draw_rec_stage(&self, state: &EditorPilotState, layout: &EditorLayout) -> Result<()> {
        let tokens = state.tokens();
        let surface_b = self.make_brush(tokens.surface)?;
        let s1_b = self.make_brush(tokens.surface_1)?;
        let s2_b = self.make_brush(tokens.surface_2)?;
        let border_b = self.make_brush(tokens.border)?;
        let brand_b = self.make_brush(tokens.brand)?;
        let danger_b = self.make_brush(tokens.danger)?;

        // Source / Camera preview card
        self.fill_round(layout.rec_preview_rect, 14.0, &s1_b);
        self.stroke_round(layout.rec_preview_rect, 14.0, &border_b, 1.0);
        self.draw_vec_icon(VectorIcon::Monitor,
            layout.rec_preview_rect.x + layout.rec_preview_rect.width * 0.5,
            layout.rec_preview_rect.y + layout.rec_preview_rect.height * 0.44,
            42.0,
            tokens.muted,
        );
        let source_pill = layout.rec_source_pill;
        self.fill_round(source_pill, 14.0, &surface_b);
        self.stroke_round(source_pill, 14.0, &border_b, 1.0);
        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: source_pill.x + 14.0,
                    y: source_pill.y + 14.0,
                },
                radiusX: 4.0,
                radiusY: 4.0,
            },
            &danger_b,
        );
        let source_text = state
            .rec_sources
            .get(state.rec_source_idx)
            .map(|s| s.label.as_str())
            .unwrap_or_else(|| state.tr("editor.rec.selectSource", "Choose what to record"));
        self.draw_text(
            source_text,
            RectF {
                x: source_pill.x + 24.0,
                y: source_pill.y,
                width: source_pill.width - 32.0,
                height: source_pill.height,
            },
            11.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            tokens.fg,
            &state.locale,
        )?;
        self.draw_text(
            state.tr("editor.rec.turnOnCameraHint", "Turn on camera for a live preview"),
            RectF {
                x: layout.rec_preview_rect.x + 20.0,
                y: layout.rec_preview_rect.y + layout.rec_preview_rect.height * 0.58,
                width: layout.rec_preview_rect.width - 40.0,
                height: 24.0,
            },
            12.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            tokens.muted,
            &state.locale,
        )?;
        if state.rec_mic {
            let meter_w = (layout.rec_preview_rect.width * 0.44).clamp(120.0, 240.0);
            let meter_bg = RectF {
                x: layout.rec_preview_rect.x + (layout.rec_preview_rect.width - meter_w) * 0.5,
                y: layout.rec_preview_rect.y + layout.rec_preview_rect.height - 24.0,
                width: meter_w,
                height: 7.0,
            };
            self.fill_round(meter_bg, 3.5, &s2_b);
            let fill_w = (meter_w * state.rec_mic_level.clamp(0.0, 1.0)).max(0.0);
            if fill_w > 1.0 {
                self.fill_round(
                    RectF { x: meter_bg.x, y: meter_bg.y, width: fill_w, height: meter_bg.height },
                    3.5,
                    &brand_b,
                );
            }
        }
        if let Some(rem) = state.rec_countdown_remaining {
            let badge = RectF {
                x: layout.rec_preview_rect.x + (layout.rec_preview_rect.width - 78.0) * 0.5,
                y: layout.rec_preview_rect.y + (layout.rec_preview_rect.height - 78.0) * 0.5,
                width: 78.0,
                height: 78.0,
            };
            let bg = self.make_brush(RgbaColor::from_hex(0x05070a, 0.85))?;
            self.fill_round(badge, 39.0, &bg);
            self.stroke_round(badge, 39.0, &brand_b, 2.0);
            self.draw_text(
                &rem.to_string(),
                badge,
                32.0,
                DWRITE_FONT_WEIGHT_BOLD,
                FontFamilyKind::Mono,
                TextAlignKind::Center,
                tokens.fg_emphasis,
                &state.locale,
            )?;
        }

        // Right pre-flight settings card
        self.fill_round(layout.rec_settings_card, 14.0, &surface_b);
        self.stroke_round(layout.rec_settings_card, 14.0, &border_b, 1.0);
        self.draw_panel_controls(state, &layout.inspector_controls)?;

        // Chantier 1 two-button bottom cluster (`Add to current project` + `New recording` + `Cancel`)
        self.fill_round(layout.rec_add_to_project_btn, 10.0, &brand_b);
        self.draw_text(
            state.tr_bi("editor.rec.addToProject", "Add to current project", "Ajouter à ce projet"),
            layout.rec_add_to_project_btn,
            12.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            tokens.accent_on,
            &state.locale,
        )?;
        self.fill_round(layout.rec_new_recording_btn, 10.0, &s2_b);
        self.stroke_round(layout.rec_new_recording_btn, 10.0, &border_b, 1.0);
        self.draw_text(
            state.tr("editor.rec.startRecording", "New recording"),
            layout.rec_new_recording_btn,
            12.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            tokens.fg,
            &state.locale,
        )?;
        self.fill_round(layout.rec_cancel_btn, 10.0, &s1_b);
        self.draw_text(
            state.tr("editor.rec.cancel", "Cancel"),
            layout.rec_cancel_btn,
            12.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            tokens.muted,
            &state.locale,
        )?;
        Ok(())
    }

    unsafe fn draw_timeline_dock(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
    ) -> Result<()> {
        let tokens = state.tokens();
        let hover = state.hover_point;
        let is_hov = |r: RectF| hover.is_some_and(|(hx, hy)| r.contains(hx, hy));

        let surface_b = self.make_brush(tokens.surface)?;
        let s1_b = self.make_brush(tokens.surface_1)?;
        let s2_b = self.make_brush(tokens.surface_2)?;
        let border_b = self.make_brush(tokens.border)?;
        let playhead_b = self.make_brush(tokens.playhead)?;
        let zoom_b = self.make_brush(tokens.zoom)?;
        let ann_b = self.make_brush(tokens.annotation)?;
        let speed_b = self.make_brush(tokens.speed)?;
        let danger_b = self.make_brush(tokens.danger)?;
        let play_circle_b = self.make_brush(tokens.fg_emphasis)?;
        let tick_b = self.make_brush(tokens.border_hi)?;

        self.d2d_context
            .FillRectangle(&d2d_rect(layout.timeline_dock), &surface_b);
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: 0.0, y: layout.timeline_dock.y },
            D2D_POINT_2F { x: layout.width, y: layout.timeline_dock.y },
            &border_b,
            1.0,
            None,
        );

        if state.mode == EditorWorkspaceMode::Edit {
            // Left Timeline Tool Icons matching V4Timeline.tsx (with 2 subtle vertical separators)
            for (idx, &(kind, rect)) in layout.timeline_tools.iter().enumerate() {
                if idx == 1 || idx == 8 {
                    let sx = if layout.rtl {
                        rect.x + rect.width + 5.0
                    } else {
                        rect.x - 5.0
                    };
                    self.d2d_context.DrawLine(
                        D2D_POINT_2F { x: sx, y: rect.y + 5.0 },
                        D2D_POINT_2F { x: sx, y: rect.y + rect.height - 5.0 },
                        &border_b,
                        1.0,
                        None,
                    );
                }
                let active = kind == TimelineToolKind::AutoFocusAll && state.auto_focus_all;
                if active {
                    let soft = self.make_brush(tokens.accent_soft)?;
                    self.fill_round(rect, 7.0, &soft);
                } else if is_hov(rect) {
                    self.fill_round(rect, 7.0, &s2_b);
                }
                let icon = match kind {
                    TimelineToolKind::AutoEnhance => VectorIcon::Wand2,
                    TimelineToolKind::AddTrim => VectorIcon::Scissors,
                    TimelineToolKind::AddAnnotation => VectorIcon::MessageSquare,
                    TimelineToolKind::AddAudio => VectorIcon::AudioLines,
                    TimelineToolKind::AddSpeed => VectorIcon::Clock,
                    TimelineToolKind::AddZoom => VectorIcon::ZoomIn,
                    TimelineToolKind::AutoFocusAll => VectorIcon::Crosshair,
                    TimelineToolKind::SplitClip => VectorIcon::PanelsTopLeft,
                    TimelineToolKind::ClearTimeline => VectorIcon::Eraser,
                };
                self.draw_vec_icon(
                    icon,
                    rect.x + rect.width * 0.5,
                    rect.y + rect.height * 0.5,
                    15.0,
                    if active { tokens.brand } else { tokens.muted },
                );
            }

            // Center Transport: White Circular Filled Play/Pause + Monospace Timecode
            self.d2d_context.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: layout.transport_play_btn.x + layout.transport_play_btn.width * 0.5,
                        y: layout.transport_play_btn.y + layout.transport_play_btn.height * 0.5,
                    },
                    radiusX: 15.0,
                    radiusY: 15.0,
                },
                &play_circle_b,
            );
            self.draw_vec_icon_filled(
                if state.playing {
                    VectorIcon::Pause
                } else {
                    VectorIcon::Play
                },
                layout.transport_play_btn.x + layout.transport_play_btn.width * 0.5
                    + if state.playing { 0.0 } else { 1.0 },
                layout.transport_play_btn.y + layout.transport_play_btn.height * 0.5,
                13.5,
                tokens.bg,
            );

            let total_dur = raw_timeline_duration_sec(&state.doc).max(1.0);
            let tc = format_timecode_pair(state.timeline_sec, total_dur);
            self.draw_text(
                &tc,
                layout.transport_timecode_rect,
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Mono,
                TextAlignKind::Natural,
                tokens.fg,
                &state.locale,
            )?;

            // Right Timeline Shortcut Hints: `Shift+Scroll Pan`  `Ctrl+Scroll Zoom` (right-to-left)
            if layout.width > 900.0 && !layout.rtl {
                let hint_y = layout.timeline_dock.y + 11.0;
                let zoom_lbl_w = 34.0_f32;
                let kbd_ctrl_w = 74.0_f32;
                let pan_lbl_w = 24.0_f32;
                let kbd_shift_w = 80.0_f32;
                let right_edge = layout.width - 14.0;

                let zoom_lbl_rect = RectF {
                    x: right_edge - zoom_lbl_w,
                    y: hint_y,
                    width: zoom_lbl_w,
                    height: 18.0,
                };
                let kbd_ctrl = RectF {
                    x: zoom_lbl_rect.x - 4.0 - kbd_ctrl_w,
                    y: hint_y,
                    width: kbd_ctrl_w,
                    height: 18.0,
                };
                let pan_lbl_rect = RectF {
                    x: kbd_ctrl.x - 10.0 - pan_lbl_w,
                    y: hint_y,
                    width: pan_lbl_w,
                    height: 18.0,
                };
                let kbd_shift = RectF {
                    x: pan_lbl_rect.x - 4.0 - kbd_shift_w,
                    y: hint_y,
                    width: kbd_shift_w,
                    height: 18.0,
                };

                self.fill_round(kbd_shift, 4.0, &s2_b);
                self.stroke_round(kbd_shift, 4.0, &border_b, 1.0);
                self.draw_text(
                    "Shift+Scroll",
                    kbd_shift,
                    9.5,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    FontFamilyKind::Mono,
                    TextAlignKind::Center,
                    tokens.fg_2,
                    &state.locale,
                )?;
                self.draw_text(
                    state.tr("timeline.labels.pan", "Pan"),
                    pan_lbl_rect,
                    10.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.muted,
                    &state.locale,
                )?;
                self.fill_round(kbd_ctrl, 4.0, &s2_b);
                self.stroke_round(kbd_ctrl, 4.0, &border_b, 1.0);
                self.draw_text(
                    "Ctrl+Scroll",
                    kbd_ctrl,
                    9.5,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    FontFamilyKind::Mono,
                    TextAlignKind::Center,
                    tokens.fg_2,
                    &state.locale,
                )?;
                self.draw_text(
                    state.tr("timeline.labels.zoom", "Zoom"),
                    zoom_lbl_rect,
                    10.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.muted,
                    &state.locale,
                )?;
            }
        } else {
            self.draw_text(
                state.tr("timeline.toolbar.arrangeClips", "Arrange clips"),
                RectF {
                    x: 16.0,
                    y: layout.timeline_dock.y + 8.0,
                    width: layout.width - 32.0,
                    height: 24.0,
                },
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                tokens.fg_emphasis,
                &state.locale,
            )?;
        }

        // Graduated Time Ruler (`scrub_track`) respecting zoom & pan
        let total_dur = raw_timeline_duration_sec(&state.doc).max(1.0);
        let vis_span = (total_dur / (state.timeline_zoom.max(1.0) as f64)).max(0.25);
        let max_scroll_s = (total_dur - vis_span).max(0.0);
        let scroll_s = (state.timeline_scroll_x as f64).clamp(0.0, max_scroll_s);
        let major_step = if vis_span <= 5.0 {
            0.25
        } else if vis_span <= 16.0 {
            0.5
        } else if vis_span <= 45.0 {
            2.0
        } else {
            5.0
        };
        let minor_count = 5;
        let minor_step = major_step / (minor_count as f64);
        let start_step = (scroll_s / minor_step).floor() as i32;
        let end_step = ((scroll_s + vis_span) / minor_step).ceil() as i32;
        for step in start_step.max(0)..=end_step {
            let t = (step as f64) * minor_step;
            if t < scroll_s - 0.001 || t > scroll_s + vis_span + 0.001 {
                continue;
            }
            let f = ((t - scroll_s) / vis_span).clamp(0.0, 1.0) as f32;
            let tx = if layout.rtl {
                layout.scrub_track.x + (1.0 - f) * layout.scrub_track.width
            } else {
                layout.scrub_track.x + f * layout.scrub_track.width
            };
            let is_major = step % minor_count == 0;
            let tick_h = if is_major { 8.0 } else { 4.0 };
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: tx, y: layout.scrub_track.y },
                D2D_POINT_2F { x: tx, y: layout.scrub_track.y + tick_h },
                &tick_b,
                1.0,
                None,
            );
            if is_major {
                let lbl_w = 40.0_f32;
                let max_lx = layout.scrub_track.x + layout.scrub_track.width - lbl_w;
                let lx = (tx - 14.0).clamp(layout.scrub_track.x, max_lx.max(layout.scrub_track.x));
                self.draw_text(
                    &format_timecode(t),
                    RectF {
                        x: lx,
                        y: layout.scrub_track.y + 6.0,
                        width: lbl_w,
                        height: 14.0,
                    },
                    10.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Mono,
                    TextAlignKind::Natural,
                    tokens.muted,
                    &state.locale,
                )?;
            }
        }

        // Lane backgrounds & subtle localized empty hints (Edit mode)
        if state.mode == EditorWorkspaceMode::Edit {
            let ann_hint = state.tr_hint("timeline.hints.pressAnnotation", "C", "Press C to add annotation", "Appuyez sur C pour ajouter une annotation");
            let spd_hint = state.tr_hint("timeline.hints.pressSpeed", "S", "Press S to add speed", "Appuyez sur S pour ajouter une vitesse");
            let trm_hint = state.tr_hint("timeline.hints.pressTrim", "T", "Press T to add trim", "Appuyez sur T pour ajouter une coupe");
            let zom_hint = state.tr_hint("timeline.hints.pressZoom", "Z", "Press Z to add zoom", "Appuyez sur Z pour ajouter un zoom");
            let aud_hint = state.tr_audio_hint();
            for (lane_r, hint_text, has_items) in [
                (
                    layout.lane_ann_rect,
                    ann_hint.as_str(),
                    !state.doc.annotations.is_empty(),
                ),
                (
                    layout.lane_speed_rect,
                    spd_hint.as_str(),
                    !state.doc.timeline.speed_ranges.is_empty(),
                ),
                (
                    layout.lane_trim_rect,
                    trm_hint.as_str(),
                    !state.doc.timeline.trim_ranges.is_empty(),
                ),
                (
                    layout.lane_zoom_rect,
                    zom_hint.as_str(),
                    !state.doc.zoom_ranges.is_empty(),
                ),
                (
                    layout.lane_audio_rect,
                    aud_hint.as_str(),
                    !state.doc.audio_tracks.is_empty(),
                ),
            ] {
                self.fill_round(lane_r, 6.0, &s1_b);
                if !has_items {
                    self.draw_text(
                        hint_text,
                        lane_r,
                        10.5,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        FontFamilyKind::Ui,
                        TextAlignKind::Center,
                        tokens.meta,
                        &state.locale,
                    )?;
                }
            }
        }
        self.fill_round(layout.lane_clip_rect, 8.0, &s1_b);

        // Optical Zoom Transition & Chained-Pan Trails (aligned with V4Timeline.tsx .zoomTrail)
        let cut_fill_b = self.make_brush(tokens.danger.with_alpha(0.28))?;
        let cut_hatch_b = self.make_brush(tokens.danger.with_alpha(0.55))?;
        for trail in &layout.zoom_trails {
            let bar_h = 10.0_f32.min((trail.rect.height - 4.0).max(4.0));
            let bar_r = RectF {
                x: trail.rect.x,
                y: trail.rect.y + (trail.rect.height - bar_h) * 0.5,
                width: trail.rect.width,
                height: bar_h,
            };
            if bar_r.width > 3.0 {
                let stops = match trail.kind {
                    ZoomTrailKind::ZoomIn => [
                        (0.0_f32, tokens.zoom.with_alpha(0.0)),
                        (0.45, tokens.zoom.with_alpha(0.18)),
                        (1.0, tokens.zoom.with_alpha(0.46)),
                    ],
                    ZoomTrailKind::ZoomOut => [
                        (0.0_f32, tokens.zoom.with_alpha(0.46)),
                        (0.55, tokens.zoom.with_alpha(0.18)),
                        (1.0, tokens.zoom.with_alpha(0.0)),
                    ],
                    ZoomTrailKind::Pan => [
                        (0.0_f32, tokens.zoom.with_alpha(0.32)),
                        (0.50, tokens.zoom.with_alpha(0.44)),
                        (1.0, tokens.zoom.with_alpha(0.32)),
                    ],
                };
                if let Some(brush) = self.make_multi_gradient_brush(
                    D2D_POINT_2F {
                        x: bar_r.x,
                        y: bar_r.y,
                    },
                    D2D_POINT_2F {
                        x: bar_r.x + bar_r.width,
                        y: bar_r.y,
                    },
                    &stops,
                ) {
                    self.d2d_context.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: d2d_rect(bar_r),
                            radiusX: 5.0,
                            radiusY: 5.0,
                        },
                        &brush,
                    );
                }
            }

            if let Some(cut) = trail.cut_rect {
                let cut_bar = RectF {
                    x: cut.x,
                    y: bar_r.y,
                    width: cut.width,
                    height: bar_r.height,
                };
                self.d2d_context.PushAxisAlignedClip(
                    &d2d_rect(cut_bar),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                self.d2d_context.FillRectangle(&d2d_rect(cut_bar), &cut_fill_b);
                let mut hx = cut_bar.x - cut_bar.height;
                while hx < cut_bar.x + cut_bar.width + cut_bar.height {
                    self.d2d_context.DrawLine(
                        D2D_POINT_2F {
                            x: hx,
                            y: cut_bar.y + cut_bar.height,
                        },
                        D2D_POINT_2F {
                            x: hx + cut_bar.height,
                            y: cut_bar.y,
                        },
                        &cut_hatch_b,
                        1.0,
                        None,
                    );
                    hx += 5.0;
                }
                self.d2d_context.PopAxisAlignedClip();
            }
        }

        // Candy Pills & Video Clips with Pencil Badge, Resize Handles, and Audio Waveform
        let sel_ring_b = self.make_brush(tokens.fg_emphasis)?;
        let clip_green = RgbaColor::from_hex(0x34d399, 1.0);
        let clip_green_b = self.make_brush(clip_green)?;
        let clip_badge_b = self.make_brush(RgbaColor::from_hex(0x0b1612, 0.86))?;
        let clip_badge_hov_b = self.make_brush(tokens.brand)?;
        let wave_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.24))?;
        let audio_pill_b = self.make_brush(RgbaColor::from_hex(0xa855f7, 0.90))?;
        let handle_rest_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.44))?;
        let handle_hot_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.96))?;
        let handle_band_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.24))?;
        for pill in &layout.pills {

            let (fill_b, ink_col) = match pill.kind {
                TimelinePillKind::Clip => (&clip_green_b, RgbaColor::from_hex(0x041d15, 1.0)),
                TimelinePillKind::Zoom => (&zoom_b, RgbaColor::from_hex(0xf8fafc, 1.0)),
                TimelinePillKind::Trim => (&danger_b, RgbaColor::from_hex(0x0a0d12, 1.0)),
                TimelinePillKind::Annotation => (&ann_b, RgbaColor::from_hex(0x0a0d12, 1.0)),
                TimelinePillKind::Speed => (&speed_b, RgbaColor::from_hex(0x0a0d12, 1.0)),
                TimelinePillKind::Audio => (&audio_pill_b, RgbaColor::from_hex(0xf8fafc, 1.0)),
            };
            self.fill_round(pill.rect, 7.0, fill_b);
            if pill.selected {
                self.stroke_round(pill.rect, 7.0, &sel_ring_b, 2.0);
            }

            if pill.kind == TimelinePillKind::Clip {
                // Dark circular Pencil badge + clean timecode + waveform silhouette
                if let Some(badge_rect) = clip_edit_badge_rect(pill.rect) {
                    let badge_cx = badge_rect.x + badge_rect.width * 0.5;
                    let badge_cy = badge_rect.y + badge_rect.height * 0.5;
                    let badge_hov = is_hov(badge_rect);
                    self.d2d_context.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: badge_cx, y: badge_cy },
                            radiusX: 11.0,
                            radiusY: 11.0,
                        },
                        if badge_hov { &clip_badge_hov_b } else { &clip_badge_b },
                    );
                    self.draw_vec_icon(
                        VectorIcon::Pencil,
                        badge_cx,
                        badge_cy,
                        11.5,
                        if badge_hov {
                            RgbaColor::from_hex(0x041d15, 1.0)
                        } else {
                            RgbaColor::from_hex(0xf8fafc, 0.94)
                        },
                    );
                    self.draw_text(
                        &pill.label,
                        RectF {
                            x: pill.rect.x + 34.0,
                            y: pill.rect.y + 8.0,
                            width: (pill.rect.width - 44.0).max(16.0),
                            height: 20.0,
                        },
                        11.5,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Mono,
                        TextAlignKind::Natural,
                        ink_col,
                        &state.locale,
                    )?;
                }
                if !state.waveform_peaks.is_empty() && pill.rect.width > 40.0 {
                    let count = state.waveform_peaks.len();
                    let bar_step = (pill.rect.width - 12.0) / (count as f32);
                    let base_y = pill.rect.y + pill.rect.height - 4.0;
                    for (bi, &pk) in state.waveform_peaks.iter().enumerate() {
                        let bh = (pk * 14.0).max(1.5);
                        let bx = pill.rect.x + 6.0 + (bi as f32) * bar_step;
                        self.d2d_context.FillRectangle(
                            &D2D_RECT_F {
                                left: bx,
                                top: base_y - bh,
                                right: (bx + (bar_step * 0.72).max(1.5)).min(pill.rect.x + pill.rect.width - 4.0),
                                bottom: base_y,
                            },
                            &wave_b,
                        );
                    }
                }
            } else if pill.kind == TimelinePillKind::Zoom {
                if pill.rect.width > 46.0 {
                    self.draw_vec_icon(
                        VectorIcon::ZoomIn,
                        pill.rect.x + 12.0,
                        pill.rect.y + pill.rect.height * 0.5,
                        11.5,
                        ink_col,
                    );
                    self.draw_text(
                        &pill.label,
                        RectF {
                            x: pill.rect.x + 21.0,
                            y: pill.rect.y,
                            width: (pill.rect.width - 26.0).max(12.0),
                            height: pill.rect.height,
                        },
                        11.0,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        ink_col,
                        &state.locale,
                    )?;
                }
            } else if pill.kind == TimelinePillKind::Trim {
                if pill.rect.width > 34.0 {
                    self.draw_vec_icon(
                        VectorIcon::Scissors,
                        pill.rect.x + 12.0,
                        pill.rect.y + pill.rect.height * 0.5,
                        11.5,
                        ink_col,
                    );
                    self.draw_text(
                        &pill.label,
                        RectF {
                            x: pill.rect.x + 22.0,
                            y: pill.rect.y,
                            width: (pill.rect.width - 28.0).max(12.0),
                            height: pill.rect.height,
                        },
                        11.0,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Mono,
                        TextAlignKind::Natural,
                        ink_col,
                        &state.locale,
                    )?;
                }
            } else if pill.kind == TimelinePillKind::Audio {
                if pill.rect.width > 34.0 {
                    self.draw_vec_icon(
                        VectorIcon::AudioLines,
                        pill.rect.x + 12.0,
                        pill.rect.y + pill.rect.height * 0.5,
                        11.5,
                        ink_col,
                    );
                    self.draw_text(
                        &pill.label,
                        RectF {
                            x: pill.rect.x + 22.0,
                            y: pill.rect.y,
                            width: (pill.rect.width - 28.0).max(12.0),
                            height: pill.rect.height,
                        },
                        11.0,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        ink_col,
                        &state.locale,
                    )?;
                }
            } else if pill.rect.width > 34.0 {
                self.draw_text(
                    &pill.label,
                    RectF {
                        x: pill.rect.x + 10.0,
                        y: pill.rect.y,
                        width: (pill.rect.width - 20.0).max(12.0),
                        height: pill.rect.height,
                    },
                    11.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    ink_col,
                    &state.locale,
                )?;
            }

            if pill.kind != TimelinePillKind::Clip {
                let hovered_edge = hover.and_then(|(hx, hy)| {
                    pill_resize_edge_hit(pill.rect, pill.kind, hx, hy)
                });
                let pill_hovered = is_hov(pill.rect) || hovered_edge.is_some();
                let drag_left = matches!(
                    &state.active_drag,
                    Some(ActiveDrag::TimelinePillResizeLeft { id, kind, .. })
                        if id == &pill.id && *kind == pill.kind
                );
                let drag_right = matches!(
                    &state.active_drag,
                    Some(ActiveDrag::TimelinePillResizeRight { id, kind, .. })
                        if id == &pill.id && *kind == pill.kind
                );
                let left_hot = drag_left || hovered_edge == Some(PillEdge::Left);
                let right_hot = drag_right || hovered_edge == Some(PillEdge::Right);
                let roomy = pill.rect.width >= 20.0;

                if roomy || pill_hovered || pill.selected || left_hot || right_hot {
                    let grip_h = if left_hot || right_hot {
                        (pill.rect.height - 8.0).clamp(10.0, 16.0)
                    } else {
                        (pill.rect.height - 12.0).clamp(8.0, 12.0)
                    };
                    let gy = pill.rect.y + (pill.rect.height - grip_h) * 0.5;
                    let (lx, rx) = if roomy {
                        (pill.rect.x + 3.5, pill.rect.x + pill.rect.width - 6.0)
                    } else {
                        (pill.rect.x - 5.5, pill.rect.x + pill.rect.width + 3.0)
                    };
                    if left_hot && roomy {
                        self.fill_round(
                            RectF {
                                x: pill.rect.x,
                                y: pill.rect.y,
                                width: 8.0,
                                height: pill.rect.height,
                            },
                            4.0,
                            &handle_band_b,
                        );
                    }
                    if right_hot && roomy {
                        self.fill_round(
                            RectF {
                                x: pill.rect.x + pill.rect.width - 8.0,
                                y: pill.rect.y,
                                width: 8.0,
                                height: pill.rect.height,
                            },
                            4.0,
                            &handle_band_b,
                        );
                    }
                    self.fill_round(
                        RectF {
                            x: lx,
                            y: gy,
                            width: if left_hot { 3.0 } else { 2.0 },
                            height: grip_h,
                        },
                        1.5,
                        if left_hot || pill_hovered || pill.selected {
                            &handle_hot_b
                        } else {
                            &handle_rest_b
                        },
                    );
                    self.fill_round(
                        RectF {
                            x: rx,
                            y: gy,
                            width: if right_hot { 3.0 } else { 2.0 },
                            height: grip_h,
                        },
                        1.5,
                        if right_hot || pill_hovered || pill.selected {
                            &handle_hot_b
                        } else {
                            &handle_rest_b
                        },
                    );
                }
            }
        }

        // Bottom horizontal timeline scrollbar track (matching ref_electron_edit.png)
        if state.mode == EditorWorkspaceMode::Edit {
            let sb_track = RectF {
                x: layout.scrub_track.x,
                y: layout.timeline_dock.y + layout.timeline_dock.height - 12.0,
                width: layout.scrub_track.width,
                height: 6.0,
            };
            self.fill_round(sb_track, 3.0, &s1_b);
            let sb_w = (sb_track.width / state.timeline_zoom.max(1.0)).max(36.0);
            let sb_x = sb_track.x
                + ((scroll_s / total_dur) as f32) * (sb_track.width - sb_w).max(0.0);
            let sb_thumb_b = self.make_brush(tokens.playhead.with_alpha(0.55))?;
            self.fill_round(
                RectF {
                    x: sb_x,
                    y: sb_track.y,
                    width: sb_w,
                    height: 6.0,
                },
                3.0,
                &sb_thumb_b,
            );
        }

        // Violet Playhead (`#6c55ff`) + rounded top pill handle
        if state.mode == EditorWorkspaceMode::Edit {
            let head_r = RectF {
                x: layout.playhead_x - 4.5,
                y: layout.scrub_track.y - 3.0,
                width: 9.0,
                height: 11.0,
            };
            self.fill_round(head_r, 4.0, &playhead_b);
            self.d2d_context.DrawLine(
                D2D_POINT_2F {
                    x: layout.playhead_x,
                    y: layout.scrub_track.y + 4.0,
                },
                D2D_POINT_2F {
                    x: layout.playhead_x,
                    y: layout.timeline_dock.y + layout.timeline_dock.height - 6.0,
                },
                &playhead_b,
                2.0,
                None,
            );
        }

        Ok(())
    }

    unsafe fn make_linear_gradient_brush(
        &self,
        start: D2D_POINT_2F,
        end: D2D_POINT_2F,
        left_col: RgbaColor,
        right_col: RgbaColor,
    ) -> Option<ID2D1LinearGradientBrush> {
        self.make_multi_gradient_brush(start, end, &[(0.0, left_col), (1.0, right_col)])
    }

    unsafe fn make_multi_gradient_brush(
        &self,
        start: D2D_POINT_2F,
        end: D2D_POINT_2F,
        stops_in: &[(f32, RgbaColor)],
    ) -> Option<ID2D1LinearGradientBrush> {
        let rt: ID2D1RenderTarget = self.d2d_context.cast().ok()?;
        let stops: Vec<D2D1_GRADIENT_STOP> = stops_in
            .iter()
            .map(|(pos, col)| D2D1_GRADIENT_STOP {
                position: *pos,
                color: D2D1_COLOR_F {
                    r: col.r,
                    g: col.g,
                    b: col.b,
                    a: col.a,
                },
            })
            .collect();
        let stop_col = rt
            .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            .ok()?;
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: start,
            endPoint: end,
        };
        rt.CreateLinearGradientBrush(&props, None, &stop_col).ok()
    }

    unsafe fn draw_vec_icon(
        &self,
        icon: VectorIcon,
        cx: f32,
        cy: f32,
        size: f32,
        color: RgbaColor,
    ) {
        draw_icon_at(
            &self.d2d_context,
            &self.d2d_factory,
            self.stroke_style.as_ref(),
            icon,
            IconPlacement {
                cx,
                cy,
                size,
                color,
            },
        );
    }

    unsafe fn draw_vec_icon_filled(
        &self,
        icon: VectorIcon,
        cx: f32,
        cy: f32,
        size: f32,
        color: RgbaColor,
    ) {
        draw_icon_filled_at(
            &self.d2d_context,
            &self.d2d_factory,
            self.stroke_style.as_ref(),
            icon,
            IconPlacement {
                cx,
                cy,
                size,
                color,
            },
        );
    }

    unsafe fn fill_round(
        &self,
        r: RectF,
        radius: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        self.d2d_context.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: d2d_rect(r),
                radiusX: radius,
                radiusY: radius,
            },
            brush,
        );
    }

    unsafe fn stroke_round(
        &self,
        r: RectF,
        radius: f32,
        brush: &ID2D1SolidColorBrush,
        width: f32,
    ) {
        self.d2d_context.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: d2d_rect(r),
                radiusX: radius,
                radiusY: radius,
            },
            brush,
            width,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_text(
        &self,
        text: &str,
        rect: RectF,
        font_size: f32,
        weight: DWRITE_FONT_WEIGHT,
        family: FontFamilyKind,
        align: TextAlignKind,
        color: RgbaColor,
        locale: &str,
    ) -> Result<()> {
        if rect.width <= 2.0 || rect.height <= 2.0 {
            return Ok(());
        }
        let layout = self.create_styled_text_layout(
            text,
            locale,
            font_size,
            weight,
            family,
            align,
            TextWrapMode::SingleLineCenter,
            rect.width,
            rect.height,
        )?;
        let brush = self.make_brush(color)?;
        self.d2d_context.DrawTextLayout(
            D2D_POINT_2F {
                x: rect.x,
                y: rect.y,
            },
            &layout,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
        );
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_text_wrapped_center(
        &self,
        text: &str,
        rect: RectF,
        font_size: f32,
        weight: DWRITE_FONT_WEIGHT,
        color: RgbaColor,
        locale: &str,
    ) -> Result<()> {
        if rect.width <= 2.0 || rect.height <= 2.0 {
            return Ok(());
        }
        let layout = self.create_styled_text_layout(
            text,
            locale,
            font_size,
            weight,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            TextWrapMode::WrapCenter,
            rect.width,
            rect.height,
        )?;
        let brush = self.make_brush(color)?;
        self.d2d_context.DrawTextLayout(
            D2D_POINT_2F {
                x: rect.x,
                y: rect.y,
            },
            &layout,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
        );
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn create_styled_text_layout(
        &self,
        text: &str,
        locale: &str,
        font_size: f32,
        weight: DWRITE_FONT_WEIGHT,
        family: FontFamilyKind,
        align: TextAlignKind,
        wrap_mode: TextWrapMode,
        max_w: f32,
        max_h: f32,
    ) -> Result<IDWriteTextLayout> {
        let wide_locale: Vec<u16> = locale.encode_utf16().chain(Some(0)).collect();
        let font_name = match family {
            FontFamilyKind::Ui => w!("Segoe UI"),
            FontFamilyKind::Mono => w!("Consolas"),
        };
        let format: IDWriteTextFormat = unsafe {
            self.dwrite_factory.CreateTextFormat(
                font_name,
                None,
                weight,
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
            let text_align = match align {
                TextAlignKind::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                TextAlignKind::Trailing => {
                    if rtl {
                        DWRITE_TEXT_ALIGNMENT_LEADING
                    } else {
                        DWRITE_TEXT_ALIGNMENT_TRAILING
                    }
                }
                TextAlignKind::Natural => {
                    if rtl {
                        DWRITE_TEXT_ALIGNMENT_TRAILING
                    } else {
                        DWRITE_TEXT_ALIGNMENT_LEADING
                    }
                }
            };
            layout.SetTextAlignment(text_align)?;
            match wrap_mode {
                TextWrapMode::SingleLineCenter => {
                    layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                    layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                }
                TextWrapMode::WrapCenter => {
                    layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                    layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
                }
                TextWrapMode::WrapTop => {
                    layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
                    layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
                }
            }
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
        self.create_styled_text_layout(
            text,
            locale,
            font_size,
            DWRITE_FONT_WEIGHT_NORMAL,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            TextWrapMode::WrapTop,
            max_w,
            max_h,
        )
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
        self.render_to_texture(&tex, width, height, 96.0, state)?;

        let zero_copy_desc = OsGpuSurfaceDesc {
            backend: OsGpuBackend::D3D11,
            width,
            height,
            scale_factor: 1.0,
            native_handle: tex.as_raw(),
            device_handle: self.d3d_device.as_raw(),
        };
        let zero_copy_valid = validate_zero_copy_surface(&zero_copy_desc).is_ok();

        let ltr_hit_test =
            self.measure_and_hittest_text("Hello OpenScreen world", "en", 18.0, 8.0)?;
        let rtl_hit_test =
            self.measure_and_hittest_text("مرحبا بكم في أوبن سكرين", "ar", 260.0, 8.0)?;

        Ok(OffscreenRenderSummary {
            width,
            height,
            used_warp_fallback: self.used_warp_fallback,
            zero_copy_valid,
            rtl_hit_test,
            ltr_hit_test,
        })
    }

    /// Render the editor frame offscreen and read back BGRA8 pixels (`width * height * 4`)
    /// for automated GPU pixel-diff verification tests.
    pub fn render_to_bgra_pixels(
        &self,
        width: u32,
        height: u32,
        dpi: f32,
        state: &EditorPilotState,
    ) -> Result<(Vec<u8>, EditorLayout)> {
        let w = width.max(2);
        let h = height.max(2);
        let rt_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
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
        let mut rt_tex = None;
        unsafe {
            self.d3d_device
                .CreateTexture2D(&rt_desc, None, Some(&mut rt_tex))?;
        }
        let rt_tex = rt_tex.context("missing offscreen render texture")?;
        let layout = self.render_to_texture(&rt_tex, w, h, dpi, state)?;

        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging = None;
        unsafe {
            self.d3d_device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))?;
        }
        let staging = staging.context("missing staging texture")?;

        let row_bytes = (w as usize) * 4;
        let mut out = vec![0_u8; row_bytes * (h as usize)];
        unsafe {
            self.d3d_context.CopyResource(&staging, &rt_tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.d3d_context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let pitch = mapped.RowPitch as usize;
            let src = mapped.pData as *const u8;
            for y in 0..(h as usize) {
                let src_row = std::slice::from_raw_parts(src.add(y * pitch), row_bytes);
                out[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(src_row);
            }
            self.d3d_context.Unmap(&staging, 0);
        }
        Ok((out, layout))
    }

    /// Render the floating HUD directly into a `DirectCompositionPresenter` swapchain
    /// with DWM rounded corners (0 CPU readback, crisp hardware D2D + DirectWrite + `openscreen-mark.png`).
    pub fn render_hud_to_presenter(
        &self,
        presenter: &DirectCompositionPresenter,
        hud: &HudPilotState,
        dpi: f32,
    ) -> Result<()> {
        let backbuffer: ID3D11Texture2D = unsafe { presenter.swap_chain.GetBuffer(0) }?;
        let dxgi_surface: IDXGISurface = backbuffer.cast()?;
        let scale = (dpi / 96.0).max(1.0);
        let bmp_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0 * scale,
            dpiY: 96.0 * scale,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        unsafe {
            let target_bmp: ID2D1Bitmap1 = self
                .d2d_context
                .CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&bmp_props))?;
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            self.d2d_context.SetTransform(&windows::Foundation::Numerics::Matrix3x2::identity());
            self.d2d_context.Clear(Some(&D2D1_COLOR_F {
                r: 0.067,
                g: 0.071,
                b: 0.086,
                a: 1.0,
            }));
            let draw_res = self.draw_hud_bar(
                hud,
                presenter.width as f32 / scale,
                presenter.height as f32 / scale,
            );
            let end_res = self.d2d_context.EndDraw(None, None);
            self.d2d_context.SetTarget(None);
            draw_res?;
            end_res?;
            presenter.swap_chain.Present(1, DXGI_PRESENT(0)).ok()?;
            self.dcomp_device.Commit()?;
        }
        Ok(())
    }

    /// Render the floating click-through HUD pill onto a premultiplied BGRA byte buffer (`w × h × 4`)
    /// suitable for Win32 `UpdateLayeredWindow` with per-pixel alpha transparency.
    pub fn render_hud_bgra(&self, hud: &HudPilotState) -> Result<Vec<u8>> {
        let w = (hud.bounds.width.round() as u32).max(2);
        let h = (hud.bounds.height.round() as u32).max(2);
        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe {
            self.d3d_device.CreateTexture2D(&tex_desc, None, Some(&mut tex))?;
        }
        let tex = tex.context("missing HUD render texture")?;

        let stage_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..tex_desc
        };
        let mut stage_tex = None;
        unsafe {
            self.d3d_device
                .CreateTexture2D(&stage_desc, None, Some(&mut stage_tex))?;
        }
        let stage_tex = stage_tex.context("missing HUD staging texture")?;

        let dxgi_surface: IDXGISurface = tex.cast()?;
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

        unsafe {
            let target_bmp: ID2D1Bitmap1 = self
                .d2d_context
                .CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&bmp_props))?;
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            self.d2d_context.SetTransform(&windows::Foundation::Numerics::Matrix3x2::identity());
            self.d2d_context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let draw_res = self.draw_hud_bar(hud, w as f32, h as f32);
            let end_res = self.d2d_context.EndDraw(None, None);
            self.d2d_context.SetTarget(None);
            draw_res?;
            end_res?;

            self.d3d_context.CopyResource(&stage_tex, &tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.d3d_context
                .Map(&stage_tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let row_bytes = (w as usize) * 4;
            let mut out = vec![0u8; row_bytes * (h as usize)];
            let src = std::slice::from_raw_parts(
                mapped.pData as *const u8,
                (mapped.RowPitch as usize) * (h as usize),
            );
            for y in 0..(h as usize) {
                let s_off = y * (mapped.RowPitch as usize);
                let d_off = y * row_bytes;
                out[d_off..d_off + row_bytes].copy_from_slice(&src[s_off..s_off + row_bytes]);
            }
            self.d3d_context.Unmap(&stage_tex, 0);
            Ok(out)
        }
    }

    unsafe fn draw_hud_bar(&self, hud: &HudPilotState, w: f32, h: f32) -> Result<()> {
        let local = |r: RectF| RectF {
            x: r.x - hud.bounds.x,
            y: r.y - hud.bounds.y,
            width: r.width,
            height: r.height,
        };
        let bg_b = self.make_brush(RgbaColor::from_hex(0x111216, 0.94))?;
        let s1_b = self.make_brush(RgbaColor::from_hex(0x1a1c24, 0.96))?;
        let s2_b = self.make_brush(RgbaColor::from_hex(0x232632, 0.98))?;
        let border_b = self.make_brush(RgbaColor::from_hex(0x2b2f3c, 1.0))?;
        let brand_b = self.make_brush(RgbaColor::from_hex(0x18c47d, 1.0))?;
        let brand_soft_b = self.make_brush(RgbaColor::from_hex(0x18c47d, 0.22))?;
        let danger_b = self.make_brush(RgbaColor::from_hex(0xef4444, 1.0))?;
        let fg = RgbaColor::from_hex(0xf4f4f6, 1.0);
        let muted = RgbaColor::from_hex(0x9ca3af, 1.0);
        let brand_col = RgbaColor::from_hex(0x34d399, 1.0);

        let pill = RectF {
            x: 2.0,
            y: 2.0,
            width: w - 4.0,
            height: h - 4.0,
        };
        self.fill_round(pill, 16.0, &bg_b);
        self.stroke_round(pill, 16.0, &border_b, 1.0);

        let muted_b = self.make_brush(muted)?;
        let drag_r = local(hud.drag_btn);
        let gx = drag_r.x + drag_r.width * 0.5;
        let gy = drag_r.y + drag_r.height * 0.5;
        for row in [-4.5_f32, 0.0, 4.5] {
            for col in [-2.5_f32, 2.5] {
                self.d2d_context.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: gx + col,
                            y: gy + row,
                        },
                        radiusX: 1.25,
                        radiusY: 1.25,
                    },
                    &muted_b,
                );
            }
        }

        let lay_r = local(hud.layout_toggle_btn);
        self.fill_round(lay_r, 8.0, &s1_b);
        self.draw_vec_icon(
            VectorIcon::PanelsTopLeft,
            lay_r.x + lay_r.width * 0.5,
            lay_r.y + lay_r.height * 0.5,
            13.5,
            muted,
        );

        let src_r = local(hud.source_btn);
        self.fill_round(src_r, 8.0, &s1_b);
        self.stroke_round(src_r, 8.0, &border_b, 1.0);
        self.draw_vec_icon(
            VectorIcon::Monitor,
            src_r.x + 15.0,
            src_r.y + src_r.height * 0.5,
            13.5,
            fg,
        );
        self.draw_text(
            &hud.source_label,
            RectF {
                x: src_r.x + 26.0,
                y: src_r.y,
                width: (src_r.width - 30.0).max(16.0),
                height: src_r.height,
            },
            11.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            fg,
            "en",
        )?;

        // Bordered device group enclosing Mic | Camera | Gear Device settings
        let dg_r = local(hud.device_group_rect);
        self.fill_round(dg_r, 10.0, &s1_b);
        self.stroke_round(dg_r, 10.0, &border_b, 1.0);

        for (r_abs, icon, active) in [
            (
                hud.sys_audio_btn,
                if hud.system_audio_enabled {
                    VectorIcon::Volume2
                } else {
                    VectorIcon::VolumeX
                },
                hud.system_audio_enabled,
            ),
            (
                hud.mic_btn,
                VectorIcon::Mic,
                hud.mic_enabled,
            ),
            (
                hud.camera_btn,
                VectorIcon::Camera,
                hud.camera_enabled,
            ),
            (
                hud.device_settings_btn,
                VectorIcon::Settings,
                false,
            ),
            (
                hud.cursor_btn,
                VectorIcon::MousePointer2,
                hud.editable_cursor,
            ),
        ] {
            let r = local(r_abs);
            self.fill_round(r, 8.0, if active { &brand_soft_b } else { &s1_b });
            if active {
                self.stroke_round(r, 8.0, &brand_b, 1.0);
            }
            self.draw_vec_icon(
                icon,
                r.x + r.width * 0.5,
                r.y + r.height * 0.5,
                14.0,
                if active { brand_col } else { muted },
            );
        }

        // Record / Stop circular button
        let rec_r = local(hud.record_btn);
        let rcx = rec_r.x + rec_r.width * 0.5;
        let rcy = rec_r.y + rec_r.height * 0.5;
        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: rcx, y: rcy },
                radiusX: 16.0,
                radiusY: 16.0,
            },
            &s2_b,
        );
        self.d2d_context.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: rcx, y: rcy },
                radiusX: 15.0,
                radiusY: 15.0,
            },
            &danger_b,
            1.5,
            None,
        );
        if hud.recording {
            self.fill_round(
                RectF {
                    x: rcx - 6.0,
                    y: rcy - 6.0,
                    width: 12.0,
                    height: 12.0,
                },
                2.5,
                &danger_b,
            );
        } else {
            self.d2d_context.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: rcx, y: rcy },
                    radiusX: 9.0,
                    radiusY: 9.0,
                },
                &danger_b,
            );
        }

        // Compact Clapper (`Open Studio`) or Pause/Timer + Cancel while recording
        let st_r = local(hud.studio_btn);
        if hud.recording {
            self.fill_round(st_r, 8.0, &s2_b);
            self.stroke_round(st_r, 8.0, &border_b, 1.0);
            let timer_lbl = format!(
                "{} {}",
                if hud.paused { "Resume" } else { "Pause" },
                format_timecode(hud.elapsed_sec)
            );
            self.draw_text(
                &timer_lbl,
                st_r,
                10.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Mono,
                TextAlignKind::Center,
                fg,
                "en",
            )?;
            let can_r = local(hud.cancel_btn);
            self.fill_round(can_r, 8.0, &s1_b);
            self.draw_text(
                "Cancel",
                can_r,
                10.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                muted,
                "en",
            )?;
        } else {
            self.fill_round(st_r, 8.0, &s1_b);
            self.stroke_round(st_r, 8.0, &border_b, 1.0);
            self.draw_vec_icon(
                VectorIcon::Film,
                st_r.x + st_r.width * 0.5,
                st_r.y + st_r.height * 0.5,
                14.5,
                fg,
            );
            let n_r = local(hud.notes_btn);
            self.fill_round(n_r, 8.0, &s1_b);
            self.draw_vec_icon(
                VectorIcon::FileText,
                n_r.x + n_r.width * 0.5,
                n_r.y + n_r.height * 0.5,
                13.5,
                muted,
            );
            let loc_r = local(hud.locale_btn);
            self.fill_round(loc_r, 8.0, &s1_b);
            self.draw_text(
                &hud.locale_label,
                loc_r,
                11.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Mono,
                TextAlignKind::Center,
                fg,
                "en",
            )?;
        }

        let hide_r = local(hud.hide_btn);
        let hcx = hide_r.x + hide_r.width * 0.5;
        let hcy = hide_r.y + hide_r.height * 0.5;
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: hcx - 5.0, y: hcy },
            D2D_POINT_2F { x: hcx + 5.0, y: hcy },
            &muted_b,
            1.4,
            None,
        );

        let close_r = local(hud.close_btn);
        self.draw_vec_icon(
            VectorIcon::Close,
            close_r.x + close_r.width * 0.5,
            close_r.y + close_r.height * 0.5,
            14.0,
            muted,
        );
        Ok(())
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

fn d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.width,
        bottom: r.y + r.height,
    }
}

fn parse_hex_color_token(tok: &str) -> Option<[f32; 4]> {
    let hex = tok.trim().strip_prefix('#')?;
    let val = if hex.len() == 3 {
        let mut expanded = String::with_capacity(6);
        for ch in hex.chars() {
            expanded.push(ch);
            expanded.push(ch);
        }
        u32::from_str_radix(&expanded, 16).ok()?
    } else if hex.len() >= 6 {
        u32::from_str_radix(&hex[..6], 16).ok()?
    } else {
        return None;
    };
    Some(RgbaColor::from_hex(val, 1.0).to_array())
}

fn parse_wallpaper_gradient_colors(raw: &str) -> Option<([f32; 4], [f32; 4])> {
    let trimmed = raw.trim();
    if trimmed.starts_with('#') {
        let c = parse_hex_color_token(trimmed)?;
        return Some((c, c));
    }
    if trimmed.starts_with("linear-gradient(") {
        let mut cols = Vec::new();
        for part in trimmed.split([',', '(', ')']) {
            let tok = part.split_whitespace().next().unwrap_or("");
            if let Some(c) = parse_hex_color_token(tok) {
                cols.push(c);
            }
        }
        if !cols.is_empty() {
            let first = cols[0];
            let last = *cols.last().unwrap_or(&first);
            return Some((first, last));
        }
    }
    None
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
