//! Real-time WASAPI audio output (`#[cfg(windows)]`) driven by `openscreen-core::audio_live`.
//!
//! Feeds stereo f32 PCM blocks from `MasterAvClock` + `resolve_audio_mix` + `mix_pcm_buffers`.

use std::sync::{Arc, Mutex};

use anyhow::Result;

use openscreen_core::audio_live::{mix_pcm_buffers, AudioMixerPlan, MasterAvClock};
use openscreen_core::document::AxcutDocument;

#[derive(Debug, Clone, PartialEq)]
pub struct AudioClockRenderSnapshot {
    pub plan: AudioMixerPlan,
    pub sample_rate: u32,
    pub channels: u16,
    pub frames_rendered: usize,
    pub peak_level: f32,
}

/// Cross-platform audio render scheduler backed by `openscreen_core::audio_live`.
pub struct SharedAudioMixerState {
    pub clock: MasterAvClock,
    pub doc: AxcutDocument,
    pub sample_rate: u32,
    pub channels: u16,
    pub phase: f64,
    pub output_gain_linear: f32,
    pub decoded_pcm: Option<(Vec<f32>, Vec<f32>)>,
    pub waveform_peaks: Option<Vec<f32>>,
    pub synthesize_test_tone: bool,
}

pub fn compute_waveform_peaks(pcm: &[f32], buckets: usize) -> Vec<f32> {
    if pcm.is_empty() || buckets == 0 {
        return Vec::new();
    }
    let chunk = (pcm.len() / buckets).max(1);
    let mut peaks = Vec::with_capacity(buckets);
    let mut global_max = 0.0_f32;
    for b in 0..buckets {
        let start = b * chunk;
        if start >= pcm.len() {
            peaks.push(0.0);
            continue;
        }
        let end = ((b + 1) * chunk).min(pcm.len());
        let mut sum_sq = 0.0_f32;
        for &s in &pcm[start..end] {
            sum_sq += s * s;
        }
        let rms = (sum_sq / ((end - start) as f32)).sqrt();
        global_max = global_max.max(rms);
        peaks.push(rms);
    }
    if global_max > 0.001 {
        for p in &mut peaks {
            *p = (*p / global_max).clamp(0.0, 1.0);
        }
    }
    peaks
}

impl SharedAudioMixerState {
    pub fn new(doc: AxcutDocument, sample_rate: u32) -> Self {
        Self {
            clock: MasterAvClock::default(),
            doc,
            sample_rate: sample_rate.max(8_000),
            channels: 2,
            phase: 0.0,
            output_gain_linear: 1.0,
            decoded_pcm: None,
            waveform_peaks: None,
            synthesize_test_tone: false,
        }
    }

    /// Advance the master A/V clock by `frame_count` audio samples and write interleaved stereo PCM
    /// into `out_pcm` according to `resolve_audio_mix` gains/mutes.
    pub fn render_block(&mut self, out_pcm: &mut [f32]) -> AudioClockRenderSnapshot {
        let ch = self.channels as usize;
        let frames = out_pcm.len() / ch.max(1);
        let dt_sec = frames as f64 / self.sample_rate as f64;
        let plan = self.clock.advance(dt_sec, &self.doc);

        out_pcm.fill(0.0);
        if !self.clock.playing {
            return AudioClockRenderSnapshot {
                plan,
                sample_rate: self.sample_rate,
                channels: self.channels,
                frames_rendered: frames,
                peak_level: 0.0,
            };
        }

        if let Some((left, right)) = &self.decoded_pcm {
            let start_sec = plan.source_time_sec.unwrap_or(plan.timeline_sec);
            let gain = if plan.primary_muted {
                0.0
            } else {
                plan.primary_gain * self.output_gain_linear.clamp(0.0, 4.0)
            };
            let rate = plan.playback_rate.max(0.1);
            let sr = self.sample_rate as f64;
            for i in 0..frames {
                let sample_idx = ((start_sec + (i as f64 / sr) * rate) * 48_000.0).round() as isize;
                if sample_idx >= 0 {
                    let idx = sample_idx as usize;
                    let l = left.get(idx).copied().unwrap_or(0.0) * gain;
                    let r = right.get(idx).copied().unwrap_or(l) * gain;
                    out_pcm[i * ch] = l;
                    if ch > 1 {
                        out_pcm[i * ch + 1] = r;
                    }
                }
            }
            let peak_level = out_pcm.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
            return AudioClockRenderSnapshot {
                plan,
                sample_rate: self.sample_rate,
                channels: self.channels,
                frames_rendered: frames,
                peak_level,
            };
        }

        if !self.synthesize_test_tone {
            return AudioClockRenderSnapshot {
                plan,
                sample_rate: self.sample_rate,
                channels: self.channels,
                frames_rendered: frames,
                peak_level: 0.0,
            };
        }

        // Synthesize deterministic per-source test beds in unit tests,
        // applying exact `resolve_audio_mix` primary/auxiliary gains via `mix_pcm_buffers`.
        let mut primary_buf = vec![0.0_f32; out_pcm.len()];
        let mut track_buf = vec![0.0_f32; out_pcm.len()];
        for i in 0..frames {
            let t = self.phase + (i as f64 / self.sample_rate as f64);
            let p_sample = (t * 440.0 * std::f64::consts::TAU).sin() as f32 * 0.15;
            primary_buf[i * ch] = p_sample;
            if ch > 1 {
                primary_buf[i * ch + 1] = p_sample;
            }
            let tr_sample = (t * 660.0 * std::f64::consts::TAU).sin() as f32 * 0.12;
            track_buf[i * ch] = tr_sample;
            if ch > 1 {
                track_buf[i * ch + 1] = tr_sample;
            }
        }
        self.phase += dt_sec;

        let aux_gain: f32 = plan.tracks.iter().map(|t| t.gain).sum();
        let master_gain = self.output_gain_linear.clamp(0.0, 4.0);
        let mixed = mix_pcm_buffers(
            &[
                (&primary_buf, plan.primary_gain * master_gain),
                (&track_buf, aux_gain * master_gain),
            ],
            out_pcm.len(),
        );
        out_pcm.copy_from_slice(&mixed);
        let peak_level = out_pcm.iter().fold(0.0_f32, |m, s| m.max(s.abs()));

        AudioClockRenderSnapshot {
            plan,
            sample_rate: self.sample_rate,
            channels: self.channels,
            frames_rendered: frames,
            peak_level,
        }
    }
}

#[cfg(windows)]
pub mod wasapi {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::JoinHandle;
    use std::time::Duration;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator,
        AUDCLNT_SHAREMODE_SHARED, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct WasapiEndpointInfo {
        pub sample_rate: u32,
        pub channels: u16,
        pub buffer_frames: u32,
    }

    /// Probe the default Windows WASAPI render endpoint cleanly without asserting a sound card exists.
    pub fn probe_default_render_endpoint() -> Result<WasapiEndpointInfo> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let mix_fmt_ptr = client.GetMixFormat()?;
            let fmt = *mix_fmt_ptr;
            let req_fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                nChannels: 2,
                nSamplesPerSec: fmt.nSamplesPerSec.max(44_100),
                nAvgBytesPerSec: fmt.nSamplesPerSec.max(44_100) * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                0,
                500_000, // 50 ms shared-mode buffer
                0,
                &req_fmt,
                None,
            )?;
            let buffer_frames = client.GetBufferSize()?;
            CoTaskMemFree(Some(mix_fmt_ptr.cast()));
            CoUninitialize();
            Ok(WasapiEndpointInfo {
                sample_rate: req_fmt.nSamplesPerSec,
                channels: req_fmt.nChannels,
                buffer_frames,
            })
        }
    }

    pub struct WasapiOutputEngine {
        stop: Arc<AtomicBool>,
        join: Option<JoinHandle<()>>,
    }

    impl WasapiOutputEngine {
        /// Start a dedicated background WASAPI shared-mode render thread fed by `state`.
        pub fn start(state: Arc<Mutex<SharedAudioMixerState>>) -> Result<Self> {
            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = Arc::clone(&stop);

            // Verify COM + endpoint initialization on startup so missing endpoints surface cleanly.
            let endpoint = probe_default_render_endpoint()?;
            if let Ok(mut guard) = state.lock() {
                guard.sample_rate = endpoint.sample_rate;
            }

            let join = std::thread::Builder::new()
                .name("openscreen-wasapi".to_string())
                .spawn(move || unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    let run_res: Result<()> = (|| {
                        let enumerator: IMMDeviceEnumerator =
                            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
                        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                        let req_fmt = WAVEFORMATEX {
                            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                            nChannels: 2,
                            nSamplesPerSec: endpoint.sample_rate,
                            nAvgBytesPerSec: endpoint.sample_rate * 8,
                            nBlockAlign: 8,
                            wBitsPerSample: 32,
                            cbSize: 0,
                        };
                        client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 500_000, 0, &req_fmt, None)?;
                        let buffer_frames = client.GetBufferSize()?;
                        let render_client: IAudioRenderClient = client.GetService()?;
                        client.Start()?;

                        let mut scratch = Vec::new();
                        while !stop_flag.load(Ordering::Relaxed) {
                            let padding = client.GetCurrentPadding().unwrap_or(buffer_frames);
                            let avail = buffer_frames.saturating_sub(padding) as usize;
                            if avail > 0 {
                                scratch.resize(avail * 2, 0.0);
                                if let Ok(mut guard) = state.lock() {
                                    guard.render_block(&mut scratch);
                                }
                                if let Ok(ptr) = render_client.GetBuffer(avail as u32) {
                                    std::ptr::copy_nonoverlapping(
                                        scratch.as_ptr(),
                                        ptr as *mut f32,
                                        avail * 2,
                                    );
                                    let _ = render_client.ReleaseBuffer(avail as u32, 0);
                                }
                            }
                            std::thread::sleep(Duration::from_millis(8));
                        }
                        let _ = client.Stop();
                        Ok(())
                    })();
                    let _ = run_res;
                    CoUninitialize();
                })?;

            Ok(Self {
                stop,
                join: Some(join),
            })
        }

        pub fn stop(mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    impl Drop for WasapiOutputEngine {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutClip, AxcutRange, RegionOrigin,
    };

    #[test]
    fn wasapi_clock_mixer_advances_and_honors_mute_ranges() {
        let mut doc = create_empty_document("w_aud", "WASAPI Mix", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(6.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(6.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 6.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
        });
        doc.timeline.mute_ranges.push(AxcutRange {
            start_sec: 1.0,
            end_sec: 2.0,
            reason: "muted".into(),
        });

        let mut mixer = SharedAudioMixerState::new(doc, 48_000);
        mixer.synthesize_test_tone = true;
        mixer.clock.playing = true;
        let mut buf = vec![0.0_f32; 4800 * 2]; // 100 ms stereo
        let snap1 = mixer.render_block(&mut buf);
        assert!(snap1.peak_level > 0.0);
        assert!(!snap1.plan.primary_muted);

        // Seek inside mute range -> primary muted, peak == 0.
        mixer.clock.timeline_sec = 1.2;
        let snap2 = mixer.render_block(&mut buf);
        assert!(snap2.plan.primary_muted);
        assert_eq!(snap2.peak_level, 0.0);
    }

    #[cfg(windows)]
    #[test]
    fn windows_wasapi_endpoint_probe_does_not_panic() {
        // CI Windows runners may have no audio device; verify either clean Ok or clean Err without panic.
        let _probe = wasapi::probe_default_render_endpoint();
    }
}
