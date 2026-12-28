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

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

#[cfg(test)]
use openscreen_core::audio_live::raw_timeline_duration_sec;
use openscreen_core::document::{
    AssetKind, AxcutAssetAudio, AxcutAssetVideo, AxcutCameraTrack, AxcutClip,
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
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub webcam_preview_shm_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub webcam_preview_event_name: String,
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
    #[serde(default)]
    pub capture_aec_reference: bool,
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
            webcam_preview_shm_name: String::new(),
            webcam_preview_event_name: String::new(),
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
            capture_aec_reference: false,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_loss: Option<WgcAudioLoss>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WgcAudioLoss {
    Microphone,
    SystemAudio,
    Both,
}

impl WgcStopResult {
    /// The helper reports loss on stderr, independently of the final stdout event.
    fn read_audio_warnings(&mut self, diagnostics: &[String]) {
        for line in diagnostics.iter().filter(|s| s.contains("wasapi-audio-lost")) {
            let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if event["event"] != "warning" || event["code"] != "wasapi-audio-lost" {
                continue;
            }
            let source = match event["source"].as_str() {
                Some("microphone") => WgcAudioLoss::Microphone,
                Some("system-audio") => WgcAudioLoss::SystemAudio,
                _ => continue,
            };
            self.audio_loss = Some(match self.audio_loss {
                Some(previous) if previous != source => WgcAudioLoss::Both,
                _ => source,
            });
        }
    }

    pub fn studio_status(&self, locale: &str) -> String {
        let Some(loss) = self.audio_loss else {
            return if self.salvaged_on_timeout {
                "Recording salvaged and opened in Studio".into()
            } else {
                "Recording saved and opened in Studio".into()
            };
        };
        // Keep the warning within the editor's 280 px status banner.
        let fr = locale.starts_with("fr");
        let saved = match (fr, self.salvaged_on_timeout) {
            (true, true) => "Prise récupérée",
            (true, false) => "Prise enregistrée",
            (false, true) => "Recording recovered",
            (false, false) => "Recording saved",
        };
        let warning = match (fr, loss) {
            (true, WgcAudioLoss::Microphone) => "micro interrompu",
            (true, WgcAudioLoss::SystemAudio) => "son système interrompu",
            (true, WgcAudioLoss::Both) => "micro et son interrompus",
            (false, WgcAudioLoss::Microphone) => "mic cut out",
            (false, WgcAudioLoss::SystemAudio) => "system audio cut out",
            (false, WgcAudioLoss::Both) => "mic and audio cut out",
        };
        format!("{saved} · {warning}")
    }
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
                        audio_loss: None,
                    });
                }
            }
        }
    }
    None
}

/// Removes a take's video and every file recorded next to it.
pub fn delete_take(screen_path: &Path, webcam_path: Option<&Path>) {
    let _ = std::fs::remove_file(screen_path);
    for sidecar in ["cursor.json", "session.json", "markers.json", "keys.json"] {
        let _ = std::fs::remove_file(format!("{}.{sidecar}", screen_path.display()));
    }
    for sound in openscreen_app::take_sounds::files(screen_path) {
        let _ = std::fs::remove_file(sound);
    }
    if let Some(cam) = webcam_path {
        let _ = std::fs::remove_file(cam);
    }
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
    paused_started_at: Option<Instant>,
    total_paused: Duration,
    pause_ranges: Vec<(Instant, Instant)>,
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
                                            audio_loss: None,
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
                for bytes in reader.split(b'\n').map_while(Result::ok) {
                    if let Ok(mut g) = lines_err.lock() {
                        // A non-UTF-8 device diagnostic must not stop pipe draining.
                        g.push(String::from_utf8_lossy(&bytes).trim_end().to_owned());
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
            let lines = stderr_lines.lock().map(|v| v.clone()).unwrap_or_default();
            return Err(format_wgc_start_failure(&status_desc, &lines));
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
            paused_started_at: None,
            total_paused: Duration::ZERO,
            pause_ranges: Vec::new(),
        })
    }

    pub fn config(&self) -> &WgcCaptureConfig {
        &self.config
    }

    pub fn capture_timing(&self) -> CaptureTiming {
        let end = Instant::now();
        let mut pauses = self.pause_ranges.clone();
        if let Some(start) = self.paused_started_at {
            pauses.push((start, end));
        }
        CaptureTiming {
            start: self.recording_started_at,
            end,
            pauses,
        }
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
                let lines = self
                    .stderr_lines
                    .lock()
                    .map(|v| v.clone())
                    .unwrap_or_default();
                if is_windows_microphone_blocked_stderr(&lines) {
                    return Some(WindowsMicrophoneBlockedError.to_string());
                }
                let err_tail = select_stderr_error_tail(&lines);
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
        }
        Ok(())
    }

    pub fn resume(&mut self) -> Result<()> {
        if let Some(start) = self.paused_started_at {
            self.send_command("resume")?;
            let end = Instant::now();
            self.paused_started_at = None;
            self.total_paused += end.duration_since(start);
            self.pause_ranges.push((start, end));
        }
        Ok(())
    }

    fn shutdown_child_gracefully(&mut self, max_wait: Duration) {
        let _ = self.send_command("stop");
        let _ = self.child.stdin.take();
        let deadline = Instant::now() + max_wait;
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if let Some(h) = self.stdout_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }
    }

    /// Gracefully stop/cancel `wgc-capture.exe` (waiting up to 2s so cover windows & handles clean up)
    /// and remove partial/0-byte output files (`F3-1`, `F3-3`).
    pub fn cancel(mut self) {
        self.shutdown_child_gracefully(Duration::from_secs(2));
        delete_take(&self.config.screen_path, self.config.webcam_path.as_deref());
    }

    /// Gracefully request `stop` (+ close stdin EOF backstop) and wait up to 60s for
    /// `recording-stopped`, salvaging fragmented MP4 >= 64 KiB if a slow driver exceeds budget.
    pub fn stop(self, timeout: Option<Duration>) -> Result<WgcStopResult> {
        let diagnostics = Arc::clone(&self.stderr_lines);
        let mut result = self.finalize(timeout)?;
        // Finalization joins both drain threads for normal and salvaged takes.
        if let Ok(lines) = diagnostics.lock() {
            result.read_audio_warnings(&lines);
        }
        Ok(result)
    }

    fn finalize(mut self, timeout: Option<Duration>) -> Result<WgcStopResult> {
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
                    audio_loss: None,
                });
            }
        }

        if is_salvageable_output(&self.config.screen_path) {
            return Ok(WgcStopResult {
                screen_path: self.config.screen_path.clone(),
                webcam_path: self.config.webcam_path.clone().filter(|p| p.is_file()),
                cursor_path: None,
                container_format: Some(NATIVE_WINDOWS_FRAGMENTED_CONTAINER.into()),
                salvaged_on_timeout: true,
                audio_loss: None,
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

impl Drop for WgcCaptureProcess {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            self.shutdown_child_gracefully(Duration::from_secs(2));
        }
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
    x: f64,
    #[serde(default)]
    y: f64,
    #[serde(default)]
    visible: bool,
    #[serde(default)]
    handle: Option<String>,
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
    #[serde(default)]
    vk: u32,
    #[serde(default)]
    modifiers: u8,
    #[serde(default)]
    extended: bool,
    #[serde(default)]
    pressed_at_ms: Option<u64>,
    #[serde(default)]
    secure_input: bool,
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
    asset_id: Option<String>,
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

/// Cursor input, video start/stop and pauses share the same monotonic clock.
/// The helper's wall clock can jump or slew while a guest OS synchronizes time.
pub struct CaptureTiming {
    start: Instant,
    end: Instant,
    pauses: Vec<(Instant, Instant)>,
}

impl CaptureTiming {
    fn playback_ms(&self, at: Instant) -> Option<f64> {
        if at < self.start || at >= self.end {
            return None;
        }
        let mut elapsed = at.duration_since(self.start);
        for &(start, end) in &self.pauses {
            if at < start {
                break;
            }
            if at < end {
                return None;
            }
            elapsed = elapsed.saturating_sub(end.duration_since(start));
        }
        Some(elapsed.as_secs_f64() * 1000.0)
    }
}

#[derive(Default)]
struct CursorAccumulator {
    samples: Vec<(Instant, SavedCursorSample)>,
    assets: BTreeMap<String, SavedCursorAsset>,
    key_events: Vec<(Instant, u16, u8, bool, Option<u64>, bool)>,
}

impl CursorAccumulator {
    fn into_recording(self, timing: &CaptureTiming) -> SavedCursorRecordingFile {
        // The compositor defaults to a visible arrow before the first sample.
        // Carry the actual state at frame zero without replaying the Record click.
        let mut samples = Vec::with_capacity(self.samples.len());
        let mut initial = None;
        for (at, mut sample) in self.samples {
            if at < timing.start {
                initial = Some(sample);
                continue;
            }
            if let Some(time_ms) = timing.playback_ms(at) {
                if let Some(mut state) = initial.take() {
                    if time_ms > 0.0 {
                        state.time_ms = 0.0;
                        state.interaction_type = "move".into();
                        samples.push(state);
                    }
                }
                sample.time_ms = time_ms;
                samples.push(sample);
            }
        }
        SavedCursorRecordingFile {
            version: 2,
            provider: if self.assets.is_empty() { "none" } else { "native" }.into(),
            samples,
            assets: self.assets.into_values().collect(),
        }
    }
}

pub struct CursorSamplerSession {
    child: Child,
    acc: Arc<Mutex<CursorAccumulator>>,
    reader_thread: Option<JoinHandle<()>>,
    write_cursor: bool,
    write_keys: bool,
}

impl CursorSamplerSession {
    /// Spawn `cursor-sampler.exe 16 [windowHandle]` and wait up to 5s for `{"type":"ready"}`.
    pub fn spawn(
        exe_path: &Path,
        fallback_bounds: (i32, i32, u32, u32),
        window_handle: Option<&str>,
    ) -> Result<Self> {
        Self::spawn_with_options(exe_path, fallback_bounds, window_handle, true, false, None)
    }

    /// Spawn `cursor-sampler.exe 16 [windowHandle] [--keys]` supporting both cursor+keys and
    /// keys-only (system cursor mode, PR #1633) sessions, plus an optional live keystroke label callback.
    pub fn spawn_with_options(
        exe_path: &Path,
        fallback_bounds: (i32, i32, u32, u32),
        window_handle: Option<&str>,
        write_cursor: bool,
        capture_keys: bool,
        on_live_key: Option<Arc<dyn Fn(String) + Send + Sync>>,
    ) -> Result<Self> {
        let mut cmd = Command::new(exe_path);
        cmd.arg("16");
        if let Some(hwnd) = window_handle {
            if !hwnd.trim().is_empty() {
                cmd.arg(hwnd);
            }
        }
        if capture_keys {
            cmd.arg("--keys");
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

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
                for line in reader.lines().map_while(Result::ok) {
                    let trimmed = line.trim();
                    if !trimmed.starts_with('{') {
                        continue;
                    }
                    let received_at = Instant::now();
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
                    if ev.ev_type == "key" {
                        if capture_keys {
                            let vk = ev.vk as u16;
                            if let Ok(mut guard) = acc_c.lock() {
                                if guard.key_events.len() < 20_000 {
                                    guard.key_events.push((
                                        received_at,
                                        vk,
                                        ev.modifiers,
                                        ev.extended,
                                        ev.pressed_at_ms,
                                        ev.secure_input,
                                    ));
                                }
                            }
                            if let Some(ref cb) = on_live_key {
                                if let Some(sanitized) =
                                    openscreen_core::keystrokes::sanitize_keystroke_event(
                                        0,
                                        vk,
                                        ev.modifiers,
                                        ev.secure_input,
                                        false,
                                        false,
                                    )
                                {
                                    cb(sanitized.label);
                                }
                            }
                        }
                        continue;
                    }
                    if ev.ev_type != "sample" || !write_cursor {
                        continue;
                    }
                    if !ready_sent {
                        ready_sent = true;
                        let _ = ready_tx.send(true);
                    }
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
                            let sample = SavedCursorSample {
                                time_ms: 0.0,
                                cx,
                                cy,
                                asset_id: ev.handle,
                                visible: ev.visible && within,
                                cursor_type: ev.cursor_type,
                                interaction_type: interaction.into(),
                            };
                            guard.samples.push((received_at, sample));
                        }
                    }
                }
            })
        });

        let _ = ready_rx.recv_timeout(Duration::from_secs(5));
        Ok(Self {
            child,
            acc,
            reader_thread,
            write_cursor,
            write_keys: capture_keys,
        })
    }

    pub fn cancel(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(h) = self.reader_thread.take() {
            let _ = h.join();
        }
    }

    /// Discard samples outside the take, including encoder shutdown and pauses.
    /// Also writes sanitized `<screen_path>.keys.json` when keystroke capture was enabled (PR #1633).
    pub fn stop_and_write(
        mut self,
        screen_path: &Path,
        timing: &CaptureTiming,
    ) -> Result<Option<PathBuf>> {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(h) = self.reader_thread.take() {
            let _ = h.join();
        }

        let mut guard = self.acc.lock().map_err(|_| anyhow::anyhow!("cursor lock poisoned"))?;
        let taken = std::mem::take(&mut *guard);
        let raw_keys = taken.key_events.clone();

        if self.write_keys && !raw_keys.is_empty() {
            let mut ks_events = Vec::new();
            for (at, vk, mods, _ext, _pressed, secure) in raw_keys {
                if let Some(ms) = timing.playback_ms(at) {
                    if let Some(ev) = openscreen_core::keystrokes::sanitize_keystroke_event(
                        ms.round().max(0.0) as u64,
                        vk,
                        mods,
                        secure,
                        false,
                        false,
                    ) {
                        ks_events.push(ev);
                    }
                }
            }
            if !ks_events.is_empty() {
                let track = openscreen_core::keystrokes::KeystrokeTrack {
                    version: openscreen_core::keystrokes::KEYSTROKES_SIDECAR_VERSION,
                    platform: "windows".into(),
                    events: ks_events,
                };
                let _ = openscreen_core::keystrokes::write_keystrokes_sidecar(screen_path, &track);
            }
        }

        if self.write_cursor {
            let sidecar_path = PathBuf::from(format!("{}.cursor.json", screen_path.display()));
            let file_obj = taken.into_recording(timing);
            let bytes = serde_json::to_vec(&file_obj)?;
            std::fs::write(&sidecar_path, bytes)?;
            Ok(Some(sidecar_path))
        } else {
            Ok(None)
        }
    }
}

// ── Real FFmpeg Media Probing & DirectShow Hardware Enumeration ──────────────

pub use openscreen_app::media_probe::{
    parse_ffmpeg_probe_output, probe_media_metadata, ProbedMediaInfo,
};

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
                    clsid: String::new(),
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

/// Native zero-`ffmpeg.exe` Windows device enumeration:
/// - Cameras via Media Foundation (`MFEnumDeviceSources(VIDCAP)`) merged with DirectShow
///   (`ICreateDevEnum(CLSID_VideoInputDeviceCategory)`) so virtual cameras (OBS Virtual Camera,
///   NVIDIA Broadcast) appear AND carry their exact `clsid` for `wgc-capture.exe`.
/// - Microphones via WASAPI (`IMMDeviceEnumerator::EnumAudioEndpoints(eCapture)`), providing
///   exact WASAPI endpoint IDs and friendly names (`< 10 ms`, zero subprocesses!).
#[cfg(windows)]
pub fn enumerate_native_devices() -> (Vec<MediaDeviceOption>, Vec<MediaDeviceOption>) {
    use windows::core::{Interface, BSTR, GUID, PCWSTR, PROPVARIANT, VARIANT};
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::{
        eCapture, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::Media::DirectShow::ICreateDevEnum;
    use windows::Win32::Media::MediaFoundation::{
        IMFActivate, IMFAttributes, MFCreateAttributes, MFEnumDeviceSources, MFShutdown, MFStartup,
        MFSTARTUP_NOSOCKET, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_VERSION,
    };
    use windows::Win32::System::Com::StructuredStorage::IPropertyBag;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IEnumMoniker, IMoniker,
        CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, STGM_READ,
    };

    const CLSID_SYSTEM_DEVICE_ENUM: GUID =
        GUID::from_u128(0x62be5d10_60eb_11d0_bd3b_00a0c911ce86);
    const CLSID_VIDEO_INPUT_DEVICE_CATEGORY: GUID =
        GUID::from_u128(0x860bb310_5d01_11d0_bd3b_00a0c911ce86);

    unsafe fn mf_str(attrs: &IMFAttributes, key: &windows::core::GUID) -> Option<String> {
        let len = attrs.GetStringLength(key).ok()? as usize;
        if len == 0 {
            return None;
        }
        let mut buf = vec![0_u16; len + 1];
        let mut out_len = 0_u32;
        attrs.GetString(key, &mut buf, Some(&mut out_len)).ok()?;
        let take = (out_len as usize).min(len);
        Some(String::from_utf16_lossy(&buf[..take]).trim().to_string())
    }

    unsafe fn read_prop_bag_string(bag: &IPropertyBag, key: &str) -> Option<String> {
        let wide: Vec<u16> = key.encode_utf16().chain(std::iter::once(0)).collect();
        let mut var = VARIANT::default();
        bag.Read(PCWSTR(wide.as_ptr()), &mut var, None).ok()?;
        let text = BSTR::try_from(&var)
            .map(|b| b.to_string())
            .unwrap_or_else(|_| var.to_string());
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    let mut cameras: Vec<MediaDeviceOption> = Vec::new();
    let mut mics: Vec<MediaDeviceOption> = Vec::new();

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);

        // 1. Media Foundation Video Capture devices (physical UVC + FrameServer cameras)
        if MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok() {
            let mut attrs = None;
            if MFCreateAttributes(&mut attrs, 1).is_ok() {
                if let Some(attrs) = attrs {
                    if attrs
                        .SetGUID(
                            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
                        )
                        .is_ok()
                    {
                        let mut ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
                        let mut count = 0_u32;
                        if MFEnumDeviceSources(&attrs, &mut ptr, &mut count).is_ok()
                            && !ptr.is_null()
                        {
                            let slice = std::slice::from_raw_parts_mut(ptr, count as usize);
                            for item in slice.iter_mut() {
                                if let Some(act) = item.take() {
                                    if let Ok(a) = act.cast::<IMFAttributes>() {
                                        let name = mf_str(&a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)
                                            .unwrap_or_default();
                                        let sym = mf_str(
                                            &a,
                                            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                                        )
                                        .unwrap_or_else(|| name.clone());
                                        if !name.is_empty() {
                                            cameras.push(MediaDeviceOption {
                                                id: sym,
                                                name,
                                                clsid: String::new(),
                                            });
                                        }
                                    }
                                }
                            }
                            CoTaskMemFree(Some(ptr.cast()));
                        }
                    }
                }
            }
            let _ = MFShutdown();
        }

        // 2. DirectShow Video Capture devices (populates `clsid` & discovers OBS/NVIDIA Broadcast)
        if let Ok(dev_enum) = CoCreateInstance::<_, ICreateDevEnum>(
            &CLSID_SYSTEM_DEVICE_ENUM,
            None,
            CLSCTX_INPROC_SERVER,
        ) {
            let mut moniker_enum: Option<IEnumMoniker> = None;
            if dev_enum
                .CreateClassEnumerator(&CLSID_VIDEO_INPUT_DEVICE_CATEGORY, &mut moniker_enum, 0)
                .is_ok()
            {
                if let Some(en) = moniker_enum {
                    loop {
                        let mut arr: [Option<IMoniker>; 1] = [None];
                        let mut fetched = 0_u32;
                        let hr = en.Next(&mut arr, Some(&mut fetched));
                        if hr.is_err() || fetched == 0 {
                            break;
                        }
                        if let Some(moniker) = arr[0].take() {
                            if let Ok(bag) = moniker.BindToStorage::<_, _, IPropertyBag>(None, None)
                            {
                                let friendly =
                                    read_prop_bag_string(&bag, "FriendlyName").unwrap_or_default();
                                let dev_path =
                                    read_prop_bag_string(&bag, "DevicePath").unwrap_or_default();
                                let clsid =
                                    read_prop_bag_string(&bag, "CLSID").unwrap_or_default();
                                if !friendly.is_empty() {
                                    if let Some(existing) = cameras.iter_mut().find(|c| {
                                        c.name.eq_ignore_ascii_case(&friendly)
                                            || (!dev_path.is_empty()
                                                && c.id.eq_ignore_ascii_case(&dev_path))
                                    }) {
                                        if existing.clsid.is_empty() && !clsid.is_empty() {
                                            existing.clsid = clsid;
                                        }
                                    } else {
                                        cameras.push(MediaDeviceOption {
                                            id: if dev_path.is_empty() {
                                                friendly.clone()
                                            } else {
                                                dev_path
                                            },
                                            name: friendly,
                                            clsid,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // 3. WASAPI Active Audio Capture Endpoints (exact endpoint IDs + friendly names).
        // Query `GetDefaultAudioEndpoint(eCapture, eConsole)` first so index 0 is ALWAYS
        // `"Default (<friendly_name>)"` with empty `id` (`""` -> `wgc-capture` & WASAPI open
        // Windows' active default mic rather than raw driver index 0).
        if let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        {
            use windows::Win32::Media::Audio::eConsole;
            let default_mic_name = enumerator
                .GetDefaultAudioEndpoint(eCapture, eConsole)
                .ok()
                .and_then(|dev| {
                    dev.OpenPropertyStore(STGM_READ)
                        .ok()
                        .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName).ok())
                        .map(|pv: PROPVARIANT| pv.to_string().trim().to_string())
                })
                .filter(|n| !n.is_empty());

            let mut active_mics: Vec<MediaDeviceOption> = Vec::new();
            if let Ok(coll) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) {
                let count = coll.GetCount().unwrap_or(0);
                for idx in 0..count {
                    if let Ok(dev) = coll.Item(idx) {
                        let id = dev
                            .GetId()
                            .ok()
                            .and_then(|pw| {
                                let s = pw.to_string().ok();
                                CoTaskMemFree(Some(pw.0.cast()));
                                s
                            })
                            .unwrap_or_default();
                        let name = dev
                            .OpenPropertyStore(STGM_READ)
                            .ok()
                            .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName).ok())
                            .map(|pv: PROPVARIANT| pv.to_string())
                            .unwrap_or_default()
                            .trim()
                            .to_string();
                        if !id.is_empty() && !name.is_empty() {
                            active_mics.push(MediaDeviceOption {
                                id,
                                name,
                                clsid: String::new(),
                            });
                        }
                    }
                }
            }
            active_mics.sort_by(|a, b| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
                    .then_with(|| a.id.cmp(&b.id))
            });
            if let Some(def_name) = default_mic_name {
                mics.push(MediaDeviceOption {
                    id: String::new(),
                    name: format!("Default ({def_name})"),
                    clsid: String::new(),
                });
            }
            mics.extend(active_mics);
        }

        CoUninitialize();
    }

    sort_cameras_physical_first(&mut cameras);
    (cameras, mics)
}

#[cfg(not(windows))]
pub fn enumerate_native_devices() -> (Vec<MediaDeviceOption>, Vec<MediaDeviceOption>) {
    (Vec::new(), Vec::new())
}

/// Heuristic identifying common virtual webcam drivers so physical UVC cameras (e.g., Logitech
/// StreamCam, integrated webcams) sort ahead of inactive virtual cameras by default.
pub fn is_virtual_camera_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    if low.is_empty() {
        return true;
    }
    const VIRTUAL_MARKERS: &[&str] = &[
        "vcam",
        "virtual",
        "obs ",
        "obs-camera",
        "broadcast",
        "logi capture",
        "snap camera",
        "manycam",
        "droidcam",
        "iriun",
        "epoccam",
        "camo",
        "xsplit",
        "splitcam",
        "altercam",
        "unity video",
        "prism",
        "ndi",
    ];
    VIRTUAL_MARKERS.iter().any(|m| low.contains(m))
}

/// Stable sort placing physical UVC cameras ahead of virtual cameras so index 0 selects a real
/// hardware camera when present.
pub fn sort_cameras_physical_first(cameras: &mut [MediaDeviceOption]) {
    cameras.sort_by_key(|c| is_virtual_camera_name(&c.name));
}

/// Verify a recorded MP4 (especially `-webcam.mp4`) is non-empty and finalized (`ftyp` + `moov`
/// atom / valid media probe) before attaching it to `cameraTrack` in a project document.
pub fn is_valid_recorded_mp4(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() < 4096 {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    use std::io::{Read, Seek, SeekFrom};
    let mut head = [0_u8; 64];
    let n = f.read(&mut head).unwrap_or(0);
    if n < 12 || !head[..n].windows(4).any(|w| w == b"ftyp") {
        return false;
    }
    if crate::settings_store::resolve_ffmpeg_executable().is_some() {
        return probe_media_metadata(path)
            .is_some_and(|p| p.width > 0 && p.height > 0 && p.duration_sec.unwrap_or(0.0) > 0.05);
    }
    // Fallback without ffmpeg: check for `moov` box in head or tail (fragmented or faststart MP4).
    if head[..n].windows(4).any(|w| w == b"moov") {
        return true;
    }
    let len = meta.len();
    let tail_len = len.min(256 * 1024) as usize;
    let mut buf = vec![0_u8; tail_len];
    if f.seek(SeekFrom::Start(0)).is_ok() {
        let h_read = f.read(&mut buf[..tail_len.min(65536)]).unwrap_or(0);
        if buf[..h_read].windows(4).any(|w| w == b"moov") {
            return true;
        }
    }
    if f.seek(SeekFrom::Start(len.saturating_sub(tail_len as u64))).is_ok() {
        let t_read = f.read(&mut buf).unwrap_or(0);
        if buf[..t_read].windows(4).any(|w| w == b"moov") {
            return true;
        }
    }
    false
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
                ..Default::default()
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
        inserted_speech: None,
        sound: None,
    });
    store.save_project(updated)
}

/// Append a newly captured screen (+ optional webcam) take into an open project using real probed
/// MP4 dimensions, fps, duration, and audio presence (never hardcoded placeholders!).
/// Returns `(asset_id, clip_id)` so callers can select the newly created clip on the timeline.
pub fn append_capture_to_document(
    doc: &mut AxcutDocument,
    capture: &WgcStopResult,
    duration_sec: Option<f64>,
) -> (String, String) {
    let probed = probe_media_metadata(&capture.screen_path);
    let dur = probed
        .as_ref()
        .and_then(|p| p.duration_sec)
        .or(duration_sec)
        .unwrap_or(1.0)
        .max(0.2);
    let camera = capture.webcam_path.as_deref().map(|path| (path, probe_media_metadata(path)));
    openscreen_app::media_probe::append_recording(doc, &capture.screen_path, dur, probed, camera)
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

// ── Live Source Picker Thumbnails & Window App Icons (Win32 GDI / PrintWindow) ─

/// Captured live 320×180 BGRA8 thumbnail + optional 20×20 window app icon for Source Pickers.
#[derive(Clone, Debug)]
pub struct SourceThumbnail {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub icon: Option<(u32, u32, Vec<u8>)>,
}

#[cfg(windows)]
pub fn capture_source_thumbnails(
    sources: &[DisplaySourceOption],
) -> HashMap<String, SourceThumbnail> {
    use std::ffi::c_void;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, SetBrushOrgEx, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, DIB_RGB_COLORS, HALFTONE, SRCCOPY,
    };
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    use windows::Win32::UI::WindowsAndMessaging::{
        DrawIconEx, GetClassLongPtrW, IsIconic, IsWindow, SendMessageTimeoutW, DI_NORMAL,
        GCLP_HICON, GCLP_HICONSM, HICON, ICON_BIG, ICON_SMALL, SMTO_ABORTIFHUNG, WM_GETICON,
    };

    const THUMB_W: i32 = 320;
    const THUMB_H: i32 = 180;
    const ICON_SZ: i32 = 20;

    unsafe fn make_topdown_dib(
        hdc: windows::Win32::Graphics::Gdi::HDC,
        w: i32,
        h: i32,
    ) -> Option<(windows::Win32::Graphics::Gdi::HBITMAP, *mut u8)> {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbm = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if hbm.is_invalid() || bits.is_null() {
            return None;
        }
        Some((hbm, bits as *mut u8))
    }

    unsafe fn extract_window_icon_bgra(hwnd: HWND) -> Option<(u32, u32, Vec<u8>)> {
        let mut hicon_raw: usize = 0;
        for kind in [ICON_SMALL, ICON_BIG] {
            let mut res: usize = 0;
            let ok = SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(kind as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                40,
                Some(&mut res),
            );
            if ok.0 != 0 && res != 0 {
                hicon_raw = res;
                break;
            }
        }
        if hicon_raw == 0 {
            hicon_raw = GetClassLongPtrW(hwnd, GCLP_HICONSM);
        }
        if hicon_raw == 0 {
            hicon_raw = GetClassLongPtrW(hwnd, GCLP_HICON);
        }
        if hicon_raw == 0 {
            return None;
        }
        let hicon = HICON(hicon_raw as *mut c_void);
        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(screen_dc);
        let out = if let Some((hbm, bits)) = make_topdown_dib(mem_dc, ICON_SZ, ICON_SZ) {
            let old = SelectObject(mem_dc, hbm);
            let total = (ICON_SZ * ICON_SZ * 4) as usize;
            std::ptr::write_bytes(bits, 0, total);
            let drew = DrawIconEx(
                mem_dc,
                0,
                0,
                hicon,
                ICON_SZ,
                ICON_SZ,
                0,
                None,
                DI_NORMAL,
            )
            .is_ok();
            let mut bgra = vec![0_u8; total];
            if drew {
                std::ptr::copy_nonoverlapping(bits, bgra.as_mut_ptr(), total);
            }
            SelectObject(mem_dc, old);
            let _ = DeleteObject(hbm);
            if drew && bgra.iter().any(|&b| b != 0) {
                // Ensure premultiplied RGB <= alpha for D2D1_ALPHA_MODE_PREMULTIPLIED.
                let has_alpha = bgra.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
                for px in bgra.as_chunks_mut::<4>().0 {
                    if !has_alpha {
                        if px[0] != 0 || px[1] != 0 || px[2] != 0 {
                            px[3] = 255;
                        }
                    } else {
                        let a = px[3] as u16;
                        px[0] = ((px[0] as u16 * a) / 255) as u8;
                        px[1] = ((px[1] as u16 * a) / 255) as u8;
                        px[2] = ((px[2] as u16 * a) / 255) as u8;
                    }
                }
                Some((ICON_SZ as u32, ICON_SZ as u32, bgra))
            } else {
                None
            }
        } else {
            None
        };
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
        out
    }

    let mut map = HashMap::new();
    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return map;
        }
        let dst_dc = CreateCompatibleDC(screen_dc);
        if let Some((dst_bm, dst_bits)) = make_topdown_dib(dst_dc, THUMB_W, THUMB_H) {
            let old_dst = SelectObject(dst_dc, dst_bm);
            let _ = SetStretchBltMode(dst_dc, HALFTONE);
            let _ = SetBrushOrgEx(dst_dc, 0, 0, None);
            let thumb_bytes = (THUMB_W * THUMB_H * 4) as usize;

            for src in sources {
                if src.source_type == "display" {
                    let sw = src.width.max(1) as i32;
                    let sh = src.height.max(1) as i32;
                    if StretchBlt(
                        dst_dc,
                        0,
                        0,
                        THUMB_W,
                        THUMB_H,
                        screen_dc,
                        src.x,
                        src.y,
                        sw,
                        sh,
                        SRCCOPY,
                    )
                    .as_bool()
                    {
                        let mut bgra = vec![0_u8; thumb_bytes];
                        std::ptr::copy_nonoverlapping(dst_bits, bgra.as_mut_ptr(), thumb_bytes);
                        for px in bgra.as_chunks_mut::<4>().0 {
                            px[3] = 255;
                        }
                        map.insert(
                            src.id.clone(),
                            SourceThumbnail {
                                width: THUMB_W as u32,
                                height: THUMB_H as u32,
                                bgra,
                                icon: None,
                            },
                        );
                    }
                } else if src.source_type == "window" {
                    let Ok(hwnd_val) = src.id.parse::<usize>() else {
                        continue;
                    };
                    let hwnd = HWND(hwnd_val as *mut c_void);
                    if !IsWindow(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                        continue;
                    }
                    let icon = extract_window_icon_bgra(hwnd);
                    let sw = (src.width.clamp(64, 1920)) as i32;
                    let sh = (src.height.clamp(48, 1200)) as i32;
                    let win_dc = CreateCompatibleDC(screen_dc);
                    if let Some((win_bm, _win_bits)) = make_topdown_dib(win_dc, sw, sh) {
                        let old_win = SelectObject(win_dc, win_bm);
                        // PW_RENDERFULLCONTENT = 2 captures hardware-accelerated DWM/DirectComposition windows!
                        let mut printed =
                            PrintWindow(hwnd, win_dc, PRINT_WINDOW_FLAGS(2)).as_bool();
                        if !printed {
                            printed = PrintWindow(hwnd, win_dc, PRINT_WINDOW_FLAGS(0)).as_bool();
                        }
                        if printed
                            && StretchBlt(
                                dst_dc,
                                0,
                                0,
                                THUMB_W,
                                THUMB_H,
                                win_dc,
                                0,
                                0,
                                sw,
                                sh,
                                SRCCOPY,
                            )
                            .as_bool()
                        {
                            let mut bgra = vec![0_u8; thumb_bytes];
                            std::ptr::copy_nonoverlapping(dst_bits, bgra.as_mut_ptr(), thumb_bytes);
                            let non_zero = bgra.iter().take(4096).any(|&b| b != 0)
                                || bgra.iter().skip(thumb_bytes / 2).take(4096).any(|&b| b != 0);
                            if non_zero {
                                for px in bgra.as_chunks_mut::<4>().0 {
                                    px[3] = 255;
                                }
                                map.insert(
                                    src.id.clone(),
                                    SourceThumbnail {
                                        width: THUMB_W as u32,
                                        height: THUMB_H as u32,
                                        bgra,
                                        icon,
                                    },
                                );
                            }
                        }
                        SelectObject(win_dc, old_win);
                        let _ = DeleteObject(win_bm);
                    }
                    let _ = DeleteDC(win_dc);
                }
            }

            SelectObject(dst_dc, old_dst);
            let _ = DeleteObject(dst_bm);
        }
        let _ = DeleteDC(dst_dc);
        let _ = ReleaseDC(None, screen_dc);
    }
    map
}

#[cfg(not(windows))]
pub fn capture_source_thumbnails(
    _sources: &[DisplaySourceOption],
) -> HashMap<String, SourceThumbnail> {
    HashMap::new()
}

// Deterministic click-clustered auto-zoom planner lifted to `openscreen_app::auto_zoom`.
pub use openscreen_app::auto_zoom::{
    plan_auto_zooms_from_cursor_json, plan_auto_zooms_from_cursor_str,
};

/// Windows Settings URI that opens Privacy & security > Microphone directly.
pub const WINDOWS_MIC_PRIVACY_SETTINGS_URL: &str = "ms-settings:privacy-microphone";

/// Returned when `wgc-capture.exe` fails because Windows privacy settings blocked
/// microphone access (`E_ACCESSDENIED` / `hr=0x80070005`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowsMicrophoneBlockedError;

impl std::fmt::Display for WindowsMicrophoneBlockedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(windows_microphone_blocked_message("en"))
    }
}

impl std::error::Error for WindowsMicrophoneBlockedError {}

/// Localized status/banner text when Windows privacy settings refuse the microphone.
pub fn windows_microphone_blocked_message(locale: &str) -> &'static str {
    if locale.starts_with("fr") {
        "Windows bloque le micro. Autorisez-le ou coupez le micro pour enregistrer."
    } else {
        "Windows is blocking the microphone. Allow it, or turn the microphone off to record."
    }
}

/// Localized confirmation prompt offering to open Windows Microphone privacy settings.
pub fn windows_microphone_blocked_prompt(locale: &str) -> &'static str {
    if locale.starts_with("fr") {
        "Windows bloque le micro. Autorisez-le ou coupez le micro pour enregistrer.\n\nOuvrir les paramètres de confidentialité du micro Windows maintenant ?"
    } else {
        "Windows is blocking the microphone. Allow it, or turn the microphone off to record.\n\nOpen Windows Microphone privacy settings now?"
    }
}

/// Localized fallback instructions if `ms-settings:privacy-microphone` fails to launch.
pub fn windows_microphone_settings_failed_message(locale: &str) -> &'static str {
    if locale.starts_with("fr") {
        "Impossible d'ouvrir les paramètres. Dans Windows, allez dans Confidentialité et sécurité > Microphone."
    } else {
        "Could not open the settings. In Windows, go to Privacy & security > Microphone."
    }
}

/// Inspects ALL captured stderr lines from `wgc-capture.exe` to detect `E_ACCESSDENIED`
/// (`0x80070005`) specifically on microphone capture (handling both legacy
/// `Initialize(loopback)` + `Failed to initialize WASAPI microphone capture` output and
/// the explicit `Microphone access denied` diagnostic, even when followed by trailing
/// `ERROR:` lines).
pub fn is_windows_microphone_blocked_stderr(lines: &[String]) -> bool {
    let mut has_access_denied = false;
    let mut has_microphone_context = false;
    for line in lines {
        let lower = line.to_ascii_lowercase();
        if lower.contains("hr=0x80070005") || lower.contains("0x80070005") {
            has_access_denied = true;
        }
        if lower.contains("microphone access denied")
            || lower.contains("wasapi microphone capture")
            || lower.contains("iaudioclient::initialize(microphone)")
        {
            has_microphone_context = true;
        }
    }
    has_access_denied && has_microphone_context
}

fn select_stderr_error_tail(lines: &[String]) -> String {
    lines
        .iter()
        .rev()
        .find(|l| l.contains("ERROR:"))
        .cloned()
        .or_else(|| lines.last().cloned())
        .unwrap_or_default()
}

/// Format a `wgc-capture.exe` startup failure from all captured stderr lines, preserving
/// `WindowsMicrophoneBlockedError` whenever Windows privacy denied microphone access.
pub fn format_wgc_start_failure(status_desc: &str, stderr_lines: &[String]) -> anyhow::Error {
    if is_windows_microphone_blocked_stderr(stderr_lines) {
        return anyhow::Error::new(WindowsMicrophoneBlockedError);
    }
    let err_tail = select_stderr_error_tail(stderr_lines);
    anyhow::anyhow!("wgc-capture failed to start ({status_desc}): {err_tail}")
}

/// Returns `true` when `err` represents a Windows privacy blocked-microphone failure.
pub fn is_windows_microphone_blocked_error(err: &anyhow::Error) -> bool {
    err.downcast_ref::<WindowsMicrophoneBlockedError>().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_cursor_stays_hidden_on_the_first_frame_without_replaying_preroll_clicks() {
        let start = Instant::now();
        let timing = CaptureTiming {
            start,
            end: start + Duration::from_secs(2),
            pauses: vec![],
        };
        let sample = SavedCursorSample {
            time_ms: 0.0,
            cx: 0.5,
            cy: 0.5,
            asset_id: None,
            visible: false,
            cursor_type: None,
            interaction_type: "click".into(),
        };
        let mut acc = CursorAccumulator::default();
        acc.samples.push((start - Duration::from_millis(4), sample.clone()));
        acc.samples.push((start + Duration::from_millis(12), sample));
        let track = acc.into_recording(&timing);
        assert_eq!(track.samples.len(), 2);
        assert_eq!(track.samples[0].time_ms, 0.0);
        assert!(!track.samples[0].visible);
        assert_eq!(track.samples[0].interaction_type, "move");
        assert_eq!(track.samples[1].interaction_type, "click");
        assert_eq!(track.samples[1].time_ms, 12.0);
    }

    #[test]
    fn cursor_timing_excludes_startup_pauses_and_encoder_shutdown() {
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        let timing = CaptureTiming {
            start: at(250),
            end: at(6000),
            pauses: vec![(at(1000), at(2000)), (at(3500), at(4250))],
        };
        assert_eq!(timing.playback_ms(at(249)), None);
        assert_eq!(timing.playback_ms(at(250)), Some(0.0));
        assert_eq!(timing.playback_ms(at(1000)), None);
        assert_eq!(timing.playback_ms(at(2000)), Some(750.0));
        assert_eq!(timing.playback_ms(at(3750)), None);
        assert_eq!(timing.playback_ms(at(5750)), Some(3750.0));
        assert_eq!(timing.playback_ms(at(6000)), None);
    }

    #[test]
    fn cursor_samples_keep_hidden_clicks_and_visible_handles() {
        // cursor-sampler.exe emits a JSON null while Windows hides the cursor.
        let hidden: RawCursorEvent = serde_json::from_str(
            r#"{"type":"sample","timestampMs":1797562582385,"x":270,"y":331,"visible":false,"handle":null,"cursorType":null,"leftButtonPressed":true,"bounds":null,"asset":null}"#,
        )
        .unwrap();
        assert!(!hidden.visible);
        assert!(hidden.left_button_pressed);
        assert_eq!((hidden.x, hidden.y), (270.0, 331.0));
        assert!(hidden.handle.is_none());
        let visible: RawCursorEvent = serde_json::from_str(
            r#"{"type":"sample","timestampMs":1797562582398,"visible":true,"handle":"0x100"}"#,
        )
        .unwrap();
        assert_eq!(visible.handle.as_deref(), Some("0x100"));
    }

    #[test]
    fn wasapi_loss_warns_after_save_without_discarding_the_take() {
        let mut take = parse_wgc_stdout_events(&[
            r#"{"event":"recording-stopped","screenPath":"take.mp4"}"#.into(),
        ])
        .unwrap();
        take.read_audio_warnings(&[
            "diagnostic: wasapi-audio-lost".into(),
            r#"{"event":"warning","code":"wasapi-audio-lost","source":"camera"}"#.into(),
            r#"{"event":"info","code":"wasapi-audio-lost","source":"microphone"}"#.into(),
        ]);
        assert_eq!(take.audio_loss, None);
        assert_eq!(
            take.studio_status("en"),
            "Recording saved and opened in Studio"
        );
        let mic = r#"{"event":"warning","code":"wasapi-audio-lost","source":"microphone","operation":"GetBuffer","hr":"0x88890004"}"#;
        let system = r#"{"event":"warning","code":"wasapi-audio-lost","source":"system-audio"}"#;
        let mut salvaged = take.clone();
        take.read_audio_warnings(&[mic.into(), mic.into()]);
        assert_eq!(take.audio_loss, Some(WgcAudioLoss::Microphone));
        assert_eq!(
            take.studio_status("fr"),
            "Prise enregistrée · micro interrompu"
        );
        assert_eq!(take.screen_path, PathBuf::from("take.mp4"));
        salvaged.salvaged_on_timeout = true;
        salvaged.read_audio_warnings(&[system.into()]);
        assert_eq!(
            salvaged.studio_status("en"),
            "Recording recovered · system audio cut out"
        );
        salvaged.read_audio_warnings(&[mic.into()]);
        assert_eq!(salvaged.audio_loss, Some(WgcAudioLoss::Both));
    }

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
                audio_loss: None,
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
        let initial_end = raw_timeline_duration_sec(&doc);
        let (asset_id, clip_id) = append_capture_to_document(
            &mut doc,
            &WgcStopResult {
                screen_path: PathBuf::from("C:/tmp/take2.mp4"),
                webcam_path: Some(PathBuf::from("C:/tmp/take2_cam.mp4")),
                cursor_path: None,
                container_format: Some("fragmented-mp4".into()),
                salvaged_on_timeout: false,
                audio_loss: None,
            },
            Some(4.5),
        );
        assert!(doc.assets.iter().any(|a| a.id == asset_id));
        assert_eq!(doc.timeline.clips.len(), initial_clips + 1);
        let new_clip = doc.timeline.clips.last().unwrap();
        assert_eq!(new_clip.id, clip_id);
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

    #[test]
    fn wgc_config_serializes_shm_preview_and_clsid_fields() {
        let cfg = WgcCaptureConfig {
            webcam_enabled: true,
            webcam_direct_show_clsid: "{860BB310-5D01-11D0-BD3B-00A0C911CE86}".into(),
            webcam_preview_shm_name: "Local\\OpenScreenWebcamPreview_12345".into(),
            webcam_preview_event_name: "Local\\OpenScreenWebcamPreviewEvt_12345".into(),
            ..WgcCaptureConfig::default()
        };
        let v: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(
            v["webcamPreviewShmName"],
            "Local\\OpenScreenWebcamPreview_12345"
        );
        assert_eq!(
            v["webcamPreviewEventName"],
            "Local\\OpenScreenWebcamPreviewEvt_12345"
        );
        assert_eq!(
            v["webcamDirectShowClsid"],
            "{860BB310-5D01-11D0-BD3B-00A0C911CE86}"
        );
    }

    #[test]
    fn auto_zoom_planner_clusters_clicks_guards_stop_click_and_avoids_yoyo() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_auto_zoom_test_{}",
            next_unique_id("az")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cursor_file = dir.join("take.mp4.cursor.json");
        // 15-second recording:
        // - click at 800ms (inside 2500ms opening wide guard -> ignored!)
        // - tight click cluster at 4000ms + 5100ms around (0.25, 0.30) -> zoomed shot!
        // - click at 14400ms (inside final 1000ms stop-click guard -> ignored!)
        let cursor_json = serde_json::json!({
            "version": 1,
            "samples": [
                {"timeMs": 800.0, "cx": 0.50, "cy": 0.50, "visible": true, "interactionType": "click"},
                {"timeMs": 880.0, "cx": 0.50, "cy": 0.50, "visible": true, "interactionType": "mouseup"},
                {"timeMs": 4000.0, "cx": 0.24, "cy": 0.30, "visible": true, "interactionType": "click"},
                {"timeMs": 4200.0, "cx": 0.24, "cy": 0.30, "visible": true, "interactionType": "mouseup"},
                {"timeMs": 5100.0, "cx": 0.27, "cy": 0.32, "visible": true, "interactionType": "click"},
                {"timeMs": 5300.0, "cx": 0.27, "cy": 0.32, "visible": true, "interactionType": "mouseup"},
                {"timeMs": 14400.0, "cx": 0.90, "cy": 0.95, "visible": true, "interactionType": "click"},
                {"timeMs": 14500.0, "cx": 0.90, "cy": 0.95, "visible": true, "interactionType": "mouseup"}
            ]
        });
        std::fs::write(&cursor_file, serde_json::to_string(&cursor_json).unwrap()).unwrap();

        let zooms = plan_auto_zooms_from_cursor_json(&cursor_file, 15_000.0, "clip_1", 0.0, 0.0);
        assert_eq!(zooms.len(), 1, "expected exactly one clustered auto-zoom shot");
        let z = &zooms[0];
        assert!(z.start_ms >= 2500.0, "must respect opening wide guard");
        assert!(z.end_ms <= 14_000.0, "must respect closing wide & stop-click guard");
        assert!(z.end_ms - z.start_ms >= 1800.0, "must meet minimum shot hold");
        assert_eq!(z.source, Some(openscreen_core::document::ZoomSource::Auto));
        assert_eq!(
            z.focus_mode,
            Some(openscreen_core::document::ZoomFocusMode::Auto)
        );
        assert_eq!(z.clip_id.as_deref(), Some("clip_1"));
        assert!((z.focus.cx - 0.255).abs() < 0.05);
        assert!((z.focus.cy - 0.31).abs() < 0.05);

        // Empty cursor samples -> 0 zooms
        let empty_file = dir.join("empty.cursor.json");
        std::fs::write(&empty_file, r#"{"version":1,"samples":[]}"#).unwrap();
        assert!(plan_auto_zooms_from_cursor_json(&empty_file, 10_000.0, "clip_1", 0.0, 0.0).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn native_device_enum_and_display_thumbnails_work_without_ffmpeg() {
        let t0 = std::time::Instant::now();
        let (_cams, _mics) = enumerate_native_devices();
        assert!(
            t0.elapsed().as_secs() < 5,
            "native MF+DirectShow+WASAPI enum must stay fast without spawning ffmpeg.exe"
        );
        let displays = enumerate_win32_displays();
        assert!(!displays.is_empty());
        let thumbs = capture_source_thumbnails(&displays[..1]);
        #[cfg(windows)]
        {
            if let Some(t) = thumbs.get(&displays[0].id) {
                assert!(t.width > 0 && t.height > 0);
                assert_eq!(t.bgra.len(), (t.width as usize) * (t.height as usize) * 4);
            }
        }
        let _ = thumbs;
    }

    #[test]
    fn physical_camera_sorting_and_mp4_validation_reject_virtual_and_corrupt_files() {
        let mut cams = vec![
            MediaDeviceOption {
                id: "vcam".into(),
                name: "VCam Camera".into(),
                clsid: String::new(),
            },
            MediaDeviceOption {
                id: "streamcam".into(),
                name: "Logitech StreamCam".into(),
                clsid: String::new(),
            },
            MediaDeviceOption {
                id: "logicap".into(),
                name: "Logi Capture".into(),
                clsid: String::new(),
            },
            MediaDeviceOption {
                id: "nv".into(),
                name: "Camera (NVIDIA Broadcast)".into(),
                clsid: String::new(),
            },
        ];
        sort_cameras_physical_first(&mut cams);
        assert_eq!(cams[0].name, "Logitech StreamCam");
        assert!(is_virtual_camera_name("VCam Camera"));
        assert!(is_virtual_camera_name("Logi Capture"));
        assert!(is_virtual_camera_name("Camera (NVIDIA Broadcast)"));
        assert!(!is_virtual_camera_name("Logitech StreamCam"));

        let dir = std::env::temp_dir().join(format!(
            "openscreen_mp4_valid_test_{}",
            next_unique_id("mp4")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let empty = dir.join("empty.mp4");
        std::fs::write(&empty, []).unwrap();
        assert!(!is_valid_recorded_mp4(&empty));

        let corrupt = dir.join("corrupt-webcam.mp4");
        let mut raw = vec![0_u8; 8192];
        raw[4..8].copy_from_slice(b"ftyp");
        std::fs::write(&corrupt, &raw).unwrap();
        assert!(
            !is_valid_recorded_mp4(&corrupt),
            "truncated MP4 without moov must be rejected before attaching cameraTrack"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_microphone_blocked_detects_access_denied_across_multiline_stderr_with_trailing_errors()
    {
        // Legacy wgc-capture stderr where hr=0x80070005 is on an earlier line and followed
        // by multiple subsequent ERROR: lines (keeping only the last ERROR: line would miss it).
        let legacy_multiline = vec![
            "INFO: Starting WGC capture".to_string(),
            "ERROR: IAudioClient::Initialize(loopback) failed (hr=0x80070005)".to_string(),
            "ERROR: Failed to initialize WASAPI microphone capture".to_string(),
            "ERROR: Capture pipeline aborted before first frame".to_string(),
        ];
        assert!(is_windows_microphone_blocked_stderr(&legacy_multiline));
        let err = format_wgc_start_failure("exited with 1", &legacy_multiline);
        assert!(is_windows_microphone_blocked_error(&err));
        assert_eq!(err.to_string(), windows_microphone_blocked_message("en"));

        // Updated wgc-capture diagnostic with explicit microphone privacy message + trailing ERROR.
        let new_diagnostic = vec![
            "ERROR: Microphone access denied by Windows privacy settings (hr=0x80070005)"
                .to_string(),
            "ERROR: Failed to initialize WASAPI microphone capture".to_string(),
            "ERROR: Exiting with code 1".to_string(),
        ];
        assert!(is_windows_microphone_blocked_stderr(&new_diagnostic));
        assert!(is_windows_microphone_blocked_error(
            &format_wgc_start_failure("exited with 1", &new_diagnostic)
        ));

        // Refused system audio loopback must NOT be misclassified as blocked microphone.
        let loopback_denied = vec![
            "ERROR: IAudioClient::Initialize(loopback) failed (hr=0x80070005)".to_string(),
            "ERROR: Failed to initialize WASAPI loopback capture".to_string(),
        ];
        assert!(!is_windows_microphone_blocked_stderr(&loopback_denied));
        let loopback_err = format_wgc_start_failure("exited with 1", &loopback_denied);
        assert!(!is_windows_microphone_blocked_error(&loopback_err));
        assert!(loopback_err
            .to_string()
            .contains("Failed to initialize WASAPI loopback capture"));

        // Non-E_ACCESSDENIED microphone failure (e.g. device in use) must NOT trigger privacy UX.
        let mic_in_use = vec![
            "ERROR: IAudioClient::Initialize(microphone) failed (hr=0x8889000a)".to_string(),
            "ERROR: Failed to initialize WASAPI microphone capture".to_string(),
        ];
        assert!(!is_windows_microphone_blocked_stderr(&mic_in_use));
        assert!(!is_windows_microphone_blocked_error(
            &format_wgc_start_failure("exited with 1", &mic_in_use)
        ));

        // Localized EN / FR messages and privacy URI.
        assert_eq!(WINDOWS_MIC_PRIVACY_SETTINGS_URL, "ms-settings:privacy-microphone");
        assert!(windows_microphone_blocked_message("fr").contains("micro"));
        assert!(windows_microphone_blocked_prompt("en").contains("Microphone privacy settings"));
        assert!(windows_microphone_settings_failed_message("en")
            .contains("Privacy & security > Microphone"));
    }
}
