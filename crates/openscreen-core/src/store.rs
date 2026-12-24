//! Atomic `.openscreen` project persistence, legacy `.axcut` migration,
//! optimistic concurrency, media registry/relinking, and LRU checkpoints.
//!
//! Mirrors `electron/ai-edition/document-service.ts` and
//! `technical-documentation/architecture/document-model.md`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::document::{
    create_empty_document, parse_document_file, validate_document, AssetKind, AxcutAsset,
    AxcutDocument, AxcutTranscript,
};

pub const PROJECT_FILE_EXTENSION: &str = ".openscreen";
pub const LEGACY_PROJECT_FILE_EXTENSION: &str = ".axcut";
pub const OPEN_IN_EDITOR_FILE: &str = ".open-in-editor.json";
pub const MEDIA_LINKS_FILE: &str = "media_links.json";
pub const CHECKPOINT_LIMIT: usize = 20;

pub const SUPPORTED_VIDEO_EXTENSIONS: &[&str] =
    &[".mp4", ".mov", ".m4v", ".webm", ".mkv", ".avi", ".wmv"];
pub const SUPPORTED_AUDIO_EXTENSIONS: &[&str] = &[
    ".mp3", ".wav", ".m4a", ".aac", ".flac", ".ogg", ".oga", ".opus", ".webm",
];

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Generate a collision-resistant identifier with a domain prefix (`proj_...`, `ckpt_...`).
pub fn next_unique_id(prefix: &str) -> String {
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{prefix}_{nanos:x}_{seq}")
}

/// Format the current UTC wall-clock time as RFC 3339 / ISO-8601 (`YYYY-MM-DDTHH:MM:SS.mmmZ`).
pub fn now_iso8601() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs() as i64;
    let millis = dur.subsec_millis();
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's civil-from-days algorithm (Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// Strict project identifier check matching `^[A-Za-z0-9_-]+$` (`safeProjectId`).
pub fn is_safe_project_id(project_id: &str) -> bool {
    !project_id.is_empty()
        && project_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn validate_project_id(project_id: &str) -> Result<()> {
    if !is_safe_project_id(project_id) {
        bail!("invalid project id `{project_id}`: expected [A-Za-z0-9_-]+");
    }
    Ok(())
}

/// Determine the lowercased extension with leading dot (e.g. `.mp4`).
fn normalized_extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| format!(".{}", ext.to_ascii_lowercase()))
}

/// Classify a media path into `Video` / `Audio` if supported (`.webm` defaults to `Video`).
pub fn asset_kind_for_path(path: &Path) -> Option<AssetKind> {
    let ext = normalized_extension(path)?;
    if SUPPORTED_VIDEO_EXTENSIONS.contains(&ext.as_str()) {
        return Some(AssetKind::Video);
    }
    if SUPPORTED_AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        return Some(AssetKind::Audio);
    }
    None
}

/// Return a human-readable reason if an asset path extension is unsupported for `kind`.
pub fn unsupported_asset_path(path: &Path, kind: Option<AssetKind>) -> Option<String> {
    let Some(ext) = normalized_extension(path) else {
        return Some(format!(
            "Unsupported media file `{}`: missing file extension.",
            path.display()
        ));
    };
    match kind {
        Some(AssetKind::Video) => {
            if SUPPORTED_VIDEO_EXTENSIONS.contains(&ext.as_str()) {
                None
            } else {
                Some(format!(
                    "Unsupported video extension `{ext}`; supported: {}",
                    SUPPORTED_VIDEO_EXTENSIONS.join(", ")
                ))
            }
        }
        Some(AssetKind::Audio) => {
            if SUPPORTED_AUDIO_EXTENSIONS.contains(&ext.as_str()) {
                None
            } else {
                Some(format!(
                    "Unsupported audio extension `{ext}`; supported: {}",
                    SUPPORTED_AUDIO_EXTENSIONS.join(", ")
                ))
            }
        }
        None => {
            if SUPPORTED_VIDEO_EXTENSIONS.contains(&ext.as_str())
                || SUPPORTED_AUDIO_EXTENSIONS.contains(&ext.as_str())
            {
                None
            } else {
                Some(format!("Unsupported media file extension `{ext}`."))
            }
        }
    }
}

/// Write `contents` to `target` atomically via a temporary file in the same directory.
pub fn write_file_atomic(target: &Path, contents: &[u8]) -> Result<()> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to create directory {}", parent.display()))?;

    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{pid}.{seq}"));

    let write_res = (|| -> Result<()> {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp_path)
            .with_context(|| format!("failed to create temp file {}", tmp_path.display()))?;
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        rename_with_retry(&tmp_path, target)?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

fn rename_with_retry(from: &Path, to: &Path) -> Result<()> {
    let mut last_err = None;
    for attempt in 0..5 {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err) => {
                // On Windows antivirus/indexer handles can transiently lock target files.
                last_err = Some(err);
                if attempt < 4 {
                    std::thread::sleep(Duration::from_millis(15 * (attempt as u64 + 1)));
                }
            }
        }
    }
    Err(last_err
        .expect("loop ran at least once")
        .into())
}

/// Summary metadata returned by [`ProjectStore::list_projects`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub file_path: PathBuf,
    pub asset_count: usize,
    pub clip_count: usize,
    pub has_transcript: bool,
    pub schema_version: u32,
}

impl ProjectSummary {
    pub fn from_document(doc: &AxcutDocument, file_path: PathBuf) -> Self {
        let has_transcript = doc
            .transcript
            .as_ref()
            .is_some_and(|t| !t.words.is_empty())
            || doc.transcripts.iter().any(|t| !t.words.is_empty());
        Self {
            id: doc.project.id.clone(),
            title: doc.project.title.clone(),
            created_at: doc.project.created_at.clone(),
            updated_at: doc.project.updated_at.clone(),
            file_path,
            asset_count: doc.assets.len(),
            clip_count: doc.timeline.clips.len(),
            has_transcript,
            schema_version: doc.schema_version,
        }
    }
}

/// Version token captured by [`ProjectStore::get_project_for_update`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectVersion {
    pub generation: u64,
    pub raw: String,
}

/// Result of [`ProjectStore::save_project_if_unchanged`].
#[derive(Debug, Clone, PartialEq)]
pub enum SaveIfUnchangedOutcome {
    Saved(Box<AxcutDocument>),
    Conflict,
    OpenInEditor(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedProjectRead {
    pub file_path: PathBuf,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectsReadReport {
    pub documents: Vec<AxcutDocument>,
    pub errors: Vec<FailedProjectRead>,
}

struct ProjectsWithPaths {
    documents: Vec<(AxcutDocument, PathBuf)>,
    errors: Vec<FailedProjectRead>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenInEditorMarker {
    pid: u32,
    project_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct MediaLinksFile {
    #[serde(default)]
    links: HashMap<String, String>,
}

/// Input payload when registering a new asset on an existing project.
#[derive(Debug, Clone)]
pub struct AddAssetInput {
    pub id: Option<String>,
    pub kind: Option<AssetKind>,
    pub label: Option<String>,
    pub path: PathBuf,
    pub duration_sec: Option<f64>,
}

/// Insert/update an asset inside `doc` while enforcing `primary_asset_id` invariants.
pub fn document_with_asset(mut doc: AxcutDocument, asset: AxcutAsset) -> AxcutDocument {
    let is_video = asset.kind != AssetKind::Audio;
    if let Some(existing) = doc.assets.iter_mut().find(|a| a.id == asset.id) {
        *existing = asset;
    } else {
        let asset_id = asset.id.clone();
        doc.assets.push(asset);
        if is_video && doc.project.primary_asset_id.is_none() {
            doc.project.primary_asset_id = Some(asset_id);
        }
    }
    doc
}

/// Remove `asset_id` from `doc`, reassign `primary_asset_id` to the next video asset if needed,
/// and purge dependent clips, trim ranges, audio tracks, and transcripts.
pub fn document_without_asset(mut doc: AxcutDocument, asset_id: &str) -> AxcutDocument {
    doc.assets.retain(|a| a.id != asset_id);
    if doc.project.primary_asset_id.as_deref() == Some(asset_id) {
        doc.project.primary_asset_id = doc
            .assets
            .iter()
            .find(|a| a.kind != AssetKind::Audio)
            .map(|a| a.id.clone());
    }
    doc.timeline.clips.retain(|c| c.asset_id != asset_id);
    doc.timeline.erased_narration.retain_mut(|e| {
        e.takes.retain(|t| t.asset_id != asset_id);
        doc.timeline.clips.iter().any(|c| c.id == e.clip_id)
    });
    doc.timeline.trim_ranges.retain(|t| t.asset_id != asset_id);
    doc.audio_tracks.retain(|t| t.asset_id != asset_id);
    doc.transcripts.retain(|t| t.asset_id != asset_id);
    if doc
        .transcript
        .as_ref()
        .is_some_and(|t| t.asset_id == asset_id)
    {
        doc.transcript = doc.transcripts.first().cloned();
    }
    doc
}

/// Resolve missing asset paths via the optional `media_links.json` registry or sibling files
/// sitting alongside the `.openscreen` project file.
pub fn relink_document_media(
    mut doc: AxcutDocument,
    media_registry_dir: Option<&Path>,
    project_file_dir: Option<&Path>,
) -> AxcutDocument {
    let links = media_registry_dir
        .and_then(|dir| fs::read_to_string(dir.join(MEDIA_LINKS_FILE)).ok())
        .and_then(|raw| serde_json::from_str::<MediaLinksFile>(&raw).ok())
        .map(|f| f.links)
        .unwrap_or_default();

    let resolve_candidate = |original: &str| -> Option<String> {
        let p = Path::new(original);
        if p.is_file() {
            return None;
        }
        if let Some(mapped) = links.get(original) {
            if Path::new(mapped).is_file() {
                return Some(mapped.clone());
            }
        }
        if let Some(file_name) = p.file_name().and_then(|n| n.to_str()) {
            if let Some(mapped) = links.get(file_name) {
                if Path::new(mapped).is_file() {
                    return Some(mapped.clone());
                }
            }
            if let Some(dir) = project_file_dir {
                let sibling = dir.join(file_name);
                if sibling.is_file() {
                    return Some(sibling.to_string_lossy().into_owned());
                }
            }
        }
        None
    };

    for asset in &mut doc.assets {
        if let Some(relinked) = resolve_candidate(&asset.original_path) {
            asset.original_path = relinked;
        }
        if let Some(cam) = &mut asset.camera_track {
            let sources = [&mut cam.recorded_source_path, &mut cam.avatar_source_path]
                .into_iter().flatten();
            let passages = cam.narration_camera.iter_mut()
                .flat_map(|layer| layer.passages.iter_mut().map(|p| &mut p.path));
            for path in std::iter::once(&mut cam.source_path).chain(sources).chain(passages) {
                if let Some(relinked) = resolve_candidate(path) { *path = relinked; }
            }
        }
        if let Some(proxy) = &asset.proxy_path {
            if let Some(relinked) = resolve_candidate(proxy) {
                asset.proxy_path = Some(relinked);
            }
        }
    }
    crate::narration_clips::relocate_missing_holds(&mut doc);
    doc
}

/// Summary of an in-memory project checkpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointSummary {
    pub checkpoint_id: String,
    pub project_id: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone)]
struct CheckpointEntry {
    summary: CheckpointSummary,
    snapshot_json: String,
}

/// Bounded LRU in-memory checkpoint store (up to [`CHECKPOINT_LIMIT`] entries).
#[derive(Debug)]
pub struct CheckpointStore {
    capacity: usize,
    entries: VecDeque<CheckpointEntry>,
}

impl Default for CheckpointStore {
    fn default() -> Self {
        Self::new(CHECKPOINT_LIMIT)
    }
}

impl CheckpointStore {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: VecDeque::new(),
        }
    }

    pub fn create(&mut self, doc: &AxcutDocument, label: Option<String>) -> Result<CheckpointSummary> {
        let snapshot_json = serde_json::to_string(doc)?;
        let summary = CheckpointSummary {
            checkpoint_id: next_unique_id("ckpt"),
            project_id: doc.project.id.clone(),
            created_at: now_iso8601(),
            label,
        };
        while self.entries.len() >= self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(CheckpointEntry {
            summary: summary.clone(),
            snapshot_json,
        });
        Ok(summary)
    }

    pub fn has_for_project(&self, project_id: &str) -> bool {
        self.entries
            .iter()
            .any(|e| e.summary.project_id == project_id)
    }

    pub fn read(
        &self,
        project_id: &str,
        checkpoint_id: Option<&str>,
    ) -> Result<Option<AxcutDocument>> {
        let found = match checkpoint_id {
            Some(id) => self
                .entries
                .iter()
                .rev()
                .find(|e| e.summary.project_id == project_id && e.summary.checkpoint_id == id),
            None => self
                .entries
                .iter()
                .rev()
                .find(|e| e.summary.project_id == project_id),
        };
        match found {
            Some(entry) => Ok(Some(serde_json::from_str(&entry.snapshot_json)?)),
            None => Ok(None),
        }
    }

    /// Restore the requested (or latest) checkpoint for `current_doc.project.id`,
    /// preserving any transcripts added since the checkpoint for assets that had none then.
    pub fn restore(
        &self,
        current_doc: &AxcutDocument,
        checkpoint_id: Option<&str>,
    ) -> Result<AxcutDocument> {
        let Some(restored) = self.read(&current_doc.project.id, checkpoint_id)? else {
            bail!(
                "no checkpoint found for project `{}`",
                current_doc.project.id
            );
        };
        Ok(keep_transcripts_made_since(restored, current_doc))
    }

    pub fn clear_project(&mut self, project_id: &str) {
        self.entries.retain(|e| e.summary.project_id != project_id);
    }
}

/// Preserve transcripts created on `current_doc` after a checkpoint was taken when the
/// checkpoint did not already have a transcript for that `asset_id` (`keepTranscriptsMadeSince`).
pub fn keep_transcripts_made_since(
    mut restored: AxcutDocument,
    current_doc: &AxcutDocument,
) -> AxcutDocument {
    let existing_assets: HashSet<String> = restored
        .transcripts
        .iter()
        .map(|t| t.asset_id.clone())
        .chain(restored.transcript.iter().map(|t| t.asset_id.clone()))
        .collect();

    let mut additions: Vec<AxcutTranscript> = Vec::new();
    for tr in &current_doc.transcripts {
        if !existing_assets.contains(&tr.asset_id) {
            additions.push(tr.clone());
        }
    }
    if let Some(tr) = &current_doc.transcript {
        if !existing_assets.contains(&tr.asset_id)
            && !additions.iter().any(|a| a.asset_id == tr.asset_id)
        {
            additions.push(tr.clone());
        }
    }

    if !additions.is_empty() {
        restored.transcripts.extend(additions);
        if restored.transcript.is_none() {
            let primary_match = restored.project.primary_asset_id.as_ref().and_then(|pid| {
                restored
                    .transcripts
                    .iter()
                    .find(|t| &t.asset_id == pid)
                    .cloned()
            });
            restored.transcript = primary_match.or_else(|| restored.transcripts.first().cloned());
        }
    }
    restored
}

/// Persistent `.openscreen` project repository with optimistic concurrency and checkpoints.
#[derive(Debug)]
pub struct ProjectStore {
    projects_root: PathBuf,
    media_registry_dir: Option<PathBuf>,
    generations: Mutex<HashMap<String, u64>>,
    checkpoints: Mutex<CheckpointStore>,
}

impl ProjectStore {
    pub fn new(projects_root: impl Into<PathBuf>) -> Self {
        Self {
            projects_root: projects_root.into(),
            media_registry_dir: None,
            generations: Mutex::new(HashMap::new()),
            checkpoints: Mutex::new(CheckpointStore::default()),
        }
    }

    pub fn with_media_registry(
        projects_root: impl Into<PathBuf>,
        media_registry_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            projects_root: projects_root.into(),
            media_registry_dir: Some(media_registry_dir.into()),
            generations: Mutex::new(HashMap::new()),
            checkpoints: Mutex::new(CheckpointStore::default()),
        }
    }

    pub fn projects_root(&self) -> &Path {
        &self.projects_root
    }

    pub fn file_for(&self, project_id: &str) -> PathBuf {
        self.projects_root
            .join(format!("{project_id}{PROJECT_FILE_EXTENSION}"))
    }

    pub fn legacy_file_for(&self, project_id: &str) -> PathBuf {
        self.projects_root
            .join(format!("{project_id}{LEGACY_PROJECT_FILE_EXTENSION}"))
    }

    /// Extract the project ID if `file_path` lives directly under `projects_root`.
    pub fn stored_project_id(&self, file_path: &Path) -> Option<String> {
        let parent = file_path.parent()?;
        let norm_parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        let norm_root =
            fs::canonicalize(&self.projects_root).unwrap_or_else(|_| self.projects_root.clone());
        if norm_parent != norm_root {
            return None;
        }
        let name = file_path.file_name()?.to_str()?;
        for ext in [PROJECT_FILE_EXTENSION, LEGACY_PROJECT_FILE_EXTENSION] {
            if let Some(stem) = name.strip_suffix(ext) {
                if is_safe_project_id(stem) {
                    return Some(stem.to_string());
                }
            }
        }
        None
    }

    fn touch_generation(&self, project_id: &str) -> u64 {
        let mut gens = self.generations.lock().expect("generations mutex poisoned");
        let next = gens.get(project_id).copied().unwrap_or(0) + 1;
        gens.insert(project_id.to_string(), next);
        next
    }

    fn current_generation(&self, project_id: &str) -> Option<u64> {
        self.generations
            .lock()
            .expect("generations mutex poisoned")
            .get(project_id)
            .copied()
    }

    fn document_matches_id(raw: &str, project_id: &str) -> bool {
        #[derive(Deserialize)]
        struct ProjectIdField {
            id: String,
        }
        #[derive(Deserialize)]
        struct DocIdHeader {
            project: ProjectIdField,
        }
        if let Ok(header) = serde_json::from_str::<DocIdHeader>(raw) {
            return header.project.id == project_id;
        }
        parse_document_file(raw).is_ok_and(|doc| doc.project.id == project_id)
    }

    fn save_target_for(&self, project_id: &str, existing_path: &Path) -> PathBuf {
        let is_openscreen = existing_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(PROJECT_FILE_EXTENSION));
        if is_openscreen {
            existing_path.to_path_buf()
        } else {
            self.file_for(project_id)
        }
    }

    fn resolve_project_files(&self) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
        let mut openscreen_paths = Vec::new();
        let mut legacy_paths = Vec::new();
        if !self.projects_root.exists() {
            return Ok((openscreen_paths, legacy_paths));
        }
        for entry in fs::read_dir(&self.projects_root)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if let Some(stem) = name.strip_suffix(PROJECT_FILE_EXTENSION) {
                if is_safe_project_id(stem) {
                    openscreen_paths.push(path);
                }
            } else if let Some(stem) = name.strip_suffix(LEGACY_PROJECT_FILE_EXTENSION) {
                if is_safe_project_id(stem) {
                    legacy_paths.push(path);
                }
            }
        }
        openscreen_paths.sort();
        legacy_paths.sort();
        Ok((openscreen_paths, legacy_paths))
    }

    fn scan_project_file(&self, project_id: &str) -> Result<Option<(String, PathBuf)>> {
        let (openscreen_paths, legacy_paths) = self.resolve_project_files()?;
        for path in openscreen_paths.into_iter().chain(legacy_paths) {
            let Ok(raw) = fs::read_to_string(&path) else {
                continue;
            };
            if Self::document_matches_id(&raw, project_id) {
                return Ok(Some((raw, path)));
            }
        }
        Ok(None)
    }

    fn read_project_raw(&self, project_id: &str) -> Result<(String, PathBuf)> {
        validate_project_id(project_id)?;
        let canonical = self.file_for(project_id);
        match fs::read_to_string(&canonical) {
            Ok(raw) => return Ok((raw, canonical)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("failed to read project {}", canonical.display()))
            }
        }
        let legacy = self.legacy_file_for(project_id);
        match fs::read_to_string(&legacy) {
            Ok(raw) => return Ok((raw, legacy)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("failed to read project {}", legacy.display()))
            }
        }
        if let Some(found) = self.scan_project_file(project_id)? {
            return Ok(found);
        }
        bail!("project `{project_id}` not found")
    }

    fn parse_and_relink(&self, raw: &str, file_path: &Path) -> Result<AxcutDocument> {
        let doc = parse_document_file(raw)?;
        Ok(relink_document_media(
            doc,
            self.media_registry_dir.as_deref(),
            file_path.parent(),
        ))
    }

    pub fn create_project(&self, title: &str) -> Result<AxcutDocument> {
        fs::create_dir_all(&self.projects_root)?;
        let project_id = next_unique_id("proj");
        let clean_title = match title.trim() {
            "" => "Untitled Project",
            other => other,
        };
        let now = now_iso8601();
        let doc = create_empty_document(&project_id, clean_title, &now);
        self.save_project(doc)
    }

    pub fn get_project(&self, project_id: &str) -> Result<AxcutDocument> {
        Ok(self.get_project_for_update(project_id)?.0)
    }

    pub fn get_project_for_update(
        &self,
        project_id: &str,
    ) -> Result<(AxcutDocument, ProjectVersion)> {
        let generation = self.touch_generation(project_id);
        let (raw, file_path) = self.read_project_raw(project_id)?;
        let doc = self.parse_and_relink(&raw, &file_path)?;
        Ok((doc, ProjectVersion { generation, raw }))
    }

    pub fn save_project(&self, mut doc: AxcutDocument) -> Result<AxcutDocument> {
        validate_project_id(&doc.project.id)?;
        doc.project.updated_at = now_iso8601();
        validate_document(&doc)?;
        let canonical = self.file_for(&doc.project.id);
        let target = if canonical.is_file() {
            canonical
        } else {
            match self.scan_project_file(&doc.project.id)? {
                Some((_, existing_path)) => self.save_target_for(&doc.project.id, &existing_path),
                None => canonical,
            }
        };
        let json = serde_json::to_string_pretty(&doc)?;
        self.touch_generation(&doc.project.id);
        write_file_atomic(&target, json.as_bytes())?;
        Ok(doc)
    }

    /// The file `save_project` writes for a stored project, custom file names included.
    pub fn project_path(&self, project_id: &str) -> Result<PathBuf> {
        let (_, existing_path) = self.read_project_raw(project_id)?;
        Ok(self.save_target_for(project_id, &existing_path))
    }

    pub fn save_project_if_unchanged(
        &self,
        mut doc: AxcutDocument,
        version: &ProjectVersion,
    ) -> Result<SaveIfUnchangedOutcome> {
        validate_project_id(&doc.project.id)?;
        if let Some(open_id) = self.project_open_in_editor()? {
            if open_id == doc.project.id {
                return Ok(SaveIfUnchangedOutcome::OpenInEditor(open_id));
            }
        }
        if self.current_generation(&doc.project.id) != Some(version.generation) {
            return Ok(SaveIfUnchangedOutcome::Conflict);
        }
        let Ok((disk_raw, existing_path)) = self.read_project_raw(&doc.project.id) else {
            return Ok(SaveIfUnchangedOutcome::Conflict);
        };
        if disk_raw != version.raw {
            return Ok(SaveIfUnchangedOutcome::Conflict);
        }
        doc.project.updated_at = now_iso8601();
        validate_document(&doc)?;
        let target = self.save_target_for(&doc.project.id, &existing_path);
        let json = serde_json::to_string_pretty(&doc)?;
        self.touch_generation(&doc.project.id);
        write_file_atomic(&target, json.as_bytes())?;
        Ok(SaveIfUnchangedOutcome::Saved(Box::new(doc)))
    }

    fn read_all_projects_with_paths(&self) -> Result<ProjectsWithPaths> {
        let mut documents = Vec::new();
        let mut errors = Vec::new();
        if !self.projects_root.exists() {
            return Ok(ProjectsWithPaths { documents, errors });
        }

        // Collect canonical `.openscreen` files first; keep `.axcut` only if no `.openscreen` shares its stem.
        let (openscreen_paths, legacy_paths) = self.resolve_project_files()?;
        let mut by_stem: HashMap<String, PathBuf> = HashMap::new();
        for path in openscreen_paths {
            if let Some(stem) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(PROJECT_FILE_EXTENSION))
            {
                by_stem.insert(stem.to_string(), path);
            }
        }
        for path in legacy_paths {
            if let Some(stem) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(LEGACY_PROJECT_FILE_EXTENSION))
            {
                by_stem.entry(stem.to_string()).or_insert(path);
            }
        }

        for path in by_stem.into_values() {
            match fs::read_to_string(&path)
                .map_err(anyhow::Error::from)
                .and_then(|raw| self.parse_and_relink(&raw, &path))
            {
                Ok(doc) => documents.push((doc, path)),
                Err(err) => errors.push(FailedProjectRead {
                    file_path: path,
                    error: format!("{err:#}"),
                }),
            }
        }

        documents.sort_by(|a, b| b.0.project.updated_at.cmp(&a.0.project.updated_at));
        Ok(ProjectsWithPaths { documents, errors })
    }

    pub fn read_all_projects_report(&self) -> Result<ProjectsReadReport> {
        let report = self.read_all_projects_with_paths()?;
        Ok(ProjectsReadReport {
            documents: report.documents.into_iter().map(|(doc, _)| doc).collect(),
            errors: report.errors,
        })
    }

    pub fn list_projects(&self) -> Result<Vec<ProjectSummary>> {
        let report = self.read_all_projects_with_paths()?;
        Ok(report
            .documents
            .into_iter()
            .map(|(doc, path)| ProjectSummary::from_document(&doc, path))
            .collect())
    }

    pub fn delete_project(&self, project_id: &str) -> Result<()> {
        validate_project_id(project_id)?;
        for path in [self.file_for(project_id), self.legacy_file_for(project_id)] {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
        }
        self.checkpoints
            .lock()
            .expect("checkpoints mutex poisoned")
            .clear_project(project_id);
        Ok(())
    }

    /// Rename legacy `*.axcut` files to `*.openscreen`, removing stale duplicates.
    pub fn migrate_legacy_axcut_extensions(&self) -> Result<usize> {
        if !self.projects_root.exists() {
            return Ok(0);
        }
        let mut migrated = 0usize;
        for entry in fs::read_dir(&self.projects_root)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(id) = name.strip_suffix(LEGACY_PROJECT_FILE_EXTENSION) else {
                continue;
            };
            if !is_safe_project_id(id) {
                continue;
            }
            let canonical = self.file_for(id);
            if canonical.exists() {
                fs::remove_file(&path)?;
            } else {
                rename_with_retry(&path, &canonical)?;
            }
            migrated += 1;
        }
        Ok(migrated)
    }

    pub fn mark_open_in_editor(&self, project_id: Option<&str>, pid: u32) -> Result<()> {
        let marker_path = self.projects_root.join(OPEN_IN_EDITOR_FILE);
        match project_id {
            Some(id) => {
                validate_project_id(id)?;
                let marker = OpenInEditorMarker {
                    pid,
                    project_id: id.to_string(),
                };
                write_file_atomic(&marker_path, serde_json::to_string(&marker)?.as_bytes())
            }
            None => match fs::remove_file(&marker_path) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(err) => Err(err.into()),
            },
        }
    }

    pub fn project_open_in_editor(&self) -> Result<Option<String>> {
        let marker_path = self.projects_root.join(OPEN_IN_EDITOR_FILE);
        let raw = match fs::read_to_string(&marker_path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        let Ok(marker) = serde_json::from_str::<OpenInEditorMarker>(&raw) else {
            return Ok(None);
        };
        if is_safe_project_id(&marker.project_id) {
            Ok(Some(marker.project_id))
        } else {
            Ok(None)
        }
    }

    pub fn register_media_link(&self, original_key: &str, resolved_path: &Path) -> Result<()> {
        let Some(registry_dir) = &self.media_registry_dir else {
            bail!("media registry directory is not configured on ProjectStore");
        };
        let links_path = registry_dir.join(MEDIA_LINKS_FILE);
        let mut links_file = fs::read_to_string(&links_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<MediaLinksFile>(&raw).ok())
            .unwrap_or_default();
        links_file.links.insert(
            original_key.to_string(),
            resolved_path.to_string_lossy().into_owned(),
        );
        write_file_atomic(
            &links_path,
            serde_json::to_string_pretty(&links_file)?.as_bytes(),
        )
    }

    pub fn add_asset(&self, project_id: &str, input: AddAssetInput) -> Result<AxcutDocument> {
        if let Some(reason) = unsupported_asset_path(&input.path, input.kind) {
            bail!("{reason}");
        }
        let kind = input
            .kind
            .or_else(|| asset_kind_for_path(&input.path))
            .context("could not infer asset kind from path")?;
        let doc = self.get_project(project_id)?;
        let abs_path = if input.path.is_absolute() {
            input.path.clone()
        } else {
            std::env::current_dir()?.join(&input.path)
        };
        let size_bytes = fs::metadata(&abs_path).ok().map(|m| m.len());
        let label = input.label.unwrap_or_else(|| {
            abs_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("asset")
                .to_string()
        });
        let asset = AxcutAsset {
            id: input.id.unwrap_or_else(|| next_unique_id("asset")),
            kind,
            label,
            original_path: abs_path.to_string_lossy().into_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: input.duration_sec,
            size_bytes,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        };
        let updated = document_with_asset(doc, asset);
        self.save_project(updated)
    }

    pub fn remove_asset(&self, project_id: &str, asset_id: &str) -> Result<AxcutDocument> {
        let doc = self.get_project(project_id)?;
        let updated = document_without_asset(doc, asset_id);
        self.save_project(updated)
    }

    pub fn create_checkpoint(
        &self,
        doc: &AxcutDocument,
        label: Option<String>,
    ) -> Result<CheckpointSummary> {
        self.checkpoints
            .lock()
            .expect("checkpoints mutex poisoned")
            .create(doc, label)
    }

    pub fn has_checkpoint(&self, project_id: &str) -> bool {
        self.checkpoints
            .lock()
            .expect("checkpoints mutex poisoned")
            .has_for_project(project_id)
    }

    pub fn read_checkpoint(
        &self,
        project_id: &str,
        checkpoint_id: Option<&str>,
    ) -> Result<Option<AxcutDocument>> {
        self.checkpoints
            .lock()
            .expect("checkpoints mutex poisoned")
            .read(project_id, checkpoint_id)
    }

    pub fn restore_checkpoint(
        &self,
        current_doc: &AxcutDocument,
        checkpoint_id: Option<&str>,
    ) -> Result<AxcutDocument> {
        self.checkpoints
            .lock()
            .expect("checkpoints mutex poisoned")
            .restore(current_doc, checkpoint_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{AxcutWord, TranscriptSegmentKind, AxcutTranscriptSegment};

    fn temp_test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_store_test_{name}_{}",
            next_unique_id("t")
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn project_id_and_asset_extension_guards() {
        assert!(is_safe_project_id("proj_123-abc"));
        assert!(!is_safe_project_id(""));
        assert!(!is_safe_project_id("../escape"));
        assert!(!is_safe_project_id("a/b"));

        assert_eq!(asset_kind_for_path(Path::new("clip.MP4")), Some(AssetKind::Video));
        assert_eq!(asset_kind_for_path(Path::new("voice.wav")), Some(AssetKind::Audio));
        assert!(unsupported_asset_path(Path::new("notes.txt"), None).is_some());
        assert!(unsupported_asset_path(Path::new("voice.mp3"), Some(AssetKind::Video)).is_some());
        assert!(unsupported_asset_path(Path::new("clip.mp4"), Some(AssetKind::Video)).is_none());
    }

    #[test]
    fn atomic_create_load_save_list_and_legacy_axcut_migration() {
        let dir = temp_test_dir("crud");
        let store = ProjectStore::new(&dir);

        let created = store.create_project("  Demo Talk  ").unwrap();
        assert_eq!(created.project.title, "Demo Talk");
        assert!(store.file_for(&created.project.id).is_file());

        // Write a legacy `.axcut` project alongside it.
        let mut legacy_doc = create_empty_document("legacy_proj", "Legacy", "2026-01-01T00:00:00Z");
        legacy_doc.project.updated_at = "2025-01-01T00:00:00Z".to_string();
        let legacy_path = store.legacy_file_for("legacy_proj");
        write_file_atomic(
            &legacy_path,
            serde_json::to_string(&legacy_doc).unwrap().as_bytes(),
        )
        .unwrap();

        let listed = store.list_projects().unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, created.project.id);
        assert_eq!(listed[1].id, "legacy_proj");

        let migrated = store.migrate_legacy_axcut_extensions().unwrap();
        assert_eq!(migrated, 1);
        assert!(!legacy_path.exists());
        assert!(store.file_for("legacy_proj").is_file());

        // storedProjectId rejects external paths and accepts files inside root.
        assert_eq!(
            store.stored_project_id(&store.file_for(&created.project.id)),
            Some(created.project.id.clone())
        );
        assert_eq!(store.stored_project_id(Path::new("C:/other/proj.openscreen")), None);

        store.delete_project("legacy_proj").unwrap();
        assert_eq!(store.list_projects().unwrap().len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn optimistic_concurrency_and_open_in_editor_guard() {
        let dir = temp_test_dir("concurrency");
        let store = ProjectStore::new(&dir);
        let doc = store.create_project("Concurrency").unwrap();
        let id = doc.project.id.clone();

        let (mut loaded, ver1) = store.get_project_for_update(&id).unwrap();
        // Another read bumps generation, so saving against `ver1` conflicts.
        let _ = store.get_project_for_update(&id).unwrap();
        loaded.project.title = "Mutated".to_string();
        assert_eq!(
            store.save_project_if_unchanged(loaded.clone(), &ver1).unwrap(),
            SaveIfUnchangedOutcome::Conflict
        );

        let (mut loaded2, ver2) = store.get_project_for_update(&id).unwrap();
        loaded2.project.title = "Mutated 2".to_string();

        // Mark open in editor -> refuses save with OpenInEditor.
        store.mark_open_in_editor(Some(&id), 4242).unwrap();
        assert_eq!(
            store.save_project_if_unchanged(loaded2.clone(), &ver2).unwrap(),
            SaveIfUnchangedOutcome::OpenInEditor(id.clone())
        );

        store.mark_open_in_editor(None, 4242).unwrap();
        match store.save_project_if_unchanged(loaded2, &ver2).unwrap() {
            SaveIfUnchangedOutcome::Saved(saved) => assert_eq!(saved.project.title, "Mutated 2"),
            other => panic!("expected Saved, got {other:?}"),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn checkpoint_lru_and_preserves_new_transcripts_on_restore() {
        let dir = temp_test_dir("ckpt");
        let store = ProjectStore::new(&dir);
        let mut doc = store.create_project("Ckpt").unwrap();

        let first = store.create_checkpoint(&doc, Some("initial".into())).unwrap();
        assert!(store.has_checkpoint(&doc.project.id));

        // Simulate a transcription completing after checkpoint was taken.
        let transcript = AxcutTranscript {
            asset_id: "asset_1".into(),
            language: "en".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![AxcutTranscriptSegment {
                id: "seg_1".into(),
                kind: TranscriptSegmentKind::Speech,
                start_sec: 0.0,
                end_sec: 1.0,
                text: "hello".into(),
                word_ids: vec!["w_1".into()],
            }],
            words: vec![AxcutWord {
                fragment_of: None,
                keep_voice: false,
                camera_requested: None,
                id: "w_1".into(),
                segment_id: "seg_1".into(),
                start_sec: 0.1,
                end_sec: 0.5,
                text: "hello".into(),
                original_text: None,
                source: None,
            }],
        };
        doc.project.title = "After Edit".into();
        doc.transcripts.push(transcript.clone());
        doc.transcript = Some(transcript);

        let restored = store
            .restore_checkpoint(&doc, Some(&first.checkpoint_id))
            .unwrap();
        assert_eq!(restored.project.title, "Ckpt");
        assert_eq!(restored.transcripts.len(), 1);
        assert!(restored.transcript.is_some());

        // Check LRU eviction at CHECKPOINT_LIMIT = 20.
        let mut ckpt_store = CheckpointStore::new(2);
        let c1 = ckpt_store.create(&doc, None).unwrap();
        let _c2 = ckpt_store.create(&doc, None).unwrap();
        let c3 = ckpt_store.create(&doc, None).unwrap();
        assert!(ckpt_store
            .read(&doc.project.id, Some(&c1.checkpoint_id))
            .unwrap()
            .is_none());
        assert!(ckpt_store
            .read(&doc.project.id, Some(&c3.checkpoint_id))
            .unwrap()
            .is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn media_registry_relink_and_sibling_fallback() {
        let dir = temp_test_dir("relink");
        let reg_dir = dir.join("reg");
        let media_dir = dir.join("relocated");
        fs::create_dir_all(&media_dir).unwrap();
        let actual_video = media_dir.join("recording.mp4");
        fs::write(&actual_video, b"fake-mp4").unwrap();

        let store = ProjectStore::with_media_registry(&dir, &reg_dir);
        store
            .register_media_link("/old/machine/recording.mp4", &actual_video)
            .unwrap();

        let mut doc = create_empty_document("relink_p", "Relink", "2026-01-01T00:00:00Z");
        let asset = AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "Screen".into(),
            original_path: "/old/machine/recording.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(5.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        };
        doc = document_with_asset(doc, asset);
        let relinked = relink_document_media(doc, Some(&reg_dir), Some(&dir));
        assert_eq!(
            relinked.assets[0].original_path,
            actual_video.to_string_lossy().as_ref()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_filename_projects_list_resolve_and_save_in_place() {
        let dir = temp_test_dir("custom_filename");
        let store = ProjectStore::new(&dir);

        let custom_doc = create_empty_document(
            "proj_custom",
            "Custom Named Demo",
            "2026-06-01T00:00:00Z",
        );
        let custom_path = dir.join("my-demo-project.openscreen");
        write_file_atomic(
            &custom_path,
            serde_json::to_string_pretty(&custom_doc).unwrap().as_bytes(),
        )
        .unwrap();

        // list_projects reports the real on-disk file path rather than `<id>.openscreen`.
        let listed = store.list_projects().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "proj_custom");
        assert_eq!(listed[0].file_path, custom_path);

        // get_project resolves by id across custom filenames.
        let loaded = store.get_project("proj_custom").unwrap();
        assert_eq!(loaded.project.title, "Custom Named Demo");
        assert_eq!(store.project_path("proj_custom").unwrap(), custom_path);

        // save_project_if_unchanged updates the real file in place without creating `<id>.openscreen`.
        let (mut to_edit, ver) = store.get_project_for_update("proj_custom").unwrap();
        to_edit.project.title = "Updated In Place".to_string();
        match store.save_project_if_unchanged(to_edit, &ver).unwrap() {
            SaveIfUnchangedOutcome::Saved(saved) => {
                assert_eq!(saved.project.title, "Updated In Place");
            }
            other => panic!("expected Saved, got {other:?}"),
        }
        assert!(custom_path.is_file());
        assert!(!store.file_for("proj_custom").exists());
        assert_eq!(
            store.get_project("proj_custom").unwrap().project.title,
            "Updated In Place"
        );

        // save_project also updates the custom filename in place.
        let mut again = store.get_project("proj_custom").unwrap();
        again.project.title = "Saved Directly".to_string();
        store.save_project(again).unwrap();
        assert!(custom_path.is_file());
        assert!(!store.file_for("proj_custom").exists());
        assert_eq!(
            store.get_project("proj_custom").unwrap().project.title,
            "Saved Directly"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
