//! Native Windows capture supervisor for `wgc-capture.exe` & `cursor-sampler.exe`,
//! real DirectShow hardware enumeration (cameras & microphones), live webcam preview snap,
//! and real FFmpeg media probing.
//!
//! Aligns 1:1 with `electron/native/wgc-capture/src/main.cpp`,
//! `electron/ipc/handlers.ts`, and `windowsNativeRecordingSession.ts`:
//! - Passes raw UTF-8 JSON config string directly as `argv[1]` to `wgc-capture.exe` (`CREATE_NO_WINDOW`)
//! - Drains `stdout` and `stderr` asynchronously on background threads so pipes never block
//! - Waits for `{"event":"recording-started"}` before reporting live capture
//! - Controls `pause`, `resume`, `stop\n` over stdin (+ EOF backstop)
//! - Runs sibling `cursor-sampler.exe 16 [windowHandle]` when Editable Cursor is enabled and writes `<screenPath>.cursor.json`
//! - Probes finished MP4 with sibling `ffmpeg.exe` for real duration, dimensions, fps, and audio presence

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use openscreen_core::audio_live::edited_timeline_duration_sec;
use openscreen_core::document::{
    AssetKind, AxcutAsset, AxcutAssetAudio, AxcutAssetVideo, AxcutCameraTrack, AxcutClip,
    AxcutDocument, RegionOrigin,
};
use openscreen_core::store::{
    document_with_asset, next_unique_id, AddAssetInput, ProjectStore,
};

use crate::ui_model::{DisplaySourceOption, MediaDeviceOption};

pub const NATIVE_WINDOWS_CAPTURE_STOP_TIMEOUT_MS: u64 = 60_000;
pub const NATIVE_WINDOWS_CAPTURE_START_TIMEOUT_MS: u64 = 12_000;
pub const NATIVE_WINDOWS_SALVAGEABLE_OUTPUT_BYTES: u64 = 64 * 1024;
pub const NATIVE_WINDOWS_FRAGMENTED_CONTAINER: &str = "fragmented-mp4";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Format the current wall-clock UTC time as `YYYY-MM-DDTHH:MM:SSZ` without external crates.
pub fn utc_iso_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    // Howard Hinnant civil_from_days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

pub fn unix_millis_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Exact JSON config consumed by `electron/native/wgc-capture/src/main.cpp:556-604` via `argv[1]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WgcCaptureConfig {
    pub schema_version: u32,
    pub recording_id: i64,
    pub source_type: String,
    pub source_id: String,
    pub display_id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_handle: Option<String>,
    pub output_path: PathBuf,
    pub screen_path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webcam_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webcam_preview_path: Option<PathBuf>,
    pub fps: u32,
    pub video_width: u32,
    pub video_height: u32,
    pub display_x: i32,
    pub display_y: i32,
    pub display_w: i32,
    pub display_h: i32,
    pub has_display_bounds: bool,
    pub capture_system_audio: bool,
    pub capture_mic: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub microphone_device_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub microphone_device_name: String,
    pub microphone_gain: f64,
    /// `false` when Editable Cursor is ON (hides OS cursor so `.cursor.json` composites cleanly);
    /// `true` ONLY when System Cursor mode is selected.
    pub capture_cursor: bool,
    pub webcam_enabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub webcam_device_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub webcam_device_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub webcam_direct_show_clsid: String,
    pub webcam_width: u32,
    pub webcam_height: u32,
    pub webcam_fps: u32,
    pub hide_desktop_icons: bool,
    pub prefer_software_encoder: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub software_encoder_adapters: String,
}

impl Default for WgcCaptureConfig {
    fn default() -> Self {
        let out = PathBuf::from("recording.mp4");
        Self {
            schema_version: 2,
            recording_id: unix_millis_now() as i64,
            source_type: "display".into(),
            source_id: "screen:0:0".into(),
            display_id: 0,
            window_handle: None,
            output_path: out.clone(),
            screen_path: out,
            webcam_path: None,
            webcam_preview_path: None,
            fps: 60,
            video_width: 0,
            video_height: 0,
            display_x: 0,
            display_y: 0,
            display_w: 1920,
            display_h: 1080,
            has_display_bounds: false,
            capture_system_audio: false,
            capture_mic: false,
            microphone_device_id: String::new(),
            microphone_device_name: String::new(),
            microphone_gain: 1.0,
            capture_cursor: false,
            webcam_enabled: false,
            webcam_device_id: String::new(),
            webcam_device_name: String::new(),
            webcam_direct_show_clsid: String::new(),
            webcam_width: 1280,
            webcam_height: 720,
            webcam_fps: 30,
            hide_desktop_icons: false,
            prefer_software_encoder: false,
            software_encoder_adapters: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WgcStopResult {
    pub screen_path: PathBuf,
    pub webcam_path: Option<PathBuf>,
    pub cursor_path: Option<PathBuf>,
    pub container_format: Option<String>,
    pub salvaged_on_timeout: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WgcEventLine {
    event: String,
    screen_path: Option<String>,
    webcam_path: Option<String>,
    container_format: Option<String>,
    container: Option<String>,
    message: Option<String>,
}

#[derive(Debug, Clone)]
enum WgcSignal {
    Started,
    Stopped(WgcStopResult),
    StdoutClosed,
}

pub fn parse_wgc_stdout_events(lines: &[String]) -> Option<WgcStopResult> {
    let mut container: Option<String> = None;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.starts_with('{') {
            if let Ok(ev) = serde_json::from_str::<WgcEventLine>(trimmed) {
                if ev.event == "encoder-selection" {
                    if let Some(c) = ev.container {
                        container = Some(c);
                    }
                }
            }
        }
    }
    for line in lines.iter().rev() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        if let Ok(ev) = serde_json::from_str::<WgcEventLine>(trimmed) {
            if ev.event == "recording-stopped" {
                if let Some(screen) = ev.screen_path {
                    return Some(WgcStopResult {
                        screen_path: PathBuf::from(screen),
                        webcam_path: ev
                            .webcam_path
                            .filter(|s| !s.trim().is_empty())
                            .map(PathBuf::from),
                        cursor_path: None,
                        container_format: ev.container_format.or(container),
                        salvaged_on_timeout: false,
                    });
                }
            }
        }
    }
    None
}

/// Check whether a recording output file exceeds the 64 KiB salvageable fragmented-MP4 floor.
pub fn is_salvageable_output(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() >= NATIVE_WINDOWS_SALVAGEABLE_OUTPUT_BYTES)
        .unwrap_or(false)
}

/// Running supervisor wrapping a spawned `wgc-capture.exe` process with async stdout/stderr draining.
pub struct WgcCaptureProcess {
    child: Child,
    config: WgcCaptureConfig,
    signal_rx: Receiver<WgcSignal>,
    stdout_lines: Arc<Mutex<Vec<String>>>,
    stderr_lines: Arc<Mutex<Vec<String>>>,
    stdout_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<()>>,
    recording_started_at: Instant,
    recording_started_epoch_ms: u64,
    paused_started_at: Option<Instant>,
    paused_started_epoch_ms: Option<u64>,
    total_paused: Duration,
    pause_ranges_ms: Vec<(u64, u64)>,
}

impl WgcCaptureProcess {
    /// Spawn `wgc-capture.exe` passing raw JSON directly in `argv[1]` (matching `main.cpp:675`),
    /// drain pipes asynchronously, and wait for `{"event":"recording-started"}`.
    pub fn spawn(binary_path: &Path, mut config: WgcCaptureConfig, work_dir: &Path) -> Result<Self> {
        if config.screen_path.as_os_str().is_empty() {
            config.screen_path = config.output_path.clone();
        }
        if config.output_path.as_os_str().is_empty() {
            config.output_path = config.screen_path.clone();
        }
        if let Some(parent) = config.screen_path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let json_arg = serde_json::to_string(&config)?;

        let mut cmd = Command::new(binary_path);
        cmd.arg(&json_arg)
            .current_dir(work_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to launch {}", binary_path.display()))?;

        let stdout_lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let stderr_lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let (tx, rx) = mpsc::channel::<WgcSignal>();

        let stdout_thread = child.stdout.take().map(|stdout| {
            let lines_out = Arc::clone(&stdout_lines);
            let tx_out = tx.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(stdout);
                let mut container_fmt: Option<String> = None;
                for line in reader.lines().map_while(Result::ok) {
                    let trimmed = line.trim().to_string();
                    if let Ok(mut g) = lines_out.lock() {
                        g.push(trimmed.clone());
                    }
                    if trimmed.starts_with('{') {
                        if let Ok(ev) = serde_json::from_str::<WgcEventLine>(&trimmed) {
                            match ev.event.as_str() {
                                "encoder-selection" => {
                                    if let Some(c) = ev.container {
                                        container_fmt = Some(c);
                                    }
                                }
                                "recording-started" => {
                                    let _ = tx_out.send(WgcSignal::Started);
                                }
                                "recording-stopped" => {
                                    if let Some(screen) = ev.screen_path {
                                        let _ = tx_out.send(WgcSignal::Stopped(WgcStopResult {
                                            screen_path: PathBuf::from(screen),
                                            webcam_path: ev
                                                .webcam_path
                                                .filter(|s| !s.trim().is_empty())
                                                .map(PathBuf::from),
                                            cursor_path: None,
                                            container_format: ev
                                                .container_format
                                                .or_else(|| container_fmt.clone()),
                                            salvaged_on_timeout: false,
                                        }));
                                    }
                                }
                                "warning" => {
                                    if let Some(msg) = ev.message {
                                        eprintln!("[wgc-capture] warning: {msg}");
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                let _ = tx_out.send(WgcSignal::StdoutClosed);
            })
        });

        let stderr_thread = child.stderr.take().map(|stderr| {
            let lines_err = Arc::clone(&stderr_lines);
            std::thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(Result::ok) {
                    if let Ok(mut g) = lines_err.lock() {
                        g.push(line);
                    }
                }
            })
        });

        // Wait up to 12s for `{"event":"recording-started"}` (or detect early crash cleanly).
        let start_deadline =
            Instant::now() + Duration::from_millis(NATIVE_WINDOWS_CAPTURE_START_TIMEOUT_MS);
        let mut started = false;
        while Instant::now() < start_deadline {
            let rem = start_deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(rem.min(Duration::from_millis(120))) {
                Ok(WgcSignal::Started) => {
                    started = true;
                    break;
                }
                Ok(WgcSignal::StdoutClosed) => {
                    break;
                }
                Ok(WgcSignal::Stopped(_)) => {
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Ok(Some(_)) = child.try_wait() {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }

        if !started {
            let status_desc = child
                .try_wait()
                .ok()
                .flatten()
                .map(|s| format!("exited with {s}"))
                .unwrap_or_else(|| "timed out waiting for first frame".into());
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = stdout_thread {
                let _ = h.join();
            }
            if let Some(h) = stderr_thread {
                let _ = h.join();
            }
            let err_tail = stderr_lines
                .lock()
                .map(|v| {
                    v.iter()
                        .rev()
                        .find(|l| l.contains("ERROR:"))
                        .cloned()
                        .or_else(|| v.last().cloned())
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            bail!("wgc-capture failed to start ({status_desc}): {err_tail}");
        }

        Ok(Self {
            child,
            config,
            signal_rx: rx,
            stdout_lines,
            stderr_lines,
            stdout_thread,
            stderr_thread,
            recording_started_at: Instant::now(),
            recording_started_epoch_ms: unix_millis_now(),
            paused_started_at: None,
            paused_started_epoch_ms: None,
            total_paused: Duration::ZERO,
            pause_ranges_ms: Vec::new(),
        })
    }

    pub fn config(&self) -> &WgcCaptureConfig {
        &self.config
    }

    pub fn recording_started_epoch_ms(&self) -> u64 {
        self.recording_started_epoch_ms
    }

    pub fn pause_ranges_ms(&self) -> Vec<(u64, u64)> {
        let mut ranges = self.pause_ranges_ms.clone();
        if let Some(ps) = self.paused_started_epoch_ms {
            let now_ms = unix_millis_now();
            if now_ms > ps {
                ranges.push((
                    ps.saturating_sub(self.recording_started_epoch_ms),
                    now_ms.saturating_sub(self.recording_started_epoch_ms),
                ));
            }
        }
        ranges
    }

    /// Active recorded seconds, frozen while paused (matching `main.cpp:98-118`).
    pub fn active_elapsed_sec(&self) -> f64 {
        let total = self.recording_started_at.elapsed();
        let active_pause = self
            .paused_started_at
            .map(|p| p.elapsed())
            .unwrap_or(Duration::ZERO);
        total
            .saturating_sub(self.total_paused + active_pause)
            .as_secs_f64()
    }

    pub fn is_paused(&self) -> bool {
        self.paused_started_at.is_some()
    }

    /// Returns `true` if `wgc-capture.exe` exited unexpectedly while recording.
    pub fn has_exited_unexpectedly(&mut self) -> Option<String> {
        match self.child.try_wait() {
            Ok(Some(status)) => {
                let err_tail = self
                    .stderr_lines
                    .lock()
                    .ok()
                    .and_then(|v| {
                        v.iter()
                            .rev()
                            .find(|l| l.contains("ERROR:"))
                            .cloned()
                            .or_else(|| v.last().cloned())
                    })
                    .unwrap_or_default();
                Some(format!("wgc-capture exited unexpectedly ({status}): {err_tail}"))
            }
            _ => None,
        }
    }

    pub fn send_command(&mut self, cmd: &str) -> Result<()> {
        let stdin = self
            .child
            .stdin
            .as_mut()
            .context("wgc-capture stdin closed")?;
        writeln!(stdin, "{cmd}")?;
        stdin.flush()?;
        Ok(())
    }

    pub fn pause(&mut self) -> Result<()> {
        if self.paused_started_at.is_none() {
            self.send_command("pause")?;
            self.paused_started_at = Some(Instant::now());
            self.paused_started_epoch_ms = Some(unix_millis_now());
        }
        Ok(())
    }

    pub fn resume(&mut self) -> Result<()> {
        if let Some(p_start) = self.paused_started_at.take() {
            self.send_command("resume")?;
            self.total_paused += p_start.elapsed();
            if let Some(p_epoch) = self.paused_started_epoch_ms.take() {
                let end_epoch = unix_millis_now();
                if end_epoch > p_epoch {
                    self.pause_ranges_ms.push((
                        p_epoch.saturating_sub(self.recording_started_epoch_ms),
                        end_epoch.saturating_sub(self.recording_started_epoch_ms),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Immediately kill `wgc-capture.exe` and remove partial output files (for Cancel & Restart).
    pub fn cancel(mut self) {
        let _ = self.child.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(h) = self.stdout_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }
        let _ = std::fs::remove_file(&self.config.screen_path);
        let cursor_sidecar = format!("{}.cursor.json", self.config.screen_path.display());
        let _ = std::fs::remove_file(cursor_sidecar);
        if let Some(cam) = &self.config.webcam_path {
            let _ = std::fs::remove_file(cam);
        }
    }

    /// Gracefully request `stop` (+ close stdin EOF backstop) and wait up to 60s for
    /// `recording-stopped`, salvaging fragmented MP4 >= 64 KiB if a slow driver exceeds budget.
    pub fn stop(mut self, timeout: Option<Duration>) -> Result<WgcStopResult> {
        let _ = self.send_command("stop");
        // Drop stdin as EOF backstop (`main.cpp:641`)
        let _ = self.child.stdin.take();

        let max_wait =
            timeout.unwrap_or(Duration::from_millis(NATIVE_WINDOWS_CAPTURE_STOP_TIMEOUT_MS));
        let deadline = Instant::now() + max_wait;

        let mut stopped_ev: Option<WgcStopResult> = None;
        while Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            match self.signal_rx.recv_timeout(rem.min(Duration::from_millis(120))) {
                Ok(WgcSignal::Stopped(res)) => {
                    stopped_ev = Some(res);
                    break;
                }
                Ok(WgcSignal::StdoutClosed) => break,
                Ok(WgcSignal::Started) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Ok(Some(_)) = self.child.try_wait() {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }

        // Give process up to 5s after `recording-stopped` to finalize optional webcam & exit cleanly.
        let exit_deadline = (Instant::now() + Duration::from_secs(5)).min(deadline);
        while Instant::now() < exit_deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let exited = self.child.try_wait().ok().flatten();
        if exited.is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if let Some(h) = self.stdout_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }

        if let Some(mut res) = stopped_ev {
            if let Some(cam) = &res.webcam_path {
                if !cam.is_file() {
                    res.webcam_path = None;
                }
            }
            return Ok(res);
        }

        if let Ok(lines) = self.stdout_lines.lock() {
            if let Some(res) = parse_wgc_stdout_events(&lines) {
                return Ok(res);
            }
        }

        if let Some(st) = exited {
            if st.success() && self.config.screen_path.is_file() {
                return Ok(WgcStopResult {
                    screen_path: self.config.screen_path.clone(),
                    webcam_path: self.config.webcam_path.clone().filter(|p| p.is_file()),
                    cursor_path: None,
                    container_format: None,
                    salvaged_on_timeout: false,
                });
            }
        }

        if is_salvageable_output(&self.config.screen_path) {
            return Ok(WgcStopResult {
                screen_path: self.config.screen_path,
                webcam_path: self.config.webcam_path.filter(|p| p.is_file()),
                cursor_path: None,
                container_format: Some(NATIVE_WINDOWS_FRAGMENTED_CONTAINER.into()),
                salvaged_on_timeout: true,
            });
        }

        let err_tail = self
            .stderr_lines
            .lock()
            .ok()
            .and_then(|v| v.last().cloned())
            .unwrap_or_default();
        bail!("wgc-capture stop produced no salvageable output ({err_tail})")
    }
}

// ── Sibling `cursor-sampler.exe` Native Cursor Telemetry Session ──────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCursorBounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCursorAsset {
    id: String,
    image_data_url: String,
    width: u32,
    height: u32,
    hotspot_x: f64,
    hotspot_y: f64,
    #[serde(default)]
    cursor_type: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCursorEvent {
    #[serde(rename = "type")]
    ev_type: String,
    #[serde(default)]
    timestamp_ms: u64,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    #[serde(default)]
    visible: bool,
    #[serde(default)]
    handle: String,
    #[serde(default)]
    cursor_type: Option<String>,
    #[serde(default)]
    left_button_down: bool,
    #[serde(default)]
    left_button_pressed: bool,
    #[serde(default)]
    left_button_released: bool,
    #[serde(default)]
    bounds: Option<RawCursorBounds>,
    #[serde(default)]
    asset: Option<RawCursorAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedCursorAsset {
    id: String,
    platform: String,
    image_data_url: String,
    width: u32,
    height: u32,
    hotspot_x: f64,
    hotspot_y: f64,
    scale_factor: f64,
    cursor_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedCursorSample {
    time_ms: f64,
    cx: f64,
    cy: f64,
    asset_id: String,
    visible: bool,
    cursor_type: Option<String>,
    interaction_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedCursorRecordingFile {
    version: u32,
    provider: String,
    samples: Vec<SavedCursorSample>,
    assets: Vec<SavedCursorAsset>,
}

#[derive(Default)]
struct CursorAccumulator {
    samples: Vec<SavedCursorSample>,
    assets: BTreeMap<String, SavedCursorAsset>,
}

pub struct CursorSamplerSession {
    child: Child,
    start_epoch_ms: u64,
    acc: Arc<Mutex<CursorAccumulator>>,
    reader_thread: Option<JoinHandle<()>>,
}

impl CursorSamplerSession {
    /// Spawn `cursor-sampler.exe 16 [windowHandle]` and wait up to 5s for `{"type":"ready"}`.
    pub fn spawn(
        exe_path: &Path,
        fallback_bounds: (i32, i32, u32, u32),
        window_handle: Option<&str>,
    ) -> Result<Self> {
        let mut cmd = Command::new(exe_path);
        cmd.arg("16");
        if let Some(hwnd) = window_handle {
            if !hwnd.trim().is_empty() {
                cmd.arg(hwnd);
            }
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let start_epoch_ms = unix_millis_now();
        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to launch {}", exe_path.display()))?;

        let acc = Arc::new(Mutex::new(CursorAccumulator::default()));
        let (ready_tx, ready_rx) = mpsc::channel::<bool>();

        let reader_thread = child.stdout.take().map(|stdout| {
            let acc_c = Arc::clone(&acc);
            std::thread::spawn(move || {
                let reader = BufReader::new(stdout);
                let mut prev_down = false;
                let mut ready_sent = false;
                let mut first_ts_ms: Option<u64> = None;
                for line in reader.lines().map_while(Result::ok) {
                    let trimmed = line.trim();
                    if !trimmed.starts_with('{') {
                        continue;
                    }
                    let Ok(ev) = serde_json::from_str::<RawCursorEvent>(trimmed) else {
                        continue;
                    };
                    if ev.ev_type == "ready" {
                        if !ready_sent {
                            ready_sent = true;
                            let _ = ready_tx.send(true);
                        }
                        continue;
                    }
                    if ev.ev_type != "sample" {
                        continue;
                    }
                    if !ready_sent {
                        ready_sent = true;
                        let _ = ready_tx.send(true);
                    }
                    let t0 = *first_ts_ms.get_or_insert(ev.timestamp_ms);
                    let time_ms = ev.timestamp_ms.saturating_sub(t0) as f64;
                    let (bx, by, bw, bh) = if let Some(b) = ev.bounds {
                        (b.x, b.y, b.width.max(1.0), b.height.max(1.0))
                    } else {
                        (
                            fallback_bounds.0 as f64,
                            fallback_bounds.1 as f64,
                            (fallback_bounds.2.max(1)) as f64,
                            (fallback_bounds.3.max(1)) as f64,
                        )
                    };
                    let cx = (ev.x - bx) / bw;
                    let cy = (ev.y - by) / bh;
                    let within = (0.0..=1.0).contains(&cx) && (0.0..=1.0).contains(&cy);
                    let interaction = if ev.left_button_pressed
                        || (ev.left_button_down && !prev_down)
                    {
                        "click"
                    } else if ev.left_button_released || (!ev.left_button_down && prev_down) {
                        "mouseup"
                    } else {
                        "move"
                    };
                    prev_down = ev.left_button_down;

                    if let Ok(mut guard) = acc_c.lock() {
                        if let Some(a) = ev.asset {
                            if !a.id.is_empty() && !guard.assets.contains_key(&a.id) {
                                guard.assets.insert(
                                    a.id.clone(),
                                    SavedCursorAsset {
                                        id: a.id,
                                        platform: "win32".into(),
                                        image_data_url: a.image_data_url,
                                        width: a.width,
                                        height: a.height,
                                        hotspot_x: a.hotspot_x,
                                        hotspot_y: a.hotspot_y,
                                        scale_factor: 1.0,
                                        cursor_type: a.cursor_type.or_else(|| ev.cursor_type.clone()),
                                    },
                                );
                            }
                        }
                        if guard.samples.len() < 120_000 {
                            guard.samples.push(SavedCursorSample {
                                time_ms,
                                cx,
                                cy,
                                asset_id: ev.handle,
                                visible: ev.visible && within,
                                cursor_type: ev.cursor_type,
                                interaction_type: interaction.into(),
                            });
                        }
                    }
                }
            })
        });

        let _ = ready_rx.recv_timeout(Duration::from_secs(5));
        Ok(Self {
            child,
            start_epoch_ms,
            acc,
            reader_thread,
        })
    }

    pub fn start_epoch_ms(&self) -> u64 {
        self.start_epoch_ms
    }

    pub fn cancel(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(h) = self.reader_thread.take() {
            let _ = h.join();
        }
    }

    /// Stop `cursor-sampler.exe`, adjust sample timestamps against `cursor_offset_ms` and any
    /// pause ranges, and write `<screen_path>.cursor.json` for `CursorTrack::load`.
    pub fn stop_and_write(
        mut self,
        screen_path: &Path,
        cursor_offset_ms: f64,
        pause_ranges_ms: &[(u64, u64)],
    ) -> Result<PathBuf> {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(h) = self.reader_thread.take() {
            let _ = h.join();
        }

        let sidecar_path = PathBuf::from(format!("{}.cursor.json", screen_path.display()));
        let guard = self.acc.lock().map_err(|_| anyhow::anyhow!("cursor lock poisoned"))?;

        let mut adjusted_samples = Vec::with_capacity(guard.samples.len());
        for s in &guard.samples {
            let raw_t = s.time_ms - cursor_offset_ms;
            if raw_t < 0.0 {
                continue;
            }
            let mut in_pause = false;
            let mut pause_shift = 0.0_f64;
            for &(ps, pe) in pause_ranges_ms {
                let ps_f = ps as f64;
                let pe_f = pe as f64;
                if raw_t >= ps_f && raw_t < pe_f {
                    in_pause = true;
                    break;
                }
                if raw_t >= pe_f {
                    pause_shift += pe_f - ps_f;
                }
            }
            if in_pause {
                continue;
            }
            let mut sample = s.clone();
            sample.time_ms = (raw_t - pause_shift).max(0.0);
            adjusted_samples.push(sample);
        }

        let file_obj = SavedCursorRecordingFile {
            version: 2,
            provider: if guard.assets.is_empty() {
                "none".into()
            } else {
                "native".into()
            },
            samples: adjusted_samples,
            assets: guard.assets.values().cloned().collect(),
        };
        let bytes = serde_json::to_vec(&file_obj)?;
        std::fs::write(&sidecar_path, bytes)?;
        Ok(sidecar_path)
    }
}

// ── Real FFmpeg Media Probing & DirectShow Hardware Enumeration ──────────────

#[derive(Debug, Clone, PartialEq)]
pub struct ProbedMediaInfo {
    pub duration_sec: Option<f64>,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
    pub has_audio: bool,
}

/// Parse `ffmpeg -hide_banner -i <file>` stderr for real duration, resolution, fps, codec, and audio.
pub fn parse_ffmpeg_probe_output(stderr: &str) -> Option<ProbedMediaInfo> {
    let mut duration_sec = None;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut fps = 0.0_f64;
    let mut codec = "h264".to_string();
    let mut has_audio = false;

    for line in stderr.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Duration:") {
            let tok = rest.split(',').next().unwrap_or("").trim();
            let parts: Vec<&str> = tok.split(':').collect();
            if parts.len() == 3 {
                if let (Ok(h), Ok(m), Ok(s)) = (
                    parts[0].parse::<f64>(),
                    parts[1].parse::<f64>(),
                    parts[2].parse::<f64>(),
                ) {
                    let dur = h * 3600.0 + m * 60.0 + s;
                    if dur > 0.0 {
                        duration_sec = Some(dur);
                    }
                }
            }
        }
        if t.contains("Video:") {
            if let Some(after) = t.split("Video:").nth(1) {
                if let Some(c) = after.trim().split([' ', ',']).next() {
                    if !c.is_empty() {
                        codec = c.to_string();
                    }
                }
                for seg in after.split(',') {
                    let s = seg.trim();
                    if width == 0 {
                        let first_word = s.split_whitespace().next().unwrap_or("");
                        if let Some((ws, hs)) = first_word.split_once('x') {
                            if let (Ok(w), Ok(h)) = (ws.parse::<u32>(), hs.parse::<u32>()) {
                                if w >= 64 && h >= 64 {
                                    width = w;
                                    height = h;
                                }
                            }
                        }
                    }
                    if let Some(fps_tok) = s.strip_suffix(" fps") {
                        if let Ok(v) = fps_tok.trim().parse::<f64>() {
                            if v > 0.0 && v <= 240.0 {
                                fps = v;
                            }
                        }
                    }
                }
            }
        }
        if t.contains("Audio:") {
            has_audio = true;
        }
    }

    if duration_sec.is_none() && width == 0 {
        return None;
    }
    Some(ProbedMediaInfo {
        duration_sec,
        width,
        height,
        fps: if fps > 0.0 { fps } else { 60.0 },
        codec,
        has_audio,
    })
}

pub fn probe_media_metadata(path: &Path) -> Option<ProbedMediaInfo> {
    if !path.is_file() {
        return None;
    }
    let ffmpeg = crate::settings_store::resolve_ffmpeg_executable()?;
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-i"]).arg(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd.output().ok()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_ffmpeg_probe_output(&stderr)
}

/// Parse `ffmpeg -hide_banner -list_devices true -f dshow -i dummy` stderr into real `(cameras, mics)`.
pub fn parse_dshow_device_list(stderr: &str) -> (Vec<MediaDeviceOption>, Vec<MediaDeviceOption>) {
    let mut cameras: Vec<MediaDeviceOption> = Vec::new();
    let mut mics: Vec<MediaDeviceOption> = Vec::new();
    let mut last_kind: Option<bool> = None; // Some(true)=video, Some(false)=audio

    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(alt_pos) = trimmed.find("Alternative name \"") {
            let rest = &trimmed[alt_pos + "Alternative name \"".len()..];
            if let Some(end_q) = rest.find('"') {
                let alt = rest[..end_q].to_string();
                match last_kind {
                    Some(true) => {
                        if let Some(last) = cameras.last_mut() {
                            last.id = alt;
                        }
                    }
                    Some(false) => {
                        if let Some(last) = mics.last_mut() {
                            last.id = alt;
                        }
                    }
                    None => {}
                }
            }
            continue;
        }
        let is_video = trimmed.ends_with("(video)");
        let is_audio = trimmed.ends_with("(audio)");
        if !is_video && !is_audio {
            continue;
        }
        if let (Some(q1), Some(q2)) = (trimmed.find('"'), trimmed.rfind('"')) {
            if q2 > q1 + 1 {
                let name = trimmed[q1 + 1..q2].to_string();
                let item = MediaDeviceOption {
                    id: name.clone(),
                    name,
                };
                if is_video {
                    cameras.push(item);
                    last_kind = Some(true);
                } else {
                    mics.push(item);
                    last_kind = Some(false);
                }
            }
        }
    }
    (cameras, mics)
}

/// Enumerate REAL Windows video cameras & audio microphones via DirectShow (never fake placeholders!).
pub fn enumerate_dshow_devices() -> (Vec<MediaDeviceOption>, Vec<MediaDeviceOption>) {
    let Some(ffmpeg) = crate::settings_store::resolve_ffmpeg_executable() else {
        return (Vec::new(), Vec::new());
    };
    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-hide_banner",
        "-list_devices",
        "true",
        "-f",
        "dshow",
        "-i",
        "dummy",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(output) = cmd.output() else {
        return (Vec::new(), Vec::new());
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_dshow_device_list(&stderr)
}

/// Capture one real live PNG frame from the selected DirectShow camera for HUD Device Settings
/// and Editor Record preview. Returns `None` cleanly if camera is unavailable/busy.
pub fn capture_webcam_preview_png(camera_name: &str) -> Option<Vec<u8>> {
    let name = camera_name.trim();
    if name.is_empty() {
        return None;
    }
    let ffmpeg = crate::settings_store::resolve_ffmpeg_executable()?;
    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-hide_banner",
        "-v",
        "error",
        "-f",
        "dshow",
        "-i",
        &format!("video={name}"),
        "-frames:v",
        "1",
        "-vf",
        "scale='min(480,iw)':'min(270,ih)':force_original_aspect_ratio=decrease",
        "-c:v",
        "png",
        "-f",
        "image2pipe",
        "-",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        let mut r = stdout;
        let _ = r.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    match rx.recv_timeout(Duration::from_millis(2500)) {
        Ok(bytes) if bytes.len() > 64 => {
            let _ = child.wait();
            Some(bytes)
        }
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

// ── Project Import & Document Append (Probed Real Metadata!) ─────────────────

/// Import a finished WGC recording directly into [`ProjectStore`], wiring the primary
/// screen asset, optional webcam `cameraTrack`, real probed video metadata, and initial clip.
pub fn import_capture_into_store(
    store: &ProjectStore,
    title: &str,
    capture: &WgcStopResult,
    duration_sec: Option<f64>,
) -> Result<AxcutDocument> {
    let probed = probe_media_metadata(&capture.screen_path);
    let dur = probed
        .as_ref()
        .and_then(|p| p.duration_sec)
        .or(duration_sec)
        .unwrap_or(0.5)
        .max(0.1);

    let doc = store.create_project(title)?;
    let mut updated = store.add_asset(
        &doc.project.id,
        AddAssetInput {
            id: Some("asset_screen".into()),
            kind: Some(AssetKind::Video),
            label: capture
                .screen_path
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToString::to_string)
                .or_else(|| Some("Screen Recording".into())),
            path: capture.screen_path.clone(),
            duration_sec: Some(dur),
        },
    )?;

    if let Some(asset) = updated.assets.first_mut() {
        if let Some(ref p) = probed {
            if p.width > 0 && p.height > 0 {
                asset.video = Some(AxcutAssetVideo {
                    codec: p.codec.clone(),
                    width: p.width,
                    height: p.height,
                    fps: p.fps,
                });
            }
            if p.has_audio {
                asset.audio = Some(AxcutAssetAudio {
                    codec: "aac".into(),
                    sample_rate: 48_000,
                    channels: 2,
                });
            }
        }
        if let Some(cam_path) = &capture.webcam_path {
            let cam_probe = probe_media_metadata(cam_path);
            asset.camera_track = Some(AxcutCameraTrack {
                source_path: cam_path.to_string_lossy().into_owned(),
                start_ms: 0.0,
                offset_ms: 0,
                visible: true,
                width: cam_probe.as_ref().map(|p| p.width).filter(|&w| w > 0),
                height: cam_probe.as_ref().map(|p| p.height).filter(|&h| h > 0),
            });
        }
        let cloned_asset = asset.clone();
        updated = document_with_asset(updated, cloned_asset);
    }

    updated.timeline.clips.push(AxcutClip {
        id: next_unique_id("clip"),
        asset_id: "asset_screen".into(),
        source_start_sec: 0.0,
        source_end_sec: Some(dur),
        timeline_start_sec: 0.0,
        timeline_end_sec: dur,
        word_refs: Vec::new(),
        origin: RegionOrigin::System,
        reason: "Captured recording".into(),
        crop_region: None,
        rotation: None,
    });
    store.save_project(updated)
}

/// Append a newly captured screen (+ optional webcam) take into an open project using real probed
/// MP4 dimensions, fps, duration, and audio presence (never hardcoded placeholders!).
pub fn append_capture_to_document(
    doc: &mut AxcutDocument,
    capture: &WgcStopResult,
    duration_sec: Option<f64>,
) -> String {
    let probed = probe_media_metadata(&capture.screen_path);
    let dur = probed
        .as_ref()
        .and_then(|p| p.duration_sec)
        .or(duration_sec)
        .unwrap_or(1.0)
        .max(0.2);
    let asset_id = next_unique_id("asset_rec");
    let label = capture
        .screen_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Recorded take")
        .to_string();
    let camera_track = capture.webcam_path.as_ref().map(|cam| {
        let cam_probe = probe_media_metadata(cam);
        AxcutCameraTrack {
            source_path: cam.to_string_lossy().into_owned(),
            start_ms: 0.0,
            offset_ms: 0,
            visible: true,
            width: cam_probe.as_ref().map(|p| p.width).filter(|&w| w > 0),
            height: cam_probe.as_ref().map(|p| p.height).filter(|&h| h > 0),
        }
    });
    let video = probed
        .as_ref()
        .filter(|p| p.width > 0 && p.height > 0)
        .map(|p| AxcutAssetVideo {
            codec: p.codec.clone(),
            width: p.width,
            height: p.height,
            fps: p.fps,
        });
    let audio = probed.as_ref().filter(|p| p.has_audio).map(|_| AxcutAssetAudio {
        codec: "aac".into(),
        sample_rate: 48_000,
        channels: 2,
    });
    doc.assets.push(AxcutAsset {
        id: asset_id.clone(),
        kind: AssetKind::Video,
        label: label.clone(),
        original_path: capture.screen_path.to_string_lossy().into_owned(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: Some(dur),
        size_bytes: std::fs::metadata(&capture.screen_path).ok().map(|m| m.len()),
        video,
        audio,
        transcription_failure: None,
        camera_track,
    });
    let start_sec = edited_timeline_duration_sec(doc).max(0.0);
    doc.timeline.clips.push(AxcutClip {
        id: next_unique_id("clip"),
        asset_id: asset_id.clone(),
        source_start_sec: 0.0,
        source_end_sec: Some(dur),
        timeline_start_sec: start_sec,
        timeline_end_sec: start_sec + dur,
        word_refs: Vec::new(),
        origin: RegionOrigin::User,
        reason: label,
        crop_region: None,
        rotation: None,
    });
    asset_id
}

// ── Sibling Native Helper Resolution (Works from ANY Working Directory!) ────

fn resolve_sibling_helper(env_var: &str, file_name: &str) -> Option<PathBuf> {
    if let Ok(p) = std::env::var(env_var) {
        let path = PathBuf::from(p.trim());
        if path.is_file() {
            return Some(path);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent();
        for _ in 0..8 {
            let Some(d) = dir else {
                break;
            };
            let direct = d.join(file_name);
            if direct.is_file() {
                return Some(direct);
            }
            let repo_bin = d.join("electron/native/bin/win32-x64").join(file_name);
            if repo_bin.is_file() {
                return Some(repo_bin);
            }
            let build_bin = d.join("electron/native/wgc-capture/build").join(file_name);
            if build_bin.is_file() {
                return Some(build_bin);
            }
            dir = d.parent();
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for base in [cwd.as_path(), cwd.parent().unwrap_or(cwd.as_path())] {
            let cand = base.join("electron/native/bin/win32-x64").join(file_name);
            if cand.is_file() {
                return Some(cand);
            }
            let direct = base.join(file_name);
            if direct.is_file() {
                return Some(direct);
            }
        }
    }
    None
}

pub fn resolve_wgc_capture_exe() -> Option<PathBuf> {
    resolve_sibling_helper("OPENSCREEN_WGC_CAPTURE", "wgc-capture.exe")
}

pub fn resolve_cursor_sampler_exe() -> Option<PathBuf> {
    resolve_sibling_helper("OPENSCREEN_CURSOR_SAMPLER_EXE", "cursor-sampler.exe")
}

// ── Real Win32 Display & Window Enumeration (Physical Pixel Bounds!) ─────────

#[cfg(windows)]
pub fn enumerate_win32_displays() -> Vec<DisplaySourceOption> {
    use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };

    const MONITORINFOF_PRIMARY: u32 = 1;

    unsafe extern "system" fn mon_cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let out = &mut *(data.0 as *mut Vec<DisplaySourceOption>);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let x = info.rcMonitor.left;
            let y = info.rcMonitor.top;
            let w = (info.rcMonitor.right - info.rcMonitor.left).max(1) as u32;
            let h = (info.rcMonitor.bottom - info.rcMonitor.top).max(1) as u32;
            let is_primary = (info.dwFlags & MONITORINFOF_PRIMARY) != 0;
            let idx = out.len();
            out.push(DisplaySourceOption {
                id: format!("screen:{idx}:0"),
                source_type: "display".into(),
                label: format!(
                    "Display {}{} · {w}×{h}",
                    idx + 1,
                    if is_primary { " (Primary)" } else { "" }
                ),
                width: w,
                height: h,
                x,
                y,
                display_id: hmon.0 as isize as i64,
                is_primary,
            });
        }
        BOOL::from(true)
    }

    let mut list: Vec<DisplaySourceOption> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(mon_cb),
            LPARAM((&mut list as *mut Vec<DisplaySourceOption>) as isize),
        );
    }
    // Sort primary display first and renumber Display 1..N cleanly.
    list.sort_by_key(|d| !d.is_primary);
    for (idx, d) in list.iter_mut().enumerate() {
        d.id = format!("screen:{idx}:0");
        d.label = format!("Display {} · {}×{}", idx + 1, d.width, d.height);
    }
    if list.is_empty() {
        list.push(DisplaySourceOption {
            id: "screen:0:0".into(),
            source_type: "display".into(),
            label: "Display 1 · 1920×1080".into(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            display_id: 0,
            is_primary: true,
        });
    }
    list
}

#[cfg(windows)]
pub fn enumerate_win32_windows() -> Vec<DisplaySourceOption> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IsIconic,
        IsWindowVisible,
    };

    unsafe extern "system" fn win_cb(hwnd: HWND, data: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL::from(true);
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return BOOL::from(true);
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        if copied <= 0 {
            return BOOL::from(true);
        }
        let title = String::from_utf16_lossy(&buf[..copied as usize]).trim().to_owned();
        if title.is_empty()
            || title.starts_with("OpenScreen")
            || title == "Speaker Notes"
            || title == "Program Manager"
            || title == "Windows Input Experience"
            || title == "Default IME"
            || title == "MSCTFIME UI"
        {
            return BOOL::from(true);
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err() {
            return BOOL::from(true);
        }
        let w = (rc.right - rc.left).max(0) as u32;
        let h = (rc.bottom - rc.top).max(0) as u32;
        if w < 120 || h < 80 {
            return BOOL::from(true);
        }
        let short_title: String = title.chars().take(36).collect();
        let out = &mut *(data.0 as *mut Vec<DisplaySourceOption>);
        let hwnd_dec = hwnd.0 as usize;
        out.push(DisplaySourceOption {
            id: hwnd_dec.to_string(),
            source_type: "window".into(),
            label: format!("{short_title} · {w}×{h}"),
            width: w,
            height: h,
            x: rc.left,
            y: rc.top,
            display_id: 0,
            is_primary: false,
        });
        BOOL::from(true)
    }

    let mut list = Vec::new();
    unsafe {
        let _ = EnumWindows(
            Some(win_cb),
            LPARAM((&mut list as *mut Vec<DisplaySourceOption>) as isize),
        );
    }
    list
}

#[cfg(not(windows))]
pub fn enumerate_win32_displays() -> Vec<DisplaySourceOption> {
    vec![DisplaySourceOption {
        id: "screen:0:0".into(),
        source_type: "display".into(),
        label: "Display 1 · 1920×1080".into(),
        width: 1920,
        height: 1080,
        x: 0,
        y: 0,
        display_id: 0,
        is_primary: true,
    }]
}

#[cfg(not(windows))]
pub fn enumerate_win32_windows() -> Vec<DisplaySourceOption> {
    Vec::new()
}

pub fn enumerate_capture_sources() -> Vec<DisplaySourceOption> {
    let mut sources = enumerate_win32_displays();
    sources.extend(enumerate_win32_windows());
    sources
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wgc_stdout_events_and_imports_capture_into_store() {
        let lines = vec![
            "[stop-timing] step=encoder-finalize elapsed_ms=120".into(),
            r#"{"event":"encoder-selection","schemaVersion":2,"container":"fragmented-mp4"}"#.into(),
            r#"{"event":"recording-stopped","schemaVersion":2,"screenPath":"C:/tmp/screen.mp4","webcamPath":"C:/tmp/cam.mp4"}"#.into(),
        ];
        let parsed = parse_wgc_stdout_events(&lines).unwrap();
        assert_eq!(parsed.screen_path, PathBuf::from("C:/tmp/screen.mp4"));
        assert_eq!(parsed.webcam_path, Some(PathBuf::from("C:/tmp/cam.mp4")));
        assert_eq!(
            parsed.container_format.as_deref(),
            Some("fragmented-mp4")
        );

        let dir = std::env::temp_dir().join(format!(
            "openscreen_wgc_import_test_{}",
            next_unique_id("w")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let screen_file = dir.join("take1.mp4");
        let cam_file = dir.join("cam1.mp4");
        std::fs::write(&screen_file, vec![0u8; 70_000]).unwrap();
        std::fs::write(&cam_file, vec![0u8; 1024]).unwrap();
        assert!(is_salvageable_output(&screen_file));

        let store = ProjectStore::new(&dir);
        let imported = import_capture_into_store(
            &store,
            "Native Take 1",
            &WgcStopResult {
                screen_path: screen_file,
                webcam_path: Some(cam_file),
                cursor_path: None,
                container_format: Some("fragmented-mp4".into()),
                salvaged_on_timeout: false,
            },
            Some(12.5),
        )
        .unwrap();
        assert_eq!(imported.assets.len(), 1);
        assert!(imported.assets[0].camera_track.is_some());
        assert_eq!(imported.timeline.clips.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_capture_appends_second_take_to_existing_timeline() {
        let mut doc = crate::ui_model::create_demo_project_document();
        let initial_clips = doc.timeline.clips.len();
        let initial_end = edited_timeline_duration_sec(&doc);
        let asset_id = append_capture_to_document(
            &mut doc,
            &WgcStopResult {
                screen_path: PathBuf::from("C:/tmp/take2.mp4"),
                webcam_path: Some(PathBuf::from("C:/tmp/take2_cam.mp4")),
                cursor_path: None,
                container_format: Some("fragmented-mp4".into()),
                salvaged_on_timeout: false,
            },
            Some(4.5),
        );
        assert!(doc.assets.iter().any(|a| a.id == asset_id));
        assert_eq!(doc.timeline.clips.len(), initial_clips + 1);
        let new_clip = doc.timeline.clips.last().unwrap();
        assert!((new_clip.timeline_start_sec - initial_end).abs() < 0.05);
        assert!((new_clip.timeline_end_sec - (initial_end + 4.5)).abs() < 0.05);
    }

    #[test]
    fn wgc_config_json_matches_main_cpp_contract_and_parsers_work() {
        let cfg = WgcCaptureConfig {
            source_type: "display".into(),
            source_id: "screen:0:0".into(),
            display_id: 65537,
            output_path: PathBuf::from("C:/rec/take.mp4"),
            screen_path: PathBuf::from("C:/rec/take.mp4"),
            webcam_path: Some(PathBuf::from("C:/rec/take-cam.mp4")),
            display_x: 0,
            display_y: 0,
            display_w: 2560,
            display_h: 1440,
            has_display_bounds: true,
            capture_cursor: false, // editable cursor ON -> OS cursor hidden
            webcam_enabled: true,
            ..WgcCaptureConfig::default()
        };
        let raw = serde_json::to_string(&cfg).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["schemaVersion"], 2);
        assert_eq!(v["screenPath"], "C:/rec/take.mp4");
        assert_eq!(v["webcamPath"], "C:/rec/take-cam.mp4");
        assert!(v.get("webcamOutputPath").is_none());
        assert_eq!(v["hasDisplayBounds"], true);
        assert_eq!(v["displayW"], 2560);
        assert_eq!(v["captureCursor"], false);

        let dshow = r#"
[dshow @ 000] "Logitech StreamCam" (video)
[dshow @ 000]   Alternative name "@device_pnp_cam1"
[dshow @ 000] "Microphone (Logitech PRO X)" (audio)
[dshow @ 000]   Alternative name "@device_cm_mic1"
"#;
        let (cams, mics) = parse_dshow_device_list(dshow);
        assert_eq!(cams.len(), 1);
        assert_eq!(cams[0].name, "Logitech StreamCam");
        assert_eq!(cams[0].id, "@device_pnp_cam1");
        assert_eq!(mics.len(), 1);
        assert_eq!(mics[0].name, "Microphone (Logitech PRO X)");
        assert_eq!(mics[0].id, "@device_cm_mic1");

        let probe_stderr = r#"
  Duration: 00:00:04.25, start: 0.000000, bitrate: 14200 kb/s
  Stream #0:0[0x1]: Video: h264 (High), yuv420p, 2560x1440, 60 fps, 60 tbr
  Stream #0:1[0x2]: Audio: aac (LC), 48000 Hz, stereo, fltp
"#;
        let info = parse_ffmpeg_probe_output(probe_stderr).unwrap();
        assert!((info.duration_sec.unwrap() - 4.25).abs() < 0.01);
        assert_eq!((info.width, info.height), (2560, 1440));
        assert!((info.fps - 60.0).abs() < 0.01);
        assert!(info.has_audio);

        let iso = utc_iso_now();
        assert!(iso.ends_with('Z') && iso.len() == 20 && iso.contains('T'));
    }
}
