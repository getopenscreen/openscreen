//! Studio Voice Enhance DSP — zero-allocation, `#![forbid(unsafe_code)]`.
//!
//! Canonical 85 Hz first-order high-pass rumble removal + +3.5 dB vocal presence
//! lift + `tanh` soft-clipping shared across live preview and compositor export so
//! Preview == Export audio parity holds by construction.

#![forbid(unsafe_code)]

use std::f32::consts::TAU;

/// First-order high-pass cutoff frequency (Hz) for rumble removal.
pub const VOICE_ENHANCE_HPF_HZ: f32 = 85.0;

/// Linear vocal presence gain (+3.5 dB ≈ `10^(3.5/20)`).
pub const VOICE_ENHANCE_BOOST: f32 = 1.496;

/// Fallback sample rate used when callers pass a non-positive or non-finite rate.
const FALLBACK_SAMPLE_RATE_HZ: f32 = 48_000.0;

/// Stateful, allocation-free Voice Enhance filter supporting mono and stereo streams.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceEnhanceDsp {
    alpha: f32,
    prev_in: [f32; 2],
    prev_out: [f32; 2],
}

impl VoiceEnhanceDsp {
    /// Construct a new processor configured for `sample_rate_hz`.
    pub const fn new(sample_rate_hz: f32) -> Self {
        let sr = if sample_rate_hz.is_finite() && sample_rate_hz > 0.0 {
            sample_rate_hz
        } else {
            FALLBACK_SAMPLE_RATE_HZ
        };
        let dt = 1.0_f32 / sr;
        let rc = 1.0_f32 / (TAU * VOICE_ENHANCE_HPF_HZ);
        let alpha = rc / (rc + dt);
        Self {
            alpha,
            prev_in: [0.0; 2],
            prev_out: [0.0; 2],
        }
    }

    /// Return the computed first-order HPF smoothing coefficient (`rc / (rc + dt)`).
    #[inline]
    pub const fn alpha(&self) -> f32 {
        self.alpha
    }

    /// Reset internal filter state (e.g. on seek or track boundary).
    #[inline]
    pub fn reset(&mut self) {
        self.prev_in = [0.0; 2];
        self.prev_out = [0.0; 2];
    }

    #[inline]
    fn step(&mut self, channel: usize, x: f32) -> f32 {
        let y = self.alpha * (self.prev_out[channel] + x - self.prev_in[channel]);
        self.prev_in[channel] = x;
        self.prev_out[channel] = y;
        (y * VOICE_ENHANCE_BOOST).tanh()
    }

    /// Process interleaved stereo `[L0, R0, L1, R1, ...]` samples in place.
    ///
    /// Any trailing odd sample (incomplete frame) is processed on channel 0.
    #[inline]
    pub fn process_interleaved_stereo(&mut self, buf: &mut [f32]) {
        let mut iter = buf.chunks_exact_mut(2);
        for frame in &mut iter {
            frame[0] = self.step(0, frame[0]);
            frame[1] = self.step(1, frame[1]);
        }
        if let Some(last) = iter.into_remainder().first_mut() {
            *last = self.step(0, *last);
        }
    }

    /// Process a mono buffer in place (using channel 0 state).
    #[inline]
    pub fn process_mono(&mut self, buf: &mut [f32]) {
        for sample in buf.iter_mut() {
            *sample = self.step(0, *sample);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_match_canonical_spec() {
        assert_eq!(VOICE_ENHANCE_HPF_HZ, 85.0);
        assert_eq!(VOICE_ENHANCE_BOOST, 1.496);
    }

    #[test]
    fn hpf_attenuates_dc_offset_to_near_zero() {
        let mut dsp = VoiceEnhanceDsp::new(48_000.0);
        let mut buf = vec![0.5_f32; 48_000];
        dsp.process_mono(&mut buf);
        assert!(
            buf.last().copied().unwrap().abs() < 1e-4,
            "expected DC to decay, got {}",
            buf.last().copied().unwrap()
        );
    }

    #[test]
    fn passes_and_boosts_1khz_signal_with_soft_clip() {
        let sr = 48_000.0_f32;
        let mut dsp = VoiceEnhanceDsp::new(sr);
        let mut buf: Vec<f32> = (0..4800)
            .map(|i| 0.2 * (TAU * 1000.0 * i as f32 / sr).sin())
            .collect();
        dsp.process_mono(&mut buf);
        // Steady-state peak after settling should be near tanh(0.2 * 1.496) ≈ 0.2905.
        let tail_peak = buf[2400..].iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
        let expected = (0.2 * VOICE_ENHANCE_BOOST).tanh();
        assert!(
            (tail_peak - expected).abs() < 0.01,
            "tail_peak={tail_peak} expected≈{expected}"
        );
    }

    #[test]
    fn stereo_channels_are_independent_and_match_mono() {
        let sr = 48_000.0_f32;
        let left_src: Vec<f32> = (0..256)
            .map(|i| 0.3 * (TAU * 440.0 * i as f32 / sr).sin())
            .collect();
        let right_src: Vec<f32> = (0..256)
            .map(|i| 0.6 * (TAU * 1200.0 * i as f32 / sr).cos())
            .collect();

        let mut mono_l = left_src.clone();
        let mut mono_r = right_src.clone();
        let mut dsp_l = VoiceEnhanceDsp::new(sr);
        let mut dsp_r = VoiceEnhanceDsp::new(sr);
        dsp_l.process_mono(&mut mono_l);
        dsp_r.process_mono(&mut mono_r);

        let mut stereo = Vec::with_capacity(512);
        for (&l, &r) in left_src.iter().zip(right_src.iter()) {
            stereo.push(l);
            stereo.push(r);
        }
        let mut dsp_s = VoiceEnhanceDsp::new(sr);
        dsp_s.process_interleaved_stereo(&mut stereo);

        for i in 0..256 {
            assert_eq!(stereo[i * 2], mono_l[i]);
            assert_eq!(stereo[i * 2 + 1], mono_r[i]);
        }
    }

    #[test]
    fn reset_restores_initial_state() {
        let mut dsp = VoiceEnhanceDsp::new(48_000.0);
        let input = [0.25_f32, -0.5, 0.75, -0.1, 0.4];
        let mut first = input;
        dsp.process_mono(&mut first);

        let mut second = input;
        dsp.process_mono(&mut second);
        assert_ne!(first, second);

        dsp.reset();
        let mut third = input;
        dsp.process_mono(&mut third);
        assert_eq!(first, third);
    }

    #[test]
    fn invalid_sample_rate_falls_back_cleanly() {
        let ref_dsp = VoiceEnhanceDsp::new(48_000.0);
        assert_eq!(VoiceEnhanceDsp::new(0.0).alpha(), ref_dsp.alpha());
        assert_eq!(VoiceEnhanceDsp::new(-44_100.0).alpha(), ref_dsp.alpha());
        assert_eq!(VoiceEnhanceDsp::new(f32::NAN).alpha(), ref_dsp.alpha());
        assert_eq!(VoiceEnhanceDsp::new(f32::INFINITY).alpha(), ref_dsp.alpha());
    }
}
