//! Native V3 cross-platform self-updater core: install-channel classification,
//! release/manifest resolution, SHA-256 verified download staging, click-only
//! platform installer handoff, and `mcp-update-check.json` notice helpers.
//!
//! Strict v2.5.0 product invariants (see `manual-e2e-checklist.md#updating-in-place`):
//! - Background check runs 60 s after launch, then every 6 h (never blocks startup).
//! - Platform-owned installs (Store, Flatpak, Snap, Nix) hide every update affordance.
//! - Recording suppresses update buttons & checks until the take ends.
//! - Quitting the app NEVER installs an update; only an explicit user click installs.
//! - Every downloaded payload is verified against its manifest SHA-256 (and size)
//!   before staging and re-verified right before launching the installer.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::settings_store::{compare_semver, APP_VERSION};

/// First background check after app startup (60 s), overridable via
/// `OPENSCREEN_UPDATE_FIRST_CHECK_MS` for loopback E2E testing.
pub const BACKGROUND_UPDATE_FIRST_CHECK_MS: u64 = 60 * 1000;
/// Repeating interval between background update checks (6 h).
pub const BACKGROUND_UPDATE_INTERVAL_MS: u64 = 6 * 60 * 60 * 1000;
/// Default GitHub Releases API endpoint when `OPENSCREEN_UPDATE_URL` is unset (stable builds).
pub const DEFAULT_GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/getopenscreen/openscreen/releases/latest";
/// GitHub Releases list API endpoint used by pre-release (`-rc.*`) builds so they discover
/// subsequent RCs (including low-SemVer `0.0.0-native.*` tags carrying `latest-v3.json`) as well as
/// the final stable release.
pub const DEFAULT_GITHUB_RELEASES_LIST_API: &str =
    "https://api.github.com/repos/getopenscreen/openscreen/releases?per_page=20";

/// Returns `true` when `version` is a SemVer pre-release (e.g. `3.0.0-rc.1`).
pub fn is_prerelease_version(version: &str) -> bool {
    version.trim().trim_start_matches(['v', 'V']).contains('-')
}
/// Default human-facing release download page fallback.
pub const DEFAULT_RELEASE_PAGE_URL: &str =
    "https://github.com/getopenscreen/openscreen/releases/latest";
/// Unified V3 update manifest filename published alongside every V3 release.
pub const V3_MANIFEST_FILENAME: &str = "latest-v3.json";
/// Windows NSIS registry key matching v2.5.0 (`UUID v5` of `com.etiennelescot.openscreen`).
pub const NSIS_INSTALL_KEY: &str = "Software\\5b412b41-8d8b-5faf-b557-de4fe681e5fc";
/// Cache filename shared with `openscreen-mcp` (`electron/mcp/update-notice.ts` parity).
pub const MCP_UPDATE_CACHE_FILE: &str = "mcp-update-check.json";

/// Where the running OpenScreen binary came from and who owns its updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InstallChannel {
    /// Windows NSIS installer (`Openscreen.Setup.<ver>-<arch>.exe`).
    Nsis,
    /// Windows portable `.zip` unpack (updates via release page).
    WindowsPortable,
    /// macOS `.app` bundle (self-updates via verified `.zip` swap in `/Applications`).
    MacApp,
    /// Linux `.AppImage` (self-updates via atomic `$APPIMAGE` replacement).
    AppImage,
    /// Linux `.deb` package (updates via package/release page).
    Deb,
    /// Linux `.rpm` package.
    Rpm,
    /// Linux `.pacman` package.
    Pacman,
    /// Linux `.tar.gz` portable bundle.
    LinuxTar,
    /// Microsoft Store MSIX package (Store owns updates).
    Store,
    /// Flathub / Flatpak sandbox (Flatpak owns updates).
    Flatpak,
    /// Snap package (Snap owns updates).
    Snap,
    /// Nix store package (Nix owns updates).
    Nix,
    /// Local development / cargo build.
    Dev,
    /// Unclassified packaged build.
    Unknown,
}

impl InstallChannel {
    /// Human-readable label shown in About and diagnostics.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Nsis => "nsis",
            Self::WindowsPortable => "portable",
            Self::MacApp => "dmg",
            Self::AppImage => "appimage",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Pacman => "pacman",
            Self::LinuxTar => "tarball",
            Self::Store => "store",
            Self::Flatpak => "flatpak",
            Self::Snap => "snap",
            Self::Nix => "nix",
            Self::Dev => "dev",
            Self::Unknown => "unknown",
        }
    }

    /// True when OpenScreen can safely download and replace itself in place.
    pub const fn owns_its_updates(self) -> bool {
        matches!(self, Self::Nsis | Self::MacApp | Self::AppImage)
    }

    /// True when a store or system package manager owns updates and OpenScreen
    /// MUST hide every update affordance (menu, tray, HUD, MCP notice).
    pub const fn platform_owns_updates(self) -> bool {
        matches!(self, Self::Store | Self::Flatpak | Self::Snap | Self::Nix)
    }

    /// Single SSOT rule for whether any update UI / check may be shown right now.
    pub const fn offers_update_check(self, recording: bool) -> bool {
        !self.platform_owns_updates() && !recording
    }
}

/// Pure inputs for [`classify_install`] so the entire platform matrix is unit-testable
/// from any OS.
#[derive(Debug, Clone, Default)]
pub struct InstallProbe {
    pub platform: String,
    pub is_packaged: bool,
    pub exec_path: String,
    pub windows_store: bool,
    pub has_nsis_install: bool,
    pub flatpak_id: Option<String>,
    pub has_flatpak_info: bool,
    pub snap: Option<String>,
    pub snap_revision: Option<String>,
    pub appimage: Option<String>,
    pub package_type: Option<String>,
    pub channel_override: Option<String>,
}

/// Pure install-channel decision table (exact parity with `electron/install-channel.ts`).
pub fn classify_install(probe: &InstallProbe) -> InstallChannel {
    if let Some(ref forced) = probe.channel_override {
        match forced.trim().to_ascii_lowercase().as_str() {
            "nsis" => return InstallChannel::Nsis,
            "portable" | "windows-portable" => return InstallChannel::WindowsPortable,
            "dmg" | "mac" | "mac-app" => return InstallChannel::MacApp,
            "appimage" => return InstallChannel::AppImage,
            "deb" => return InstallChannel::Deb,
            "rpm" => return InstallChannel::Rpm,
            "pacman" => return InstallChannel::Pacman,
            "tar" | "tarball" | "linux-tar" => return InstallChannel::LinuxTar,
            "store" | "msix" => return InstallChannel::Store,
            "flatpak" => return InstallChannel::Flatpak,
            "snap" => return InstallChannel::Snap,
            "nix" => return InstallChannel::Nix,
            "dev" => return InstallChannel::Dev,
            _ => {}
        }
    }

    if !probe.is_packaged {
        return InstallChannel::Dev;
    }

    // Platform-owned channels ALWAYS take precedence over self-owned markers.
    if probe.windows_store {
        return InstallChannel::Store;
    }
    if probe
        .flatpak_id
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        || probe.has_flatpak_info
    {
        return InstallChannel::Flatpak;
    }
    if probe.snap.as_deref().is_some_and(|s| !s.trim().is_empty())
        && probe
            .snap_revision
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
    {
        return InstallChannel::Snap;
    }
    if probe.exec_path.starts_with("/nix/store/") {
        return InstallChannel::Nix;
    }

    // Self-owned / release-tracked channels.
    if probe
        .appimage
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        return InstallChannel::AppImage;
    }
    match probe
        .package_type
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
    {
        "deb" => return InstallChannel::Deb,
        "rpm" => return InstallChannel::Rpm,
        "pacman" => return InstallChannel::Pacman,
        "tar" | "tarball" => return InstallChannel::LinuxTar,
        _ => {}
    }

    match probe.platform.as_str() {
        "windows" => {
            if probe.has_nsis_install {
                InstallChannel::Nsis
            } else {
                InstallChannel::WindowsPortable
            }
        }
        "macos" => InstallChannel::MacApp,
        "linux" => InstallChannel::LinuxTar,
        _ => InstallChannel::Unknown,
    }
}

/// Transient reasons an install must not start right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallReadiness {
    pub recording: bool,
    pub editor_has_unsaved_changes: bool,
    pub in_applications_folder: bool,
    pub is_windows: bool,
    pub is_macos: bool,
}

/// Pure veto table matching `electron/auto-updater.ts::blockedFromInstalling`.
pub fn blocked_from_installing(state: InstallReadiness) -> Option<&'static str> {
    if state.recording {
        return Some("recording");
    }
    if state.is_windows && state.editor_has_unsaved_changes {
        return Some("unsaved-changes");
    }
    if state.is_macos && !state.in_applications_folder {
        return Some("not-in-applications");
    }
    None
}

/// Determine whether the current binary looks packaged vs a local `target/{debug,release}` dev run.
pub fn is_packaged_executable(exe: &Path) -> bool {
    if std::env::var("OPENSCREEN_FORCE_PACKAGED").as_deref() == Ok("1") {
        return true;
    }
    let s = exe.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    !(s.contains("/target/debug/") || s.contains("/target/release/") || s.contains("/.build/"))
}

/// Probe the real runtime environment to classify the current installation.
pub fn probe_install_channel() -> InstallChannel {
    let exe = std::env::current_exe().unwrap_or_default();
    let exe_str = exe.to_string_lossy().to_string();
    let is_packaged = is_packaged_executable(&exe);
    let windows_store = cfg!(windows)
        && exe_str
            .to_ascii_lowercase()
            .contains("\\windowsapps\\etiennelescot.openscreen");
    let has_nsis_install = {
        #[cfg(windows)]
        {
            is_running_from_nsis_install(&exe)
        }
        #[cfg(not(windows))]
        {
            false
        }
    };
    let package_type = read_package_type_marker(&exe);
    let probe = InstallProbe {
        platform: std::env::consts::OS.to_string(),
        is_packaged,
        exec_path: exe_str,
        windows_store,
        has_nsis_install,
        flatpak_id: std::env::var("FLATPAK_ID").ok(),
        has_flatpak_info: cfg!(target_os = "linux") && Path::new("/.flatpak-info").exists(),
        snap: std::env::var("SNAP").ok(),
        snap_revision: std::env::var("SNAP_REVISION").ok(),
        appimage: std::env::var("APPIMAGE").ok(),
        package_type,
        channel_override: std::env::var("OPENSCREEN_INSTALL_CHANNEL").ok(),
    };
    classify_install(&probe)
}

fn read_package_type_marker(exe: &Path) -> Option<String> {
    let dir = exe.parent()?;
    for candidate in [
        dir.join("package-type"),
        dir.join("../share/openscreen/package-type"),
        dir.join("../Resources/package-type"),
    ] {
        if let Ok(raw) = fs::read_to_string(&candidate) {
            let trimmed = raw.trim().to_string();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

/// First-check delay in ms, honoring `OPENSCREEN_UPDATE_FIRST_CHECK_MS` for loopback QA.
pub fn configured_first_check_delay_ms() -> u64 {
    std::env::var("OPENSCREEN_UPDATE_FIRST_CHECK_MS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(BACKGROUND_UPDATE_FIRST_CHECK_MS)
}

/// Whether the background update scheduler should start on this launch.
pub fn should_start_background_updates(channel: InstallChannel) -> bool {
    if std::env::var("OPENSCREEN_DISABLE_BACKGROUND_UPDATES").as_deref() == Ok("1") {
        return false;
    }
    if channel.platform_owns_updates() {
        return false;
    }
    // Allow local loopback QA overrides to exercise background checks even from dev/portable runs.
    if std::env::var("OPENSCREEN_UPDATE_URL")
        .ok()
        .is_some_and(|s| !s.trim().is_empty())
    {
        return true;
    }
    channel != InstallChannel::Dev
}

/// Target descriptor inside `latest-v3.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTargetAsset {
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub file_name: Option<String>,
}

/// Unified V3 release manifest (`latest-v3.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateManifestV3 {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub version: String,
    #[serde(default)]
    pub tag_name: Option<String>,
    #[serde(default)]
    pub release_url: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub targets: BTreeMap<String, UpdateTargetAsset>,
}

fn default_schema_version() -> u32 {
    1
}

/// Result of resolving the remote update feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedUpdate {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    /// Downloadable & verifiable payload matching this platform/arch/channel, if present.
    pub target: Option<UpdateTargetAsset>,
}

/// State surfaced to the HUD, Editor top bar, and system tray.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateBadgeState {
    /// Update exists, but must be applied via browser release page or retry download.
    Available,
    /// Payload downloaded and SHA-256 verified on disk; clicking installs and restarts.
    Ready,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedUpdate {
    pub state: UpdateBadgeState,
    pub current_version: String,
    pub version: String,
    pub release_url: String,
    pub staged_path: Option<PathBuf>,
    pub expected_sha256: Option<String>,
    pub download_error: Option<String>,
}

/// Canonical manifest target key for a given OS, CPU arch, and install channel.
pub fn target_key_for(os: &str, arch: &str, channel: InstallChannel) -> Option<&'static str> {
    match (os, arch, channel) {
        ("windows", "x86_64", InstallChannel::Nsis) => Some("windows-x64-nsis"),
        ("windows", "aarch64", InstallChannel::Nsis) => Some("windows-arm64-nsis"),
        ("macos", "aarch64", InstallChannel::MacApp) => Some("macos-arm64-zip"),
        ("macos", "x86_64", InstallChannel::MacApp) => Some("macos-x64-zip"),
        ("linux", "x86_64", InstallChannel::AppImage) => Some("linux-x64-appimage"),
        ("linux", "aarch64", InstallChannel::AppImage) => Some("linux-arm64-appimage"),
        _ => None,
    }
}

pub fn current_target_key(channel: InstallChannel) -> Option<&'static str> {
    target_key_for(std::env::consts::OS, std::env::consts::ARCH, channel)
}

/// Parse either a `latest-v3.json` manifest or a GitHub Releases API JSON response.
/// When the payload is a GitHub Release that attaches a `latest-v3.json` asset,
/// returns `Err`? No — returns the parsed release plus an optional `manifest_asset_url`
/// for the caller to fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFeedPayload {
    pub resolved: ResolvedUpdate,
    pub manifest_asset_url: Option<String>,
}

pub fn parse_feed_payload(
    current_version: &str,
    body: &[u8],
    target_key: Option<&str>,
) -> Result<ParsedFeedPayload> {
    let val: serde_json::Value = serde_json::from_slice(body)?;
    // Case 1: Native V3 manifest (`latest-v3.json`) directly returned.
    if val.get("targets").is_some() && val.get("version").is_some() {
        let manifest: UpdateManifestV3 = serde_json::from_value(val)?;
        let cur = current_version.trim().trim_start_matches(['v', 'V']);
        let latest = manifest.version.trim().trim_start_matches(['v', 'V']);
        if latest.is_empty() {
            bail!("V3 update manifest missing version");
        }
        let release_url = manifest
            .release_url
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_RELEASE_PAGE_URL.to_string());
        let update_available = compare_semver(cur, latest) == std::cmp::Ordering::Less;
        let target = target_key.and_then(|k| manifest.targets.get(k).cloned());
        return Ok(ParsedFeedPayload {
            resolved: ResolvedUpdate {
                current_version: cur.to_string(),
                latest_version: latest.to_string(),
                update_available,
                release_url,
                target,
            },
            manifest_asset_url: None,
        });
    }

    // Case 2: GitHub Releases API JSON — either a single release object OR an array from
    // `/releases?per_page=20` (used by pre-release builds to discover RC → RC → stable).
    let entry: &serde_json::Value = if let Some(arr) = val.as_array() {
        let has_manifest = |r: &&serde_json::Value| {
            r.get("assets")
                .and_then(|a| a.as_array())
                .is_some_and(|assets| {
                    assets.iter().any(|item| {
                        item.get("name").and_then(|n| n.as_str()) == Some(V3_MANIFEST_FILENAME)
                    })
                })
        };
        let non_draft: Vec<&serde_json::Value> = arr
            .iter()
            .filter(|r| r.is_object() && r.get("draft").and_then(|d| d.as_bool()) != Some(true))
            .collect();
        non_draft
            .iter()
            .copied()
            .find(has_manifest)
            .or_else(|| non_draft.first().copied())
            .ok_or_else(|| anyhow!("Release list contains no published release"))?
    } else {
        &val
    };
    let tag = entry
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Release feed missing tag_name or version"))?;
    let release_url = entry
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_RELEASE_PAGE_URL)
        .to_string();
    let cur = current_version.trim().trim_start_matches(['v', 'V']);
    let latest = tag.trim_start_matches(['v', 'V']);
    let update_available = compare_semver(cur, latest) == std::cmp::Ordering::Less;

    let manifest_asset_url = entry
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|assets| {
            assets.iter().find_map(|item| {
                let name = item.get("name")?.as_str()?;
                if name == V3_MANIFEST_FILENAME {
                    item.get("browser_download_url")
                        .and_then(|u| u.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                } else {
                    None
                }
            })
        });

    Ok(ParsedFeedPayload {
        resolved: ResolvedUpdate {
            current_version: cur.to_string(),
            latest_version: latest.to_string(),
            update_available,
            release_url,
            target: None,
        },
        manifest_asset_url,
    })
}

/// Fetch bytes over HTTP(S) using native OS networking (WinHTTP / TCP on Windows, `curl` on Unix).
pub fn fetch_url_bytes(endpoint: &str, timeout_secs: u64) -> Result<Vec<u8>> {
    let ua = format!("OpenScreen-Native/{APP_VERSION}");
    #[cfg(windows)]
    {
        // Prefer WinHTTP for small JSON responses (follows HTTPS redirects cleanly).
        let headers = [
            ("Accept", "application/vnd.github+json, application/json"),
            ("User-Agent", ua.as_str()),
        ];
        let (status, body) = crate::settings_store::winhttp_request_bytes(
            "GET",
            endpoint,
            &headers,
            None,
            std::time::Duration::from_secs(timeout_secs),
        )?;
        if !(200..=299).contains(&status) {
            bail!("Update server returned HTTP {status}");
        }
        Ok(body)
    }
    #[cfg(not(windows))]
    {
        let output = std::process::Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                &timeout_secs.to_string(),
                "-H",
                "Accept: application/vnd.github+json, application/json",
                "-H",
                &format!("User-Agent: {ua}"),
                endpoint,
            ])
            .output()
            .with_context(|| format!("Failed to invoke curl for {endpoint}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!("Update fetch failed: {}", stderr.trim());
        }
        Ok(output.stdout)
    }
}

/// Stream a binary download directly to `dest_part` on disk (follows redirects).
fn download_url_to_file(url: &str, dest_part: &Path, timeout_secs: u64) -> Result<()> {
    let ua = format!("OpenScreen-Native/{APP_VERSION}");
    if let Some(parent) = dest_part.parent() {
        fs::create_dir_all(parent)?;
    }

    // Use `curl.exe` on Windows (built into Windows 10 1803+) and `curl` on Unix for
    // low-memory streaming downloads with full redirect support; fall back to WinHTTP on Windows
    // if `curl.exe` is unavailable.
    let curl_bin = if cfg!(windows) { "curl.exe" } else { "curl" };
    let mut cmd = std::process::Command::new(curl_bin);
    cmd.args([
        "-fsSL",
        "--connect-timeout",
        "15",
        "--max-time",
        &timeout_secs.to_string(),
        "-H",
        &format!("User-Agent: {ua}"),
        "-o",
    ])
    .arg(dest_part)
    .arg(url);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    match cmd.output() {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            bail!("Download failed ({url}): {}", stderr.trim());
        }
        Err(err) => {
            #[cfg(windows)]
            {
                let _ = err;
                let headers = [("User-Agent", ua.as_str())];
                let (status, bytes) = crate::settings_store::winhttp_request_bytes(
                    "GET",
                    url,
                    &headers,
                    None,
                    std::time::Duration::from_secs(timeout_secs),
                )?;
                if !(200..=299).contains(&status) {
                    bail!("Download returned HTTP {status}");
                }
                fs::write(dest_part, &bytes)?;
                Ok(())
            }
            #[cfg(not(windows))]
            {
                Err(err).with_context(|| format!("Failed to launch curl for {url}"))
            }
        }
    }
}

/// Resolve the latest release from `OPENSCREEN_UPDATE_URL` or GitHub Releases API,
/// automatically fetching an attached `latest-v3.json` manifest when present.
pub fn resolve_available_update(
    current_version: &str,
    channel: InstallChannel,
    url_override: Option<&str>,
) -> Result<ResolvedUpdate> {
    let env_url = std::env::var("OPENSCREEN_UPDATE_URL")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let default_endpoint = if is_prerelease_version(current_version) {
        DEFAULT_GITHUB_RELEASES_LIST_API
    } else {
        DEFAULT_GITHUB_RELEASES_API
    };
    let endpoint = url_override
        .or(env_url.as_deref())
        .unwrap_or(default_endpoint);
    let target_key = current_target_key(channel);
    let body = fetch_url_bytes(endpoint, 12)?;
    let parsed = parse_feed_payload(current_version, &body, target_key)?;

    // Always fetch an attached `latest-v3.json` even when the GitHub tag itself is a low-SemVer
    // channel marker (`0.0.0-native.3.0.0.rc.2`), because the manifest carries the real version.
    if parsed.resolved.target.is_none() {
        if let Some(manifest_url) = parsed.manifest_asset_url.as_deref() {
            if let Ok(manifest_bytes) = fetch_url_bytes(manifest_url, 12) {
                if let Ok(manifest_parsed) =
                    parse_feed_payload(current_version, &manifest_bytes, target_key)
                {
                    let mut merged = manifest_parsed.resolved;
                    if merged.release_url == DEFAULT_RELEASE_PAGE_URL {
                        merged.release_url = parsed.resolved.release_url;
                    }
                    return Ok(merged);
                }
            }
        }
    }

    Ok(parsed.resolved)
}

/// Default updater cache directory (`%LOCALAPPDATA%\openscreen-updater`,
/// `~/Library/Caches/openscreen-updater`, or `~/.cache/openscreen-updater`).
pub fn default_updater_cache_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("OPENSCREEN_UPDATER_CACHE_DIR") {
        if !override_dir.trim().is_empty() {
            return PathBuf::from(override_dir);
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("openscreen-updater");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Caches")
                .join("openscreen-updater");
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("openscreen-updater");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".cache")
                .join("openscreen-updater");
        }
    }
    std::env::temp_dir().join("openscreen-updater")
}

fn sanitize_path_segment(input: &str) -> String {
    let clean: String = input
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        "payload".to_string()
    } else {
        clean
    }
}

fn filename_from_target(target: &UpdateTargetAsset) -> String {
    if let Some(ref explicit) = target.file_name {
        if !explicit.trim().is_empty() {
            return sanitize_path_segment(explicit.trim());
        }
    }
    let without_query = target.url.split('?').next().unwrap_or(&target.url);
    let tail = without_query.rsplit('/').next().unwrap_or("update.bin");
    sanitize_path_segment(tail)
}

/// Download and verify an update payload into `<cache_dir>/<version>/<filename>`.
/// Rejects and deletes any payload whose SHA-256 (or declared size) does not match.
pub fn stage_verified_update(
    cache_dir: &Path,
    version: &str,
    target: &UpdateTargetAsset,
) -> Result<PathBuf> {
    let expected = normalize_sha256_hex(&target.sha256)?;
    // HUD and editor checks run on separate workers but share the same PID-based
    // partial file. Let the second worker reuse the first worker's verified result.
    static STAGING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _staging = STAGING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let ver_dir = cache_dir.join(sanitize_path_segment(version));
    fs::create_dir_all(&ver_dir)?;
    let file_name = filename_from_target(target);
    let final_path = ver_dir.join(&file_name);

    // Reuse an already verified staged file (idempotent across checks).
    if final_path.is_file() && verify_file_integrity(&final_path, &expected, target.size).is_ok() {
        return Ok(final_path);
    }

    let part_path = ver_dir.join(format!("{file_name}.part.{}", std::process::id()));
    let _ = fs::remove_file(&part_path);

    let dl_res = download_url_to_file(&target.url, &part_path, 300);
    if let Err(err) = dl_res {
        let _ = fs::remove_file(&part_path);
        return Err(err);
    }

    if let Err(err) = verify_file_integrity(&part_path, &expected, target.size) {
        let _ = fs::remove_file(&part_path);
        return Err(err);
    }

    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&part_path, &final_path).with_context(|| {
        format!(
            "Failed to finalize verified update at {}",
            final_path.display()
        )
    })?;
    Ok(final_path)
}

/// Full background update cycle: check feed, and if this channel owns its updates and a
/// target asset exists, download and SHA-256 verify it into cache. Never installs anything.
pub fn check_and_prepare_update(
    current_version: &str,
    channel: InstallChannel,
    cache_dir: &Path,
    url_override: Option<&str>,
) -> Result<Option<PreparedUpdate>> {
    if channel.platform_owns_updates() {
        return Ok(None);
    }
    let resolved = resolve_available_update(current_version, channel, url_override)?;
    if !resolved.update_available {
        return Ok(None);
    }
    if channel.owns_its_updates() {
        if let Some(ref target) = resolved.target {
            match stage_verified_update(cache_dir, &resolved.latest_version, target) {
                Ok(staged) => {
                    return Ok(Some(PreparedUpdate {
                        state: UpdateBadgeState::Ready,
                        current_version: resolved.current_version,
                        version: resolved.latest_version,
                        release_url: resolved.release_url,
                        staged_path: Some(staged),
                        expected_sha256: Some(target.sha256.clone()),
                        download_error: None,
                    }));
                }
                Err(err) => {
                    return Ok(Some(PreparedUpdate {
                        state: UpdateBadgeState::Available,
                        current_version: resolved.current_version,
                        version: resolved.latest_version,
                        release_url: resolved.release_url,
                        staged_path: None,
                        expected_sha256: None,
                        download_error: Some(err.to_string()),
                    }));
                }
            }
        }
    }
    Ok(Some(PreparedUpdate {
        state: UpdateBadgeState::Available,
        current_version: resolved.current_version,
        version: resolved.latest_version,
        release_url: resolved.release_url,
        staged_path: None,
        expected_sha256: None,
        download_error: None,
    }))
}

/// Re-verify SHA-256 and size of a file on disk.
pub fn verify_file_integrity(
    path: &Path,
    expected_sha256: &str,
    expected_size: Option<u64>,
) -> Result<()> {
    let expected = normalize_sha256_hex(expected_sha256)?;
    let meta = fs::metadata(path)
        .with_context(|| format!("Staged update missing at {}", path.display()))?;
    if let Some(want_size) = expected_size {
        if meta.len() != want_size {
            bail!(
                "Update size mismatch: expected {} bytes, got {} bytes",
                want_size,
                meta.len()
            );
        }
    }
    let actual = sha256_file(path)?;
    if !constant_time_eq(actual.as_bytes(), expected.as_bytes()) {
        bail!(
            "Update SHA-256 checksum mismatch: expected {}, got {}",
            expected,
            actual
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Windows NSIS install detection & click-only silent handoff
// ---------------------------------------------------------------------------

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowsInstallHive {
    Hkcu,
    Hklm,
}

#[cfg(windows)]
fn query_nsis_install_location(hive: &str) -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let tmp = std::env::temp_dir().join(format!(
        "openscreen-nsis-{}-{}.reg",
        hive,
        std::process::id()
    ));
    let key = format!("{hive}\\{NSIS_INSTALL_KEY}");
    let status = std::process::Command::new("reg")
        .args(["export", &key])
        .arg(&tmp)
        .args(["/y", "/reg:64"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?
        .status;
    let content = if status.success() {
        fs::read(&tmp).ok()
    } else {
        None
    };
    let _ = fs::remove_file(&tmp);
    let bytes = content?;
    // `reg export` writes UTF-16LE with BOM.
    if bytes.len() < 4 {
        return None;
    }
    let u16s: Vec<u16> = (0..bytes.len() / 2)
        .map(|i| u16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]))
        .collect();
    let text = String::from_utf16_lossy(&u16s);
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("\"InstallLocation\"=\"") {
            if let Some(raw) = rest.strip_suffix('"') {
                let unescaped = raw.replace("\\\\", "\\").replace("\\\"", "\"");
                if !unescaped.is_empty() {
                    return Some(PathBuf::from(unescaped));
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn normalize_win_dir(p: &Path) -> String {
    p.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

#[cfg(windows)]
pub fn detect_windows_nsis_hive(exe_path: &Path) -> Option<WindowsInstallHive> {
    let exe_dir = exe_path.parent()?;
    let exe_norm = normalize_win_dir(exe_dir);
    if let Some(hkcu_loc) = query_nsis_install_location("HKCU") {
        if normalize_win_dir(&hkcu_loc) == exe_norm {
            return Some(WindowsInstallHive::Hkcu);
        }
    }
    if let Some(hklm_loc) = query_nsis_install_location("HKLM") {
        if normalize_win_dir(&hklm_loc) == exe_norm {
            return Some(WindowsInstallHive::Hklm);
        }
    }
    None
}

#[cfg(windows)]
pub fn is_running_from_nsis_install(exe_path: &Path) -> bool {
    detect_windows_nsis_hive(exe_path).is_some()
}

/// Launch a SHA-256 verified Windows NSIS installer silently after the user clicks Update.
/// Returns `Ok(true)` if the installer was handed off (caller should immediately exit),
/// or `Ok(false)` if the user cancelled the UAC elevation prompt (caller stays open).
#[cfg(windows)]
pub fn launch_windows_nsis_update(
    staged_installer: &Path,
    expected_sha256: &str,
) -> Result<bool> {
    verify_file_integrity(staged_installer, expected_sha256, None)?;
    let exe = std::env::current_exe().unwrap_or_default();
    let hive = detect_windows_nsis_hive(&exe).unwrap_or(WindowsInstallHive::Hkcu);

    match hive {
        WindowsInstallHive::Hkcu => {
            std::process::Command::new(staged_installer)
                .args(["--updated", "/S", "--force-run", "/currentuser"])
                .spawn()
                .with_context(|| {
                    format!(
                        "Failed to start per-user installer {}",
                        staged_installer.display()
                    )
                })?;
            Ok(true)
        }
        WindowsInstallHive::Hklm => {
            // Elevate directly with ShellExecuteExW("runas") naming the installer itself.
            use std::ffi::OsStr;
            use std::os::windows::ffi::OsStrExt;
            use std::ptr;

            #[repr(C)]
            #[allow(non_snake_case, clippy::upper_case_acronyms)]
            struct SHELLEXECUTEINFOW {
                cbSize: u32,
                fMask: u32,
                hwnd: *mut std::ffi::c_void,
                lpVerb: *const u16,
                lpFile: *const u16,
                lpParameters: *const u16,
                lpDirectory: *const u16,
                nShow: i32,
                hInstApp: *mut std::ffi::c_void,
                lpIDList: *mut std::ffi::c_void,
                lpClass: *const u16,
                hkeyClass: *mut std::ffi::c_void,
                dwHotKey: u32,
                hIconOrMonitor: *mut std::ffi::c_void,
                hProcess: *mut std::ffi::c_void,
            }

            #[link(name = "shell32")]
            extern "system" {
                fn ShellExecuteExW(pExecInfo: *mut SHELLEXECUTEINFOW) -> i32;
            }
            #[link(name = "kernel32")]
            extern "system" {
                fn GetLastError() -> u32;
                fn CloseHandle(hObject: *mut std::ffi::c_void) -> i32;
            }

            fn to_wide(s: &OsStr) -> Vec<u16> {
                s.encode_wide().chain(std::iter::once(0)).collect()
            }

            let verb = to_wide(OsStr::new("runas"));
            let file = to_wide(staged_installer.as_os_str());
            let params = to_wide(OsStr::new("--updated /S --force-run /allusers"));
            let mut info = SHELLEXECUTEINFOW {
                cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: 0x0000_0040, // SEE_MASK_NOCLOSEPROCESS
                hwnd: ptr::null_mut(),
                lpVerb: verb.as_ptr(),
                lpFile: file.as_ptr(),
                lpParameters: params.as_ptr(),
                lpDirectory: ptr::null(),
                nShow: 1, // SW_SHOWNORMAL
                hInstApp: ptr::null_mut(),
                lpIDList: ptr::null_mut(),
                lpClass: ptr::null(),
                hkeyClass: ptr::null_mut(),
                dwHotKey: 0,
                hIconOrMonitor: ptr::null_mut(),
                hProcess: ptr::null_mut(),
            };
            let ok = unsafe { ShellExecuteExW(&mut info) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == 1223 {
                    // ERROR_CANCELLED: user declined UAC prompt.
                    return Ok(false);
                }
                bail!("Windows UAC elevation failed (Win32 error {err})");
            }
            if !info.hProcess.is_null() {
                unsafe {
                    CloseHandle(info.hProcess);
                }
            }
            Ok(true)
        }
    }
}

// ---------------------------------------------------------------------------
// Linux AppImage atomic replacement & relaunch
// ---------------------------------------------------------------------------

/// Atomically replace `$APPIMAGE` with a SHA-256 verified staged AppImage and spawn
/// the updated binary. Caller must exit cleanly right after `Ok(())`.
#[cfg(target_os = "linux")]
pub fn apply_linux_appimage_update(
    staged_appimage: &Path,
    expected_sha256: &str,
    appimage_target: Option<&Path>,
    relaunch: bool,
) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    verify_file_integrity(staged_appimage, expected_sha256, None)?;
    let target = match appimage_target {
        Some(p) => p.to_path_buf(),
        None => PathBuf::from(
            std::env::var("APPIMAGE")
                .context("APPIMAGE environment variable is not set; cannot self-update")?,
        ),
    };
    let parent = target
        .parent()
        .ok_or_else(|| anyhow!("Invalid APPIMAGE path: {}", target.display()))?;
    let sibling = parent.join(format!(
        ".{}.new.{}",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("OpenScreen.AppImage"),
        std::process::id()
    ));

    if let Err(err) = fs::copy(staged_appimage, &sibling) {
        let _ = fs::remove_file(&sibling);
        return Err(err).with_context(|| {
            format!(
                "Failed to copy verified AppImage next to {}",
                target.display()
            )
        });
    }
    fs::set_permissions(&sibling, fs::Permissions::from_mode(0o755))?;
    if let Err(err) = fs::rename(&sibling, &target) {
        let _ = fs::remove_file(&sibling);
        return Err(err).with_context(|| {
            format!("Failed to atomically replace AppImage {}", target.display())
        });
    }

    if relaunch {
        std::process::Command::new(&target)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .with_context(|| format!("Failed to relaunch updated AppImage {}", target.display()))?;
    }
    Ok(target)
}

// ---------------------------------------------------------------------------
// `openscreen-mcp` update notice cache (`mcp-update-check.json`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpUpdateCache {
    pub latest_version: String,
    pub checked_at: u64,
}

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn read_mcp_update_cache(config_dir: &Path) -> Option<McpUpdateCache> {
    let raw = fs::read_to_string(config_dir.join(MCP_UPDATE_CACHE_FILE)).ok()?;
    let parsed: McpUpdateCache = serde_json::from_str(&raw).ok()?;
    if parsed.latest_version.trim().is_empty() {
        return None;
    }
    Some(parsed)
}

pub fn write_mcp_update_cache(config_dir: &Path, cache: &McpUpdateCache) -> Result<()> {
    fs::create_dir_all(config_dir)?;
    let tmp = config_dir.join(format!(
        "{MCP_UPDATE_CACHE_FILE}.tmp.{}",
        std::process::id()
    ));
    let mut payload = serde_json::to_string(cache)?;
    payload.push('\n');
    fs::write(&tmp, payload)?;
    let final_path = config_dir.join(MCP_UPDATE_CACHE_FILE);
    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&tmp, &final_path)?;
    Ok(())
}

/// Exact MCP `initialize.instructions` prefix matching `electron/mcp/update-notice.ts`
/// and `manual-e2e-checklist.md:994`.
pub fn format_mcp_update_notice(
    current_version: &str,
    channel: InstallChannel,
    cache: Option<&McpUpdateCache>,
) -> Option<String> {
    if channel.platform_owns_updates() || channel == InstallChannel::Dev {
        return None;
    }
    let cache = cache?;
    let cur = current_version.trim().trim_start_matches(['v', 'V']);
    let latest = cache.latest_version.trim().trim_start_matches(['v', 'V']);
    if compare_semver(cur, latest) != std::cmp::Ordering::Less {
        return None;
    }
    Some(format!(
        "OpenScreen {latest} is available; this is {cur}. Tell the user once, when it fits, that the OpenScreen app shows an update button for it once they open it. Never update OpenScreen yourself."
    ))
}

/// Refresh `mcp-update-check.json` if missing, stale (> 6 h), or dated in the future.
pub fn refresh_mcp_update_cache_if_stale(
    config_dir: &Path,
    current_version: &str,
    channel: InstallChannel,
    url_override: Option<&str>,
    now_ms: u64,
) -> Result<()> {
    if channel.platform_owns_updates() || channel == InstallChannel::Dev {
        return Ok(());
    }
    if let Some(cached) = read_mcp_update_cache(config_dir) {
        if now_ms >= cached.checked_at && now_ms - cached.checked_at < BACKGROUND_UPDATE_INTERVAL_MS
        {
            return Ok(());
        }
    }
    let resolved = resolve_available_update(current_version, channel, url_override)?;
    write_mcp_update_cache(
        config_dir,
        &McpUpdateCache {
            latest_version: resolved.latest_version,
            checked_at: now_ms,
        },
    )
}

// ---------------------------------------------------------------------------
// Pure-Rust FIPS 180-4 SHA-256 (zero external crate dependency)
// ---------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub struct Sha256Hasher {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bits: u64,
}

impl Default for Sha256Hasher {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256Hasher {
    pub const fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_bits: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u64) * 8);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }

    pub fn finalize_hex(mut self) -> String {
        let bit_len = self.total_bits;
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write as _;
            let _ = write!(out, "{word:08x}");
        }
        out
    }
}

pub fn sha256_bytes(data: &[u8]) -> String {
    let mut h = Sha256Hasher::new();
    h.update(data);
    h.finalize_hex()
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = File::open(path).with_context(|| format!("Failed to open {}", path.display()))?;
    let mut h = Sha256Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize_hex())
}

fn normalize_sha256_hex(raw: &str) -> Result<String> {
    let trimmed = raw
        .trim()
        .strip_prefix("sha256:")
        .unwrap_or(raw.trim())
        .to_ascii_lowercase();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("Invalid SHA-256 hex digest in update manifest");
    }
    Ok(trimmed)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_bytes(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_bytes(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn install_channel_classification_and_vetoes_match_v2_contract() {
        // Platform-owned markers always beat self-owned markers.
        let flatpak_with_deb = InstallProbe {
            platform: "linux".into(),
            is_packaged: true,
            flatpak_id: Some("com.getopenscreen.OpenScreen".into()),
            package_type: Some("deb".into()),
            ..Default::default()
        };
        let ch = classify_install(&flatpak_with_deb);
        assert_eq!(ch, InstallChannel::Flatpak);
        assert!(ch.platform_owns_updates());
        assert!(!ch.owns_its_updates());
        assert!(!ch.offers_update_check(false));

        let store = classify_install(&InstallProbe {
            platform: "windows".into(),
            is_packaged: true,
            windows_store: true,
            has_nsis_install: true,
            ..Default::default()
        });
        assert_eq!(store, InstallChannel::Store);
        assert!(!store.offers_update_check(false));

        let nsis = classify_install(&InstallProbe {
            platform: "windows".into(),
            is_packaged: true,
            has_nsis_install: true,
            ..Default::default()
        });
        assert_eq!(nsis, InstallChannel::Nsis);
        assert!(nsis.owns_its_updates());
        assert!(nsis.offers_update_check(false));
        assert!(!nsis.offers_update_check(true));

        let appimage = classify_install(&InstallProbe {
            platform: "linux".into(),
            is_packaged: true,
            appimage: Some("/home/u/OpenScreen.AppImage".into()),
            ..Default::default()
        });
        assert_eq!(appimage, InstallChannel::AppImage);
        assert!(appimage.owns_its_updates());

        assert_eq!(
            blocked_from_installing(InstallReadiness {
                recording: true,
                editor_has_unsaved_changes: false,
                in_applications_folder: true,
                is_windows: false,
                is_macos: true,
            }),
            Some("recording")
        );
        assert_eq!(
            blocked_from_installing(InstallReadiness {
                recording: false,
                editor_has_unsaved_changes: true,
                in_applications_folder: true,
                is_windows: true,
                is_macos: false,
            }),
            Some("unsaved-changes")
        );
        assert_eq!(
            blocked_from_installing(InstallReadiness {
                recording: false,
                editor_has_unsaved_changes: false,
                in_applications_folder: false,
                is_windows: false,
                is_macos: true,
            }),
            Some("not-in-applications")
        );
    }

    #[test]
    fn hud_and_editor_share_one_verified_update_download() {
        use std::sync::Barrier;
        use std::time::Duration;

        let payload = b"OpenScreen concurrent update";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = UpdateTargetAsset {
            url: format!("http://{}/update.bin", listener.local_addr().unwrap()),
            sha256: sha256_bytes(payload),
            size: Some(payload.len() as u64),
            file_name: Some("update.bin".into()),
        };
        let dir = std::env::temp_dir().join(format!(
            "openscreen-updater-race-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let start = Barrier::new(2);
        let results = std::thread::scope(|scope| {
            // Accept exactly one request. The second caller must reuse the verified file.
            scope.spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                drop(listener);
                let mut request = [0; 2048];
                assert!(stream.read(&mut request).unwrap() > 0);
                std::thread::sleep(Duration::from_millis(200));
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                )
                .unwrap();
                stream.write_all(payload).unwrap();
            });
            let stage = || {
                start.wait();
                stage_verified_update(&dir, "3.0.0-rc.2", &target)
            };
            let hud = scope.spawn(stage);
            let editor = stage();
            [hud.join().unwrap(), editor]
        });
        let file = dir.join("3.0.0-rc.2").join("update.bin");
        let bytes = fs::read(&file);
        let _ = fs::remove_dir_all(&dir);
        for result in results {
            assert_eq!(result.unwrap(), file);
        }
        assert_eq!(bytes.unwrap(), payload);
    }

    #[test]
    fn loopback_feed_downloads_verifies_sha256_and_rejects_tamper() {
        let payload = b"OPENSCREEN-V3-VERIFIED-PAYLOAD-BYTES-1234567890";
        let good_sha = sha256_bytes(payload);
        let bad_sha = "0".repeat(64);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let payload_copy = payload.to_vec();
        let good_sha_copy = good_sha.clone();
        let bad_sha_copy = bad_sha.clone();

        let server = std::thread::spawn(move || {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap();
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let first = req.lines().next().unwrap_or("");
                let path = first.split_whitespace().nth(1).unwrap_or("/");
                let (ctype, body): (&str, Vec<u8>) = if path == "/good.json" {
                    let target_key = current_target_key(InstallChannel::Nsis)
                        .or_else(|| current_target_key(InstallChannel::MacApp))
                        .or_else(|| current_target_key(InstallChannel::AppImage))
                        .unwrap_or("windows-x64-nsis");
                    let json = serde_json::json!({
                        "schemaVersion": 1,
                        "version": "9.9.9",
                        "releaseUrl": format!("http://{addr}/releases/v9.9.9"),
                        "targets": {
                            target_key: {
                                "url": format!("http://{addr}/installer.bin"),
                                "sha256": good_sha_copy,
                                "size": payload_copy.len(),
                                "fileName": "Openscreen.Setup.9.9.9-x64.exe"
                            }
                        }
                    });
                    ("application/json", json.to_string().into_bytes())
                } else if path == "/bad.json" {
                    let target_key = current_target_key(InstallChannel::Nsis)
                        .or_else(|| current_target_key(InstallChannel::MacApp))
                        .or_else(|| current_target_key(InstallChannel::AppImage))
                        .unwrap_or("windows-x64-nsis");
                    let json = serde_json::json!({
                        "schemaVersion": 1,
                        "version": "9.9.9",
                        "releaseUrl": format!("http://{addr}/releases/v9.9.9"),
                        "targets": {
                            target_key: {
                                "url": format!("http://{addr}/installer.bin"),
                                "sha256": bad_sha_copy,
                                "size": payload_copy.len(),
                                "fileName": "Openscreen.Setup.9.9.9-x64.exe"
                            }
                        }
                    });
                    ("application/json", json.to_string().into_bytes())
                } else {
                    ("application/octet-stream", payload_copy.clone())
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });

        let channel = if cfg!(windows) {
            InstallChannel::Nsis
        } else if cfg!(target_os = "macos") {
            InstallChannel::MacApp
        } else {
            InstallChannel::AppImage
        };

        let tmp = std::env::temp_dir().join(format!("os3-updater-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);

        // 1. Valid SHA-256 stages cleanly and reports Ready.
        let good_url = format!("http://{addr}/good.json");
        let prepared = check_and_prepare_update("3.0.0-rc.1", channel, &tmp, Some(&good_url))
            .unwrap()
            .expect("update should be available");
        assert_eq!(prepared.state, UpdateBadgeState::Ready);
        assert_eq!(prepared.version, "9.9.9");
        let staged = prepared.staged_path.as_ref().expect("staged path");
        assert!(staged.is_file());
        assert_eq!(sha256_file(staged).unwrap(), good_sha);

        // 2. Tampered SHA-256 fails verification, removes .part, and degrades cleanly to Available.
        let tmp_bad = tmp.join("bad-cache");
        let bad_url = format!("http://{addr}/bad.json");
        let bad_prepared =
            check_and_prepare_update("3.0.0-rc.1", channel, &tmp_bad, Some(&bad_url))
                .unwrap()
                .expect("fallback available");
        assert_eq!(bad_prepared.state, UpdateBadgeState::Available);
        assert!(bad_prepared.staged_path.is_none());
        assert!(bad_prepared
            .download_error
            .as_deref()
            .unwrap_or("")
            .contains("SHA-256"));

        let _ = server.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mcp_update_notice_formats_and_suppresses_store_and_dev() {
        let cache = McpUpdateCache {
            latest_version: "9.9.9".into(),
            checked_at: 1_700_000_000_000,
        };
        let msg = format_mcp_update_notice("3.0.0-rc.1", InstallChannel::Nsis, Some(&cache))
            .expect("notice expected");
        assert!(msg.starts_with("OpenScreen 9.9.9 is available; this is 3.0.0-rc.1."));
        assert!(msg.contains("Never update OpenScreen yourself."));

        // Suppressed on Store, Flatpak, Snap, Nix, Dev, and when already current.
        assert!(format_mcp_update_notice("3.0.0-rc.1", InstallChannel::Store, Some(&cache)).is_none());
        assert!(format_mcp_update_notice("3.0.0-rc.1", InstallChannel::Dev, Some(&cache)).is_none());
        assert!(format_mcp_update_notice("9.9.9", InstallChannel::Nsis, Some(&cache)).is_none());
    }

    #[test]
    fn rc_prerelease_discovers_next_rc_via_low_semver_tag_and_latest_v3_manifest() {
        let payload = b"OPENSCREEN-V3-RC2-LOOPBACK-PAYLOAD";
        let good_sha = sha256_bytes(payload);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let payload_copy = payload.to_vec();
        let sha_copy = good_sha.clone();
        let target_key = current_target_key(InstallChannel::Nsis)
            .or_else(|| current_target_key(InstallChannel::MacApp))
            .or_else(|| current_target_key(InstallChannel::AppImage))
            .unwrap_or("windows-x64-nsis");

        let server = std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap();
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/");
                let (ctype, body): (&str, Vec<u8>) = if path == "/releases" {
                    let json = serde_json::json!([
                        {
                            "tag_name": "0.0.0-native.3.0.0.rc.99",
                            "draft": true,
                            "prerelease": true,
                            "html_url": format!("http://{addr}/draft"),
                            "assets": []
                        },
                        {
                            "tag_name": "0.0.0-native.3.0.0.rc.2",
                            "draft": false,
                            "prerelease": true,
                            "html_url": format!("http://{addr}/releases/tag/0.0.0-native.3.0.0.rc.2"),
                            "assets": [{
                                "name": "latest-v3.json",
                                "browser_download_url": format!("http://{addr}/latest-v3.json")
                            }]
                        },
                        {
                            "tag_name": "v2.5.0",
                            "draft": false,
                            "prerelease": false,
                            "html_url": format!("http://{addr}/releases/tag/v2.5.0"),
                            "assets": []
                        }
                    ]);
                    ("application/json", json.to_string().into_bytes())
                } else if path == "/latest-v3.json" {
                    let json = serde_json::json!({
                        "schemaVersion": 1,
                        "version": "3.0.0-rc.2",
                        "releaseUrl": format!("http://{addr}/releases/tag/0.0.0-native.3.0.0.rc.2"),
                        "targets": {
                            target_key: {
                                "url": format!("http://{addr}/rc2.bin"),
                                "sha256": sha_copy,
                                "size": payload_copy.len(),
                                "fileName": "OpenScreen-3.0.0-rc.2.bin"
                            }
                        }
                    });
                    ("application/json", json.to_string().into_bytes())
                } else {
                    ("application/octet-stream", payload_copy.clone())
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });

        let channel = if cfg!(windows) {
            InstallChannel::Nsis
        } else if cfg!(target_os = "macos") {
            InstallChannel::MacApp
        } else {
            InstallChannel::AppImage
        };
        let tmp = std::env::temp_dir().join(format!("os3-updater-rc-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let feed_url = format!("http://{addr}/releases");
        let prepared = check_and_prepare_update("3.0.0-rc.1", channel, &tmp, Some(&feed_url))
            .unwrap()
            .expect("rc.2 must be discovered through low-SemVer marker + latest-v3.json");
        assert_eq!(prepared.state, UpdateBadgeState::Ready);
        assert_eq!(prepared.version, "3.0.0-rc.2");
        assert!(prepared.staged_path.as_ref().is_some_and(|p| p.is_file()));
        assert_eq!(
            sha256_file(prepared.staged_path.as_ref().unwrap()).unwrap(),
            good_sha
        );
        let _ = server.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn stable_and_rc_upgrade_loopback_3_0_0_to_3_0_1() {
        assert!(is_prerelease_version("3.0.0-rc.1"));
        assert!(!is_prerelease_version("3.0.0"));
        assert!(!is_prerelease_version("v3.0.1"));

        let payload = b"OPENSCREEN-3.0.1-UPGRADE-PAYLOAD";
        let good_sha = sha256_bytes(payload);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let payload_copy = payload.to_vec();
        let sha_copy = good_sha.clone();
        let target_key = current_target_key(InstallChannel::Nsis)
            .or_else(|| current_target_key(InstallChannel::MacApp))
            .or_else(|| current_target_key(InstallChannel::AppImage))
            .unwrap_or("windows-x64-nsis");

        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap();
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/");
                let (ctype, body): (&str, Vec<u8>) = if path == "/latest-v3.json" {
                    let json = serde_json::json!({
                        "schemaVersion": 1,
                        "version": "3.0.1",
                        "releaseUrl": format!("http://{addr}/releases/tag/v3.0.1"),
                        "targets": {
                            target_key: {
                                "url": format!("http://{addr}/3.0.1.bin"),
                                "sha256": sha_copy,
                                "size": payload_copy.len(),
                                "fileName": "OpenScreen-3.0.1.bin"
                            }
                        }
                    });
                    ("application/json", json.to_string().into_bytes())
                } else {
                    ("application/octet-stream", payload_copy.clone())
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });

        let channel = if cfg!(windows) {
            InstallChannel::Nsis
        } else if cfg!(target_os = "macos") {
            InstallChannel::MacApp
        } else {
            InstallChannel::AppImage
        };
        let tmp =
            std::env::temp_dir().join(format!("os3-updater-301-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let url = format!("http://{addr}/latest-v3.json");
        let prepared = check_and_prepare_update("3.0.0", channel, &tmp, Some(&url))
            .unwrap()
            .expect("3.0.1 update must be prepared");
        assert_eq!(prepared.state, UpdateBadgeState::Ready);
        assert_eq!(prepared.version, "3.0.1");
        assert_eq!(
            sha256_file(prepared.staged_path.as_ref().unwrap()).unwrap(),
            good_sha
        );
        let _ = server.join();
        let _ = fs::remove_dir_all(&tmp);
    }
}
