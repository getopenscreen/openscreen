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

/// Write interleaved float PCM (`-1.0..=1.0`) to a standard 16-bit PCM WAV file.
pub fn write_wav_pcm16(
    path: &std::path::Path,
    sample_rate: u32,
    channels: u16,
    samples_f32: &[f32],
) -> Result<()> {
    use std::io::Write;
    let ch = channels.max(1);
    let sr = sample_rate.max(8_000);
    let data_bytes = (samples_f32.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let byte_rate = sr * (ch as u32) * 2;
    let block_align = ch * 2;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut f = std::fs::File::create(path)?;
    f.write_all(b"RIFF")?;
    f.write_all(&riff_size.to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?; // PCM
    f.write_all(&ch.to_le_bytes())?;
    f.write_all(&sr.to_le_bytes())?;
    f.write_all(&byte_rate.to_le_bytes())?;
    f.write_all(&block_align.to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_bytes.to_le_bytes())?;
    for &s in samples_f32 {
        let clamped = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        f.write_all(&clamped.to_le_bytes())?;
    }
    f.flush()?;
    Ok(())
}

pub fn probe_mic_peak_level() -> f32 {
    #[cfg(windows)]
    {
        wasapi::probe_mic_peak_level()
    }
    #[cfg(not(windows))]
    {
        0.0
    }
}

#[cfg(windows)]
pub mod wasapi {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::JoinHandle;
    use std::time::Duration;
    use windows::Win32::Media::Audio::{
        eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioRenderClient,
        IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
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

    pub fn probe_mic_peak_level() -> f32 {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let res: Result<f32> = (|| {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                let device = enumerator.GetDefaultAudioEndpoint(eCapture, eConsole)?;
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                let mix_ptr = client.GetMixFormat()?;
                let fmt = *mix_ptr;
                let sr = fmt.nSamplesPerSec.max(16_000);
                let req_fmt = WAVEFORMATEX {
                    wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                    nChannels: 1,
                    nSamplesPerSec: sr,
                    nAvgBytesPerSec: sr * 4,
                    nBlockAlign: 4,
                    wBitsPerSample: 32,
                    cbSize: 0,
                };
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 250_000, 0, &req_fmt, None)?;
                CoTaskMemFree(Some(mix_ptr.cast()));
                let cap_client: IAudioCaptureClient = client.GetService()?;
                client.Start()?;
                std::thread::sleep(Duration::from_millis(20));
                let mut peak = 0.0_f32;
                while cap_client.GetNextPacketSize().unwrap_or(0) > 0 {
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames: u32 = 0;
                    let mut flags: u32 = 0;
                    if cap_client
                        .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                        .is_ok()
                    {
                        if !data.is_null() && (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) == 0 {
                            let slice = std::slice::from_raw_parts(data as *const f32, frames as usize);
                            for &s in slice {
                                peak = peak.max(s.abs());
                            }
                        }
                        let _ = cap_client.ReleaseBuffer(frames);
                    } else {
                        break;
                    }
                }
                let _ = client.Stop();
                Ok(peak.clamp(0.0, 1.0))
            })();
            CoUninitialize();
            res.unwrap_or(0.0)
        }
    }

    pub struct VoiceoverRecorder {
        stop: Arc<AtomicBool>,
        join: Option<JoinHandle<()>>,
        samples: Arc<Mutex<(Vec<f32>, u32, u16)>>,
    }

    impl VoiceoverRecorder {
        pub fn start() -> Result<Self> {
            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = Arc::clone(&stop);
            let samples = Arc::new(Mutex::new((Vec::<f32>::new(), 48_000u32, 1u16)));
            let samples_clone = Arc::clone(&samples);

            let join = std::thread::Builder::new()
                .name("openscreen-voiceover-cap".to_string())
                .spawn(move || unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    let run_res: Result<()> = (|| {
                        let enumerator: IMMDeviceEnumerator =
                            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                        let device = enumerator.GetDefaultAudioEndpoint(eCapture, eConsole)?;
                        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                        let mix_ptr = client.GetMixFormat()?;
                        let fmt = *mix_ptr;
                        let sr = fmt.nSamplesPerSec.max(16_000);
                        let ch = fmt.nChannels.clamp(1, 2);
                        let req_fmt = WAVEFORMATEX {
                            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                            nChannels: ch,
                            nSamplesPerSec: sr,
                            nAvgBytesPerSec: sr * (ch as u32) * 4,
                            nBlockAlign: ch * 4,
                            wBitsPerSample: 32,
                            cbSize: 0,
                        };
                        client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 500_000, 0, &req_fmt, None)?;
                        CoTaskMemFree(Some(mix_ptr.cast()));
                        if let Ok(mut g) = samples_clone.lock() {
                            g.1 = sr;
                            g.2 = ch;
                        }
                        let cap_client: IAudioCaptureClient = client.GetService()?;
                        client.Start()?;
                        while !stop_flag.load(Ordering::Relaxed) {
                            while cap_client.GetNextPacketSize().unwrap_or(0) > 0 {
                                let mut data: *mut u8 = std::ptr::null_mut();
                                let mut frames: u32 = 0;
                                let mut flags: u32 = 0;
                                if cap_client
                                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                                    .is_ok()
                                {
                                    let count = (frames as usize) * (ch as usize);
                                    if let Ok(mut g) = samples_clone.lock() {
                                        if (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0
                                            || data.is_null()
                                        {
                                            let new_len = g.0.len() + count;
                                            g.0.resize(new_len, 0.0);
                                        } else {
                                            let slice =
                                                std::slice::from_raw_parts(data as *const f32, count);
                                            g.0.extend_from_slice(slice);
                                        }
                                    }
                                    let _ = cap_client.ReleaseBuffer(frames);
                                } else {
                                    break;
                                }
                            }
                            std::thread::sleep(Duration::from_millis(12));
                        }
                        let _ = client.Stop();
                        Ok(())
                    })();
                    if let Err(err) = run_res {
                        eprintln!("[wasapi] voiceover capture stopped cleanly with error: {err:#}");
                    }
                    CoUninitialize();
                })?;
            Ok(Self {
                stop,
                join: Some(join),
                samples,
            })
        }

        pub fn stop_to_wav(mut self, out_path: &std::path::Path) -> Result<f64> {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
            let (pcm, sr, ch) = match self.samples.lock() {
                Ok(g) => (g.0.clone(), g.1, g.2),
                Err(_) => anyhow::bail!("voiceover buffer poisoned"),
            };
            let frames = pcm.len() / (ch.max(1) as usize);
            let dur = (frames as f64 / sr.max(1) as f64).max(0.25);
            let samples_out = if pcm.is_empty() {
                vec![0.0_f32; (sr as usize / 4) * (ch as usize)]
            } else {
                pcm
            };
            write_wav_pcm16(out_path, sr, ch, &samples_out)?;
            Ok(dur)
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

    #[test]
    fn wav_writer_writes_valid_riff_wave_pcm16() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_wav_test_{}",
            openscreen_core::store::next_unique_id("w")
        ));
        let path = dir.join("voice.wav");
        let pcm = vec![0.25_f32; 4800];
        write_wav_pcm16(&path, 48_000, 1, &pcm).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(bytes.len(), 44 + pcm.len() * 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
