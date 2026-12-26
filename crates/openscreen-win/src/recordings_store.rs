//! Windows Recycle Bin (`SHFileOperationW`) and `EditorPilotState` diagnostics
//! adapter over cross-platform `openscreen_app::recordings_store`.

use std::path::Path;

use anyhow::Result;

pub use openscreen_app::recordings_store::*;

/// Move a file to the Windows Recycle Bin. A refusal is an error, never a permanent deletion.
#[cfg(windows)]
pub fn move_to_recycle_bin(path: &Path) -> Result<()> {
    use anyhow::bail;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
        FOF_WANTNUKEWARNING, FO_DELETE, SHFILEOPSTRUCTW,
    };

    if !path.exists() {
        return Ok(());
    }
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    wide.push(0); // double-NUL required by SHFileOperationW

    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(wide.as_ptr()),
        fFlags: (FOF_ALLOWUNDO
            | FOF_NOCONFIRMATION
            | FOF_NOERRORUI
            | FOF_SILENT
            | FOF_WANTNUKEWARNING)
            .0 as u16,
        ..Default::default()
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 || op.fAnyOperationsAborted.as_bool() {
        bail!("it is in use, or cannot go to the Recycle Bin (code {rc})");
    }
    Ok(())
}

/// Pack `diagnostics.json`, `settings-redacted.json`, and `project-summary.json` into a ZIP
/// from the live Windows `EditorPilotState`.
pub fn build_diagnostics_zip_bytes(state: &crate::ui_model::EditorPilotState) -> Vec<u8> {
    let snap = DiagnosticsSnapshot {
        app_version: crate::settings_store::APP_VERSION.to_owned(),
        onnx_ready: state.onnx_ready,
        capture_helper_found: crate::capture::resolve_wgc_capture_exe()
            .map(|p| p.to_string_lossy().into_owned()),
        ffmpeg_found: crate::settings_store::resolve_ffmpeg_executable()
            .map(|p| p.to_string_lossy().into_owned()),
        mcp_running: state.mcp_status.running,
        mcp_port: state.mcp_status.port,
        mcp_token_present: !state.mcp_status.token.is_empty(),
        recordings_dir: state.effective_recordings_dir().to_string_lossy().into_owned(),
        settings_dir: state.settings_dir.to_string_lossy().into_owned(),
        llm_provider: state
            .acp
            .active_harness_id
            .clone()
            .or_else(|| state.acp.config.harness_id.clone())
            .unwrap_or_else(|| "none".into()),
        model_id: state
            .acp
            .active_model_id
            .clone()
            .or_else(|| state.acp.config.model_id.clone())
            .unwrap_or_default(),
        allow_agent_edits: state.acp.config.allow_openscreen_edits,
        tts_provider_idx: state.tts_provider_idx,
        tts_voice: state.tts_voice.clone(),
        stt_language: state.stt_language.clone(),
        rec_countdown_sec: state.rec_countdown_sec,
        project_title: state.doc.project.title.clone(),
        project_path: state
            .project_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        clips: state.doc.timeline.clips.len(),
        assets: state.doc.assets.len(),
        zoom_ranges: state.doc.zoom_ranges.len(),
        annotations: state.doc.annotations.len(),
        audio_tracks: state.doc.audio_tracks.len(),
        wallpaper: state.wallpaper_value.clone(),
        captions_enabled: state.caption_settings.enabled,
        commit_sha: Some(env!("OPENSCREEN_GIT_SHA").to_owned()),
        gpu_backend: Some(state.gpu_backend_label.clone()),
    };
    build_diagnostics_zip_from_snapshot(&snap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_zip_from_editor_state_has_valid_headers() {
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
        assert!(text.contains("\"commitSha\""));
        assert!(text.contains("\"gpuBackend\""));
        assert!(text.contains(env!("CARGO_PKG_VERSION")));
        assert!(text.contains("settings-redacted.json"));
        assert!(text.contains("project-summary.json"));
    }
}
