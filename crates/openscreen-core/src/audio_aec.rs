//! Pure-Rust Multi-OS Acoustic Echo Cancellation (WebRTC APM M145 AEC3 via `sonora`).
//!
//! Operates offline/cached on the separated 48 kHz capture stems (`<stem>-voice.wav` and
//! `<stem>-system.wav`) to produce `<stem>-voice-aec.wav` (48 kHz mono PCM16) without touching
//! OS-native audio categories (never breaks Bluetooth A2DP or ducks system audio).
//!
//! Pipeline:
//! 1. Decode and normalize both stems to 48 kHz `f32` (full backward compatibility with legacy
//!    16 kHz mono WAVs, 44.1 kHz, 48 kHz mono/stereo, PCM16/24/32, IEEE float32, and crashed
//!    takes whose WAV data length header was left at `u32::MAX`).
//! 2. Instant RMS bypass when `<stem>-system.wav` is below `-65 dBFS`.
//! 3. Windowed GCC-PHAT pre-alignment (`4096`-sample 50%-overlap windows at 16 kHz over
//!    `[-250 ms, +500 ms]`) + robust linear/segmented RANSAC regression to measure initial delay
//!    (including negative delays), clock drift (ppm), and mid-take re-anchor step jumps (such as
//!    Windows `AudioMixer` cushion re-anchoring).
//! 4. Cubic Catmull-Rom Hermite resampling of the stereo reference to remove drift/jumps and
//!    place residual causal delay at `+15 ms` (`720` samples at 48 kHz).
//! 5. `sonora` WebRTC AEC3 (`EchoCanceller::default()`, 48 kHz mono capture + 48 kHz stereo
//!    render, 480-sample 10 ms frames, anti-denormal clamp `1e-20`, optional 1.5 s warmup pass)
//!    written atomically via `.partial` -> rename.

use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use realfft::RealFftPlanner;
use serde::{Deserialize, Serialize};
use sonora::config::{EchoCanceller, MaxProcessingRate, Pipeline};
use sonora::{AudioProcessing, Config, StreamConfig};

/// Canonical internal and output sample rate for AEC3 processing.
pub const AEC_SAMPLE_RATE_HZ: u32 = 48_000;
/// 10 ms frame length at 48 kHz.
pub const AEC_FRAME_SAMPLES: usize = 480;
/// Bumped whenever DSP/alignment behavior changes to invalidate cached `-voice-aec.wav` outputs.
pub const AEC_CACHE_VERSION: u32 = 1;

/// Anti-denormal clamp floor (`|x| < 1e-20` -> `0.0`).
const DENORMAL_FLOOR: f32 = 1e-20;
/// Reference RMS below `-65 dBFS` triggers instant zero-cost bypass.
const SILENCE_BYPASS_DBFS: f64 = -65.0;
/// Target causal residual delay placed before AEC3 (`+15 ms` = `720` samples @ 48 kHz).
const TARGET_CAUSAL_DELAY_MS: f64 = 15.0;
const TARGET_CAUSAL_DELAY_SAMPLES_48K: f64 =
    TARGET_CAUSAL_DELAY_MS * (AEC_SAMPLE_RATE_HZ as f64) / 1000.0;

/// GCC-PHAT runs on 3x-decimated 16 kHz mono so `4096` samples = 256 ms and `[-250, +500] ms`
/// fits cleanly inside a single zero-padded `16384`-point FFT with zero circular aliasing.
const GCC_DECIM: usize = 3;
const GCC_RATE_HZ: usize = (AEC_SAMPLE_RATE_HZ as usize) / GCC_DECIM; // 16_000
const GCC_WINDOW: usize = 4096;
const GCC_HOP: usize = GCC_WINDOW / 2; // 50% overlap (2048 samples = 128 ms)
const GCC_MIN_LAG_SAMPLES: isize = -4000; // -250 ms @ 16 kHz
const GCC_MAX_LAG_SAMPLES: isize = 8000; // +500 ms @ 16 kHz
const GCC_LAG_SPAN: usize = (GCC_MAX_LAG_SAMPLES - GCC_MIN_LAG_SAMPLES) as usize; // 12_000
const GCC_FFT_SIZE: usize = 16_384; // GCC_WINDOW + GCC_LAG_SPAN = 16_096 <= 16_384

/// RANSAC & jump-detection thresholds.
const RANSAC_INLIER_TOL_MS: f64 = 1.75;
const MAX_PHYSICAL_DRIFT_PPM: f64 = 2_500.0;
const MIN_JUMP_MS: f64 = 4.0;
const MAX_SEGMENTS: usize = 4;

/// Offline warmup pass length (seconds) to pre-converge AEC3 before frame 0.
const WARMUP_SECONDS: f64 = 1.5;
const WARMUP_SILENCE_FLUSH_FRAMES: usize = 40; // 400 ms silence to flush render delay buffer

/// Optional trailing RIFF chunk written into `<stem>-voice-aec.wav` so `aec_cache` can verify
/// cache freshness across app restarts without extra sidecar files.
const OSAE_CHUNK_ID: &[u8; 4] = b"OSAE";
const OSAE_PAYLOAD_LEN: usize = 36; // u32 version + 4 * u64 (voice_len, voice_mtime_ns, sys_len, sys_mtime_ns)

static ATOMIC_SEQ: AtomicU64 = AtomicU64::new(1);

/// Diagnostics and quality telemetry returned by [`process_echo_cancellation`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AecReport {
    /// Estimated initial acoustic/system delay between `-system.wav` and `-voice.wav` (ms).
    /// Positive means mic heard echo after reference timestamp; negative means mic was ahead.
    pub estimated_delay_ms: f64,
    /// Estimated relative sample clock drift between capture and render (parts per million).
    pub clock_drift_ppm: f64,
    /// Measured Echo Return Loss Enhancement in dB over active far-end frames.
    pub erle_db: f64,
    /// Total wall-clock processing time in milliseconds.
    pub wall_ms: u64,
    /// True if `-system.wav` was effectively silent (`< -65 dBFS`) and AEC3 was bypassed.
    #[serde(default)]
    pub bypassed: bool,
}

/// Metadata embedded in the trailing `OSAE` RIFF chunk of `<stem>-voice-aec.wav`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AecWavStamp {
    pub version: u32,
    pub voice_len: u64,
    pub voice_mtime_ns: u64,
    pub system_len: u64,
    pub system_mtime_ns: u64,
}

impl AecWavStamp {
    pub fn from_files(voice_wav: &Path, system_wav: &Path) -> Option<Self> {
        let vm = fs::metadata(voice_wav).ok()?;
        let sm = fs::metadata(system_wav).ok()?;
        if !vm.is_file() || !sm.is_file() {
            return None;
        }
        Some(Self {
            version: AEC_CACHE_VERSION,
            voice_len: vm.len(),
            voice_mtime_ns: system_time_to_nanos(vm.modified().ok()),
            system_len: sm.len(),
            system_mtime_ns: system_time_to_nanos(sm.modified().ok()),
        })
    }

    fn encode(self) -> [u8; OSAE_PAYLOAD_LEN] {
        let mut buf = [0u8; OSAE_PAYLOAD_LEN];
        buf[0..4].copy_from_slice(&self.version.to_le_bytes());
        buf[4..12].copy_from_slice(&self.voice_len.to_le_bytes());
        buf[12..20].copy_from_slice(&self.voice_mtime_ns.to_le_bytes());
        buf[20..28].copy_from_slice(&self.system_len.to_le_bytes());
        buf[28..36].copy_from_slice(&self.system_mtime_ns.to_le_bytes());
        buf
    }

    fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < OSAE_PAYLOAD_LEN {
            return None;
        }
        Some(Self {
            version: u32::from_le_bytes(buf[0..4].try_into().ok()?),
            voice_len: u64::from_le_bytes(buf[4..12].try_into().ok()?),
            voice_mtime_ns: u64::from_le_bytes(buf[12..20].try_into().ok()?),
            system_len: u64::from_le_bytes(buf[20..28].try_into().ok()?),
            system_mtime_ns: u64::from_le_bytes(buf[28..36].try_into().ok()?),
        })
    }
}

fn system_time_to_nanos(t: Option<SystemTime>) -> u64 {
    t.and_then(|st| st.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

/// Read the embedded `OSAE` cache stamp from an existing `-voice-aec.wav`, if present.
pub fn read_aec_wav_stamp(path: &Path) -> Option<AecWavStamp> {
    let mut f = File::open(path).ok()?;
    let meta = f.metadata().ok()?;
    let total_len = meta.len();
    let tail_size = (8 + OSAE_PAYLOAD_LEN) as u64;
    if total_len < 44 + tail_size {
        return None;
    }
    use std::io::{Seek, SeekFrom};
    f.seek(SeekFrom::End(-(tail_size as i64))).ok()?;
    let mut tail = [0u8; 8 + OSAE_PAYLOAD_LEN];
    f.read_exact(&mut tail).ok()?;
    if &tail[0..4] != OSAE_CHUNK_ID {
        return None;
    }
    let chunk_len = u32::from_le_bytes(tail[4..8].try_into().ok()?) as usize;
    if chunk_len != OSAE_PAYLOAD_LEN {
        return None;
    }
    AecWavStamp::decode(&tail[8..])
}

#[inline]
fn sanitize_sample(x: f32) -> f32 {
    if !x.is_finite() || x.abs() < DENORMAL_FLOOR {
        0.0
    } else {
        x
    }
}

/// Run pure-Rust AEC3 on `voice_wav` using `system_wav` as far-end reference, writing 48 kHz mono
/// PCM16 output atomically to `out_wav`.
pub fn process_echo_cancellation(
    voice_wav: &Path,
    system_wav: &Path,
    out_wav: &Path,
) -> Result<AecReport> {
    process_echo_cancellation_cancellable(voice_wav, system_wav, out_wav, || false)
}

/// Cancellable variant of [`process_echo_cancellation`] for export barriers and background jobs.
pub fn process_echo_cancellation_cancellable(
    voice_wav: &Path,
    system_wav: &Path,
    out_wav: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<AecReport> {
    let started = Instant::now();
    if cancelled() {
        bail!("Echo cancellation cancelled");
    }

    let stamp = AecWavStamp::from_files(voice_wav, system_wav);
    let voice_decoded = decode_wav_f32(voice_wav)
        .with_context(|| format!("failed to decode voice WAV {}", voice_wav.display()))?;
    if cancelled() {
        bail!("Echo cancellation cancelled");
    }
    let system_decoded = decode_wav_f32(system_wav)
        .with_context(|| format!("failed to decode system WAV {}", system_wav.display()))?;
    if cancelled() {
        bail!("Echo cancellation cancelled");
    }

    // Normalize voice to 48 kHz mono and system to 48 kHz stereo.
    let voice_mono_raw = downmix_to_mono(&voice_decoded.channels);
    let voice_48k = resample_mono_to_48k(&voice_mono_raw, voice_decoded.sample_rate);
    let system_48k = normalize_stereo_to_48k(&system_decoded.channels, system_decoded.sample_rate);

    let (cleaned, mut report) =
        process_echo_cancellation_pcm(&voice_48k, &system_48k, &cancelled)?;
    if cancelled() {
        bail!("Echo cancellation cancelled");
    }

    write_mono_wav_atomic(out_wav, AEC_SAMPLE_RATE_HZ, &cleaned, stamp)
        .with_context(|| format!("failed to write AEC output WAV {}", out_wav.display()))?;
    report.wall_ms = started.elapsed().as_millis() as u64;
    Ok(report)
}

/// Core in-memory 48 kHz AEC3 pipeline (mono capture, stereo render -> cleaned mono capture).
pub fn process_echo_cancellation_pcm(
    voice_48k: &[f32],
    system_48k_stereo: &[Vec<f32>; 2],
    cancelled: impl Fn() -> bool,
) -> Result<(Vec<f32>, AecReport)> {
    let started = Instant::now();
    let n = voice_48k.len();
    if n == 0 {
        return Ok((
            Vec::new(),
            AecReport {
                estimated_delay_ms: 0.0,
                clock_drift_ppm: 0.0,
                erle_db: 0.0,
                wall_ms: started.elapsed().as_millis() as u64,
                bypassed: true,
            },
        ));
    }

    // Sanitize capture (anti-denormal + NaN/Inf guard).
    let voice: Vec<f32> = voice_48k.iter().copied().map(sanitize_sample).collect();
    let sys_len = system_48k_stereo[0].len().max(system_48k_stereo[1].len());
    if sys_len == 0 {
        return Ok((
            voice,
            AecReport {
                estimated_delay_ms: 0.0,
                clock_drift_ppm: 0.0,
                erle_db: 0.0,
                wall_ms: started.elapsed().as_millis() as u64,
                bypassed: true,
            },
        ));
    }

    // Compute reference RMS and check -65 dBFS bypass threshold before allocating heavy buffers.
    let mut sys_sq_sum = 0.0_f64;
    let mut sys_count = 0usize;
    let check_len = sys_len.min(n + AEC_SAMPLE_RATE_HZ as usize);
    for i in 0..check_len {
        let l = sanitize_sample(*system_48k_stereo[0].get(i).unwrap_or(&0.0));
        let r = sanitize_sample(*system_48k_stereo[1].get(i).unwrap_or(&0.0));
        sys_sq_sum += (l as f64) * (l as f64) + (r as f64) * (r as f64);
        sys_count += 2;
    }
    let sys_rms = if sys_count > 0 {
        (sys_sq_sum / sys_count as f64).sqrt()
    } else {
        0.0
    };
    let bypass_thresh = 10.0_f64.powf(SILENCE_BYPASS_DBFS / 20.0);
    if sys_rms < bypass_thresh {
        return Ok((
            voice,
            AecReport {
                estimated_delay_ms: 0.0,
                clock_drift_ppm: 0.0,
                erle_db: 0.0,
                wall_ms: started.elapsed().as_millis() as u64,
                bypassed: true,
            },
        ));
    }

    if cancelled() {
        bail!("Echo cancellation cancelled");
    }

    // Sanitize stereo reference planes.
    let mut sys_l = vec![0.0_f32; sys_len];
    let mut sys_r = vec![0.0_f32; sys_len];
    for i in 0..sys_len {
        sys_l[i] = sanitize_sample(*system_48k_stereo[0].get(i).unwrap_or(&0.0));
        sys_r[i] = sanitize_sample(*system_48k_stereo[1].get(i).unwrap_or(&0.0));
    }

    // 1. Windowed GCC-PHAT delay trajectory estimation + segmented RANSAC.
    let alignment = estimate_alignment(&voice, &sys_l, &sys_r, &cancelled)?;
    if cancelled() {
        bail!("Echo cancellation cancelled");
    }

    // 2. Cubic Hermite resample stereo reference to remove drift/jumps and land at +15 ms causal.
    let (aligned_l, aligned_r) = resample_aligned_reference(&sys_l, &sys_r, n, &alignment);
    if cancelled() {
        bail!("Echo cancellation cancelled");
    }

    // 3. Configure sonora WebRTC APM M145 AEC3 (48 kHz mono capture + 48 kHz stereo render).
    let config = Config {
        pipeline: Pipeline {
            maximum_internal_processing_rate: MaxProcessingRate::Rate48kHz,
            multi_channel_render: true,
            multi_channel_capture: false,
            ..Default::default()
        },
        echo_canceller: Some(EchoCanceller::default()),
        ..Default::default()
    };
    let mut apm = AudioProcessing::builder()
        .config(config)
        .capture_config(StreamConfig::new(AEC_SAMPLE_RATE_HZ, 1))
        .render_config(StreamConfig::new(AEC_SAMPLE_RATE_HZ, 2))
        .build();
    let _ = apm.set_stream_delay_ms(TARGET_CAUSAL_DELAY_MS.round() as i32);

    let total_frames = n.div_ceil(AEC_FRAME_SAMPLES);
    let mut cap_in = [0.0_f32; AEC_FRAME_SAMPLES];
    let mut cap_out = [0.0_f32; AEC_FRAME_SAMPLES];
    let mut ren_l = [0.0_f32; AEC_FRAME_SAMPLES];
    let mut ren_r = [0.0_f32; AEC_FRAME_SAMPLES];
    let mut ren_out_l = [0.0_f32; AEC_FRAME_SAMPLES];
    let mut ren_out_r = [0.0_f32; AEC_FRAME_SAMPLES];

    // Optional offline warmup pass (1.5 s) so the adaptive linear filter starts converged at t=0.
    let warmup_frames = ((WARMUP_SECONDS * AEC_SAMPLE_RATE_HZ as f64) as usize / AEC_FRAME_SAMPLES)
        .min(total_frames);
    if total_frames >= 160 && warmup_frames >= 50 {
        for f in 0..warmup_frames {
            if (f & 15) == 0 && cancelled() {
                bail!("Echo cancellation cancelled");
            }
            fill_frame(&aligned_l, f * AEC_FRAME_SAMPLES, &mut ren_l);
            fill_frame(&aligned_r, f * AEC_FRAME_SAMPLES, &mut ren_r);
            fill_frame(&voice, f * AEC_FRAME_SAMPLES, &mut cap_in);
            let _ = apm.process_render_f32(
                &[&ren_l[..], &ren_r[..]],
                &mut [&mut ren_out_l[..], &mut ren_out_r[..]],
            );
            let _ = apm.set_stream_delay_ms(TARGET_CAUSAL_DELAY_MS.round() as i32);
            let _ = apm.process_capture_f32(&[&cap_in[..]], &mut [&mut cap_out[..]]);
        }
        // Flush render delay history with silence so restarting at frame 0 has no stale buffer.
        ren_l.fill(0.0);
        ren_r.fill(0.0);
        cap_in.fill(0.0);
        for _ in 0..WARMUP_SILENCE_FLUSH_FRAMES {
            let _ = apm.process_render_f32(
                &[&ren_l[..], &ren_r[..]],
                &mut [&mut ren_out_l[..], &mut ren_out_r[..]],
            );
            let _ = apm.set_stream_delay_ms(TARGET_CAUSAL_DELAY_MS.round() as i32);
            let _ = apm.process_capture_f32(&[&cap_in[..]], &mut [&mut cap_out[..]]);
        }
    }

    // Main processing pass.
    let mut output = vec![0.0_f32; n];
    let mut active_in_energy = 0.0_f64;
    let mut active_out_energy = 0.0_f64;
    let stats_skip_frames = if total_frames > 150 { 50 } else { 10 };

    for f in 0..total_frames {
        if (f & 15) == 0 && cancelled() {
            bail!("Echo cancellation cancelled");
        }
        let base = f * AEC_FRAME_SAMPLES;
        let valid = (n - base).min(AEC_FRAME_SAMPLES);
        fill_frame(&aligned_l, base, &mut ren_l);
        fill_frame(&aligned_r, base, &mut ren_r);
        fill_frame(&voice, base, &mut cap_in);

        let _ = apm.process_render_f32(
            &[&ren_l[..], &ren_r[..]],
            &mut [&mut ren_out_l[..], &mut ren_out_r[..]],
        );
        let _ = apm.set_stream_delay_ms(TARGET_CAUSAL_DELAY_MS.round() as i32);
        let _ = apm.process_capture_f32(&[&cap_in[..]], &mut [&mut cap_out[..]]);

        let mut ren_e = 0.0_f64;
        let mut in_e = 0.0_f64;
        let mut out_e = 0.0_f64;
        for i in 0..valid {
            let cleaned = sanitize_sample(cap_out[i]).clamp(-1.0, 1.0);
            output[base + i] = cleaned;
            let rl = ren_l[i] as f64;
            let rr = ren_r[i] as f64;
            ren_e += 0.5 * (rl * rl + rr * rr);
            let ci = cap_in[i] as f64;
            let co = cleaned as f64;
            in_e += ci * ci;
            out_e += co * co;
        }
        if f >= stats_skip_frames && (ren_e / (valid.max(1) as f64)).sqrt() > 0.005 {
            active_in_energy += in_e;
            active_out_energy += out_e;
        }
    }

    let measured_erle = if active_in_energy > 1e-12 {
        10.0 * (active_in_energy / active_out_energy.max(1e-15)).log10()
    } else {
        apm.statistics()
            .echo_return_loss_enhancement
            .unwrap_or(0.0)
    };
    let erle_db = if measured_erle.is_finite() {
        measured_erle.max(0.0)
    } else {
        0.0
    };

    Ok((
        output,
        AecReport {
            estimated_delay_ms: alignment.initial_delay_ms(),
            clock_drift_ppm: alignment.clock_drift_ppm(),
            erle_db,
            wall_ms: started.elapsed().as_millis() as u64,
            bypassed: false,
        },
    ))
}

#[inline]
fn fill_frame(src: &[f32], base: usize, dst: &mut [f32; AEC_FRAME_SAMPLES]) {
    let available = src.len().saturating_sub(base).min(AEC_FRAME_SAMPLES);
    for i in 0..available {
        dst[i] = sanitize_sample(src[base + i]);
    }
    if available < AEC_FRAME_SAMPLES {
        dst[available..].fill(0.0);
    }
}

// ---------------------------------------------------------------------------
// GCC-PHAT Pre-Alignment + Segmented RANSAC (Negative Delays, Drift, Jumps)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct DelayObs {
    t_sec: f64,
    delay_ms: f64,
    weight: f64,
}

#[derive(Debug, Clone, Copy)]
struct LinearSegment {
    /// Segment valid for `t_sec >= start_sec` (first segment covers all `t < next.start_sec`).
    start_sec: f64,
    /// Delay at `t = 0` (ms): `delay_ms(t) = intercept_ms + slope_ms_per_sec * t`.
    intercept_ms: f64,
    /// Clock drift slope in milliseconds per second (`ppm = slope_ms_per_sec * 1000.0`).
    slope_ms_per_sec: f64,
}

impl LinearSegment {
    #[inline]
    fn delay_ms(&self, t_sec: f64) -> f64 {
        self.intercept_ms + self.slope_ms_per_sec * t_sec
    }
}

#[derive(Debug, Clone)]
struct AlignmentModel {
    segments: Vec<LinearSegment>,
}

impl AlignmentModel {
    fn fallback() -> Self {
        Self {
            segments: vec![LinearSegment {
                start_sec: 0.0,
                intercept_ms: 0.0,
                slope_ms_per_sec: 0.0,
            }],
        }
    }

    fn delay_ms_at(&self, t_sec: f64) -> f64 {
        let mut active = self.segments[0];
        for seg in &self.segments[1..] {
            if t_sec >= seg.start_sec {
                active = *seg;
            } else {
                break;
            }
        }
        active.delay_ms(t_sec)
    }

    fn initial_delay_ms(&self) -> f64 {
        self.segments.first().map_or(0.0, |s| s.intercept_ms)
    }

    fn clock_drift_ppm(&self) -> f64 {
        self.segments
            .first()
            .map_or(0.0, |s| s.slope_ms_per_sec * 1_000.0)
    }
}

/// Decimate 48 kHz mono by 3x using a simple anti-aliasing 3-tap boxcar -> 16 kHz.
fn decimate_3x(samples: &[f32]) -> Vec<f32> {
    let out_len = samples.len() / GCC_DECIM;
    let mut out = Vec::with_capacity(out_len);
    for chunk in samples.as_chunks::<GCC_DECIM>().0 {
        out.push((chunk[0] + chunk[1] + chunk[2]) * (1.0 / 3.0));
    }
    out
}

fn decimate_stereo_to_mono_3x(l: &[f32], r: &[f32]) -> Vec<f32> {
    let n = l.len().min(r.len());
    let out_len = n / GCC_DECIM;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let b = i * GCC_DECIM;
        let s = (l[b] + r[b] + l[b + 1] + r[b + 1] + l[b + 2] + r[b + 2]) * (1.0 / 6.0);
        out.push(s);
    }
    out
}

fn estimate_alignment(
    voice_48k: &[f32],
    sys_l_48k: &[f32],
    sys_r_48k: &[f32],
    cancelled: &impl Fn() -> bool,
) -> Result<AlignmentModel> {
    let mic_16k = decimate_3x(voice_48k);
    let ref_16k = decimate_stereo_to_mono_3x(sys_l_48k, sys_r_48k);
    let min_len = mic_16k.len().min(ref_16k.len());
    if min_len < GCC_WINDOW {
        return Ok(AlignmentModel::fallback());
    }

    // Hann window for the 4096-sample reference frame.
    let hann: Vec<f32> = (0..GCC_WINDOW)
        .map(|i| {
            let phase = 2.0 * std::f32::consts::PI * (i as f32) / ((GCC_WINDOW - 1) as f32);
            0.5 * (1.0 - phase.cos())
        })
        .collect();

    let mut planner = RealFftPlanner::<f32>::new();
    let r2c = planner.plan_fft_forward(GCC_FFT_SIZE);
    let c2r = planner.plan_fft_inverse(GCC_FFT_SIZE);
    let mut scratch_fwd = r2c.make_scratch_vec();
    let mut scratch_inv = c2r.make_scratch_vec();

    let mut ref_buf = vec![0.0_f32; GCC_FFT_SIZE];
    let mut mic_buf = vec![0.0_f32; GCC_FFT_SIZE];
    let mut ref_spec = r2c.make_output_vec();
    let mut mic_spec = r2c.make_output_vec();
    let mut cross_spec = r2c.make_output_vec();
    let mut corr = vec![0.0_f32; GCC_FFT_SIZE];

    let mut strict_obs = Vec::new();
    let mut relaxed_obs = Vec::new();

    let mic_search_len = GCC_WINDOW + GCC_LAG_SPAN; // 16_096 <= 16_384
    let mut pos = 0usize;
    let mut win_idx = 0usize;

    while pos + GCC_WINDOW <= min_len {
        if (win_idx & 15) == 0 && cancelled() {
            bail!("Echo cancellation cancelled");
        }
        win_idx += 1;

        // Check reference energy in this window (-55 dBFS gate).
        let mut ref_e = 0.0_f64;
        for i in 0..GCC_WINDOW {
            let s = ref_16k[pos + i];
            ref_e += (s as f64) * (s as f64);
        }
        let ref_rms = (ref_e / GCC_WINDOW as f64).sqrt();
        if ref_rms < 1.8e-3 {
            pos += GCC_HOP;
            continue;
        }

        // Fill windowed reference (zero-padded to GCC_FFT_SIZE).
        ref_buf.fill(0.0);
        for i in 0..GCC_WINDOW {
            ref_buf[i] = ref_16k[pos + i] * hann[i];
        }

        // Fill mic search slice covering [pos + MIN_LAG .. pos + MAX_LAG + GCC_WINDOW].
        mic_buf.fill(0.0);
        let mic_origin = pos as isize + GCC_MIN_LAG_SAMPLES;
        let mut mic_e = 0.0_f64;
        for (j, slot) in mic_buf.iter_mut().enumerate().take(mic_search_len) {
            let idx = mic_origin + j as isize;
            if idx >= 0 && (idx as usize) < mic_16k.len() {
                let s = mic_16k[idx as usize];
                *slot = s;
                mic_e += (s as f64) * (s as f64);
            }
        }
        let mic_rms = (mic_e / mic_search_len as f64).sqrt();
        if mic_rms < 5.0e-4 {
            pos += GCC_HOP;
            continue;
        }

        if r2c
            .process_with_scratch(&mut ref_buf, &mut ref_spec, &mut scratch_fwd)
            .is_err()
            || r2c
                .process_with_scratch(&mut mic_buf, &mut mic_spec, &mut scratch_fwd)
                .is_err()
        {
            pos += GCC_HOP;
            continue;
        }

        // Compute mean cross-spectral magnitude for adaptive PHAT regularization.
        let mut mag_sum = 0.0_f64;
        let bin_count = ref_spec.len();
        for k in 1..bin_count.saturating_sub(1) {
            let prod = mic_spec[k] * ref_spec[k].conj();
            let mag = (prod.re * prod.re + prod.im * prod.im).sqrt();
            mag_sum += mag as f64;
        }
        let reg = ((mag_sum / (bin_count.max(1) as f64)) * 1e-3).max(1e-12) as f32;

        // Zero DC and Nyquist bins (avoid DC offset peaks), PHAT-whiten interior bins.
        cross_spec[0] = realfft::num_complex::Complex32::new(0.0, 0.0);
        if bin_count > 1 {
            cross_spec[bin_count - 1] = realfft::num_complex::Complex32::new(0.0, 0.0);
        }
        for k in 1..bin_count.saturating_sub(1) {
            let prod = mic_spec[k] * ref_spec[k].conj();
            let mag = (prod.re * prod.re + prod.im * prod.im).sqrt();
            let inv = 1.0 / (mag + reg);
            cross_spec[k] = realfft::num_complex::Complex32::new(prod.re * inv, prod.im * inv);
        }

        if c2r
            .process_with_scratch(&mut cross_spec, &mut corr, &mut scratch_inv)
            .is_err()
        {
            pos += GCC_HOP;
            continue;
        }

        // Search lag range [0..=GCC_LAG_SPAN] corresponding to [MIN_LAG ..= MAX_LAG].
        let mut best_idx = 0usize;
        let mut best_abs = 0.0_f32;
        for (idx, &val) in corr.iter().enumerate().take(GCC_LAG_SPAN + 1) {
            let a = val.abs();
            if a > best_abs {
                best_abs = a;
                best_idx = idx;
            }
        }

        // If an earlier direct-path peak exists within 15 ms before a taller reflection, prefer it.
        let direct_lookback = (GCC_RATE_HZ * 15) / 1000; // 240 samples
        let look_start = best_idx.saturating_sub(direct_lookback);
        let mut chosen_idx = best_idx;
        for idx in look_start..best_idx {
            if corr[idx].abs() >= 0.65 * best_abs
                && (idx == 0 || corr[idx].abs() >= corr[idx - 1].abs())
                && corr[idx].abs() >= corr[idx + 1].abs()
            {
                chosen_idx = idx;
                break;
            }
        }
        let chosen_abs = corr[chosen_idx].abs();

        // Compute Peak-to-Sidelobe RMS excluding +/- 24 samples around peak.
        let excl_lo = chosen_idx.saturating_sub(24);
        let excl_hi = (chosen_idx + 24).min(GCC_LAG_SPAN);
        let mut side_sq = 0.0_f64;
        let mut side_n = 0usize;
        for (idx, &val) in corr.iter().enumerate().take(GCC_LAG_SPAN + 1) {
            if idx < excl_lo || idx > excl_hi {
                side_sq += (val as f64) * (val as f64);
                side_n += 1;
            }
        }
        let side_rms = (side_sq / side_n.max(1) as f64).sqrt();
        let psr = (chosen_abs as f64) / (side_rms + 1e-12);

        // Parabolic sub-sample peak interpolation.
        let frac = if chosen_idx > 0 && chosen_idx < GCC_LAG_SPAN {
            let y0 = corr[chosen_idx - 1].abs() as f64;
            let y1 = corr[chosen_idx].abs() as f64;
            let y2 = corr[chosen_idx + 1].abs() as f64;
            let denom = y0 - 2.0 * y1 + y2;
            if denom.abs() > 1e-12 {
                (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5)
            } else {
                0.0
            }
        } else {
            0.0
        };

        let lag_samples_16k = (chosen_idx as f64 + frac) + (GCC_MIN_LAG_SAMPLES as f64);
        let delay_ms = lag_samples_16k * 1000.0 / (GCC_RATE_HZ as f64);
        let t_sec = (pos as f64 + 0.5 * GCC_WINDOW as f64) / (GCC_RATE_HZ as f64);

        if psr >= 5.5 {
            strict_obs.push(DelayObs {
                t_sec,
                delay_ms,
                weight: psr,
            });
        } else if psr >= 4.5 {
            relaxed_obs.push(DelayObs {
                t_sec,
                delay_ms,
                weight: psr,
            });
        }

        pos += GCC_HOP;
    }

    let obs = if strict_obs.len() >= 3 {
        strict_obs
    } else {
        let mut combined = strict_obs;
        combined.extend(relaxed_obs);
        combined.sort_by(|a, b| a.t_sec.total_cmp(&b.t_sec));
        combined
    };

    if obs.len() < 2 {
        if let Some(only) = obs.first() {
            return Ok(AlignmentModel {
                segments: vec![LinearSegment {
                    start_sec: 0.0,
                    intercept_ms: only.delay_ms,
                    slope_ms_per_sec: 0.0,
                }],
            });
        }
        return Ok(AlignmentModel::fallback());
    }

    let mut model = fit_segmented_ransac(&obs);

    // Refine step jump boundaries to ~10 ms accuracy using local correlation check.
    if model.segments.len() > 1 {
        refine_jump_boundaries(&mut model, &mic_16k, &ref_16k);
    }

    Ok(model)
}

/// Fit one robust line `(intercept_ms, slope_ms_per_sec)` via deterministic RANSAC + weighted OLS.
fn fit_single_ransac(obs: &[DelayObs]) -> (LinearSegment, Vec<usize>) {
    let n = obs.len();
    if n == 0 {
        return (
            LinearSegment {
                start_sec: 0.0,
                intercept_ms: 0.0,
                slope_ms_per_sec: 0.0,
            },
            Vec::new(),
        );
    }
    if n == 1 {
        return (
            LinearSegment {
                start_sec: obs[0].t_sec,
                intercept_ms: obs[0].delay_ms,
                slope_ms_per_sec: 0.0,
            },
            vec![0],
        );
    }

    let max_slope = MAX_PHYSICAL_DRIFT_PPM / 1_000.0; // ms per sec
    let mut best_score = -1.0_f64;
    let mut best_inliers: Vec<usize> = Vec::new();
    let mut best_line = (obs[0].delay_ms, 0.0_f64);

    let mut eval_candidate = |intercept: f64, slope: f64| {
        if !intercept.is_finite() || !slope.is_finite() || slope.abs() > max_slope {
            return;
        }
        let mut score = 0.0_f64;
        let mut inliers = Vec::new();
        for (idx, p) in obs.iter().enumerate() {
            let err = (p.delay_ms - (intercept + slope * p.t_sec)).abs();
            if err <= RANSAC_INLIER_TOL_MS {
                // Smooth Huber-like weight rewarding both inlier count and tight residuals.
                score += 1.0 + 0.25 * (1.0 - err / RANSAC_INLIER_TOL_MS);
                inliers.push(idx);
            }
        }
        if score > best_score {
            best_score = score;
            best_inliers = inliers;
            best_line = (intercept, slope);
        }
    };

    // Always evaluate horizontal (zero-drift) candidates on every point (crucial for short clips).
    let step_h = (n / 64).max(1);
    for i in (0..n).step_by(step_h) {
        eval_candidate(obs[i].delay_ms, 0.0);
    }

    // Evaluate deterministic pairs spanning >= 0.5 s for drift estimation.
    let stride = (n / 48).max(1);
    for i in (0..n).step_by(stride) {
        for j in ((i + 1)..n).step_by(stride) {
            let dt = obs[j].t_sec - obs[i].t_sec;
            if dt < 0.5 {
                continue;
            }
            let slope = (obs[j].delay_ms - obs[i].delay_ms) / dt;
            if slope.abs() > max_slope {
                continue;
            }
            let intercept = obs[i].delay_ms - slope * obs[i].t_sec;
            eval_candidate(intercept, slope);
        }
    }

    // Weighted OLS refit on winning inliers.
    let (intercept, slope) = if best_inliers.len() >= 2 {
        let span = obs[*best_inliers.last().unwrap()].t_sec
            - obs[*best_inliers.first().unwrap()].t_sec;
        if span >= 1.5 {
            weighted_ols(obs, &best_inliers, max_slope).unwrap_or(best_line)
        } else {
            // Very short span (< 1.5 s): keep zero drift to avoid fitting noise as huge ppm.
            let mut sum_w = 0.0_f64;
            let mut sum_wd = 0.0_f64;
            for &idx in &best_inliers {
                sum_w += obs[idx].weight;
                sum_wd += obs[idx].weight * obs[idx].delay_ms;
            }
            (
                if sum_w > 0.0 {
                    sum_wd / sum_w
                } else {
                    best_line.0
                },
                0.0,
            )
        }
    } else {
        best_line
    };

    // Recompute final inliers against refined line.
    let final_inliers: Vec<usize> = obs
        .iter()
        .enumerate()
        .filter(|(_, p)| (p.delay_ms - (intercept + slope * p.t_sec)).abs() <= RANSAC_INLIER_TOL_MS)
        .map(|(idx, _)| idx)
        .collect();

    (
        LinearSegment {
            start_sec: obs[0].t_sec,
            intercept_ms: intercept,
            slope_ms_per_sec: slope,
        },
        final_inliers,
    )
}

fn weighted_ols(obs: &[DelayObs], indices: &[usize], max_slope: f64) -> Option<(f64, f64)> {
    let mut sw = 0.0_f64;
    let mut st = 0.0_f64;
    let mut sd = 0.0_f64;
    for &i in indices {
        let w = obs[i].weight.max(1.0);
        sw += w;
        st += w * obs[i].t_sec;
        sd += w * obs[i].delay_ms;
    }
    if sw <= 0.0 {
        return None;
    }
    let mt = st / sw;
    let md = sd / sw;
    let mut num = 0.0_f64;
    let mut den = 0.0_f64;
    for &i in indices {
        let w = obs[i].weight.max(1.0);
        let dt = obs[i].t_sec - mt;
        let dd = obs[i].delay_ms - md;
        num += w * dt * dd;
        den += w * dt * dt;
    }
    if den < 1e-6 {
        return Some((md, 0.0));
    }
    let slope = (num / den).clamp(-max_slope, max_slope);
    let intercept = md - slope * mt;
    Some((intercept, slope))
}

/// Greedy segmented RANSAC supporting constant delay, linear clock drift, and mid-take step jumps.
fn fit_segmented_ransac(obs: &[DelayObs]) -> AlignmentModel {
    let mut ranges: Vec<(usize, usize)> = vec![(0, obs.len())];
    let mut fitted: Vec<(LinearSegment, usize)> = {
        let (seg, inl) = fit_single_ransac(obs);
        vec![(seg, inl.len())]
    };

    while ranges.len() < MAX_SEGMENTS {
        let mut best_split: Option<(usize, usize, LinearSegment, usize, LinearSegment, usize, usize)> =
            None;

        for (seg_idx, &(lo, hi)) in ranges.iter().enumerate() {
            let slice = &obs[lo..hi];
            let m = slice.len();
            if m < 8 {
                continue;
            }
            let cur_inliers = fitted[seg_idx].1;
            // If >= 88% of points in this segment are already inliers, no jump split needed.
            if cur_inliers * 100 >= m * 88 {
                continue;
            }

            // Collect candidate split points: indices where delay jumps sharply plus coarse grid.
            let mut candidates = Vec::new();
            for k in 4..=(m - 4) {
                if (slice[k].delay_ms - slice[k - 1].delay_ms).abs() >= MIN_JUMP_MS {
                    candidates.push(k);
                }
            }
            let step = (m / 16).max(1);
            for k in (4..=(m - 4)).step_by(step) {
                if !candidates.contains(&k) {
                    candidates.push(k);
                }
            }
            candidates.sort_unstable();
            candidates.dedup();

            for k in candidates {
                let left_slice = &slice[..k];
                let right_slice = &slice[k..];
                let (mut l_seg, l_inl) = fit_single_ransac(left_slice);
                let (mut r_seg, r_inl) = fit_single_ransac(right_slice);
                if l_inl.len() < 3 || r_inl.len() < 3 {
                    continue;
                }
                let gain = (l_inl.len() + r_inl.len()).saturating_sub(cur_inliers);
                let min_gain = 4usize.max(m / 7);
                if gain < min_gain {
                    continue;
                }
                let split_t = 0.5 * (left_slice[k - 1].t_sec + right_slice[0].t_sec);
                let jump_ms = (r_seg.delay_ms(split_t) - l_seg.delay_ms(split_t)).abs();
                if jump_ms < MIN_JUMP_MS {
                    continue;
                }
                l_seg.start_sec = if seg_idx == 0 {
                    0.0
                } else {
                    ranges[seg_idx].0 as f64 // overwritten below
                };
                r_seg.start_sec = split_t;

                let better = match &best_split {
                    None => true,
                    Some(prev) => gain > prev.6,
                };
                if better {
                    best_split = Some((
                        seg_idx,
                        lo + k,
                        l_seg,
                        l_inl.len(),
                        r_seg,
                        r_inl.len(),
                        gain,
                    ));
                }
            }
        }

        let Some((seg_idx, split_abs, mut l_seg, l_cnt, r_seg, r_cnt, _)) = best_split else {
            break;
        };
        let (lo, hi) = ranges[seg_idx];
        l_seg.start_sec = fitted[seg_idx].0.start_sec;
        ranges[seg_idx] = (lo, split_abs);
        ranges.insert(seg_idx + 1, (split_abs, hi));
        fitted[seg_idx] = (l_seg, l_cnt);
        fitted.insert(seg_idx + 1, (r_seg, r_cnt));
    }

    let mut segments: Vec<LinearSegment> = fitted.into_iter().map(|(s, _)| s).collect();
    if let Some(first) = segments.first_mut() {
        first.start_sec = 0.0;
    }
    AlignmentModel { segments }
}

/// Refine each segment jump timestamp to ~10 ms precision by comparing normalized correlation
/// of the pre-jump vs post-jump delay across 20 ms blocks in a +/- 250 ms neighborhood.
fn refine_jump_boundaries(model: &mut AlignmentModel, mic_16k: &[f32], ref_16k: &[f32]) {
    let block = 320usize; // 20 ms @ 16 kHz
    let hop = 160usize; // 10 ms step
    for idx in 1..model.segments.len() {
        let prev = model.segments[idx - 1];
        let next = model.segments[idx];
        let rough_t = next.start_sec;
        let lo_sample = ((rough_t - 0.30).max(0.0) * GCC_RATE_HZ as f64) as usize;
        let hi_sample = (((rough_t + 0.30) * GCC_RATE_HZ as f64) as usize)
            .min(mic_16k.len().saturating_sub(block));
        if hi_sample <= lo_sample + block {
            continue;
        }
        let d_prev = (prev.delay_ms(rough_t) * GCC_RATE_HZ as f64 / 1000.0).round() as isize;
        let d_next = (next.delay_ms(rough_t) * GCC_RATE_HZ as f64 / 1000.0).round() as isize;

        let mut scores: Vec<(usize, f64)> = Vec::new();
        let mut s = lo_sample;
        while s + block <= hi_sample {
            let c_prev = local_corr_score(mic_16k, ref_16k, s, block, d_prev);
            let c_next = local_corr_score(mic_16k, ref_16k, s, block, d_next);
            scores.push((s, c_next - c_prev));
            s += hop;
        }
        if scores.len() < 3 {
            continue;
        }
        // Maximize prefix(-diff) + suffix(+diff) -> exact transition point.
        let mut prefix = 0.0_f64;
        let total: f64 = scores.iter().map(|(_, v)| *v).sum();
        let mut best_obj = f64::NEG_INFINITY;
        let mut best_s = scores[scores.len() / 2].0;
        for (pos, diff) in &scores {
            let obj = -prefix + (total - prefix);
            if obj > best_obj {
                best_obj = obj;
                best_s = *pos;
            }
            prefix += *diff;
        }
        model.segments[idx].start_sec = best_s as f64 / GCC_RATE_HZ as f64;
    }
}

fn local_corr_score(mic: &[f32], reference: &[f32], start: usize, len: usize, lag: isize) -> f64 {
    let mut dot = 0.0_f64;
    let mut em = 0.0_f64;
    let mut er = 0.0_f64;
    for i in 0..len {
        let mi = start + i;
        let ri = mi as isize - lag;
        if ri >= 0 && (ri as usize) < reference.len() {
            let m = mic[mi] as f64;
            let r = reference[ri as usize] as f64;
            dot += m * r;
            em += m * m;
            er += r * r;
        }
    }
    let denom = (em * er).sqrt();
    if denom > 1e-10 {
        (dot / denom).abs()
    } else {
        0.0
    }
}

/// Resample stereo reference via 4-point Catmull-Rom cubic Hermite interpolation so the
/// aligned reference precedes the acoustic echo in `voice` by `+15 ms` (`720` samples).
fn resample_aligned_reference(
    sys_l: &[f32],
    sys_r: &[f32],
    out_len: usize,
    model: &AlignmentModel,
) -> (Vec<f32>, Vec<f32>) {
    let mut out_l = vec![0.0_f32; out_len];
    let mut out_r = vec![0.0_f32; out_len];
    let inv_sr = 1.0 / (AEC_SAMPLE_RATE_HZ as f64);
    let ms_to_samples = (AEC_SAMPLE_RATE_HZ as f64) / 1000.0;

    for m in 0..out_len {
        let capture_sample = m as f64 + TARGET_CAUSAL_DELAY_SAMPLES_48K;
        let t_sec = capture_sample * inv_sr;
        let delay_samples = model.delay_ms_at(t_sec) * ms_to_samples;
        let src_pos = capture_sample - delay_samples;
        out_l[m] = sanitize_sample(sample_cubic_hermite(sys_l, src_pos));
        out_r[m] = sanitize_sample(sample_cubic_hermite(sys_r, src_pos));
    }

    (out_l, out_r)
}

#[inline]
fn sample_cubic_hermite(buf: &[f32], pos: f64) -> f32 {
    if !pos.is_finite() || pos < 0.0 || pos >= buf.len() as f64 {
        return 0.0;
    }
    let i = pos.floor() as isize;
    let t = (pos - i as f64) as f32;
    let get = |idx: isize| -> f32 {
        if idx < 0 || idx as usize >= buf.len() {
            0.0
        } else {
            buf[idx as usize]
        }
    };
    let y0 = get(i - 1);
    let y1 = get(i);
    let y2 = get(i + 1);
    let y3 = get(i + 2);
    let c0 = y1;
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + c0
}

// ---------------------------------------------------------------------------
// Portable WAV Decoder / Resampler / Atomic Writer
// ---------------------------------------------------------------------------

struct DecodedWav {
    sample_rate: u32,
    channels: Vec<Vec<f32>>,
}

fn decode_wav_f32(path: &Path) -> Result<DecodedWav> {
    let bytes = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        bail!("invalid RIFF/WAVE header in {}", path.display());
    }

    let mut pos = 12usize;
    let mut audio_format: Option<u16> = None;
    let mut num_channels: u16 = 0;
    let mut sample_rate: u32 = 0;
    let mut bits_per_sample: u16 = 0;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;

        if id == b"fmt " {
            if pos + 16 > bytes.len() {
                bail!("truncated fmt chunk in {}", path.display());
            }
            let mut fmt = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
            num_channels = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]);
            sample_rate = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap());
            bits_per_sample = u16::from_le_bytes([bytes[pos + 14], bytes[pos + 15]]);
            // WAVE_FORMAT_EXTENSIBLE (0xFFFE): subformat GUID first 2 bytes hold actual tag (1 or 3).
            if fmt == 0xFFFE && size >= 40 && pos + 26 <= bytes.len() {
                fmt = u16::from_le_bytes([bytes[pos + 24], bytes[pos + 25]]);
            }
            audio_format = Some(fmt);
        } else if id == b"data" {
            // Crashed takes leave `data` chunk size at `u32::MAX` (or 0): read to EOF.
            let available = bytes.len().saturating_sub(pos);
            let actual_len = if size == 0 || size == u32::MAX as usize || size > available {
                available
            } else {
                size
            };
            data_slice = Some(&bytes[pos..pos + actual_len]);
        }

        // RIFF chunks are word-aligned (even byte size).
        if size == u32::MAX as usize {
            break;
        }
        let step = size.saturating_add(size & 1);
        pos = pos.saturating_add(step);
    }

    let fmt = audio_format.context("missing WAV fmt chunk")?;
    if num_channels == 0 || sample_rate == 0 {
        bail!("invalid WAV format (channels={num_channels}, rate={sample_rate})");
    }
    let data = data_slice.unwrap_or(&[]);
    let bytes_per_sample = (bits_per_sample / 8) as usize;
    let frame_bytes = bytes_per_sample * (num_channels as usize);
    if frame_bytes == 0 {
        bail!("invalid WAV bits_per_sample={bits_per_sample}");
    }
    let frames = data.len() / frame_bytes;
    let ch_count = num_channels as usize;
    let mut channels = vec![Vec::with_capacity(frames); ch_count];

    match (fmt, bits_per_sample) {
        (1, 16) => {
            for f in 0..frames {
                let base = f * frame_bytes;
                for (c, plane) in channels.iter_mut().enumerate() {
                    let off = base + c * 2;
                    let s = i16::from_le_bytes([data[off], data[off + 1]]);
                    plane.push(s as f32 / 32_768.0);
                }
            }
        }
        (1, 24) => {
            for f in 0..frames {
                let base = f * frame_bytes;
                for (c, plane) in channels.iter_mut().enumerate() {
                    let off = base + c * 3;
                    let raw = (data[off] as i32)
                        | ((data[off + 1] as i32) << 8)
                        | ((data[off + 2] as i32) << 16);
                    let signed = if (raw & 0x80_0000) != 0 {
                        raw | !0xFF_FFFF
                    } else {
                        raw
                    };
                    plane.push(signed as f32 / 8_388_608.0);
                }
            }
        }
        (1, 32) => {
            for f in 0..frames {
                let base = f * frame_bytes;
                for (c, plane) in channels.iter_mut().enumerate() {
                    let off = base + c * 4;
                    let s = i32::from_le_bytes(data[off..off + 4].try_into().unwrap());
                    plane.push((s as f64 / 2_147_483_648.0) as f32);
                }
            }
        }
        (3, 32) => {
            for f in 0..frames {
                let base = f * frame_bytes;
                for (c, plane) in channels.iter_mut().enumerate() {
                    let off = base + c * 4;
                    let s = f32::from_le_bytes(data[off..off + 4].try_into().unwrap());
                    plane.push(sanitize_sample(s));
                }
            }
        }
        _ => bail!("unsupported WAV format tag={fmt} bits={bits_per_sample}"),
    }

    Ok(DecodedWav {
        sample_rate,
        channels,
    })
}

fn downmix_to_mono(channels: &[Vec<f32>]) -> Vec<f32> {
    if channels.is_empty() {
        return Vec::new();
    }
    if channels.len() == 1 {
        return channels[0].clone();
    }
    let len = channels[0].len();
    let inv = 1.0 / (channels.len() as f32);
    let mut out = vec![0.0_f32; len];
    for (i, slot) in out.iter_mut().enumerate() {
        let mut s = 0.0_f32;
        for ch in channels {
            s += *ch.get(i).unwrap_or(&0.0);
        }
        *slot = s * inv;
    }
    out
}

fn resample_mono_to_48k(samples: &[f32], src_rate: u32) -> Vec<f32> {
    if samples.is_empty() || src_rate == AEC_SAMPLE_RATE_HZ {
        return samples.to_vec();
    }
    let ratio = (src_rate as f64) / (AEC_SAMPLE_RATE_HZ as f64);
    let out_len = ((samples.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        out.push(sanitize_sample(sample_cubic_hermite(
            samples,
            (i as f64) * ratio,
        )));
    }
    out
}

fn normalize_stereo_to_48k(channels: &[Vec<f32>], src_rate: u32) -> [Vec<f32>; 2] {
    if channels.is_empty() {
        return [Vec::new(), Vec::new()];
    }
    if channels.len() == 1 {
        let mono = resample_mono_to_48k(&channels[0], src_rate);
        return [mono.clone(), mono];
    }
    let l = resample_mono_to_48k(&channels[0], src_rate);
    let r = resample_mono_to_48k(&channels[1], src_rate);
    [l, r]
}

/// Write a 48 kHz mono PCM16 WAV atomically via a `.partial` sibling + rename.
pub fn write_mono_wav_atomic(
    out_path: &Path,
    sample_rate: u32,
    samples: &[f32],
    stamp: Option<AecWavStamp>,
) -> Result<()> {
    let parent = out_path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let file_name = out_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("voice-aec.wav");
    let seq = ATOMIC_SEQ.fetch_add(1, Ordering::Relaxed);
    let partial_path = parent.join(format!(
        ".{file_name}.{}.{seq}.partial",
        std::process::id()
    ));

    let write_res = (|| -> Result<()> {
        let file = File::create(&partial_path)?;
        let mut w = BufWriter::new(file);
        let data_bytes = (samples.len() * 2) as u32;
        let extra_bytes = if stamp.is_some() {
            (8 + OSAE_PAYLOAD_LEN) as u32
        } else {
            0
        };
        let riff_size = 36u32
            .saturating_add(data_bytes)
            .saturating_add(extra_bytes);

        w.write_all(b"RIFF")?;
        w.write_all(&riff_size.to_le_bytes())?;
        w.write_all(b"WAVEfmt ")?;
        w.write_all(&16u32.to_le_bytes())?;
        w.write_all(&1u16.to_le_bytes())?; // PCM
        w.write_all(&1u16.to_le_bytes())?; // Mono
        w.write_all(&sample_rate.to_le_bytes())?;
        w.write_all(&(sample_rate * 2).to_le_bytes())?;
        w.write_all(&2u16.to_le_bytes())?; // blockAlign
        w.write_all(&16u16.to_le_bytes())?; // bitsPerSample
        w.write_all(b"data")?;
        w.write_all(&data_bytes.to_le_bytes())?;

        for &s in samples {
            let clamped = sanitize_sample(s).clamp(-1.0, 1.0);
            let q = (clamped * 32_767.0).round().clamp(-32_768.0, 32_767.0) as i16;
            w.write_all(&q.to_le_bytes())?;
        }
        if let Some(st) = stamp {
            w.write_all(OSAE_CHUNK_ID)?;
            w.write_all(&(OSAE_PAYLOAD_LEN as u32).to_le_bytes())?;
            w.write_all(&st.encode())?;
        }
        w.flush()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&partial_path);
        return Err(err);
    }

    // Atomic replace (Windows `rename` may return AlreadyExists if target exists).
    if let Err(first_err) = fs::rename(&partial_path, out_path) {
        if out_path.exists() {
            let _ = fs::remove_file(out_path);
            if let Err(second_err) = fs::rename(&partial_path, out_path) {
                let _ = fs::remove_file(&partial_path);
                return Err(second_err.into());
            }
        } else {
            let _ = fs::remove_file(&partial_path);
            return Err(first_err.into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic xorshift64 PRNG for reproducible synthetic signals and room impulse responses.
    struct Rng(u64);
    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed.max(1))
        }
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn uniform(&mut self) -> f32 {
            ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32) * 2.0 - 1.0
        }
    }

    /// Generate realistic speech-like broadband signal (voiced glottal bursts + formant filtering +
    /// syllable envelope + fricative consonants).
    fn synth_speech_like(len: usize, seed: u64, base_f0: f32) -> Vec<f32> {
        let mut rng = Rng::new(seed);
        let sr = AEC_SAMPLE_RATE_HZ as f32;
        let mut out = vec![0.0_f32; len];
        let mut lp1 = 0.0_f32;
        let mut lp2 = 0.0_f32;
        let mut phase = 0.0_f32;
        for (i, slot) in out.iter_mut().enumerate() {
            let t = i as f32 / sr;
            // Prosodic pitch contour + syllable amplitude modulation (3-5 Hz)
            let f0 = base_f0 * (1.0 + 0.12 * (2.0 * std::f32::consts::PI * 1.3 * t).sin());
            phase = (phase + f0 / sr) % 1.0;
            let glottal = (2.0 * phase - 1.0) * 0.35
                + (2.0 * std::f32::consts::PI * phase).sin() * 0.30
                + (4.0 * std::f32::consts::PI * phase).sin() * 0.20;
            let noise = rng.uniform() * 0.45;
            let syll = (0.5 + 0.5 * (2.0 * std::f32::consts::PI * 3.7 * t + 0.4).sin()).powf(1.4);
            let raw = (glottal + noise) * syll;
            // Simple vocal tract low-pass coloration (~3.5 kHz)
            lp1 += 0.32 * (raw - lp1);
            lp2 += 0.25 * (lp1 - lp2);
            *slot = (lp2 * 0.65).clamp(-0.9, 0.9);
        }
        out
    }

    /// Generate broadband stereo music-like signal (rich chord progression + percussion + stereo spread).
    fn synth_music_stereo(len: usize, seed: u64) -> [Vec<f32>; 2] {
        let mut rng = Rng::new(seed);
        let sr = AEC_SAMPLE_RATE_HZ as f32;
        let mut l = vec![0.0_f32; len];
        let mut r = vec![0.0_f32; len];
        let mut lp_l = 0.0_f32;
        let mut lp_r = 0.0_f32;
        for i in 0..len {
            let t = i as f32 / sr;
            let chord_idx = ((t / 1.5) as usize) % 4;
            let freqs: [f32; 4] = match chord_idx {
                0 => [130.81, 261.63, 329.63, 392.00],
                1 => [146.83, 293.66, 349.23, 440.00],
                2 => [164.81, 329.63, 392.00, 493.88],
                _ => [110.00, 220.00, 261.63, 329.63],
            };
            let mut tone_l = 0.0_f32;
            let mut tone_r = 0.0_f32;
            for (k, &f) in freqs.iter().enumerate() {
                let w = 2.0 * std::f32::consts::PI * f * t;
                let s = (w.sin() + 0.35 * (2.0 * w).sin() + 0.15 * (3.0 * w).sin()) * 0.12;
                let pan = (k as f32) / 3.0;
                tone_l += s * (1.0 - 0.5 * pan);
                tone_r += s * (0.5 + 0.5 * pan);
            }
            // Rhythmic percussive broadband transient every 0.25 s
            let beat_phase = (t * 4.0) % 1.0;
            let perc_env = (-beat_phase * 28.0).exp();
            let nl = rng.uniform() * (0.12 + 0.45 * perc_env);
            let nr = rng.uniform() * (0.12 + 0.45 * perc_env);
            lp_l += 0.45 * (tone_l + nl - lp_l);
            lp_r += 0.45 * (tone_r + nr - lp_r);
            l[i] = (lp_l * 0.65).clamp(-0.9, 0.9);
            r[i] = (lp_r * 0.65).clamp(-0.9, 0.9);
        }
        [l, r]
    }

    /// Realistic sparse exponential-decay room impulse response (~60 ms tail).
    fn synth_rir(seed: u64) -> Vec<f32> {
        let mut rng = Rng::new(seed);
        let len = (AEC_SAMPLE_RATE_HZ as usize * 60) / 1000; // 2880 samples (60 ms)
        let mut h = vec![0.0_f32; len];
        h[0] = 0.42; // Direct path
        h[140] = -0.18; // Early desk reflection (~2.9 ms)
        h[390] = 0.11; // Wall reflection (~8.1 ms)
        h[820] = -0.06; // Back wall (~17.1 ms)
        // Sparse late reverberation tail (~56 taps spanning 1.5..60 ms) for fast deterministic tests.
        for k in (72..len).step_by(50) {
            let decay = (-(k as f32) / 700.0).exp();
            h[k] += rng.uniform() * 0.045 * decay;
        }
        h
    }

    /// Convolve stereo reference through room impulse responses into a mono echo signal with
    /// arbitrary time-varying delay function `delay_samples(n)` (supports negative delays,
    /// clock drift, and step jumps).
    fn synthesize_echo(
        sys_l: &[f32],
        sys_r: &[f32],
        rir_l: &[f32],
        rir_r: &[f32],
        out_len: usize,
        delay_samples_at: impl Fn(usize) -> f64,
    ) -> Vec<f32> {
        // Pre-convolve stereo reference with RIRs (fast sparse/short conv), then apply exact
        // fractional delay/drift/jump trajectory using cubic Hermite interpolation!
        let conv = |sig: &[f32], h: &[f32]| -> Vec<f32> {
            // Keep taps with |h[k]| > 1e-4 for fast deterministic test execution.
            let taps: Vec<(usize, f32)> = h
                .iter()
                .enumerate()
                .filter(|(_, &v)| v.abs() > 1e-4)
                .map(|(k, &v)| (k, v))
                .collect();
            let mut y = vec![0.0_f32; sig.len()];
            for (k, coeff) in taps {
                for n in k..sig.len() {
                    y[n] += coeff * sig[n - k];
                }
            }
            y
        };
        let room_l = conv(sys_l, rir_l);
        let room_r = conv(sys_r, rir_r);
        let mut echo = vec![0.0_f32; out_len];
        for (n, slot) in echo.iter_mut().enumerate() {
            let src = n as f64 - delay_samples_at(n);
            *slot = 0.5 * (sample_cubic_hermite(&room_l, src) + sample_cubic_hermite(&room_r, src));
        }
        echo
    }

    fn rms_db_ratio(before: &[f32], after: &[f32], skip_samples: usize) -> f64 {
        let mut eb = 0.0_f64;
        let mut ea = 0.0_f64;
        for i in skip_samples..before.len().min(after.len()) {
            eb += (before[i] as f64).powi(2);
            ea += (after[i] as f64).powi(2);
        }
        10.0 * (eb.max(1e-15) / ea.max(1e-15)).log10()
    }

    fn write_test_wav(path: &Path, sample_rate: u32, channels: &[Vec<f32>]) {
        let ch = channels.len() as u16;
        let frames = channels[0].len();
        let data_bytes = (frames * channels.len() * 2) as u32;
        let mut buf = Vec::with_capacity(44 + data_bytes as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&ch.to_le_bytes());
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&(sample_rate * u32::from(ch) * 2).to_le_bytes());
        buf.extend_from_slice(&(ch * 2).to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes.to_le_bytes());
        for f in 0..frames {
            for ch_samples in channels {
                let q = (ch_samples[f].clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                buf.extend_from_slice(&q.to_le_bytes());
            }
        }
        fs::write(path, buf).unwrap();
    }

    #[test]
    fn speech_echo_achieves_at_least_25db_erle() {
        let len = AEC_SAMPLE_RATE_HZ as usize * 8; // 8 s
        let far_l = synth_speech_like(len, 101, 135.0);
        let far_r = synth_speech_like(len, 101, 135.0);
        let rir_l = synth_rir(11);
        let rir_r = synth_rir(12);
        let delay_ms = 42.0_f64;
        let delay_samples = delay_ms * AEC_SAMPLE_RATE_HZ as f64 / 1000.0;
        let mic = synthesize_echo(&far_l, &far_r, &rir_l, &rir_r, len, |_| delay_samples);

        let (cleaned, report) =
            process_echo_cancellation_pcm(&mic, &[far_l, far_r], || false).unwrap();
        let erle = rms_db_ratio(&mic, &cleaned, AEC_SAMPLE_RATE_HZ as usize);
        eprintln!(
            "[test speech_echo] delay={:.2}ms drift={:.1}ppm report_erle={:.2}dB measured_erle={:.2}dB wall={}ms",
            report.estimated_delay_ms, report.clock_drift_ppm, report.erle_db, erle, report.wall_ms
        );
        assert!(!report.bypassed);
        assert!(
            (report.estimated_delay_ms - delay_ms).abs() < 2.5,
            "expected delay ~{delay_ms} ms, got {:.2} ms",
            report.estimated_delay_ms
        );
        assert!(
            erle >= 25.0,
            "speech ERLE must be >= 25 dB, measured {erle:.2} dB (report {:.2} dB)",
            report.erle_db
        );
    }

    #[test]
    fn music_echo_achieves_at_least_18db_erle() {
        let len = AEC_SAMPLE_RATE_HZ as usize * 8; // 8 s
        let [far_l, far_r] = synth_music_stereo(len, 202);
        let rir_l = synth_rir(21);
        let rir_r = synth_rir(22);
        let delay_ms = 65.0_f64;
        let delay_samples = delay_ms * AEC_SAMPLE_RATE_HZ as f64 / 1000.0;
        let mic = synthesize_echo(&far_l, &far_r, &rir_l, &rir_r, len, |_| delay_samples);

        let (cleaned, report) =
            process_echo_cancellation_pcm(&mic, &[far_l, far_r], || false).unwrap();
        let erle = rms_db_ratio(&mic, &cleaned, AEC_SAMPLE_RATE_HZ as usize);
        eprintln!(
            "[test music_echo] delay={:.2}ms drift={:.1}ppm report_erle={:.2}dB measured_erle={:.2}dB wall={}ms",
            report.estimated_delay_ms, report.clock_drift_ppm, report.erle_db, erle, report.wall_ms
        );
        assert!(!report.bypassed);
        assert!(
            (report.estimated_delay_ms - delay_ms).abs() < 2.5,
            "expected delay ~{delay_ms} ms, got {:.2} ms",
            report.estimated_delay_ms
        );
        assert!(
            erle >= 18.0,
            "music ERLE must be >= 18 dB, measured {erle:.2} dB (report {:.2} dB)",
            report.erle_db
        );
    }

    #[test]
    fn negative_delay_minus_35ms_aligns_and_cancels_cleanly() {
        let len = AEC_SAMPLE_RATE_HZ as usize * 8;
        let far = synth_speech_like(len, 303, 150.0);
        let rir = synth_rir(31);
        let delay_ms = -35.0_f64;
        let delay_samples = delay_ms * AEC_SAMPLE_RATE_HZ as f64 / 1000.0;
        let mic = synthesize_echo(&far, &far, &rir, &rir, len, |_| delay_samples);

        let (cleaned, report) =
            process_echo_cancellation_pcm(&mic, &[far.clone(), far], || false).unwrap();
        let erle = rms_db_ratio(&mic, &cleaned, AEC_SAMPLE_RATE_HZ as usize);
        eprintln!(
            "[test negative_delay] delay={:.2}ms report_erle={:.2}dB measured_erle={:.2}dB",
            report.estimated_delay_ms, report.erle_db, erle
        );
        assert!(
            (report.estimated_delay_ms - delay_ms).abs() < 2.5,
            "expected negative delay ~-35 ms, got {:.2} ms",
            report.estimated_delay_ms
        );
        assert!(
            erle >= 25.0,
            "negative-delay ERLE must be >= 25 dB, measured {erle:.2} dB"
        );
    }

    #[test]
    fn clock_drift_250ppm_over_60s_tracked_and_cancelled() {
        let len = AEC_SAMPLE_RATE_HZ as usize * 60; // 60 s
        let far = synth_speech_like(len + 48_000, 404, 140.0);
        let rir = synth_rir(41);
        let base_delay_samples = 20.0 * AEC_SAMPLE_RATE_HZ as f64 / 1000.0;
        let drift_ppm = 250.0_f64;
        let mic = synthesize_echo(&far, &far, &rir, &rir, len, |n| {
            base_delay_samples + (n as f64) * (drift_ppm * 1e-6)
        });

        let (cleaned, report) = process_echo_cancellation_pcm(
            &mic,
            &[far[..len].to_vec(), far[..len].to_vec()],
            || false,
        )
        .unwrap();
        // Verify ERLE specifically in the final 10 seconds (after 15 ms of accumulated drift!)
        let tail_start = AEC_SAMPLE_RATE_HZ as usize * 50;
        let tail_erle = rms_db_ratio(&mic, &cleaned, tail_start);
        let full_erle = rms_db_ratio(&mic, &cleaned, AEC_SAMPLE_RATE_HZ as usize * 2);
        eprintln!(
            "[test drift_250ppm_60s] delay={:.2}ms drift={:.1}ppm full_erle={:.2}dB tail_erle={:.2}dB wall={}ms",
            report.estimated_delay_ms, report.clock_drift_ppm, full_erle, tail_erle, report.wall_ms
        );
        assert!(
            (report.clock_drift_ppm - drift_ppm).abs() < 20.0,
            "expected drift ~+250 ppm, got {:.1} ppm",
            report.clock_drift_ppm
        );
        assert!(
            tail_erle >= 22.0 && full_erle >= 24.0,
            "60s +250ppm drift ERLE degraded: full={full_erle:.2} dB tail={tail_erle:.2} dB"
        );
    }

    #[test]
    fn mid_take_25ms_reanchor_jump_detected_and_cancelled() {
        let len = AEC_SAMPLE_RATE_HZ as usize * 12; // 12 s, jump at 6 s
        let jump_sample = AEC_SAMPLE_RATE_HZ as usize * 6;
        let far = synth_speech_like(len, 505, 160.0);
        let rir = synth_rir(51);
        let d1 = 30.0 * AEC_SAMPLE_RATE_HZ as f64 / 1000.0;
        let d2 = 55.0 * AEC_SAMPLE_RATE_HZ as f64 / 1000.0; // +25 ms jump
        let mic = synthesize_echo(&far, &far, &rir, &rir, len, |n| {
            if n < jump_sample { d1 } else { d2 }
        });

        let (cleaned, report) =
            process_echo_cancellation_pcm(&mic, &[far.clone(), far], || false).unwrap();
        let pre_erle = rms_db_ratio(
            &mic[..jump_sample - 4800],
            &cleaned[..jump_sample - 4800],
            AEC_SAMPLE_RATE_HZ as usize,
        );
        let post_start = jump_sample + AEC_SAMPLE_RATE_HZ as usize;
        let post_erle = rms_db_ratio(&mic, &cleaned, post_start);
        eprintln!(
            "[test jump_25ms] delay={:.2}ms pre_erle={:.2}dB post_erle={:.2}dB",
            report.estimated_delay_ms, pre_erle, post_erle
        );
        assert!(
            pre_erle >= 22.0 && post_erle >= 22.0,
            "mid-take +25ms jump failed: pre_erle={pre_erle:.2} dB post_erle={post_erle:.2} dB"
        );
    }

    #[test]
    fn silent_and_denormal_inputs_fast_bypass_and_finite() {
        let len = AEC_SAMPLE_RATE_HZ as usize * 10; // 10 s
        let mut voice = vec![1e-38_f32; len]; // subnormals
        voice[100] = f32::NAN;
        voice[101] = f32::INFINITY;
        voice[102] = f32::NEG_INFINITY;
        voice[200] = 0.25;
        let sys_l = vec![1e-30_f32; len]; // far below -65 dBFS
        let sys_r = vec![-1e-30_f32; len];

        let started = Instant::now();
        let (cleaned, report) =
            process_echo_cancellation_pcm(&voice, &[sys_l, sys_r], || false).unwrap();
        let elapsed_ms = started.elapsed().as_millis();
        eprintln!("[test silent_denormal] elapsed={}ms bypassed={}", elapsed_ms, report.bypassed);

        assert!(report.bypassed, "silent system reference must bypass AEC3");
        assert!(
            elapsed_ms < 100,
            "10s silent bypass must take < 100 ms, took {elapsed_ms} ms"
        );
        assert_eq!(cleaned.len(), len);
        assert!(
            cleaned.iter().all(|s| s.is_finite()),
            "output must contain 0 NaN/Inf samples"
        );
        assert_eq!(cleaned[100], 0.0);
        assert_eq!(cleaned[101], 0.0);
        assert!((cleaned[200] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn legacy_16khz_wav_files_and_atomic_stamp_roundtrip() {
        let dir = std::env::temp_dir().join(format!("openscreen-aec-16k-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let voice_path = dir.join("take-voice.wav");
        let system_path = dir.join("take-system.wav");
        let out_path = dir.join("take-voice-aec.wav");

        // Build legacy 16 kHz mono WAV stems (6 s) with +30 ms echo.
        let len_16k = 16_000 * 6;
        let far_48k = synth_speech_like(len_16k * 3, 707, 130.0);
        let far_16k = decimate_3x(&far_48k);
        let delay_16k = 480usize; // +30 ms @ 16 kHz
        let mut mic_16k = vec![0.0_f32; len_16k];
        for n in delay_16k..len_16k {
            mic_16k[n] = 0.4 * far_16k[n - delay_16k];
        }
        write_test_wav(&voice_path, 16_000, &[mic_16k]);
        write_test_wav(&system_path, 16_000, &[far_16k]);

        let report = process_echo_cancellation(&voice_path, &system_path, &out_path).unwrap();
        assert!(!report.bypassed);
        assert!(
            report.erle_db >= 20.0,
            "legacy 16 kHz WAV ERLE expected >= 20 dB, got {:.2} dB",
            report.erle_db
        );
        let decoded = decode_wav_f32(&out_path).unwrap();
        assert_eq!(decoded.sample_rate, 48_000);
        assert_eq!(decoded.channels.len(), 1);
        let expected_stamp = AecWavStamp::from_files(&voice_path, &system_path).unwrap();
        assert_eq!(read_aec_wav_stamp(&out_path), Some(expected_stamp));

        let _ = fs::remove_dir_all(&dir);
    }
}
