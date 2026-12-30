//! Color Grading LUTs Engine (SSOT across Preview & Export on Windows, macOS, and Linux).
//!
//! - Standard Adobe `.cube` parser (`LUT_3D_SIZE` up to 65, `LUT_1D_SIZE` upgraded to 3D,
//!   `TITLE`, `DOMAIN_MIN`, `DOMAIN_MAX`, comments `#`, CRLF/LF).
//! - 8 deterministic mathematical 17x17x17 curated built-in LUT presets (zero external assets).
//! - GPU-universal 2D strip atlas packing (`width = N * N`, `height = N`, texel `(b * N + r, g)`),
//!   resampling `> 33^3` custom LUTs cleanly to `33^3` via trilinear interpolation so max VRAM
//!   is `1089 x 33` RGBA8 (~144 KB; built-ins are `289 x 17` ~19 KB).
//! - Pure-Rust reference `apply_lut_rgb` + 2D strip reference sampler matching HLSL/MSL/WGSL
//!   within `+-1/255`.

use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

/// Canonical default LUT intensity (`1.0` = 100%).
pub const DEFAULT_LUT_INTENSITY: f32 = 1.0;

/// Lattice dimension for generated built-in LUTs (`17^3`, packed as `289 x 17` RGBA8 = ~19 KB).
pub const BUILTIN_LUT_SIZE: usize = 17;

/// Maximum 3D cube dimension accepted by the Adobe `.cube` parser.
pub const MAX_CUBE_3D_SIZE: usize = 65;

/// Maximum 1D LUT dimension accepted by the Adobe `.cube` parser.
pub const MAX_CUBE_1D_SIZE: usize = 65_536;

/// Maximum 3D LUT dimension uploaded to GPU 2D strip atlas (`33^3` -> `1089 x 33` RGBA8 = ~144 KB).
pub const MAX_GPU_LUT_SIZE: usize = 33;

/// Built-in preset identifier meaning no color grading.
pub const LUT_PRESET_NONE: &str = "none";

/// Preset identifier used when an external `.cube` file path is active.
pub const LUT_PRESET_CUSTOM: &str = "custom";

/// Prefix accepted in compact preset strings (`"custom:/path/to/look.cube"`).
pub const LUT_CUSTOM_PREFIX: &str = "custom:";

pub fn default_lut_intensity() -> f32 {
    DEFAULT_LUT_INTENSITY
}

/// Curated built-in LUT descriptor (SSOT for Windows, macOS, Linux, and MCP).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinLutSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub i18n_key: &'static str,
}

/// The 8 curated built-in LUT presets exposed identically across all 3 OSes and MCP.
pub const BUILTIN_LUT_PRESETS: &[BuiltinLutSpec] = &[
    BuiltinLutSpec {
        id: "none",
        label: "None",
        i18n_key: "settings.effects.lutNone",
    },
    BuiltinLutSpec {
        id: "crisp-studio",
        label: "Crisp Studio",
        i18n_key: "settings.effects.lutCrispStudio",
    },
    BuiltinLutSpec {
        id: "cinematic-warm",
        label: "Cinematic Warm",
        i18n_key: "settings.effects.lutCinematicWarm",
    },
    BuiltinLutSpec {
        id: "teal-orange",
        label: "Teal & Orange",
        i18n_key: "settings.effects.lutTealOrange",
    },
    BuiltinLutSpec {
        id: "moody-film",
        label: "Moody Film",
        i18n_key: "settings.effects.lutMoodyFilm",
    },
    BuiltinLutSpec {
        id: "kodak-2383",
        label: "Film 2383",
        i18n_key: "settings.effects.lutKodak2383",
    },
    BuiltinLutSpec {
        id: "fuji-classic",
        label: "Classic Chrome",
        i18n_key: "settings.effects.lutFujiClassic",
    },
    BuiltinLutSpec {
        id: "clean-bw",
        label: "Clean B&W",
        i18n_key: "settings.effects.lutCleanBw",
    },
];

/// Valid built-in preset IDs (excluding `"custom"`).
pub const BUILTIN_LUT_IDS: &[&str] = &[
    "none",
    "crisp-studio",
    "cinematic-warm",
    "teal-orange",
    "moody-film",
    "kodak-2383",
    "fuji-classic",
    "clean-bw",
];

/// Returns `true` if `id` is one of the 8 built-in LUT presets (including `"none"`).
pub fn is_builtin_lut_id(id: &str) -> bool {
    BUILTIN_LUT_IDS.contains(&id)
}

/// Look up metadata for a built-in LUT preset ID.
pub fn builtin_lut_spec(id: &str) -> Option<&'static BuiltinLutSpec> {
    BUILTIN_LUT_PRESETS.iter().find(|s| s.id == id)
}

/// Persisted color grading LUT configuration shared by `AxcutDocument`, `SceneEffects`,
/// `StylePresetAppearance`, and MCP `setEditorSettings` / `getCurrentDocument`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorLutSettings {
    /// Built-in preset ID (e.g. `"cinematic-warm"`, `"none"`), `"custom"`, or `"custom:<path>"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// Filesystem path to a user-imported Adobe `.cube` LUT file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_path: Option<String>,
    /// Blend intensity in `[0.0, 1.0]` (`1.0` = full LUT effect, `0.0` = exact passthrough).
    #[serde(default = "default_lut_intensity")]
    pub intensity: f32,
}

impl Default for ColorLutSettings {
    fn default() -> Self {
        Self::none()
    }
}

impl ColorLutSettings {
    pub fn none() -> Self {
        Self {
            preset: None,
            custom_path: None,
            intensity: DEFAULT_LUT_INTENSITY,
        }
    }

    pub fn from_builtin(id: impl Into<String>, intensity: f32) -> Self {
        let id = id.into();
        let preset = if id.is_empty() || id == LUT_PRESET_NONE {
            None
        } else {
            Some(id)
        };
        Self {
            preset,
            custom_path: None,
            intensity: sanitize_intensity(intensity),
        }
    }

    pub fn from_custom_path(path: impl Into<String>, intensity: f32) -> Self {
        let trimmed = path.into().trim().to_owned();
        if trimmed.is_empty() {
            return Self::none();
        }
        Self {
            preset: Some(LUT_PRESET_CUSTOM.to_owned()),
            custom_path: Some(trimmed),
            intensity: sanitize_intensity(intensity),
        }
    }

    /// Resolve effective custom `.cube` path, handling both `custom_path` and `"custom:<path>"`.
    pub fn resolved_custom_path(&self) -> Option<&str> {
        if let Some(p) = self.custom_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            // Only honor custom_path when preset is absent, `"custom"`, or `"custom:..."`.
            match self.preset.as_deref().map(str::trim) {
                None | Some("") | Some(LUT_PRESET_CUSTOM) => return Some(p),
                Some(raw) if raw.starts_with(LUT_CUSTOM_PREFIX) => return Some(p),
                _ => {}
            }
        }
        if let Some(raw) = self.preset.as_deref().map(str::trim) {
            if let Some(rest) = raw.strip_prefix(LUT_CUSTOM_PREFIX).map(str::trim) {
                if !rest.is_empty() {
                    return Some(rest);
                }
            }
        }
        None
    }

    /// Resolve effective active built-in preset ID (returns `None` when `"none"`, custom, or unknown).
    pub fn resolved_builtin_id(&self) -> Option<&'static str> {
        if self.resolved_custom_path().is_some() {
            return None;
        }
        let raw = self.preset.as_deref().map(str::trim)?;
        if raw.is_empty() || raw == LUT_PRESET_NONE || raw == LUT_PRESET_CUSTOM {
            return None;
        }
        builtin_lut_spec(raw).map(|s| s.id)
    }

    /// Clamped, finite intensity in `[0.0, 1.0]`.
    pub fn effective_intensity(&self) -> f32 {
        sanitize_intensity(self.intensity)
    }

    /// `true` if a non-`none` preset or custom `.cube` path is selected (even if intensity is 0).
    pub fn has_selection(&self) -> bool {
        self.resolved_custom_path().is_some() || self.resolved_builtin_id().is_some()
    }

    /// `true` if the LUT will visibly alter pixels (`has_selection() && intensity > 0.0001`).
    pub fn is_active(&self) -> bool {
        self.has_selection() && self.effective_intensity() > 0.0001
    }

    /// Normalized canonical preset string for UI/MCP (`"none"`, built-in ID, or `"custom"`).
    pub fn canonical_preset_id(&self) -> String {
        if self.resolved_custom_path().is_some() {
            LUT_PRESET_CUSTOM.to_owned()
        } else if let Some(id) = self.resolved_builtin_id() {
            id.to_owned()
        } else {
            LUT_PRESET_NONE.to_owned()
        }
    }

    /// Human-readable display label (built-in label, or custom `.cube` filename, or `"None"`).
    pub fn display_label(&self) -> String {
        if let Some(path) = self.resolved_custom_path() {
            return Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(path)
                .to_owned();
        }
        if let Some(id) = self.resolved_builtin_id() {
            if let Some(spec) = builtin_lut_spec(id) {
                return spec.label.to_owned();
            }
        }
        "None".to_owned()
    }
}

pub fn sanitize_intensity(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        DEFAULT_LUT_INTENSITY
    }
}

/// Read effective [`ColorLutSettings`] from a document's `legacyEditor` map and optional
/// top-level `doc_color_lut` field. Returns `None` when no LUT is selected.
pub fn read_color_lut_settings(
    legacy: Option<&serde_json::Map<String, serde_json::Value>>,
    doc_color_lut: Option<&ColorLutSettings>,
) -> Option<ColorLutSettings> {
    let mut preset: Option<String> = doc_color_lut.and_then(|d| d.preset.clone());
    let mut custom_path: Option<String> = doc_color_lut.and_then(|d| d.custom_path.clone());
    let mut intensity: f32 = doc_color_lut
        .map(|d| sanitize_intensity(d.intensity))
        .unwrap_or(DEFAULT_LUT_INTENSITY);
    let mut saw_any = doc_color_lut.is_some();

    if let Some(m) = legacy {
        if let Some(obj) = m.get("colorLut").and_then(|v| v.as_object()) {
            saw_any = true;
            if let Some(p) = obj.get("preset").and_then(|v| v.as_str()) {
                let t = p.trim();
                preset = Some(t.to_owned());
                if t != LUT_PRESET_CUSTOM
                    && !t.starts_with(LUT_CUSTOM_PREFIX)
                    && obj.get("customPath").is_none()
                {
                    custom_path = None;
                }
            }
            if let Some(cp_val) = obj.get("customPath") {
                if let Some(cp) = cp_val.as_str() {
                    let t = cp.trim();
                    if t.is_empty() {
                        custom_path = None;
                        if preset
                            .as_deref()
                            .is_some_and(|p| p == LUT_PRESET_CUSTOM || p.starts_with(LUT_CUSTOM_PREFIX))
                        {
                            preset = Some(LUT_PRESET_NONE.to_owned());
                        }
                    } else {
                        custom_path = Some(t.to_owned());
                    }
                } else if cp_val.is_null() {
                    custom_path = None;
                    if preset
                        .as_deref()
                        .is_some_and(|p| p == LUT_PRESET_CUSTOM || p.starts_with(LUT_CUSTOM_PREFIX))
                    {
                        preset = Some(LUT_PRESET_NONE.to_owned());
                    }
                }
            }
            if let Some(iv) = obj.get("intensity").and_then(|v| v.as_f64()) {
                intensity = sanitize_intensity(iv as f32);
            }
        }
        if let Some(p) = m.get("lutPreset").and_then(|v| v.as_str()) {
            saw_any = true;
            let t = p.trim();
            preset = Some(t.to_owned());
            if t != LUT_PRESET_CUSTOM
                && !t.starts_with(LUT_CUSTOM_PREFIX)
                && m.get("lutCustomPath").is_none()
            {
                custom_path = None;
            }
        }
        if let Some(v) = m.get("lutCustomPath") {
            saw_any = true;
            if let Some(cp) = v.as_str() {
                let t = cp.trim();
                if t.is_empty() {
                    custom_path = None;
                    if preset
                        .as_deref()
                        .is_some_and(|p| p == LUT_PRESET_CUSTOM || p.starts_with(LUT_CUSTOM_PREFIX))
                    {
                        preset = Some(LUT_PRESET_NONE.to_owned());
                    }
                } else {
                    custom_path = Some(t.to_owned());
                }
            } else if v.is_null() {
                custom_path = None;
                if preset
                    .as_deref()
                    .is_some_and(|p| p == LUT_PRESET_CUSTOM || p.starts_with(LUT_CUSTOM_PREFIX))
                {
                    preset = Some(LUT_PRESET_NONE.to_owned());
                }
            }
        }
        if let Some(iv) = m.get("lutIntensity").and_then(|v| v.as_f64()) {
            saw_any = true;
            intensity = sanitize_intensity(iv as f32);
        }
    }

    if !saw_any {
        return None;
    }

    let resolved = ColorLutSettings {
        preset,
        custom_path,
        intensity,
    };

    if resolved.has_selection() {
        Some(resolved)
    } else {
        None
    }
}

/// 3D color lookup table stored in standard Adobe `.cube` order:
/// Red varies fastest, then Green, then Blue (`idx = (b * size + g) * size + r`).
#[derive(Debug, Clone, PartialEq)]
pub struct Lut3D {
    pub title: Option<String>,
    pub size: usize,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    pub data: Vec<[f32; 3]>,
}

/// GPU-universal 2D strip atlas representation (`width = size * size`, `height = size`,
/// RGBA8 row-major with texel `(x = b * size + r, y = g)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedLut2D {
    pub size: u32,
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
}

/// Validation metadata returned when inspecting/importing a `.cube` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CubeFileSummary {
    pub title: Option<String>,
    pub source_size: u32,
    pub packed_size: u32,
    pub is_1d_upgraded: bool,
}

/// Cache key identifying a specific LUT source (and file mtime/size for custom `.cube` files)
/// so GPU compositors upload each LUT texture at most once with zero per-frame uploads.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LutCacheKey {
    Builtin(&'static str),
    Custom {
        path: String,
        mtime_nanos: u128,
        file_len: u64,
    },
}

impl Lut3D {
    /// Construct an identity `size^3` 3D LUT over `[0, 1]^3`.
    pub fn identity(size: usize) -> Self {
        let size = size.clamp(2, MAX_CUBE_3D_SIZE);
        let denom = (size - 1) as f32;
        let mut data = Vec::with_capacity(size * size * size);
        for b in 0..size {
            let bf = b as f32 / denom;
            for g in 0..size {
                let gf = g as f32 / denom;
                for r in 0..size {
                    let rf = r as f32 / denom;
                    data.push([rf, gf, bf]);
                }
            }
        }
        Self {
            title: Some("Identity".to_owned()),
            size,
            domain_min: [0.0, 0.0, 0.0],
            domain_max: [1.0, 1.0, 1.0],
            data,
        }
    }

    #[inline]
    fn sample_grid(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        self.data[(b * self.size + g) * self.size + r]
    }

    /// Pure-Rust reference trilinear evaluation for an sRGB `[0, 1]^3` triple.
    pub fn apply_lut_rgb(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        if n < 2 || self.data.len() != n * n * n {
            return [
                rgb[0].clamp(0.0, 1.0),
                rgb[1].clamp(0.0, 1.0),
                rgb[2].clamp(0.0, 1.0),
            ];
        }
        let max_idx = (n - 1) as f32;
        let coord = |c: usize| -> (usize, usize, f32) {
            let span = (self.domain_max[c] - self.domain_min[c]).max(1e-6);
            let norm = ((rgb[c] - self.domain_min[c]) / span).clamp(0.0, 1.0);
            let pos = norm * max_idx;
            let lo = (pos.floor() as usize).min(n - 1);
            let hi = (lo + 1).min(n - 1);
            let frac = pos - lo as f32;
            (lo, hi, frac)
        };

        let (r0, r1, fr) = coord(0);
        let (g0, g1, fg) = coord(1);
        let (b0, b1, fb) = coord(2);

        let c000 = self.sample_grid(r0, g0, b0);
        let c100 = self.sample_grid(r1, g0, b0);
        let c010 = self.sample_grid(r0, g1, b0);
        let c110 = self.sample_grid(r1, g1, b0);
        let c001 = self.sample_grid(r0, g0, b1);
        let c101 = self.sample_grid(r1, g0, b1);
        let c011 = self.sample_grid(r0, g1, b1);
        let c111 = self.sample_grid(r1, g1, b1);

        let c00 = lerp3(c000, c100, fr);
        let c10 = lerp3(c010, c110, fr);
        let c01 = lerp3(c001, c101, fr);
        let c11 = lerp3(c011, c111, fr);

        let c0 = lerp3(c00, c10, fg);
        let c1 = lerp3(c01, c11, fg);

        let out = lerp3(c0, c1, fb);
        [
            out[0].clamp(0.0, 1.0),
            out[1].clamp(0.0, 1.0),
            out[2].clamp(0.0, 1.0),
        ]
    }

    /// Reference trilinear evaluation blended with the original RGB by `intensity` (`0.0..=1.0`).
    pub fn apply_lut_rgb_blended(&self, rgb: [f32; 3], intensity: f32) -> [f32; 3] {
        let t = sanitize_intensity(intensity);
        if t <= 0.0001 {
            return rgb;
        }
        let graded = self.apply_lut_rgb(rgb);
        lerp3(rgb, graded, t)
    }

    /// Returns `true` when `domain_min == [0,0,0]` and `domain_max == [1,1,1]`.
    fn has_unit_domain(&self) -> bool {
        (0..3).all(|c| {
            self.domain_min[c].abs() < 1e-6 && (self.domain_max[c] - 1.0).abs() < 1e-6
        })
    }

    /// Resample this LUT over the unit `[0, 1]^3` domain at `target_size^3` using trilinear
    /// interpolation. Bakes any custom `DOMAIN_MIN`/`DOMAIN_MAX` cleanly into the lattice.
    pub fn resample_unit_domain(&self, target_size: usize) -> Self {
        let n = target_size.clamp(2, MAX_GPU_LUT_SIZE);
        let denom = (n - 1) as f32;
        let mut data = Vec::with_capacity(n * n * n);
        for b in 0..n {
            let bf = b as f32 / denom;
            for g in 0..n {
                let gf = g as f32 / denom;
                for r in 0..n {
                    let rf = r as f32 / denom;
                    data.push(self.apply_lut_rgb([rf, gf, bf]));
                }
            }
        }
        Self {
            title: self.title.clone(),
            size: n,
            domain_min: [0.0, 0.0, 0.0],
            domain_max: [1.0, 1.0, 1.0],
            data,
        }
    }

    /// Pack into a GPU-universal 2D RGBA8 strip atlas (`width = N * N`, `height = N`,
    /// texel `(b * N + r, g)`). Resamples LUTs larger than `33^3` (or with non-unit
    /// `DOMAIN_MIN`/`DOMAIN_MAX`) cleanly to `<= 33^3` over `[0, 1]^3`.
    pub fn pack_lut_2d_rgba8(&self) -> PackedLut2D {
        let baked_owned;
        let src: &Lut3D = if self.size > MAX_GPU_LUT_SIZE || !self.has_unit_domain() {
            let target = self.size.clamp(2, MAX_GPU_LUT_SIZE);
            let target = if !self.has_unit_domain() {
                target.max(MAX_GPU_LUT_SIZE)
            } else {
                target
            };
            baked_owned = self.resample_unit_domain(target);
            &baked_owned
        } else {
            self
        };

        let n = src.size;
        let width = n * n;
        let height = n;
        let mut rgba8 = vec![0u8; width * height * 4];
        for g in 0..n {
            for b in 0..n {
                for r in 0..n {
                    let rgb = src.sample_grid(r, g, b);
                    let x = b * n + r;
                    let idx = (g * width + x) * 4;
                    rgba8[idx] = to_u8(rgb[0]);
                    rgba8[idx + 1] = to_u8(rgb[1]);
                    rgba8[idx + 2] = to_u8(rgb[2]);
                    rgba8[idx + 3] = 255;
                }
            }
        }
        PackedLut2D {
            size: n as u32,
            width: width as u32,
            height: height as u32,
            rgba8,
        }
    }
}

/// Pure-Rust simulation of the GPU shader 2D strip sampling math (2 bilinear taps on slices
/// `floor(b*(N-1))` and `ceil(b*(N-1))` + linear blend + intensity mix).
pub fn sample_packed_lut_2d(packed: &PackedLut2D, rgb: [f32; 3], intensity: f32) -> [f32; 3] {
    let t = sanitize_intensity(intensity);
    if t <= 0.0001 || packed.size < 2 {
        return rgb;
    }
    let n = packed.size as f32;
    let scale = n - 1.0;
    let cr = rgb[0].clamp(0.0, 1.0);
    let cg = rgb[1].clamp(0.0, 1.0);
    let cb = rgb[2].clamp(0.0, 1.0);

    let b_coord = cb * scale;
    let b0 = b_coord.floor();
    let b1 = (b0 + 1.0).min(scale);
    let fb = b_coord - b0;

    let inv_w = 1.0 / (n * n);
    let inv_h = 1.0 / n;
    let u0 = (b0 * n + cr * scale + 0.5) * inv_w;
    let u1 = (b1 * n + cr * scale + 0.5) * inv_w;
    let v = (cg * scale + 0.5) * inv_h;

    let s0 = sample_rgba8_bilinear(packed, u0, v);
    let s1 = sample_rgba8_bilinear(packed, u1, v);
    let graded = lerp3(s0, s1, fb);
    lerp3(rgb, graded, t)
}

fn sample_rgba8_bilinear(packed: &PackedLut2D, u: f32, v: f32) -> [f32; 3] {
    let w = packed.width as usize;
    let h = packed.height as usize;
    let fx = (u.clamp(0.0, 1.0) * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (v.clamp(0.0, 1.0) * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;

    let texel = |x: usize, y: usize| -> [f32; 3] {
        let i = (y * w + x) * 4;
        [
            packed.rgba8[i] as f32 / 255.0,
            packed.rgba8[i + 1] as f32 / 255.0,
            packed.rgba8[i + 2] as f32 / 255.0,
        ]
    };
    let top = lerp3(texel(x0, y0), texel(x1, y0), tx);
    let bot = lerp3(texel(x0, y1), texel(x1, y1), tx);
    lerp3(top, bot, ty)
}

/// Convenience wrapper matching the spec signature (`apply_lut_rgb(lut, rgb)`).
pub fn apply_lut_rgb(lut: &Lut3D, rgb: [f32; 3]) -> [f32; 3] {
    lut.apply_lut_rgb(rgb)
}

/// Convenience wrapper matching the spec signature (`pack_lut_2d_rgba8(lut)`).
pub fn pack_lut_2d_rgba8(lut: &Lut3D) -> PackedLut2D {
    lut.pack_lut_2d_rgba8()
}

// ---------------------------------------------------------------------------
// Adobe `.cube` Parser (3D up to 65^3 + 1D upgraded cleanly into 3D)
// ---------------------------------------------------------------------------

/// Parse an Adobe `.cube` LUT file from disk.
pub fn parse_cube_file(path: &Path) -> Result<Lut3D> {
    if !path.is_file() {
        bail!("LUT file not found: {}", path.display());
    }
    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read LUT file: {}", path.display()))?;
    parse_cube_str(&raw).with_context(|| format!("Invalid .cube LUT file: {}", path.display()))
}

/// Validate a `.cube` file on disk and return a concise summary for UI/FFI feedback.
pub fn validate_cube_file(path: &Path) -> Result<CubeFileSummary> {
    if !path.is_file() {
        bail!("LUT file not found: {}", path.display());
    }
    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read LUT file: {}", path.display()))?;
    let (lut, meta) = parse_cube_str_with_meta(&raw)
        .with_context(|| format!("Invalid .cube LUT file: {}", path.display()))?;
    let packed = lut.pack_lut_2d_rgba8();
    Ok(CubeFileSummary {
        title: lut.title,
        source_size: meta.source_size as u32,
        packed_size: packed.size,
        is_1d_upgraded: meta.is_1d,
    })
}

struct CubeParseMeta {
    source_size: usize,
    is_1d: bool,
}

/// Parse an Adobe `.cube` LUT payload from text (supports CRLF/LF, UTF-8 BOM, comments `#`,
/// blank lines, `TITLE`, `DOMAIN_MIN`, `DOMAIN_MAX`, `LUT_3D_SIZE`, and `LUT_1D_SIZE`).
pub fn parse_cube_str(input: &str) -> Result<Lut3D> {
    parse_cube_str_with_meta(input).map(|(lut, _)| lut)
}

fn parse_cube_str_with_meta(input: &str) -> Result<(Lut3D, CubeParseMeta)> {
    let text = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut title: Option<String> = None;
    let mut domain_min = [0.0f32; 3];
    let mut domain_max = [1.0f32; 3];
    let mut size_3d: Option<usize> = None;
    let mut size_1d: Option<usize> = None;
    let mut triplets: Vec<[f32; 3]> = Vec::new();

    for (line_idx, raw_line) in text.lines().enumerate() {
        let line_no = line_idx + 1;
        // Strip comments starting with '#'
        let no_comment = match raw_line.find('#') {
            Some(pos) => &raw_line[..pos],
            None => raw_line,
        };
        let line = no_comment.trim();
        if line.is_empty() {
            continue;
        }

        let mut parts = line.split_whitespace();
        let first = parts.next().unwrap();
        let keyword = first.to_ascii_uppercase();

        match keyword.as_str() {
            "TITLE" => {
                let rest = line[first.len()..].trim();
                let cleaned = rest
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .unwrap_or(rest)
                    .trim();
                if !cleaned.is_empty() {
                    title = Some(cleaned.to_owned());
                }
            }
            "DOMAIN_MIN" => {
                let vals = parse_three_floats(parts, line_no, "DOMAIN_MIN")?;
                domain_min = vals;
            }
            "DOMAIN_MAX" => {
                let vals = parse_three_floats(parts, line_no, "DOMAIN_MAX")?;
                domain_max = vals;
            }
            "LUT_3D_INPUT_RANGE" | "LUT_1D_INPUT_RANGE" => {
                let lo: f32 = parts
                    .next()
                    .ok_or_else(|| anyhow!("Line {line_no}: {keyword} missing min value"))?
                    .parse()
                    .map_err(|_| anyhow!("Line {line_no}: invalid float in {keyword}"))?;
                let hi: f32 = parts
                    .next()
                    .ok_or_else(|| anyhow!("Line {line_no}: {keyword} missing max value"))?
                    .parse()
                    .map_err(|_| anyhow!("Line {line_no}: invalid float in {keyword}"))?;
                ensure!(
                    lo.is_finite() && hi.is_finite(),
                    "Line {line_no}: non-finite value in {keyword}"
                );
                domain_min = [lo; 3];
                domain_max = [hi; 3];
            }
            "LUT_3D_SIZE" => {
                ensure!(
                    size_1d.is_none(),
                    "Line {line_no}: .cube file cannot declare both LUT_1D_SIZE and LUT_3D_SIZE"
                );
                ensure!(
                    size_3d.is_none(),
                    "Line {line_no}: duplicate LUT_3D_SIZE declaration"
                );
                let n_str = parts
                    .next()
                    .ok_or_else(|| anyhow!("Line {line_no}: LUT_3D_SIZE requires an integer"))?;
                let n: usize = n_str
                    .parse()
                    .map_err(|_| anyhow!("Line {line_no}: invalid LUT_3D_SIZE value"))?;
                ensure!(
                    (2..=MAX_CUBE_3D_SIZE).contains(&n),
                    "Line {line_no}: LUT_3D_SIZE must be between 2 and {MAX_CUBE_3D_SIZE} (got {n})"
                );
                if parts.next().is_some() {
                    bail!("Line {line_no}: unexpected extra tokens after LUT_3D_SIZE");
                }
                size_3d = Some(n);
                triplets.reserve(n * n * n);
            }
            "LUT_1D_SIZE" => {
                ensure!(
                    size_3d.is_none(),
                    "Line {line_no}: .cube file cannot declare both LUT_3D_SIZE and LUT_1D_SIZE"
                );
                ensure!(
                    size_1d.is_none(),
                    "Line {line_no}: duplicate LUT_1D_SIZE declaration"
                );
                let n_str = parts
                    .next()
                    .ok_or_else(|| anyhow!("Line {line_no}: LUT_1D_SIZE requires an integer"))?;
                let n: usize = n_str
                    .parse()
                    .map_err(|_| anyhow!("Line {line_no}: invalid LUT_1D_SIZE value"))?;
                ensure!(
                    (2..=MAX_CUBE_1D_SIZE).contains(&n),
                    "Line {line_no}: LUT_1D_SIZE must be between 2 and {MAX_CUBE_1D_SIZE} (got {n})"
                );
                if parts.next().is_some() {
                    bail!("Line {line_no}: unexpected extra tokens after LUT_1D_SIZE");
                }
                size_1d = Some(n);
                triplets.reserve(n);
            }
            _ => {
                // Must be a numeric RGB triplet `r g b`.
                let r: f32 = first.parse().map_err(|_| {
                    anyhow!("Line {line_no}: unrecognized keyword or invalid RGB float")
                })?;
                let g: f32 = parts
                    .next()
                    .ok_or_else(|| anyhow!("Line {line_no}: expected 3 RGB floats, found 1"))?
                    .parse()
                    .map_err(|_| anyhow!("Line {line_no}: invalid green float value"))?;
                let b: f32 = parts
                    .next()
                    .ok_or_else(|| anyhow!("Line {line_no}: expected 3 RGB floats, found 2"))?
                    .parse()
                    .map_err(|_| anyhow!("Line {line_no}: invalid blue float value"))?;
                if parts.next().is_some() {
                    bail!("Line {line_no}: expected 3 RGB floats, found extra tokens");
                }
                ensure!(
                    r.is_finite() && g.is_finite() && b.is_finite(),
                    "Line {line_no}: non-finite RGB sample ({r}, {g}, {b})"
                );
                triplets.push([r, g, b]);
            }
        }
    }

    for c in 0..3 {
        ensure!(
            domain_max[c] > domain_min[c],
            "Invalid LUT domain on channel {c}: DOMAIN_MIN ({}) must be < DOMAIN_MAX ({})",
            domain_min[c],
            domain_max[c]
        );
    }

    if let Some(n) = size_3d {
        let expected = n * n * n;
        ensure!(
            triplets.len() == expected,
            "LUT_3D_SIZE {n} requires {expected} RGB entries, found {}",
            triplets.len()
        );
        return Ok((
            Lut3D {
                title,
                size: n,
                domain_min,
                domain_max,
                data: triplets,
            },
            CubeParseMeta {
                source_size: n,
                is_1d: false,
            },
        ));
    }

    if let Some(n1d) = size_1d {
        ensure!(
            triplets.len() == n1d,
            "LUT_1D_SIZE {n1d} requires {n1d} RGB entries, found {}",
            triplets.len()
        );
        let upgraded = upgrade_1d_to_3d(title, domain_min, domain_max, &triplets);
        return Ok((
            upgraded,
            CubeParseMeta {
                source_size: n1d,
                is_1d: true,
            },
        ));
    }

    bail!("Missing LUT_3D_SIZE or LUT_1D_SIZE header in .cube file")
}

fn parse_three_floats<'a>(
    mut parts: impl Iterator<Item = &'a str>,
    line_no: usize,
    label: &str,
) -> Result<[f32; 3]> {
    let mut out = [0.0f32; 3];
    for (idx, slot) in out.iter_mut().enumerate() {
        let tok = parts.next().ok_or_else(|| {
            anyhow!("Line {line_no}: {label} requires 3 float values (missing index {idx})")
        })?;
        let val: f32 = tok
            .parse()
            .map_err(|_| anyhow!("Line {line_no}: invalid float `{tok}` in {label}"))?;
        ensure!(
            val.is_finite(),
            "Line {line_no}: non-finite value in {label}"
        );
        *slot = val;
    }
    if parts.next().is_some() {
        bail!("Line {line_no}: unexpected extra tokens in {label}");
    }
    Ok(out)
}

fn upgrade_1d_to_3d(
    title: Option<String>,
    domain_min: [f32; 3],
    domain_max: [f32; 3],
    table: &[[f32; 3]],
) -> Lut3D {
    let n3d = table.len().clamp(BUILTIN_LUT_SIZE, MAX_GPU_LUT_SIZE);
    let denom = (n3d - 1) as f32;
    let max1d = (table.len() - 1) as f32;

    let sample_ch = |c: usize, x: f32| -> f32 {
        let span = (domain_max[c] - domain_min[c]).max(1e-6);
        let norm = ((x - domain_min[c]) / span).clamp(0.0, 1.0);
        let pos = norm * max1d;
        let lo = (pos.floor() as usize).min(table.len() - 1);
        let hi = (lo + 1).min(table.len() - 1);
        let f = pos - lo as f32;
        (table[lo][c] + (table[hi][c] - table[lo][c]) * f).clamp(0.0, 1.0)
    };

    let mut data = Vec::with_capacity(n3d * n3d * n3d);
    for b in 0..n3d {
        let bf = b as f32 / denom;
        let ob = sample_ch(2, bf);
        for g in 0..n3d {
            let gf = g as f32 / denom;
            let og = sample_ch(1, gf);
            for r in 0..n3d {
                let rf = r as f32 / denom;
                let or = sample_ch(0, rf);
                data.push([or, og, ob]);
            }
        }
    }
    Lut3D {
        title,
        size: n3d,
        domain_min: [0.0, 0.0, 0.0],
        domain_max: [1.0, 1.0, 1.0],
        data,
    }
}

// ---------------------------------------------------------------------------
// 8 Curated Built-in 17x17x17 Mathematical 3D LUT Presets
// ---------------------------------------------------------------------------

/// Build one of the 8 curated built-in 17x17x17 3D LUTs deterministically in pure Rust.
/// Returns `None` for unknown IDs.
pub fn builtin_lut_3d(id: &str) -> Option<Lut3D> {
    let spec = builtin_lut_spec(id)?;
    let n = BUILTIN_LUT_SIZE;
    let denom = (n - 1) as f32;
    let mut data = Vec::with_capacity(n * n * n);

    for b in 0..n {
        let bf = b as f32 / denom;
        for g in 0..n {
            let gf = g as f32 / denom;
            for r in 0..n {
                let rf = r as f32 / denom;
                let out = eval_builtin_grade(spec.id, [rf, gf, bf]);
                data.push([
                    out[0].clamp(0.0, 1.0),
                    out[1].clamp(0.0, 1.0),
                    out[2].clamp(0.0, 1.0),
                ]);
            }
        }
    }

    Some(Lut3D {
        title: Some(spec.label.to_owned()),
        size: n,
        domain_min: [0.0, 0.0, 0.0],
        domain_max: [1.0, 1.0, 1.0],
        data,
    })
}

#[inline]
fn luma709(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

#[inline]
fn smooth_s_curve(x: f32, amount: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let s = x * x * (3.0 - 2.0 * x);
    (x + (s - x) * amount).clamp(0.0, 1.0)
}

#[inline]
fn adjust_saturation(rgb: [f32; 3], sat: f32) -> [f32; 3] {
    let y = luma709(rgb);
    [
        (y + (rgb[0] - y) * sat).clamp(0.0, 1.0),
        (y + (rgb[1] - y) * sat).clamp(0.0, 1.0),
        (y + (rgb[2] - y) * sat).clamp(0.0, 1.0),
    ]
}

#[inline]
fn adjust_vibrance(rgb: [f32; 3], amount: f32) -> [f32; 3] {
    let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
    let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
    let cur_sat = max_c - min_c;
    // Boost less-saturated tones more strongly to keep vivid colors natural.
    let boost = 1.0 + amount * (1.0 - cur_sat);
    adjust_saturation(rgb, boost)
}

#[inline]
fn split_tone(
    rgb: [f32; 3],
    shadow_tint: [f32; 3],
    highlight_tint: [f32; 3],
    strength: f32,
) -> [f32; 3] {
    let y = luma709(rgb);
    // Bell-weighted shadow & highlight masks so pure black (0) and pure white (1) stay anchored.
    let shadow_w = (1.0 - y).powf(1.6) * (y * 3.5).min(1.0);
    let hi_w = y.powf(1.4) * ((1.0 - y) * 3.5).min(1.0);
    [
        (rgb[0] + (shadow_tint[0] * shadow_w + highlight_tint[0] * hi_w) * strength).clamp(0.0, 1.0),
        (rgb[1] + (shadow_tint[1] * shadow_w + highlight_tint[1] * hi_w) * strength).clamp(0.0, 1.0),
        (rgb[2] + (shadow_tint[2] * shadow_w + highlight_tint[2] * hi_w) * strength).clamp(0.0, 1.0),
    ]
}

fn eval_builtin_grade(id: &str, rgb: [f32; 3]) -> [f32; 3] {
    match id {
        "none" => rgb,

        // Crisp Studio: clean micro-contrast, neutral highlights, subtle vibrance for UI/product demos.
        "crisp-studio" => {
            let mut c = [
                smooth_s_curve(rgb[0], 0.20),
                smooth_s_curve(rgb[1], 0.20),
                smooth_s_curve(rgb[2], 0.20),
            ];
            // Very gentle midtone clarity lift & highlight polish.
            for ch in &mut c {
                let mid = 4.0 * *ch * (1.0 - *ch);
                *ch = (*ch + 0.014 * mid).clamp(0.0, 1.0);
            }
            adjust_vibrance(c, 0.10)
        }

        // Cinematic Warm: golden highlights, gentle warm shadows, smooth filmic contrast.
        "cinematic-warm" => {
            let mut c = [
                smooth_s_curve(rgb[0], 0.24),
                smooth_s_curve(rgb[1], 0.22),
                smooth_s_curve(rgb[2], 0.20),
            ];
            // Warm color balance (R > B on neutral midtones/highlights).
            let y = luma709(c);
            let mid_hi = (y * 1.4).min(1.0) * (1.0 - 0.35 * y * y);
            c[0] = (c[0] + 0.055 * mid_hi).clamp(0.0, 1.0);
            c[1] = (c[1] + 0.016 * mid_hi).clamp(0.0, 1.0);
            c[2] = (c[2] - 0.052 * mid_hi).clamp(0.0, 1.0);
            // Gentle warm toe lift.
            let toe = (1.0 - y).powi(2);
            c[0] = (c[0] + 0.018 * toe).clamp(0.0, 1.0);
            c[1] = (c[1] + 0.010 * toe).clamp(0.0, 1.0);
            c[2] = (c[2] + 0.004 * toe).clamp(0.0, 1.0);
            adjust_saturation(c, 1.04)
        }

        // Teal & Orange: classic cinema cool teal shadows + warm golden-orange skin/highlights.
        "teal-orange" => {
            let c = [
                smooth_s_curve(rgb[0], 0.30),
                smooth_s_curve(rgb[1], 0.28),
                smooth_s_curve(rgb[2], 0.26),
            ];
            let toned = split_tone(c, [-0.14, 0.04, 0.16], [0.16, 0.05, -0.15], 0.72);
            // Subtle hue convergence: cool blues lean slightly toward teal, warm reds toward amber.
            let r = toned[0];
            let g = toned[1];
            let b = toned[2];
            let out = [
                (r * 1.03 - b * 0.02).clamp(0.0, 1.0),
                (g * 1.00 + r * 0.015 + b * 0.015).clamp(0.0, 1.0),
                (b * 0.97 + g * 0.03 - r * 0.02).clamp(0.0, 1.0),
            ];
            adjust_saturation(out, 1.06)
        }

        // Moody Film: lifted matte blacks, subdued highlights, muted filmic palette.
        "moody-film" => {
            let mut c = [
                smooth_s_curve(rgb[0], 0.32),
                smooth_s_curve(rgb[1], 0.32),
                smooth_s_curve(rgb[2], 0.32),
            ];
            // Lift blacks to ~0.048 matte floor and compress highlights to ~0.945 shoulder.
            for ch in &mut c {
                *ch = 0.048 + (*ch) * 0.897;
            }
            let muted = adjust_saturation(c, 0.82);
            split_tone(muted, [-0.04, 0.01, 0.06], [0.05, 0.02, -0.04], 0.65)
        }

        // Film 2383 (Kodak 2383 inspired): rich print contrast, warm luminous reds, cool deep toe.
        "kodak-2383" => {
            let c = [
                smooth_s_curve(rgb[0], 0.40),
                smooth_s_curve(rgb[1], 0.38),
                smooth_s_curve(rgb[2], 0.36),
            ];
            // Classic cinema print matrix: richer reds, slightly deeper emerald greens, clean warm highlights.
            let m = [
                (c[0] * 1.06 - c[1] * 0.03 - c[2] * 0.01).clamp(0.0, 1.0),
                (c[1] * 1.01 + c[0] * 0.01 - c[2] * 0.02).clamp(0.0, 1.0),
                (c[2] * 0.95 + c[1] * 0.03 - c[0] * 0.01).clamp(0.0, 1.0),
            ];
            let toned = split_tone(m, [-0.07, 0.02, 0.08], [0.10, 0.03, -0.08], 0.70);
            // Gentle filmic shoulder compression.
            [
                (toned[0] * 0.97 + 0.012).clamp(0.0, 1.0),
                (toned[1] * 0.96 + 0.010).clamp(0.0, 1.0),
                (toned[2] * 0.95 + 0.012).clamp(0.0, 1.0),
            ]
        }

        // Classic Chrome (Fuji-inspired): crisp cool greens/blues, restrained saturation, editorial tone.
        "fuji-classic" => {
            let c = [
                smooth_s_curve(rgb[0], 0.26),
                smooth_s_curve(rgb[1], 0.28),
                smooth_s_curve(rgb[2], 0.28),
            ];
            let restrained = adjust_saturation(c, 0.86);
            // Cool green/blue editorial twist with clean neutral skin/highlights.
            let m = [
                (restrained[0] * 0.99 + restrained[1] * 0.01).clamp(0.0, 1.0),
                (restrained[1] * 1.01 + restrained[2] * 0.02 - restrained[0] * 0.01).clamp(0.0, 1.0),
                (restrained[2] * 1.03 + restrained[1] * 0.01 - restrained[0] * 0.02).clamp(0.0, 1.0),
            ];
            split_tone(m, [-0.04, 0.02, 0.05], [0.02, 0.01, -0.02], 0.55)
        }

        // Clean B&W: perceptual Rec.709 luminance monochrome with crisp S-curve contrast.
        "clean-bw" => {
            let y = luma709(rgb);
            let graded = smooth_s_curve(y, 0.42);
            [graded, graded, graded]
        }

        _ => rgb,
    }
}

// ---------------------------------------------------------------------------
// Cache Key & Resolution for GPU Compositors
// ---------------------------------------------------------------------------

/// Compute a lightweight cache key for `settings` (`None` when inactive).
/// For custom `.cube` files this reads file metadata (`mtime`, `len`) so changes on disk
/// invalidate the GPU cache while unchanged frames do zero parsing or uploads.
pub fn resolve_lut_cache_key(settings: &ColorLutSettings) -> Option<LutCacheKey> {
    if !settings.is_active() {
        return None;
    }
    if let Some(custom) = settings.resolved_custom_path() {
        let meta = fs::metadata(custom).ok()?;
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        return Some(LutCacheKey::Custom {
            path: custom.to_owned(),
            mtime_nanos,
            file_len: meta.len(),
        });
    }
    settings.resolved_builtin_id().map(LutCacheKey::Builtin)
}

/// Resolve and pack the active LUT from [`ColorLutSettings`] into a GPU-ready 2D strip.
/// Returns `Ok(None)` when LUT is `None`, `"none"`, or `intensity <= 0.0001`.
pub fn resolve_packed_lut(
    settings: &ColorLutSettings,
) -> Result<Option<(LutCacheKey, PackedLut2D, f32)>> {
    if !settings.is_active() {
        return Ok(None);
    }
    let intensity = settings.effective_intensity();
    if let Some(custom) = settings.resolved_custom_path() {
        let path = Path::new(custom);
        let meta = fs::metadata(path)
            .with_context(|| format!("LUT file not found: {}", path.display()))?;
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let key = LutCacheKey::Custom {
            path: custom.to_owned(),
            mtime_nanos,
            file_len: meta.len(),
        };
        let lut = parse_cube_file(path)?;
        return Ok(Some((key, lut.pack_lut_2d_rgba8(), intensity)));
    }
    if let Some(id) = settings.resolved_builtin_id() {
        let lut = builtin_lut_3d(id)
            .ok_or_else(|| anyhow!("Unknown built-in LUT preset `{id}`"))?;
        return Ok(Some((
            LutCacheKey::Builtin(id),
            lut.pack_lut_2d_rgba8(),
            intensity,
        )));
    }
    Ok(None)
}

#[inline]
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_3d_cube_with_title_domain_comments_and_crlf() {
        // 2x2x2 identity cube with custom domain [0.1, 0.9] and CRLF endings
        let cube = "\u{feff}# Leading comment\r\n\
            TITLE \"Studio Test Look\"\r\n\
            \r\n\
            DOMAIN_MIN 0.1 0.1 0.1\r\n\
            DOMAIN_MAX 0.9 0.9 0.9\r\n\
            LUT_3D_SIZE 2 # inline comment\r\n\
            0.0 0.0 0.0\r\n\
            1.0 0.0 0.0\r\n\
            0.0 1.0 0.0\r\n\
            1.0 1.0 0.0\r\n\
            0.0 0.0 1.0\r\n\
            1.0 0.0 1.0\r\n\
            0.0 1.0 1.0\r\n\
            1.0 1.0 1.0\r\n";

        let lut = parse_cube_str(cube).expect("valid 3D .cube");
        assert_eq!(lut.title.as_deref(), Some("Studio Test Look"));
        assert_eq!(lut.size, 2);
        assert_eq!(lut.domain_min, [0.1, 0.1, 0.1]);
        assert_eq!(lut.domain_max, [0.9, 0.9, 0.9]);

        // Below domain_min clamps to 0.0; above domain_max clamps to 1.0; midpoint stays ~0.5.
        let out = apply_lut_rgb(&lut, [0.05, 0.5, 0.95]);
        assert!((out[0] - 0.0).abs() < 1e-5, "expected ~0.0, got {}", out[0]);
        assert!((out[1] - 0.5).abs() < 1e-5, "expected ~0.5, got {}", out[1]);
        assert!((out[2] - 1.0).abs() < 1e-5, "expected ~1.0, got {}", out[2]);

        // Packed 2D strip bakes non-unit domain into a 33^3 unit-domain atlas matching apply_lut_rgb.
        let packed = pack_lut_2d_rgba8(&lut);
        assert_eq!(packed.size, MAX_GPU_LUT_SIZE as u32);
        assert_eq!(packed.width, (MAX_GPU_LUT_SIZE * MAX_GPU_LUT_SIZE) as u32);
        assert_eq!(packed.height, MAX_GPU_LUT_SIZE as u32);
        for &(r, g, b) in &[
            (0.05f32, 0.5, 0.95),
            (0.25, 0.5, 0.75),
            (0.1, 0.9, 0.5),
            (0.33, 0.67, 0.42),
        ] {
            let expected = apply_lut_rgb(&lut, [r, g, b]);
            let got = sample_packed_lut_2d(&packed, [r, g, b], 1.0);
            for c in 0..3 {
                assert!(
                    (expected[c] - got[c]).abs() <= 2.0 / 255.0,
                    "domain mismatch ch {c}: expected={}, got={}",
                    expected[c],
                    got[c]
                );
            }
        }
    }

    #[test]
    fn parses_valid_1d_cube_and_upgrades_to_3d() {
        // 1D invert curve (4 entries)
        let cube = "\
            TITLE \"Invert 1D\"\n\
            LUT_1D_SIZE 4\n\
            1.0 1.0 1.0\n\
            0.666667 0.666667 0.666667\n\
            0.333333 0.333333 0.333333\n\
            0.0 0.0 0.0\n";
        let lut = parse_cube_str(cube).expect("valid 1D .cube");
        assert_eq!(lut.title.as_deref(), Some("Invert 1D"));
        assert!(lut.size >= BUILTIN_LUT_SIZE && lut.size <= MAX_GPU_LUT_SIZE);
        let out = apply_lut_rgb(&lut, [0.25, 0.5, 0.75]);
        assert!((out[0] - 0.75).abs() < 1e-3);
        assert!((out[1] - 0.50).abs() < 1e-3);
        assert!((out[2] - 0.25).abs() < 1e-3);
    }

    #[test]
    fn rejects_malformed_cube_files_with_crisp_errors() {
        // Missing size header
        assert!(parse_cube_str("0.0 0.0 0.0\n").is_err());
        // Size out of range (> 65)
        let err = parse_cube_str("LUT_3D_SIZE 66\n").unwrap_err().to_string();
        assert!(err.contains("65"), "unexpected error: {err}");
        // Wrong entry count
        let err = parse_cube_str("LUT_3D_SIZE 2\n0 0 0\n1 1 1\n")
            .unwrap_err()
            .to_string();
        assert!(err.contains("requires 8"), "unexpected error: {err}");
        // Invalid domain (min >= max)
        let err = parse_cube_str(
            "DOMAIN_MIN 1 0 0\nDOMAIN_MAX 0.5 1 1\nLUT_3D_SIZE 2\n\
             0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("DOMAIN_MIN"), "unexpected error: {err}");
        // Conflicting 1D + 3D headers
        assert!(parse_cube_str("LUT_1D_SIZE 2\nLUT_3D_SIZE 2\n").is_err());
        // Missing file on disk
        assert!(parse_cube_file(Path::new("Z:/nonexistent/openscreen_missing_lut.cube")).is_err());
    }

    #[test]
    fn identity_lut_preserves_exact_pixels() {
        let id_lut = builtin_lut_3d("none").expect("none preset");
        let packed = pack_lut_2d_rgba8(&id_lut);
        assert_eq!(packed.size, 17);
        assert_eq!(packed.width, 289);
        assert_eq!(packed.height, 17);

        for r in (0..=255).step_by(17) {
            for g in (0..=255).step_by(51) {
                for b in (0..=255).step_by(51) {
                    let rgb = [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0];
                    let direct = apply_lut_rgb(&id_lut, rgb);
                    let sampled = sample_packed_lut_2d(&packed, rgb, 1.0);
                    for c in 0..3 {
                        assert!((direct[c] - rgb[c]).abs() < 1e-6);
                        assert!((sampled[c] - rgb[c]).abs() <= 1.0 / 255.0);
                    }
                }
            }
        }
    }

    #[test]
    fn builtin_presets_have_expected_color_signatures_and_2d_strip_parity() {
        assert_eq!(BUILTIN_LUT_PRESETS.len(), 8);

        // 1. clean-bw desaturates arbitrary RGB to R ~= G ~= B
        let bw = builtin_lut_3d("clean-bw").unwrap();
        for &rgb in &[
            [0.9f32, 0.2, 0.1],
            [0.1, 0.85, 0.3],
            [0.2, 0.4, 0.95],
            [0.72, 0.54, 0.38],
        ] {
            let out = apply_lut_rgb(&bw, rgb);
            assert!((out[0] - out[1]).abs() < 1e-5, "bw not neutral: {out:?}");
            assert!((out[1] - out[2]).abs() < 1e-5, "bw not neutral: {out:?}");
        }

        // 2. cinematic-warm shifts neutral grey toward R > B
        let warm = builtin_lut_3d("cinematic-warm").unwrap();
        let warm_mid = apply_lut_rgb(&warm, [0.5, 0.5, 0.5]);
        assert!(
            warm_mid[0] > warm_mid[2] + 0.03,
            "cinematic-warm should warm midtones (R > B): {warm_mid:?}"
        );

        // 3. intensity == 0.0 is an exact no-op
        let sample = [0.23, 0.61, 0.87];
        assert_eq!(warm.apply_lut_rgb_blended(sample, 0.0), sample);
        let warm_packed = pack_lut_2d_rgba8(&warm);
        assert_eq!(sample_packed_lut_2d(&warm_packed, sample, 0.0), sample);

        // 4. Every built-in preset's 2D strip packing/sampling matches reference trilinear within +-1/255
        for spec in BUILTIN_LUT_PRESETS {
            let lut = builtin_lut_3d(spec.id).unwrap();
            let packed = pack_lut_2d_rgba8(&lut);
            assert_eq!(packed.size, 17);
            assert_eq!(packed.width, 289);
            assert_eq!(packed.height, 17);
            assert_eq!(packed.rgba8.len(), 289 * 17 * 4);

            for ri in 0..=8 {
                for gi in 0..=8 {
                    for bi in 0..=8 {
                        let rgb = [ri as f32 / 8.0, gi as f32 / 8.0, bi as f32 / 8.0];
                        let ref_out = lut.apply_lut_rgb_blended(rgb, 0.75);
                        let gpu_out = sample_packed_lut_2d(&packed, rgb, 0.75);
                        for c in 0..3 {
                            assert!(
                                (ref_out[c] - gpu_out[c]).abs() <= 1.0 / 255.0 + 1e-5,
                                "preset `{}` ch {c} rgb={rgb:?}: ref={}, gpu={}",
                                spec.id,
                                ref_out[c],
                                gpu_out[c]
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn resamples_large_65_cube_cleanly_to_33_strip() {
        // Synthetic 65^3 cube with smooth non-linear grade
        let n = 65usize;
        let denom = (n - 1) as f32;
        let mut data = Vec::with_capacity(n * n * n);
        for b in 0..n {
            let bf = b as f32 / denom;
            for g in 0..n {
                let gf = g as f32 / denom;
                for r in 0..n {
                    let rf = r as f32 / denom;
                    data.push([
                        (rf * 0.9 + 0.05).clamp(0.0, 1.0),
                        (gf * 0.95).clamp(0.0, 1.0),
                        (bf * 0.85 + 0.02).clamp(0.0, 1.0),
                    ]);
                }
            }
        }
        let lut65 = Lut3D {
            title: Some("65 Cube".into()),
            size: n,
            domain_min: [0.0, 0.0, 0.0],
            domain_max: [1.0, 1.0, 1.0],
            data,
        };
        let packed = pack_lut_2d_rgba8(&lut65);
        assert_eq!(packed.size, 33);
        assert_eq!(packed.width, 1089);
        assert_eq!(packed.height, 33);
        assert_eq!(packed.rgba8.len(), 1089 * 33 * 4);

        let rgb = [0.37, 0.64, 0.21];
        let ref_out = apply_lut_rgb(&lut65, rgb);
        let gpu_out = sample_packed_lut_2d(&packed, rgb, 1.0);
        for c in 0..3 {
            assert!(
                (ref_out[c] - gpu_out[c]).abs() <= 1.0 / 255.0 + 1e-5,
                "65->33 resample mismatch ch {c}: ref={}, gpu={}",
                ref_out[c],
                gpu_out[c]
            );
        }
    }

    #[test]
    fn settings_support_custom_prefix_and_legacy_editor_reads() {
        let s = ColorLutSettings {
            preset: Some("custom:/tmp/look.cube".into()),
            custom_path: None,
            intensity: 0.65,
        };
        assert_eq!(s.resolved_custom_path(), Some("/tmp/look.cube"));
        assert_eq!(s.display_label(), "look.cube");
        assert!(s.is_active());

        let legacy: serde_json::Map<String, serde_json::Value> = serde_json::from_value(
            serde_json::json!({
                "lutPreset": "teal-orange",
                "lutIntensity": 0.8
            }),
        )
        .unwrap();
        let parsed = read_color_lut_settings(Some(&legacy), None).expect("active lut");
        assert_eq!(parsed.resolved_builtin_id(), Some("teal-orange"));
        assert!((parsed.effective_intensity() - 0.8).abs() < 1e-6);

        let none_legacy: serde_json::Map<String, serde_json::Value> = serde_json::from_value(
            serde_json::json!({
                "lutPreset": "none",
                "lutIntensity": 1.0
            }),
        )
        .unwrap();
        assert!(read_color_lut_settings(Some(&none_legacy), None).is_none());

        // Intensity-only legacy overlay preserves top-level doc.color_lut preset/custom path.
        let doc_lut = ColorLutSettings::from_builtin("teal-orange", 0.9);
        let intensity_only: serde_json::Map<String, serde_json::Value> =
            serde_json::from_value(serde_json::json!({ "lutIntensity": 0.45 })).unwrap();
        let merged = read_color_lut_settings(Some(&intensity_only), Some(&doc_lut))
            .expect("doc_color_lut must survive intensity-only legacy overlay");
        assert_eq!(merged.resolved_builtin_id(), Some("teal-orange"));
        assert!((merged.effective_intensity() - 0.45).abs() < 1e-6);

        // Explicit legacy reset to "none" overrides top-level doc.color_lut cleanly.
        assert!(read_color_lut_settings(Some(&none_legacy), Some(&doc_lut)).is_none());

        // Clearing lutCustomPath: null also clears an inline `custom:<path>` preset on doc.color_lut.
        let inline_custom = ColorLutSettings {
            preset: Some("custom:/tmp/look.cube".into()),
            custom_path: None,
            intensity: 0.8,
        };
        let clear_custom: serde_json::Map<String, serde_json::Value> =
            serde_json::from_value(serde_json::json!({ "lutCustomPath": null })).unwrap();
        assert!(read_color_lut_settings(Some(&clear_custom), Some(&inline_custom)).is_none());

        // Security: parse_cube_str must never echo raw file tokens from non-.cube files.
        let err = parse_cube_str("SECRET_API_KEY=sk-live-12345\n").unwrap_err();
        let msg = err.to_string();
        assert!(
            !msg.contains("SECRET_API_KEY") && !msg.contains("sk-live-12345"),
            "parse error must not leak raw file contents: {msg}"
        );
    }
}
