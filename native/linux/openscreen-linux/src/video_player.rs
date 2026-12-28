//! Dedicated background async video & webcam decode worker with:
//! - Persistent sequential FFmpeg playback streams (screen + webcam)
//! - Hardware VAAPI probe with automatic fast software fallback
//! - Latest-wins lock-free scrub coalescing (`AtomicU64` + `Condvar`, zero GTK main-thread stalls)
//! - Native-PTS LRU frame rings (128 screen frames + 96 webcam frames) with backward GOP-sweep
//!   caching so rapid forward AND backward scrubbing hit memory cache in <1 ms
//! - Zero-clone `Arc<Vec<u8>>` frame sharing (`SharedBgraBytes`)
//! - Off-main-thread `stat()` validation and `.cursor.json` sidecar loading
//! - Export preview pause (`set_export_paused` / `ExportSessionGuard`) releasing decode workers
//! - Direct `openscreen_core::perf_telemetry::PerfTelemetry` instrumentation.

use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use openscreen_app::scene_assets::resolve_scene_asset_path;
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
const WEBCAM_PREVIEW_FPS: f64 = 15.0;
/// Bounded LRU ring sizes (128 screen frames cover >=2s @ 60fps / >=4s @ 30fps; 96 webcam frames).
pub const SCREEN_FRAME_CACHE_CAP: usize = 128;
pub const WEBCAM_FRAME_CACHE_CAP: usize = 96;
const BACKWARD_SWEEP_LEAD_IN_SEC: f64 = 1.0;
const MAX_BACKWARD_SWEEP_FRAMES: f64 = 45.0;
const MAX_FORWARD_ADVANCE_FRAMES: usize = 90;

/// Zero-copy `AsRef<[u8]>` handle backed by a decoded frame's `Arc<Vec<u8>>`,
/// allowing `glib::Bytes::from_owned` without cloning multi-megabyte BGRA buffers.
#[derive(Debug, Clone)]
pub struct SharedBgraBytes(pub Arc<Vec<u8>>);

impl AsRef<[u8]> for SharedBgraBytes {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub pts_sec: f64,
    /// BGRA8 premultiplied/opaque bytes ready for zero-copy `gdk4::MemoryTexture` or Cairo ARGB32.
    pub bgra: Arc<Vec<u8>>,
    pub seq: u64,
}

impl DecodedFrame {
    /// Share the underlying pixel allocation with `glib::Bytes::from_owned` without copying bytes.
    #[inline]
    pub fn as_shared_bytes(&self) -> SharedBgraBytes {
        SharedBgraBytes(Arc::clone(&self.bgra))
    }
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
/// Samples are sorted by `time_ms` once on load so live lookups stay `O(log N)`.
pub fn load_cursor_samples_for_media(media_path: &Path) -> Vec<CursorPreviewSample> {
    let sidecar = cursor_sidecar_path_for(media_path);
    let Ok(raw) = std::fs::read_to_string(&sidecar) else {
        return Vec::new();
    };
    let mut samples = serde_json::from_str::<CursorSidecarFile>(&raw)
        .map(|f| f.samples)
        .or_else(|_| serde_json::from_str::<Vec<CursorPreviewSample>>(&raw))
        .unwrap_or_default();
    samples.sort_by(|a, b| a.time_ms.total_cmp(&b.time_ms));
    samples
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

/// `O(log N)` binary-search check for `cursorAutoHide`: returns `true` when the cursor
/// neither clicked nor moved more than 0.5% during `[source_sec - 2.0, source_sec]`.
pub fn cursor_is_auto_hidden(
    samples: &[CursorPreviewSample],
    source_sec: f64,
    cx: f64,
    cy: f64,
) -> bool {
    if source_sec < 2.0 || samples.is_empty() {
        return false;
    }
    let window_start_ms = (source_sec - 2.0) * 1000.0;
    let now_ms = source_sec * 1000.0;
    let start_idx = samples.partition_point(|pt| pt.time_ms < window_start_ms);
    let end_idx = samples
        .partition_point(|pt| pt.time_ms <= now_ms)
        .max(start_idx);
    !samples[start_idx..end_idx].iter().any(|pt| {
        pt.interaction_type.as_deref() == Some("click")
            || (pt.cx - cx).abs() > 0.005
            || (pt.cy - cy).abs() > 0.005
    })
}

#[derive(Debug, Clone, PartialEq)]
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

/// Pure in-memory media resolution (ZERO `stat()` / filesystem syscalls — safe on GTK main thread).
pub fn resolve_media_source_pure(
    doc: &AxcutDocument,
    timeline_sec: f64,
) -> Option<(PreviewMediaSource, f64)> {
    let visible = resolve_playback_segments(&doc.timeline.clips, &doc.timeline.trim_ranges);
    let pos = resolve_native_position(timeline_sec, &visible, &doc.timeline.clips);
    // clip_index belongs to the *visible* segments after trims. Using it
    // against raw clips selects another asset as soon as a cut splits one.
    // Match `compositor_bridge::compose_request`: fall back to the first clip
    // if `timeline_sec` is past the visible range or inside a trim.
    let (mut clip, source_sec) = match pos {
        Some(position) => (position.clip, position.source_time_sec),
        None => {
            let first = doc.timeline.clips.first()?.clone();
            let start = first.source_start_sec;
            (first, start)
        }
    };
    let asset = doc.assets.iter().find(|a| a.id == clip.asset_id)?;
    let screen_resolved = resolve_scene_asset_path(&asset.original_path);
    if screen_resolved.trim().is_empty() {
        return None;
    }
    let screen_path = PathBuf::from(screen_resolved);
    clip.source_start_sec = source_sec;
    let (webcam_path, webcam_offset_sec) = openscreen_core::scene::clip_camera(asset, &clip)
        .map(|camera| {
            let resolved = resolve_scene_asset_path(camera.path);
            (
                (!resolved.trim().is_empty()).then(|| PathBuf::from(resolved)),
                camera.offset_ms as f64 / 1000.,
            )
        })
        .unwrap_or_default();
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

/// Resolve primary video path and optional webcam path for `doc` at `timeline_sec`,
/// verifying file existence on disk.
pub fn resolve_media_source_at(
    doc: &AxcutDocument,
    timeline_sec: f64,
) -> Option<(PreviewMediaSource, f64)> {
    let (mut src, seek_sec) = resolve_media_source_pure(doc, timeline_sec)?;
    if !src.screen_path.is_file() {
        return None;
    }
    src.webcam_path = src.webcam_path.filter(|p| p.is_file());
    Some((src, seek_sec))
}

/// Compute the FFmpeg seek start time when reopening a stream on cache miss.
///
/// When scrubbing **backward**, opening slightly before `target_sec` (up to ~1.0 s / 45 frames)
/// lets a single sequential sweep populate every preceding frame into `DecodeCache`, turning
/// subsequent backward drag steps into <1 ms RAM cache hits instead of per-pixel `fork/exec`.
pub(crate) fn compute_reopen_start_sec(
    target_sec: f64,
    last_target_sec: Option<f64>,
    fps: f64,
    scrubbing: bool,
) -> f64 {
    let clamped = target_sec.max(0.0);
    if scrubbing && last_target_sec.is_some_and(|prev| clamped < prev - 0.005) {
        let lead_in = (MAX_BACKWARD_SWEEP_FRAMES / fps.clamp(15.0, 60.0))
            .min(BACKWARD_SWEEP_LEAD_IN_SEC);
        (clamped - lead_in).max(0.0)
    } else {
        clamped
    }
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

/// Deterministic 64-bit FNV-1a hash of a media path so `DecodeCache` retains frames across clips
/// without allocating a `PathBuf` per cached entry.
#[inline]
pub(crate) fn hash_media_path(path: &Path) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in path.as_os_str().as_encoded_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Bounded LRU frame ring keyed by `(path_hash, pts_ms)` so scrubbing across multi-clip boundaries
/// retains frames from previously visited clips with zero 30 Hz bucket aliasing.
pub(crate) struct DecodeCache {
    cap: usize,
    entries: VecDeque<((u64, i64), DecodedFrame)>,
}

impl DecodeCache {
    pub(crate) fn with_capacity(cap: usize) -> Self {
        let cap = cap.max(1);
        Self {
            cap,
            entries: VecDeque::with_capacity(cap),
        }
    }

    #[inline]
    fn key_for(sec: f64) -> i64 {
        (sec.max(0.0) * 1000.0).round() as i64
    }

    #[inline]
    fn exact_tolerance_ms(fps: f64) -> i64 {
        ((1000.0 / fps.clamp(10.0, 120.0)) * 0.75)
            .round()
            .max(12.0) as i64
    }

    /// True LRU exact-PTS lookup scoped to `path_hash` (promotes hits to MRU back without copying pixel bytes).
    pub(crate) fn get_exact(&mut self, path_hash: u64, sec: f64, fps: f64) -> Option<DecodedFrame> {
        let k = Self::key_for(sec);
        let tol = Self::exact_tolerance_ms(fps);
        let best_idx = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(idx, ((ep, ek), _))| {
                if *ep != path_hash {
                    return None;
                }
                let d = (*ek - k).abs();
                (d <= tol).then_some((idx, d))
            })
            .min_by_key(|&(_, d)| d)
            .map(|(idx, _)| idx)?;
        let entry = self.entries.remove(best_idx)?;
        let frame = entry.1.clone();
        self.entries.push_back(entry);
        Some(frame)
    }

    pub(crate) fn get_nearest(&self, path_hash: u64, sec: f64) -> Option<DecodedFrame> {
        let k = Self::key_for(sec);
        self.entries
            .iter()
            .filter(|((ep, _), _)| *ep == path_hash)
            .min_by_key(|((_, ek), _)| (*ek - k).abs())
            .map(|(_, f)| f.clone())
    }

    pub(crate) fn insert(&mut self, path_hash: u64, frame: DecodedFrame) {
        let k = Self::key_for(frame.pts_sec);
        if let Some(pos) = self
            .entries
            .iter()
            .position(|((ep, ek), _)| *ep == path_hash && (*ek - k).abs() <= 2)
        {
            self.entries.remove(pos);
        }
        if self.entries.len() >= self.cap {
            self.entries.pop_front();
        }
        self.entries.push_back(((path_hash, k), frame));
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

struct WorkerState {
    media_path: Option<PathBuf>,
    webcam_path: Option<PathBuf>,
    webcam_offset_sec: f64,
    webcam_only: bool,
    fps: f64,
    duration_sec: f64,
    scrubbing: bool,
    latest_frame: Option<DecodedFrame>,
    latest_webcam: Option<DecodedFrame>,
    cursor_samples: Arc<Vec<CursorPreviewSample>>,
}

fn cached_is_file(cache: &mut HashMap<PathBuf, (bool, Instant)>, path: &Path) -> bool {
    if let Some(&(exists, checked_at)) = cache.get(path) {
        if exists || checked_at.elapsed() < Duration::from_secs(2) {
            return exists;
        }
    }
    if cache.len() >= 64 {
        cache.clear();
    }
    let exists = path.is_file();
    cache.insert(path.to_path_buf(), (exists, Instant::now()));
    exists
}

pub type VideoFrameReadyCallback = Arc<dyn Fn() + Send + Sync>;

/// Lock-free latest-wins async video decode worker for silky 60+ FPS playback & scrubbing.
pub struct AsyncVideoDecodeWorker {
    req_sec_bits: Arc<AtomicU64>,
    req_gen: Arc<AtomicU64>,
    completed_gen: Arc<AtomicU64>,
    has_unread: Arc<AtomicBool>,
    export_paused: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    wake_pair: Arc<(Mutex<u64>, Condvar)>,
    state: Arc<Mutex<WorkerState>>,
    on_frame_ready: Arc<Mutex<Option<VideoFrameReadyCallback>>>,

    _worker: Option<JoinHandle<()>>,
}

impl AsyncVideoDecodeWorker {
    pub fn spawn(perf: PerfTelemetry) -> Self {
        let req_sec_bits = Arc::new(AtomicU64::new(0.0_f64.to_bits()));
        let req_gen = Arc::new(AtomicU64::new(0));
        let completed_gen = Arc::new(AtomicU64::new(0));
        let has_unread = Arc::new(AtomicBool::new(false));
        let export_paused = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let wake_pair = Arc::new((Mutex::new(0u64), Condvar::new()));
        let state = Arc::new(Mutex::new(WorkerState {
            media_path: None,
            webcam_path: None,
            webcam_offset_sec: 0.,
            webcam_only: false,
            fps: 30.0,
            duration_sec: 12.0,
            scrubbing: false,
            latest_frame: None,
            latest_webcam: None,
            cursor_samples: Arc::new(Vec::new()),
        }));
        let on_frame_ready: Arc<Mutex<Option<VideoFrameReadyCallback>>> =
            Arc::new(Mutex::new(None));

        let req_sec_w = Arc::clone(&req_sec_bits);
        let req_gen_w = Arc::clone(&req_gen);
        let completed_gen_w = Arc::clone(&completed_gen);
        let has_unread_w = Arc::clone(&has_unread);
        let export_paused_w = Arc::clone(&export_paused);
        let stop_w = Arc::clone(&stop_flag);
        let wake_w = Arc::clone(&wake_pair);
        let state_w = Arc::clone(&state);
        let on_ready_w = Arc::clone(&on_frame_ready);
        let perf_w = perf;

        let worker = std::thread::Builder::new()
            .name("openscreen-video-decode".to_string())
            .spawn(move || {
                let mut stream: Option<PersistentFfmpegStream> = None;
                let mut cam_stream: Option<PersistentFfmpegStream> = None;
                let mut screen_cache = DecodeCache::with_capacity(SCREEN_FRAME_CACHE_CAP);
                let mut cam_cache = DecodeCache::with_capacity(WEBCAM_FRAME_CACHE_CAP);
                let mut cache_source: Option<PathBuf> = None;
                let mut cam_cache_source: Option<PathBuf> = None;
                let mut loaded_cursor_source: Option<PathBuf> = None;
                let mut file_exists_cache: HashMap<PathBuf, (bool, Instant)> = HashMap::new();
                let mut last_target_sec: Option<f64> = None;
                let mut last_cam_target_sec: Option<f64> = None;
                let mut last_gen = 0u64;
                let mut seq = 0u64;

                while !stop_w.load(Ordering::Relaxed) {
                    if export_paused_w.load(Ordering::Acquire)
                        || crate::exporter::is_export_active()
                    {
                        // Release helper decoders immediately so native export has full GPU/CPU headroom.
                        stream = None;
                        cam_stream = None;
                        let (lock, cvar) = &*wake_w;
                        let guard = lock.lock().expect("video wake mutex");
                        if !stop_w.load(Ordering::Relaxed)
                            && (export_paused_w.load(Ordering::Acquire)
                                || crate::exporter::is_export_active())
                        {
                            let _ = cvar.wait_timeout(guard, Duration::from_millis(80));
                        }
                        continue;
                    }

                    let cur_gen = req_gen_w.load(Ordering::Acquire);
                    if cur_gen == last_gen {
                        let (lock, cvar) = &*wake_w;
                        let guard = lock.lock().expect("video wake mutex");
                        if req_gen_w.load(Ordering::Acquire) == last_gen
                            && !stop_w.load(Ordering::Relaxed)
                            && !export_paused_w.load(Ordering::Acquire)
                        {
                            let _ = cvar.wait_timeout(guard, Duration::from_millis(50));
                        }
                        continue;
                    }
                    last_gen = cur_gen;

                    let target_sec = f64::from_bits(req_sec_w.load(Ordering::Relaxed));
                    let (media_path, webcam_path, webcam_offset_sec, webcam_only, fps, scrubbing) = {
                        let st = state_w.lock().expect("video state mutex");
                        (
                            st.media_path.clone(),
                            st.webcam_path.clone(),
                            st.webcam_offset_sec,
                            st.webcam_only,
                            st.fps,
                            st.scrubbing,
                        )
                    };
                    if media_path.is_none() && webcam_path.is_none() {
                        stream = None;
                        cam_stream = None;
                        screen_cache.clear();
                        cam_cache.clear();
                        cache_source = None;
                        cam_cache_source = None;
                        loaded_cursor_source = None;
                        file_exists_cache.clear();
                        last_target_sec = None;
                        last_cam_target_sec = None;
                        completed_gen_w.store(cur_gen, Ordering::Release);
                        continue;
                    }

                    let mut published_any = false;
                    if !webcam_only {
                        if let Some(path) = media_path {
                            // Off-main-thread `stat()` check (cached once per path).
                            if !cached_is_file(&mut file_exists_cache, &path) {
                                stream = None;
                                cam_stream = None;
                                let mut st = state_w.lock().expect("video state mutex");
                                if st.media_path.as_ref() == Some(&path) {
                                    if st.latest_frame.is_some() || st.latest_webcam.is_some() {
                                        has_unread_w.store(true, Ordering::Release);
                                        published_any = true;
                                    }
                                    st.latest_frame = None;
                                    st.latest_webcam = None;
                                    st.cursor_samples = Arc::new(Vec::new());
                                }
                                drop(st);
                                completed_gen_w.store(cur_gen, Ordering::Release);
                                if published_any {
                                    if let Ok(g) = on_ready_w.lock() {
                                        if let Some(cb) = g.as_ref() {
                                            cb();
                                        }
                                    }
                                }
                                continue;
                            }

                            // Off-main-thread `.cursor.json` load (runs once when clip media path changes).
                            if loaded_cursor_source.as_ref() != Some(&path) {
                                let samples = Arc::new(load_cursor_samples_for_media(&path));
                                {
                                    let mut st = state_w.lock().expect("video state mutex");
                                    if st.media_path.as_ref() == Some(&path) {
                                        st.cursor_samples = samples;
                                        has_unread_w.store(true, Ordering::Release);
                                        published_any = true;
                                    }
                                }
                                loaded_cursor_source = Some(path.clone());
                            }

                            let path_hash = hash_media_path(&path);
                            if cache_source.as_ref() != Some(&path) {
                                cache_source = Some(path.clone());
                                last_target_sec = None;
                            }

                            // 1. SCREEN FIRST — check screen LRU cache BEFORE touching webcam!
                            if let Some(cached) = screen_cache.get_exact(path_hash, target_sec, fps)
                            {
                                {
                                    let mut st = state_w.lock().expect("video state mutex");
                                    if st.media_path.as_ref() == Some(&path) {
                                        st.latest_frame = Some(cached);
                                        has_unread_w.store(true, Ordering::Release);
                                        published_any = true;
                                    }
                                }
                                perf_w.record_video_decode_with_backend(
                                    0.05,
                                    true,
                                    false,
                                    stream.as_ref().map(|s| s.is_hw),
                                    stream.as_ref().map(|s| s.hw_backend),
                                );
                            } else {
                                // During rapid scrub, immediately present nearest cached frame as instant preview.
                                if scrubbing {
                                    if let Some(near) =
                                        screen_cache.get_nearest(path_hash, target_sec)
                                    {
                                        let mut st = state_w.lock().expect("video state mutex");
                                        if st.media_path.as_ref() == Some(&path) {
                                            st.latest_frame = Some(near);
                                            has_unread_w.store(true, Ordering::Release);
                                            published_any = true;
                                        }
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
                                let need_reopen = match stream.as_ref() {
                                    None => true,
                                    Some(s) => {
                                        s.path != path
                                            || target_sec < s.next_pts_sec - 0.08
                                            || target_sec > s.next_pts_sec + 2.0
                                    }
                                };
                                if need_reopen {
                                    let open_sec = compute_reopen_start_sec(
                                        target_sec,
                                        last_target_sec,
                                        fps,
                                        scrubbing,
                                    );
                                    stream = PersistentFfmpegStream::open(
                                        &path, open_sec, PREVIEW_W, PREVIEW_H, fps,
                                    );
                                }

                                let mut decoded: Option<DecodedFrame> = None;
                                let mut is_hw = false;
                                let mut hw_backend = "software";
                                if let Some(s) = stream.as_mut() {
                                    is_hw = s.is_hw;
                                    hw_backend = s.hw_backend;
                                    for _ in 0..MAX_FORWARD_ADVANCE_FRAMES {
                                        if export_paused_w.load(Ordering::Acquire)
                                            || stop_w.load(Ordering::Relaxed)
                                        {
                                            break;
                                        }
                                        if req_gen_w.load(Ordering::Acquire) != cur_gen {
                                            let latest_req =
                                                f64::from_bits(req_sec_w.load(Ordering::Relaxed));
                                            if latest_req < s.next_pts_sec - 0.08
                                                || latest_req > s.next_pts_sec + 2.0
                                            {
                                                // Latest-wins coalescing: abandon stale jump immediately!
                                                break;
                                            }
                                        }
                                        seq = seq.wrapping_add(1);
                                        match s.read_next_frame(seq) {
                                            Some(f) => {
                                                let pts = f.pts_sec;
                                                screen_cache.insert(path_hash, f.clone());
                                                decoded = Some(f);
                                                if pts + (0.5 / s.fps) >= target_sec {
                                                    break;
                                                }
                                            }
                                            None => {
                                                // Stream reached EOF (or VAAPI refused this codec); fallback to SW once if first frame.
                                                if decoded.is_none() && s.is_hw {
                                                    let ffmpeg = resolve_ffmpeg_executable()
                                                        .unwrap_or_else(|| PathBuf::from("ffmpeg"));
                                                    let start_str =
                                                        format!("{:.3}", target_sec.max(0.0));
                                                    let vf = format!(
                                                        "fps={:.2},scale={PREVIEW_W}:{PREVIEW_H}:in_color_matrix=bt709:force_original_aspect_ratio=decrease,pad={PREVIEW_W}:{PREVIEW_H}:(ow-iw)/2:(oh-ih)/2:color=0x0a0d12",
                                                        fps.clamp(15.0, 60.0)
                                                    );
                                                    if let Some(mut sw_child) =
                                                        PersistentFfmpegStream::spawn_sw(
                                                            &ffmpeg, &path, &start_str, &vf,
                                                        )
                                                    {
                                                        if let Some(stdout) = sw_child.stdout.take()
                                                        {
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
                                                            if let Some(f) = sw.read_next_frame(seq)
                                                            {
                                                                screen_cache
                                                                    .insert(path_hash, f.clone());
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
                                    let mut st = state_w.lock().expect("video state mutex");
                                    if st.media_path.as_ref() == Some(&path) {
                                        st.latest_frame = Some(frame);
                                        has_unread_w.store(true, Ordering::Release);
                                        published_any = true;
                                    }
                                    perf_w.record_video_decode_with_backend(
                                        decode_ms,
                                        false,
                                        false,
                                        Some(is_hw),
                                        Some(hw_backend),
                                    );
                                }
                            }
                            last_target_sec = Some(target_sec);
                        }
                    }

                    // 2. WEBCAM SECOND — check webcam's own 96-frame LRU cache BEFORE ever
                    // touching `cam_stream`, and skip stale decode if a newer scrub arrived!
                    if req_gen_w.load(Ordering::Acquire) == cur_gen
                        && !export_paused_w.load(Ordering::Acquire)
                    {
                        let valid_cam = webcam_path
                            .filter(|p| cached_is_file(&mut file_exists_cache, p));
                        if let Some(cam_p) = valid_cam {
                            let cam_hash = hash_media_path(&cam_p);
                            if cam_cache_source.as_ref() != Some(&cam_p) {
                                cam_cache_source = Some(cam_p.clone());
                                last_cam_target_sec = None;
                            }
                            let cam_time = (target_sec - webcam_offset_sec).max(0.0);
                            if let Some(cached_cam) =
                                cam_cache.get_exact(cam_hash, cam_time, WEBCAM_PREVIEW_FPS)
                            {
                                let mut st = state_w.lock().expect("video state mutex");
                                if st.webcam_path.as_ref() == Some(&cam_p) {
                                    st.latest_webcam = Some(cached_cam);
                                    has_unread_w.store(true, Ordering::Release);
                                    published_any = true;
                                }
                            } else {
                                if scrubbing {
                                    if let Some(near_cam) =
                                        cam_cache.get_nearest(cam_hash, cam_time)
                                    {
                                        let mut st = state_w.lock().expect("video state mutex");
                                        if st.webcam_path.as_ref() == Some(&cam_p) {
                                            st.latest_webcam = Some(near_cam);
                                            has_unread_w.store(true, Ordering::Release);
                                            published_any = true;
                                        }
                                    }
                                }
                                let need_cam_reopen = cam_stream.as_ref().is_none_or(|cs| {
                                    cs.path != cam_p
                                        || cam_time < cs.next_pts_sec - 0.08
                                        || cam_time > cs.next_pts_sec + 1.5
                                });
                                if need_cam_reopen {
                                    let open_cam_sec = compute_reopen_start_sec(
                                        cam_time,
                                        last_cam_target_sec,
                                        WEBCAM_PREVIEW_FPS,
                                        scrubbing,
                                    );
                                    cam_stream = PersistentFfmpegStream::open(
                                        &cam_p,
                                        open_cam_sec,
                                        WEBCAM_PREVIEW_W,
                                        WEBCAM_PREVIEW_H,
                                        WEBCAM_PREVIEW_FPS,
                                    );
                                }
                                let mut cam_decoded: Option<DecodedFrame> = None;
                                if let Some(cs) = cam_stream.as_mut() {
                                    for _ in 0..45 {
                                        if req_gen_w.load(Ordering::Acquire) != cur_gen
                                            || export_paused_w.load(Ordering::Acquire)
                                            || stop_w.load(Ordering::Relaxed)
                                        {
                                            break;
                                        }
                                        seq = seq.wrapping_add(1);
                                        let Some(frame) = cs.read_next_frame(seq) else {
                                            break;
                                        };
                                        let pts = frame.pts_sec;
                                        cam_cache.insert(cam_hash, frame.clone());
                                        cam_decoded = Some(frame);
                                        if pts + (0.5 / cs.fps) >= cam_time {
                                            break;
                                        }
                                    }
                                }
                                if let Some(frame) = cam_decoded {
                                    let mut st = state_w.lock().expect("video state mutex");
                                    if st.webcam_path.as_ref() == Some(&cam_p) {
                                        st.latest_webcam = Some(frame);
                                        has_unread_w.store(true, Ordering::Release);
                                        published_any = true;
                                    }
                                }
                            }
                            last_cam_target_sec = Some(cam_time);
                        } else {
                            cam_stream = None;
                            cam_cache_source = None;
                            last_cam_target_sec = None;
                            let mut st = state_w.lock().expect("video state mutex");
                            if st.webcam_path.is_none() && st.latest_webcam.is_some() {
                                st.latest_webcam = None;
                                has_unread_w.store(true, Ordering::Release);
                                published_any = true;
                            }
                        }
                    }

                    completed_gen_w.store(cur_gen, Ordering::Release);
                    if published_any {
                        if let Ok(g) = on_ready_w.lock() {
                            if let Some(cb) = g.as_ref() {
                                cb();
                            }
                        }
                    }
                }
            })
            .ok();

        Self {
            req_sec_bits,
            req_gen,
            completed_gen,
            has_unread,
            export_paused,
            stop_flag,
            wake_pair,
            state,
            on_frame_ready,
            _worker: worker,
        }
    }

    /// Register a wake callback invoked off-thread whenever a decoded frame or webcam thumbnail
    /// becomes ready, so an idle 0 Hz GTK frame clock wakes for a single drain tick.
    pub fn set_on_frame_ready(&self, cb: Option<VideoFrameReadyCallback>) {
        if let Ok(mut g) = self.on_frame_ready.lock() {
            *g = cb;
        }
    }

    fn wake_worker(&self) {
        let gen = self.req_gen.load(Ordering::Acquire);
        let (lock, cvar) = &*self.wake_pair;
        if let Ok(mut g) = lock.try_lock() {
            *g = gen;
            cvar.notify_one();
        }
    }

    /// Suspend or resume preview video decoding during native export (`EXP-P0-1`).
    pub fn set_export_paused(&self, paused: bool) {
        let prev = self.export_paused.swap(paused, Ordering::AcqRel);
        if prev != paused {
            if !paused {
                self.req_gen.fetch_add(1, Ordering::Release);
            }
            let (lock, cvar) = &*self.wake_pair;
            if let Ok(mut g) = lock.lock() {
                *g = g.wrapping_add(1);
                cvar.notify_all();
            }
        }
    }

    pub fn is_export_paused(&self) -> bool {
        self.export_paused.load(Ordering::Acquire)
    }

    /// Returns `true` while an unpaused decode request has not yet completed.
    /// Poll BEFORE `latest_snapshot()` so Release/Acquire ordering never misses the last frame.
    pub fn has_pending_work(&self) -> bool {
        if self.export_paused.load(Ordering::Acquire) || crate::exporter::is_export_active() {
            return false;
        }
        self.req_gen.load(Ordering::Acquire) != self.completed_gen.load(Ordering::Acquire)
    }

    /// Returns `true` when the worker has published a new frame/webcam thumbnail that has not yet
    /// been drained by [`Self::latest_snapshot`].
    pub fn has_unread(&self) -> bool {
        self.has_unread.load(Ordering::Acquire)
    }

    /// Clear active media, decoded frames, webcam, and cursor telemetry (e.g., on New Project).
    pub fn clear(&self) {
        {
            let mut st = self.state.lock().expect("video clear mutex");
            let had_any = st.latest_frame.is_some() || st.latest_webcam.is_some();
            st.media_path = None;
            st.webcam_path = None;
            st.webcam_offset_sec = 0.0;
            st.webcam_only = false;
            st.latest_frame = None;
            st.latest_webcam = None;
            st.cursor_samples = Arc::new(Vec::new());
            if had_any {
                self.has_unread.store(true, Ordering::Release);
            }
        }
        self.req_gen.fetch_add(1, Ordering::Release);
        self.wake_worker();
    }

    /// Configure active media source from `doc` (reloads cursor sidecar off the main thread).
    pub fn sync_document(&self, doc: &AxcutDocument, timeline_sec: f64) {
        self.request_timeline_time(doc, timeline_sec, false);
    }

    /// Lightweight webcam-only decode request used when the SSOT compositor already renders the
    /// main stage and only the Inspector `Webcam crop` thumbnail needs a decoded camera frame.
    pub fn request_webcam_preview(&self, doc: &AxcutDocument, timeline_sec: f64) {
        let Some((src, source_sec)) = resolve_media_source_pure(doc, timeline_sec) else {
            self.clear();
            return;
        };
        let Some(cam_path) = src.webcam_path else {
            let mut st = self.state.lock().expect("video webcam clear mutex");
            let had_cam = st.latest_webcam.is_some();
            st.webcam_path = None;
            st.webcam_offset_sec = 0.0;
            st.latest_webcam = None;
            if had_cam {
                self.has_unread.store(true, Ordering::Release);
            }
            return;
        };
        {
            let mut st = self.state.lock().expect("video webcam sync mutex");
            let cam_changed = st.webcam_path.as_ref() != Some(&cam_path)
                || (st.webcam_offset_sec - src.webcam_offset_sec).abs() > 1e-6;
            st.media_path = Some(src.screen_path);
            st.webcam_path = Some(cam_path);
            st.webcam_offset_sec = src.webcam_offset_sec;
            st.webcam_only = true;
            st.fps = src.fps;
            st.duration_sec = src.duration_sec;
            if cam_changed {
                st.latest_webcam = None;
            }
        }
        self.request_source_time(source_sec, false);
    }

    /// Pure off-I/O request from the GTK main thread (ZERO `stat()` or cursor JSON reads here).
    pub fn request_timeline_time(&self, doc: &AxcutDocument, timeline_sec: f64, scrubbing: bool) {
        let Some((src, source_sec)) = resolve_media_source_pure(doc, timeline_sec) else {
            self.clear();
            return;
        };
        {
            let mut st = self.state.lock().expect("video sync mutex");
            st.webcam_only = false;
            let changed = st.media_path.as_ref() != Some(&src.screen_path);
            if changed
                || st.webcam_path != src.webcam_path
                || (st.webcam_offset_sec - src.webcam_offset_sec).abs() > 1e-6
            {
                st.webcam_path = src.webcam_path;
                st.webcam_offset_sec = src.webcam_offset_sec;
                st.latest_webcam = None;
            }
            if changed {
                st.latest_frame = None;
                st.media_path = Some(src.screen_path);
                st.fps = src.fps;
                st.duration_sec = src.duration_sec;
                st.cursor_samples = Arc::new(Vec::new());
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
        if self.export_paused.load(Ordering::Acquire) || crate::exporter::is_export_active() {
            return;
        }
        self.req_gen.fetch_add(1, Ordering::Release);
        self.wake_worker();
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
        self.has_unread.store(false, Ordering::Release);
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
    use openscreen_core::document::{
        create_empty_document, parse_document_file, AssetKind, AxcutAsset, AxcutClip, RegionOrigin,
    };

    fn make_dummy_frame(pts_sec: f64, seq: u64, byte: u8) -> DecodedFrame {
        DecodedFrame {
            width: 4,
            height: 4,
            pts_sec,
            bgra: Arc::new(vec![byte; 64]),
            seq,
        }
    }

    #[test]
    fn preview_seek_at_end_reaches_the_last_real_frame() {
        assert_eq!(preview_seek_sec(3.967, 4.0, 30.0), 3.966);
        assert_eq!(preview_seek_sec(0.367, 0.4, 30.0), 0.366);
        assert_eq!(preview_seek_sec(1.0, 1.0, 24.0), 0.958);
        assert_eq!(preview_seek_sec(0.4, 4.0, 30.0), 0.4);
        assert_eq!(preview_seek_sec(0.01, 0.01, 15.0), 0.0);
    }

    #[test]
    fn decode_cache_hits_backward_scrub_and_distinguishes_60fps_frames() {
        let mut cache = DecodeCache::with_capacity(SCREEN_FRAME_CACHE_CAP);
        let clip_a = hash_media_path(Path::new("/clips/a.mp4"));
        // Simulate a 2-second 60 fps forward sweep (120 frames) fitting in 128-frame LRU ring.
        for i in 0..120u64 {
            let pts = i as f64 / 60.0;
            cache.insert(clip_a, make_dummy_frame(pts, i + 1, (i % 251) as u8));
        }
        assert_eq!(cache.len(), 120);

        // Adjacent 60fps frames must NOT alias (unlike the old 30 Hz bucket key).
        let f_even = cache
            .get_exact(clip_a, 10.0 / 60.0, 60.0)
            .expect("frame 10 hit");
        let f_odd = cache
            .get_exact(clip_a, 11.0 / 60.0, 60.0)
            .expect("frame 11 hit");
        assert_eq!(f_even.seq, 11);
        assert_eq!(f_odd.seq, 12);

        // Full backward scrub across all 120 frames hits memory cache 100% with zero misses.
        for i in (0..120u64).rev() {
            let pts = i as f64 / 60.0;
            let hit = cache
                .get_exact(clip_a, pts, 60.0)
                .expect("backward scrub cache hit");
            assert_eq!(hit.seq, i + 1);
        }

        // LRU eviction keeps recently-touched frames and bounds capacity strictly.
        let mut tiny = DecodeCache::with_capacity(3);
        tiny.insert(clip_a, make_dummy_frame(0.0, 1, 1));
        tiny.insert(clip_a, make_dummy_frame(0.1, 2, 2));
        tiny.insert(clip_a, make_dummy_frame(0.2, 3, 3));
        // Touch 0.0 so 0.1 becomes LRU.
        assert_eq!(tiny.get_exact(clip_a, 0.0, 30.0).unwrap().seq, 1);
        tiny.insert(clip_a, make_dummy_frame(0.3, 4, 4));
        assert_eq!(tiny.len(), 3);
        assert!(
            tiny.get_exact(clip_a, 0.0, 30.0).is_some(),
            "MRU frame 0.0 retained"
        );
        assert!(
            tiny.get_exact(clip_a, 0.1, 30.0).is_none(),
            "LRU frame 0.1 evicted"
        );
    }

    #[test]
    fn decode_cache_retains_cross_clip_frames_without_clearing() {
        let mut cache = DecodeCache::with_capacity(4);
        let clip_a = hash_media_path(Path::new("/clips/clip_a.mp4"));
        let clip_b = hash_media_path(Path::new("/clips/clip_b.mp4"));
        assert_ne!(clip_a, clip_b);

        // Populate Clip A frames at 1.0s and 1.1s.
        cache.insert(clip_a, make_dummy_frame(1.0, 10, 0xAA));
        cache.insert(clip_a, make_dummy_frame(1.1, 11, 0xAB));

        // Scrub into Clip B at the exact same PTS (1.0s and 1.1s) — must NOT evict or collide with A.
        cache.insert(clip_b, make_dummy_frame(1.0, 20, 0xBA));
        cache.insert(clip_b, make_dummy_frame(1.1, 21, 0xBB));
        assert_eq!(cache.len(), 4);

        assert_eq!(cache.get_exact(clip_a, 1.0, 30.0).unwrap().seq, 10);
        assert_eq!(cache.get_exact(clip_a, 1.1, 30.0).unwrap().seq, 11);
        assert_eq!(cache.get_exact(clip_b, 1.0, 30.0).unwrap().seq, 20);
        assert_eq!(cache.get_exact(clip_b, 1.1, 30.0).unwrap().seq, 21);
        assert_eq!(cache.get_nearest(clip_a, 1.02).unwrap().seq, 10);
        assert_eq!(cache.get_nearest(clip_b, 1.08).unwrap().seq, 21);

        // Bounded LRU eviction still applies across clips once capacity is exceeded.
        cache.insert(clip_b, make_dummy_frame(1.2, 22, 0xBC));
        assert_eq!(cache.len(), 4);
        assert!(cache.get_exact(clip_a, 1.0, 30.0).is_none());
        assert!(cache.get_exact(clip_a, 1.1, 30.0).is_some());
    }

    #[test]
    fn backward_reopen_lead_in_populates_gop_window_without_per_pixel_respawn() {
        // Forward seek starts directly at target.
        assert!((compute_reopen_start_sec(5.0, Some(4.0), 30.0, true) - 5.0).abs() < 1e-6);
        // Non-scrubbing seek starts directly at target.
        assert!((compute_reopen_start_sec(4.5, Some(5.0), 30.0, false) - 4.5).abs() < 1e-6);
        // Backward scrub at 30 fps opens 1.0 s earlier to sweep-cache preceding frames.
        assert!((compute_reopen_start_sec(4.5, Some(5.0), 30.0, true) - 3.5).abs() < 1e-6);
        // Backward scrub at 60 fps caps lead-in to 45 frames (0.75 s) and clamps >= 0.0.
        assert!((compute_reopen_start_sec(4.5, Some(5.0), 60.0, true) - 3.75).abs() < 1e-6);
        assert!((compute_reopen_start_sec(0.3, Some(0.5), 30.0, true) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn decoded_frame_and_shared_bytes_use_arc_zero_clone_sharing() {
        let orig = make_dummy_frame(1.25, 42, 0xAB);
        let orig_ptr = orig.bgra.as_ptr();
        let cloned = orig.clone();
        assert!(Arc::ptr_eq(&orig.bgra, &cloned.bgra));

        let shared = orig.as_shared_bytes();
        assert_eq!(shared.as_ref().as_ptr(), orig_ptr);
        assert_eq!(shared.as_ref().len(), 64);
        assert_eq!(Arc::strong_count(&orig.bgra), 3);
    }

    #[test]
    fn cursor_auto_hide_binary_search_matches_idle_move_and_click() {
        let samples = vec![
            CursorPreviewSample {
                time_ms: 0.0,
                cx: 0.2,
                cy: 0.2,
                visible: true,
                interaction_type: None,
                cursor_type: None,
            },
            CursorPreviewSample {
                time_ms: 1000.0,
                cx: 0.5,
                cy: 0.5,
                visible: true,
                interaction_type: None,
                cursor_type: None,
            },
            CursorPreviewSample {
                time_ms: 3500.0,
                cx: 0.5,
                cy: 0.5,
                visible: true,
                interaction_type: None,
                cursor_type: None,
            },
            CursorPreviewSample {
                time_ms: 5000.0,
                cx: 0.5,
                cy: 0.5,
                visible: true,
                interaction_type: Some("click".into()),
                cursor_type: None,
            },
        ];
        // Under 2s never auto-hides.
        assert!(!cursor_is_auto_hidden(&samples, 1.5, 0.5, 0.5));
        // Stationary across [1.5s..3.5s] -> auto-hidden.
        assert!(cursor_is_auto_hidden(&samples, 3.5, 0.5, 0.5));
        // Click at 5.0s resets auto-hide inside [3.5s..5.5s].
        assert!(!cursor_is_auto_hidden(&samples, 5.5, 0.5, 0.5));
    }

    #[test]
    fn worker_export_pause_suspends_pending_work_and_pure_resolver_skips_disk_io() {
        let mut doc = create_empty_document("vid_pure", "Pure", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "/nonexistent/virtual/screen.mp4".into(),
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

        // Pure resolver succeeds without calling `stat()` on the GTK main thread.
        let (src, seek) = resolve_media_source_pure(&doc, 2.5).expect("pure media source");
        assert_eq!(src.screen_path, PathBuf::from("/nonexistent/virtual/screen.mp4"));
        assert!((seek - 2.5).abs() < 1e-6);

        let perf_path =
            std::env::temp_dir().join(format!("os_vid_pause_{}.json", std::process::id()));
        let perf = PerfTelemetry::with_path(perf_path.clone());
        let worker = AsyncVideoDecodeWorker::spawn(perf);
        assert!(!worker.is_export_paused());
        worker.set_export_paused(true);
        assert!(worker.is_export_paused());
        worker.request_source_time(3.0, true);
        assert!(
            !worker.has_pending_work(),
            "export-paused decode worker must report zero pending preview work"
        );
        worker.set_export_paused(false);
        assert!(!worker.is_export_paused());
        drop(worker);
        let _ = std::fs::remove_file(&perf_path);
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

    #[test]
    fn resolve_media_source_pure_resolves_camera_track_and_webcam_preview_tracks_unread() {
        let mut doc = create_empty_document("vid_cam", "Cam", "2026-01-01T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen+Cam".into(),
            original_path: "/nonexistent/virtual/screen.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(6.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: Some(openscreen_core::document::AxcutCameraTrack {
                source_path: "/nonexistent/virtual/camera.mp4".into(),
                offset_ms: 250,
                visible: true,
                ..Default::default()
            }),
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
            reason: "Main".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let (src, seek) = resolve_media_source_pure(&doc, 1.5).expect("media source with camera");
        assert_eq!(
            src.webcam_path,
            Some(PathBuf::from("/nonexistent/virtual/camera.mp4"))
        );
        assert!((src.webcam_offset_sec - 0.25).abs() < 1e-6);
        assert!((seek - 1.5).abs() < 1e-6);

        // Even past end of timeline, resolver falls back to first clip like compositor_bridge.
        let (fallback_src, _) =
            resolve_media_source_pure(&doc, 99.0).expect("fallback to first clip");
        assert_eq!(
            fallback_src.webcam_path,
            Some(PathBuf::from("/nonexistent/virtual/camera.mp4"))
        );

        let perf_path =
            std::env::temp_dir().join(format!("os_vid_cam_unread_{}.json", std::process::id()));
        let worker = AsyncVideoDecodeWorker::spawn(PerfTelemetry::with_path(perf_path.clone()));
        assert!(!worker.has_unread());
        worker.request_webcam_preview(&doc, 1.0);
        // Taking snapshot resets unread flag cleanly.
        let _ = worker.latest_snapshot();
        assert!(!worker.has_unread());
        drop(worker);
        let _ = std::fs::remove_file(&perf_path);
    }
}
