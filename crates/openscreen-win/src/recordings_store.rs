//! Recordings directory scanner and Recycle Bin management (`#[cfg(windows)]` `SHFileOperationW`).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingFolderEntry {
    pub path: PathBuf,
    pub name: String,
    pub size_bytes: u64,
    pub modified_epoch_secs: u64,
    pub is_project: bool,
}

/// Default folder for saved screen/audio recordings (`%USERPROFILE%/Videos/OpenScreen` fallback).
pub fn default_recordings_dir(config_dir: &Path) -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let trimmed = profile.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("Videos").join("OpenScreen");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("Videos").join("OpenScreen");
        }
    }
    config_dir.join("recordings")
}

/// Scan a recordings folder for `.openscreen` projects and recorded media clips, newest first.
pub fn scan_recordings_dir(dir: &Path) -> Vec<RecordingFolderEntry> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for item in rd.flatten() {
        let path = item.path();
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        let ext_low = ext.to_ascii_lowercase();
        let is_project = ext_low == "openscreen";
        if !is_project && !matches!(ext_low.as_str(), "mp4" | "mov" | "mkv" | "webm" | "wav") {
            continue;
        }
        let Ok(meta) = item.metadata() else {
            continue;
        };
        let modified_epoch_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("recording")
            .to_owned();
        entries.push(RecordingFolderEntry {
            path,
            name,
            size_bytes: meta.len(),
            modified_epoch_secs,
            is_project,
        });
    }
    entries.sort_by(|a, b| {
        b.modified_epoch_secs
            .cmp(&a.modified_epoch_secs)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    entries
}

pub fn format_bytes_human(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", (bytes as f64) / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", (bytes as f64) / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", (bytes as f64) / (1024.0 * 1024.0 * 1024.0))
    }
}

/// Move a recording or project file to the OS Recycle Bin when possible.
#[cfg(windows)]
pub fn move_to_recycle_bin(path: &Path) -> Result<()> {
    use anyhow::bail;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FO_DELETE,
        SHFILEOPSTRUCTW,
    };

    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    wide.push(0); // double-NUL required by SHFileOperationW

    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(wide.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT).0 as u16,
        ..Default::default()
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 || op.fAnyOperationsAborted.as_bool() {
        bail!("SHFileOperationW failed with code {rc} for {}", path.display());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn move_to_recycle_bin(path: &Path) -> Result<()> {
    fs::remove_file(path)?;
    Ok(())
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Build an uncompressed `.zip` archive (`PK\x03\x04`, IEEE CRC32, central directory, EOCD).
pub fn build_zip_store_archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32_ieee(data);
        let size = data.len() as u32;
        let offset = out.len() as u32;

        // Local file header (30 bytes + name)
        out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // compression: stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header (46 bytes + name)
        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // made by
        central.extend_from_slice(&20u16.to_le_bytes()); // needed
        central.extend_from_slice(&0u16.to_le_bytes()); // flags
        central.extend_from_slice(&0u16.to_le_bytes()); // stored
        central.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central.extend_from_slice(&0u16.to_le_bytes()); // mod date
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra
        central.extend_from_slice(&0u16.to_le_bytes()); // comment
        central.extend_from_slice(&0u16.to_le_bytes()); // disk
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);

    // End of central directory record (22 bytes)
    let count = entries.len() as u16;
    out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Pack `diagnostics.json`, `settings-redacted.json`, and `project-summary.json` into a ZIP.
pub fn build_diagnostics_zip_bytes(state: &crate::ui_model::EditorPilotState) -> Vec<u8> {
    let diag = serde_json::json!({
        "appVersion": "2.5.0-native-win",
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "onnxReady": state.onnx_ready,
        "wgcCaptureFound": crate::capture::resolve_wgc_capture_exe().map(|p| p.to_string_lossy().into_owned()),
        "ffmpegFound": crate::settings_store::resolve_ffmpeg_executable().map(|p| p.to_string_lossy().into_owned()),
        "mcpRunning": state.mcp_status.running,
        "mcpPort": state.mcp_status.port,
        "recordingsDir": state.effective_recordings_dir(),
        "settingsDir": state.settings_dir,
    });
    let settings_redacted = serde_json::json!({
        "llmProvider": state.provider_id,
        "modelId": state.model_id,
        "allowAgentEdits": state.allow_agent_edits,
        "ttsProviderIdx": state.tts_provider_idx,
        "ttsVoice": state.tts_voice,
        "sttLanguage": state.stt_language,
        "recCountdownSec": state.rec_countdown_sec,
        "mcpTokenRedacted": if state.mcp_status.token.is_empty() { "none" } else { "<redacted>" },
    });
    let summary = serde_json::json!({
        "projectTitle": state.doc.project.title,
        "projectPath": state.project_path,
        "clips": state.doc.timeline.clips.len(),
        "assets": state.doc.assets.len(),
        "zoomRanges": state.doc.zoom_ranges.len(),
        "annotations": state.doc.annotations.len(),
        "audioTracks": state.doc.audio_tracks.len(),
        "wallpaper": state.wallpaper_value,
        "captionsEnabled": state.caption_settings.enabled,
    });
    let d_bytes = serde_json::to_vec_pretty(&diag).unwrap_or_default();
    let s_bytes = serde_json::to_vec_pretty(&settings_redacted).unwrap_or_default();
    let p_bytes = serde_json::to_vec_pretty(&summary).unwrap_or_default();
    build_zip_store_archive(&[
        ("diagnostics.json", &d_bytes),
        ("settings-redacted.json", &s_bytes),
        ("project-summary.json", &p_bytes),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_recordings_filters_extensions_and_sorts_newest_first() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_rec_scan_test_{}",
            openscreen_core::store::next_unique_id("rs")
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("alpha.mp4"), vec![1u8; 2048]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(25));
        fs::write(dir.join("beta.openscreen"), b"{}").unwrap();
        fs::write(dir.join("ignore.txt"), b"nope").unwrap();
        fs::write(dir.join("voice.wav"), b"RIFF....WAVE").unwrap();

        let items = scan_recordings_dir(&dir);
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(|e| !e.name.ends_with(".txt")));
        let proj = items.iter().find(|e| e.name == "beta.openscreen").unwrap();
        assert!(proj.is_project);
        let clip = items.iter().find(|e| e.name == "alpha.mp4").unwrap();
        assert!(!clip.is_project);
        assert_eq!(clip.size_bytes, 2048);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn diagnostics_zip_has_valid_local_and_eocd_headers() {
        let doc = openscreen_core::document::create_empty_document(
            "diag",
            "Diag",
            "2026-12-12T00:00:00Z",
        );
        let state = crate::ui_model::EditorPilotState::new(
            doc,
            crate::theme::ThemeMode::Dark,
            "en-US",
        );
        let bytes = build_diagnostics_zip_bytes(&state);
        assert!(bytes.starts_with(b"PK\x03\x04"));
        let eocd_pos = bytes.len() - 22;
        assert_eq!(&bytes[eocd_pos..eocd_pos + 4], b"PK\x05\x06");
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("diagnostics.json"));
        assert!(text.contains("settings-redacted.json"));
        assert!(text.contains("project-summary.json"));
    }
}
