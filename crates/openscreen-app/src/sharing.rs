//! Zero-friction open sharing engine (`openscreen-app`).
//!
//! Pure-Rust, zero-Tokio, zero-OpenScreen-server publishing directly from the user's
//! desktop to their own account:
//! - **Google Drive (`drive.file`)**: 1-click desktop OAuth 2.0 loopback + PKCE, chunked
//!   resumable upload with progress & cancellation, `anyone/reader` share link creation.
//! - **YouTube Unlisted (`youtube.upload`)**: isolated Brand-Account-compatible OAuth flow
//!   (requests ONLY `youtube.upload` with no `include_granted_scopes`), chunked resumable
//!   upload with `privacyStatus: "unlisted"` and auto-chapters from `markers.rs`.
//! - **Tokens live exclusively in [`SecretStore`]** (Windows Credential Manager, macOS
//!   Keychain, Linux Secret Service) under isolated per-provider namespaces
//!   (`openscreen.share.google.drive.*` and `openscreen.share.google.youtube.*`) — never
//!   written in plaintext JSON on disk.
//! - **Local share history** persisted atomically in `<configDir>/share-history.json`.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use openscreen_core::ai_http::{parse_http_url, ParsedHttpUrl};
use openscreen_core::audio_live::project_doc_raw_to_programme_sec;
use openscreen_core::document::AxcutDocument;
use openscreen_core::markers::project_timeline_markers;
use openscreen_core::secrets::{SecretStore, SecretString};
use openscreen_core::store::{now_iso8601, write_file_atomic};
use openscreen_core::stt::sha256_bytes;
use serde::{Deserialize, Serialize};

use crate::mcp_runtime::generate_secure_token;

/// Chunk size for Google resumable uploads: 4 MiB (exact multiple of 256 KiB as required by Google).
pub const RESUMABLE_CHUNK_BYTES: usize = 4 * 1024 * 1024;
pub const SHARE_HISTORY_FILE: &str = "share-history.json";
pub const GOOGLE_OAUTH_CLIENT_FILE: &str = "google-oauth-client.json";
const MAX_SHARE_HISTORY_ENTRIES: usize = 100;

pub const GOOGLE_DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
pub const YOUTUBE_UPLOAD_SCOPE: &str = "https://www.googleapis.com/auth/youtube.upload";

// Isolated per-provider SecretStore namespaces (prevents Google Drive `drive.file` tokens
// from blocking YouTube Brand Accounts in Google's account picker).
pub const VAULT_GOOGLE_DRIVE_ACCESS_TOKEN: &str = "openscreen.share.google.drive.access_token";
pub const VAULT_GOOGLE_DRIVE_REFRESH_TOKEN: &str = "openscreen.share.google.drive.refresh_token";
pub const VAULT_GOOGLE_DRIVE_EXPIRES_AT: &str = "openscreen.share.google.drive.expires_at";
pub const VAULT_GOOGLE_DRIVE_SCOPES: &str = "openscreen.share.google.drive.scopes";

pub const VAULT_GOOGLE_YOUTUBE_ACCESS_TOKEN: &str = "openscreen.share.google.youtube.access_token";
pub const VAULT_GOOGLE_YOUTUBE_REFRESH_TOKEN: &str =
    "openscreen.share.google.youtube.refresh_token";
pub const VAULT_GOOGLE_YOUTUBE_EXPIRES_AT: &str = "openscreen.share.google.youtube.expires_at";
pub const VAULT_GOOGLE_YOUTUBE_SCOPES: &str = "openscreen.share.google.youtube.scopes";

// Legacy shared namespace retained strictly for transparent read fallback & full purge on revoke.
pub const VAULT_GOOGLE_LEGACY_ACCESS_TOKEN: &str = "openscreen.share.google.access_token";
pub const VAULT_GOOGLE_LEGACY_REFRESH_TOKEN: &str = "openscreen.share.google.refresh_token";
pub const VAULT_GOOGLE_LEGACY_EXPIRES_AT: &str = "openscreen.share.google.expires_at";
pub const VAULT_GOOGLE_LEGACY_SCOPES: &str = "openscreen.share.google.scopes";

/// All canonical Google sharing vault keys across Drive, YouTube, and legacy namespaces.
pub const ALL_GOOGLE_SHARE_VAULT_KEYS: [&str; 12] = [
    VAULT_GOOGLE_DRIVE_ACCESS_TOKEN,
    VAULT_GOOGLE_DRIVE_REFRESH_TOKEN,
    VAULT_GOOGLE_DRIVE_EXPIRES_AT,
    VAULT_GOOGLE_DRIVE_SCOPES,
    VAULT_GOOGLE_YOUTUBE_ACCESS_TOKEN,
    VAULT_GOOGLE_YOUTUBE_REFRESH_TOKEN,
    VAULT_GOOGLE_YOUTUBE_EXPIRES_AT,
    VAULT_GOOGLE_YOUTUBE_SCOPES,
    VAULT_GOOGLE_LEGACY_ACCESS_TOKEN,
    VAULT_GOOGLE_LEGACY_REFRESH_TOKEN,
    VAULT_GOOGLE_LEGACY_EXPIRES_AT,
    VAULT_GOOGLE_LEGACY_SCOPES,
];

#[derive(Debug, Clone, Copy)]
struct VaultNamespace {
    access: &'static str,
    refresh: &'static str,
    expires_at: &'static str,
    scopes: &'static str,
}

const DRIVE_VAULT_NS: VaultNamespace = VaultNamespace {
    access: VAULT_GOOGLE_DRIVE_ACCESS_TOKEN,
    refresh: VAULT_GOOGLE_DRIVE_REFRESH_TOKEN,
    expires_at: VAULT_GOOGLE_DRIVE_EXPIRES_AT,
    scopes: VAULT_GOOGLE_DRIVE_SCOPES,
};

const YOUTUBE_VAULT_NS: VaultNamespace = VaultNamespace {
    access: VAULT_GOOGLE_YOUTUBE_ACCESS_TOKEN,
    refresh: VAULT_GOOGLE_YOUTUBE_REFRESH_TOKEN,
    expires_at: VAULT_GOOGLE_YOUTUBE_EXPIRES_AT,
    scopes: VAULT_GOOGLE_YOUTUBE_SCOPES,
};

const LEGACY_VAULT_NS: VaultNamespace = VaultNamespace {
    access: VAULT_GOOGLE_LEGACY_ACCESS_TOKEN,
    refresh: VAULT_GOOGLE_LEGACY_REFRESH_TOKEN,
    expires_at: VAULT_GOOGLE_LEGACY_EXPIRES_AT,
    scopes: VAULT_GOOGLE_LEGACY_SCOPES,
};

/// SSOT production feature flag gating the GUI `YouTube (Unlisted)` footer button until
/// Google approves YouTube Data API quota extension from 100 to 10,000 units/day.
///
/// Priority:
/// 1. Runtime `OPENSCREEN_ENABLE_YOUTUBE_SHARE` (`"1"|"true"` -> `true`, `"0"|"false"` -> `false`)
/// 2. Compile-time `option_env!("OPENSCREEN_ENABLE_YOUTUBE_SHARE") == Some("1")`
/// 3. Default `false`.
pub fn is_youtube_share_enabled() -> bool {
    if let Ok(raw) = std::env::var("OPENSCREEN_ENABLE_YOUTUBE_SHARE") {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" => return true,
            "0" | "false" => return false,
            _ => {}
        }
    }
    option_env!("OPENSCREEN_ENABLE_YOUTUBE_SHARE") == Some("1")
}

/// Built-in zero-friction sharing targets backed by user-owned accounts (zero OpenScreen server).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShareProvider {
    GoogleDrive,
    #[serde(rename = "youtube-unlisted", alias = "you-tube-unlisted")]
    YouTubeUnlisted,
}

impl ShareProvider {
    pub fn id(self) -> &'static str {
        match self {
            Self::GoogleDrive => "google-drive",
            Self::YouTubeUnlisted => "youtube-unlisted",
        }
    }

    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "google-drive" | "gdrive" | "drive" => Some(Self::GoogleDrive),
            "youtube-unlisted" | "youtube" | "yt" => Some(Self::YouTubeUnlisted),
            _ => None,
        }
    }

    pub fn display_name(self, french: bool) -> &'static str {
        match (self, french) {
            (Self::GoogleDrive, _) => "Google Drive",
            (Self::YouTubeUnlisted, true) => "YouTube (Non répertorié)",
            (Self::YouTubeUnlisted, false) => "YouTube (Unlisted)",
        }
    }

    pub fn required_scope(self) -> &'static str {
        match self {
            Self::GoogleDrive => GOOGLE_DRIVE_SCOPE,
            Self::YouTubeUnlisted => YOUTUBE_UPLOAD_SCOPE,
        }
    }

    fn vault_namespace(self) -> VaultNamespace {
        match self {
            Self::GoogleDrive => DRIVE_VAULT_NS,
            Self::YouTubeUnlisted => YOUTUBE_VAULT_NS,
        }
    }
}

/// High-level output destination chosen in the unified Export & Share modal (Option C).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportDestination {
    /// Save an MP4 or GIF to a user-chosen path via the OS Save File dialog.
    #[default]
    LocalFile,
    /// Render directly to OpenScreen's exports folder and copy the file onto the OS clipboard (`Ctrl+V` / `Cmd+V`).
    CopyClipboard,
    /// Render an MP4 (`+faststart`) and upload directly to the user's Google Drive (`drive.file`).
    GoogleDrive,
    /// Render an MP4 (`+faststart`) and upload directly to the user's YouTube channel as Unlisted (`youtube.upload`).
    YouTubeUnlisted,
}

impl ExportDestination {
    pub const ALL: [Self; 4] = [
        Self::LocalFile,
        Self::CopyClipboard,
        Self::GoogleDrive,
        Self::YouTubeUnlisted,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::LocalFile => "file",
            Self::CopyClipboard => "copy",
            Self::GoogleDrive => "drive",
            Self::YouTubeUnlisted => "youtube",
        }
    }

    pub fn requires_mp4(self) -> bool {
        matches!(self, Self::GoogleDrive | Self::YouTubeUnlisted)
    }

    pub fn uses_save_dialog(self) -> bool {
        matches!(self, Self::LocalFile)
    }

    pub fn share_provider(self) -> Option<ShareProvider> {
        match self {
            Self::GoogleDrive => Some(ShareProvider::GoogleDrive),
            Self::YouTubeUnlisted => Some(ShareProvider::YouTubeUnlisted),
            Self::LocalFile | Self::CopyClipboard => None,
        }
    }

    pub fn title(self, french: bool) -> &'static str {
        match (self, french) {
            (Self::LocalFile, true) => "Fichier local",
            (Self::LocalFile, false) => "Save file",
            (Self::CopyClipboard, true) => "Copier (Ctrl+V)",
            (Self::CopyClipboard, false) => "Copy (Ctrl+V)",
            (Self::GoogleDrive, _) => "Google Drive",
            (Self::YouTubeUnlisted, _) => "YouTube",
        }
    }

    pub fn subtitle(self, french: bool) -> &'static str {
        match (self, french) {
            (Self::LocalFile, true) => "Enregistrer sur disque",
            (Self::LocalFile, false) => "Save to disk",
            (Self::CopyClipboard, true) => "Coller dans Slack, Mail…",
            (Self::CopyClipboard, false) => "Paste into Slack, Mail…",
            (Self::GoogleDrive, true) => "Lien partageable",
            (Self::GoogleDrive, false) => "Shareable link",
            (Self::YouTubeUnlisted, true) => "Non répertorié",
            (Self::YouTubeUnlisted, false) => "Unlisted link",
        }
    }

    pub fn primary_cta_label(self, is_gif: bool, reuse_cached: bool, french: bool) -> &'static str {
        if reuse_cached {
            return match (self, french) {
                (Self::LocalFile, true) if is_gif => "Exporter en GIF",
                (Self::LocalFile, false) if is_gif => "Export GIF",
                (Self::LocalFile, true) => "Exporter en MP4",
                (Self::LocalFile, false) => "Export MP4",
                (Self::CopyClipboard, true) => "Copier la vidéo (Ctrl+V)",
                (Self::CopyClipboard, false) => "Copy video (Ctrl+V)",
                (Self::GoogleDrive, true) => "Envoyer sur Google Drive",
                (Self::GoogleDrive, false) => "Upload to Google Drive",
                (Self::YouTubeUnlisted, true) => "Envoyer sur YouTube",
                (Self::YouTubeUnlisted, false) => "Upload to YouTube",
            };
        }
        match (self, french) {
            (Self::LocalFile, true) if is_gif => "Exporter en GIF",
            (Self::LocalFile, false) if is_gif => "Export GIF",
            (Self::LocalFile, true) => "Exporter en MP4",
            (Self::LocalFile, false) => "Export MP4",
            (Self::CopyClipboard, true) => "Rendre et copier",
            (Self::CopyClipboard, false) => "Render & Copy",
            (Self::GoogleDrive, true) => "Rendre et envoyer sur Drive",
            (Self::GoogleDrive, false) => "Export & Share to Drive",
            (Self::YouTubeUnlisted, true) => "Rendre et envoyer sur YouTube",
            (Self::YouTubeUnlisted, false) => "Export & Upload to YouTube",
        }
    }
}

/// Canonical render signature used to detect whether the previously exported file on disk
/// still matches the active document and export settings (prevents stale-render uploads).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportRenderFingerprint {
    pub doc_fingerprint: u64,
    pub format: String,
    pub quality: String,
    pub fps: u32,
    pub gif_size_id: String,
    pub gif_loop: bool,
    pub aspect_ratio: String,
    pub mute_recording: bool,
    pub include_credit: bool,
}

impl ExportRenderFingerprint {
    /// Human-readable recap badge shown on the Done screen so the user knows the exact settings
    /// baked into the file they are about to copy or upload.
    pub fn summary_badge(&self, french: bool) -> String {
        let fmt = self.format.to_ascii_uppercase();
        let credit = if self.include_credit {
            if french { "Crédit : Activé" } else { "Credit: On" }
        } else if french {
            "Crédit : Désactivé"
        } else {
            "Credit: Off"
        };
        if self.format.eq_ignore_ascii_case("gif") {
            let loop_s = if self.gif_loop {
                if french { "Boucle" } else { "Loop" }
            } else if french {
                "Sans boucle"
            } else {
                "No loop"
            };
            format!("{fmt} · {} · {} fps · {loop_s} · {credit}", self.gif_size_id, self.fps)
        } else {
            format!("{fmt} · {} · {} fps · {credit}", self.quality, self.fps)
        }
    }
}

/// Returns `(file_size_bytes, modified_nanos_since_epoch)` for a regular file so smart-cache
/// reuse and retry-after-permission-failure can detect external modifications on disk.
pub fn file_identity_stamp(path: &Path) -> Option<(u64, u128)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((meta.len(), mtime_nanos))
}

/// Returns true iff `last_path` still exists on disk AND was produced with the exact same
/// document and export settings as `current`.
pub fn can_reuse_export(
    current: &ExportRenderFingerprint,
    last_fingerprint: Option<&ExportRenderFingerprint>,
    last_path: Option<&Path>,
) -> bool {
    can_reuse_export_verified(current, last_fingerprint, last_path, None)
}

/// Same as [`can_reuse_export`], and when `expected_file_stamp` is `Some`, also verifies that
/// the cached file's on-disk size and modification timestamp have not changed since render.
pub fn can_reuse_export_verified(
    current: &ExportRenderFingerprint,
    last_fingerprint: Option<&ExportRenderFingerprint>,
    last_path: Option<&Path>,
    expected_file_stamp: Option<(u64, u128)>,
) -> bool {
    let Some(prev) = last_fingerprint else {
        return false;
    };
    if prev != current {
        return false;
    }
    let Some(path) = last_path else {
        return false;
    };
    let Some(actual_stamp) = file_identity_stamp(path) else {
        return false;
    };
    if let Some(expected) = expected_file_stamp {
        if actual_stamp != expected {
            return false;
        }
    }
    true
}

/// Builds a collision-free path under `<exports_root>` for frictionless destinations
/// (`CopyClipboard`, `GoogleDrive`, `YouTubeUnlisted`) that skip the OS Save dialog.
pub fn default_quick_export_path(exports_root: &Path, project_title: &str, format: &str) -> PathBuf {
    let _ = fs::create_dir_all(exports_root);
    let sanitized = openscreen_core::export::sanitize_export_filename(project_title, format);
    let ext = Path::new(&sanitized)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mp4");
    let stem = Path::new(&sanitized)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("openscreen-export");
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let candidate = exports_root.join(format!("{stem}-{ts}.{ext}"));
    if !candidate.exists() {
        return candidate;
    }
    for n in 1..=999u32 {
        let numbered = exports_root.join(format!("{stem}-{ts}-{n}.{ext}"));
        if !numbered.exists() {
            return numbered;
        }
    }
    exports_root.join(format!("{stem}-{ts}-final.{ext}"))
}

/// Google Desktop App OAuth client credentials (public client identifier + optional desktop secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleOAuthClientConfig {
    pub client_id: String,
    pub client_secret: Option<String>,
}

/// Endpoint URLs used by the Google Drive / YouTube uploader (overridable for local mock tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareEndpoints {
    pub google_auth_url: String,
    pub google_token_url: String,
    pub google_revoke_url: String,
    pub drive_upload_url: String,
    pub drive_files_base_url: String,
    pub youtube_upload_url: String,
}

impl Default for ShareEndpoints {
    fn default() -> Self {
        Self {
            google_auth_url: "https://accounts.google.com/o/oauth2/v2/auth".to_string(),
            google_token_url: "https://oauth2.googleapis.com/token".to_string(),
            google_revoke_url: "https://oauth2.googleapis.com/revoke".to_string(),
            drive_upload_url:
                "https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&fields=id,name,webViewLink"
                    .to_string(),
            drive_files_base_url: "https://www.googleapis.com/drive/v3/files".to_string(),
            youtube_upload_url:
                "https://www.googleapis.com/upload/youtube/v3/videos?uploadType=resumable&part=snippet,status"
                    .to_string(),
        }
    }
}

impl ShareEndpoints {
    /// Parse a loopback-only plain HTTP base URL (e.g. `http://127.0.0.1:9999` or
    /// `http://localhost:9999`) for E2E mock servers. Rejects HTTPS, non-loopback hosts,
    /// embedded userinfo, queries/fragments, or control characters.
    pub fn from_loopback_base_url(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.contains('\r')
            || trimmed.contains('\n')
            || trimmed.contains('\0')
            || trimmed.contains('?')
            || trimmed.contains('#')
        {
            return None;
        }
        let url = parse_http_url(trimmed).ok()?;
        if url.tls {
            return None;
        }
        if url.host != "127.0.0.1" && url.host != "localhost" {
            return None;
        }
        let base_path = url.path.trim_end_matches('/');
        let base = format!("http://{}:{}{}", url.host, url.port, base_path);
        Some(Self {
            google_auth_url: format!("{base}/oauth2/auth"),
            google_token_url: format!("{base}/token"),
            google_revoke_url: format!("{base}/revoke"),
            drive_upload_url: format!("{base}/upload/drive"),
            drive_files_base_url: format!("{base}/drive/files"),
            youtube_upload_url: format!("{base}/upload/youtube"),
        })
    }

    /// Resolve sharing endpoints from `OPENSCREEN_SHARE_LOOPBACK_BASE_URL` when set to a safe
    /// plain-HTTP loopback origin (`127.0.0.1` or `localhost`); silently falls back to production
    /// Google HTTPS endpoints for any missing, HTTPS, or non-loopback value.
    pub fn from_env() -> Self {
        std::env::var("OPENSCREEN_SHARE_LOOPBACK_BASE_URL")
            .ok()
            .and_then(|v| Self::from_loopback_base_url(&v))
            .unwrap_or_default()
    }
}

/// Structured input for publishing an already-exported file.
#[derive(Debug, Clone)]
pub struct ShareRequest {
    pub provider: ShareProvider,
    pub file_path: PathBuf,
    pub title: String,
    pub description: String,
    pub mime_type: String,
}

impl ShareRequest {
    pub fn for_file(
        provider: ShareProvider,
        file_path: PathBuf,
        title: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        let mime_type = mime_type_for_path(&file_path).to_string();
        Self {
            provider,
            file_path,
            title: title.into(),
            description: description.into(),
            mime_type,
        }
    }
}

/// Live progress states emitted while authorizing and uploading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareProgress {
    Authorizing,
    Initiating,
    Uploading { uploaded_bytes: u64, total_bytes: u64 },
    Finalizing,
}

/// Final outcome returned after a successful upload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareOutcome {
    pub provider: ShareProvider,
    pub url: String,
    pub remote_id: String,
    pub title: String,
    pub bytes: u64,
    pub created_at: String,
}

/// One persisted entry in `<configDir>/share-history.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareHistoryEntry {
    pub id: String,
    pub provider: ShareProvider,
    pub title: String,
    pub url: String,
    pub remote_id: String,
    pub bytes: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShareHistoryFile {
    #[serde(default)]
    entries: Vec<ShareHistoryEntry>,
}

/// OAuth token bundle persisted in [`SecretStore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleOAuthTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at_epoch_sec: u64,
    pub scopes: BTreeSet<String>,
}

/// Detect a suitable MIME type for exported OpenScreen media files.
pub fn mime_type_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("mp4") | Some("m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("gif") => "image/gif",
        _ => "application/octet-stream",
    }
}

/// Build a clean YouTube description with automatic clickable chapters derived from
/// `openscreen_core::markers` (`0:00 ...`) whenever timeline markers exist.
pub fn build_youtube_description(doc: &AxcutDocument) -> String {
    let markers = project_timeline_markers(doc);
    let mut lines = Vec::new();
    let mut labeled: Vec<(u64, String, String)> = markers
        .into_iter()
        .filter_map(|m| {
            let label = m.label.unwrap_or_default().trim().to_string();
            if label.is_empty() {
                return None;
            }
            let sec = project_doc_raw_to_programme_sec(doc, m.raw_sec)
                .max(0.0)
                .round() as u64;
            Some((sec, format_chapter_timestamp(sec), label))
        })
        .collect();
    labeled.sort_by_key(|(sec, _, _)| *sec);
    labeled.dedup_by_key(|(sec, _, _)| *sec);

    // YouTube requires chapters to start at 0:00 and have at least 3 timestamps to activate the bar.
    if !labeled.is_empty() {
        if labeled[0].0 > 0 {
            labeled.insert(0, (0, "0:00".to_string(), "Intro".to_string()));
        }
        lines.push("Chapters:".to_string());
        for (_, ts, label) in labeled {
            lines.push(format!("{ts} {label}"));
        }
    }
    lines.join("\n")
}

fn format_chapter_timestamp(total_sec: u64) -> String {
    let h = total_sec / 3600;
    let m = (total_sec % 3600) / 60;
    let s = total_sec % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Parse Google OAuth client JSON supporting both:
/// - Raw Google Cloud Console Desktop download: `{ "installed": { "client_id": "...", "client_secret": "..." } }`
/// - Flat JSON: `{ "client_id": "...", "client_secret": "..." }` or camelCase `{ "clientId": "...", "clientSecret": "..." }`
pub fn parse_google_oauth_client_json(raw: &str) -> Result<GoogleOAuthClientConfig> {
    let val: serde_json::Value =
        serde_json::from_str(raw).context("Invalid JSON in google-oauth-client.json")?;
    let root = val
        .get("installed")
        .or_else(|| val.get("web"))
        .unwrap_or(&val);
    let client_id = root
        .get("client_id")
        .or_else(|| root.get("clientId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Missing client_id in Google OAuth client JSON"))?
        .to_string();
    let client_secret = root
        .get("client_secret")
        .or_else(|| root.get("clientSecret"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    Ok(GoogleOAuthClientConfig {
        client_id,
        client_secret,
    })
}

/// Resolve the Google Desktop OAuth client configuration in priority order:
/// 1. Environment variables `OPENSCREEN_GOOGLE_CLIENT_ID` (+ optional `OPENSCREEN_GOOGLE_CLIENT_SECRET`)
/// 2. Local config file `<config_dir>/google-oauth-client.json` (accepts raw Google Cloud Console JSON)
/// 3. Optional compile-time build configuration (`option_env!("OPENSCREEN_GOOGLE_CLIENT_ID")`)
pub fn resolve_google_oauth_client(config_dir: &Path) -> Option<GoogleOAuthClientConfig> {
    if let Ok(id) = std::env::var("OPENSCREEN_GOOGLE_CLIENT_ID") {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            let secret = std::env::var("OPENSCREEN_GOOGLE_CLIENT_SECRET")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            return Some(GoogleOAuthClientConfig {
                client_id: trimmed.to_string(),
                client_secret: secret,
            });
        }
    }

    let file_path = config_dir.join(GOOGLE_OAUTH_CLIENT_FILE);
    if let Ok(raw) = fs::read_to_string(&file_path) {
        if let Ok(cfg) = parse_google_oauth_client_json(&raw) {
            return Some(cfg);
        }
    }

    if let Some(id) = option_env!("OPENSCREEN_GOOGLE_CLIENT_ID") {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            let secret = option_env!("OPENSCREEN_GOOGLE_CLIENT_SECRET")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            return Some(GoogleOAuthClientConfig {
                client_id: trimmed.to_string(),
                client_secret: secret,
            });
        }
    }

    None
}

/// Friendly setup guidance shown on local/dev builds when no Google OAuth Client ID is present yet.
pub fn missing_google_oauth_client_message(config_dir: &Path, french: bool) -> String {
    let path = config_dir.join(GOOGLE_OAUTH_CLIENT_FILE);
    if french {
        format!(
            "OAuth Google non configuré sur ce build dev : déposez le JSON Desktop OAuth de Google Cloud dans {} ou définissez OPENSCREEN_GOOGLE_CLIENT_ID.",
            path.display()
        )
    } else {
        format!(
            "Google OAuth is not configured on this dev build: place your Google Cloud Desktop OAuth JSON at {} or set OPENSCREEN_GOOGLE_CLIENT_ID.",
            path.display()
        )
    }
}

// ---------------------------------------------------------------------------
// PKCE (RFC 7636) & URL helpers (pure Rust, zero extra crates)
// ---------------------------------------------------------------------------

pub fn base64url_encode_no_pad(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((bytes.len() * 4).div_ceil(3));
    let mut i = 0;
    while i + 3 <= bytes.len() {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8) | (bytes[i + 2] as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
        i += 3;
    }
    let rem = bytes.len() - i;
    if rem == 1 {
        let n = (bytes[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
    } else if rem == 2 {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
    }
    out
}

pub fn pkce_s256_challenge(verifier: &str) -> String {
    let digest = sha256_bytes(verifier.as_bytes());
    base64url_encode_no_pad(&digest)
}

pub fn generate_pkce_pair() -> (String, String) {
    // Two CSPRNG tokens concatenated yield 96 hex chars (valid RFC 7636 verifier: 43..=128 chars).
    let verifier = format!("{}{}", generate_secure_token(), generate_secure_token());
    let challenge = pkce_s256_challenge(&verifier);
    (verifier, challenge)
}

pub fn url_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn url_decode_component(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn encode_form_urlencoded(pairs: &[(&str, &str)]) -> Vec<u8> {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", url_encode_component(k), url_encode_component(v)))
        .collect::<Vec<_>>()
        .join("&")
        .into_bytes()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthCallbackResult {
    Code { code: String, state: String },
    Error { error: String, description: Option<String> },
    Ignore,
}

/// Parse the HTTP request line arriving on the loopback OAuth callback listener.
pub fn parse_oauth_callback_request_line(request_line: &str) -> OAuthCallbackResult {
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if method != "GET" {
        return OAuthCallbackResult::Ignore;
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    if path != "/oauth2/callback" && path != "/" {
        return OAuthCallbackResult::Ignore;
    }

    let mut code = None;
    let mut state = None;
    let mut error = None;
    let mut description = None;

    for pair in query.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = url_decode_component(k);
        let val = url_decode_component(v);
        match key.as_str() {
            "code" if !val.is_empty() => code = Some(val),
            "state" if !val.is_empty() => state = Some(val),
            "error" if !val.is_empty() => error = Some(val),
            "error_description" if !val.is_empty() => description = Some(val),
            _ => {}
        }
    }

    if let Some(err) = error {
        return OAuthCallbackResult::Error {
            error: err,
            description,
        };
    }
    if let (Some(code), Some(state)) = (code, state) {
        return OAuthCallbackResult::Code { code, state };
    }
    OAuthCallbackResult::Ignore
}

// ---------------------------------------------------------------------------
// Vault token storage (`SecretStore`) — isolated per provider + legacy fallback
// ---------------------------------------------------------------------------

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load_tokens_from_ns(
    store: &dyn SecretStore,
    ns: VaultNamespace,
) -> Result<Option<GoogleOAuthTokens>> {
    let access_token = store
        .get_secret(ns.access)?
        .map(|s| s.expose().trim().to_string())
        .filter(|s| !s.is_empty());
    let refresh_token = store
        .get_secret(ns.refresh)?
        .map(|s| s.expose().trim().to_string())
        .filter(|s| !s.is_empty());
    if access_token.is_none() && refresh_token.is_none() {
        return Ok(None);
    }
    let expires_at_epoch_sec = store
        .get_secret(ns.expires_at)?
        .and_then(|s| s.expose().trim().parse::<u64>().ok())
        .unwrap_or(0);
    let scopes = store
        .get_secret(ns.scopes)?
        .map(|s| {
            s.expose()
                .split_whitespace()
                .map(ToOwned::to_owned)
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    Ok(Some(GoogleOAuthTokens {
        access_token: access_token.unwrap_or_default(),
        refresh_token,
        expires_at_epoch_sec,
        scopes,
    }))
}

fn save_tokens_to_ns(
    store: &dyn SecretStore,
    ns: VaultNamespace,
    tokens: &GoogleOAuthTokens,
) -> Result<()> {
    store.set_secret(ns.access, &SecretString::new(&tokens.access_token))?;
    if let Some(ref rt) = tokens.refresh_token {
        if !rt.trim().is_empty() {
            store.set_secret(ns.refresh, &SecretString::new(rt))?;
        }
    }
    store.set_secret(
        ns.expires_at,
        &SecretString::new(tokens.expires_at_epoch_sec.to_string()),
    )?;
    let joined_scopes = tokens.scopes.iter().cloned().collect::<Vec<_>>().join(" ");
    store.set_secret(ns.scopes, &SecretString::new(joined_scopes))?;
    Ok(())
}

fn delete_ns(store: &dyn SecretStore, ns: VaultNamespace, errors: &mut Vec<String>) {
    for key in [ns.access, ns.refresh, ns.expires_at, ns.scopes] {
        if let Err(err) = store.delete_secret(key) {
            errors.push(format!("{key}: {err:#}"));
        }
    }
}

/// Load tokens for a specific provider (`openscreen.share.google.drive.*` or
/// `openscreen.share.google.youtube.*`), transparently falling back to legacy
/// `openscreen.share.google.*` when the legacy bundle carries `provider.required_scope()`.
pub fn load_provider_tokens(
    store: &dyn SecretStore,
    provider: ShareProvider,
) -> Result<Option<GoogleOAuthTokens>> {
    if let Some(tokens) = load_tokens_from_ns(store, provider.vault_namespace())? {
        return Ok(Some(tokens));
    }
    if let Some(legacy) = load_tokens_from_ns(store, LEGACY_VAULT_NS)? {
        if legacy.scopes.contains(provider.required_scope()) {
            return Ok(Some(legacy));
        }
    }
    Ok(None)
}

/// Save tokens strictly in the provider's isolated vault namespace.
pub fn save_provider_tokens(
    store: &dyn SecretStore,
    provider: ShareProvider,
    tokens: &GoogleOAuthTokens,
) -> Result<()> {
    save_tokens_to_ns(store, provider.vault_namespace(), tokens)
}

/// Serializes vault disconnect/purge operations against in-flight token refreshes so a refresh
/// response arriving after an explicit unlink on the same store can never resurrect deleted
/// credentials.
static GOOGLE_VAULT_LOCK: Mutex<()> = Mutex::new(());

/// Preserves `(file_id, web_view_link)` for Drive uploads whose binary PUT succeeded but whose
/// `POST /permissions` failed, keyed by `(canonical_path, size, mtime_nanos, account_tag)`, so
/// clicking Retry completes link sharing on the existing uploaded file instead of uploading a
/// duplicate copy, while switching Google accounts automatically misses the cache.
type PendingDriveKey = (PathBuf, u64, u128, String);
static PENDING_DRIVE_PERMISSIONS: OnceLock<Mutex<HashMap<PendingDriveKey, (String, String)>>> =
    OnceLock::new();

fn pending_drive_permissions() -> &'static Mutex<HashMap<PendingDriveKey, (String, String)>> {
    PENDING_DRIVE_PERMISSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_drive_file_key(
    path: &Path,
    store: &dyn SecretStore,
    access_token: &str,
) -> Option<PendingDriveKey> {
    let (sz, mt) = file_identity_stamp(path)?;
    let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let identity_secret = load_provider_tokens(store, ShareProvider::GoogleDrive)
        .ok()
        .flatten()
        .and_then(|t| t.refresh_token.filter(|r| !r.is_empty()))
        .unwrap_or_else(|| access_token.to_string());
    let digest = sha256_bytes(identity_secret.as_bytes());
    let account_tag: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    Some((canon, sz, mt, account_tag))
}

fn save_refreshed_provider_tokens_checked(
    store: &dyn SecretStore,
    provider: ShareProvider,
    tokens: &GoogleOAuthTokens,
    cancel: &AtomicBool,
) -> Result<()> {
    let _guard = GOOGLE_VAULT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if cancel.load(Ordering::Acquire) {
        bail!("Sharing cancelled");
    }
    // If the user unlinked this store while the refresh request was in flight, the prior
    // credentials have been purged under GOOGLE_VAULT_LOCK; refuse to resurrect them.
    if load_provider_tokens(store, provider)?.is_none() {
        bail!("Google account was unlinked while refreshing credentials");
    }
    save_provider_tokens(store, provider, tokens)
}

fn save_fresh_oauth_provider_tokens_checked(
    store: &dyn SecretStore,
    provider: ShareProvider,
    tokens: &GoogleOAuthTokens,
    cancel: &AtomicBool,
) -> Result<()> {
    let _guard = GOOGLE_VAULT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if cancel.load(Ordering::Acquire) {
        bail!("Sharing cancelled");
    }
    save_provider_tokens(store, provider, tokens)
}

/// Disconnect a provider ONLY when the stored credentials still match the rejected access or
/// refresh token, under a single `GOOGLE_VAULT_LOCK` acquisition, so a stale 401/refresh failure
/// from an older job can never delete credentials written by a newer connection.
fn disconnect_provider_if_matching(
    store: &dyn SecretStore,
    provider: ShareProvider,
    rejected_access_token: &str,
    rejected_refresh_token: Option<&str>,
) -> Result<()> {
    let _guard = GOOGLE_VAULT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(Some(current)) = load_provider_tokens(store, provider) else {
        return Ok(());
    };
    let access_matches = !rejected_access_token.is_empty() && current.access_token == rejected_access_token;
    let refresh_matches = match (rejected_refresh_token, current.refresh_token.as_deref()) {
        (Some(rej), Some(cur)) if !rej.is_empty() => cur == rej,
        _ => false,
    };
    if !access_matches && !refresh_matches {
        return Ok(());
    }
    let mut errors = Vec::new();
    delete_ns(store, provider.vault_namespace(), &mut errors);
    if let Ok(Some(mut legacy)) = load_tokens_from_ns(store, LEGACY_VAULT_NS) {
        if legacy.scopes.remove(provider.required_scope()) {
            if legacy.scopes.is_empty() {
                delete_ns(store, LEGACY_VAULT_NS, &mut errors);
            } else {
                let joined = legacy.scopes.into_iter().collect::<Vec<_>>().join(" ");
                if let Err(err) =
                    store.set_secret(LEGACY_VAULT_NS.scopes, &SecretString::new(joined))
                {
                    errors.push(format!("{}: {err:#}", LEGACY_VAULT_NS.scopes));
                }
            }
        }
    }
    if !errors.is_empty() {
        bail!(
            "Failed clearing some stored Google credentials: {}",
            errors.join("; ")
        );
    }
    Ok(())
}

/// Purge a single provider's vault keys (and strip its scope from any legacy key entry
/// so stale revoked legacy credentials cannot be re-read on subsequent uploads).
pub fn disconnect_provider_account(store: &dyn SecretStore, provider: ShareProvider) -> Result<()> {
    let _guard = GOOGLE_VAULT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut errors = Vec::new();
    delete_ns(store, provider.vault_namespace(), &mut errors);
    if let Ok(Some(mut legacy)) = load_tokens_from_ns(store, LEGACY_VAULT_NS) {
        if legacy.scopes.remove(provider.required_scope()) {
            if legacy.scopes.is_empty() {
                delete_ns(store, LEGACY_VAULT_NS, &mut errors);
            } else {
                let joined = legacy.scopes.into_iter().collect::<Vec<_>>().join(" ");
                if let Err(err) =
                    store.set_secret(LEGACY_VAULT_NS.scopes, &SecretString::new(joined))
                {
                    errors.push(format!("{}: {err:#}", LEGACY_VAULT_NS.scopes));
                }
            }
        }
    }
    if !errors.is_empty() {
        bail!(
            "Failed clearing some stored Google credentials: {}",
            errors.join("; ")
        );
    }
    Ok(())
}

/// Read legacy shared Google vault keys (`openscreen.share.google.*`).
pub fn load_google_tokens(store: &dyn SecretStore) -> Result<Option<GoogleOAuthTokens>> {
    load_tokens_from_ns(store, LEGACY_VAULT_NS)
}

/// Write legacy shared Google vault keys (`openscreen.share.google.*`).
pub fn save_google_tokens(store: &dyn SecretStore, tokens: &GoogleOAuthTokens) -> Result<()> {
    save_tokens_to_ns(store, LEGACY_VAULT_NS, tokens)
}

/// Purge all local Google sharing vault entries across Drive, YouTube, and legacy namespaces.
pub fn disconnect_google_account(store: &dyn SecretStore) -> Result<()> {
    let _guard = GOOGLE_VAULT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut errors = Vec::new();
    for key in ALL_GOOGLE_SHARE_VAULT_KEYS {
        if let Err(err) = store.delete_secret(key) {
            errors.push(format!("{key}: {err:#}"));
        }
    }
    if !errors.is_empty() {
        bail!(
            "Failed clearing some stored Google credentials: {}",
            errors.join("; ")
        );
    }
    Ok(())
}

/// Collect ALL unique revokable OAuth tokens across Drive, YouTube, and legacy vault namespaces
/// (preferring each namespace's refresh token, falling back to its access token).
pub fn take_revokable_google_tokens(store: &dyn SecretStore) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for ns in [DRIVE_VAULT_NS, YOUTUBE_VAULT_NS, LEGACY_VAULT_NS] {
        if let Ok(Some(tokens)) = load_tokens_from_ns(store, ns) {
            let preferred = tokens
                .refresh_token
                .filter(|t| !t.trim().is_empty())
                .or_else(|| {
                    if tokens.access_token.trim().is_empty() {
                        None
                    } else {
                        Some(tokens.access_token)
                    }
                });
            if let Some(tok) = preferred {
                let trimmed = tok.trim().to_string();
                if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
                    out.push(trimmed);
                }
            }
        }
    }
    out
}

/// Returns the first revokable OAuth token across Google sharing namespaces (compatibility helper).
pub fn take_revokable_google_token(store: &dyn SecretStore) -> Option<String> {
    take_revokable_google_tokens(store).into_iter().next()
}

/// Best-effort remote revocation of a Google OAuth token via `POST /revoke`.
pub fn revoke_google_token(endpoints: &ShareEndpoints, token: &str) -> Result<()> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let body = format!("token={}", url_encode_component(trimmed));
    let _ = http_exchange(
        "POST",
        &endpoints.google_revoke_url,
        &[("Content-Type", "application/x-www-form-urlencoded")],
        Some(body.as_bytes()),
        Duration::from_secs(3),
    )?;
    Ok(())
}

/// Collect ALL unique tokens across Drive, YouTube, and legacy namespaces, purge all local
/// vault keys unconditionally, and best-effort `POST /revoke` for each unique token.
pub fn disconnect_and_revoke_google_account(
    store: &dyn SecretStore,
    endpoints: &ShareEndpoints,
) -> Result<()> {
    let tokens = take_revokable_google_tokens(store);
    disconnect_google_account(store)?;
    for tok in tokens {
        let _ = revoke_google_token(endpoints, &tok);
    }
    Ok(())
}

pub fn is_provider_connected(store: &dyn SecretStore, provider: ShareProvider) -> bool {
    let Ok(Some(tokens)) = load_provider_tokens(store, provider) else {
        return false;
    };
    let has_token = !tokens.access_token.is_empty() || tokens.refresh_token.is_some();
    has_token && tokens.scopes.contains(provider.required_scope())
}

// ---------------------------------------------------------------------------
// OAuth 2.0 Loopback + Token Exchange / Refresh
// ---------------------------------------------------------------------------

pub fn build_google_authorize_url(
    endpoints: &ShareEndpoints,
    client: &GoogleOAuthClientConfig,
    redirect_uri: &str,
    scopes: &[String],
    code_challenge: &str,
    state: &str,
    include_granted_scopes: bool,
) -> String {
    let scope_str = scopes.join(" ");
    let mut params: Vec<(&str, &str)> = vec![
        ("client_id", client.client_id.as_str()),
        ("redirect_uri", redirect_uri),
        ("response_type", "code"),
        ("scope", scope_str.as_str()),
        ("code_challenge", code_challenge),
        ("code_challenge_method", "S256"),
        ("state", state),
        ("access_type", "offline"),
    ];
    if include_granted_scopes {
        params.push(("include_granted_scopes", "true"));
    }
    params.push(("prompt", "consent"));
    let query = params
        .iter()
        .map(|(k, v)| format!("{}={}", url_encode_component(k), url_encode_component(v)))
        .collect::<Vec<_>>()
        .join("&");
    format!("{}?{query}", endpoints.google_auth_url)
}

fn loopback_html_page(ok: bool, title: &str, subtitle: &str) -> String {
    let accent = if ok { "#009c65" } else { "#ef4444" };
    let icon = if ok { "✓" } else { "!" };
    let body = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
         <style>body{{font-family:system-ui,-apple-system,sans-serif;background:#0a0d12;color:#e6e9ef;\
         display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0;}}\
         .card{{background:#14181f;border:1px solid #252a35;border-radius:16px;padding:32px 36px;\
         max-width:440px;text-align:center;box-shadow:0 16px 40px rgba(0,0,0,0.45);}}\
         .badge{{width:48px;height:48px;border-radius:12px;background:{accent};color:#fff;\
         display:inline-flex;align-items:center;justify-content:center;font-size:24px;font-weight:700;margin-bottom:16px;}}\
         h1{{font-size:18px;margin:0 0 8px;}}p{{font-size:14px;color:#8b95a3;margin:0;line-height:1.5;}}</style>\
         </head><body><div class=\"card\"><div class=\"badge\">{icon}</div><h1>{title}</h1><p>{subtitle}</p></div></body></html>"
    );
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
}

/// Run the RFC 8252 loopback OAuth 2.0 PKCE flow against Google and exchange the auth code.
pub fn run_google_oauth_loopback(
    endpoints: &ShareEndpoints,
    client: &GoogleOAuthClientConfig,
    scopes: &[String],
    include_granted_scopes: bool,
    open_browser: impl FnOnce(&str) -> Result<()>,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<GoogleOAuthTokens> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .context("Failed to bind local OAuth loopback listener on 127.0.0.1")?;
    let port = listener.local_addr()?.port();
    listener
        .set_nonblocking(true)
        .context("Failed setting loopback listener nonblocking")?;

    let redirect_uri = format!("http://127.0.0.1:{port}/oauth2/callback");
    let (code_verifier, code_challenge) = generate_pkce_pair();
    let expected_state = generate_secure_token();

    let auth_url = build_google_authorize_url(
        endpoints,
        client,
        &redirect_uri,
        scopes,
        &code_challenge,
        &expected_state,
        include_granted_scopes,
    );
    open_browser(&auth_url).context("Could not open system browser for Google sign-in")?;

    let deadline = Instant::now() + timeout;
    let auth_code = loop {
        if cancel.load(Ordering::Acquire) {
            bail!("Sharing cancelled");
        }
        if Instant::now() >= deadline {
            bail!("Google sign-in timed out — please try again.");
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let first_line = read_http_request_line(&mut stream, Duration::from_secs(5));
                match parse_oauth_callback_request_line(&first_line) {
                    OAuthCallbackResult::Ignore => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                    OAuthCallbackResult::Error { error, description } => {
                        let detail = description
                            .map(|d| format!("{error}: {d}"))
                            .unwrap_or(error);
                        let resp = loopback_html_page(
                            false,
                            "Authorization cancelled",
                            "You can close this tab and return to OpenScreen.",
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                        bail!("Google authorization declined ({detail})");
                    }
                    OAuthCallbackResult::Code { code, state } => {
                        if state != expected_state {
                            let resp = loopback_html_page(
                                false,
                                "Invalid sign-in state",
                                "Security check failed (state mismatch). Please retry from OpenScreen.",
                            );
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.flush();
                            bail!("Google OAuth state mismatch (CSRF protection)");
                        }
                        let resp = loopback_html_page(
                            true,
                            "Connected to OpenScreen",
                            "You can close this tab and return to OpenScreen. Your upload is starting now.",
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                        break code;
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(err) => return Err(err).context("OAuth loopback listener error"),
        }
    };

    exchange_google_auth_code(
        endpoints,
        client,
        &auth_code,
        &code_verifier,
        &redirect_uri,
        scopes,
    )
}

fn exchange_google_auth_code(
    endpoints: &ShareEndpoints,
    client: &GoogleOAuthClientConfig,
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
    requested_scopes: &[String],
) -> Result<GoogleOAuthTokens> {
    let mut pairs: Vec<(&str, &str)> = vec![
        ("client_id", client.client_id.as_str()),
        ("code", code),
        ("code_verifier", code_verifier),
        ("grant_type", "authorization_code"),
        ("redirect_uri", redirect_uri),
    ];
    if let Some(ref secret) = client.client_secret {
        pairs.push(("client_secret", secret.as_str()));
    }
    let body = encode_form_urlencoded(&pairs);
    let resp = http_exchange(
        "POST",
        &endpoints.google_token_url,
        &[
            ("Content-Type", "application/x-www-form-urlencoded"),
            ("Accept", "application/json"),
        ],
        Some(&body),
        Duration::from_secs(30),
    )?;
    parse_google_token_response(&resp, requested_scopes, None)
}

enum RefreshTokenResult {
    Refreshed(GoogleOAuthTokens),
    AuthInvalid,
    Transient(anyhow::Error),
}

fn refresh_google_access_token_classified(
    endpoints: &ShareEndpoints,
    client: &GoogleOAuthClientConfig,
    existing: &GoogleOAuthTokens,
) -> RefreshTokenResult {
    let Some(refresh_token) = existing.refresh_token.as_deref().filter(|s| !s.is_empty()) else {
        return RefreshTokenResult::AuthInvalid;
    };
    let mut pairs: Vec<(&str, &str)> = vec![
        ("client_id", client.client_id.as_str()),
        ("refresh_token", refresh_token),
        ("grant_type", "refresh_token"),
    ];
    if let Some(ref secret) = client.client_secret {
        pairs.push(("client_secret", secret.as_str()));
    }
    let body = encode_form_urlencoded(&pairs);
    let resp = match http_exchange(
        "POST",
        &endpoints.google_token_url,
        &[
            ("Content-Type", "application/x-www-form-urlencoded"),
            ("Accept", "application/json"),
        ],
        Some(&body),
        Duration::from_secs(30),
    ) {
        Ok(r) => r,
        Err(err) => return RefreshTokenResult::Transient(err),
    };
    if matches!(resp.status, 400 | 401 | 403) {
        let err_code = serde_json::from_slice::<serde_json::Value>(&resp.body)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(ToOwned::to_owned));
        if matches!(
            err_code.as_deref(),
            Some("invalid_grant") | Some("unauthorized_client") | Some("access_denied")
        ) {
            return RefreshTokenResult::AuthInvalid;
        }
        let snippet = truncate_error(&String::from_utf8_lossy(&resp.body));
        return RefreshTokenResult::Transient(anyhow::anyhow!(
            "Google OAuth token endpoint rejected request (HTTP {}): {snippet}",
            resp.status
        ));
    }
    if !(200..300).contains(&resp.status) {
        let snippet = truncate_error(&String::from_utf8_lossy(&resp.body));
        return RefreshTokenResult::Transient(anyhow::anyhow!(
            "Temporary Google token endpoint error (HTTP {}): {snippet}",
            resp.status
        ));
    }
    let scope_vec: Vec<String> = existing.scopes.iter().cloned().collect();
    match parse_google_token_response(&resp, &scope_vec, Some(existing)) {
        Ok(tokens) => RefreshTokenResult::Refreshed(tokens),
        Err(err) => RefreshTokenResult::Transient(err),
    }
}

fn parse_google_token_response(
    resp: &HttpResponse,
    fallback_scopes: &[String],
    prior: Option<&GoogleOAuthTokens>,
) -> Result<GoogleOAuthTokens> {
    if !(200..300).contains(&resp.status) {
        let snippet = String::from_utf8_lossy(&resp.body);
        bail!(
            "Google OAuth token request failed (HTTP {}): {}",
            resp.status,
            truncate_error(&snippet)
        );
    }
    let val: serde_json::Value = serde_json::from_slice(&resp.body)
        .context("Invalid JSON returned by Google token endpoint")?;
    let access_token = val
        .get("access_token")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Google token response missing access_token"))?
        .to_string();
    let refresh_token = val
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| prior.and_then(|p| p.refresh_token.clone()));
    let expires_in = val
        .get("expires_in")
        .and_then(|v| v.as_u64())
        .unwrap_or(3600);
    // Treat an explicit `scope` field in the token response as authoritative so a user declining
    // a permission is never falsely recorded as having granted it. Fall back to prior/requested
    // scopes only when the response omits `scope`.
    let scopes: BTreeSet<String> = match val.get("scope").and_then(|v| v.as_str()) {
        Some(scope_str) => scope_str
            .split_whitespace()
            .map(ToOwned::to_owned)
            .collect(),
        None => {
            let mut inherited: BTreeSet<String> =
                prior.map(|p| p.scopes.clone()).unwrap_or_default();
            for s in fallback_scopes {
                inherited.insert(s.clone());
            }
            inherited
        }
    };
    Ok(GoogleOAuthTokens {
        access_token,
        refresh_token,
        expires_at_epoch_sec: now_epoch_secs().saturating_add(expires_in),
        scopes,
    })
}

/// Ensure we have a valid access token carrying `provider.required_scope()`, refreshing silently
/// when possible or launching the isolated 1-click browser OAuth loopback flow on first use.
///
/// Requests ONLY `[provider.required_scope()]` and omits `include_granted_scopes=true` for
/// YouTube so Google Brand Accounts appear cleanly in Google's account picker.
pub fn ensure_google_access_token(
    endpoints: &ShareEndpoints,
    client: &GoogleOAuthClientConfig,
    store: &dyn SecretStore,
    provider: ShareProvider,
    open_browser: impl FnOnce(&str) -> Result<()>,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(ShareProgress),
) -> Result<String> {
    let required = provider.required_scope();
    let now = now_epoch_secs();
    let existing = load_provider_tokens(store, provider)?;

    if let Some(ref tokens) = existing {
        if tokens.scopes.contains(required) {
            if !tokens.access_token.is_empty() && tokens.expires_at_epoch_sec > now.saturating_add(60)
            {
                return Ok(tokens.access_token.clone());
            }
            if tokens.refresh_token.is_some() {
                match refresh_google_access_token_classified(endpoints, client, tokens) {
                    RefreshTokenResult::Refreshed(refreshed) => {
                        if refreshed.scopes.contains(required) {
                            save_refreshed_provider_tokens_checked(
                                store,
                                provider,
                                &refreshed,
                                cancel,
                            )?;
                            return Ok(refreshed.access_token);
                        }
                    }
                    RefreshTokenResult::Transient(err) => {
                        // Propagate temporary network/5xx errors without launching a browser sign-in.
                        return Err(err);
                    }
                    RefreshTokenResult::AuthInvalid => {}
                }
            }
        }
    }

    on_progress(ShareProgress::Authorizing);
    let scope_list = vec![required.to_string()];
    let include_granted_scopes = provider != ShareProvider::YouTubeUnlisted;

    let mut fresh = run_google_oauth_loopback(
        endpoints,
        client,
        &scope_list,
        include_granted_scopes,
        open_browser,
        cancel,
        Duration::from_secs(180),
    )?;
    if !fresh.scopes.contains(required) {
        let name = provider.display_name(false);
        bail!(
            "Google sign-in completed without granting the required {name} upload permission ({required}). Please try again and approve the requested permission."
        );
    }
    if fresh.refresh_token.is_none() {
        fresh.refresh_token = existing.and_then(|t| t.refresh_token);
    }
    save_fresh_oauth_provider_tokens_checked(store, provider, &fresh, cancel)?;
    Ok(fresh.access_token)
}

// ---------------------------------------------------------------------------
// High-level publish workflow (Google Drive & YouTube Unlisted)
// ---------------------------------------------------------------------------

enum UploadInitOutcome {
    SessionUri(String),
    Unauthorized,
}

/// Publish an exported media file to Google Drive (`drive.file`) or YouTube Unlisted
/// (`youtube.upload`), storing tokens in `store` and appending the result to `share-history.json`.
///
/// Includes automatic HTTP `401` remote-revocation recovery: attempts one silent refresh when a
/// refresh token is available; if refresh fails or the retry still returns `401`, purges that
/// provider's stale vault entry and returns an actionable error prompting the user to reconnect.
pub fn publish_export(
    config_dir: &Path,
    store: &dyn SecretStore,
    req: &ShareRequest,
    endpoints: &ShareEndpoints,
    open_browser: impl FnOnce(&str) -> Result<()>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(ShareProgress),
) -> Result<ShareOutcome> {
    if !req.file_path.is_file() {
        bail!("Export file does not exist: {}", req.file_path.display());
    }
    if req.provider == ShareProvider::YouTubeUnlisted && req.mime_type == "image/gif" {
        bail!("YouTube only accepts video files (MP4/MOV), not GIFs. Use Google Drive or Copy video instead.");
    }
    let client = resolve_google_oauth_client(config_dir)
        .ok_or_else(|| anyhow::anyhow!("{}", missing_google_oauth_client_message(config_dir, false)))?;

    let access_token = ensure_google_access_token(
        endpoints,
        &client,
        store,
        req.provider,
        open_browser,
        cancel,
        &mut on_progress,
    )?;

    let outcome = match req.provider {
        ShareProvider::GoogleDrive => upload_to_google_drive(
            endpoints,
            &client,
            store,
            access_token,
            req,
            cancel,
            &mut on_progress,
        )?,
        ShareProvider::YouTubeUnlisted => upload_to_youtube_unlisted(
            endpoints,
            &client,
            store,
            access_token,
            req,
            cancel,
            &mut on_progress,
        )?,
    };

    let _ = append_share_history(config_dir, &outcome);
    Ok(outcome)
}

fn initiate_with_401_recovery(
    endpoints: &ShareEndpoints,
    client: &GoogleOAuthClientConfig,
    store: &dyn SecretStore,
    provider: ShareProvider,
    mut access_token: String,
    cancel: &AtomicBool,
    mut try_init: impl FnMut(&str) -> Result<UploadInitOutcome>,
) -> Result<(String, String)> {
    match try_init(&access_token)? {
        UploadInitOutcome::SessionUri(uri) => Ok((access_token, uri)),
        UploadInitOutcome::Unauthorized => {
            let mut rejected_refresh: Option<String> = None;
            if let Some(existing) = load_provider_tokens(store, provider)? {
                rejected_refresh = existing.refresh_token.clone();
                if existing.refresh_token.is_some() {
                    match refresh_google_access_token_classified(endpoints, client, &existing) {
                        RefreshTokenResult::Refreshed(refreshed) => {
                            if refreshed.scopes.contains(provider.required_scope()) {
                                save_refreshed_provider_tokens_checked(
                                    store,
                                    provider,
                                    &refreshed,
                                    cancel,
                                )?;
                                access_token = refreshed.access_token;
                                if let UploadInitOutcome::SessionUri(uri) = try_init(&access_token)? {
                                    return Ok((access_token, uri));
                                }
                            }
                        }
                        RefreshTokenResult::Transient(err) => {
                            // Do NOT delete stored credentials during transient network/5xx outages.
                            return Err(err);
                        }
                        RefreshTokenResult::AuthInvalid => {}
                    }
                }
            }
            let _ = disconnect_provider_if_matching(
                store,
                provider,
                &access_token,
                rejected_refresh.as_deref(),
            );
            let name = provider.display_name(false);
            bail!(
                "Your {name} authorization expired or was revoked (HTTP 401). Saved credentials were cleared — click {name} again to reconnect."
            );
        }
    }
}

fn upload_to_google_drive(
    endpoints: &ShareEndpoints,
    client: &GoogleOAuthClientConfig,
    store: &dyn SecretStore,
    access_token: String,
    req: &ShareRequest,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(ShareProgress),
) -> Result<ShareOutcome> {
    let total_bytes = fs::metadata(&req.file_path)
        .with_context(|| format!("Failed reading metadata for {}", req.file_path.display()))?
        .len();
    if total_bytes == 0 {
        bail!("Cannot share an empty file");
    }

    let pending_key = pending_drive_file_key(&req.file_path, store, &access_token);
    let reused_pending = pending_key.as_ref().and_then(|k| {
        pending_drive_permissions()
            .lock()
            .ok()
            .and_then(|m| m.get(k).cloned())
    });

    let (active_token, file_id, web_view_link) = if let Some((existing_id, existing_url)) =
        reused_pending
    {
        (access_token, existing_id, existing_url)
    } else {
        on_progress(ShareProgress::Initiating);
        let file_name = req
            .file_path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("{}.mp4", req.title.trim()));
        let meta_body = serde_json::to_vec(&serde_json::json!({
            "name": file_name,
            "mimeType": req.mime_type,
        }))?;
        let len_str = total_bytes.to_string();

        let (active_token, session_uri) = initiate_with_401_recovery(
            endpoints,
            client,
            store,
            ShareProvider::GoogleDrive,
            access_token,
            cancel,
            |tok| {
                let auth_hdr = format!("Bearer {tok}");
                let init = http_exchange(
                    "POST",
                    &endpoints.drive_upload_url,
                    &[
                        ("Authorization", auth_hdr.as_str()),
                        ("Content-Type", "application/json; charset=UTF-8"),
                        ("X-Upload-Content-Type", req.mime_type.as_str()),
                        ("X-Upload-Content-Length", len_str.as_str()),
                    ],
                    Some(&meta_body),
                    Duration::from_secs(30),
                )?;
                if init.status == 401 {
                    return Ok(UploadInitOutcome::Unauthorized);
                }
                if !(200..300).contains(&init.status) {
                    bail!(
                        "Google Drive upload init failed (HTTP {}): {}",
                        init.status,
                        truncate_error(&String::from_utf8_lossy(&init.body))
                    );
                }
                let uri = init
                    .location
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        anyhow::anyhow!("Google Drive did not return a resumable upload Location URL")
                    })?;
                Ok(UploadInitOutcome::SessionUri(uri))
            },
        )?;

        let final_resp = upload_file_resumable_chunks(
            &session_uri,
            &req.file_path,
            &req.mime_type,
            total_bytes,
            cancel,
            on_progress,
        )?;

        let val: serde_json::Value = serde_json::from_slice(&final_resp.body)
            .context("Invalid JSON returned by Google Drive after upload")?;
        let file_id = val
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Google Drive response missing file id"))?
            .to_string();
        let web_view_link = val
            .get("webViewLink")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("https://drive.google.com/file/d/{file_id}/view"));

        // Persist the uploaded file_id before attempting `POST /permissions` so a transient
        // permission failure or late cancel allows Retry to finish link sharing without
        // uploading a duplicate file.
        if let Some(ref key) = pending_key {
            if let Ok(mut map) = pending_drive_permissions().lock() {
                map.insert(key.clone(), (file_id.clone(), web_view_link.clone()));
            }
        }
        (active_token, file_id, web_view_link)
    };

    if cancel.load(Ordering::Acquire) {
        bail!("Upload cancelled before enabling link sharing (private file uploaded to Drive)");
    }
    on_progress(ShareProgress::Finalizing);
    let perm_url = format!("{}/{}/permissions", endpoints.drive_files_base_url, file_id);
    let perm_body = serde_json::to_vec(&serde_json::json!({
        "role": "reader",
        "type": "anyone",
    }))?;
    let send_perm = |tok: &str| -> Result<HttpResponse> {
        let auth_hdr = format!("Bearer {tok}");
        http_exchange(
            "POST",
            &perm_url,
            &[
                ("Authorization", auth_hdr.as_str()),
                ("Content-Type", "application/json; charset=UTF-8"),
            ],
            Some(&perm_body),
            Duration::from_secs(30),
        )
    };
    let mut perm_token = active_token;
    let mut perm_resp = send_perm(&perm_token)?;
    let mut rejected_refresh: Option<String> = None;
    if perm_resp.status == 401 {
        if cancel.load(Ordering::Acquire) {
            bail!("Upload cancelled before enabling link sharing (private file uploaded to Drive)");
        }
        if let Some(existing) = load_provider_tokens(store, ShareProvider::GoogleDrive)? {
            rejected_refresh = existing.refresh_token.clone();
            if existing.refresh_token.is_some() {
                match refresh_google_access_token_classified(endpoints, client, &existing) {
                    RefreshTokenResult::Refreshed(refreshed) => {
                        if refreshed
                            .scopes
                            .contains(ShareProvider::GoogleDrive.required_scope())
                        {
                            save_refreshed_provider_tokens_checked(
                                store,
                                ShareProvider::GoogleDrive,
                                &refreshed,
                                cancel,
                            )?;
                            if cancel.load(Ordering::Acquire) {
                                bail!("Upload cancelled before enabling link sharing (private file uploaded to Drive)");
                            }
                            perm_token = refreshed.access_token;
                            perm_resp = send_perm(&perm_token)?;
                        }
                    }
                    RefreshTokenResult::Transient(err) => {
                        return Err(err).context(
                            "Uploaded to Drive, but token refresh failed before enabling link sharing",
                        );
                    }
                    RefreshTokenResult::AuthInvalid => {
                        let _ = disconnect_provider_if_matching(
                            store,
                            ShareProvider::GoogleDrive,
                            &perm_token,
                            rejected_refresh.as_deref(),
                        );
                    }
                }
            }
        }
    }
    if !(200..300).contains(&perm_resp.status) {
        if perm_resp.status == 401 {
            let _ = disconnect_provider_if_matching(
                store,
                ShareProvider::GoogleDrive,
                &perm_token,
                rejected_refresh.as_deref(),
            );
        } else if perm_resp.status == 404 {
            if let Some(ref key) = pending_key {
                if let Ok(mut map) = pending_drive_permissions().lock() {
                    map.remove(key);
                }
            }
        }
        bail!(
            "Uploaded to Drive, but could not enable link sharing (HTTP {}): {}",
            perm_resp.status,
            truncate_error(&String::from_utf8_lossy(&perm_resp.body))
        );
    }

    if let Some(ref key) = pending_key {
        if let Ok(mut map) = pending_drive_permissions().lock() {
            map.remove(key);
        }
    }

    Ok(ShareOutcome {
        provider: ShareProvider::GoogleDrive,
        url: web_view_link,
        remote_id: file_id,
        title: req.title.clone(),
        bytes: total_bytes,
        created_at: now_iso8601(),
    })
}

fn upload_to_youtube_unlisted(
    endpoints: &ShareEndpoints,
    client: &GoogleOAuthClientConfig,
    store: &dyn SecretStore,
    access_token: String,
    req: &ShareRequest,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(ShareProgress),
) -> Result<ShareOutcome> {
    let total_bytes = fs::metadata(&req.file_path)
        .with_context(|| format!("Failed reading metadata for {}", req.file_path.display()))?
        .len();
    if total_bytes == 0 {
        bail!("Cannot share an empty file");
    }

    on_progress(ShareProgress::Initiating);
    let title: String = {
        let trimmed = req.title.trim();
        if trimmed.is_empty() {
            "OpenScreen Recording".to_string()
        } else {
            trimmed.chars().take(100).collect()
        }
    };
    let meta_body = serde_json::to_vec(&serde_json::json!({
        "snippet": {
            "title": title,
            "description": req.description,
            "categoryId": "28",
        },
        "status": {
            "privacyStatus": "unlisted",
            "selfDeclaredMadeForKids": false,
        },
    }))?;
    let len_str = total_bytes.to_string();

    let (_active_token, session_uri) = initiate_with_401_recovery(
        endpoints,
        client,
        store,
        ShareProvider::YouTubeUnlisted,
        access_token,
        cancel,
        |tok| {
            let auth_hdr = format!("Bearer {tok}");
            let init = http_exchange(
                "POST",
                &endpoints.youtube_upload_url,
                &[
                    ("Authorization", auth_hdr.as_str()),
                    ("Content-Type", "application/json; charset=UTF-8"),
                    ("X-Upload-Content-Type", req.mime_type.as_str()),
                    ("X-Upload-Content-Length", len_str.as_str()),
                ],
                Some(&meta_body),
                Duration::from_secs(30),
            )?;
            if init.status == 401 {
                return Ok(UploadInitOutcome::Unauthorized);
            }
            if !(200..300).contains(&init.status) {
                bail!(
                    "YouTube upload init failed (HTTP {}): {}",
                    init.status,
                    truncate_error(&String::from_utf8_lossy(&init.body))
                );
            }
            let uri = init
                .location
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    anyhow::anyhow!("YouTube did not return a resumable upload Location URL")
                })?;
            Ok(UploadInitOutcome::SessionUri(uri))
        },
    )?;

    let final_resp = upload_file_resumable_chunks(
        &session_uri,
        &req.file_path,
        &req.mime_type,
        total_bytes,
        cancel,
        on_progress,
    )?;

    on_progress(ShareProgress::Finalizing);
    let val: serde_json::Value = serde_json::from_slice(&final_resp.body)
        .context("Invalid JSON returned by YouTube after upload")?;
    let video_id = val
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("YouTube response missing video id"))?
        .to_string();

    Ok(ShareOutcome {
        provider: ShareProvider::YouTubeUnlisted,
        url: format!("https://youtu.be/{video_id}"),
        remote_id: video_id,
        title,
        bytes: total_bytes,
        created_at: now_iso8601(),
    })
}

fn parse_acknowledged_range_next_offset(range_hdr: Option<&str>) -> Option<u64> {
    let raw = range_hdr?.trim();
    if raw.is_empty() {
        return None;
    }
    // Google returns `Range: bytes=0-<last_byte>` (occasionally `bytes 0-<last_byte>`).
    let spec = raw
        .strip_prefix("bytes=")
        .or_else(|| raw.strip_prefix("BYTES="))
        .or_else(|| raw.strip_prefix("bytes "))
        .or_else(|| raw.strip_prefix("BYTES "))
        .unwrap_or(raw)
        .trim();
    let last_segment = spec.rsplit(',').next()?.trim();
    let range_part = last_segment.split('/').next()?.trim();
    let (_start, end_str) = range_part.split_once('-')?;
    let last_byte: u64 = end_str.trim().parse().ok()?;
    last_byte.checked_add(1)
}

fn upload_file_resumable_chunks(
    session_uri: &str,
    file_path: &Path,
    mime_type: &str,
    total_bytes: u64,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(ShareProgress),
) -> Result<HttpResponse> {
    upload_file_resumable_chunks_with_chunk_size(
        session_uri,
        file_path,
        mime_type,
        total_bytes,
        RESUMABLE_CHUNK_BYTES,
        cancel,
        on_progress,
    )
}

fn upload_file_resumable_chunks_with_chunk_size(
    session_uri: &str,
    file_path: &Path,
    mime_type: &str,
    total_bytes: u64,
    chunk_size: usize,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(ShareProgress),
) -> Result<HttpResponse> {
    const MAX_ZERO_PROGRESS_308_RETRIES: u32 = 5;
    const MAX_TRANSIENT_RECOVERY_ATTEMPTS: u32 = 3;

    let mut file = File::open(file_path)
        .with_context(|| format!("Failed to open {} for upload", file_path.display()))?;
    let mut buf = vec![0u8; chunk_size.max(1)];
    let mut offset: u64 = 0;
    let mut zero_progress_retries: u32 = 0;
    let mut transient_recovery_attempts: u32 = 0;

    on_progress(ShareProgress::Uploading {
        uploaded_bytes: 0,
        total_bytes,
    });

    while offset < total_bytes {
        if cancel.load(Ordering::Acquire) {
            bail!("Upload cancelled");
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut filled = 0usize;
        let remaining = (total_bytes - offset) as usize;
        let want = remaining.min(buf.len());
        while filled < want {
            let n = file.read(&mut buf[filled..want])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            bail!("Unexpected EOF while reading upload file");
        }
        let submitted_end = offset + (filled as u64);
        let end = submitted_end - 1;
        let range_hdr = format!("bytes {offset}-{end}/{total_bytes}");
        let exchange_res = http_exchange(
            "PUT",
            session_uri,
            &[
                ("Content-Type", mime_type),
                ("Content-Range", range_hdr.as_str()),
            ],
            Some(&buf[..filled]),
            Duration::from_secs(180),
        );

        let is_recoverable_failure = match &exchange_res {
            Err(_) => true,
            Ok(resp) => matches!(resp.status, 500 | 502 | 503 | 504),
        };
        if is_recoverable_failure {
            if cancel.load(Ordering::Acquire) {
                bail!("Upload cancelled");
            }
            if transient_recovery_attempts < MAX_TRANSIENT_RECOVERY_ATTEMPTS {
                transient_recovery_attempts += 1;
                let backoff_ms = 100u64 << (transient_recovery_attempts - 1);
                std::thread::sleep(Duration::from_millis(backoff_ms));
                let status_range = format!("bytes */{total_bytes}");
                if let Ok(status_resp) = http_exchange(
                    "PUT",
                    session_uri,
                    &[("Content-Range", status_range.as_str())],
                    None,
                    Duration::from_secs(30),
                ) {
                    if (200..300).contains(&status_resp.status) {
                        on_progress(ShareProgress::Uploading {
                            uploaded_bytes: total_bytes,
                            total_bytes,
                        });
                        return Ok(status_resp);
                    }
                    if status_resp.status == 308 {
                        offset = parse_acknowledged_range_next_offset(status_resp.range.as_deref())
                            .map(|n| n.min(total_bytes))
                            .unwrap_or(0);
                        on_progress(ShareProgress::Uploading {
                            uploaded_bytes: offset,
                            total_bytes,
                        });
                        continue;
                    }
                }
                continue;
            }
        }

        let resp = exchange_res?;
        transient_recovery_attempts = 0;

        if (200..300).contains(&resp.status) {
            offset = submitted_end;
            on_progress(ShareProgress::Uploading {
                uploaded_bytes: offset,
                total_bytes,
            });
            return Ok(resp);
        }
        if resp.status == 308 {
            let ack_next = parse_acknowledged_range_next_offset(resp.range.as_deref())
                .map(|n| n.clamp(offset, submitted_end))
                .unwrap_or(offset);
            if ack_next > offset {
                offset = ack_next;
                zero_progress_retries = 0;
            } else {
                zero_progress_retries += 1;
                if zero_progress_retries > MAX_ZERO_PROGRESS_308_RETRIES {
                    bail!(
                        "Resumable upload stalled: server acknowledged no progress after {MAX_ZERO_PROGRESS_308_RETRIES} retries"
                    );
                }
            }
            on_progress(ShareProgress::Uploading {
                uploaded_bytes: offset,
                total_bytes,
            });
            if offset < total_bytes {
                continue;
            }
        }
        bail!(
            "Upload chunk failed (HTTP {}): {}",
            resp.status,
            truncate_error(&String::from_utf8_lossy(&resp.body))
        );
    }

    bail!("Resumable upload ended without a final confirmation response")
}

// ---------------------------------------------------------------------------
// Local Share History (`<configDir>/share-history.json`)
// ---------------------------------------------------------------------------

pub fn load_share_history(config_dir: &Path) -> Vec<ShareHistoryEntry> {
    let path = config_dir.join(SHARE_HISTORY_FILE);
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str::<ShareHistoryFile>(&raw)
        .map(|f| f.entries)
        .unwrap_or_default()
}

pub fn append_share_history(config_dir: &Path, outcome: &ShareOutcome) -> Result<()> {
    let mut entries = load_share_history(config_dir);
    entries.insert(
        0,
        ShareHistoryEntry {
            id: openscreen_core::store::next_unique_id("sh"),
            provider: outcome.provider,
            title: outcome.title.clone(),
            url: outcome.url.clone(),
            remote_id: outcome.remote_id.clone(),
            bytes: outcome.bytes,
            created_at: outcome.created_at.clone(),
        },
    );
    entries.truncate(MAX_SHARE_HISTORY_ENTRIES);
    fs::create_dir_all(config_dir)?;
    let path = config_dir.join(SHARE_HISTORY_FILE);
    let json = serde_json::to_string_pretty(&ShareHistoryFile { entries })?;
    write_file_atomic(&path, json.as_bytes())
}

// ---------------------------------------------------------------------------
// System Browser Opener (cross-platform, zero shell-escaping bugs)
// ---------------------------------------------------------------------------

pub fn open_url_in_system_browser(url: &str) -> Result<()> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        bail!("Refusing to open non-HTTP URL in browser");
    }

    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;
        use std::ptr;
        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: *mut c_void,
                lp_operation: *const u16,
                lp_file: *const u16,
                lp_parameters: *const u16,
                lp_directory: *const u16,
                n_show_cmd: i32,
            ) -> isize;
        }
        const SW_SHOWNORMAL: i32 = 1;
        let op: Vec<u16> = "open\0".encode_utf16().collect();
        let file: Vec<u16> = trimmed.encode_utf16().chain(Some(0)).collect();
        let ret = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if ret <= 32 {
            bail!("ShellExecuteW failed to open browser (code {ret})");
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(trimmed)
            .spawn()
            .context("Failed launching default browser via `open`")?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(trimmed)
            .spawn()
            .context("Failed launching default browser via `xdg-open`")?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Minimal zero-Tokio HTTP/HTTPS transport returning status + Location + body
// ---------------------------------------------------------------------------

/// Read a complete HTTP request line from an accepted loopback OAuth callback socket.
///
/// Explicitly switches the accepted stream to blocking mode (since Windows and macOS inherit the
/// listener's nonblocking mode on accepted sockets), applies a bounded read timeout, retries
/// `Interrupted`/`WouldBlock` until the deadline, and accumulates bytes up to 8 KiB until `\n`.
fn read_http_request_line(stream: &mut TcpStream, timeout: Duration) -> String {
    const MAX_LINE_BYTES: usize = 8192;
    let _ = stream.set_nonblocking(false);
    let deadline = Instant::now() + timeout;
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 512];
    while buf.len() < MAX_LINE_BYTES {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if remaining.is_zero() {
            break;
        }
        let _ = stream.set_read_timeout(Some(remaining));
        let max_read = (MAX_LINE_BYTES - buf.len()).min(chunk.len());
        match stream.read(&mut chunk[..max_read]) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.contains(&b'\n') {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&buf);
    text.lines().next().unwrap_or("").trim_end_matches('\r').to_string()
}

#[derive(Debug, Clone)]
struct HttpResponse {
    status: u16,
    location: Option<String>,
    range: Option<String>,
    body: Vec<u8>,
}

fn truncate_error(s: &str) -> String {
    let cleaned = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() <= 200 {
        cleaned
    } else {
        let mut out: String = cleaned.chars().take(199).collect();
        out.push('…');
        out
    }
}

/// Reject CR/LF/NUL injection in custom HTTP header names and values across all transports.
pub(crate) fn validate_http_headers(headers: &[(&str, &str)]) -> Result<()> {
    for &(name, value) in headers {
        if name.is_empty()
            || name
                .bytes()
                .any(|b| b == b'\r' || b == b'\n' || b == b'\0' || b == b':' || b.is_ascii_whitespace())
        {
            bail!("Invalid HTTP header name");
        }
        if value
            .bytes()
            .any(|b| b == b'\r' || b == b'\n' || b == b'\0')
        {
            bail!("HTTP header `{name}` contains forbidden CR/LF/NUL characters");
        }
    }
    Ok(())
}

fn validate_http_request_target(method: &str, url: &ParsedHttpUrl) -> Result<()> {
    let has_ctl = |s: &str| s.bytes().any(|b| b == b'\r' || b == b'\n' || b == b'\0');
    if method.is_empty() || has_ctl(method) || method.bytes().any(|b| b.is_ascii_whitespace()) {
        bail!("Invalid HTTP method");
    }
    if url.host.is_empty() || has_ctl(&url.host) || has_ctl(&url.path) {
        bail!("Invalid HTTP URL containing control characters");
    }
    Ok(())
}

/// Parse status code, `Location`, and `Range` headers strictly from the **LAST** HTTP response
/// header block (handling `HTTP/1.1 100 Continue` or proxy `200 Connection established` preambles
/// cleanly).
pub(crate) fn parse_last_http_headers_full(
    hdr_text: &str,
) -> (u16, Option<String>, Option<String>) {
    let lines: Vec<&str> = hdr_text.lines().collect();
    let Some(last_idx) = lines.iter().rposition(|l| l.starts_with("HTTP/")) else {
        return (0, None, None);
    };
    let status = lines[last_idx]
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let mut location = None;
    let mut range = None;
    for line in lines[last_idx + 1..]
        .iter()
        .take_while(|l| !l.trim().is_empty())
    {
        if let Some((name, val)) = line.split_once(':') {
            let trimmed_name = name.trim();
            let v = val.trim();
            if v.is_empty() {
                continue;
            }
            if location.is_none() && trimmed_name.eq_ignore_ascii_case("location") {
                location = Some(v.to_string());
            } else if range.is_none() && trimmed_name.eq_ignore_ascii_case("range") {
                range = Some(v.to_string());
            }
        }
    }
    (status, location, range)
}

/// Parse status code and `Location` header strictly from the **LAST** HTTP response header block.
#[cfg(test)]
pub(crate) fn parse_last_http_headers(hdr_text: &str) -> (u16, Option<String>) {
    let (status, location, _range) = parse_last_http_headers_full(hdr_text);
    (status, location)
}

fn http_exchange(
    method: &str,
    url_str: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<HttpResponse> {
    let url = parse_http_url(url_str)?;
    validate_http_request_target(method, &url)?;
    validate_http_headers(headers)?;
    if !url.tls {
        return http_exchange_plain(method, &url, headers, body, timeout);
    }
    #[cfg(windows)]
    {
        http_exchange_winhttp(method, &url, headers, body, timeout)
    }
    #[cfg(not(windows))]
    {
        http_exchange_curl(method, url_str, headers, body, timeout)
    }
}

fn http_exchange_plain(
    method: &str,
    url: &ParsedHttpUrl,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<HttpResponse> {
    validate_http_request_target(method, url)?;
    validate_http_headers(headers)?;

    let addr = format!("{}:{}", url.host, url.port);
    let mut stream =
        TcpStream::connect(&addr).with_context(|| format!("failed to connect to {addr}"))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    let payload = body.unwrap_or(&[]);
    let mut req = format!(
        "{method} {} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n",
        url.path,
        payload.len()
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes())?;
    if !payload.is_empty() {
        stream.write_all(payload)?;
    }
    stream.flush()?;

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;

    // Advance past any informational 1xx header block (e.g. `100 Continue`).
    let mut cursor = 0usize;
    let (status, location, range, body_start) = loop {
        let Some(rel_split) = raw[cursor..].windows(4).position(|w| w == b"\r\n\r\n") else {
            bail!("malformed HTTP response from {addr}");
        };
        let split = cursor + rel_split;
        let head = String::from_utf8_lossy(&raw[cursor..split]);
        let (st, loc, rng) = parse_last_http_headers_full(&head);
        let next_start = split + 4;
        if (100..200).contains(&st) && raw[next_start..].starts_with(b"HTTP/") {
            cursor = next_start;
            continue;
        }
        break (st, loc, rng, next_start);
    };
    let resp_body = raw[body_start..].to_vec();
    Ok(HttpResponse {
        status,
        location,
        range,
        body: resp_body,
    })
}

#[cfg(windows)]
fn http_exchange_winhttp(
    method: &str,
    url: &ParsedHttpUrl,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<HttpResponse> {
    use std::ffi::c_void;
    use std::ptr;

    validate_http_request_target(method, url)?;
    validate_http_headers(headers)?;

    type HInternet = *mut c_void;
    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_LOCATION: u32 = 33;
    const WINHTTP_QUERY_CUSTOM: u32 = 65535;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const WINHTTP_OPTION_DISABLE_FEATURE: u32 = 63;
    const WINHTTP_DISABLE_REDIRECTS: u32 = 0x0000_0002;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            psz_agent_w: *const u16,
            dw_access_type: u32,
            psz_proxy_w: *const u16,
            psz_proxy_bypass_w: *const u16,
            dw_flags: u32,
        ) -> HInternet;
        fn WinHttpSetTimeouts(
            h_internet: HInternet,
            n_resolve_timeout: i32,
            n_connect_timeout: i32,
            n_send_timeout: i32,
            n_receive_timeout: i32,
        ) -> i32;
        fn WinHttpSetOption(
            h_internet: HInternet,
            dw_option: u32,
            lp_buffer: *const c_void,
            dw_buffer_length: u32,
        ) -> i32;
        fn WinHttpConnect(
            h_session: HInternet,
            pswz_server_name: *const u16,
            n_server_port: u16,
            dw_reserved: u32,
        ) -> HInternet;
        fn WinHttpOpenRequest(
            h_connect: HInternet,
            pwsz_verb: *const u16,
            pwsz_object_name: *const u16,
            pwsz_version: *const u16,
            pwsz_referrer: *const u16,
            ppwsz_accept_types: *const *const u16,
            dw_flags: u32,
        ) -> HInternet;
        fn WinHttpAddRequestHeaders(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            dw_modifiers: u32,
        ) -> i32;
        fn WinHttpSendRequest(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *const c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> i32;
        fn WinHttpWriteData(
            h_request: HInternet,
            lp_buffer: *const c_void,
            dw_number_of_bytes_to_write: u32,
            lpdw_number_of_bytes_written: *mut u32,
        ) -> i32;
        fn WinHttpReceiveResponse(h_request: HInternet, lp_reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            h_request: HInternet,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(
            h_request: HInternet,
            lp_buffer: *mut c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(h_internet: HInternet) -> i32;
    }

    struct Guard(HInternet);
    impl Drop for Guard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    let ua = to_wide(&format!("OpenScreen-Native/{}", env!("CARGO_PKG_VERSION")));
    let session = Guard(unsafe {
        WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )
    });
    if session.0.is_null() {
        bail!("WinHttpOpen failed: {}", std::io::Error::last_os_error());
    }
    let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
    unsafe {
        WinHttpSetTimeouts(session.0, 15_000, 15_000, ms, ms);
    }

    let host_w = to_wide(&url.host);
    let conn = Guard(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), url.port, 0) });
    if conn.0.is_null() {
        bail!("WinHttpConnect failed: {}", std::io::Error::last_os_error());
    }
    let verb_w = to_wide(method);
    let path_w = to_wide(&url.path);
    let flags = if url.tls { WINHTTP_FLAG_SECURE } else { 0 };
    let req = Guard(unsafe {
        WinHttpOpenRequest(
            conn.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        )
    });
    if req.0.is_null() {
        bail!("WinHttpOpenRequest failed: {}", std::io::Error::last_os_error());
    }

    // Disable automatic redirects so Google's `308 Resume Incomplete` and `Location` headers
    // are returned verbatim to the caller.
    let disable_flags = WINHTTP_DISABLE_REDIRECTS;
    unsafe {
        WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&disable_flags as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }

    for (k, v) in headers {
        let line = to_wide(&format!("{k}: {v}\r\n"));
        unsafe {
            WinHttpAddRequestHeaders(req.0, line.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD);
        }
    }

    let payload = body.unwrap_or(&[]);
    let total_len = payload.len() as u32;
    if unsafe { WinHttpSendRequest(req.0, ptr::null(), 0, ptr::null(), 0, total_len, 0) } == 0 {
        bail!("WinHttpSendRequest failed: {}", std::io::Error::last_os_error());
    }

    // Write request payload in 64 KiB slices.
    let mut sent = 0usize;
    while sent < payload.len() {
        let slice = &payload[sent..(sent + 65_536).min(payload.len())];
        let mut written: u32 = 0;
        if unsafe {
            WinHttpWriteData(
                req.0,
                slice.as_ptr().cast(),
                slice.len() as u32,
                &mut written,
            )
        } == 0
        {
            bail!("WinHttpWriteData failed: {}", std::io::Error::last_os_error());
        }
        sent += written as usize;
    }

    if unsafe { WinHttpReceiveResponse(req.0, ptr::null_mut()) } == 0 {
        bail!(
            "WinHttpReceiveResponse failed: {}",
            std::io::Error::last_os_error()
        );
    }

    let mut status_code: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status_code as *mut u32).cast(),
            &mut status_len,
            ptr::null_mut(),
        );
    }

    let mut loc_buf = vec![0u16; 4096];
    let mut loc_bytes = (loc_buf.len() * 2) as u32;
    let location = if unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_LOCATION,
            ptr::null(),
            loc_buf.as_mut_ptr().cast(),
            &mut loc_bytes,
            ptr::null_mut(),
        )
    } != 0
    {
        let chars = (loc_bytes as usize) / 2;
        let s = String::from_utf16_lossy(&loc_buf[..chars])
            .trim_end_matches('\0')
            .trim()
            .to_string();
        if s.is_empty() { None } else { Some(s) }
    } else {
        None
    };

    let mut range_buf = vec![0u16; 256];
    let mut range_bytes = (range_buf.len() * 2) as u32;
    let range_name_w = to_wide("Range");
    let range = if unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_CUSTOM,
            range_name_w.as_ptr(),
            range_buf.as_mut_ptr().cast(),
            &mut range_bytes,
            ptr::null_mut(),
        )
    } != 0
    {
        let chars = (range_bytes as usize) / 2;
        let s = String::from_utf16_lossy(&range_buf[..chars])
            .trim_end_matches('\0')
            .trim()
            .to_string();
        if s.is_empty() { None } else { Some(s) }
    } else {
        None
    };

    let mut resp_body = Vec::new();
    let mut chunk = [0u8; 16_384];
    loop {
        let mut read_n: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                req.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read_n,
            )
        };
        if ok == 0 || read_n == 0 {
            break;
        }
        resp_body.extend_from_slice(&chunk[..read_n as usize]);
    }

    Ok(HttpResponse {
        status: status_code as u16,
        location,
        range,
        body: resp_body,
    })
}

#[cfg(not(windows))]
fn http_exchange_curl(
    method: &str,
    url_str: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<HttpResponse> {
    use std::process::Stdio;

    validate_http_headers(headers)?;
    if method.bytes().any(|b| b == b'\r' || b == b'\n' || b == b'\0')
        || url_str.bytes().any(|b| b == b'\r' || b == b'\n' || b == b'\0')
    {
        bail!("Invalid HTTP method or URL containing control characters");
    }

    let temp_dir = std::env::temp_dir();
    let id = openscreen_core::store::next_unique_id("os-share-http");
    let hdr_path = temp_dir.join(format!("{id}.hdr"));
    let req_hdr_path = temp_dir.join(format!("{id}.reqhdr"));

    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let _cleanup_resp_hdr = Cleanup(hdr_path.clone());
    let _cleanup_req_hdr = Cleanup(req_hdr_path.clone());

    // Pre-create the response-header file as owner-only (0600, O_EXCL) before curl runs so
    // resumable upload `Location` URLs are never readable by other local users in /tmp (CWE-378).
    {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&hdr_path)
                .context("Failed creating private response header file for curl")?;
        }
        #[cfg(not(unix))]
        {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&hdr_path)
                .context("Failed creating private response header file for curl")?;
        }
    }

    // Keep sensitive headers (such as `Authorization: Bearer ...`) out of `curl` process
    // arguments (CWE-214) by writing them to an owner-only (0600) temporary header file.
    if !headers.is_empty() {
        #[cfg(unix)]
        let mut f = {
            use std::os::unix::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&req_hdr_path)
                .context("Failed creating private header file for curl")?
        };
        #[cfg(not(unix))]
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&req_hdr_path)
            .context("Failed creating private header file for curl")?;
        for (k, v) in headers {
            writeln!(f, "{k}: {v}").context("Failed writing curl request headers")?;
        }
        f.flush().context("Failed flushing curl request headers")?;
    }

    let mut cmd = std::process::Command::new("curl");
    cmd.args([
        "-sS",
        "-X",
        method,
        "--max-time",
        &timeout.as_secs().max(1).to_string(),
        "-H",
        "Expect:",
        "-D",
    ])
    .arg(&hdr_path);

    if !headers.is_empty() {
        cmd.arg("-H").arg(format!("@{}", req_hdr_path.display()));
    }

    if body.is_some() {
        cmd.arg("--data-binary").arg("@-");
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd.arg(url_str);

    let mut child = cmd
        .spawn()
        .context("Failed executing `curl` for sharing upload")?;

    let mut write_err: Option<std::io::Error> = None;
    let output = std::thread::scope(|scope| {
        let writer = body.map(|payload| {
            let mut stdin = child.stdin.take().expect("curl stdin piped");
            scope.spawn(move || {
                let res = stdin.write_all(payload);
                drop(stdin);
                res
            })
        });
        let out = child.wait_with_output();
        if let Some(handle) = writer {
            if let Ok(Err(err)) = handle.join() {
                write_err = Some(err);
            }
        }
        out
    })
    .context("Failed waiting for `curl` sharing upload")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("curl request failed: {}", truncate_error(&stderr));
    }
    if let Some(err) = write_err {
        bail!("Failed streaming request body to curl stdin: {err}");
    }

    let hdr_text = fs::read_to_string(&hdr_path).unwrap_or_default();
    let (status, location, range) = parse_last_http_headers_full(&hdr_text);

    Ok(HttpResponse {
        status,
        location,
        range,
        body: output.stdout,
    })
}

#[cfg(test)]
pub(crate) static SHARE_ENV_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AssetKind, AxcutAsset, AxcutClip, RegionOrigin,
    };
    use openscreen_core::markers::AxcutTimelineMarker;
    use openscreen_core::secrets::InMemorySecretStore;
    use std::sync::{Arc, Mutex};

    fn simulate_browser_callback(auth_url: &str, code: &str) {
        let query = auth_url.split_once('?').unwrap().1;
        let mut redirect = String::new();
        let mut state = String::new();
        for kv in query.split('&') {
            let (k, v) = kv.split_once('=').unwrap();
            if k == "redirect_uri" {
                redirect = url_decode_component(v);
            } else if k == "state" {
                state = url_decode_component(v);
            }
        }
        let callback = format!("{redirect}?code={code}&state={state}");
        std::thread::spawn(move || {
            let parsed = parse_http_url(&callback).unwrap();
            let _ = http_exchange_plain("GET", &parsed, &[], None, Duration::from_secs(5));
        });
    }

    fn read_http_request(stream: &mut TcpStream) -> (String, String) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut req = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            let n = stream.read(&mut tmp).unwrap_or(0);
            if n == 0 {
                break req.len();
            }
            req.extend_from_slice(&tmp[..n]);
            if let Some(pos) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let head = String::from_utf8_lossy(&req[..header_end]).to_string();
        let content_len: usize = head
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("content-length") {
                    v.trim().parse().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        while req.len() < header_end + content_len {
            let n = stream.read(&mut tmp).unwrap_or(0);
            if n == 0 {
                break;
            }
            req.extend_from_slice(&tmp[..n]);
        }
        let body = String::from_utf8_lossy(&req[header_end..]).to_string();
        (head, body)
    }

    #[test]
    fn pkce_s256_matches_rfc_7636_appendix_b_vector() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(pkce_s256_challenge(verifier), expected);
    }

    #[test]
    fn oauth_callback_parser_handles_code_error_and_ignores_favicon() {
        assert_eq!(
            parse_oauth_callback_request_line(
                "GET /oauth2/callback?code=abc%2F123&state=st99 HTTP/1.1"
            ),
            OAuthCallbackResult::Code {
                code: "abc/123".into(),
                state: "st99".into(),
            }
        );
        assert_eq!(
            parse_oauth_callback_request_line(
                "GET /oauth2/callback?error=access_denied&error_description=User+cancelled HTTP/1.1"
            ),
            OAuthCallbackResult::Error {
                error: "access_denied".into(),
                description: Some("User cancelled".into()),
            }
        );
        assert_eq!(
            parse_oauth_callback_request_line("GET /favicon.ico HTTP/1.1"),
            OAuthCallbackResult::Ignore
        );
    }

    #[test]
    fn parses_google_cloud_console_installed_client_json() {
        let raw = r#"{
            "installed": {
                "client_id": "12345.apps.googleusercontent.com",
                "client_secret": "GOCSPX-demo-secret",
                "redirect_uris": ["http://localhost"]
            }
        }"#;
        let cfg = parse_google_oauth_client_json(raw).unwrap();
        assert_eq!(cfg.client_id, "12345.apps.googleusercontent.com");
        assert_eq!(cfg.client_secret.as_deref(), Some("GOCSPX-demo-secret"));
    }

    #[test]
    fn youtube_description_builds_chapters_from_document_markers() {
        let mut doc = create_empty_document("proj-1", "Demo", "2026-12-30T00:00:00Z");
        doc.assets.push(AxcutAsset {
            id: "a1".into(),
            kind: AssetKind::Video,
            label: "take.mp4".into(),
            original_path: "take.mp4".into(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(45.0),
            size_bytes: None,
            video: None,
            audio: None,
            transcription_failure: None,
            camera_track: None,
        });
        doc.timeline.clips.push(AxcutClip {
            id: "c1".into(),
            asset_id: "a1".into(),
            source_start_sec: 0.0,
            source_end_sec: Some(45.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 45.0,
            word_refs: Vec::new(),
            origin: RegionOrigin::User,
            reason: "take".into(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
            sound: None,
        });
        doc.markers.push(AxcutTimelineMarker {
            id: "m1".into(),
            asset_id: "a1".into(),
            t_ms: 14_000.0,
            label: Some("Filters".into()),
            color: None,
        });
        doc.markers.push(AxcutTimelineMarker {
            id: "m2".into(),
            asset_id: "a1".into(),
            t_ms: 28_000.0,
            label: Some("Latency".into()),
            color: None,
        });

        let desc = build_youtube_description(&doc);
        assert!(desc.contains("0:00 Intro"), "desc={desc}");
        assert!(desc.contains("0:14 Filters"), "desc={desc}");
        assert!(desc.contains("0:28 Latency"), "desc={desc}");
    }

    #[test]
    fn brand_account_scope_isolation_keeps_drive_and_youtube_independent() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let base_srv = base.clone();

        let seen_auth_headers = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let seen_clone = Arc::clone(&seen_auth_headers);

        // Expect 10 HTTP requests:
        // Drive #1: POST /token + POST /upload/drive + PUT + POST /permissions (4)
        // Drive #2 (reuses Drive token): POST /upload/drive + PUT + POST /permissions (3)
        // YouTube #1 (fresh isolated OAuth): POST /token + POST /upload/youtube + PUT (3)
        let handle = std::thread::spawn(move || {
            for _ in 0..10 {
                let Ok((mut stream, _)) = server.accept() else {
                    break;
                };
                let (head, body) = read_http_request(&mut stream);
                let first_line = head.lines().next().unwrap_or("").to_string();
                let auth = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.trim().eq_ignore_ascii_case("authorization") {
                            Some(v.trim().to_string())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default();
                seen_clone.lock().unwrap().push((first_line.clone(), auth));

                let resp = if first_line.starts_with("POST /token ") {
                    if body.contains("code=drive_code") {
                        let b = r#"{"access_token":"ya29.drive_only","refresh_token":"1//drive_ref","expires_in":3600,"scope":"https://www.googleapis.com/auth/drive.file"}"#;
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())
                    } else {
                        let b = r#"{"access_token":"ya29.yt_brand","refresh_token":"1//yt_brand_ref","expires_in":3600,"scope":"https://www.googleapis.com/auth/youtube.upload"}"#;
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())
                    }
                } else if first_line.starts_with("POST /upload/drive") {
                    format!(
                        "HTTP/1.1 200 OK\r\nLocation: {base_srv}/put/drive-session-1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else if first_line.starts_with("PUT /put/drive-session-1") {
                    let b = r#"{"id":"drv_999","webViewLink":"https://drive.google.com/file/d/drv_999/view"}"#;
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())
                } else if first_line.starts_with("POST /drive/files/drv_999/permissions") {
                    let b = r#"{"id":"anyoneWithLink"}"#;
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())
                } else if first_line.starts_with("POST /upload/youtube") {
                    format!(
                        "HTTP/1.1 200 OK\r\nLocation: {base_srv}/put/yt-session-1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else if first_line.starts_with("PUT /put/yt-session-1") {
                    let b = r#"{"id":"yt_abc123"}"#;
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let dir = std::env::temp_dir().join(format!(
            "openscreen-share-brand-test-{}",
            openscreen_core::store::next_unique_id("t")
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(GOOGLE_OAUTH_CLIENT_FILE),
            r#"{"installed":{"client_id":"cid","client_secret":"csec"}}"#,
        )
        .unwrap();
        let video_path = dir.join("demo.mp4");
        fs::write(&video_path, vec![0x42u8; 4096]).unwrap();

        let endpoints = ShareEndpoints::from_loopback_base_url(&base).unwrap();
        let store = InMemorySecretStore::new();
        let cancel = Arc::new(AtomicBool::new(false));

        // 1) Drive auth requests ONLY drive.file and stores under drive.* namespace
        let drive_auth_url = Arc::new(Mutex::new(String::new()));
        let drive_auth_capture = Arc::clone(&drive_auth_url);
        let drive_req = ShareRequest::for_file(
            ShareProvider::GoogleDrive,
            video_path.clone(),
            "Demo Video",
            "",
        );
        let drive_out = publish_export(
            &dir,
            &store,
            &drive_req,
            &endpoints,
            |auth_url| {
                *drive_auth_capture.lock().unwrap() = auth_url.to_string();
                simulate_browser_callback(auth_url, "drive_code");
                Ok(())
            },
            &cancel,
            |_| {},
        )
        .unwrap();
        assert_eq!(drive_out.url, "https://drive.google.com/file/d/drv_999/view");
        assert!(is_provider_connected(&store, ShareProvider::GoogleDrive));
        assert!(
            !is_provider_connected(&store, ShareProvider::YouTubeUnlisted),
            "Drive sign-in must NOT connect YouTube"
        );
        let d_url = drive_auth_url.lock().unwrap().clone();
        assert!(d_url.contains("drive.file"), "drive auth_url={d_url}");
        assert!(!d_url.contains("youtube.upload"), "drive auth_url={d_url}");
        assert!(d_url.contains("include_granted_scopes=true"), "drive auth_url={d_url}");

        // 2) Second Drive call reuses Drive token with 0 browser launch
        let drive_out_2 = publish_export(
            &dir,
            &store,
            &drive_req,
            &endpoints,
            |_| panic!("Drive should reuse its stored token"),
            &cancel,
            |_| {},
        )
        .unwrap();
        assert_eq!(drive_out_2.url, "https://drive.google.com/file/d/drv_999/view");

        // 3) YouTube triggers its OWN Brand-Account-safe OAuth: ONLY youtube.upload,
        //    NO drive.file, NO include_granted_scopes!
        let yt_auth_url = Arc::new(Mutex::new(String::new()));
        let yt_auth_capture = Arc::clone(&yt_auth_url);
        let yt_req = ShareRequest::for_file(
            ShareProvider::YouTubeUnlisted,
            video_path,
            "Demo Video",
            "0:00 Intro",
        );
        let yt_out = publish_export(
            &dir,
            &store,
            &yt_req,
            &endpoints,
            |auth_url| {
                *yt_auth_capture.lock().unwrap() = auth_url.to_string();
                simulate_browser_callback(auth_url, "yt_brand_code");
                Ok(())
            },
            &cancel,
            |_| {},
        )
        .unwrap();
        assert_eq!(yt_out.url, "https://youtu.be/yt_abc123");
        assert!(is_provider_connected(&store, ShareProvider::GoogleDrive));
        assert!(is_provider_connected(&store, ShareProvider::YouTubeUnlisted));

        let y_url = yt_auth_url.lock().unwrap().clone();
        assert!(y_url.contains("youtube.upload"), "yt auth_url={y_url}");
        assert!(
            !y_url.contains("drive.file"),
            "YouTube auth must NEVER request drive.file (blocks Brand Accounts): {y_url}"
        );
        assert!(
            !y_url.contains("include_granted_scopes"),
            "YouTube auth must omit include_granted_scopes: {y_url}"
        );

        // Verify vault isolation: Drive and YouTube keys hold distinct tokens
        assert_eq!(
            store
                .get_secret(VAULT_GOOGLE_DRIVE_ACCESS_TOKEN)
                .unwrap()
                .unwrap()
                .expose(),
            "ya29.drive_only"
        );
        assert_eq!(
            store
                .get_secret(VAULT_GOOGLE_YOUTUBE_ACCESS_TOKEN)
                .unwrap()
                .unwrap()
                .expose(),
            "ya29.yt_brand"
        );

        // Verify Drive used Drive token and YouTube used Brand Account token
        let seen = seen_auth_headers.lock().unwrap();
        assert!(seen
            .iter()
            .any(|(req, a)| req.starts_with("POST /upload/drive") && a == "Bearer ya29.drive_only"));
        assert!(seen
            .iter()
            .any(|(req, a)| req.starts_with("POST /upload/youtube") && a == "Bearer ya29.yt_brand"));

        // History recorded all 3 uploads
        let hist = load_share_history(&dir);
        assert_eq!(hist.len(), 3);
        assert_eq!(hist[0].url, "https://youtu.be/yt_abc123");

        let _ = handle.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_vault_tokens_transparently_fallback_by_scope() {
        let store = InMemorySecretStore::new();
        let mut scopes = BTreeSet::new();
        scopes.insert(GOOGLE_DRIVE_SCOPE.to_string());
        save_google_tokens(
            &store,
            &GoogleOAuthTokens {
                access_token: "legacy-drive-tok".into(),
                refresh_token: Some("legacy-ref".into()),
                expires_at_epoch_sec: 9_999_999_999,
                scopes,
            },
        )
        .unwrap();
        assert!(is_provider_connected(&store, ShareProvider::GoogleDrive));
        assert!(!is_provider_connected(&store, ShareProvider::YouTubeUnlisted));
        assert_eq!(
            load_provider_tokens(&store, ShareProvider::GoogleDrive)
                .unwrap()
                .unwrap()
                .access_token,
            "legacy-drive-tok"
        );
        assert!(load_provider_tokens(&store, ShareProvider::YouTubeUnlisted)
            .unwrap()
            .is_none());
    }

    #[test]
    fn parse_last_http_headers_skips_100_continue_and_extracts_final_status_and_location() {
        let continue_then_ok = concat!(
            "HTTP/1.1 100 Continue\r\n",
            "\r\n",
            "HTTP/1.1 200 OK\r\n",
            "Content-Type: application/json\r\n",
            "Location: https://www.googleapis.com/upload/session/final\r\n",
            "\r\n"
        );
        let (status, loc) = parse_last_http_headers(continue_then_ok);
        assert_eq!(status, 200);
        assert_eq!(
            loc.as_deref(),
            Some("https://www.googleapis.com/upload/session/final")
        );

        let continue_then_308 = concat!(
            "HTTP/1.1 100 Continue\r\n",
            "Location: https://stale.example/should-ignore\r\n",
            "\r\n",
            "HTTP/1.1 308 Resume Incomplete\r\n",
            "Range: bytes=0-4194303\r\n",
            "\r\n"
        );
        let (status_308, loc_308) = parse_last_http_headers(continue_then_308);
        assert_eq!(status_308, 308);
        assert!(
            loc_308.is_none(),
            "Location from earlier header block must never bleed into last block"
        );
    }

    #[test]
    fn remote_revocation_401_attempts_refresh_and_purges_stale_provider_tokens_on_failure() {
        // Case 1: Refresh fails -> purges ONLY the failed provider's vault entry, leaving the other intact.
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");

        let srv = std::thread::spawn(move || {
            for _ in 0..2 {
                let Ok((mut stream, _)) = server.accept() else {
                    break;
                };
                let (head, _body) = read_http_request(&mut stream);
                let first = head.lines().next().unwrap_or("");
                let resp = if first.starts_with("POST /upload/drive") {
                    let b = r#"{"error":{"code":401,"message":"Invalid Credentials"}}"#;
                    format!(
                        "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                        b.len()
                    )
                } else if first.starts_with("POST /token") {
                    let b = r#"{"error":"invalid_grant","error_description":"Token has been revoked"}"#;
                    format!(
                        "HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                        b.len()
                    )
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let dir = std::env::temp_dir().join(format!(
            "openscreen-401-test-{}",
            openscreen_core::store::next_unique_id("r")
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(GOOGLE_OAUTH_CLIENT_FILE),
            r#"{"installed":{"client_id":"cid","client_secret":"csec"}}"#,
        )
        .unwrap();
        let video_path = dir.join("clip.mp4");
        fs::write(&video_path, vec![0x11u8; 1024]).unwrap();

        let store = InMemorySecretStore::new();
        save_provider_tokens(
            &store,
            ShareProvider::GoogleDrive,
            &GoogleOAuthTokens {
                access_token: "revoked-drive-acc".into(),
                refresh_token: Some("revoked-drive-ref".into()),
                expires_at_epoch_sec: 9_999_999_999,
                scopes: BTreeSet::from([GOOGLE_DRIVE_SCOPE.to_string()]),
            },
        )
        .unwrap();
        save_provider_tokens(
            &store,
            ShareProvider::YouTubeUnlisted,
            &GoogleOAuthTokens {
                access_token: "healthy-yt-acc".into(),
                refresh_token: Some("healthy-yt-ref".into()),
                expires_at_epoch_sec: 9_999_999_999,
                scopes: BTreeSet::from([YOUTUBE_UPLOAD_SCOPE.to_string()]),
            },
        )
        .unwrap();

        let endpoints = ShareEndpoints::from_loopback_base_url(&base).unwrap();
        let req = ShareRequest::for_file(ShareProvider::GoogleDrive, video_path, "Clip", "");
        let err = publish_export(
            &dir,
            &store,
            &req,
            &endpoints,
            |_| panic!("should not open browser during 401 recovery"),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("401"), "err={msg}");
        assert!(msg.to_ascii_lowercase().contains("reconnect"), "err={msg}");
        assert!(
            !is_provider_connected(&store, ShareProvider::GoogleDrive),
            "stale Drive token must be purged after 401 recovery failure"
        );
        assert!(
            is_provider_connected(&store, ShareProvider::YouTubeUnlisted),
            "isolated YouTube token must stay untouched when Drive 401s"
        );

        let _ = srv.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_revocation_401_succeeds_when_silent_refresh_recovers() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let base_srv = base.clone();

        let srv = std::thread::spawn(move || {
            for _ in 0..4 {
                let Ok((mut stream, _)) = server.accept() else {
                    break;
                };
                let (head, _body) = read_http_request(&mut stream);
                let first = head.lines().next().unwrap_or("");
                let is_fresh = head.contains("Bearer fresh-yt-acc");
                let resp = if first.starts_with("POST /upload/youtube") && !is_fresh {
                    "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else if first.starts_with("POST /token") {
                    let b = r#"{"access_token":"fresh-yt-acc","expires_in":3600,"scope":"https://www.googleapis.com/auth/youtube.upload"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                        b.len()
                    )
                } else if first.starts_with("POST /upload/youtube") && is_fresh {
                    format!(
                        "HTTP/1.1 200 OK\r\nLocation: {base_srv}/put/yt-recovered\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else if first.starts_with("PUT /put/yt-recovered") {
                    let b = r#"{"id":"yt_rec_42"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                        b.len()
                    )
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let dir = std::env::temp_dir().join(format!(
            "openscreen-401-ok-test-{}",
            openscreen_core::store::next_unique_id("r")
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(GOOGLE_OAUTH_CLIENT_FILE),
            r#"{"installed":{"client_id":"cid","client_secret":"csec"}}"#,
        )
        .unwrap();
        let video_path = dir.join("clip.mp4");
        fs::write(&video_path, vec![0x22u8; 1024]).unwrap();

        let store = InMemorySecretStore::new();
        save_provider_tokens(
            &store,
            ShareProvider::YouTubeUnlisted,
            &GoogleOAuthTokens {
                access_token: "stale-yt-acc".into(),
                refresh_token: Some("valid-yt-ref".into()),
                expires_at_epoch_sec: 9_999_999_999,
                scopes: BTreeSet::from([YOUTUBE_UPLOAD_SCOPE.to_string()]),
            },
        )
        .unwrap();

        let endpoints = ShareEndpoints::from_loopback_base_url(&base).unwrap();
        let req = ShareRequest::for_file(ShareProvider::YouTubeUnlisted, video_path, "Clip", "");
        let outcome = publish_export(
            &dir,
            &store,
            &req,
            &endpoints,
            |_| panic!("should recover via silent refresh without opening browser"),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(outcome.url, "https://youtu.be/yt_rec_42");
        assert_eq!(
            load_provider_tokens(&store, ShareProvider::YouTubeUnlisted)
                .unwrap()
                .unwrap()
                .access_token,
            "fresh-yt-acc"
        );

        let _ = srv.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn youtube_feature_flag_respects_runtime_env_and_defaults_false() {
        let _guard = SHARE_ENV_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = std::env::var_os("OPENSCREEN_ENABLE_YOUTUBE_SHARE");

        std::env::remove_var("OPENSCREEN_ENABLE_YOUTUBE_SHARE");
        assert_eq!(
            is_youtube_share_enabled(),
            option_env!("OPENSCREEN_ENABLE_YOUTUBE_SHARE") == Some("1")
        );

        std::env::set_var("OPENSCREEN_ENABLE_YOUTUBE_SHARE", "1");
        assert!(is_youtube_share_enabled());
        std::env::set_var("OPENSCREEN_ENABLE_YOUTUBE_SHARE", "true");
        assert!(is_youtube_share_enabled());
        std::env::set_var("OPENSCREEN_ENABLE_YOUTUBE_SHARE", "0");
        assert!(!is_youtube_share_enabled());
        std::env::set_var("OPENSCREEN_ENABLE_YOUTUBE_SHARE", "false");
        assert!(!is_youtube_share_enabled());

        match prev {
            Some(v) => std::env::set_var("OPENSCREEN_ENABLE_YOUTUBE_SHARE", v),
            None => std::env::remove_var("OPENSCREEN_ENABLE_YOUTUBE_SHARE"),
        }
    }

    #[test]
    fn share_endpoints_from_env_accepts_loopback_http_and_rejects_remote_or_https() {
        let _guard = SHARE_ENV_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = std::env::var_os("OPENSCREEN_SHARE_LOOPBACK_BASE_URL");

        std::env::set_var("OPENSCREEN_SHARE_LOOPBACK_BASE_URL", "http://127.0.0.1:9999");
        let ep = ShareEndpoints::from_env();
        assert_eq!(ep.google_auth_url, "http://127.0.0.1:9999/oauth2/auth");
        assert_eq!(ep.google_token_url, "http://127.0.0.1:9999/token");
        assert_eq!(ep.google_revoke_url, "http://127.0.0.1:9999/revoke");
        assert_eq!(ep.drive_upload_url, "http://127.0.0.1:9999/upload/drive");
        assert_eq!(ep.drive_files_base_url, "http://127.0.0.1:9999/drive/files");
        assert_eq!(ep.youtube_upload_url, "http://127.0.0.1:9999/upload/youtube");

        std::env::set_var("OPENSCREEN_SHARE_LOOPBACK_BASE_URL", "http://localhost:8765/");
        let ep_local = ShareEndpoints::from_env();
        assert_eq!(ep_local.google_token_url, "http://localhost:8765/token");

        for unsafe_url in [
            "https://evil.example",
            "https://127.0.0.1:9999",
            "http://10.0.0.1:9999",
            "http://127.0.0.1.evil.example:9999",
            "http://evil@127.0.0.1:9999",
        ] {
            std::env::set_var("OPENSCREEN_SHARE_LOOPBACK_BASE_URL", unsafe_url);
            assert_eq!(
                ShareEndpoints::from_env(),
                ShareEndpoints::default(),
                "must ignore unsafe override: {unsafe_url}"
            );
        }

        match prev {
            Some(v) => std::env::set_var("OPENSCREEN_SHARE_LOOPBACK_BASE_URL", v),
            None => std::env::remove_var("OPENSCREEN_SHARE_LOOPBACK_BASE_URL"),
        }
    }

    #[test]
    fn http_header_validation_rejects_crlf_injection() {
        assert!(validate_http_headers(&[("Authorization", "Bearer ok-token")]).is_ok());
        assert!(validate_http_headers(&[("Authorization", "Bearer bad\r\nX-Injected: 1")]).is_err());
        assert!(validate_http_headers(&[("X-Test", "val\nnewline")]).is_err());
        assert!(validate_http_headers(&[("Bad\rName", "val")]).is_err());
        let parsed = parse_http_url("http://127.0.0.1:9").unwrap();
        assert!(http_exchange_plain(
            "POST",
            &parsed,
            &[("X-Custom", "abc\r\nEvil: yes")],
            None,
            Duration::from_secs(1)
        )
        .is_err());
    }

    #[test]
    fn export_render_fingerprint_invalidates_stale_render_on_setting_change() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen-fp-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let rendered = default_quick_export_path(&dir, "Demo Clip", "mp4");
        fs::write(&rendered, b"mp4-bytes").unwrap();

        let base = ExportRenderFingerprint {
            doc_fingerprint: 42,
            format: "mp4".into(),
            quality: "1080p".into(),
            fps: 60,
            gif_size_id: "medium".into(),
            gif_loop: true,
            aspect_ratio: "16:9".into(),
            mute_recording: false,
            include_credit: false,
        };
        assert!(can_reuse_export(&base, Some(&base), Some(&rendered)));

        let mut with_credit = base.clone();
        with_credit.include_credit = true;
        assert!(!can_reuse_export(&with_credit, Some(&base), Some(&rendered)));

        let mut edited_doc = base.clone();
        edited_doc.doc_fingerprint = 43;
        assert!(!can_reuse_export(&edited_doc, Some(&base), Some(&rendered)));

        fs::remove_file(&rendered).unwrap();
        assert!(!can_reuse_export(&base, Some(&base), Some(&rendered)));

        assert!(ExportDestination::GoogleDrive.requires_mp4());
        assert!(ExportDestination::YouTubeUnlisted.requires_mp4());
        assert!(!ExportDestination::LocalFile.requires_mp4());
        assert!(!ExportDestination::CopyClipboard.requires_mp4());
        assert!(ExportDestination::LocalFile.uses_save_dialog());
        assert!(!ExportDestination::YouTubeUnlisted.uses_save_dialog());
        assert_eq!(
            ExportDestination::YouTubeUnlisted.primary_cta_label(false, false, false),
            "Export & Upload to YouTube"
        );
        assert_eq!(
            ExportDestination::YouTubeUnlisted.primary_cta_label(false, true, false),
            "Upload to YouTube"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disconnect_and_revoke_posts_all_unique_tokens_across_namespaces_and_clears_vault() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let received = Arc::new(Mutex::new(Vec::<String>::new()));
        let rec_clone = Arc::clone(&received);
        let srv = std::thread::spawn(move || {
            for _ in 0..3 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let (_head, body) = read_http_request(&mut stream);
                    rec_clone.lock().unwrap().push(body);
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
            }
        });

        let store = InMemorySecretStore::new();
        save_provider_tokens(
            &store,
            ShareProvider::GoogleDrive,
            &GoogleOAuthTokens {
                access_token: "acc-drive".into(),
                refresh_token: Some("ref-drive".into()),
                expires_at_epoch_sec: 9_999_999_999,
                scopes: BTreeSet::from([GOOGLE_DRIVE_SCOPE.to_string()]),
            },
        )
        .unwrap();
        save_provider_tokens(
            &store,
            ShareProvider::YouTubeUnlisted,
            &GoogleOAuthTokens {
                access_token: "acc-yt".into(),
                refresh_token: Some("ref-yt".into()),
                expires_at_epoch_sec: 9_999_999_999,
                scopes: BTreeSet::from([YOUTUBE_UPLOAD_SCOPE.to_string()]),
            },
        )
        .unwrap();
        save_google_tokens(
            &store,
            &GoogleOAuthTokens {
                access_token: "acc-legacy".into(),
                refresh_token: None,
                expires_at_epoch_sec: 9_999_999_999,
                scopes: BTreeSet::from([GOOGLE_DRIVE_SCOPE.to_string()]),
            },
        )
        .unwrap();

        let endpoints = ShareEndpoints {
            google_revoke_url: format!("http://{addr}/revoke"),
            ..ShareEndpoints::default()
        };
        disconnect_and_revoke_google_account(&store, &endpoints).unwrap();
        let _ = srv.join();

        assert!(!is_provider_connected(&store, ShareProvider::GoogleDrive));
        assert!(!is_provider_connected(&store, ShareProvider::YouTubeUnlisted));
        assert!(store.list_accounts().unwrap().is_empty());

        let bodies = received.lock().unwrap();
        assert_eq!(bodies.len(), 3);
        assert!(bodies.iter().any(|b| b == "token=ref-drive"));
        assert!(bodies.iter().any(|b| b == "token=ref-yt"));
        assert!(bodies.iter().any(|b| b == "token=acc-legacy"));
    }

    #[test]
    fn share_provider_serde_matches_id_and_accepts_legacy_youtube_alias() {
        for provider in [ShareProvider::GoogleDrive, ShareProvider::YouTubeUnlisted] {
            let val = serde_json::to_value(provider).unwrap();
            assert_eq!(val.as_str(), Some(provider.id()));
            let round_trip: ShareProvider = serde_json::from_value(val).unwrap();
            assert_eq!(round_trip, provider);
        }
        let legacy: ShareProvider = serde_json::from_str("\"you-tube-unlisted\"").unwrap();
        assert_eq!(legacy, ShareProvider::YouTubeUnlisted);
    }

    #[test]
    fn oauth_callback_request_line_handles_nonblocking_listener_and_fragmented_reads() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();

        let client = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            s.write_all(b"GET /oauth2/callback?code=frag_code").unwrap();
            s.flush().unwrap();
            std::thread::sleep(Duration::from_millis(40));
            s.write_all(b"&state=frag_state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                .unwrap();
            s.flush().unwrap();
        });

        let mut accepted = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("accept failed: {e}"),
            }
        };
        let line = read_http_request_line(&mut accepted, Duration::from_secs(2));
        client.join().unwrap();

        assert_eq!(
            parse_oauth_callback_request_line(&line),
            OAuthCallbackResult::Code {
                code: "frag_code".to_string(),
                state: "frag_state".to_string(),
            }
        );
    }

    #[test]
    fn resumable_upload_308_partial_range_resumes_from_server_acknowledged_offset() {
        let payload: Vec<u8> = (b'a'..=b'z').cycle().take(1000).collect();
        let dir = std::env::temp_dir().join(format!(
            "openscreen-308-range-test-{}",
            openscreen_core::store::next_unique_id("r")
        ));
        fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("partial.mp4");
        fs::write(&file_path, &payload).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let received_ranges = Arc::new(Mutex::new(Vec::<String>::new()));
        let assembled = Arc::new(Mutex::new(Vec::<u8>::new()));
        let rr = Arc::clone(&received_ranges);
        let asm = Arc::clone(&assembled);

        // Chunk size is 400 bytes across 1000 bytes total:
        // 1) Client sends 0-399 -> Server acknowledges only 0-149 (308 Range: bytes=0-149)
        // 2) Client MUST resume at 150-549 -> Server acknowledges 0-549 (308 Range: bytes=0-549)
        // 3) Client sends 550-949 -> Server returns 308 without Range once (zero progress), retry sends 550-949 -> Server acknowledges 0-949
        // 4) Client sends 950-999 -> Server returns 200 OK
        let srv = std::thread::spawn(move || {
            for step in 0..5 {
                let (mut stream, _) = listener.accept().unwrap();
                let (head, body) = read_http_request(&mut stream);
                let content_range = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.trim().eq_ignore_ascii_case("content-range") {
                            Some(v.trim().to_string())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default();
                rr.lock().unwrap().push(content_range);
                let raw_body = body.into_bytes();
                let resp = match step {
                    0 => {
                        asm.lock().unwrap().extend_from_slice(&raw_body[..150]);
                        "HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-149\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    }
                    1 => {
                        asm.lock().unwrap().extend_from_slice(&raw_body);
                        "HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-549\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    }
                    2 => {
                        "HTTP/1.1 308 Resume Incomplete\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    }
                    3 => {
                        asm.lock().unwrap().extend_from_slice(&raw_body);
                        "HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-949\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    }
                    _ => {
                        asm.lock().unwrap().extend_from_slice(&raw_body);
                        let b = r#"{"id":"drv_partial_ok"}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                            b.len()
                        )
                    }
                };
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let mut progress_offsets = Vec::new();
        let resp = upload_file_resumable_chunks_with_chunk_size(
            &format!("http://{addr}/put/session"),
            &file_path,
            "video/mp4",
            payload.len() as u64,
            400,
            &AtomicBool::new(false),
            &mut |p| {
                if let ShareProgress::Uploading { uploaded_bytes, .. } = p {
                    progress_offsets.push(uploaded_bytes);
                }
            },
        )
        .unwrap();
        srv.join().unwrap();

        assert_eq!(resp.status, 200);
        assert_eq!(
            *received_ranges.lock().unwrap(),
            vec![
                "bytes 0-399/1000",
                "bytes 150-549/1000",
                "bytes 550-949/1000",
                "bytes 550-949/1000",
                "bytes 950-999/1000",
            ]
        );
        assert_eq!(progress_offsets, vec![0, 150, 550, 550, 950, 1000]);
        assert_eq!(*assembled.lock().unwrap(), payload);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn drive_upload_cancellation_during_final_chunk_skips_public_permissions() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let base_srv = base.clone();

        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_srv = Arc::clone(&cancel);
        let saw_permissions = Arc::new(AtomicBool::new(false));
        let saw_perm_srv = Arc::clone(&saw_permissions);

        let srv = std::thread::spawn(move || {
            let _ = listener.set_nonblocking(false);
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let (head, _) = read_http_request(&mut stream);
                let first = head.lines().next().unwrap_or("");
                let resp = if first.starts_with("POST /upload/drive") {
                    format!(
                        "HTTP/1.1 200 OK\r\nLocation: {base_srv}/put/cancel-test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else if first.starts_with("PUT /put/cancel-test") {
                    // Simulate user clicking Cancel while final chunk is in flight.
                    cancel_srv.store(true, Ordering::Release);
                    let b = r#"{"id":"drv_cancelled"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                        b.len()
                    )
                } else if first.contains("/permissions") {
                    saw_perm_srv.store(true, Ordering::Release);
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_string()
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let dir = std::env::temp_dir().join(format!(
            "openscreen-cancel-perm-test-{}",
            openscreen_core::store::next_unique_id("c")
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(GOOGLE_OAUTH_CLIENT_FILE),
            r#"{"installed":{"client_id":"cid","client_secret":"csec"}}"#,
        )
        .unwrap();
        let video_path = dir.join("clip.mp4");
        fs::write(&video_path, vec![0x33u8; 512]).unwrap();

        let store = InMemorySecretStore::new();
        save_provider_tokens(
            &store,
            ShareProvider::GoogleDrive,
            &GoogleOAuthTokens {
                access_token: "drive-acc".into(),
                refresh_token: Some("drive-ref".into()),
                expires_at_epoch_sec: 9_999_999_999,
                scopes: BTreeSet::from([GOOGLE_DRIVE_SCOPE.to_string()]),
            },
        )
        .unwrap();

        let endpoints = ShareEndpoints::from_loopback_base_url(&base).unwrap();
        let req = ShareRequest::for_file(ShareProvider::GoogleDrive, video_path, "Clip", "");
        let err = publish_export(
            &dir,
            &store,
            &req,
            &endpoints,
            |_| panic!("should not launch browser"),
            &cancel,
            |_| {},
        )
        .unwrap_err();
        srv.join().unwrap();
        assert!(format!("{err:#}").contains("Upload cancelled"), "err={err:#}");
        assert!(
            !saw_permissions.load(Ordering::Acquire),
            "POST /permissions must NEVER run when cancellation arrives during final chunk"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refresh_transient_5xx_preserves_provider_credentials() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");

        let srv = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = server.accept().unwrap();
                let (head, _) = read_http_request(&mut stream);
                let first = head.lines().next().unwrap_or("");
                let resp = if first.starts_with("POST /upload/drive") {
                    "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else if first.starts_with("POST /token") {
                    "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let dir = std::env::temp_dir().join(format!(
            "openscreen-5xx-preserve-test-{}",
            openscreen_core::store::next_unique_id("r")
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(GOOGLE_OAUTH_CLIENT_FILE),
            r#"{"installed":{"client_id":"cid","client_secret":"csec"}}"#,
        )
        .unwrap();
        let video_path = dir.join("clip.mp4");
        fs::write(&video_path, vec![0x44u8; 256]).unwrap();

        let store = InMemorySecretStore::new();
        save_provider_tokens(
            &store,
            ShareProvider::GoogleDrive,
            &GoogleOAuthTokens {
                access_token: "acc-transient".into(),
                refresh_token: Some("valid-ref-keep-me".into()),
                expires_at_epoch_sec: 9_999_999_999,
                scopes: BTreeSet::from([GOOGLE_DRIVE_SCOPE.to_string()]),
            },
        )
        .unwrap();

        let endpoints = ShareEndpoints::from_loopback_base_url(&base).unwrap();
        let req = ShareRequest::for_file(ShareProvider::GoogleDrive, video_path, "Clip", "");
        let err = publish_export(
            &dir,
            &store,
            &req,
            &endpoints,
            |_| panic!("should not open browser"),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap_err();
        srv.join().unwrap();
        assert!(format!("{err:#}").contains("503"), "err={err:#}");
        assert!(
            is_provider_connected(&store, ShareProvider::GoogleDrive),
            "transient 5xx from token endpoint must NOT delete valid refresh tokens"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resumable_upload_recovers_after_503_via_status_query() {
        let payload: Vec<u8> = (b'A'..=b'Z').cycle().take(800).collect();
        let dir = std::env::temp_dir().join(format!(
            "openscreen-503-recover-test-{}",
            openscreen_core::store::next_unique_id("r")
        ));
        fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("recover.mp4");
        fs::write(&file_path, &payload).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen_ranges = Arc::new(Mutex::new(Vec::<String>::new()));
        let sr = Arc::clone(&seen_ranges);

        // 1) Chunk 0-399 -> 308 Range: bytes=0-399
        // 2) Chunk 400-799 -> 503 Service Unavailable (interrupted after server received up to 599)
        // 3) Recovery probe `Content-Range: bytes */800` -> 308 Range: bytes=0-599
        // 4) Resumed chunk 600-799 -> 200 OK
        let srv = std::thread::spawn(move || {
            for step in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let (head, _) = read_http_request(&mut stream);
                let cr = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.trim().eq_ignore_ascii_case("content-range") {
                            Some(v.trim().to_string())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default();
                sr.lock().unwrap().push(cr);
                let resp = match step {
                    0 => "HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-399\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                    1 => "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                    2 => "HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-599\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                    _ => {
                        let b = r#"{"id":"drv_503_recovered"}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                            b.len()
                        )
                    }
                };
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let resp = upload_file_resumable_chunks_with_chunk_size(
            &format!("http://{addr}/put/recover"),
            &file_path,
            "video/mp4",
            payload.len() as u64,
            400,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
        srv.join().unwrap();

        assert_eq!(resp.status, 200);
        assert_eq!(
            *seen_ranges.lock().unwrap(),
            vec![
                "bytes 0-399/800",
                "bytes 400-799/800",
                "bytes */800",
                "bytes 600-799/800",
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn drive_permissions_401_refreshes_token_and_retries_without_reupload() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let base_srv = base.clone();

        let upload_put_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let put_cnt = Arc::clone(&upload_put_count);

        // 1) POST /upload/drive (old token) -> 200 Location
        // 2) PUT /put/perm401 -> 200 {"id":"drv_perm_retry"}
        // 3) POST /drive/files/drv_perm_retry/permissions (old token) -> 401
        // 4) POST /token (refresh) -> 200 fresh token
        // 5) POST /drive/files/drv_perm_retry/permissions (fresh token) -> 200 OK
        let srv = std::thread::spawn(move || {
            for _ in 0..5 {
                let (mut stream, _) = listener.accept().unwrap();
                let (head, _) = read_http_request(&mut stream);
                let first = head.lines().next().unwrap_or("");
                let has_fresh = head.contains("Bearer fresh-perm-acc");
                let resp = if first.starts_with("POST /upload/drive") {
                    format!(
                        "HTTP/1.1 200 OK\r\nLocation: {base_srv}/put/perm401\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else if first.starts_with("PUT /put/perm401") {
                    put_cnt.fetch_add(1, Ordering::SeqCst);
                    let b = r#"{"id":"drv_perm_retry","webViewLink":"https://drive.google.com/file/d/drv_perm_retry/view"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                        b.len()
                    )
                } else if first.starts_with("POST /drive/files/drv_perm_retry/permissions")
                    && !has_fresh
                {
                    "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else if first.starts_with("POST /token") {
                    let b = r#"{"access_token":"fresh-perm-acc","expires_in":3600,"scope":"https://www.googleapis.com/auth/drive.file"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                        b.len()
                    )
                } else if first.starts_with("POST /drive/files/drv_perm_retry/permissions")
                    && has_fresh
                {
                    let b = r#"{"id":"anyoneWithLink"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                        b.len()
                    )
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let dir = std::env::temp_dir().join(format!(
            "openscreen-perm401-test-{}",
            openscreen_core::store::next_unique_id("p")
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(GOOGLE_OAUTH_CLIENT_FILE),
            r#"{"installed":{"client_id":"cid","client_secret":"csec"}}"#,
        )
        .unwrap();
        let video_path = dir.join("clip.mp4");
        fs::write(&video_path, vec![0x55u8; 512]).unwrap();

        let store = InMemorySecretStore::new();
        save_provider_tokens(
            &store,
            ShareProvider::GoogleDrive,
            &GoogleOAuthTokens {
                access_token: "expiring-drive-acc".into(),
                refresh_token: Some("valid-drive-ref".into()),
                expires_at_epoch_sec: 9_999_999_999,
                scopes: BTreeSet::from([GOOGLE_DRIVE_SCOPE.to_string()]),
            },
        )
        .unwrap();

        let endpoints = ShareEndpoints::from_loopback_base_url(&base).unwrap();
        let req = ShareRequest::for_file(ShareProvider::GoogleDrive, video_path, "Clip", "");
        let outcome = publish_export(
            &dir,
            &store,
            &req,
            &endpoints,
            |_| panic!("should recover via refresh without opening browser"),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        srv.join().unwrap();

        assert_eq!(
            outcome.url,
            "https://drive.google.com/file/d/drv_perm_retry/view"
        );
        assert_eq!(
            upload_put_count.load(Ordering::SeqCst),
            1,
            "must retry POST /permissions without re-uploading file"
        );
        assert_eq!(
            load_provider_tokens(&store, ShareProvider::GoogleDrive)
                .unwrap()
                .unwrap()
                .access_token,
            "fresh-perm-acc"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn drive_permissions_failure_retry_reuses_uploaded_file_id_without_reuploading() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let base_srv = base.clone();

        let put_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let put_cnt = Arc::clone(&put_count);
        let perm_attempt = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let perm_att = Arc::clone(&perm_attempt);

        // Attempt 1: POST /upload/drive -> PUT /put/reuse -> POST /permissions (503 fails)
        // Attempt 2 (Retry): goes STRAIGHT to POST /permissions (200 OK) with ZERO second PUT!
        let srv = std::thread::spawn(move || {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let (head, _) = read_http_request(&mut stream);
                let first = head.lines().next().unwrap_or("");
                let resp = if first.starts_with("POST /upload/drive") {
                    format!(
                        "HTTP/1.1 200 OK\r\nLocation: {base_srv}/put/reuse\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else if first.starts_with("PUT /put/reuse") {
                    put_cnt.fetch_add(1, Ordering::SeqCst);
                    let b = r#"{"id":"drv_reuse_id","webViewLink":"https://drive.google.com/file/d/drv_reuse_id/view"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                        b.len()
                    )
                } else if first.starts_with("POST /drive/files/drv_reuse_id/permissions") {
                    let n = perm_att.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    } else {
                        let b = r#"{"id":"anyoneWithLink"}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                            b.len()
                        )
                    }
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let dir = std::env::temp_dir().join(format!(
            "openscreen-perm-retry-test-{}",
            openscreen_core::store::next_unique_id("r")
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(GOOGLE_OAUTH_CLIENT_FILE),
            r#"{"installed":{"client_id":"cid","client_secret":"csec"}}"#,
        )
        .unwrap();
        let video_path = dir.join("clip.mp4");
        fs::write(&video_path, vec![0x77u8; 512]).unwrap();

        let store = InMemorySecretStore::new();
        save_provider_tokens(
            &store,
            ShareProvider::GoogleDrive,
            &GoogleOAuthTokens {
                access_token: "drive-acc".into(),
                refresh_token: Some("drive-ref".into()),
                expires_at_epoch_sec: 9_999_999_999,
                scopes: BTreeSet::from([GOOGLE_DRIVE_SCOPE.to_string()]),
            },
        )
        .unwrap();

        let endpoints = ShareEndpoints::from_loopback_base_url(&base).unwrap();
        let req = ShareRequest::for_file(ShareProvider::GoogleDrive, video_path, "Clip", "");
        let err1 = publish_export(
            &dir,
            &store,
            &req,
            &endpoints,
            |_| panic!("should not launch browser"),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap_err();
        assert!(format!("{err1:#}").contains("503"), "err1={err1:#}");

        let ok2 = publish_export(
            &dir,
            &store,
            &req,
            &endpoints,
            |_| panic!("should not launch browser"),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        srv.join().unwrap();

        assert_eq!(ok2.url, "https://drive.google.com/file/d/drv_reuse_id/view");
        assert_eq!(
            put_count.load(Ordering::SeqCst),
            1,
            "Retry must finish POST /permissions on drv_reuse_id without uploading a second copy"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
