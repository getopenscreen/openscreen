//! Linux native screen capture orchestrator (`pipewire-capture` subprocess +
//! XDG Desktop Portal ScreenCast via pure-Rust `ashpd`).

use std::io::{BufRead, BufReader, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

use anyhow::{bail, Context, Result};
use ashpd::desktop::screencast::{CursorMode as PortalCursorMode, Screencast, SourceType};
use ashpd::desktop::PersistMode;
use ashpd::enumflags2::BitFlags;
use ashpd::WindowIdentifier;
use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeLinuxRecordingRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_path: Option<PathBuf>,
    pub probe_only: bool,
    pub video: VideoCaptureConfig,
    pub audio: AudioCaptureConfig,
    pub cursor: CursorCaptureConfig,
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

impl Eq for AudioCaptureConfig {}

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
    pub gain_percent: u32,
}

impl Eq for MicCaptureConfig {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorCaptureConfig {
    pub mode: CursorCaptureMode,
}

impl Default for NativeLinuxRecordingRequest {
    fn default() -> Self {
        Self {
            output_path: None,
            probe_only: false,
            video: VideoCaptureConfig {
                fps: 60,
                bitrate: None,
            },
            audio: AudioCaptureConfig {
                system: SystemAudioConfig { enabled: true },
                microphone: MicCaptureConfig {
                    enabled: true,
                    device_name: None,
                    gain_percent: 100,
                },
            },
            cursor: CursorCaptureConfig {
                mode: CursorCaptureMode::Metadata,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
pub enum PipeWireHelperEvent {
    #[serde(rename_all = "camelCase")]
    Ready {
        timestamp_ms: u64,
        pipewire_version: Option<String>,
        cursor_metadata_supported: bool,
        cursor_mode: String,
        backend: String,
    },
    #[serde(rename_all = "camelCase")]
    SourceSelected {
        timestamp_ms: u64,
        node_id: u32,
        source_kind: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    StreamStarted {
        timestamp_ms: u64,
        node_id: u32,
        width: i32,
        height: i32,
        source_kind: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    CursorSample {
        timestamp_ms: u64,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        visible: bool,
        interaction_type: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    EncoderSelection {
        timestamp_ms: u64,
        encoder: String,
    },
    #[serde(rename_all = "camelCase")]
    CaptureStarted { timestamp_ms: u64 },
    #[serde(rename_all = "camelCase")]
    CaptureStopped {
        timestamp_ms: u64,
        output_path: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Warning { message: String },
    #[serde(rename_all = "camelCase")]
    Error { message: String },
}

pub fn parse_helper_event_line(line: &str) -> Result<PipeWireHelperEvent> {
    serde_json::from_str::<PipeWireHelperEvent>(line.trim())
        .context("failed to parse pipewire-capture NDJSON event")
}

/// Locate the `openscreen-pipewire-helper` binary in `PATH` or bundled `electron/native/bin/linux-x64/`.
pub fn discover_pipewire_helper() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("OPENSCREEN_PIPEWIRE_HELPER") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    let bundled_candidates = [
        PathBuf::from("openscreen-pipewire-helper"),
        PathBuf::from("electron/native/bin/linux-x64/openscreen-pipewire-helper"),
        PathBuf::from("../../../electron/native/bin/linux-x64/openscreen-pipewire-helper"),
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

pub struct PipeWireCaptureProcess {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl PipeWireCaptureProcess {
    pub fn spawn(helper_path: &Path, request: &NativeLinuxRecordingRequest) -> Result<Self> {
        let payload = serde_json::to_string(request)?;
        let mut child = Command::new(helper_path)
            .arg(payload)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("failed to spawn {}", helper_path.display()))?;
        let stdin = child.stdin.take();
        Ok(Self { child, stdin })
    }

    pub fn send_command(&mut self, cmd: &str) -> Result<()> {
        let Some(stdin) = self.stdin.as_mut() else {
            bail!("pipewire-capture stdin already closed");
        };
        writeln!(stdin, "{cmd}")?;
        stdin.flush()?;
        Ok(())
    }

    pub fn stop(&mut self) -> Result<()> {
        let _ = self.send_command("stop");
        self.stdin.take();
        let _ = self.child.wait();
        Ok(())
    }

    pub fn pause(&mut self) -> Result<()> {
        self.send_command("pause")
    }

    pub fn resume(&mut self) -> Result<()> {
        self.send_command("resume")
    }

    pub fn read_events<F: FnMut(PipeWireHelperEvent)>(&mut self, mut on_event: F) -> Result<()> {
        let Some(stdout) = self.child.stdout.take() else {
            return Ok(());
        };
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            let line = line?;
            if let Ok(ev) = parse_helper_event_line(&line) {
                on_event(ev);
            }
        }
        Ok(())
    }
}

impl Drop for PipeWireCaptureProcess {
    fn drop(&mut self) {
        let _ = self.stop();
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
pub fn negotiate_screencast_portal(
    requested_cursor: CursorCaptureMode,
) -> Result<ScreenCastGrant> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ndjson_events_and_cursor_mode_resolution() {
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

        // Metadata fallback to Embedded when compositor only offers Embedded
        assert_eq!(
            CursorCaptureMode::Metadata.resolve(&[CursorCaptureMode::Embedded]),
            CursorCaptureMode::Embedded
        );
        // Embedded fallback to Metadata (e.g., niri #1357)
        assert_eq!(
            CursorCaptureMode::Embedded.resolve(&[CursorCaptureMode::Metadata]),
            CursorCaptureMode::Metadata
        );
    }
}
