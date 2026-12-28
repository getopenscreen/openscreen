//! PipeWire Camera portal + V4L2 (`/dev/video*`) webcam discovery,
//! live background RGBA frame reader (for HUD Device Settings & floating Camera Preview),
//! and Wayland-safe `1x1` preview shrink controller.

use std::ffi::CStr;
use std::fs;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use anyhow::{Context, Result};
use ashpd::desktop::camera::Camera;
use openscreen_app::settings_store::resolve_ffmpeg_executable;
use serde::{Deserialize, Serialize};

const V4L2_CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
// `_IOR('V', 0, struct v4l2_capability)` where `sizeof(v4l2_capability) == 104`.
const VIDIOC_QUERYCAP: libc::c_ulong = 0x8068_5600;

#[repr(C)]
struct V4l2Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebcamDevice {
    pub path: PathBuf,
    pub name: String,
    pub driver: String,
    pub backend: WebcamBackend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WebcamBackend {
    V4l2,
    PipeWirePortal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebcamPreviewMode {
    Visible {
        width: i32,
        height: i32,
    },
    /// On Wayland, collapsing/hiding a live camera preview shrinks its surface to `1x1`
    /// instead of tearing down or exclusively reclaiming the V4L2/PipeWire camera mid-session.
    WaylandMinimized1x1,
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebcamPreviewState {
    pub enabled: bool,
    pub selected_device: Option<WebcamDevice>,
    pub mode: WebcamPreviewMode,
    pub wayland_session: bool,
}

impl WebcamPreviewState {
    pub fn new(wayland_session: bool) -> Self {
        Self {
            enabled: false,
            selected_device: None,
            mode: WebcamPreviewMode::Hidden,
            wayland_session,
        }
    }

    pub fn set_minimized(&mut self, minimized: bool) {
        if !self.enabled {
            self.mode = WebcamPreviewMode::Hidden;
            return;
        }
        self.mode = if minimized {
            if self.wayland_session {
                WebcamPreviewMode::WaylandMinimized1x1
            } else {
                WebcamPreviewMode::Hidden
            }
        } else {
            WebcamPreviewMode::Visible {
                width: 240,
                height: 135,
            }
        };
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.mode = if enabled {
            WebcamPreviewMode::Visible {
                width: 240,
                height: 135,
            }
        } else {
            WebcamPreviewMode::Hidden
        };
    }

    pub fn surface_dimensions(&self) -> (i32, i32) {
        match self.mode {
            WebcamPreviewMode::Visible { width, height } => (width.max(1), height.max(1)),
            WebcamPreviewMode::WaylandMinimized1x1 => (1, 1),
            WebcamPreviewMode::Hidden => (0, 0),
        }
    }
}

/// Latest decoded live webcam RGBA frame (320×180 16:9 mirrored).
#[derive(Debug, Clone)]
pub struct LiveCameraFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub seq: u64,
}

/// Live V4L2 camera preview stream running on a background thread.
/// Decodes real frames from `/dev/videoN` via `ffmpeg -f v4l2` (horizontal flip applied)
/// into a lock-light latest-frame mailbox so GTK4 `DrawingArea` / `Picture` never blocks.
pub struct LiveCameraPreviewStream {
    latest: Arc<Mutex<Option<LiveCameraFrame>>>,
    stop_flag: Arc<AtomicBool>,
    child_pid: Arc<Mutex<Option<u32>>>,
    _worker: Option<JoinHandle<()>>,
}

impl LiveCameraPreviewStream {
    pub fn start(device_path: PathBuf, width: u32, height: u32) -> Self {
        let latest = Arc::new(Mutex::new(None));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let child_pid = Arc::new(Mutex::new(None));

        let latest_ref = Arc::clone(&latest);
        let stop_ref = Arc::clone(&stop_flag);
        let pid_slot = Arc::clone(&child_pid);

        let worker = std::thread::spawn(move || {
            if stop_ref.load(Ordering::Acquire) {
                return;
            }
            let ffmpeg = resolve_ffmpeg_executable().unwrap_or_else(|| PathBuf::from("ffmpeg"));
            let vf = format!("hflip,scale={width}:{height}:force_original_aspect_ratio=increase,crop={width}:{height}");
            let Ok(mut child) = Command::new(ffmpeg)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-f",
                    "v4l2",
                    "-framerate",
                    "24",
                    "-i",
                ])
                .arg(&device_path)
                .args(["-vf", &vf, "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            else {
                return;
            };
            {
                let mut guard = pid_slot.lock().expect("cam pid mutex");
                if stop_ref.load(Ordering::Acquire) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                *guard = Some(child.id());
            }

            let frame_bytes = (width as usize) * (height as usize) * 4;
            if let Some(mut stdout) = child.stdout.take() {
                let mut buf = vec![0u8; frame_bytes];
                let mut seq = 0u64;
                while !stop_ref.load(Ordering::Acquire) {
                    if stdout.read_exact(&mut buf).is_err() {
                        break;
                    }
                    seq = seq.wrapping_add(1);
                    let mut guard = latest_ref.lock().expect("cam frame mutex");
                    *guard = Some(LiveCameraFrame {
                        width,
                        height,
                        rgba: buf.clone(),
                        seq,
                    });
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            *pid_slot.lock().expect("cam pid clear mutex") = None;
        });

        Self {
            latest,
            stop_flag,
            child_pid,
            _worker: Some(worker),
        }
    }

    pub fn latest_frame(&self) -> Option<LiveCameraFrame> {
        self.latest.lock().ok()?.clone()
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(pid) = *self.child_pid.lock().expect("cam stop mutex") {
            // SAFETY: terminating our own `ffmpeg` camera preview child process.
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
        }
    }
}

impl Drop for LiveCameraPreviewStream {
    fn drop(&mut self) {
        self.stop();
    }
}

fn cstr_bytes_to_string(buf: &[u8]) -> String {
    let nul_pos = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    CStr::from_bytes_with_nul(&buf[..=nul_pos.min(buf.len().saturating_sub(1))])
        .ok()
        .and_then(|c| c.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| String::from_utf8_lossy(&buf[..nul_pos]).trim().to_string())
}

/// Probe a single `/dev/videoN` device node via `VIDIOC_QUERYCAP`.
pub fn probe_v4l2_device(path: &Path) -> Option<WebcamDevice> {
    let mut cpath = path.as_os_str().as_bytes().to_vec();
    cpath.push(0);
    // SAFETY: `cpath` is nul-terminated; `fd` is closed before returning.
    let fd = unsafe {
        libc::open(
            cpath.as_ptr() as *const libc::c_char,
            libc::O_RDONLY | libc::O_NONBLOCK,
        )
    };
    if fd < 0 {
        return None;
    }

    let mut cap: V4l2Capability = unsafe { std::mem::zeroed() };
    // SAFETY: `cap` matches kernel `struct v4l2_capability` layout (104 bytes).
    #[allow(clippy::useless_conversion)]
    let rc = unsafe { libc::ioctl(fd, VIDIOC_QUERYCAP.try_into().unwrap_or(0), &mut cap) };
    unsafe {
        libc::close(fd);
    }
    if rc < 0 {
        return None;
    }

    let effective_caps = if cap.device_caps != 0 {
        cap.device_caps
    } else {
        cap.capabilities
    };
    if (effective_caps & V4L2_CAP_VIDEO_CAPTURE) == 0 {
        return None;
    }

    Some(WebcamDevice {
        path: path.to_path_buf(),
        name: cstr_bytes_to_string(&cap.card),
        driver: cstr_bytes_to_string(&cap.driver),
        backend: WebcamBackend::V4l2,
    })
}

/// Enumerate all V4L2 video capture devices under `/dev/video*`.
pub fn enumerate_v4l2_devices() -> Vec<WebcamDevice> {
    let Ok(entries) = fs::read_dir("/dev") else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|ent| ent.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("video"))
        })
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|p| probe_v4l2_device(&p))
        .collect()
}

/// Request access to the PipeWire Camera portal (`org.freedesktop.portal.Camera`).
pub fn open_pipewire_camera_portal() -> Result<OwnedFd> {
    pollster::block_on(async {
        let camera = Camera::new().await?;
        let present = camera.is_present().await.unwrap_or(false);
        if !present {
            anyhow::bail!("no camera reported by org.freedesktop.portal.Camera");
        }
        camera.request_access().await?;
        let fd = camera
            .open_pipe_wire_remote()
            .await
            .context("failed to open PipeWire camera remote")?;
        Ok(fd)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_camera_preview_uses_1x1_shrink_instead_of_destroy() {
        let mut cam = WebcamPreviewState::new(true);
        assert_eq!(cam.surface_dimensions(), (0, 0));

        cam.set_enabled(true);
        assert_eq!(cam.surface_dimensions(), (240, 135));

        cam.set_minimized(true);
        assert_eq!(cam.mode, WebcamPreviewMode::WaylandMinimized1x1);
        assert_eq!(cam.surface_dimensions(), (1, 1));

        cam.set_minimized(false);
        assert_eq!(cam.surface_dimensions(), (240, 135));

        // Enumerating /dev/video* never panics even in containers without video devices.
        let _devices = enumerate_v4l2_devices();
    }
}
