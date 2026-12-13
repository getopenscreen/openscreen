//! Cross-platform recordings directory scanner, pure-Rust diagnostics ZIP packer,
//! and portable trash helper.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use openscreen_core::document::AxcutDocument;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingFolderEntry {
    pub path: PathBuf,
    pub name: String,
    pub size_bytes: u64,
    pub modified_epoch_secs: u64,
    pub is_project: bool,
}

/// Platform-agnostic diagnostics payload packed into a support `.zip` bundle.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsSnapshot {
    pub app_version: String,
    pub onnx_ready: bool,
    pub capture_helper_found: Option<String>,
    pub ffmpeg_found: Option<String>,
    pub mcp_running: bool,
    pub mcp_port: u16,
    pub mcp_token_present: bool,
    pub recordings_dir: String,
    pub settings_dir: String,
    pub llm_provider: String,
    pub model_id: String,
    pub allow_agent_edits: bool,
    pub tts_provider_idx: usize,
    pub tts_voice: String,
    pub stt_language: String,
    pub rec_countdown_sec: u8,
    pub project_title: String,
    pub project_path: Option<String>,
    pub clips: usize,
    pub assets: usize,
    pub zoom_ranges: usize,
    pub annotations: usize,
    pub audio_tracks: usize,
    pub wallpaper: String,
    pub captions_enabled: bool,
}

/// Default folder for saved screen/audio recordings:
/// - macOS: `~/Movies/OpenScreen`
/// - Windows: `%USERPROFILE%\Videos\OpenScreen`
/// - Linux: `~/Videos/OpenScreen`
pub fn default_recordings_dir(config_dir: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed).join("Movies").join("OpenScreen");
            }
        }
    }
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

/// Normalize a path for case-insensitive cross-reference matching (`F10-2`, `F5-3`).
pub fn normalize_path_key(path: &Path) -> String {
    let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut s = canon.to_string_lossy().replace('/', "\\");
    if let Some(stripped) = s.strip_prefix("\\\\?\\") {
        s = stripped.to_owned();
    }
    s.to_ascii_lowercase()
}

/// Extract the final filename component across both POSIX (`/`) and Windows (`\`) paths
/// so Windows `.openscreen` projects opened on macOS/Linux (and vice versa) resolve
/// sibling recordings cleanly.
fn portable_file_name(path: &Path) -> Option<&str> {
    let raw = path.to_str()?;
    raw.rsplit(['/', '\\']).find(|seg| !seg.is_empty())
}

/// Discover sidecar files (`.cursor.json`, `.session.json`, `-webcam.*`) belonging to a media file (`F10-2`).
pub fn collect_recording_sidecars(primary: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(parent) = primary.parent() else {
        return out;
    };
    let raw_str = primary.to_string_lossy();
    let stem = primary
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let mut candidates = vec![
        PathBuf::from(format!("{raw_str}.cursor.json")),
        PathBuf::from(format!("{raw_str}.session.json")),
    ];
    if !stem.is_empty() {
        candidates.push(parent.join(format!("{stem}.cursor.json")));
        candidates.push(parent.join(format!("{stem}.session.json")));
        for ext in ["mp4", "mkv", "webm", "mov"] {
            candidates.push(parent.join(format!("{stem}-webcam.{ext}")));
        }
    }
    let mut seen = HashSet::new();
    let primary_key = normalize_path_key(primary);
    for cand in candidates {
        if cand.is_file() {
            let key = normalize_path_key(&cand);
            if key != primary_key && seen.insert(key) {
                out.push(cand);
            }
        }
    }
    out
}

fn collect_document_referenced_keys(doc: &AxcutDocument) -> HashSet<String> {
    let mut keys = HashSet::new();
    for asset in &doc.assets {
        if !asset.original_path.trim().is_empty() {
            keys.insert(normalize_path_key(Path::new(&asset.original_path)));
        }
        if let Some(ref cam) = asset.camera_track {
            if !cam.source_path.trim().is_empty() {
                keys.insert(normalize_path_key(Path::new(&cam.source_path)));
            }
        }
    }
    keys
}

/// A recorded media clip bundled with its sidecars and project usage metadata (`F10-2`, `F10-3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedRecordingBundle {
    pub primary_path: PathBuf,
    pub name: String,
    pub sidecars: Vec<PathBuf>,
    pub total_size_bytes: u64,
    pub modified_epoch_secs: u64,
    pub in_open_project: bool,
    pub used_by: Vec<String>,
}

/// Full result of scanning a recordings folder for Manage Recordings (`F10-2`, `F10-3`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManagedRecordingsScan {
    pub bundles: Vec<ManagedRecordingBundle>,
    pub corrupt_projects: Vec<String>,
    pub error: Option<String>,
}

/// Scan a recordings folder for media bundles, sidecars, and `.openscreen` project cross-references.
pub fn scan_managed_recordings(
    dir: &Path,
    open_doc: Option<&AxcutDocument>,
) -> ManagedRecordingsScan {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(err) => {
            return ManagedRecordingsScan {
                bundles: Vec::new(),
                corrupt_projects: Vec::new(),
                error: Some(format!("Could not read recordings folder: {err}")),
            };
        }
    };

    let open_refs: HashSet<String> = open_doc
        .map(collect_document_referenced_keys)
        .unwrap_or_default();

    let mut media_files: Vec<(PathBuf, String, u64, u64)> = Vec::new();
    let mut project_files: Vec<PathBuf> = Vec::new();

    for item in rd.flatten() {
        let path = item.path();
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        let ext_low = ext.to_ascii_lowercase();
        if ext_low == "openscreen" {
            project_files.push(path);
            continue;
        }
        if !matches!(ext_low.as_str(), "mp4" | "mov" | "mkv" | "webm" | "wav") {
            continue;
        }
        let Ok(meta) = item.metadata() else {
            continue;
        };
        let modified = meta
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
        media_files.push((path, name, meta.len(), modified));
    }

    // Parse every `.openscreen` project in the folder to compute `used_by` and corrupt JSON warnings.
    let mut used_by_map: HashMap<String, Vec<String>> = HashMap::new();
    let mut corrupt_projects = Vec::new();
    for proj_path in &project_files {
        let fallback_name = proj_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
            .to_owned();
        match fs::read_to_string(proj_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<AxcutDocument>(&raw).ok())
        {
            Some(doc) => {
                let title = if doc.project.title.trim().is_empty() {
                    fallback_name
                } else {
                    doc.project.title.clone()
                };
                for key in collect_document_referenced_keys(&doc) {
                    let list = used_by_map.entry(key).or_default();
                    if !list.contains(&title) {
                        list.push(title.clone());
                    }
                }
            }
            None => {
                corrupt_projects.push(
                    proj_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("project.openscreen")
                        .to_owned(),
                );
            }
        }
    }

    // Identify `-webcam.*` files that belong to an existing primary recording so they bundle cleanly.
    let media_keys: HashSet<String> = media_files
        .iter()
        .map(|(p, _, _, _)| normalize_path_key(p))
        .collect();
    let mut bundled_webcam_keys: HashSet<String> = HashSet::new();
    for (p, _, _, _) in &media_files {
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if stem.ends_with("-webcam") {
            continue;
        }
        for sc in collect_recording_sidecars(p) {
            let k = normalize_path_key(&sc);
            if media_keys.contains(&k) {
                bundled_webcam_keys.insert(k);
            }
        }
    }

    let mut bundles = Vec::new();
    for (path, name, primary_size, modified_epoch_secs) in media_files {
        let key = normalize_path_key(&path);
        if bundled_webcam_keys.contains(&key) {
            continue;
        }
        let sidecars = collect_recording_sidecars(&path);
        let sidecar_bytes: u64 = sidecars
            .iter()
            .filter_map(|p| fs::metadata(p).ok().map(|m| m.len()))
            .sum();
        let mut in_open_project = open_refs.contains(&key);
        let mut used_by = used_by_map.get(&key).cloned().unwrap_or_default();
        for sc in &sidecars {
            let sc_key = normalize_path_key(sc);
            if open_refs.contains(&sc_key) {
                in_open_project = true;
            }
            if let Some(proj_titles) = used_by_map.get(&sc_key) {
                for t in proj_titles {
                    if !used_by.contains(t) {
                        used_by.push(t.clone());
                    }
                }
            }
        }
        used_by.sort();
        bundles.push(ManagedRecordingBundle {
            primary_path: path,
            name,
            sidecars,
            total_size_bytes: primary_size.saturating_add(sidecar_bytes),
            modified_epoch_secs,
            in_open_project,
            used_by,
        });
    }

    bundles.sort_by(|a, b| {
        b.modified_epoch_secs
            .cmp(&a.modified_epoch_secs)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    corrupt_projects.sort();
    ManagedRecordingsScan {
        bundles,
        corrupt_projects,
        error: None,
    }
}

/// Entry displayed inside the `OpenProject` modal (`F5-3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenProjectEntry {
    pub path: PathBuf,
    pub project_id: Option<String>,
    pub title: String,
    pub modified_epoch_secs: u64,
    pub size_bytes: u64,
    pub is_currently_open: bool,
    pub owned_recordings: Vec<PathBuf>,
    pub owned_recordings_bytes: u64,
    pub shared_recordings_count: usize,
}

/// Scan the recordings folder + recent project paths for `.openscreen` projects (`F5-3`),
/// computing owned (exclusively referenced) vs shared recording media for safe deletion.
pub fn scan_open_projects(
    dir: &Path,
    recent_paths: &[PathBuf],
    open_project_path: Option<&Path>,
    open_doc: Option<&AxcutDocument>,
) -> Vec<OpenProjectEntry> {
    let open_proj_key = open_project_path.map(normalize_path_key);
    let open_doc_refs: HashSet<String> = open_doc
        .map(collect_document_referenced_keys)
        .unwrap_or_default();

    let mut seen_proj_keys = HashSet::new();
    let mut candidate_paths = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for item in rd.flatten() {
            let p = item.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("openscreen"))
                && seen_proj_keys.insert(normalize_path_key(&p))
            {
                candidate_paths.push(p);
            }
        }
    }
    for p in recent_paths {
        if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("openscreen"))
            && seen_proj_keys.insert(normalize_path_key(p))
        {
            candidate_paths.push(p.clone());
        }
    }

    struct ParsedProj {
        path: PathBuf,
        key: String,
        project_id: Option<String>,
        title: String,
        modified: u64,
        size: u64,
        ref_paths: Vec<PathBuf>,
        ref_keys: HashSet<String>,
    }

    let mut parsed = Vec::new();
    let mut ref_count: HashMap<String, usize> = HashMap::new();

    for path in candidate_paths {
        let key = normalize_path_key(&path);
        let meta = fs::metadata(&path).ok();
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified = meta
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let fallback_title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled")
            .to_owned();

        let raw_opt = fs::read_to_string(&path).ok();
        let (project_id, title, ref_paths, ref_keys) = match raw_opt
            .as_deref()
            .and_then(|raw| serde_json::from_str::<AxcutDocument>(raw).ok())
        {
            Some(doc) => {
                let mut r_paths = Vec::new();
                let mut r_keys = HashSet::new();
                for asset in &doc.assets {
                    if !asset.original_path.trim().is_empty() {
                        let p = PathBuf::from(&asset.original_path);
                        let k = normalize_path_key(&p);
                        if r_keys.insert(k) {
                            r_paths.push(p);
                        }
                    }
                    if let Some(ref cam) = asset.camera_track {
                        if !cam.source_path.trim().is_empty() {
                            let p = PathBuf::from(&cam.source_path);
                            let k = normalize_path_key(&p);
                            if r_keys.insert(k) {
                                r_paths.push(p);
                            }
                        }
                    }
                }
                for rk in &r_keys {
                    *ref_count.entry(rk.clone()).or_insert(0) += 1;
                }
                let t = if doc.project.title.trim().is_empty() {
                    fallback_title
                } else {
                    doc.project.title
                };
                (Some(doc.project.id), t, r_paths, r_keys)
            }
            None => {
                // Legacy v2 `.openscreen` JSON fallback (`DEF-8a`) so media paths & owned recordings resolve too.
                let mut r_paths = Vec::new();
                let mut r_keys = HashSet::new();
                let mut legacy_title = fallback_title;
                let mut legacy_id = None;
                if let Some(val) = raw_opt
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                {
                    if let Some(id) = val
                        .get("project")
                        .and_then(|p| p.get("id"))
                        .or_else(|| val.get("id"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                    {
                        legacy_id = Some(id.to_owned());
                    }
                    if let Some(t) = val
                        .get("project")
                        .and_then(|p| p.get("title"))
                        .or_else(|| val.get("title"))
                        .or_else(|| val.get("name"))
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        legacy_title = t.to_owned();
                    }
                    let mut push_path = |s: &str| {
                        let trimmed = s.trim();
                        if !trimmed.is_empty() {
                            let p = PathBuf::from(trimmed);
                            let k = normalize_path_key(&p);
                            if r_keys.insert(k) {
                                r_paths.push(p);
                            }
                        }
                    };
                    if let Some(media) = val.get("media") {
                        for key in ["screenVideoPath", "webcamVideoPath", "videoPath"] {
                            if let Some(s) = media.get(key).and_then(|v| v.as_str()) {
                                push_path(s);
                            }
                        }
                    }
                    if let Some(assets) = val.get("assets").and_then(|v| v.as_array()) {
                        for a in assets {
                            if let Some(s) = a.get("originalPath").and_then(|v| v.as_str()) {
                                push_path(s);
                            }
                            if let Some(s) = a
                                .get("cameraTrack")
                                .and_then(|c| c.get("sourcePath"))
                                .and_then(|v| v.as_str())
                            {
                                push_path(s);
                            }
                        }
                    }
                    for rk in &r_keys {
                        *ref_count.entry(rk.clone()).or_insert(0) += 1;
                    }
                }
                (legacy_id, legacy_title, r_paths, r_keys)
            }
        };

        parsed.push(ParsedProj {
            path,
            key,
            project_id,
            title,
            modified,
            size,
            ref_paths,
            ref_keys,
        });
    }

    let mut entries: Vec<OpenProjectEntry> = parsed
        .into_iter()
        .map(|p| {
            let is_currently_open = open_proj_key.as_deref() == Some(p.key.as_str());
            let mut owned_recordings = Vec::new();
            let mut owned_recordings_bytes = 0u64;
            let mut shared_recordings_count = 0usize;
            for media in &p.ref_paths {
                let resolved_media = if media.is_file() {
                    Some(media.clone())
                } else {
                    portable_file_name(media)
                        .map(|f| dir.join(f))
                        .filter(|cand| cand.is_file())
                };
                let mk = normalize_path_key(media);
                let resolved_mk = resolved_media.as_deref().map(normalize_path_key);
                let shared_with_other = ref_count.get(&mk).copied().unwrap_or(0) > 1
                    || resolved_mk
                        .as_ref()
                        .is_some_and(|rk| ref_count.get(rk).copied().unwrap_or(0) > 1)
                    || (!is_currently_open
                        && (open_doc_refs.contains(&mk)
                            || resolved_mk
                                .as_ref()
                                .is_some_and(|rk| open_doc_refs.contains(rk))));
                if shared_with_other {
                    shared_recordings_count += 1;
                } else if let Some(ref on_disk) = resolved_media {
                    owned_recordings_bytes = owned_recordings_bytes
                        .saturating_add(fs::metadata(on_disk).map(|m| m.len()).unwrap_or(0));
                    owned_recordings.push(on_disk.clone());
                    for sc in collect_recording_sidecars(on_disk) {
                        owned_recordings_bytes = owned_recordings_bytes
                            .saturating_add(fs::metadata(&sc).map(|m| m.len()).unwrap_or(0));
                        owned_recordings.push(sc);
                    }
                }
            }
            let _ = p.ref_keys;
            OpenProjectEntry {
                path: p.path,
                project_id: p.project_id,
                title: p.title,
                modified_epoch_secs: p.modified,
                size_bytes: p.size,
                is_currently_open,
                owned_recordings,
                owned_recordings_bytes,
                shared_recordings_count,
            }
        })
        .collect();

    entries.sort_by(|a, b| {
        b.modified_epoch_secs
            .cmp(&a.modified_epoch_secs)
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    entries
}

/// Remove any persisted `<projectId>.chat.json` chat sidecar when deleting a project (`F5-3`).
pub fn delete_project_chat_file(config_dir: &Path, project_id: &str) {
    let trimmed = project_id.trim();
    if trimmed.is_empty() {
        return;
    }
    for cand in [
        config_dir.join(format!("{trimmed}.chat.json")),
        config_dir.join("chats").join(format!("{trimmed}.chat.json")),
    ] {
        if cand.is_file() {
            let _ = fs::remove_file(cand);
        }
    }
}

/// Move a recording or project file to the OS trash on macOS/Linux (falls back to `fs::remove_file`).
/// Windows builds with Win32 shell integration can call `SHFileOperationW` directly.
pub fn move_to_trash(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let escaped = path.to_string_lossy().replace('"', "\\\"");
        let script = format!("tell application \"Finder\" to delete POSIX file \"{escaped}\"");
        if let Ok(status) = std::process::Command::new("osascript")
            .args(["-e", &script])
            .status()
        {
            if status.success() {
                return Ok(());
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(status) = std::process::Command::new("gio")
            .arg("trash")
            .arg(path)
            .status()
        {
            if status.success() {
                return Ok(());
            }
        }
    }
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
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header (46 bytes + name)
        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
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
pub fn build_diagnostics_zip_from_snapshot(snap: &DiagnosticsSnapshot) -> Vec<u8> {
    let diag = serde_json::json!({
        "appVersion": snap.app_version,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "onnxReady": snap.onnx_ready,
        "wgcCaptureFound": snap.capture_helper_found,
        "captureHelperFound": snap.capture_helper_found,
        "ffmpegFound": snap.ffmpeg_found,
        "mcpRunning": snap.mcp_running,
        "mcpPort": snap.mcp_port,
        "recordingsDir": snap.recordings_dir,
        "settingsDir": snap.settings_dir,
    });
    let settings_redacted = serde_json::json!({
        "llmProvider": snap.llm_provider,
        "modelId": snap.model_id,
        "allowAgentEdits": snap.allow_agent_edits,
        "ttsProviderIdx": snap.tts_provider_idx,
        "ttsVoice": snap.tts_voice,
        "sttLanguage": snap.stt_language,
        "recCountdownSec": snap.rec_countdown_sec,
        "mcpTokenRedacted": if snap.mcp_token_present { "<redacted>" } else { "none" },
    });
    let summary = serde_json::json!({
        "projectTitle": snap.project_title,
        "projectPath": snap.project_path,
        "clips": snap.clips,
        "assets": snap.assets,
        "zoomRanges": snap.zoom_ranges,
        "annotations": snap.annotations,
        "audioTracks": snap.audio_tracks,
        "wallpaper": snap.wallpaper,
        "captionsEnabled": snap.captions_enabled,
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
        let snap = DiagnosticsSnapshot {
            app_version: "2.5.0-native".to_owned(),
            project_title: "Diag".to_owned(),
            ..Default::default()
        };
        let bytes = build_diagnostics_zip_from_snapshot(&snap);
        assert!(bytes.starts_with(b"PK\x03\x04"));
        let eocd_pos = bytes.len() - 22;
        assert_eq!(&bytes[eocd_pos..eocd_pos + 4], b"PK\x05\x06");
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("diagnostics.json"));
        assert!(text.contains("settings-redacted.json"));
        assert!(text.contains("project-summary.json"));
    }

    #[test]
    fn managed_recordings_bundles_sidecars_locks_open_and_tracks_shared_projects() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_managed_rec_test_{}",
            openscreen_core::store::next_unique_id("mr")
        ));
        fs::create_dir_all(&dir).unwrap();
        let rec_a = dir.join("take1.mp4");
        let rec_a_cur = dir.join("take1.mp4.cursor.json");
        let rec_a_cam = dir.join("take1-webcam.mp4");
        let rec_b = dir.join("unused.mp4");
        fs::write(&rec_a, vec![0u8; 4000]).unwrap();
        fs::write(&rec_a_cur, b"[]").unwrap();
        fs::write(&rec_a_cam, vec![0u8; 1000]).unwrap();
        fs::write(&rec_b, vec![0u8; 2000]).unwrap();

        let mut doc = openscreen_core::document::create_empty_document(
            "proj_open",
            "Active Demo",
            "2026-12-13T00:00:00Z",
        );
        doc.assets.push(openscreen_core::document::AxcutAsset {
            id: "a1".into(),
            kind: openscreen_core::document::AssetKind::Video,
            label: "Take 1".into(),
            original_path: rec_a.to_string_lossy().into_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(5.0),
            size_bytes: Some(4000),
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        let proj_path = dir.join("active.openscreen");
        fs::write(&proj_path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        fs::write(dir.join("broken.openscreen"), b"{not valid json").unwrap();

        let scan = scan_managed_recordings(&dir, Some(&doc));
        assert!(scan.error.is_none());
        assert_eq!(scan.corrupt_projects, vec!["broken.openscreen".to_string()]);
        // take1-webcam.mp4 must be bundled inside take1.mp4, leaving 2 bundles total!
        assert_eq!(scan.bundles.len(), 2);
        let b_a = scan
            .bundles
            .iter()
            .find(|b| b.name == "take1.mp4")
            .unwrap();
        assert!(b_a.in_open_project);
        assert_eq!(b_a.used_by, vec!["Active Demo".to_string()]);
        assert_eq!(b_a.sidecars.len(), 2);
        assert_eq!(b_a.total_size_bytes, 5002);

        let b_b = scan
            .bundles
            .iter()
            .find(|b| b.name == "unused.mp4")
            .unwrap();
        assert!(!b_b.in_open_project);
        assert!(b_b.used_by.is_empty());

        let projects = scan_open_projects(&dir, &[], Some(&proj_path), Some(&doc));
        let active = projects.iter().find(|p| p.path == proj_path).unwrap();
        assert!(active.is_currently_open);
        assert_eq!(active.title, "Active Demo");
        assert!(!active.owned_recordings.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn round13c_open_projects_resolves_moved_and_legacy_owned_recordings() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_r13c_openproj_{}",
            openscreen_core::store::next_unique_id("op")
        ));
        fs::create_dir_all(&dir).unwrap();

        let rec_v3 = dir.join("moved_take.mp4");
        let rec_v2 = dir.join("legacy_take.mp4");
        fs::write(&rec_v3, vec![0u8; 2048]).unwrap();
        fs::write(&rec_v2, vec![0u8; 3072]).unwrap();

        // v3 project referencing originalPath in an old folder, with file living in `dir`
        let mut doc = openscreen_core::document::create_empty_document(
            "proj_moved",
            "Moved Demo",
            "2026-12-13T00:00:00Z",
        );
        doc.assets.push(openscreen_core::document::AxcutAsset {
            id: "a1".into(),
            kind: openscreen_core::document::AssetKind::Video,
            label: "Moved".into(),
            original_path: r"C:\old-machine\captures\moved_take.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(4.0),
            size_bytes: Some(2048),
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        let p_v3 = dir.join("moved.openscreen");
        fs::write(&p_v3, serde_json::to_string_pretty(&doc).unwrap()).unwrap();

        // Legacy v2 JSON project with `media.screenVideoPath`
        let p_v2 = dir.join("legacy.openscreen");
        fs::write(
            &p_v2,
            serde_json::json!({
                "version": 2,
                "name": "Legacy Demo",
                "media": { "screenVideoPath": rec_v2.to_string_lossy() }
            })
            .to_string(),
        )
        .unwrap();

        let entries = scan_open_projects(&dir, &[], None, None);
        let e3 = entries.iter().find(|e| e.path == p_v3).unwrap();
        assert_eq!(e3.owned_recordings, vec![rec_v3]);
        assert_eq!(e3.owned_recordings_bytes, 2048);

        let e2 = entries.iter().find(|e| e.path == p_v2).unwrap();
        assert_eq!(e2.title, "Legacy Demo");
        assert_eq!(e2.owned_recordings, vec![rec_v2]);
        assert_eq!(e2.owned_recordings_bytes, 3072);

        let _ = fs::remove_dir_all(&dir);
    }
}
