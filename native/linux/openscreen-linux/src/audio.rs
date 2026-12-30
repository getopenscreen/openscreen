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
use openscreen_app::live_mix::live_mix;
use openscreen_app::scene_assets::click_sound_for_document;
use openscreen_app::settings_store::resolve_ffmpeg_executable;
use openscreen_core::take_sounds;
use openscreen_core::audio_dsp::{
    VoiceEnhanceDsp as CoreVoiceEnhanceDsp,
    VOICE_ENHANCE_BOOST as CORE_VOICE_ENHANCE_BOOST,
    VOICE_ENHANCE_HPF_HZ as CORE_VOICE_ENHANCE_HPF_HZ,
};
use openscreen_core::audio_live::{
    heard_ceiling_in_kept_span, mix_pcm_buffers, next_kept_raw_start_for_doc,
    project_doc_raw_to_programme_sec, resolve_audio_mix, AtomicPlaybackClock, AudioMixerPlan, MasterAvClock,
};
use openscreen_core::document::AxcutDocument;
use openscreen_core::scene::SceneClickSound;

pub const SAMPLE_RATE_HZ: u32 = 48_000;
pub const CHANNELS: u8 = 2;
/// Voice Enhance 1st-order high-pass cutoff frequency (Hz), matching `openscreen_core::audio_dsp`.
pub const VOICE_ENHANCE_HPF_HZ: f32 = 85.0;
/// Voice Enhance presence lift (`+3.5 dB` linear gain), matching `openscreen_core::audio_dsp`.
pub const VOICE_ENHANCE_BOOST: f32 = 1.496;

const _: () = {
    assert!(VOICE_ENHANCE_HPF_HZ == CORE_VOICE_ENHANCE_HPF_HZ);
    assert!(VOICE_ENHANCE_BOOST == CORE_VOICE_ENHANCE_BOOST);
};

/// Read `legacyEditor["voiceEnhance"]` (defaults to `false`).
pub fn doc_voice_enhance_enabled(doc: &AxcutDocument) -> bool {
    doc.legacy_editor
        .as_ref()
        .and_then(|v| v.get("voiceEnhance"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Read `legacyEditor["echoCancellation"]` (defaults to `false`).
pub fn doc_echo_cancellation_enabled(doc: &AxcutDocument) -> bool {
    take_sounds::echo_cancellation_enabled(doc)
}

/// Read `legacyEditor["mixToMono"]` (defaults to `false`, `Issue #1868`).
pub fn doc_mix_to_mono_enabled(doc: &AxcutDocument) -> bool {
    doc.mix_to_mono()
}

/// Real-time Studio Neural Voice Enhance DSP delegating to the canonical SSOT implementation in
/// `openscreen_core::audio_dsp::VoiceEnhanceDsp` (DeepFilterNet3 48 kHz + Vocal Clarity Chain).
#[derive(Debug, Clone)]
pub struct VoiceEnhanceDsp {
    inner: CoreVoiceEnhanceDsp,
}

impl VoiceEnhanceDsp {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            inner: CoreVoiceEnhanceDsp::new(sample_rate.max(8_000) as f32),
        }
    }

    pub fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    pub fn reset(&mut self) {
        self.inner.reset();
    }

    pub fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        if channels.clamp(1, 2) == 1 {
            self.inner.process_mono(samples);
        } else {
            self.inner.process_interleaved_stereo(samples);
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
        if doc_mix_to_mono_enabled(doc) {
            openscreen_core::audio_dsp::mix_interleaved_stereo_to_mono(&mut mixed);
        }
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
    mix_to_mono_flag: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    _worker: Option<JoinHandle<()>>,
}

impl LiveAudioWorker {
    pub fn spawn(initial_doc: AxcutDocument, use_real_sink: bool) -> Self {
        let atomic_clock = Arc::new(AtomicPlaybackClock::new());
        let voice_enhance_flag = Arc::new(AtomicBool::new(doc_voice_enhance_enabled(&initial_doc)));
        let mix_to_mono_flag = Arc::new(AtomicBool::new(doc_mix_to_mono_enabled(&initial_doc)));
        let doc_slot = Arc::new(Mutex::new(Arc::new(initial_doc)));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let clock_w = Arc::clone(&atomic_clock);
        let doc_w = Arc::clone(&doc_slot);
        let ve_w = Arc::clone(&voice_enhance_flag);
        let mono_w = Arc::clone(&mix_to_mono_flag);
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
                let mut clicks_doc: Option<Arc<AxcutDocument>> = None;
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
                        cache.reset_stretchers();
                    }
                    if !master.playing && crate::exporter::is_export_active() {
                        voice_dsp.reset();
                        cache.reset_stretchers();
                        next_tick = Instant::now();
                        std::thread::sleep(Duration::from_millis(40));
                        continue;
                    }
                    if !clicks_doc.as_ref().is_some_and(|d| Arc::ptr_eq(d, &doc_snap)) {
                        // ponytail: reads the cursor files again after each edit while click
                        // sounds are on. Cache them per asset if long takes make it audible.
                        cache.clicks = click_sound_for_document(&doc_snap);
                        clicks_doc = Some(Arc::clone(&doc_snap));
                        next_fetch = Instant::now();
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
                            live_mix(&doc_snap, start_t, master.mute_recording).0;
                        let _ = master.advance(QUANTUM_SEC, &doc_snap);
                        let end_t = master.timeline_sec;

                        let voice_enhance_on = ve_w.load(Ordering::Acquire);
                        let mix_to_mono_on = mono_w.load(Ordering::Acquire);
                        if voice_enhance_on != prev_ve {
                            voice_dsp.reset();
                            prev_ve = voice_enhance_on;
                        }
                        let mixed = cache.mix_with_voice_enhance(
                            &doc_snap,
                            &start_plan,
                            QUANTUM_SAMPLES,
                            voice_enhance_on,
                            mix_to_mono_on,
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
                        cache.reset_stretchers();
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
            mix_to_mono_flag,
            stop_flag,
            _worker: worker,
        }
    }

    pub fn update_document(&self, doc: &AxcutDocument) {
        self.voice_enhance_flag
            .store(doc_voice_enhance_enabled(doc), Ordering::Release);
        self.mix_to_mono_flag
            .store(doc_mix_to_mono_enabled(doc), Ordering::Release);
        if doc_echo_cancellation_enabled(doc) {
            let _ = openscreen_app::aec_cache::poll_aec_for_doc(doc);
        }
        *self.doc_slot.lock().expect("audio doc update mutex") = Arc::new(doc.clone());
    }

    /// Toggle live Voice Enhance DSP instantaneously via lock-free atomic flag.
    pub fn set_voice_enhance(&self, enabled: bool) {
        self.voice_enhance_flag.store(enabled, Ordering::Release);
    }

    pub fn is_voice_enhance_enabled(&self) -> bool {
        self.voice_enhance_flag.load(Ordering::Acquire)
    }

    /// Toggle live Mix Stereo -> Mono instantaneously via lock-free atomic flag (`Issue #1868`).
    pub fn set_mix_to_mono(&self, enabled: bool) {
        self.mix_to_mono_flag.store(enabled, Ordering::Release);
    }

    pub fn is_mix_to_mono_enabled(&self) -> bool {
        self.mix_to_mono_flag.load(Ordering::Acquire)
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

/// Pitch-preserving real-time WSOLA (Waveform Similarity Overlap-Add) time-stretcher
/// for stereo 48 kHz preview playback on speed regions (`playback_rate != 1.0`).
///
/// Uses a 30 ms periodic Hann window with 50% overlap (exact unity gain `w[k] + w[k + H] = 1`)
/// and a ±10 ms coarse-to-fine normalized cross-correlation search to lock grain phase onto the
/// natural continuation of the previous grain, keeping vocal pitch and formants unchanged.
/// At `playback_rate == 1.0`, callers bypass this stretcher completely for zero-latency passthrough.
struct TimeStretchState {
    channels: usize,
    win_len: usize,
    syn_hop: usize,
    search_radius: usize,
    hann: Vec<f32>,
    tail: Vec<f32>,
    prev_src_end: Vec<f32>,
    ready_out: Vec<f32>,
    ready_pos: usize,
    search_buf: Vec<f32>,
    nominal_src_frame: f64,
    expected_caller_frame: f64,
    active_path: String,
    initialized: bool,
}

impl Default for TimeStretchState {
    fn default() -> Self {
        Self::new(SAMPLE_RATE_HZ, CHANNELS as usize)
    }
}

impl TimeStretchState {
    fn new(sample_rate: u32, channels: usize) -> Self {
        let sr = sample_rate.max(8_000) as usize;
        // 30 ms window / 15 ms synthesis hop / ±10 ms phase-search tolerance.
        let mut win_len = (sr * 30) / 1000;
        if !win_len.is_multiple_of(2) {
            win_len += 1;
        }
        let syn_hop = win_len / 2;
        let search_radius = (sr * 10) / 1000;
        let hann: Vec<f32> = (0..win_len)
            .map(|k| 0.5 * (1.0 - (std::f32::consts::TAU * k as f32 / win_len as f32).cos()))
            .collect();
        Self {
            channels,
            win_len,
            syn_hop,
            search_radius,
            hann,
            tail: Vec::new(),
            prev_src_end: Vec::new(),
            ready_out: Vec::new(),
            ready_pos: 0,
            search_buf: Vec::new(),
            nominal_src_frame: 0.0,
            expected_caller_frame: 0.0,
            active_path: String::new(),
            initialized: false,
        }
    }

    fn reset(&mut self) {
        self.initialized = false;
        self.ready_out.clear();
        self.ready_pos = 0;
        self.tail.clear();
        self.prev_src_end.clear();
        self.active_path.clear();
    }

    fn seed(&mut self, path: &str, target_frame: f64, rate: f64, read_range: &mut impl FnMut(isize, &mut [f32])) {
        let ch = self.channels;
        let syn_hop = self.syn_hop;
        let win_len = self.win_len;
        self.ready_out.clear();
        self.ready_pos = 0;
        self.tail.resize(syn_hop * ch, 0.0);
        self.prev_src_end.resize(syn_hop * ch, 0.0);
        self.search_buf.resize(win_len * ch, 0.0);
        self.search_buf.fill(0.0);

        let pos0 = target_frame.round().max(0.0) as isize;
        read_range(pos0, &mut self.search_buf[..win_len * ch]);

        // First synthesis hop outputs unmodified frames (zero fade-in dip); second half seeds tail.
        self.ready_out.extend_from_slice(&self.search_buf[..syn_hop * ch]);
        for j in 0..syn_hop {
            let w_out = self.hann[syn_hop + j];
            for c in 0..ch {
                let s = self.search_buf[(syn_hop + j) * ch + c];
                self.prev_src_end[j * ch + c] = s;
                self.tail[j * ch + c] = s * w_out;
            }
        }
        self.nominal_src_frame = target_frame + syn_hop as f64 * rate;
        self.active_path.clear();
        self.active_path.push_str(path);
        self.initialized = true;
    }

    fn synthesize_hop(&mut self, rate: f64, read_range: &mut impl FnMut(isize, &mut [f32])) {
        let ch = self.channels;
        let syn_hop = self.syn_hop;
        let win_len = self.win_len;
        let nominal = self.nominal_src_frame.round().max(0.0) as isize;
        let radius = self.search_radius as isize;
        let neg_limit = nominal.min(radius);
        let search_start = nominal - neg_limit;
        let max_idx = (neg_limit + radius) as usize;
        let search_frames = max_idx + win_len;
        let needed_samples = search_frames * ch;
        self.search_buf.resize(needed_samples, 0.0);
        self.search_buf.fill(0.0);
        read_range(search_start, &mut self.search_buf[..needed_samples]);

        // Mono energy of natural continuation `prev_src_end`.
        let mut ref_energy = 0.0_f32;
        for j in 0..syn_hop {
            let ref_m = if ch >= 2 {
                0.5 * (self.prev_src_end[j * ch] + self.prev_src_end[j * ch + 1])
            } else {
                self.prev_src_end[j * ch]
            };
            ref_energy += ref_m * ref_m;
        }

        let best_offset = if ref_energy > 1e-8 {
            let score_at = |offset: usize, step: usize| -> f32 {
                let mut dot = 0.0_f32;
                let mut cand_energy = 0.0_f32;
                let mut j = 0;
                while j < syn_hop {
                    let ref_m = if ch >= 2 {
                        0.5 * (self.prev_src_end[j * ch] + self.prev_src_end[j * ch + 1])
                    } else {
                        self.prev_src_end[j * ch]
                    };
                    let idx = (offset + j) * ch;
                    let cand_m = if ch >= 2 {
                        0.5 * (self.search_buf[idx] + self.search_buf[idx + 1])
                    } else {
                        self.search_buf[idx]
                    };
                    dot += ref_m * cand_m;
                    cand_energy += cand_m * cand_m;
                    j += step;
                }
                if cand_energy <= 1e-8 {
                    f32::NEG_INFINITY
                } else {
                    dot / (cand_energy.sqrt() + 1e-6)
                }
            };

            let mut best_idx = neg_limit as usize;
            let mut best_score = f32::NEG_INFINITY;
            // Coarse pass (step 4 in offset & correlation samples).
            let mut idx = 0;
            while idx <= max_idx {
                let s = score_at(idx, 4);
                if s > best_score {
                    best_score = s;
                    best_idx = idx;
                }
                idx += 4;
            }
            // Fine pass around coarse winner (step 1 offset, step 2 correlation samples).
            let lo = best_idx.saturating_sub(3);
            let hi = (best_idx + 3).min(max_idx);
            for idx in lo..=hi {
                let s = score_at(idx, 2);
                if s > best_score {
                    best_score = s;
                    best_idx = idx;
                }
            }
            if best_score.is_finite() {
                best_idx
            } else {
                neg_limit as usize
            }
        } else {
            neg_limit as usize
        };

        // Compact already-consumed output samples before appending the new hop.
        if self.ready_pos > 0 {
            self.ready_out.drain(..self.ready_pos * ch);
            self.ready_pos = 0;
        }
        self.ready_out.reserve(syn_hop * ch);
        for j in 0..syn_hop {
            let w_in = self.hann[j];
            let w_out = self.hann[syn_hop + j];
            for c in 0..ch {
                let s_in = self.search_buf[(best_offset + j) * ch + c];
                self.ready_out.push(self.tail[j * ch + c] + s_in * w_in);
                let s_next = self.search_buf[(best_offset + syn_hop + j) * ch + c];
                self.prev_src_end[j * ch + c] = s_next;
                self.tail[j * ch + c] = s_next * w_out;
            }
        }
        self.nominal_src_frame += syn_hop as f64 * rate;
    }

    fn mix_into(
        &mut self,
        path: &str,
        sec: f64,
        rate: f64,
        gain: f32,
        dst: &mut [f32],
        read_range: &mut impl FnMut(isize, &mut [f32]),
    ) {
        let ch = self.channels;
        let num_frames = dst.len() / ch;
        if num_frames == 0 {
            return;
        }
        let target_frame = sec.max(0.0) * SAMPLE_RATE_HZ as f64;
        let jump_threshold = self.win_len as f64 * rate.max(1.0);
        let jumped = (target_frame - self.expected_caller_frame).abs() > jump_threshold;
        if !self.initialized || self.active_path != path || jumped {
            self.seed(path, target_frame, rate, read_range);
        }

        while self.ready_out.len() / ch - self.ready_pos < num_frames {
            self.synthesize_hop(rate, read_range);
        }

        let start = self.ready_pos * ch;
        let count = num_frames * ch;
        for (out, &src) in dst[..count]
            .iter_mut()
            .zip(&self.ready_out[start..start + count])
        {
            *out += src * gain;
        }
        self.ready_pos += num_frames;
        self.expected_caller_frame = target_frame + num_frames as f64 * rate;
    }
}

#[derive(Default)]
struct PcmCache {
    chunks: std::collections::VecDeque<PcmChunk>,
    primary_stretch: TimeStretchState,
    track_stretches: std::collections::HashMap<String, TimeStretchState>,
    clicks: SceneClickSound,
}

fn read_pcm_stereo_range(
    chunks: &mut std::collections::VecDeque<PcmChunk>,
    path: &str,
    start_frame: isize,
    out: &mut [f32],
) {
    let channels = CHANNELS as usize;
    let block_frames = CHUNK_SEC as usize * SAMPLE_RATE_HZ as usize;
    let total_frames = out.len() / channels;
    let mut current = usize::MAX;
    let mut buf: Option<&[f32]> = None;
    for i in 0..total_frames {
        let f = start_frame + i as isize;
        if f < 0 {
            continue;
        }
        let frame = f as usize;
        let chunk_idx = frame / block_frames;
        if chunk_idx != current {
            current = chunk_idx;
            buf = request_chunk(chunks, path, chunk_idx as u64);
        }
        let offset = (frame % block_frames) * channels;
        if let Some(src) = buf.and_then(|b| b.get(offset..offset + channels)) {
            let dst_off = i * channels;
            out[dst_off..dst_off + channels].copy_from_slice(src);
        }
    }
}

fn request_chunk<'a>(
    chunks: &'a mut std::collections::VecDeque<PcmChunk>,
    path: &str,
    index: u64,
) -> Option<&'a [f32]> {
    if let Some(pos) = chunks
        .iter()
        .position(|c| c.index == index && c.path == std::path::Path::new(path))
    {
        let item = chunks.remove(pos)?;
        chunks.push_front(item);
    } else {
        // Coalesce rapid scrubbing without launching unbounded FFmpeg processes.
        if path.is_empty()
            || chunks
                .iter()
                .filter(|c| c.samples.get().is_none())
                .count()
                >= 3
        {
            return None;
        }
        let samples = Arc::new(std::sync::OnceLock::new());
        let path = PathBuf::from(path);
        chunks.push_front(PcmChunk {
            path: path.clone(),
            index,
            samples: samples.clone(),
        });
        chunks.truncate(CHUNK_LIMIT);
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
    chunks.front()?.samples.get().map(Vec::as_slice)
}

impl PcmCache {
    fn reset_stretchers(&mut self) {
        self.primary_stretch.reset();
        for st in self.track_stretches.values_mut() {
            st.reset();
        }
    }

    fn request(&mut self, path: &str, sec: f64) -> Option<&[f32]> {
        let index = sec.max(0.) as u64 / CHUNK_SEC;
        request_chunk(&mut self.chunks, path, index)
    }

    fn prepare(&mut self, doc: &AxcutDocument, at: f64) {
        for path in [&self.clicks.down_path, &self.clicks.up_path] {
            request_chunk(&mut self.chunks, path, 0);
        }
        for clip in &doc.timeline.clips {
            if clip.timeline_start_sec <= at + 1. && clip.timeline_end_sec >= at {
                if let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) {
                    let t = clip.source_start_sec + (at - clip.timeline_start_sec).max(0.);
                    let mix = asset.effective_audio_source_path();
                    let beside = take_sounds::played_beside(doc, clip).iter()
                        .filter_map(|source| Some(take_sounds::planned(doc, &format!("{}{source}", clip.asset_id))?.0));
                    let own = clip.sound.as_ref().is_some_and(|s| s.apart);
                    for path in (!own).then(|| mix.to_owned()).into_iter().chain(beside) {
                        self.request(&path, t);
                        if t + 1. < clip.resolved_source_end_sec() {
                            self.request(&path, t + 1.);
                        }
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

    fn mix_raw_split(
        &mut self,
        doc: &AxcutDocument,
        plan: &AudioMixerPlan,
        len: usize,
        split_voice_enhance: bool,
    ) -> (Vec<f32>, Vec<f32>) {
        let mut voice_mixed = vec![0.0_f32; len];
        let mut other_mixed = if split_voice_enhance {
            vec![0.0_f32; len]
        } else {
            Vec::new()
        };
        let channels = CHANNELS as usize;
        let mix_stream = |chunks: &mut std::collections::VecDeque<PcmChunk>,
                          stretcher: &mut TimeStretchState,
                          mixed: &mut [f32],
                          asset_id: &str,
                          sec: f64,
                          rate: f64,
                          gain: f32| {
            let Some((path, _)) = take_sounds::planned(doc, asset_id) else {
                return;
            };
            let path = path.as_str();
            let clamped_rate = if rate.is_finite() {
                rate.clamp(0.1, 16.0)
            } else {
                1.0
            };
            if (clamped_rate - 1.0).abs() < 1e-3 {
                stretcher.reset();
                let block_frames = CHUNK_SEC as usize * SAMPLE_RATE_HZ as usize;
                let first = sec.max(0.0) * SAMPLE_RATE_HZ as f64;
                let (mut current, mut buf) = (usize::MAX, None);
                for (i, dst) in mixed.chunks_mut(channels).enumerate() {
                    let frame = (first + i as f64).round() as usize;
                    let chunk_idx = frame / block_frames;
                    if chunk_idx != current {
                        current = chunk_idx;
                        buf = request_chunk(chunks, path, chunk_idx as u64);
                    }
                    let offset = frame % block_frames * channels;
                    if let Some(src) = buf.and_then(|b| b.get(offset..offset + channels)) {
                        for (dst, sample) in dst.iter_mut().zip(src) {
                            *dst += sample * gain;
                        }
                    }
                }
            } else {
                stretcher.mix_into(
                    path,
                    sec,
                    clamped_rate,
                    gain,
                    mixed,
                    &mut |start_frame, out| read_pcm_stereo_range(chunks, path, start_frame, out),
                );
            }
        };
        if !plan.primary_muted {
            if let (Some(asset), Some(t)) = (&plan.primary_asset_id, plan.source_time_sec) {
                mix_stream(
                    &mut self.chunks,
                    &mut self.primary_stretch,
                    &mut voice_mixed,
                    asset,
                    t,
                    plan.playback_rate,
                    plan.primary_gain,
                );
            }
        }
        for track in &plan.tracks {
            if !track.muted {
                let stretcher = self
                    .track_stretches
                    .entry(track.track_id.clone())
                    .or_default();
                let bypass = split_voice_enhance
                    && (track.asset_id.ends_with(take_sounds::SYSTEM)
                        || track.kind == openscreen_core::audio_live::AudioSourceKind::Music);
                let dst = if bypass {
                    &mut other_mixed
                } else {
                    &mut voice_mixed
                };
                mix_stream(
                    &mut self.chunks,
                    stretcher,
                    dst,
                    &track.asset_id,
                    track.source_time_sec,
                    track.playback_rate,
                    track.gain,
                );
            }
        }
        (voice_mixed, other_mixed)
    }

    fn mix_clicks(&mut self, doc: &AxcutDocument, at: f64, mixed: &mut [f32]) {
        const MAX_CLICK_SEC: f64 = 0.15;
        if self.clicks.hits.is_empty() {
            return;
        }
        let rate = f64::from(SAMPLE_RATE_HZ);
        let start = project_doc_raw_to_programme_sec(doc, at);
        let end = start + (mixed.len() / CHANNELS as usize) as f64 / rate;
        let mut click = vec![0.0_f32; mixed.len()];
        for hit in &self.clicks.hits {
            if hit.time_sec >= end || hit.time_sec <= start - MAX_CLICK_SEC {
                continue;
            }
            let path = if hit.release { &self.clicks.up_path } else { &self.clicks.down_path };
            let first = ((start - hit.time_sec) * rate).round() as isize;
            click.fill(0.0);
            read_pcm_stereo_range(&mut self.chunks, path, first, &mut click);
            for (dst, sample) in mixed.iter_mut().zip(&click) {
                *dst += sample * hit.gain;
            }
        }
    }

    fn mix_with_voice_enhance(
        &mut self,
        doc: &AxcutDocument,
        plan: &AudioMixerPlan,
        len: usize,
        voice_enhance: bool,
        mix_to_mono: bool,
        voice_dsp: &mut VoiceEnhanceDsp,
    ) -> Vec<f32> {
        let split_voice_enhance = voice_enhance
            && doc
                .timeline
                .clips
                .iter()
                .any(|c| !take_sounds::played_beside(doc, c).is_empty());
        let (mut mixed, mut other) = self.mix_raw_split(doc, plan, len, split_voice_enhance);
        if split_voice_enhance {
            self.mix_clicks(doc, plan.timeline_sec, &mut other);
            if mix_to_mono {
                openscreen_core::audio_dsp::mix_interleaved_stereo_to_mono(&mut mixed);
                openscreen_core::audio_dsp::mix_interleaved_stereo_to_mono(&mut other);
            }
            voice_dsp.process_interleaved(&mut mixed, CHANNELS as usize);
            for (dst, src) in mixed.iter_mut().zip(&other) {
                *dst += *src;
            }
        } else {
            self.mix_clicks(doc, plan.timeline_sec, &mut mixed);
            if mix_to_mono {
                openscreen_core::audio_dsp::mix_interleaved_stereo_to_mono(&mut mixed);
            }
            if voice_enhance {
                voice_dsp.process_interleaved(&mut mixed, CHANNELS as usize);
            }
        }
        for value in &mut mixed {
            *value = value.clamp(-1., 1.);
        }
        mixed
    }

    #[cfg(test)]
    fn mix(&mut self, doc: &AxcutDocument, plan: &AudioMixerPlan, len: usize) -> Vec<f32> {
        let mut dummy = VoiceEnhanceDsp::new(SAMPLE_RATE_HZ);
        self.mix_with_voice_enhance(doc, plan, len, false, doc_mix_to_mono_enabled(doc), &mut dummy)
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
    fn preview_mixes_click_sounds_at_their_time() {
        use openscreen_core::scene::SceneClickHit;
        let doc = create_empty_document("clicks", "Clicks", "2026-01-01T00:00:00Z");
        let clicks = SceneClickSound {
            down_path: "down.wav".into(),
            up_path: String::new(),
            hits: vec![SceneClickHit { time_sec: 0.005, gain: 0.5, release: false }],
        };
        let mut cache = PcmCache { clicks, ..Default::default() };
        let samples = Arc::new(std::sync::OnceLock::new());
        samples.set(vec![1.0_f32; 200]).unwrap();
        cache.chunks.push_front(PcmChunk { path: "down.wav".into(), index: 0, samples });
        let mut mixed = vec![0.0_f32; 960];
        cache.mix_clicks(&doc, 0.0, &mut mixed);
        assert!(mixed[..480].iter().all(|s| *s == 0.0));
        assert!(mixed[480..680].iter().all(|s| *s == 0.5));
        assert!(mixed[680..].iter().all(|s| *s == 0.0));
    }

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
            sound: None,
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
            loop_start_sec: None,
            fade_in_ms: 0,
            fade_out_ms: 0,
            end_overflow_ms: None,
            muted: false,
            label: "VO".into(),
            origin: RegionOrigin::User,
            level_keys: Vec::new(),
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
            sound: None,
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
    fn voice_enhance_dsp_suppresses_noise_and_rumble_using_core_ssot() {
        let mut dsp = VoiceEnhanceDsp::new(SAMPLE_RATE_HZ);
        let dt = 1.0_f32 / SAMPLE_RATE_HZ as f32;
        let rc = 1.0_f32 / (std::f32::consts::TAU * 85.0);
        let expected_alpha = rc / (rc + dt);
        assert!((dsp.alpha() - expected_alpha).abs() < 1e-6);

        // 1. DC / low-frequency rumble (0 Hz) decays toward 0 via 90 Hz 2nd-order HPF.
        let mut dc = vec![0.4_f32; 48_000 * 2];
        dsp.process_interleaved(&mut dc, 2);
        let tail_l = dc[dc.len() - 2].abs();
        let tail_r = dc[dc.len() - 1].abs();
        assert!(
            tail_l < 0.02 && tail_r < 0.02,
            "90 Hz HPF must reject DC rumble, got L={tail_l}, R={tail_r}"
        );

        // 2. Stationary broadband noise is significantly attenuated by DeepFilterNet3.
        dsp.reset();
        let mut state = 0x9E37_79B9_u32;
        let mut noisy = Vec::with_capacity(48_000 * 2);
        for _ in 0..48_000 {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let s = ((state as f32 / u32::MAX as f32) * 2.0 - 1.0) * 0.08;
            noisy.push(s);
            noisy.push(s);
        }
        let in_rms = (noisy[48_000..].iter().map(|v| v * v).sum::<f32>() / 48_000.0).sqrt();
        dsp.process_interleaved(&mut noisy, 2);
        let out_rms = (noisy[48_000..].iter().map(|v| v * v).sum::<f32>() / 48_000.0).sqrt();
        assert!(noisy.iter().all(|s| s.is_finite() && s.abs() < 1.0));
        assert!(
            out_rms < in_rms * 0.32,
            "DeepFilterNet3 should suppress noise by >= 10 dB: in={in_rms:.4}, out={out_rms:.4}"
        );

        // 3. Hot transient gets smoothly soft-clipped strictly inside (-1, 1) via tanh.
        dsp.reset();
        let mut hot = vec![2.5_f32; 960 * 2];
        for (i, s) in hot.iter_mut().enumerate() {
            if i % 2 == 1 {
                *s = -2.5;
            }
        }
        dsp.process_interleaved(&mut hot, 2);
        assert!(hot.iter().all(|s| s.is_finite() && s.abs() < 1.0));

        // 4. Atomic flag on LiveAudioWorker toggles instantaneously and tracks document updates.
        let mut doc = create_empty_document("ve_flag", "VE Flag", "2026-01-01T00:00:00Z");
        let worker = LiveAudioWorker::spawn(doc.clone(), false);
        assert!(!worker.is_voice_enhance_enabled());
        worker.set_voice_enhance(true);
        assert!(worker.is_voice_enhance_enabled());
        doc.legacy_editor = Some(serde_json::json!({ "voiceEnhance": false }));
        worker.update_document(&doc);
        assert!(!worker.is_voice_enhance_enabled());
        doc.legacy_editor = Some(serde_json::json!({ "voiceEnhance": true, "mixToMono": true }));
        worker.update_document(&doc);
        assert!(worker.is_voice_enhance_enabled());
        assert!(worker.is_mix_to_mono_enabled());
        worker.set_mix_to_mono(false);
        assert!(!worker.is_mix_to_mono_enabled());
    }

    fn estimate_freq_hz_zero_crossings(stereo: &[f32], sample_rate: u32) -> f64 {
        let frames = stereo.len() / 2;
        if frames < 2 {
            return 0.0;
        }
        let mut crossings = 0usize;
        let mut prev = stereo[0];
        for i in 1..frames {
            let cur = stereo[i * 2];
            if prev < 0.0 && cur >= 0.0 {
                crossings += 1;
            }
            prev = cur;
        }
        let duration_sec = frames as f64 / sample_rate as f64;
        crossings as f64 / duration_sec
    }

    #[test]
    fn speed_region_time_stretch_preserves_pitch_across_playback_rates() {
        let mut doc = create_empty_document("pitch_ok", "Pitch Test", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Tone".into(),
            original_path: "tone.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(4.0),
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
            source_end_sec: Some(4.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 4.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let f0 = 440.0_f64;
        let amp = 0.5_f32;
        let total_frames = SAMPLE_RATE_HZ as usize * 3;
        let mut tone = Vec::with_capacity(total_frames * 2);
        for i in 0..total_frames {
            let s = amp * (std::f64::consts::TAU * f0 * i as f64 / SAMPLE_RATE_HZ as f64).sin() as f32;
            tone.push(s);
            tone.push(s);
        }

        let quantum_frames = SAMPLE_RATE_HZ as usize / 100; // 10 ms (480 frames)
        let quantum_samples = quantum_frames * CHANNELS as usize;
        let quantum_sec = quantum_frames as f64 / SAMPLE_RATE_HZ as f64;
        let num_quanta = 60usize; // 0.60 s wall-clock output

        for rate in [0.5_f64, 1.5_f64, 2.0_f64] {
            let mut cache = PcmCache::default();
            cache.chunks.push_back(PcmChunk {
                path: "tone.mp4".into(),
                index: 0,
                samples: Arc::new(std::sync::OnceLock::from(tone.clone())),
            });

            let mut output = Vec::with_capacity(num_quanta * quantum_samples);
            let mut src_sec = 0.0_f64;
            for q in 0..num_quanta {
                let plan = AudioMixerPlan {
                    timeline_sec: q as f64 * quantum_sec,
                    source_time_sec: Some(src_sec),
                    clip_index: Some(0),
                    primary_asset_id: Some("a1".into()),
                    playback_rate: rate,
                    primary_muted: false,
                    primary_gain: 1.0,
                    mix_to_mono: false,
                    loudness_preset: openscreen_core::document::LoudnessPreset::default(),
                    loudness_target_lufs: openscreen_core::document::LoudnessPreset::default()
                        .target_lufs(),
                    tracks: Vec::new(),
                };
                output.extend_from_slice(&cache.mix(&doc, &plan, quantum_samples));
                src_sec += quantum_sec * rate;
            }

            // Skip initial 60 ms warmup, then verify fundamental frequency stays at 440 Hz (not 440 * rate).
            let steady = &output[(SAMPLE_RATE_HZ as usize * 60 / 1000) * 2..];
            let measured_hz = estimate_freq_hz_zero_crossings(steady, SAMPLE_RATE_HZ);
            let expected_source_sec = num_quanta as f64 * quantum_sec * rate;
            assert!(
                (src_sec - expected_source_sec).abs() < 1e-6,
                "rate {rate}x should consume {expected_source_sec:.3}s of source"
            );
            assert!(
                (measured_hz - f0).abs() <= f0 * 0.03,
                "rate {rate}x shifted pitch! expected ~{f0:.1} Hz, got {measured_hz:.1} Hz"
            );

            // Verify RMS stays close to ideal sine RMS (amp / sqrt(2)) with no dropouts or clipping.
            let rms = (steady.iter().map(|s| s * s).sum::<f32>() / steady.len() as f32).sqrt();
            let ideal_rms = amp / std::f32::consts::SQRT_2;
            assert!(
                (rms - ideal_rms).abs() < 0.08,
                "rate {rate}x RMS expected ~{ideal_rms:.3}, got {rms:.3}"
            );
        }
    }
}
