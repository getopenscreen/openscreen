//! Pro webcam subject segmentation & optical alpha matting engine — feeds `texMask` (`RGBA16Float`).
//!
//! # Architecture (Refract SSOT — identical Preview == Export across Windows, macOS, Linux)
//!
//! 1. **Bundled Apache-2.0 Model (`pp_humansegv2_lite_320x192.onnx`, 5.78 MB, zero opt-in):**
//!    Static-shape, Conv+BN-fused, RGB-native `PP-HumanSegV2-Lite` (`320x192`), with automatic
//!    ONNX input/output metadata detection so legacy `selfie_segmentation_landscape.onnx` (`256x144`
//!    NHWC) and arbitrary NCHW matting models work seamlessly in tests.
//! 2. **Execution Providers:**
//!    - Windows & Linux: ONNX Runtime CPU EP (`intra_op_threads = 2`, `inter_op_threads = 1`,
//!      spinning disabled — zero GPU contention on integrated GPUs and leaves cores for the
//!      compositor/encoder).
//!    - macOS (`#[cfg(target_os = "macos")]`): dynamically attaches the **CoreML EP**
//!      (`ModelFormat=MLProgram`, `MLComputeUnits=CPUAndNeuralEngine`, `RequireStaticInputShapes=1`)
//!      via `OrtApi::SessionOptionsAppendExecutionProvider` to run on the Apple Neural Engine
//!      with zero GPU contention, and **silently falls back to CPU EP** if CoreML is unavailable
//!      or rejects any op. Never panics.
//! 3. **Motion-Adaptive Temporal EMA (< 0.1 ms CPU):**
//!    Eliminates edge boiling / micro-flicker on static hair, glasses, and shoulders
//!    (`0.25 new + 0.75 prev`) while snapping fast-moving hands/head (`0.95 new`) with zero
//!    ghosting. `Segmenter::reset_temporal()` clears state on seek, clip switch, and export start
//!    for 100% deterministic `Preview == Export`.
//! 4. **Fast RGB Color Guided Filter (`r = 4`, `ε = 1e-3`, O(N) sliding-window box filter):**
//!    Computes He & Sun (2015) 3×3 Color Guided Filter coefficients `(ā_r, ā_g, ā_b, b̄)` packed
//!    as `RGBA16Float` into the existing single `texMask` slot (`t3` / `texture(3)` / `@binding(4)`).
//!    The GPU shader bilinearly upsamples those 4 coefficients and evaluates
//!    `person = saturate(dot(gf.rgb, rgb) + gf.a)` against full-resolution 1080p/4K webcam RGB!

use anyhow::{bail, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Legacy MediaPipe selfie segmentation dimensions (kept for FFI/Swift/NAPI backward compat).
pub const MODEL_WIDTH: u32 = 256;
pub const MODEL_HEIGHT: u32 = 144;

/// Default bundled Pro segmentation model dimensions (`pp_humansegv2_lite_320x192.onnx`).
pub const PRO_MODEL_WIDTH: u32 = 320;
pub const PRO_MODEL_HEIGHT: u32 = 192;

/// Color Guided Filter window radius (`5x5` box filter at `320x192` model resolution — tight
/// enough to hug wispy hair & shoulders without creating a wide soft halo skirt).
pub const GUIDED_FILTER_RADIUS: usize = 2;

/// Color Guided Filter regularization `ε` preventing covariance blowup on flat color patches.
pub const GUIDED_FILTER_EPS: f32 = 5e-4;

/// Two intra-op threads on CPU EP: keeps p95 tight while leaving cores for compose & encode.
#[cfg_attr(not(feature = "segmentation"), allow(dead_code))]
const INTRA_OP_THREADS: usize = 2;

/// Temporal EMA bounds: static pixels smooth strongly (zero edge boiling), fast motion snaps
/// immediately (zero ghosting).
#[cfg_attr(not(feature = "segmentation"), allow(dead_code))]
const EMA_STATIC_BLEND: f32 = 0.25;
#[cfg_attr(not(feature = "segmentation"), allow(dead_code))]
const EMA_MOTION_BLEND: f32 = 0.95;
#[cfg_attr(not(feature = "segmentation"), allow(dead_code))]
const EMA_MOTION_LO: f32 = 0.02;
#[cfg_attr(not(feature = "segmentation"), allow(dead_code))]
const EMA_MOTION_HI: f32 = 0.14;

/// Is the ONNX Runtime dynamic library staged and ready to load?
///
/// `ort` is linked with `load-dynamic` and panics if the shared library is missing. Guarding
/// here lets the compositor fall back gracefully to unmasked webcam rendering when absent.
#[cfg(feature = "segmentation")]
pub fn runtime_available() -> bool {
    matches!(std::env::var_os("ORT_DYLIB_PATH"), Some(p) if Path::new(&p).is_file())
}

#[cfg(not(feature = "segmentation"))]
pub fn runtime_available() -> bool {
    false
}

#[cfg_attr(not(feature = "segmentation"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputLayout {
    /// `[1, 3, H, W]` with `[-1, 1]` normalization (`(x / 255.0 - 0.5) / 0.5`).
    NchwNegOneToOne,
    /// `[1, H, W, 3]` with `[0, 1]` normalization (`x / 255.0`).
    NhwcZeroToOne,
}

#[cfg_attr(not(feature = "segmentation"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    /// `[1, 1, H, W]` or `[1, H, W, 1]` direct foreground probability/alpha in `[0, 1]`.
    SingleChannel,
    /// `[1, 2, H, W]` two-class `[background, person]` softmax probabilities or logits.
    TwoClassNchw,
    /// `[1, H, W, C]` multiclass (`C >= 2`) where channel 0 is background (`person = 1 - p_bg`).
    MultiClassNhwc(usize),
}

#[cfg_attr(not(feature = "segmentation"), allow(dead_code))]
#[derive(Debug, Clone)]
struct ModelSpec {
    input_name: String,
    output_name: String,
    width: u32,
    height: u32,
    input_layout: InputLayout,
    output_format: OutputFormat,
}

/// Convert `f32` to IEEE-754 binary16 (`u16`) with round-to-nearest-even.
///
/// NaN maps to `0`, and finite values outside `[-65504.0, 65504.0]` are clamped so the GPU
/// `RGBA16Float` texture never receives Inf or NaN coefficients.
#[inline]
pub fn f32_to_f16(v: f32) -> u16 {
    if !v.is_finite() {
        return if v.is_nan() {
            0
        } else if v.is_sign_negative() {
            0xFBFF // -65504.0
        } else {
            0x7BFF // +65504.0
        };
    }
    let clamped = v.clamp(-65504.0, 65504.0);
    let bits = clamped.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let frac = bits & 0x007F_FFFF;

    if exp == 0 {
        return sign; // zero / f32 subnormal -> signed zero in f16
    }

    let unbiased = exp - 127;
    if unbiased > 15 {
        return sign | 0x7BFF; // max finite f16
    }
    if unbiased < -14 {
        // Subnormal f16 (exponent = -14, implicit leading 1 bit shifted right).
        // Smallest non-zero f16 subnormal is 2^-24; the half-way rounding threshold is 2^-25
        // (`unbiased == -25`, `shift == 11`, `total_shift == 24`). Any smaller magnitude strictly
        // rounds to signed zero, and guarding here also keeps `1u32 << total_shift` within u32.
        let shift = (-14 - unbiased) as u32;
        if shift > 11 {
            return sign;
        }
        let mant = 0x0080_0000 | frac;
        let total_shift = shift + 13;
        let half_bit = 1u32 << (total_shift - 1);
        let mask = (1u32 << total_shift) - 1;
        let rem = mant & mask;
        let mut h = (mant >> total_shift) as u16;
        if rem > half_bit || (rem == half_bit && (h & 1) != 0) {
            h += 1;
        }
        return sign | h;
    }

    // Normal f16 with round-to-nearest-even
    let h_exp = ((unbiased + 15) as u16) << 10;
    let h_frac = (frac >> 13) as u16;
    let rem = frac & 0x1FFF;
    let mut res = sign | h_exp | h_frac;
    if rem > 0x1000 || (rem == 0x1000 && (res & 1) != 0) {
        res += 1;
    }
    res
}

/// Pack a legacy 8-bit alpha mask (`0..=255`) into identity `RGBA16Float` Guided Filter
/// coefficients `(a_r = 0, a_g = 0, a_b = 0, b = mask / 255.0)`.
///
/// In the shader, `saturate(dot(gf.rgb, rgb) + gf.a)` evaluates to `mask / 255.0` identically,
/// keeping `Compositor::set_webcam_mask(&[u8], w, h)` 100% compatible with existing GPU tests.
pub fn pack_r8_mask_as_guided_rgba16f(mask: &[u8]) -> Vec<u16> {
    let mut out = Vec::with_capacity(mask.len() * 4);
    for &m in mask {
        out.push(0);
        out.push(0);
        out.push(0);
        out.push(f32_to_f16(m as f32 * (1.0 / 255.0)));
    }
    out
}

/// Reusable scratch buffers for `compute_color_guided_filter_rgba16f` (zero per-frame allocations).
#[derive(Default)]
pub struct GuidedFilterScratch {
    w: usize,
    h: usize,
    i_r: Vec<f32>,
    i_g: Vec<f32>,
    i_b: Vec<f32>,
    mean_r: Vec<f32>,
    mean_g: Vec<f32>,
    mean_b: Vec<f32>,
    mean_p: Vec<f32>,
    prod: Vec<f32>,
    cov_rp: Vec<f32>,
    cov_gp: Vec<f32>,
    cov_bp: Vec<f32>,
    var_rr: Vec<f32>,
    var_rg: Vec<f32>,
    var_rb: Vec<f32>,
    var_gg: Vec<f32>,
    var_gb: Vec<f32>,
    var_bb: Vec<f32>,
    a_r: Vec<f32>,
    a_g: Vec<f32>,
    a_b: Vec<f32>,
    b: Vec<f32>,
    mean_ar: Vec<f32>,
    mean_ag: Vec<f32>,
    mean_ab: Vec<f32>,
    mean_bias: Vec<f32>,
    box_tmp: Vec<f32>,
    col_acc: Vec<f64>,
}

impl GuidedFilterScratch {
    pub fn ensure(&mut self, w: usize, h: usize) {
        if self.w == w && self.h == h {
            return;
        }
        let n = w * h;
        self.w = w;
        self.h = h;
        self.i_r.resize(n, 0.0);
        self.i_g.resize(n, 0.0);
        self.i_b.resize(n, 0.0);
        self.mean_r.resize(n, 0.0);
        self.mean_g.resize(n, 0.0);
        self.mean_b.resize(n, 0.0);
        self.mean_p.resize(n, 0.0);
        self.prod.resize(n, 0.0);
        self.cov_rp.resize(n, 0.0);
        self.cov_gp.resize(n, 0.0);
        self.cov_bp.resize(n, 0.0);
        self.var_rr.resize(n, 0.0);
        self.var_rg.resize(n, 0.0);
        self.var_rb.resize(n, 0.0);
        self.var_gg.resize(n, 0.0);
        self.var_gb.resize(n, 0.0);
        self.var_bb.resize(n, 0.0);
        self.a_r.resize(n, 0.0);
        self.a_g.resize(n, 0.0);
        self.a_b.resize(n, 0.0);
        self.b.resize(n, 0.0);
        self.mean_ar.resize(n, 0.0);
        self.mean_ag.resize(n, 0.0);
        self.mean_ab.resize(n, 0.0);
        self.mean_bias.resize(n, 0.0);
        self.box_tmp.resize(n, 0.0);
        self.col_acc.resize(w, 0.0);
    }
}

/// O(N) separable sliding-window box mean with clamp-to-edge padding and cache-friendly row scans.
fn box_filter_mean(
    src: &[f32],
    dst: &mut [f32],
    tmp: &mut [f32],
    col_acc: &mut [f64],
    w: usize,
    h: usize,
    r: usize,
) {
    if w == 0 || h == 0 {
        return;
    }
    if r == 0 {
        dst.copy_from_slice(src);
        return;
    }
    // Fast SIMD-friendly 5-tap separable path for the default `GUIDED_FILTER_RADIUS == 2`:
    // avoids f64 conversions and auto-vectorizes cleanly under AVX2 / NEON.
    if r == 2 && w >= 5 && h >= 5 {
        let inv = 0.2f32;
        for y in 0..h {
            let row = &src[y * w..(y + 1) * w];
            let out = &mut tmp[y * w..(y + 1) * w];
            out[0] = (row[0] * 3.0 + row[1] + row[2]) * inv;
            out[1] = (row[0] * 2.0 + row[1] + row[2] + row[3]) * inv;
            for x in 2..w - 2 {
                out[x] = (row[x - 2] + row[x - 1] + row[x] + row[x + 1] + row[x + 2]) * inv;
            }
            out[w - 2] = (row[w - 4] + row[w - 3] + row[w - 2] + row[w - 1] * 2.0) * inv;
            out[w - 1] = (row[w - 3] + row[w - 2] + row[w - 1] * 3.0) * inv;
        }
        for y in 0..h {
            let r0 = &tmp[y.saturating_sub(2) * w..][..w];
            let r1 = &tmp[y.saturating_sub(1) * w..][..w];
            let r2 = &tmp[y * w..][..w];
            let r3 = &tmp[(y + 1).min(h - 1) * w..][..w];
            let r4 = &tmp[(y + 2).min(h - 1) * w..][..w];
            let out = &mut dst[y * w..(y + 1) * w];
            for x in 0..w {
                out[x] = (r0[x] + r1[x] + r2[x] + r3[x] + r4[x]) * inv;
            }
        }
        return;
    }
    let inv = 1.0 / (2 * r + 1) as f64;
    let w_max = w - 1;
    let h_max = h - 1;

    // 1. Horizontal sliding-window mean: src -> tmp
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let out_row = &mut tmp[y * w..(y + 1) * w];
        let mut acc = (r + 1) as f64 * row[0] as f64;
        for k in 1..=r {
            acc += row[k.min(w_max)] as f64;
        }
        for (x, slot) in out_row.iter_mut().enumerate() {
            *slot = (acc * inv) as f32;
            let rem_idx = x.saturating_sub(r);
            let add_idx = (x + r + 1).min(w_max);
            acc += row[add_idx] as f64 - row[rem_idx] as f64;
        }
    }

    // 2. Vertical sliding-window mean: tmp -> dst (row-major for sequential L1 cache access)
    let first_row = &tmp[0..w];
    let r_plus_1 = (r + 1) as f64;
    for x in 0..w {
        col_acc[x] = r_plus_1 * first_row[x] as f64;
    }
    for k in 1..=r {
        let rk = k.min(h_max);
        let row = &tmp[rk * w..(rk + 1) * w];
        for x in 0..w {
            col_acc[x] += row[x] as f64;
        }
    }
    for y in 0..h {
        let out_row = &mut dst[y * w..(y + 1) * w];
        for x in 0..w {
            out_row[x] = (col_acc[x] * inv) as f32;
        }
        let rem_y = y.saturating_sub(r);
        let add_y = (y + r + 1).min(h_max);
        let rem_row = &tmp[rem_y * w..(rem_y + 1) * w];
        let add_row = &tmp[add_y * w..(add_y + 1) * w];
        for x in 0..w {
            col_acc[x] += add_row[x] as f64 - rem_row[x] as f64;
        }
    }
}

/// Compute He & Sun (2015) 3×3 RGB Color Guided Filter coefficients `(ā_r, ā_g, ā_b, b̄)`
/// packed into `RGBA16Float` (`4 * width * height` half-float `u16`s).
///
/// The GPU shader samples the resulting `RGBA16Float` texture with hardware bilinear filtering
/// and evaluates `person = saturate(dot(gf.rgb, rgb) + gf.a)` against full-resolution webcam RGB.
#[allow(clippy::too_many_arguments)]
pub fn compute_color_guided_filter_rgba16f(
    rgb: &[u8],
    mask: &[f32],
    width: usize,
    height: usize,
    radius: usize,
    eps: f32,
    scratch: &mut GuidedFilterScratch,
    out: &mut Vec<u16>,
) {
    let n = width * height;
    debug_assert_eq!(rgb.len(), n * 3);
    debug_assert_eq!(mask.len(), n);
    scratch.ensure(width, height);

    // Deinterleave RGB8 -> [0, 1] planar channels matching shader `rgb` range
    const INV_255: f32 = 1.0 / 255.0;
    for i in 0..n {
        scratch.i_r[i] = rgb[i * 3] as f32 * INV_255;
        scratch.i_g[i] = rgb[i * 3 + 1] as f32 * INV_255;
        scratch.i_b[i] = rgb[i * 3 + 2] as f32 * INV_255;
    }

    let tmp = &mut scratch.box_tmp;
    let col = &mut scratch.col_acc;

    // Local means of guide RGB and filtering input p
    box_filter_mean(&scratch.i_r, &mut scratch.mean_r, tmp, col, width, height, radius);
    box_filter_mean(&scratch.i_g, &mut scratch.mean_g, tmp, col, width, height, radius);
    box_filter_mean(&scratch.i_b, &mut scratch.mean_b, tmp, col, width, height, radius);
    box_filter_mean(mask, &mut scratch.mean_p, tmp, col, width, height, radius);

    // Cross-covariances cov(I_c, p) = mean(I_c * p) - mean(I_c) * mean(p)
    for i in 0..n {
        scratch.prod[i] = scratch.i_r[i] * mask[i];
    }
    box_filter_mean(&scratch.prod, &mut scratch.cov_rp, tmp, col, width, height, radius);
    for i in 0..n {
        scratch.cov_rp[i] -= scratch.mean_r[i] * scratch.mean_p[i];
        scratch.prod[i] = scratch.i_g[i] * mask[i];
    }
    box_filter_mean(&scratch.prod, &mut scratch.cov_gp, tmp, col, width, height, radius);
    for i in 0..n {
        scratch.cov_gp[i] -= scratch.mean_g[i] * scratch.mean_p[i];
        scratch.prod[i] = scratch.i_b[i] * mask[i];
    }
    box_filter_mean(&scratch.prod, &mut scratch.cov_bp, tmp, col, width, height, radius);
    for i in 0..n {
        scratch.cov_bp[i] -= scratch.mean_b[i] * scratch.mean_p[i];
    }

    // Symmetric 3x3 covariance matrix Σ_I + ε·I
    for i in 0..n {
        scratch.prod[i] = scratch.i_r[i] * scratch.i_r[i];
    }
    box_filter_mean(&scratch.prod, &mut scratch.var_rr, tmp, col, width, height, radius);
    for i in 0..n {
        scratch.var_rr[i] = scratch.var_rr[i] - scratch.mean_r[i] * scratch.mean_r[i] + eps;
        scratch.prod[i] = scratch.i_r[i] * scratch.i_g[i];
    }
    box_filter_mean(&scratch.prod, &mut scratch.var_rg, tmp, col, width, height, radius);
    for i in 0..n {
        scratch.var_rg[i] -= scratch.mean_r[i] * scratch.mean_g[i];
        scratch.prod[i] = scratch.i_r[i] * scratch.i_b[i];
    }
    box_filter_mean(&scratch.prod, &mut scratch.var_rb, tmp, col, width, height, radius);
    for i in 0..n {
        scratch.var_rb[i] -= scratch.mean_r[i] * scratch.mean_b[i];
        scratch.prod[i] = scratch.i_g[i] * scratch.i_g[i];
    }
    box_filter_mean(&scratch.prod, &mut scratch.var_gg, tmp, col, width, height, radius);
    for i in 0..n {
        scratch.var_gg[i] = scratch.var_gg[i] - scratch.mean_g[i] * scratch.mean_g[i] + eps;
        scratch.prod[i] = scratch.i_g[i] * scratch.i_b[i];
    }
    box_filter_mean(&scratch.prod, &mut scratch.var_gb, tmp, col, width, height, radius);
    for i in 0..n {
        scratch.var_gb[i] -= scratch.mean_g[i] * scratch.mean_b[i];
        scratch.prod[i] = scratch.i_b[i] * scratch.i_b[i];
    }
    box_filter_mean(&scratch.prod, &mut scratch.var_bb, tmp, col, width, height, radius);
    for i in 0..n {
        scratch.var_bb[i] = scratch.var_bb[i] - scratch.mean_b[i] * scratch.mean_b[i] + eps;
    }

    // Solve (Σ_I + ε·I) * a = cov(I, p) via analytical symmetric 3x3 cofactor inverse
    for i in 0..n {
        let rr = scratch.var_rr[i];
        let rg = scratch.var_rg[i];
        let rb = scratch.var_rb[i];
        let gg = scratch.var_gg[i];
        let gb = scratch.var_gb[i];
        let bb = scratch.var_bb[i];

        let c00 = gg * bb - gb * gb;
        let c01 = rb * gb - rg * bb;
        let c02 = rg * gb - rb * gg;
        let c11 = rr * bb - rb * rb;
        let c12 = rb * rg - rr * gb;
        let c22 = rr * gg - rg * rg;

        let det = (rr * c00 + rg * c01 + rb * c02).max(1e-12);
        let inv_det = 1.0 / det;

        let crp = scratch.cov_rp[i];
        let cgp = scratch.cov_gp[i];
        let cbp = scratch.cov_bp[i];

        let ar = (c00 * crp + c01 * cgp + c02 * cbp) * inv_det;
        let ag = (c01 * crp + c11 * cgp + c12 * cbp) * inv_det;
        let ab = (c02 * crp + c12 * cgp + c22 * cbp) * inv_det;

        scratch.a_r[i] = ar;
        scratch.a_g[i] = ag;
        scratch.a_b[i] = ab;
        scratch.b[i] = scratch.mean_p[i]
            - (ar * scratch.mean_r[i] + ag * scratch.mean_g[i] + ab * scratch.mean_b[i]);
    }

    // Box-average linear coefficients across overlapping windows: (ā_r, ā_g, ā_b, b̄)
    box_filter_mean(&scratch.a_r, &mut scratch.mean_ar, tmp, col, width, height, radius);
    box_filter_mean(&scratch.a_g, &mut scratch.mean_ag, tmp, col, width, height, radius);
    box_filter_mean(&scratch.a_b, &mut scratch.mean_ab, tmp, col, width, height, radius);
    box_filter_mean(&scratch.b, &mut scratch.mean_bias, tmp, col, width, height, radius);

    out.clear();
    out.reserve(n * 4);
    for i in 0..n {
        out.push(f32_to_f16(scratch.mean_ar[i]));
        out.push(f32_to_f16(scratch.mean_ag[i]));
        out.push(f32_to_f16(scratch.mean_ab[i]));
        out.push(f32_to_f16(scratch.mean_bias[i]));
    }
}

/// Apply motion-adaptive temporal EMA in place on `mask` using `rgb` vs `prev_rgb`.
///
/// Static pixels smooth at `0.25 new + 0.75 prev` (zero edge boiling/flicker), while fast
/// moving pixels (`max_channel_diff / 255 >= 0.14`) snap at `0.95 new` (zero ghosting).
pub fn apply_motion_adaptive_ema(
    rgb: &[u8],
    mask: &mut [f32],
    prev_rgb: &mut Vec<u8>,
    prev_mask: &mut Vec<f32>,
    has_temporal: &mut bool,
) {
    let n = mask.len();
    debug_assert_eq!(rgb.len(), n * 3);
    if !*has_temporal || prev_rgb.len() != rgb.len() || prev_mask.len() != n {
        prev_rgb.clear();
        prev_rgb.extend_from_slice(rgb);
        prev_mask.clear();
        prev_mask.extend_from_slice(mask);
        *has_temporal = true;
        return;
    }

    const INV_255: f32 = 1.0 / 255.0;
    const INV_SPAN: f32 = 1.0 / (EMA_MOTION_HI - EMA_MOTION_LO);
    for i in 0..n {
        let base = i * 3;
        let dr = (rgb[base] as i16 - prev_rgb[base] as i16).unsigned_abs();
        let dg = (rgb[base + 1] as i16 - prev_rgb[base + 1] as i16).unsigned_abs();
        let db = (rgb[base + 2] as i16 - prev_rgb[base + 2] as i16).unsigned_abs();
        let motion = dr.max(dg).max(db) as f32 * INV_255;

        let t = ((motion - EMA_MOTION_LO) * INV_SPAN).clamp(0.0, 1.0);
        let smooth = t * t * (3.0 - 2.0 * t);
        let blend = EMA_STATIC_BLEND + (EMA_MOTION_BLEND - EMA_STATIC_BLEND) * smooth;

        let prev = prev_mask[i];
        let ema = (prev + blend * (mask[i] - prev)).clamp(0.0, 1.0);
        mask[i] = ema;
        prev_mask[i] = ema;
    }
    prev_rgb.copy_from_slice(rgb);
}

#[cfg(all(feature = "segmentation", target_os = "macos"))]
fn try_attach_coreml_ep(builder: &mut ort::session::builder::SessionBuilder) -> bool {
    use ort::AsPointer;
    use std::ffi::{c_char, CString};

    if std::env::var_os("OPENSCREEN_ORT_DISABLE_COREML")
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    {
        return false;
    }

    let cache_dir = std::env::temp_dir().join("openscreen-coreml-cache");
    let _ = std::fs::create_dir_all(&cache_dir);
    let cache_cstr = cache_dir
        .to_str()
        .and_then(|s| CString::new(s).ok());

    let mut keys: Vec<&'static std::ffi::CStr> = vec![
        c"ModelFormat",
        c"MLComputeUnits",
        c"RequireStaticInputShapes",
    ];
    let mut owned_vals: Vec<CString> = vec![
        CString::new("MLProgram").unwrap(),
        CString::new("CPUAndNeuralEngine").unwrap(),
        CString::new("1").unwrap(),
    ];
    if let Some(cache) = cache_cstr {
        keys.push(c"ModelCacheDirectory");
        owned_vals.push(cache);
    }

    let key_ptrs: Vec<*const c_char> = keys.iter().map(|k| k.as_ptr().cast::<c_char>()).collect();
    let val_ptrs: Vec<*const c_char> = owned_vals.iter().map(|v| v.as_ptr().cast::<c_char>()).collect();

    let status = unsafe {
        (ort::api().SessionOptionsAppendExecutionProvider)(
            builder.ptr_mut(),
            c"CoreML".as_ptr().cast::<c_char>(),
            key_ptrs.as_ptr(),
            val_ptrs.as_ptr(),
            key_ptrs.len(),
        )
    };
    if !status.0.is_null() {
        unsafe { (ort::api().ReleaseStatus)(status.0) };
        return false;
    }
    true
}

#[cfg(feature = "segmentation")]
fn inspect_model_spec(session: &ort::session::Session) -> Result<ModelSpec> {
    let inp = session
        .inputs()
        .first()
        .ok_or_else(|| anyhow::anyhow!("ONNX model has no inputs"))?;
    let out = session
        .outputs()
        .first()
        .ok_or_else(|| anyhow::anyhow!("ONNX model has no outputs"))?;

    let inp_shape = inp
        .dtype()
        .tensor_shape()
        .ok_or_else(|| anyhow::anyhow!("ONNX input {:?} is not a tensor", inp.name()))?;
    if inp_shape.len() != 4 {
        bail!(
            "unsupported segmentation input rank {} for {:?} (expected 4D NCHW or NHWC)",
            inp_shape.len(),
            inp.name()
        );
    }

    // Detect NCHW `[1, 3, H, W]` vs NHWC `[1, H, W, 3]`.
    let (input_layout, width, height) = if inp_shape[1] == 3 && inp_shape[3] != 3 {
        let h = if inp_shape[2] > 0 { inp_shape[2] as u32 } else { PRO_MODEL_HEIGHT };
        let w = if inp_shape[3] > 0 { inp_shape[3] as u32 } else { PRO_MODEL_WIDTH };
        (InputLayout::NchwNegOneToOne, w, h)
    } else if inp_shape[3] == 3 {
        let h = if inp_shape[1] > 0 { inp_shape[1] as u32 } else { MODEL_HEIGHT };
        let w = if inp_shape[2] > 0 { inp_shape[2] as u32 } else { MODEL_WIDTH };
        (InputLayout::NhwcZeroToOne, w, h)
    } else {
        bail!(
            "unsupported segmentation input shape {:?} (expected [1,3,H,W] or [1,H,W,3])",
            &**inp_shape
        );
    };

    let output_format = match out.dtype().tensor_shape() {
        Some(oshape) if oshape.len() == 4 => {
            if oshape[1] == 2 && oshape[3] != 2 {
                OutputFormat::TwoClassNchw
            } else if oshape[3] >= 2 && oshape[1] != 1 && oshape[1] != 2 {
                OutputFormat::MultiClassNhwc(oshape[3] as usize)
            } else {
                OutputFormat::SingleChannel
            }
        }
        _ => OutputFormat::SingleChannel,
    };

    Ok(ModelSpec {
        input_name: inp.name().to_string(),
        output_name: out.name().to_string(),
        width,
        height,
        input_layout,
        output_format,
    })
}

/// Loaded webcam segmentation/matting engine producing either R8 alpha masks or `RGBA16Float`
/// Color Guided Filter coefficients.
pub struct Segmenter {
    #[cfg(feature = "segmentation")]
    session: ort::session::Session,
    spec: ModelSpec,
    execution_provider: &'static str,
    input_scratch: Vec<f32>,
    prob_scratch: Vec<f32>,
    mask_scratch: Vec<u8>,
    gf_rgba16f_scratch: Vec<u16>,
    gf_scratch: GuidedFilterScratch,
    prev_rgb: Vec<u8>,
    prev_mask: Vec<f32>,
    has_temporal: bool,
}

impl Segmenter {
    /// Load an ONNX webcam segmentation/matting model with the default preview CPU thread budget.
    pub fn load(model_path: &Path) -> Result<Self> {
        Self::load_with_threads(model_path, INTRA_OP_THREADS)
    }

    /// Load an ONNX webcam segmentation/matting model with an explicit CPU intra-op thread count.
    ///
    /// On macOS, attempts CoreML EP (`MLProgram` + `CPUAndNeuralEngine`) first and silently falls
    /// back to CPU EP if CoreML is absent or rejects any op. Never panics.
    #[cfg(feature = "segmentation")]
    pub fn load_with_threads(model_path: &Path, intra_threads: usize) -> Result<Self> {
        if !model_path.exists() {
            bail!("segmentation model missing: {}", model_path.display());
        }
        if !runtime_available() {
            bail!(
                "ONNX Runtime library not found (ORT_DYLIB_PATH={:?}); the effect stays off",
                std::env::var_os("ORT_DYLIB_PATH")
            );
        }

        let threads = intra_threads.max(1);
        let build_cpu_session = || -> Result<ort::session::Session> {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                (|| -> ort::Result<ort::session::Session> {
                    ort::session::Session::builder()?
                        .with_intra_threads(threads)?
                        .with_inter_threads(1)?
                        .with_intra_op_spinning(false)?
                        .with_inter_op_spinning(false)?
                        .commit_from_file(model_path)
                })()
            }))
            .map_err(|_| anyhow::anyhow!("ONNX Runtime panicked while loading; effect disabled"))?
            .map_err(|e| anyhow::anyhow!("loading {}: {e}", model_path.display()))
        };

        #[cfg(target_os = "macos")]
        let (session, execution_provider) = {
            let coreml_attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                (|| -> ort::Result<Option<ort::session::Session>> {
                    let mut builder = ort::session::Session::builder()?
                        .with_intra_threads(threads)?
                        .with_inter_threads(1)?
                        .with_intra_op_spinning(false)?
                        .with_inter_op_spinning(false)?;
                    if !try_attach_coreml_ep(&mut builder) {
                        return Ok(None);
                    }
                    builder.commit_from_file(model_path).map(Some)
                })()
            }));
            match coreml_attempt {
                Ok(Ok(Some(sess))) => (sess, "CoreML"),
                _ => (build_cpu_session()?, "CPU"),
            }
        };

        #[cfg(not(target_os = "macos"))]
        let (session, execution_provider) = (build_cpu_session()?, "CPU");

        let spec = inspect_model_spec(&session)?;
        let n = (spec.width as usize) * (spec.height as usize);
        Ok(Self {
            session,
            spec,
            execution_provider,
            input_scratch: vec![0.0; n * 3],
            prob_scratch: vec![0.0; n],
            mask_scratch: vec![0; n],
            gf_rgba16f_scratch: Vec::with_capacity(n * 4),
            gf_scratch: GuidedFilterScratch::default(),
            prev_rgb: Vec::with_capacity(n * 3),
            prev_mask: Vec::with_capacity(n),
            has_temporal: false,
        })
    }

    #[cfg(not(feature = "segmentation"))]
    pub fn load_with_threads(_model_path: &Path, _intra_threads: usize) -> Result<Self> {
        bail!("built without the `segmentation` feature")
    }

    pub fn input_width(&self) -> u32 {
        self.spec.width
    }

    pub fn input_height(&self) -> u32 {
        self.spec.height
    }

    pub fn execution_provider(&self) -> &'static str {
        self.execution_provider
    }

    /// Clear motion-adaptive temporal EMA history (call on seek, clip switch, and export start
    /// so `Preview == Export` remains 100% deterministic with zero ghosting across cuts).
    pub fn reset_temporal(&mut self) {
        self.has_temporal = false;
    }

    /// Run ONNX inference + Motion-Adaptive Temporal EMA, storing `[0, 1]` foreground alpha into
    /// `self.prob_scratch`.
    #[cfg(feature = "segmentation")]
    fn infer_prob_with_ema(&mut self, rgb: &[u8]) -> Result<()> {
        let w = self.spec.width as usize;
        let h = self.spec.height as usize;
        let n = w * h;
        let expected = n * 3;
        if rgb.len() != expected {
            bail!("frame of {} bytes, {expected} expected ({w}x{h} RGB8)", rgb.len());
        }

        let shape = match self.spec.input_layout {
            InputLayout::NchwNegOneToOne => {
                // Interleaved RGB8 -> planar NCHW [-1, 1]: `(c / 255.0 - 0.5) / 0.5`
                const SCALE: f32 = 2.0 / 255.0;
                let (r_plane, rest) = self.input_scratch.split_at_mut(n);
                let (g_plane, b_plane) = rest.split_at_mut(n);
                for i in 0..n {
                    let base = i * 3;
                    r_plane[i] = rgb[base] as f32 * SCALE - 1.0;
                    g_plane[i] = rgb[base + 1] as f32 * SCALE - 1.0;
                    b_plane[i] = rgb[base + 2] as f32 * SCALE - 1.0;
                }
                [1_i64, 3, h as i64, w as i64]
            }
            InputLayout::NhwcZeroToOne => {
                const SCALE: f32 = 1.0 / 255.0;
                for (dst, &src) in self.input_scratch.iter_mut().zip(rgb.iter()) {
                    *dst = src as f32 * SCALE;
                }
                [1_i64, h as i64, w as i64, 3]
            }
        };

        let input = ort::value::TensorRef::from_array_view((shape, self.input_scratch.as_slice()))
            .map_err(|e| anyhow::anyhow!("building the input tensor: {e}"))?;
        let outputs = self
            .session
            .run(ort::inputs![self.spec.input_name.as_str() => input])
            .map_err(|e| anyhow::anyhow!("inference: {e}"))?;
        let (_, raw) = outputs[self.spec.output_name.as_str()]
            .try_extract_tensor::<f32>()
            .map_err(|e| anyhow::anyhow!("extracting the mask: {e}"))?;

        match self.spec.output_format {
            OutputFormat::SingleChannel => {
                if raw.len() != n {
                    bail!("mask of {} values, {n} expected", raw.len());
                }
                for (dst, &v) in self.prob_scratch.iter_mut().zip(raw.iter()) {
                    *dst = v.clamp(0.0, 1.0);
                }
            }
            OutputFormat::TwoClassNchw => {
                if raw.len() != n * 2 {
                    bail!("2-class mask of {} values, {} expected", raw.len(), n * 2);
                }
                let bg = &raw[..n];
                let fg = &raw[n..n * 2];
                let is_logits = raw.iter().take(64).any(|&v| v < -0.05 || v > 1.05);
                if is_logits {
                    for i in 0..n {
                        let m = bg[i].max(fg[i]);
                        let e0 = (bg[i] - m).exp();
                        let e1 = (fg[i] - m).exp();
                        self.prob_scratch[i] = (e1 / (e0 + e1)).clamp(0.0, 1.0);
                    }
                } else {
                    for i in 0..n {
                        self.prob_scratch[i] = fg[i].clamp(0.0, 1.0);
                    }
                }
            }
            OutputFormat::MultiClassNhwc(classes) => {
                if raw.len() != n * classes {
                    bail!(
                        "multiclass mask of {} values, {} expected",
                        raw.len(),
                        n * classes
                    );
                }
                let is_logits = raw.iter().take(64).any(|&v| v < -0.05 || v > 1.05);
                if is_logits {
                    for i in 0..n {
                        let slice = &raw[i * classes..(i + 1) * classes];
                        let m = slice.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                        let mut sum = 0.0f32;
                        for &v in slice {
                            sum += (v - m).exp();
                        }
                        let p_bg = (slice[0] - m).exp() / sum.max(1e-12);
                        self.prob_scratch[i] = (1.0 - p_bg).clamp(0.0, 1.0);
                    }
                } else {
                    for i in 0..n {
                        self.prob_scratch[i] = (1.0 - raw[i * classes]).clamp(0.0, 1.0);
                    }
                }
            }
        }

        apply_motion_adaptive_ema(
            rgb,
            &mut self.prob_scratch,
            &mut self.prev_rgb,
            &mut self.prev_mask,
            &mut self.has_temporal,
        );
        Ok(())
    }

    /// Produce an R8 foreground matte (`0` = background, `255` = subject) from an RGB8 frame at
    /// `input_width() x input_height()`. Used by FFI bridges & thumbnail previews.
    #[cfg(feature = "segmentation")]
    pub fn run(&mut self, rgb: &[u8]) -> Result<&[u8]> {
        self.infer_prob_with_ema(rgb)?;
        for (dst, &p) in self.mask_scratch.iter_mut().zip(self.prob_scratch.iter()) {
            *dst = (p.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        Ok(&self.mask_scratch)
    }

    #[cfg(not(feature = "segmentation"))]
    pub fn run(&mut self, _rgb: &[u8]) -> Result<&[u8]> {
        bail!("built without the `segmentation` feature")
    }

    /// Produce `RGBA16Float` Fast RGB Color Guided Filter coefficients `(ā_r, ā_g, ā_b, b̄)`
    /// (`4 * input_width() * input_height()` `u16` half-floats) ready for direct GPU upload into
    /// `texMask` (`t3` / `texture(3)` / `@binding(4)`).
    #[cfg(feature = "segmentation")]
    pub fn run_guided_rgba16f(&mut self, rgb: &[u8]) -> Result<&[u16]> {
        self.infer_prob_with_ema(rgb)?;
        let w = self.spec.width as usize;
        let h = self.spec.height as usize;
        compute_color_guided_filter_rgba16f(
            rgb,
            &self.prob_scratch,
            w,
            h,
            GUIDED_FILTER_RADIUS,
            GUIDED_FILTER_EPS,
            &mut self.gf_scratch,
            &mut self.gf_rgba16f_scratch,
        );
        Ok(&self.gf_rgba16f_scratch)
    }

    #[cfg(not(feature = "segmentation"))]
    pub fn run_guided_rgba16f(&mut self, _rgb: &[u8]) -> Result<&[u16]> {
        bail!("built without the `segmentation` feature")
    }
}

/// Cadence l'inférence : 30 Hz, pas la fréquence de rendu.
pub struct RateLimiter {
    interval: Duration,
    last: Option<Instant>,
}

impl RateLimiter {
    pub fn new(hz: u32) -> Self {
        Self { interval: Duration::from_secs_f64(1.0 / hz.max(1) as f64), last: None }
    }

    pub fn set_hz(&mut self, hz: u32) {
        self.interval = Duration::from_secs_f64(1.0 / hz.max(1) as f64);
    }

    pub fn reset(&mut self) {
        self.last = None;
    }

    pub fn should_run(&mut self, now: Instant) -> bool {
        match self.last {
            Some(prev) if now.duration_since(prev) < self.interval => false,
            _ => {
                self.last = Some(now);
                true
            }
        }
    }
}

/// Single-slot overwrite mailbox so live preview never accumulates stale frames.
struct Slot {
    frame: Mutex<Option<Vec<u8>>>,
    ready: Condvar,
    stop: Mutex<bool>,
    reset_temporal: AtomicBool,
}

/// Background segmentation worker thread (never blocks live preview).
pub struct SegmentationWorker {
    slot: Arc<Slot>,
    width: u32,
    height: u32,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl SegmentationWorker {
    /// Spawn a worker publishing legacy R8 masks (`0..=255`).
    pub fn spawn(
        segmenter: Segmenter,
        on_mask: impl Fn(&[u8], u32, u32) + Send + 'static,
    ) -> Self {
        Self::spawn_inner(segmenter, move |seg, frame| {
            let (w, h) = (seg.input_width(), seg.input_height());
            match seg.run(frame) {
                Ok(mask) => on_mask(mask, w, h),
                Err(e) => eprintln!("[segmentation] frame skipped: {e}"),
            }
        })
    }

    /// Spawn a worker publishing `RGBA16Float` Color Guided Filter coefficients `(ā_r, ā_g, ā_b, b̄)`.
    pub fn spawn_guided(
        segmenter: Segmenter,
        on_mask: impl Fn(&[u16], u32, u32) + Send + 'static,
    ) -> Self {
        Self::spawn_inner(segmenter, move |seg, frame| {
            let (w, h) = (seg.input_width(), seg.input_height());
            match seg.run_guided_rgba16f(frame) {
                Ok(gf) => on_mask(gf, w, h),
                Err(e) => eprintln!("[segmentation] frame skipped: {e}"),
            }
        })
    }

    fn spawn_inner(
        mut segmenter: Segmenter,
        on_frame: impl Fn(&mut Segmenter, &[u8]) + Send + 'static,
    ) -> Self {
        let width = segmenter.input_width();
        let height = segmenter.input_height();
        let slot = Arc::new(Slot {
            frame: Mutex::new(None),
            ready: Condvar::new(),
            stop: Mutex::new(false),
            reset_temporal: AtomicBool::new(false),
        });
        let worker_slot = Arc::clone(&slot);
        let handle = std::thread::Builder::new()
            .name("openscreen-segmentation".into())
            .spawn(move || loop {
                let frame = {
                    let mut guard = worker_slot.frame.lock().unwrap();
                    while guard.is_none() {
                        if *worker_slot.stop.lock().unwrap() {
                            return;
                        }
                        let (g, timeout) = worker_slot
                            .ready
                            .wait_timeout(guard, Duration::from_millis(100))
                            .unwrap();
                        guard = g;
                        if timeout.timed_out()
                            && guard.is_none()
                            && *worker_slot.stop.lock().unwrap()
                        {
                            return;
                        }
                    }
                    guard.take().expect("not empty, the loop just checked")
                };
                if worker_slot.reset_temporal.swap(false, Ordering::AcqRel) {
                    segmenter.reset_temporal();
                }
                on_frame(&mut segmenter, &frame);
            })
            .expect("the segmentation thread must start");
        Self { slot, width, height, handle: Some(handle) }
    }

    pub fn input_width(&self) -> u32 {
        self.width
    }

    pub fn input_height(&self) -> u32 {
        self.height
    }

    /// Schedule a temporal EMA reset before the next frame processed by the worker (seek/cut).
    pub fn reset_temporal(&self) {
        self.slot.reset_temporal.store(true, Ordering::Release);
    }

    /// Submit a frame for segmentation, overwriting any unconsumed pending frame.
    pub fn submit(&self, rgb: &[u8]) {
        let mut guard = self.slot.frame.lock().unwrap();
        *guard = Some(rgb.to_vec());
        self.slot.ready.notify_one();
    }
}

impl Drop for SegmentationWorker {
    fn drop(&mut self) {
        *self.slot.stop.lock().unwrap() = true;
        self.slot.ready.notify_all();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vendored_model() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../public/mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx")
    }

    fn pro_bundled_model() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../public/mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx")
    }

    fn f16_to_f32(h: u16) -> f32 {
        let sign = ((h & 0x8000) as u32) << 16;
        let exp = ((h >> 10) & 0x1F) as i32;
        let frac = (h & 0x03FF) as u32;
        if exp == 0 {
            if frac == 0 {
                return f32::from_bits(sign);
            }
            let mut m = frac;
            let mut e = -14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            let bits = sign | (((e + 127) as u32) << 23) | ((m & 0x03FF) << 13);
            return f32::from_bits(bits);
        }
        if exp == 31 {
            let bits = sign | 0x7F80_0000 | (frac << 13);
            return f32::from_bits(bits);
        }
        let bits = sign | (((exp - 15 + 127) as u32) << 23) | (frac << 13);
        f32::from_bits(bits)
    }

    #[test]
    fn f32_to_f16_roundtrips_normal_subnormal_and_clamps_specials() {
        for &v in &[0.0f32, -0.0, 1.0, -1.0, 0.5, -0.25, 1.0 / 255.0, 4.75, -12.5, 65504.0, 1e-5] {
            let h = f32_to_f16(v);
            let rt = f16_to_f32(h);
            assert!(
                (rt - v).abs() <= v.abs() * 1e-3 + 1e-4,
                "f16 roundtrip drift for {v}: got {rt} (0x{h:04x})"
            );
        }
        assert_eq!(f32_to_f16(f32::NAN), 0);
        assert_eq!(f16_to_f32(f32_to_f16(f32::INFINITY)), 65504.0);
        assert_eq!(f16_to_f32(f32_to_f16(f32::NEG_INFINITY)), -65504.0);
        // Tiny sub-f16 values (e.g. near-zero guided filter coefficients on flat regions) must
        // underflow cleanly to signed zero without shifting >= 32 bits.
        assert_eq!(f32_to_f16(1e-12), 0x0000);
        assert_eq!(f32_to_f16(-1e-15), 0x8000);
        assert_eq!(f32_to_f16(2.0f32.powi(-25)), 0x0000);
        assert_eq!(f32_to_f16(2.0f32.powi(-25) * 1.01), 0x0001);
    }

    #[test]
    fn guided_filter_preserves_sharp_rgb_edge_and_identity_on_constant_mask() {
        let (w, h) = (32usize, 24usize);
        let mut rgb = vec![0u8; w * h * 3];
        let mut mask = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                // Crisp vertical boundary at x = 16: left = dark blue bg, right = warm bright fg
                if x >= 16 {
                    rgb[idx * 3] = 230;
                    rgb[idx * 3 + 1] = 190;
                    rgb[idx * 3 + 2] = 150;
                    mask[idx] = 1.0;
                } else {
                    rgb[idx * 3] = 20;
                    rgb[idx * 3 + 1] = 40;
                    rgb[idx * 3 + 2] = 90;
                    mask[idx] = 0.0;
                }
            }
        }
        let mut scratch = GuidedFilterScratch::default();
        let mut out = Vec::new();
        compute_color_guided_filter_rgba16f(
            &rgb,
            &mask,
            w,
            h,
            GUIDED_FILTER_RADIUS,
            GUIDED_FILTER_EPS,
            &mut scratch,
            &mut out,
        );
        assert_eq!(out.len(), w * h * 4);

        // Evaluate shader formula `saturate(dot(gf.rgb, rgb) + gf.a)` right at the sharp edge
        let eval = |coeffs: &[u16], x: usize, y: usize| -> f32 {
            let idx = y * w + x;
            let ar = f16_to_f32(coeffs[idx * 4]);
            let ag = f16_to_f32(coeffs[idx * 4 + 1]);
            let ab = f16_to_f32(coeffs[idx * 4 + 2]);
            let b = f16_to_f32(coeffs[idx * 4 + 3]);
            let r = rgb[idx * 3] as f32 / 255.0;
            let g = rgb[idx * 3 + 1] as f32 / 255.0;
            let bl = rgb[idx * 3 + 2] as f32 / 255.0;
            (ar * r + ag * g + ab * bl + b).clamp(0.0, 1.0)
        };
        let left_edge = eval(&out, 15, 12);
        let right_edge = eval(&out, 16, 12);
        assert!(left_edge < 0.05, "left edge leaked foreground: {left_edge}");
        assert!(right_edge > 0.95, "right edge lost foreground: {right_edge}");

        // Constant mask -> identity (a ~= 0, b ~= 0.6)
        let const_mask = vec![0.6f32; w * h];
        compute_color_guided_filter_rgba16f(
            &rgb,
            &const_mask,
            w,
            h,
            GUIDED_FILTER_RADIUS,
            GUIDED_FILTER_EPS,
            &mut scratch,
            &mut out,
        );
        let mid = eval(&out, 16, 12);
        assert!((mid - 0.6).abs() < 1e-2, "constant mask drifted: {mid}");
    }

    #[test]
    fn motion_adaptive_ema_smooths_static_snaps_motion_and_resets_cleanly() {
        let mut prev_rgb = Vec::new();
        let mut prev_mask = Vec::new();
        let mut has_temporal = false;

        // Frame 0 initializes directly
        let rgb0 = vec![100u8, 100, 100, 50, 50, 50];
        let mut m0 = vec![0.2f32, 0.2];
        apply_motion_adaptive_ema(&rgb0, &mut m0, &mut prev_rgb, &mut prev_mask, &mut has_temporal);
        assert!((m0[0] - 0.2).abs() < 1e-6);
        assert!((m0[1] - 0.2).abs() < 1e-6);

        // Frame 1: pixel 0 is static (diff=0 -> 0.25 blend), pixel 1 moves strongly (diff=120 -> 0.95 blend)
        let rgb1 = vec![100u8, 100, 100, 170, 50, 50];
        let mut m1 = vec![1.0f32, 1.0];
        apply_motion_adaptive_ema(&rgb1, &mut m1, &mut prev_rgb, &mut prev_mask, &mut has_temporal);
        assert!(
            (m1[0] - 0.4).abs() < 1e-5,
            "static pixel should blend 0.25*1 + 0.75*0.2 = 0.4, got {}",
            m1[0]
        );
        assert!(
            (m1[1] - 0.96).abs() < 1e-5,
            "fast-moving pixel should blend 0.95*1 + 0.05*0.2 = 0.96, got {}",
            m1[1]
        );

        // Reset clears temporal history -> next frame snaps directly to raw mask (deterministic seek)
        has_temporal = false;
        let mut m2 = vec![0.1f32, 0.9];
        apply_motion_adaptive_ema(&rgb1, &mut m2, &mut prev_rgb, &mut prev_mask, &mut has_temporal);
        assert!((m2[0] - 0.1).abs() < 1e-6);
        assert!((m2[1] - 0.9).abs() < 1e-6);
    }

    #[test]
    fn the_vendored_models_are_where_the_loader_expects_them() {
        let legacy = vendored_model();
        let meta = std::fs::metadata(&legacy)
            .unwrap_or_else(|e| panic!("legacy model missing at {} : {e}", legacy.display()));
        assert!(meta.len() > 100_000, "legacy model too small: {} bytes", meta.len());

        let pro = pro_bundled_model();
        let pro_meta = std::fs::metadata(&pro)
            .unwrap_or_else(|e| panic!("pro model missing at {} : {e}", pro.display()));
        assert!(
            pro_meta.len() > 1_000_000 && pro_meta.len() < 15_000_000,
            "pro model unexpected size: {} bytes",
            pro_meta.len()
        );
    }

    #[cfg(feature = "segmentation")]
    #[test]
    fn a_missing_model_is_refused_before_the_runtime_is_even_touched() {
        let err = match Segmenter::load(Path::new("nexiste/pas.onnx")) {
            Ok(_) => panic!("un modèle inexistant ne doit pas charger"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("nexiste"), "message peu utile : {err}");
    }

    #[cfg(feature = "segmentation")]
    #[test]
    fn a_missing_runtime_is_an_error_not_a_panic() {
        if runtime_available() {
            eprintln!("ONNX Runtime présent — le cas « absent » n'est pas exerçable ici");
            return;
        }
        match Segmenter::load(&pro_bundled_model()) {
            Ok(_) => panic!("chargement réussi sans bibliothèque ?"),
            Err(e) => assert!(
                e.to_string().contains("ONNX Runtime"),
                "l'erreur doit nommer la bibliothèque manquante : {e}"
            ),
        }
    }

    #[cfg(feature = "segmentation")]
    fn skip_without_runtime() -> bool {
        if runtime_available() {
            return false;
        }
        eprintln!("ONNX Runtime absent (ORT_DYLIB_PATH non posé) — test sauté");
        true
    }

    #[cfg(feature = "segmentation")]
    #[test]
    fn a_frame_of_the_wrong_size_is_refused_rather_than_read_out_of_bounds() {
        if skip_without_runtime() {
            return;
        }
        let mut seg = Segmenter::load(&vendored_model()).expect("chargement du modèle");
        let err = seg.run(&[0u8; 12]).unwrap_err().to_string();
        assert!(err.contains("expected"), "message peu utile : {err}");
    }

    #[test]
    fn the_rate_limiter_admits_one_frame_per_interval() {
        let mut rl = RateLimiter::new(30);
        let t0 = Instant::now();
        assert!(rl.should_run(t0), "la première frame passe toujours");
        assert!(!rl.should_run(t0 + Duration::from_millis(10)), "10 ms < 33 ms");
        assert!(!rl.should_run(t0 + Duration::from_millis(33)), "juste sous l'intervalle");
        assert!(rl.should_run(t0 + Duration::from_millis(34)), "au-delà de l'intervalle");
        assert!(!rl.should_run(t0 + Duration::from_millis(40)));
        assert!(rl.should_run(t0 + Duration::from_millis(68)));
    }

    #[test]
    fn a_60_hz_render_loop_yields_about_30_inferences_per_second() {
        let mut rl = RateLimiter::new(30);
        let t0 = Instant::now();
        let admitted = (0..60)
            .filter(|i| rl.should_run(t0 + Duration::from_micros(16_667 * i)))
            .count();
        assert_eq!(admitted, 30, "60 frames rendues doivent donner 30 inférences");
    }

    #[cfg(feature = "segmentation")]
    #[test]
    fn the_worker_drops_stale_frames_rather_than_queueing_them() {
        if skip_without_runtime() {
            return;
        }
        use std::sync::atomic::AtomicUsize;

        let seen = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&seen);
        let worker = SegmentationWorker::spawn(
            Segmenter::load(&vendored_model()).expect("chargement du modèle"),
            move |mask, w, h| {
                assert_eq!(mask.len(), (w * h) as usize);
                counter.fetch_add(1, Ordering::SeqCst);
            },
        );

        let frame = vec![90u8; (MODEL_WIDTH * MODEL_HEIGHT * 3) as usize];
        for _ in 0..100 {
            worker.submit(&frame);
        }
        std::thread::sleep(Duration::from_millis(300));
        let done = seen.load(Ordering::SeqCst);
        assert!(done > 0, "le worker n'a rien traité");
        assert!(done < 100, "{done} inférences pour 100 dépôts : la file s'accumule");
    }

    #[cfg(feature = "segmentation")]
    #[test]
    fn segments_a_uniform_frame_without_panicking_and_returns_the_right_size() {
        if skip_without_runtime() {
            return;
        }
        let mut seg = Segmenter::load(&vendored_model()).expect("chargement du modèle");
        let frame = vec![128u8; (MODEL_WIDTH * MODEL_HEIGHT * 3) as usize];
        let mask = seg.run(&frame).expect("inférence");
        assert_eq!(mask.len(), (MODEL_WIDTH * MODEL_HEIGHT) as usize);
        let subject = mask.iter().filter(|&&v| v > 128).count();
        assert!(
            subject * 10 < mask.len(),
            "{subject} pixels sujet sur {} pour une image unie",
            mask.len()
        );
    }

    #[cfg(feature = "segmentation")]
    #[test]
    fn pro_bundled_model_loads_and_produces_deterministic_guided_rgba16f() {
        if skip_without_runtime() {
            return;
        }
        let mut seg = Segmenter::load(&pro_bundled_model()).expect("load pro model");
        assert_eq!(seg.input_width(), PRO_MODEL_WIDTH);
        assert_eq!(seg.input_height(), PRO_MODEL_HEIGHT);

        let frame = vec![240u8; (PRO_MODEL_WIDTH * PRO_MODEL_HEIGHT * 3) as usize];
        let gf1 = seg.run_guided_rgba16f(&frame).expect("run_guided #1").to_vec();
        assert_eq!(gf1.len(), (PRO_MODEL_WIDTH * PRO_MODEL_HEIGHT * 4) as usize);

        // Reset temporal state and re-run on the same frame -> bit-identical RGBA16F output!
        seg.reset_temporal();
        let gf2 = seg.run_guided_rgba16f(&frame).expect("run_guided #2").to_vec();
        assert_eq!(gf1, gf2, "reset_temporal must yield bit-identical Preview == Export output");
    }
}
