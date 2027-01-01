//! Linux native screen capture orchestrator (`openscreen-pipewire-helper` subprocess +
//! XDG Desktop Portal ScreenCast via pure-Rust `ashpd`), PipeWire/PulseAudio microphone
//! enumeration & live VU metering, `.cursor.json` sidecar writing, `auto_zoom` planning,
//! real `.openscreen` project persistence, and T-001 ("Add to current project") timeline append.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use ashpd::desktop::screencast::{CursorMode as PortalCursorMode, Screencast, SourceType};
use ashpd::desktop::PersistMode;
use ashpd::enumflags2::BitFlags;
use ashpd::WindowIdentifier;
use openscreen_app::auto_zoom::plan_auto_zooms_from_cursor_json;
use openscreen_app::settings_store::resolve_ffmpeg_executable;
use openscreen_core::document::{
    create_empty_document, AssetKind, AxcutAsset, AxcutAssetVideo, AxcutCameraTrack, AxcutDocument,
    RegionOrigin,
};
use openscreen_core::store::{next_unique_id, now_iso8601, ProjectStore};
use serde::{Deserialize, Serialize};

use crate::webcam::LiveCameraFrame;
use crate::webcam_format::{choose_webcam_format, webcam_formats, WebcamFormat};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorCaptureMode {
    Metadata,
    Embedded,
    Hidden,
}

impl CursorCaptureMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Metadata => "metadata",
            Self::Embedded => "embedded",
            Self::Hidden => "hidden",
        }
    }

    pub fn parse_mode(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "metadata" => Some(Self::Metadata),
            "embedded" => Some(Self::Embedded),
            "hidden" => Some(Self::Hidden),
            _ => None,
        }
    }

    pub fn to_portal(self) -> PortalCursorMode {
        match self {
            Self::Metadata => PortalCursorMode::Metadata,
            Self::Embedded => PortalCursorMode::Embedded,
            Self::Hidden => PortalCursorMode::Hidden,
        }
    }

    pub fn resolve(self, offered: &[Self]) -> Self {
        if offered.is_empty() {
            return Self::Embedded;
        }
        if self == Self::Embedded
            && !offered.contains(&Self::Embedded)
            && offered.contains(&Self::Metadata)
        {
            return Self::Metadata;
        }
        if self == Self::Metadata
            && !offered.contains(&Self::Metadata)
            && offered.contains(&Self::Embedded)
        {
            return Self::Embedded;
        }
        self
    }
}

/// Only sent on native X11. Wayland always obtains its source from the portal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum X11Source {
    Display {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    Window {
        window_id: u32,
    },
}

/// Exact JSON request schema accepted on `argv[1]` by `openscreen-pipewire-helper`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeLinuxRecordingRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<X11Source>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_mode: Option<String>,
    #[serde(default)]
    pub sample_interval_ms: Option<u64>,
    #[serde(default)]
    pub defer_start: bool,
    /// One-shot token from a discarded Hyprland take's `source-selected`, for Restart only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_token: Option<String>,
    /// Ask for a persistent ScreenCast grant so Restart can replay without stalling behind
    /// xdg-desktop-portal-hyprland's 25 s session close. Only set under Hyprland.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub persist_grant: bool,
    #[serde(default)]
    pub probe_only: bool,
    #[serde(default)]
    pub capture_aec_reference: bool,
    pub video: VideoCaptureConfig,
    pub audio: AudioCaptureConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoCaptureConfig {
    pub fps: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioCaptureConfig {
    pub system: SystemAudioConfig,
    pub microphone: MicCaptureConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemAudioConfig {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MicCaptureConfig {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gain: Option<f32>,
}

impl Default for NativeLinuxRecordingRequest {
    fn default() -> Self {
        Self {
            source: None,
            output_path: None,
            cursor_mode: Some(CursorCaptureMode::Metadata.as_str().to_string()),
            sample_interval_ms: Some(16),
            defer_start: false,
            restore_token: None,
            persist_grant: false,
            probe_only: false,
            capture_aec_reference: false,
            video: VideoCaptureConfig {
                fps: 60,
                bitrate: None,
            },
            audio: AudioCaptureConfig {
                system: SystemAudioConfig { enabled: false },
                microphone: MicCaptureConfig {
                    enabled: false,
                    device_name: None,
                    gain: Some(1.0),
                },
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelperCursorAsset {
    pub id: String,
    pub image_data_url: String,
    pub width: u32,
    pub height: u32,
    pub hotspot_x: i32,
    pub hotspot_y: i32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
pub enum PipeWireHelperEvent {
    #[serde(rename_all = "camelCase")]
    Ready {
        #[serde(default)]
        timestamp_ms: u64,
        pipewire_version: Option<String>,
        #[serde(default)]
        cursor_metadata_supported: bool,
        #[serde(default)]
        cursor_mode: String,
        #[serde(default)]
        backend: String,
    },
    #[serde(rename_all = "camelCase")]
    SourceSelected {
        #[serde(default)]
        timestamp_ms: u64,
        node_id: u32,
        source_kind: Option<String>,
        #[serde(default)]
        position_x: Option<i32>,
        #[serde(default)]
        position_y: Option<i32>,
        #[serde(default)]
        restore_token: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    StreamStarted {
        #[serde(default)]
        timestamp_ms: u64,
        node_id: u32,
        width: i32,
        height: i32,
        source_kind: Option<String>,
        #[serde(default)]
        position_x: Option<i32>,
        #[serde(default)]
        position_y: Option<i32>,
        #[serde(default)]
        restore_token: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    CursorSample {
        timestamp_ms: u64,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        visible: bool,
        #[serde(default)]
        asset_id: Option<String>,
        #[serde(default)]
        asset: Option<HelperCursorAsset>,
        #[serde(default)]
        interaction_type: Option<String>,
        #[serde(default, alias = "shape", alias = "cursorShape")]
        cursor_type: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    AudioSource {
        role: String,
        #[serde(default)]
        requested: Option<String>,
        #[serde(default)]
        node: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    EncoderSelection {
        #[serde(default)]
        timestamp_ms: u64,
        #[serde(default, alias = "video")]
        encoder: String,
        #[serde(default)]
        rejected: Vec<String>,
    },
    #[serde(rename_all = "camelCase")]
    CaptureStarted {
        timestamp_ms: u64,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        width: Option<i32>,
        #[serde(default)]
        height: Option<i32>,
        #[serde(default)]
        fps: Option<i32>,
    },
    #[serde(rename_all = "camelCase")]
    CaptureStopped {
        timestamp_ms: u64,
        #[serde(default, alias = "path")]
        output_path: Option<String>,
        #[serde(default)]
        duration_ms: Option<u64>,
        #[serde(default)]
        frames: Option<u64>,
        #[serde(default)]
        dropped: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    Warning {
        #[serde(default)]
        code: Option<String>,
        message: String,
    },
    #[serde(rename_all = "camelCase")]
    Error {
        #[serde(default)]
        code: Option<String>,
        message: String,
    },
    #[serde(other)]
    Other,
}

pub fn parse_helper_event_line(line: &str) -> Result<PipeWireHelperEvent> {
    serde_json::from_str::<PipeWireHelperEvent>(line.trim())
        .context("failed to parse pipewire-capture NDJSON event")
}

/// Locate the `openscreen-pipewire-helper` binary in env, exe dir, bundled `electron/native/bin/`, or `PATH`.
pub fn discover_pipewire_helper() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("OPENSCREEN_PIPEWIRE_HELPER") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().take(6) {
            for rel in [
                "openscreen-pipewire-helper",
                "electron/native/bin/linux-x64/openscreen-pipewire-helper",
                "electron/native/bin/linux-arm64/openscreen-pipewire-helper",
                "electron/native/pipewire-capture/build/openscreen-pipewire-helper",
            ] {
                let candidate = anc.join(rel);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    let bundled_candidates = [
        PathBuf::from("openscreen-pipewire-helper"),
        PathBuf::from("electron/native/bin/linux-x64/openscreen-pipewire-helper"),
        PathBuf::from("../../../electron/native/bin/linux-x64/openscreen-pipewire-helper"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../electron/native/bin/linux-x64/openscreen-pipewire-helper"),
    ];
    for p in bundled_candidates {
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("openscreen-pipewire-helper");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Accumulated cursor sample normalized for `<screenPath>.cursor.json` (version 2).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedCursorSample {
    pub time_ms: f64,
    pub cx: f64,
    pub cy: f64,
    pub visible: bool,
    pub interaction_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CursorSidecarV2 {
    version: u32,
    provider: &'static str,
    samples: Vec<NormalizedCursorSample>,
    assets: Vec<HelperCursorAsset>,
}

/// Finished recording result produced by stopping an active Linux capture session.
#[derive(Debug, Clone)]
pub struct FinishedRecording {
    pub screen_path: PathBuf,
    pub webcam_path: Option<PathBuf>,
    pub cursor_sidecar_path: Option<PathBuf>,
    pub duration_sec: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub source_label: String,
    pub auto_zoom: bool,
    pub aec_reference_only: bool,
    pub echo_cancellation_pre_enabled: bool,
}

#[derive(Debug, Default)]
struct CaptureSessionShared {
    source_selected: bool,
    negotiated_cursor_mode: Option<CursorCaptureMode>,
    restore_token: Option<String>,
    source_position: Option<(i32, i32)>,
    capture_started_ms: Option<u64>,
    stream_width: i32,
    stream_height: i32,
    stream_fps: i32,
    source_kind: Option<String>,
    stopped_duration_ms: Option<u64>,
    last_error: Option<String>,
    samples: Vec<NormalizedCursorSample>,
    assets: HashMap<String, HelperCursorAsset>,
    paused: bool,
    paused_at_ms: Option<u64>,
    total_paused_ms: u64,
    /// Finished pauses, as epoch milliseconds.
    pauses: Vec<(u64, u64)>,
}

/// Configuration for synchronized V4L2/FFmpeg webcam recording alongside PipeWire screen capture.
#[derive(Debug, Clone)]
pub struct WebcamCaptureConfig {
    pub device_path: PathBuf,
    pub output_path: PathBuf,
    pub quality: String,
    pub emit_preview_frames: bool,
}

/// Derive the sibling `-webcam.mp4` output path for a screen recording path.
pub fn derive_webcam_output_path(screen_path: &Path) -> PathBuf {
    let stem = screen_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("recording");
    let file_name = format!("{stem}-webcam.mp4");
    match screen_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(file_name),
        _ => PathBuf::from(file_name),
    }
}

fn webcam_max_height_for_quality(quality: &str) -> u32 {
    match quality.trim().to_ascii_lowercase().as_str() {
        "2160p" | "4k" => 2160,
        "1440p" => 1440,
        _ => 1080,
    }
}

fn preferred_webcam_ffmpeg_encoder() -> &'static str {
    static ENCODER: OnceLock<&'static str> = OnceLock::new();
    ENCODER.get_or_init(|| {
        let ffmpeg = resolve_ffmpeg_executable().unwrap_or_else(|| PathBuf::from("ffmpeg"));
        if let Ok(out) = Command::new(ffmpeg)
            .args(["-hide_banner", "-encoders"])
            .output()
        {
            let listing = String::from_utf8_lossy(&out.stdout);
            for cand in ["libx264", "libopenh264", "mpeg4"] {
                if listing.contains(cand) {
                    return cand;
                }
            }
        }
        "libx264"
    })
}

/// Build the FFmpeg argument vector for recording a Linux V4L2 webcam to `-webcam.mp4`,
/// optionally splitting a mirrored `320x180` RGBA preview stream onto stdout so the floating
/// camera bubble stays live from the same single V4L2 handle (avoiding `EBUSY`).
pub fn build_webcam_capture_args(
    device_path: &Path,
    format: Option<WebcamFormat>,
    output_path: &Path,
    quality: &str,
    encoder: &str,
    emit_preview_frames: bool,
) -> Vec<String> {
    let max_h = webcam_max_height_for_quality(quality);
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-y".to_string(),
        "-f".to_string(),
        "v4l2".to_string(),
    ];
    if let Some(format) = format {
        args.extend([
            "-input_format".to_string(),
            format.input_format.to_string(),
            "-video_size".to_string(),
            format!("{}x{}", format.width, format.height),
        ]);
    }
    let fps = format.map(|f| f.fps).filter(|fps| *fps > 0).unwrap_or(30);
    args.extend([
        "-framerate".to_string(),
        fps.to_string(),
        "-i".to_string(),
        device_path.to_string_lossy().into_owned(),
    ]);

    if emit_preview_frames {
        let fc = format!(
            "[0:v]split=2[rec][prev];\
             [rec]scale=-2:'min(ih,{max_h})',format=yuv420p[recout];\
             [prev]hflip,scale=320:180:force_original_aspect_ratio=increase,crop=320:180,format=rgba[prevout]"
        );
        args.extend([
            "-filter_complex".to_string(),
            fc,
            "-map".to_string(),
            "[recout]".to_string(),
        ]);
    } else {
        args.extend([
            "-vf".to_string(),
            format!("scale=-2:'min(ih,{max_h})',format=yuv420p"),
        ]);
    }

    args.extend(["-c:v".to_string(), encoder.to_string()]);
    // A key frame every half second: `cut_pauses_from_webcam` can only resume on one.
    args.extend(["-g".to_string(), (fps / 2).max(1).to_string()]);
    if encoder == "libx264" {
        args.extend([
            "-preset".to_string(),
            "ultrafast".to_string(),
            "-crf".to_string(),
            "22".to_string(),
        ]);
    }
    args.extend([
        "-pix_fmt".to_string(),
        "yuv420p".to_string(),
        "-movflags".to_string(),
        "+faststart".to_string(),
        "-an".to_string(),
        output_path.to_string_lossy().into_owned(),
    ]);

    if emit_preview_frames {
        args.extend([
            "-map".to_string(),
            "[prevout]".to_string(),
            "-f".to_string(),
            "rawvideo".to_string(),
            "-pix_fmt".to_string(),
            "rgba".to_string(),
            "pipe:1".to_string(),
        ]);
    }

    args
}

struct WebcamRecorderProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    output_path: PathBuf,
    latest_preview: Arc<Mutex<Option<LiveCameraFrame>>>,
    stop_preview: Arc<AtomicBool>,
    _preview_thread: Option<JoinHandle<()>>,
}

impl WebcamRecorderProcess {
    fn spawn(cfg: &WebcamCaptureConfig) -> Result<Self> {
        let ffmpeg = resolve_ffmpeg_executable().unwrap_or_else(|| PathBuf::from("ffmpeg"));
        let encoder = preferred_webcam_ffmpeg_encoder();
        let target_height = webcam_max_height_for_quality(&cfg.quality);
        let format = choose_webcam_format(
            &webcam_formats(&cfg.device_path),
            target_height * 16 / 9,
            target_height,
            30,
        );
        let args = build_webcam_capture_args(
            &cfg.device_path,
            format,
            &cfg.output_path,
            &cfg.quality,
            encoder,
            cfg.emit_preview_frames,
        );
        let mut child = Command::new(ffmpeg)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(if cfg.emit_preview_frames {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| {
                format!(
                    "failed to spawn webcam ffmpeg capture for {}",
                    cfg.device_path.display()
                )
            })?;
        let stdin = child.stdin.take();
        let latest_preview = Arc::new(Mutex::new(None));
        let stop_preview = Arc::new(AtomicBool::new(false));
        let preview_thread = child.stdout.take().map(|mut stdout| {
            let latest_ref = Arc::clone(&latest_preview);
            let stop_ref = Arc::clone(&stop_preview);
            std::thread::spawn(move || {
                const W: u32 = 320;
                const H: u32 = 180;
                let mut buf = vec![0u8; (W as usize) * (H as usize) * 4];
                let mut seq = 0u64;
                while !stop_ref.load(Ordering::Relaxed) {
                    if stdout.read_exact(&mut buf).is_err() {
                        break;
                    }
                    seq = seq.wrapping_add(1);
                    if let Ok(mut guard) = latest_ref.lock() {
                        *guard = Some(LiveCameraFrame {
                            width: W,
                            height: H,
                            rgba: buf.clone(),
                            seq,
                        });
                    }
                }
            })
        });
        Ok(Self {
            child,
            stdin,
            output_path: cfg.output_path.clone(),
            latest_preview,
            stop_preview,
            _preview_thread: preview_thread,
        })
    }

    fn latest_preview_frame(&self) -> Option<LiveCameraFrame> {
        self.latest_preview.lock().ok()?.clone()
    }

    fn stop_gracefully(&mut self) {
        self.stop_preview.store(true, Ordering::Relaxed);
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.write_all(b"q\n");
            let _ = stdin.flush();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
            }
        }
    }

    fn kill_and_cleanup(&mut self) {
        self.stop_preview.store(true, Ordering::Relaxed);
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.output_path);
    }
}

/// Active subprocess recording controller with non-blocking stdout/stderr drains,
/// pause/resume duration accounting, cursor sidecar collection, synchronized V4L2 webcam
/// capture, and bounded stop.
pub struct PipeWireCaptureProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    output_path: PathBuf,
    webcam_path: Option<PathBuf>,
    pending_webcam: Option<WebcamCaptureConfig>,
    webcam_recorder: Option<WebcamRecorderProcess>,
    started_at: Instant,
    paused_started_at: Option<Instant>,
    total_paused: Duration,
    shared: Arc<Mutex<CaptureSessionShared>>,
    event_rx: mpsc::Receiver<PipeWireHelperEvent>,
    aec_reference_only: bool,
    echo_cancellation_pre_enabled: bool,
    _stdout_thread: Option<JoinHandle<()>>,
    _stderr_thread: Option<JoinHandle<()>>,
}

impl PipeWireCaptureProcess {
    pub fn spawn(helper_path: &Path, request: &NativeLinuxRecordingRequest) -> Result<Self> {
        Self::spawn_with_webcam(helper_path, request, None)
    }

    pub fn spawn_with_webcam(
        helper_path: &Path,
        request: &NativeLinuxRecordingRequest,
        webcam: Option<WebcamCaptureConfig>,
    ) -> Result<Self> {
        let payload = serde_json::to_string(request)?;
        let mut cmd = Command::new(helper_path);
        cmd.arg(payload)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(parent) = helper_path.parent() {
            let existing_ld = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
            let helper_ffmpeg = parent.join("helper-ffmpeg");
            let mut ld_parts = vec![parent.display().to_string()];
            if helper_ffmpeg.is_dir() {
                ld_parts.push(helper_ffmpeg.display().to_string());
            }
            if !existing_ld.is_empty() {
                ld_parts.push(existing_ld);
            }
            cmd.env("LD_LIBRARY_PATH", ld_parts.join(":"));
        }
        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn {}", helper_path.display()))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let shared = Arc::new(Mutex::new(CaptureSessionShared {
            stream_fps: request.video.fps.max(1),
            ..Default::default()
        }));
        let (event_tx, event_rx) = mpsc::channel::<PipeWireHelperEvent>();

        let shared_out = Arc::clone(&shared);
        let stdout_thread = stdout.map(|out| {
            std::thread::spawn(move || {
                let reader = BufReader::new(out);
                for line in reader.lines().map_while(Result::ok) {
                    if let Ok(ev) = parse_helper_event_line(&line) {
                        {
                            let mut st = shared_out.lock().expect("capture shared mutex");
                            match &ev {
                                PipeWireHelperEvent::Ready { cursor_mode, .. } => {
                                    if let Some(parsed) = CursorCaptureMode::parse_mode(cursor_mode)
                                    {
                                        st.negotiated_cursor_mode = Some(parsed);
                                    }
                                }
                                PipeWireHelperEvent::SourceSelected {
                                    source_kind,
                                    restore_token,
                                    position_x,
                                    position_y,
                                    ..
                                } => {
                                    st.source_selected = true;
                                    if source_kind.is_some() {
                                        st.source_kind = source_kind.clone();
                                    }
                                    if restore_token.is_some() {
                                        st.restore_token = restore_token.clone();
                                    }
                                    if let (Some(px), Some(py)) = (position_x, position_y) {
                                        st.source_position = Some((*px, *py));
                                    }
                                }
                                PipeWireHelperEvent::StreamStarted {
                                    width,
                                    height,
                                    source_kind,
                                    position_x,
                                    position_y,
                                    ..
                                } => {
                                    st.stream_width = *width;
                                    st.stream_height = *height;
                                    if source_kind.is_some() {
                                        st.source_kind = source_kind.clone();
                                    }
                                    if let (Some(px), Some(py)) = (position_x, position_y) {
                                        st.source_position = Some((*px, *py));
                                    }
                                }
                                PipeWireHelperEvent::CaptureStarted {
                                    timestamp_ms,
                                    width,
                                    height,
                                    fps,
                                    ..
                                } => {
                                    st.capture_started_ms = Some(*timestamp_ms);
                                    if let Some(w) = width {
                                        st.stream_width = *w;
                                    }
                                    if let Some(h) = height {
                                        st.stream_height = *h;
                                    }
                                    if let Some(f) = fps {
                                        st.stream_fps = *f;
                                    }
                                }
                                PipeWireHelperEvent::CursorSample {
                                    timestamp_ms,
                                    x,
                                    y,
                                    width,
                                    height,
                                    visible,
                                    asset_id,
                                    asset,
                                    interaction_type,
                                    cursor_type,
                                } => {
                                    if let Some(a) = asset {
                                        st.assets.entry(a.id.clone()).or_insert_with(|| a.clone());
                                    }
                                    if !st.paused {
                                        let base = st.capture_started_ms.unwrap_or(*timestamp_ms);
                                        let rel_ms = timestamp_ms
                                            .saturating_sub(base)
                                            .saturating_sub(st.total_paused_ms);
                                        let w = (*width).max(1) as f64;
                                        let h = (*height).max(1) as f64;
                                        st.samples.push(NormalizedCursorSample {
                                            time_ms: rel_ms as f64,
                                            cx: (*x as f64 / w).clamp(0.0, 1.0),
                                            cy: (*y as f64 / h).clamp(0.0, 1.0),
                                            visible: *visible,
                                            interaction_type: interaction_type
                                                .clone()
                                                .unwrap_or_else(|| "move".to_string()),
                                            cursor_type: cursor_type.clone(),
                                            asset_id: asset_id.clone(),
                                        });
                                    }
                                }
                                PipeWireHelperEvent::CaptureStopped { duration_ms, .. } => {
                                    st.stopped_duration_ms = *duration_ms;
                                }
                                PipeWireHelperEvent::Error { message, .. } => {
                                    st.last_error = Some(message.clone());
                                }
                                _ => {}
                            }
                        }
                        let _ = event_tx.send(ev);
                    }
                }
            })
        });

        let shared_err = Arc::clone(&shared);
        let stderr_thread = stderr.map(|err| {
            std::thread::spawn(move || {
                let reader = BufReader::new(err);
                for line in reader.lines().map_while(Result::ok) {
                    if line.contains("ERROR") || line.contains("error") {
                        let mut st = shared_err.lock().expect("capture stderr mutex");
                        if st.last_error.is_none() {
                            st.last_error = Some(line);
                        }
                    }
                }
            })
        });

        let (webcam_path, pending_webcam, webcam_recorder) = match webcam {
            Some(cfg) if !request.defer_start => match WebcamRecorderProcess::spawn(&cfg) {
                Ok(proc) => (Some(cfg.output_path), None, Some(proc)),
                Err(err) => {
                    eprintln!("[capture] webcam capture unavailable: {err:#}");
                    (None, None, None)
                }
            },
            Some(cfg) => (Some(cfg.output_path.clone()), Some(cfg), None),
            None => (None, None, None),
        };

        Ok(Self {
            child,
            stdin,
            output_path: request.output_path.clone().unwrap_or_default(),
            webcam_path,
            pending_webcam,
            webcam_recorder,
            started_at: Instant::now(),
            paused_started_at: None,
            total_paused: Duration::ZERO,
            shared,
            event_rx,
            aec_reference_only: request.capture_aec_reference
                && request.audio.microphone.enabled
                && !request.audio.system.enabled,
            echo_cancellation_pre_enabled: request.capture_aec_reference
                && request.audio.microphone.enabled,
            _stdout_thread: stdout_thread,
            _stderr_thread: stderr_thread,
        })
    }

    pub fn set_echo_cancellation_pre_enabled(&mut self, enabled: bool) {
        self.echo_cancellation_pre_enabled = enabled;
    }

    pub fn poll_events(&self) -> Vec<PipeWireHelperEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.event_rx.try_recv() {
            out.push(ev);
        }
        out
    }

    pub fn send_command(&mut self, cmd: &str) -> Result<()> {
        let Some(stdin) = self.stdin.as_mut() else {
            bail!("pipewire-capture stdin already closed");
        };
        writeln!(stdin, "{cmd}")?;
        stdin.flush()?;
        Ok(())
    }

    pub fn start_deferred_recording(&mut self) -> Result<()> {
        self.started_at = Instant::now();
        if let Some(cfg) = self.pending_webcam.take() {
            match WebcamRecorderProcess::spawn(&cfg) {
                Ok(proc) => {
                    self.webcam_path = Some(cfg.output_path);
                    self.webcam_recorder = Some(proc);
                }
                Err(err) => {
                    eprintln!("[capture] deferred webcam capture unavailable: {err:#}");
                    self.webcam_path = None;
                }
            }
        }
        self.send_command("record")
    }

    pub fn has_webcam_preview(&self) -> bool {
        self.webcam_recorder.is_some()
    }

    pub fn latest_webcam_preview_frame(&self) -> Option<LiveCameraFrame> {
        self.webcam_recorder
            .as_ref()
            .and_then(WebcamRecorderProcess::latest_preview_frame)
    }

    pub fn pause(&mut self) -> Result<()> {
        if self.paused_started_at.is_none() {
            self.paused_started_at = Some(Instant::now());
            let mut st = self.shared.lock().expect("pause mutex");
            st.paused = true;
            st.paused_at_ms = Some(now_epoch_ms());
        }
        self.send_command("pause")
    }

    pub fn resume(&mut self) -> Result<()> {
        if let Some(p) = self.paused_started_at.take() {
            self.total_paused += p.elapsed();
            let mut st = self.shared.lock().expect("resume mutex");
            if let Some(at) = st.paused_at_ms.take() {
                let now = now_epoch_ms();
                st.total_paused_ms = st.total_paused_ms.saturating_add(now.saturating_sub(at));
                st.pauses.push((at, now));
            }
            st.paused = false;
        }
        self.send_command("resume")
    }

    pub fn output_path(&self) -> &Path {
        &self.output_path
    }

    pub fn is_paused(&self) -> bool {
        self.paused_started_at.is_some()
    }

    /// Every pause of this take, in seconds since the capture started. The last one has no end
    /// if the take was stopped while paused.
    fn pauses_in_capture_seconds(&self) -> Vec<(f64, f64)> {
        let st = self.shared.lock().expect("pauses mutex");
        let Some(start) = st.capture_started_ms else {
            return Vec::new();
        };
        let seconds = |ms: u64| ms.saturating_sub(start) as f64 / 1000.0;
        let mut pauses: Vec<_> =
            st.pauses.iter().map(|&(from, to)| (seconds(from), seconds(to))).collect();
        if let Some(from) = st.paused_at_ms {
            pauses.push((seconds(from), f64::INFINITY));
        }
        pauses
    }

    /// Elapsed active recording duration excluding all paused intervals.
    pub fn active_elapsed(&self) -> Duration {
        let raw = self.started_at.elapsed();
        let active_pause = self
            .paused_started_at
            .map(|p| p.elapsed())
            .unwrap_or(Duration::ZERO);
        raw.saturating_sub(self.total_paused)
            .saturating_sub(active_pause)
    }

    pub fn is_capture_started(&self) -> bool {
        self.shared
            .lock()
            .expect("capture started mutex")
            .capture_started_ms
            .is_some()
    }

    pub fn is_source_selected(&self) -> bool {
        self.shared
            .lock()
            .expect("source selected mutex")
            .source_selected
    }

    pub fn restore_token(&self) -> Option<String> {
        self.shared
            .lock()
            .expect("restore token mutex")
            .restore_token
            .clone()
    }

    pub fn negotiated_cursor_mode(&self) -> Option<CursorCaptureMode> {
        self.shared
            .lock()
            .expect("negotiated cursor mode mutex")
            .negotiated_cursor_mode
    }

    /// Reported target capture screen position & size `(x, y, width, height)` when provided by
    /// `openscreen-pipewire-helper` (`SourceSelected` / `StreamStarted`, PR #1632).
    pub fn source_monitor_rect(&self) -> Option<(i32, i32, i32, i32)> {
        let st = self.shared.lock().expect("source rect mutex");
        let (x, y) = st.source_position?;
        Some((x, y, st.stream_width.max(0), st.stream_height.max(0)))
    }

    pub fn last_error(&self) -> Option<String> {
        self.shared.lock().expect("err mutex").last_error.clone()
    }

    /// Non-blocking check for whether the helper subprocess has already terminated.
    pub fn has_exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    pub fn cancel_and_cleanup(&mut self) {
        self.pending_webcam = None;
        if let Some(mut cam_rec) = self.webcam_recorder.take() {
            cam_rec.kill_and_cleanup();
        }
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        delete_take(&self.output_path, self.webcam_path.as_deref());
    }

    pub fn stop(&mut self) -> Result<()> {
        self.pending_webcam = None;
        if let Some(mut cam_rec) = self.webcam_recorder.take() {
            cam_rec.stop_gracefully();
        }
        let _ = self.send_command("stop");
        self.stdin.take();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
            }
        }
        Ok(())
    }

    /// Stop recording, flush the MP4 trailer, write `<screenPath>.cursor.json` v2 sidecar,
    /// and probe real media metadata.
    pub fn stop_and_finalize(&mut self, auto_zoom: bool) -> Result<FinishedRecording> {
        self.stop()?;
        if !self.output_path.metadata().is_ok_and(|m| m.len() > 0) {
            bail!(
                "{}",
                self.last_error()
                    .unwrap_or_else(|| "No recording was written".into())
            );
        }
        let (samples, assets, negotiated_cursor_mode, width, height, fps, source_kind, stopped_dur_ms) =
            {
                let st = self.shared.lock().expect("finalize mutex");
                (
                    st.samples.clone(),
                    st.assets.values().cloned().collect::<Vec<_>>(),
                    st.negotiated_cursor_mode,
                    st.stream_width,
                    st.stream_height,
                    st.stream_fps,
                    st.source_kind.clone(),
                    st.stopped_duration_ms,
                )
            };

        // When the portal painted the cursor into the pixels (`embedded`) yet the helper
        // still collected positions (Hyprland IPC), keep them in `<video>.pointer.json`
        // rather than `.cursor.json`: auto-zoom and click sounds consume them, while the
        // compositor sees `painted_in = true` and draws no second cursor over the first.
        let cursor_sidecar_path = if !samples.is_empty() && !self.output_path.as_os_str().is_empty()
        {
            let painted_in = negotiated_cursor_mode == Some(CursorCaptureMode::Embedded);
            let path = if painted_in {
                pointer_sidecar_path_for(&self.output_path)
            } else {
                cursor_sidecar_path_for(&self.output_path)
            };
            let sidecar = CursorSidecarV2 {
                version: 2,
                provider: "pipewire",
                samples,
                assets: if painted_in { Vec::new() } else { assets },
            };
            if let Ok(json) = serde_json::to_string_pretty(&sidecar) {
                let _ = std::fs::write(&path, json);
                Some(path)
            } else {
                None
            }
        } else {
            None
        };

        let probed = probe_video_metadata(&self.output_path);
        let duration_sec = probed
            .as_ref()
            .map(|m| m.duration_sec)
            .filter(|d| *d > 0.05)
            .or_else(|| stopped_dur_ms.map(|ms| ms as f64 / 1000.0))
            .unwrap_or_else(|| self.active_elapsed().as_secs_f64().max(0.5));
        let final_w = probed
            .as_ref()
            .map(|m| m.width)
            .filter(|&w| w > 0)
            .unwrap_or_else(|| width.max(1280) as u32);
        let final_h = probed
            .as_ref()
            .map(|m| m.height)
            .filter(|&h| h > 0)
            .unwrap_or_else(|| height.max(720) as u32);
        let final_fps = probed
            .as_ref()
            .map(|m| m.fps)
            .filter(|f| *f > 1.0)
            .unwrap_or_else(|| fps.max(30) as f64);

        let finalized_webcam_path = self
            .webcam_path
            .clone()
            .filter(|p| p.metadata().is_ok_and(|m| m.len() > 0));
        if let Some(webcam) = finalized_webcam_path.as_deref() {
            let pauses = self.pauses_in_capture_seconds();
            if !pauses.is_empty() {
                if let Err(err) = cut_pauses_from_webcam(webcam, &pauses) {
                    eprintln!("[capture] webcam keeps its paused parts: {err:#}");
                }
            }
        }

        Ok(FinishedRecording {
            screen_path: self.output_path.clone(),
            webcam_path: finalized_webcam_path,
            cursor_sidecar_path,
            duration_sec,
            width: final_w,
            height: final_h,
            fps: final_fps,
            source_label: source_kind.unwrap_or_else(|| "Screen".to_string()),
            auto_zoom,
            aec_reference_only: self.aec_reference_only,
            echo_cancellation_pre_enabled: self.echo_cancellation_pre_enabled,
        })
    }
}

impl Drop for PipeWireCaptureProcess {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// Removes a take's video and every file recorded next to it (cursor, markers, keystrokes, sounds, webcam).
pub fn delete_take(screen_path: &Path, webcam_path: Option<&Path>) {
    if !screen_path.as_os_str().is_empty() {
        let _ = std::fs::remove_file(screen_path);
        let _ = std::fs::remove_file(cursor_sidecar_path_for(screen_path));
        let _ = std::fs::remove_file(pointer_sidecar_path_for(screen_path));
        let _ = std::fs::remove_file(openscreen_core::markers::markers_sidecar_path(screen_path));
        let _ = std::fs::remove_file(openscreen_core::keystrokes::keystrokes_sidecar_path(
            screen_path,
        ));
        for sound in openscreen_app::take_sounds::files(screen_path) {
            let _ = std::fs::remove_file(sound);
        }
    }
    if let Some(cam) = webcam_path {
        let _ = std::fs::remove_file(cam);
    }
}

pub fn cursor_sidecar_path_for(screen_path: &Path) -> PathBuf {
    let mut os = screen_path.as_os_str().to_os_string();
    os.push(".cursor.json");
    PathBuf::from(os)
}

/// Painted-in pointer telemetry sidecar (`<video>.pointer.json`, Hyprland embedded-cursor takes).
pub fn pointer_sidecar_path_for(screen_path: &Path) -> PathBuf {
    let mut os = screen_path.as_os_str().to_os_string();
    os.push(".pointer.json");
    PathBuf::from(os)
}

/// Returns `true` when a helper `Error` event represents user cancellation of the
/// XDG `ScreenCast` portal dialog rather than an unexpected capture failure.
pub fn is_portal_cancelled_error(code: Option<&str>, message: &str) -> bool {
    if matches!(
        code,
        Some("portal-cancelled" | "cancelled" | "user-cancelled")
    ) {
        return true;
    }
    message.to_ascii_lowercase().contains("cancel")
}

/// Resolve the recordings output folder from an optional persisted/override directory,
/// falling back to `default_recordings_dir(config_dir)`.
pub fn resolve_effective_recordings_dir(config_dir: &Path, override_dir: Option<&str>) -> PathBuf {
    if let Some(custom) = override_dir.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(custom);
    }
    openscreen_app::recordings_store::default_recordings_dir(config_dir)
}

#[derive(Debug, Clone, Copy)]
pub struct ProbedVideoMeta {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_sec: f64,
}

/// A part of the webcam file to keep: where it starts and ends there, and how long it lasts in
/// the cut file. `None` runs to the end of the file.
#[derive(Debug, Clone, Copy, PartialEq)]
struct WebcamPart {
    from: f64,
    to: Option<f64>,
    lasts: Option<f64>,
}

/// The parts of the webcam file around `pauses`. Copied video can only start on a key frame, so
/// after a pause the last image before it holds until the next one, and the timing stays exact.
fn webcam_parts_around(pauses: &[(f64, f64)], key_frames: &[f64]) -> Vec<WebcamPart> {
    let mut parts: Vec<WebcamPart> = Vec::new();
    let mut from = Some(0.0);
    let mut part_starts_at = 0.0;
    let mut removed = 0.0;
    for (i, &(pause, resume)) in pauses.iter().enumerate() {
        if let Some(from) = from {
            // The first image is always kept, or the cut file would start late.
            let to = if i == 0 { pause.max(0.001) } else { pause };
            parts.push(WebcamPart { from, to: Some(to), lasts: None });
        }
        removed += resume - pause;
        let next_pause = pauses.get(i + 1).map_or(f64::INFINITY, |p| p.0);
        from = key_frames.iter().copied().find(|&k| k >= resume && k < next_pause);
        if let (Some(from), Some(last)) = (from, parts.last_mut()) {
            let starts_at = from - removed;
            last.lasts = Some(starts_at - part_starts_at);
            part_starts_at = starts_at;
        }
    }
    if let Some(from) = from {
        parts.push(WebcamPart { from, to: None, lasts: None });
    }
    parts
}

/// Removes `pauses` from the webcam file. The webcam recorder runs through them while the screen
/// capture skips them, which would leave the camera behind the screen from the first pause on.
/// The video is copied, not re-encoded, and the file is left as it was if anything fails.
fn cut_pauses_from_webcam(webcam: &Path, pauses: &[(f64, f64)]) -> Result<()> {
    let listing = Command::new(ffprobe_executable())
        .args(["-v", "error", "-select_streams", "v:0"])
        .args(["-show_entries", "packet=pts_time,flags", "-of", "csv=p=0"])
        .arg(webcam)
        .output()
        .context("failed to run ffprobe")?;
    let listing = String::from_utf8_lossy(&listing.stdout);
    let mut key_frames: Vec<f64> = listing
        .lines()
        .filter_map(|line| line.split_once(','))
        .filter(|(_, flags)| flags.starts_with('K'))
        .filter_map(|(time, _)| time.parse().ok())
        .collect();
    if key_frames.is_empty() {
        bail!("no key frames in {}", webcam.display());
    }
    key_frames.sort_by(f64::total_cmp);

    // FFmpeg looks for a relative `file` in the folder of the list, not in the current one.
    let source = std::path::absolute(webcam)?.to_string_lossy().replace('\'', r"'\''");
    let mut list = String::from("ffconcat version 1.0\n");
    for part in webcam_parts_around(pauses, &key_frames) {
        list.push_str(&format!("file '{source}'\ninpoint {:.6}\n", part.from));
        if let Some(to) = part.to {
            list.push_str(&format!("outpoint {to:.6}\n"));
        }
        if let Some(lasts) = part.lasts {
            list.push_str(&format!("duration {lasts:.6}\n"));
        }
    }
    let list_path = webcam.with_extension("parts.txt");
    let cut_path = webcam.with_extension("cut.part");
    let cut = (|| {
        std::fs::write(&list_path, list)?;
        let ffmpeg = resolve_ffmpeg_executable().unwrap_or_else(|| PathBuf::from("ffmpeg"));
        let out = Command::new(ffmpeg)
            .args(["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i"])
            .arg(&list_path)
            .args(["-c", "copy", "-movflags", "+faststart", "-f", "mp4"])
            .arg(&cut_path)
            .stdin(Stdio::null())
            .output()
            .context("failed to run ffmpeg")?;
        if !out.status.success() {
            bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
        }
        std::fs::rename(&cut_path, webcam)?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&list_path);
    let _ = std::fs::remove_file(&cut_path);
    cut
}

fn ffprobe_executable() -> PathBuf {
    resolve_ffmpeg_executable()
        .and_then(|p| p.parent().map(|d| d.join("ffprobe")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("ffprobe"))
}

/// Probe real MP4/MKV/WebM dimensions, FPS, and duration via `ffprobe`.
pub fn probe_video_metadata(path: &Path) -> Option<ProbedVideoMeta> {
    if !path.is_file() {
        return None;
    }
    let out = Command::new(ffprobe_executable())
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,avg_frame_rate:format=duration",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let stream = val.get("streams")?.as_array()?.first()?;
    let width = stream.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let height = stream.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let fps = stream
        .get("avg_frame_rate")
        .and_then(|v| v.as_str())
        .and_then(|frac| {
            let (n, d) = frac.split_once('/')?;
            let nf: f64 = n.parse().ok()?;
            let df: f64 = d.parse().ok()?;
            (df > 0.0).then_some(nf / df)
        })
        .unwrap_or(30.0);
    let duration_sec = val
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|d| d.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    Some(ProbedVideoMeta {
        width,
        height,
        fps,
        duration_sec,
    })
}

impl FinishedRecording {
    pub fn from_import(path: PathBuf, meta: Option<ProbedVideoMeta>) -> Self {
        Self {
            screen_path: path,
            webcam_path: None,
            cursor_sidecar_path: None,
            duration_sec: meta.map(|m| m.duration_sec).unwrap_or(5.0).max(0.5),
            width: meta.map(|m| m.width).unwrap_or(1920),
            height: meta.map(|m| m.height).unwrap_or(1080),
            fps: meta.map(|m| m.fps).unwrap_or(30.0),
            source_label: "Imported".to_string(),
            auto_zoom: false,
            aec_reference_only: false,
            echo_cancellation_pre_enabled: false,
        }
    }
}

/// **T-001**: Append a finished recording (asset + clip + optional camera track + auto-zooms)
/// onto the end of an existing `AxcutDocument`'s timeline without clobbering existing clips.
pub fn append_recording_to_document(doc: &mut AxcutDocument, rec: &FinishedRecording) -> String {
    let asset_id = next_unique_id("asset");
    let dur = if rec.duration_sec.is_finite() {
        rec.duration_sec.max(0.5)
    } else {
        0.5
    };
    let label = rec
        .screen_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("recording.mp4")
        .to_string();
    let size_bytes = std::fs::metadata(&rec.screen_path).ok().map(|m| m.len());

    let camera_track = rec.webcam_path.as_ref().map(|cam_path| {
        let cam_meta = probe_video_metadata(cam_path);
        AxcutCameraTrack {
            source_path: cam_path.display().to_string(),
            start_ms: 0.0,
            offset_ms: 0,
            visible: true,
            width: Some(cam_meta.map(|m| m.width).filter(|&w| w > 0).unwrap_or(1280)),
            height: Some(cam_meta.map(|m| m.height).filter(|&h| h > 0).unwrap_or(720)),
            ..Default::default()
        }
    });

    doc.assets.push(AxcutAsset {
        id: asset_id.clone(),
        kind: AssetKind::Video,
        label,
        original_path: rec.screen_path.display().to_string(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(dur),
        size_bytes,
        video: Some(AxcutAssetVideo {
            codec: "h264".to_string(),
            width: rec.width,
            height: rec.height,
            fps: rec.fps,
        }),
        // The media planner needs to distinguish an actual soundtrack from
        // silent footage, including after a save/reopen.
        audio: openscreen_app::media_probe::probe_media_metadata(&rec.screen_path)
            .and_then(|meta| meta.audio),
        transcription_failure: None,
        camera_track,
    });

    let clip_id = openscreen_core::timeline::append_video_asset(doc, &asset_id)
        .expect("the recording was just added as a video asset");
    let clip = doc.timeline.clips.last_mut().expect("recording clip");
    clip.origin = RegionOrigin::System;
    clip.reason = format!("Recording ({})", rec.source_label);
    if rec.aec_reference_only {
        let mut sound = clip.sound.clone().unwrap_or_default();
        sound.apart = true;
        sound.others.muted = true;
        clip.sound = sound.stored();
    }
    let start_sec = clip.timeline_start_sec;

    if rec.auto_zoom {
        if let Some(cursor_path) = &rec.cursor_sidecar_path {
            let zooms = plan_auto_zooms_from_cursor_json(
                cursor_path,
                dur * 1000.0,
                &clip_id,
                start_sec,
                0.0,
            );
            for zoom in zooms {
                if !doc
                    .zoom_ranges
                    .iter()
                    .any(|z| z.start_ms < zoom.end_ms && z.end_ms > zoom.start_ms)
                {
                    doc.zoom_ranges.push(zoom);
                }
            }
        }
    }

    // Auto-import mid-recording markers (`<video>.markers.json`, PR #1575) onto the document.
    openscreen_core::markers::import_markers_sidecar_into_document(
        doc,
        &asset_id,
        &rec.screen_path,
    );
    // If opt-in sanitized keystrokes were captured (`<video>.keys.json`, PR #1633) and the
    // document hasn't explicitly configured `showKeystrokes`, default it ON (toggleable off
    // non-destructively in the Inspector).
    let has_explicit_show = doc
        .legacy_editor
        .as_ref()
        .and_then(|v| v.get("showKeystrokes"))
        .is_some();
    if !has_explicit_show
        && openscreen_core::keystrokes::read_keystrokes_sidecar(&rec.screen_path).is_some()
    {
        let mut ks = openscreen_core::keystrokes::read_keystroke_settings(doc);
        ks.show_keystrokes = true;
        openscreen_core::keystrokes::write_keystroke_settings(doc, &ks);
    }

    doc.project.updated_at = now_iso8601();
    clip_id
}

/// Create and persist a real `.openscreen` project from a finished recording via `ProjectStore`.
pub fn create_and_save_project_from_recording(
    store: &ProjectStore,
    rec: &FinishedRecording,
) -> Result<(AxcutDocument, PathBuf)> {
    let ts = now_iso8601();
    let id = next_unique_id("proj");
    let title = format!("Recording {}", ts[..19.min(ts.len())].replace('T', " "));
    let mut doc = create_empty_document(&id, &title, &ts);
    append_recording_to_document(&mut doc, rec);
    if rec.echo_cancellation_pre_enabled {
        let mut legacy = doc
            .legacy_editor
            .take()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        legacy.insert("echoCancellation".into(), serde_json::json!(true));
        doc.legacy_editor = Some(serde_json::Value::Object(legacy));
    }
    let saved = store.save_project(doc)?;
    let path = store.file_for(&saved.project.id);
    Ok((saved, path))
}

/// Real OS microphone device enumerated via PipeWire/PulseAudio (`LC_ALL=C pactl`).
/// Never returns synthetic/fake device names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioInputDevice {
    pub node_name: String,
    pub display_name: String,
    pub is_default: bool,
    pub muted: bool,
}

impl AudioInputDevice {
    /// Human-readable dropdown label annotating OS default and muted state.
    pub fn ui_label(&self, is_fr: bool) -> String {
        let mut label = self.display_name.clone();
        if self.is_default {
            let tag = if is_fr { "Par défaut" } else { "Default" };
            label.push_str(&format!(" ({tag})"));
        }
        if self.muted {
            let tag = if is_fr { "Muet" } else { "Muted" };
            label.push_str(&format!(" · {tag}"));
        }
        label
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PortAvailability {
    Available,
    NotAvailable,
    Unknown,
}

fn parse_port_availability(port_rest: &str) -> PortAvailability {
    let Some(open) = port_rest.rfind('(') else {
        return PortAvailability::Unknown;
    };
    let Some(close) = port_rest.rfind(')') else {
        return PortAvailability::Unknown;
    };
    if close <= open {
        return PortAvailability::Unknown;
    }
    let meta = &port_rest[open + 1..close];
    for part in meta.split(',') {
        let tok = part.trim();
        if tok.eq_ignore_ascii_case("not available") {
            return PortAvailability::NotAvailable;
        }
        if tok.eq_ignore_ascii_case("availability unknown") {
            return PortAvailability::Unknown;
        }
        if tok.eq_ignore_ascii_case("available") {
            return PortAvailability::Available;
        }
    }
    PortAvailability::Unknown
}

/// Parse `LC_ALL=C pactl list sources` output into clean usable microphones:
/// - Skips `.monitor` loopback sources and `Monitor of Sink` entries.
/// - Skips unplugged jacks whose active port (or all listed ports) is `not available`,
///   while keeping `available`, `availability unknown`, and virtual/filter sources without ports.
/// - Marks `is_default` against `default_source` (`pactl get-default-source`) and sorts it first.
/// - Captures OS `Mute: yes` state so the UI can warn / offer unmute instead of a silent meter.
pub fn parse_pactl_sources(text: &str, default_source: Option<&str>) -> Vec<AudioInputDevice> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Top,
        Properties(usize),
        Ports(usize),
        Other(usize),
    }

    let default_trimmed = default_source.map(str::trim).filter(|s| !s.is_empty());
    let mut devices = Vec::new();
    let mut cur_name: Option<String> = None;
    let mut cur_desc: Option<String> = None;
    let mut cur_muted = false;
    let mut cur_is_monitor = false;
    let mut cur_ports: Vec<(String, PortAvailability)> = Vec::new();
    let mut cur_active_port: Option<String> = None;
    let mut section = Section::Top;

    let flush = |name: &mut Option<String>,
                 desc: &mut Option<String>,
                 muted: &mut bool,
                 is_monitor: &mut bool,
                 ports: &mut Vec<(String, PortAvailability)>,
                 active_port: &mut Option<String>,
                 out_vec: &mut Vec<AudioInputDevice>| {
        let taken_name = name.take();
        let taken_desc = desc.take();
        let taken_muted = std::mem::take(muted);
        let taken_monitor = std::mem::take(is_monitor);
        let taken_ports = std::mem::take(ports);
        let taken_active = active_port.take();

        let Some(n) = taken_name else {
            return;
        };
        if n.is_empty() || n.ends_with(".monitor") || taken_monitor {
            return;
        }
        let port_unavailable = if let Some(ap) = taken_active.as_deref() {
            taken_ports
                .iter()
                .find(|(id, _)| id == ap)
                .is_some_and(|(_, avail)| *avail == PortAvailability::NotAvailable)
        } else {
            !taken_ports.is_empty()
                && taken_ports
                    .iter()
                    .all(|(_, avail)| *avail == PortAvailability::NotAvailable)
        };
        if port_unavailable {
            return;
        }
        let display_name = taken_desc
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| n.clone());
        let is_default = default_trimmed.is_some_and(|def| def == n);
        out_vec.push(AudioInputDevice {
            node_name: n,
            display_name,
            is_default,
            muted: taken_muted,
        });
    };

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = line
            .bytes()
            .take_while(|&b| b == b'\t' || b == b' ')
            .count();

        if indent == 0 && trimmed.starts_with("Source #") {
            flush(
                &mut cur_name,
                &mut cur_desc,
                &mut cur_muted,
                &mut cur_is_monitor,
                &mut cur_ports,
                &mut cur_active_port,
                &mut devices,
            );
            section = Section::Top;
            continue;
        }

        // Exit nested sections (`Properties:`, `Ports:`, `Formats:`) as soon as indent returns.
        match section {
            Section::Properties(base) | Section::Ports(base) | Section::Other(base)
                if indent <= base =>
            {
                section = Section::Top;
            }
            _ => {}
        }

        match section {
            Section::Top => {
                if trimmed == "Properties:" {
                    section = Section::Properties(indent);
                } else if trimmed == "Ports:" {
                    section = Section::Ports(indent);
                } else if trimmed == "Formats:" {
                    section = Section::Other(indent);
                } else if let Some(rest) = trimmed.strip_prefix("Name:") {
                    cur_name = Some(rest.trim().to_string());
                } else if let Some(rest) = trimmed.strip_prefix("Description:") {
                    cur_desc = Some(rest.trim().to_string());
                } else if let Some(rest) = trimmed.strip_prefix("Mute:") {
                    cur_muted = rest.trim().eq_ignore_ascii_case("yes");
                } else if let Some(rest) = trimmed.strip_prefix("Monitor of Sink:") {
                    let v = rest.trim();
                    if !v.is_empty() && !v.eq_ignore_ascii_case("n/a") {
                        cur_is_monitor = true;
                    }
                } else if let Some(rest) = trimmed.strip_prefix("Active Port:") {
                    let v = rest.trim();
                    if !v.is_empty() && !v.eq_ignore_ascii_case("none") {
                        cur_active_port = Some(v.to_string());
                    }
                }
            }
            Section::Ports(_) => {
                if let Some((port_id, rest)) = trimmed.split_once(':') {
                    let id = port_id.trim();
                    if !id.is_empty() {
                        cur_ports.push((id.to_string(), parse_port_availability(rest)));
                    }
                }
            }
            Section::Properties(_) | Section::Other(_) => {}
        }
    }

    flush(
        &mut cur_name,
        &mut cur_desc,
        &mut cur_muted,
        &mut cur_is_monitor,
        &mut cur_ports,
        &mut cur_active_port,
        &mut devices,
    );

    // Place OS default microphone first while preserving pactl order for remaining inputs.
    devices.sort_by_key(|a| std::cmp::Reverse(a.is_default));
    devices
}

/// Enumerate real usable Linux audio input (microphone) devices via `LC_ALL=C pactl`.
/// Excludes `.monitor` loopback sinks and unplugged (`not available`) jacks, and sorts the
/// OS default source first. Returns an empty `Vec` if no microphones exist.
pub fn enumerate_linux_microphones() -> Vec<AudioInputDevice> {
    let default_source = Command::new("pactl")
        .env("LC_ALL", "C")
        .args(["get-default-source"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    let Ok(out) = Command::new("pactl")
        .env("LC_ALL", "C")
        .args(["list", "sources"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_pactl_sources(&text, default_source.as_deref())
}

/// Unmute a PipeWire/PulseAudio microphone source via `LC_ALL=C pactl set-source-mute <node> 0`.
pub fn unmute_linux_microphone(node_name: &str) -> bool {
    let target = node_name.trim();
    if target.is_empty() {
        return false;
    }
    Command::new("pactl")
        .env("LC_ALL", "C")
        .args(["set-source-mute", target, "0"])
        .status()
        .is_ok_and(|s| s.success())
}

/// Live PipeWire / PulseAudio microphone RMS VU meter (`0.0..=1.0`) running on a background thread.
pub struct LiveMicLevelMeter {
    level_bits: Arc<AtomicU32>,
    stop_flag: Arc<AtomicBool>,
    child_pid: Arc<Mutex<Option<u32>>>,
    _worker: Option<JoinHandle<()>>,
}

impl LiveMicLevelMeter {
    pub fn start(device_name: Option<String>) -> Self {
        let level_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let child_pid = Arc::new(Mutex::new(None));

        let lvl = Arc::clone(&level_bits);
        let stop = Arc::clone(&stop_flag);
        let pid_slot = Arc::clone(&child_pid);

        let worker = std::thread::spawn(move || {
            if stop.load(Ordering::Acquire) {
                return;
            }
            let resolved_dev = device_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"));
            let mut cmd = if Command::new("parec").arg("--version").output().is_ok() {
                let mut c = Command::new("parec");
                c.args([
                    "--rate=16000",
                    "--channels=1",
                    "--format=float32le",
                    "--latency-msec=40",
                ]);
                if let Some(dev) = resolved_dev {
                    c.args(["--device", dev]);
                }
                c
            } else {
                let mut c = Command::new("pw-record");
                c.args(["--rate", "16000", "--channels", "1", "--format", "f32", "-"]);
                if let Some(dev) = resolved_dev {
                    c.args(["--target", dev]);
                }
                c
            };

            let Ok(mut child) = cmd
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            else {
                return;
            };
            {
                let mut guard = pid_slot.lock().expect("vu pid mutex");
                if stop.load(Ordering::Acquire) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                *guard = Some(child.id());
            }

            if let Some(mut stdout) = child.stdout.take() {
                let mut buf = [0u8; 2048];
                while !stop.load(Ordering::Acquire) {
                    match stdout.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let chunks = buf[..n].as_chunks::<4>().0;
                            let mut sum_sq = 0.0_f64;
                            let mut count = 0usize;
                            for c in chunks {
                                let s = f32::from_le_bytes(*c) as f64;
                                if s.is_finite() {
                                    sum_sq += s * s;
                                    count += 1;
                                }
                            }
                            if count > 0 {
                                let rms = (sum_sq / count as f64).sqrt() as f32;
                                let visual = (rms * 4.5).clamp(0.0, 1.0);
                                lvl.store(visual.to_bits(), Ordering::Relaxed);
                            }
                        }
                    }
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            *pid_slot.lock().expect("vu pid clear mutex") = None;
        });

        Self {
            level_bits,
            stop_flag,
            child_pid,
            _worker: Some(worker),
        }
    }

    pub fn current_level(&self) -> f32 {
        f32::from_bits(self.level_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(pid) = *self.child_pid.lock().expect("vu stop mutex") {
            // SAFETY: terminating our own child process `parec`/`pw-record`.
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
        }
    }
}

impl Drop for LiveMicLevelMeter {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Result of negotiating an XDG Desktop Portal ScreenCast session.
#[derive(Debug)]
pub struct ScreenCastGrant {
    pub pipewire_fd: OwnedFd,
    pub node_id: u32,
    pub cursor_mode: CursorCaptureMode,
}

/// Negotiate `org.freedesktop.portal.ScreenCast` via `ashpd` (`CreateSession -> SelectSources -> Start -> OpenPipeWireRemote`).
pub fn negotiate_screencast_portal(requested_cursor: CursorCaptureMode) -> Result<ScreenCastGrant> {
    pollster::block_on(async move {
        let proxy = Screencast::new().await?;
        let session = proxy.create_session().await?;

        let offered_modes = proxy.available_cursor_modes().await.unwrap_or_default();
        let mut offered = Vec::new();
        if offered_modes.contains(PortalCursorMode::Metadata) {
            offered.push(CursorCaptureMode::Metadata);
        }
        if offered_modes.contains(PortalCursorMode::Embedded) {
            offered.push(CursorCaptureMode::Embedded);
        }
        if offered_modes.contains(PortalCursorMode::Hidden) {
            offered.push(CursorCaptureMode::Hidden);
        }
        let cursor_mode = requested_cursor.resolve(&offered);

        let types: BitFlags<SourceType> = SourceType::Monitor | SourceType::Window;
        proxy
            .select_sources(
                &session,
                cursor_mode.to_portal(),
                types,
                false,
                None,
                PersistMode::DoNot,
            )
            .await?
            .response()?;

        let response = proxy
            .start(&session, &WindowIdentifier::default())
            .await?
            .response()?;
        let stream = response
            .streams()
            .first()
            .context("ScreenCast portal returned no streams")?;
        let node_id = stream.pipe_wire_node_id();
        let pipewire_fd = proxy.open_pipe_wire_remote(&session).await?;
        Ok(ScreenCastGrant {
            pipewire_fd,
            node_id,
            cursor_mode,
        })
    })
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::AxcutClip;

    #[test]
    fn captured_soundtrack_is_preserved_and_silent_footage_stays_silent() {
        let ffmpeg = resolve_ffmpeg_executable()
            .or_else(openscreen_app::settings_store::find_ffmpeg_binary)
            .expect("FFmpeg for Linux recording tests");
        for with_sound in [true, false] {
            let path = std::env::temp_dir().join(format!("{}.mp4", next_unique_id("capture")));
            let mut cmd = std::process::Command::new(&ffmpeg);
            cmd.args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=s=64x64:r=10",
            ]);
            if with_sound {
                cmd.args(["-f", "lavfi", "-i", "sine=r=48000", "-c:a", "aac"]);
            }
            assert!(cmd
                .args(["-t", "0.5", "-c:v", "mpeg4"])
                .arg(&path)
                .status()
                .unwrap()
                .success());
            let rec = FinishedRecording {
                screen_path: path.clone(),
                webcam_path: None,
                cursor_sidecar_path: None,
                duration_sec: 0.5,
                width: 64,
                height: 64,
                fps: 10.,
                source_label: "monitor".into(),
                auto_zoom: false,
                aec_reference_only: false,
                echo_cancellation_pre_enabled: false,
            };
            let mut doc = create_empty_document("qa", "QA", "2026-01-01T00:00:00Z");
            let id = append_recording_to_document(&mut doc, &rec);
            std::fs::remove_file(path).unwrap();
            assert_eq!(doc.timeline.clips[0].id, id);
            assert_eq!(doc.timeline.clips[0].origin, RegionOrigin::System);
            assert_eq!(doc.assets[0].audio.is_some(), with_sound);
            if let Some(audio) = &doc.assets[0].audio {
                assert_eq!(audio.sample_rate, 48000);
            }
        }
    }

    #[test]
    fn ndjson_events_cursor_mode_and_t001_append_to_document() {
        let raw_ready = r#"{"event":"ready","timestampMs":12,"pipewireVersion":"1.0.5","cursorMetadataSupported":true,"cursorMode":"metadata","backend":"pipewire"}"#;
        let ev = parse_helper_event_line(raw_ready).unwrap();
        match ev {
            PipeWireHelperEvent::Ready {
                backend,
                cursor_metadata_supported,
                ..
            } => {
                assert_eq!(backend, "pipewire");
                assert!(cursor_metadata_supported);
            }
            other => panic!("unexpected event {other:?}"),
        }

        let raw_enc = r#"{"event":"encoder-selection","video":"vaapi","rejected":[]}"#;
        let enc_ev = parse_helper_event_line(raw_enc).unwrap();
        assert!(
            matches!(enc_ev, PipeWireHelperEvent::EncoderSelection { encoder, .. } if encoder == "vaapi")
        );

        assert_eq!(
            CursorCaptureMode::Metadata.resolve(&[CursorCaptureMode::Embedded]),
            CursorCaptureMode::Embedded
        );
        assert_eq!(
            CursorCaptureMode::Embedded.resolve(&[CursorCaptureMode::Metadata]),
            CursorCaptureMode::Metadata
        );

        // Verify T-001: append_recording_to_document appends clip + auto-zooms after existing clips
        let tmp_dir = std::env::temp_dir().join(format!("os_t001_{}", next_unique_id("r")));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let screen_path = tmp_dir.join("take2.mp4");
        let _ = std::fs::write(&screen_path, b"dummy");
        let sidecar_path = cursor_sidecar_path_for(&screen_path);
        let sidecar_json = r#"{
            "version": 2,
            "provider": "pipewire",
            "samples": [
                {"timeMs": 3200, "cx": 0.4, "cy": 0.5, "visible": true, "interactionType": "click"},
                {"timeMs": 3300, "cx": 0.4, "cy": 0.5, "visible": true, "interactionType": "mouseup"}
            ],
            "assets": []
        }"#;
        let _ = std::fs::write(&sidecar_path, sidecar_json);

        let mut doc = create_empty_document("p1", "Existing", "2026-01-01T00:00:00Z");
        doc.timeline.clips.push(AxcutClip {
            id: "c_existing".into(),
            asset_id: "a_existing".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(5.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 5.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::System,
            reason: "Take 1".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });

        let rec = FinishedRecording {
            screen_path,
            webcam_path: None,
            cursor_sidecar_path: Some(sidecar_path),
            duration_sec: 8.0,
            width: 1920,
            height: 1080,
            fps: 60.0,
            source_label: "monitor".into(),
            auto_zoom: true,
            aec_reference_only: false,
            echo_cancellation_pre_enabled: false,
        };
        append_recording_to_document(&mut doc, &rec);
        assert_eq!(doc.timeline.clips.len(), 2);
        assert!((doc.timeline.clips[1].timeline_start_sec - 5.0).abs() < 1e-6);
        assert!((doc.timeline.clips[1].timeline_end_sec - 13.0).abs() < 1e-6);
        assert!(!doc.zoom_ranges.is_empty());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn portal_cancel_detection_and_recordings_dir_resolution() {
        assert!(is_portal_cancelled_error(
            Some("portal-cancelled"),
            "The screen capture request was cancelled."
        ));
        assert!(is_portal_cancelled_error(None, "Request cancelled by user"));
        assert!(!is_portal_cancelled_error(
            Some("portal-failed"),
            "no ScreenCast portal is available"
        ));

        let cfg = PathBuf::from("/tmp/os-cfg");
        let custom = resolve_effective_recordings_dir(&cfg, Some(" /tmp/my-captures "));
        assert_eq!(custom, PathBuf::from("/tmp/my-captures"));

        let fallback = resolve_effective_recordings_dir(&cfg, Some("   "));
        assert_eq!(
            fallback,
            openscreen_app::recordings_store::default_recordings_dir(&cfg)
        );
        assert_eq!(
            resolve_effective_recordings_dir(&cfg, None),
            openscreen_app::recordings_store::default_recordings_dir(&cfg)
        );
    }

    #[test]
    fn parse_pactl_sources_filters_monitors_and_unplugged_ports_sorts_default_and_detects_mute() {
        let sample = "\
Source #46
\tState: IDLE
\tName: alsa_output.pci-0000_03_00.6.HiFi__Speaker__sink.monitor
\tDescription: Monitor of Speaker
\tMute: no
\tMonitor of Sink: alsa_output.pci-0000_03_00.6.HiFi__Speaker__sink
\tProperties:
\t\tdevice.class = \"monitor\"
\tFormats:
\t\tpcm

Source #47
\tState: SUSPENDED
\tName: alsa_input.pci-0000_03_00.6.HiFi__hw_Generic_1__source
\tDescription: Headphones Stereo Microphone
\tMute: no
\tMonitor of Sink: n/a
\tProperties:
\t\tName: should_be_ignored_inside_properties
\tPorts:
\t\t[In] Mic2: Headphones Stereo Microphone (type: Headset, priority: 200, availability group: Headphone Mic, not available)
\tActive Port: [In] Mic2
\tFormats:
\t\tpcm

Source #48
\tState: SUSPENDED
\tName: alsa_input.pci-0000_03_00.6.HiFi__hw_acp6x__source
\tDescription: Digital Microphone
\tMute: no
\tMonitor of Sink: n/a
\tPorts:
\t\t[In] Mic1: Digital Microphone (type: Mic, priority: 100, availability unknown)
\tActive Port: [In] Mic1
\tFormats:
\t\tpcm

Source #52
\tState: IDLE
\tName: mic_dcfix
\tDescription: Micro interne (corrige)
\tMute: yes
\tMonitor of Sink: n/a
\tProperties:
\t\tnode.virtual = \"true\"
\tFormats:
\t\tpcm
";

        let parsed = parse_pactl_sources(sample, Some("mic_dcfix"));
        assert_eq!(parsed.len(), 2);

        // OS default source is sorted FIRST and flags OS-level mute accurately.
        assert_eq!(parsed[0].node_name, "mic_dcfix");
        assert_eq!(parsed[0].display_name, "Micro interne (corrige)");
        assert!(parsed[0].is_default);
        assert!(parsed[0].muted);
        assert_eq!(
            parsed[0].ui_label(false),
            "Micro interne (corrige) (Default) · Muted"
        );
        assert_eq!(
            parsed[0].ui_label(true),
            "Micro interne (corrige) (Par défaut) · Muet"
        );

        // Availability-unknown real DMIC is kept; unplugged Headphones jack & .monitor are filtered out.
        assert_eq!(
            parsed[1].node_name,
            "alsa_input.pci-0000_03_00.6.HiFi__hw_acp6x__source"
        );
        assert_eq!(parsed[1].display_name, "Digital Microphone");
        assert!(!parsed[1].is_default);
        assert!(!parsed[1].muted);
        assert_eq!(parsed[1].ui_label(false), "Digital Microphone");
    }

    #[test]
    fn webcam_capture_path_and_ffmpeg_args_preserve_mp4_and_preview_pipe() {
        let screen = PathBuf::from("/tmp/rec/recording-1234.mp4");
        let cam = derive_webcam_output_path(&screen);
        assert_eq!(cam, PathBuf::from("/tmp/rec/recording-1234-webcam.mp4"));

        let args =
            build_webcam_capture_args(Path::new("/dev/video0"), None, &cam, "1080p", "libx264", true);
        assert!(args.iter().any(|a| a == "v4l2"));
        assert!(args.iter().any(|a| a == "/dev/video0"));
        assert!(args.iter().any(|a| a == "+faststart"));
        assert!(args.iter().any(|a| a == "pipe:1"));
        assert!(args.iter().any(|a| a.contains("recording-1234-webcam.mp4")));

        let no_preview = build_webcam_capture_args(
            Path::new("/dev/video2"),
            Some(WebcamFormat {
                input_format: "mjpeg",
                compressed: true,
                width: 1280,
                height: 720,
                fps: 30,
            }),
            &cam,
            "1440p",
            "libopenh264",
            false,
        );
        assert!(!no_preview.iter().any(|a| a == "pipe:1"));
        assert!(no_preview.iter().any(|a| a.contains("1440")));
        assert!(no_preview.iter().any(|a| a == "libopenh264"));
        assert!(no_preview
            .join(" ")
            .contains("-input_format mjpeg -video_size 1280x720 -framerate 30 -i /dev/video2"));
    }

    #[test]
    fn webcam_parts_resume_on_key_frames_without_shifting() {
        let keys: Vec<f64> = (0..14).map(|i| f64::from(i) * 0.5).collect();
        let part = |from, to, lasts| WebcamPart { from, to, lasts };
        // Image 4.5 belongs 2.2 s (the pause) earlier, at 2.3, so the first part lasts until then.
        let parts = webcam_parts_around(&[(2.1, 4.3)], &keys);
        assert_eq!(parts.len(), 2);
        assert_eq!((parts[0].from, parts[0].to), (0.0, Some(2.1)));
        assert!((parts[0].lasts.unwrap() - 2.3).abs() < 1e-9);
        assert_eq!(parts[1], part(4.5, None, None));
        // Stopped while paused: nothing after the pause.
        assert_eq!(
            webcam_parts_around(&[(2.1, f64::INFINITY)], &keys),
            [part(0.0, Some(2.1), None)]
        );
        // No key frame between two pauses: the image holds across both.
        let parts = webcam_parts_around(&[(1.0, 2.1), (2.2, 3.1)], &keys);
        assert_eq!(parts.len(), 2);
        assert!((parts[0].lasts.unwrap() - 1.5).abs() < 1e-9);
        assert_eq!(parts[1].from, 3.5);
    }

    #[test]
    fn pauses_are_cut_from_the_webcam_file() {
        let Some(ffmpeg) = resolve_ffmpeg_executable() else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("os_cam_'cut'_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cam = dir.join("recording-1-webcam.mp4");
        let made = Command::new(ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=64x64:r=30:d=7"])
            .args(["-c:v", preferred_webcam_ffmpeg_encoder(), "-g", "15"])
            .args(["-pix_fmt", "yuv420p"])
            .arg(&cam)
            .status()
            .unwrap();
        assert!(made.success());

        // 7 s with 2.2 s and 0.5 s paused, by a path relative to the current folder.
        let depth = std::env::current_dir().unwrap().components().count() - 1;
        let relative = PathBuf::from("../".repeat(depth)).join(cam.strip_prefix("/").unwrap());
        cut_pauses_from_webcam(&relative, &[(2.1, 4.3), (5.2, 5.7)]).unwrap();
        let cut = probe_video_metadata(&cam).unwrap().duration_sec;
        assert!((cut - 4.3).abs() < 0.05, "{cut}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "temporary files are removed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hyprland_restore_token_persist_grant_and_pointer_sidecar_contracts() {
        // Default request omits restoreToken and persistGrant so GNOME/KDE/X11 stay unpersisted.
        let default_req = NativeLinuxRecordingRequest::default();
        let default_json = serde_json::to_value(&default_req).unwrap();
        assert!(default_json.get("restoreToken").is_none());
        assert!(default_json.get("persistGrant").is_none());

        // Hyprland restart request serializes both restoreToken and persistGrant cleanly.
        let hypr_req = NativeLinuxRecordingRequest {
            restore_token: Some("tok-hypr-1".into()),
            persist_grant: true,
            ..Default::default()
        };
        let hypr_json = serde_json::to_value(&hypr_req).unwrap();
        assert_eq!(hypr_json["restoreToken"], "tok-hypr-1");
        assert_eq!(hypr_json["persistGrant"], true);

        // SourceSelected parses optional restoreToken from helper NDJSON.
        let ev = parse_helper_event_line(
            r#"{"event":"source-selected","timestampMs":10,"nodeId":42,"sourceKind":"monitor","restoreToken":"tok-next"}"#,
        )
        .unwrap();
        assert!(matches!(
            ev,
            PipeWireHelperEvent::SourceSelected {
                restore_token: Some(ref t),
                ..
            } if t == "tok-next"
        ));

        // Cursor mode parsing handles hidden (Hyprland IPC) + metadata + embedded.
        assert_eq!(
            CursorCaptureMode::parse_mode("hidden"),
            Some(CursorCaptureMode::Hidden)
        );
        assert_eq!(
            CursorCaptureMode::parse_mode("embedded"),
            Some(CursorCaptureMode::Embedded)
        );
        assert_eq!(
            CursorCaptureMode::parse_mode("metadata"),
            Some(CursorCaptureMode::Metadata)
        );

        // delete_take removes video, .cursor.json, and .pointer.json alike.
        let tmp = std::env::temp_dir().join(format!("os_ptr_del_{}", next_unique_id("d")));
        std::fs::create_dir_all(&tmp).unwrap();
        let vid = tmp.join("take.mp4");
        let ptr = pointer_sidecar_path_for(&vid);
        std::fs::write(&vid, b"mp4").unwrap();
        std::fs::write(&ptr, b"{}").unwrap();
        assert!(ptr.is_file());
        delete_take(&vid, None);
        assert!(!vid.exists());
        assert!(!ptr.exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn append_recording_imports_markers_and_keystrokes_and_delete_take_cleans_sidecars() {
        let dir = std::env::temp_dir().join(format!("os_linux_mkr_ks_{}", next_unique_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let screen = dir.join("take.mp4");
        let webcam = dir.join("take-webcam.mp4");
        std::fs::write(&screen, b"mp4").unwrap();
        std::fs::write(&webcam, b"cam").unwrap();
        let cursor = cursor_sidecar_path_for(&screen);
        std::fs::write(&cursor, b"{}").unwrap();

        let mut marker_session = openscreen_app::hud_bounds::RecordingMarkerSession::new();
        marker_session.reset_for_new_take();
        assert_eq!(
            marker_session.stamp(2400.0, true, false, false, false, Some("Flag 1".into())),
            Some(1)
        );
        assert_eq!(marker_session.flush_to_sidecar(&screen).unwrap(), 1);
        let markers_path = openscreen_core::markers::markers_sidecar_path(&screen);
        assert!(markers_path.is_file());

        let mut ks_session = openscreen_app::hud_bounds::RecordingKeystrokeSession::new();
        ks_session.reset_for_new_take();
        assert!(ks_session
            .on_key_down(
                1500,
                Some(100),
                b'C' as u16,
                openscreen_core::keystrokes::KEY_MOD_CTRL,
                false,
                false,
                false,
                false,
            )
            .is_some());
        assert_eq!(ks_session.flush_to_sidecar(&screen, "linux").unwrap(), 1);
        let keys_path = openscreen_core::keystrokes::keystrokes_sidecar_path(&screen);
        assert!(keys_path.is_file());

        let mut doc = create_empty_document("mkr_ks", "MkrKs", "2026-12-28T00:00:00Z");
        let rec = FinishedRecording {
            screen_path: screen.clone(),
            webcam_path: Some(webcam.clone()),
            cursor_sidecar_path: Some(cursor.clone()),
            duration_sec: 8.0,
            width: 1920,
            height: 1080,
            fps: 60.0,
            source_label: "monitor".into(),
            auto_zoom: false,
            aec_reference_only: false,
            echo_cancellation_pre_enabled: false,
        };
        append_recording_to_document(&mut doc, &rec);
        assert_eq!(doc.markers.len(), 1);
        assert_eq!(doc.markers[0].t_ms, 2400.0);
        assert_eq!(doc.markers[0].label.as_deref(), Some("Flag 1"));
        assert!(openscreen_core::keystrokes::read_keystroke_settings(&doc).show_keystrokes);

        delete_take(&screen, Some(&webcam));
        assert!(!screen.exists());
        assert!(!webcam.exists());
        assert!(!cursor.exists());
        assert!(!markers_path.exists());
        assert!(!keys_path.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
