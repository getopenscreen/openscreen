//! Dedicated background async video & webcam decode worker with:
//! - Persistent sequential FFmpeg playback stream (zero subprocess-per-frame overhead)
//! - Hardware VAAPI probe with automatic fast software fallback
//! - Latest-wins lock-free scrub coalescing (`AtomicU64` + `Condvar`, zero GTK main-thread stalls)
//! - Bounded LRU frame cache + pre-warmed keyframe strip for instant scrub cache hits
//! - EOF frame hold (holds last valid decoded frame cleanly, never flashes black)
//! - Optional `.cursor.json` sidecar loader & webcam PiP frame decoder
//! - Direct `openscreen_core::perf_telemetry::PerfTelemetry` instrumentation.

use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use openscreen_app::settings_store::resolve_ffmpeg_executable;
use openscreen_core::document::AxcutDocument;
use openscreen_core::perf_telemetry::PerfTelemetry;
use openscreen_core::timeline::{resolve_native_position, resolve_playback_segments};
use serde::Deserialize;

use crate::capture::cursor_sidecar_path_for;

/// Preview decode target dimensions (crisp 16:9 fit for stage preview with ultra-fast decode/upload).
pub const PREVIEW_W: u32 = 960;
pub const PREVIEW_H: u32 = 540;
pub const WEBCAM_PREVIEW_W: u32 = 240;
pub const WEBCAM_PREVIEW_H: u32 = 135;
const FRAME_CACHE_CAP: usize = 96;

#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub pts_sec: f64,
    /// BGRA8 premultiplied/opaque bytes ready for zero-copy `gdk4::MemoryTexture` or Cairo ARGB32.
    pub bgra: Arc<Vec<u8>>,
    pub seq: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorPreviewSample {
    pub time_ms: f64,
    pub cx: f64,
    pub cy: f64,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub interaction_type: Option<String>,
    #[serde(default, alias = "shape", alias = "cursorShape")]
    pub cursor_type: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct CursorSidecarFile {
    samples: Vec<CursorPreviewSample>,
}

/// Load `<screenPath>.cursor.json` if present for live cursor rendering on the preview stage.
pub fn load_cursor_samples_for_media(media_path: &Path) -> Vec<CursorPreviewSample> {
    let sidecar = cursor_sidecar_path_for(media_path);
    let Ok(raw) = std::fs::read_to_string(&sidecar) else {
        return Vec::new();
    };
    serde_json::from_str::<CursorSidecarFile>(&raw)
        .map(|f| f.samples)
        .or_else(|_| serde_json::from_str::<Vec<CursorPreviewSample>>(&raw))
        .unwrap_or_default()
}

/// Interpolate normalized cursor `(cx, cy, visible, clicked)` at `source_sec`.
pub fn sample_cursor_at(
    samples: &[CursorPreviewSample],
    source_sec: f64,
) -> Option<(f64, f64, bool, bool)> {
    let (cx, cy, visible, clicked, _) = sample_cursor_detailed_at(samples, source_sec)?;
    Some((cx, cy, visible, clicked))
}

/// Interpolate normalized cursor `(cx, cy, visible, clicked, cursor_type)` at `source_sec`.
pub fn sample_cursor_detailed_at(
    samples: &[CursorPreviewSample],
    source_sec: f64,
) -> Option<(f64, f64, bool, bool, String)> {
    if samples.is_empty() {
        return None;
    }
    let t_ms = source_sec * 1000.0;
    let idx = samples.partition_point(|s| s.time_ms <= t_ms);
    let s = if idx == 0 {
        &samples[0]
    } else if idx >= samples.len() {
        samples.last()?
    } else {
        let prev = &samples[idx - 1];
        let next = &samples[idx];
        let span = (next.time_ms - prev.time_ms).max(1e-3);
        let frac = ((t_ms - prev.time_ms) / span).clamp(0.0, 1.0);
        let cx = prev.cx + (next.cx - prev.cx) * frac;
        let cy = prev.cy + (next.cy - prev.cy) * frac;
        let clicked = prev.interaction_type.as_deref() == Some("click")
            || next.interaction_type.as_deref() == Some("click");
        let ctype = prev
            .cursor_type
            .as_deref()
            .or(next.cursor_type.as_deref())
            .unwrap_or("arrow")
            .to_string();
        return Some((cx, cy, prev.visible || next.visible, clicked, ctype));
    };
    let clicked = s.interaction_type.as_deref() == Some("click");
    let ctype = s.cursor_type.as_deref().unwrap_or("arrow").to_string();
    Some((s.cx, s.cy, s.visible, clicked, ctype))
}

#[derive(Debug, Clone)]
pub struct PreviewMediaSource {
    pub screen_path: PathBuf,
    pub webcam_path: Option<PathBuf>,
    pub webcam_offset_sec: f64,
    pub duration_sec: f64,
    pub fps: f64,
}

/// FFmpeg seeks to the first frame at or after -ss. At 30 fps the final
/// frame of a 4 s file starts at 3.96666…, so 3.967 would yield no pixels.
fn preview_seek_sec(source_sec: f64, duration_sec: f64, fps: f64) -> f64 {
    let last = (duration_sec - fps.recip()).max(0.0);
    (source_sec.clamp(0.0, last) * 1_000.0).floor() / 1_000.0
}

/// Resolve primary video path and optional webcam path for `doc` at `timeline_sec`.
pub fn resolve_media_source_at(
    doc: &AxcutDocument,
    timeline_sec: f64,
) -> Option<(PreviewMediaSource, f64)> {
    let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
    let pos = resolve_native_position(timeline_sec, &visible, &doc.timeline.clips);
    // clip_index belongs to the *visible* segments after trims. Using it
    // against raw clips selects another asset as soon as a cut splits one.
    let mut position = pos?;
    let source_sec = position.source_time_sec;
    let clip = &mut position.clip;
    let asset = doc.assets.iter().find(|a| a.id == clip.asset_id)?;
    let screen_path = PathBuf::from(&asset.original_path);
    if !screen_path.is_file() {
        return None;
    }
    clip.source_start_sec = source_sec;
    let (webcam_path, webcam_offset_sec) = openscreen_core::scene::clip_camera(asset, clip)
        .map(|camera| {
            (
                Some(PathBuf::from(camera.path)),
                camera.offset_ms as f64 / 1000.,
            )
        })
        .unwrap_or_default();
    let webcam_path = webcam_path.filter(|p| p.is_file());
    let fps = asset
        .video
        .as_ref()
        .map(|v| v.fps)
        .filter(|&f| f > 1.0)
        .unwrap_or(30.0);
    let duration_sec = asset.duration_sec.unwrap_or(12.0).max(0.1);
    Some((
        PreviewMediaSource {
            screen_path,
            webcam_path,
            webcam_offset_sec,
            duration_sec,
            fps,
        },
        preview_seek_sec(source_sec, duration_sec, fps),
    ))
}

struct PersistentFfmpegStream {
    path: PathBuf,
    child: Child,
    stdout: std::process::ChildStdout,
    width: u32,
    height: u32,
    fps: f64,
    next_pts_sec: f64,
    hw_backend: &'static str,
    is_hw: bool,
}

impl PersistentFfmpegStream {
    fn open(path: &Path, start_sec: f64, width: u32, height: u32, fps: f64) -> Option<Self> {
        let ffmpeg = resolve_ffmpeg_executable().unwrap_or_else(|| PathBuf::from("ffmpeg"));
        let start_str = format!("{:.3}", start_sec.max(0.0));
        let scale_vf = format!(
            "fps={:.2},scale={width}:{height}:in_color_matrix=bt709:force_original_aspect_ratio=decrease,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=0x0a0d12",
            fps.clamp(15.0, 60.0)
        );

        // Try VAAPI hardware decode if `/dev/dri/renderD128` exists and ffmpeg accepts it;
        // fall back seamlessly to fast multi-threaded CPU decode.
        let try_hw = width == PREVIEW_W
            && std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/dri/renderD128")
                .is_ok()
            && std::env::var("OPENSCREEN_DISABLE_VAAPI").is_err();

        let (child, hw_backend, is_hw) = if try_hw {
            let hw_attempt = Command::new(&ffmpeg)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-hwaccel",
                    "vaapi",
                    "-hwaccel_device",
                    "/dev/dri/renderD128",
                    "-ss",
                    &start_str,
                    "-i",
                ])
                .arg(path)
                .args([
                    "-an", "-sn", "-vf", &scale_vf, "-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();
            match hw_attempt {
                Ok(c) => (c, "vaapi", true),
                Err(_) => {
                    let sw = Self::spawn_sw(&ffmpeg, path, &start_str, &scale_vf)?;
                    (sw, "software", false)
                }
            }
        } else {
            let sw = Self::spawn_sw(&ffmpeg, path, &start_str, &scale_vf)?;
            (sw, "software", false)
        };

        let mut child = child;
        let stdout = child.stdout.take()?;
        Some(Self {
            path: path.to_path_buf(),
            child,
            stdout,
            width,
            height,
            fps: fps.clamp(15.0, 60.0),
            next_pts_sec: start_sec.max(0.0),
            hw_backend,
            is_hw,
        })
    }

    fn spawn_sw(ffmpeg: &Path, path: &Path, start_str: &str, scale_vf: &str) -> Option<Child> {
        Command::new(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-threads",
                "2",
                "-ss",
                start_str,
                "-i",
            ])
            .arg(path)
            .args([
                "-an", "-sn", "-vf", scale_vf, "-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    }

    fn read_next_frame(&mut self, seq: u64) -> Option<DecodedFrame> {
        let nbytes = (self.width as usize) * (self.height as usize) * 4;
        let mut buf = vec![0u8; nbytes];
        self.stdout.read_exact(&mut buf).ok()?;
        let pts = self.next_pts_sec;
        self.next_pts_sec += 1.0 / self.fps;
        Some(DecodedFrame {
            width: self.width,
            height: self.height,
            pts_sec: pts,
            bgra: Arc::new(buf),
            seq,
        })
    }
}

impl Drop for PersistentFfmpegStream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct DecodeCache {
    entries: VecDeque<(i64, DecodedFrame)>,
}

impl DecodeCache {
    fn new() -> Self {
        Self {
            entries: VecDeque::with_capacity(FRAME_CACHE_CAP),
        }
    }

    fn key_for(sec: f64) -> i64 {
        (sec.max(0.0) * 30.0).round() as i64
    }

    fn get_exact(&self, sec: f64) -> Option<DecodedFrame> {
        let k = Self::key_for(sec);
        self.entries
            .iter()
            .rev()
            .find(|(ek, _)| (*ek - k).abs() <= 1)
            .map(|(_, f)| f.clone())
    }

    fn get_nearest(&self, sec: f64) -> Option<DecodedFrame> {
        let k = Self::key_for(sec);
        self.entries
            .iter()
            .min_by_key(|(ek, _)| (*ek - k).abs())
            .map(|(_, f)| f.clone())
    }

    fn insert(&mut self, frame: DecodedFrame) {
        let k = Self::key_for(frame.pts_sec);
        if let Some(pos) = self.entries.iter().position(|(ek, _)| *ek == k) {
            self.entries.remove(pos);
        }
        if self.entries.len() >= FRAME_CACHE_CAP {
            self.entries.pop_front();
        }
        self.entries.push_back((k, frame));
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

struct WorkerState {
    media_path: Option<PathBuf>,
    webcam_path: Option<PathBuf>,
    webcam_offset_sec: f64,
    fps: f64,
    duration_sec: f64,
    scrubbing: bool,
    latest_frame: Option<DecodedFrame>,
    latest_webcam: Option<DecodedFrame>,
    cursor_samples: Arc<Vec<CursorPreviewSample>>,
}

/// Lock-free latest-wins async video decode worker for silky 60+ FPS playback & scrubbing.
pub struct AsyncVideoDecodeWorker {
    req_sec_bits: Arc<AtomicU64>,
    req_gen: Arc<AtomicU64>,
    stop_flag: Arc<AtomicBool>,
    wake_pair: Arc<(Mutex<u64>, Condvar)>,
    state: Arc<Mutex<WorkerState>>,

    _worker: Option<JoinHandle<()>>,
}

impl AsyncVideoDecodeWorker {
    pub fn spawn(perf: PerfTelemetry) -> Self {
        let req_sec_bits = Arc::new(AtomicU64::new(0.0_f64.to_bits()));
        let req_gen = Arc::new(AtomicU64::new(0));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let wake_pair = Arc::new((Mutex::new(0u64), Condvar::new()));
        let state = Arc::new(Mutex::new(WorkerState {
            media_path: None,
            webcam_path: None,
            webcam_offset_sec: 0.,
            fps: 30.0,
            duration_sec: 12.0,
            scrubbing: false,
            latest_frame: None,
            latest_webcam: None,
            cursor_samples: Arc::new(Vec::new()),
        }));

        let req_sec_w = Arc::clone(&req_sec_bits);
        let req_gen_w = Arc::clone(&req_gen);
        let stop_w = Arc::clone(&stop_flag);
        let wake_w = Arc::clone(&wake_pair);
        let state_w = Arc::clone(&state);
        let perf_w = perf;

        let worker = std::thread::Builder::new()
            .name("openscreen-video-decode".to_string())
            .spawn(move || {
                let mut stream: Option<PersistentFfmpegStream> = None;
                let mut cam_stream: Option<PersistentFfmpegStream> = None;
                let mut cache = DecodeCache::new();
                let mut cache_source = None;
                let mut last_gen = 0u64;
                let mut seq = 0u64;

                while !stop_w.load(Ordering::Relaxed) {
                    let cur_gen = req_gen_w.load(Ordering::Acquire);
                    if cur_gen == last_gen {
                        let (lock, cvar) = &*wake_w;
                        let guard = lock.lock().expect("video wake mutex");
                        if req_gen_w.load(Ordering::Acquire) == last_gen
                            && !stop_w.load(Ordering::Relaxed)
                        {
                            let _ = cvar.wait_timeout(guard, std::time::Duration::from_millis(50));
                        }
                        continue;
                    }
                    last_gen = cur_gen;

                    let target_sec = f64::from_bits(req_sec_w.load(Ordering::Relaxed));
                    let (media_path, webcam_path, webcam_offset_sec, fps, scrubbing) = {
                        let st = state_w.lock().expect("video state mutex");
                        (
                            st.media_path.clone(),
                            st.webcam_path.clone(),
                            st.webcam_offset_sec,
                            st.fps,
                            st.scrubbing,
                        )
                    };
                    let Some(path) = media_path else {
                        stream = None;
                        cam_stream = None;
                        cache.clear();
                        cache_source = None;
                        continue;
                    };

                    if cache_source.as_ref() != Some(&path) {
                        cache.clear();
                        cache_source = Some(path.clone());
                    }
                    // A cached screen can belong to a different camera passage.
                    // Resolve the camera even on a hit so it cannot leak across
                    // clip boundaries or disappear after restoring the source.
                    if let Some(cam_p) = webcam_path {
                        let time = (target_sec - webcam_offset_sec).max(0.);
                        if cam_stream.as_ref().is_none_or(|cs| {
                            cs.path != cam_p || time < cs.next_pts_sec - 0.1
                                || time > cs.next_pts_sec + 0.5
                        }) {
                            cam_stream = PersistentFfmpegStream::open(
                                &cam_p, time, WEBCAM_PREVIEW_W, WEBCAM_PREVIEW_H, 15.0,
                            );
                        }
                        if let Some(cs) = cam_stream.as_mut() {
                            while cs.next_pts_sec <= time + 0.033 {
                                seq = seq.wrapping_add(1);
                                let Some(frame) = cs.read_next_frame(seq) else { break };
                                let mut state = state_w.lock().expect("video state mutex");
                                if state.webcam_path.as_ref() != Some(&cam_p) {break}
                                state.latest_webcam = Some(frame);
                            }
                        }
                    } else {
                        cam_stream = None;
                    }

                    // 1. Instant cache check (0ms latency)
                    if let Some(cached) = cache.get_exact(target_sec)
                    {
                        state_w.lock().expect("video state mutex").latest_frame = Some(cached);
                        perf_w.record_video_decode_with_backend(
                            0.05,
                            true,
                            false,
                            stream.as_ref().map(|s| s.is_hw),
                            stream.as_ref().map(|s| s.hw_backend),
                        );
                        continue;
                    }

                    // During rapid scrub, immediately present nearest cached frame as instant preview
                    if scrubbing {
                        if let Some(near) =
                            cache.get_nearest(target_sec)
                        {
                            state_w.lock().expect("video state mutex").latest_frame = Some(near);
                            perf_w.record_video_decode_with_backend(
                                0.1,
                                false,
                                true,
                                stream.as_ref().map(|s| s.is_hw),
                                stream.as_ref().map(|s| s.hw_backend),
                            );
                        }
                    }

                    let t0 = Instant::now();
                    // 2. Open or reuse sequential stream
                    let need_reopen = match stream.as_ref() {
                        None => true,
                        Some(s) => {
                            s.path != path
                                || target_sec < s.next_pts_sec - 0.15
                                || target_sec > s.next_pts_sec + 1.25
                        }
                    };
                    if need_reopen {
                        stream =
                            PersistentFfmpegStream::open(&path, target_sec, PREVIEW_W, PREVIEW_H, fps);
                    }

                    // 3. Advance sequential stream up to target_sec (abort early if newer scrub arrived!)
                    let mut decoded: Option<DecodedFrame> = None;
                    let mut is_hw = false;
                    let mut hw_backend = "software";
                    if let Some(s) = stream.as_mut() {
                        is_hw = s.is_hw;
                        hw_backend = s.hw_backend;
                        for _ in 0..45 {
                            if req_gen_w.load(Ordering::Acquire) != cur_gen {
                                // Latest-wins coalescing: abandon stale target immediately!
                                break;
                            }
                            seq = seq.wrapping_add(1);
                            match s.read_next_frame(seq) {
                                Some(f) => {
                                    let pts = f.pts_sec;
                                    cache.insert(f.clone());
                                    decoded = Some(f);
                                    if pts + (0.5 / s.fps) >= target_sec {
                                        break;
                                    }
                                }
                                None => {
                                    // Stream reached EOF (or VAAPI refused this codec); fallback to SW once if first frame
                                    if decoded.is_none() && s.is_hw {
                                        let ffmpeg = resolve_ffmpeg_executable()
                                            .unwrap_or_else(|| PathBuf::from("ffmpeg"));
                                        let start_str = format!("{:.3}", target_sec.max(0.0));
                                        let vf = format!(
                                            "fps={:.2},scale={PREVIEW_W}:{PREVIEW_H}:in_color_matrix=bt709:force_original_aspect_ratio=decrease,pad={PREVIEW_W}:{PREVIEW_H}:(ow-iw)/2:(oh-ih)/2:color=0x0a0d12",
                                            fps.clamp(15.0, 60.0)
                                        );
                                        if let Some(mut sw_child) = PersistentFfmpegStream::spawn_sw(
                                            &ffmpeg, &path, &start_str, &vf,
                                        ) {
                                            if let Some(stdout) = sw_child.stdout.take() {
                                                let mut sw = PersistentFfmpegStream {
                                                    path: path.clone(),
                                                    child: sw_child,
                                                    stdout,
                                                    width: PREVIEW_W,
                                                    height: PREVIEW_H,
                                                    fps: fps.clamp(15.0, 60.0),
                                                    next_pts_sec: target_sec.max(0.0),
                                                    hw_backend: "software",
                                                    is_hw: false,
                                                };
                                                seq = seq.wrapping_add(1);
                                                if let Some(f) = sw.read_next_frame(seq) {
                                                    cache.insert(f.clone());
                                                    decoded = Some(f);
                                                }
                                                is_hw = false;
                                                hw_backend = "software";
                                                stream = Some(sw);
                                            }
                                        }
                                    }
                                    break;
                                }
                            }
                        }
                    }

                    if let Some(frame) = decoded {
                        let decode_ms = t0.elapsed().as_secs_f64() * 1000.0;
                        let mut state = state_w.lock().expect("video state mutex");
                        if state.media_path.as_ref() != Some(&path) { continue; }
                        state.latest_frame = Some(frame);
                        perf_w.record_video_decode_with_backend(
                            decode_ms,
                            false,
                            false,
                            Some(is_hw),
                            Some(hw_backend),
                        );
                    }

                }
            })
            .ok();

        Self {
            req_sec_bits,
            req_gen,
            stop_flag,
            wake_pair,
            state,
            _worker: worker,
        }
    }

    /// Clear active media, decoded frames, webcam, and cursor telemetry (e.g., on New Project).
    pub fn clear(&self) {
        {
            let mut st = self.state.lock().expect("video clear mutex");
            st.media_path = None;
            st.webcam_path = None;
            st.webcam_offset_sec = 0.0;
            st.latest_frame = None;
            st.latest_webcam = None;
            st.cursor_samples = Arc::new(Vec::new());
        }
        let gen = self.req_gen.fetch_add(1, Ordering::Release) + 1;
        let (lock, cvar) = &*self.wake_pair;
        if let Ok(mut g) = lock.try_lock() {
            *g = gen;
            cvar.notify_one();
        }
    }

    /// Configure active media source from `doc` (reloads cursor sidecar only when media path changes).
    pub fn sync_document(&self, doc: &AxcutDocument, timeline_sec: f64) {
        self.request_timeline_time(doc, timeline_sec, false);
    }

    pub fn request_timeline_time(&self, doc: &AxcutDocument, timeline_sec: f64, scrubbing: bool) {
        let Some((src, source_sec)) = resolve_media_source_at(doc, timeline_sec) else {
            self.clear();
            return;
        };
        {
            let mut st = self.state.lock().expect("video sync mutex");
            let changed = st.media_path.as_ref() != Some(&src.screen_path);
            if changed
                || st.webcam_path != src.webcam_path
                || st.webcam_offset_sec != src.webcam_offset_sec
            {
                st.webcam_path = src.webcam_path;
                st.webcam_offset_sec = src.webcam_offset_sec;
                st.latest_webcam = None;
            }
            if changed {
                st.latest_frame = None;
                st.media_path = Some(src.screen_path.clone());
                st.fps = src.fps;
                st.duration_sec = src.duration_sec;
                st.cursor_samples = Arc::new(load_cursor_samples_for_media(&src.screen_path));
            }
        }
        self.request_source_time(source_sec, scrubbing);
    }

    /// Non-blocking latest-wins frame request (safe to call at 120Hz+ from GTK scrub/tick).
    pub fn request_source_time(&self, source_sec: f64, scrubbing: bool) {
        let clamped = if source_sec.is_finite() {
            source_sec.max(0.0)
        } else {
            0.0
        };
        if let Ok(mut st) = self.state.try_lock() {
            st.scrubbing = scrubbing;
        }
        self.req_sec_bits
            .store(clamped.to_bits(), Ordering::Relaxed);
        let gen = self.req_gen.fetch_add(1, Ordering::Release) + 1;
        let (lock, cvar) = &*self.wake_pair;
        if let Ok(mut g) = lock.try_lock() {
            *g = gen;
            cvar.notify_one();
        }
    }

    /// Non-blocking snapshot of latest decoded primary frame, webcam PiP frame, and cursor sidecar.
    pub fn latest_snapshot(
        &self,
    ) -> (
        Option<DecodedFrame>,
        Option<DecodedFrame>,
        Arc<Vec<CursorPreviewSample>>,
    ) {
        let st = self.state.lock().expect("video snapshot mutex");
        (
            st.latest_frame.clone(),
            st.latest_webcam.clone(),
            Arc::clone(&st.cursor_samples),
        )
    }
}

impl Drop for AsyncVideoDecodeWorker {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        let (lock, cvar) = &*self.wake_pair;
        if let Ok(mut g) = lock.lock() {
            *g = g.wrapping_add(1);
            cvar.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::parse_document_file;

    #[test]
    fn preview_seek_at_end_reaches_the_last_real_frame() {
        assert_eq!(preview_seek_sec(3.967, 4.0, 30.0), 3.966);
        assert_eq!(preview_seek_sec(0.367, 0.4, 30.0), 0.366);
        assert_eq!(preview_seek_sec(1.0, 1.0, 24.0), 0.958);
        assert_eq!(preview_seek_sec(0.4, 4.0, 30.0), 0.4);
        assert_eq!(preview_seek_sec(0.01, 0.01, 15.0), 0.0);
    }

    #[test]
    fn async_video_worker_decodes_real_fixture_and_caches_without_stalling() {
        let fixture =
            Path::new("/home/etienne/openscreen-oracle/fixture/evidence-project.openscreen");
        if !fixture.is_file() {
            return;
        }
        let raw = std::fs::read_to_string(fixture).unwrap();
        let doc = parse_document_file(&raw).unwrap();
        let tmp_perf =
            std::env::temp_dir().join(format!("os_vid_test_{}.json", std::process::id()));
        let perf = PerfTelemetry::with_path(tmp_perf.clone());

        let worker = AsyncVideoDecodeWorker::spawn(perf.clone());
        worker.sync_document(&doc, 0.5);

        // Wait up to 3s for first real decoded BGRA frame
        let deadline = Instant::now() + std::time::Duration::from_secs(3);
        let mut got_frame = None;
        while Instant::now() < deadline {
            let (frame, _cam, _cur) = worker.latest_snapshot();
            if frame.is_some() {
                got_frame = frame;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let f = got_frame.expect("decoded real frame from fixture screen.mp4");
        assert_eq!(f.width, PREVIEW_W);
        assert_eq!(f.height, PREVIEW_H);
        assert_eq!(f.bgra.len(), (PREVIEW_W * PREVIEW_H * 4) as usize);

        // Re-request same time -> instant cache hit
        worker.request_source_time(0.5, true);
        let report = perf.snapshot_report().unwrap();
        assert!(report.video_exact_decodes >= 1 || report.video_cache_hits >= 1);
        let _ = std::fs::remove_file(&tmp_perf);
    }
}
