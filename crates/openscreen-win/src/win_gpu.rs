//! Real Windows GPU zero-copy pipeline:
//! Single shared `ID3D11Device` -> HLSL Studio backdrop shader -> `DirectComposition` +
//! `IDXGISwapChain1` -> `Direct2D` (`ID2D1DeviceContext`) -> `DirectWrite` (`IDWriteTextLayout`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
#[cfg(feature = "compositor-bridge")]
use std::sync::Arc;

use anyhow::{Context, Result};
use windows::core::{w, Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Effect, ID2D1Factory1,
    ID2D1LinearGradientBrush, ID2D1PathGeometry1, ID2D1RenderTarget,
    ID2D1RoundedRectangleGeometry, ID2D1SolidColorBrush, ID2D1StrokeStyle,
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
    ID3D11PixelShader, ID3D11RenderTargetView, ID3D11Texture2D, ID3D11VertexShader,
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_MAP_WRITE_DISCARD, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_DYNAMIC, D3D11_USAGE_STAGING, D3D11_VIEWPORT,
};
#[cfg(feature = "compositor-bridge")]
use windows::Win32::Graphics::Direct3D11::{
    ID3D11SamplerState, D3D11_COMPARISON_NEVER, D3D11_FILTER_MIN_MAG_MIP_LINEAR,
    D3D11_SAMPLER_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteInlineObject, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, IDXGISwapChain2, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

use openscreen_core::audio_live::raw_timeline_duration_sec;
use openscreen_core::ffi_abi::{OsGpuBackend, OsGpuSurfaceDesc};
use openscreen_core::surface::validate_zero_copy_surface;

use crate::bitmap_cache::{
    draw_gaussian_blurred_cover_bitmap, resolve_public_dir, BitmapCache, WebcamSidebarAssets,
};
use crate::icons::{round_stroke_style, IconGeometryCache};
use crate::lucide_data::VectorIcon;
use crate::perf_telemetry::PerfTelemetry;
mod narration;
use crate::theme::{
    is_rtl_locale, AccessibilityPrefs, CornerRadiusScale, RgbaColor, ThemeMode, ThemeTokens,
};
use crate::win_design::{resolve_fluent_specular_border, FluentSurfaceSpec};
use crate::ui_model::{
    chat_input_text_box_geometry, compute_editor_layout,
    editable_text_box_geometry_for_control, format_timecode, format_timecode_pair,
    hit_test_crop_handles, ActiveDialog, ActiveDrag,
    AppMenuAction, CamBackgroundMode, CamLayoutPreset, CamMaskShape, ControlVisual, CropHandleKind,
    EditableTextBoxGeometry, EditorLayout, EditorPilotState, EditorWorkspaceMode, FrameStyleKind,
    FrameThemeKind, HudPilotState, InputFocusTarget, InspectorControlAction, InspectorFacet,
    PanelControl, PanelControlKind, RectF, ShadowLevelKind, TranscriptSubtab, BG_PRESETS,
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
    float glow = exp(-length((input.uv - float2(0.5, 0.25)) * float2(1.4, 2.2)) * 1.8);
    float glowScale = (bgColor.r > 0.5) ? 0.018 : 0.028;
    float3 canvas = saturate(bgColor.rgb + float3(0.018, 0.022, 0.032) * (glow * (glowScale / 0.028)));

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

Texture2D videoTex : register(t0);
SamplerState videoSamp : register(s0);

float4 PSBlit(VSOut input) : SV_TARGET {
    return float4(videoTex.Sample(videoSamp, input.uv).rgb, 1.0);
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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum TextWrapMode {
    SingleLineCenter,
    WrapCenter,
    WrapTop,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FontFamilyKind {
    Ui,
    UiTabular,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TextAlignKind {
    Natural,
    Center,
    Trailing,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct TextFormatKey {
    family: FontFamilyKind,
    weight: i32,
    size_tenths: u32,
    rtl: bool,
    locale: String,
}

#[derive(Clone, PartialEq, Eq)]
struct TextLayoutKey {
    text: String,
    family: FontFamilyKind,
    weight: i32,
    size_tenths: u32,
    rtl: bool,
    locale: String,
    align: TextAlignKind,
    wrap: TextWrapMode,
    max_w_px: i32,
    max_h_px: i32,
    ellipsized: bool,
}

impl TextLayoutKey {
    #[allow(clippy::too_many_arguments)]
    fn matches_borrowed(
        &self,
        text: &str,
        family: FontFamilyKind,
        weight: i32,
        size_tenths: u32,
        rtl: bool,
        locale: &str,
        align: TextAlignKind,
        wrap: TextWrapMode,
        max_w_px: i32,
        max_h_px: i32,
        ellipsized: bool,
    ) -> bool {
        self.weight == weight
            && self.size_tenths == size_tenths
            && self.rtl == rtl
            && self.family == family
            && self.align == align
            && self.wrap == wrap
            && self.max_w_px == max_w_px
            && self.max_h_px == max_h_px
            && self.ellipsized == ellipsized
            && self.locale == locale
            && self.text == text
    }

    #[allow(clippy::too_many_arguments)]
    fn hash_borrowed(
        text: &str,
        family: FontFamilyKind,
        weight: i32,
        size_tenths: u32,
        rtl: bool,
        locale: &str,
        align: TextAlignKind,
        wrap: TextWrapMode,
        max_w_px: i32,
        max_h_px: i32,
        ellipsized: bool,
    ) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x100_0000_01b3);
        };
        mix(family as u64);
        mix(weight as u64);
        mix(size_tenths as u64);
        mix(u64::from(rtl));
        mix(align as u64);
        mix(wrap as u64);
        mix(max_w_px as u64);
        mix(max_h_px as u64);
        mix(u64::from(ellipsized));
        mix(locale.len() as u64);
        for &b in locale.as_bytes() {
            mix(b as u64);
        }
        mix(0xff51_afd7_ed55_8ccd);
        mix(text.len() as u64);
        for &b in text.as_bytes() {
            mix(b as u64);
        }
        h
    }
}

/// Capacity of the DirectWrite `IDWriteTextLayout` true-LRU cache (`WIN-P0-3`: 512 wipe -> 2048 LRU).
pub const TEXT_LAYOUT_CACHE_CAPACITY: usize = 2048;

struct TextLayoutLruNode {
    hash: u64,
    key: TextLayoutKey,
    layout: IDWriteTextLayout,
    measured_w: f32,
    prev: Option<usize>,
    next: Option<usize>,
}

/// O(1) true-LRU cache for `IDWriteTextLayout` with zero-allocation borrowed `&str` lookup (`WIN-P0-3`).
struct TextLayoutLruCache {
    cap: usize,
    nodes: Vec<TextLayoutLruNode>,
    index: HashMap<u64, usize>,
    head: Option<usize>,
    tail: Option<usize>,
}

impl TextLayoutLruCache {
    fn new(cap: usize) -> Self {
        let cap = cap.max(16);
        Self {
            cap,
            nodes: Vec::with_capacity(cap.min(256)),
            index: HashMap::with_capacity(cap.min(256)),
            head: None,
            tail: None,
        }
    }

    fn detach(&mut self, idx: usize) {
        let prev = self.nodes[idx].prev;
        let next = self.nodes[idx].next;
        match prev {
            Some(p) => self.nodes[p].next = next,
            None => self.head = next,
        }
        match next {
            Some(n) => self.nodes[n].prev = prev,
            None => self.tail = prev,
        }
        self.nodes[idx].prev = None;
        self.nodes[idx].next = None;
    }

    fn push_front(&mut self, idx: usize) {
        self.nodes[idx].prev = None;
        self.nodes[idx].next = self.head;
        if let Some(old_head) = self.head {
            self.nodes[old_head].prev = Some(idx);
        } else {
            self.tail = Some(idx);
        }
        self.head = Some(idx);
    }

    fn touch(&mut self, idx: usize) {
        if self.head == Some(idx) {
            return;
        }
        self.detach(idx);
        self.push_front(idx);
    }

    #[allow(clippy::too_many_arguments)]
    fn get_borrowed(
        &mut self,
        hash: u64,
        text: &str,
        family: FontFamilyKind,
        weight: i32,
        size_tenths: u32,
        rtl: bool,
        locale: &str,
        align: TextAlignKind,
        wrap: TextWrapMode,
        max_w_px: i32,
        max_h_px: i32,
        ellipsized: bool,
    ) -> Option<(IDWriteTextLayout, f32)> {
        let idx = *self.index.get(&hash)?;
        if !self.nodes[idx].key.matches_borrowed(
            text,
            family,
            weight,
            size_tenths,
            rtl,
            locale,
            align,
            wrap,
            max_w_px,
            max_h_px,
            ellipsized,
        ) {
            return None;
        }
        self.touch(idx);
        let node = &self.nodes[idx];
        Some((node.layout.clone(), node.measured_w))
    }

    fn insert(&mut self, hash: u64, key: TextLayoutKey, layout: IDWriteTextLayout, measured_w: f32) {
        if let Some(&existing_idx) = self.index.get(&hash) {
            self.nodes[existing_idx].hash = hash;
            self.nodes[existing_idx].key = key;
            self.nodes[existing_idx].layout = layout;
            self.nodes[existing_idx].measured_w = measured_w;
            self.touch(existing_idx);
            return;
        }
        let slot_idx = if self.nodes.len() < self.cap {
            let idx = self.nodes.len();
            self.nodes.push(TextLayoutLruNode {
                hash,
                key,
                layout,
                measured_w,
                prev: None,
                next: None,
            });
            idx
        } else if let Some(evict_idx) = self.tail {
            self.detach(evict_idx);
            let old_hash = self.nodes[evict_idx].hash;
            self.index.remove(&old_hash);
            self.nodes[evict_idx].hash = hash;
            self.nodes[evict_idx].key = key;
            self.nodes[evict_idx].layout = layout;
            self.nodes[evict_idx].measured_w = measured_w;
            evict_idx
        } else {
            return;
        };
        self.push_front(slot_idx);
        self.index.insert(hash, slot_idx);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.index.len()
    }
}

/// Quantized stop-palette key for caching `ID2D1LinearGradientBrush` (`WIN-P0-3`).
/// Zero heap allocations (up to 8 stops covers all 2-stop, 3-stop, and rainbow hue gradients).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GradientBrushKey {
    len: u8,
    stops: [(u16, u32); 8],
}

impl GradientBrushKey {
    fn from_stops(stops_in: &[(f32, RgbaColor)]) -> Option<Self> {
        if stops_in.is_empty() || stops_in.len() > 8 {
            return None;
        }
        let mut stops = [(0u16, 0u32); 8];
        for (i, &(pos, col)) in stops_in.iter().enumerate() {
            let p = (pos.clamp(0.0, 1.0) * 1000.0).round() as u16;
            let r8 = (col.r.clamp(0.0, 1.0) * 255.0).round() as u32;
            let g8 = (col.g.clamp(0.0, 1.0) * 255.0).round() as u32;
            let b8 = (col.b.clamp(0.0, 1.0) * 255.0).round() as u32;
            let a8 = (col.a.clamp(0.0, 1.0) * 255.0).round() as u32;
            stops[i] = (p, (r8 << 24) | (g8 << 16) | (b8 << 8) | a8);
        }
        Some(Self {
            len: stops_in.len() as u8,
            stops,
        })
    }
}

const LINEAR_GRADIENT_CACHE_CAP: usize = 256;

struct GradientBrushCache {
    entries: HashMap<GradientBrushKey, (u64, ID2D1LinearGradientBrush)>,
    tick: u64,
}

impl GradientBrushCache {
    fn new() -> Self {
        Self {
            entries: HashMap::with_capacity(64),
            tick: 0,
        }
    }

    fn get(&mut self, key: &GradientBrushKey) -> Option<ID2D1LinearGradientBrush> {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let entry = self.entries.get_mut(key)?;
        entry.0 = tick;
        Some(entry.1.clone())
    }

    fn insert(&mut self, key: GradientBrushKey, brush: ID2D1LinearGradientBrush) {
        self.tick = self.tick.wrapping_add(1);
        if self.entries.len() >= LINEAR_GRADIENT_CACHE_CAP && !self.entries.contains_key(&key) {
            if let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (t, _))| *t)
                .map(|(k, _)| *k)
            {
                self.entries.remove(&oldest_key);
            }
        }
        self.entries.insert(key, (self.tick, brush));
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Multi-clip LRU capacity for timeline audio waveforms (`WIN-P0-3`: 1 -> 64).
pub const WAVEFORM_CACHE_CAPACITY: usize = 64;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct WaveformCacheKey {
    pub peaks_len: usize,
    pub peaks_hash: u64,
    pub wave_rect: [i32; 4],
    pub clip_rect: [i32; 4],
    pub radius_tenths: i32,
    pub gain_tenths: i32,
}

pub(crate) struct CachedWaveform {
    pub key: WaveformCacheKey,
    pub area_geom: ID2D1PathGeometry1,
    pub line_geom: ID2D1PathGeometry1,
    pub clip_geom: ID2D1RoundedRectangleGeometry,
}

/// Bounded LRU cache of `CachedWaveform` path geometries (`WIN-P0-3`: prevents multi-clip thrash).
pub(crate) struct WaveformLruCache {
    cap: usize,
    entries: HashMap<WaveformCacheKey, (u64, CachedWaveform)>,
    tick: u64,
}

impl WaveformLruCache {
    pub(crate) fn new(cap: usize) -> Self {
        let cap = cap.max(1);
        Self {
            cap,
            entries: HashMap::with_capacity(cap.min(64)),
            tick: 0,
        }
    }

    pub(crate) fn get(
        &mut self,
        key: &WaveformCacheKey,
    ) -> Option<(ID2D1PathGeometry1, ID2D1PathGeometry1, ID2D1RoundedRectangleGeometry)> {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let (t, c) = self.entries.get_mut(key)?;
        *t = tick;
        Some((c.area_geom.clone(), c.line_geom.clone(), c.clip_geom.clone()))
    }

    pub(crate) fn insert(&mut self, cached: CachedWaveform) {
        self.tick = self.tick.wrapping_add(1);
        let key = cached.key.clone();
        if self.entries.len() >= self.cap && !self.entries.contains_key(&key) {
            if let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (t, _))| *t)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&oldest_key);
            }
        }
        self.entries.insert(key, (self.tick, cached));
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn capacity(&self) -> usize {
        self.cap
    }
}

/// Shared single-device GPU context hosting D3D11, Direct2D, DirectWrite, DirectComposition,
/// compiled HLSL preview/blit shaders, cached D2D/DWrite/SVG resources, and the async video worker.
pub struct ZeroCopyGpuPipeline {
    pub d3d_device: ID3D11Device,
    pub d3d_context: ID3D11DeviceContext,
    pub dxgi_device: IDXGIDevice,
    pub d2d_factory: ID2D1Factory1,
    pub d2d_device: ID2D1Device,
    pub d2d_context: ID2D1DeviceContext,
    pub dwrite_factory: IDWriteFactory,
    pub(crate) bundled_fonts: Option<crate::fonts::BundledFontCollection>,
    pub dcomp_device: IDCompositionDevice,
    pub used_warp_fallback: bool,
    stroke_style: Option<ID2D1StrokeStyle>,
    dashed_stroke_style: Option<ID2D1StrokeStyle>,
    pub(crate) bitmap_cache: RefCell<BitmapCache>,
    brush_cache: RefCell<HashMap<u32, ID2D1SolidColorBrush>>,
    linear_gradient_cache: RefCell<GradientBrushCache>,
    text_format_cache: RefCell<HashMap<TextFormatKey, (IDWriteTextFormat, Option<IDWriteInlineObject>)>>,
    text_layout_cache: RefCell<TextLayoutLruCache>,
    icon_cache: RefCell<IconGeometryCache>,
    viewport_mask_cache: RefCell<Option<([i32; 4], ID2D1PathGeometry1)>>,
    pub(crate) playhead_head_geom: RefCell<Option<ID2D1PathGeometry1>>,
    pub(crate) waveform_cache: RefCell<WaveformLruCache>,
    public_dir: Option<std::path::PathBuf>,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    #[cfg(feature = "compositor-bridge")]
    ps_blit: ID3D11PixelShader,
    #[cfg(feature = "compositor-bridge")]
    blit_sampler: ID3D11SamplerState,
    cbuffer: ID3D11Buffer,
    perf_telemetry: RefCell<PerfTelemetry>,
    export_preview_paused: Cell<bool>,
    #[cfg(feature = "compositor-bridge")]
    compositor_session: RefCell<Option<crate::compositor_bridge::CompositorLiveSession>>,
    #[cfg(feature = "compositor-bridge")]
    async_video_worker: RefCell<Option<crate::compositor_bridge::AsyncVideoWorker>>,
    #[cfg(feature = "compositor-bridge")]
    async_scene_gen: Cell<u64>,
    #[cfg(feature = "compositor-bridge")]
    async_has_doc: Cell<bool>,
    #[cfg(feature = "compositor-bridge")]
    last_submitted_video_key: Cell<(u64, u64, u32, u32, bool, bool, u64)>,
    #[cfg(feature = "compositor-bridge")]
    last_clip_submit_key: Cell<(u64, u64, u16, u32, u32, bool, bool)>,
    #[cfg(feature = "compositor-bridge")]
    last_blitted_video_gen: Cell<u64>,
    #[cfg(feature = "compositor-bridge")]
    clip_preview_d2d_cache: RefCell<Vec<(usize, ID2D1Bitmap1)>>,
    cam_sidebar_loaded_path: RefCell<Option<String>>,
    cam_blur_effect: RefCell<Option<ID2D1Effect>>,
}

struct CachedPresenterTarget {
    backbuffer_ptr: usize,
    dpi_tenths: i32,
    rtv: ID3D11RenderTargetView,
    d2d_target: ID2D1Bitmap1,
}

pub struct DirectCompositionPresenter {
    pub target: IDCompositionTarget,
    pub visual: IDCompositionVisual,
    pub swap_chain: IDXGISwapChain1,
    pub frame_latency_handle: HANDLE,
    pub width: u32,
    pub height: u32,
    cached_targets: RefCell<Vec<CachedPresenterTarget>>,
}

impl DirectCompositionPresenter {
    fn get_or_create_targets(
        &self,
        gpu: &ZeroCopyGpuPipeline,
        backbuffer: &ID3D11Texture2D,
        dpi: f32,
    ) -> Result<(ID3D11RenderTargetView, ID2D1Bitmap1)> {
        let ptr = backbuffer.as_raw() as usize;
        let dpi_tenths = (dpi * 10.0).round() as i32;
        let mut cache = self.cached_targets.borrow_mut();
        if let Some(hit) = cache
            .iter()
            .find(|t| t.backbuffer_ptr == ptr && t.dpi_tenths == dpi_tenths)
        {
            return Ok((hit.rtv.clone(), hit.d2d_target.clone()));
        }
        cache.retain(|t| t.dpi_tenths == dpi_tenths);
        let mut rtv = None;
        unsafe {
            gpu.d3d_device
                .CreateRenderTargetView(backbuffer, None, Some(&mut rtv))?;
        }
        let rtv = rtv.context("missing cached presenter RTV")?;
        let dxgi_surface: IDXGISurface = backbuffer.cast()?;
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
            gpu.d2d_context
                .CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&bmp_props))
        }?;
        if cache.len() >= 4 {
            cache.clear();
        }
        cache.push(CachedPresenterTarget {
            backbuffer_ptr: ptr,
            dpi_tenths,
            rtv: rtv.clone(),
            d2d_target: d2d_target.clone(),
        });
        Ok((rtv, d2d_target))
    }

    /// Resize the composition swapchain cleanly (must release all D2D/RTV references first!).
    pub fn resize(&mut self, gpu: &ZeroCopyGpuPipeline, width: u32, height: u32) -> Result<()> {
        let new_w = width.max(2);
        let new_h = height.max(2);
        if new_w == self.width && new_h == self.height {
            return Ok(());
        }
        self.cached_targets.borrow_mut().clear();
        unsafe {
            gpu.d2d_context.SetTarget(None);
            gpu.d3d_context.OMSetRenderTargets(None, None);
            gpu.d3d_context.Flush();
            self.swap_chain
                .ResizeBuffers(
                    3,
                    new_w,
                    new_h,
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
                )
                .context("IDXGISwapChain1::ResizeBuffers failed")?;
            gpu.dcomp_device.Commit()?;
        }
        self.width = new_w;
        self.height = new_h;
        Ok(())
    }
}

impl Drop for DirectCompositionPresenter {
    fn drop(&mut self) {
        self.cached_targets.borrow_mut().clear();
        if !self.frame_latency_handle.is_invalid() && !self.frame_latency_handle.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.frame_latency_handle);
            }
        }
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
        let bundled_fonts =
            match crate::fonts::BundledFontCollection::load(&dwrite_factory, public_dir.as_deref()) {
                Ok(fonts) => Some(fonts),
                Err(err) => {
                    eprintln!("[win_gpu] bundled font collection load failed (falling back to system fonts): {err:#}");
                    None
                }
            };

        let dcomp_device: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi_device) }
            .context("DCompositionCreateDevice failed")?;

        let vs_blob = compile_hlsl("VSMain\0", "vs_5_0\0")?;
        let ps_blob = compile_hlsl("PSMain\0", "ps_5_0\0")?;
        #[cfg(feature = "compositor-bridge")]
        let ps_blit_blob = compile_hlsl("PSBlit\0", "ps_5_0\0")?;
        let mut vs = None;
        let mut ps = None;
        #[cfg(feature = "compositor-bridge")]
        let mut ps_blit = None;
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
            #[cfg(feature = "compositor-bridge")]
            d3d_device.CreatePixelShader(
                std::slice::from_raw_parts(
                    ps_blit_blob.GetBufferPointer() as *const u8,
                    ps_blit_blob.GetBufferSize(),
                ),
                None,
                Some(&mut ps_blit),
            )?;
        }
        #[cfg(feature = "compositor-bridge")]
        let blit_sampler = {
            let samp_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut sampler = None;
            unsafe { d3d_device.CreateSamplerState(&samp_desc, Some(&mut sampler)) }?;
            sampler
        };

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
            bundled_fonts,
            dcomp_device,
            used_warp_fallback,
            stroke_style,
            dashed_stroke_style,
            bitmap_cache: RefCell::new(BitmapCache::default()),
            brush_cache: RefCell::new(HashMap::with_capacity(64)),
            linear_gradient_cache: RefCell::new(GradientBrushCache::new()),
            text_format_cache: RefCell::new(HashMap::with_capacity(32)),
            text_layout_cache: RefCell::new(TextLayoutLruCache::new(TEXT_LAYOUT_CACHE_CAPACITY)),
            icon_cache: RefCell::new(IconGeometryCache::default()),
            viewport_mask_cache: RefCell::new(None),
            playhead_head_geom: RefCell::new(None),
            waveform_cache: RefCell::new(WaveformLruCache::new(WAVEFORM_CACHE_CAPACITY)),
            public_dir,
            vs: vs.context("missing VS")?,
            ps: ps.context("missing PS")?,
            #[cfg(feature = "compositor-bridge")]
            ps_blit: ps_blit.context("missing PSBlit")?,
            #[cfg(feature = "compositor-bridge")]
            blit_sampler: blit_sampler.context("missing blit sampler")?,
            cbuffer: cbuffer.context("missing constant buffer")?,
            perf_telemetry: RefCell::new(PerfTelemetry::disabled()),
            export_preview_paused: Cell::new(false),
            #[cfg(feature = "compositor-bridge")]
            compositor_session: RefCell::new(None),
            #[cfg(feature = "compositor-bridge")]
            async_video_worker: RefCell::new(None),
            #[cfg(feature = "compositor-bridge")]
            async_scene_gen: Cell::new(1),
            #[cfg(feature = "compositor-bridge")]
            async_has_doc: Cell::new(false),
            #[cfg(feature = "compositor-bridge")]
            last_submitted_video_key: Cell::new((u64::MAX, u64::MAX, 0, 0, false, false, 0)),
            #[cfg(feature = "compositor-bridge")]
            last_clip_submit_key: Cell::new((u64::MAX, u64::MAX, 0, 0, 0, false, false)),
            #[cfg(feature = "compositor-bridge")]
            last_blitted_video_gen: Cell::new(0),
            #[cfg(feature = "compositor-bridge")]
            clip_preview_d2d_cache: RefCell::new(Vec::new()),
            cam_sidebar_loaded_path: RefCell::new(None),
            cam_blur_effect: RefCell::new(None),
        })
    }

    pub fn set_perf_telemetry(&self, telemetry: PerfTelemetry) {
        *self.perf_telemetry.borrow_mut() = telemetry;
    }

    /// Pause or resume live async video preview decoding & GPU composition during active export (`EXP-P0-1`).
    pub fn set_export_preview_paused(&self, paused: bool) {
        self.export_preview_paused.set(paused);
        #[cfg(feature = "compositor-bridge")]
        {
            if let Some(worker) = self.async_video_worker.borrow().as_ref() {
                worker.set_paused(paused);
            }
        }
    }

    pub fn is_export_preview_paused(&self) -> bool {
        self.export_preview_paused.get()
    }

    /// Attach a low-latency zero-copy `DirectComposition` swapchain visual to `hwnd`
    /// (`FLIP_DISCARD`, 3 buffers, `FRAME_LATENCY_WAITABLE_OBJECT`, max latency = 1).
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
            BufferCount: 3,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
        };
        let swap_chain =
            unsafe { factory.CreateSwapChainForComposition(&self.d3d_device, &desc, None) }?;
        let sc2: IDXGISwapChain2 = swap_chain.cast()?;
        let frame_latency_handle = unsafe {
            let _ = sc2.SetMaximumFrameLatency(1);
            sc2.GetFrameLatencyWaitableObject()
        };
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
            frame_latency_handle,
            width: width.max(2),
            height: height.max(2),
            cached_targets: RefCell::new(Vec::with_capacity(3)),
        })
    }

    /// Close every video the preview keeps open, so Windows lets the user delete them.
    pub fn release_media(&self) {
        #[cfg(feature = "compositor-bridge")]
        if let Some(worker) = self.async_video_worker.borrow().as_ref() {
            worker.release_media();
        }
    }

    /// Release any cached live compositor decoders so a newly opened or recorded project starts clean.
    pub fn reset_compositor_session(&self) {
        #[cfg(feature = "compositor-bridge")]
        {
            *self.compositor_session.borrow_mut() = None;
            if let Some(worker) = self.async_video_worker.borrow().as_ref() {
                worker.clear_published();
            }
            self.async_scene_gen
                .set(self.async_scene_gen.get().wrapping_add(1).max(1));
            self.async_has_doc.set(false);
            self.last_submitted_video_key
                .set((u64::MAX, u64::MAX, 0, 0, false, false, 0));
            self.last_clip_submit_key
                .set((u64::MAX, u64::MAX, 0, 0, 0, false, false));
            self.last_blitted_video_gen.set(0);
            self.clip_preview_d2d_cache.borrow_mut().clear();
        }
    }

    /// Clear cached EditClip preview slot when closing or switching clips so stale frames never flash.
    pub fn clear_edit_clip_preview(&self) {
        #[cfg(feature = "compositor-bridge")]
        {
            if let Some(w) = self.async_video_worker.borrow().as_ref() {
                w.clear_clip_published();
            }
            self.last_clip_submit_key
                .set((u64::MAX, u64::MAX, 0, 0, 0, false, false));
            self.clip_preview_d2d_cache.borrow_mut().clear();
        }
    }

    /// Upload precomputed off-UI-thread sidebar webcam bitmaps (`__cam_static__`, `__cam_blur__`,
    /// and optional ONNX alpha-matted `__cam_cutout__`) into the D2D bitmap cache once per source.
    pub fn set_webcam_sidebar_bitmaps(&self, assets: &WebcamSidebarAssets) {
        let mut cache = self.bitmap_cache.borrow_mut();
        cache.set_bgra_bitmap(
            &self.d2d_context,
            "__cam_static__",
            assets.width,
            assets.height,
            &assets.static_bgra,
        );
        cache.set_bgra_bitmap(
            &self.d2d_context,
            "__cam_blur__",
            assets.width,
            assets.height,
            &assets.blur_bgra,
        );
        if let Some(ref cutout) = assets.cutout_bgra {
            cache.set_bgra_bitmap(
                &self.d2d_context,
                "__cam_cutout__",
                assets.width,
                assets.height,
                cutout,
            );
        } else {
            cache.remove_bitmap("__cam_cutout__");
        }
        *self.cam_sidebar_loaded_path.borrow_mut() = Some(assets.cam_path.clone());
    }

    pub fn clear_webcam_sidebar_bitmaps(&self) {
        let mut cache = self.bitmap_cache.borrow_mut();
        cache.remove_bitmap("__cam_static__");
        cache.remove_bitmap("__cam_blur__");
        cache.remove_bitmap("__cam_cutout__");
        *self.cam_sidebar_loaded_path.borrow_mut() = None;
    }

    /// Zero-copy `ID2D1Bitmap1` view over the latest shared VRAM texture published by
    /// `AsyncVideoWorker` for `ActiveDialog::EditClip` (cached by `ID3D11Texture2D` pointer, 0 copies!).
    pub(crate) unsafe fn latest_edit_clip_d2d_bitmap(&self) -> Option<ID2D1Bitmap1> {
        #[cfg(feature = "compositor-bridge")]
        {
            let (tex, _w, _h) = self
                .async_video_worker
                .borrow()
                .as_ref()
                .and_then(|w| w.latest_clip_tex())?;
            let ptr = tex.as_raw() as usize;
            {
                let cache = self.clip_preview_d2d_cache.borrow();
                if let Some((_, bmp)) = cache.iter().find(|(p, _)| *p == ptr) {
                    return Some(bmp.clone());
                }
            }
            let surf: IDXGISurface = tex.cast().ok()?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let bmp = self
                .d2d_context
                .CreateBitmapFromDxgiSurface(&surf, Some(&props))
                .ok()?;
            let mut cache = self.clip_preview_d2d_cache.borrow_mut();
            if cache.len() >= 6 {
                cache.remove(0);
            }
            cache.push((ptr, bmp.clone()));
            Some(bmp)
        }
        #[cfg(not(feature = "compositor-bridge"))]
        {
            None
        }
    }

    /// True when the background video worker has published a newer cross-device GPU frame
    /// than the last one blitted onto the UI swapchain.
    pub fn has_unrendered_video_frame(&self) -> bool {
        #[cfg(feature = "compositor-bridge")]
        {
            self.async_video_worker
                .borrow()
                .as_ref()
                .is_some_and(|w| w.published_generation() > self.last_blitted_video_gen.get())
        }
        #[cfg(not(feature = "compositor-bridge"))]
        {
            false
        }
    }

    /// Current published frame generation from the async video worker (`0` if none yet).
    pub fn async_video_published_gen(&self) -> u64 {
        #[cfg(feature = "compositor-bridge")]
        {
            self.async_video_worker
                .borrow()
                .as_ref()
                .map_or(0, |w| w.published_generation())
        }
        #[cfg(not(feature = "compositor-bridge"))]
        {
            0
        }
    }

    /// Return the auto-reset Win32 `HANDLE` signaled whenever the background video worker
    /// publishes a fresh zero-copy GPU texture (for `MsgWaitForMultipleObjectsEx`).
    pub fn video_ready_event(&self) -> Option<HANDLE> {
        #[cfg(feature = "compositor-bridge")]
        {
            self.async_video_worker
                .borrow()
                .as_ref()
                .map(|w| w.ready_event_handle())
        }
        #[cfg(not(feature = "compositor-bridge"))]
        {
            None
        }
    }

    /// Submit the latest playback/scrub target to the background async video worker in O(1)
    /// without blocking the UI thread.
    pub fn submit_async_video_target(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
        scale: f32,
        doc_changed: bool,
    ) {
        if self.export_preview_paused.get() {
            return;
        }
        #[cfg(feature = "compositor-bridge")]
        {
            if state.mode != EditorWorkspaceMode::Edit || state.doc.timeline.clips.is_empty() {
                if let Some(worker) = self.async_video_worker.borrow().as_ref() {
                    worker.clear_published();
                }
                return;
            }
            let vp_w = (layout.viewport.width * scale).round().max(2.0) as u32;
            let vp_h = (layout.viewport.height * scale).round().max(2.0) as u32;
            {
                let mut w_opt = self.async_video_worker.borrow_mut();
                if w_opt.is_none() {
                    let telemetry = self.perf_telemetry.borrow().clone();
                    match crate::compositor_bridge::AsyncVideoWorker::spawn(
                        self.d3d_device.clone(),
                        self.used_warp_fallback,
                        vp_w,
                        vp_h,
                        telemetry,
                    ) {
                        Ok(w) => *w_opt = Some(w),
                        Err(err) => {
                            eprintln!("[win_gpu] AsyncVideoWorker::spawn failed: {err:#}");
                            return;
                        }
                    }
                }
            }
            // While `ActiveDialog::EditClip` is open, route `AsyncVideoWorker` exclusively to the
            // clip's zero-copy D3D11VA preview (freezing main-stage decode behind the dimmed scrim).
            if state.dialog == ActiveDialog::EditClip {
                if let Some(pv) = layout.edit_clip_preview_rect {
                    let clip_path = state
                        .editing_clip_id
                        .as_deref()
                        .and_then(|cid| state.doc.timeline.clips.iter().find(|c| c.id == cid))
                        .or_else(|| state.doc.timeline.clips.first())
                        .and_then(|c| state.doc.assets.iter().find(|a| a.id == c.asset_id))
                        .map(|a| a.original_path.clone());
                    if let Some(video_path) = clip_path {
                        let pv_w = (pv.width * scale).round().clamp(160.0, 1280.0) as u32;
                        let pv_h = (pv.height * scale).round().clamp(90.0, 720.0) as u32;
                        let (src_time_sec, rot_deg, is_playing, clip_scrubbing) = (
                            state.edit_clip_playhead_sec,
                            state.edit_clip_rotation_deg,
                            state.edit_clip_playing,
                            matches!(state.active_drag, Some(ActiveDrag::EditClipTrim { .. })),
                        );
                        let mut path_hash: u64 = 0xcbf2_9ce4_8422_2325;
                        for &b in video_path.as_bytes() {
                            path_hash ^= b as u64;
                            path_hash = path_hash.wrapping_mul(0x100_0000_01b3);
                        }
                        let clip_key = (
                            path_hash,
                            src_time_sec.to_bits(),
                            rot_deg,
                            pv_w,
                            pv_h,
                            is_playing,
                            clip_scrubbing,
                        );
                        if self.last_clip_submit_key.get() == clip_key {
                            return;
                        }
                        self.last_clip_submit_key.set(clip_key);
                        let req = crate::compositor_bridge::VideoWorkerRequest {
                            timeline_sec: state.timeline_sec,
                            anim_override_sec: None,
                            playing: is_playing,
                            scrubbing: clip_scrubbing,
                            vp_w,
                            vp_h,
                            scene_gen: self.async_scene_gen.get(),
                            doc_update: None,
                            clip_preview: Some(crate::compositor_bridge::ClipPreviewRequest {
                                video_path,
                                source_time_sec: src_time_sec,
                                rotation_deg: rot_deg,
                                pv_w,
                                pv_h,
                            }),
                        };
                        if let Some(worker) = self.async_video_worker.borrow().as_ref() {
                            worker.submit(req);
                        }
                    }
                }
                return;
            }
            let need_doc = doc_changed || !self.async_has_doc.get();
            if need_doc {
                self.async_scene_gen
                    .set(self.async_scene_gen.get().wrapping_add(1).max(1));
                self.async_has_doc.set(true);
            }
            let scrubbing = matches!(state.active_drag, Some(ActiveDrag::TimelineScrub));
            let anim_override = preview_wallpaper_anim_override(state);
            let scene_gen = self.async_scene_gen.get();
            let anim_bits = anim_override.map_or(u64::MAX, f64::to_bits);
            let submit_key = (
                state.timeline_sec.to_bits(),
                anim_bits,
                vp_w,
                vp_h,
                state.playing,
                scrubbing,
                scene_gen,
            );
            if !need_doc && self.last_submitted_video_key.get() == submit_key {
                return;
            }
            self.last_submitted_video_key.set(submit_key);
            let req = crate::compositor_bridge::VideoWorkerRequest {
                timeline_sec: state.timeline_sec,
                anim_override_sec: anim_override,
                playing: state.playing,
                scrubbing,
                vp_w,
                vp_h,
                scene_gen,
                doc_update: if need_doc {
                    Some(Arc::new(if state.export_credit {
                        openscreen_core::export::with_made_with_credit(&state.doc)
                    } else {
                        state.doc.clone()
                    }))
                } else {
                    None
                },
                clip_preview: None,
            };
            if let Some(worker) = self.async_video_worker.borrow().as_ref() {
                worker.submit(req);
            }
        }
        #[cfg(not(feature = "compositor-bridge"))]
        {
            let _ = (state, layout, scale, doc_changed);
        }
    }

    /// Render one editor frame directly into `presenter`'s waitable DXGI swapchain using cached
    /// backbuffer RTV/D2D targets and the **non-blocking** async video worker (`< 1.5 ms` UI thread!).
    pub fn render_to_presenter(
        &self,
        presenter: &DirectCompositionPresenter,
        state: &EditorPilotState,
        dpi: f32,
    ) -> Result<EditorLayout> {
        let scale = (dpi / 96.0).max(1.0);
        let logical_w = presenter.width.max(2) as f32 / scale;
        let logical_h = presenter.height.max(2) as f32 / scale;
        let layout = compute_editor_layout(state, logical_w, logical_h);
        self.render_to_presenter_with_layout(presenter, state, &layout, dpi)?;
        Ok(layout)
    }

    /// Fast-path presenter render taking an already-computed `EditorLayout` (zero redundant layout!).
    pub fn render_to_presenter_with_layout(
        &self,
        presenter: &DirectCompositionPresenter,
        state: &EditorPilotState,
        layout: &EditorLayout,
        dpi: f32,
    ) -> Result<()> {
        let backbuffer: ID3D11Texture2D = unsafe { presenter.swap_chain.GetBuffer(0) }?;
        let (rtv, d2d_target) = presenter.get_or_create_targets(self, &backbuffer, dpi)?;
        self.render_into_targets(
            &rtv,
            &d2d_target,
            presenter.width,
            presenter.height,
            dpi,
            state,
            layout,
            true,
        )?;
        unsafe {
            // DirectComposition automatically presents flip-model swapchain updates on `Present(1, 0)`
            // without needing a redundant cross-process `dcomp_device.Commit()` every frame!
            presenter.swap_chain.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    /// Render the full 3D HLSL preview + Direct2D chrome + DirectWrite text onto any D3D11 BGRA texture
    /// (synchronous offscreen path used by unit tests & `render_to_bgra_pixels`).
    pub fn render_to_texture(
        &self,
        target_tex: &ID3D11Texture2D,
        width_px: u32,
        height_px: u32,
        dpi: f32,
        state: &EditorPilotState,
    ) -> Result<EditorLayout> {
        self.render_to_texture_with_mode(target_tex, width_px, height_px, dpi, state, false)
    }

    /// Render onto `target_tex` choosing between synchronous compositor (`use_async_video = false`)
    /// or the live non-blocking dedicated-device `AsyncVideoWorker` (`use_async_video = true`).
    pub fn render_to_texture_with_mode(
        &self,
        target_tex: &ID3D11Texture2D,
        width_px: u32,
        height_px: u32,
        dpi: f32,
        state: &EditorPilotState,
        use_async_video: bool,
    ) -> Result<EditorLayout> {
        let scale = (dpi / 96.0).max(1.0);
        let logical_w = width_px.max(2) as f32 / scale;
        let logical_h = height_px.max(2) as f32 / scale;
        let layout = compute_editor_layout(state, logical_w, logical_h);

        let mut rtv = None;
        unsafe {
            self.d3d_device
                .CreateRenderTargetView(target_tex, None, Some(&mut rtv))?;
        }
        let rtv = rtv.context("missing RTV")?;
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
        self.render_into_targets(
            &rtv,
            &d2d_target,
            width_px,
            height_px,
            dpi,
            state,
            &layout,
            use_async_video,
        )?;
        Ok(layout)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_into_targets(
        &self,
        rtv: &ID3D11RenderTargetView,
        d2d_target: &ID2D1Bitmap1,
        width_px: u32,
        height_px: u32,
        dpi: f32,
        state: &EditorPilotState,
        layout: &EditorLayout,
        use_async_video: bool,
    ) -> Result<()> {
        let scale = (dpi / 96.0).max(1.0);
        let logical_w = width_px.max(2) as f32 / scale;
        let logical_h = height_px.max(2) as f32 / scale;
        let tokens = state.tokens();

        #[cfg(feature = "compositor-bridge")]
        let mut blitted_main_slot: Option<usize> = None;
        #[cfg(feature = "compositor-bridge")]
        let mut blitted_clip_slot: Option<usize> = None;

        #[cfg(feature = "compositor-bridge")]
        let composited_via_bridge = if state.mode == EditorWorkspaceMode::Edit
            && !state.doc.timeline.clips.is_empty()
        {
            if use_async_video {
                // Non-blocking live path: submit latest timestamp to background worker (unless
                // live preview is paused for export, `EXP-P0-1`) and immediately blit the latest
                // published zero-copy GPU SRV synchronized via D3D11.4 GPU fence (`WIN-P0-1`)!
                if !self.export_preview_paused.get() {
                    self.submit_async_video_target(state, layout, scale, state.scene_dirty);
                }
                let latest = self
                    .async_video_worker
                    .borrow()
                    .as_ref()
                    .and_then(|w| {
                        let (srv, sw, sh, slot_idx, fence_val) = w.latest_srv_with_sync()?;
                        w.wait_ui_gpu(&self.d3d_context, fence_val);
                        Some(((srv, sw, sh, slot_idx), w.published_generation()))
                    });
                if let Some(((srv, _sw, _sh, slot_idx), pub_gen)) = latest {
                    blitted_main_slot = Some(slot_idx);
                    unsafe {
                        // Direct2D leaves custom blend, depth/stencil, scissor, and rasterizer
                        // states bound after `EndDraw()` — reset them explicitly before raw D3D11!
                        self.d3d_context.OMSetBlendState(None, None, 0xffff_ffff);
                        self.d3d_context.OMSetDepthStencilState(None, 0);
                        self.d3d_context.RSSetState(None);
                        self.d3d_context.RSSetScissorRects(None);
                        self.d3d_context.GSSetShader(None, None);

                        let c = tokens.bg.to_array();
                        self.d3d_context.ClearRenderTargetView(rtv, &c);
                        let vp = D3D11_VIEWPORT {
                            TopLeftX: layout.viewport.x * scale,
                            TopLeftY: layout.viewport.y * scale,
                            Width: (layout.viewport.width * scale).max(1.0),
                            Height: (layout.viewport.height * scale).max(1.0),
                            MinDepth: 0.0,
                            MaxDepth: 1.0,
                        };
                        self.d3d_context.RSSetViewports(Some(&[vp]));
                        self.d3d_context
                            .OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                        self.d3d_context.IASetInputLayout(None);
                        self.d3d_context
                            .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                        self.d3d_context.VSSetShader(&self.vs, None);
                        self.d3d_context.PSSetShader(&self.ps_blit, None);
                        self.d3d_context
                            .PSSetShaderResources(0, Some(&[Some(srv)]));
                        self.d3d_context
                            .PSSetSamplers(0, Some(&[Some(self.blit_sampler.clone())]));
                        self.d3d_context.Draw(4, 0);
                        self.d3d_context.PSSetShaderResources(0, Some(&[None]));
                        self.d3d_context.PSSetSamplers(0, Some(&[None]));
                        self.d3d_context.VSSetShader(None, None);
                        self.d3d_context.PSSetShader(None, None);
                        self.d3d_context.OMSetRenderTargets(None, None);
                    }
                    self.last_blitted_video_gen.set(pub_gen);
                    true
                } else {
                    false
                }
            } else {
                // Synchronous offscreen path (unit tests & deterministic single-frame captures).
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
                    session.set_anim_time_override(preview_wallpaper_anim_override(state));
                    session.seek(&state.doc, state.timeline_sec);
                    let vp = openscreen_core::surface::ViewportRect {
                        x: layout.viewport.x * scale,
                        y: layout.viewport.y * scale,
                        width: layout.viewport.width * scale,
                        height: layout.viewport.height * scale,
                        scale,
                    };
                    unsafe {
                        self.d3d_context.OMSetBlendState(None, None, 0xffff_ffff);
                        self.d3d_context.OMSetDepthStencilState(None, 0);
                        self.d3d_context.RSSetState(None);
                        self.d3d_context.RSSetScissorRects(None);
                        self.d3d_context.IASetInputLayout(None);
                        self.d3d_context.GSSetShader(None, None);
                        let c = tokens.bg.to_array();
                        self.d3d_context.ClearRenderTargetView(rtv, &c);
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
            }
        } else {
            false
        };
        #[cfg(not(feature = "compositor-bridge"))]
        let composited_via_bridge = {
            let _ = use_async_video;
            false
        };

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

                self.d3d_context.OMSetBlendState(None, None, 0xffff_ffff);
                self.d3d_context.OMSetDepthStencilState(None, 0);
                self.d3d_context.RSSetState(None);
                self.d3d_context.RSSetScissorRects(None);
                self.d3d_context.GSSetShader(None, None);

                let vp = D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: width_px as f32,
                    Height: height_px as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                };
                self.d3d_context.RSSetViewports(Some(&[vp]));
                self.d3d_context
                    .OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                self.d3d_context.IASetInputLayout(None);
                self.d3d_context
                    .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                self.d3d_context.VSSetShader(&self.vs, None);
                self.d3d_context.PSSetShader(&self.ps, None);
                self.d3d_context
                    .PSSetConstantBuffers(0, Some(&[Some(self.cbuffer.clone())]));
                self.d3d_context.Draw(4, 0);
                self.d3d_context.PSSetConstantBuffers(0, Some(&[None]));
                self.d3d_context.VSSetShader(None, None);
                self.d3d_context.PSSetShader(None, None);
                self.d3d_context.OMSetRenderTargets(None, None);
            }
        }

        // Queue GPU-side Wait before `BeginDraw()` when `EditClip` will
        // sample a cross-device shared VRAM texture via Direct2D (`WIN-P0-1`).
        #[cfg(feature = "compositor-bridge")]
        if use_async_video && state.dialog == ActiveDialog::EditClip {
            if let Some(w) = self.async_video_worker.borrow().as_ref() {
                if let Some((_, _, _, clip_idx, clip_fence)) = w.latest_clip_tex_with_sync() {
                    w.wait_ui_gpu(&self.d3d_context, clip_fence);
                    blitted_clip_slot = Some(clip_idx);
                }
            }
        }

        // Direct2D + DirectWrite overlay drawing onto the EXACT SAME GPU texture (`IDXGISurface`)
        // using logical DIP coordinates with the live monitor DPI applied.
        // Guarantee `EndDraw()` + `SetTarget(None)` ALWAYS run even if scene drawing errors,
        // so `ID2D1DeviceContext` can never become wedged in an unclosed batch!
        unsafe {
            self.d2d_context.SetDpi(dpi, dpi);
            self.d2d_context.SetTarget(d2d_target);
            self.d2d_context.BeginDraw();

            let draw_res = self.draw_editor_scene(state, layout, composited_via_bridge);

            let end_res = self
                .d2d_context
                .EndDraw(None, None)
                .context("ID2D1DeviceContext::EndDraw failed");
            self.d2d_context.SetTarget(None);
            #[cfg(feature = "compositor-bridge")]
            if blitted_main_slot.is_some() || blitted_clip_slot.is_some() {
                if let Some(w) = self.async_video_worker.borrow().as_ref() {
                    w.signal_ui_read_complete(
                        &self.d3d_context,
                        blitted_main_slot,
                        blitted_clip_slot,
                    );
                }
            }
            draw_res?;
            end_res?;
        }
        Ok(())
    }

    unsafe fn draw_editor_scene(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
        has_live_video_frame: bool,
    ) -> Result<()> {
        let tokens = state.tokens();
        let profile = state.design_profile();
        let radii = profile.radii;
        let r_panel = radii.panel;
        let r_pop = radii.popover;
        let r_ctrl = radii.control;
        let r_btn = radii.timeline_region;
        let hover = state.hover_point;
        let is_hov = |r: RectF| hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
        let is_pressed = |r: RectF| state.is_rect_pressed(r);

        let surface_b = self.make_brush(tokens.surface)?;
        let surface1_b = self.make_brush(tokens.surface_1)?;
        let surface2_b = self.make_brush(tokens.surface_2)?;
        let surface3_b = self.make_brush(tokens.surface_3)?;
        let press_wash_b = self.make_brush(RgbaColor::from_hex(
            0x000000,
            if tokens.mode == ThemeMode::Dark { 0.22 } else { 0.12 },
        ))?;
        let border_b = self.make_brush(tokens.border)?;
        let border_hi_b = self.make_brush(tokens.border_hi)?;
        let brand_b = self.make_brush(tokens.brand)?;
        let accent_soft_b = self.make_brush(tokens.accent_soft)?;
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
                    // Clip outer preview viewport corners to 10px rounded frame using a cached
                    // exclusion geometry (eliminates per-frame CombineWithGeometry!).
                    let vp_r = RectF {
                        x: layout.viewport.x,
                        y: layout.viewport.y,
                        width: layout.viewport.width,
                        height: layout.viewport.height,
                    };
                    let vp_key = [
                        (vp_r.x * 2.0).round() as i32,
                        (vp_r.y * 2.0).round() as i32,
                        (vp_r.width * 2.0).round() as i32,
                        (vp_r.height * 2.0).round() as i32,
                    ];
                    let mask_geom = {
                        let mut cache = self.viewport_mask_cache.borrow_mut();
                        if let Some((k, g)) = cache.as_ref() {
                            if *k == vp_key {
                                Some(g.clone())
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                        .or_else(|| {
                            let outer = self.d2d_factory.CreateRectangleGeometry(&d2d_rect(vp_r)).ok()?;
                            let rounded = self
                                .d2d_factory
                                .CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                                    rect: d2d_rect(vp_r),
                                    radiusX: 10.0,
                                    radiusY: 10.0,
                                })
                                .ok()?;
                            let mask = self.d2d_factory.CreatePathGeometry().ok()?;
                            let sink = mask.Open().ok()?;
                            let _ = outer.CombineWithGeometry(
                                &rounded,
                                D2D1_COMBINE_MODE_EXCLUDE,
                                None,
                                0.25,
                                &sink,
                            );
                            let _ = sink.Close();
                            *cache = Some((vp_key, mask.clone()));
                            Some(mask)
                        })
                    };
                    if let Some(mask) = mask_geom {
                        let bg_b = self.make_brush(tokens.bg)?;
                        self.d2d_context.FillGeometry(&mask, &bg_b, None);
                    }
                } else {
                    self.draw_studio_preview_card(state, layout)?;
                }
                let show_manual_zoom_focus = !state.doc.auto_focus_all()
                    && state.selected_id.as_deref().is_some_and(|sel_id| {
                        state.doc.zoom_ranges.iter().any(|z| {
                            z.id == sel_id
                                && z.focus_mode
                                    != Some(openscreen_core::document::ZoomFocusMode::Auto)
                        })
                    });
                if show_manual_zoom_focus {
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
                if let Some(sel_id) = state.selected_id.as_deref() {
                    if let Some(ov) = layout.overlays.iter().rev().find(|o| o.id == sel_id) {
                        let ar = crate::ui_model::annotation_gimbal_rect(ov);
                        self.stroke_round(ar, 4.0, &brand_b, 1.5);
                        let white_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.98))?;
                        for (hx, hy) in [
                            (ar.x, ar.y),
                            (ar.x + ar.width, ar.y),
                            (ar.x, ar.y + ar.height),
                            (ar.x + ar.width, ar.y + ar.height),
                        ] {
                            let hr = RectF { x: hx - 4.0, y: hy - 4.0, width: 8.0, height: 8.0 };
                            self.fill_round(hr, 2.0, &white_b);
                            self.stroke_round(hr, 2.0, &brand_b, 1.25);
                        }
                    }
                }
            }
            EditorWorkspaceMode::Media => {
                self.draw_media_stage(state, layout)?;
            }
            EditorWorkspaceMode::Rec => {
                self.draw_rec_stage(state, layout)?;
            }
        }

        // ── 2. TopBar (`57px`, matching EditorTopBar.tsx + EditorShellV4.module.css) ──
        let bg_b = self.make_brush(tokens.bg)?;
        let rule_soft_b = self.make_brush(tokens.shell_rule_soft)?;
        let warn_soft_b = self.make_brush(tokens.warn_soft)?;
        self.d2d_context.FillRectangle(&d2d_rect(layout.topbar), &bg_b);
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: 0.0, y: layout.topbar.height - 0.5 },
            D2D_POINT_2F { x: layout.width, y: layout.topbar.height - 0.5 },
            &rule_soft_b,
            1.0,
            None,
        );

        // Chat toggle icon button (Edit mode only, matching EditorTopBar.tsx)
        if layout.chat_toggle_btn.width > 0.0 {
            if state.chat_open {
                self.fill_round(layout.chat_toggle_btn, 9.0, &accent_soft_b);
                if is_pressed(layout.chat_toggle_btn) {
                    self.fill_round(layout.chat_toggle_btn, 9.0, &press_wash_b);
                }
            } else if is_pressed(layout.chat_toggle_btn) {
                self.fill_round(layout.chat_toggle_btn, 9.0, &surface3_b);
            } else if is_hov(layout.chat_toggle_btn) {
                self.fill_round(layout.chat_toggle_btn, 9.0, &surface2_b);
            }
            self.draw_vec_icon(
                VectorIcon::PanelLeft,
                layout.chat_toggle_btn.x + layout.chat_toggle_btn.width * 0.5,
                layout.chat_toggle_btn.y + layout.chat_toggle_btn.height * 0.5,
                16.5,
                if state.chat_open { tokens.brand } else { tokens.muted },
            );
            let sep_x = if layout.rtl {
                layout.chat_toggle_btn.x - 14.0
            } else {
                layout.chat_toggle_btn.x + layout.chat_toggle_btn.width + 14.0
            };
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: sep_x.round() + 0.5, y: 19.0 },
                D2D_POINT_2F { x: sep_x.round() + 0.5, y: 37.0 },
                &border_b,
                1.0,
                None,
            );
        }

        // Brand button (Real embedded `openscreen-mark.png` 24×24 + "OpenScreen" 15px + ChevronDown)
        if is_pressed(layout.brand_menu_btn) {
            self.fill_round(layout.brand_menu_btn, 9.0, &surface3_b);
        } else if state.app_menu_open || is_hov(layout.brand_menu_btn) {
            self.fill_round(layout.brand_menu_btn, 9.0, &surface2_b);
        }
        {
            let mut cache = self.bitmap_cache.borrow_mut();
            if let Some(logo_bmp) = cache.get_brand_logo(&self.d2d_context).cloned() {
                let logo_x = if layout.rtl {
                    layout.brand_menu_btn.x + layout.brand_menu_btn.width - 31.0
                } else {
                    layout.brand_menu_btn.x + 7.0
                };
                cache.draw_rounded_cover(
                    &self.d2d_context,
                    &logo_bmp,
                    RectF {
                        x: logo_x,
                        y: layout.brand_menu_btn.y + (layout.brand_menu_btn.height - 24.0) * 0.5,
                        width: 24.0,
                        height: 24.0,
                    },
                    4.0,
                );
            }
        }
        self.draw_text(
            "OpenScreen",
            RectF {
                x: layout.brand_menu_btn.x + if layout.rtl { 24.0 } else { 39.0 },
                y: layout.brand_menu_btn.y,
                width: layout.brand_menu_btn.width - 56.0,
                height: layout.brand_menu_btn.height,
            },
            15.0,
            DWRITE_FONT_WEIGHT_BOLD,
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
                layout.brand_menu_btn.x + layout.brand_menu_btn.width - 12.0
            },
            layout.brand_menu_btn.y + layout.brand_menu_btn.height * 0.5,
            13.0,
            tokens.muted,
        );
        let brand_sep_x = if layout.rtl {
            layout.brand_menu_btn.x - 9.0
        } else {
            layout.brand_menu_btn.x + layout.brand_menu_btn.width + 9.0
        };
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: brand_sep_x.round() + 0.5, y: 19.0 },
            D2D_POINT_2F { x: brand_sep_x.round() + 0.5, y: 37.0 },
            &border_b,
            1.0,
            None,
        );

        // Project Title + inline Save Status Dot (follows actual measured title width, matching `.projectSlot`)
        if state.focused_input == Some(InputFocusTarget::ProjectTitle) {
            self.fill_round(layout.project_badge_rect, r_btn, &surface_b);
            self.stroke_round(layout.project_badge_rect, r_btn, &brand_b, 1.0);
        } else if is_pressed(layout.project_badge_rect) {
            self.fill_round(layout.project_badge_rect, r_btn, &surface2_b);
            self.stroke_round(layout.project_badge_rect, r_btn, &border_hi_b, 1.0);
        } else if is_hov(layout.project_badge_rect) {
            self.fill_round(layout.project_badge_rect, r_btn, &surface1_b);
            self.stroke_round(layout.project_badge_rect, r_btn, &border_b, 1.0);
        }
        let max_title_w = (layout.project_badge_rect.width - 28.0).max(40.0);
        let title_x = if layout.rtl {
            layout.project_badge_rect.x + 18.0
        } else {
            layout.project_badge_rect.x + 10.0
        };
        self.draw_text_ellipsized(
            &state.doc.project.title,
            RectF {
                x: title_x,
                y: layout.project_badge_rect.y,
                width: max_title_w,
                height: layout.project_badge_rect.height,
            },
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            tokens.fg_emphasis,
            &state.locale,
        )?;
        let title_w = self
            .measure_text_width(
                &state.doc.project.title,
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                &state.locale,
            )
            .min(max_title_w);
        let dot_cx = if layout.rtl {
            (layout.project_badge_rect.x + layout.project_badge_rect.width - 10.0 - title_w - 14.0)
                .max(layout.project_badge_rect.x + 7.0)
        } else {
            (title_x + title_w + 15.0)
                .min(layout.project_badge_rect.x + layout.project_badge_rect.width - 7.0)
        };
        let dot_cy = layout.project_badge_rect.y + layout.project_badge_rect.height * 0.5;
        // 3px soft halo matching `.saveDot { box-shadow: 0 0 0 3px var(--accent-soft); }`
        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: dot_cx, y: dot_cy },
                radiusX: 6.5,
                radiusY: 6.5,
            },
            if state.dirty { &warn_soft_b } else { &accent_soft_b },
        );
        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: dot_cx, y: dot_cy },
                radiusX: 3.5,
                radiusY: 3.5,
            },
            if state.dirty { &warn_b } else { &brand_b },
        );

        // Centered Mode Switcher (`Media | Edit | Record`) matching Fluent 2 Windows radii
        let opaque_hc_b = if profile.accessibility.prefers_opaque() {
            Some(self.make_brush(match tokens.mode {
                ThemeMode::Dark => RgbaColor::from_hex(0xd4dbe6, 1.0),
                ThemeMode::Light => RgbaColor::from_hex(0x0f172a, 1.0),
            })?)
        } else {
            None
        };
        let r_mode_inner = CornerRadiusScale::concentric_inner(r_panel, 2.0, r_ctrl);
        self.fill_round(layout.mode_switch_bg, r_panel, &surface1_b);
        if let Some(ref hc_b) = opaque_hc_b {
            self.stroke_round(layout.mode_switch_bg, r_panel, hc_b, 1.5);
        } else {
            self.stroke_round(layout.mode_switch_bg, r_panel, &border_b, 1.0);
        }
        let labels = state.mode_labels();
        let tabs = [
            (layout.mode_media_btn, EditorWorkspaceMode::Media, VectorIcon::Film),
            (layout.mode_edit_btn, EditorWorkspaceMode::Edit, VectorIcon::Scissors),
            (layout.mode_rec_btn, EditorWorkspaceMode::Rec, VectorIcon::RecordDot),
        ];
        let font = labels.iter().zip(&tabs).fold(13.0_f32, |size, (label, (rect, _, _))| {
            let measured = self.measure_text_width(label, 13., DWRITE_FONT_WEIGHT_SEMI_BOLD, FontFamilyKind::Ui, &state.locale);
            size.min(13. * (rect.width - 12.) / measured.max(1.))
        });
        for (label, (rect, mode, icon)) in labels.into_iter().zip(tabs) {
            let active = state.mode == mode;
            if active {
                self.fill_round(rect, r_mode_inner, &surface3_b);
                if is_pressed(rect) {
                    self.fill_round(rect, r_mode_inner, &press_wash_b);
                }
            } else if is_pressed(rect) {
                self.fill_round(rect, r_mode_inner, &surface3_b);
            } else if is_hov(rect) {
                self.fill_round(rect, r_mode_inner, &surface2_b);
            }
            if font < 11. {
                self.draw_vec_icon(icon, rect.x + rect.width * 0.5, rect.y + rect.height * 0.5, 15.,
                    if active { tokens.fg_emphasis } else { tokens.muted });
                continue;
            }
            self.draw_text_ellipsized(
                label,
                rect,
                font,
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

        // Right cluster matching Electron EditorTopBar.tsx: Undo, Redo, SwatchBook Presets, [Update pill if available], Export
        if layout.topbar_update_btn.width > 0.0 {
            let ub = layout.topbar_update_btn;
            let blue_fill = self.make_brush(if is_pressed(ub) {
                RgbaColor::from_hex(0x1e40af, 1.0)
            } else if is_hov(ub) {
                RgbaColor::from_hex(0x1d4ed8, 1.0)
            } else {
                RgbaColor::from_hex(0x2563eb, 0.96)
            })?;
            self.fill_round(ub, r_btn, &blue_fill);
            let ulbl = crate::ui_model::format_update_available_label(
                &state.locale,
                state.available_update_version.as_deref().unwrap_or(""),
            );
            if ub.width < 50.0 {
                self.draw_vec_icon(
                    VectorIcon::CircleArrowDown,
                    ub.x + 16.0,
                    ub.y + 16.0,
                    16.0,
                    RgbaColor::from_hex(0xffffff, 1.0),
                );
            } else {
            self.draw_text_ellipsized(
                &ulbl,
                ub,
                11.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                RgbaColor::from_hex(0xffffff, 1.0),
                &state.locale,
            )?;
            }
        }
        let can_undo = state.history.can_undo();
        let can_redo = state.history.can_redo();
        for (btn, icon, enabled) in [
            (layout.undo_btn, VectorIcon::Undo2, can_undo),
            (layout.redo_btn, VectorIcon::Redo2, can_redo),
        ] {
            let hov = is_hov(btn) && enabled;
            let pressed = is_pressed(btn) && enabled;
            if pressed {
                self.fill_round(btn, r_btn, &surface3_b);
            } else if hov {
                self.fill_round(btn, r_btn, &surface2_b);
            }
            self.draw_vec_icon(
                icon,
                btn.x + btn.width * 0.5,
                btn.y + btn.height * 0.5,
                16.0,
                if !enabled {
                    tokens.muted.with_alpha(0.45)
                } else if hov {
                    tokens.fg
                } else {
                    tokens.muted
                },
            );
        }

        // Presets button with real SwatchBook Lucide icon (RTL-aware)
        let presets_pressed = is_pressed(layout.presets_btn);
        if presets_pressed || state.presets_menu_open || is_hov(layout.presets_btn) {
            self.fill_round(
                layout.presets_btn,
                r_btn,
                if presets_pressed { &surface2_b } else { &surface1_b },
            );
            if let Some(ref hc_b) = opaque_hc_b {
                self.stroke_round(layout.presets_btn, r_btn, hc_b, 1.5);
            } else {
                self.stroke_round(layout.presets_btn, r_btn, &border_b, 1.0);
            }
        }
        let presets_icon_x = if layout.presets_btn.width <= 40.0 {
            layout.presets_btn.x + layout.presets_btn.width * 0.5
        } else if layout.rtl {
            layout.presets_btn.x + layout.presets_btn.width - 15.0
        } else {
            layout.presets_btn.x + 15.0
        };
        let presets_text_x = if layout.rtl {
            layout.presets_btn.x + 4.0
        } else {
            layout.presets_btn.x + 28.0
        };
        self.draw_vec_icon(
            VectorIcon::SwatchBook,
            presets_icon_x,
            layout.presets_btn.y + layout.presets_btn.height * 0.5,
            15.0,
            tokens.fg_2,
        );
        if layout.presets_btn.width > 40.0 {
        self.draw_text_ellipsized(
            state.tr("settings.stylePresets.button", "Presets"),
            RectF {
                x: presets_text_x,
                y: layout.presets_btn.y,
                width: (layout.presets_btn.width - 30.0).max(20.0),
                height: layout.presets_btn.height,
            },
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            tokens.fg_emphasis,
            &state.locale,
        )?;
        }

        // Settings gear button (`topbar.settings`, Ctrl+,) with PR #1889 hover/pressed feedback
        if layout.settings_btn.width > 0.0 {
            let set_active = state.dialog == ActiveDialog::Settings;
            let set_hov = is_hov(layout.settings_btn);
            let set_pressed = is_pressed(layout.settings_btn);
            if set_pressed {
                self.fill_round(layout.settings_btn, r_btn, &surface3_b);
            } else if set_active || set_hov {
                self.fill_round(layout.settings_btn, r_btn, &surface2_b);
            }
            if set_active {
                if let Some(ref hc_b) = opaque_hc_b {
                    self.stroke_round(layout.settings_btn, r_btn, hc_b, 1.5);
                } else {
                    self.stroke_round(layout.settings_btn, r_btn, &border_b, 1.0);
                }
            }
            self.draw_vec_icon(
                VectorIcon::Settings,
                layout.settings_btn.x + layout.settings_btn.width * 0.5,
                layout.settings_btn.y + layout.settings_btn.height * 0.5,
                16.0,
                if set_active {
                    tokens.brand
                } else if set_hov || set_pressed {
                    tokens.fg
                } else {
                    tokens.muted
                },
            );
        }

        // Export CTA button (`brand` fill when project has clips; muted/disabled when empty `P2-10`)
        let can_export = !state.doc.timeline.clips.is_empty();
        let export_hover = can_export && is_hov(layout.export_btn);
        let export_pressed = can_export && is_pressed(layout.export_btn);
        let export_fill = if !can_export {
            self.make_brush(tokens.surface_2)?
        } else if export_pressed {
            self.make_brush(RgbaColor::from_hex(0x00734a, 1.0))?
        } else if export_hover {
            self.make_brush(tokens.brand_lo)?
        } else {
            self.make_brush(tokens.brand)?
        };
        self.fill_round(layout.export_btn, r_btn, &export_fill);
        if let Some(ref hc_b) = opaque_hc_b {
            self.stroke_round(layout.export_btn, r_btn, hc_b, 1.5);
        } else if !can_export {
            self.stroke_round(layout.export_btn, r_btn, &border_b, 1.0);
        }
        let export_ink = if can_export {
            tokens.accent_on
        } else {
            tokens.muted.with_alpha(0.55)
        };
        self.draw_vec_icon(
            VectorIcon::Download,
            if layout.rtl {
                layout.export_btn.x + layout.export_btn.width - 20.0
            } else {
                layout.export_btn.x + 20.0
            },
            layout.export_btn.y + layout.export_btn.height * 0.5,
            15.0,
            export_ink,
        );
        if layout.export_btn.width > 40.0 {
        self.draw_text_ellipsized(
            state.tr("editor.topbar.export", "Export"),
            RectF {
                x: if layout.rtl {
                    layout.export_btn.x + 6.0
                } else {
                    layout.export_btn.x + 30.0
                },
                y: layout.export_btn.y,
                width: (layout.export_btn.width - 36.0).max(20.0),
                height: layout.export_btn.height,
            },
            13.0,
            DWRITE_FONT_WEIGHT_BOLD,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            export_ink,
            &state.locale,
        )?;
        }

        // Native frameless Win32 WCO caption buttons (Minimize / Maximize-Restore / Close)
        let cap_stroke_b = self.make_brush(tokens.muted)?;
        let cap_close_hover_b = self.make_brush(RgbaColor::from_hex(0xEF4444, 1.0))?;
        let cap_close_press_b = self.make_brush(RgbaColor::from_hex(0xDC2626, 1.0))?;
        let cap_white_b = self.make_brush(RgbaColor::from_hex(0xFFFFFF, 1.0))?;

        // Minimize (—)
        if is_pressed(layout.win_min_btn) {
            self.fill_round(layout.win_min_btn, r_btn, &surface3_b);
        } else if is_hov(layout.win_min_btn) {
            self.fill_round(layout.win_min_btn, r_btn, &surface2_b);
        }
        let min_cx = layout.win_min_btn.x + layout.win_min_btn.width * 0.5;
        let min_cy = layout.win_min_btn.y + layout.win_min_btn.height * 0.5;
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: min_cx - 5.0, y: min_cy },
            D2D_POINT_2F { x: min_cx + 5.0, y: min_cy },
            &cap_stroke_b,
            1.1,
            None,
        );

        // Maximize / Restore (□ / ❐)
        if is_pressed(layout.win_max_btn) {
            self.fill_round(layout.win_max_btn, r_btn, &surface3_b);
        } else if is_hov(layout.win_max_btn) {
            self.fill_round(layout.win_max_btn, r_btn, &surface2_b);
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
            self.d2d_context.DrawRectangle(&d2d_rect(front), &cap_stroke_b, 1.1, None);
            let bx0 = max_cx - 2.5;
            let by0 = max_cy - 5.0;
            let bx1 = max_cx + 5.0;
            let by1 = max_cy + 2.5;
            self.d2d_context.DrawLine(D2D_POINT_2F { x: bx0, y: max_cy - 3.0 }, D2D_POINT_2F { x: bx0, y: by0 }, &cap_stroke_b, 1.1, None);
            self.d2d_context.DrawLine(D2D_POINT_2F { x: bx0, y: by0 }, D2D_POINT_2F { x: bx1, y: by0 }, &cap_stroke_b, 1.1, None);
            self.d2d_context.DrawLine(D2D_POINT_2F { x: bx1, y: by0 }, D2D_POINT_2F { x: bx1, y: by1 }, &cap_stroke_b, 1.1, None);
            self.d2d_context.DrawLine(D2D_POINT_2F { x: max_cx + 3.0, y: by1 }, D2D_POINT_2F { x: bx1, y: by1 }, &cap_stroke_b, 1.1, None);
        } else {
            self.d2d_context.DrawRectangle(
                &d2d_rect(RectF {
                    x: max_cx - 4.5,
                    y: max_cy - 4.5,
                    width: 9.0,
                    height: 9.0,
                }),
                &cap_stroke_b,
                1.1,
                None,
            );
        }

        // Close (×) with Windows 11 red hover/pressed fill
        let close_hov = is_hov(layout.win_close_btn);
        let close_pressed = is_pressed(layout.win_close_btn);
        if close_pressed {
            self.fill_round(layout.win_close_btn, r_btn, &cap_close_press_b);
        } else if close_hov {
            self.fill_round(layout.win_close_btn, r_btn, &cap_close_hover_b);
        }
        let close_b = if close_hov || close_pressed { &cap_white_b } else { &cap_stroke_b };
        let cl_cx = layout.win_close_btn.x + layout.win_close_btn.width * 0.5;
        let cl_cy = layout.win_close_btn.y + layout.win_close_btn.height * 0.5;
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: cl_cx - 4.5, y: cl_cy - 4.5 },
            D2D_POINT_2F { x: cl_cx + 4.5, y: cl_cy + 4.5 },
            close_b,
            1.15,
            None,
        );
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: cl_cx + 4.5, y: cl_cy - 4.5 },
            D2D_POINT_2F { x: cl_cx - 4.5, y: cl_cy + 4.5 },
            close_b,
            1.15,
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
        // The dock paints an opaque background. Draw the drop target and card above it.
        if let Some(ActiveDrag::MediaCardDrag {
            ref asset_id,
            anchor_x,
            anchor_y,
            cur_x,
            cur_y,
        }) = state.active_drag
        {
            if (cur_x - anchor_x).hypot(cur_y - anchor_y) > 8.0 {
                let over_dock = layout.timeline_dock.contains(cur_x, cur_y);
                let dock_highlight = RectF {
                    x: layout.timeline_dock.x + 8.0,
                    y: layout.timeline_dock.y + 4.0,
                    width: layout.timeline_dock.width - 16.0,
                    height: layout.timeline_dock.height - 8.0,
                };
                self.d2d_context.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(dock_highlight),
                        radiusX: 10.0,
                        radiusY: 10.0,
                    },
                    if over_dock { &brand_b } else { &border_hi_b },
                    1.5,
                    self.dashed_stroke_style.as_ref(),
                );
                let drag_lbl = state
                    .doc
                    .assets
                    .iter()
                    .find(|a| a.id == *asset_id)
                    .map(|a| a.label.as_str())
                    .unwrap_or("Clip");
                let ghost = RectF {
                    x: cur_x - 64.0,
                    y: cur_y - 16.0,
                    width: 128.0,
                    height: 32.0,
                };
                let gbg = self.make_brush(tokens.surface_2.with_alpha(0.92))?;
                self.fill_round(ghost, 8.0, &gbg);
                self.stroke_round(ghost, 8.0, &brand_b, 1.5);
                self.draw_text(
                    drag_lbl,
                    ghost,
                    12.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Center,
                    tokens.fg_emphasis,
                    &state.locale,
                )?;
            }
        }
        if let Some(grip) = state.highlighted_divider(layout) {
            let accent = self.make_brush(tokens.accent_soft)?;
            self.d2d_context.FillRectangle(&d2d_rect(grip), &accent);
        }

        // ── 6. Floating AppMenu & Modals (Fluent 2 `8px` popovers + 1px directional specular top hairline) ─
        if let Some(menu_rect) = layout.app_menu_panel {
            let menu_bg_b = self.make_brush(if tokens.mode == ThemeMode::Light {
                RgbaColor::from_hex(0xffffff, 1.0)
            } else {
                tokens.surface_1
            })?;
            let shadow_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.28))?;
            self.fill_round(
                RectF {
                    x: menu_rect.x - 1.0,
                    y: menu_rect.y + 3.0,
                    width: menu_rect.width + 2.0,
                    height: menu_rect.height + 2.0,
                },
                r_pop + 1.0,
                &shadow_b,
            );
            self.fill_round(menu_rect, r_pop, &menu_bg_b);
            self.stroke_fluent_specular_border(
                menu_rect,
                r_pop,
                &tokens,
                state.accessibility,
                true,
            )?;
            let mut sub_top = f32::INFINITY;
            let mut sub_bot = f32::NEG_INFINITY;
            let menu_focus_brd = self.make_brush(tokens.brand.with_alpha(0.45))?;
            for (idx, (act, lbl, r, sep_after)) in layout.app_menu_items.iter().enumerate() {
                let kbd_focused = state.app_menu_focus_idx == Some(idx);
                if let AppMenuAction::SelectLocale(code) = act {
                    sub_top = sub_top.min(r.y);
                    sub_bot = sub_bot.max(r.y + r.height);
                    let is_cur = state.locale.split('-').next().unwrap_or("en") == *code;
                    let sub_pill = RectF {
                        x: r.x + 12.0,
                        y: r.y,
                        width: r.width - 24.0,
                        height: r.height,
                    };
                    if is_hov(*r) || kbd_focused {
                        self.fill_round(sub_pill, r_ctrl, &surface2_b);
                    }
                    if kbd_focused {
                        self.stroke_round(sub_pill, r_ctrl, &menu_focus_brd, 1.0);
                    }
                    self.draw_text(
                        lbl,
                        RectF {
                            x: r.x + 22.0,
                            y: r.y,
                            width: r.width - 36.0,
                            height: r.height,
                        },
                        12.5,
                        if is_cur {
                            DWRITE_FONT_WEIGHT_SEMI_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_NORMAL
                        },
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        if is_cur { tokens.fg_emphasis } else { tokens.fg },
                        &state.locale,
                    )?;
                } else {
                    if is_hov(*r) || kbd_focused {
                        self.fill_round(*r, r_ctrl, &surface2_b);
                    }
                    if kbd_focused {
                        self.stroke_round(*r, r_ctrl, &menu_focus_brd, 1.0);
                    }
                    let item_icon = match act {
                        AppMenuAction::NewProject => VectorIcon::FolderPlus,
                        AppMenuAction::OpenProject => VectorIcon::FolderOpen,
                        AppMenuAction::ManageRecordings => VectorIcon::HardDrive,
                        AppMenuAction::SaveProject | AppMenuAction::SaveProjectAs => VectorIcon::Save,
                        AppMenuAction::OpenShortcuts => VectorIcon::Keyboard,
                        AppMenuAction::OpenSettings => VectorIcon::Settings,
                        AppMenuAction::ToggleNotes => VectorIcon::FileText,
                        AppMenuAction::ToggleTheme => {
                            if state.theme == ThemeMode::Dark {
                                VectorIcon::Sun
                            } else {
                                VectorIcon::Moon
                            }
                        }
                        AppMenuAction::ToggleLanguageSubmenu => VectorIcon::Languages,
                        AppMenuAction::UpdateAvailable => VectorIcon::Download,
                        AppMenuAction::CheckForUpdates => VectorIcon::RefreshCw,
                        AppMenuAction::ShowAbout => VectorIcon::Info,
                        AppMenuAction::SaveDiagnostics => VectorIcon::LifeBuoy,
                        AppMenuAction::StarOnGithub => VectorIcon::Star,
                        AppMenuAction::OpenExport => VectorIcon::Download,
                        AppMenuAction::Quit
                        | AppMenuAction::CloseMenu
                        | AppMenuAction::SelectLocale(_) => VectorIcon::Close,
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
                    let (left_lbl, right_lbl) = match lbl.split_once('\t') {
                        Some((a, b)) => (a, Some(b)),
                        None => (lbl.as_str(), None),
                    };
                    let has_chevron = matches!(act, AppMenuAction::ToggleLanguageSubmenu);
                    let right_pad = if has_chevron { 22.0 } else { 8.0 };
                    self.draw_text(
                        left_lbl,
                        RectF {
                            x: r.x + if layout.rtl { 8.0 } else { 32.0 },
                            y: r.y,
                            width: r.width - 42.0,
                            height: r.height,
                        },
                        12.5,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.fg,
                        &state.locale,
                    )?;
                    if let Some(rl) = right_lbl {
                        self.draw_text(
                            rl,
                            RectF {
                                x: r.x + 32.0,
                                y: r.y,
                                width: r.width - 32.0 - right_pad,
                                height: r.height,
                            },
                            11.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Trailing,
                            tokens.muted,
                            &state.locale,
                        )?;
                    }
                    if has_chevron {
                        self.draw_vec_icon(
                            if state.app_menu_lang_open {
                                VectorIcon::ChevronUp
                            } else {
                                VectorIcon::ChevronDown
                            },
                            r.x + r.width - 11.0,
                            r.y + r.height * 0.5,
                            12.0,
                            tokens.muted,
                        );
                    }
                }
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
            if state.app_menu_lang_open && sub_bot > sub_top {
                // Draw subtle inline scrollbar thumb on the right of the expanded 18-locale list
                let track_h = sub_bot - sub_top;
                let thumb_h = (track_h * (7.0 / 18.0)).max(24.0);
                let frac = (state.app_menu_lang_scroll / 11.0).clamp(0.0, 1.0);
                let thumb_y = sub_top + frac * (track_h - thumb_h);
                let sb_b = self.make_brush(tokens.fg.with_alpha(0.35))?;
                self.fill_round(
                    RectF {
                        x: menu_rect.x + menu_rect.width - 11.0,
                        y: thumb_y,
                        width: 4.0,
                        height: thumb_h,
                    },
                    2.0,
                    &sb_b,
                );
            }
        }

        if let Some(pm_rect) = layout.presets_menu_panel {
            self.fill_round(pm_rect, r_pop, &surface_b);
            self.stroke_fluent_specular_border(pm_rect, r_pop, &tokens, state.accessibility, true)?;
            self.draw_text(
                state.tr("settings.stylePresets.title", "Style presets"),
                RectF {
                    x: pm_rect.x + 14.0,
                    y: pm_rect.y + 10.0,
                    width: pm_rect.width - 28.0,
                    height: 18.0,
                },
                12.5,
                DWRITE_FONT_WEIGHT_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            self.draw_panel_controls(state, &layout.presets_controls)?;
        }

        if let Some(cp_rect) = layout.clip_picker_panel {
            self.fill_round(cp_rect, r_pop, &surface_b);
            self.stroke_fluent_specular_border(cp_rect, r_pop, &tokens, state.accessibility, true)?;
            self.draw_text(
                state.tr("editor.editClipDialog.pickClipTitle", "Choose a clip to edit"),
                RectF {
                    x: cp_rect.x + 14.0,
                    y: cp_rect.y + 10.0,
                    width: cp_rect.width - 28.0,
                    height: 18.0,
                },
                11.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.muted,
                &state.locale,
            )?;
            self.draw_panel_controls(state, &layout.clip_picker_controls)?;
        }

        if let Some(ae_rect) = layout.auto_enhance_popover_panel {
            let shadow_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.30))?;
            self.fill_round(
                RectF {
                    x: ae_rect.x - 1.0,
                    y: ae_rect.y + 3.0,
                    width: ae_rect.width + 2.0,
                    height: ae_rect.height + 2.0,
                },
                r_pop + 1.0,
                &shadow_b,
            );
            self.fill_round(ae_rect, r_pop, &surface_b);
            self.stroke_fluent_specular_border(ae_rect, r_pop, &tokens, state.accessibility, true)?;
            self.draw_panel_controls(state, &layout.auto_enhance_popover_controls)?;
            for (idx, ctrl) in layout.auto_enhance_popover_controls.iter().enumerate() {
                let icon = if idx == 0 {
                    VectorIcon::Wand2
                } else {
                    VectorIcon::Scissors
                };
                self.draw_vec_icon(
                    icon,
                    ctrl.rect.x + 15.0,
                    ctrl.rect.y + ctrl.rect.height * 0.5,
                    13.5,
                    if ctrl.active { tokens.brand } else { tokens.fg_2 },
                );
            }
        }

        if let Some(aa_rect) = layout.add_audio_popover_panel {
            let shadow_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.30))?;
            self.fill_round(
                RectF {
                    x: aa_rect.x - 1.0,
                    y: aa_rect.y + 3.0,
                    width: aa_rect.width + 2.0,
                    height: aa_rect.height + 2.0,
                },
                r_pop + 1.0,
                &shadow_b,
            );
            self.fill_round(aa_rect, r_pop, &surface_b);
            self.stroke_fluent_specular_border(aa_rect, r_pop, &tokens, state.accessibility, true)?;
            self.draw_panel_controls(state, &layout.add_audio_popover_controls)?;
            for (idx, ctrl) in layout.add_audio_popover_controls.iter().enumerate() {
                let (icon, col) = if idx == 0 {
                    (VectorIcon::AudioLines, tokens.fg_2)
                } else {
                    (VectorIcon::Mic, tokens.brand)
                };
                self.draw_vec_icon(
                    icon,
                    ctrl.rect.x + 15.0,
                    ctrl.rect.y + ctrl.rect.height * 0.5,
                    13.5,
                    col,
                );
            }
        }

        if let Some(lp_rect) = layout.layout_popover_panel {
            let shadow_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.30))?;
            self.fill_round(
                RectF {
                    x: lp_rect.x - 1.0,
                    y: lp_rect.y + 3.0,
                    width: lp_rect.width + 2.0,
                    height: lp_rect.height + 2.0,
                },
                r_pop + 1.0,
                &shadow_b,
            );
            self.fill_round(lp_rect, r_pop, &surface_b);
            self.stroke_fluent_specular_border(lp_rect, r_pop, &tokens, state.accessibility, true)?;
            self.draw_text(
                &layout.layout_popover_header,
                RectF {
                    x: lp_rect.x + 12.0,
                    y: lp_rect.y + 10.0,
                    width: lp_rect.width - 24.0,
                    height: 18.0,
                },
                12.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            self.draw_panel_controls(state, &layout.layout_popover_controls)?;
            if layout.layout_popover_no_camera {
                self.draw_text(
                    state.tr_bi(
                        "timeline.layouts.noCamera",
                        "No webcam on this footage; screen only is shown.",
                        "Pas de webcam sur cette vidéo ; l'écran seul est affiché.",
                    ),
                    RectF {
                        x: lp_rect.x + 12.0,
                        y: lp_rect.y + lp_rect.height - 26.0,
                        width: lp_rect.width - 24.0,
                        height: 18.0,
                    },
                    10.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.muted,
                    &state.locale,
                )?;
            }
        }

        self.draw_dialog_overlay(state, layout, &surface_b, &border_hi_b)?;
        self.draw_open_dropdown(state, layout)?;
        self.draw_color_picker_popover(state, layout)?;
        self.draw_editor_hover_tooltip(state, layout)?;

        let _ = (&muted_b, &fg_b, &fg_emp_b, &accent_on_b, &playhead_b, &zoom_b, &ann_b, &speed_b, &danger_b);
        Ok(())
    }

    /// Global Editor floating hover tooltip (`technical-documentation/engineering/tooltips.md`
    /// & `round_14_cutout_perf_audit.md §5.2`): dark pill (`#111318` dark / `#18181b` light),
    /// `12 px` wrapped text (`max_width = 260 px`), optional inline `<kbd>` shortcut chip,
    /// `8 px` anchor gap with automatic opposite-side flip and `8 px` window clamping.
    unsafe fn draw_editor_hover_tooltip(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
    ) -> Result<()> {
        if !state.hover_tooltip_visible || state.has_blocking_tooltip_overlay() {
            return Ok(());
        }
        let Some(spec) = state.hover_tooltip_target.as_ref() else {
            return Ok(());
        };
        if spec.text.trim().is_empty() {
            return Ok(());
        }

        let tokens = state.tokens();
        let pad_x = 10.0_f32;
        let pad_y = 6.0_f32;
        let max_text_w = 260.0_f32;

        // Measure shortcut chip (`10.5 px` semi-bold, `2px 5px` padding, `4px` radius, `6px` gap)
        let chip = spec.shortcut.as_deref().filter(|s| !s.trim().is_empty()).map(|kbd| {
            let kw = self.measure_text_width(
                kbd,
                10.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                &state.locale,
            );
            (kbd, (kw + 10.0).max(18.0), 17.0_f32)
        });
        let chip_reserve = chip.map_or(0.0, |(_, cw, _)| cw + 6.0);

        let text_wrap_w = (max_text_w - chip_reserve).max(120.0);
        let text_layout = self.create_text_layout(
            &spec.text,
            &state.locale,
            12.0,
            text_wrap_w,
            180.0,
        )?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        let _ = text_layout.GetMetrics(&mut metrics);
        let text_w = (metrics.widthIncludingTrailingWhitespace.ceil() + 1.0)
            .min(text_wrap_w)
            .max(12.0);
        let text_h = metrics.height.ceil().max(16.0);
        // Under RTL, `text_layout` is right-aligned against `text_wrap_w`. Fetch a layout
        // bounded to `text_w` so right-aligned RTL glyphs stay inside the shrunk tooltip box.
        let draw_layout = if text_w + 0.5 < text_wrap_w {
            self.create_text_layout(&spec.text, &state.locale, 12.0, text_w, 180.0)?
        } else {
            text_layout
        };

        let content_w = text_w + chip_reserve;
        let content_h = text_h.max(chip.map_or(0.0, |(_, _, ch)| ch));
        let box_w = (content_w + pad_x * 2.0).min(max_text_w + pad_x * 2.0);
        let box_h = content_h + pad_y * 2.0;

        let gap = 8.0_f32;
        let margin = 8.0_f32;
        let a = spec.anchor;
        let acx = a.x + a.width * 0.5;
        let acy = a.y + a.height * 0.5;

        let place = |side: crate::ui_model::TooltipSide| -> (f32, f32) {
            match side {
                crate::ui_model::TooltipSide::Top => (acx - box_w * 0.5, a.y - gap - box_h),
                crate::ui_model::TooltipSide::Bottom => (acx - box_w * 0.5, a.y + a.height + gap),
                crate::ui_model::TooltipSide::Left => (a.x - gap - box_w, acy - box_h * 0.5),
                crate::ui_model::TooltipSide::Right => (a.x + a.width + gap, acy - box_h * 0.5),
            }
        };
        let opposite = |side: crate::ui_model::TooltipSide| -> crate::ui_model::TooltipSide {
            match side {
                crate::ui_model::TooltipSide::Top => crate::ui_model::TooltipSide::Bottom,
                crate::ui_model::TooltipSide::Bottom => crate::ui_model::TooltipSide::Top,
                crate::ui_model::TooltipSide::Left => crate::ui_model::TooltipSide::Right,
                crate::ui_model::TooltipSide::Right => crate::ui_model::TooltipSide::Left,
            }
        };
        let clipped = |x: f32, y: f32, side: crate::ui_model::TooltipSide| -> bool {
            match side {
                crate::ui_model::TooltipSide::Top => y < margin,
                crate::ui_model::TooltipSide::Bottom => y + box_h > layout.height - margin,
                crate::ui_model::TooltipSide::Left => x < margin,
                crate::ui_model::TooltipSide::Right => x + box_w > layout.width - margin,
            }
        };

        let mut side = spec.preferred_side;
        let (mut tx, mut ty) = place(side);
        if clipped(tx, ty, side) {
            let opp = opposite(side);
            let (ox, oy) = place(opp);
            if !clipped(ox, oy, opp) {
                side = opp;
                tx = ox;
                ty = oy;
            }
        }
        let _ = side;
        tx = crate::ui_model::safe_clamp_pos(tx, margin, layout.width - box_w - margin).round();
        ty = crate::ui_model::safe_clamp_pos(ty, margin, layout.height - box_h - margin).round();

        let tip_r = RectF {
            x: tx,
            y: ty,
            width: box_w,
            height: box_h,
        };
        let profile = state.design_profile();
        let r_tip = profile.radii.tooltip;
        let opaque = profile.accessibility.prefers_opaque();
        let shadow_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.34))?;
        self.fill_round(
            RectF {
                x: tip_r.x - 1.0,
                y: tip_r.y + 3.0,
                width: tip_r.width + 2.0,
                height: tip_r.height + 2.0,
            },
            r_tip + 1.0,
            &shadow_b,
        );
        let bg_hex = if tokens.mode == ThemeMode::Dark {
            0x111318
        } else {
            0x18181b
        };
        let bg_b = self.make_brush(RgbaColor::from_hex(bg_hex, if opaque { 1.0 } else { 0.95 }))?;
        self.fill_round(tip_r, r_tip, &bg_b);
        self.stroke_fluent_specular_border(
            tip_r,
            r_tip,
            &ThemeTokens::dark(),
            state.accessibility,
            true,
        )?;

        let fg_b = self.make_brush(RgbaColor::from_hex(0xf4f4f5, 1.0))?;
        let text_y = tip_r.y + pad_y + ((content_h - text_h) * 0.5).max(0.0);
        self.d2d_context.DrawTextLayout(
            D2D_POINT_2F {
                x: tip_r.x + pad_x,
                y: text_y,
            },
            &draw_layout,
            &fg_b,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        if let Some((kbd, cw, ch)) = chip {
            let chip_r = RectF {
                x: tip_r.x + pad_x + text_w + 6.0,
                y: tip_r.y + (tip_r.height - ch) * 0.5,
                width: cw,
                height: ch,
            };
            let chip_bg = self.make_brush(RgbaColor::from_hex(0xffffff, 0.12))?;
            let chip_brd = self.make_brush(RgbaColor::from_hex(0xffffff, 0.18))?;
            self.fill_round(chip_r, 4.0, &chip_bg);
            self.stroke_round(chip_r, 4.0, &chip_brd, 1.0);
            self.draw_text(
                kbd,
                chip_r,
                10.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                RgbaColor::from_hex(0xf4f4f5, 0.95),
                &state.locale,
            )?;
        }

        Ok(())
    }

    /// Draw the mini layout schematic (`Layouts.module.css:.mini`) for both `LayoutPresetTile`
    /// and `LayoutLane` segment pills, placing the PiP bubble in its exact corner/edge (`#1627`).
    pub(crate) unsafe fn draw_layout_preset_mini(
        &self,
        scheme_r: RectF,
        preset: CamLayoutPreset,
        pip_anchor: Option<openscreen_core::document::CameraAnchor>,
        alpha: f32,
    ) -> Result<()> {
        let a = alpha.clamp(0.0, 1.0);
        let screen_b = self.make_brush(RgbaColor::from_hex(0x1f3a36, 0.92 * a))?;
        let frame_brd_b = self.make_brush(RgbaColor::from_hex(0x3a524d, 0.85 * a))?;
        let brand_b = self.make_brush(crate::theme::BRAND.with_alpha(a))?;
        self.fill_round(scheme_r, 3.0, &screen_b);
        self.stroke_round(scheme_r, 3.0, &frame_brd_b, 1.0);
        match preset {
            CamLayoutPreset::PictureInPicture => {
                let rad = (scheme_r.height * 0.19).clamp(2.2, 4.0);
                let (fx, fy) = pip_anchor
                    .unwrap_or(openscreen_core::document::CameraAnchor::BottomRight)
                    .fractions();
                let pad_x = rad + 2.5;
                let pad_y = rad + 2.2;
                let cx = scheme_r.x + pad_x + fx * (scheme_r.width - 2.0 * pad_x).max(0.0);
                let cy = scheme_r.y + pad_y + fy * (scheme_r.height - 2.0 * pad_y).max(0.0);
                self.d2d_context.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: rad,
                        radiusY: rad,
                    },
                    &brand_b,
                );
            }
            CamLayoutPreset::DualFrame => {
                self.fill_round(
                    RectF {
                        x: scheme_r.x + scheme_r.width * 0.58,
                        y: scheme_r.y,
                        width: scheme_r.width * 0.42,
                        height: scheme_r.height,
                    },
                    2.5,
                    &brand_b,
                );
            }
            CamLayoutPreset::VerticalStack => {
                self.fill_round(
                    RectF {
                        x: scheme_r.x,
                        y: scheme_r.y + scheme_r.height * 0.58,
                        width: scheme_r.width,
                        height: scheme_r.height * 0.42,
                    },
                    2.0,
                    &brand_b,
                );
            }
            CamLayoutPreset::CameraOnly => {
                self.fill_round(scheme_r, 3.0, &brand_b);
            }
            CamLayoutPreset::NoWebcam => {
                // Solid slate frame with no camera overlay (exact Legacy 5th tile)
            }
        }
        Ok(())
    }

    unsafe fn draw_color_picker_popover(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
    ) -> Result<()> {
        let Some(ref cp) = state.color_picker else {
            return Ok(());
        };
        let tokens = state.tokens();
        let profile = state.design_profile();
        let r_pop = profile.radii.popover;
        let r_ctrl = profile.radii.control;
        let g = cp.geometry(layout.width, layout.height, layout.rtl);
        let panel = g.panel;

        // Elevation shadow + Fluent 2 `8px` surface card with 1px directional specular top hairline
        let shadow_outer = self.make_brush(RgbaColor::from_hex(0x000000, 0.30))?;
        let shadow_inner = self.make_brush(RgbaColor::from_hex(0x000000, 0.18))?;
        self.fill_round(
            RectF {
                x: panel.x - 2.0,
                y: panel.y + 4.0,
                width: panel.width + 4.0,
                height: panel.height + 4.0,
            },
            r_pop + 1.0,
            &shadow_outer,
        );
        self.fill_round(
            RectF {
                x: panel.x - 1.0,
                y: panel.y + 2.0,
                width: panel.width + 2.0,
                height: panel.height + 2.0,
            },
            r_pop + 0.5,
            &shadow_inner,
        );

        let bg_b = self.make_brush(tokens.surface_1)?;
        let s2_b = self.make_brush(tokens.surface_2)?;
        let brd_b = self.make_brush(tokens.border_hi)?;
        let accent_b = self.make_brush(tokens.brand)?;
        let white_b = self.make_brush(RgbaColor::from_hex(0xffffff, 1.0))?;
        let dark_ring_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.45))?;

        self.fill_round(panel, r_pop, &bg_b);
        self.stroke_fluent_specular_border(panel, r_pop, &tokens, state.accessibility, true)?;

        // Optional Gradient Mode bar (`1-color` / `2-stop`, Stop 1/2 chips, Angle cycle)
        if let Some(mr) = g.mode_toggle_rect {
            self.fill_round(mr, r_ctrl, &s2_b);
            self.stroke_round(
                mr,
                r_ctrl,
                if cp.two_stop_mode { &accent_b } else { &brd_b },
                1.0,
            );
            let mode_lbl = if cp.two_stop_mode { "2-stop" } else { "1-color" };
            self.draw_text(
                mode_lbl,
                mr,
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                if cp.two_stop_mode {
                    tokens.fg_emphasis
                } else {
                    tokens.muted
                },
                &state.locale,
            )?;
        }
        if let Some(s1r) = g.stop1_btn_rect {
            let u1 = crate::ui_model::parse_hex_u32(&cp.stop1_hex).unwrap_or(0x10b981);
            let b1 = self.make_brush(RgbaColor::from_hex(u1, 1.0))?;
            self.fill_round(s1r, 6.0, &b1);
            self.stroke_round(
                s1r,
                6.0,
                if cp.active_stop == 0 { &accent_b } else { &brd_b },
                if cp.active_stop == 0 { 2.0 } else { 1.0 },
            );
        }
        if let Some(s2r) = g.stop2_btn_rect {
            let u2 = crate::ui_model::parse_hex_u32(&cp.stop2_hex).unwrap_or(0x0f766e);
            let b2 = self.make_brush(RgbaColor::from_hex(u2, 1.0))?;
            self.fill_round(s2r, 6.0, &b2);
            self.stroke_round(
                s2r,
                6.0,
                if cp.active_stop == 1 { &accent_b } else { &brd_b },
                if cp.active_stop == 1 { 2.0 } else { 1.0 },
            );
        }
        if let Some(ar) = g.angle_btn_rect {
            self.fill_round(ar, 6.0, &s2_b);
            self.stroke_round(ar, 6.0, &brd_b, 1.0);
            let ang_lbl = format!("{}°", cp.angle_deg.round().rem_euclid(360.0) as i32);
            self.draw_text(
                &ang_lbl,
                ar,
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::UiTabular,
                TextAlignKind::Center,
                tokens.fg,
                &state.locale,
            )?;
        }

        // 1. Saturation-Value 2D square (`sv_rect`)
        let sv = g.sv_rect;
        let (hr, hg, hb) = crate::ui_model::hsv_to_rgb(cp.hue, 1.0, 1.0);
        let pure_hue = RgbaColor {
            r: hr as f32 / 255.0,
            g: hg as f32 / 255.0,
            b: hb as f32 / 255.0,
            a: 1.0,
        };
        if let Some(sat_brush) = self.make_linear_gradient_brush(
            D2D_POINT_2F { x: sv.x, y: sv.y },
            D2D_POINT_2F {
                x: sv.x + sv.width,
                y: sv.y,
            },
            RgbaColor::from_hex(0xffffff, 1.0),
            pure_hue,
        ) {
            self.d2d_context.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_rect(sv),
                    radiusX: 8.0,
                    radiusY: 8.0,
                },
                &sat_brush,
            );
        }
        if let Some(val_brush) = self.make_linear_gradient_brush(
            D2D_POINT_2F { x: sv.x, y: sv.y },
            D2D_POINT_2F {
                x: sv.x,
                y: sv.y + sv.height,
            },
            RgbaColor {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            },
            RgbaColor {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
        ) {
            self.d2d_context.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_rect(sv),
                    radiusX: 8.0,
                    radiusY: 8.0,
                },
                &val_brush,
            );
        }
        self.stroke_round(sv, 8.0, &brd_b, 1.0);
        // SV picker circular reticle
        let rx = sv.x + cp.sat.clamp(0.0, 1.0) * sv.width;
        let ry = sv.y + (1.0 - cp.val.clamp(0.0, 1.0)) * sv.height;
        let (cr, cg, cb) = crate::ui_model::hsv_to_rgb(cp.hue, cp.sat, cp.val);
        let cur_fill = self.make_brush(RgbaColor {
            r: cr as f32 / 255.0,
            g: cg as f32 / 255.0,
            b: cb as f32 / 255.0,
            a: 1.0,
        })?;
        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: rx, y: ry },
                radiusX: 6.5,
                radiusY: 6.5,
            },
            &cur_fill,
        );
        self.d2d_context.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: rx, y: ry },
                radiusX: 6.5,
                radiusY: 6.5,
            },
            &white_b,
            2.0,
            None,
        );
        self.d2d_context.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: rx, y: ry },
                radiusX: 7.5,
                radiusY: 7.5,
            },
            &dark_ring_b,
            1.0,
            None,
        );

        // 2. Rainbow Hue slider (`hue_rect`)
        let hue_r = g.hue_rect;
        if let Some(hue_brush) = self.make_multi_gradient_brush(
            D2D_POINT_2F {
                x: hue_r.x,
                y: hue_r.y,
            },
            D2D_POINT_2F {
                x: hue_r.x + hue_r.width,
                y: hue_r.y,
            },
            &[
                (0.0 / 6.0, RgbaColor::from_hex(0xff0000, 1.0)),
                (1.0 / 6.0, RgbaColor::from_hex(0xffff00, 1.0)),
                (2.0 / 6.0, RgbaColor::from_hex(0x00ff00, 1.0)),
                (3.0 / 6.0, RgbaColor::from_hex(0x00ffff, 1.0)),
                (4.0 / 6.0, RgbaColor::from_hex(0x0000ff, 1.0)),
                (5.0 / 6.0, RgbaColor::from_hex(0xff00ff, 1.0)),
                (1.0, RgbaColor::from_hex(0xff0000, 1.0)),
            ],
        ) {
            self.d2d_context.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_rect(hue_r),
                    radiusX: 7.0,
                    radiusY: 7.0,
                },
                &hue_brush,
            );
        }
        let hx = hue_r.x + (cp.hue.clamp(0.0, 360.0) / 360.0) * hue_r.width;
        let hy = hue_r.y + hue_r.height * 0.5;
        let hue_thumb_fill = self.make_brush(pure_hue)?;
        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: hx, y: hy },
                radiusX: 6.5,
                radiusY: 6.5,
            },
            &hue_thumb_fill,
        );
        self.d2d_context.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: hx, y: hy },
                radiusX: 6.5,
                radiusY: 6.5,
            },
            &white_b,
            2.0,
            None,
        );

        // 3. Monospace `#rrggbb` hex input (`hex_input_rect`)
        let hex_focused = state.focused_input == Some(InputFocusTarget::ColorPickerHex);
        self.fill_round(g.hex_input_rect, 7.0, &s2_b);
        self.stroke_round(
            g.hex_input_rect,
            7.0,
            if hex_focused { &accent_b } else { &brd_b },
            if hex_focused { 1.5 } else { 1.0 },
        );
        let disp_hex = if hex_focused {
            format!("{}|", cp.hex_draft)
        } else {
            cp.hex_draft.clone()
        };
        self.draw_text(
            &disp_hex,
            RectF {
                x: g.hex_input_rect.x + 10.0,
                y: g.hex_input_rect.y + 4.0,
                width: g.hex_input_rect.width - 20.0,
                height: g.hex_input_rect.height - 8.0,
            },
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            FontFamilyKind::Mono,
            TextAlignKind::Natural,
            tokens.fg_emphasis,
            &state.locale,
        )?;

        // 4. 2×8 `COLOR_FIELD_PRESETS` swatches
        let active_hex = cp.current_hex();
        for (sr, hex_s, hex_u) in &g.preset_rects {
            let sb = self.make_brush(RgbaColor::from_hex(*hex_u, 1.0))?;
            self.fill_round(*sr, 6.0, &sb);
            let is_sel = active_hex.eq_ignore_ascii_case(hex_s);
            self.stroke_round(
                *sr,
                6.0,
                if is_sel { &accent_b } else { &brd_b },
                if is_sel { 2.0 } else { 1.0 },
            );
        }

        Ok(())
    }

    unsafe fn draw_open_dropdown(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
    ) -> Result<()> {
        let Some(ref dd) = state.open_dropdown else {
            return Ok(());
        };
        let tokens = state.tokens();
        let profile = state.design_profile();
        let r_pop = profile.radii.popover;
        let r_ctrl = profile.radii.control;
        let panel = dd.panel_rect(layout.width, layout.height);
        let shadow_outer = self.make_brush(RgbaColor::from_hex(0x000000, 0.28))?;
        let shadow_inner = self.make_brush(RgbaColor::from_hex(0x000000, 0.18))?;
        self.fill_round(
            RectF {
                x: panel.x - 2.0,
                y: panel.y + 4.0,
                width: panel.width + 4.0,
                height: panel.height + 4.0,
            },
            r_pop + 2.0,
            &shadow_outer,
        );
        self.fill_round(
            RectF {
                x: panel.x - 1.0,
                y: panel.y + 2.0,
                width: panel.width + 2.0,
                height: panel.height + 2.0,
            },
            r_pop + 1.0,
            &shadow_inner,
        );

        let bg_b = self.make_brush(tokens.surface_2)?;
        let hov_b = self.make_brush(tokens.surface_3)?;
        let danger_hov_b = self.make_brush(RgbaColor::from_hex(0xEF4444, 0.20))?;
        let badge_bg_b = self.make_brush(tokens.surface_1)?;
        self.fill_round(panel, r_pop, &bg_b);
        self.stroke_fluent_specular_border(panel, r_pop, &tokens, state.accessibility, true)?;

        let clip_r = RectF {
            x: panel.x + 1.0,
            y: panel.y + 4.0,
            width: (panel.width - 2.0).max(10.0),
            height: (panel.height - 8.0).max(10.0),
        };
        self.d2d_context
            .PushAxisAlignedClip(&d2d_rect(clip_r), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        let body_top = clip_r.y;
        let body_bot = clip_r.y + clip_r.height;
        let hover_idx = state
            .hover_point
            .and_then(|(hx, hy)| dd.hit_test(layout.width, layout.height, hx, hy))
            .or(dd.hovered_idx);
        let has_any_check = dd.items.iter().any(|it| it.checked);

        for (idx, opt) in dd.items.iter().enumerate() {
            let row = dd.row_rect(panel, idx);
            if row.y + row.height < body_top || row.y > body_bot {
                continue;
            }
            if opt.action == crate::ui_model::DropdownOptionAction::Title {
                self.draw_text(
                    &opt.label,
                    RectF {
                        x: row.x + 10.0,
                        y: row.y,
                        width: (row.width - 20.0).max(24.0),
                        height: (row.height - 2.0).max(16.0),
                    },
                    11.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.muted,
                    &state.locale,
                )?;
                let div_b = self.make_brush(tokens.border)?;
                self.d2d_context.FillRectangle(
                    &d2d_rect(RectF {
                        x: panel.x + 8.0,
                        y: row.y + row.height - 1.0,
                        width: (panel.width - 16.0).max(4.0),
                        height: 1.0,
                    }),
                    &div_b,
                );
                continue;
            }
            let is_hot = hover_idx == Some(idx);
            if is_hot {
                self.fill_round(row, r_ctrl, if opt.danger { &danger_hov_b } else { &hov_b });
            }
            let left_pad = if has_any_check { 26.0 } else { 10.0 };
            if opt.checked {
                self.draw_vec_icon(
                    VectorIcon::Check,
                    row.x + 13.0,
                    row.y + row.height * 0.5,
                    13.0,
                    tokens.brand,
                );
            }
            let badge_w = if let Some(ref badge) = opt.badge {
                let est = ((badge.chars().count() as f32) * 6.5 + 14.0).clamp(32.0, 120.0);
                let br = RectF {
                    x: row.x + row.width - est - 6.0,
                    y: row.y + 4.0,
                    width: est,
                    height: (row.height - 8.0).max(16.0),
                };
                self.fill_round(br, 5.0, &badge_bg_b);
                self.draw_text(
                    badge,
                    br,
                    10.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Center,
                    tokens.fg_2,
                    &state.locale,
                )?;
                est + 12.0
            } else {
                8.0
            };
            let text_col = if opt.danger {
                RgbaColor::from_hex(0xF87171, 1.0)
            } else if opt.checked || is_hot {
                tokens.fg
            } else {
                tokens.fg_2
            };
            self.draw_text(
                &opt.label,
                RectF {
                    x: row.x + left_pad,
                    y: row.y,
                    width: (row.width - left_pad - badge_w).max(24.0),
                    height: row.height,
                },
                12.5,
                if opt.checked {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_NORMAL
                },
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                text_col,
                &state.locale,
            )?;
        }

        let max_s = dd.max_scroll();
        if max_s > 0.5 {
            let track_h = clip_r.height;
            let content_h = (dd.items.len() as f32) * crate::ui_model::OpenDropdownState::ROW_H;
            let thumb_h =
                crate::ui_model::safe_clamp_size((track_h / content_h.max(1.0)) * track_h, 20.0, track_h);
            let frac = (dd.scroll_y / max_s).clamp(0.0, 1.0);
            let thumb_y = clip_r.y + frac * (track_h - thumb_h);
            let thumb_b = self.make_brush(tokens.border_hi.with_alpha(0.85))?;
            self.fill_round(
                RectF {
                    x: panel.x + panel.width - 5.0,
                    y: thumb_y,
                    width: 3.0,
                    height: thumb_h,
                },
                1.5,
                &thumb_b,
            );
        }

        self.d2d_context.PopAxisAlignedClip();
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
            } else {
                let ang = crate::ui_model::parse_css_gradient_stops_and_angle(wp_trimmed)
                    .map(|(a, _, _)| a)
                    .unwrap_or(135.0);
                let (p0, p1) = gradient_endpoints_for_angle(vp_r, ang);
                if let Some(lg_brush) = self.make_linear_gradient_brush(
                    p0,
                    p1,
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
            }
        } else if !wp_trimmed.is_empty() {
            let resolved = crate::settings_store::resolve_bundled_asset_path(wp_trimmed);
            let mut cache = self.bitmap_cache.borrow_mut();
            if let Some(bmp) = cache
                .get_file_bitmap(&self.d2d_context, std::path::Path::new(&resolved))
                .cloned()
            {
                cache.draw_rounded_cover(&self.d2d_context, &bmp, vp_r, 10.0);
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

        // Clean empty Studio workspace when no recording/media is loaded (NEVER a fake demo window!).
        // Drawn over the live wallpaper backdrop so wallpaper/style-preset changes remain immediately visible.
        if let Some((card, buttons)) = crate::ui_model::empty_stage(state, layout) {
            let dark = tokens.mode == ThemeMode::Dark;
            let fill = self.make_brush(if dark {
                RgbaColor::from_hex(0x0c1018, 0.78)
            } else {
                tokens.surface_1.with_alpha(0.88)
            })?;
            let border = self.make_brush(RgbaColor::from_hex(0xffffff, 0.14))?;
            self.fill_round(card, 14.0, &fill);
            self.stroke_round_crisp(card, 14.0, &border);
            let line = |y: f32, height: f32| RectF {
                x: card.x + 12.0,
                y: card.y + y,
                width: card.width - 24.0,
                height,
            };
            let write = |text: &str, rect: RectF, size: f32, weight, color| {
                self.draw_text(
                    text, rect, size, weight, FontFamilyKind::Ui, TextAlignKind::Center, color, &state.locale,
                )
            };
            write(
                state.tr("editor.emptyState.title", "Start with a recording"),
                line(12.0, 24.0), 14.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, tokens.fg_emphasis,
            )?;
            write(
                state.tr("editor.emptyState.description", "Record your screen or import a video to start editing."),
                line(36.0, 22.0), 12.0, DWRITE_FONT_WEIGHT_NORMAL, tokens.muted,
            )?;
            let brand = self.make_brush(tokens.brand)?;
            let plain = self.make_brush(tokens.fg.with_alpha(0.10))?;
            for (i, button) in buttons.iter().enumerate() {
                if i < 2 {
                    self.fill_round(button.bounds, 8.0, if i == 0 { &brand } else { &plain });
                }
                let color = [RgbaColor::from_hex(0x04130c, 1.0), tokens.fg_emphasis, tokens.fg_2][i];
                write(&button.name, button.bounds, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, color)?;
            }
            return Ok(());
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
        let dark_frame = state.frame_theme == FrameThemeKind::Dark;
        let app_chrome = self.make_brush(RgbaColor::from_hex(
            if dark_frame { 0x1e222a } else { 0xf3f4f6 },
            1.0,
        ))?;
        let app_chrome_title_col = if dark_frame {
            RgbaColor::from_hex(0x94a3b8, 1.0)
        } else {
            RgbaColor::from_hex(0x334155, 1.0)
        };
        let app_card = self.make_brush(RgbaColor::from_hex(0x1a2230, 0.92))?;
        let app_border = self.make_brush(RgbaColor::from_hex(0xffffff, 0.12))?;
        let rad = state.roundness_px.clamp(0.0, 28.0);
        self.fill_round(win_rect, rad, &app_bg);
        self.stroke_round(win_rect, rad, &app_border, 1.0);

        if state.frame_style != FrameStyleKind::None && win_rect.height > 110.0 {
            // Native Windows window header bar respecting Dark/Light frame theme (`P2-11`)
            let hdr = RectF {
                x: win_rect.x,
                y: win_rect.y,
                width: win_rect.width,
                height: 28.0,
            };
            self.fill_round(hdr, rad.min(10.0), &app_chrome);
            let cap_btn_w = 26.0_f32;
            let cap_right = win_rect.x + win_rect.width - 4.0;
            let cap_col = if dark_frame {
                RgbaColor::from_hex(0xcbd5e1, 0.9)
            } else {
                RgbaColor::from_hex(0x334155, 0.9)
            };
            for (i, glyph) in ["\u{2014}", "\u{25A1}", "\u{00D7}"].iter().enumerate() {
                let bx = cap_right - ((3 - i) as f32) * cap_btn_w;
                self.draw_text(
                    glyph,
                    RectF { x: bx, y: win_rect.y, width: cap_btn_w, height: 28.0 },
                    10.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Center,
                    cap_col,
                    &state.locale,
                )?;
            }
            self.draw_text(
                &state.doc.project.title,
                RectF {
                    x: win_rect.x + 12.0,
                    y: win_rect.y,
                    width: (win_rect.width - cap_btn_w * 3.0 - 20.0).max(40.0),
                    height: 28.0,
                },
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Mono,
                TextAlignKind::Natural,
                app_chrome_title_col,
                &state.locale,
            )?;
        }

        // Centered content card inside the simulated screen capture
        let max_inner_w = (win_rect.width - 28.0).max(40.0);
        let inner_w = (win_rect.width * 0.72).clamp(max_inner_w.min(180.0), max_inner_w);
        let max_inner_h = (win_rect.height - 24.0).max(40.0);
        let inner_h = (win_rect.height * 0.50).clamp(max_inner_h.min(86.0), max_inner_h);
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
            raw_timeline_duration_sec(&state.doc),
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
            let cur_sz = 18.0 * (state.cursor_size_pct / 180.0);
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
                    let mut pip_w = crate::ui_model::safe_clamp_size(
                        win_rect.width * frac * reactive,
                        56.0,
                        win_rect.width * 0.48,
                    );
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
                    if let Some((ang, c1, c2)) =
                        crate::ui_model::parse_css_gradient_stops_and_angle(&state.cam_custom_bg)
                    {
                        let (p0, p1) = gradient_endpoints_for_angle(pip_rect, ang);
                        if let Some(gb) = self.make_linear_gradient_brush(
                            p0,
                            p1,
                            RgbaColor::from_hex(c1, 0.95),
                            RgbaColor::from_hex(c2, 0.95),
                        ) {
                            self.d2d_context.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: d2d_rect(pip_rect),
                                    radiusX: cam_radius,
                                    radiusY: cam_radius,
                                },
                                &gb,
                            );
                        }
                    } else {
                        let hex_u32 = crate::ui_model::parse_hex_u32(&state.cam_custom_bg)
                            .unwrap_or(0x10b981);
                        let pip_bg = self.make_brush(RgbaColor::from_hex(hex_u32, 0.95))?;
                        self.fill_round(pip_rect, cam_radius, &pip_bg);
                    }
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
            // Render camera person silhouette respecting free-aspect crop & mirror
            let [cx_crop, cy_crop, cw, ch] = state.effective_cam_crop_rect();
            let person_scale = (1.0 / cw.min(ch).max(0.15)).clamp(1.0, 2.2);
            let pan_x = cx_crop + cw * 0.5;
            let pan_y = cy_crop + ch * 0.5;
            let cx = pip_rect.x
                + pip_rect.width
                    * (0.5
                        + (0.5 - pan_x)
                            * 0.18
                            * if state.cam_mirror { -1.0 } else { 1.0 });
            let cy = pip_rect.y + pip_rect.height * (0.54 + (0.5 - pan_y) * 0.14);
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

        // Active annotations at the current playhead in fallback D2D preview (`P0-1`).
        {
            use openscreen_core::document::{AnnotationType, ArrowDirection, BlurShape, BlurType};
            let t_ms = state.timeline_sec * 1000.0;
            let mut active_anns: Vec<_> = state
                .doc
                .annotations
                .iter()
                .filter(|a| t_ms >= a.start_ms && t_ms <= a.end_ms)
                .collect();
            active_anns.sort_by_key(|a| a.z_index);
            for ann in active_anns {
                        let ann_anchor = crate::ui_model::annotation_anchor_viewport(state, vp);
                        let ar = if ann.space.as_deref() == Some("frame") {
                            RectF {
                                x: vp.x + (ann.position.x as f32 / 100.0).clamp(0.0, 0.98) * vp.width,
                                y: vp.y + (ann.position.y as f32 / 100.0).clamp(0.0, 0.98) * vp.height,
                                width: ((ann.size.width as f32 / 100.0).clamp(0.04, 1.0) * vp.width)
                                    .max(24.0),
                                height: ((ann.size.height as f32 / 100.0).clamp(0.04, 1.0) * vp.height)
                                    .max(18.0),
                            }
                        } else {
                            RectF {
                                x: ann_anchor.x + (ann.position.x as f32 / 100.0).clamp(0.0, 0.98) * ann_anchor.width,
                                y: ann_anchor.y + (ann.position.y as f32 / 100.0).clamp(0.0, 0.98) * ann_anchor.height,
                                width: ((ann.size.width as f32 / 100.0).clamp(0.04, 1.0) * ann_anchor.width)
                                    .max(24.0),
                                height: ((ann.size.height as f32 / 100.0).clamp(0.04, 1.0) * ann_anchor.height)
                                    .max(18.0),
                            }
                        };
                match ann.kind {
                    AnnotationType::Text => {
                        let bg_trimmed = ann.style.background_color.trim();
                        if !bg_trimmed.is_empty() && !bg_trimmed.eq_ignore_ascii_case("transparent") {
                            let bg_rgba = parse_hex_color_token(bg_trimmed)
                                .unwrap_or([0.0, 0.0, 0.0, 0.7]);
                            let bg_b = self.make_brush(RgbaColor {
                                r: bg_rgba[0],
                                g: bg_rgba[1],
                                b: bg_rgba[2],
                                a: bg_rgba[3].clamp(0.15, 0.98),
                            })?;
                            self.fill_round(ar, 8.0, &bg_b);
                        }
                        let fg_rgba = parse_hex_color_token(&ann.style.color)
                            .unwrap_or([1.0, 1.0, 1.0, 1.0]);
                        let fg_col = RgbaColor {
                            r: fg_rgba[0],
                            g: fg_rgba[1],
                            b: fg_rgba[2],
                            a: 1.0,
                        };
                        let body = ann
                            .text_content
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(ann.content.as_str());
                        let fpx = ((ann.style.font_size as f32 / 1080.0) * win_rect.height)
                            .clamp(10.0, 48.0);
                        self.draw_text(
                            body,
                            RectF {
                                x: ar.x + 6.0,
                                y: ar.y + 2.0,
                                width: (ar.width - 12.0).max(16.0),
                                height: (ar.height - 4.0).max(14.0),
                            },
                            fpx,
                            DWRITE_FONT_WEIGHT_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            fg_col,
                            &state.locale,
                        )?;
                    }
                    AnnotationType::Figure => {
                        let fg = ann.figure_data.as_ref();
                        let col_str = fg.map_or("#34b27b", |f| f.color.as_str());
                        let rgba = parse_hex_color_token(col_str)
                            .unwrap_or([0.20, 0.70, 0.48, 1.0]);
                        let ab = self.make_brush(RgbaColor {
                            r: rgba[0],
                            g: rgba[1],
                            b: rgba[2],
                            a: 1.0,
                        })?;
                        let stroke = fg
                            .map_or(3.0_f32, |f| (f.stroke_width as f32 * 0.65).clamp(1.5, 10.0));
                        let dir = fg.map_or(ArrowDirection::Right, |f| f.arrow_direction);
                        let pad = 6.0_f32;
                        let (x0, y0, x1, y1) = match dir {
                            ArrowDirection::Right => (
                                ar.x + pad,
                                ar.y + ar.height * 0.5,
                                ar.x + ar.width - pad,
                                ar.y + ar.height * 0.5,
                            ),
                            ArrowDirection::Left => (
                                ar.x + ar.width - pad,
                                ar.y + ar.height * 0.5,
                                ar.x + pad,
                                ar.y + ar.height * 0.5,
                            ),
                            ArrowDirection::Up => (
                                ar.x + ar.width * 0.5,
                                ar.y + ar.height - pad,
                                ar.x + ar.width * 0.5,
                                ar.y + pad,
                            ),
                            ArrowDirection::Down => (
                                ar.x + ar.width * 0.5,
                                ar.y + pad,
                                ar.x + ar.width * 0.5,
                                ar.y + ar.height - pad,
                            ),
                            ArrowDirection::UpRight => (
                                ar.x + pad,
                                ar.y + ar.height - pad,
                                ar.x + ar.width - pad,
                                ar.y + pad,
                            ),
                            ArrowDirection::UpLeft => (
                                ar.x + ar.width - pad,
                                ar.y + ar.height - pad,
                                ar.x + pad,
                                ar.y + pad,
                            ),
                            ArrowDirection::DownRight => (
                                ar.x + pad,
                                ar.y + pad,
                                ar.x + ar.width - pad,
                                ar.y + ar.height - pad,
                            ),
                            ArrowDirection::DownLeft => (
                                ar.x + ar.width - pad,
                                ar.y + pad,
                                ar.x + pad,
                                ar.y + ar.height - pad,
                            ),
                        };
                        self.d2d_context.DrawLine(
                            D2D_POINT_2F { x: x0, y: y0 },
                            D2D_POINT_2F { x: x1, y: y1 },
                            &ab,
                            stroke,
                            None,
                        );
                        let ang = (y1 - y0).atan2(x1 - x0);
                        let head = (stroke * 3.2).clamp(8.0, 20.0);
                        for delta in [-0.52_f32, 0.52_f32] {
                            let hx = x1 - head * (ang + delta).cos();
                            let hy = y1 - head * (ang + delta).sin();
                            self.d2d_context.DrawLine(
                                D2D_POINT_2F { x: x1, y: y1 },
                                D2D_POINT_2F { x: hx, y: hy },
                                &ab,
                                stroke,
                                None,
                            );
                        }
                    }
                    AnnotationType::Blur => {
                        let bd = ann.blur_data.as_ref();
                        let is_mosaic = bd.is_none_or(|b| b.kind == BlurType::Mosaic);
                        let is_oval = bd.is_some_and(|b| b.shape == BlurShape::Oval);
                        let fill_b = self.make_brush(RgbaColor::from_hex(
                            if is_mosaic { 0x94a3b8 } else { 0xcbd5e1 },
                            0.55,
                        ))?;
                        let brd_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.35))?;
                        if is_oval {
                            let ell = D2D1_ELLIPSE {
                                point: D2D_POINT_2F {
                                    x: ar.x + ar.width * 0.5,
                                    y: ar.y + ar.height * 0.5,
                                },
                                radiusX: ar.width * 0.5,
                                radiusY: ar.height * 0.5,
                            };
                            self.d2d_context.FillEllipse(&ell, &fill_b);
                            self.d2d_context.DrawEllipse(&ell, &brd_b, 1.0, None);
                        } else {
                            self.fill_round(ar, 6.0, &fill_b);
                            self.stroke_round(ar, 6.0, &brd_b, 1.0);
                        }
                    }
                    AnnotationType::Image => {
                        let img_bg = self.make_brush(RgbaColor::from_hex(0x1e293b, 0.85))?;
                        let img_brd = self.make_brush(tokens.brand.with_alpha(0.65))?;
                        self.fill_round(ar, 6.0, &img_bg);
                        self.stroke_round(ar, 6.0, &img_brd, 1.0);
                        let src = ann
                            .image_content
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(ann.content.as_str());
                        let name = std::path::Path::new(src)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Image");
                        self.draw_text_ellipsized(
                            name,
                            ar,
                            11.0,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            tokens.fg_2,
                            &state.locale,
                        )?;
                    }
                }
            }
        }

        // Fallback preview uses the same raw playhead as the other shells.
        if state.caption_settings.enabled || state.captions_enabled {
            let mut cap_cfg = state.caption_settings.clone();
            cap_cfg.enabled = true;
            let cues = openscreen_core::captions::raw_caption_cues(&state.doc, &cap_cfg);
            if let Some(cue) = openscreen_core::captions::active_caption_cue_at(&cues, state.timeline_sec) {
                let aspect = win_rect.width / win_rect.height.max(1.0);
                let cbox = openscreen_core::captions::caption_box_rect(&cap_cfg, aspect);
                let box_r = RectF {
                    x: win_rect.x + (cbox.x / 100.0) * win_rect.width,
                    y: win_rect.y + (cbox.y / 100.0) * win_rect.height,
                    width: crate::ui_model::safe_clamp_size(
                        (cbox.width / 100.0) * win_rect.width,
                        120.0,
                        win_rect.width - 16.0,
                    ),
                    height: crate::ui_model::safe_clamp_size(
                        (cbox.height / 100.0) * win_rect.height,
                        24.0,
                        win_rect.height * 0.45,
                    ),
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
                let align = Self::caption_anchor_text_align(cap_cfg.anchor_h.as_str(), &state.locale);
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
            let measured_w = self.measure_text_width(
                msg,
                11.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                &state.locale,
            );
            let toast_r = compute_status_banner_rect(
                RectF {
                    x: vp.x,
                    y: vp.y,
                    width: vp.width,
                    height: vp.height,
                },
                measured_w,
            );
            let tbg = self.make_brush(tokens.surface_1.with_alpha(0.95))?;
            let tbrd = self.make_brush(tokens.accent_border)?;
            self.fill_round(toast_r, 8.0, &tbg);
            self.stroke_round(toast_r, 8.0, &tbrd, 1.0);
            let text_r = RectF {
                x: toast_r.x + 10.0,
                y: toast_r.y,
                width: (toast_r.width - 20.0).max(40.0),
                height: toast_r.height,
            };
            self.draw_text_ellipsized(
                msg,
                text_r,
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
        let s2_b = self.make_brush(tokens.surface_2)?;
        let s3_b = self.make_brush(tokens.surface_3)?;
        let border_b = self.make_brush(tokens.border)?;
        let border_hi_b = self.make_brush(tokens.border_hi)?;
        let accent_soft_b = self.make_brush(tokens.accent_soft)?;
        let brand_b = self.make_brush(tokens.brand)?;

        self.d2d_context.FillRectangle(&d2d_rect(box_rect), &panel_b);
        let edge_x = if layout.rtl {
            box_rect.x
        } else {
            box_rect.x + box_rect.width - 0.5
        };
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: edge_x, y: box_rect.y },
            D2D_POINT_2F { x: edge_x, y: box_rect.y + box_rect.height },
            &border_b,
            1.0,
            None,
        );

        // ── Left ACP Chat Header (48px high) ──
        let hdr_h = 48.0_f32;
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: box_rect.x, y: box_rect.y + hdr_h },
            D2D_POINT_2F { x: box_rect.x + box_rect.width, y: box_rect.y + hdr_h },
            &border_b,
            1.0,
            None,
        );
        let hov_pt = state.hover_point;
        let is_chat_hov = |r: RectF| hov_pt.is_some_and(|(hx, hy)| r.contains(hx, hy));
        let is_chat_pressed = |r: RectF| state.is_rect_pressed(r);
        let is_connected = state.acp.phase == crate::acp_ui::AcpConnectionPhase::Connected;
        let is_connecting = state.acp.phase == crate::acp_ui::AcpConnectionPhase::Connecting;
        let show_wizard = state.acp.should_show_wizard();
        if layout.chat_harness_pill_rect.width > 0.0 {
            let hdr_pill = layout.chat_harness_pill_rect;
            let dot_color = if is_connected {
                tokens.brand
            } else if is_connecting {
                tokens.warn
            } else {
                tokens.muted
            };
            let dot_b = self.make_brush(dot_color)?;
            self.fill_round(
                hdr_pill,
                12.0,
                if is_chat_pressed(hdr_pill) {
                    &s3_b
                } else if is_connected {
                    &accent_soft_b
                } else if is_chat_hov(hdr_pill) {
                    &s2_b
                } else {
                    &card_b
                },
            );
            self.stroke_round(
                hdr_pill,
                12.0,
                if is_chat_hov(hdr_pill) { &border_hi_b } else { &border_b },
                1.0,
            );
            self.d2d_context.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: hdr_pill.x + 11.0,
                        y: hdr_pill.y + hdr_pill.height * 0.5,
                    },
                    radiusX: 3.4,
                    radiusY: 3.4,
                },
                &dot_b,
            );
            let pill_txt = if is_connected {
                format!("{} ⇄", state.acp.active_harness_label())
            } else if is_connecting {
                "Connecting…".to_string()
            } else {
                "ACP Setup".to_string()
            };
            self.draw_text(
                &pill_txt,
                RectF {
                    x: hdr_pill.x + 19.0,
                    y: hdr_pill.y,
                    width: (hdr_pill.width - 24.0).max(24.0),
                    height: hdr_pill.height,
                },
                11.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                if is_connected { tokens.brand } else { tokens.fg_2 },
                &state.locale,
            )?;
        }
        for (r, icon) in [
            (layout.chat_settings_btn, VectorIcon::Settings),
            (layout.chat_history_btn, VectorIcon::Clock),
            (layout.chat_new_btn, VectorIcon::MessageSquare),
        ] {
            if r.width > 0.0 {
                if is_chat_pressed(r) {
                    self.fill_round(r, 7.0, &s3_b);
                } else if is_chat_hov(r) {
                    self.fill_round(r, 7.0, &s2_b);
                }
                self.draw_vec_icon(
                    icon,
                    r.x + r.width * 0.5,
                    r.y + r.height * 0.5,
                    15.0,
                    tokens.muted,
                );
            }
        }

        // Partition chat controls: scrolled feed/wizard items clip to `chat_messages_rect`;
        // pinned overlay/footer controls (Plan, Permission, Auth banner, Undo AI, Switch harness) draw unclipped.
        let is_scrolled_ctrl = |id: &str| {
            id.starts_with("chat.copy.")
                || id.starts_with("chat.revert.")
                || id.starts_with("chat.thought.")
                || id.starts_with("chat.tool.")
                || id.starts_with("chat.wiz.")
        };
        let footer_chat_ctrls: Vec<PanelControl> = layout
            .chat_controls
            .iter()
            .filter(|c| !is_scrolled_ctrl(&c.id))
            .cloned()
            .collect();
        let msg_chat_ctrls: Vec<PanelControl> = layout
            .chat_controls
            .iter()
            .filter(|c| is_scrolled_ctrl(&c.id))
            .cloned()
            .collect();

        let feed_r = layout.chat_messages_rect;
        if feed_r.height > 4.0 && feed_r.width > 20.0 {
            self.d2d_context.PushAxisAlignedClip(
                &d2d_rect(feed_r),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
            if show_wizard {
                // Inline ACP Harness Setup Wizard rendered through `msg_chat_ctrls` (`chat.wiz.*`)
                let _ = self.draw_panel_controls(state, &msg_chat_ctrls);
            } else {
                // Active ACP Chat message stream
                let msg_w = (feed_r.width - 10.0).max(120.0);
                let user_fill = self.make_brush(tokens.accent_soft)?;
                let user_brd = self.make_brush(tokens.brand.with_alpha(0.35))?;
                let err_fill = self.make_brush(tokens.danger_soft)?;
                let err_brd = self.make_brush(tokens.danger.with_alpha(0.55))?;
                let thought_fill = self.make_brush(tokens.ai_violet.with_alpha(0.10))?;
                let text_brush = self.make_brush(tokens.fg)?;
                let muted_b = self.make_brush(tokens.muted)?;
                let effective_chat_scroll = state
                    .chat_scroll_y
                    .clamp(0.0, (layout.chat_content_height - feed_r.height).max(0.0));
                let (rows, _) = crate::acp_ui::compute_acp_chat_item_metrics(
                    &state.acp.items,
                    &state.chat_checkpoints,
                    msg_w,
                );
                if rows.is_empty() {
                    let welcome = state.tr_bi(
                        "editor.chat.welcome",
                        "Ask your ACP agent to add zooms, cut pauses, or polish captions.",
                        "Demandez à votre agent ACP d’ajouter des zooms, couper les silences ou corriger les sous-titres.",
                    );
                    let _ = self.draw_text_wrapped_center(
                        welcome,
                        RectF {
                            x: feed_r.x + 12.0,
                            y: feed_r.y + 18.0,
                            width: (feed_r.width - 24.0).max(80.0),
                            height: 64.0,
                        },
                        12.0,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        tokens.muted,
                        &state.locale,
                    );
                }

                let r_bubble = state.design_profile().radii.panel;
                for row in &rows {
                    let screen_y = feed_r.y + row.y - effective_chat_scroll;
                    if screen_y + row.height < feed_r.y - 4.0
                        || screen_y > feed_r.y + feed_r.height + 4.0
                    {
                        continue;
                    }
                    let Some(item) = state.acp.items.get(row.item_idx) else {
                        continue;
                    };
                    match item {
                        crate::acp_ui::AcpChatItem::UserMessage { text, .. } => {
                            let bubble = RectF {
                                x: feed_r.x + 14.0,
                                y: screen_y,
                                width: (msg_w - 14.0).max(100.0),
                                height: row.height,
                            };
                            self.fill_round(bubble, r_bubble, &user_fill);
                            self.stroke_round(bubble, r_bubble, &user_brd, 1.0);
                            if let Ok(measured) = self.create_styled_text_layout(
                                text,
                                &state.locale,
                                12.0,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                TextWrapMode::WrapTop,
                                (bubble.width - 20.0).max(40.0),
                                row.text_height.max(16.0),
                            ) {
                                self.d2d_context.DrawTextLayout(
                                    D2D_POINT_2F {
                                        x: bubble.x + 10.0,
                                        y: bubble.y + row.text_offset,
                                    },
                                    &measured,
                                    &text_brush,
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP
                                        | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                                );
                            }
                        }
                        crate::acp_ui::AcpChatItem::AssistantTurn {
                            text,
                            thought,
                            thought_expanded,
                            tool_calls,
                            streaming,
                        } => {
                            let bubble = RectF {
                                x: feed_r.x,
                                y: screen_y,
                                width: msg_w,
                                height: row.height,
                            };
                            self.fill_round(bubble, r_bubble, &card_b);
                            self.stroke_round(
                                bubble,
                                r_bubble,
                                if *streaming { &user_brd } else { &border_b },
                                1.0,
                            );
                            if *thought_expanded {
                                if let Some((tb_off, tb_h)) = row.thought_body_offset {
                                    let tb_rect = RectF {
                                        x: bubble.x + 8.0,
                                        y: bubble.y + tb_off,
                                        width: (bubble.width - 16.0).max(60.0),
                                        height: tb_h,
                                    };
                                    self.fill_round(tb_rect, 6.0, &thought_fill);
                                    if let Ok(measured) = self.create_styled_text_layout(
                                        thought,
                                        &state.locale,
                                        11.0,
                                        DWRITE_FONT_WEIGHT_NORMAL,
                                        FontFamilyKind::Ui,
                                        TextAlignKind::Natural,
                                        TextWrapMode::WrapTop,
                                        (tb_rect.width - 12.0).max(40.0),
                                        (tb_h - 8.0).max(14.0),
                                    ) {
                                        self.d2d_context.DrawTextLayout(
                                            D2D_POINT_2F {
                                                x: tb_rect.x + 6.0,
                                                y: tb_rect.y + 4.0,
                                            },
                                            &measured,
                                            &muted_b,
                                            D2D1_DRAW_TEXT_OPTIONS_CLIP
                                                | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                                        );
                                    }
                                }
                            }
                            let show_placeholder = *streaming
                                && text.trim().is_empty()
                                && thought.trim().is_empty()
                                && tool_calls.is_empty();
                            let body_text = if !text.trim().is_empty() {
                                text.as_str()
                            } else if show_placeholder {
                                "Thinking…"
                            } else {
                                ""
                            };
                            if !body_text.is_empty() && row.text_height > 0.0 {
                                if let Ok(measured) = self.create_styled_text_layout(
                                    body_text,
                                    &state.locale,
                                    12.0,
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                    FontFamilyKind::Ui,
                                    TextAlignKind::Natural,
                                    TextWrapMode::WrapTop,
                                    (bubble.width - 20.0).max(40.0),
                                    row.text_height.max(16.0),
                                ) {
                                    self.d2d_context.DrawTextLayout(
                                        D2D_POINT_2F {
                                            x: bubble.x + 10.0,
                                            y: bubble.y + row.text_offset,
                                        },
                                        &measured,
                                        if show_placeholder { &muted_b } else { &text_brush },
                                        D2D1_DRAW_TEXT_OPTIONS_CLIP
                                            | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                                    );
                                }
                            }
                        }
                        crate::acp_ui::AcpChatItem::SystemNotice { text, is_error } => {
                            let bubble = RectF {
                                x: feed_r.x,
                                y: screen_y,
                                width: msg_w,
                                height: row.height,
                            };
                            self.fill_round(
                                bubble,
                                8.0,
                                if *is_error { &err_fill } else { &s2_b },
                            );
                            self.stroke_round(
                                bubble,
                                8.0,
                                if *is_error { &err_brd } else { &border_b },
                                1.0,
                            );
                            if let Ok(measured) = self.create_styled_text_layout(
                                text,
                                &state.locale,
                                11.5,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                TextWrapMode::WrapTop,
                                (bubble.width - 16.0).max(40.0),
                                row.text_height.max(14.0),
                            ) {
                                self.d2d_context.DrawTextLayout(
                                    D2D_POINT_2F {
                                        x: bubble.x + 8.0,
                                        y: bubble.y + row.text_offset,
                                    },
                                    &measured,
                                    if *is_error { &text_brush } else { &muted_b },
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP
                                        | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                                );
                            }
                        }
                    }
                }
                let _ = self.draw_panel_controls(state, &msg_chat_ctrls);
            }
            self.d2d_context.PopAxisAlignedClip();

            if layout.chat_content_height > feed_r.height + 4.0 {
                let effective_chat_scroll = state
                    .chat_scroll_y
                    .clamp(0.0, (layout.chat_content_height - feed_r.height).max(0.0));
                let max_s = (layout.chat_content_height - feed_r.height).max(1.0);
                let thumb_h = crate::ui_model::safe_clamp_size(
                    (feed_r.height / layout.chat_content_height.max(1.0)) * feed_r.height,
                    28.0,
                    feed_r.height,
                );
                let frac = (effective_chat_scroll / max_s).clamp(0.0, 1.0);
                let thumb_y = feed_r.y + frac * (feed_r.height - thumb_h);
                let sb_b = self.make_brush(tokens.border_hi.with_alpha(0.65))?;
                self.fill_round(
                    RectF {
                        x: feed_r.x + feed_r.width - 5.0,
                        y: thumb_y,
                        width: 4.0,
                        height: thumb_h,
                    },
                    2.0,
                    &sb_b,
                );
            }
        }

        // Draw pinned overlay/footer controls (Plan, Permission Allow/Deny, Auth banner, Undo AI, Switch harness)
        self.draw_panel_controls(state, &footer_chat_ctrls)?;

        // ── Bottom Composer ────────────────────────────────────────────────
        let comp_top = (layout.chat_input_rect.y - 4.0).max(box_rect.y + hdr_h);
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: box_rect.x, y: comp_top },
            D2D_POINT_2F { x: box_rect.x + box_rect.width, y: comp_top },
            &border_b,
            1.0,
            None,
        );
        self.fill_round(layout.chat_input_rect, 12.0, &card_b);
        let chat_focused = state.focused_input == Some(InputFocusTarget::ChatInput);
        self.stroke_round(
            layout.chat_input_rect,
            12.0,
            if chat_focused { &brand_b } else { &border_hi_b },
            if chat_focused { 1.4 } else { 1.0 },
        );
        let typed = state.ime.display_text();
        let placeholder = if show_wizard {
            "Connect an ACP harness above to start chatting."
        } else {
            state.tr("editor.chat.composerPlaceholder", "Describe the edit you want.")
        };
        if let Some(chat_g) = chat_input_text_box_geometry(layout) {
            self.draw_editable_text_box(
                state,
                chat_g,
                &typed,
                placeholder,
                chat_focused,
                if chat_focused { tokens.fg_emphasis } else { tokens.fg },
                tokens.muted,
                &tokens,
            )?;
        }
        // Bottom-left Model selector pill
        let model_pill = layout.chat_model_pill_rect;
        if model_pill.width > 0.0 {
            self.fill_round(model_pill, 8.0, &s2_b);
            self.stroke_round(
                model_pill,
                8.0,
                if is_chat_hov(model_pill) { &border_hi_b } else { &border_b },
                1.0,
            );
            let model_txt = if show_wizard {
                "≡  Configure ACP Harness".to_string()
            } else if let Some(lbl) = state.acp.active_model_label() {
                if state.acp.available_models.len() > 1 {
                    format!("≡  {lbl} ▾")
                } else {
                    format!("≡  {lbl}")
                }
            } else {
                format!("≡  {}", state.acp.active_harness_label())
            };
            self.draw_text(
                &model_txt,
                RectF {
                    x: model_pill.x + 8.0,
                    y: model_pill.y,
                    width: (model_pill.width - 14.0).max(32.0),
                    height: model_pill.height,
                },
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg_2,
                &state.locale,
            )?;
        }
        // Optional Mode selector pill (shown when connected agent advertises modes)
        let mode_pill = layout.chat_mode_pill_rect;
        if mode_pill.width > 0.0 {
            self.fill_round(mode_pill, 8.0, &s2_b);
            self.stroke_round(
                mode_pill,
                8.0,
                if is_chat_hov(mode_pill) { &border_hi_b } else { &border_b },
                1.0,
            );
            let mode_txt = format!(
                "{} ▾",
                state
                    .acp
                    .active_mode_label()
                    .unwrap_or_else(|| "Mode".to_string())
            );
            self.draw_text(
                &mode_txt,
                RectF {
                    x: mode_pill.x + 6.0,
                    y: mode_pill.y,
                    width: (mode_pill.width - 12.0).max(24.0),
                    height: mode_pill.height,
                },
                10.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                tokens.fg_2,
                &state.locale,
            )?;
        }
        // Circular Send / Stop button bottom-right inside composer
        let scx = layout.chat_send_btn.x + layout.chat_send_btn.width * 0.5;
        let scy = layout.chat_send_btn.y + layout.chat_send_btn.height * 0.5;
        let sr = layout.chat_send_btn.width * 0.5;
        let stop_b = self.make_brush(tokens.danger)?;
        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: scx, y: scy },
                radiusX: sr,
                radiusY: sr,
            },
            if state.chat_running {
                &stop_b
            } else if show_wizard {
                &s2_b
            } else {
                &brand_b
            },
        );
        self.draw_vec_icon(
            if state.chat_running {
                VectorIcon::Square
            } else {
                VectorIcon::Send
            },
            scx,
            scy,
            if state.chat_running { 11.5 } else { 13.5 },
            if state.chat_running {
                RgbaColor::from_hex(0xffffff, 1.0)
            } else if show_wizard {
                tokens.muted
            } else {
                tokens.accent_on
            },
        );
        Ok(())
    }

    unsafe fn draw_floating_inspector(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
    ) -> Result<()> {
        let tokens = state.tokens();
        let profile = state.design_profile();
        let r_panel = profile.radii.panel;
        let r_pop = profile.radii.popover;
        let r_rail_btn =
            CornerRadiusScale::concentric_inner(r_panel, 2.0, profile.radii.control);
        let hover = state.hover_point;
        let is_hov = |r: RectF| hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
        let is_pressed = |r: RectF| state.is_rect_pressed(r);

        let surface_b = self.make_brush(tokens.surface_1)?;
        let surface2_b = self.make_brush(tokens.surface_2)?;
        let surface3_b = self.make_brush(tokens.surface_3)?;
        let press_wash_b = self.make_brush(RgbaColor::from_hex(
            0x000000,
            if tokens.mode == ThemeMode::Dark { 0.22 } else { 0.12 },
        ))?;
        let border_b = self.make_brush(tokens.border)?;
        let accent_soft_b = self.make_brush(tokens.accent_soft)?;

        // Rightmost 52px vertical floating facet rail (Fluent 2 `8px` panel + 1px directional specular top hairline)
        self.fill_round(layout.rail, r_panel, &surface_b);
        self.stroke_fluent_specular_border(
            layout.rail,
            r_panel,
            &tokens,
            state.accessibility,
            false,
        )?;
        for &(facet, rect) in &layout.inspector_facet_btns {
            let active = state.inspector_open && !state.selection_pane() && state.facet == facet;
            if active {
                self.fill_round(rect, r_rail_btn, &accent_soft_b);
                if is_pressed(rect) {
                    self.fill_round(rect, r_rail_btn, &press_wash_b);
                }
            } else if is_pressed(rect) {
                self.fill_round(rect, r_rail_btn, &surface3_b);
            } else if is_hov(rect) {
                self.fill_round(rect, r_rail_btn, &surface2_b);
            }
            let icon = match facet {
                InspectorFacet::Effects => VectorIcon::SlidersVertical,
                InspectorFacet::Layout => VectorIcon::Camera,
                InspectorFacet::Audio => VectorIcon::AudioLines,
                InspectorFacet::Cursor => VectorIcon::MousePointer2,
                InspectorFacet::Transcript => VectorIcon::FileText,
            };
            self.draw_vec_icon(
                icon,
                rect.x + rect.width * 0.5,
                rect.y + rect.height * 0.5,
                17.0,
                if active { tokens.brand } else { tokens.muted },
            );
            // A static activity dot keeps the render discoverable without
            // animating (or repainting) a hidden transcript.
            if facet == InspectorFacet::Transcript
                && state.narration.generating() && !state.narration_panel()
            {
                let dot = self.make_brush(tokens.brand)?;
                self.fill_round(RectF {
                    x: rect.x + rect.width - 9.0, y: rect.y + 3.0,
                    width: 7.0, height: 7.0,
                }, 3.5, &dot);
            }
        }
        let edit_clip_active = state.dialog == ActiveDialog::EditClip;
        if edit_clip_active {
            self.fill_round(layout.rail_edit_clip_btn, r_rail_btn, &accent_soft_b);
            if is_pressed(layout.rail_edit_clip_btn) {
                self.fill_round(layout.rail_edit_clip_btn, r_rail_btn, &press_wash_b);
            }
        } else if is_pressed(layout.rail_edit_clip_btn) {
            self.fill_round(layout.rail_edit_clip_btn, r_rail_btn, &surface3_b);
        } else if is_hov(layout.rail_edit_clip_btn) {
            self.fill_round(layout.rail_edit_clip_btn, r_rail_btn, &surface2_b);
        }
        self.draw_vec_icon(
            VectorIcon::Pencil,
            layout.rail_edit_clip_btn.x + layout.rail_edit_clip_btn.width * 0.5,
            layout.rail_edit_clip_btn.y + layout.rail_edit_clip_btn.height * 0.5,
            16.5,
            if edit_clip_active || is_hov(layout.rail_edit_clip_btn) {
                tokens.brand
            } else {
                tokens.muted
            },
        );

        // Adjacent Floating Inspector Card (Fluent 2 `8px` panel, opaque `--surface-1`, 1px specular hairline)
        if layout.inspector.width > 10.0 {
            self.fill_round(layout.inspector, r_panel, &surface_b);
            self.stroke_fluent_specular_border(
                layout.inspector,
                r_panel,
                &tokens,
                state.accessibility,
                false,
            )?;

            let (hdr_icon, hdr_title): (VectorIcon, std::borrow::Cow<'_, str>) =
                if let Some(sel) = state.selected_id.as_deref().filter(|_| state.selection_pane()) {
                let is_layout_seg = openscreen_core::layout_regions::layout_runs(&state.doc)
                    .iter()
                    .any(|r| r.ids.iter().any(|x| x == sel));
                if is_layout_seg {
                    (
                        VectorIcon::PanelsTopLeft,
                        std::borrow::Cow::Borrowed(state.tr_bi("timeline.layouts.title", "Layouts", "Dispositions")),
                    )
                } else if let Some(track) = state.doc.audio_tracks.iter().find(|a| a.id == sel) {
                    if track.kind == openscreen_core::document::AudioTrackKind::Voiceover {
                        (
                            VectorIcon::Mic,
                            std::borrow::Cow::Borrowed(state.tr_bi("settings.audio.legacyTake", "Existing take", "Ancienne prise")),
                        )
                    } else {
                        (
                            VectorIcon::AudioLines,
                            std::borrow::Cow::Borrowed(state.tr_bi("settings.audioTrack.title", "Audio track", "Piste audio")),
                        )
                    }
                } else if state.doc.zoom_ranges.iter().any(|z| z.id == sel) {
                    (
                        VectorIcon::ZoomIn,
                        std::borrow::Cow::Borrowed(state.tr("settings.zoom.level", "Zoom")),
                    )
                } else if state.doc.annotations.iter().any(|a| a.id == sel) {
                    (
                        VectorIcon::MessageSquare,
                        std::borrow::Cow::Borrowed(state.tr("settings.annotations.title", "Annotation")),
                    )
                } else if state.doc.timeline.trim_ranges.iter().any(|t| t.id == sel) {
                    (VectorIcon::Scissors, std::borrow::Cow::Borrowed(state.tr_bi("timeline.labels.trim", "Trim", "Couper")))
                } else if sel.starts_with("speed_") {
                    (VectorIcon::Clock, std::borrow::Cow::Borrowed(state.tr_bi("timeline.labels.speed", "Speed", "Vitesse")))
                } else if state
                    .doc
                    .timeline
                    .clips
                    .iter()
                    .any(|c| c.id == sel && c.is_synth_speech())
                {
                    (
                        VectorIcon::Sparkles,
                        std::borrow::Cow::Borrowed(state.tr_bi(
                            "settings.transcript.insertedSpeechTitle",
                            "Inserted speech",
                            "Parole insérée",
                        )),
                    )
                } else if let Some(range) = state
                    .doc
                    .shader_effect_ranges
                    .as_ref()
                    .and_then(|rs| rs.iter().find(|r| r.id == sel))
                {
                    let fx_prefix = state.tr_bi("settings.shader.title", "Effect", "Effet");
                    let fx_name = state
                        .doc
                        .shader_effects
                        .as_ref()
                        .and_then(|defs| defs.iter().find(|d| d.id == range.effect_id))
                        .map(|d| d.name.as_str())
                        .filter(|s| !s.trim().is_empty());
                    let title = if let Some(name) = fx_name {
                        std::borrow::Cow::Owned(format!("{fx_prefix} · {name}"))
                    } else {
                        std::borrow::Cow::Borrowed(fx_prefix)
                    };
                    (VectorIcon::Sparkles, title)
                } else {
                    (VectorIcon::Film, std::borrow::Cow::Borrowed(state.tr("settings.clip.title", "Clip")))
                }
            } else {
                match state.facet {
                    InspectorFacet::Effects => (
                        VectorIcon::SlidersVertical,
                        std::borrow::Cow::Borrowed(state.tr("settings.effects.title", "Composition")),
                    ),
                    InspectorFacet::Layout => (
                        VectorIcon::Camera,
                        std::borrow::Cow::Borrowed(state.tr("settings.layout.title", "Camera layout")),
                    ),
                    InspectorFacet::Audio => (
                        VectorIcon::AudioLines,
                        std::borrow::Cow::Borrowed(state.tr("settings.audio.title", "Audio")),
                    ),
                    InspectorFacet::Cursor => (
                        VectorIcon::MousePointer2,
                        std::borrow::Cow::Borrowed(state.tr("settings.cursor.title", "Cursor")),
                    ),
                    InspectorFacet::Transcript => {
                        if state.transcript_subtab == TranscriptSubtab::Captions {
                            (
                                VectorIcon::Captions,
                                std::borrow::Cow::Borrowed(state.captions_label()),
                            )
                        } else {
                            (
                                VectorIcon::FileText,
                                std::borrow::Cow::Borrowed(state.tr("settings.transcript.title", "Transcript")),
                            )
                        }
                    }
                }
            };
            let hdr_cy = layout.inspector.y + 29.0;
            self.draw_vec_icon(
                hdr_icon,
                layout.inspector.x + 24.0,
                hdr_cy,
                16.0,
                tokens.muted,
            );
            let title_right_reserve = if layout.inspector_settings_btn.is_some() {
                layout.inspector_header_action_btn.map_or(146., |rect| layout.inspector.x + layout.inspector.width - rect.x + 44.)
            } else if layout.inspector_header_action_btn.is_some()
                && state.transcript_subtab == TranscriptSubtab::Transcript
            {
                182.0
            } else {
                84.0
            };
            let hdr_title_col = if tokens.mode == ThemeMode::Dark {
                RgbaColor::from_hex(0xe6e9ef, 1.0)
            } else {
                tokens.fg_emphasis
            };
            self.draw_text_ellipsized(
                &hdr_title,
                RectF {
                    x: layout.inspector.x + 38.0,
                    y: layout.inspector.y + 16.0,
                    width: (layout.inspector.width - title_right_reserve).max(1.0),
                    height: 26.0,
                },
                14.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                hdr_title_col,
                &state.locale,
            )?;
            if let Some(act_btn) = layout.inspector_header_action_btn {
                if (state.selected_id.is_none() || state.narration_panel()) && state.transcript_subtab == TranscriptSubtab::Transcript {
                    let pill_bg = self.make_brush(if is_pressed(act_btn) {
                        tokens.fg.with_alpha(0.18)
                    } else if is_hov(act_btn) {
                        tokens.fg.with_alpha(0.12)
                    } else {
                        tokens.fg.with_alpha(0.07)
                    })?;
                    self.fill_round(act_btn, 8.0, &pill_bg);
                    self.draw_vec_icon(
                        VectorIcon::Captions,
                        act_btn.x + 15.0,
                        act_btn.y + act_btn.height * 0.5,
                        14.0,
                        tokens.fg_2,
                    );
                    if act_btn.width > 32. {
                    self.draw_text_ellipsized(
                        state.captions_label(),
                        RectF {
                            x: act_btn.x + 26.0,
                            y: act_btn.y,
                            width: (act_btn.width - 30.0).max(20.0),
                            height: act_btn.height,
                        },
                        12.5,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.fg_2,
                        &state.locale,
                    )?;
                    }
                } else {
                    if is_pressed(act_btn) {
                        self.fill_round(act_btn, 6.0, &surface3_b);
                    } else if is_hov(act_btn) {
                        self.fill_round(act_btn, 6.0, &surface2_b);
                    }
                    self.draw_vec_icon(
                        VectorIcon::Close,
                        act_btn.x + act_btn.width * 0.5,
                        act_btn.y + act_btn.height * 0.5,
                        14.0,
                        tokens.muted,
                    );
                }
            }
            if let Some(set_btn) = layout.inspector_settings_btn {
                if is_pressed(set_btn) {
                    self.fill_round(set_btn, 6.0, &surface3_b);
                } else if is_hov(set_btn) {
                    self.fill_round(set_btn, 6.0, &surface2_b);
                }
                self.draw_vec_icon(
                    VectorIcon::Settings,
                    set_btn.x + set_btn.width * 0.5,
                    set_btn.y + set_btn.height * 0.5,
                    15.0,
                    if is_hov(set_btn) {
                        tokens.fg
                    } else {
                        tokens.muted
                    },
                );
            }
            if layout.inspector_help_btn.width > 0.0 {
                if is_pressed(layout.inspector_help_btn) {
                    self.fill_round(layout.inspector_help_btn, 6.0, &surface3_b);
                } else if state.help_popover_open || is_hov(layout.inspector_help_btn) {
                    self.fill_round(layout.inspector_help_btn, 6.0, &surface2_b);
                }
                self.draw_vec_icon(
                    VectorIcon::HelpCircle,
                    layout.inspector_help_btn.x + layout.inspector_help_btn.width * 0.5,
                    layout.inspector_help_btn.y + layout.inspector_help_btn.height * 0.5,
                    15.0,
                    if state.help_popover_open {
                        tokens.brand
                    } else {
                        tokens.muted
                    },
                );
            }
            if layout.inspector_collapse_btn.width > 0.0 {
                if is_pressed(layout.inspector_collapse_btn) {
                    self.fill_round(layout.inspector_collapse_btn, 6.0, &surface3_b);
                } else if is_hov(layout.inspector_collapse_btn) {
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
            }
            // Crisp 1px header bottom divider (`.paneHead` border-bottom)
            self.d2d_context.DrawLine(
                D2D_POINT_2F {
                    x: layout.inspector.x + 1.0,
                    y: layout.inspector.y + 52.0,
                },
                D2D_POINT_2F {
                    x: layout.inspector.x + layout.inspector.width - 1.0,
                    y: layout.inspector.y + 52.0,
                },
                &border_b,
                1.0,
                None,
            );

            self.d2d_context.PushAxisAlignedClip(
                &d2d_rect(layout.inspector_body_rect),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
            let draw_res = self.draw_panel_controls_clipped(
                state,
                &layout.inspector_controls,
                Some(layout.inspector_body_rect),
            );
            self.d2d_context.PopAxisAlignedClip();
            draw_res?;

            if layout.inspector_content_height > layout.inspector_body_rect.height {
                let body_h = layout.inspector_body_rect.height.max(1.0);
                let max_s = (layout.inspector_content_height - body_h).max(1.0);
                let thumb_h = crate::ui_model::safe_clamp_size(
                    (body_h / layout.inspector_content_height.max(1.0)) * body_h,
                    24.0,
                    body_h,
                );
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
                let help_r = crate::ui_model::inspector_help_popover_rect(layout.inspector);
                let pop_b = self.make_brush(tokens.surface_2)?;
                self.fill_round(help_r, r_pop, &pop_b);
                self.stroke_fluent_specular_border(
                    help_r,
                    r_pop,
                    &tokens,
                    state.accessibility,
                    true,
                )?;
                let help_text = match state.facet {
                    InspectorFacet::Effects => state.tr(
                        "settings.effects.help",
                        "Customize wallpaper, aspect ratio, frame style, shadow, and motion blur.",
                    ),
                    InspectorFacet::Layout => state.tr(
                        "settings.camera.help",
                        "Choose camera layout, corner anchor, roundness, framing crop, and background blur.",
                    ),
                    InspectorFacet::Audio => state.tr_bi(
                        "settings.audio.mixHelp",
                        "Adjust the volumes of the selected clip and enhance your voice.",
                        "Réglez les volumes du clip sélectionné et améliorez la voix.",
                    ),
                    InspectorFacet::Cursor => state.tr(
                        "settings.cursor.help",
                        "Configure cursor visibility, theme, size, smoothing, 3D tilt, and click effects.",
                    ),
                    InspectorFacet::Transcript => state.tr(
                        "settings.captions.help",
                        "Edit transcript words, trim silences, toggle captions, and translate caption tracks.",
                    ),
                };
                self.draw_text_wrapped_center(
                    help_text,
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

    pub(crate) unsafe fn draw_panel_controls(
        &self,
        state: &EditorPilotState,
        controls: &[crate::ui_model::PanelControl],
    ) -> Result<()> {
        self.draw_panel_controls_clipped_ex(state, controls, None, true)
    }

    pub(crate) unsafe fn draw_panel_controls_passive(
        &self,
        state: &EditorPilotState,
        controls: &[crate::ui_model::PanelControl],
    ) -> Result<()> {
        self.draw_panel_controls_clipped_ex(state, controls, None, false)
    }

    pub(crate) unsafe fn draw_panel_controls_clipped(
        &self,
        state: &EditorPilotState,
        controls: &[crate::ui_model::PanelControl],
        clip_rect: Option<RectF>,
    ) -> Result<()> {
        self.draw_panel_controls_clipped_ex(state, controls, clip_rect, true)
    }

    unsafe fn draw_panel_controls_clipped_ex(
        &self,
        state: &EditorPilotState,
        controls: &[crate::ui_model::PanelControl],
        clip_rect: Option<RectF>,
        interactive: bool,
    ) -> Result<()> {
        let tokens = state.tokens();
        let hover = state.hover_point;
        let is_hov = |r: RectF| interactive && hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
        let is_pressed = |r: RectF| interactive && state.is_rect_pressed(r);

        let s1_b = self.make_brush(tokens.surface_1)?;
        let s2_b = self.make_brush(tokens.surface_2)?;
        let s3_b = self.make_brush(tokens.surface_3)?;
        let press_wash_b = self.make_brush(RgbaColor::from_hex(
            0x000000,
            if tokens.mode == ThemeMode::Dark { 0.22 } else { 0.12 },
        ))?;
        let border_b = self.make_brush(tokens.border)?;
        let border_hi_b = self.make_brush(tokens.border_hi)?;
        let border_soft_b = self.make_brush(tokens.border_soft)?;
        let brand_b = self.make_brush(tokens.brand)?;
        let brand_lo_b = self.make_brush(tokens.brand_lo)?;
        let brand_press_b = self.make_brush(RgbaColor::from_hex(0x00734a, 1.0))?;
        let danger_b = self.make_brush(tokens.danger)?;
        let accent_soft_b = self.make_brush(tokens.accent_soft)?;
        let accent_brd_b = self.make_brush(tokens.accent_border)?;
        let knob_b = self.make_brush(RgbaColor::from_hex(0xffffff, 1.0))?;

        // Continuous multi-word Transcript prose selection bands (`#230` Fix 3.4):
        // bridges consecutive selected words on the same visual line into one seamless highlight.
        let multi_prose_sel = state.transcript_prose_selected_ids.len() > 1
            && state.focused_input != Some(InputFocusTarget::TranscriptWordEdit);
        if multi_prose_sel {
            let sel_band_b = self.make_brush(tokens.brand.with_alpha(0.28))?;
            let mut cur_band: Option<RectF> = None;
            for ctrl in controls {
                let is_sel_word = ctrl.active
                    && matches!(
                        ctrl.visual,
                        ControlVisual::ProseWord { editing: false, .. }
                    );
                if !is_sel_word {
                    if let Some(b) = cur_band.take() {
                        if clip_rect.is_none_or(|c| {
                            b.y + b.height >= c.y - 2.0 && b.y <= c.y + c.height + 2.0
                        }) {
                            self.fill_round(b, 4.0, &sel_band_b);
                        }
                    }
                    continue;
                }
                let r = ctrl.rect;
                if let Some(ref mut b) = cur_band {
                    if (b.y - r.y).abs() < 4.0 && r.x >= b.x - 2.0 {
                        let right = (b.x + b.width).max(r.x + r.width);
                        b.x = b.x.min(r.x);
                        b.width = right - b.x;
                        b.height = b.height.max(r.height);
                    } else {
                        let finished = *b;
                        if clip_rect.is_none_or(|c| {
                            finished.y + finished.height >= c.y - 2.0
                                && finished.y <= c.y + c.height + 2.0
                        }) {
                            self.fill_round(finished, 4.0, &sel_band_b);
                        }
                        *b = r;
                    }
                } else {
                    cur_band = Some(r);
                }
            }
            if let Some(b) = cur_band {
                if clip_rect.is_none_or(|c| {
                    b.y + b.height >= c.y - 2.0 && b.y <= c.y + c.height + 2.0
                }) {
                    self.fill_round(b, 4.0, &sel_band_b);
                }
            }
        }

        // Legacy prose only. The timed Transcript draws voice and camera
        // independently in draw_narration_control.
        {
            let wash_alpha_idle = if tokens.mode == ThemeMode::Dark { 0.14 } else { 0.11 };
            let wash_alpha_act = if tokens.mode == ThemeMode::Dark { 0.19 } else { 0.15 };
            let synth_wash_idle =
                self.make_brush(RgbaColor::from_hex(0xa855f7, wash_alpha_idle))?;
            let synth_wash_act =
                self.make_brush(RgbaColor::from_hex(0xa855f7, wash_alpha_act))?;
            let synth_ul_idle = self.make_brush(RgbaColor::from_hex(0xc084fc, 0.55))?;
            let synth_ul_act = self.make_brush(RgbaColor::from_hex(0xc084fc, 0.78))?;

            let mut cur_synth: Option<(RectF, bool, &InspectorControlAction)> = None;
            let paint_synth_band = |b: RectF, active_band: bool| {
                if clip_rect.is_none_or(|c| {
                    b.y + b.height >= c.y - 2.0 && b.y <= c.y + c.height + 2.0
                }) {
                    let padded = RectF {
                        x: b.x - 2.0,
                        y: b.y,
                        width: b.width + 4.0,
                        height: b.height,
                    };
                    self.fill_round(
                        padded,
                        6.0,
                        if active_band { &synth_wash_act } else { &synth_wash_idle },
                    );
                    let uy = padded.y + padded.height - 1.0;
                    unsafe {
                        self.d2d_context.DrawLine(
                            D2D_POINT_2F { x: padded.x + 2.0, y: uy },
                            D2D_POINT_2F { x: padded.x + padded.width - 2.0, y: uy },
                            if active_band { &synth_ul_act } else { &synth_ul_idle },
                            1.5,
                            None,
                        );
                    }
                }
            };
            for ctrl in controls {
                let is_synth_word = matches!(
                    ctrl.visual,
                    ControlVisual::ProseWord {
                        offset: None,
                        synth: true,
                        editing: false,
                        ..
                    }
                );
                if !is_synth_word {
                    if let Some((b, act, _)) = cur_synth.take() {
                        paint_synth_band(b, act);
                    }
                    continue;
                }
                let r = ctrl.rect;
                if let Some((ref mut b, ref mut act, ref mut prev_action)) = cur_synth {
                    if (b.y - r.y).abs() < 4.0
                        && r.x >= b.x - 2.0
                        && *prev_action == &ctrl.action
                    {
                        let right = (b.x + b.width).max(r.x + r.width);
                        b.x = b.x.min(r.x);
                        b.width = right - b.x;
                        b.height = b.height.max(r.height);
                        *act |= ctrl.active;
                    } else {
                        let finished_b = *b;
                        let finished_act = *act;
                        paint_synth_band(finished_b, finished_act);
                        *b = r;
                        *act = ctrl.active;
                        *prev_action = &ctrl.action;
                    }
                } else {
                    cur_synth = Some((r, ctrl.active, &ctrl.action));
                }
            }
            if let Some((b, act, _)) = cur_synth {
                paint_synth_band(b, act);
            }
        }

        for ctrl in controls {
            // Off-screen vertical culling: skip scrolled-out inspector controls so DirectWrite
            // layout & D2D geometry work stays O(visible) during scrubbing (`#200`, `#201`).
            if let Some(clip) = clip_rect {
                let bottom_edge = clip.y + clip.height;
                if ctrl.rect.y + ctrl.rect.height < clip.y - 2.0
                    || ctrl.rect.y > bottom_edge + 2.0
                {
                    continue;
                }
                // Avoid clipping a section header down to a 1–2 px crossbar sliver (e.g. "Frame"
                // peeking under Blur background as a stray `-` glyph).
                if ctrl.kind == PanelControlKind::SectionHeader
                    && ctrl.rect.height <= 24.0
                    && ctrl.rect.y + ctrl.rect.height.min(12.0) > bottom_edge
                {
                    continue;
                }
            }
            if self.draw_narration_control(state, ctrl)? {
                continue;
            }
            match ctrl.kind {
                PanelControlKind::SectionHeader => match &ctrl.visual {
                    ControlVisual::EmptyTranscriptHero => {
                        let cx = ctrl.rect.x + ctrl.rect.width * 0.5;
                        self.draw_vec_icon(
                            VectorIcon::FileText,
                            cx,
                            ctrl.rect.y + 29.0,
                            28.0,
                            tokens.muted.with_alpha(0.72),
                        );
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 8.0,
                                y: ctrl.rect.y + 50.0,
                                width: (ctrl.rect.width - 16.0).max(40.0),
                                height: 22.0,
                            },
                            14.0,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            tokens.fg_emphasis,
                            &state.locale,
                        )?;
                        let sub_w = 210.0_f32.min((ctrl.rect.width - 16.0).max(40.0));
                        let sub_r = RectF {
                            x: ctrl.rect.x + (ctrl.rect.width - sub_w) * 0.5,
                            y: ctrl.rect.y + 83.0,
                            width: sub_w,
                            height: 60.0,
                        };
                        let sub_layout = self.create_styled_text_layout(
                            &ctrl.value_label,
                            &state.locale,
                            12.0,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            TextWrapMode::WrapTop,
                            sub_r.width,
                            sub_r.height,
                        )?;
                        let sub_b = self.make_brush(tokens.muted)?;
                        self.d2d_context.DrawTextLayout(
                            D2D_POINT_2F { x: sub_r.x, y: sub_r.y },
                            &sub_layout,
                            &sub_b,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        );
                    }
                    ControlVisual::ClipBlockHead(num) => {
                        let badge = RectF {
                            x: ctrl.rect.x,
                            y: ctrl.rect.y + 4.0,
                            width: 22.0,
                            height: 22.0,
                        };
                        let synth_bg = if ctrl.active {
                            Some(self.make_brush(RgbaColor::from_hex(0x8b5cf6, 0.24))?)
                        } else {
                            None
                        };
                        self.fill_round(
                            badge,
                            6.0,
                            synth_bg.as_ref().unwrap_or(&accent_soft_b),
                        );
                        self.draw_text(
                            &num.to_string(),
                            badge,
                            12.0,
                            DWRITE_FONT_WEIGHT_BOLD,
                            FontFamilyKind::Mono,
                            TextAlignKind::Center,
                            if ctrl.active {
                                RgbaColor::from_hex(0xc4b5fd, 1.0)
                            } else {
                                tokens.brand
                            },
                            &state.locale,
                        )?;
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 30.0,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - 32.0).max(40.0),
                                height: 17.0,
                            },
                            12.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            if ctrl.active {
                                RgbaColor::from_hex(0xddd6fe, 1.0)
                            } else {
                                tokens.fg_emphasis
                            },
                            &state.locale,
                        )?;
                        self.draw_text(
                            &ctrl.value_label,
                            RectF {
                                x: ctrl.rect.x + 30.0,
                                y: ctrl.rect.y + 16.0,
                                width: (ctrl.rect.width - 32.0).max(40.0),
                                height: 15.0,
                            },
                            10.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Mono,
                            TextAlignKind::Natural,
                            tokens.muted,
                            &state.locale,
                        )?;
                        self.d2d_context.DrawLine(
                            D2D_POINT_2F {
                                x: ctrl.rect.x,
                                y: ctrl.rect.y + ctrl.rect.height - 0.5,
                            },
                            D2D_POINT_2F {
                                x: ctrl.rect.x + ctrl.rect.width,
                                y: ctrl.rect.y + ctrl.rect.height - 0.5,
                            },
                            &border_soft_b,
                            1.0,
                            None,
                        );
                    }
                    ControlVisual::DashedNotice => {
                        let is_err = (ctrl.id == "tr.inlineErr.box"
                            || ctrl.id == "dlg.set.tts.caps"
                            || ctrl.id == "dlg.set.av.captureError")
                            && ctrl.active;
                        let is_info_banner =
                            (ctrl.id == "tr.inlineErr.box"
                                || ctrl.id == "dlg.set.tts.caps"
                                || ctrl.id == "lay.av.err"
                                || ctrl.id == "lay.noCam")
                                && !ctrl.active;
                        let stroke_b = if is_err {
                            self.make_brush(tokens.danger.with_alpha(0.68))?
                        } else if is_info_banner {
                            accent_brd_b.clone()
                        } else {
                            border_hi_b.clone()
                        };
                        if is_err {
                            let bg_b = self.make_brush(tokens.danger_soft)?;
                            self.fill_round(ctrl.rect, 10.0, &bg_b);
                        } else if is_info_banner {
                            self.fill_round(ctrl.rect, 10.0, &accent_soft_b);
                        }
                        self.d2d_context.DrawRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: d2d_rect(ctrl.rect),
                                radiusX: 10.0,
                                radiusY: 10.0,
                            },
                            &stroke_b,
                            1.0,
                            self.dashed_stroke_style.as_ref(),
                        );
                        let inner = RectF {
                            x: ctrl.rect.x + 11.0,
                            y: ctrl.rect.y + 7.0,
                            width: (ctrl.rect.width - 22.0).max(40.0),
                            height: (ctrl.rect.height - 14.0).max(16.0),
                        };
                        let reading = ctrl.id == "dlg.set.av.script";
                        let font_sz = if reading && inner.width >= 395.0 {
                            14.0
                        } else if is_err || is_info_banner || reading {
                            11.5
                        } else {
                            11.0
                        };
                        let txt_col = if is_err {
                            tokens.danger
                        } else if is_info_banner || reading {
                            tokens.fg_emphasis
                        } else {
                            tokens.muted
                        };
                        let tl_top = self.create_styled_text_layout(
                            &ctrl.label,
                            &state.locale,
                            font_sz,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            TextWrapMode::WrapTop,
                            inner.width,
                            inner.height,
                        )?;
                        let mut m = DWRITE_TEXT_METRICS::default();
                        let fits_vert = tl_top.GetMetrics(&mut m).is_ok()
                            && m.lineCount <= 1
                            && m.height <= inner.height;
                        let tl = if fits_vert {
                            self.create_styled_text_layout(
                                &ctrl.label,
                                &state.locale,
                                font_sz,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                TextWrapMode::WrapCenter,
                                inner.width,
                                inner.height,
                            )?
                        } else {
                            tl_top
                        };
                        let mb = self.make_brush(txt_col)?;
                        self.d2d_context.DrawTextLayout(
                            D2D_POINT_2F {
                                x: inner.x,
                                y: inner.y,
                            },
                            &tl,
                            &mb,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP
                                | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        );
                    }
                    ControlVisual::GuideImage(img_idx) => {
                        let card_bg = self.make_brush(tokens.surface_2)?;
                        self.fill_round(ctrl.rect, 10.0, &card_bg);
                        {
                            let mut cache = self.bitmap_cache.borrow_mut();
                            if let Some(bmp) =
                                cache.get_guide_image(&self.d2d_context, *img_idx).cloned()
                            {
                                cache.draw_rounded_cover(
                                    &self.d2d_context,
                                    &bmp,
                                    ctrl.rect,
                                    10.0,
                                );
                            }
                        }
                        self.stroke_round(ctrl.rect, 10.0, &border_hi_b, 1.0);
                    }
                    ControlVisual::DividerLine | ControlVisual::PresetDivider => {
                        let dy = ctrl.rect.y + 0.5;
                        self.d2d_context.DrawLine(
                            D2D_POINT_2F { x: ctrl.rect.x, y: dy },
                            D2D_POINT_2F { x: ctrl.rect.x + ctrl.rect.width, y: dy },
                            &border_b,
                            1.0,
                            None,
                        );
                    }
                    ControlVisual::InlineSectionHeader => {
                        let lbl_w = self.measure_text_width(
                            &ctrl.label,
                            12.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            &state.locale,
                        );
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x,
                                y: ctrl.rect.y,
                                width: (lbl_w + 6.0).min(ctrl.rect.width),
                                height: ctrl.rect.height,
                            },
                            12.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.fg_emphasis,
                            &state.locale,
                        )?;
                        if !ctrl.value_label.is_empty() {
                            self.draw_text(
                                &ctrl.value_label,
                                RectF {
                                    x: ctrl.rect.x + lbl_w + 8.0,
                                    y: ctrl.rect.y,
                                    width: (ctrl.rect.width - lbl_w - 8.0).max(24.0),
                                    height: ctrl.rect.height,
                                },
                                12.0,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                tokens.muted,
                                &state.locale,
                            )?;
                        }
                    }
                    ControlVisual::AcpStatusBanner { tone, ref subtitle } => {
                        let (fill_c, brd_c, title_c) = match tone {
                            crate::acp_ui::AcpBannerTone::Info => (
                                tokens.surface_2,
                                tokens.border_hi,
                                tokens.fg_emphasis,
                            ),
                            crate::acp_ui::AcpBannerTone::Success => (
                                tokens.accent_soft,
                                tokens.accent_border,
                                tokens.brand,
                            ),
                            crate::acp_ui::AcpBannerTone::Warning => (
                                tokens.warn_soft,
                                tokens.warn.with_alpha(0.60),
                                tokens.warn,
                            ),
                            crate::acp_ui::AcpBannerTone::Error => (
                                tokens.danger_soft,
                                tokens.danger.with_alpha(0.60),
                                tokens.danger,
                            ),
                        };
                        let fb = self.make_brush(fill_c)?;
                        let bb = self.make_brush(brd_c)?;
                        let sub_b = self.make_brush(tokens.fg_2)?;
                        self.fill_round(ctrl.rect, 8.0, &fb);
                        self.stroke_round(ctrl.rect, 8.0, &bb, 1.0);
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 10.0,
                                y: ctrl.rect.y + 5.0,
                                width: (ctrl.rect.width - 30.0).max(40.0),
                                height: 16.0,
                            },
                            11.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            title_c,
                            &state.locale,
                        )?;
                        if !subtitle.is_empty() {
                            if let Ok(measured) = self.create_styled_text_layout(
                                subtitle,
                                &state.locale,
                                10.8,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                TextWrapMode::WrapTop,
                                (ctrl.rect.width - 20.0).max(40.0),
                                (ctrl.rect.height - 24.0).max(14.0),
                            ) {
                                self.d2d_context.DrawTextLayout(
                                    D2D_POINT_2F {
                                        x: ctrl.rect.x + 10.0,
                                        y: ctrl.rect.y + 21.0,
                                    },
                                    &measured,
                                    &sub_b,
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP
                                        | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                                );
                            }
                        }
                    }
                    ControlVisual::AcpPermissionCard {
                        scope,
                        ref tool_name,
                        ref description,
                    } => {
                        let (fill_c, brd_c, badge_txt, badge_fg) = match scope {
                            openscreen_acp::PermissionScope::OpenScreenMcpRead => (
                                tokens.accent_soft,
                                tokens.accent_border,
                                "OpenScreen MCP",
                                tokens.brand,
                            ),
                            openscreen_acp::PermissionScope::OpenScreenMcpMutation => (
                                tokens.accent_soft,
                                tokens.brand.with_alpha(0.55),
                                "OpenScreen MCP Edit",
                                tokens.brand,
                            ),
                            openscreen_acp::PermissionScope::OpenScreenPaidMedia => (
                                tokens.warn_soft,
                                tokens.warn.with_alpha(0.72),
                                "⚠ Paid fal.ai Media",
                                tokens.warn,
                            ),
                            openscreen_acp::PermissionScope::ExternalLocalAction => (
                                tokens.danger_soft,
                                tokens.danger.with_alpha(0.72),
                                "⚠ External Local Action",
                                tokens.danger,
                            ),
                        };
                        let fb = self.make_brush(fill_c)?;
                        let bb = self.make_brush(brd_c)?;
                        self.fill_round(ctrl.rect, 10.0, &fb);
                        self.stroke_round(ctrl.rect, 10.0, &bb, 1.4);
                        self.draw_text(
                            badge_txt,
                            RectF {
                                x: ctrl.rect.x + 10.0,
                                y: ctrl.rect.y + 6.0,
                                width: (ctrl.rect.width - 48.0).max(60.0),
                                height: 15.0,
                            },
                            10.5,
                            DWRITE_FONT_WEIGHT_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            badge_fg,
                            &state.locale,
                        )?;
                        if !ctrl.value_label.is_empty() {
                            self.draw_text(
                                &ctrl.value_label,
                                RectF {
                                    x: ctrl.rect.x + ctrl.rect.width - 38.0,
                                    y: ctrl.rect.y + 6.0,
                                    width: 28.0,
                                    height: 15.0,
                                },
                                10.0,
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                FontFamilyKind::UiTabular,
                                TextAlignKind::Trailing,
                                tokens.muted,
                                &state.locale,
                            )?;
                        }
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 10.0,
                                y: ctrl.rect.y + 22.0,
                                width: (ctrl.rect.width - 20.0).max(40.0),
                                height: 17.0,
                            },
                            11.8,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.fg_emphasis,
                            &state.locale,
                        )?;
                        let detail = if description.trim().is_empty() {
                            tool_name.as_str()
                        } else {
                            description.as_str()
                        };
                        self.draw_text(
                            detail,
                            RectF {
                                x: ctrl.rect.x + 10.0,
                                y: ctrl.rect.y + 39.0,
                                width: (ctrl.rect.width - 20.0).max(40.0),
                                height: 16.0,
                            },
                            10.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Mono,
                            TextAlignKind::Natural,
                            tokens.muted,
                            &state.locale,
                        )?;
                    }
                    ControlVisual::AcpToolCard {
                        status,
                        scope,
                        ref summary,
                    } => {
                        let (dot_c, brd_c) = match status {
                            crate::acp_ui::AcpToolCallStatus::Running => (
                                tokens.ai_violet,
                                tokens.ai_violet.with_alpha(0.45),
                            ),
                            crate::acp_ui::AcpToolCallStatus::Done => (
                                tokens.brand,
                                tokens.border,
                            ),
                            crate::acp_ui::AcpToolCallStatus::Failed => (
                                tokens.danger,
                                tokens.danger.with_alpha(0.55),
                            ),
                        };
                        let db = self.make_brush(dot_c)?;
                        let bb = self.make_brush(brd_c)?;
                        self.fill_round(ctrl.rect, 7.0, &s2_b);
                        self.stroke_round(ctrl.rect, 7.0, &bb, 1.0);
                        self.d2d_context.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F {
                                    x: ctrl.rect.x + 11.0,
                                    y: ctrl.rect.y + 13.0,
                                },
                                radiusX: 3.2,
                                radiusY: 3.2,
                            },
                            &db,
                        );
                        let scope_tag = match scope {
                            openscreen_acp::PermissionScope::OpenScreenPaidMedia => "fal.ai",
                            openscreen_acp::PermissionScope::ExternalLocalAction => "External",
                            _ => "MCP",
                        };
                        let status_badge = format!("{scope_tag} · {}", ctrl.value_label);
                        let bw = (self.measure_text_width(
                            &status_badge,
                            9.8,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::UiTabular,
                            &state.locale,
                        ) + 12.0)
                            .clamp(48.0, (ctrl.rect.width * 0.45).max(52.0));
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 20.0,
                                y: ctrl.rect.y + 4.0,
                                width: (ctrl.rect.width - bw - 26.0).max(40.0),
                                height: 18.0,
                            },
                            11.0,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.fg,
                            &state.locale,
                        )?;
                        self.draw_text(
                            &status_badge,
                            RectF {
                                x: ctrl.rect.x + ctrl.rect.width - bw - 6.0,
                                y: ctrl.rect.y + 4.0,
                                width: bw,
                                height: 18.0,
                            },
                            9.8,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::UiTabular,
                            TextAlignKind::Trailing,
                            dot_c,
                            &state.locale,
                        )?;
                        if !summary.is_empty() && ctrl.rect.height >= 36.0 {
                            self.draw_text(
                                summary,
                                RectF {
                                    x: ctrl.rect.x + 10.0,
                                    y: ctrl.rect.y + 22.0,
                                    width: (ctrl.rect.width - 20.0).max(40.0),
                                    height: 16.0,
                                },
                                10.2,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Mono,
                                TextAlignKind::Natural,
                                tokens.muted,
                                &state.locale,
                            )?;
                        }
                    }
                    ControlVisual::AcpPlanStrip { ref entries } => {
                        self.fill_round(ctrl.rect, 8.0, &s2_b);
                        self.stroke_round(ctrl.rect, 8.0, &border_b, 1.0);
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 10.0,
                                y: ctrl.rect.y + 4.0,
                                width: (ctrl.rect.width - 40.0).max(40.0),
                                height: 16.0,
                            },
                            10.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.muted,
                            &state.locale,
                        )?;
                        for (ei, (st, content)) in entries.iter().enumerate() {
                            let lower = st.to_ascii_lowercase();
                            let (glyph, col) = if lower == "completed" || lower == "done" {
                                ("✓", tokens.brand)
                            } else if lower == "in_progress" || lower == "running" {
                                ("●", tokens.ai_violet)
                            } else {
                                ("○", tokens.muted)
                            };
                            let ry = ctrl.rect.y + 21.0 + (ei as f32) * 16.0;
                            self.draw_text(
                                &format!("{glyph}  {content}"),
                                RectF {
                                    x: ctrl.rect.x + 10.0,
                                    y: ry,
                                    width: (ctrl.rect.width - 20.0).max(40.0),
                                    height: 15.0,
                                },
                                10.5,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                col,
                                &state.locale,
                            )?;
                        }
                    }
                    ControlVisual::ReferenceVideoFrame => {
                        let mut drew_img = false;
                        if ctrl.active {
                            let mut cache = self.bitmap_cache.borrow_mut();
                            if let Some(bmp) = cache.get_cached_bitmap("__live_cam__").cloned() {
                                cache.draw_fitted_frame(
                                    &self.d2d_context,
                                    &bmp,
                                    ctrl.rect,
                                    12.0,
                                    0,
                                    true,
                                    true,
                                );
                                drew_img = true;
                            }
                        } else if !ctrl.label.trim().is_empty() {
                            let mut cache = self.bitmap_cache.borrow_mut();
                            if let Some(bmp) = cache
                                .get_file_bitmap(
                                    &self.d2d_context,
                                    std::path::Path::new(&ctrl.label),
                                )
                                .cloned()
                            {
                                cache.draw_rounded_cover(&self.d2d_context, &bmp, ctrl.rect, 12.0);
                                drew_img = true;
                            }
                        }
                        if !drew_img {
                            self.fill_round(ctrl.rect, 12.0, &s2_b);
                            let cx = ctrl.rect.x + ctrl.rect.width * 0.5;
                            let cy = ctrl.rect.y + ctrl.rect.height * 0.44;
                            self.draw_vec_icon(
                                VectorIcon::Camera,
                                cx,
                                cy,
                                28.0,
                                if ctrl.active { tokens.danger } else { tokens.muted },
                            );
                            let ph = match (ctrl.active, state.locale.starts_with("fr")) {
                                (true, true) => "Démarrage…",
                                (true, false) => "Starting…",
                                (false, true) => "Aucune vidéo",
                                (false, false) => "No video",
                            };
                            self.draw_text(
                                ph,
                                RectF {
                                    x: ctrl.rect.x + 8.0,
                                    y: ctrl.rect.y + ctrl.rect.height * 0.62,
                                    width: ctrl.rect.width - 16.0,
                                    height: 20.0,
                                },
                                11.5,
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                FontFamilyKind::Ui,
                                TextAlignKind::Center,
                                tokens.muted,
                                &state.locale,
                            )?;
                        }
                        if ctrl.active {
                            let rec_brd = self.make_brush(tokens.danger)?;
                            self.stroke_round(ctrl.rect, 12.0, &rec_brd, 2.0);
                            if !ctrl.value_label.is_empty() {
                                let badge_r = RectF {
                                    x: ctrl.rect.x + 8.0,
                                    y: ctrl.rect.y + 8.0,
                                    width: 96.0,
                                    height: 20.0,
                                };
                                let badge_bg = self.make_brush(RgbaColor::from_hex(0x14141c, 0.82))?;
                                self.fill_round(badge_r, 6.0, &badge_bg);
                                self.draw_text(
                                    &ctrl.value_label,
                                    badge_r,
                                    10.5,
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    FontFamilyKind::Ui,
                                    TextAlignKind::Center,
                                    tokens.danger,
                                    &state.locale,
                                )?;
                            }
                            // Progress bar + live mic level along bottom of studio frame
                            let bar_r = RectF {
                                x: ctrl.rect.x + 10.0,
                                y: ctrl.rect.y + ctrl.rect.height - 14.0,
                                width: ctrl.rect.width - 20.0,
                                height: 5.0,
                            };
                            let trk_b = self.make_brush(RgbaColor::from_hex(0x000000, 0.45))?;
                            self.fill_round(bar_r, 2.5, &trk_b);
                            let fill_w = (bar_r.width * ctrl.slider_frac.clamp(0.0, 1.0)).max(4.0);
                            self.fill_round(
                                RectF { width: fill_w, ..bar_r },
                                2.5,
                                &rec_brd,
                            );
                        } else if drew_img && !ctrl.value_label.is_empty() {
                            // Unmistakable Ready state: crisp emerald frame + bottom-right check badge
                            let ok_brd = self.make_brush(tokens.brand)?;
                            self.stroke_round(ctrl.rect, 12.0, &ok_brd, 1.8);
                            let badge_r = RectF {
                                x: ctrl.rect.x + ctrl.rect.width - 30.0,
                                y: ctrl.rect.y + ctrl.rect.height - 30.0,
                                width: 22.0,
                                height: 22.0,
                            };
                            let ring_b = self.make_brush(RgbaColor::from_hex(0x0b0d14, 0.90))?;
                            self.fill_round(
                                RectF {
                                    x: badge_r.x - 1.5,
                                    y: badge_r.y - 1.5,
                                    width: badge_r.width + 3.0,
                                    height: badge_r.height + 3.0,
                                },
                                12.5,
                                &ring_b,
                            );
                            self.fill_round(badge_r, 11.0, &ok_brd);
                            self.draw_text(
                                &ctrl.value_label,
                                badge_r,
                                12.0,
                                DWRITE_FONT_WEIGHT_BOLD,
                                FontFamilyKind::Ui,
                                TextAlignKind::Center,
                                RgbaColor::from_hex(0x052e16, 1.0),
                                &state.locale,
                            )?;
                        } else {
                            self.stroke_round(ctrl.rect, 12.0, &border_b, 1.0);
                        }
                    }
                    ControlVisual::AvatarGenProgress {
                        step_index,
                        total_steps,
                        from_script,
                    } => {
                        let r = ctrl.rect;
                        let is_fr = state.locale.to_ascii_lowercase().starts_with("fr");
                        let elapsed = state
                            .layout_avatar_started
                            .map(|t| t.elapsed().as_secs_f32())
                            .unwrap_or(ctrl.slider_frac);
                        let mins = (elapsed as u32) / 60;
                        let secs = (elapsed as u32) % 60;
                        let timer_txt = if state.layout_avatar_started.is_some() {
                            format!("{mins}:{secs:02}")
                        } else if !ctrl.value_label.is_empty() {
                            ctrl.value_label.clone()
                        } else {
                            format!("{mins}:{secs:02}")
                        };

                        // Elevated studio card with emerald accent stroke
                        self.fill_round(r, 10.0, &s2_b);
                        let accent_brd = self.make_brush(tokens.brand.with_alpha(0.45))?;
                        self.stroke_round(r, 10.0, &accent_brd, 1.1);

                        // Rotating 60fps emerald arc spinner (top-left)
                        let scx = r.x + 21.0;
                        let scy = r.y + 21.0;
                        let srad = 8.0_f32;
                        let track_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.11))?;
                        self.d2d_context.DrawEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: scx, y: scy },
                                radiusX: srad,
                                radiusY: srad,
                            },
                            &track_b,
                            2.0,
                            None,
                        );
                        let arc_b = self.make_brush(tokens.brand)?;
                        let base_angle = elapsed * 4.2;
                        let arc_segs = 14usize;
                        let sweep = std::f32::consts::PI * 1.18;
                        for seg in 0..arc_segs {
                            let a0 = base_angle + sweep * (seg as f32 / arc_segs as f32);
                            let a1 = base_angle + sweep * ((seg + 1) as f32 / arc_segs as f32);
                            self.d2d_context.DrawLine(
                                D2D_POINT_2F {
                                    x: scx + srad * a0.cos(),
                                    y: scy + srad * a0.sin(),
                                },
                                D2D_POINT_2F {
                                    x: scx + srad * a1.cos(),
                                    y: scy + srad * a1.sin(),
                                },
                                &arc_b,
                                2.2,
                                None,
                            );
                        }

                        // Card title + live tabular elapsed timer
                        let title_txt = if is_fr {
                            "Génération avatar"
                        } else {
                            "Generating Avatar Cam"
                        };
                        self.draw_text(
                            title_txt,
                            RectF {
                                x: r.x + 36.0,
                                y: r.y + 10.0,
                                width: (r.width - 88.0).max(60.0),
                                height: 22.0,
                            },
                            12.0,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.fg_emphasis,
                            &state.locale,
                        )?;
                        self.draw_text(
                            &timer_txt,
                            RectF {
                                x: r.x + r.width - 52.0,
                                y: r.y + 10.0,
                                width: 40.0,
                                height: 22.0,
                            },
                            11.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::UiTabular,
                            TextAlignKind::Trailing,
                            tokens.brand,
                            &state.locale,
                        )?;

                        // Live backend status detail (e.g. fal.ai queue / GPU state)
                        let detail = if ctrl.label.trim().is_empty() {
                            if is_fr { "Initialisation…" } else { "Starting pipeline…" }
                        } else {
                            ctrl.label.trim()
                        };
                        self.draw_text(
                            detail,
                            RectF {
                                x: r.x + 12.0,
                                y: r.y + 34.0,
                                width: (r.width - 24.0).max(40.0),
                                height: 18.0,
                            },
                            10.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.muted,
                            &state.locale,
                        )?;

                        // Subtle divider above step checklist
                        let div_y = r.y + 56.0;
                        self.d2d_context.DrawLine(
                            D2D_POINT_2F { x: r.x + 12.0, y: div_y },
                            D2D_POINT_2F { x: r.x + r.width - 12.0, y: div_y },
                            &border_b,
                            1.0,
                            None,
                        );

                        // Real vertical backend pipeline checklist
                        let steps_en_script: [&str; 5] = [
                            "Clone your voice",
                            "Synthesize speech",
                            "Upload portrait & speech",
                            "Render avatar on fal.ai",
                            "Download HD video",
                        ];
                        let steps_fr_script: [&str; 5] = [
                            "Clonage de votre voix",
                            "Synthèse vocale",
                            "Envoi portrait et voix",
                            "Rendu avatar sur fal.ai",
                            "Téléchargement vidéo HD",
                        ];
                        let steps_en_audio: [&str; 4] = [
                            "Extract clip audio",
                            "Upload portrait & audio",
                            "Render avatar on fal.ai",
                            "Download HD video",
                        ];
                        let steps_fr_audio: [&str; 4] = [
                            "Extraction audio du clip",
                            "Envoi portrait et audio",
                            "Rendu avatar sur fal.ai",
                            "Téléchargement vidéo HD",
                        ];
                        let labels: &[&str] = match (*from_script, is_fr) {
                            (true, true) => &steps_fr_script,
                            (true, false) => &steps_en_script,
                            (false, true) => &steps_fr_audio,
                            (false, false) => &steps_en_audio,
                        };
                        let n_steps = (*total_steps as usize).clamp(1, labels.len());
                        let cur_step = (*step_index as usize).clamp(1, n_steps);
                        let pulse = 0.18 + 0.22 * (elapsed * 3.8).sin().abs();
                        let halo_b = self.make_brush(tokens.brand.with_alpha(pulse))?;
                        let check_fg = RgbaColor::from_hex(0x052e16, 1.0);
                        let pending_ring_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.20))?;

                        for (i, &step_lbl) in labels.iter().take(n_steps).enumerate() {
                            let one_based = i + 1;
                            let row_y = r.y + 63.0 + (i as f32) * 20.0;
                            let dot_x = r.x + 19.0;
                            let dot_y = row_y + 9.0;
                            if one_based < cur_step {
                                self.d2d_context.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: D2D_POINT_2F { x: dot_x, y: dot_y },
                                        radiusX: 5.5,
                                        radiusY: 5.5,
                                    },
                                    &arc_b,
                                );
                                self.draw_text(
                                    "✓",
                                    RectF {
                                        x: dot_x - 5.5,
                                        y: dot_y - 6.0,
                                        width: 11.0,
                                        height: 12.0,
                                    },
                                    8.5,
                                    DWRITE_FONT_WEIGHT_BOLD,
                                    FontFamilyKind::Ui,
                                    TextAlignKind::Center,
                                    check_fg,
                                    &state.locale,
                                )?;
                            } else if one_based == cur_step {
                                self.d2d_context.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: D2D_POINT_2F { x: dot_x, y: dot_y },
                                        radiusX: 7.5,
                                        radiusY: 7.5,
                                    },
                                    &halo_b,
                                );
                                self.d2d_context.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: D2D_POINT_2F { x: dot_x, y: dot_y },
                                        radiusX: 4.0,
                                        radiusY: 4.0,
                                    },
                                    &arc_b,
                                );
                            } else {
                                self.d2d_context.DrawEllipse(
                                    &D2D1_ELLIPSE {
                                        point: D2D_POINT_2F { x: dot_x, y: dot_y },
                                        radiusX: 4.0,
                                        radiusY: 4.0,
                                    },
                                    &pending_ring_b,
                                    1.2,
                                    None,
                                );
                            }
                            let (txt_col, txt_w) = if one_based < cur_step {
                                (tokens.muted, DWRITE_FONT_WEIGHT_NORMAL)
                            } else if one_based == cur_step {
                                (tokens.fg_emphasis, DWRITE_FONT_WEIGHT_SEMI_BOLD)
                            } else {
                                (tokens.muted.with_alpha(0.55), DWRITE_FONT_WEIGHT_NORMAL)
                            };
                            self.draw_text(
                                step_lbl,
                                RectF {
                                    x: r.x + 32.0,
                                    y: row_y,
                                    width: (r.width - 44.0).max(40.0),
                                    height: 18.0,
                                },
                                11.0,
                                txt_w,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                txt_col,
                                &state.locale,
                            )?;
                        }

                        // Bottom stepped progress bar with live animated shimmer on active segment
                        let bar_x = r.x + 12.0;
                        let bar_y = r.y + r.height - 16.0;
                        let bar_w = (r.width - 24.0).max(40.0);
                        let seg_gap = 4.0_f32;
                        let seg_w =
                            ((bar_w - seg_gap * ((n_steps - 1) as f32)) / n_steps as f32).max(6.0);
                        let seg_bg = self.make_brush(RgbaColor::from_hex(0xffffff, 0.08))?;
                        let shimmer_b = self.make_brush(tokens.brand.with_alpha(0.85))?;
                        for i in 0..n_steps {
                            let one_based = i + 1;
                            let sx = bar_x + (i as f32) * (seg_w + seg_gap);
                            let seg_r = RectF { x: sx, y: bar_y, width: seg_w, height: 5.0 };
                            if one_based < cur_step {
                                self.fill_round(seg_r, 2.5, &arc_b);
                            } else if one_based == cur_step {
                                self.fill_round(seg_r, 2.5, &seg_bg);
                                let phase = (elapsed * 0.72).fract();
                                let hi_w = (seg_w * 0.55).max(8.0);
                                let hi_x = sx + (seg_w - hi_w) * phase;
                                self.fill_round(
                                    RectF { x: hi_x, y: bar_y, width: hi_w, height: 5.0 },
                                    2.5,
                                    &shimmer_b,
                                );
                            } else {
                                self.fill_round(seg_r, 2.5, &seg_bg);
                            }
                        }
                    }
                    _ => {
                        let is_major_hdr = ctrl.id == "dlg.set.tr.hdr"
                            || ctrl.id == "dlg.set.mcp.hdr"
                            || ctrl.id == "dlg.set.tts.hdr"
                            || ctrl.id == "dlg.set.av.hdr"
                            || (ctrl.id.starts_with("dlg.elg.") && ctrl.id.ends_with(".hdr"));
                        if is_major_hdr {
                            let badge_pw = if !ctrl.value_label.is_empty() {
                                let vw = self.measure_text_width(
                                    &ctrl.value_label,
                                    11.0,
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    FontFamilyKind::Ui,
                                    &state.locale,
                                );
                                (vw + 22.0).clamp(56.0, (ctrl.rect.width * 0.58).max(80.0))
                            } else {
                                0.0
                            };
                            let title_r = RectF {
                                x: ctrl.rect.x,
                                y: ctrl.rect.y,
                                width: if badge_pw > 0.0 {
                                    (ctrl.rect.width - badge_pw - 10.0).max(80.0)
                                } else {
                                    ctrl.rect.width
                                },
                                height: ctrl.rect.height,
                            };
                            self.draw_text(
                                &ctrl.label,
                                title_r,
                                14.5,
                                DWRITE_FONT_WEIGHT_BOLD,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                tokens.fg_emphasis,
                                &state.locale,
                            )?;
                            if badge_pw > 0.0 {
                                let pill_r = RectF {
                                    x: ctrl.rect.x + ctrl.rect.width - badge_pw,
                                    y: ctrl.rect.y + 1.0,
                                    width: badge_pw,
                                    height: 22.0,
                                };
                                self.fill_round(
                                    pill_r,
                                    11.0,
                                    if ctrl.active { &accent_soft_b } else { &s2_b },
                                );
                                self.stroke_round(
                                    pill_r,
                                    11.0,
                                    if ctrl.active { &accent_brd_b } else { &border_b },
                                    1.0,
                                );
                                self.draw_text(
                                    &ctrl.value_label,
                                    pill_r,
                                    11.0,
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    FontFamilyKind::Ui,
                                    TextAlignKind::Center,
                                    if ctrl.active { tokens.fg_emphasis } else { tokens.muted },
                                    &state.locale,
                                )?;
                            }
                        } else if matches!(ctrl.id.as_str(),
                            "dlg.set.av.readiness" | "dlg.set.tts.disclosure" | "dlg.set.tts.syncHint"
                        ) {
                            self.draw_text(
                                &ctrl.label, ctrl.rect, 11.5, DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui, TextAlignKind::Natural, tokens.muted, &state.locale,
                            )?;
                        } else if ctrl.rect.height >= 28.0 && ctrl.value_label.is_empty() {
                            let tl = self.create_styled_text_layout(
                                &ctrl.label,
                                &state.locale,
                                11.5,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                TextWrapMode::WrapTop,
                                ctrl.rect.width,
                                ctrl.rect.height,
                            )?;
                            let mb = self.make_brush(tokens.muted)?;
                            self.d2d_context.DrawTextLayout(
                                D2D_POINT_2F {
                                    x: ctrl.rect.x,
                                    y: ctrl.rect.y,
                                },
                                &tl,
                                &mb,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP
                                    | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                        } else {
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
                                    FontFamilyKind::Ui,
                                    TextAlignKind::Trailing,
                                    tokens.muted,
                                    &state.locale,
                                )?;
                            }
                        }
                    }
                },
                PanelControlKind::SegmentedTab | PanelControlKind::PillButton => {
                    let hov = is_hov(ctrl.rect);
                    let pressed = is_pressed(ctrl.rect);
                    if matches!(ctrl.visual, ControlVisual::GhostButton) {
                        if pressed {
                            self.fill_round(ctrl.rect, 8.0, &s3_b);
                        } else if hov {
                            self.fill_round(ctrl.rect, 8.0, &s2_b);
                        }
                        if ctrl.label == "×" {
                            self.draw_vec_icon(
                                VectorIcon::Close,
                                ctrl.rect.x + ctrl.rect.width * 0.5,
                                ctrl.rect.y + ctrl.rect.height * 0.5,
                                14.5,
                                if hov || pressed { tokens.fg_emphasis } else { tokens.muted },
                            );
                        } else {
                            self.draw_text(
                                &ctrl.label,
                                ctrl.rect,
                                12.5,
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                FontFamilyKind::Ui,
                                TextAlignKind::Center,
                                if hov || pressed { tokens.fg_emphasis } else { tokens.fg_2 },
                                &state.locale,
                            )?;
                        }
                        continue;
                    }
                    if let ControlVisual::GhostIconButton(icon) = ctrl.visual {
                        if ctrl.active {
                            let act_b = self.make_brush(tokens.accent_soft)?;
                            self.fill_round(ctrl.rect, 8.0, &act_b);
                            if pressed {
                                self.fill_round(ctrl.rect, 8.0, &press_wash_b);
                            }
                        } else if pressed {
                            self.fill_round(ctrl.rect, 8.0, &s3_b);
                        } else if hov {
                            self.fill_round(ctrl.rect, 8.0, &s2_b);
                        }
                        let fg_col = if ctrl.active {
                            tokens.brand
                        } else if hov {
                            tokens.fg_emphasis
                        } else {
                            tokens.muted
                        };
                        let icon_only = ctrl.label.trim().is_empty();
                        self.draw_vec_icon(
                            icon,
                            if icon_only {
                                ctrl.rect.x + ctrl.rect.width * 0.5
                            } else {
                                ctrl.rect.x + 10.0
                            },
                            ctrl.rect.y + ctrl.rect.height * 0.5,
                            13.5,
                            fg_col,
                        );
                        if !icon_only {
                            self.draw_text(
                                &ctrl.label,
                                RectF {
                                    x: ctrl.rect.x + 22.0,
                                    y: ctrl.rect.y,
                                    width: (ctrl.rect.width - 24.0).max(20.0),
                                    height: ctrl.rect.height,
                                },
                                12.5,
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                fg_col,
                                &state.locale,
                            )?;
                        }
                        continue;
                    }
                    if matches!(ctrl.visual, ControlVisual::BgSegmentedTab) {
                        if ctrl.id == "fx.bgtab.0" {
                            // Outer rounded pill bar enclosing all 3 Background mode tabs (exact v2.5.0)
                            let bar = RectF {
                                x: ctrl.rect.x - 4.0,
                                y: ctrl.rect.y - 4.0,
                                width: ctrl.rect.width * 3.0 + 8.0,
                                height: ctrl.rect.height + 8.0,
                            };
                            self.fill_round(bar, 10.0, &s2_b);
                        }
                        if ctrl.active {
                            let active_pill_b = self.make_brush(if tokens.mode == ThemeMode::Dark {
                                RgbaColor::from_hex(0x282e38, 1.0)
                            } else {
                                tokens.surface
                            })?;
                            self.fill_round(ctrl.rect, 7.0, &active_pill_b);
                            if pressed {
                                self.fill_round(ctrl.rect, 7.0, &press_wash_b);
                            }
                        } else if pressed {
                            self.fill_round(ctrl.rect, 7.0, &s3_b);
                            self.fill_round(ctrl.rect, 7.0, &press_wash_b);
                        } else if hov {
                            self.fill_round(ctrl.rect, 7.0, &s3_b);
                        }
                        self.draw_text(
                            &ctrl.label,
                            ctrl.rect,
                            12.0,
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
                        continue;
                    }
                    if matches!(ctrl.visual, ControlVisual::ResetIconButton) {
                        if pressed {
                            self.fill_round(ctrl.rect, 6.0, &s3_b);
                        } else if hov {
                            self.fill_round(ctrl.rect, 6.0, &s2_b);
                        }
                        self.draw_vec_icon(
                            VectorIcon::RotateCcw,
                            ctrl.rect.x + ctrl.rect.width * 0.5,
                            ctrl.rect.y + ctrl.rect.height * 0.5,
                            13.0,
                            if hov { tokens.fg } else { tokens.muted },
                        );
                        continue;
                    }
                    if let ControlVisual::PresetMenuRow {
                        is_builtin: _,
                        is_default,
                    } = ctrl.visual
                    {
                        if pressed {
                            self.fill_round(ctrl.rect, 7.0, &s3_b);
                        } else if hov {
                            self.fill_round(ctrl.rect, 7.0, &s2_b);
                        }
                        let right_w = if ctrl.value_label.is_empty() {
                            0.0
                        } else {
                            let measured = self.measure_text_width(
                                &ctrl.value_label,
                                11.0,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                &state.locale,
                            );
                            (measured + 10.0).clamp(62.0, (ctrl.rect.width - 56.0).max(62.0))
                        };
                        let disp_lbl = if is_default {
                            format!("{} ★", ctrl.label)
                        } else {
                            ctrl.label.clone()
                        };
                        let left_pad = if ctrl.id.starts_with("autoEnhance.")
                            || ctrl.id.starts_with("addAudio.")
                        {
                            30.0
                        } else {
                            8.0
                        };
                        self.draw_text(
                            &disp_lbl,
                            RectF {
                                x: ctrl.rect.x + left_pad,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - left_pad - 6.0 - right_w).max(32.0),
                                height: ctrl.rect.height,
                            },
                            12.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.fg,
                            &state.locale,
                        )?;
                        if !ctrl.value_label.is_empty() {
                            self.draw_text(
                                &ctrl.value_label,
                                RectF {
                                    x: ctrl.rect.x + ctrl.rect.width - right_w - 6.0,
                                    y: ctrl.rect.y,
                                    width: right_w,
                                    height: ctrl.rect.height,
                                },
                                11.0,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Trailing,
                                tokens.muted,
                                &state.locale,
                            )?;
                        }
                        continue;
                    }
                    if let ControlVisual::ExportFormatCard(icon) = ctrl.visual {
                        self.fill_round(
                            ctrl.rect,
                            10.0,
                            if ctrl.active {
                                &accent_soft_b
                            } else if hov {
                                &s3_b
                            } else {
                                &s2_b
                            },
                        );
                        if pressed {
                            self.fill_round(ctrl.rect, 10.0, &press_wash_b);
                        }
                        if ctrl.active {
                            self.stroke_round_crisp(ctrl.rect, 10.0, &brand_b);
                        } else {
                            self.stroke_round(ctrl.rect, 10.0, &border_b, 1.0);
                        }
                        let lbl_w = self.measure_text_width(
                            &ctrl.label,
                            13.0,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            &state.locale,
                        );
                        let sx = ctrl.rect.x + (ctrl.rect.width - (lbl_w + 22.0)) * 0.5;
                        let col = if ctrl.active { tokens.fg_emphasis } else { tokens.fg_2 };
                        self.draw_vec_icon(
                            icon,
                            sx + 7.0,
                            ctrl.rect.y + ctrl.rect.height * 0.5,
                            15.0,
                            col,
                        );
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: sx + 20.0,
                                y: ctrl.rect.y,
                                width: lbl_w + 8.0,
                                height: ctrl.rect.height,
                            },
                            13.0,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            if ctrl.active { tokens.fg_emphasis } else { tokens.fg_2 },
                            &state.locale,
                        )?;
                        continue;
                    }
                    if matches!(ctrl.visual, ControlVisual::ExportQualityCard) {
                        self.fill_round(
                            ctrl.rect,
                            10.0,
                            if ctrl.active {
                                &accent_soft_b
                            } else if hov {
                                &s3_b
                            } else {
                                &s2_b
                            },
                        );
                        if pressed {
                            self.fill_round(ctrl.rect, 10.0, &press_wash_b);
                        }
                        if ctrl.active {
                            self.stroke_round(ctrl.rect, 10.0, &brand_b, 1.8);
                        } else {
                            self.stroke_round(ctrl.rect, 10.0, &border_b, 1.0);
                        }
                        let title_top = ctrl.rect.y + ((ctrl.rect.height - 40.0) * 0.5).max(6.0);
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 8.0,
                                y: title_top,
                                width: ctrl.rect.width - 16.0,
                                height: 20.0,
                            },
                            13.0,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            if ctrl.active { tokens.fg_emphasis } else { tokens.fg },
                            &state.locale,
                        )?;
                        self.draw_text(
                            &ctrl.value_label,
                            RectF {
                                x: ctrl.rect.x + 8.0,
                                y: title_top + 22.0,
                                width: ctrl.rect.width - 16.0,
                                height: 18.0,
                            },
                            11.0,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::UiTabular,
                            TextAlignKind::Center,
                            tokens.muted,
                            &state.locale,
                        )?;
                        continue;
                    }
                    if let ControlVisual::AcpHarnessCard {
                        ref tagline,
                        badge_kind,
                        ref badge_label,
                        selected,
                        connected,
                    } = ctrl.visual
                    {
                        self.fill_round(
                            ctrl.rect,
                            10.0,
                            if hov { &s3_b } else { &s2_b },
                        );
                        if pressed {
                            self.fill_round(ctrl.rect, 10.0, &press_wash_b);
                        }
                        self.stroke_round(
                            ctrl.rect,
                            10.0,
                            if selected || connected {
                                &accent_brd_b
                            } else if hov {
                                &border_hi_b
                            } else {
                                &border_b
                            },
                            if selected || connected { 1.6 } else { 1.0 },
                        );
                        let (badge_fill, badge_brd, badge_fg) = match badge_kind {
                            crate::acp_ui::AcpBadgeKind::Ready => (
                                tokens.accent_soft,
                                tokens.accent_border,
                                tokens.brand,
                            ),
                            crate::acp_ui::AcpBadgeKind::MissingAdapter
                            | crate::acp_ui::AcpBadgeKind::SandboxBlocked => (
                                tokens.warn_soft,
                                tokens.warn.with_alpha(0.60),
                                tokens.warn,
                            ),
                            crate::acp_ui::AcpBadgeKind::NotInstalled => (
                                tokens.surface_1,
                                tokens.border,
                                tokens.muted,
                            ),
                        };
                        let bf_b = self.make_brush(badge_fill)?;
                        let bb_b = self.make_brush(badge_brd)?;
                        let measured_bw = self.measure_text_width(
                            badge_label,
                            10.0,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            &state.locale,
                        );
                        let badge_w =
                            (measured_bw + 18.0).clamp(64.0, (ctrl.rect.width * 0.46).max(68.0));
                        let rtl = is_rtl_locale(&state.locale);
                        let compact_card = ctrl.rect.height <= 56.0;
                        let title_y = if compact_card { 6.0 } else { 9.0 };
                        let sub_y = if compact_card { 29.0 } else { 35.0 };
                        let badge_h = 20.0;
                        let title_w = (ctrl.rect.width - badge_w - 30.0).max(40.0);
                        let (title_r, badge_r) = if rtl {
                            (
                                RectF {
                                    x: ctrl.rect.x + badge_w + 18.0,
                                    y: ctrl.rect.y + title_y,
                                    width: title_w,
                                    height: badge_h,
                                },
                                RectF {
                                    x: ctrl.rect.x + 10.0,
                                    y: ctrl.rect.y + title_y,
                                    width: badge_w,
                                    height: badge_h,
                                },
                            )
                        } else {
                            (
                                RectF {
                                    x: ctrl.rect.x + 12.0,
                                    y: ctrl.rect.y + title_y,
                                    width: title_w,
                                    height: badge_h,
                                },
                                RectF {
                                    x: ctrl.rect.x + ctrl.rect.width - badge_w - 10.0,
                                    y: ctrl.rect.y + title_y,
                                    width: badge_w,
                                    height: badge_h,
                                },
                            )
                        };
                        self.draw_text_ellipsized(
                            &ctrl.label,
                            title_r,
                            if compact_card { 12.5 } else { 13.5 },
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.fg_emphasis,
                            &state.locale,
                        )?;
                        // Full-width tagline below title+badge row so English/LTR taglines
                        // never left-clip in RTL locales (`I18N-RTL-FA`).
                        let has_rtl_script = tagline
                            .chars()
                            .any(|c| ('\u{0590}'..='\u{08FF}').contains(&c));
                        let (sub_locale, sub_align) = if rtl && !has_rtl_script {
                            ("en", TextAlignKind::Trailing)
                        } else {
                            (state.locale.as_str(), TextAlignKind::Natural)
                        };
                        self.draw_text_ellipsized(
                            tagline,
                            RectF {
                                x: ctrl.rect.x + 12.0,
                                y: ctrl.rect.y + sub_y,
                                width: (ctrl.rect.width - 24.0).max(40.0),
                                height: (ctrl.rect.height - sub_y - 4.0).max(17.0),
                            },
                            if compact_card { 10.5 } else { 11.0 },
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            sub_align,
                            tokens.muted,
                            sub_locale,
                        )?;
                        self.fill_round(badge_r, 10.0, &bf_b);
                        self.stroke_round(badge_r, 10.0, &bb_b, 1.0);
                        self.draw_text(
                            badge_label,
                            badge_r,
                            10.0,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            badge_fg,
                            &state.locale,
                        )?;
                        continue;
                    }
                    if let ControlVisual::AcpThoughtToggle { expanded } = ctrl.visual {
                        let th_fill = self.make_brush(if hov {
                            tokens.ai_violet.with_alpha(0.16)
                        } else {
                            tokens.ai_violet.with_alpha(0.10)
                        })?;
                        self.fill_round(ctrl.rect, 6.0, &th_fill);
                        let glyph = if expanded { "▾" } else { "▸" };
                        self.draw_text(
                            &format!("{glyph}  {}", ctrl.label),
                            RectF {
                                x: ctrl.rect.x + 8.0,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - 16.0).max(40.0),
                                height: ctrl.rect.height,
                            },
                            11.0,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.ai_violet,
                            &state.locale,
                        )?;
                        continue;
                    }
                    if let ControlVisual::Zoom3dCard(key) = ctrl.visual {
                        self.fill_round(
                            ctrl.rect,
                            9.0,
                            if ctrl.active {
                                &accent_soft_b
                            } else if hov {
                                &s3_b
                            } else {
                                &s2_b
                            },
                        );
                        if ctrl.active {
                            self.stroke_round_crisp(ctrl.rect, 9.0, &brand_b);
                        } else {
                            self.stroke_round(ctrl.rect, 9.0, &border_b, 1.0);
                        }
                        let col = if ctrl.active { tokens.fg_emphasis } else { tokens.fg_2 };
                        let st_b = self.make_brush(col)?;
                        let cx = ctrl.rect.x + ctrl.rect.width * 0.5;
                        let cy = ctrl.rect.y + ctrl.rect.height * 0.5;
                        match key {
                            "orbit" => {
                                self.d2d_context.DrawEllipse(
                                    &D2D1_ELLIPSE {
                                        point: D2D_POINT_2F { x: cx, y: cy + 3.0 },
                                        radiusX: 14.0,
                                        radiusY: 7.0,
                                    },
                                    &st_b,
                                    1.1,
                                    self.dashed_stroke_style.as_ref(),
                                );
                                self.stroke_round(
                                    RectF { x: cx - 8.5, y: cy - 7.0, width: 17.0, height: 11.0 },
                                    2.0,
                                    &st_b,
                                    1.4,
                                );
                            }
                            "left" | "right" => {
                                let flip = key == "right";
                                let (lh, rh) = if flip { (7.0_f32, 11.0_f32) } else { (11.0_f32, 7.0_f32) };
                                let x0 = cx - 11.0;
                                let x1 = cx + 11.0;
                                self.d2d_context.DrawLine(
                                    D2D_POINT_2F { x: x0, y: cy - lh },
                                    D2D_POINT_2F { x: x1, y: cy - rh },
                                    &st_b,
                                    1.4,
                                    None,
                                );
                                self.d2d_context.DrawLine(
                                    D2D_POINT_2F { x: x1, y: cy - rh },
                                    D2D_POINT_2F { x: x1, y: cy + rh },
                                    &st_b,
                                    1.4,
                                    None,
                                );
                                self.d2d_context.DrawLine(
                                    D2D_POINT_2F { x: x1, y: cy + rh },
                                    D2D_POINT_2F { x: x0, y: cy + lh },
                                    &st_b,
                                    1.4,
                                    None,
                                );
                                self.d2d_context.DrawLine(
                                    D2D_POINT_2F { x: x0, y: cy + lh },
                                    D2D_POINT_2F { x: x0, y: cy - lh },
                                    &st_b,
                                    1.4,
                                    None,
                                );
                            }
                            _ => {
                                self.stroke_round(
                                    RectF { x: cx - 12.0, y: cy - 8.0, width: 24.0, height: 16.0 },
                                    2.5,
                                    &st_b,
                                    1.4,
                                );
                            }
                        }
                        continue;
                    }
                    if let ControlVisual::DisclosureRow { expanded } = ctrl.visual {
                        if hov {
                            self.fill_round(ctrl.rect, 7.0, &s2_b);
                        }
                        self.draw_vec_icon(
                            if expanded {
                                VectorIcon::ChevronDown
                            } else {
                                VectorIcon::ChevronRight
                            },
                            ctrl.rect.x + 8.0,
                            ctrl.rect.y + ctrl.rect.height * 0.5,
                            12.0,
                            tokens.muted,
                        );
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 20.0,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - 24.0).max(20.0),
                                height: ctrl.rect.height,
                            },
                            12.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.fg_2,
                            &state.locale,
                        )?;
                        continue;
                    }
                    if let ControlVisual::InlineActionBadge(icon) = ctrl.visual {
                        let fill = if hov { &s3_b } else { &s2_b };
                        self.fill_round(ctrl.rect, 8.0, fill);
                        self.stroke_round(ctrl.rect, 8.0, &border_b, 1.0);
                        let lbl_w = self.measure_text_width(
                            &ctrl.label,
                            12.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Ui,
                            &state.locale,
                        );
                        let tot_w = 18.0 + lbl_w;
                        let start_x =
                            ctrl.rect.x + ((ctrl.rect.width - tot_w) * 0.5).max(8.0);
                        let fg_col = if hov { tokens.fg } else { tokens.muted };
                        self.draw_vec_icon(
                            icon,
                            start_x + 7.0,
                            ctrl.rect.y + ctrl.rect.height * 0.5,
                            13.5,
                            fg_col,
                        );
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: start_x + 18.0,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - 26.0).max(20.0),
                                height: ctrl.rect.height,
                            },
                            12.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            fg_col,
                            &state.locale,
                        )?;
                        continue;
                    }
                    if ctrl.value_label == "▾" {
                        self.fill_round(ctrl.rect, 8.0, if hov { &s2_b } else { &s1_b });
                        self.stroke_round(ctrl.rect, 8.0, &border_hi_b, 1.0);
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 12.0,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - 34.0).max(20.0),
                                height: ctrl.rect.height,
                            },
                            12.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.fg,
                            &state.locale,
                        )?;
                        self.draw_vec_icon(
                            VectorIcon::ChevronDown,
                            ctrl.rect.x + ctrl.rect.width - 14.0,
                            ctrl.rect.y + ctrl.rect.height * 0.5,
                            13.0,
                            tokens.muted,
                        );
                        continue;
                    }
                    if let ControlVisual::RecRowPicker { icon } = ctrl.visual {
                        let cy = ctrl.rect.y + ctrl.rect.height * 0.5;
                        self.draw_vec_icon(
                            icon,
                            ctrl.rect.x + 9.0,
                            cy,
                            16.5,
                            tokens.muted,
                        );
                        let is_src = ctrl.id == "rec.source.row";
                        let value_width = self.measure_text_width(
                            &ctrl.value_label,12.0,DWRITE_FONT_WEIGHT_MEDIUM,FontFamilyKind::Ui,&state.locale
                        );
                        let btn_w = (value_width+35.).clamp(if is_src { 104. } else { 82. },(ctrl.rect.width*0.68).max(104.));
                        let btn_r = RectF {
                            x: ctrl.rect.x + ctrl.rect.width - btn_w,
                            y: cy - 16.0,
                            width: btn_w,
                            height: 32.0,
                        };
                        self.draw_text_wrapped_center(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 28.0,
                                y: ctrl.rect.y,
                                width: (btn_r.x - (ctrl.rect.x + 34.0)).max(44.0),
                                height: ctrl.rect.height,
                            },
                            13.0,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            tokens.fg_emphasis,
                            &state.locale,
                        )?;
                        let pill_fill = if hov { &s3_b } else { &s2_b };
                        self.fill_round(btn_r, 8.0, pill_fill);
                        self.stroke_round(
                            btn_r,
                            8.0,
                            if ctrl.active && is_src {
                                &accent_brd_b
                            } else {
                                &border_b
                            },
                            1.0,
                        );
                        self.draw_text_ellipsized(
                            &ctrl.value_label,
                            RectF {
                                x: btn_r.x + 11.0,
                                y: btn_r.y,
                                width: (btn_r.width - 30.0).max(20.0),
                                height: btn_r.height,
                            },
                            12.0,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            if ctrl.active && is_src {
                                tokens.fg_emphasis
                            } else {
                                tokens.fg
                            },
                            &state.locale,
                        )?;
                        self.draw_vec_icon(
                            VectorIcon::ChevronDown,
                            btn_r.x + btn_r.width - 13.0,
                            cy,
                            12.5,
                            tokens.muted,
                        );
                        if is_src {
                            let sep_y = ctrl.rect.y + ctrl.rect.height - 0.5;
                            self.d2d_context.DrawLine(
                                D2D_POINT_2F { x: ctrl.rect.x, y: sep_y },
                                D2D_POINT_2F { x: ctrl.rect.x + ctrl.rect.width, y: sep_y },
                                &border_soft_b,
                                1.0,
                                None,
                            );
                        }
                        continue;
                    }
                    if let ControlVisual::SourceThumbCard {
                        is_window,
                        ref resolution,
                    } = ctrl.visual
                    {
                        self.fill_round(
                            ctrl.rect,
                            11.0,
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
                            11.0,
                            if ctrl.active {
                                &brand_b
                            } else if hov {
                                &border_hi_b
                            } else {
                                &border_b
                            },
                            if ctrl.active { 2.0 } else { 1.0 },
                        );
                        let thumb_r = RectF {
                            x: ctrl.rect.x + 8.0,
                            y: ctrl.rect.y + 8.0,
                            width: (ctrl.rect.width - 16.0).max(40.0),
                            height: (ctrl.rect.height - 46.0).max(48.0),
                        };
                        let src_id_opt = ctrl.id.strip_prefix("src.item.");
                        let mut drew_live_thumb = false;
                        if let Some(src_id) = src_id_opt {
                            let tkey = format!("__src_thumb__:{src_id}");
                            let mut cache = self.bitmap_cache.borrow_mut();
                            if let Some(bmp) = cache.get_cached_bitmap(&tkey).cloned() {
                                cache.draw_rounded_cover(&self.d2d_context, &bmp, thumb_r, 7.0);
                                drew_live_thumb = true;
                            }
                        }
                        if !drew_live_thumb {
                            if let Some(lg) = self.make_linear_gradient_brush(
                                D2D_POINT_2F { x: thumb_r.x, y: thumb_r.y },
                                D2D_POINT_2F {
                                    x: thumb_r.x,
                                    y: thumb_r.y + thumb_r.height,
                                },
                                RgbaColor::from_hex(if is_window { 0x1b2333 } else { 0x16212e }, 1.0),
                                RgbaColor::from_hex(0x0c0f15, 1.0),
                            ) {
                                self.d2d_context.FillRoundedRectangle(
                                    &D2D1_ROUNDED_RECT {
                                        rect: d2d_rect(thumb_r),
                                        radiusX: 7.0,
                                        radiusY: 7.0,
                                    },
                                    &lg,
                                );
                            }
                            if is_window {
                                let hdr_b = self.make_brush(RgbaColor::from_hex(0x232d40, 0.9))?;
                                self.fill_round(
                                    RectF {
                                        x: thumb_r.x + 14.0,
                                        y: thumb_r.y + 12.0,
                                        width: (thumb_r.width - 28.0).max(20.0),
                                        height: (thumb_r.height - 24.0).max(20.0),
                                    },
                                    5.0,
                                    &hdr_b,
                                );
                            }
                            self.draw_vec_icon(
                                if is_window {
                                    VectorIcon::AppWindow
                                } else {
                                    VectorIcon::Monitor
                                },
                                thumb_r.x + thumb_r.width * 0.5,
                                thumb_r.y + thumb_r.height * 0.48,
                                28.0,
                                if ctrl.active { tokens.brand } else { tokens.muted },
                            );
                        }
                        self.stroke_round(thumb_r, 7.0, &border_soft_b, 1.0);
                        // Resolution chip bottom-right inside thumbnail
                        let chip_r = RectF {
                            x: thumb_r.x + thumb_r.width - 78.0,
                            y: thumb_r.y + thumb_r.height - 22.0,
                            width: 72.0,
                            height: 17.0,
                        };
                        let chip_bg = self.make_brush(RgbaColor::from_hex(0x05070b, 0.72))?;
                        self.fill_round(chip_r, 5.0, &chip_bg);
                        self.draw_text(
                            resolution,
                            chip_r,
                            9.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Mono,
                            TextAlignKind::Center,
                            tokens.fg_2,
                            &state.locale,
                        )?;
                        if ctrl.active {
                            let ck_cx = thumb_r.x + thumb_r.width - 14.0;
                            let ck_cy = thumb_r.y + 14.0;
                            self.d2d_context.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: D2D_POINT_2F { x: ck_cx, y: ck_cy },
                                    radiusX: 9.0,
                                    radiusY: 9.0,
                                },
                                &brand_b,
                            );
                            self.draw_vec_icon(
                                VectorIcon::Check,
                                ck_cx,
                                ck_cy,
                                11.0,
                                tokens.accent_on,
                            );
                        }
                        let mut label_x = ctrl.rect.x + 12.0;
                        if let Some(src_id) = src_id_opt {
                            let ikey = format!("__src_icon__:{src_id}");
                            let mut cache = self.bitmap_cache.borrow_mut();
                            if let Some(icon_bmp) = cache.get_cached_bitmap(&ikey).cloned() {
                                let ir = RectF {
                                    x: ctrl.rect.x + 10.0,
                                    y: ctrl.rect.y + ctrl.rect.height - 26.0,
                                    width: 16.0,
                                    height: 16.0,
                                };
                                cache.draw_fitted_frame(
                                    &self.d2d_context,
                                    &icon_bmp,
                                    ir,
                                    2.0,
                                    0,
                                    false,
                                    false,
                                );
                                label_x = ctrl.rect.x + 30.0;
                            }
                        }
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: label_x,
                                y: ctrl.rect.y + ctrl.rect.height - 32.0,
                                width: (ctrl.rect.width - (label_x - ctrl.rect.x) - 10.0).max(40.0),
                                height: 24.0,
                            },
                            12.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.fg_emphasis,
                            &state.locale,
                        )?;
                        continue;
                    }
                    let r_chip = state.design_profile().radii.timeline_region;
                    let fill = if ctrl.active {
                        &accent_soft_b
                    } else if hov || pressed {
                        &s3_b
                    } else {
                        &s2_b
                    };
                    self.fill_round(ctrl.rect, r_chip, fill);
                    if pressed {
                        self.fill_round(ctrl.rect, r_chip, &press_wash_b);
                    }
                    if ctrl.active {
                        self.stroke_round_crisp(ctrl.rect, r_chip, &brand_b);
                    } else if hov || pressed {
                        self.stroke_round(ctrl.rect, r_chip, &border_hi_b, 1.0);
                    } else {
                        self.stroke_round(ctrl.rect, r_chip, &border_b, 1.0);
                    }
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
                        // Morph shape icon corner radius live with `cam_roundness_pct` (`RightPanes.tsx:2980`, `#197`)
                        let r_icon = (state.cam_roundness_pct / 100.0).clamp(0.0, 1.0)
                            * (box_s.min(box_w) * 0.5);
                        self.stroke_round(
                            RectF { x: sx, y: sy, width: box_w, height: box_s },
                            r_icon,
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
                    } else if ctrl.value_label == "▾" {
                        self.draw_text_ellipsized(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 10.0,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - 26.0).max(20.0),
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
                        self.draw_text(
                            "▾",
                            RectF {
                                x: ctrl.rect.x + ctrl.rect.width - 18.0,
                                y: ctrl.rect.y,
                                width: 14.0,
                                height: ctrl.rect.height,
                            },
                            10.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            tokens.muted,
                            &state.locale,
                        )?;
                    } else if !ctrl.value_label.is_empty() {
                        let lbl_w = self
                            .measure_text_width(
                                &ctrl.label,
                                11.5,
                                if ctrl.active {
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                                } else {
                                    DWRITE_FONT_WEIGHT_MEDIUM
                                },
                                FontFamilyKind::Ui,
                                &state.locale,
                            )
                            .min(ctrl.rect.width * 0.52)
                            .max(32.0);
                        self.draw_text_ellipsized(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 10.0,
                                y: ctrl.rect.y,
                                width: lbl_w + 4.0,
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
                        let val_x = ctrl.rect.x + 10.0 + lbl_w + 10.0;
                        let val_w = (ctrl.rect.x + ctrl.rect.width - 10.0 - val_x).max(24.0);
                        self.draw_text_ellipsized(
                            &ctrl.value_label,
                            RectF {
                                x: val_x,
                                y: ctrl.rect.y,
                                width: val_w,
                                height: ctrl.rect.height,
                            },
                            10.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Mono,
                            TextAlignKind::Trailing,
                            badge_col,
                            &state.locale,
                        )?;
                    } else if ctrl.rect.width >= 32.0 {
                        self.draw_text_ellipsized(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 6.0,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - 12.0).max(8.0),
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
                    } else {
                        self.draw_text(
                            &ctrl.label,
                            ctrl.rect,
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
                    let radii = state.design_profile().radii;
                    let r_action = radii.timeline_region;
                    let r_compact = radii.control;
                    let hov = is_hov(ctrl.rect);
                    let pressed = is_pressed(ctrl.rect);
                    if let ControlVisual::PrimaryIconButton(icon) = ctrl.visual {
                        if ctrl.active {
                            self.fill_round(
                                ctrl.rect,
                                r_action,
                                if pressed {
                                    &brand_press_b
                                } else if hov {
                                    &brand_lo_b
                                } else {
                                    &brand_b
                                },
                            );
                        } else {
                            self.fill_round(ctrl.rect, r_action, &s2_b);
                            self.stroke_round(ctrl.rect, r_action, &border_b, 1.0);
                        }
                        let fg_col = if ctrl.active { tokens.accent_on } else { tokens.muted };
                        let lbl_w = self.measure_text_width(
                            &ctrl.label,
                            12.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            &state.locale,
                        );
                        let sx = ctrl.rect.x + ((ctrl.rect.width - (lbl_w + 20.0)) * 0.5).max(8.0);
                        self.draw_vec_icon(
                            icon,
                            sx + 6.5,
                            ctrl.rect.y + ctrl.rect.height * 0.5,
                            13.5,
                            fg_col,
                        );
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: sx + 18.0,
                                y: ctrl.rect.y,
                                width: lbl_w + 8.0,
                                height: ctrl.rect.height,
                            },
                            12.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            fg_col,
                            &state.locale,
                        )?;
                    } else if let ControlVisual::InlineActionBadge(icon) = ctrl.visual {
                        self.fill_round(
                            ctrl.rect,
                            r_compact,
                            if pressed {
                                &brand_press_b
                            } else if hov {
                                &brand_lo_b
                            } else {
                                &brand_b
                            },
                        );
                        self.draw_vec_icon(
                            icon,
                            ctrl.rect.x + ctrl.rect.width * 0.5,
                            ctrl.rect.y + ctrl.rect.height * 0.5,
                            11.0,
                            tokens.accent_on,
                        );
                    } else if matches!(ctrl.visual, ControlVisual::DangerOutline) {
                        let dsoft = self.make_brush(if pressed {
                            tokens.danger.with_alpha(0.32)
                        } else if hov {
                            tokens.danger.with_alpha(0.22)
                        } else {
                            tokens.danger_soft
                        })?;
                        let dbrd = self.make_brush(tokens.danger)?;
                        let is_compact = ctrl.id == "tr.inline.delete";
                        let rad = if is_compact { r_compact } else { r_action };
                        let icon_sz = if is_compact { 11.5 } else { 13.5 };
                        self.fill_round(ctrl.rect, rad, &dsoft);
                        self.stroke_round(ctrl.rect, rad, &dbrd, 1.0);
                        let danger_icon = match ctrl.action {
                            InspectorControlAction::CancelLayoutAvatarGen => VectorIcon::Close,
                            _ if ctrl.id == "dlg.unsaved.discard" => VectorIcon::Close,
                            _ => VectorIcon::Trash2,
                        };
                        if ctrl.label.is_empty() {
                            self.draw_vec_icon(
                                danger_icon,
                                ctrl.rect.x + ctrl.rect.width * 0.5,
                                ctrl.rect.y + ctrl.rect.height * 0.5,
                                icon_sz,
                                tokens.danger,
                            );
                        } else {
                            self.draw_vec_icon(
                                danger_icon,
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
                        }
                    } else if ctrl.id == "tr.inline.commit" && !ctrl.active {
                        self.fill_round(ctrl.rect, r_compact, &s2_b);
                        self.stroke_round(ctrl.rect, r_compact, &border_b, 1.0);
                        self.draw_text(
                            &ctrl.label,
                            ctrl.rect,
                            11.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            tokens.muted,
                            &state.locale,
                        )?;
                    } else {
                        let rad = if ctrl.id == "tr.inline.commit" { r_compact } else { r_action };
                        self.fill_round(
                            ctrl.rect,
                            rad,
                            if pressed {
                                &brand_press_b
                            } else if hov {
                                &brand_lo_b
                            } else {
                                &brand_b
                            },
                        );
                        self.draw_text(
                            &ctrl.label,
                            ctrl.rect,
                            if ctrl.id == "tr.inline.commit" { 11.5 } else { 12.5 },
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
                                if let Some(bmp) = cache
                                    .get_wallpaper_thumb(&self.d2d_context, pub_dir, *num)
                                    .cloned()
                                {
                                    cache.draw_rounded_cover(&self.d2d_context, &bmp, ctrl.rect, 5.0);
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
                                if let Some(bmp) = cache
                                    .get_file_bitmap(
                                        &self.d2d_context,
                                        std::path::Path::new(path),
                                    )
                                    .cloned()
                                {
                                    cache.draw_rounded_cover(&self.d2d_context, &bmp, ctrl.rect, 5.0);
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
                            self.fill_round(
                                ctrl.rect,
                                8.0,
                                if ctrl.active { &accent_soft_b } else { &s2_b },
                            );
                            let mut drew_sprite = false;
                            if let Some(ref pub_dir) = self.public_dir {
                                let mut cache = self.bitmap_cache.borrow_mut();
                                if let Some(bmp) = cache
                                    .get_cursor_sprite(
                                        &self.d2d_context,
                                        pub_dir,
                                        theme_id,
                                        if *theme_id == "touch" { "disk" } else { "arrow" },
                                    )
                                    .cloned()
                                {
                                    let icon_sz = (ctrl.rect.width * 0.54).clamp(20.0, 28.0);
                                    let icon_r = RectF {
                                        x: ctrl.rect.x + (ctrl.rect.width - icon_sz) * 0.5,
                                        y: ctrl.rect.y + (ctrl.rect.height - icon_sz) * 0.5,
                                        width: icon_sz,
                                        height: icon_sz,
                                    };
                                    cache.draw_fitted_frame(
                                        &self.d2d_context,
                                        &bmp,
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
                                    ctrl.rect.y + ctrl.rect.height * 0.5,
                                    20.0,
                                    tokens.fg_2,
                                );
                            }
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
                    let ty = ctrl.rect.y + 26.0;
                    let track = RectF {
                        x: ctrl.rect.x,
                        y: ty,
                        width: ctrl.rect.width,
                        height: 6.0,
                    };
                    self.fill_round(track, 3.0, &border_hi_b);
                    let inset = crate::ui_model::SLIDER_THUMB_RADIUS.min(track.width * 0.45);
                    let frac = ctrl.slider_frac.clamp(0.0, 1.0);
                    let knob_x = track.x + inset + frac * (track.width - inset * 2.0).max(0.0);
                    let fill_w = (knob_x - track.x).clamp(6.0, track.width.max(6.0));
                    self.fill_round(
                        RectF {
                            x: track.x,
                            y: track.y,
                            width: fill_w,
                            height: 6.0,
                        },
                        3.0,
                        &brand_b,
                    );
                    self.d2d_context.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: knob_x,
                                y: ty + 3.0,
                            },
                            radiusX: crate::ui_model::SLIDER_THUMB_RADIUS,
                            radiusY: crate::ui_model::SLIDER_THUMB_RADIUS,
                        },
                        &knob_b,
                    );
                }
                PanelControlKind::ToggleRow => {
                    if let ControlVisual::SettingsToggleRow {
                        ref side_label,
                        ref note,
                    } = ctrl.visual
                    {
                        // Exact v2.5.0 `21_dialog_ai_settings.png` 2-col row:
                        // left 134px column `label`, right column `40×24` iOS switch + `side_label` + optional wrapped note
                        let left_w = 136.0_f32;
                        let tl = self.create_styled_text_layout(
                            &ctrl.label,
                            &state.locale,
                            12.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            TextWrapMode::WrapTop,
                            left_w - 10.0,
                            ctrl.rect.height,
                        )?;
                        let lbl_b = self.make_brush(tokens.fg_2)?;
                        self.d2d_context.DrawTextLayout(
                            D2D_POINT_2F { x: ctrl.rect.x, y: ctrl.rect.y + 3.0 },
                            &tl,
                            &lbl_b,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        );

                        let track = RectF {
                            x: ctrl.rect.x + left_w,
                            y: ctrl.rect.y + 4.0,
                            width: 40.0,
                            height: 24.0,
                        };
                        let track_col = if ctrl.active {
                            tokens.brand
                        } else if tokens.mode == ThemeMode::Dark {
                            tokens.fg.with_alpha(0.18)
                        } else {
                            RgbaColor::from_hex(0xcbd5e1, 1.0)
                        };
                        let track_b = self.make_brush(track_col)?;
                        self.fill_round(track, 12.0, &track_b);
                        let sw_knob_b = self.make_brush(RgbaColor::from_hex(0xffffff, 1.0))?;
                        let knob_cx = if ctrl.active {
                            track.x + track.width - 12.0
                        } else {
                            track.x + 12.0
                        };
                        self.d2d_context.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: knob_cx, y: track.y + 12.0 },
                                radiusX: 9.0,
                                radiusY: 9.0,
                            },
                            &sw_knob_b,
                        );
                        self.draw_text(
                            side_label,
                            RectF {
                                x: track.x + 52.0,
                                y: track.y,
                                width: (ctrl.rect.width - left_w - 52.0).max(60.0),
                                height: 24.0,
                            },
                            12.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.fg,
                            &state.locale,
                        )?;
                        if let Some(note_txt) = note {
                            let ntl = self.create_styled_text_layout(
                                note_txt,
                                &state.locale,
                                11.0,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                TextWrapMode::WrapTop,
                                (ctrl.rect.width - left_w).max(80.0),
                                40.0,
                            )?;
                            let nb = self.make_brush(tokens.muted)?;
                            self.d2d_context.DrawTextLayout(
                                D2D_POINT_2F { x: track.x, y: track.y + 30.0 },
                                &ntl,
                                &nb,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP
                                    | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                        }
                        continue;
                    }
                    if let ControlVisual::RecRowToggle { icon } = ctrl.visual {
                        // Reserve the measured value before wrapping the localized setting.
                        let pill_width=(self.measure_text_width(
                            &ctrl.value_label,12.,DWRITE_FONT_WEIGHT_SEMI_BOLD,FontFamilyKind::Ui,&state.locale
                        )+18.).clamp(44.,(ctrl.rect.width*0.44).max(44.));
                        let cy = ctrl.rect.y + ctrl.rect.height * 0.5;
                        self.draw_vec_icon(
                            icon,
                            ctrl.rect.x + 9.0,
                            cy,
                            16.5,
                            if ctrl.active { tokens.brand } else { tokens.muted },
                        );
                        self.draw_text_wrapped_center(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 28.0,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - pill_width - 38.0).max(40.0),
                                height: ctrl.rect.height,
                            },
                            13.0,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            tokens.fg_emphasis,
                            &state.locale,
                        )?;
                        let pill_r = RectF {
                            x: ctrl.rect.x + ctrl.rect.width - pill_width,
                            y: cy - 15.5,
                            width: pill_width,
                            height: 31.0,
                        };
                        let hov = is_hov(ctrl.rect);
                        if ctrl.active {
                            self.fill_round(pill_r, 8.0, &accent_soft_b);
                            self.stroke_round(pill_r, 8.0, &accent_brd_b, 1.0);
                        } else {
                            self.fill_round(pill_r, 8.0, if hov { &s3_b } else { &s2_b });
                            self.stroke_round(pill_r, 8.0, &border_b, 1.0);
                        }
                        self.draw_text_ellipsized(
                            &ctrl.value_label,
                            pill_r,
                            12.0,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            if ctrl.active { tokens.fg_emphasis } else { tokens.muted },
                            &state.locale,
                        )?;
                        let sep_y = ctrl.rect.y + ctrl.rect.height - 0.5;
                        self.d2d_context.DrawLine(
                            D2D_POINT_2F { x: ctrl.rect.x, y: sep_y },
                            D2D_POINT_2F { x: ctrl.rect.x + ctrl.rect.width, y: sep_y },
                            &border_soft_b,
                            1.0,
                            None,
                        );
                        continue;
                    }
                    let disabled = ctrl.action == InspectorControlAction::None;
                    if !disabled && is_hov(ctrl.rect) {
                        self.fill_round(ctrl.rect, 8.0, &s2_b);
                    }
                    self.draw_text_wrapped_center(
                        &ctrl.label,
                        RectF {
                            x: ctrl.rect.x + 2.0,
                            y: ctrl.rect.y,
                            width: (ctrl.rect.width - 52.0).max(60.0),
                            height: ctrl.rect.height,
                        },
                        12.5,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        tokens.fg,
                        &state.locale,
                    )?;
                    // Exact v2.5.0 `40×24` iOS pill switch (`Toggle`)
                    let track = RectF {
                        x: ctrl.rect.x + ctrl.rect.width - 42.0,
                        y: ctrl.rect.y + (ctrl.rect.height - 24.0) * 0.5,
                        width: 40.0,
                        height: 24.0,
                    };
                    let track_col = if ctrl.active {
                        tokens.brand
                    } else if disabled {
                        tokens.fg.with_alpha(0.11)
                    } else if tokens.mode == ThemeMode::Dark {
                        tokens.fg.with_alpha(0.18)
                    } else {
                        RgbaColor::from_hex(0xcbd5e1, 1.0)
                    };
                    let track_b = self.make_brush(track_col)?;
                    self.fill_round(track, 12.0, &track_b);
                    let knob_col = if disabled && !ctrl.active {
                        tokens.muted.with_alpha(0.75)
                    } else {
                        RgbaColor::from_hex(0xffffff, 1.0)
                    };
                    let sw_knob_b = self.make_brush(knob_col)?;
                    let knob_cx = if ctrl.active {
                        track.x + track.width - 12.0
                    } else {
                        track.x + 12.0
                    };
                    self.d2d_context.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: knob_cx,
                                y: track.y + 12.0,
                            },
                            radiusX: 9.0,
                            radiusY: 9.0,
                        },
                        &sw_knob_b,
                    );
                }
                PanelControlKind::WordChip => match ctrl.visual {
                    ControlVisual::ProseWord {
                        offset: _,
                        active_playhead,
                        trimmed,
                        edited,
                        editing,
                        blanked,
                        synth,
                        ..
                    } => {
                        let hov = is_hov(ctrl.rect);
                        if editing {
                            self.fill_round(ctrl.rect, 4.0, &s2_b);
                            self.draw_text(
                                &ctrl.label,
                                RectF {
                                    x: ctrl.rect.x + 4.0,
                                    y: ctrl.rect.y,
                                    width: (ctrl.rect.width - 8.0).max(16.0),
                                    height: ctrl.rect.height,
                                },
                                13.0,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                tokens.fg_emphasis,
                                &state.locale,
                            )?;
                            // Real 530 ms blinking text caret (`#230` Fix 3.4)
                            let blink_on = (std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_millis())
                                .unwrap_or(0)
                                / 530)
                                .is_multiple_of(2);
                            if blink_on {
                                let tw = self.measure_text_width(
                                    &ctrl.label,
                                    13.0,
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                    FontFamilyKind::Ui,
                                    &state.locale,
                                );
                                let cx = (ctrl.rect.x + 4.0 + tw)
                                    .min(ctrl.rect.x + ctrl.rect.width - 3.0);
                                self.d2d_context.DrawLine(
                                    D2D_POINT_2F { x: cx, y: ctrl.rect.y + 3.0 },
                                    D2D_POINT_2F {
                                        x: cx,
                                        y: ctrl.rect.y + ctrl.rect.height - 3.0,
                                    },
                                    &brand_b,
                                    1.5,
                                    None,
                                );
                            }
                            self.d2d_context.DrawLine(
                                D2D_POINT_2F {
                                    x: ctrl.rect.x,
                                    y: ctrl.rect.y + ctrl.rect.height - 1.0,
                                },
                                D2D_POINT_2F {
                                    x: ctrl.rect.x + ctrl.rect.width,
                                    y: ctrl.rect.y + ctrl.rect.height - 1.0,
                                },
                                &brand_b,
                                2.0,
                                None,
                            );
                        } else {
                            if synth {
                                // Continuous lavender wash & bottom underline are painted in the
                                // seamless band pass above — ZERO individual word pill boxes!
                                if hov {
                                    let hov_b =
                                        self.make_brush(RgbaColor::from_hex(0xc084fc, 0.08))?;
                                    self.fill_round(ctrl.rect, 4.0, &hov_b);
                                }
                            } else if ctrl.active && !multi_prose_sel {
                                let sel_b = self.make_brush(tokens.brand.with_alpha(0.18))?;
                                self.fill_round(ctrl.rect, 4.0, &sel_b);
                            } else if hov && !ctrl.active {
                                let hov_b = self.make_brush(tokens.fg.with_alpha(0.06))?;
                                self.fill_round(ctrl.rect, 4.0, &hov_b);
                            }
                            if blanked {
                                self.d2d_context.DrawRoundedRectangle(
                                    &D2D1_ROUNDED_RECT {
                                        rect: d2d_rect(ctrl.rect),
                                        radiusX: 5.0,
                                        radiusY: 5.0,
                                    },
                                    &border_hi_b,
                                    1.0,
                                    self.dashed_stroke_style.as_ref(),
                                );
                            }
                            let txt_col = if trimmed {
                                tokens.danger.with_alpha(0.90)
                            } else if blanked {
                                tokens.muted
                            } else if synth {
                                if tokens.mode == ThemeMode::Dark {
                                    RgbaColor::from_hex(0xf3e8ff, 1.0)
                                } else {
                                    RgbaColor::from_hex(0x6b21a8, 1.0)
                                }
                            } else if ctrl.active {
                                tokens.fg_emphasis
                            } else {
                                tokens.fg
                            };
                            self.draw_text(
                                &ctrl.label,
                                RectF {
                                    x: ctrl.rect.x + 2.0,
                                    y: ctrl.rect.y,
                                    width: (ctrl.rect.width - 2.0).max(10.0),
                                    height: ctrl.rect.height,
                                },
                                if blanked { 11.5 } else { 13.0 },
                                if trimmed {
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                                } else {
                                    DWRITE_FONT_WEIGHT_NORMAL
                                },
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                txt_col,
                                &state.locale,
                            )?;
                            // Crisp 2 px emerald insertion caret bar (`#295` Pure Descript)
                            if ctrl.active && !multi_prose_sel && !synth && !state.transcript_insert_open {
                                let caret_x = if state.transcript_caret_on_left {
                                    ctrl.rect.x + 0.5
                                } else {
                                    ctrl.rect.x + ctrl.rect.width - 0.5
                                };
                                self.d2d_context.DrawLine(
                                    D2D_POINT_2F {
                                        x: caret_x,
                                        y: ctrl.rect.y + 2.0,
                                    },
                                    D2D_POINT_2F {
                                        x: caret_x,
                                        y: ctrl.rect.y + ctrl.rect.height - 2.0,
                                    },
                                    &brand_b,
                                    2.0,
                                    None,
                                );
                            }
                            if trimmed {
                                let sy = ctrl.rect.y + ctrl.rect.height * 0.52;
                                self.d2d_context.DrawLine(
                                    D2D_POINT_2F { x: ctrl.rect.x + 2.0, y: sy },
                                    D2D_POINT_2F {
                                        x: ctrl.rect.x + ctrl.rect.width - 2.0,
                                        y: sy,
                                    },
                                    &danger_b,
                                    1.3,
                                    None,
                                );
                            } else if edited && !blanked {
                                let uy = ctrl.rect.y + ctrl.rect.height - 2.0;
                                self.d2d_context.DrawLine(
                                    D2D_POINT_2F { x: ctrl.rect.x + 2.0, y: uy },
                                    D2D_POINT_2F {
                                        x: ctrl.rect.x + ctrl.rect.width - 2.0,
                                        y: uy,
                                    },
                                    &brand_b,
                                    1.4,
                                    self.dashed_stroke_style.as_ref(),
                                );
                            }
                            if active_playhead {
                                let uy = ctrl.rect.y + ctrl.rect.height - 1.0;
                                self.d2d_context.DrawLine(
                                    D2D_POINT_2F { x: ctrl.rect.x + 1.0, y: uy },
                                    D2D_POINT_2F {
                                        x: ctrl.rect.x + ctrl.rect.width - 1.0,
                                        y: uy,
                                    },
                                    &brand_b,
                                    2.0,
                                    None,
                                );
                            }
                        }
                    }
                    ControlVisual::InlineInsertDraft {
                        is_first: _,
                        is_last,
                        is_placeholder,
                        busy,
                        editing_existing,
                        char_start,
                        char_end,
                    } => {
                        let (fill_col, ul_col, sel_col, caret_col, txt_col) = if busy {
                            (
                                RgbaColor::from_hex(0x06b6d4, 0.16),
                                RgbaColor::from_hex(0x22d3ee, 0.80),
                                RgbaColor::from_hex(0x06b6d4, 0.30),
                                RgbaColor::from_hex(0x22d3ee, 1.0),
                                tokens.fg_emphasis,
                            )
                        } else if editing_existing {
                            (
                                RgbaColor::from_hex(0xa855f7, 0.16),
                                RgbaColor::from_hex(0xc084fc, if ctrl.active { 0.85 } else { 0.55 }),
                                RgbaColor::from_hex(0xa855f7, 0.38),
                                if tokens.mode == ThemeMode::Dark {
                                    RgbaColor::from_hex(0xd8b4fe, 1.0)
                                } else {
                                    RgbaColor::from_hex(0x7e22ce, 1.0)
                                },
                                if is_placeholder {
                                    tokens.muted
                                } else if tokens.mode == ThemeMode::Dark {
                                    RgbaColor::from_hex(0xf3e8ff, 1.0)
                                } else {
                                    RgbaColor::from_hex(0x581c87, 1.0)
                                },
                            )
                        } else {
                            (
                                tokens.brand.with_alpha(0.13),
                                tokens.brand.with_alpha(if ctrl.active { 0.85 } else { 0.50 }),
                                tokens.brand.with_alpha(0.32),
                                tokens.brand,
                                if is_placeholder {
                                    tokens.muted
                                } else {
                                    tokens.fg_emphasis
                                },
                            )
                        };
                        let fb = self.make_brush(fill_col)?;
                        let ub = self.make_brush(ul_col)?;
                        // Airy continuous wash + crisp 1.5 px bottom underline (NO heavy 4-sided box)
                        self.fill_round(ctrl.rect, 5.0, &fb);
                        let uy = ctrl.rect.y + ctrl.rect.height - 1.0;
                        self.d2d_context.DrawLine(
                            D2D_POINT_2F { x: ctrl.rect.x + 1.0, y: uy },
                            D2D_POINT_2F { x: ctrl.rect.x + ctrl.rect.width - 1.0, y: uy },
                            &ub,
                            1.5,
                            None,
                        );

                        let text_x = ctrl.rect.x + 4.0;
                        // Real translucent text selection highlight on overlapping `[char_start..char_end]`
                        if ctrl.active && !busy && !is_placeholder {
                            if let Some((sel_lo, sel_hi)) = state.inline_sel_range() {
                                let ov_lo = sel_lo.max(char_start);
                                let ov_hi = sel_hi.min(char_end);
                                if ov_lo < ov_hi {
                                    let rel_lo = ov_lo - char_start;
                                    let rel_hi = ov_hi - char_start;
                                    let pre_str: String = ctrl.label.chars().take(rel_lo).collect();
                                    let end_str: String = ctrl.label.chars().take(rel_hi).collect();
                                    let x0 = text_x
                                        + if pre_str.is_empty() {
                                            0.0
                                        } else {
                                            self.measure_text_width(
                                                &pre_str,
                                                13.0,
                                                DWRITE_FONT_WEIGHT_NORMAL,
                                                FontFamilyKind::Ui,
                                                &state.locale,
                                            )
                                        };
                                    let x1 = text_x
                                        + self.measure_text_width(
                                            &end_str,
                                            13.0,
                                            DWRITE_FONT_WEIGHT_NORMAL,
                                            FontFamilyKind::Ui,
                                            &state.locale,
                                        );
                                    let cx0 = x0.clamp(
                                        ctrl.rect.x + 2.0,
                                        ctrl.rect.x + ctrl.rect.width - 2.0,
                                    );
                                    let cx1 = x1.clamp(
                                        cx0 + 2.0,
                                        ctrl.rect.x + ctrl.rect.width - 2.0,
                                    );
                                    let sel_b = self.make_brush(sel_col)?;
                                    self.fill_round(
                                        RectF {
                                            x: cx0,
                                            y: ctrl.rect.y + 2.0,
                                            width: (cx1 - cx0).max(2.0),
                                            height: (ctrl.rect.height - 5.0).max(12.0),
                                        },
                                        3.0,
                                        &sel_b,
                                    );
                                }
                            }
                        }

                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: text_x,
                                y: ctrl.rect.y,
                                width: (ctrl.rect.width - 8.0).max(12.0),
                                height: ctrl.rect.height,
                            },
                            13.0,
                            if busy {
                                DWRITE_FONT_WEIGHT_SEMI_BOLD
                            } else {
                                DWRITE_FONT_WEIGHT_NORMAL
                            },
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            txt_col,
                            &state.locale,
                        )?;

                        // Real 530 ms blinking caret ONLY on the segment containing `inline_caret_char`
                        if ctrl.active && !busy {
                            let caret = state.inline_caret_char;
                            let caret_in_seg = if is_placeholder {
                                is_last
                            } else if is_last {
                                caret >= char_start
                            } else {
                                caret >= char_start && caret < char_end
                            };
                            if caret_in_seg {
                                let blink_on = (std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_millis())
                                    .unwrap_or(0)
                                    / 530)
                                    .is_multiple_of(2);
                                if blink_on {
                                    let tw = if is_placeholder {
                                        0.0
                                    } else {
                                        let rel = caret
                                            .saturating_sub(char_start)
                                            .min(char_end.saturating_sub(char_start));
                                        if rel == 0 {
                                            0.0
                                        } else {
                                            let prefix: String =
                                                ctrl.label.chars().take(rel).collect();
                                            self.measure_text_width(
                                                &prefix,
                                                13.0,
                                                DWRITE_FONT_WEIGHT_NORMAL,
                                                FontFamilyKind::Ui,
                                                &state.locale,
                                            )
                                        }
                                    };
                                    let cx_bar = (text_x + tw)
                                        .min(ctrl.rect.x + ctrl.rect.width - 2.0);
                                    let caret_b = self.make_brush(caret_col)?;
                                    self.d2d_context.DrawLine(
                                        D2D_POINT_2F {
                                            x: cx_bar,
                                            y: ctrl.rect.y + 3.0,
                                        },
                                        D2D_POINT_2F {
                                            x: cx_bar,
                                            y: ctrl.rect.y + ctrl.rect.height - 3.0,
                                        },
                                        &caret_b,
                                        1.8,
                                        None,
                                    );
                                }
                            }
                        }
                    }
                    ControlVisual::SilencePill { trimmed } => {
                        let sil_fill = self.make_brush(if trimmed {
                            tokens.danger.with_alpha(0.08)
                        } else {
                            tokens.fg.with_alpha(0.04)
                        })?;
                        let sil_brd = self.make_brush(if trimmed {
                            tokens.danger.with_alpha(0.65)
                        } else {
                            tokens.muted.with_alpha(0.32)
                        })?;
                        self.fill_round(ctrl.rect, 6.0, &sil_fill);
                        self.d2d_context.DrawRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: d2d_rect(ctrl.rect),
                                radiusX: 6.0,
                                radiusY: 6.0,
                            },
                            &sil_brd,
                            0.9,
                            self.dashed_stroke_style.as_ref(),
                        );
                        self.draw_text(
                            &ctrl.label,
                            ctrl.rect,
                            10.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Mono,
                            TextAlignKind::Center,
                            if trimmed {
                                tokens.danger.with_alpha(0.85)
                            } else {
                                tokens.muted.with_alpha(0.75)
                            },
                            &state.locale,
                        )?;
                        if trimmed {
                            let sy = ctrl.rect.y + ctrl.rect.height * 0.5;
                            self.d2d_context.DrawLine(
                                D2D_POINT_2F { x: ctrl.rect.x + 4.0, y: sy },
                                D2D_POINT_2F {
                                    x: ctrl.rect.x + ctrl.rect.width - 4.0,
                                    y: sy,
                                },
                                &danger_b,
                                1.2,
                                None,
                            );
                        }
                    }
                    _ => {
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
                                D2D_POINT_2F {
                                    x: ctrl.rect.x + ctrl.rect.width - 4.0,
                                    y: strike_y,
                                },
                                &trim_brd,
                                1.2,
                                None,
                            );
                        }
                    }
                },
                PanelControlKind::TextInput => {
                    let hov = is_hov(ctrl.rect);
                    if matches!(ctrl.visual, ControlVisual::InlineLabeledInput) {
                        let lbl_w = self
                            .measure_text_width(
                                &ctrl.label,
                                11.5,
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                FontFamilyKind::Ui,
                                &state.locale,
                            )
                            .clamp(34.0, 74.0)
                            + 8.0;
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x,
                                y: ctrl.rect.y,
                                width: lbl_w,
                                height: ctrl.rect.height,
                            },
                            11.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            FontFamilyKind::Ui,
                            TextAlignKind::Natural,
                            tokens.muted,
                            &state.locale,
                        )?;
                        let box_r = RectF {
                            x: ctrl.rect.x + lbl_w,
                            y: ctrl.rect.y + 1.0,
                            width: (ctrl.rect.width - lbl_w).max(36.0),
                            height: (ctrl.rect.height - 2.0).max(24.0),
                        };
                        self.fill_round(box_r, 7.0, if ctrl.active || hov { &s3_b } else { &s2_b });
                        self.stroke_round(
                            box_r,
                            7.0,
                            if ctrl.active { &brand_b } else { &border_b },
                            if ctrl.active { 1.4 } else { 1.0 },
                        );
                        if let Some(geom) = editable_text_box_geometry_for_control(ctrl) {
                            let buf = state
                                .text_buffer_for(geom.target)
                                .unwrap_or_else(|| ctrl.value_label.clone());
                            self.draw_editable_text_box(
                                state,
                                geom,
                                &buf,
                                "",
                                ctrl.active,
                                tokens.fg_emphasis,
                                tokens.muted,
                                &tokens,
                            )?;
                        } else {
                            self.draw_text(
                                &ctrl.value_label,
                                RectF {
                                    x: box_r.x + 8.0,
                                    y: box_r.y,
                                    width: (box_r.width - 14.0).max(16.0),
                                    height: box_r.height,
                                },
                                12.0,
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                FontFamilyKind::UiTabular,
                                TextAlignKind::Natural,
                                tokens.fg_emphasis,
                                &state.locale,
                            )?;
                        }
                        continue;
                    }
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
                    if let Some(geom) = editable_text_box_geometry_for_control(ctrl) {
                        let spec = EditorPilotState::text_input_spec(geom.target);
                        let raw_buf = state.text_buffer_for(geom.target).unwrap_or_default();
                        let display_buf = if spec.secret_mask && !raw_buf.is_empty() {
                            "•".repeat(raw_buf.chars().count())
                        } else {
                            raw_buf.clone()
                        };
                        let is_composer = ctrl.id == "tr.insertCard.text"
                            || ctrl.id == "tr.synthInspector.text"
                            || ctrl.id == "lay.av.script"
                            || geom.multiline;
                        if !is_composer && !ctrl.label.is_empty() {
                            let lbl_w = (geom.inner_rect.x - ctrl.rect.x).max(40.0);
                            self.draw_text_ellipsized(
                                &ctrl.label,
                                RectF {
                                    x: ctrl.rect.x + 10.0,
                                    y: ctrl.rect.y,
                                    width: (lbl_w - 16.0).max(24.0),
                                    height: ctrl.rect.height,
                                },
                                11.0,
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                tokens.muted,
                                &state.locale,
                            )?;
                        }
                        let placeholder = if is_composer {
                            ctrl.label.as_str()
                        } else if raw_buf.is_empty() {
                            ctrl.value_label.as_str()
                        } else {
                            ""
                        };
                        self.draw_editable_text_box(
                            state,
                            geom,
                            &display_buf,
                            placeholder,
                            ctrl.active,
                            if ctrl.active { tokens.fg_emphasis } else { tokens.fg },
                            tokens.muted,
                            &tokens,
                        )?;
                    } else {
                        // Read-only or non-unified TextInput (e.g. MCP snippet display)
                        let lbl_w = if ctrl.label.is_empty() {
                            0.0
                        } else if ctrl.rect.width < 180.0 {
                            (ctrl.rect.width * 0.58).max(46.0)
                        } else {
                            let measured_lbl = self.measure_text_width(
                                &ctrl.label,
                                11.0,
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                FontFamilyKind::Ui,
                                &state.locale,
                            );
                            (measured_lbl + 22.0).clamp(84.0, ctrl.rect.width * 0.44)
                        };
                        if lbl_w > 0.0 {
                            self.draw_text_ellipsized(
                                &ctrl.label,
                                RectF {
                                    x: ctrl.rect.x + 10.0,
                                    y: ctrl.rect.y,
                                    width: (lbl_w - 16.0).max(24.0),
                                    height: ctrl.rect.height,
                                },
                                11.0,
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                tokens.muted,
                                &state.locale,
                            )?;
                            self.draw_text_ellipsized(
                                &ctrl.value_label,
                                RectF {
                                    x: ctrl.rect.x + lbl_w,
                                    y: ctrl.rect.y,
                                    width: (ctrl.rect.width - lbl_w - 10.0).max(20.0),
                                    height: ctrl.rect.height,
                                },
                                11.5,
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                FontFamilyKind::Mono,
                                TextAlignKind::Natural,
                                tokens.fg,
                                &state.locale,
                            )?;
                        } else {
                            self.draw_text(
                                &ctrl.value_label,
                                RectF {
                                    x: ctrl.rect.x + 12.0,
                                    y: ctrl.rect.y,
                                    width: (ctrl.rect.width - 24.0).max(20.0),
                                    height: ctrl.rect.height,
                                },
                                12.5,
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                FontFamilyKind::Mono,
                                TextAlignKind::Natural,
                                tokens.fg,
                                &state.locale,
                            )?;
                        }
                    }
                }
                PanelControlKind::KeycapRow => {
                    // Exact v2.5.0 `22_dialog_shortcuts.png`: label left, single unified right-aligned pill
                    let is_fixed = ctrl.action == InspectorControlAction::None;
                    let measured_w = self.measure_text_width(
                        &ctrl.value_label,
                        11.5,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::Mono,
                        &state.locale,
                    );
                    let pill_w = (measured_w + 26.0).clamp(96.0, 228.0);
                    self.draw_text(
                        &ctrl.label,
                        RectF {
                            x: ctrl.rect.x + 2.0,
                            y: ctrl.rect.y,
                            width: (ctrl.rect.width - pill_w - 10.0).max(80.0),
                            height: ctrl.rect.height,
                        },
                        13.0,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        if is_fixed { tokens.muted } else { tokens.fg },
                        &state.locale,
                    )?;
                    let kr = RectF {
                        x: ctrl.rect.x + ctrl.rect.width - pill_w,
                        y: ctrl.rect.y + 2.0,
                        width: pill_w,
                        height: ctrl.rect.height - 4.0,
                    };
                    self.fill_round(
                        kr,
                        7.0,
                        if ctrl.active {
                            &accent_soft_b
                        } else if is_fixed {
                            &s1_b
                        } else {
                            &s2_b
                        },
                    );
                    self.stroke_round(
                        kr,
                        7.0,
                        if ctrl.active { &brand_b } else { &border_b },
                        if ctrl.active { 1.4 } else { 1.0 },
                    );
                    self.draw_text(
                        &ctrl.value_label,
                        kr,
                        11.5,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::Mono,
                        TextAlignKind::Center,
                        if ctrl.active {
                            tokens.brand
                        } else if is_fixed {
                            tokens.muted
                        } else {
                            tokens.fg_emphasis
                        },
                        &state.locale,
                    )?;
                }
                PanelControlKind::LayoutPresetTile => {
                    let (preset, pip_anchor, disabled) = match ctrl.visual {
                        ControlVisual::CamPreset(p) => (Some(p), None, false),
                        ControlVisual::CamPresetDisabled(p) => (Some(p), None, true),
                        ControlVisual::LayoutTile(t) => (
                            Some(crate::ui_model::core_to_cam_preset(t.preset())),
                            t.pip_anchor(),
                            false,
                        ),
                        ControlVisual::LayoutTileDisabled(t) => (
                            Some(crate::ui_model::core_to_cam_preset(t.preset())),
                            t.pip_anchor(),
                            true,
                        ),
                        _ => (None, None, false),
                    };
                    let hov = !disabled && is_hov(ctrl.rect);
                    let alpha = if disabled { 0.45 } else { 1.0 };
                    let fill_col = if ctrl.active {
                        tokens.accent_soft.with_alpha(tokens.accent_soft.a * alpha)
                    } else if hov {
                        tokens.surface_3.with_alpha(alpha)
                    } else {
                        tokens.surface_2.with_alpha(alpha)
                    };
                    let fill_b = self.make_brush(fill_col)?;
                    let stroke_col = if ctrl.active {
                        tokens.brand.with_alpha(alpha)
                    } else {
                        tokens.border.with_alpha(alpha)
                    };
                    let stroke_b = self.make_brush(stroke_col)?;
                    self.fill_round(ctrl.rect, 8.0, &fill_b);
                    self.stroke_round(
                        ctrl.rect,
                        8.0,
                        &stroke_b,
                        if ctrl.active { 1.4 } else { 1.0 },
                    );
                    let show_label = ctrl.rect.height >= 48.0 && !ctrl.label.trim().is_empty();
                    let (sw, sh, sy) = if show_label {
                        (36.0_f32, 22.0_f32, ctrl.rect.y + 8.0)
                    } else {
                        (
                            26.0_f32,
                            18.0_f32,
                            ctrl.rect.y + (ctrl.rect.height - 18.0) * 0.5,
                        )
                    };
                    let scheme_r = RectF {
                        x: ctrl.rect.x + (ctrl.rect.width - sw) * 0.5,
                        y: sy,
                        width: sw,
                        height: sh,
                    };
                    if let Some(p) = preset {
                        self.draw_layout_preset_mini(scheme_r, p, pip_anchor, alpha)?;
                    }
                    if show_label {
                        self.draw_text(
                            &ctrl.label,
                            RectF {
                                x: ctrl.rect.x + 2.0,
                                y: scheme_r.y + scheme_r.height + 5.0,
                                width: (ctrl.rect.width - 4.0).max(16.0),
                                height: 15.0,
                            },
                            10.5,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            FontFamilyKind::Ui,
                            TextAlignKind::Center,
                            tokens.fg.with_alpha(alpha),
                            &state.locale,
                        )?;
                    }
                }
                PanelControlKind::CamBgModeTile => {
                    let hov = is_hov(ctrl.rect);
                    self.fill_round(
                        ctrl.rect,
                        8.0,
                        if ctrl.active {
                            &accent_soft_b
                        } else if hov {
                            &s3_b
                        } else {
                            &s2_b
                        },
                    );
                    self.stroke_round(
                        ctrl.rect,
                        8.0,
                        if ctrl.active { &brand_b } else { &border_b },
                        if ctrl.active { 1.4 } else { 1.0 },
                    );
                    let icon_col = if ctrl.active { tokens.fg_emphasis } else { tokens.muted };
                    if let ControlVisual::CamBgMode(mode) = ctrl.visual {
                        let icon = match mode {
                            CamBackgroundMode::None => VectorIcon::SquareDashed,
                            CamBackgroundMode::Transparent => VectorIcon::User,
                            CamBackgroundMode::Blur => VectorIcon::CircleDotDashed,
                            CamBackgroundMode::Custom => VectorIcon::Image,
                        };
                        self.draw_vec_icon(
                            icon,
                            ctrl.rect.x + ctrl.rect.width * 0.5,
                            ctrl.rect.y + 16.0,
                            16.0,
                            icon_col,
                        );
                    }
                    self.draw_text(
                        &ctrl.label,
                        RectF {
                            x: ctrl.rect.x + 2.0,
                            y: ctrl.rect.y + 28.0,
                            width: ctrl.rect.width - 4.0,
                            height: 16.0,
                        },
                        10.5,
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
        // 16:9 static cached camera preview reflecting active AI background mode in 0 ms (`#196`, `#200`).
        // NEVER decodes video or spawns ffmpeg on the UI thread; uses 1-time off-thread cached bitmaps!
        let mut drew_real_webcam = false;
        let has_webcam_asset = state.doc.assets.iter().any(|a| {
            a.camera_track
                .as_ref()
                .is_some_and(|c| c.visible && !c.source_path.trim().is_empty())
        });

        match state.cam_bg_mode {
            CamBackgroundMode::None => {
                let bg = self.make_brush(RgbaColor::from_hex(0x0b1018, 1.0))?;
                self.fill_round(r, 8.0, &bg);
                if has_webcam_asset {
                    let mut cache = self.bitmap_cache.borrow_mut();
                    if let Some(bmp) = cache.get_cached_bitmap("__cam_static__").cloned() {
                        cache.draw_fitted_frame(&self.d2d_context, &bmp, r, 8.0, 0, state.cam_mirror, true);
                        drew_real_webcam = true;
                    }
                }
            }
            CamBackgroundMode::Transparent => {
                // Checkerboard backdrop clipped cleanly inside rounded preview card
                let d_b = self.make_brush(RgbaColor::from_hex(0x1f2937, 1.0))?;
                let l_b = self.make_brush(RgbaColor::from_hex(0x334155, 1.0))?;
                let cols = 12_usize;
                let rows = 6_usize;
                let cw = r.width / cols as f32;
                let ch = r.height / rows as f32;
                self.d2d_context.PushAxisAlignedClip(&d2d_rect(r), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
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
                self.d2d_context.PopAxisAlignedClip();
                if has_webcam_asset {
                    let mut cache = self.bitmap_cache.borrow_mut();
                    if let Some(cutout) = cache.get_cached_bitmap("__cam_cutout__").cloned() {
                        cache.draw_fitted_frame(&self.d2d_context, &cutout, r, 8.0, 0, state.cam_mirror, true);
                        drew_real_webcam = true;
                    }
                }
            }
            CamBackgroundMode::Blur => {
                let bg = self.make_brush(RgbaColor::from_hex(0x151e2c, 1.0))?;
                self.fill_round(r, 8.0, &bg);
                let mut drew_bg = false;
                if has_webcam_asset {
                    let mut cache = self.bitmap_cache.borrow_mut();
                    // NEVER draw sharp `raw_bmp` behind blur (`#225`): run Direct2D GPU
                    // `CLSID_D2D1GaussianBlur` directly on `__cam_static__` so `Blur intensity`
                    // responds in real time (0..100%), falling back to the 3-pass `__cam_blur__`
                    // bitmap at 100% opacity if effect creation is ever unavailable.
                    if let Some(raw_bmp) = cache.get_cached_bitmap("__cam_static__").cloned() {
                        let mut fx = self.cam_blur_effect.borrow_mut();
                        if draw_gaussian_blurred_cover_bitmap(
                            &self.d2d_context,
                            &mut fx,
                            &raw_bmp,
                            r,
                            8.0,
                            state.cam_mirror,
                            state.cam_blur_intensity_pct,
                        ) {
                            drew_bg = true;
                        }
                    }
                    if !drew_bg {
                        if let Some(blur_bmp) = cache.get_cached_bitmap("__cam_blur__").cloned() {
                            cache.draw_fitted_frame(
                                &self.d2d_context,
                                &blur_bmp,
                                r,
                                8.0,
                                0,
                                state.cam_mirror,
                                true,
                            );
                            drew_bg = true;
                        }
                    }
                    if let Some(cutout) = cache.get_cached_bitmap("__cam_cutout__").cloned() {
                        cache.draw_fitted_frame(&self.d2d_context, &cutout, r, 8.0, 0, state.cam_mirror, true);
                        drew_real_webcam = true;
                    }
                }
                if !drew_bg {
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
            }
            CamBackgroundMode::Custom => {
                // Render chosen custom wallpaper image, gradient, or solid hex behind the alpha-matted cutout!
                let mut drew_custom_bg = false;
                let custom = state.cam_custom_bg.trim();
                if let Some((c0, c1)) = parse_wallpaper_gradient_colors(custom) {
                    let ang = crate::ui_model::parse_css_gradient_stops_and_angle(custom)
                        .map(|(a, _, _)| a)
                        .unwrap_or(135.0);
                    let (p0, p1) = gradient_endpoints_for_angle(r, ang);
                    if let Some(gb) = self.make_linear_gradient_brush(
                        p0,
                        p1,
                        RgbaColor { r: c0[0], g: c0[1], b: c0[2], a: 1.0 },
                        RgbaColor { r: c1[0], g: c1[1], b: c1[2], a: 1.0 },
                    ) {
                        self.d2d_context.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT { rect: d2d_rect(r), radiusX: 8.0, radiusY: 8.0 },
                            &gb,
                        );
                        drew_custom_bg = true;
                    }
                } else if custom.starts_with("/wallpapers/wallpaper") {
                    if let Some(num) = custom
                        .trim_start_matches("/wallpapers/wallpaper")
                        .split('.')
                        .next()
                        .and_then(|s| s.parse::<u8>().ok())
                    {
                        if let Some(ref pub_dir) = self.public_dir {
                            let mut cache = self.bitmap_cache.borrow_mut();
                            if let Some(bmp) = cache
                                .get_wallpaper_thumb(&self.d2d_context, pub_dir, num)
                                .cloned()
                            {
                                cache.draw_rounded_cover(&self.d2d_context, &bmp, r, 8.0);
                                drew_custom_bg = true;
                            }
                        }
                    }
                } else if !custom.is_empty() && !custom.starts_with('#') {
                    let p = std::path::Path::new(custom.trim_start_matches("file:///"));
                    if p.is_file() {
                        let mut cache = self.bitmap_cache.borrow_mut();
                        if let Some(bmp) = cache.get_file_bitmap(&self.d2d_context, p).cloned() {
                            cache.draw_rounded_cover(&self.d2d_context, &bmp, r, 8.0);
                            drew_custom_bg = true;
                        }
                    }
                }
                if !drew_custom_bg {
                    let hex_u32 = u32::from_str_radix(custom.trim_start_matches('#'), 16)
                        .unwrap_or(0x10b981);
                    let bg = self.make_brush(RgbaColor::from_hex(hex_u32, 0.94))?;
                    self.fill_round(r, 8.0, &bg);
                }
                if has_webcam_asset {
                    let mut cache = self.bitmap_cache.borrow_mut();
                    if let Some(cutout) = cache.get_cached_bitmap("__cam_cutout__").cloned() {
                        cache.draw_fitted_frame(&self.d2d_context, &cutout, r, 8.0, 0, state.cam_mirror, true);
                        drew_real_webcam = true;
                    }
                }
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

        let [nx, ny, nw, nh] = state.effective_cam_crop_rect();
        let crop_r = RectF {
            x: r.x + nx * r.width,
            y: r.y + ny * r.height,
            width: (nw * r.width).max(16.0),
            height: (nh * r.height).max(10.0),
        };
        let hover_handle = state
            .hover_point
            .and_then(|(hx, hy)| hit_test_crop_handles(crop_r, hx, hy, false));
        let active_handle = match state.active_drag {
            Some(ActiveDrag::WebcamFraming { handle, .. }) => Some(handle),
            _ => hover_handle,
        };
        self.draw_crop_box_overlay(r, crop_r, active_handle, false, None)?;

        let border_b = self.make_brush(tokens.border)?;
        self.stroke_round(r, 8.0, &border_b, 1.0);

        // Compact coverage/zoom pill bottom-right inside WebcamFraming box
        if !ctrl.value_label.is_empty() {
            let pill_w = ((ctrl.value_label.chars().count() as f32) * 6.5 + 14.0).clamp(42.0, 74.0);
            let pill_h = 18.0_f32;
            let pill_r = RectF {
                x: r.x + r.width - pill_w - 8.0,
                y: r.y + r.height - pill_h - 8.0,
                width: pill_w,
                height: pill_h,
            };
            let pill_bg = self.make_brush(RgbaColor::from_hex(0x05070b, 0.72))?;
            self.fill_round(pill_r, 9.0, &pill_bg);
            self.draw_text(
                &ctrl.value_label,
                pill_r,
                10.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::UiTabular,
                TextAlignKind::Center,
                RgbaColor::from_hex(0xf8fafc, 0.96),
                &state.locale,
            )?;
        }
        Ok(())
    }

    pub(crate) unsafe fn draw_crop_box_overlay(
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

        // Subtle rule-of-thirds grid inside active crop (shown in full modals or when actively cropped)
        if !corners_only
            && (outer.width >= 320.0
                || crop.width < outer.width - 1.0
                || crop.height < outer.height - 1.0)
        {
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
        let active_b = self.make_brush(crate::theme::BRAND)?;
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
            let bw = crate::ui_model::safe_clamp_size(
                badge.len() as f32 * 6.5 + 16.0,
                72.0,
                crop.width - 12.0,
            );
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

    unsafe fn draw_media_stage(
        &self,
        state: &EditorPilotState,
        layout: &EditorLayout,
    ) -> Result<()> {
        let tokens = state.tokens();
        let hover = state.hover_point;
        let is_hov = |r: RectF| hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
        let is_pressed = |r: RectF| state.is_rect_pressed(r);
        let s1_b = self.make_brush(tokens.surface_1)?;
        let s3_b = self.make_brush(tokens.surface_3)?;
        let surface_b = self.make_brush(tokens.surface)?;
        let border_b = self.make_brush(tokens.border)?;
        let border_hi_b = self.make_brush(tokens.border_hi)?;
        let brand_b = self.make_brush(tokens.brand)?;

        // External Search icon + rounded dark search input (`07_mode_media.png` / `S08`)
        let search_focused = state.focused_input == Some(InputFocusTarget::MediaSearch);
        self.draw_vec_icon(
            VectorIcon::Search,
            layout.media_search_rect.x - 18.0,
            layout.media_search_rect.y + layout.media_search_rect.height * 0.5,
            16.0,
            tokens.muted,
        );
        self.fill_round(layout.media_search_rect, 10.0, &s1_b);
        self.stroke_round(
            layout.media_search_rect,
            10.0,
            if search_focused { &brand_b } else { &border_hi_b },
            1.0,
        );
        let search_txt = if state.media_search_query.is_empty() {
            if search_focused {
                "|".to_string()
            } else {
                state
                    .tr("editor.mediaStage.searchPlaceholder", "Search media...")
                    .to_string()
            }
        } else if search_focused {
            format!("{}|", state.media_search_query)
        } else {
            state.media_search_query.clone()
        };
        let search_col = if state.media_search_query.is_empty() && !search_focused {
            tokens.muted
        } else {
            tokens.fg
        };
        self.draw_text(
            &search_txt,
            RectF {
                x: layout.media_search_rect.x + 14.0,
                y: layout.media_search_rect.y,
                width: (layout.media_search_rect.width - 28.0).max(40.0),
                height: layout.media_search_rect.height,
            },
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            search_col,
            &state.locale,
        )?;

        // Media Stage Transcript Language dropdown + Regenerate button (`B-9`)
        let s2_b = self.make_brush(tokens.surface_2)?;
        if layout.media_stt_lang_btn.width > 0.0 {
            let lang_r = layout.media_stt_lang_btn;
            let lang_hov = is_hov(lang_r);
            let lang_pressed = is_pressed(lang_r);
            let lang_open = state
                .open_dropdown
                .as_ref()
                .is_some_and(|d| d.kind == crate::ui_model::DropdownKind::MediaTranscriptLang);
            self.fill_round(
                lang_r,
                9.0,
                if lang_pressed {
                    &s3_b
                } else if lang_hov || lang_open {
                    &s2_b
                } else {
                    &s1_b
                },
            );
            self.stroke_round(
                lang_r,
                9.0,
                if lang_open { &brand_b } else { &border_hi_b },
                1.0,
            );
            let lang_txt = if state.media_transcript_lang.eq_ignore_ascii_case("auto") {
                "Auto ▾".to_string()
            } else {
                format!("{} ▾", state.media_transcript_lang.to_ascii_uppercase())
            };
            self.draw_text(
                &lang_txt,
                lang_r,
                12.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                tokens.fg,
                &state.locale,
            )?;
        }
        if layout.media_regen_btn.width > 0.0 {
            let reg_r = layout.media_regen_btn;
            let busy = state.narration.generating();
            let reg_hov = !busy && is_hov(reg_r);
            let reg_pressed = !busy && is_pressed(reg_r);
            self.fill_round(
                reg_r,
                9.0,
                if reg_pressed {
                    &s3_b
                } else if reg_hov {
                    &s2_b
                } else {
                    &s1_b
                },
            );
            self.stroke_round(reg_r, 9.0, &border_hi_b, 1.0);
            self.draw_vec_icon(
                VectorIcon::RefreshCw,
                reg_r.x + 16.0,
                reg_r.y + reg_r.height * 0.5,
                13.0,
                if busy { tokens.muted } else { tokens.fg_2 },
            );
            self.draw_text(
                if busy {
                    if state.locale.starts_with("fr") { "Génération…" } else { "Generating…" }
                } else {
                    state.tr_bi("media.regenerateTranscript", "Transcribe", "Transcrire")
                },
                RectF {
                    x: reg_r.x + 28.0,
                    y: reg_r.y,
                    width: (reg_r.width - 34.0).max(20.0),
                    height: reg_r.height,
                },
                12.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                if busy { tokens.muted } else { tokens.fg },
                &state.locale,
            )?;
        }

        // Clip the scrollable cards and footer only. The toolbar, detail drawer
        // and dragged card all have their own stationary coordinate space.
        struct GridClip<'a>(&'a ID2D1DeviceContext);
        impl Drop for GridClip<'_> {
            fn drop(&mut self) {
                unsafe { self.0.PopAxisAlignedClip() };
            }
        }
        let grid = layout.media_grid;
        self.d2d_context.PushAxisAlignedClip(
            &d2d_rect(grid.viewport),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );
        let grid_clip = GridClip(&self.d2d_context);
        let grid_hover = hover.is_some_and(|(x, y)| grid.viewport.contains(x, y));
        if layout.media_cards.is_empty() && !state.media_search_query.trim().is_empty() {
            self.draw_text(
                state.tr("editor.mediaStage.noMatches", "No media matches your search."),
                RectF {
                    x: layout.media_import_btn.x,
                    y: layout.media_search_rect.y + 68.0,
                    width: layout.media_import_btn.width,
                    height: 28.0,
                },
                13.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                tokens.muted,
                &state.locale,
            )?;
        }
        const CARD_GRADS: [(u32, u32); 4] = [
            (0xfb7185, 0xf97316),
            (0x10b981, 0x0d9488),
            (0xfbbf24, 0xf59e0b),
            (0x38bdf8, 0x6366f1),
        ];
        for (idx, (id, label, card)) in layout.media_cards.iter().enumerate() {
            if grid.visible(*card).is_none() {
                continue;
            }
            let selected = state.media_selected_asset_id.as_deref() == Some(id.as_str());
            self.fill_round(*card, 12.0, &surface_b);
            let thumb = RectF {
                x: card.x + 1.0,
                y: card.y + 1.0,
                width: card.width - 2.0,
                height: 84.0,
            };
            let (c1, c2) = CARD_GRADS[idx % CARD_GRADS.len()];
            if let Some(lg) = self.make_linear_gradient_brush(
                D2D_POINT_2F { x: thumb.x, y: thumb.y },
                D2D_POINT_2F {
                    x: thumb.x + thumb.width,
                    y: thumb.y + thumb.height * 0.45,
                },
                RgbaColor::from_hex(c1, 1.0),
                RgbaColor::from_hex(c2, 1.0),
            ) {
                self.d2d_context.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(thumb),
                        radiusX: 11.0,
                        radiusY: 11.0,
                    },
                    &lg,
                );
                // Flatten the bottom 12px of the thumbnail so it meets the dark meta footer cleanly
                self.d2d_context.FillRectangle(
                    &d2d_rect(RectF {
                        x: thumb.x,
                        y: thumb.y + thumb.height - 12.0,
                        width: thumb.width,
                        height: 12.0,
                    }),
                    &lg,
                );
            } else {
                let fb = self.make_brush(RgbaColor::from_hex(c1, 1.0))?;
                self.fill_round(thumb, 11.0, &fb);
            }
            self.draw_vec_icon(
                VectorIcon::Film,
                thumb.x + thumb.width * 0.5,
                thumb.y + thumb.height * 0.5,
                30.0,
                RgbaColor::from_hex(0xffffff, 0.96),
            );
            let brd = if selected {
                &brand_b
            } else if grid_hover && is_hov(*card) {
                &border_hi_b
            } else {
                &border_b
            };
            self.stroke_round(*card, 12.0, brd, if selected { 1.5 } else { 1.0 });

            self.draw_text(
                label,
                RectF {
                    x: card.x + 14.0,
                    y: card.y + 96.0,
                    width: (card.width - 36.0).max(40.0),
                    height: 20.0,
                },
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            let (dur_str, size_str) = state
                .doc
                .assets
                .iter()
                .find(|a| a.id == *id)
                .map(|a| {
                    let dur_s = a
                        .duration_sec
                        .map(format_timecode)
                        .unwrap_or_else(|| "0:00.0".into());
                    let sz_s = a.size_bytes.map(|sz| {
                        let mb = sz as f64 / (1024.0 * 1024.0);
                        if mb >= 1.0 {
                            format!("{:.0} MB", mb.round())
                        } else {
                            format!("{:.0} KB", (sz as f64 / 1024.0).max(1.0).round())
                        }
                    });
                    (dur_s, sz_s)
                })
                .unwrap_or_else(|| ("0:00.0".into(), None));
            self.draw_text(
                &dur_str,
                RectF {
                    x: card.x + 14.0,
                    y: card.y + 115.0,
                    width: 84.0,
                    height: 18.0,
                },
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                FontFamilyKind::UiTabular,
                TextAlignKind::Natural,
                tokens.muted,
                &state.locale,
            )?;
            if let Some(sz_lbl) = size_str {
                self.draw_text(
                    &sz_lbl,
                    RectF {
                        x: card.x + 100.0,
                        y: card.y + 115.0,
                        width: (card.width - 128.0).max(36.0),
                        height: 18.0,
                    },
                    11.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::UiTabular,
                    TextAlignKind::Trailing,
                    tokens.muted,
                    &state.locale,
                )?;
            }
            // F10-1: Real per-asset transcript status dot (`ready` green / `running` blue / `empty` amber / `failed` red / `idle` gray)
            let asset_ref = state.doc.assets.iter().find(|a| a.id == *id);
            let tr_opt = state
                .doc
                .transcripts
                .iter()
                .find(|t| t.asset_id == *id)
                .or_else(|| state.doc.transcript.as_ref().filter(|t| t.asset_id == *id));
            let dot_col = if state.stt_phase != crate::ui_model::SttPhase::Idle && selected {
                RgbaColor::from_hex(0x3b82f6, 1.0)
            } else if asset_ref.is_some_and(|a| a.transcription_failure.is_some()) {
                RgbaColor::from_hex(0xef4444, 1.0)
            } else if let Some(tr) = tr_opt {
                if !tr.words.is_empty() || !tr.segments.is_empty() {
                    tokens.brand
                } else {
                    RgbaColor::from_hex(0xf59e0b, 1.0)
                }
            } else {
                tokens.muted.with_alpha(0.55)
            };
            let dot_b = self.make_brush(dot_col)?;
            self.d2d_context.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: card.x + card.width - 16.0,
                        y: card.y + 115.0,
                    },
                    radiusX: 4.0,
                    radiusY: 4.0,
                },
                &dot_b,
            );
        }

        // Centered muted hint ABOVE Import media (`↓ Drag a clip onto the timeline below to add it`)
        let hint_txt = state.tr(
            "editor.mediaStage.dragHint",
            "Drag a clip onto the timeline below to add it",
        );
        let hint_w = self.measure_text_width(
            hint_txt,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            FontFamilyKind::Ui,
            &state.locale,
        );
        let hint_cx = layout.media_import_btn.x + layout.media_import_btn.width * 0.5;
        let hint_y = layout.media_import_btn.y - 25.0;
        let hint_start_x = hint_cx - (hint_w + 18.0) * 0.5;
        self.draw_vec_icon(
            VectorIcon::ArrowDown,
            hint_start_x + 6.0,
            hint_y + 10.0,
            11.5,
            tokens.muted,
        );
        self.draw_text(
            hint_txt,
            RectF {
                x: hint_start_x + 16.0,
                y: hint_y,
                width: hint_w + 12.0,
                height: 20.0,
            },
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            tokens.muted,
            &state.locale,
        )?;

        // Transparent dashed `+ Import media` dropzone button (`07_mode_media.png`)
        if grid_hover && is_pressed(layout.media_import_btn) {
            let press_fill = self.make_brush(tokens.fg.with_alpha(0.07))?;
            self.fill_round(layout.media_import_btn, 10.0, &press_fill);
        } else if grid_hover && is_hov(layout.media_import_btn) {
            let hov_fill = self.make_brush(tokens.fg.with_alpha(0.03))?;
            self.fill_round(layout.media_import_btn, 10.0, &hov_fill);
        }
        self.d2d_context.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: d2d_rect(layout.media_import_btn),
                radiusX: 10.0,
                radiusY: 10.0,
            },
            &border_hi_b,
            1.0,
            self.dashed_stroke_style.as_ref(),
        );
        let imp_txt = state.tr("editor.mediaStage.importMedia", "Import media");
        let imp_w = self.measure_text_width(
            imp_txt,
            13.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            &state.locale,
        );
        let imp_start_x =
            layout.media_import_btn.x + (layout.media_import_btn.width - (imp_w + 20.0)) * 0.5;
        self.draw_vec_icon(
            VectorIcon::Plus,
            imp_start_x + 7.0,
            layout.media_import_btn.y + layout.media_import_btn.height * 0.5,
            13.5,
            tokens.fg_2,
        );
        self.draw_text(
            imp_txt,
            RectF {
                x: imp_start_x + 18.0,
                y: layout.media_import_btn.y,
                width: imp_w + 12.0,
                height: layout.media_import_btn.height,
            },
            13.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            tokens.fg_2,
            &state.locale,
        )?;

        // Names & terms STT glossary box (`STT-8`, visible when a media clip is selected or glossary is non-empty)
        if layout.media_vocab_rect.width > 0.0 {
            let v_focus = state.focused_input == Some(InputFocusTarget::SttVocabulary);
            let v_bg = self.make_brush(tokens.surface_1)?;
            let v_brd = self.make_brush(if v_focus { tokens.brand } else { tokens.border_hi })?;
            self.fill_round(layout.media_vocab_rect, 8.0, &v_bg);
            self.stroke_round(layout.media_vocab_rect, 8.0, &v_brd, if v_focus { 1.4 } else { 1.0 });
            let v_lbl = state.tr_bi("editor.mediaStage.namesAndTerms", "Names and terms", "Noms et termes");
            self.draw_text(
                v_lbl,
                RectF {
                    x: layout.media_vocab_rect.x + 12.0,
                    y: layout.media_vocab_rect.y,
                    width: 118.0,
                    height: layout.media_vocab_rect.height,
                },
                11.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                tokens.muted,
                &state.locale,
            )?;
            let v_val = if state.stt_vocabulary.is_empty() {
                state.tr_bi("editor.mediaStage.termsExample", "e.g. OpenScreen", "Ex. OpenScreen")
            } else {
                &state.stt_vocabulary
            };
            self.draw_text(
                v_val,
                RectF {
                    x: layout.media_vocab_rect.x + 132.0,
                    y: layout.media_vocab_rect.y,
                    width: (layout.media_vocab_rect.width - 144.0).max(40.0),
                    height: layout.media_vocab_rect.height,
                },
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                if state.stt_vocabulary.is_empty() {
                    tokens.muted
                } else {
                    tokens.fg_emphasis
                },
                &state.locale,
            )?;
        }

        drop(grid_clip);
        if let Some(thumb) = grid.thumb {
            let active = matches!(state.active_drag, Some(ActiveDrag::MediaScroll { .. }))
                || hover.is_some_and(|(x, y)| grid.grab(x, y).is_some());
            let brush = self.make_brush(tokens.muted.with_alpha(if active { 0.85 } else { 0.44 }))?;
            self.fill_round(thumb, 2.0, &brush);
        }

        // Non-blocking STT progress pill on Media Stage when transcribing (`STT-7`)
        if state.stt_phase != crate::ui_model::SttPhase::Idle {
            let stt_bar = RectF {
                x: layout.media_import_btn.x,
                y: layout.media_search_rect.y - 26.0,
                width: layout.media_import_btn.width,
                height: 22.0,
            };
            let p_bg = self.make_brush(tokens.surface_2)?;
            let p_brd = self.make_brush(tokens.brand.with_alpha(0.5))?;
            self.fill_round(stt_bar, 6.0, &p_bg);
            self.stroke_round(stt_bar, 6.0, &p_brd, 1.0);
            let txt = format!(
                "{} · {:.0}%",
                if state.stt_progress_label.is_empty() {
                    "Transcribing…"
                } else {
                    &state.stt_progress_label
                },
                state.stt_progress_pct.clamp(0.0, 100.0)
            );
            self.draw_text(
                &txt,
                RectF { x: stt_bar.x + 10.0, y: stt_bar.y, width: stt_bar.width - 20.0, height: stt_bar.height },
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                FontFamilyKind::UiTabular,
                TextAlignKind::Natural,
                tokens.brand,
                &state.locale,
            )?;
        }

        // F10-1: Right-side Media Detail drawer when an asset card is selected
        if let Some(dp) = layout.media_detail_panel {
            self.fill_round(dp, 12.0, &surface_b);
            self.stroke_round(dp, 12.0, &border_hi_b, 1.0);
            if let Some(asset) = state
                .media_selected_asset_id
                .as_deref()
                .and_then(|aid| state.doc.assets.iter().find(|a| a.id == aid))
            {
                self.draw_text(
                    &asset.label,
                    RectF { x: dp.x + 14.0, y: dp.y + 14.0, width: dp.width - 56.0, height: 22.0 },
                    13.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    tokens.fg_emphasis,
                    &state.locale,
                )?;
                let dur_s = asset
                    .duration_sec
                    .map(format_timecode)
                    .unwrap_or_else(|| "—".into());
                let size_s = asset
                    .size_bytes
                    .map(crate::recordings_store::format_bytes_human)
                    .unwrap_or_else(|| "—".into());
                let res_s = asset
                    .video
                    .as_ref()
                    .map(|v| format!("{}×{} · {:.0} fps", v.width, v.height, v.fps))
                    .unwrap_or_else(|| format!("{:?}", asset.kind));
                let tr_opt = state
                    .doc
                    .transcripts
                    .iter()
                    .find(|t| t.asset_id == asset.id)
                    .or_else(|| state.doc.transcript.as_ref().filter(|t| t.asset_id == asset.id));
                let tr_status = if let Some(ref fail) = asset.transcription_failure {
                    format!("{} · {}", state.tr_bi("editor.mediaStage.transcriptionFailed", "Transcription failed", "Échec de la transcription"), fail.message)
                } else if let Some(tr) = tr_opt {
                    let lang = if tr.language.trim().is_empty() {
                        "auto"
                    } else {
                        tr.language.as_str()
                    };
                    let unit = if tr.words.len() == 1 {
                        state.tr_bi("editor.mediaStage.word", "word", "mot")
                    } else {
                        state.tr_bi("editor.mediaStage.words", "words", "mots")
                    };
                    format!("{} {unit} ({lang})", tr.words.len())
                } else {
                    state.tr_bi("editor.mediaStage.noTranscript", "No transcript", "Aucune transcription").into()
                };
                for (ri, (k, v)) in [
                    (state.tr_bi("editor.mediaStage.duration", "Duration", "Durée"), dur_s),
                    (state.tr_bi("editor.mediaStage.size", "Size", "Taille"), size_s),
                    (state.tr_bi("editor.mediaStage.media", "Media", "Média"), res_s),
                    (state.tr_bi("editor.mediaStage.transcript", "Transcript", "Transcription"), tr_status),
                ]
                .into_iter()
                .enumerate()
                {
                    let ry = dp.y + 50.0 + (ri as f32) * 24.0;
                    self.draw_text_ellipsized(
                        k,
                        RectF { x: dp.x + 14.0, y: ry, width: 82.0, height: 18.0 },
                        11.5,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.muted,
                        &state.locale,
                    )?;
                    self.draw_text_ellipsized(
                        &v,
                        RectF { x: dp.x + 98.0, y: ry, width: (dp.width - 112.0).max(40.0), height: 18.0 },
                        11.5,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        FontFamilyKind::UiTabular,
                        TextAlignKind::Trailing,
                        tokens.fg,
                        &state.locale,
                    )?;
                }
                if let Some(tr_rect) = layout.media_detail_transcript_rect {
                    let hdr_lbl = if state.locale.starts_with("fr") {
                        "Aperçu de la transcription"
                    } else {
                        "Transcript preview"
                    };
                    self.draw_text_ellipsized(
                        hdr_lbl,
                        RectF {
                            x: tr_rect.x,
                            y: tr_rect.y - 18.0,
                            width: tr_rect.width,
                            height: 16.0,
                        },
                        11.0,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        FontFamilyKind::Ui,
                        TextAlignKind::Natural,
                        tokens.muted,
                        &state.locale,
                    )?;
                    let box_bg = self.make_brush(tokens.surface_2)?;
                    let box_brd = self.make_brush(tokens.border)?;
                    self.fill_round(tr_rect, 8.0, &box_bg);
                    self.stroke_round(tr_rect, 8.0, &box_brd, 1.0);

                    let inner = RectF {
                        x: tr_rect.x + 10.0,
                        y: tr_rect.y + 8.0,
                        width: (tr_rect.width - 24.0).max(40.0),
                        height: (tr_rect.height - 16.0).max(16.0),
                    };
                    self.d2d_context.PushAxisAlignedClip(
                        &d2d_rect(RectF {
                            x: tr_rect.x + 2.0,
                            y: tr_rect.y + 2.0,
                            width: (tr_rect.width - 4.0).max(2.0),
                            height: (tr_rect.height - 4.0).max(2.0),
                        }),
                        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    );
                    let max_chars = ((inner.width / 6.6).floor() as usize).max(16);
                    let lines = state.media_detail_transcript_lines(&asset.id, max_chars);
                    let draw_res: Result<()> = (|| {
                        if !lines.is_empty() {
                            let line_h = 17.5_f32;
                            for (li, line) in lines.iter().enumerate() {
                                let ly = inner.y + (li as f32) * line_h
                                    - layout.media_detail_transcript_scroll_y;
                                if ly + line_h < tr_rect.y || ly > tr_rect.y + tr_rect.height {
                                    continue;
                                }
                                self.draw_text_ellipsized(
                                    line,
                                    RectF {
                                        x: inner.x,
                                        y: ly,
                                        width: inner.width,
                                        height: line_h,
                                    },
                                    11.5,
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                    FontFamilyKind::Ui,
                                    TextAlignKind::Natural,
                                    tokens.fg,
                                    &state.locale,
                                )?;
                            }
                        } else if let Some(ref fail) = asset.transcription_failure {
                            self.draw_text(
                                &fail.message,
                                inner,
                                11.5,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                tokens.danger,
                                &state.locale,
                            )?;
                        } else {
                            let empty_lbl = if state.locale.starts_with("fr") {
                                "Aucune transcription. Choisissez une langue puis cliquez sur Régénérer."
                            } else {
                                "No transcript yet. Pick a language and click Regenerate."
                            };
                            self.draw_text(
                                empty_lbl,
                                inner,
                                11.5,
                                DWRITE_FONT_WEIGHT_NORMAL,
                                FontFamilyKind::Ui,
                                TextAlignKind::Natural,
                                tokens.muted,
                                &state.locale,
                            )?;
                        }
                        Ok(())
                    })();
                    self.d2d_context.PopAxisAlignedClip();
                    draw_res?;

                    let max_scroll = (layout.media_detail_transcript_content_h - tr_rect.height).max(0.0);
                    if max_scroll > 0.5 {
                        let track_h = (tr_rect.height - 12.0).max(20.0);
                        let thumb_h = ((tr_rect.height / layout.media_detail_transcript_content_h)
                            * track_h)
                            .clamp(22.0, track_h);
                        let frac = (layout.media_detail_transcript_scroll_y / max_scroll).clamp(0.0, 1.0);
                        let thumb_r = RectF {
                            x: tr_rect.x + tr_rect.width - 7.0,
                            y: tr_rect.y + 6.0 + frac * (track_h - thumb_h),
                            width: 4.0,
                            height: thumb_h,
                        };
                        let thumb_b = self.make_brush(tokens.muted.with_alpha(0.45))?;
                        self.fill_round(thumb_r, 2.0, &thumb_b);
                    }
                }
                if state.stt_phase != crate::ui_model::SttPhase::Idle {
                    let bar_r = RectF {
                        x: dp.x + 14.0,
                        y: dp.y + dp.height - 34.0,
                        width: dp.width - 28.0,
                        height: 18.0,
                    };
                    let track_b = self.make_brush(tokens.surface_2)?;
                    self.fill_round(bar_r, 6.0, &track_b);
                    let fill_w = (bar_r.width * (state.stt_progress_pct / 100.0).clamp(0.05, 1.0)).max(6.0);
                    self.fill_round(RectF { width: fill_w, ..bar_r }, 6.0, &brand_b);
                }
            }
            self.draw_panel_controls(state, &layout.media_detail_controls)?;
        }
        Ok(())
    }

    unsafe fn draw_rec_stage(&self, state: &EditorPilotState, layout: &EditorLayout) -> Result<()> {
        let tokens = state.tokens();
        let hover = state.hover_point;
        let is_hov = |r: RectF| hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
        let is_pressed = |r: RectF| state.is_rect_pressed(r);
        let s1_b = self.make_brush(tokens.surface_1)?;
        let s2_b = self.make_brush(tokens.surface_2)?;
        let s3_b = self.make_brush(tokens.surface_3)?;
        let border_b = self.make_brush(tokens.border)?;
        let border_hi_b = self.make_brush(tokens.border_hi)?;
        let brand_b = self.make_brush(tokens.brand)?;
        let brand_lo_b = self.make_brush(tokens.brand_lo)?;
        let brand_press_b = self.make_brush(RgbaColor::from_hex(0x00734a, 1.0))?;
        let red_dot_b = self.make_brush(RgbaColor::from_hex(0xf87171, 1.0))?;
        let accent_on_b = self.make_brush(tokens.accent_on)?;
        let pv = layout.rec_preview_rect;

        // 1. Left 16:9 Source / Live Camera preview card (exact `08_mode_record.png` dark gradient)
        let pv_top = if tokens.mode == ThemeMode::Dark {
            RgbaColor::from_hex(0x16181e, 1.0)
        } else {
            RgbaColor::from_hex(0xe2e8f0, 1.0)
        };
        let pv_bot = if tokens.mode == ThemeMode::Dark {
            RgbaColor::from_hex(0x111319, 1.0)
        } else {
            RgbaColor::from_hex(0xcbd5e1, 1.0)
        };
        if let Some(lg) = self.make_linear_gradient_brush(
            D2D_POINT_2F { x: pv.x, y: pv.y },
            D2D_POINT_2F { x: pv.x, y: pv.y + pv.height },
            pv_top,
            pv_bot,
        ) {
            self.d2d_context.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_rect(pv),
                    radiusX: 16.0,
                    radiusY: 16.0,
                },
                &lg,
            );
        } else {
            self.fill_round(pv, 16.0, &s1_b);
        }
        let pv_brd = self.make_brush(if tokens.mode == ThemeMode::Dark {
            RgbaColor::from_hex(0xffffff, 0.09)
        } else {
            tokens.border
        })?;
        self.stroke_round(pv, 16.0, &pv_brd, 1.0);

        let source_text = if state.rec_source_chosen {
            state
                .rec_sources
                .get(state.rec_source_idx)
                .map(|s| s.label.as_str())
                .unwrap_or("Display 1")
        } else {
            state.tr("editor.rec.selectSource", "Choose what to record")
        };

        // Center content: live 30–60 FPS native MF camera stream (`__live_cam__`), falling back to PNG/placeholder
        if state.rec_camera {
            let mut drew_live_cam = false;
            {
                let mut cache = self.bitmap_cache.borrow_mut();
                if let Some(bmp) = cache.get_cached_bitmap("__live_cam__").cloned() {
                    cache.draw_fitted_frame(&self.d2d_context, &bmp, pv, 14.0, 0, true, true);
                    drew_live_cam = true;
                }
            }
            if !drew_live_cam {
                if let Some(ref bytes) = state.rec_camera_preview_png {
                    let mut cache = self.bitmap_cache.borrow_mut();
                    if let Some(bmp) = cache
                        .set_memory_png_bitmap(&self.d2d_context, "__rec_cam_preview__", bytes)
                        .cloned()
                    {
                        cache.draw_rounded_cover(&self.d2d_context, &bmp, pv, 14.0);
                        drew_live_cam = true;
                    }
                }
            }
            if !drew_live_cam {
                let cam_cx = pv.x + pv.width * 0.5;
                let cam_cy = pv.y + pv.height * 0.48;
                let glow_b = self.make_brush(tokens.brand.with_alpha(0.14))?;
                self.d2d_context.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cam_cx, y: cam_cy },
                        radiusX: 74.0,
                        radiusY: 74.0,
                    },
                    &glow_b,
                );
                let ring_b = self.make_brush(tokens.brand.with_alpha(0.55))?;
                self.d2d_context.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cam_cx, y: cam_cy },
                        radiusX: 58.0,
                        radiusY: 58.0,
                    },
                    &ring_b,
                    1.5,
                    None,
                );
                self.draw_vec_icon(VectorIcon::Camera, cam_cx, cam_cy - 6.0, 28.0, tokens.brand);
                let cam_lbl = if state.rec_camera_starting {
                    state.tr("editor.rec.startingCamera", "Starting camera…")
                } else {
                    state
                        .rec_cam_devices
                        .get(state.rec_cam_device_idx)
                        .map(String::as_str)
                        .unwrap_or("No camera found")
                };
                self.draw_text(
                    cam_lbl,
                    RectF {
                        x: pv.x + 24.0,
                        y: cam_cy + 70.0,
                        width: pv.width - 48.0,
                        height: 22.0,
                    },
                    13.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Center,
                    tokens.fg_emphasis,
                    &state.locale,
                )?;
            }
        } else {
            let mid_x = pv.x + pv.width * 0.5;
            let mid_y = pv.y + pv.height * 0.5;
            self.draw_vec_icon(
                VectorIcon::MonitorSmartphone,
                mid_x,
                mid_y - 26.0,
                26.0,
                tokens.muted.with_alpha(0.75),
            );
            self.draw_text(
                source_text,
                RectF {
                    x: pv.x + 24.0,
                    y: mid_y - 4.0,
                    width: pv.width - 48.0,
                    height: 22.0,
                },
                14.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                tokens.fg_emphasis,
                &state.locale,
            )?;
            self.draw_text(
                state.tr(
                    "editor.rec.turnOnCameraHint",
                    "Turn on the camera for a live preview",
                ),
                RectF {
                    x: pv.x + 24.0,
                    y: mid_y + 20.0,
                    width: pv.width - 48.0,
                    height: 20.0,
                },
                12.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                FontFamilyKind::Ui,
                TextAlignKind::Center,
                tokens.muted,
                &state.locale,
            )?;
        }

        // Top-left frosted glass source pill drawn ON TOP of live camera feed (clickable -> SourceModal)
        let source_pill = layout.rec_source_pill;
        let pill_bg = self.make_brush(if is_pressed(source_pill) {
            RgbaColor::from_hex(0x141720, 0.96)
        } else if is_hov(source_pill) {
            RgbaColor::from_hex(0x232734, 0.92)
        } else {
            RgbaColor::from_hex(0x181b24, 0.84)
        })?;
        let pill_brd = self.make_brush(RgbaColor::from_hex(0xffffff, 0.12))?;
        self.fill_round(source_pill, 15.0, &pill_bg);
        self.stroke_round(source_pill, 15.0, &pill_brd, 1.0);
        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: source_pill.x + 14.0,
                    y: source_pill.y + source_pill.height * 0.5,
                },
                radiusX: 3.5,
                radiusY: 3.5,
            },
            if state.rec_source_chosen { &brand_b } else { &red_dot_b },
        );
        self.draw_text(
            source_text,
            RectF {
                x: source_pill.x + 25.0,
                y: source_pill.y,
                width: (source_pill.width - 34.0).max(40.0),
                height: source_pill.height,
            },
            12.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            RgbaColor::from_hex(0xe8ebf1, 1.0),
            &state.locale,
        )?;

        // Bottom-left frosted Mic VU pill ONLY when Microphone is On (matching `S04/step_04`)
        if state.rec_mic {
            let vu_pill = RectF {
                x: pv.x + 14.0,
                y: pv.y + pv.height - 42.0,
                width: 176.0,
                height: 28.0,
            };
            self.fill_round(vu_pill, 14.0, &pill_bg);
            self.stroke_round(vu_pill, 14.0, &pill_brd, 1.0);
            self.draw_vec_icon(
                VectorIcon::Mic,
                vu_pill.x + 16.0,
                vu_pill.y + vu_pill.height * 0.5,
                13.5,
                tokens.brand,
            );
            let bar_r = RectF {
                x: vu_pill.x + 30.0,
                y: vu_pill.y + 11.0,
                width: vu_pill.width - 44.0,
                height: 6.0,
            };
            self.fill_round(bar_r, 3.0, &s2_b);
            let lvl = state.rec_mic_level.clamp(0.12, 1.0);
            self.fill_round(
                RectF {
                    x: bar_r.x,
                    y: bar_r.y,
                    width: (bar_r.width * lvl).max(6.0),
                    height: bar_r.height,
                },
                3.0,
                &brand_b,
            );
        }

        if let Some(rem) = state.rec_countdown_remaining {
            let badge = RectF {
                x: pv.x + (pv.width - 78.0) * 0.5,
                y: pv.y + (pv.height - 78.0) * 0.5,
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

        // 2. Right pre-flight settings card (`.recPanel` — `360×700`, `r=16`, `--surface-1`)
        self.fill_round(layout.rec_settings_card, 16.0, &s1_b);
        self.stroke_round(layout.rec_settings_card, 16.0, &border_b, 1.0);
        self.draw_panel_controls(state, &layout.inspector_controls)?;

        // Toggle row matching macOS/Linux Record settings card: `+ Add to current project [ON/OFF]`
        let add_row = layout.rec_add_to_project_btn;
        let add_hov = is_hov(add_row);
        let add_on = state.rec_add_to_current_project;
        if is_pressed(add_row) {
            self.fill_round(add_row, 8.0, &s3_b);
        } else if add_hov {
            self.fill_round(add_row, 8.0, &s2_b);
        }
        let add_cy = add_row.y + add_row.height * 0.5;
        self.draw_vec_icon(
            VectorIcon::Plus,
            add_row.x + 9.0,
            add_cy,
            16.5,
            if add_on { tokens.brand } else { tokens.muted },
        );
        let add_txt = state.tr_bi(
            "editor.rec.addToProject",
            "Add to current project",
            "Ajouter à ce projet",
        );
        let sw_w = 36.0_f32;
        let sw_h = 20.0_f32;
        let sw_r = RectF {
            x: add_row.x + add_row.width - sw_w - 4.0,
            y: add_cy - sw_h * 0.5,
            width: sw_w,
            height: sw_h,
        };
        self.draw_text_ellipsized(
            add_txt,
            RectF {
                x: add_row.x + 28.0,
                y: add_row.y,
                width: (sw_r.x - (add_row.x + 36.0)).max(40.0),
                height: add_row.height,
            },
            13.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            tokens.fg_emphasis,
            &state.locale,
        )?;
        self.fill_round(sw_r, sw_h * 0.5, if add_on { &brand_b } else { &s3_b });
        if !add_on {
            self.stroke_round(sw_r, sw_h * 0.5, &border_hi_b, 1.0);
        }
        let knob_d = sw_h - 4.0;
        let knob_x = if add_on {
            sw_r.x + sw_r.width - knob_d - 2.0
        } else {
            sw_r.x + 2.0
        };
        let knob_b = self.make_brush(RgbaColor::from_hex(0xffffff, 0.98))?;
        self.fill_round(
            RectF {
                x: knob_x,
                y: sw_r.y + 2.0,
                width: knob_d,
                height: knob_d,
            },
            knob_d * 0.5,
            &knob_b,
        );

        // Record footer with a centered indicator and localized action.
        let can_btn = layout.rec_cancel_btn;
        self.fill_round(
            can_btn,
            12.0,
            if is_pressed(can_btn) {
                &s3_b
            } else if is_hov(can_btn) {
                &s2_b
            } else {
                &s1_b
            },
        );
        self.stroke_round(can_btn, 12.0, &border_hi_b, 1.0);
        self.draw_text(
            state.tr("editor.rec.cancel", "Cancel"),
            can_btn,
            13.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            tokens.fg_2,
            &state.locale,
        )?;

        let start_btn = layout.rec_new_recording_btn;
        self.fill_round(
            start_btn,
            12.0,
            if is_pressed(start_btn) {
                &brand_press_b
            } else if is_hov(start_btn) {
                &brand_lo_b
            } else {
                &brand_b
            },
        );
        if state.accessibility.prefers_opaque() {
            let hc_b = self.make_brush(match tokens.mode {
                ThemeMode::Dark => RgbaColor::from_hex(0xd4dbe6, 1.0),
                ThemeMode::Light => RgbaColor::from_hex(0x0f172a, 1.0),
            })?;
            self.stroke_round(start_btn, 12.0, &hc_b, 1.5);
        }
        let start_txt = state.tr("editor.rec.startRecording", "Start recording");
        let start_w = self.measure_text_width(
            start_txt,
            14.0,
            DWRITE_FONT_WEIGHT_BOLD,
            FontFamilyKind::Ui,
            &state.locale,
        );
        let start_sx = start_btn.x + ((start_btn.width - (start_w + 16.0)) * 0.5).max(12.0);
        self.d2d_context.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: start_sx + 4.5,
                    y: start_btn.y + start_btn.height * 0.5,
                },
                radiusX: 4.5,
                radiusY: 4.5,
            },
            &accent_on_b,
        );
        self.draw_text(
            start_txt,
            RectF {
                x: start_sx + 16.0,
                y: start_btn.y,
                width: start_btn.x + start_btn.width - start_sx - 24.0,
                height: start_btn.height,
            },
            14.0,
            DWRITE_FONT_WEIGHT_BOLD,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            tokens.accent_on,
            &state.locale,
        )?;

        self.draw_text(
            state.tr(
                "editor.rec.startRecordingHint",
                "Opens the recording bar and closes this editor window.",
            ),
            RectF {
                x: layout.stage.x + 20.0,
                y: start_btn.y + start_btn.height + 8.0,
                width: layout.stage.width - 40.0,
                height: 20.0,
            },
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            FontFamilyKind::Ui,
            TextAlignKind::Center,
            tokens.muted,
            &state.locale,
        )?;
        Ok(())
    }

    pub(crate) unsafe fn make_linear_gradient_brush(
        &self,
        start: D2D_POINT_2F,
        end: D2D_POINT_2F,
        left_col: RgbaColor,
        right_col: RgbaColor,
    ) -> Option<ID2D1LinearGradientBrush> {
        self.make_multi_gradient_brush(start, end, &[(0.0, left_col), (1.0, right_col)])
    }

    pub(crate) unsafe fn make_multi_gradient_brush(
        &self,
        start: D2D_POINT_2F,
        end: D2D_POINT_2F,
        stops_in: &[(f32, RgbaColor)],
    ) -> Option<ID2D1LinearGradientBrush> {
        if let Some(key) = GradientBrushKey::from_stops(stops_in) {
            if let Some(cached) = self.linear_gradient_cache.borrow_mut().get(&key) {
                cached.SetStartPoint(start);
                cached.SetEndPoint(end);
                return Some(cached);
            }
            let rt: ID2D1RenderTarget = self.d2d_context.cast().ok()?;
            let mut stops = [D2D1_GRADIENT_STOP::default(); 8];
            let n = stops_in.len();
            for (i, &(pos, col)) in stops_in.iter().enumerate() {
                stops[i] = D2D1_GRADIENT_STOP {
                    position: pos,
                    color: D2D1_COLOR_F {
                        r: col.r,
                        g: col.g,
                        b: col.b,
                        a: col.a,
                    },
                };
            }
            let stop_col = rt
                .CreateGradientStopCollection(&stops[..n], D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .ok()?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: start,
                endPoint: end,
            };
            let brush = rt.CreateLinearGradientBrush(&props, None, &stop_col).ok()?;
            self.linear_gradient_cache
                .borrow_mut()
                .insert(key, brush.clone());
            return Some(brush);
        }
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

    pub(crate) unsafe fn draw_vec_icon(
        &self,
        icon: VectorIcon,
        cx: f32,
        cy: f32,
        size: f32,
        color: RgbaColor,
    ) {
        if let Ok(brush) = self.make_brush(color) {
            self.icon_cache.borrow_mut().draw_cached(
                &self.d2d_context,
                &self.d2d_factory,
                self.stroke_style.as_ref(),
                icon,
                cx,
                cy,
                size,
                &brush,
                false,
            );
        }
    }

    pub(crate) unsafe fn draw_vec_icon_filled(
        &self,
        icon: VectorIcon,
        cx: f32,
        cy: f32,
        size: f32,
        color: RgbaColor,
    ) {
        if let Ok(brush) = self.make_brush(color) {
            self.icon_cache.borrow_mut().draw_cached(
                &self.d2d_context,
                &self.d2d_factory,
                self.stroke_style.as_ref(),
                icon,
                cx,
                cy,
                size,
                &brush,
                true,
            );
        }
    }

    pub(crate) unsafe fn fill_round(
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

    pub(crate) unsafe fn stroke_round(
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

    /// Pixel-snapped 1px inner border matching CSS `border: 1px solid ...; box-sizing: border-box`
    /// without subpixel half-alpha bleeding across two pixel rows.
    pub(crate) unsafe fn stroke_round_crisp(
        &self,
        r: RectF,
        radius: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let inset = RectF {
            x: r.x.round() + 0.5,
            y: r.y.round() + 0.5,
            width: (r.width.round() - 1.0).max(1.0),
            height: (r.height.round() - 1.0).max(1.0),
        };
        let rad = (radius - 0.5).max(0.0);
        self.d2d_context.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: d2d_rect(inset),
                radiusX: rad,
                radiusY: rad,
            },
            brush,
            1.0,
            None,
        );
    }

    /// Paint a Fluent 2 translucent (or accessibility-opaque) floating Direct2D surface
    /// with optional top highlight sheen and crisp 1px directional top specular border.
    pub(crate) unsafe fn draw_fluent_surface(
        &self,
        r: RectF,
        radius: f32,
        surface: &FluentSurfaceSpec,
    ) -> Result<()> {
        if r.width <= 0.5 || r.height <= 0.5 {
            return Ok(());
        }
        let rad = radius.min(r.width * 0.5).min(r.height * 0.5).max(0.0);
        let rr = D2D1_ROUNDED_RECT {
            rect: d2d_rect(r),
            radiusX: rad,
            radiusY: rad,
        };
        let top_pt = D2D_POINT_2F { x: r.x, y: r.y };
        let bot_pt = D2D_POINT_2F {
            x: r.x,
            y: r.y + r.height,
        };

        if surface.opaque {
            let solid = self.make_brush(surface.fill_top)?;
            self.d2d_context.FillRoundedRectangle(&rr, &solid);
        } else if let Some(fill_grad) =
            self.make_linear_gradient_brush(top_pt, bot_pt, surface.fill_top, surface.fill_bot)
        {
            self.d2d_context.FillRoundedRectangle(&rr, &fill_grad);
        } else {
            let solid = self.make_brush(surface.fill_bot)?;
            self.d2d_context.FillRoundedRectangle(&rr, &solid);
        }

        if surface.draw_sheen && surface.sheen_top.a > 0.001 {
            let stop = surface.sheen_stop.clamp(0.05, 1.0);
            if let Some(sheen_grad) = self.make_multi_gradient_brush(
                top_pt,
                bot_pt,
                &[
                    (0.0, surface.sheen_top),
                    (stop, RgbaColor::from_hex(0xffffff, 0.0)),
                ],
            ) {
                self.d2d_context.FillRoundedRectangle(&rr, &sheen_grad);
            }
        }

        let half_w = surface.border_width * 0.5;
        let inset = RectF {
            x: r.x.round() + half_w,
            y: r.y.round() + half_w,
            width: (r.width.round() - surface.border_width).max(1.0),
            height: (r.height.round() - surface.border_width).max(1.0),
        };
        let brd_rr = D2D1_ROUNDED_RECT {
            rect: d2d_rect(inset),
            radiusX: (rad - half_w).max(0.0),
            radiusY: (rad - half_w).max(0.0),
        };
        if surface.opaque {
            let brd = self.make_brush(surface.border_top)?;
            self.d2d_context
                .DrawRoundedRectangle(&brd_rr, &brd, surface.border_width, None);
        } else if let Some(brd_grad) = self.make_multi_gradient_brush(
            top_pt,
            bot_pt,
            &[
                (0.0, surface.border_top),
                (0.28, surface.border_mid),
                (1.0, surface.border_bot),
            ],
        ) {
            self.d2d_context
                .DrawRoundedRectangle(&brd_rr, &brd_grad, surface.border_width, None);
        } else {
            let brd = self.make_brush(surface.border_mid)?;
            self.d2d_context
                .DrawRoundedRectangle(&brd_rr, &brd, surface.border_width, None);
        }
        Ok(())
    }

    /// Draw a crisp 1px (or 1.5px high-contrast) Fluent 2 directional top-specular hairline border
    /// around editor floating popovers, inspector cards, dropdowns, and modal dialogs.
    pub(crate) unsafe fn stroke_fluent_specular_border(
        &self,
        r: RectF,
        radius: f32,
        tokens: &ThemeTokens,
        prefs: AccessibilityPrefs,
        elevated: bool,
    ) -> Result<()> {
        if r.width <= 1.0 || r.height <= 1.0 {
            return Ok(());
        }
        let (top, mid, bot, width) = resolve_fluent_specular_border(tokens, prefs, elevated);
        let half_w = width * 0.5;
        let inset = RectF {
            x: r.x.round() + half_w,
            y: r.y.round() + half_w,
            width: (r.width.round() - width).max(1.0),
            height: (r.height.round() - width).max(1.0),
        };
        let rad = (radius - half_w).max(0.0);
        let rr = D2D1_ROUNDED_RECT {
            rect: d2d_rect(inset),
            radiusX: rad,
            radiusY: rad,
        };
        if prefs.prefers_opaque() {
            let brd = self.make_brush(top)?;
            self.d2d_context.DrawRoundedRectangle(&rr, &brd, width, None);
        } else if let Some(grad) = self.make_multi_gradient_brush(
            D2D_POINT_2F { x: r.x, y: r.y },
            D2D_POINT_2F {
                x: r.x,
                y: r.y + r.height,
            },
            &[(0.0, top), (0.35, mid), (1.0, bot)],
        ) {
            self.d2d_context.DrawRoundedRectangle(&rr, &grad, width, None);
        } else {
            let brd = self.make_brush(mid)?;
            self.d2d_context.DrawRoundedRectangle(&rr, &brd, width, None);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn draw_text_ellipsized(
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
        // `ellipsized = true` uses a dedicated cache key and applies the cached
        // `IDWriteInlineObject` trimming sign ONCE at layout creation (`WIN-P0-3`).
        let (layout, _) = self.get_or_create_styled_text_layout(
            text,
            locale,
            font_size,
            weight,
            family,
            align,
            TextWrapMode::SingleLineCenter,
            rect.width,
            rect.height,
            true,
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
    pub(crate) unsafe fn draw_text(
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
    pub(crate) unsafe fn draw_text_wrapped_aligned(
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
    pub(crate) unsafe fn draw_text_wrapped_center(
        &self,
        text: &str,
        rect: RectF,
        font_size: f32,
        weight: DWRITE_FONT_WEIGHT,
        color: RgbaColor,
        locale: &str,
    ) -> Result<()> {
        self.draw_text_wrapped_aligned(
            text,
            rect,
            font_size,
            weight,
            FontFamilyKind::Ui,
            TextAlignKind::Natural,
            color,
            locale,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn draw_text_wrapped_top(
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
            TextWrapMode::WrapTop,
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
    fn get_or_create_text_format(
        &self,
        locale: &str,
        font_size: f32,
        weight: DWRITE_FONT_WEIGHT,
        family: FontFamilyKind,
    ) -> Result<(IDWriteTextFormat, Option<IDWriteInlineObject>, bool, bool)> {
        let rtl = is_rtl_locale(locale);
        let use_tabular = matches!(family, FontFamilyKind::UiTabular | FontFamilyKind::Mono);
        let key = TextFormatKey {
            family,
            weight: weight.0,
            size_tenths: (font_size * 10.0).round().max(10.0) as u32,
            rtl,
            locale: locale.to_string(),
        };
        if let Some((fmt, sign)) = self.text_format_cache.borrow().get(&key) {
            return Ok((fmt.clone(), sign.clone(), rtl, use_tabular));
        }
        let wide_locale: Vec<u16> = locale.encode_utf16().chain(Some(0)).collect();
        let (font_name, font_collection) = match family {
            FontFamilyKind::Ui | FontFamilyKind::UiTabular => {
                if let Some(bf) = self.bundled_fonts.as_ref() {
                    if rtl && bf.has_vazirmatn {
                        (w!("Vazirmatn"), Some(bf.collection()))
                    } else if bf.has_geist {
                        (w!("Geist"), Some(bf.collection()))
                    } else {
                        (w!("Segoe UI"), None)
                    }
                } else {
                    (w!("Segoe UI"), None)
                }
            }
            FontFamilyKind::Mono => {
                if let Some(bf) = self.bundled_fonts.as_ref().filter(|bf| bf.has_geist_mono) {
                    (w!("Geist Mono"), Some(bf.collection()))
                } else {
                    (w!("Consolas"), None)
                }
            }
        };
        let format: IDWriteTextFormat = unsafe {
            self.dwrite_factory.CreateTextFormat(
                font_name,
                font_collection,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font_size,
                PCWSTR(wide_locale.as_ptr()),
            )
        }?;
        // Pre-cache one `CreateEllipsisTrimmingSign` COM object per `TextFormat` (`WIN-P0-3`).
        let ellipsis_sign = unsafe { self.dwrite_factory.CreateEllipsisTrimmingSign(&format).ok() };
        let mut fc = self.text_format_cache.borrow_mut();
        if fc.len() >= 128 {
            fc.clear();
        }
        fc.insert(key, (format.clone(), ellipsis_sign.clone()));
        Ok((format, ellipsis_sign, rtl, use_tabular))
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
        let (layout, _) = self.get_or_create_styled_text_layout(
            text, locale, font_size, weight, family, align, wrap_mode, max_w, max_h, false,
        )?;
        Ok(layout)
    }

    fn editable_text_layout(
        &self,
        text: &str,
        locale: &str,
        geom: EditableTextBoxGeometry,
    ) -> Result<IDWriteTextLayout> {
        let family = if geom.monospace {
            FontFamilyKind::Mono
        } else {
            FontFamilyKind::Ui
        };
        let weight = if geom.monospace {
            DWRITE_FONT_WEIGHT_MEDIUM
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        let wrap = if geom.multiline {
            TextWrapMode::WrapTop
        } else {
            TextWrapMode::SingleLineCenter
        };
        self.create_styled_text_layout(
            text,
            locale,
            geom.font_size,
            weight,
            family,
            TextAlignKind::Natural,
            wrap,
            geom.inner_rect.width.max(16.0),
            geom.inner_rect.height.max(16.0),
        )
    }

    /// DirectWrite pixel-accurate mouse hit-test inside any native `<input>` / `<textarea>`,
    /// returning the exact UTF-8 character index under client coordinates `(px, py)`.
    pub fn hit_test_text_box(
        &self,
        text: &str,
        locale: &str,
        geom: EditableTextBoxGeometry,
        px: f32,
        py: f32,
    ) -> usize {
        if text.is_empty() {
            return 0;
        }
        let Ok(tl) = self.editable_text_layout(text, locale, geom) else {
            return text.chars().count();
        };
        let mut is_trailing = BOOL(0);
        let mut is_inside = BOOL(0);
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        let lx = px - geom.inner_rect.x;
        let ly = py - geom.inner_rect.y;
        let hr = unsafe {
            tl.HitTestPoint(lx, ly, &mut is_trailing, &mut is_inside, &mut metrics)
        };
        if hr.is_err() {
            return text.chars().count();
        }
        let u16_pos = metrics.textPosition + u32::from(is_trailing.as_bool());
        utf16_offset_to_char_idx(text, u16_pos)
    }

    /// Move caret one visual wrapped line up (`delta_lines = -1`) or down (`delta_lines = 1`)
    /// inside a multi-line textarea using DirectWrite's exact layout metrics.
    pub fn move_caret_vertical(
        &self,
        text: &str,
        locale: &str,
        geom: EditableTextBoxGeometry,
        caret_char: usize,
        delta_lines: i32,
    ) -> usize {
        let total = text.chars().count();
        if total == 0 {
            return 0;
        }
        let Ok(tl) = self.editable_text_layout(text, locale, geom) else {
            return if delta_lines < 0 { 0 } else { total };
        };
        let u16_pos = char_idx_to_utf16_offset(text, caret_char.min(total));
        let mut cx = 0.0_f32;
        let mut cy = 0.0_f32;
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        if unsafe { tl.HitTestTextPosition(u16_pos, false, &mut cx, &mut cy, &mut metrics) }
            .is_err()
        {
            return caret_char.min(total);
        }
        let step_h = metrics.height.max(geom.font_size * 1.25);
        let target_y = cy + (delta_lines as f32) * step_h + step_h * 0.35;
        if target_y < 0.0 {
            return 0;
        }
        let mut is_trailing = BOOL(0);
        let mut is_inside = BOOL(0);
        let mut hit = DWRITE_HIT_TEST_METRICS::default();
        if unsafe { tl.HitTestPoint(cx, target_y, &mut is_trailing, &mut is_inside, &mut hit) }
            .is_err()
        {
            return caret_char.min(total);
        }
        let new_u16 = hit.textPosition + u32::from(is_trailing.as_bool());
        utf16_offset_to_char_idx(text, new_u16)
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_editable_text_box(
        &self,
        state: &EditorPilotState,
        geom: EditableTextBoxGeometry,
        text: &str,
        placeholder: &str,
        focused: bool,
        text_col: RgbaColor,
        placeholder_col: RgbaColor,
        tokens: &crate::theme::ThemeTokens,
    ) -> Result<()> {
        let inner = geom.inner_rect;
        if text.is_empty() {
            if !placeholder.is_empty() {
                if let Ok(tl) = self.editable_text_layout(placeholder, &state.locale, geom) {
                    let pb = self.make_brush(placeholder_col)?;
                    self.d2d_context.DrawTextLayout(
                        D2D_POINT_2F { x: inner.x, y: inner.y },
                        &tl,
                        &pb,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    );
                }
            }
            if focused {
                let blink_on = (state.text_blink_epoch.elapsed().as_millis() / 530).is_multiple_of(2);
                if blink_on {
                    let caret_h = (geom.font_size * 1.35).min(inner.height.max(12.0));
                    let cy0 = if geom.multiline {
                        inner.y
                    } else {
                        inner.y + (inner.height - caret_h) * 0.5
                    };
                    let cb = self.make_brush(tokens.brand)?;
                    let caret_x = Self::empty_text_box_caret_x(inner, &state.locale);
                    self.d2d_context.DrawLine(
                        D2D_POINT_2F { x: caret_x, y: cy0 },
                        D2D_POINT_2F { x: caret_x, y: cy0 + caret_h },
                        &cb,
                        1.6,
                        None,
                    );
                }
            }
            return Ok(());
        }

        let tl = self.editable_text_layout(text, &state.locale, geom)?;

        // 1. Crisp selection highlight rectangles via DirectWrite `HitTestTextRange`
        if focused {
            if let Some((lo, hi)) = state.text_sel_range() {
                let u16_lo = char_idx_to_utf16_offset(text, lo);
                let u16_hi = char_idx_to_utf16_offset(text, hi);
                if u16_hi > u16_lo {
                    let mut count = 0_u32;
                    let _ = tl.HitTestTextRange(u16_lo, u16_hi - u16_lo, 0.0, 0.0, None, &mut count);
                    if count > 0 {
                        let mut ranges = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
                        if tl
                            .HitTestTextRange(
                                u16_lo,
                                u16_hi - u16_lo,
                                0.0,
                                0.0,
                                Some(&mut ranges),
                                &mut count,
                            )
                            .is_ok()
                        {
                            let sel_b = self.make_brush(tokens.brand.with_alpha(0.32))?;
                            for m in &ranges[..(count as usize).min(ranges.len())] {
                                let rx = (inner.x + m.left).max(inner.x);
                                let ry = (inner.y + m.top).max(inner.y);
                                let rx2 = (inner.x + m.left + m.width)
                                    .min(inner.x + inner.width);
                                let ry2 = (inner.y + m.top + m.height)
                                    .min(inner.y + inner.height);
                                if rx2 > rx && ry2 > ry {
                                    self.fill_round(
                                        RectF {
                                            x: rx,
                                            y: ry,
                                            width: (rx2 - rx).max(2.0),
                                            height: (ry2 - ry).max(2.0),
                                        },
                                        3.0,
                                        &sel_b,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        // 2. Render actual text cleanly (no fake `|` suffix!)
        let tb = self.make_brush(text_col)?;
        self.d2d_context.DrawTextLayout(
            D2D_POINT_2F { x: inner.x, y: inner.y },
            &tl,
            &tb,
            D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
        );

        // 3. Pixel-exact blinking DirectWrite caret
        if focused {
            let blink_on = (state.text_blink_epoch.elapsed().as_millis() / 530).is_multiple_of(2);
            if blink_on {
                let caret_u16 = char_idx_to_utf16_offset(text, state.text_caret_clamped());
                let mut cx = 0.0_f32;
                let mut cy = 0.0_f32;
                let mut m = DWRITE_HIT_TEST_METRICS::default();
                if tl
                    .HitTestTextPosition(caret_u16, false, &mut cx, &mut cy, &mut m)
                    .is_ok()
                {
                    let px = (inner.x + cx).clamp(inner.x + 0.5, inner.x + inner.width - 1.0);
                    let py0 = (inner.y + cy).clamp(inner.y, inner.y + inner.height - 2.0);
                    let py1 = (py0 + m.height.max(geom.font_size * 1.25))
                        .min(inner.y + inner.height);
                    let cb = self.make_brush(tokens.brand)?;
                    self.d2d_context.DrawLine(
                        D2D_POINT_2F { x: px, y: py0 },
                        D2D_POINT_2F { x: px, y: py1 },
                        &cb,
                        1.6,
                        None,
                    );
                }
            }
        }
        Ok(())
    }

    /// Resolve physical left/right caption anchor alignment for DirectWrite's logical
    /// `TextAlignKind` so `"left"` stays physically left and `"right"` stays physically right
    /// even when the UI locale is RTL.
    pub(crate) fn caption_anchor_text_align(anchor_h: &str, locale: &str) -> TextAlignKind {
        let rtl = is_rtl_locale(locale);
        match anchor_h {
            "left" => {
                if rtl {
                    TextAlignKind::Trailing
                } else {
                    TextAlignKind::Natural
                }
            }
            "right" => {
                if rtl {
                    TextAlignKind::Natural
                } else {
                    TextAlignKind::Trailing
                }
            }
            _ => TextAlignKind::Center,
        }
    }

    /// X coordinate of the blinking caret when an editable text box is empty: left edge for
    /// LTR locales and right reading edge for RTL locales (matching DirectWrite `Natural`).
    pub(crate) fn empty_text_box_caret_x(inner: RectF, locale: &str) -> f32 {
        if is_rtl_locale(locale) {
            (inner.x + inner.width - 1.0).max(inner.x + 0.5)
        } else {
            inner.x + 0.5
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn get_or_create_styled_text_layout(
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
        ellipsized: bool,
    ) -> Result<(IDWriteTextLayout, f32)> {
        let rtl = is_rtl_locale(locale);
        let size_tenths = (font_size * 10.0).round().max(10.0) as u32;
        let max_w_px = max_w.max(1.0).round() as i32;
        let max_h_px = max_h.max(1.0).round() as i32;
        let hash = TextLayoutKey::hash_borrowed(
            text,
            family,
            weight.0,
            size_tenths,
            rtl,
            locale,
            align,
            wrap_mode,
            max_w_px,
            max_h_px,
            ellipsized,
        );
        if let Some(hit) = self.text_layout_cache.borrow_mut().get_borrowed(
            hash,
            text,
            family,
            weight.0,
            size_tenths,
            rtl,
            locale,
            align,
            wrap_mode,
            max_w_px,
            max_h_px,
            ellipsized,
        ) {
            return Ok(hit);
        }

        let (format, ellipsis_sign, rtl, use_tabular) =
            self.get_or_create_text_format(locale, font_size, weight, family)?;
        let wide_text: Vec<u16> = text.encode_utf16().collect();
        let layout: IDWriteTextLayout = unsafe {
            self.dwrite_factory
                .CreateTextLayout(&wide_text, &format, max_w.max(1.0), max_h.max(1.0))
        }?;

        if use_tabular && !wide_text.is_empty() {
            if let Some(typo) = self
                .bundled_fonts
                .as_ref()
                .and_then(|bf| bf.tabular_typography.as_ref())
            {
                let _ = unsafe {
                    layout.SetTypography(
                        typo,
                        DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: wide_text.len() as u32,
                        },
                    )
                };
            }
        }
        unsafe {
            layout.SetReadingDirection(if rtl {
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            } else {
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            })?;
            // DirectWrite alignment is already logical relative to reading direction:
            // under DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, LEADING is the right edge
            // and TRAILING is the left edge.
            let text_align = match align {
                TextAlignKind::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                TextAlignKind::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
                TextAlignKind::Natural => DWRITE_TEXT_ALIGNMENT_LEADING,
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
            if ellipsized {
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                if let Some(ref sign) = ellipsis_sign {
                    let _ = layout.SetTrimming(&trimming, sign);
                }
            }
        }
        let mut metrics = DWRITE_TEXT_METRICS::default();
        let measured_w = if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
            metrics.widthIncludingTrailingWhitespace.max(metrics.width)
        } else {
            (text.chars().count() as f32) * font_size * 0.56
        };
        let layout_key = TextLayoutKey {
            text: text.to_string(),
            family,
            weight: weight.0,
            size_tenths,
            rtl,
            locale: locale.to_string(),
            align,
            wrap: wrap_mode,
            max_w_px,
            max_h_px,
            ellipsized,
        };
        self.text_layout_cache
            .borrow_mut()
            .insert(hash, layout_key, layout.clone(), measured_w);
        Ok((layout, measured_w))
    }

    pub(crate) fn measure_text_width(
        &self,
        text: &str,
        font_size: f32,
        weight: DWRITE_FONT_WEIGHT,
        family: FontFamilyKind,
        locale: &str,
    ) -> f32 {
        match self.get_or_create_styled_text_layout(
            text,
            locale,
            font_size,
            weight,
            family,
            TextAlignKind::Natural,
            TextWrapMode::SingleLineCenter,
            2048.0,
            64.0,
            false,
        ) {
            Ok((_, w)) => w,
            Err(_) => (text.chars().count() as f32) * font_size * 0.56,
        }
    }

    /// Measure multi-line wrapped text `(width, height)` inside `(max_w, max_h)` using DirectWrite
    /// `IDWriteTextLayout` (`WrapCenter`) and `DWRITE_TEXT_METRICS`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn measure_wrapped_text_box(
        &self,
        text: &str,
        font_size: f32,
        weight: DWRITE_FONT_WEIGHT,
        family: FontFamilyKind,
        align: TextAlignKind,
        locale: &str,
        max_w: f32,
        max_h: f32,
    ) -> (f32, f32) {
        let clamp_w = max_w.max(1.0);
        let clamp_h = max_h.max(1.0);
        if let Ok(layout) = self.create_styled_text_layout(
            text,
            locale,
            font_size,
            weight,
            family,
            align,
            TextWrapMode::WrapCenter,
            clamp_w,
            clamp_h,
        ) {
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
                let mw = metrics.widthIncludingTrailingWhitespace.max(metrics.width);
                let mh = metrics.height;
                return (mw, mh);
            }
        }
        let approx_w = (text.chars().count() as f32) * font_size * 0.56;
        let lines = (approx_w / clamp_w).ceil().max(1.0);
        (approx_w.min(clamp_w), (lines * font_size * 1.35).min(clamp_h))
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
        self.render_to_bgra_pixels_with_mode(width, height, dpi, state, false)
    }

    pub fn render_to_bgra_pixels_with_mode(
        &self,
        width: u32,
        height: u32,
        dpi: f32,
        state: &EditorPilotState,
        use_async_video: bool,
    ) -> Result<(Vec<u8>, EditorLayout)> {
        let w = width.max(2);
        let h = height.max(2);
        let scale = (dpi / 96.0).max(1.0);
        let layout = compute_editor_layout(state, w as f32 / scale, h as f32 / scale);
        let out = self.render_to_bgra_pixels_with_cached_layout(
            w,
            h,
            dpi,
            state,
            &layout,
            use_async_video,
        )?;
        Ok((out, layout))
    }

    pub(crate) fn render_to_bgra_pixels_with_cached_layout(
        &self,
        width: u32,
        height: u32,
        dpi: f32,
        state: &EditorPilotState,
        layout: &EditorLayout,
        use_async_video: bool,
    ) -> Result<Vec<u8>> {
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
        let mut rtv = None;
        unsafe {
            self.d3d_device
                .CreateRenderTargetView(&rt_tex, None, Some(&mut rtv))?;
        }
        let rtv = rtv.context("missing RTV")?;
        let dxgi_surface: IDXGISurface = rt_tex.cast()?;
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
        self.render_into_targets(
            &rtv,
            &d2d_target,
            w,
            h,
            dpi,
            state,
            layout,
            use_async_video,
        )?;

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
        Ok(out)
    }

    /// Upload the latest live camera frame (`30–60 FPS` BGRA8) into the shared GPU bitmap cache
    /// in-place (`CopyFromMemory`, zero GPU allocation churn when dimensions match).
    pub fn update_live_camera_frame(&self, frame: &crate::camera_preview::LiveCameraFrame) {
        let mut cache = self.bitmap_cache.borrow_mut();
        let _ = cache.set_bgra_bitmap(
            &self.d2d_context,
            "__live_cam__",
            frame.width,
            frame.height,
            &frame.bgra,
        );
    }

    pub fn clear_live_camera_frame(&self) {
        let mut cache = self.bitmap_cache.borrow_mut();
        cache.remove_bitmap("__live_cam__");
    }

    pub fn invalidate_file_bitmap(&self, path: &str) {
        let mut cache = self.bitmap_cache.borrow_mut();
        cache.remove_bitmap(path);
    }

    /// Upload captured live display & window thumbnails + app icons into the GPU bitmap cache.
    pub fn update_source_thumbnails(
        &self,
        thumbs: &HashMap<String, crate::capture::SourceThumbnail>,
    ) {
        let mut cache = self.bitmap_cache.borrow_mut();
        for (src_id, th) in thumbs {
            let tkey = format!("__src_thumb__:{src_id}");
            let _ = cache.set_bgra_bitmap(&self.d2d_context, &tkey, th.width, th.height, &th.bgra);
            if let Some((iw, ih, ref ibgra)) = th.icon {
                let ikey = format!("__src_icon__:{src_id}");
                let _ = cache.set_bgra_bitmap(&self.d2d_context, &ikey, iw, ih, ibgra);
            }
        }
    }

    /// Render the transparent floating live camera preview window (`FloatingCameraPreview`).
    pub fn render_floating_camera_to_presenter(
        &self,
        presenter: &DirectCompositionPresenter,
        cam: &crate::camera_preview::FloatingCameraState,
        dpi: f32,
    ) -> Result<()> {
        let backbuffer: ID3D11Texture2D = unsafe { presenter.swap_chain.GetBuffer(0) }?;
        let scale = (dpi / 96.0).max(1.0);
        let (_rtv, target_bmp) = presenter.get_or_create_targets(self, &backbuffer, 96.0 * scale)?;
        unsafe {
            self.d2d_context.SetDpi(96.0 * scale, 96.0 * scale);
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            self.d2d_context
                .SetTransform(&windows::Foundation::Numerics::Matrix3x2::identity());
            self.d2d_context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            let draw_res = self.draw_floating_camera_overlay(cam);
            let end_res = self.d2d_context.EndDraw(None, None);
            self.d2d_context.SetTarget(None);
            draw_res?;
            end_res?;
            presenter.swap_chain.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    /// Render the transparent click-through `3 → 2 → 1` Countdown Overlay.
    pub fn render_countdown_to_presenter(
        &self,
        presenter: &DirectCompositionPresenter,
        digit: u8,
        pop_progress: f32,
        dpi: f32,
    ) -> Result<()> {
        let backbuffer: ID3D11Texture2D = unsafe { presenter.swap_chain.GetBuffer(0) }?;
        let scale = (dpi / 96.0).max(1.0);
        let (_rtv, target_bmp) = presenter.get_or_create_targets(self, &backbuffer, 96.0 * scale)?;
        unsafe {
            self.d2d_context.SetDpi(96.0 * scale, 96.0 * scale);
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            self.d2d_context
                .SetTransform(&windows::Foundation::Numerics::Matrix3x2::identity());
            self.d2d_context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            let draw_res = self.draw_countdown_overlay(
                presenter.width as f32 / scale,
                presenter.height as f32 / scale,
                digit,
                pop_progress,
            );
            let end_res = self.d2d_context.EndDraw(None, None);
            self.d2d_context.SetTarget(None);
            draw_res?;
            end_res?;
            presenter.swap_chain.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    /// Render the ~1.3s post-countdown animated recording marquee ring around the target display (PR #1632).
    pub fn render_marquee_to_presenter(
        &self,
        presenter: &DirectCompositionPresenter,
        elapsed_ms: u64,
        dpi: f32,
    ) -> Result<()> {
        let backbuffer: ID3D11Texture2D = unsafe { presenter.swap_chain.GetBuffer(0) }?;
        let scale = (dpi / 96.0).max(1.0);
        let (_rtv, target_bmp) = presenter.get_or_create_targets(self, &backbuffer, 96.0 * scale)?;
        unsafe {
            self.d2d_context.SetDpi(96.0 * scale, 96.0 * scale);
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            self.d2d_context
                .SetTransform(&windows::Foundation::Numerics::Matrix3x2::identity());
            self.d2d_context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            let draw_res = self.draw_recording_marquee_ring(
                presenter.width as f32 / scale,
                presenter.height as f32 / scale,
                elapsed_ms,
            );
            let end_res = self.d2d_context.EndDraw(None, None);
            self.d2d_context.SetTarget(None);
            draw_res?;
            end_res?;
            presenter.swap_chain.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    /// Present a fully transparent cleared frame before hiding an overlay window (PR #1632 guarantee).
    pub fn render_clear_to_presenter(
        &self,
        presenter: &DirectCompositionPresenter,
        dpi: f32,
    ) -> Result<()> {
        let backbuffer: ID3D11Texture2D = unsafe { presenter.swap_chain.GetBuffer(0) }?;
        let scale = (dpi / 96.0).max(1.0);
        let (_rtv, target_bmp) = presenter.get_or_create_targets(self, &backbuffer, 96.0 * scale)?;
        unsafe {
            self.d2d_context.SetDpi(96.0 * scale, 96.0 * scale);
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            self.d2d_context
                .SetTransform(&windows::Foundation::Numerics::Matrix3x2::identity());
            self.d2d_context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            let end_res = self.d2d_context.EndDraw(None, None);
            self.d2d_context.SetTarget(None);
            end_res?;
            presenter.swap_chain.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    /// Render a non-focusable top-center status pill (PR #1809 hotkey notice / PR #1633 live key badge).
    pub fn render_status_pill_to_presenter(
        &self,
        presenter: &DirectCompositionPresenter,
        message: &str,
        shortcut_badge: Option<&str>,
        accent: &str,
        locale: &str,
        dpi: f32,
    ) -> Result<()> {
        let backbuffer: ID3D11Texture2D = unsafe { presenter.swap_chain.GetBuffer(0) }?;
        let scale = (dpi / 96.0).max(1.0);
        let (_rtv, target_bmp) = presenter.get_or_create_targets(self, &backbuffer, 96.0 * scale)?;
        unsafe {
            self.d2d_context.SetDpi(96.0 * scale, 96.0 * scale);
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            self.d2d_context
                .SetTransform(&windows::Foundation::Numerics::Matrix3x2::identity());
            self.d2d_context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            let draw_res = self.draw_status_pill_overlay(
                presenter.width as f32 / scale,
                presenter.height as f32 / scale,
                message,
                shortcut_badge,
                accent,
                locale,
            );
            let end_res = self.d2d_context.EndDraw(None, None);
            self.d2d_context.SetTarget(None);
            draw_res?;
            end_res?;
            presenter.swap_chain.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    /// Render the transparent floating HUD directly into a `DirectCompositionPresenter` swapchain
    /// with per-pixel alpha transparency (`Clear(0,0,0,0)` outside painted surfaces).
    pub fn render_hud_to_presenter(
        &self,
        presenter: &DirectCompositionPresenter,
        hud: &HudPilotState,
        dpi: f32,
        cam_preview_png: Option<&[u8]>,
    ) -> Result<()> {
        let backbuffer: ID3D11Texture2D = unsafe { presenter.swap_chain.GetBuffer(0) }?;
        let scale = (dpi / 96.0).max(1.0);
        let (_rtv, target_bmp) = presenter.get_or_create_targets(self, &backbuffer, 96.0 * scale)?;
        unsafe {
            self.d2d_context.SetDpi(96.0 * scale, 96.0 * scale);
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            self.d2d_context
                .SetTransform(&windows::Foundation::Numerics::Matrix3x2::identity());
            self.d2d_context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            let draw_res = self.draw_hud_overlay(
                hud,
                presenter.width as f32 / scale,
                presenter.height as f32 / scale,
                cam_preview_png,
            );
            let end_res = self.d2d_context.EndDraw(None, None);
            self.d2d_context.SetTarget(None);
            draw_res?;
            end_res?;
            presenter.swap_chain.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    /// Render the floating click-through HUD onto a premultiplied BGRA byte buffer (`w × h × 4`).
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

            let draw_res = self.draw_hud_overlay(hud, w as f32, h as f32, None);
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

    pub(crate) fn make_brush(&self, c: RgbaColor) -> Result<ID2D1SolidColorBrush> {
        let r8 = (c.r.clamp(0.0, 1.0) * 255.0).round() as u32;
        let g8 = (c.g.clamp(0.0, 1.0) * 255.0).round() as u32;
        let b8 = (c.b.clamp(0.0, 1.0) * 255.0).round() as u32;
        let a8 = (c.a.clamp(0.0, 1.0) * 255.0).round() as u32;
        let key = (r8 << 24) | (g8 << 16) | (b8 << 8) | a8;
        if let Some(hit) = self.brush_cache.borrow().get(&key) {
            return Ok(hit.clone());
        }
        let brush = unsafe {
            self.d2d_context.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: c.r,
                    g: c.g,
                    b: c.b,
                    a: c.a,
                },
                None,
            )
        }?;
        let mut cache = self.brush_cache.borrow_mut();
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(key, brush.clone());
        Ok(brush)
    }
}

pub(crate) fn d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.width,
        bottom: r.y + r.height,
    }
}

fn parse_hex_color_token(tok: &str) -> Option<[f32; 4]> {
    let trimmed = tok.trim();
    if let Some(inner) = trimmed
        .strip_prefix("rgba(")
        .or_else(|| trimmed.strip_prefix("RGBA("))
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts: Vec<f32> = inner
            .split(',')
            .filter_map(|p| p.trim().parse::<f32>().ok())
            .collect();
        if parts.len() == 4 {
            return Some([
                (parts[0] / 255.0).clamp(0.0, 1.0),
                (parts[1] / 255.0).clamp(0.0, 1.0),
                (parts[2] / 255.0).clamp(0.0, 1.0),
                parts[3].clamp(0.0, 1.0),
            ]);
        }
    }
    if let Some(inner) = trimmed
        .strip_prefix("rgb(")
        .or_else(|| trimmed.strip_prefix("RGB("))
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts: Vec<f32> = inner
            .split(',')
            .filter_map(|p| p.trim().parse::<f32>().ok())
            .collect();
        if parts.len() == 3 {
            return Some([
                (parts[0] / 255.0).clamp(0.0, 1.0),
                (parts[1] / 255.0).clamp(0.0, 1.0),
                (parts[2] / 255.0).clamp(0.0, 1.0),
                1.0,
            ]);
        }
    }
    let hex = trimmed.strip_prefix('#')?;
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

fn gradient_endpoints_for_angle(r: RectF, angle_deg: f32) -> (D2D_POINT_2F, D2D_POINT_2F) {
    let rad = angle_deg.to_radians();
    let dx = rad.sin();
    let dy = -rad.cos();
    let cx = r.x + r.width * 0.5;
    let cy = r.y + r.height * 0.5;
    let half_len = 0.5 * (r.width * dx.abs() + r.height * dy.abs());
    (
        D2D_POINT_2F {
            x: cx - dx * half_len,
            y: cy - dy * half_len,
        },
        D2D_POINT_2F {
            x: cx + dx * half_len,
            y: cy + dy * half_len,
        },
    )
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

fn char_idx_to_utf16_offset(s: &str, char_idx: usize) -> u32 {
    let mut u16_pos = 0_u32;
    for (i, ch) in s.chars().enumerate() {
        if i >= char_idx {
            break;
        }
        u16_pos += ch.len_utf16() as u32;
    }
    u16_pos
}

fn utf16_offset_to_char_idx(s: &str, target_u16: u32) -> usize {
    let mut u16_pos = 0_u32;
    for (i, ch) in s.chars().enumerate() {
        if u16_pos >= target_u16 {
            return i;
        }
        u16_pos += ch.len_utf16() as u32;
    }
    s.chars().count()
}

#[cfg(any(feature = "compositor-bridge", test))]
fn preview_wallpaper_anim_override(_state: &EditorPilotState) -> Option<f64> {
    // Animated wallpapers always track `programme_t` (never a wall-clock override) so
    // Preview == Export 1:1 and paused/idle frames stay frozen.
    None
}

/// Compute centered dynamic-width Editor status banner toast rect inside viewport `vp`.
pub(crate) fn compute_status_banner_rect(vp: RectF, measured_w: f32) -> RectF {
    let pad_x = 14.0_f32;
    let max_toast_w = (vp.width - 24.0).max(200.0);
    let min_toast_w = 160.0_f32.min(max_toast_w);
    let toast_w = (measured_w.ceil() + pad_x * 2.0).clamp(min_toast_w, max_toast_w);
    RectF {
        x: (vp.x + (vp.width - toast_w) * 0.5).round(),
        y: (vp.y + 8.0).round(),
        width: toast_w.round(),
        height: 26.0,
    }
}

#[cfg(test)]
mod perf_regression_tests {
    use super::*;
    use openscreen_core::document::{create_empty_document, AxcutClip, RegionOrigin};

    #[test]
    fn media_drag_preview_is_visible_inside_the_painted_dock() -> Result<()> {
        let gpu = ZeroCopyGpuPipeline::new()?;
        let mut state = EditorPilotState::new(
            crate::ui_model::create_demo_project_document(),
            crate::theme::ThemeMode::Dark,
            "en",
        );
        state.mode = EditorWorkspaceMode::Media;
        let (before, layout) = gpu.render_to_bgra_pixels(1280, 720, 96.0, &state)?;
        let dock = layout.timeline_dock;
        let x = (dock.x + dock.width / 2.0) as usize;
        let y = (dock.y + dock.height / 2.0) as usize;
        let (id, _, card) = &layout.media_cards[0];
        state.active_drag = Some(ActiveDrag::MediaCardDrag {
            asset_id: id.clone(),
            anchor_x: card.x + 12.0,
            anchor_y: card.y + 12.0,
            cur_x: x as f32,
            cur_y: y as f32,
        });
        let (during, _) = gpu.render_to_bgra_pixels(1280, 720, 96.0, &state)?;
        // Ignore the outer dock outline. The 128 × 32 card must survive the dock fill.
        let mut changed = 0;
        for row in y - 16..y + 16 {
            for col in x - 64..x + 64 {
                let i = (row * 1280 + col) * 4;
                if before[i..i + 4] != during[i..i + 4] {
                    changed += 1;
                }
            }
        }
        assert!(changed > 180, "only {changed} pixels changed under the drag");
        Ok(())
    }

    #[test]
    fn win_p0_3_waveform_cache_retains_64_multi_clip_entries_and_evicts_lru() {
        let gpu = ZeroCopyGpuPipeline::new().expect("ZeroCopyGpuPipeline::new");
        assert!(
            gpu.waveform_cache.borrow().capacity() >= 64,
            "waveform_cache capacity must be >= 64 for multi-clip timelines"
        );

        let make_entry = |idx: i32| -> CachedWaveform {
            let key = WaveformCacheKey {
                peaks_len: 128,
                peaks_hash: 0x1000 + idx as u64,
                wave_rect: [idx * 10, 400, 120, 40],
                clip_rect: [idx * 10, 380, 120, 66],
                radius_tenths: 120,
                gain_tenths: 20,
            };
            unsafe {
                let area_geom = gpu.d2d_factory.CreatePathGeometry().expect("area path");
                let line_geom = gpu.d2d_factory.CreatePathGeometry().expect("line path");
                let clip_geom = gpu
                    .d2d_factory
                    .CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 0.0,
                            top: 0.0,
                            right: 120.0,
                            bottom: 66.0,
                        },
                        radiusX: 12.0,
                        radiusY: 12.0,
                    })
                    .expect("clip rounded rect");
                CachedWaveform {
                    key,
                    area_geom,
                    line_geom,
                    clip_geom,
                }
            }
        };

        // Insert 64 distinct multi-clip waveforms -> ALL 64 must be retained simultaneously.
        let mut keys = Vec::with_capacity(65);
        for i in 0..64 {
            let entry = make_entry(i);
            keys.push(entry.key.clone());
            gpu.waveform_cache.borrow_mut().insert(entry);
        }
        assert_eq!(gpu.waveform_cache.borrow().len(), 64);
        for k in &keys {
            assert!(
                gpu.waveform_cache.borrow_mut().get(k).is_some(),
                "all 64 multi-clip waveforms must hit cache without thrashing"
            );
        }

        // Touch key #0 so key #1 becomes LRU, then insert key #64 -> key #0 stays, key #1 evicts.
        assert!(gpu.waveform_cache.borrow_mut().get(&keys[0]).is_some());
        let extra = make_entry(64);
        let extra_key = extra.key.clone();
        gpu.waveform_cache.borrow_mut().insert(extra);
        assert_eq!(gpu.waveform_cache.borrow().len(), 64);
        assert!(
            gpu.waveform_cache.borrow_mut().get(&keys[0]).is_some(),
            "MRU key #0 must stay resident"
        );
        assert!(
            gpu.waveform_cache.borrow_mut().get(&keys[1]).is_none(),
            "LRU key #1 must be evicted when capacity 64 is exceeded"
        );
        assert!(gpu.waveform_cache.borrow_mut().get(&extra_key).is_some());
    }

    #[test]
    fn win_p0_3_text_layout_cache_2048_lru_and_cached_ellipsis_sign() {
        let gpu = ZeroCopyGpuPipeline::new().expect("ZeroCopyGpuPipeline::new");

        // Hot static label created first.
        let (hot_l1, _) = gpu
            .get_or_create_styled_text_layout(
                "OpenScreen",
                "en",
                15.0,
                DWRITE_FONT_WEIGHT_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                TextWrapMode::SingleLineCenter,
                160.0,
                32.0,
                false,
            )
            .expect("hot label layout");
        let hot_ptr = hot_l1.as_raw();

        // Churn 600 unique timecode strings (> old 512 wipe-all cliff!).
        for i in 0..600 {
            let tc = format!("0:{:02}.{:02}", i / 100, i % 100);
            let _ = gpu
                .get_or_create_styled_text_layout(
                    &tc,
                    "en",
                    13.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    FontFamilyKind::UiTabular,
                    TextAlignKind::Natural,
                    TextWrapMode::SingleLineCenter,
                    120.0,
                    24.0,
                    false,
                )
                .expect("timecode layout");
        }
        assert_eq!(
            gpu.text_layout_cache.borrow().len(),
            601,
            "601 layouts must all stay resident with no 512 wipe-all cliff"
        );
        let (hot_l2, _) = gpu
            .get_or_create_styled_text_layout(
                "OpenScreen",
                "en",
                15.0,
                DWRITE_FONT_WEIGHT_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                TextWrapMode::SingleLineCenter,
                160.0,
                32.0,
                false,
            )
            .expect("hot label hit");
        assert_eq!(
            hot_l2.as_raw(),
            hot_ptr,
            "hot static layout must be reused from LRU cache without reallocation"
        );

        // Ellipsized vs non-ellipsized layouts must stay isolated (never mutating shared layout)
        // and reuse the cached `IDWriteInlineObject` trimming sign per TextFormat.
        let (ellip_1, _) = gpu
            .get_or_create_styled_text_layout(
                "OpenScreen",
                "en",
                15.0,
                DWRITE_FONT_WEIGHT_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                TextWrapMode::SingleLineCenter,
                160.0,
                32.0,
                true,
            )
            .expect("ellipsized layout");
        let (ellip_2, _) = gpu
            .get_or_create_styled_text_layout(
                "OpenScreen",
                "en",
                15.0,
                DWRITE_FONT_WEIGHT_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                TextWrapMode::SingleLineCenter,
                160.0,
                32.0,
                true,
            )
            .expect("ellipsized layout hit");
        assert_ne!(
            ellip_1.as_raw(),
            hot_ptr,
            "ellipsized layout must not alias/mutate the non-ellipsized layout"
        );
        assert_eq!(
            ellip_1.as_raw(),
            ellip_2.as_raw(),
            "repeated ellipsized text draws must hit the cached trimmed IDWriteTextLayout"
        );

        // Push past 2048 while touching `"OpenScreen"` -> cap stays 2048 and MRU label survives.
        for i in 0..1600 {
            let s = format!("clip_word_{i}");
            let _ = gpu
                .get_or_create_styled_text_layout(
                    &s,
                    "en",
                    12.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    TextWrapMode::SingleLineCenter,
                    100.0,
                    20.0,
                    false,
                )
                .expect("word layout");
            if i == 1000 {
                let _ = gpu.get_or_create_styled_text_layout(
                    "OpenScreen",
                    "en",
                    15.0,
                    DWRITE_FONT_WEIGHT_BOLD,
                    FontFamilyKind::Ui,
                    TextAlignKind::Natural,
                    TextWrapMode::SingleLineCenter,
                    160.0,
                    32.0,
                    false,
                );
            }
        }
        assert_eq!(gpu.text_layout_cache.borrow().len(), TEXT_LAYOUT_CACHE_CAPACITY);
        let (hot_l3, _) = gpu
            .get_or_create_styled_text_layout(
                "OpenScreen",
                "en",
                15.0,
                DWRITE_FONT_WEIGHT_BOLD,
                FontFamilyKind::Ui,
                TextAlignKind::Natural,
                TextWrapMode::SingleLineCenter,
                160.0,
                32.0,
                false,
            )
            .expect("hot label still MRU");
        assert_eq!(
            hot_l3.as_raw(),
            hot_ptr,
            "MRU static layout must survive LRU eviction past 2048 entries"
        );
    }

    #[test]
    fn win_p0_3_cached_gradient_playhead_and_bitmap_brushes_reuse_com_objects() {
        let gpu = ZeroCopyGpuPipeline::new().expect("ZeroCopyGpuPipeline::new");

        let top = crate::theme::ThemeMode::Dark.clip_highlight();
        let bot = crate::theme::BRAND;
        let (b1, b2) = unsafe {
            let g1 = gpu
                .make_linear_gradient_brush(
                    D2D_POINT_2F { x: 0.0, y: 0.0 },
                    D2D_POINT_2F { x: 0.0, y: 66.0 },
                    top,
                    bot,
                )
                .expect("gradient brush 1");
            let g2 = gpu
                .make_linear_gradient_brush(
                    D2D_POINT_2F { x: 200.0, y: 10.0 },
                    D2D_POINT_2F { x: 200.0, y: 76.0 },
                    top,
                    bot,
                )
                .expect("gradient brush 2");
            (g1, g2)
        };
        assert_eq!(
            b1.as_raw(),
            b2.as_raw(),
            "same stop palette must reuse cached ID2D1LinearGradientBrush via SetStartPoint/SetEndPoint"
        );
        assert_eq!(gpu.linear_gradient_cache.borrow().len(), 1);

        // Render a full editor frame twice and verify playhead geometry & brand logo BitmapBrush
        // are created once and reused across frames.
        let mut doc = create_empty_document("perf_brushes", "Perf Brushes", "2026-12-19T00:00:00Z");
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "clip".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        let state = EditorPilotState::new(doc, crate::theme::ThemeMode::Dark, "en");
        let _ = gpu
            .render_to_bgra_pixels(1280, 720, 96.0, &state)
            .expect("render frame 1");
        let ph_ptr_1 = gpu
            .playhead_head_geom
            .borrow()
            .as_ref()
            .expect("playhead geometry cached")
            .as_raw();
        let bmp_brushes_1 = gpu.bitmap_cache.borrow().cached_brush_count();
        assert!(
            bmp_brushes_1 >= 1,
            "TopBar brand logo must cache its ID2D1BitmapBrush1"
        );
        let grad_count_1 = gpu.linear_gradient_cache.borrow().len();
        assert!(grad_count_1 >= 1);

        let _ = gpu
            .render_to_bgra_pixels(1280, 720, 96.0, &state)
            .expect("render frame 2");
        let ph_ptr_2 = gpu
            .playhead_head_geom
            .borrow()
            .as_ref()
            .expect("playhead geometry still cached")
            .as_raw();
        assert_eq!(ph_ptr_1, ph_ptr_2, "playhead geometry must be created once");
        assert_eq!(
            gpu.bitmap_cache.borrow().cached_brush_count(),
            bmp_brushes_1,
            "second frame must allocate 0 new ID2D1BitmapBrush1 COM objects"
        );
        assert_eq!(
            gpu.linear_gradient_cache.borrow().len(),
            grad_count_1,
            "second frame must allocate 0 new ID2D1LinearGradientBrush COM objects"
        );

        // Verify export preview pause toggle cleanly.
        assert!(!gpu.is_export_preview_paused());
        gpu.set_export_preview_paused(true);
        assert!(gpu.is_export_preview_paused());
        gpu.set_export_preview_paused(false);
        assert!(!gpu.is_export_preview_paused());
    }

    #[test]
    fn preview_wallpaper_anim_override_tracks_programme_t_while_scrubbing_and_skips_solid_color() {
        let doc = crate::ui_model::create_demo_project_document();
        let mut st = EditorPilotState::new(doc, crate::theme::ThemeMode::Dark, "en");
        st.wallpaper_value = "linear-gradient(135deg, #0f172a, #1e293b)".into();
        st.wallpaper_motion = crate::ui_model::WallpaperMotionKind::Waves;
        st.wallpaper_anim_sec = 4.25;
        st.playing = false;
        st.active_drag = None;

        // Paused + idle + non-solid animated wallpaper -> MUST return None so both async & sync
        // paths always evaluate exact `programme_t` (matching Export 1:1, no idle drift).
        assert_eq!(preview_wallpaper_anim_override(&st), None);

        // Scrubbing while paused -> MUST return None so both async & sync paths track programme_t
        // matching Export!
        st.active_drag = Some(ActiveDrag::TimelineScrub);
        assert_eq!(preview_wallpaper_anim_override(&st), None);

        // Playing -> MUST return None so preview tracks programme_t matching Export.
        st.active_drag = None;
        st.playing = true;
        assert_eq!(preview_wallpaper_anim_override(&st), None);

        // Solid hex color -> MUST return None even when paused & idle.
        st.playing = false;
        st.wallpaper_value = "#223344".into();
        assert_eq!(preview_wallpaper_anim_override(&st), None);

        // Motion None -> MUST return None.
        st.wallpaper_value = "linear-gradient(135deg, #0f172a, #1e293b)".into();
        st.wallpaper_motion = crate::ui_model::WallpaperMotionKind::None;
        assert_eq!(preview_wallpaper_anim_override(&st), None);
    }

    #[test]
    fn status_banner_toast_sizes_dynamically_without_280px_clipping() {
        let gpu = ZeroCopyGpuPipeline::new().expect("ZeroCopyGpuPipeline::new");
        let vp = RectF {
            x: 100.0,
            y: 40.0,
            width: 960.0,
            height: 540.0,
        };
        let short_w = gpu.measure_text_width(
            "Saved",
            11.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            "en",
        );
        let short_r = compute_status_banner_rect(vp, short_w);
        assert!(short_r.width >= 160.0 && short_r.width < 280.0);

        let long_msg = "Mise à jour v3.0.0-rc.18 prête (version actuelle v3.0.0-rc.17). Cliquez sur Mettre à jour pour redémarrer.";
        let long_w = gpu.measure_text_width(
            long_msg,
            11.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            FontFamilyKind::Ui,
            "fr",
        );
        let long_r = compute_status_banner_rect(vp, long_w);
        assert!(
            long_r.width > 280.0,
            "long French status banner must grow beyond legacy fixed 280px (got {})",
            long_r.width
        );
        assert!(
            long_r.width <= (vp.width - 24.0).max(200.0) + 1.0,
            "status banner must clamp within viewport minus 24px margin"
        );
        assert!(long_r.x >= vp.x + 11.0);
        assert!(long_r.x + long_r.width <= vp.x + vp.width - 11.0);
    }
}
