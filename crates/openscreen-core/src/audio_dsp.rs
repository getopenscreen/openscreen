//! Studio Neural Voice Enhance DSP — `#![forbid(unsafe_code)]`.
//!
//! Two-stage pipeline shared identically across live preview (Windows WASAPI, Linux PipeWire,
//! macOS CoreAudio via C-ABI) and compositor export:
//!
//! 1. **Stage 1 — Local Neural Denoising (DeepFilterNet3)**: full-band 48 kHz speech enhancement
//!    running pure Rust via `deep-filter-rt` (`tract`) with embedded MIT/Apache-2.0 weights and
//!    post-filter (`beta = 0.02`). Strips stationary fan/hiss/hum and non-stationary background
//!    noise even *during* active speech.
//! 2. **Stage 2 — Studio Vocal Clarity Chain**: 90 Hz 2nd-order Butterworth high-pass, `-2.5 dB`
//!    de-mud at 280 Hz, `+3.5 dB` presence lift at 3.4 kHz, `+1.5 dB` air shelf at 8.5 kHz,
//!    smooth vocal compressor (`-18 dBFS`, 3:1, 10 ms / 90 ms, `+3.0 dB` makeup), and `tanh`
//!    soft-clip ceiling.

#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};
use std::fmt;

use deep_filter_rt::tract::{DfParams, DfTract, RuntimeParams};
use ndarray17::Array2;

/// Legacy 1st-order HPF cutoff frequency (Hz), retained for C-ABI compatibility.
pub const VOICE_ENHANCE_HPF_HZ: f32 = 85.0;

/// Legacy linear vocal presence gain (+3.5 dB ≈ `10^(3.5/20)`), retained for C-ABI compatibility.
pub const VOICE_ENHANCE_BOOST: f32 = 1.496;

/// Native sample rate of DeepFilterNet3.
const MODEL_SAMPLE_RATE_HZ: f32 = 48_000.0;

/// Hop size (10 ms @ 48 kHz) expected by `DfTract::process`.
const MODEL_HOP_SIZE: usize = 480;

/// Post-filter strength (`0.02` recommended default for crisp speech without musical artifacts).
const POST_FILTER_BETA: f32 = 0.02;

/// Fallback sample rate when callers pass a non-positive or non-finite rate.
const FALLBACK_SAMPLE_RATE_HZ: f32 = 48_000.0;

// --- Stage 2: Studio Vocal Clarity Chain constants ---
const HPF_2ND_HZ: f32 = 90.0;
const HPF_2ND_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;
const DEMUD_HZ: f32 = 280.0;
const DEMUD_DB: f32 = -2.5;
const DEMUD_Q: f32 = 1.2;
const PRESENCE_HZ: f32 = 3_400.0;
const PRESENCE_DB: f32 = 3.5;
const PRESENCE_Q: f32 = 0.9;
const AIR_HZ: f32 = 8_500.0;
const AIR_DB: f32 = 1.5;
const AIR_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;

const COMP_THRESHOLD_DB: f32 = -18.0;
const COMP_RATIO: f32 = 3.0;
const COMP_ATTACK_SEC: f32 = 0.010;
const COMP_RELEASE_SEC: f32 = 0.090;
const COMP_MAKEUP_LINEAR: f32 = 1.412_537_6; // +3.0 dB

#[derive(Debug, Clone, Copy)]
struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoeffs {
    fn highpass(sr: f32, freq_hz: f32, q: f32) -> Self {
        let f = freq_hz.clamp(10.0, sr * 0.45);
        let w0 = TAU * f / sr;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 + cos_w0) * 0.5) / a0,
            b1: (-(1.0 + cos_w0)) / a0,
            b2: ((1.0 + cos_w0) * 0.5) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    fn peaking(sr: f32, freq_hz: f32, gain_db: f32, q: f32) -> Self {
        let f = freq_hz.clamp(10.0, sr * 0.45);
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = TAU * f / sr;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cos_w0) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }

    fn high_shelf(sr: f32, freq_hz: f32, gain_db: f32, q: f32) -> Self {
        let f = freq_hz.clamp(10.0, sr * 0.45);
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = TAU * f / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q.max(0.1));
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        Self {
            b0: (a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha)) / a0,
            b1: (-2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0)) / a0,
            b2: (a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha)) / a0,
            a1: (2.0 * ((a - 1.0) - (a + 1.0) * cos_w0)) / a0,
            a2: ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha) / a0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct BiquadState {
    z1: f32,
    z2: f32,
}

impl BiquadState {
    const fn new() -> Self {
        Self { z1: 0.0, z2: 0.0 }
    }

    #[inline]
    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    #[inline]
    fn process(&mut self, c: &BiquadCoeffs, x: f32) -> f32 {
        // Direct Form II Transposed — numerically rock-solid for audio.
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        if y.is_finite() {
            y
        } else {
            self.reset();
            0.0
        }
    }
}

#[derive(Debug, Clone)]
struct VocalClarityChannel {
    hpf: BiquadState,
    demud: BiquadState,
    presence: BiquadState,
    air: BiquadState,
}

impl VocalClarityChannel {
    const fn new() -> Self {
        Self {
            hpf: BiquadState::new(),
            demud: BiquadState::new(),
            presence: BiquadState::new(),
            air: BiquadState::new(),
        }
    }

    fn reset(&mut self) {
        self.hpf.reset();
        self.demud.reset();
        self.presence.reset();
        self.air.reset();
    }
}

#[derive(Debug, Clone)]
struct VocalClarityChain {
    hpf_c: BiquadCoeffs,
    demud_c: BiquadCoeffs,
    presence_c: BiquadCoeffs,
    air_c: BiquadCoeffs,
    attack_coeff: f32,
    release_coeff: f32,
    env: f32,
    ch: [VocalClarityChannel; 2],
}

impl VocalClarityChain {
    fn new(sr: f32) -> Self {
        let attack_coeff = (-1.0 / (COMP_ATTACK_SEC * sr).max(1.0)).exp();
        let release_coeff = (-1.0 / (COMP_RELEASE_SEC * sr).max(1.0)).exp();
        Self {
            hpf_c: BiquadCoeffs::highpass(sr, HPF_2ND_HZ, HPF_2ND_Q),
            demud_c: BiquadCoeffs::peaking(sr, DEMUD_HZ, DEMUD_DB, DEMUD_Q),
            presence_c: BiquadCoeffs::peaking(sr, PRESENCE_HZ, PRESENCE_DB, PRESENCE_Q),
            air_c: BiquadCoeffs::high_shelf(sr, AIR_HZ, AIR_DB, AIR_Q),
            attack_coeff,
            release_coeff,
            env: 0.0,
            ch: [VocalClarityChannel::new(), VocalClarityChannel::new()],
        }
    }

    fn reset(&mut self) {
        self.env = 0.0;
        self.ch[0].reset();
        self.ch[1].reset();
    }

    #[inline]
    fn eq_sample(&mut self, channel: usize, x: f32) -> f32 {
        let st = &mut self.ch[channel];
        let y = st.hpf.process(&self.hpf_c, x);
        let y = st.demud.process(&self.demud_c, y);
        let y = st.presence.process(&self.presence_c, y);
        st.air.process(&self.air_c, y)
    }

    #[inline]
    fn comp_gain(&mut self, detector: f32) -> f32 {
        let level = detector.abs();
        let coeff = if level > self.env {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.env = coeff * self.env + (1.0 - coeff) * level;
        let env_db = 20.0 * self.env.max(1e-6).log10();
        let gain_db = if env_db > COMP_THRESHOLD_DB {
            let over = env_db - COMP_THRESHOLD_DB;
            -(over * (1.0 - 1.0 / COMP_RATIO))
        } else {
            0.0
        };
        10.0_f32.powf(gain_db / 20.0) * COMP_MAKEUP_LINEAR
    }

    #[inline]
    fn process_mono_sample(&mut self, x: f32) -> f32 {
        let eq = self.eq_sample(0, x);
        let gain = self.comp_gain(eq);
        let out = (eq * gain).tanh();
        if out.is_finite() { out } else { 0.0 }
    }

    #[inline]
    fn process_stereo_frame(&mut self, l: f32, r: f32) -> (f32, f32) {
        let el = self.eq_sample(0, l);
        let er = self.eq_sample(1, r);
        let det = el.abs().max(er.abs());
        let gain = self.comp_gain(det);
        let ol = (el * gain).tanh();
        let or = (er * gain).tanh();
        (
            if ol.is_finite() { ol } else { 0.0 },
            if or.is_finite() { or } else { 0.0 },
        )
    }
}

/// Simple linear resampler for non-48 kHz callers (direct bypass at 48 kHz).
#[derive(Debug, Clone)]
struct LinearResampler {
    ratio: f64, // input steps per output step
    phase: f64,
    prev: [f32; 2],
    has_prev: bool,
}

impl LinearResampler {
    fn new(src_sr: f32, dst_sr: f32) -> Self {
        Self {
            ratio: (src_sr as f64) / (dst_sr as f64),
            phase: 0.0,
            prev: [0.0; 2],
            has_prev: false,
        }
    }

    fn reset(&mut self) {
        self.phase = 0.0;
        self.prev = [0.0; 2];
        self.has_prev = false;
    }

    fn push_mono(&mut self, input: &[f32], out: &mut VecDeque<f32>) {
        if input.is_empty() {
            return;
        }
        for &s in input {
            if !self.has_prev {
                self.prev[0] = s;
                self.has_prev = true;
                while self.phase < 1.0 {
                    out.push_back(s);
                    self.phase += self.ratio;
                }
                self.phase -= 1.0;
                continue;
            }
            let prev = self.prev[0];
            while self.phase < 1.0 {
                let t = self.phase as f32;
                out.push_back(prev + (s - prev) * t);
                self.phase += self.ratio;
            }
            self.phase -= 1.0;
            self.prev[0] = s;
        }
    }

    fn push_stereo(&mut self, l_in: &[f32], r_in: &[f32], l_out: &mut VecDeque<f32>, r_out: &mut VecDeque<f32>) {
        let n = l_in.len().min(r_in.len());
        if n == 0 {
            return;
        }
        for i in 0..n {
            let sl = l_in[i];
            let sr = r_in[i];
            if !self.has_prev {
                self.prev = [sl, sr];
                self.has_prev = true;
                while self.phase < 1.0 {
                    l_out.push_back(sl);
                    r_out.push_back(sr);
                    self.phase += self.ratio;
                }
                self.phase -= 1.0;
                continue;
            }
            let [pl, pr] = self.prev;
            while self.phase < 1.0 {
                let t = self.phase as f32;
                l_out.push_back(pl + (sl - pl) * t);
                r_out.push_back(pr + (sr - pr) * t);
                self.phase += self.ratio;
            }
            self.phase -= 1.0;
            self.prev = [sl, sr];
        }
    }
}

struct NeuralEngine {
    df: DfTract,
    in_buf: Array2<f32>,
    out_buf: Array2<f32>,
    in_queues: Vec<VecDeque<f32>>,
    out_queues: Vec<VecDeque<f32>>,
    hops_processed: u64,
    process_errors: u64,
}

impl fmt::Debug for NeuralEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NeuralEngine")
            .field("channels", &self.df.ch)
            .field("hop_size", &self.df.hop_size)
            .field("hops_processed", &self.hops_processed)
            .field("process_errors", &self.process_errors)
            .finish()
    }
}

impl Drop for NeuralEngine {
    fn drop(&mut self) {
        self.report_hop_counts();
    }
}

impl NeuralEngine {
    fn report_hop_counts(&self) {
        if std::env::var_os("OPENSCREEN_AUDIO_DIAGNOSTICS").is_some() {
            eprintln!(
                "[voice-enhance] DeepFilterNet3 ch={} hops_processed={} process_errors={}",
                self.df.ch, self.hops_processed, self.process_errors
            );
        }
    }
}

impl Clone for NeuralEngine {
    fn clone(&self) -> Self {
        Self {
            df: self.df.clone(),
            in_buf: Array2::zeros((self.df.ch, self.df.hop_size)),
            out_buf: Array2::zeros((self.df.ch, self.df.hop_size)),
            in_queues: vec![VecDeque::with_capacity(MODEL_HOP_SIZE * 4); self.df.ch],
            out_queues: vec![VecDeque::with_capacity(MODEL_HOP_SIZE * 4); self.df.ch],
            hops_processed: 0,
            process_errors: 0,
        }
    }
}

impl NeuralEngine {
    fn new(channels: usize) -> Option<Self> {
        let ch = channels.clamp(1, 2);
        // Match the official CLI thresholds so low-SNR speech is not gated prematurely.
        let rp = RuntimeParams::default_with_ch(ch)
            .with_post_filter(POST_FILTER_BETA)
            .with_thresholds(-15.0, 35.0, 35.0);
        let df_params = DfParams::default();
        let df = match DfTract::new(df_params, &rp) {
            Ok(df) => df,
            Err(err) => {
                eprintln!("[voice-enhance] DeepFilterNet3 initialization failed (ch={ch}): {err}");
                return None;
            }
        };
        let hop = df.hop_size;
        if std::env::var_os("OPENSCREEN_AUDIO_DIAGNOSTICS").is_some() {
            eprintln!("[voice-enhance] DeepFilterNet3 DfTract initialized ch={ch} hop={hop}");
        }
        Some(Self {
            df,
            in_buf: Array2::zeros((ch, hop)),
            out_buf: Array2::zeros((ch, hop)),
            in_queues: vec![VecDeque::with_capacity(hop * 4); ch],
            out_queues: vec![VecDeque::with_capacity(hop * 4); ch],
            hops_processed: 0,
            process_errors: 0,
        })
    }

    fn reset(&mut self) {
        for q in &mut self.in_queues {
            q.clear();
        }
        for q in &mut self.out_queues {
            q.clear();
        }
    }

    fn drain_hops(&mut self) {
        let hop = self.df.hop_size;
        let ch = self.df.ch;
        while self.in_queues.iter().all(|q| q.len() >= hop) {
            for c in 0..ch {
                for i in 0..hop {
                    self.in_buf[[c, i]] = self.in_queues[c].pop_front().unwrap_or(0.0);
                }
            }
            let ok = match self
                .df
                .process(self.in_buf.view(), self.out_buf.view_mut())
            {
                Ok(_) => {
                    self.hops_processed = self.hops_processed.saturating_add(1);
                    // A preview mixer may live until process exit, without ever running Drop.
                    // At 10 ms per hop, a checkpoint every five seconds covers a short QA take.
                    if self.hops_processed.is_multiple_of(500) {
                        self.report_hop_counts();
                    }
                    true
                }
                Err(err) => {
                    self.process_errors = self.process_errors.saturating_add(1);
                    if self.process_errors == 1 || self.process_errors.is_multiple_of(100) {
                        eprintln!(
                            "[voice-enhance] DeepFilterNet3 process error #{} (ch={ch}, hop={hop}): {err}",
                            self.process_errors
                        );
                    }
                    false
                }
            };
            for c in 0..ch {
                for i in 0..hop {
                    let s = if ok {
                        let v = self.out_buf[[c, i]];
                        if v.is_finite() { v } else { 0.0 }
                    } else {
                        self.in_buf[[c, i]]
                    };
                    self.out_queues[c].push_back(s);
                }
            }
        }
    }

    fn process_mono(&mut self, buf: &mut [f32]) {
        for &s in buf.iter() {
            self.in_queues[0].push_back(if s.is_finite() { s } else { 0.0 });
        }
        self.drain_hops();
        for s in buf.iter_mut() {
            *s = self.out_queues[0].pop_front().unwrap_or(0.0);
        }
    }

    fn process_planar_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        for i in 0..n {
            let l = left[i];
            let r = right[i];
            self.in_queues[0].push_back(if l.is_finite() { l } else { 0.0 });
            self.in_queues[1].push_back(if r.is_finite() { r } else { 0.0 });
        }
        self.drain_hops();
        for i in 0..n {
            left[i] = self.out_queues[0].pop_front().unwrap_or(0.0);
            right[i] = self.out_queues[1].pop_front().unwrap_or(0.0);
        }
    }
}

/// Stateful Studio Neural Voice Enhance processor supporting mono and stereo streams.
#[derive(Debug, Clone)]
pub struct VoiceEnhanceDsp {
    sample_rate_hz: f32,
    alpha: f32,
    needs_resample: bool,
    clarity: VocalClarityChain,
    mono_nn: Option<Box<NeuralEngine>>,
    stereo_nn: Option<Box<NeuralEngine>>,
    in_resampler: LinearResampler,
    out_resampler: LinearResampler,
    scratch_48k_l: VecDeque<f32>,
    scratch_48k_r: VecDeque<f32>,
    scratch_tmp_l: Vec<f32>,
    scratch_tmp_r: Vec<f32>,
}

impl VoiceEnhanceDsp {
    /// Construct a new processor configured for `sample_rate_hz`.
    ///
    /// Neural model weights are initialized lazily on first use (or eagerly via
    /// [`Self::warm_up_mono`] / [`Self::warm_up_stereo`]) so construction is instant.
    pub fn new(sample_rate_hz: f32) -> Self {
        let sr = if sample_rate_hz.is_finite() && sample_rate_hz > 0.0 {
            sample_rate_hz
        } else {
            FALLBACK_SAMPLE_RATE_HZ
        };
        let dt = 1.0_f32 / sr;
        let rc = 1.0_f32 / (TAU * VOICE_ENHANCE_HPF_HZ);
        let alpha = rc / (rc + dt);
        let needs_resample = (sr - MODEL_SAMPLE_RATE_HZ).abs() >= 1.0;
        let _ = PI;
        Self {
            sample_rate_hz: sr,
            alpha,
            needs_resample,
            clarity: VocalClarityChain::new(sr),
            mono_nn: None,
            stereo_nn: None,
            in_resampler: LinearResampler::new(sr, MODEL_SAMPLE_RATE_HZ),
            out_resampler: LinearResampler::new(MODEL_SAMPLE_RATE_HZ, sr),
            scratch_48k_l: VecDeque::with_capacity(MODEL_HOP_SIZE * 4),
            scratch_48k_r: VecDeque::with_capacity(MODEL_HOP_SIZE * 4),
            scratch_tmp_l: Vec::with_capacity(MODEL_HOP_SIZE * 4),
            scratch_tmp_r: Vec::with_capacity(MODEL_HOP_SIZE * 4),
        }
    }

    /// Configured sample rate (Hz).
    #[inline]
    pub fn sample_rate_hz(&self) -> f32 {
        self.sample_rate_hz
    }

    /// Legacy smoothing coefficient (`rc / (rc + dt)` at `85 Hz`), retained for API compatibility.
    #[inline]
    pub const fn alpha(&self) -> f32 {
        self.alpha
    }

    /// Pre-initialize the mono DeepFilterNet3 engine off the real-time audio thread.
    pub fn warm_up_mono(&mut self) {
        if self.mono_nn.is_none() {
            self.mono_nn = NeuralEngine::new(1).map(Box::new);
        }
    }

    /// Pre-initialize the stereo DeepFilterNet3 engine off the real-time audio thread.
    pub fn warm_up_stereo(&mut self) {
        if self.stereo_nn.is_none() {
            self.stereo_nn = NeuralEngine::new(2).map(Box::new);
        }
    }

    /// Returns `true` once a mono or stereo DeepFilterNet3 engine has been initialized.
    #[inline]
    pub fn is_neural_active(&self) -> bool {
        self.mono_nn.is_some() || self.stereo_nn.is_some()
    }

    /// Total number of 10 ms (480-sample @ 48 kHz) hops successfully processed by DeepFilterNet3.
    #[inline]
    pub fn neural_hops_processed(&self) -> u64 {
        self.mono_nn.as_ref().map_or(0, |n| n.hops_processed)
            + self.stereo_nn.as_ref().map_or(0, |n| n.hops_processed)
    }

    /// Reset internal filter, compressor, resampler, and ring-buffer state (e.g. on seek).
    pub fn reset(&mut self) {
        self.clarity.reset();
        self.in_resampler.reset();
        self.out_resampler.reset();
        self.scratch_48k_l.clear();
        self.scratch_48k_r.clear();
        self.scratch_tmp_l.clear();
        self.scratch_tmp_r.clear();
        if let Some(nn) = self.mono_nn.as_mut() {
            nn.reset();
        }
        if let Some(nn) = self.stereo_nn.as_mut() {
            nn.reset();
        }
    }

    /// Enhance a complete 48 kHz export buffer, preserving its length and timeline origin.
    /// The caller supplies equal-length planes. Live playback uses the streaming methods.
    pub fn process_export_48k(pcm: &mut [Vec<f32>]) {
        let Some(samples) = pcm.first().map(Vec::len).filter(|&n| n > 0) else {
            return;
        };

        // Flush the model's lookahead and round up to a complete hop to recover the tail.
        fn pad(planes: &mut [Vec<f32>], samples: usize, engine: Option<&NeuralEngine>) -> usize {
            let Some(engine) = engine else {
                return 0;
            };
            let delay = engine.df.delay();
            let padded = (samples + delay).next_multiple_of(engine.df.hop_size);
            for plane in planes {
                plane.resize(padded, 0.0);
            }
            delay
        }

        fn align(planes: &mut [Vec<f32>], samples: usize, delay: usize) {
            for plane in planes {
                plane.copy_within(delay..delay + samples, 0);
                plane.truncate(samples);
            }
        }

        let mono = if pcm.len() >= 2 {
            let mut dsp = Self::new(MODEL_SAMPLE_RATE_HZ);
            dsp.warm_up_stereo();
            let (stereo, mono) = pcm.split_at_mut(2);
            let delay = pad(stereo, samples, dsp.stereo_nn.as_deref());
            let (left, right) = stereo.split_at_mut(1);
            dsp.process_planar_stereo(&mut left[0], &mut right[0]);
            align(stereo, samples, delay);
            mono
        } else {
            pcm
        };
        for channel in mono.chunks_mut(1) {
            let mut dsp = Self::new(MODEL_SAMPLE_RATE_HZ);
            dsp.warm_up_mono();
            let delay = pad(channel, samples, dsp.mono_nn.as_deref());
            dsp.process_mono(&mut channel[0]);
            align(channel, samples, delay);
        }
    }

    /// Process a mono buffer in place through DeepFilterNet3 + Studio Vocal Clarity.
    pub fn process_mono(&mut self, buf: &mut [f32]) {
        if buf.is_empty() {
            return;
        }
        self.warm_up_mono();
        if let Some(nn) = self.mono_nn.as_mut() {
            if !self.needs_resample {
                nn.process_mono(buf);
            } else {
                self.in_resampler.push_mono(buf, &mut self.scratch_48k_l);
                let avail = self.scratch_48k_l.len();
                self.scratch_tmp_l.clear();
                self.scratch_tmp_l.extend(self.scratch_48k_l.drain(..avail));
                nn.process_mono(&mut self.scratch_tmp_l);
                self.out_resampler
                    .push_mono(&self.scratch_tmp_l, &mut self.scratch_48k_r);
                for s in buf.iter_mut() {
                    *s = self.scratch_48k_r.pop_front().unwrap_or(0.0);
                }
            }
        }
        for s in buf.iter_mut() {
            *s = self.clarity.process_mono_sample(*s);
        }
    }

    /// Process planar stereo buffers `(left, right)` in place through DeepFilterNet3 + Studio Vocal Clarity.
    pub fn process_planar_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        self.warm_up_stereo();
        if let Some(nn) = self.stereo_nn.as_mut() {
            if !self.needs_resample {
                nn.process_planar_stereo(&mut left[..n], &mut right[..n]);
            } else {
                self.in_resampler.push_stereo(
                    &left[..n],
                    &right[..n],
                    &mut self.scratch_48k_l,
                    &mut self.scratch_48k_r,
                );
                let avail = self.scratch_48k_l.len().min(self.scratch_48k_r.len());
                self.scratch_tmp_l.clear();
                self.scratch_tmp_r.clear();
                self.scratch_tmp_l.extend(self.scratch_48k_l.drain(..avail));
                self.scratch_tmp_r.extend(self.scratch_48k_r.drain(..avail));
                nn.process_planar_stereo(&mut self.scratch_tmp_l, &mut self.scratch_tmp_r);
                self.out_resampler.push_stereo(
                    &self.scratch_tmp_l,
                    &self.scratch_tmp_r,
                    &mut self.scratch_48k_l,
                    &mut self.scratch_48k_r,
                );
                for i in 0..n {
                    left[i] = self.scratch_48k_l.pop_front().unwrap_or(0.0);
                    right[i] = self.scratch_48k_r.pop_front().unwrap_or(0.0);
                }
            }
        }
        for i in 0..n {
            let (l, r) = self.clarity.process_stereo_frame(left[i], right[i]);
            left[i] = l;
            right[i] = r;
        }
    }

    /// Process interleaved stereo `[L0, R0, L1, R1, ...]` samples in place.
    ///
    /// Any trailing odd sample (incomplete frame) is processed through the mono clarity path.
    pub fn process_interleaved_stereo(&mut self, buf: &mut [f32]) {
        let frames = buf.len() / 2;
        if frames > 0 {
            self.scratch_tmp_l.clear();
            self.scratch_tmp_r.clear();
            self.scratch_tmp_l.reserve(frames);
            self.scratch_tmp_r.reserve(frames);
            for i in 0..frames {
                self.scratch_tmp_l.push(buf[i * 2]);
                self.scratch_tmp_r.push(buf[i * 2 + 1]);
            }
            // Temporarily move scratch buffers out to satisfy borrow checker without reallocating.
            let mut l = std::mem::take(&mut self.scratch_tmp_l);
            let mut r = std::mem::take(&mut self.scratch_tmp_r);
            self.process_planar_stereo(&mut l, &mut r);
            for i in 0..frames {
                buf[i * 2] = l[i];
                buf[i * 2 + 1] = r[i];
            }
            self.scratch_tmp_l = l;
            self.scratch_tmp_r = r;
        }
        if buf.len() % 2 == 1 {
            let last = buf.len() - 1;
            buf[last] = self.clarity.process_mono_sample(buf[last]);
        }
    }
}

/// Downmix planar stereo buffers `(left, right)` in place to balanced mono:
/// `m = 0.5 * (L + R)` written identically to both L and R (`Issue #1868`).
///
/// Fixes single-channel XLR / 2-channel audio interface recordings where the microphone
/// only appears on the right (or left) channel with silence on the other side.
pub fn mix_planar_stereo_slices_to_mono(left: &mut [f32], right: &mut [f32]) {
    let n = left.len().min(right.len());
    for i in 0..n {
        let m = 0.5 * (left[i] + right[i]);
        left[i] = m;
        right[i] = m;
    }
}

/// Downmix planar stereo `pcm` (`pcm.len() >= 2`) in place so both L and R carry `0.5 * (L + R)`.
pub fn mix_planar_stereo_to_mono(pcm: &mut [Vec<f32>]) {
    if pcm.len() < 2 {
        return;
    }
    let (left, rest) = pcm.split_at_mut(1);
    mix_planar_stereo_slices_to_mono(&mut left[0], &mut rest[0]);
}

/// Downmix interleaved stereo `[L0, R0, L1, R1, ...]` in place so each frame carries
/// `m = 0.5 * (L + R)` in both L and R (`Issue #1868`).
pub fn mix_interleaved_stereo_to_mono(buf: &mut [f32]) {
    for frame in buf.as_chunks_mut::<2>().0 {
        let m = 0.5 * (frame[0] + frame[1]);
        frame[0] = m;
        frame[1] = m;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_enhance_recovers_a_partial_final_hop_without_shifting_stereo() {
        let samples = 48_001;
        let signal: Vec<f32> = (0..samples)
            .map(|i| 0.1 * (i as f32 * TAU * 220.0 / MODEL_SAMPLE_RATE_HZ).sin())
            .collect();
        let other: Vec<f32> = signal.iter().map(|sample| sample * 0.5).collect();
        let mut offline = [signal.clone(), other.clone()];
        VoiceEnhanceDsp::process_export_48k(&mut offline);

        let mut stream = VoiceEnhanceDsp::new(MODEL_SAMPLE_RATE_HZ);
        stream.warm_up_stereo();
        let engine = stream.stereo_nn.as_ref().expect("DeepFilterNet3");
        let delay = engine.df.delay();
        assert_eq!(delay, 1440, "DeepFilterNet3 48 kHz lookahead delay should be 30 ms (1440 samples)");
        let padded = (samples + delay).next_multiple_of(engine.df.hop_size);
        let mut left = signal;
        let mut right = other;
        left.resize(padded, 0.0);
        right.resize(padded, 0.0);
        stream.process_planar_stereo(&mut left, &mut right);
        assert!(stream.neural_hops_processed() > 0);
        assert_eq!(offline[0], left[delay..delay + samples]);
        assert_eq!(offline[1], right[delay..delay + samples]);
    }

    #[test]
    fn mix_stereo_to_mono_balances_right_only_and_left_only_inputs() {
        let mut planar = vec![vec![0.0, 0.0, 0.0, 0.0], vec![0.8, -0.4, 0.2, -0.6]];
        mix_planar_stereo_to_mono(&mut planar);
        assert_eq!(planar[0], vec![0.4, -0.2, 0.1, -0.3]);
        assert_eq!(planar[1], vec![0.4, -0.2, 0.1, -0.3]);

        let mut interleaved = vec![0.0, 0.8, 0.0, -0.4, 0.6, 0.0];
        mix_interleaved_stereo_to_mono(&mut interleaved);
        assert_eq!(interleaved, vec![0.4, 0.4, -0.2, -0.2, 0.3, 0.3]);
    }

    fn rms(slice: &[f32]) -> f32 {
        if slice.is_empty() {
            return 0.0;
        }
        (slice.iter().map(|v| v * v).sum::<f32>() / slice.len() as f32).sqrt()
    }

    fn white_noise(len: usize, amp: f32) -> Vec<f32> {
        // Deterministic xorshift32 PRNG — reproducible broadband hiss/fan noise.
        let mut state = 0x1234_5678_u32;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let u = (state as f32 / u32::MAX as f32) * 2.0 - 1.0;
                u * amp
            })
            .collect()
    }

    #[test]
    fn neural_diagnostics_count_successful_complete_hops_only() {
        let mut engine = NeuralEngine::new(1).expect("DeepFilterNet3 should initialize");
        let hop = engine.df.hop_size;
        engine.in_queues[0].extend(vec![0.1; 2 * hop - 1]);
        engine.drain_hops();
        assert_eq!(engine.hops_processed, 1);
        assert_eq!(engine.process_errors, 0);
        engine.in_queues[0].push_back(0.1);
        engine.drain_hops();
        assert_eq!(engine.hops_processed, 2);
    }

    #[test]
    fn constants_match_canonical_spec() {
        assert_eq!(VOICE_ENHANCE_HPF_HZ, 85.0);
        assert_eq!(VOICE_ENHANCE_BOOST, 1.496);
    }

    #[test]
    fn attenuates_dc_and_low_rumble() {
        let sr = 48_000.0_f32;
        let mut dsp = VoiceEnhanceDsp::new(sr);
        let mut buf: Vec<f32> = (0..48_000)
            .map(|i| 0.4 + 0.15 * (TAU * 30.0 * i as f32 / sr).sin())
            .collect();
        dsp.process_mono(&mut buf);
        let tail_rms = rms(&buf[24_000..]);
        assert!(
            tail_rms < 0.02,
            "expected DC + 30 Hz rumble to be strongly attenuated, got tail_rms={tail_rms}"
        );
    }

    #[test]
    fn deepfilternet3_suppresses_stationary_broadband_noise_by_over_10db() {
        let sr = 48_000.0_f32;
        let mut dsp = VoiceEnhanceDsp::new(sr);
        let input = white_noise(48_000, 0.08);
        let in_rms = rms(&input[24_000..]);
        let mut out = input.clone();
        dsp.process_mono(&mut out);
        let out_rms = rms(&out[24_000..]);
        let reduction_db = 20.0 * (in_rms / out_rms.max(1e-7)).log10();
        assert!(
            out.iter().all(|s| s.is_finite()),
            "output must contain zero NaN/Inf values"
        );
        assert!(
            reduction_db >= 10.0,
            "expected DeepFilterNet3 to suppress stationary noise by >= 10 dB, got {reduction_db:.1} dB (in={in_rms:.4}, out={out_rms:.4})"
        );
    }

    #[test]
    fn speech_band_signal_stays_clean_and_bounded() {
        let sr = 48_000.0_f32;
        let mut dsp = VoiceEnhanceDsp::new(sr);
        // Synthetic voiced speech-like harmonic stack with syllabic envelope (DeepFilterNet3
        // rightly suppresses pure stationary sine tones as non-speech interference).
        let mut buf: Vec<f32> = (0..48_000)
            .map(|i| {
                let t = i as f32 / sr;
                let env = 0.25 + 0.75 * (TAU * 3.5 * t).sin().max(0.0);
                let mut v = 0.0_f32;
                for h in 1..=8 {
                    v += (TAU * 155.0 * h as f32 * t).sin() / (h as f32);
                }
                0.15 * env * v
            })
            .collect();
        dsp.process_mono(&mut buf);
        assert!(buf.iter().all(|s| s.is_finite() && s.abs() < 1.0));
        let tail_peak = buf[24_000..].iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
        assert!(
            tail_peak > 0.05 && tail_peak < 1.0,
            "expected voiced harmonic signal to pass cleanly and bounded, got tail_peak={tail_peak}"
        );
    }

    #[test]
    fn stereo_and_44k_resampling_produce_finite_output() {
        let mut dsp = VoiceEnhanceDsp::new(44_100.0);
        let mut stereo = white_noise(8_820 * 2, 0.05);
        dsp.process_interleaved_stereo(&mut stereo);
        assert!(stereo.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        dsp.reset();
        let mut mono = vec![0.1_f32; 4_410];
        dsp.process_mono(&mut mono);
        assert!(mono.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn invalid_sample_rate_falls_back_cleanly() {
        let ref_dsp = VoiceEnhanceDsp::new(48_000.0);
        assert_eq!(VoiceEnhanceDsp::new(0.0).alpha(), ref_dsp.alpha());
        assert_eq!(VoiceEnhanceDsp::new(-44_100.0).alpha(), ref_dsp.alpha());
        assert_eq!(VoiceEnhanceDsp::new(f32::NAN).alpha(), ref_dsp.alpha());
        assert_eq!(VoiceEnhanceDsp::new(f32::INFINITY).alpha(), ref_dsp.alpha());
    }

    fn voiced_plus_stationary_noise(sr: f32, duration_sec: f32) -> (Vec<f32>, Vec<bool>) {
        let len = (sr * duration_sec).round() as usize;
        // Uniform white noise on [-amp, amp] has RMS = amp / sqrt(3).
        // Target -15 dBFS noise RMS (0.17782794) => amp = 0.308007.
        let noise_rms_target = 10.0_f32.powf(-15.0 / 20.0);
        let noise = white_noise(len, noise_rms_target * 3.0_f32.sqrt());
        let mut signal = Vec::with_capacity(len);
        let mut is_voiced = Vec::with_capacity(len);
        for (i, &n) in noise.iter().enumerate() {
            let t = i as f32 / sr;
            // Alternate 0.5 s voiced bursts and 0.5 s silent gaps:
            // [0.0..0.5) gap, [0.5..1.0) voiced, [1.0..1.5) gap, ...
            let slot = (t * 2.0).floor() as usize;
            let active = slot % 2 == 1;
            is_voiced.push(active);
            let speech = if active {
                let local_t = t - (slot as f32 * 0.5);
                let env = (PI * (local_t / 0.5)).sin().powf(0.4);
                let f0 = 150.0 + 35.0 * (TAU * 2.2 * local_t).sin();
                let mut v = 0.0_f32;
                // Harmonic stack covering 150..3000 Hz.
                for h in 1..=16 {
                    let freq = f0 * h as f32;
                    if freq <= 3_000.0 {
                        v += (TAU * freq * t).sin() / (h as f32).sqrt();
                    }
                }
                0.18 * env * v
            } else {
                0.0
            };
            signal.push((speech + n).clamp(-0.99, 0.99));
        }
        (signal, is_voiced)
    }

    fn masked_rms(samples: &[f32], mask: &[bool], want: bool, skip_prefix: usize) -> f32 {
        let mut sum_sq = 0.0_f64;
        let mut count = 0usize;
        for (&s, &m) in samples.iter().zip(mask.iter()).skip(skip_prefix) {
            if m == want {
                sum_sq += (s as f64) * (s as f64);
                count += 1;
            }
        }
        if count == 0 {
            0.0
        } else {
            (sum_sq / count as f64).sqrt() as f32
        }
    }

    #[test]
    fn deepfilternet3_attenuates_noise_floor_while_preserving_voiced_bursts_at_48k_and_44k() {
        for &sr in &[48_000.0_f32, 44_100.0_f32] {
            let mut dsp = VoiceEnhanceDsp::new(sr);
            let (input, is_voiced) = voiced_plus_stationary_noise(sr, 3.0);
            let skip = (sr * 0.5) as usize;
            let in_gap_rms = masked_rms(&input, &is_voiced, false, skip);
            let in_voiced_rms = masked_rms(&input, &is_voiced, true, skip);

            let mut out = input.clone();
            dsp.process_mono(&mut out);

            assert!(
                dsp.is_neural_active(),
                "DeepFilterNet3 must be active at {sr} Hz"
            );
            assert!(
                dsp.neural_hops_processed() > 0,
                "DeepFilterNet3 must process hops at {sr} Hz"
            );
            assert!(
                out.iter().all(|s| s.is_finite()),
                "output must contain zero NaN/Inf at {sr} Hz"
            );

            let out_gap_rms = masked_rms(&out, &is_voiced, false, skip);
            let out_voiced_rms = masked_rms(&out, &is_voiced, true, skip);
            let gap_atten_db = 20.0 * (in_gap_rms / out_gap_rms.max(1e-7)).log10();
            let in_snr_db = 20.0 * (in_voiced_rms / in_gap_rms.max(1e-7)).log10();
            let out_snr_db = 20.0 * (out_voiced_rms / out_gap_rms.max(1e-7)).log10();
            println!(
                "[audio_dsp] sr={sr:.0}Hz hops={} gap_atten={gap_atten_db:.2}dB in_gap={in_gap_rms:.4} out_gap={out_gap_rms:.4} in_voiced={in_voiced_rms:.4} out_voiced={out_voiced_rms:.4} snr={in_snr_db:.2}->{out_snr_db:.2}dB",
                dsp.neural_hops_processed()
            );

            assert!(
                gap_atten_db >= 6.0,
                "expected >= 6 dB noise-floor attenuation at {sr} Hz, got {gap_atten_db:.2} dB (in_gap={in_gap_rms:.4}, out_gap={out_gap_rms:.4})"
            );
            assert!(
                out_voiced_rms > 0.02,
                "expected voiced burst energy to remain audible at {sr} Hz, got out_voiced_rms={out_voiced_rms:.4}"
            );
            assert!(
                out_snr_db > in_snr_db + 6.0,
                "expected SNR improvement > 6 dB at {sr} Hz, got {in_snr_db:.2} -> {out_snr_db:.2} dB"
            );
        }
    }

    #[test]
    fn deepfilternet3_streaming_chunks_and_clean_speech_passthrough() {
        for &(sr, chunk_len) in &[(48_000.0_f32, 480usize), (44_100.0_f32, 441usize), (44_100.0_f32, 512usize)] {
            let mut dsp = VoiceEnhanceDsp::new(sr);
            let (input, is_voiced) = voiced_plus_stationary_noise(sr, 3.0);
            let skip = (sr * 0.5) as usize;
            let in_gap_rms = masked_rms(&input, &is_voiced, false, skip);
            let in_voiced_rms = masked_rms(&input, &is_voiced, true, skip);

            let mut out = input.clone();
            for chunk in out.chunks_mut(chunk_len) {
                dsp.process_mono(chunk);
            }
            assert!(dsp.is_neural_active());
            assert!(dsp.neural_hops_processed() > 0);
            assert!(out.iter().all(|s| s.is_finite()));

            let out_gap_rms = masked_rms(&out, &is_voiced, false, skip);
            let out_voiced_rms = masked_rms(&out, &is_voiced, true, skip);
            let gap_atten_db = 20.0 * (in_gap_rms / out_gap_rms.max(1e-7)).log10();
            let in_snr_db = 20.0 * (in_voiced_rms / in_gap_rms.max(1e-7)).log10();
            let out_snr_db = 20.0 * (out_voiced_rms / out_gap_rms.max(1e-7)).log10();
            println!(
                "[audio_dsp] stream sr={sr:.0}Hz chunk={chunk_len} hops={} gap_atten={gap_atten_db:.2}dB in_gap={in_gap_rms:.4} out_gap={out_gap_rms:.4} out_voiced={out_voiced_rms:.4} snr={in_snr_db:.2}->{out_snr_db:.2}dB",
                dsp.neural_hops_processed()
            );
            assert!(
                gap_atten_db >= 6.0,
                "expected >= 6 dB streaming noise attenuation at {sr} Hz chunk={chunk_len}, got {gap_atten_db:.2} dB"
            );
            assert!(
                out_snr_db > in_snr_db + 6.0,
                "expected streaming SNR improvement > 6 dB at {sr} Hz chunk={chunk_len}, got {in_snr_db:.2} -> {out_snr_db:.2} dB"
            );
        }
    }
}
