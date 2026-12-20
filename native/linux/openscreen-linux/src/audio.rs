//! Real-time Linux audio playback (PipeWire / PulseAudio) driven by
//! `openscreen_core::audio_live`.
//!
//! Uses dynamic `dlopen("libpulse-simple.so.0")` (PipeWire provides full PulseAudio ABI via
//! `pipewire-pulse`) or `pw-play`/`pacat` subprocess streaming so compilation requires zero
//! extra C `-dev` headers beyond GTK4/Libadwaita.

use std::ffi::{c_char, c_int, c_void, CString};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use openscreen_app::settings_store::resolve_ffmpeg_executable;
use openscreen_core::audio_live::{
    heard_ceiling_in_kept_span, mix_pcm_buffers, next_kept_raw_start_for_doc, resolve_audio_mix,
    AtomicPlaybackClock, AudioMixerPlan, MasterAvClock,
};
use openscreen_core::document::AxcutDocument;

pub const SAMPLE_RATE_HZ: u32 = 48_000;
pub const CHANNELS: u8 = 2;
/// Voice Enhance 1st-order high-pass cutoff frequency (Hz), matching Export & Windows WASAPI.
pub const VOICE_ENHANCE_HPF_HZ: f32 = 85.0;
/// Voice Enhance presence lift (`+3.5 dB` linear gain), matching Export & Windows WASAPI.
pub const VOICE_ENHANCE_BOOST: f32 = 1.496;

/// Read `legacyEditor["voiceEnhance"]` (defaults to `false`).
pub fn doc_voice_enhance_enabled(doc: &AxcutDocument) -> bool {
    doc.legacy_editor
        .as_ref()
        .and_then(|v| v.get("voiceEnhance"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Real-time Voice Enhance DSP matching Export (`crates/compositor/src/audio.rs:74-92`)
/// and Windows WASAPI live preview (`audio_wasapi.rs:908-924`):
/// 85 Hz 1st-order high-pass rumble removal + `+3.5 dB` (`1.496`) boost + `tanh()` soft-clipper.
#[derive(Debug, Clone)]
pub struct VoiceEnhanceDsp {
    alpha: f32,
    prev_in: [f32; 2],
    prev_out: [f32; 2],
}

impl VoiceEnhanceDsp {
    pub fn new(sample_rate: u32) -> Self {
        let dt = 1.0_f32 / sample_rate.max(8_000) as f32;
        let rc = 1.0_f32 / (std::f32::consts::TAU * VOICE_ENHANCE_HPF_HZ);
        let alpha = rc / (rc + dt);
        Self {
            alpha,
            prev_in: [0.0; 2],
            prev_out: [0.0; 2],
        }
    }

    pub fn alpha(&self) -> f32 {
        self.alpha
    }

    pub fn reset(&mut self) {
        self.prev_in = [0.0; 2];
        self.prev_out = [0.0; 2];
    }

    pub fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        let ch = channels.clamp(1, 2);
        for frame in samples.chunks_mut(ch) {
            for (c, sample) in frame.iter_mut().enumerate() {
                let x = *sample;
                let y = self.alpha * (self.prev_out[c] + x - self.prev_in[c]);
                self.prev_in[c] = x;
                self.prev_out[c] = y;
                *sample = (y * VOICE_ENHANCE_BOOST).tanh();
            }
        }
    }
}

pub trait AudioSink: Send {
    fn backend_name(&self) -> &'static str;
    fn write_interleaved_f32(&mut self, samples: &[f32]) -> Result<()>;
    fn flush(&mut self) -> Result<()>;
}

/// Deterministic headless sink for unit & contract tests.
#[derive(Debug, Default)]
pub struct CaptureRingSink {
    pub written_samples: Vec<f32>,
    pub flushes: usize,
}

impl AudioSink for CaptureRingSink {
    fn backend_name(&self) -> &'static str {
        "capture-ring"
    }

    fn write_interleaved_f32(&mut self, samples: &[f32]) -> Result<()> {
        self.written_samples.extend_from_slice(samples);
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        self.flushes += 1;
        Ok(())
    }
}

#[repr(C)]
struct PaSampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

const PA_STREAM_PLAYBACK: c_int = 1;
const PA_SAMPLE_FLOAT32LE: c_int = 5;

type PaSimpleNewFn = unsafe extern "C" fn(
    server: *const c_char,
    name: *const c_char,
    dir: c_int,
    dev: *const c_char,
    stream_name: *const c_char,
    ss: *const PaSampleSpec,
    map: *const c_void,
    attr: *const c_void,
    error: *mut c_int,
) -> *mut c_void;

type PaSimpleWriteFn = unsafe extern "C" fn(
    s: *mut c_void,
    data: *const c_void,
    bytes: usize,
    error: *mut c_int,
) -> c_int;
type PaSimpleDrainFn = unsafe extern "C" fn(s: *mut c_void, error: *mut c_int) -> c_int;
type PaSimpleFreeFn = unsafe extern "C" fn(s: *mut c_void);

/// Real-time PulseAudio/PipeWire-Pulse stream loaded dynamically via `dlopen`.
pub struct DynamicPulseSink {
    lib_handle: *mut c_void,
    stream: *mut c_void,
    write_fn: PaSimpleWriteFn,
    drain_fn: PaSimpleDrainFn,
    free_fn: PaSimpleFreeFn,
}

// SAFETY: `pa_simple` stream is owned exclusively by this sink behind `&mut self`.
unsafe impl Send for DynamicPulseSink {}

impl DynamicPulseSink {
    pub fn try_open(app_name: &str, stream_name: &str) -> Result<Self> {
        let soname = CString::new("libpulse-simple.so.0")?;
        // SAFETY: standard POSIX `dlopen` of versioned shared library if installed.
        let lib_handle = unsafe { libc::dlopen(soname.as_ptr(), libc::RTLD_LAZY) };
        if lib_handle.is_null() {
            bail!("libpulse-simple.so.0 not present");
        }

        unsafe {
            let sym_new = CString::new("pa_simple_new")?;
            let sym_write = CString::new("pa_simple_write")?;
            let sym_drain = CString::new("pa_simple_drain")?;
            let sym_free = CString::new("pa_simple_free")?;

            let p_new = libc::dlsym(lib_handle, sym_new.as_ptr());
            let p_write = libc::dlsym(lib_handle, sym_write.as_ptr());
            let p_drain = libc::dlsym(lib_handle, sym_drain.as_ptr());
            let p_free = libc::dlsym(lib_handle, sym_free.as_ptr());

            if p_new.is_null() || p_write.is_null() || p_drain.is_null() || p_free.is_null() {
                libc::dlclose(lib_handle);
                bail!("missing symbols in libpulse-simple.so.0");
            }

            let new_fn: PaSimpleNewFn = std::mem::transmute(p_new);
            let write_fn: PaSimpleWriteFn = std::mem::transmute(p_write);
            let drain_fn: PaSimpleDrainFn = std::mem::transmute(p_drain);
            let free_fn: PaSimpleFreeFn = std::mem::transmute(p_free);

            let c_app = CString::new(app_name)?;
            let c_stream = CString::new(stream_name)?;
            let spec = PaSampleSpec {
                format: PA_SAMPLE_FLOAT32LE,
                rate: SAMPLE_RATE_HZ,
                channels: CHANNELS,
            };
            let mut err: c_int = 0;
            let stream = new_fn(
                ptr::null(),
                c_app.as_ptr(),
                PA_STREAM_PLAYBACK,
                ptr::null(),
                c_stream.as_ptr(),
                &spec,
                ptr::null(),
                ptr::null(),
                &mut err,
            );
            if stream.is_null() {
                libc::dlclose(lib_handle);
                bail!("pa_simple_new failed with error code {err}");
            }

            Ok(Self {
                lib_handle,
                stream,
                write_fn,
                drain_fn,
                free_fn,
            })
        }
    }
}

impl AudioSink for DynamicPulseSink {
    fn backend_name(&self) -> &'static str {
        "pipewire-pulse-simple"
    }

    fn write_interleaved_f32(&mut self, samples: &[f32]) -> Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        let mut err: c_int = 0;
        let bytes = std::mem::size_of_val(samples);
        // SAFETY: `samples` byte length is exact for `f32` slice.
        let rc = unsafe {
            (self.write_fn)(
                self.stream,
                samples.as_ptr() as *const c_void,
                bytes,
                &mut err,
            )
        };
        if rc < 0 {
            bail!("pa_simple_write failed with error {err}");
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        let mut err: c_int = 0;
        let rc = unsafe { (self.drain_fn)(self.stream, &mut err) };
        if rc < 0 {
            bail!("pa_simple_drain failed with error {err}");
        }
        Ok(())
    }
}

impl Drop for DynamicPulseSink {
    fn drop(&mut self) {
        unsafe {
            (self.free_fn)(self.stream);
            libc::dlclose(self.lib_handle);
        }
    }
}

/// PipeWire `pw-play` / PulseAudio `pacat` CLI fallback when `libpulse-simple.so.0` is absent.
pub struct SubprocessAudioSink {
    child: Child,
    stdin: Option<ChildStdin>,
    name: &'static str,
}

impl SubprocessAudioSink {
    pub fn try_open() -> Result<Self> {
        if let Ok(mut child) = Command::new("pw-play")
            .args(["--rate", "48000", "--channels", "2", "--format", "f32", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            let stdin = child.stdin.take();
            return Ok(Self {
                child,
                stdin,
                name: "pw-play",
            });
        }
        if let Ok(mut child) = Command::new("pacat")
            .args(["--rate=48000", "--channels=2", "--format=float32le"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            let stdin = child.stdin.take();
            return Ok(Self {
                child,
                stdin,
                name: "pacat",
            });
        }
        bail!("neither pw-play nor pacat available")
    }
}

impl AudioSink for SubprocessAudioSink {
    fn backend_name(&self) -> &'static str {
        self.name
    }

    fn write_interleaved_f32(&mut self, samples: &[f32]) -> Result<()> {
        let Some(stdin) = self.stdin.as_mut() else {
            bail!("audio subprocess stdin closed");
        };
        let mut bytes = Vec::with_capacity(samples.len() * 4);
        for &s in samples {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        stdin.write_all(&bytes)?;
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        if let Some(stdin) = self.stdin.as_mut() {
            stdin.flush()?;
        }
        Ok(())
    }
}

impl Drop for SubprocessAudioSink {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Open the best available real-time Linux audio sink, falling back to `CaptureRingSink` when
/// running headless without an active PipeWire/PulseAudio daemon.
pub fn open_best_audio_sink() -> Box<dyn AudioSink> {
    if let Ok(pulse) = DynamicPulseSink::try_open("OpenScreen", "Preview Playback") {
        return Box::new(pulse);
    }
    if let Ok(sub) = SubprocessAudioSink::try_open() {
        return Box::new(sub);
    }
    Box::new(CaptureRingSink::default())
}

/// Real-time audio engine binding `openscreen_core::audio_live::MasterAvClock` to a Linux
/// `AudioSink`.
pub struct LiveAudioEngine {
    pub clock: MasterAvClock,
    pub sink: Box<dyn AudioSink>,
    pub last_plan: Option<AudioMixerPlan>,
    voice_dsp: VoiceEnhanceDsp,
}

impl LiveAudioEngine {
    pub fn new(sink: Box<dyn AudioSink>) -> Self {
        Self {
            clock: MasterAvClock::default(),
            sink,
            last_plan: None,
            voice_dsp: VoiceEnhanceDsp::new(SAMPLE_RATE_HZ),
        }
    }

    pub fn tick_and_mix(
        &mut self,
        doc: &AxcutDocument,
        dt_sec: f64,
        primary_pcm: &[f32],
        track_pcms: &[(&str, &[f32])],
    ) -> Result<AudioMixerPlan> {
        let plan = self.clock.advance(dt_sec, doc);
        let frame_samples =
            ((dt_sec.max(0.001) * SAMPLE_RATE_HZ as f64).round() as usize) * CHANNELS as usize;
        let out_len = frame_samples.max(primary_pcm.len());

        let mut mix_inputs: Vec<(&[f32], f32)> = Vec::new();
        if !plan.primary_muted && plan.primary_gain > 0.0 {
            mix_inputs.push((primary_pcm, plan.primary_gain));
        }
        for active in &plan.tracks {
            if active.muted || active.gain <= 0.0 {
                continue;
            }
            if let Some(&(_, pcm)) = track_pcms.iter().find(|&&(id, _)| id == active.track_id) {
                mix_inputs.push((pcm, active.gain));
            }
        }
        let mut mixed = mix_pcm_buffers(&mix_inputs, out_len);
        if doc_voice_enhance_enabled(doc) {
            self.voice_dsp
                .process_interleaved(&mut mixed, CHANNELS as usize);
        }
        self.sink.write_interleaved_f32(&mixed)?;
        self.last_plan = Some(plan.clone());
        Ok(plan)
    }

    pub fn preview_plan(&self, doc: &AxcutDocument) -> AudioMixerPlan {
        resolve_audio_mix(doc, self.clock.timeline_sec, self.clock.mute_recording)
    }
}

/// Background audio render thread that owns `MasterAvClock` + `AudioSink` and publishes
/// exact 1.00x hardware-heard playback timestamps into `Arc<AtomicPlaybackClock>`.
///
/// The UI thread NEVER locks this audio render loop during playback or scrubbing:
/// play/pause/seek commands and heard-time reads are 100% lock-free atomics.
pub struct LiveAudioWorker {
    pub atomic_clock: Arc<AtomicPlaybackClock>,
    doc_slot: Arc<Mutex<Arc<AxcutDocument>>>,
    voice_enhance_flag: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    _worker: Option<JoinHandle<()>>,
}

impl LiveAudioWorker {
    pub fn spawn(initial_doc: AxcutDocument, use_real_sink: bool) -> Self {
        let atomic_clock = Arc::new(AtomicPlaybackClock::new());
        let voice_enhance_flag = Arc::new(AtomicBool::new(doc_voice_enhance_enabled(&initial_doc)));
        let doc_slot = Arc::new(Mutex::new(Arc::new(initial_doc)));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let clock_w = Arc::clone(&atomic_clock);
        let doc_w = Arc::clone(&doc_slot);
        let ve_w = Arc::clone(&voice_enhance_flag);
        let stop_w = Arc::clone(&stop_flag);

        let worker = std::thread::Builder::new()
            .name("openscreen-audio-clock".to_string())
            .spawn(move || {
                let mut sink: Box<dyn AudioSink> = if use_real_sink {
                    open_best_audio_sink()
                } else {
                    Box::new(CaptureRingSink::default())
                };
                let mut master = MasterAvClock::default();
                let mut cache = PcmCache::default();
                let mut voice_dsp = VoiceEnhanceDsp::new(SAMPLE_RATE_HZ);
                let mut prev_ve = ve_w.load(Ordering::Acquire);
                let mut next_fetch = Instant::now();
                clock_w.set_audio_active(true);

                const QUANTUM_SEC: f64 = 0.010;
                const QUANTUM_FRAMES: usize = (SAMPLE_RATE_HZ as usize) / 100; // 480 stereo frames
                const QUANTUM_SAMPLES: usize = QUANTUM_FRAMES * (CHANNELS as usize);
                let quantum_dur = Duration::from_micros(10_000);
                let mut next_tick = Instant::now();

                while !stop_w.load(Ordering::Relaxed) {
                    let doc_snap = doc_w.lock().expect("audio doc mutex").clone();
                    let sought = clock_w.drain_commands(&mut master, &doc_snap);
                    if sought {
                        voice_dsp.reset();
                    }
                    if !master.playing && crate::exporter::is_export_active() {
                        voice_dsp.reset();
                        next_tick = Instant::now();
                        std::thread::sleep(Duration::from_millis(40));
                        continue;
                    }
                    if sought || Instant::now() >= next_fetch {
                        cache.prepare(&doc_snap, master.timeline_sec);
                        next_fetch = Instant::now() + Duration::from_millis(200);
                    }

                    if master.playing {
                        if let Some(next_kept) =
                            next_kept_raw_start_for_doc(&doc_snap, master.timeline_sec)
                        {
                            if (next_kept - master.timeline_sec).abs() > 1e-6 {
                                master.timeline_sec = next_kept;
                                voice_dsp.reset();
                            }
                        }
                        let start_t = master.timeline_sec;
                        let start_plan =
                            resolve_audio_mix(&doc_snap, start_t, master.mute_recording);
                        let _ = master.advance(QUANTUM_SEC, &doc_snap);
                        let end_t = master.timeline_sec;

                        let voice_enhance_on = ve_w.load(Ordering::Acquire);
                        if voice_enhance_on != prev_ve {
                            voice_dsp.reset();
                            prev_ve = voice_enhance_on;
                        }
                        let mixed = cache.mix_with_voice_enhance(
                            &doc_snap,
                            &start_plan,
                            QUANTUM_SAMPLES,
                            voice_enhance_on,
                            &mut voice_dsp,
                        );
                        // Non-fatal audio write (headless/device disconnect degrades gracefully)
                        let _ = sink.write_interleaved_f32(&mixed);

                        let ceil_t = heard_ceiling_in_kept_span(&doc_snap, start_t, end_t);
                        clock_w.publish_audio_state(
                            start_t,
                            ceil_t,
                            start_plan.playback_rate,
                            master.playing,
                        );

                        // Wall-pace every 10ms quantum so playback stays locked at exact 1.00x
                        next_tick += quantum_dur;
                        let now = Instant::now();
                        if next_tick > now {
                            std::thread::sleep(next_tick - now);
                        } else if now.saturating_duration_since(next_tick)
                            > Duration::from_millis(80)
                        {
                            next_tick = now;
                        }
                    } else {
                        voice_dsp.reset();
                        next_tick = Instant::now();
                        std::thread::sleep(Duration::from_millis(8));
                    }
                }
                clock_w.set_audio_active(false);
            })
            .ok();

        Self {
            atomic_clock,
            doc_slot,
            voice_enhance_flag,
            stop_flag,
            _worker: worker,
        }
    }

    pub fn update_document(&self, doc: &AxcutDocument) {
        self.voice_enhance_flag
            .store(doc_voice_enhance_enabled(doc), Ordering::Release);
        *self.doc_slot.lock().expect("audio doc update mutex") = Arc::new(doc.clone());
    }

    /// Toggle live Voice Enhance DSP instantaneously via lock-free atomic flag.
    pub fn set_voice_enhance(&self, enabled: bool) {
        self.voice_enhance_flag.store(enabled, Ordering::Release);
    }

    pub fn is_voice_enhance_enabled(&self) -> bool {
        self.voice_enhance_flag.load(Ordering::Acquire)
    }

    pub fn request_seek(&self, sec: f64) {
        self.atomic_clock.request_seek(sec);
    }

    pub fn set_playing(&self, playing: bool, current_sec: f64) {
        self.atomic_clock.set_playing(playing, current_sec);
    }

    pub fn read_heard_state(&self) -> (f64, bool) {
        self.atomic_clock.read_heard_state()
    }
}

impl Drop for LiveAudioWorker {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

// Keep decoded audio bounded even for hour-long projects. A chunk is shared
// by duplicate occurrences of the same source, while the core mix plan owns
// voice replacement, mute, fades, clip offsets and raw/edited time conversion.
const CHUNK_SEC: u64 = 8;
const CHUNK_LIMIT: usize = 32; // About 94 MiB of stereo f32 at 48 kHz.

struct PcmChunk {
    path: PathBuf,
    index: u64,
    samples: Arc<std::sync::OnceLock<Vec<f32>>>,
}

#[derive(Default)]
struct PcmCache {
    chunks: std::collections::VecDeque<PcmChunk>,
}

impl PcmCache {
    fn request(&mut self, path: &str, sec: f64) -> Option<&[f32]> {
        let index = sec.max(0.) as u64 / CHUNK_SEC;
        if let Some(pos) = self
            .chunks
            .iter()
            .position(|c| c.index == index && c.path == std::path::Path::new(path))
        {
            let item = self.chunks.remove(pos)?;
            self.chunks.push_front(item);
        } else {
            // Coalesce rapid scrubbing without launching unbounded FFmpeg processes.
            if path.is_empty()
                || self
                    .chunks
                    .iter()
                    .filter(|c| c.samples.get().is_none())
                    .count()
                    >= 3
            {
                return None;
            }
            let samples = Arc::new(std::sync::OnceLock::new());
            let path = PathBuf::from(path);
            self.chunks.push_front(PcmChunk {
                path: path.clone(),
                index,
                samples: samples.clone(),
            });
            self.chunks.truncate(CHUNK_LIMIT);
            std::thread::spawn(move || {
                let ffmpeg = resolve_ffmpeg_executable().unwrap_or_else(|| PathBuf::from("ffmpeg"));
                let decoded = Command::new(ffmpeg)
                    .args([
                        "-nostdin",
                        "-loglevel",
                        "error",
                        "-ss",
                        &(CHUNK_SEC * index).to_string(),
                        "-i",
                    ])
                    .arg(&path)
                    .args([
                        "-t",
                        &CHUNK_SEC.to_string(),
                        "-vn",
                        "-f",
                        "f32le",
                        "-ac",
                        "2",
                        "-ar",
                        "48000",
                        "pipe:1",
                    ])
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| {
                        o.stdout
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .copied()
                            .map(f32::from_le_bytes)
                            .collect()
                    })
                    .unwrap_or_default();
                let _ = samples.set(decoded);
            });
        }
        self.chunks.front()?.samples.get().map(Vec::as_slice)
    }

    fn prepare(&mut self, doc: &AxcutDocument, at: f64) {
        for clip in &doc.timeline.clips {
            if clip.timeline_start_sec <= at + 1. && clip.timeline_end_sec >= at {
                if let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) {
                    let t = clip.source_start_sec + (at - clip.timeline_start_sec).max(0.);
                    self.request(asset.effective_audio_source_path(), t);
                    if t + 1. < clip.resolved_source_end_sec() {
                        self.request(asset.effective_audio_source_path(), t + 1.);
                    }
                }
            }
        }
        for track in &doc.audio_tracks {
            if track.start_ms <= (at + 1.) * 1000. && track.end_ms >= at * 1000. && !track.muted {
                if let Some(asset) = doc.assets.iter().find(|a| a.id == track.asset_id) {
                    let t = (at - track.start_ms / 1000.).max(0.) + track.offset_ms as f64 / 1000.;
                    self.request(asset.effective_audio_source_path(), t);
                    self.request(asset.effective_audio_source_path(), t + 1.);
                }
            }
        }
    }

    fn mix_raw(&mut self, doc: &AxcutDocument, plan: &AudioMixerPlan, len: usize) -> Vec<f32> {
        let mut mixed = vec![0.0_f32; len];
        let mut add = |asset_id: &str, sec: f64, rate: f64, gain: f32| {
            let Some(asset) = doc.assets.iter().find(|a| a.id == asset_id) else {
                return;
            };
            let path = asset.effective_audio_source_path();
            let channels = CHANNELS as usize;
            let block_frames = CHUNK_SEC as usize * SAMPLE_RATE_HZ as usize;
            let first = sec * SAMPLE_RATE_HZ as f64;
            let (mut current, mut buf) = (usize::MAX, None);
            for (i, dst) in mixed.chunks_mut(channels).enumerate() {
                let frame = (first + i as f64 * rate).round() as usize;
                if frame / block_frames != current {
                    current = frame / block_frames;
                    buf = self.request(path, current as f64 * CHUNK_SEC as f64);
                }
                let offset = frame % block_frames * channels;
                if let Some(src) = buf.and_then(|b| b.get(offset..offset + channels)) {
                    for (dst, sample) in dst.iter_mut().zip(src) {
                        *dst += sample * gain;
                    }
                }
            }
        };
        if !plan.primary_muted {
            if let (Some(asset), Some(t)) = (&plan.primary_asset_id, plan.source_time_sec) {
                add(asset, t, plan.playback_rate, plan.primary_gain);
            }
        }
        for track in &plan.tracks {
            if !track.muted {
                add(
                    &track.asset_id,
                    track.source_time_sec,
                    track.playback_rate,
                    track.gain,
                );
            }
        }
        mixed
    }

    fn mix_with_voice_enhance(
        &mut self,
        doc: &AxcutDocument,
        plan: &AudioMixerPlan,
        len: usize,
        voice_enhance: bool,
        voice_dsp: &mut VoiceEnhanceDsp,
    ) -> Vec<f32> {
        let mut mixed = self.mix_raw(doc, plan, len);
        if voice_enhance {
            voice_dsp.process_interleaved(&mut mixed, CHANNELS as usize);
        }
        for value in &mut mixed {
            *value = value.clamp(-1., 1.);
        }
        mixed
    }

    #[cfg(test)]
    fn mix(&mut self, doc: &AxcutDocument, plan: &AudioMixerPlan, len: usize) -> Vec<f32> {
        let mut dummy = VoiceEnhanceDsp::new(SAMPLE_RATE_HZ);
        self.mix_with_voice_enhance(doc, plan, len, false, &mut dummy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AssetKind, AudioTrackKind, AxcutAsset, AxcutAudioTrack, AxcutClip,
        AxcutRange, RegionOrigin,
    };

    #[test]
    fn live_audio_engine_mixes_via_openscreen_core() {
        let mut doc = create_empty_document("aud_linux", "Linux Audio", "2026-01-01T00:00:00Z");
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
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
        });
        doc.timeline.mute_ranges.push(AxcutRange {
            start_sec: 2.0,
            end_sec: 4.0,
            reason: "mute".into(),
        });
        doc.audio_tracks.push(AxcutAudioTrack {
            id: "vo1".into(),
            track_id: None,
            asset_id: "a_vo".into(),
            clip_id: None,
            source_start_sec: Some(0.0),
            source_end_sec: Some(6.0),
            start_ms: 0.0,
            end_ms: 6000.0,
            kind: AudioTrackKind::Voiceover,
            duration_sec: 6.0,
            offset_ms: 0,
            gain_db: 0.0,
            loop_enabled: false,
            fade_in_ms: 0,
            fade_out_ms: 0,
            end_overflow_ms: None,
            muted: false,
            label: "VO".into(),
            origin: RegionOrigin::User,
        });

        let mut engine = LiveAudioEngine::new(Box::new(CaptureRingSink::default()));
        engine.clock.playing = true;
        engine.clock.seek(2.5, &doc);

        let primary = vec![0.4_f32; 4];
        let vo = vec![0.25_f32; 4];
        let plan = engine
            .tick_and_mix(&doc, 0.02, &primary, &[("vo1", &vo)])
            .unwrap();
        assert!(plan.primary_muted);
        assert_eq!(plan.tracks.len(), 1);
        assert!((plan.tracks[0].gain - 1.0).abs() < 1e-5);
        // The live worker must consume the same plan as the sink test. A
        // narration take replaces the microphone while muted footage stays
        // independent and removing the take reveals the original PCM.
        let mut voice = doc.assets[0].clone();
        voice.id = "a_vo".into();
        voice.original_path = "take.wav".into();
        doc.assets.push(voice);
        let mut cache = PcmCache::default();
        for (path, value) in [("screen.mp4", 0.4_f32), ("take.wav", 0.25_f32)] {
            cache.chunks.push_back(PcmChunk {
                path: path.into(),
                index: 0,
                samples: Arc::new(std::sync::OnceLock::from(vec![value; 960])),
            });
        }
        let track = &mut doc.audio_tracks[0];
        track.track_id = Some(openscreen_core::audio_live::NARRATION.into());
        track.clip_id = Some("c1".into());
        let plan = resolve_audio_mix(&doc, 0., false);
        assert!(plan.primary_muted);
        assert_eq!(cache.mix(&doc, &plan, 4), vec![0.25; 4]);
        doc.audio_tracks.clear();
        let plan = resolve_audio_mix(&doc, 0., false);
        assert_eq!(cache.mix(&doc, &plan, 4), vec![0.4; 4]);
    }

    #[test]
    fn live_audio_worker_drives_atomic_clock_at_exact_1x_rate() {
        let mut doc = create_empty_document("clk_1x", "1x Clock", "2026-01-01T00:00:00Z");
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(12.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 12.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
        });

        let worker = LiveAudioWorker::spawn(doc, false);
        assert!(
            worker.atomic_clock.is_audio_active() || {
                std::thread::sleep(Duration::from_millis(30));
                worker.atomic_clock.is_audio_active()
            }
        );
        worker.set_playing(true, 0.0);
        let t0 = Instant::now();
        std::thread::sleep(Duration::from_millis(450));
        let wall = t0.elapsed().as_secs_f64();
        let (heard, playing) = worker.read_heard_state();
        assert!(playing);
        let rate = heard / wall;
        assert!(
            (0.85..=1.15).contains(&rate),
            "expected ~1.00x playback rate, got {rate:.3}x (heard={heard:.3}s, wall={wall:.3}s)"
        );
    }

    #[test]
    fn voice_enhance_dsp_matches_export_and_wasapi_hpf_boost_and_tanh_soft_clip() {
        let mut dsp = VoiceEnhanceDsp::new(SAMPLE_RATE_HZ);
        let dt = 1.0_f32 / SAMPLE_RATE_HZ as f32;
        let rc = 1.0_f32 / (std::f32::consts::TAU * 85.0);
        let expected_alpha = rc / (rc + dt);
        assert!((dsp.alpha() - expected_alpha).abs() < 1e-6);

        // 1. DC / low-frequency rumble (0 Hz) decays toward 0 via 85 Hz 1st-order HPF.
        let mut dc = vec![0.5_f32; 4800 * 2]; // 100 ms stereo DC offset
        dsp.process_interleaved(&mut dc, 2);
        let tail_l = dc[dc.len() - 2].abs();
        let tail_r = dc[dc.len() - 1].abs();
        assert!(tail_l < 0.02 && tail_r < 0.02, "85 Hz HPF must reject DC rumble, got L={tail_l}, R={tail_r}");

        // 2. Mid-band vocal 1 kHz sine passes HPF and gets +3.5 dB (1.496x) presence lift.
        dsp.reset();
        let frames = 2400;
        let mut voice = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = 0.2_f32 * (std::f32::consts::TAU * 1000.0 * (i as f32) / SAMPLE_RATE_HZ as f32).sin();
            voice.push(s);
            voice.push(s);
        }
        let in_peak = 0.2_f32;
        dsp.process_interleaved(&mut voice, 2);
        let out_peak = voice[1200..].iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        let expected_peak = (in_peak * VOICE_ENHANCE_BOOST).tanh();
        assert!(
            (out_peak - expected_peak).abs() < 0.02,
            "1 kHz vocal peak expected ~{expected_peak:.3}, got {out_peak:.3}"
        );

        // 3. Hot transient gets smoothly soft-clipped strictly inside (-1, 1) via tanh.
        dsp.reset();
        let mut hot = vec![2.5_f32, -2.5_f32];
        dsp.process_interleaved(&mut hot, 2);
        let expected_first = (expected_alpha * 2.5 * VOICE_ENHANCE_BOOST).tanh();
        assert!((hot[0] - expected_first).abs() < 1e-5);
        assert!((hot[1] + expected_first).abs() < 1e-5);
        assert!(hot[0] < 1.0 && hot[1] > -1.0);

        // 4. Atomic flag on LiveAudioWorker toggles instantaneously and tracks document updates.
        let mut doc = create_empty_document("ve_flag", "VE Flag", "2026-01-01T00:00:00Z");
        let worker = LiveAudioWorker::spawn(doc.clone(), false);
        assert!(!worker.is_voice_enhance_enabled());
        worker.set_voice_enhance(true);
        assert!(worker.is_voice_enhance_enabled());
        doc.legacy_editor = Some(serde_json::json!({ "voiceEnhance": false }));
        worker.update_document(&doc);
        assert!(!worker.is_voice_enhance_enabled());
        doc.legacy_editor = Some(serde_json::json!({ "voiceEnhance": true }));
        worker.update_document(&doc);
        assert!(worker.is_voice_enhance_enabled());
    }
}
