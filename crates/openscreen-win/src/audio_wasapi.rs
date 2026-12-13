//! Real-time WASAPI audio output (`#[cfg(windows)]`) driven by `openscreen-core::audio_live`.
//!
//! Feeds stereo f32 PCM blocks from `MasterAvClock` + `resolve_audio_mix` + `mix_pcm_buffers`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::Result;

use openscreen_core::audio_live::{
    mix_pcm_buffers, resolve_audio_mix, AudioMixerPlan, MasterAvClock,
};
use openscreen_core::document::AxcutDocument;

/// Lock-free UI <-> WASAPI playback clock bridge.
///
/// - The WASAPI render thread is the **sole** author of playback advancement when active,
///   publishing hardware-heard presentation time (`written - queued_padding`) atomically.
/// - The Win32 UI thread reads smoothly interpolated heard time (`read_heard_state`) and
///   submits play/pause/seek requests via atomics — **zero mutex contention** on `WM_MOUSEMOVE`
///   or `pump_once()`.
pub struct AtomicPlaybackClock {
    origin: Instant,
    playing: AtomicBool,
    wasapi_active: AtomicBool,
    /// Last published hardware-heard timeline position (f64 bits).
    heard_base_bits: AtomicU64,
    /// Last published write-head ceiling (f64 bits) so interpolation stays bounded.
    written_ceil_bits: AtomicU64,
    /// Last published effective playback rate (f64 bits, honoring speed regions).
    rate_bits: AtomicU64,
    /// Monotonic nanoseconds since `origin` when `heard_base_bits` was published.
    publish_ns: AtomicU64,
    /// Pending UI seek target (f64 bits) + generation counter.
    pending_seek_bits: AtomicU64,
    pending_seek_gen: AtomicU64,
    applied_seek_gen: AtomicU64,
    /// Pending UI play/pause toggle generation so UI changes override stale WASAPI state.
    play_cmd_gen: AtomicU64,
    applied_play_gen: AtomicU64,
    play_cmd_val: AtomicBool,
    /// Monotonic floor to prevent sub-millisecond backward jitter between WASAPI wakes.
    last_reported_bits: AtomicU64,
}

impl Default for AtomicPlaybackClock {
    fn default() -> Self {
        Self::new()
    }
}

impl AtomicPlaybackClock {
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
            playing: AtomicBool::new(false),
            wasapi_active: AtomicBool::new(false),
            heard_base_bits: AtomicU64::new(0.0_f64.to_bits()),
            written_ceil_bits: AtomicU64::new(0.0_f64.to_bits()),
            rate_bits: AtomicU64::new(1.0_f64.to_bits()),
            publish_ns: AtomicU64::new(0),
            pending_seek_bits: AtomicU64::new(0.0_f64.to_bits()),
            pending_seek_gen: AtomicU64::new(0),
            applied_seek_gen: AtomicU64::new(0),
            play_cmd_gen: AtomicU64::new(0),
            applied_play_gen: AtomicU64::new(0),
            play_cmd_val: AtomicBool::new(false),
            last_reported_bits: AtomicU64::new(0.0_f64.to_bits()),
        }
    }

    fn now_ns(&self) -> u64 {
        self.origin.elapsed().as_nanos().min(u64::MAX as u128) as u64
    }

    pub fn set_wasapi_active(&self, active: bool) {
        self.wasapi_active.store(active, Ordering::Release);
    }

    pub fn is_wasapi_active(&self) -> bool {
        self.wasapi_active.load(Ordering::Acquire)
    }

    /// Lock-free UI seek request (used on `WM_MOUSEMOVE` scrub, keyboard step, click-to-seek).
    pub fn request_seek(&self, sec: f64) {
        let clamped = sec.max(0.0);
        let bits = clamped.to_bits();
        self.pending_seek_bits.store(bits, Ordering::Relaxed);
        self.heard_base_bits.store(bits, Ordering::Relaxed);
        self.written_ceil_bits.store(bits, Ordering::Relaxed);
        self.last_reported_bits.store(bits, Ordering::Relaxed);
        self.publish_ns.store(self.now_ns(), Ordering::Relaxed);
        self.pending_seek_gen.fetch_add(1, Ordering::Release);
    }

    /// Lock-free UI play/pause command.
    pub fn set_playing(&self, playing: bool, current_sec: f64) {
        let clamped = current_sec.max(0.0);
        let bits = clamped.to_bits();
        self.play_cmd_val.store(playing, Ordering::Relaxed);
        self.playing.store(playing, Ordering::Relaxed);
        self.heard_base_bits.store(bits, Ordering::Relaxed);
        self.written_ceil_bits
            .store((clamped + 0.06).to_bits(), Ordering::Relaxed);
        self.last_reported_bits.store(bits, Ordering::Relaxed);
        self.publish_ns.store(self.now_ns(), Ordering::Relaxed);
        self.play_cmd_gen.fetch_add(1, Ordering::Release);
    }

    /// Called by the WASAPI thread to apply any pending UI seek/play commands into `state`.
    pub fn drain_commands_into(&self, state: &mut SharedAudioMixerState) {
        let p_gen = self.play_cmd_gen.load(Ordering::Acquire);
        if p_gen != self.applied_play_gen.load(Ordering::Relaxed) {
            let want_play = self.play_cmd_val.load(Ordering::Relaxed);
            state.clock.playing = want_play;
            self.applied_play_gen.store(p_gen, Ordering::Release);
        }
        let s_gen = self.pending_seek_gen.load(Ordering::Acquire);
        if s_gen != self.applied_seek_gen.load(Ordering::Relaxed) {
            let target = f64::from_bits(self.pending_seek_bits.load(Ordering::Relaxed));
            state.clock.seek(target, &state.doc);
            state.last_write_instant = Instant::now();
            self.applied_seek_gen.store(s_gen, Ordering::Release);
        }
    }

    /// Published by the WASAPI thread right after writing a PCM block into the hardware ring.
    pub fn publish_wasapi_state(
        &self,
        heard_sec: f64,
        written_sec: f64,
        effective_rate: f64,
        playing: bool,
    ) {
        // Ignore stale WASAPI publication if UI just issued a newer seek or play toggle.
        if self.pending_seek_gen.load(Ordering::Acquire)
            != self.applied_seek_gen.load(Ordering::Relaxed)
            || self.play_cmd_gen.load(Ordering::Acquire)
                != self.applied_play_gen.load(Ordering::Relaxed)
        {
            return;
        }
        self.heard_base_bits
            .store(heard_sec.max(0.0).to_bits(), Ordering::Relaxed);
        self.written_ceil_bits
            .store(written_sec.max(heard_sec).max(0.0).to_bits(), Ordering::Relaxed);
        self.rate_bits
            .store(effective_rate.max(0.01).to_bits(), Ordering::Relaxed);
        self.publish_ns.store(self.now_ns(), Ordering::Relaxed);
        self.playing.store(playing, Ordering::Release);
        if !playing {
            self.last_reported_bits
                .store(written_sec.max(0.0).to_bits(), Ordering::Relaxed);
        }
    }

    /// Lock-free read of smoothly interpolated hardware-heard playback time & playing state.
    pub fn read_heard_state(&self) -> (f64, bool) {
        let playing = self.playing.load(Ordering::Acquire);
        let base = f64::from_bits(self.heard_base_bits.load(Ordering::Relaxed));
        if !playing {
            let ceil = f64::from_bits(self.written_ceil_bits.load(Ordering::Relaxed));
            return (ceil.max(base), false);
        }
        let ceil = f64::from_bits(self.written_ceil_bits.load(Ordering::Relaxed));
        let rate = f64::from_bits(self.rate_bits.load(Ordering::Relaxed)).clamp(0.05, 16.0);
        let pub_ns = self.publish_ns.load(Ordering::Relaxed);
        let now_ns = self.now_ns();
        let elapsed = (now_ns.saturating_sub(pub_ns) as f64 / 1_000_000_000.0).clamp(0.0, 0.030);
        let interp = (base + elapsed * rate).clamp(0.0, ceil.max(base));
        let prev = f64::from_bits(self.last_reported_bits.load(Ordering::Relaxed));
        // Keep forward playback strictly monotonic within small jitter bounds.
        let mono = if interp + 0.050 >= prev && interp < prev {
            prev
        } else {
            interp
        };
        self.last_reported_bits
            .store(mono.to_bits(), Ordering::Relaxed);
        (mono, true)
    }
}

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
    pub last_padding_sec: f64,
    pub last_write_instant: Instant,
    pub last_effective_rate: f64,
    pub atomic_clock: Arc<AtomicPlaybackClock>,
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
        let mut amp = 0.0_f32;
        for &s in &pcm[start..end] {
            amp = amp.max(s.abs());
        }
        global_max = global_max.max(amp);
        peaks.push(amp.clamp(0.0, 1.0));
    }
    if global_max <= 1e-4 {
        return Vec::new();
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
            last_padding_sec: 0.0,
            last_write_instant: Instant::now(),
            last_effective_rate: 1.0,
            atomic_clock: Arc::new(AtomicPlaybackClock::new()),
        }
    }

    /// Hardware-heard timeline position compensated for WASAPI ring-buffer padding (`written - padding`),
    /// smoothly interpolated between 8ms audio thread ticks so video tracks speakers at exact 1.000×.
    pub fn heard_timeline_sec(&self) -> f64 {
        if !self.clock.playing {
            return self.clock.timeline_sec;
        }
        let rate = self.last_effective_rate.max(0.01);
        let base = (self.clock.timeline_sec - self.last_padding_sec * rate).max(0.0);
        let since_write = self.last_write_instant.elapsed().as_secs_f64().clamp(0.0, 0.025);
        (base + since_write * rate).clamp(0.0, self.clock.timeline_sec)
    }

    /// Record the hardware ring-buffer occupancy (in frames) right after writing PCM to WASAPI,
    /// and publish the compensated heard position to `self.atomic_clock`.
    pub fn update_hardware_padding_frames(&mut self, queued_frames_after_write: u32) {
        self.last_padding_sec =
            queued_frames_after_write as f64 / self.sample_rate.max(8_000) as f64;
        self.last_write_instant = Instant::now();
        let rate = self.last_effective_rate.max(0.01);
        let heard = if self.clock.playing {
            (self.clock.timeline_sec - self.last_padding_sec * rate).max(0.0)
        } else {
            self.clock.timeline_sec
        };
        self.atomic_clock.publish_wasapi_state(
            heard,
            self.clock.timeline_sec,
            rate,
            self.clock.playing,
        );
    }

    /// Render interleaved stereo PCM starting at the **pre-advance** `clock.timeline_sec`,
    /// THEN advance `self.clock` by `dt_sec` (fixes off-by-one 50ms skip on playback start!).
    pub fn render_block(&mut self, out_pcm: &mut [f32]) -> AudioClockRenderSnapshot {
        let ch = self.channels as usize;
        let frames = out_pcm.len() / ch.max(1);
        let dt_sec = frames as f64 / self.sample_rate as f64;

        out_pcm.fill(0.0);
        if !self.clock.playing {
            let plan = resolve_audio_mix(
                &self.doc,
                self.clock.timeline_sec,
                self.clock.mute_recording,
            );
            return AudioClockRenderSnapshot {
                plan,
                sample_rate: self.sample_rate,
                channels: self.channels,
                frames_rendered: frames,
                peak_level: 0.0,
            };
        }

        // Resolve mix plan at PRE-ADVANCE position so sample 0 matches `clock.timeline_sec`!
        let start_timeline_sec = self.clock.timeline_sec;
        let start_plan =
            resolve_audio_mix(&self.doc, start_timeline_sec, self.clock.mute_recording);
        let rate = start_plan.playback_rate.max(0.1);
        self.last_effective_rate = rate;
        self.last_write_instant = Instant::now();

        if let Some((left, right)) = &self.decoded_pcm {
            let start_sec = start_plan.source_time_sec.unwrap_or(start_timeline_sec);
            let gain = if start_plan.primary_muted {
                0.0
            } else {
                start_plan.primary_gain * self.output_gain_linear.clamp(0.0, 4.0)
            };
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
            let _ = self.clock.advance(dt_sec, &self.doc);
            let peak_level = out_pcm.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
            return AudioClockRenderSnapshot {
                plan: start_plan,
                sample_rate: self.sample_rate,
                channels: self.channels,
                frames_rendered: frames,
                peak_level,
            };
        }

        if !self.synthesize_test_tone {
            let _ = self.clock.advance(dt_sec, &self.doc);
            return AudioClockRenderSnapshot {
                plan: start_plan,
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

        let aux_gain: f32 = start_plan.tracks.iter().map(|t| t.gain).sum();
        let master_gain = self.output_gain_linear.clamp(0.0, 4.0);
        let mixed = mix_pcm_buffers(
            &[
                (&primary_buf, start_plan.primary_gain * master_gain),
                (&track_buf, aux_gain * master_gain),
            ],
            out_pcm.len(),
        );
        out_pcm.copy_from_slice(&mixed);
        let _ = self.clock.advance(dt_sec, &self.doc);
        let peak_level = out_pcm.iter().fold(0.0_f32, |m, s| m.max(s.abs()));

        AudioClockRenderSnapshot {
            plan: start_plan,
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
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::thread::JoinHandle;
    use std::time::Duration;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Media::Audio::{
        eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioRenderClient,
        IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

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
            let atomic_clock = if let Ok(mut guard) = state.lock() {
                guard.sample_rate = endpoint.sample_rate;
                guard.atomic_clock.set_wasapi_active(true);
                Arc::clone(&guard.atomic_clock)
            } else {
                Arc::new(AtomicPlaybackClock::new())
            };
            let atomic_for_drop = Arc::clone(&atomic_clock);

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
                            if let Ok(mut guard) = state.lock() {
                                atomic_clock.drain_commands_into(&mut guard);
                                if avail > 0 {
                                    scratch.resize(avail * 2, 0.0);
                                    guard.render_block(&mut scratch);
                                }
                                let queued_after = if avail > 0 {
                                    padding.saturating_add(avail as u32)
                                } else {
                                    padding
                                };
                                guard.update_hardware_padding_frames(queued_after);
                            }
                            if avail > 0 {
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
                    atomic_clock.set_wasapi_active(false);
                    CoUninitialize();
                })?;

            let _ = atomic_for_drop;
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

    /// Persistent event-driven WASAPI capture VU meter bound to the exact selected microphone
    /// endpoint (`endpoint_id`, falling back to the OS default mic when empty/unavailable).
    /// Eliminates 140 ms open/sleep/close thread churn and updates smoothed peak level at 30–60 Hz.
    pub struct SelectedMicMeter {
        endpoint_id: String,
        stop: Arc<AtomicBool>,
        level_bits: Arc<AtomicU32>,
        wake_event: isize,
        join: Option<JoinHandle<()>>,
    }

    impl SelectedMicMeter {
        pub fn start(endpoint_id: &str) -> Result<Self> {
            let ev = unsafe { CreateEventW(None, false, false, None)? };
            let wake_event = ev.0 as isize;
            let stop = Arc::new(AtomicBool::new(false));
            let level_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));

            let ep_id = endpoint_id.trim().to_string();
            let ep_clone = ep_id.clone();
            let stop_bg = Arc::clone(&stop);
            let bits_bg = Arc::clone(&level_bits);

            let join = std::thread::Builder::new()
                .name("openscreen-mic-meter".to_string())
                .spawn(move || unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    let evt_handle = HANDLE(wake_event as *mut c_void);
                    let _run: Result<()> = (|| {
                        let enumerator: IMMDeviceEnumerator =
                            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                        let device = if !ep_clone.is_empty() {
                            let wide: Vec<u16> =
                                ep_clone.encode_utf16().chain(std::iter::once(0)).collect();
                            enumerator
                                .GetDevice(PCWSTR(wide.as_ptr()))
                                .or_else(|_| enumerator.GetDefaultAudioEndpoint(eCapture, eConsole))?
                        } else {
                            enumerator.GetDefaultAudioEndpoint(eCapture, eConsole)?
                        };
                        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                        let mix_ptr = client.GetMixFormat()?;
                        let mix_fmt = *mix_ptr;
                        let sr = mix_fmt.nSamplesPerSec.max(16_000);
                        let ch = mix_fmt.nChannels.clamp(1, 2);
                        let req_fmt = WAVEFORMATEX {
                            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                            nChannels: ch,
                            nSamplesPerSec: sr,
                            nAvgBytesPerSec: sr * (ch as u32) * 4,
                            nBlockAlign: ch * 4,
                            wBitsPerSample: 32,
                            cbSize: 0,
                        };
                        let use_event = client
                            .Initialize(
                                AUDCLNT_SHAREMODE_SHARED,
                                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                                400_000, // 40 ms shared buffer
                                0,
                                &req_fmt,
                                None,
                            )
                            .is_ok();
                        if !use_event {
                            client.Initialize(
                                AUDCLNT_SHAREMODE_SHARED,
                                0,
                                400_000,
                                0,
                                &req_fmt,
                                None,
                            )?;
                        } else {
                            client.SetEventHandle(evt_handle)?;
                        }
                        CoTaskMemFree(Some(mix_ptr.cast()));
                        let cap_client: IAudioCaptureClient = client.GetService()?;
                        client.Start()?;

                        let mut smoothed = 0.0_f32;
                        while !stop_bg.load(Ordering::Acquire) {
                            if use_event {
                                let _ = WaitForSingleObject(evt_handle, 50);
                            } else {
                                std::thread::sleep(Duration::from_millis(20));
                            }
                            if stop_bg.load(Ordering::Acquire) {
                                break;
                            }
                            let mut peak = 0.0_f32;
                            while cap_client.GetNextPacketSize().unwrap_or(0) > 0 {
                                let mut data: *mut u8 = std::ptr::null_mut();
                                let mut frames: u32 = 0;
                                let mut flags: u32 = 0;
                                if cap_client
                                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                                    .is_ok()
                                {
                                    if !data.is_null()
                                        && (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) == 0
                                    {
                                        let count = (frames as usize) * (ch as usize);
                                        let slice = std::slice::from_raw_parts(
                                            data as *const f32,
                                            count,
                                        );
                                        for &s in slice {
                                            peak = peak.max(s.abs());
                                        }
                                    }
                                    let _ = cap_client.ReleaseBuffer(frames);
                                } else {
                                    break;
                                }
                            }
                            // Fast attack, smooth visual decay matching v2.5.0 AnalyserNode feel.
                            let target = (peak * 1.45).clamp(0.0, 1.0);
                            smoothed = if target > smoothed {
                                target
                            } else {
                                (smoothed * 0.72).max(0.0)
                            };
                            bits_bg.store(smoothed.to_bits(), Ordering::Relaxed);
                        }
                        let _ = client.Stop();
                        Ok(())
                    })();
                    bits_bg.store(0.0_f32.to_bits(), Ordering::Relaxed);
                    CoUninitialize();
                })?;

            Ok(Self {
                endpoint_id: ep_id,
                stop,
                level_bits,
                wake_event,
                join: Some(join),
            })
        }

        pub fn matches_endpoint(&self, endpoint_id: &str) -> bool {
            self.endpoint_id == endpoint_id.trim()
        }

        pub fn level(&self) -> f32 {
            f32::from_bits(self.level_bits.load(Ordering::Relaxed))
        }
    }

    impl Drop for SelectedMicMeter {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            unsafe {
                let _ = SetEvent(HANDLE(self.wake_event as *mut c_void));
            }
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
            unsafe {
                let _ = CloseHandle(HANDLE(self.wake_event as *mut c_void));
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

    #[test]
    fn wasapi_single_master_clock_advances_at_1x_reads_before_advance_and_compensates_padding() {
        let mut doc = create_empty_document("w_1x", "1x Clock Test", "2026-12-13T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(10.0),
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
            source_end_sec: Some(10.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 10.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "primary".into(),
            crop_region: None,
            rotation: None,
        });

        // Build deterministic decoded PCM where sample[i] == i / 48000.0 so we can prove
        // sample 0 of block 0 comes from t=0.000s (pre-advance!), NOT t=0.050s!
        let sr = 48_000usize;
        let pcm: Vec<f32> = (0..(sr * 3)).map(|i| (i as f32) / (sr as f32)).collect();
        let mut mixer = SharedAudioMixerState::new(doc, 48_000);
        mixer.decoded_pcm = Some((pcm.clone(), pcm));
        mixer.atomic_clock.set_wasapi_active(true);
        mixer.atomic_clock.set_playing(true, 0.0);

        // Simulate initial 50ms ring fill (2400 frames) followed by 250 × 8ms ticks (2.000s total).
        let ac = Arc::clone(&mixer.atomic_clock);
        let mut buf_init = vec![0.0_f32; 2400 * 2];
        ac.drain_commands_into(&mut mixer);
        let snap0 = mixer.render_block(&mut buf_init);
        mixer.update_hardware_padding_frames(2400);
        assert!(
            buf_init[0].abs() < 1e-4,
            "first PCM sample must come from pre-advance t=0.0s, got {}",
            buf_init[0]
        );
        assert!(
            (snap0.plan.timeline_sec - 0.0).abs() < 1e-6,
            "first block plan must evaluate pre-advance at t=0.0s"
        );
        // After 50ms ring fill, write head is 0.050s and padding is 0.050s -> heard time ~ 0.000s!
        let (heard0, playing0) = ac.read_heard_state();
        assert!(playing0);
        assert!(
            heard0 < 0.015,
            "heard time after 50ms initial fill must compensate 50ms hardware padding (got {heard0})"
        );

        let mut buf_tick = vec![0.0_f32; 384 * 2]; // exact 8.000 ms @ 48 kHz
        for _ in 0..250 {
            ac.drain_commands_into(&mut mixer);
            mixer.render_block(&mut buf_tick);
            // Ring remains full at 2400 frames (2016 existing + 384 written)
            mixer.update_hardware_padding_frames(2400);
        }
        // Write head = 0.050 + 250 * 0.008 = 2.050s; heard = 2.050 - 0.050 = 2.000s (exact 1.000×!)
        assert!(
            (mixer.clock.timeline_sec - 2.050).abs() < 0.002,
            "write head must advance by exact 2.050s, got {}",
            mixer.clock.timeline_sec
        );
        let (heard_2s, playing_2s) = ac.read_heard_state();
        assert!(playing_2s);
        assert!(
            (heard_2s - 2.000).abs() < 0.030,
            "heard timeline after 2.000s of 48kHz audio must be ~2.000s (1.00×), got {heard_2s}"
        );

        // Lock-free UI seek immediately moves heard state & snaps WASAPI clock on next tick
        ac.request_seek(4.5);
        let (heard_seek, _) = ac.read_heard_state();
        assert!((heard_seek - 4.5).abs() < 0.001);
        ac.drain_commands_into(&mut mixer);
        assert!((mixer.clock.timeline_sec - 4.5).abs() < 0.001);
    }
}
