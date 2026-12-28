//! Pure-Rust audio loudness, true-peak, RMS, silence analysis, and document audio
//! mix/export helpers matching v2.5 `electron/mcp/audio-report.ts` and `media-tools.ts`.
//!
//! - ITU-R BS.1770-4 / EBU R128 K-weighting biquads at arbitrary sample rates
//! - 400 ms gated loudness blocks (100 ms hops), -70 LUFS absolute & -10 LU relative gates
//! - 4x oversampled windowed-sinc true peak (dBTP), plus overall RMS (dBFS)
//! - Silence span detection (`SILENCE_FLOOR = -60 dBFS`, `SILENCE_MIN_SEC = 0.5 s`)
//! - Streaming O(1)-memory WAV reader supporting 8/16/24/32-bit PCM & 32/64-bit float
//! - Document mix WAV renderer & multi-format exporter (`.wav`, `.mp3`, `.m4a`/`.aac`, `.flac`, `.ogg`)

use std::collections::HashMap;
use std::f64::consts::PI;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use anyhow::{bail, Context, Result};
use openscreen_core::audio_live::{
    doc_speed_spans, duck_music, next_playback_boundary_dt_sec, raw_timeline_duration_sec,
    resolve_audio_mix, AudioSourceKind,
};
use openscreen_core::document::AxcutDocument;
use openscreen_core::timeline::{
    kept_raw_spans, project_playback_sec_to_raw_timeline, project_raw_timeline_sec_to_playback,
    total_programme_duration_sec, Interval,
};
use serde::{Deserialize, Serialize};

use crate::settings_store;

/// Under -60 dBFS nothing is heard: an encoder's dither, not a sound someone placed.
pub const SILENCE_FLOOR_DBFS: f64 = -60.0;
/// Linear amplitude corresponding to `-60 dBFS`.
pub const SILENCE_FLOOR: f64 = 1e-3;
/// Shorter than this is a breath between two words, not dead air.
pub const SILENCE_MIN_SEC: f64 = 0.5;

const ABSOLUTE_GATE_LUFS: f64 = -70.0;
const RELATIVE_GATE_LU: f64 = -10.0;
/// Gating blocks last 400 ms and overlap by 75%: four hops of 100 ms.
const HOPS_PER_BLOCK: usize = 4;

/// Samples each side of an oversampled point: BS.1770's own interpolator spans as many.
const TAPS_PER_PHASE: usize = 12;
const OVERSAMPLING: usize = 4;

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xfffe;

/// Header inspection window for [`read_wav_layout`] (matches `audio-report.ts`).
const HEADER_BYTES: usize = 64 * 1024;
/// Streaming read chunk size in frames (O(1) memory regardless of file length).
const CHUNK_FRAMES: usize = 16_384;
/// Output sample rate used when rendering a project mix WAV.
pub const MIX_OUTPUT_SAMPLE_RATE: u32 = 48_000;
const MIX_OUTPUT_CHANNELS: usize = 2;
/// Maximum audio window (in seconds) decoded in a single `decode_clip_audio` /
/// FFmpeg / WAV chunk call: 20 s @ 48 kHz stereo f32 = 7.68 MB per planar buffer
/// (keeping peak RAM strictly < 25 MB even for multi-hour recordings).
pub const MAX_DECODE_WINDOW_SEC: f64 = 20.0;
/// Streaming mix output chunk size in frames (1 s @ 48 kHz stereo f32 = 384 KB).
const MIX_STREAM_CHUNK_FRAMES: usize = 48_000;
/// Maximum active per-asset decoded windows retained simultaneously in the mixer cache.
const MAX_CACHED_ASSET_WINDOWS: usize = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SilenceSpan {
    pub start_sec: f64,
    pub end_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioReport {
    pub duration_sec: f64,
    pub sample_rate: u32,
    pub channels: u16,
    /// LUFS per ITU-R BS.1770-4 with EBU R128 gates; `None` when nothing clears them.
    pub integrated_lufs: Option<f64>,
    /// dBTP, highest peak of the signal oversampled 4x; `None` for digital silence.
    pub true_peak_dbtp: Option<f64>,
    /// Overall root-mean-square level in dBFS across all channels; `None` for digital silence.
    pub rms_dbfs: Option<f64>,
    /// Every stretch of at least `SILENCE_MIN_SEC` that stays under `SILENCE_FLOOR`.
    pub silences: Vec<SilenceSpan>,
}

/// Where a WAV's samples live and how they are encoded, parsed from its RIFF header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavLayout {
    pub sample_rate: u32,
    pub channels: u16,
    pub bytes_per_sample: usize,
    pub is_float: bool,
    pub data_start: u64,
    pub data_bytes: u64,
}

#[derive(Debug, Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

/// The K-weighting of ITU-R BS.1770-4 at any sample rate: a high shelf for the head,
/// then a high-pass filter. Derived from the standard's analogue prototypes (as libebur128
/// does); at 48 kHz these match the standard's published coefficients.
fn k_weighting(sample_rate: u32) -> [Biquad; 2] {
    let sr = sample_rate as f64;
    let shelf_k = (PI * 1681.974450955533 / sr).tan();
    let shelf_q = 0.7071752369554196;
    let vh = 10_f64.powf(3.999843853973347 / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let shelf_norm = 1.0 + shelf_k / shelf_q + shelf_k * shelf_k;

    let pass_k = (PI * 38.13547087602444 / sr).tan();
    let pass_q = 0.5003270373238773;
    let pass_norm = 1.0 + pass_k / pass_q + pass_k * pass_k;

    [
        Biquad {
            b0: (vh + (vb * shelf_k) / shelf_q + shelf_k * shelf_k) / shelf_norm,
            b1: (2.0 * (shelf_k * shelf_k - vh)) / shelf_norm,
            b2: (vh - (vb * shelf_k) / shelf_q + shelf_k * shelf_k) / shelf_norm,
            a1: (2.0 * (shelf_k * shelf_k - 1.0)) / shelf_norm,
            a2: (1.0 - shelf_k / shelf_q + shelf_k * shelf_k) / shelf_norm,
        },
        Biquad {
            b0: 1.0,
            b1: -2.0,
            b2: 1.0,
            a1: (2.0 * (pass_k * pass_k - 1.0)) / pass_norm,
            a2: (1.0 - pass_k / pass_q + pass_k * pass_k) / pass_norm,
        },
    ]
}

/// 4x windowed-sinc interpolator (12 taps per phase), normalized so each row sums to 1.
fn interpolator() -> &'static [[f64; TAPS_PER_PHASE]; OVERSAMPLING] {
    static TAPS: OnceLock<[[f64; TAPS_PER_PHASE]; OVERSAMPLING]> = OnceLock::new();
    TAPS.get_or_init(|| {
        let length = (TAPS_PER_PHASE * OVERSAMPLING) as f64;
        let centre = (length - 1.0) / 2.0;
        let mut table = [[0.0_f64; TAPS_PER_PHASE]; OVERSAMPLING];
        for (phase, row) in table.iter_mut().enumerate() {
            let mut sum = 0.0;
            for (k, slot) in row.iter_mut().enumerate() {
                let n = (k * OVERSAMPLING + phase) as f64;
                let x = (PI * (n - centre)) / (OVERSAMPLING as f64);
                let sinc = if x == 0.0 { 1.0 } else { x.sin() / x };
                let window = 0.5 - 0.5 * ((2.0 * PI * (n + 0.5)) / length).cos();
                *slot = sinc * window;
                sum += *slot;
            }
            for slot in row.iter_mut() {
                *slot /= sum;
            }
        }
        table
    })
}

/// Streaming loudness, true-peak, RMS, and silence meter pushed frame by frame.
pub struct AudioMeter {
    sample_rate: u32,
    channels: usize,
    filters: [Biquad; 2],
    /// Per channel, the two biquads' memories: [x1, x2, y1, y2] * 2.
    state: Vec<f64>,
    /// Per channel ring buffer of the last `TAPS_PER_PHASE` samples.
    history: Vec<f64>,
    history_at: usize,
    hop_frames: usize,
    hop_energy: f64,
    hop_filled: usize,
    /// Mean square of each finished 100 ms hop, channels summed.
    hops: Vec<f64>,
    peak: f64,
    sum_squares: f64,
    frames: u64,
    quiet_since: Option<u64>,
    silences: Vec<SilenceSpan>,
}

impl AudioMeter {
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        let ch = usize::from(channels.max(1));
        let sr = sample_rate.max(1);
        let hop_frames = ((sr as f64) / 10.0).round().max(1.0) as usize;
        Self {
            sample_rate: sr,
            channels: ch,
            filters: k_weighting(sr),
            state: vec![0.0; ch * 8],
            history: vec![0.0; ch * TAPS_PER_PHASE],
            history_at: 0,
            hop_frames,
            hop_energy: 0.0,
            hop_filled: 0,
            hops: Vec::new(),
            peak: 0.0,
            sum_squares: 0.0,
            frames: 0,
            quiet_since: Some(0),
            silences: Vec::new(),
        }
    }

    /// Push one multi-channel frame where `frame[c]` is channel `c` normalized in `-1.0..=1.0`.
    pub fn push(&mut self, frame: &[f64]) {
        let mut loudest = 0.0_f64;
        for c in 0..self.channels {
            let x = frame.get(c).copied().unwrap_or(0.0);
            let x = if x.is_finite() { x } else { 0.0 };
            let mag = x.abs();
            if mag > loudest {
                loudest = mag;
            }
            self.sum_squares += x * x;
            let w = self.weighted(c, x);
            self.hop_energy += w * w;
            self.history[c * TAPS_PER_PHASE + self.history_at] = x;
        }
        self.history_at = (self.history_at + 1) % TAPS_PER_PHASE;
        if loudest > self.peak {
            self.peak = loudest;
        }
        self.measure_between_samples();

        if loudest < SILENCE_FLOOR {
            self.quiet_since.get_or_insert(self.frames);
        } else {
            self.end_silence(self.frames);
        }
        self.frames += 1;
        self.hop_filled += 1;
        if self.hop_filled == self.hop_frames {
            self.hops.push(self.hop_energy / (self.hop_frames as f64));
            self.hop_energy = 0.0;
            self.hop_filled = 0;
        }
    }

    fn weighted(&mut self, channel: usize, x: f64) -> f64 {
        let mut value = x;
        for stage in 0..2 {
            let f = self.filters[stage];
            let at = channel * 8 + stage * 4;
            let x1 = self.state[at];
            let x2 = self.state[at + 1];
            let y1 = self.state[at + 2];
            let y2 = self.state[at + 3];
            let y = f.b0 * value + f.b1 * x1 + f.b2 * x2 - f.a1 * y1 - f.a2 * y2;
            self.state[at + 1] = x1;
            self.state[at] = value;
            self.state[at + 3] = y1;
            self.state[at + 2] = y;
            value = y;
        }
        value
    }

    fn measure_between_samples(&mut self) {
        let newest = self.history_at + TAPS_PER_PHASE - 1;
        let half = TAPS_PER_PHASE / 2;
        let interp = interpolator();
        for c in 0..self.channels {
            let base = c * TAPS_PER_PHASE;
            let a = self.history[base + ((newest - half + 1) % TAPS_PER_PHASE)].abs();
            let b = self.history[base + ((newest - half) % TAPS_PER_PHASE)].abs();
            let around = a.max(b);
            if around == 0.0 || around * 2.0 < self.peak {
                continue;
            }
            for taps in interp {
                let mut value = 0.0;
                for (k, &tap) in taps.iter().enumerate() {
                    value += tap * self.history[base + ((newest - k) % TAPS_PER_PHASE)];
                }
                let mag = value.abs();
                if mag > self.peak {
                    self.peak = mag;
                }
            }
        }
    }

    /// Flush the tail of the FIR history so a true peak right at EOF is still caught.
    fn flush_history(&mut self) {
        for _ in 0..(TAPS_PER_PHASE / 2) {
            for c in 0..self.channels {
                self.history[c * TAPS_PER_PHASE + self.history_at] = 0.0;
            }
            self.history_at = (self.history_at + 1) % TAPS_PER_PHASE;
            self.measure_between_samples();
        }
    }

    fn end_silence(&mut self, at_frame: u64) {
        let Some(since) = self.quiet_since.take() else {
            return;
        };
        let start_sec = (since as f64) / (self.sample_rate as f64);
        let end_sec = (at_frame as f64) / (self.sample_rate as f64);
        if end_sec - start_sec >= SILENCE_MIN_SEC {
            self.silences.push(SilenceSpan { start_sec, end_sec });
        }
    }

    fn integrated_loudness(&self) -> Option<f64> {
        if self.hops.len() < HOPS_PER_BLOCK {
            return None;
        }
        let mut blocks = Vec::with_capacity(self.hops.len() - HOPS_PER_BLOCK + 1);
        for i in 0..=(self.hops.len() - HOPS_PER_BLOCK) {
            let sum: f64 = self.hops[i..i + HOPS_PER_BLOCK].iter().sum();
            blocks.push(sum / (HOPS_PER_BLOCK as f64));
        }
        let lufs = |ms: f64| -> f64 {
            if ms > 0.0 {
                -0.691 + 10.0 * ms.log10()
            } else {
                f64::NEG_INFINITY
            }
        };
        let mean = |vals: &[f64]| -> f64 { vals.iter().sum::<f64>() / (vals.len() as f64) };

        let heard: Vec<f64> = blocks
            .into_iter()
            .filter(|&b| lufs(b) > ABSOLUTE_GATE_LUFS)
            .collect();
        if heard.is_empty() {
            return None;
        }
        let relative_gate = lufs(mean(&heard)) + RELATIVE_GATE_LU;
        let counted: Vec<f64> = heard
            .into_iter()
            .filter(|&b| lufs(b) > relative_gate)
            .collect();
        if counted.is_empty() {
            None
        } else {
            Some(lufs(mean(&counted)))
        }
    }

    pub fn finish(mut self) -> AudioReport {
        self.end_silence(self.frames);
        self.flush_history();
        let total_samples = self.frames.saturating_mul(self.channels as u64);
        let rms_dbfs = if total_samples > 0 && self.sum_squares > 0.0 {
            let ms = self.sum_squares / (total_samples as f64);
            Some(10.0 * ms.log10())
        } else {
            None
        };
        let integrated_lufs = self.integrated_loudness();
        let true_peak_dbtp = (self.peak > 0.0).then(|| 20.0 * self.peak.log10());
        AudioReport {
            duration_sec: (self.frames as f64) / (self.sample_rate as f64),
            sample_rate: self.sample_rate,
            channels: self.channels as u16,
            integrated_lufs,
            true_peak_dbtp,
            rms_dbfs,
            silences: self.silences,
        }
    }
}

/// Parse a RIFF/WAVE header buffer into a [`WavLayout`].
pub fn read_wav_layout(header: &[u8], file_bytes: u64) -> Result<WavLayout> {
    if header.len() < 12 || &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        bail!("Not a WAV file");
    }
    let mut format: Option<(u16, u32, usize, bool)> = None;
    let mut at = 12usize;
    while at + 8 <= header.len() {
        let id = &header[at..at + 4];
        let size = u32::from_le_bytes([
            header[at + 4],
            header[at + 5],
            header[at + 6],
            header[at + 7],
        ]) as u64;
        let body = at + 8;
        if id == b"fmt " && body + 16 <= header.len() {
            let mut tag = u16::from_le_bytes([header[body], header[body + 1]]);
            let channels = u16::from_le_bytes([header[body + 2], header[body + 3]]);
            let sample_rate = u32::from_le_bytes([
                header[body + 4],
                header[body + 5],
                header[body + 6],
                header[body + 7],
            ]);
            let bits = u16::from_le_bytes([header[body + 14], header[body + 15]]);
            if tag == WAVE_FORMAT_EXTENSIBLE && size >= 26 && body + 26 <= header.len() {
                tag = u16::from_le_bytes([header[body + 24], header[body + 25]]);
            }
            if tag != WAVE_FORMAT_PCM && tag != WAVE_FORMAT_FLOAT {
                bail!("Unsupported WAV encoding (format {tag})");
            }
            if !bits.is_multiple_of(8) {
                bail!("Unsupported WAV sample format");
            }
            format = Some((
                channels,
                sample_rate,
                usize::from(bits / 8),
                tag == WAVE_FORMAT_FLOAT,
            ));
        } else if id == b"data" {
            let Some((channels, sample_rate, bytes_per_sample, is_float)) = format else {
                bail!("The WAV's samples come before its format");
            };
            let supported = if is_float {
                matches!(bytes_per_sample, 4 | 8)
            } else {
                matches!(bytes_per_sample, 1..=4)
            };
            if !supported || channels < 1 || sample_rate < 1 {
                bail!("Unsupported WAV sample format");
            }
            let data_start = body as u64;
            let remaining = file_bytes.saturating_sub(data_start);
            let data_bytes = if size == 0 || size == 0xffff_ffff {
                remaining
            } else {
                size.min(remaining)
            };
            return Ok(WavLayout {
                sample_rate,
                channels,
                bytes_per_sample,
                is_float,
                data_start,
                data_bytes,
            });
        }
        let step = size.saturating_add(size % 2);
        let Some(next) = (body as u64).checked_add(step) else {
            break;
        };
        if next > header.len() as u64 {
            break;
        }
        at = next as usize;
    }
    bail!("The WAV has no samples");
}

/// Stream-seek chunk headers across a file when metadata chunks before `data` exceed 64 KB.
fn read_wav_layout_from_file(file: &mut File, file_bytes: u64) -> Result<WavLayout> {
    let header_len = (file_bytes as usize).min(HEADER_BYTES);
    let mut header = vec![0u8; header_len];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut header)?;
    if let Ok(layout) = read_wav_layout(&header, file_bytes) {
        return Ok(layout);
    }
    // Validate magic first so non-WAV / bad-encoding errors surface cleanly.
    if header.len() < 12 || &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        bail!("Not a WAV file");
    }
    // Fallback chunk walk for WAV files with > 64 KB metadata chunks before `data`.
    let mut format: Option<(u16, u32, usize, bool)> = None;
    let mut pos: u64 = 12;
    let mut chunk_head = [0u8; 8];
    while pos + 8 <= file_bytes {
        file.seek(SeekFrom::Start(pos))?;
        file.read_exact(&mut chunk_head)?;
        let id = &chunk_head[0..4];
        let size = u32::from_le_bytes([
            chunk_head[4],
            chunk_head[5],
            chunk_head[6],
            chunk_head[7],
        ]) as u64;
        let body = pos + 8;
        if id == b"fmt " && size >= 16 && body + 16 <= file_bytes {
            let read_len = (size as usize).min(40).min((file_bytes - body) as usize);
            let mut fmt_buf = vec![0u8; read_len];
            file.read_exact(&mut fmt_buf)?;
            let mut tag = u16::from_le_bytes([fmt_buf[0], fmt_buf[1]]);
            let channels = u16::from_le_bytes([fmt_buf[2], fmt_buf[3]]);
            let sample_rate =
                u32::from_le_bytes([fmt_buf[4], fmt_buf[5], fmt_buf[6], fmt_buf[7]]);
            let bits = u16::from_le_bytes([fmt_buf[14], fmt_buf[15]]);
            if tag == WAVE_FORMAT_EXTENSIBLE && fmt_buf.len() >= 26 {
                tag = u16::from_le_bytes([fmt_buf[24], fmt_buf[25]]);
            }
            if tag != WAVE_FORMAT_PCM && tag != WAVE_FORMAT_FLOAT {
                bail!("Unsupported WAV encoding (format {tag})");
            }
            if !bits.is_multiple_of(8) {
                bail!("Unsupported WAV sample format");
            }
            format = Some((
                channels,
                sample_rate,
                usize::from(bits / 8),
                tag == WAVE_FORMAT_FLOAT,
            ));
        } else if id == b"data" {
            let Some((channels, sample_rate, bytes_per_sample, is_float)) = format else {
                bail!("The WAV's samples come before its format");
            };
            let supported = if is_float {
                matches!(bytes_per_sample, 4 | 8)
            } else {
                matches!(bytes_per_sample, 1..=4)
            };
            if !supported || channels < 1 || sample_rate < 1 {
                bail!("Unsupported WAV sample format");
            }
            let remaining = file_bytes.saturating_sub(body);
            let data_bytes = if size == 0 || size == 0xffff_ffff {
                remaining
            } else {
                size.min(remaining)
            };
            return Ok(WavLayout {
                sample_rate,
                channels,
                bytes_per_sample,
                is_float,
                data_start: body,
                data_bytes,
            });
        }
        let next = body.saturating_add(size).saturating_add(size % 2);
        if next <= pos {
            break;
        }
        pos = next;
    }
    read_wav_layout(&header, file_bytes)
}

#[inline]
fn decode_sample(layout: WavLayout, bytes: &[u8]) -> f64 {
    if layout.is_float {
        if layout.bytes_per_sample == 4 {
            f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f64
        } else {
            f64::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ])
        }
    } else {
        match layout.bytes_per_sample {
            1 => (bytes[0] as f64 - 128.0) / 128.0,
            2 => i16::from_le_bytes([bytes[0], bytes[1]]) as f64 / 32_768.0,
            3 => {
                // Sign-extend 24-bit signed little-endian integer.
                let raw =
                    (bytes[0] as i32) | ((bytes[1] as i32) << 8) | ((bytes[2] as i8 as i32) << 16);
                (raw as f64) / 8_388_608.0
            }
            _ => {
                i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f64
                    / 2_147_483_648.0
            }
        }
    }
}

/// Clamp a requested `[start_sec, end_sec]` audio span against a known finite
/// `media_duration_sec` and sanitize NaN/infinite/negative/oversized bounds.
///
/// Guarantees that omitted `end_sec` and oversized `end_sec` (e.g. `86_400.0` or
/// `999_999.0`) clamp identically to the finite `media_duration_sec`.
pub fn resolve_bounded_span(
    start_sec: Option<f64>,
    end_sec: Option<f64>,
    media_duration_sec: Option<f64>,
) -> Option<(f64, f64)> {
    let start = start_sec
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
        .max(0.0);
    let known_dur = media_duration_sec.filter(|d| d.is_finite() && *d > 0.0);
    let requested_end = end_sec.filter(|v| v.is_finite()).map(|v| v.max(0.0));

    let end = match (requested_end, known_dur) {
        (Some(req), Some(dur)) => req.min(dur),
        (None, Some(dur)) => dur,
        (Some(req), None) => req,
        (None, None) => return None,
    };

    if end <= start {
        Some((start, start))
    } else {
        Some((start, end))
    }
}

/// Split a finite `[start_sec, end_sec)` span into consecutive decode windows each
/// strictly no wider than `max_window_sec`.
pub fn plan_decode_windows(
    start_sec: f64,
    end_sec: f64,
    max_window_sec: f64,
) -> Vec<(f64, f64)> {
    if !start_sec.is_finite()
        || !end_sec.is_finite()
        || !max_window_sec.is_finite()
        || max_window_sec <= 0.0
        || end_sec <= start_sec
    {
        return Vec::new();
    }
    let start = start_sec.max(0.0);
    let mut windows = Vec::new();
    let mut cur = start;
    while cur + 1e-6 < end_sec {
        let next = (cur + max_window_sec).min(end_sec);
        windows.push((cur, next));
        cur = next;
    }
    windows
}

/// Measure audio across consecutive decoded stereo chunks using a single continuous
/// [`AudioMeter`] so ITU-R BS.1770-4 LUFS, 4x oversampled true peak, RMS, and
/// silences spanning chunk boundaries match single-pass measurement identically.
pub fn measure_chunked_stereo_windows<F>(
    sample_rate: u32,
    windows: &[(f64, f64)],
    mut decode_window: F,
) -> Result<AudioReport>
where
    F: FnMut(f64, f64) -> Result<Option<(Vec<f32>, Vec<f32>)>>,
{
    let mut meter = AudioMeter::new(sample_rate, 2);
    for &(w_start, w_end) in windows {
        let Some((left, right)) = decode_window(w_start, w_end)? else {
            break;
        };
        let frames = left.len().min(right.len());
        for i in 0..frames {
            meter.push(&[left[i] as f64, right[i] as f64]);
        }
    }
    Ok(meter.finish())
}

fn validate_window_bounds(start_sec: Option<f64>, end_sec: Option<f64>) -> Result<()> {
    if let Some(s) = start_sec {
        if !s.is_finite() || s < 0.0 {
            bail!("`startSec` must be finite and >= 0 (got {s})");
        }
    }
    if let Some(e) = end_sec {
        if !e.is_finite() || e < 0.0 {
            bail!("`endSec` must be finite and >= 0 (got {e})");
        }
    }
    if let (Some(s), Some(e)) = (start_sec, end_sec) {
        if e < s {
            bail!("`endSec` ({e}) must be >= `startSec` ({s})");
        }
    }
    Ok(())
}

fn wav_layout_duration_sec(layout: WavLayout) -> f64 {
    let frame_bytes = (layout.bytes_per_sample * usize::from(layout.channels)) as u64;
    if frame_bytes == 0 || layout.sample_rate == 0 {
        return 0.0;
    }
    let total_frames = layout.data_bytes / frame_bytes;
    (total_frames as f64) / (layout.sample_rate as f64)
}

/// Stream-measure loudness, true peak, RMS, and silence spans of a WAV file in O(1) memory.
pub fn measure_wav(path: &Path) -> Result<AudioReport> {
    measure_wav_window(path, None, None)
}

/// Stream-measure a bounded `[start_sec, end_sec)` window of a WAV file in O(1) memory.
/// Omitted or oversized `end_sec` (e.g. `86_400.0` or `999_999.0`) clamps cleanly to EOF.
pub fn measure_wav_window(
    path: &Path,
    start_sec: Option<f64>,
    end_sec: Option<f64>,
) -> Result<AudioReport> {
    validate_window_bounds(start_sec, end_sec)?;
    let mut file = File::open(path)
        .with_context(|| format!("Failed to open WAV file {}", path.display()))?;
    let file_bytes = file.metadata()?.len();
    let layout = read_wav_layout_from_file(&mut file, file_bytes)?;

    let frame_bytes = layout.bytes_per_sample * usize::from(layout.channels);
    let total_frames = layout.data_bytes / (frame_bytes as u64);
    let file_dur = (total_frames as f64) / (layout.sample_rate as f64);
    let (win_start, win_end) =
        resolve_bounded_span(start_sec, end_sec, Some(file_dur)).unwrap_or((0.0, 0.0));

    let start_frame = ((win_start * (layout.sample_rate as f64)).floor().max(0.0) as u64)
        .min(total_frames);
    let end_frame = if end_sec.is_none() || win_end >= file_dur - 1e-9 {
        total_frames
    } else {
        ((win_end * (layout.sample_rate as f64)).round().max(0.0) as u64)
            .min(total_frames)
            .max(start_frame)
    };

    let mut meter = AudioMeter::new(layout.sample_rate, layout.channels);
    if end_frame > start_frame {
        let mut frame = vec![0.0_f64; usize::from(layout.channels)];
        let mut chunk = vec![0u8; CHUNK_FRAMES * frame_bytes];
        let mut remaining = (end_frame - start_frame) * (frame_bytes as u64);
        file.seek(SeekFrom::Start(
            layout.data_start + start_frame * (frame_bytes as u64),
        ))?;

        let mut carry = 0usize;
        while remaining > 0 {
            let to_read = (chunk.len() - carry).min(remaining as usize);
            let n = file.read(&mut chunk[carry..carry + to_read])?;
            if n == 0 {
                break;
            }
            remaining -= n as u64;
            let filled = carry + n;
            let whole = filled - (filled % frame_bytes);
            let mut at = 0usize;
            while at < whole {
                for (c, sample) in frame
                    .iter_mut()
                    .enumerate()
                    .take(usize::from(layout.channels))
                {
                    let off = at + c * layout.bytes_per_sample;
                    *sample = decode_sample(layout, &chunk[off..off + layout.bytes_per_sample]);
                }
                meter.push(&frame);
                at += frame_bytes;
            }
            carry = filled - whole;
            if carry > 0 {
                chunk.copy_within(whole..filled, 0);
            }
        }
    }

    let mut report = meter.finish();
    let actual_start_sec = (start_frame as f64) / (layout.sample_rate as f64);
    if actual_start_sec > 0.0 {
        for span in &mut report.silences {
            span.start_sec += actual_start_sec;
            span.end_sec += actual_start_sec;
        }
    }
    Ok(report)
}

/// Measure any local audio or video file in O(1) bounded memory (WAV directly;
/// other containers streamed via FFmpeg pipe or bounded compositor chunks).
pub fn measure_media_audio(path: &Path) -> Result<AudioReport> {
    measure_media_audio_window(path, None, None)
}

/// Measure a bounded `[start_sec, end_sec)` window of any local audio/video file.
/// Omitted or oversized `end_sec` (e.g. `86_400.0` or `999_999.0`) clamps cleanly
/// to the real finite media duration and NEVER allocates unbounded PCM buffers.
pub fn measure_media_audio_window(
    path: &Path,
    start_sec: Option<f64>,
    end_sec: Option<f64>,
) -> Result<AudioReport> {
    validate_window_bounds(start_sec, end_sec)?;
    if !path.is_file() {
        bail!("Audio/media file not found: {}", path.display());
    }
    if is_wav_file(path) {
        return measure_wav_window(path, start_sec, end_sec);
    }

    let probed_dur = crate::media_probe::probe_media_metadata(path)
        .and_then(|info| info.duration_sec)
        .filter(|d| d.is_finite() && *d > 0.0);
    let win_start = start_sec.unwrap_or(0.0).max(0.0);

    if let Some(dur) = probed_dur {
        if win_start >= dur {
            return Ok(AudioMeter::new(MIX_OUTPUT_SAMPLE_RATE, 2).finish());
        }
    }

    if resolve_ffmpeg().is_ok() {
        return measure_media_via_ffmpeg_pipe(path, win_start, end_sec, probed_dur);
    }

    #[cfg(feature = "compositor-bridge")]
    {
        measure_media_via_compositor_chunks(path, start_sec, end_sec, probed_dur)
    }

    #[cfg(not(feature = "compositor-bridge"))]
    {
        Err(anyhow::anyhow!(
            "FFmpeg binary not found on PATH or bundled app paths"
        ))
    }
}

fn measure_media_via_ffmpeg_pipe(
    path: &Path,
    start_sec: f64,
    end_sec: Option<f64>,
    probed_dur: Option<f64>,
) -> Result<AudioReport> {
    let ffmpeg = resolve_ffmpeg()?;
    let mut cmd = Command::new(&ffmpeg);
    settings_store::configure_hidden_command(&mut cmd);
    cmd.args([
        "-hide_banner",
        "-nostdin",
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
    ]);
    if start_sec > 5.0 {
        let pre = (start_sec - 2.0).max(0.0);
        cmd.args(["-ss", &format!("{pre:.6}"), "-i"])
            .arg(path)
            .args(["-ss", &format!("{:.6}", start_sec - pre)]);
    } else {
        cmd.arg("-i").arg(path);
        if start_sec > 0.0 {
            cmd.args(["-ss", &format!("{start_sec:.6}")]);
        }
    }
    if let Some(req_end) = end_sec {
        let clamped_end = probed_dur.map_or(req_end, |d| req_end.min(d));
        let need_t = probed_dur.is_none_or(|d| clamped_end + 1e-3 < d);
        if need_t {
            let span = (clamped_end - start_sec).max(0.0);
            if span <= 0.0 {
                return Ok(AudioMeter::new(MIX_OUTPUT_SAMPLE_RATE, 2).finish());
            }
            cmd.args(["-t", &format!("{span:.6}")]);
        }
    }
    cmd.args(["-vn", "-ac", "2", "-ar", "48000", "-f", "f32le", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to spawn FFmpeg to decode {}", path.display()))?;
    let mut stdout = child
        .stdout
        .take()
        .context("Failed to capture FFmpeg stdout")?;
    let mut stderr = child
        .stderr
        .take()
        .context("Failed to capture FFmpeg stderr")?;

    let mut meter = AudioMeter::new(MIX_OUTPUT_SAMPLE_RATE, 2);
    let mut read_err: Option<std::io::Error> = None;
    let stderr_text = std::thread::scope(|scope| {
        let err_handle = scope.spawn(move || {
            let mut err_buf = Vec::new();
            let _ = stderr.read_to_end(&mut err_buf);
            String::from_utf8_lossy(&err_buf).trim().to_string()
        });

        let mut buf = vec![0u8; CHUNK_FRAMES * 8];
        let mut carry = 0usize;
        loop {
            match stdout.read(&mut buf[carry..]) {
                Ok(0) => break,
                Ok(n) => {
                    let filled = carry + n;
                    let whole = filled - (filled % 8);
                    let (frames, _) = buf[..whole].as_chunks::<8>();
                    for chunk in frames {
                        let l =
                            f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f64;
                        let r =
                            f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as f64;
                        meter.push(&[l, r]);
                    }
                    carry = filled - whole;
                    if carry > 0 {
                        buf.copy_within(whole..filled, 0);
                    }
                }
                Err(err) => {
                    read_err = Some(err);
                    break;
                }
            }
        }
        err_handle.join().unwrap_or_default()
    });

    let status = child.wait()?;
    if let Some(err) = read_err {
        return Err(err).with_context(|| {
            format!("Failed reading FFmpeg audio stream from {}", path.display())
        });
    }
    if !status.success() {
        bail!(
            "FFmpeg failed to extract audio from {}: {}",
            path.display(),
            if stderr_text.is_empty() {
                format!("exit status {status}")
            } else {
                stderr_text
            }
        );
    }

    let mut report = meter.finish();
    if start_sec > 0.0 {
        for span in &mut report.silences {
            span.start_sec += start_sec;
            span.end_sec += start_sec;
        }
    }
    Ok(report)
}

#[cfg(feature = "compositor-bridge")]
fn measure_media_via_compositor_chunks(
    path: &Path,
    start_sec: Option<f64>,
    end_sec: Option<f64>,
    probed_dur: Option<f64>,
) -> Result<AudioReport> {
    let Some(known_dur) = probed_dur.filter(|d| d.is_finite() && *d > 0.0) else {
        bail!(
            "Could not determine finite audio duration for {} without FFmpeg",
            path.display()
        );
    };
    let Some((win_start, win_end)) = resolve_bounded_span(start_sec, end_sec, Some(known_dur))
    else {
        return Ok(AudioMeter::new(MIX_OUTPUT_SAMPLE_RATE, 2).finish());
    };
    let windows = plan_decode_windows(win_start, win_end, MAX_DECODE_WINDOW_SEC);
    if windows.is_empty() {
        return Ok(AudioMeter::new(MIX_OUTPUT_SAMPLE_RATE, 2).finish());
    }
    let path_str = path.to_string_lossy().into_owned();
    let mut saw_audio = false;
    let mut report =
        measure_chunked_stereo_windows(MIX_OUTPUT_SAMPLE_RATE, &windows, |w_start, w_end| {
            debug_assert!(w_end - w_start <= MAX_DECODE_WINDOW_SEC + 1e-6);
            match openscreen_compositor::audio::decode_clip_audio(&path_str, w_start, w_end)? {
                None => Ok(None),
                Some(planar) => {
                    saw_audio = true;
                    let mut planes = planar.into_iter();
                    let left = planes.next().unwrap_or_default();
                    let right = planes.next().unwrap_or_else(|| left.clone());
                    Ok(Some((left, right)))
                }
            }
        })?;
    if !saw_audio {
        bail!("No decodable audio stream found in {}", path.display());
    }
    if win_start > 0.0 {
        for span in &mut report.silences {
            span.start_sec += win_start;
            span.end_sec += win_start;
        }
    }
    Ok(report)
}

/// Map programme-clock silence spans back onto the document's RAW ruler seconds, splitting
/// around trimmed cuts identically to `electron/mcp/media-tools.ts`.
pub fn map_silences_to_ruler(doc: &AxcutDocument, silences: &[SilenceSpan]) -> Vec<SilenceSpan> {
    let speeds = doc_speed_spans(doc);
    let kept = kept_raw_spans(&doc.timeline.clips, &doc.timeline.trim_ranges);
    let ruler_end = raw_timeline_duration_sec(doc);

    let ruler_sec_of = |programme_sec: f64, starts: bool| -> f64 {
        let mut before = 0.0_f64;
        let mut after = ruler_end;
        for _ in 0..40 {
            let middle = 0.5 * (before + after);
            let played = project_raw_timeline_sec_to_playback(
                &doc.timeline.clips,
                &doc.timeline.trim_ranges,
                middle,
                &speeds,
            );
            if if starts {
                played <= programme_sec
            } else {
                played < programme_sec
            } {
                before = middle;
            } else {
                after = middle;
            }
        }
        if starts { before } else { after }
    };

    let mut out = Vec::new();
    for s in silences {
        let from = ruler_sec_of(s.start_sec, true);
        let to = ruler_sec_of(s.end_sec, false);
        let mut pieces = Vec::new();
        for &Interval { start_sec, end_sec } in &kept {
            let a = from.max(start_sec);
            let b = to.min(end_sec);
            if b > a + 1e-6 {
                pieces.push(SilenceSpan {
                    start_sec: round_digits(a, 2),
                    end_sec: round_digits(b, 2),
                });
            }
        }
        if pieces.is_empty() {
            out.push(SilenceSpan {
                start_sec: round_digits(from, 2),
                end_sec: round_digits(to, 2),
            });
        } else {
            out.extend(pieces);
        }
    }
    out
}

/// Stream-measure a project's mixed audio in bounded O(1) RAM and map silences
/// back onto ruler seconds (never writes temporary WAVs or allocates unbounded PCM).
pub fn measure_document_audio(doc: &AxcutDocument, audio_id: Option<&str>) -> Result<AudioReport> {
    measure_document_audio_window(doc, audio_id, None, None)
}

/// Stream-measure a bounded `[start_sec, end_sec)` programme window of a project's
/// mixed audio (or one soloed `audio_id` track). Omitted or oversized `end_sec`
/// (e.g. `86_400.0` or `999_999.0`) clamps safely to the real programme duration.
pub fn measure_document_audio_window(
    doc: &AxcutDocument,
    audio_id: Option<&str>,
    start_sec: Option<f64>,
    end_sec: Option<f64>,
) -> Result<AudioReport> {
    validate_window_bounds(start_sec, end_sec)?;
    let mut meter = AudioMeter::new(MIX_OUTPUT_SAMPLE_RATE, MIX_OUTPUT_CHANNELS as u16);
    let (win_start_sec, _frames) =
        stream_document_audio_mix(doc, audio_id, start_sec, end_sec, |left, right| {
            let frames = left.len().min(right.len());
            for i in 0..frames {
                let l = left[i].clamp(-1.0, 1.0) as f64;
                let r = right[i].clamp(-1.0, 1.0) as f64;
                meter.push(&[l, r]);
            }
            Ok(())
        })?;
    let mut report = meter.finish();
    if win_start_sec > 0.0 {
        for span in &mut report.silences {
            span.start_sec += win_start_sec;
            span.end_sec += win_start_sec;
        }
    }
    report.silences = map_silences_to_ruler(doc, &report.silences);
    Ok(report)
}

/// Render the full mixed programme audio of `doc` to a 48 kHz stereo 16-bit PCM WAV file.
pub fn render_document_mix_wav(doc: &AxcutDocument, output_wav: &Path) -> Result<()> {
    render_document_audio_wav(doc, output_wav, None)
}

fn resolve_programme_duration_sec(work_doc: &AxcutDocument) -> f64 {
    let speeds = doc_speed_spans(work_doc);
    let total_prog_sec = total_programme_duration_sec(
        &work_doc.timeline.clips,
        &work_doc.timeline.trim_ranges,
        &speeds,
    );
    let dur = if total_prog_sec > 0.0 {
        total_prog_sec
    } else {
        // Audio-only document fallback: cover tracks up to their max end_ms.
        work_doc
            .audio_tracks
            .iter()
            .filter(|t| !t.muted)
            .map(|t| (t.end_ms / 1000.0).max(0.0))
            .fold(0.0_f64, f64::max)
    };
    if dur.is_finite() {
        dur.max(0.0)
    } else {
        0.0
    }
}

fn stream_document_audio_mix<F>(
    doc: &AxcutDocument,
    audio_id: Option<&str>,
    start_sec: Option<f64>,
    end_sec: Option<f64>,
    mut on_chunk: F,
) -> Result<(f64, usize)>
where
    F: FnMut(&[f32], &[f32]) -> Result<()>,
{
    let mut effective_doc;
    let mute_recording;
    let work_doc: &AxcutDocument = if let Some(target_id) = audio_id {
        effective_doc = doc.clone();
        effective_doc
            .audio_tracks
            .retain(|t| t.track_id.as_deref() == Some(target_id) || t.id == target_id);
        if effective_doc.audio_tracks.is_empty() {
            bail!("No audio track found with id \"{target_id}\"");
        }
        mute_recording = true;
        &effective_doc
    } else {
        mute_recording = false;
        doc
    };

    let speeds = doc_speed_spans(work_doc);
    let fallback_dur = resolve_programme_duration_sec(work_doc);
    let (win_start_sec, win_end_sec) =
        resolve_bounded_span(start_sec, end_sec, Some(fallback_dur)).unwrap_or((0.0, 0.0));

    let sr_f = MIX_OUTPUT_SAMPLE_RATE as f64;
    let start_frame = (win_start_sec * sr_f).floor().max(0.0) as usize;
    let end_frame = (win_end_sec * sr_f).round().max(0.0) as usize;
    let total_frames = end_frame.saturating_sub(start_frame);

    if total_frames == 0 {
        return Ok(((start_frame as f64) / sr_f, 0));
    }

    let mut cache = AssetAudioWindowCache::new();
    let mut voice_mult_cache: HashMap<String, f32> = HashMap::new();
    let kept = kept_raw_spans(&work_doc.timeline.clips, &work_doc.timeline.trim_ranges);
    // Step in <= 5 ms blocks, snapped to exact cut/speed/mute/narration boundaries.
    const MAX_BLOCK_FRAMES: usize = 240;

    let buf_cap = total_frames.min(MIX_STREAM_CHUNK_FRAMES);
    let mut chunk_l = vec![0.0_f32; buf_cap];
    let mut chunk_r = vec![0.0_f32; buf_cap];

    let mut abs_frame = start_frame;
    while abs_frame < end_frame {
        let chunk_len = (end_frame - abs_frame).min(buf_cap);
        chunk_l[..chunk_len].fill(0.0);
        chunk_r[..chunk_len].fill(0.0);

        let mut local = 0usize;
        while local < chunk_len {
            let frame_idx = abs_frame + local;
            let prog_sec = (frame_idx as f64) / sr_f;
            let raw_sec = if kept.is_empty() {
                prog_sec
            } else {
                project_playback_sec_to_raw_timeline(
                    &work_doc.timeline.clips,
                    &work_doc.timeline.trim_ranges,
                    prog_sec,
                    &speeds,
                )
            };
            let boundary_frames = next_playback_boundary_dt_sec(work_doc, raw_sec, 1.0)
                .map(|dt| (dt * sr_f).floor().max(1.0) as usize)
                .unwrap_or(MAX_BLOCK_FRAMES);
            let block_len = MAX_BLOCK_FRAMES
                .min(boundary_frames)
                .min(chunk_len - local)
                .max(1);

            let mut plan = resolve_audio_mix(work_doc, raw_sec, mute_recording);
            duck_music(&mut plan);

            if !plan.primary_muted && plan.primary_gain > 0.0 {
                if let (Some(asset_id), Some(src_start)) =
                    (plan.primary_asset_id.as_deref(), plan.source_time_sec)
                {
                    let mult = cached_voice_mult(work_doc, asset_id, &mut voice_mult_cache);
                    let gain = plan.primary_gain * mult;
                    let rate = plan.playback_rate.max(0.01);
                    let src_end = src_start + ((block_len as f64) * rate) / sr_f;
                    if let Some(window) = cache.window_for(work_doc, asset_id, src_start, src_end)?
                    {
                        mix_block_window(
                            window,
                            src_start,
                            rate,
                            gain,
                            &mut chunk_l[local..local + block_len],
                            &mut chunk_r[local..local + block_len],
                        );
                    }
                }
            }

            for track in &plan.tracks {
                if track.muted || track.gain <= 0.0 {
                    continue;
                }
                let mut gain = track.gain;
                if track.kind == AudioSourceKind::Voiceover {
                    gain *= cached_voice_mult(work_doc, &track.asset_id, &mut voice_mult_cache);
                }
                let rate = track.playback_rate.max(0.01);
                let src_start = track.source_time_sec;
                let src_end = src_start + ((block_len as f64) * rate) / sr_f;
                if let Some(window) =
                    cache.window_for(work_doc, &track.asset_id, src_start, src_end)?
                {
                    mix_block_window(
                        window,
                        src_start,
                        rate,
                        gain,
                        &mut chunk_l[local..local + block_len],
                        &mut chunk_r[local..local + block_len],
                    );
                }
            }

            local += block_len;
        }

        on_chunk(&chunk_l[..chunk_len], &chunk_r[..chunk_len])?;
        abs_frame += chunk_len;
    }

    Ok(((start_frame as f64) / sr_f, total_frames))
}

fn cached_voice_mult(
    work_doc: &AxcutDocument,
    asset_id: &str,
    cache: &mut HashMap<String, f32>,
) -> f32 {
    if let Some(&v) = cache.get(asset_id) {
        return v;
    }
    let mult = if let Some((_, heard_as)) = crate::take_sounds::planned(work_doc, asset_id) {
        let resolved = settings_store::resolve_bundled_asset_path(&heard_as);
        if Path::new(&resolved).is_file() {
            crate::clip_wave::heard_gain(&resolved)
        } else {
            1.0
        }
    } else {
        1.0
    };
    cache.insert(asset_id.to_owned(), mult);
    mult
}

fn build_pcm16_stereo_wav_header(sample_rate: u32, frames: usize) -> [u8; 44] {
    let data_bytes_u64 = (frames as u64) * (MIX_OUTPUT_CHANNELS as u64) * 2;
    let data_bytes = u32::try_from(data_bytes_u64).unwrap_or(0xffff_ffff);
    let riff_size = data_bytes.saturating_add(36);

    let mut header = [0u8; 44];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&riff_size.to_le_bytes());
    header[8..12].copy_from_slice(b"WAVE");
    header[12..16].copy_from_slice(b"fmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&WAVE_FORMAT_PCM.to_le_bytes());
    header[22..24].copy_from_slice(&(MIX_OUTPUT_CHANNELS as u16).to_le_bytes());
    header[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    let byte_rate = sample_rate * (MIX_OUTPUT_CHANNELS as u32) * 2;
    header[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    let block_align = (MIX_OUTPUT_CHANNELS as u16) * 2;
    header[32..34].copy_from_slice(&block_align.to_le_bytes());
    header[34..36].copy_from_slice(&16u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    header
}

/// Render either the full mixed programme audio (`audio_id = None`) or a single soloed
/// imported track (`audio_id = Some(id)`) of `doc` to a 48 kHz stereo 16-bit PCM WAV file
/// using bounded streaming memory.
pub fn render_document_audio_wav(
    doc: &AxcutDocument,
    output_wav: &Path,
    audio_id: Option<&str>,
) -> Result<()> {
    let parent = output_wav.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let partial = parent.join(format!(
        ".openscreen-wav-{}-{}.partial.wav",
        std::process::id(),
        openscreen_core::store::next_unique_id("wav")
    ));

    let write_result = (|| -> Result<()> {
        let mut f = File::create(&partial)?;
        let placeholder_header = build_pcm16_stereo_wav_header(MIX_OUTPUT_SAMPLE_RATE, 0);
        f.write_all(&placeholder_header)?;

        let mut pcm_buf = Vec::with_capacity(CHUNK_FRAMES * 4);
        let mut written_frames = 0usize;
        stream_document_audio_mix(doc, audio_id, None, None, |left, right| {
            let frames = left.len().min(right.len());
            for start in (0..frames).step_by(CHUNK_FRAMES) {
                let end = (start + CHUNK_FRAMES).min(frames);
                pcm_buf.clear();
                for i in start..end {
                    let ls = (left[i].clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                    let rs = (right[i].clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                    pcm_buf.extend_from_slice(&ls.to_le_bytes());
                    pcm_buf.extend_from_slice(&rs.to_le_bytes());
                }
                f.write_all(&pcm_buf)?;
            }
            written_frames += frames;
            Ok(())
        })?;

        let final_header = build_pcm16_stereo_wav_header(MIX_OUTPUT_SAMPLE_RATE, written_frames);
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&final_header)?;
        f.flush()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&partial);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&partial, output_wav) {
        let _ = std::fs::remove_file(&partial);
        return Err(err).with_context(|| {
            format!("Failed to write output WAV to {}", output_wav.display())
        });
    }
    Ok(())
}

/// Export the project's mixed audio to `.wav`, `.mp3`, `.m4a`/`.aac`, `.flac`, or `.ogg`.
pub fn export_audio_file(doc: &AxcutDocument, output_path: &Path, format: &str) -> Result<()> {
    export_audio_track_file(doc, output_path, format, None)
}

/// Export either the full project audio mix or a single soloed `audio_id` track to
/// `.wav`, `.mp3`, `.m4a`/`.aac`, `.flac`, or `.ogg`.
pub fn export_audio_track_file(
    doc: &AxcutDocument,
    output_path: &Path,
    format: &str,
    audio_id: Option<&str>,
) -> Result<()> {
    let ext = resolve_audio_format(format, output_path)?;
    if ext == "wav" {
        return render_document_audio_wav(doc, output_path, audio_id);
    }

    let ffmpeg = resolve_ffmpeg()?;
    let tmp_wav = temp_wav_path("export-src");
    if let Err(err) = render_document_audio_wav(doc, &tmp_wav, audio_id) {
        let _ = std::fs::remove_file(&tmp_wav);
        return Err(err);
    }

    let parent = output_path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let partial = parent.join(format!(
        ".openscreen-audio-{}-{}.partial.{ext}",
        std::process::id(),
        openscreen_core::store::next_unique_id("aud")
    ));

    let mut cmd = Command::new(&ffmpeg);
    settings_store::configure_hidden_command(&mut cmd);
    cmd.args(["-hide_banner", "-nostdin", "-v", "error", "-y", "-i"])
        .arg(&tmp_wav);
    match ext {
        "mp3" => {
            cmd.args(["-c:a", "libmp3lame", "-b:a", "192k"]);
        }
        "m4a" => {
            cmd.args(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]);
        }
        "aac" => {
            cmd.args(["-c:a", "aac", "-b:a", "192k", "-f", "adts"]);
        }
        "flac" => {
            cmd.args(["-c:a", "flac"]);
        }
        "ogg" => {
            cmd.args(["-c:a", "libvorbis", "-q:a", "5"]);
        }
        _ => unreachable!(),
    }
    cmd.arg(&partial);

    let out = cmd
        .output()
        .with_context(|| format!("Failed to run FFmpeg to encode {ext}"))?;
    let _ = std::fs::remove_file(&tmp_wav);

    if !out.status.success() {
        let _ = std::fs::remove_file(&partial);
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!(
            "FFmpeg failed to encode {} audio: {}",
            ext,
            if stderr.is_empty() {
                format!("exit status {}", out.status)
            } else {
                stderr
            }
        );
    }

    if let Err(err) = std::fs::rename(&partial, output_path) {
        let _ = std::fs::remove_file(&partial);
        return Err(err).with_context(|| {
            format!(
                "Failed to move exported audio into place at {}",
                output_path.display()
            )
        });
    }
    Ok(())
}

fn resolve_audio_format(format: &str, output_path: &Path) -> Result<&'static str> {
    let raw = format.trim().trim_start_matches('.').to_ascii_lowercase();
    let candidate = if raw.is_empty() {
        output_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
    } else {
        raw
    };
    match candidate.as_str() {
        "wav" => Ok("wav"),
        "mp3" => Ok("mp3"),
        "m4a" => Ok("m4a"),
        "aac" => Ok("aac"),
        "flac" => Ok("flac"),
        "ogg" => Ok("ogg"),
        other => bail!(
            "Unsupported audio export format \"{other}\". Supported formats: wav, mp3, m4a, aac, flac, ogg."
        ),
    }
}

struct StereoPcm48k {
    left: Vec<f32>,
    right: Vec<f32>,
}

struct CachedAudioWindow {
    start_sec: f64,
    end_sec: f64,
    pcm: StereoPcm48k,
    last_used_tick: u64,
}

struct AssetAudioState {
    path: Option<PathBuf>,
    wav_layout: Option<WavLayout>,
    known_duration_sec: Option<f64>,
    has_no_audio: bool,
    window: Option<CachedAudioWindow>,
}

struct AssetAudioWindowCache {
    assets: HashMap<String, AssetAudioState>,
    tick: u64,
}

impl AssetAudioWindowCache {
    fn new() -> Self {
        Self {
            assets: HashMap::new(),
            tick: 0,
        }
    }

    fn ensure_asset_state(&mut self, doc: &AxcutDocument, asset_id: &str) -> Result<()> {
        if self.assets.contains_key(asset_id) {
            return Ok(());
        }
        let state = match resolve_asset_audio_path(doc, asset_id) {
            None => AssetAudioState {
                path: None,
                wav_layout: None,
                known_duration_sec: None,
                has_no_audio: true,
                window: None,
            },
            Some(path) => {
                if !path.is_file() {
                    bail!(
                        "Missing source audio media for asset \"{asset_id}\": {}",
                        path.display()
                    );
                }
                if is_wav_file(&path) {
                    let mut file = File::open(&path)?;
                    let file_bytes = file.metadata()?.len();
                    let layout = read_wav_layout_from_file(&mut file, file_bytes)?;
                    let dur = wav_layout_duration_sec(layout);
                    AssetAudioState {
                        path: Some(path),
                        wav_layout: Some(layout),
                        known_duration_sec: (dur > 0.0).then_some(dur),
                        has_no_audio: dur <= 0.0,
                        window: None,
                    }
                } else {
                    let probed = crate::media_probe::probe_media_metadata(&path);
                    let has_no_audio = probed.as_ref().is_some_and(|info| !info.has_audio);
                    let probed_dur = probed
                        .and_then(|info| info.duration_sec)
                        .filter(|d| d.is_finite() && *d > 0.0);
                    let asset_dur = doc
                        .assets
                        .iter()
                        .find(|a| a.id == asset_id)
                        .and_then(|a| a.duration_sec)
                        .filter(|d| d.is_finite() && *d > 0.0);
                    let ref_dur = max_referenced_source_end_sec(doc, asset_id);
                    AssetAudioState {
                        path: Some(path),
                        wav_layout: None,
                        known_duration_sec: probed_dur.or(asset_dur).or(ref_dur),
                        has_no_audio,
                        window: None,
                    }
                }
            }
        };
        self.assets.insert(asset_id.to_owned(), state);
        Ok(())
    }

    fn evict_if_full(&mut self, keep_asset_id: &str) {
        loop {
            let cached_count = self
                .assets
                .values()
                .filter(|state| state.window.is_some())
                .count();
            if cached_count < MAX_CACHED_ASSET_WINDOWS {
                break;
            }
            let oldest_key = self
                .assets
                .iter()
                .filter(|(k, s)| k.as_str() != keep_asset_id && s.window.is_some())
                .min_by_key(|(_, s)| s.window.as_ref().map_or(u64::MAX, |w| w.last_used_tick))
                .map(|(k, _)| k.clone());
            let Some(key) = oldest_key else {
                break;
            };
            if let Some(state) = self.assets.get_mut(&key) {
                state.window = None;
            }
        }
    }

    fn window_for(
        &mut self,
        doc: &AxcutDocument,
        asset_id: &str,
        req_start_sec: f64,
        req_end_sec: f64,
    ) -> Result<Option<&CachedAudioWindow>> {
        self.ensure_asset_state(doc, asset_id)?;
        self.tick = self.tick.wrapping_add(1);
        let now_tick = self.tick;

        let (needs_decode, path, wav_layout, known_dur) = {
            let state = self.assets.get_mut(asset_id).expect("asset initialized");
            if state.has_no_audio {
                return Ok(None);
            }
            if state
                .known_duration_sec
                .is_some_and(|dur| req_start_sec >= dur - 1e-6)
            {
                return Ok(None);
            }
            let eff_req_end = state
                .known_duration_sec
                .map_or(req_end_sec, |dur| req_end_sec.min(dur));
            let one_sample = 1.0 / (MIX_OUTPUT_SAMPLE_RATE as f64);
            let hit = state.window.as_mut().is_some_and(|w| {
                let covers_start = req_start_sec >= w.start_sec - 1e-9;
                let reaches_eof = state
                    .known_duration_sec
                    .is_some_and(|dur| w.end_sec >= dur - 1e-6);
                let covers_end = if reaches_eof {
                    eff_req_end <= w.end_sec + 1e-6
                } else {
                    eff_req_end + one_sample <= w.end_sec
                };
                if covers_start && covers_end {
                    w.last_used_tick = now_tick;
                    true
                } else {
                    false
                }
            });
            if hit {
                (false, None, None, state.known_duration_sec)
            } else {
                (
                    true,
                    state.path.clone(),
                    state.wav_layout,
                    state.known_duration_sec,
                )
            }
        };

        if needs_decode {
            let Some(path) = path else {
                return Ok(None);
            };
            let Some((w_start, w_end)) =
                compute_asset_window_bounds(req_start_sec, known_dur, MAX_DECODE_WINDOW_SEC)
            else {
                return Ok(None);
            };

            // Drop current asset's old window and enforce global cache cap BEFORE
            // decoding the new window so peak RAM stays strictly < 25 MB.
            if let Some(state) = self.assets.get_mut(asset_id) {
                state.window = None;
            }
            self.evict_if_full(asset_id);

            let decoded = if let Some(layout) = wav_layout {
                Some(decode_wav_window_to_stereo_48k(&path, layout, w_start, w_end)?)
            } else {
                decode_media_window_to_stereo_48k(&path, w_start, w_end)?
            };

            let state = self.assets.get_mut(asset_id).expect("asset initialized");
            match decoded {
                None => {
                    state.has_no_audio = true;
                    return Ok(None);
                }
                Some(pcm) => {
                    state.window = Some(CachedAudioWindow {
                        start_sec: w_start,
                        end_sec: w_end,
                        pcm,
                        last_used_tick: now_tick,
                    });
                }
            }
        }

        Ok(self
            .assets
            .get(asset_id)
            .and_then(|state| state.window.as_ref()))
    }
}

fn compute_asset_window_bounds(
    req_start_sec: f64,
    known_duration_sec: Option<f64>,
    max_window_sec: f64,
) -> Option<(f64, f64)> {
    if !req_start_sec.is_finite() || !max_window_sec.is_finite() || max_window_sec <= 0.0 {
        return None;
    }
    let w_start = req_start_sec.max(0.0);
    let known = known_duration_sec.filter(|d| d.is_finite() && *d > 0.0);
    if known.is_some_and(|dur| w_start >= dur - 1e-6) {
        return None;
    }
    // Strictly cap every single decode window to `max_window_sec` (never 86,400s!).
    let capped_end = w_start + max_window_sec;
    let w_end = known.map_or(capped_end, |dur| capped_end.min(dur));
    if w_end <= w_start + 1e-6 {
        None
    } else {
        Some((w_start, w_end))
    }
}

fn max_referenced_source_end_sec(doc: &AxcutDocument, asset_id: &str) -> Option<f64> {
    let mut max_end = 0.0_f64;
    for clip in &doc.timeline.clips {
        if clip.asset_id != asset_id {
            continue;
        }
        let end = clip
            .source_end_sec
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or_else(|| {
                let tl_len = (clip.timeline_end_sec - clip.timeline_start_sec).max(0.0);
                clip.source_start_sec.max(0.0) + tl_len
            });
        if end.is_finite() {
            max_end = max_end.max(end);
        }
    }
    for track in &doc.audio_tracks {
        if track.asset_id != asset_id {
            continue;
        }
        let end = track
            .source_end_sec
            .filter(|v| v.is_finite() && *v > 0.0)
            .or_else(|| {
                (track.duration_sec.is_finite() && track.duration_sec > 0.0)
                    .then_some(track.duration_sec)
            })
            .unwrap_or_else(|| {
                let offset = track
                    .source_start_sec
                    .unwrap_or((track.offset_ms as f64) / 1000.0)
                    .max(0.0);
                let len = ((track.end_ms - track.start_ms) / 1000.0).max(0.0);
                offset + len
            });
        if end.is_finite() {
            max_end = max_end.max(end);
        }
    }
    (max_end > 0.0).then_some(max_end)
}

fn mix_block_window(
    window: &CachedAudioWindow,
    src_start_sec: f64,
    playback_rate: f64,
    gain: f32,
    dst_l: &mut [f32],
    dst_r: &mut [f32],
) {
    let len = window.pcm.left.len();
    if len == 0 || dst_l.is_empty() {
        return;
    }
    let sr = MIX_OUTPUT_SAMPLE_RATE as f64;
    let step = playback_rate;
    let base = (src_start_sec - window.start_sec) * sr;
    for i in 0..dst_l.len() {
        let pos = base + (i as f64) * step;
        if pos < -1e-6 {
            continue;
        }
        let pos = pos.max(0.0);
        let idx = pos.floor() as usize;
        if idx >= len {
            break;
        }
        let frac = (pos - (idx as f64)) as f32;
        let next = (idx + 1).min(len - 1);
        let l = window.pcm.left[idx] + frac * (window.pcm.left[next] - window.pcm.left[idx]);
        let r = window.pcm.right[idx] + frac * (window.pcm.right[next] - window.pcm.right[idx]);
        dst_l[i] += l * gain;
        dst_r[i] += r * gain;
    }
}

fn resolve_asset_audio_path(doc: &AxcutDocument, asset_id: &str) -> Option<PathBuf> {
    if let Some((path, _)) = crate::take_sounds::planned(doc, asset_id) {
        let resolved = settings_store::resolve_bundled_asset_path(&path);
        return Some(PathBuf::from(resolved));
    }
    let asset = doc.assets.iter().find(|a| a.id == asset_id)?;
    let raw = asset.effective_audio_source_path();
    if raw.is_empty() {
        return None;
    }
    let resolved = settings_store::resolve_bundled_asset_path(raw);
    Some(PathBuf::from(resolved))
}

fn decode_media_window_to_stereo_48k(
    path: &Path,
    start_sec: f64,
    end_sec: f64,
) -> Result<Option<StereoPcm48k>> {
    if !start_sec.is_finite() || !end_sec.is_finite() {
        return Ok(Some(StereoPcm48k {
            left: Vec::new(),
            right: Vec::new(),
        }));
    }
    let w_start = start_sec.max(0.0);
    let w_end = end_sec.min(w_start + MAX_DECODE_WINDOW_SEC);
    if w_end <= w_start + 1e-6 {
        return Ok(Some(StereoPcm48k {
            left: Vec::new(),
            right: Vec::new(),
        }));
    }

    #[cfg(feature = "compositor-bridge")]
    {
        let path_str = path.to_string_lossy();
        match openscreen_compositor::audio::decode_clip_audio(&path_str, w_start, w_end) {
            Ok(None) => return Ok(None),
            Ok(Some(planar)) => {
                let mut planes = planar.into_iter();
                let left = planes.next().unwrap_or_default();
                let right = planes.next().unwrap_or_else(|| left.clone());
                return Ok(Some(StereoPcm48k { left, right }));
            }
            Err(_) => {
                // Fall back to FFmpeg CLI below when the bundled compositor decoder fails.
            }
        }
    }

    let ffmpeg = resolve_ffmpeg()?;
    let span = w_end - w_start;
    let mut cmd = Command::new(&ffmpeg);
    settings_store::configure_hidden_command(&mut cmd);
    cmd.args([
        "-hide_banner",
        "-nostdin",
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
    ]);
    if w_start > 5.0 {
        let pre = (w_start - 2.0).max(0.0);
        cmd.args(["-ss", &format!("{pre:.6}"), "-i"])
            .arg(path)
            .args(["-ss", &format!("{:.6}", w_start - pre)]);
    } else {
        cmd.arg("-i").arg(path);
        if w_start > 0.0 {
            cmd.args(["-ss", &format!("{w_start:.6}")]);
        }
    }
    cmd.args([
        "-t",
        &format!("{span:.6}"),
        "-vn",
        "-ac",
        "2",
        "-ar",
        "48000",
        "-f",
        "f32le",
        "-",
    ]);
    let out = cmd
        .output()
        .with_context(|| format!("Failed to spawn FFmpeg to decode {}", path.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        if stderr.contains("does not contain any stream")
            || stderr.contains("Output file does not contain any stream")
        {
            return Ok(None);
        }
        bail!(
            "FFmpeg failed to decode audio from {}: {}",
            path.display(),
            stderr.trim()
        );
    }
    let (frames, _) = out.stdout.as_chunks::<8>();
    let mut left = Vec::with_capacity(frames.len());
    let mut right = Vec::with_capacity(frames.len());
    for chunk in frames {
        left.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        right.push(f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
    }
    Ok(Some(StereoPcm48k { left, right }))
}

fn decode_wav_window_to_stereo_48k(
    path: &Path,
    layout: WavLayout,
    start_sec: f64,
    end_sec: f64,
) -> Result<StereoPcm48k> {
    let mut file = File::open(path)?;
    let frame_bytes = layout.bytes_per_sample * usize::from(layout.channels);
    let total_src_frames = layout.data_bytes / (frame_bytes as u64);
    if total_src_frames == 0 || end_sec <= start_sec {
        return Ok(StereoPcm48k {
            left: Vec::new(),
            right: Vec::new(),
        });
    }

    let sr_src = layout.sample_rate as f64;
    let w_start = start_sec.max(0.0);
    let w_end = end_sec.min(w_start + MAX_DECODE_WINDOW_SEC);
    let src_first = ((w_start * sr_src).floor().max(0.0) as u64).min(total_src_frames);
    let src_last = ((w_end * sr_src).ceil().max(0.0) as u64 + 1)
        .min(total_src_frames)
        .max(src_first);
    let src_count = (src_last - src_first) as usize;
    if src_count == 0 {
        return Ok(StereoPcm48k {
            left: Vec::new(),
            right: Vec::new(),
        });
    }

    let mut raw = vec![0u8; src_count * frame_bytes];
    file.seek(SeekFrom::Start(
        layout.data_start + src_first * (frame_bytes as u64),
    ))?;
    file.read_exact(&mut raw)?;

    let mut src_l = Vec::with_capacity(src_count);
    let mut src_r = Vec::with_capacity(src_count);
    let ch = usize::from(layout.channels);
    for f in 0..src_count {
        let base = f * frame_bytes;
        let l = decode_sample(layout, &raw[base..base + layout.bytes_per_sample]) as f32;
        let r = if ch >= 2 {
            let off = base + layout.bytes_per_sample;
            decode_sample(layout, &raw[off..off + layout.bytes_per_sample]) as f32
        } else {
            l
        };
        src_l.push(l);
        src_r.push(r);
    }

    let out_len = ((w_end - w_start) * (MIX_OUTPUT_SAMPLE_RATE as f64))
        .round()
        .max(0.0) as usize;
    if layout.sample_rate == MIX_OUTPUT_SAMPLE_RATE {
        let keep = out_len.min(src_l.len());
        src_l.truncate(keep);
        src_r.truncate(keep);
        return Ok(StereoPcm48k {
            left: src_l,
            right: src_r,
        });
    }

    let mut left = Vec::with_capacity(out_len);
    let mut right = Vec::with_capacity(out_len);
    let last = src_l.len() - 1;
    let out_sr = MIX_OUTPUT_SAMPLE_RATE as f64;
    for i in 0..out_len {
        let t = w_start + (i as f64) / out_sr;
        let rel_pos = t * sr_src - (src_first as f64);
        if rel_pos < 0.0 {
            left.push(src_l[0]);
            right.push(src_r[0]);
            continue;
        }
        let idx = rel_pos.floor() as usize;
        if idx > last {
            break;
        }
        let next = (idx + 1).min(last);
        let frac = (rel_pos - (idx as f64)) as f32;
        left.push(src_l[idx] + frac * (src_l[next] - src_l[idx]));
        right.push(src_r[idx] + frac * (src_r[next] - src_r[idx]));
    }
    Ok(StereoPcm48k { left, right })
}

fn is_wav_file(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 12];
    f.read_exact(&mut magic).is_ok() && &magic[0..4] == b"RIFF" && &magic[8..12] == b"WAVE"
}

fn resolve_ffmpeg() -> Result<PathBuf> {
    settings_store::resolve_ffmpeg_executable()
        .or_else(settings_store::find_ffmpeg_binary)
        .ok_or_else(|| anyhow::anyhow!("FFmpeg binary not found on PATH or bundled app paths"))
}

fn temp_wav_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "openscreen-audio-{tag}-{}-{}.wav",
        std::process::id(),
        openscreen_core::store::next_unique_id("tmp")
    ))
}

fn round_digits(value: f64, digits: i32) -> f64 {
    let factor = 10_f64.powi(digits);
    (value * factor).round() / factor
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    enum Encoding {
        S16,
        S24,
        F32,
    }

    fn build_wav(
        channels: &[&[f64]],
        sample_rate: u32,
        encoding: Encoding,
        extensible: bool,
        before_chunk: Option<&[u8]>,
    ) -> Vec<u8> {
        let bps: usize = match encoding {
            Encoding::S16 => 2,
            Encoding::S24 => 3,
            Encoding::F32 => 4,
        };
        let ch = channels.len();
        let frames = channels[0].len();
        let mut data = Vec::with_capacity(frames * ch * bps);
        for i in 0..frames {
            for chan in channels {
                let v = chan[i].clamp(-1.0, 1.0);
                match encoding {
                    Encoding::S16 => {
                        let s = (v * 32_767.0).round() as i16;
                        data.extend_from_slice(&s.to_le_bytes());
                    }
                    Encoding::S24 => {
                        let s = (v * 8_388_607.0).round() as i32;
                        let b = s.to_le_bytes();
                        data.extend_from_slice(&b[0..3]);
                    }
                    Encoding::F32 => {
                        data.extend_from_slice(&(v as f32).to_le_bytes());
                    }
                }
            }
        }
        let tag: u16 = match encoding {
            Encoding::F32 => WAVE_FORMAT_FLOAT,
            Encoding::S16 | Encoding::S24 => WAVE_FORMAT_PCM,
        };
        let mut fmt = vec![0u8; if extensible { 40 } else { 16 }];
        fmt[0..2].copy_from_slice(&(if extensible { WAVE_FORMAT_EXTENSIBLE } else { tag }).to_le_bytes());
        fmt[2..4].copy_from_slice(&(ch as u16).to_le_bytes());
        fmt[4..8].copy_from_slice(&sample_rate.to_le_bytes());
        fmt[8..12].copy_from_slice(&(sample_rate * (ch * bps) as u32).to_le_bytes());
        fmt[12..14].copy_from_slice(&((ch * bps) as u16).to_le_bytes());
        fmt[14..16].copy_from_slice(&((bps * 8) as u16).to_le_bytes());
        if extensible {
            fmt[16..18].copy_from_slice(&22u16.to_le_bytes());
            fmt[18..20].copy_from_slice(&((bps * 8) as u16).to_le_bytes());
            fmt[24..26].copy_from_slice(&tag.to_le_bytes());
        }

        let push_chunk = |dst: &mut Vec<u8>, id: &[u8; 4], body: &[u8]| {
            dst.extend_from_slice(id);
            dst.extend_from_slice(&(body.len() as u32).to_le_bytes());
            dst.extend_from_slice(body);
            if body.len() % 2 == 1 {
                dst.push(0);
            }
        };

        let mut body = Vec::new();
        body.extend_from_slice(b"WAVE");
        push_chunk(&mut body, b"fmt ", &fmt);
        if let Some(extra) = before_chunk {
            push_chunk(&mut body, b"LIST", extra);
        }
        push_chunk(&mut body, b"data", &data);

        let mut out = Vec::with_capacity(8 + body.len());
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    fn tone(db: f64, seconds: f64, sample_rate: u32, hz: f64, phase: f64) -> Vec<f64> {
        let len = (seconds * sample_rate as f64).round() as usize;
        let amp = 10_f64.powf(db / 20.0);
        (0..len)
            .map(|i| amp * (2.0 * PI * hz * (i as f64) / (sample_rate as f64) + phase).sin())
            .collect()
    }

    fn silence(seconds: f64, sample_rate: u32) -> Vec<f64> {
        vec![0.0; (seconds * sample_rate as f64).round() as usize]
    }

    fn write_temp_wav(name: &str, bytes: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "openscreen-ar-test-{name}-{}-{}.wav",
            std::process::id(),
            openscreen_core::store::next_unique_id("t")
        ));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn sine_wave_minus_14_and_minus_6_dbfs_lufs_true_peak_and_rms() {
        for level_db in [-14.0_f64, -6.0_f64, -23.0_f64] {
            let s = tone(level_db, 4.0, 48_000, 1_000.0, 0.0);
            let path = write_temp_wav("sine", &build_wav(&[&s, &s], 48_000, Encoding::S16, false, None));
            let report = measure_wav(&path).unwrap();
            let _ = std::fs::remove_file(&path);

            assert_eq!(report.sample_rate, 48_000);
            assert_eq!(report.channels, 2);
            assert!((report.duration_sec - 4.0).abs() < 1e-4);
            assert!(report.silences.is_empty());

            // Stereo 1 kHz sine at X dBFS peak is ~X LUFS (within ±0.5 dB per BS.1770-4).
            let lufs = report.integrated_lufs.expect("non-silent LUFS");
            assert!(
                (lufs - level_db).abs() <= 0.5,
                "expected ~{level_db} LUFS, got {lufs:.3}"
            );

            let tp = report.true_peak_dbtp.expect("non-silent true peak");
            assert!(
                (tp - level_db).abs() <= 0.2,
                "expected ~{level_db} dBTP, got {tp:.3}"
            );

            // RMS of a sine wave with peak X dBFS is X - 3.0103 dBFS.
            let rms = report.rms_dbfs.expect("non-silent RMS");
            let expected_rms = level_db - 3.0103;
            assert!(
                (rms - expected_rms).abs() <= 0.1,
                "expected ~{expected_rms:.2} dBFS RMS, got {rms:.3}"
            );
        }
    }

    #[test]
    fn arbitrary_sample_rate_and_24bit_extensible_with_tags() {
        let s44 = tone(-23.0, 4.0, 44_100, 1_000.0, 0.0);
        let p44 = write_temp_wav("44k", &build_wav(&[&s44, &s44], 44_100, Encoding::S16, false, None));
        let r44 = measure_wav(&p44).unwrap();
        let _ = std::fs::remove_file(&p44);
        assert_eq!(r44.sample_rate, 44_100);
        assert!((r44.integrated_lufs.unwrap() - (-23.0)).abs() <= 0.2);

        let s24 = tone(-23.0, 2.0, 48_000, 1_000.0, 0.0);
        let p24 = write_temp_wav(
            "24bit",
            &build_wav(&[&s24, &s24], 48_000, Encoding::S24, true, Some(b"INFOodd")),
        );
        let r24 = measure_wav(&p24).unwrap();
        let _ = std::fs::remove_file(&p24);
        assert_eq!(r24.channels, 2);
        assert!((r24.duration_sec - 2.0).abs() < 1e-4);
        assert!((r24.integrated_lufs.unwrap() - (-23.0)).abs() <= 0.2);
    }

    #[test]
    fn intersample_true_peak_and_r128_relative_gate() {
        // 12 kHz at 48 kHz sample rate, 45° phase: every sample is -3 dBFS, true peak is ~0 dBTP.
        let s = tone(0.0, 1.0, 48_000, 12_000.0, PI / 4.0);
        let p = write_temp_wav("isp", &build_wav(&[&s], 48_000, Encoding::F32, false, None));
        let rep = measure_wav(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        let tp = rep.true_peak_dbtp.unwrap();
        assert!(tp > -0.6 && tp < 0.3, "expected ~0 dBTP intersample peak, got {tp}");

        // R128 relative gate: 10s at -23 dBFS + 10s at -50 dBFS -> quiet half gated out.
        let mut gated = tone(-23.0, 10.0, 48_000, 1_000.0, 0.0);
        gated.extend(tone(-50.0, 10.0, 48_000, 1_000.0, 0.0));
        let pg = write_temp_wav(
            "gated",
            &build_wav(&[&gated, &gated], 48_000, Encoding::S16, false, None),
        );
        let rg = measure_wav(&pg).unwrap();
        let _ = std::fs::remove_file(&pg);
        let lufs = rg.integrated_lufs.unwrap();
        assert!(lufs > -23.2 && lufs < -22.9, "expected ~-23 LUFS gated, got {lufs}");
    }

    #[test]
    fn detects_one_second_silence_and_ignores_short_gaps() {
        let mut mono = tone(-14.0, 1.0, 48_000, 1_000.0, 0.0);
        mono.extend(silence(1.0, 48_000));
        mono.extend(tone(-14.0, 1.0, 48_000, 1_000.0, 0.0));
        mono.extend(silence(0.3, 48_000)); // below 0.5s threshold -> ignored
        mono.extend(tone(-14.0, 1.0, 48_000, 1_000.0, 0.0));

        let p = write_temp_wav(
            "silence-mid",
            &build_wav(&[&mono, &mono], 48_000, Encoding::S16, false, None),
        );
        let report = measure_wav(&p).unwrap();
        let _ = std::fs::remove_file(&p);

        assert!((report.duration_sec - 4.3).abs() < 1e-4);
        assert_eq!(report.silences.len(), 1, "silences={:?}", report.silences);
        assert!((report.silences[0].start_sec - 1.0).abs() < 0.02);
        assert!((report.silences[0].end_sec - 2.0).abs() < 0.02);
    }

    #[test]
    fn digital_silence_returns_none_lufs_peak_and_rms() {
        let z = silence(2.0, 48_000);
        let p = write_temp_wav("zero", &build_wav(&[&z, &z], 48_000, Encoding::S16, false, None));
        let report = measure_wav(&p).unwrap();
        let _ = std::fs::remove_file(&p);

        assert_eq!(report.integrated_lufs, None);
        assert_eq!(report.true_peak_dbtp, None);
        assert_eq!(report.rms_dbfs, None);
        assert_eq!(
            report.silences,
            vec![SilenceSpan {
                start_sec: 0.0,
                end_sec: 2.0,
            }]
        );
    }

    #[test]
    fn read_wav_layout_handles_streaming_size_and_rejects_bad_headers() {
        let s = tone(-20.0, 0.05, 48_000, 1_000.0, 0.0);
        let mut bytes = build_wav(&[&s], 48_000, Encoding::S16, false, None);
        let data_pos = bytes.windows(4).position(|w| w == b"data").unwrap();
        bytes[data_pos + 4..data_pos + 8].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
        let layout = read_wav_layout(&bytes, bytes.len() as u64).unwrap();
        assert_eq!(layout.data_bytes, (bytes.len() - (data_pos + 8)) as u64);

        assert!(read_wav_layout(b"not a wav", 9).is_err());
    }

    #[test]
    fn render_document_mix_wav_and_export_wav_from_project() {
        let s = tone(-14.0, 2.0, 48_000, 1_000.0, 0.0);
        let src_wav = write_temp_wav(
            "doc-src",
            &build_wav(&[&s, &s], 48_000, Encoding::S16, false, None),
        );
        let out_wav = temp_wav_path("doc-mix-out");

        let mut doc = openscreen_core::document::create_empty_document(
            "aud_test",
            "Audio Test",
            "2026-12-26T00:00:00Z",
        );
        doc.assets.push(
            serde_json::from_value(serde_json::json!({
                "id": "a1",
                "kind": "video",
                "label": "take.wav",
                "originalPath": src_wav.to_string_lossy().into_owned(),
                "durationSec": 2.0
            }))
            .unwrap(),
        );
        doc.timeline.clips.push(
            serde_json::from_value(serde_json::json!({
                "id": "c1",
                "assetId": "a1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 2.0,
                "timelineStartSec": 0.0,
                "timelineEndSec": 2.0,
                "origin": "user"
            }))
            .unwrap(),
        );

        export_audio_file(&doc, &out_wav, "wav").unwrap();
        let report = measure_wav(&out_wav).unwrap();
        let _ = std::fs::remove_file(&src_wav);
        let _ = std::fs::remove_file(&out_wav);

        assert!((report.duration_sec - 2.0).abs() < 0.01);
        assert!((report.integrated_lufs.unwrap() - (-14.0)).abs() <= 0.5);
        assert!((report.true_peak_dbtp.unwrap() - (-14.0)).abs() <= 0.2);

        // Verify camelCase JSON serialization matches v2.5 MCP contract.
        let json = serde_json::to_value(&report).unwrap();
        assert!(json.get("durationSec").is_some());
        assert!(json.get("integratedLufs").is_some());
        assert!(json.get("truePeakDbtp").is_some());
        assert!(json.get("rmsDbfs").is_some());
        assert!(json.get("silences").is_some());
    }

    #[test]
    fn k_weighting_frequency_response_mono_offset_and_tail_peak() {
        // Mono tone is 3 LU lower than identical stereo tone.
        let mono = tone(-23.0, 4.0, 48_000, 1_000.0, 0.0);
        let pm = write_temp_wav("mono", &build_wav(&[&mono], 48_000, Encoding::S16, false, None));
        let rm = measure_wav(&pm).unwrap();
        let _ = std::fs::remove_file(&pm);
        assert!((rm.integrated_lufs.unwrap() - (-26.0)).abs() <= 0.2);

        // High frequency (10 kHz) is boosted ~+4 dB relative to 100 Hz by BS.1770 K-weighting.
        let low = tone(-23.0, 6.0, 48_000, 100.0, 0.0);
        let high = tone(-23.0, 6.0, 48_000, 10_000.0, 0.0);
        let pl = write_temp_wav("low", &build_wav(&[&low, &low], 48_000, Encoding::F32, false, None));
        let ph = write_temp_wav("high", &build_wav(&[&high, &high], 48_000, Encoding::F32, false, None));
        let rl = measure_wav(&pl).unwrap();
        let rh = measure_wav(&ph).unwrap();
        let _ = std::fs::remove_file(&pl);
        let _ = std::fs::remove_file(&ph);
        assert!(
            rh.integrated_lufs.unwrap() - rl.integrated_lufs.unwrap() > 3.5,
            "10 kHz ({:?}) should measure >3.5 LU louder than 100 Hz ({:?})",
            rh.integrated_lufs,
            rl.integrated_lufs
        );

        // Two samples at the very end of the file whose sinc crest rises between them.
        let mut tail = vec![0.0_f64; 24_002];
        tail[24_000] = std::f64::consts::FRAC_1_SQRT_2;
        tail[24_001] = std::f64::consts::FRAC_1_SQRT_2;
        let pt = write_temp_wav("tail", &build_wav(&[&tail], 48_000, Encoding::F32, false, None));
        let rt = measure_wav(&pt).unwrap();
        let _ = std::fs::remove_file(&pt);
        let tp = rt.true_peak_dbtp.unwrap();
        assert!(tp > -2.0 && tp < 0.0, "tail intersample peak missed: {tp}");
    }

    #[test]
    fn map_silences_to_ruler_splits_across_trims_and_exports_multi_format_with_ffmpeg() {
        let mut doc = openscreen_core::document::create_empty_document(
            "aud_trim",
            "Trim Silence",
            "2026-12-26T00:00:00Z",
        );
        doc.timeline.clips.push(
            serde_json::from_value(serde_json::json!({
                "id": "c1",
                "assetId": "a1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 6.0,
                "timelineStartSec": 0.0,
                "timelineEndSec": 6.0,
                "origin": "user"
            }))
            .unwrap(),
        );
        // Trim [2..4] removes 2s from the middle of a 0..4s programme silence.
        doc.timeline
            .trim_ranges
            .push(openscreen_core::document::AxcutTrimRange {
                id: "t1".into(),
                asset_id: "a1".into(),
                clip_id: Some("c1".into()),
                start_sec: 2.0,
                end_sec: 4.0,
                reason: "cut".into(),
                origin: openscreen_core::document::RegionOrigin::User,
            });
        let mapped = map_silences_to_ruler(
            &doc,
            &[SilenceSpan {
                start_sec: 1.0,
                end_sec: 3.0,
            }],
        );
        assert_eq!(
            mapped,
            vec![
                SilenceSpan {
                    start_sec: 1.0,
                    end_sec: 2.0,
                },
                SilenceSpan {
                    start_sec: 4.0,
                    end_sec: 5.0,
                },
            ]
        );

        // Multi-format export + measure_media_audio when FFmpeg is available.
        if resolve_ffmpeg().is_ok() {
            let s = tone(-14.0, 1.5, 48_000, 1_000.0, 0.0);
            let src = write_temp_wav("mf-src", &build_wav(&[&s, &s], 48_000, Encoding::S16, false, None));
            doc.timeline.trim_ranges.clear();
            doc.timeline.clips[0].source_end_sec = Some(1.5);
            doc.timeline.clips[0].timeline_end_sec = 1.5;
            doc.assets.push(
                serde_json::from_value(serde_json::json!({
                    "id": "a1",
                    "kind": "video",
                    "label": "src.wav",
                    "originalPath": src.to_string_lossy().into_owned(),
                    "durationSec": 1.5
                }))
                .unwrap(),
            );

            for ext in ["mp3", "m4a", "flac", "ogg"] {
                let out = std::env::temp_dir().join(format!(
                    "openscreen-ar-export-{}-{}.{ext}",
                    std::process::id(),
                    openscreen_core::store::next_unique_id("t")
                ));
                export_audio_file(&doc, &out, ext).unwrap();
                assert!(out.is_file() && std::fs::metadata(&out).unwrap().len() > 0);
                let rep = measure_media_audio(&out).unwrap();
                let _ = std::fs::remove_file(&out);
                assert!(
                    (rep.integrated_lufs.unwrap() - (-14.0)).abs() <= 0.8,
                    "format {ext}: expected ~-14 LUFS, got {:?}",
                    rep.integrated_lufs
                );
            }
            let _ = std::fs::remove_file(&src);
        }
    }

    #[test]
    fn bounded_span_and_window_planner_clamp_omitted_and_oversized_end_sec() {
        // Omitted endSec and huge endSec (86,400s / 999,999s) must clamp identically.
        assert_eq!(resolve_bounded_span(None, None, Some(3.5)), Some((0.0, 3.5)));
        assert_eq!(
            resolve_bounded_span(Some(0.0), Some(86_400.0), Some(3.5)),
            Some((0.0, 3.5))
        );
        assert_eq!(
            resolve_bounded_span(Some(0.0), Some(999_999.0), Some(3.5)),
            Some((0.0, 3.5))
        );
        assert_eq!(
            resolve_bounded_span(Some(10.0), Some(86_400.0), Some(3.5)),
            Some((10.0, 10.0))
        );

        // A 2-hour recording splits into <= MAX_DECODE_WINDOW_SEC chunks (never 16.59 GB!).
        let (s, e) = resolve_bounded_span(None, Some(86_400.0), Some(7_200.0)).unwrap();
        let windows = plan_decode_windows(s, e, MAX_DECODE_WINDOW_SEC);
        assert_eq!(windows.len(), 360);
        for (ws, we) in &windows {
            assert!(
                we - ws <= MAX_DECODE_WINDOW_SEC + 1e-9,
                "window [{ws}, {we}] exceeded MAX_DECODE_WINDOW_SEC"
            );
        }
        assert!((windows.first().unwrap().0 - 0.0).abs() < 1e-9);
        assert!((windows.last().unwrap().1 - 7_200.0).abs() < 1e-9);

        // Even when duration is unknown or 24h, per-asset decode window never exceeds MAX_DECODE_WINDOW_SEC.
        let (ws_unknown, we_unknown) =
            compute_asset_window_bounds(0.0, None, MAX_DECODE_WINDOW_SEC).unwrap();
        assert!((we_unknown - ws_unknown - MAX_DECODE_WINDOW_SEC).abs() < 1e-9);
        let (ws_24h, we_24h) =
            compute_asset_window_bounds(0.0, Some(86_400.0), MAX_DECODE_WINDOW_SEC).unwrap();
        assert!((we_24h - ws_24h - MAX_DECODE_WINDOW_SEC).abs() < 1e-9);
        let (ws_short, we_short) =
            compute_asset_window_bounds(0.0, Some(3.25), MAX_DECODE_WINDOW_SEC).unwrap();
        assert!((we_short - ws_short - 3.25).abs() < 1e-9);
    }

    #[test]
    fn chunked_multi_window_accumulation_matches_single_pass_across_boundaries() {
        let sr = 48_000u32;
        // 5.0s signal: 1.5s tone + 1.2s silence (crosses 2.0s chunk boundary!) + 2.3s tone.
        let mut full = tone(-14.0, 1.5, sr, 1_000.0, 0.0);
        full.extend(silence(1.2, sr));
        full.extend(tone(-14.0, 2.3, sr, 1_000.0, 0.0));

        // Single-pass reference.
        let mut ref_meter = AudioMeter::new(sr, 2);
        for &x in &full {
            let s = (x as f32) as f64;
            ref_meter.push(&[s, s]);
        }
        let single_pass = ref_meter.finish();

        // Multi-window chunked measurement with 1.0s windows (crossing the silence at 2.0s!).
        let windows = plan_decode_windows(0.0, 5.0, 1.0);
        assert_eq!(windows.len(), 5);
        let chunked = measure_chunked_stereo_windows(sr, &windows, |w_start, w_end| {
            let a = (w_start * sr as f64).round() as usize;
            let b = (w_end * sr as f64).round() as usize;
            let slice: Vec<f32> = full[a..b].iter().map(|&v| v as f32).collect();
            Ok(Some((slice.clone(), slice)))
        })
        .unwrap();

        assert!((chunked.duration_sec - single_pass.duration_sec).abs() < 1e-6);
        assert!(
            (chunked.integrated_lufs.unwrap() - single_pass.integrated_lufs.unwrap()).abs() < 1e-6
        );
        assert!(
            (chunked.true_peak_dbtp.unwrap() - single_pass.true_peak_dbtp.unwrap()).abs() < 1e-6
        );
        assert!((chunked.rms_dbfs.unwrap() - single_pass.rms_dbfs.unwrap()).abs() < 1e-6);
        assert_eq!(chunked.silences.len(), 1);
        assert_eq!(chunked.silences, single_pass.silences);
        assert!((chunked.silences[0].start_sec - 1.5).abs() < 0.02);
        assert!((chunked.silences[0].end_sec - 2.7).abs() < 0.02);
    }

    #[test]
    fn measure_media_and_document_handle_omitted_and_huge_end_sec_identically() {
        let mut sig = tone(-14.0, 1.0, 48_000, 1_000.0, 0.0);
        sig.extend(silence(0.8, 48_000));
        sig.extend(tone(-14.0, 1.0, 48_000, 1_000.0, 0.0));
        let wav_path = write_temp_wav(
            "huge-end-wav",
            &build_wav(&[&sig, &sig], 48_000, Encoding::S16, false, None),
        );

        let r_omitted = measure_media_audio(&wav_path).unwrap();
        let r_86400 = measure_media_audio_window(&wav_path, Some(0.0), Some(86_400.0)).unwrap();
        let r_999999 = measure_media_audio_window(&wav_path, None, Some(999_999.0)).unwrap();
        assert_eq!(r_omitted, r_86400);
        assert_eq!(r_omitted, r_999999);
        assert!((r_omitted.duration_sec - 2.8).abs() < 0.01);
        assert_eq!(r_omitted.silences.len(), 1);

        let mut doc = openscreen_core::document::create_empty_document(
            "aud_huge_end",
            "Huge EndSec Test",
            "2026-12-27T00:00:00Z",
        );
        doc.assets.push(
            serde_json::from_value(serde_json::json!({
                "id": "a1",
                "kind": "video",
                "label": "clip.wav",
                "originalPath": wav_path.to_string_lossy().into_owned(),
                "durationSec": 2.8
            }))
            .unwrap(),
        );
        doc.timeline.clips.push(
            serde_json::from_value(serde_json::json!({
                "id": "c1",
                "assetId": "a1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 2.8,
                "timelineStartSec": 0.0,
                "timelineEndSec": 2.8,
                "origin": "user"
            }))
            .unwrap(),
        );

        let d_omitted = measure_document_audio(&doc, None).unwrap();
        let d_86400 =
            measure_document_audio_window(&doc, None, Some(0.0), Some(86_400.0)).unwrap();
        let d_999999 =
            measure_document_audio_window(&doc, None, None, Some(999_999.0)).unwrap();
        assert_eq!(d_omitted, d_86400);
        assert_eq!(d_omitted, d_999999);
        assert!((d_omitted.duration_sec - 2.8).abs() < 0.01);
        // Document mix must match standalone file measurement identically (edge-straddling
        // 400ms BS.1770 blocks around the 0.8s silence shift integrated LUFS slightly below -14).
        let doc_lufs = d_omitted.integrated_lufs.unwrap();
        let wav_lufs = r_omitted.integrated_lufs.unwrap();
        assert!(
            (doc_lufs - wav_lufs).abs() < 0.05,
            "doc LUFS ({doc_lufs:.3}) should match WAV LUFS ({wav_lufs:.3})"
        );
        assert!(
            (-16.0..=-13.5).contains(&doc_lufs),
            "unexpected doc LUFS: {doc_lufs:.3}"
        );
        assert_eq!(d_omitted.silences.len(), 1);

        // Also test a real non-WAV container (.m4a) inside a project document (the exact
        // RC12 OOM code path where `decode_clip_audio(path, 0.0, 86_400.0)` previously crashed).
        if resolve_ffmpeg().is_ok() {
            let m4a_path = std::env::temp_dir().join(format!(
                "openscreen-ar-nonwav-{}-{}.m4a",
                std::process::id(),
                openscreen_core::store::next_unique_id("m")
            ));
            export_audio_file(&doc, &m4a_path, "m4a").unwrap();

            let m_omitted = measure_media_audio(&m4a_path).unwrap();
            let m_86400 =
                measure_media_audio_window(&m4a_path, Some(0.0), Some(86_400.0)).unwrap();
            assert!((m_omitted.duration_sec - m_86400.duration_sec).abs() < 0.02);
            assert!(
                (m_omitted.integrated_lufs.unwrap() - m_86400.integrated_lufs.unwrap()).abs()
                    < 0.05
            );

            doc.assets[0].original_path = m4a_path.to_string_lossy().into_owned();
            doc.assets[0].duration_sec = None; // verify probing + bounded window without asset duration
            let dm_omitted = measure_document_audio(&doc, None).unwrap();
            let dm_86400 =
                measure_document_audio_window(&doc, None, Some(0.0), Some(86_400.0)).unwrap();
            assert_eq!(dm_omitted, dm_86400);
            assert!((dm_omitted.duration_sec - 2.8).abs() < 0.02);
            assert!(
                (dm_omitted.integrated_lufs.unwrap() - m_omitted.integrated_lufs.unwrap()).abs()
                    < 0.5,
                "doc m4a LUFS ({:?}) vs file m4a LUFS ({:?})",
                dm_omitted.integrated_lufs,
                m_omitted.integrated_lufs
            );

            let _ = std::fs::remove_file(&m4a_path);
        }

        let _ = std::fs::remove_file(&wav_path);
    }

    #[test]
    fn document_mix_streams_across_multiple_decode_windows_accurately() {
        // 22.0s audio (> MAX_DECODE_WINDOW_SEC = 20.0s) with a 1.5s silence crossing
        // the 20.0s window boundary (`19.5s..21.0s`).
        let mut sig = tone(-14.0, 19.5, 48_000, 1_000.0, 0.0);
        sig.extend(silence(1.5, 48_000));
        sig.extend(tone(-14.0, 1.0, 48_000, 1_000.0, 0.0));
        let wav_path = write_temp_wav(
            "multi-win-22s",
            &build_wav(&[&sig, &sig], 48_000, Encoding::S16, false, None),
        );

        let mut doc = openscreen_core::document::create_empty_document(
            "aud_multi_win",
            "Multi Window 22s",
            "2026-12-27T00:00:00Z",
        );
        doc.assets.push(
            serde_json::from_value(serde_json::json!({
                "id": "a1",
                "kind": "video",
                "label": "long.wav",
                "originalPath": wav_path.to_string_lossy().into_owned(),
                "durationSec": 22.0
            }))
            .unwrap(),
        );
        doc.timeline.clips.push(
            serde_json::from_value(serde_json::json!({
                "id": "c1",
                "assetId": "a1",
                "sourceStartSec": 0.0,
                "sourceEndSec": 22.0,
                "timelineStartSec": 0.0,
                "timelineEndSec": 22.0,
                "origin": "user"
            }))
            .unwrap(),
        );

        let report = measure_document_audio(&doc, None).unwrap();
        let _ = std::fs::remove_file(&wav_path);

        assert!((report.duration_sec - 22.0).abs() < 0.01);
        assert!((report.integrated_lufs.unwrap() - (-14.0)).abs() <= 0.5);
        assert!((report.true_peak_dbtp.unwrap() - (-14.0)).abs() <= 0.2);
        assert_eq!(report.silences.len(), 1, "silences={:?}", report.silences);
        assert!((report.silences[0].start_sec - 19.5).abs() < 0.05);
        assert!((report.silences[0].end_sec - 21.0).abs() < 0.05);
    }
}
