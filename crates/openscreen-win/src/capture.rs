//! Native Windows capture supervisor for `wgc-capture.exe`.
//!
//! Aligns with `electron/recording/nativeWindowsCaptureStop.ts` and
//! `electron/native/wgc-capture/src/main.cpp`:
//! - Writes capture config JSON and spawns `wgc-capture.exe --config <path>`
//! - Controls `pause`, `resume`, `stop\n` over stdin
//! - Parses `recording-stopped` JSON event on stdout (60s stop timeout + 64 KiB salvage check)
//! - Imports finished screen/webcam assets directly into `openscreen_core::store::ProjectStore`

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use openscreen_core::audio_live::edited_timeline_duration_sec;
use openscreen_core::document::{
    AssetKind, AxcutAsset, AxcutAssetVideo, AxcutCameraTrack, AxcutClip, AxcutDocument,
    RegionOrigin,
};
use openscreen_core::store::{
    document_with_asset, next_unique_id, write_file_atomic, AddAssetInput, ProjectStore,
};

use crate::ui_model::DisplaySourceOption;

pub const NATIVE_WINDOWS_CAPTURE_STOP_TIMEOUT_MS: u64 = 60_000;
pub const NATIVE_WINDOWS_SALVAGEABLE_OUTPUT_BYTES: u64 = 64 * 1024;
pub const NATIVE_WINDOWS_FRAGMENTED_CONTAINER: &str = "fragmented-mp4";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WgcCaptureConfig {
    pub schema_version: u32,
    pub source_type: String,
    pub source_id: String,
    pub output_path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webcam_output_path: Option<PathBuf>,
    pub fps: u32,
    pub capture_system_audio: bool,
    pub capture_mic: bool,
    pub capture_cursor: bool,
    pub webcam_enabled: bool,
    pub hide_desktop_icons: bool,
}

impl Default for WgcCaptureConfig {
    fn default() -> Self {
        Self {
            schema_version: 1,
            source_type: "display".into(),
            source_id: "0".into(),
            output_path: PathBuf::from("recording.mp4"),
            webcam_output_path: None,
            fps: 60,
            capture_system_audio: true,
            capture_mic: false,
            capture_cursor: true,
            webcam_enabled: false,
            hide_desktop_icons: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WgcStopResult {
    pub screen_path: PathBuf,
    pub webcam_path: Option<PathBuf>,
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
}

pub fn parse_wgc_stdout_events(lines: &[String]) -> Option<WgcStopResult> {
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
                        webcam_path: ev.webcam_path.map(PathBuf::from),
                        container_format: ev.container_format,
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

/// Running supervisor wrapping a spawned `wgc-capture.exe` process.
pub struct WgcCaptureProcess {
    child: Child,
    config: WgcCaptureConfig,
    config_file: PathBuf,
}

impl WgcCaptureProcess {
    pub fn spawn(binary_path: &Path, config: WgcCaptureConfig, temp_dir: &Path) -> Result<Self> {
        let config_file = temp_dir.join(format!("{}.json", next_unique_id("wgc_cfg")));
        write_file_atomic(&config_file, serde_json::to_string_pretty(&config)?.as_bytes())?;

        let child = Command::new(binary_path)
            .arg("--config")
            .arg(&config_file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("failed to launch {}", binary_path.display()))?;

        Ok(Self {
            child,
            config,
            config_file,
        })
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
        self.send_command("pause")
    }

    pub fn resume(&mut self) -> Result<()> {
        self.send_command("resume")
    }

    pub fn cancel(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.config_file);
        let _ = std::fs::remove_file(&self.config.output_path);
        if let Some(cam) = &self.config.webcam_output_path {
            let _ = std::fs::remove_file(cam);
        }
    }

    /// Gracefully request `stop` and wait up to [`NATIVE_WINDOWS_CAPTURE_STOP_TIMEOUT_MS`],
    /// salvaging fragmented MP4 output if a slow driver exceeds the budget.
    pub fn stop(mut self, timeout: Option<Duration>) -> Result<WgcStopResult> {
        let _ = self.send_command("stop");
        let max_wait =
            timeout.unwrap_or(Duration::from_millis(NATIVE_WINDOWS_CAPTURE_STOP_TIMEOUT_MS));
        let deadline = Instant::now() + max_wait;

        let mut lines = Vec::new();
        if let Some(stdout) = self.child.stdout.take() {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                lines.push(line);
                if parse_wgc_stdout_events(&lines).is_some() {
                    break;
                }
                if Instant::now() >= deadline {
                    break;
                }
            }
        }

        while Instant::now() < deadline {
            if let Some(status) = self.child.try_wait()? {
                let _ = std::fs::remove_file(&self.config_file);
                if let Some(res) = parse_wgc_stdout_events(&lines) {
                    return Ok(res);
                }
                if status.success() && self.config.output_path.is_file() {
                    return Ok(WgcStopResult {
                        screen_path: self.config.output_path.clone(),
                        webcam_path: self
                            .config
                            .webcam_output_path
                            .clone()
                            .filter(|p| p.is_file()),
                        container_format: None,
                        salvaged_on_timeout: false,
                    });
                }
                bail!("wgc-capture exited with {status} without a recording-stopped event");
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.config_file);

        if is_salvageable_output(&self.config.output_path) {
            return Ok(WgcStopResult {
                screen_path: self.config.output_path,
                webcam_path: self.config.webcam_output_path.filter(|p| p.is_file()),
                container_format: Some(NATIVE_WINDOWS_FRAGMENTED_CONTAINER.into()),
                salvaged_on_timeout: true,
            });
        }
        bail!("wgc-capture stop timed out and produced no salvageable output");
    }
}

/// Import a finished WGC recording directly into [`ProjectStore`], wiring the primary
/// screen asset, optional webcam `cameraTrack`, and initial timeline clip.
pub fn import_capture_into_store(
    store: &ProjectStore,
    title: &str,
    capture: &WgcStopResult,
    duration_sec: Option<f64>,
) -> Result<AxcutDocument> {
    let doc = store.create_project(title)?;
    let mut updated = store.add_asset(
        &doc.project.id,
        AddAssetInput {
            id: Some("asset_screen".into()),
            kind: Some(AssetKind::Video),
            label: Some("Screen Recording".into()),
            path: capture.screen_path.clone(),
            duration_sec,
        },
    )?;

    if let Some(cam_path) = &capture.webcam_path {
        if let Some(asset) = updated.assets.first_mut() {
            asset.camera_track = Some(AxcutCameraTrack {
                source_path: cam_path.to_string_lossy().into_owned(),
                start_ms: 0.0,
                offset_ms: 0,
                visible: true,
                width: None,
                height: None,
            });
            let cloned_asset = asset.clone();
            updated = document_with_asset(updated, cloned_asset);
        }
    }

    let dur = duration_sec.unwrap_or(0.0).max(0.1);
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

/// Append a newly captured screen (+ optional webcam) take into the currently open project (T-001).
pub fn append_capture_to_document(
    doc: &mut AxcutDocument,
    capture: &WgcStopResult,
    duration_sec: Option<f64>,
) -> String {
    let dur = duration_sec.unwrap_or(5.0).max(0.2);
    let asset_id = next_unique_id("asset_rec");
    let label = capture
        .screen_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Recorded take")
        .to_string();
    let camera_track = capture.webcam_path.as_ref().map(|cam| AxcutCameraTrack {
        source_path: cam.to_string_lossy().into_owned(),
        start_ms: 0.0,
        offset_ms: 0,
        visible: true,
        width: None,
        height: None,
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
        video: Some(AxcutAssetVideo {
            codec: "h264".into(),
            width: 1920,
            height: 1080,
            fps: 60.0,
        }),
        audio: None,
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

pub fn resolve_wgc_capture_exe() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("OPENSCREEN_WGC_CAPTURE") {
        let path = PathBuf::from(p);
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
            let direct = d.join("wgc-capture.exe");
            if direct.is_file() {
                return Some(direct);
            }
            let repo_bin = d.join("electron/native/bin/win32-x64/wgc-capture.exe");
            if repo_bin.is_file() {
                return Some(repo_bin);
            }
            dir = d.parent();
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for base in [cwd.as_path(), cwd.parent().unwrap_or(cwd.as_path())] {
            let cand = base.join("electron/native/bin/win32-x64/wgc-capture.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

#[cfg(windows)]
pub fn enumerate_win32_displays() -> Vec<DisplaySourceOption> {
    use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};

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
            let w = (info.rcMonitor.right - info.rcMonitor.left).max(1) as u32;
            let h = (info.rcMonitor.bottom - info.rcMonitor.top).max(1) as u32;
            let idx = out.len();
            out.push(DisplaySourceOption {
                id: idx.to_string(),
                source_type: "display".into(),
                label: format!("Display {} · {w}×{h}", idx + 1),
                width: w,
                height: h,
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
    if list.is_empty() {
        list.push(DisplaySourceOption {
            id: "0".into(),
            source_type: "display".into(),
            label: "Display 1 · 1920×1080".into(),
            width: 1920,
            height: 1080,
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
            || title == "Program Manager"
            || title == "Windows Input Experience"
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
        out.push(DisplaySourceOption {
            id: (hwnd.0 as usize).to_string(),
            source_type: "window".into(),
            label: format!("{short_title} · {w}×{h}"),
            width: w,
            height: h,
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
        id: "0".into(),
        source_type: "display".into(),
        label: "Display 1 · 1920×1080".into(),
        width: 1920,
        height: 1080,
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
            r#"{"event":"recording-stopped","schemaVersion":2,"screenPath":"C:/tmp/screen.mp4","webcamPath":"C:/tmp/cam.mp4","containerFormat":"fragmented-mp4"}"#.into(),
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
}
