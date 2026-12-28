//! Single unified cross-platform ACP chat orchestrator shared by Windows, macOS,
//! and Linux native frontends (`openscreen-win`, `openscreen-linux`, and `OpenScreenApp`).
//!
//! Responsibilities:
//! - Persisted ACP harness configuration (`<configDir>/acp-config.json`)
//! - Sandbox-aware harness discovery & opt-in ACP Registry catalog fetching
//! - Explicit-click SHA-256 verified managed OpenCode installation (`<configDir>/tools/opencode`)
//! - Ephemeral Live MCP auto-start (`127.0.0.1:0` + CSPRNG bearer token) wired directly
//!   into `McpRuntimeController`'s live editor/capture hosts
//! - [`AcpChatController`] wrapping [`openscreen_acp::AcpClientHandle`] with normalized
//!   polling events, first-turn project/history context injection, cancel, permissions,
//!   model/mode switching, and deterministic teardown on `Drop`.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use openscreen_acp::{
    build_enriched_search_paths, build_openscreen_system_prompt, compose_prompt_text,
    detect_custom_harness, detect_harness_with_env, detect_sandbox_kind, fetch_acp_registry_json,
    opencode_managed_install_spec, parse_checksum_manifest_for_asset, prepare_opencode_fal_config,
    resolve_checksum_from_spec, verify_sha256_hex, AcpClientHandle, AcpEvent, AcpLaunchSpec,
    AuthMethodInfo, DetectionSource, HarnessDetectionStatus, HarnessId, InitializeResult,
    McpServerSpec, ModeOption, ModelOption, ProjectContextSummary, RegistryAgentSpec, SandboxKind,
    SearchEnv, TargetOs,
};

use crate::mcp_runtime::AcpLiveMcpHandle;
use crate::updater::{probe_install_channel, InstallChannel};

pub const ACP_CONFIG_FILE: &str = "acp-config.json";

// ---------------------------------------------------------------------------
// Persisted ACP configuration (`<configDir>/acp-config.json`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpHarnessConfig {
    /// Selected harness id (`"opencode"`, `"claude-code"`, `"codex"`, `"antigravity"`,
    /// `"deepseek"`, `"custom"`), or `None` -> shows Wizard!
    pub harness_id: Option<String>,
    #[serde(default)]
    pub use_fal_with_opencode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_command: Option<String>,
    #[serde(default)]
    pub custom_args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_opencode_path: Option<String>,
    #[serde(default)]
    pub allow_openscreen_edits: bool,
}

/// Load persisted ACP harness configuration from `<config_dir>/acp-config.json`.
/// Returns [`AcpHarnessConfig::default`] when missing or unreadable.
pub fn load_acp_config(config_dir: &Path) -> AcpHarnessConfig {
    let path = config_dir.join(ACP_CONFIG_FILE);
    match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str::<AcpHarnessConfig>(&raw).unwrap_or_default(),
        Err(_) => AcpHarnessConfig::default(),
    }
}

/// Atomically persist ACP harness configuration to `<config_dir>/acp-config.json`.
pub fn save_acp_config(config_dir: &Path, cfg: &AcpHarnessConfig) -> Result<()> {
    fs::create_dir_all(config_dir)
        .with_context(|| format!("failed to create ACP config dir {}", config_dir.display()))?;
    let bytes = serde_json::to_vec_pretty(cfg)?;
    openscreen_core::store::write_file_atomic(&config_dir.join(ACP_CONFIG_FILE), &bytes)
        .with_context(|| format!("failed to persist {}", config_dir.join(ACP_CONFIG_FILE).display()))
}

/// Parse a harness identifier string in kebab-case, camelCase, or short alias form.
pub fn parse_harness_id(raw: &str) -> Option<HarnessId> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "opencode" | "open-code" | "open_code" => Some(HarnessId::OpenCode),
        "claude-code" | "claudecode" | "claude_code" | "claude" => Some(HarnessId::ClaudeCode),
        "codex" => Some(HarnessId::Codex),
        "antigravity" | "agy" => Some(HarnessId::Antigravity),
        "deepseek" | "deepseek-harness" | "deepseekharness" | "deepseek_harness" | "dsh" => {
            Some(HarnessId::DeepSeekHarness)
        }
        "custom" => Some(HarnessId::Custom),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Harness discovery, sandbox awareness, registry catalog & managed OpenCode
// ---------------------------------------------------------------------------

/// Detect sandbox confinement combining OpenScreen's install-channel probe
/// (`Store`, `Flatpak`, `Snap`, etc.) with macOS App Sandbox & environment markers.
pub fn detect_app_sandbox_kind() -> SandboxKind {
    match probe_install_channel() {
        InstallChannel::Flatpak => return SandboxKind::Flatpak,
        InstallChannel::Snap => return SandboxKind::Snap,
        InstallChannel::Store => return SandboxKind::WindowsStore,
        _ => {}
    }
    if std::env::var("APP_SANDBOX_CONTAINER_ID")
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
    {
        return SandboxKind::MacAppSandbox;
    }
    detect_sandbox_kind()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessCatalogEntry {
    pub id: String,
    pub label: String,
    pub tagline: String,
    pub status: HarnessDetectionStatus,
    pub supports_fal_option: bool,
    pub supports_managed_install: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_command: Option<String>,
    pub install_commands: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpDetectionSnapshot {
    pub sandbox_kind: SandboxKind,
    pub has_fal_key: bool,
    pub harnesses: Vec<HarnessCatalogEntry>,
}

fn is_existing_file(path: &Path) -> bool {
    fs::metadata(path).map(|m| m.is_file()).unwrap_or(false)
}

/// Detect all built-in harnesses (plus custom entry) on the current host,
/// incorporating OpenScreen's install channel, managed OpenCode path, and `fal.ai` key state.
pub fn detect_harnesses_for_app(config_dir: &Path, has_fal_key: bool) -> AcpDetectionSnapshot {
    let env = SearchEnv::from_system(Some(config_dir.to_path_buf()));
    let sandbox = detect_app_sandbox_kind();
    let saved_cfg = load_acp_config(config_dir);

    let mut harnesses = Vec::with_capacity(HarnessId::ALL_BUILTIN.len() + 1);

    for &id in HarnessId::ALL_BUILTIN {
        let meta = id.metadata(env.os);
        let mut status = detect_harness_with_env(id, &env, sandbox);
        if id == HarnessId::OpenCode && !matches!(status, HarnessDetectionStatus::Ready { .. }) {
            if let Some(ref managed) = saved_cfg.managed_opencode_path {
                let cand = PathBuf::from(managed.trim());
                if !managed.trim().is_empty() && is_existing_file(&cand) {
                    status = HarnessDetectionStatus::Ready {
                        command: cand.clone(),
                        args: vec!["acp".to_string()],
                        resolved_path: cand,
                        adapter_path: None,
                        source: DetectionSource::ManagedInstall,
                    };
                }
            }
        }
        harnesses.push(HarnessCatalogEntry {
            id: id.as_str().to_string(),
            label: meta.display_name.to_string(),
            tagline: meta.tagline.to_string(),
            status,
            supports_fal_option: meta.supports_fal_direct,
            supports_managed_install: meta.supports_managed_download,
            login_command: meta.official_login_command.map(str::to_string),
            install_commands: meta.install_steps,
        });
    }

    let custom_meta = HarnessId::Custom.metadata(env.os);
    let custom_status = match saved_cfg.custom_command.as_deref() {
        Some(cmd) if !cmd.trim().is_empty() => {
            detect_custom_harness(cmd, saved_cfg.custom_args.clone(), &env, sandbox)
        }
        _ => HarnessDetectionStatus::NotInstalled {
            install_steps_for_os: custom_meta.install_steps.clone(),
            supports_managed_download: false,
        },
    };
    harnesses.push(HarnessCatalogEntry {
        id: HarnessId::Custom.as_str().to_string(),
        label: custom_meta.display_name.to_string(),
        tagline: custom_meta.tagline.to_string(),
        status: custom_status,
        supports_fal_option: false,
        supports_managed_install: false,
        login_command: None,
        install_commands: custom_meta.install_steps,
    });

    AcpDetectionSnapshot {
        sandbox_kind: sandbox,
        has_fal_key,
        harnesses,
    }
}

/// Opt-in fetch of the official ACP Registry catalog (`registry.json`).
/// Never invoked automatically without an explicit user action.
pub fn fetch_registry_catalog() -> Result<Vec<RegistryAgentSpec>> {
    fetch_acp_registry_json(None)
}

/// Parse a `SHA256SUMS` or `checksums.txt` manifest (GNU `sha256sum` or BSD style)
/// to extract the 64-character hex SHA-256 digest for `asset_filename`.
pub fn parse_checksums_txt_for_asset(raw: &str, asset_filename: &str) -> Option<String> {
    parse_checksum_manifest_for_asset(raw, asset_filename)
}

fn find_extracted_binary(root: &Path, binary_name: &str) -> Option<PathBuf> {
    let direct = root.join(binary_name);
    if is_existing_file(&direct) {
        return Some(direct);
    }
    let Ok(entries) = fs::read_dir(root) else {
        return None;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let nested = p.join(binary_name);
            if is_existing_file(&nested) {
                return Some(nested);
            }
            if let Ok(sub_entries) = fs::read_dir(&p) {
                for sub in sub_entries.flatten() {
                    let sp = sub.path();
                    if sp.is_dir() {
                        let deep = sp.join(binary_name);
                        if is_existing_file(&deep) {
                            return Some(deep);
                        }
                    }
                }
            }
        }
    }
    None
}

fn extract_archive_to_dir(archive_path: &Path, archive_format: &str, dest_dir: &Path) -> Result<()> {
    fs::create_dir_all(dest_dir)?;
    match archive_format {
        "zip" => {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;

                // Prefer Windows 10+ built-in `tar.exe` (fast, handles `.zip`), fall back to PowerShell.
                let tar_res = Command::new("tar.exe")
                    .arg("-xf")
                    .arg(archive_path)
                    .arg("-C")
                    .arg(dest_dir)
                    .creation_flags(CREATE_NO_WINDOW)
                    .stdin(Stdio::null())
                    .output();
                if let Ok(out) = tar_res {
                    if out.status.success() {
                        return Ok(());
                    }
                }

                let ps = Command::new("powershell.exe")
                    .args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-Command",
                        "Expand-Archive -Force -LiteralPath $env:OPENSCREEN_ARCHIVE_SRC -DestinationPath $env:OPENSCREEN_ARCHIVE_DST",
                    ])
                    .env("OPENSCREEN_ARCHIVE_SRC", archive_path)
                    .env("OPENSCREEN_ARCHIVE_DST", dest_dir)
                    .creation_flags(CREATE_NO_WINDOW)
                    .stdin(Stdio::null())
                    .output()
                    .context("failed to invoke PowerShell Expand-Archive")?;
                if !ps.status.success() {
                    let stderr = String::from_utf8_lossy(&ps.stderr);
                    bail!("failed to extract OpenCode zip archive: {}", stderr.trim());
                }
                Ok(())
            }
            #[cfg(not(windows))]
            {
                let unzip_res = Command::new("unzip")
                    .arg("-o")
                    .arg(archive_path)
                    .arg("-d")
                    .arg(dest_dir)
                    .stdin(Stdio::null())
                    .output();
                if let Ok(out) = unzip_res {
                    if out.status.success() {
                        return Ok(());
                    }
                }
                #[cfg(target_os = "macos")]
                {
                    let ditto = Command::new("ditto")
                        .args(["-x", "-k"])
                        .arg(archive_path)
                        .arg(dest_dir)
                        .stdin(Stdio::null())
                        .output()
                        .context("failed to invoke ditto to extract OpenCode zip")?;
                    if ditto.status.success() {
                        return Ok(());
                    }
                    bail!(
                        "failed to extract OpenCode zip: {}",
                        String::from_utf8_lossy(&ditto.stderr).trim()
                    );
                }
                #[cfg(not(target_os = "macos"))]
                {
                    bail!("failed to extract OpenCode zip archive (ensure `unzip` is installed)");
                }
            }
        }
        "tar.gz" => {
            let mut cmd = Command::new("tar");
            cmd.arg("-xzf")
                .arg(archive_path)
                .arg("-C")
                .arg(dest_dir)
                .stdin(Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            let out = cmd
                .output()
                .context("failed to invoke `tar` to extract OpenCode archive")?;
            if !out.status.success() {
                bail!(
                    "failed to extract OpenCode tar.gz archive: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            Ok(())
        }
        other => bail!("unsupported archive format `{other}`"),
    }
}

/// Download, SHA-256 verify, and install OpenCode into `<configDir>/tools/opencode/`.
///
/// MUST ONLY be invoked on explicit user click in the Setup Wizard — never runs
/// automatically on startup or detection.
pub fn install_managed_opencode(config_dir: &Path) -> Result<PathBuf> {
    let spec = opencode_managed_install_spec(TargetOs::current(), std::env::consts::ARCH)
        .ok_or_else(|| {
            anyhow!(
                "No official standalone OpenCode release is available for this platform/arch ({}/{})",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        })?;

    let asset_filename = spec
        .download_url
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("invalid OpenCode download URL"))?;

    let expected_sha256 = resolve_checksum_from_spec(&spec, asset_filename, |url| {
        crate::updater::fetch_url_bytes(url, 20)
    })?;

    let install_dir = config_dir.join("tools").join("opencode");
    fs::create_dir_all(&install_dir)
        .with_context(|| format!("failed to create {}", install_dir.display()))?;

    let staging_dir = install_dir.join(format!(
        ".staging-{}",
        openscreen_core::store::next_unique_id("oc")
    ));
    fs::create_dir_all(&staging_dir)?;

    let install_result = (|| -> Result<PathBuf> {
        let archive_bytes = crate::updater::fetch_url_bytes(&spec.download_url, 180)
            .with_context(|| {
                format!(
                    "failed to download OpenCode archive from {}",
                    spec.download_url
                )
            })?;

        let verified = verify_sha256_hex(&archive_bytes, &expected_sha256)?;
        if !verified {
            bail!(
                "SHA-256 checksum mismatch while verifying `{asset_filename}`; refusing to install"
            );
        }

        let archive_path = staging_dir.join(asset_filename);
        fs::write(&archive_path, &archive_bytes)?;

        let extract_dir = staging_dir.join("extracted");
        extract_archive_to_dir(&archive_path, &spec.archive_format, &extract_dir)?;

        let extracted_bin = find_extracted_binary(&extract_dir, &spec.binary_name)
            .ok_or_else(|| {
                anyhow!(
                    "extracted OpenCode archive did not contain `{}`",
                    spec.binary_name
                )
            })?;

        let final_path = install_dir.join(&spec.binary_name);
        let bin_bytes = fs::read(&extracted_bin)?;
        openscreen_core::store::write_file_atomic(&final_path, &bin_bytes)?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&final_path, fs::Permissions::from_mode(0o755))
                .with_context(|| format!("failed to chmod +x {}", final_path.display()))?;
        }

        Ok(final_path)
    })();

    let _ = fs::remove_dir_all(&staging_dir);
    install_result
}

// ---------------------------------------------------------------------------
// Unified cross-platform AcpChatController
// ---------------------------------------------------------------------------

fn default_true() -> bool {
    true
}

/// Request payload for [`AcpChatController::connect`] (also accepted directly over C-ABI JSON).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpConnectRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_id: Option<String>,
    #[serde(default)]
    pub use_fal_with_opencode: bool,
    /// Optional explicit `fal.ai` API key (otherwise resolved from vault/env).
    /// Never serialized and always redacted in `Debug`.
    #[serde(default, skip_serializing)]
    pub fal_api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_command: Option<String>,
    #[serde(default)]
    pub custom_args: Vec<String>,
    #[serde(default)]
    pub extra_env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_context: Option<ProjectContextSummary>,
    #[serde(default = "default_true")]
    pub allow_openscreen_edits: bool,
}

impl fmt::Debug for AcpConnectRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AcpConnectRequest")
            .field("harness_id", &self.harness_id)
            .field("use_fal_with_opencode", &self.use_fal_with_opencode)
            .field(
                "fal_api_key",
                &self.fal_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("model_id", &self.model_id)
            .field("mode_id", &self.mode_id)
            .field("custom_command", &self.custom_command)
            .field("custom_args", &self.custom_args)
            .field("extra_env_keys", &self.extra_env.keys().collect::<Vec<_>>())
            .field("cwd", &self.cwd)
            .field("resume_session_id", &self.resume_session_id)
            .field("project_context", &self.project_context)
            .field("allow_openscreen_edits", &self.allow_openscreen_edits)
            .finish()
    }
}

/// Outcome returned by [`AcpChatController::connect`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpConnectOutcome {
    pub session_id: String,
    pub resumed: bool,
    pub agent_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_version: Option<String>,
    pub supports_system_prompt: bool,
    pub models: Vec<ModelOption>,
    pub modes: Vec<ModeOption>,
    pub auth_methods: Vec<AuthMethodInfo>,
    pub mcp_url: String,
}

/// Request payload for `os_app_acp_prompt_json` and structured prompt calls.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpPromptRequest {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_context: Option<ProjectContextSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_summary: Option<String>,
}

/// Single cross-platform ACP chat session orchestrator shared across Windows, macOS, and Linux.
pub struct AcpChatController {
    config_dir: PathBuf,
    live_mcp: AcpLiveMcpHandle,
    client: Option<AcpClientHandle>,
    event_rx: Mutex<Option<mpsc::Receiver<AcpEvent>>>,
    events: Arc<Mutex<VecDeque<AcpEvent>>>,
    session_id: Option<String>,
    active_harness_id: Option<HarnessId>,
    supports_system_prompt: bool,
    first_turn_sent: bool,
    init_result: Option<InitializeResult>,
    active_mcp_url: Option<String>,
}

impl AcpChatController {
    pub fn new(config_dir: PathBuf, live_mcp: AcpLiveMcpHandle) -> Self {
        Self {
            config_dir,
            live_mcp,
            client: None,
            event_rx: Mutex::new(None),
            events: Arc::new(Mutex::new(VecDeque::new())),
            session_id: None,
            active_harness_id: None,
            supports_system_prompt: false,
            first_turn_sent: false,
            init_result: None,
            active_mcp_url: None,
        }
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    pub fn is_connected(&self) -> bool {
        self.client.is_some() && self.session_id.is_some()
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn active_harness_id(&self) -> Option<HarnessId> {
        self.active_harness_id
    }

    pub fn init_result(&self) -> Option<&InitializeResult> {
        self.init_result.as_ref()
    }

    pub fn mcp_url(&self) -> Option<&str> {
        self.active_mcp_url.as_deref()
    }

    /// Child PID of the currently connected ACP agent process, if connected.
    pub fn child_pid(&self) -> Option<u32> {
        self.client.as_ref().map(AcpClientHandle::child_pid)
    }

    fn resolve_launch_spec(
        &self,
        req: &AcpConnectRequest,
        session_cwd: &Path,
    ) -> Result<(HarnessId, AcpLaunchSpec)> {
        let saved_cfg = load_acp_config(&self.config_dir);
        let raw_harness = req
            .harness_id
            .as_deref()
            .or(saved_cfg.harness_id.as_deref())
            .ok_or_else(|| {
                anyhow!("No ACP harness selected. Choose a harness in the Chat Setup Wizard first.")
            })?;
        let harness_id = parse_harness_id(raw_harness)
            .ok_or_else(|| anyhow!("Unknown ACP harness id `{raw_harness}`"))?;

        let search_env = SearchEnv::from_system(Some(self.config_dir.clone()));
        let sandbox = detect_app_sandbox_kind();
        let enriched_paths = build_enriched_search_paths(&search_env);

        let (command, args) = match harness_id {
            HarnessId::Custom => {
                let raw_cmd = req
                    .custom_command
                    .as_deref()
                    .or(saved_cfg.custom_command.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        anyhow!("Custom ACP harness requires a `customCommand` executable path")
                    })?;
                let custom_args = if !req.custom_args.is_empty() {
                    req.custom_args.clone()
                } else {
                    saved_cfg.custom_args.clone()
                };
                match detect_custom_harness(raw_cmd, custom_args, &search_env, sandbox) {
                    HarnessDetectionStatus::Ready { command, args, .. } => (command, args),
                    HarnessDetectionStatus::SandboxBlocked { reason, .. } => bail!(reason),
                    HarnessDetectionStatus::NotInstalled {
                        install_steps_for_os,
                        ..
                    } => bail!(
                        "Custom ACP command `{raw_cmd}` not found. {}",
                        install_steps_for_os.join(" ")
                    ),
                    HarnessDetectionStatus::MissingAdapter { missing_detail, .. } => {
                        bail!(missing_detail)
                    }
                }
            }
            HarnessId::OpenCode => {
                match detect_harness_with_env(HarnessId::OpenCode, &search_env, sandbox) {
                    HarnessDetectionStatus::Ready { command, args, .. } => (command, args),
                    other => {
                        if let Some(ref managed) = saved_cfg.managed_opencode_path {
                            let cand = PathBuf::from(managed.trim());
                            if !managed.trim().is_empty() && is_existing_file(&cand) {
                                (cand, vec!["acp".to_string()])
                            } else {
                                return Err(describe_unready_harness(HarnessId::OpenCode, other));
                            }
                        } else {
                            return Err(describe_unready_harness(HarnessId::OpenCode, other));
                        }
                    }
                }
            }
            other_id => match detect_harness_with_env(other_id, &search_env, sandbox) {
                HarnessDetectionStatus::Ready { command, args, .. } => (command, args),
                status => return Err(describe_unready_harness(other_id, status)),
            },
        };

        let mut spec = AcpLaunchSpec::new(harness_id, command, args);
        spec.cwd = Some(session_cwd.to_path_buf());
        spec.search_paths = enriched_paths;
        for (k, v) in &req.extra_env {
            spec.launch_env.set(k.clone(), v.clone());
        }

        if harness_id == HarnessId::OpenCode && req.use_fal_with_opencode {
            let fal_key = req
                .fal_api_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| self.live_mcp.resolve_fal_key())
                .ok_or_else(|| {
                    anyhow!("Missing fal.ai API key for OpenCode + fal.ai mode. Configure your fal.ai key in Settings first.")
                })?;
            let fal_cfg =
                prepare_opencode_fal_config(&self.config_dir, &fal_key, req.model_id.as_deref())?;
            spec.launch_env.merge(fal_cfg.launch_env);
        }

        Ok((harness_id, spec))
    }

    /// Connect to the requested ACP harness, auto-start the ephemeral Live MCP HTTP endpoint,
    /// run `initialize`, attach OpenScreen Live MCP via `session/load` or `session/new`,
    /// and optionally apply requested `model_id` / `mode_id`.
    pub fn connect(&mut self, req: AcpConnectRequest) -> Result<AcpConnectOutcome> {
        self.disconnect();

        let session_cwd = req
            .cwd
            .clone()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| self.config_dir.clone());
        let _ = fs::create_dir_all(&session_cwd);

        let (harness_id, launch_spec) = self.resolve_launch_spec(&req, &session_cwd)?;
        let (mcp_url, mcp_token) = self.live_mcp.ensure_endpoint()?;

        let (event_tx, event_rx) = mpsc::channel();
        let client = match AcpClientHandle::start(launch_spec, event_tx) {
            Ok(c) => c,
            Err(err) => {
                self.live_mcp.stop();
                return Err(err);
            }
        };

        let init = match client.initialize() {
            Ok(i) => i,
            Err(err) => {
                drop(client);
                self.live_mcp.stop();
                return Err(err);
            }
        };

        let mcp_spec = McpServerSpec::openscreen_http(mcp_url.clone(), mcp_token);
        let system_prompt = if init.supports_system_prompt {
            let fallback_ctx;
            let ctx_ref = match req.project_context.as_ref() {
                Some(ctx) => ctx,
                None => {
                    fallback_ctx = ProjectContextSummary::new(
                        "Current Project",
                        0.0,
                        0,
                        0,
                        req.allow_openscreen_edits,
                    );
                    &fallback_ctx
                }
            };
            Some(build_openscreen_system_prompt(ctx_ref))
        } else {
            None
        };

        let mut resumed = false;
        let session_id = if let Some(prev_id) = req
            .resume_session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if init.supports_load_session {
                match client.load_session(prev_id, &session_cwd, vec![mcp_spec.clone()]) {
                    Ok(true) => {
                        resumed = true;
                        prev_id.to_string()
                    }
                    Ok(false) => {
                        match client.new_session(&session_cwd, vec![mcp_spec], system_prompt) {
                            Ok(id) => id,
                            Err(err) => {
                                drop(client);
                                self.live_mcp.stop();
                                return Err(err);
                            }
                        }
                    }
                    Err(err) => {
                        drop(client);
                        self.live_mcp.stop();
                        return Err(err);
                    }
                }
            } else {
                match client.new_session(&session_cwd, vec![mcp_spec], system_prompt) {
                    Ok(id) => id,
                    Err(err) => {
                        drop(client);
                        self.live_mcp.stop();
                        return Err(err);
                    }
                }
            }
        } else {
            match client.new_session(&session_cwd, vec![mcp_spec], system_prompt) {
                Ok(id) => id,
                Err(err) => {
                    drop(client);
                    self.live_mcp.stop();
                    return Err(err);
                }
            }
        };

        // Pick up any models/modes discovered in `session/new`.
        let effective_init = client.initialize_result().unwrap_or(init);

        if let Some(mid) = req
            .model_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if effective_init.models.iter().any(|m| m.id == mid) {
                let _ = client.set_model(&session_id, mid);
            }
        }
        if let Some(mode) = req
            .mode_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if effective_init.modes.iter().any(|m| m.id == mode) {
                let _ = client.set_mode(&session_id, mode);
            }
        }

        let outcome = AcpConnectOutcome {
            session_id: session_id.clone(),
            resumed,
            agent_name: effective_init.agent_name.clone(),
            agent_version: effective_init.agent_version.clone(),
            supports_system_prompt: effective_init.supports_system_prompt,
            models: effective_init.models.clone(),
            modes: effective_init.modes.clone(),
            auth_methods: effective_init.auth_methods.clone(),
            mcp_url: mcp_url.clone(),
        };

        self.client = Some(client);
        if let Ok(mut rx_slot) = self.event_rx.lock() {
            *rx_slot = Some(event_rx);
        }
        self.session_id = Some(session_id);
        self.active_harness_id = Some(harness_id);
        self.supports_system_prompt = effective_init.supports_system_prompt;
        self.first_turn_sent = false;
        self.init_result = Some(effective_init);
        self.active_mcp_url = Some(mcp_url);

        Ok(outcome)
    }

    /// Send a user prompt turn non-blockingly.
    ///
    /// On the first turn of a session, prepends the concise OpenScreen Live MCP context
    /// header (via [`openscreen_acp::compose_prompt_text`]) and optional prior-session
    /// resume summary before streaming all updates into [`Self::poll_events`].
    pub fn send_prompt(
        &mut self,
        text: &str,
        project_context: Option<&ProjectContextSummary>,
        resume_summary: Option<&str>,
    ) -> Result<()> {
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| anyhow!("ACP session is not connected"))?;
        let session_id = self
            .session_id
            .as_deref()
            .ok_or_else(|| anyhow!("ACP session has no active sessionId"))?;

        let is_first_turn = !self.first_turn_sent;
        let body_with_resume = if is_first_turn {
            match resume_summary.map(str::trim).filter(|s| !s.is_empty()) {
                Some(summary) => format!("{summary}\n\n{text}"),
                None => text.to_string(),
            }
        } else {
            text.to_string()
        };

        let should_inject_context = is_first_turn
            && project_context
                .is_some_and(|ctx| !self.supports_system_prompt || ctx.always_inject_first_turn_header);
        let composed = compose_prompt_text(&body_with_resume, project_context, should_inject_context);

        // Pass `None` as `first_turn_context` so `AcpClientHandle` does not double-inject.
        client.send_prompt(session_id, &composed, None)?;
        self.first_turn_sent = true;
        Ok(())
    }

    /// Immediately send ACP `session/cancel` for any in-flight prompt turn.
    pub fn cancel(&self) -> Result<()> {
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| anyhow!("ACP session is not connected"))?;
        let session_id = self
            .session_id
            .as_deref()
            .ok_or_else(|| anyhow!("ACP session has no active sessionId"))?;
        client.cancel(session_id)
    }

    /// Reply to a pending agent `session/request_permission` prompt.
    pub fn respond_permission(
        &self,
        request_id: &str,
        option_id: Option<&str>,
        allow: bool,
    ) -> Result<()> {
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| anyhow!("ACP session is not connected"))?;
        client.respond_permission(request_id, option_id, allow)
    }

    /// Switch the active model for the current ACP session (`session/set_model`).
    pub fn set_model(&self, model_id: &str) -> Result<()> {
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| anyhow!("ACP session is not connected"))?;
        let session_id = self
            .session_id
            .as_deref()
            .ok_or_else(|| anyhow!("ACP session has no active sessionId"))?;
        client.set_model(session_id, model_id)
    }

    /// Switch the active mode for the current ACP session (`session/set_mode`).
    pub fn set_mode(&self, mode_id: &str) -> Result<()> {
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| anyhow!("ACP session is not connected"))?;
        let session_id = self
            .session_id
            .as_deref()
            .ok_or_else(|| anyhow!("ACP session has no active sessionId"))?;
        client.set_mode(session_id, mode_id)
    }

    /// Drain all queued normalized [`AcpEvent`] items in strict FIFO order.
    pub fn poll_events(&self) -> Vec<AcpEvent> {
        let mut queue = match self.events.lock() {
            Ok(g) => g,
            Err(_) => return Vec::new(),
        };
        if let Ok(rx_guard) = self.event_rx.lock() {
            if let Some(ref rx) = *rx_guard {
                while let Ok(ev) = rx.try_recv() {
                    queue.push_back(ev);
                }
            }
        }
        queue.drain(..).collect()
    }

    /// Cleanly shut down the ACP child process, join background reader threads,
    /// and stop the dedicated ephemeral Live MCP HTTP server.
    pub fn disconnect(&mut self) {
        if let Some(client) = self.client.take() {
            client.shutdown();
        }
        if let Ok(mut rx_guard) = self.event_rx.lock() {
            if let Some(rx) = rx_guard.take() {
                if let Ok(mut queue) = self.events.lock() {
                    while let Ok(ev) = rx.try_recv() {
                        queue.push_back(ev);
                    }
                    queue.clear();
                }
            }
        }
        self.session_id = None;
        self.active_harness_id = None;
        self.supports_system_prompt = false;
        self.first_turn_sent = false;
        self.init_result = None;
        self.active_mcp_url = None;
        self.live_mcp.stop();
    }
}

impl Drop for AcpChatController {
    fn drop(&mut self) {
        self.disconnect();
    }
}

fn describe_unready_harness(id: HarnessId, status: HarnessDetectionStatus) -> anyhow::Error {
    match status {
        HarnessDetectionStatus::MissingAdapter {
            missing_detail,
            install_hint,
            ..
        } => anyhow!(
            "{} is missing its ACP adapter: {missing_detail} {install_hint}",
            id.display_name()
        ),
        HarnessDetectionStatus::SandboxBlocked { reason, .. } => anyhow!(reason),
        HarnessDetectionStatus::NotInstalled {
            install_steps_for_os,
            ..
        } => anyhow!(
            "{} is not installed. {}",
            id.display_name(),
            install_steps_for_os.join(" ")
        ),
        HarnessDetectionStatus::Ready { .. } => {
            anyhow!("{} failed to resolve", id.display_name())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::store::next_unique_id;

    #[test]
    fn acp_config_roundtrip_and_default_when_missing() {
        let dir = std::env::temp_dir().join(format!("os_acp_cfg_{}", next_unique_id("c")));
        fs::create_dir_all(&dir).unwrap();

        let empty = load_acp_config(&dir);
        assert_eq!(empty, AcpHarnessConfig::default());
        assert_eq!(empty.harness_id, None);

        let cfg = AcpHarnessConfig {
            harness_id: Some("opencode".into()),
            use_fal_with_opencode: true,
            model_id: Some("google/gemini-4-hydrogen".into()),
            mode_id: Some("edit".into()),
            custom_command: None,
            custom_args: Vec::new(),
            managed_opencode_path: Some("/tmp/tools/opencode/opencode".into()),
            allow_openscreen_edits: true,
        };
        save_acp_config(&dir, &cfg).unwrap();

        let loaded = load_acp_config(&dir);
        assert_eq!(loaded, cfg);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_harness_id_handles_all_aliases() {
        assert_eq!(parse_harness_id("opencode"), Some(HarnessId::OpenCode));
        assert_eq!(parse_harness_id("openCode"), Some(HarnessId::OpenCode));
        assert_eq!(parse_harness_id("claude-code"), Some(HarnessId::ClaudeCode));
        assert_eq!(parse_harness_id("claudeCode"), Some(HarnessId::ClaudeCode));
        assert_eq!(parse_harness_id("codex"), Some(HarnessId::Codex));
        assert_eq!(parse_harness_id("antigravity"), Some(HarnessId::Antigravity));
        assert_eq!(parse_harness_id("deepseek"), Some(HarnessId::DeepSeekHarness));
        assert_eq!(
            parse_harness_id("deepseek-harness"),
            Some(HarnessId::DeepSeekHarness)
        );
        assert_eq!(parse_harness_id("custom"), Some(HarnessId::Custom));
        assert_eq!(parse_harness_id("unknown-agent"), None);
    }

    #[test]
    fn detect_harnesses_for_app_respects_managed_opencode_path_and_fal_flag() {
        let dir = std::env::temp_dir().join(format!("os_acp_det_{}", next_unique_id("d")));
        fs::create_dir_all(&dir).unwrap();

        let fake_bin = dir.join(if cfg!(windows) {
            "opencode-managed.exe"
        } else {
            "opencode-managed"
        });
        fs::write(&fake_bin, b"stub").unwrap();

        save_acp_config(
            &dir,
            &AcpHarnessConfig {
                harness_id: Some("opencode".into()),
                managed_opencode_path: Some(fake_bin.to_string_lossy().into_owned()),
                ..Default::default()
            },
        )
        .unwrap();

        let snap = detect_harnesses_for_app(&dir, true);
        assert!(snap.has_fal_key);
        assert_eq!(snap.harnesses.len(), HarnessId::ALL_BUILTIN.len() + 1);

        let oc = snap
            .harnesses
            .iter()
            .find(|h| h.id == "opencode")
            .expect("opencode entry");
        assert!(oc.supports_fal_option);
        assert!(oc.supports_managed_install);
        assert_eq!(oc.login_command.as_deref(), Some("opencode auth login"));
        assert!(
            matches!(oc.status, HarnessDetectionStatus::Ready { .. }),
            "expected OpenCode Ready via managed_opencode_path, got {:?}",
            oc.status
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_checksums_txt_extracts_matching_sha256_and_verifies() {
        let sample = "\
ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  opencode-windows-x64.zip\n\
e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 *./opencode-linux-x64.tar.gz\n";
        let win_hash = parse_checksums_txt_for_asset(sample, "opencode-windows-x64.zip").unwrap();
        assert!(verify_sha256_hex(b"abc", &win_hash).unwrap());
        assert!(!verify_sha256_hex(b"tampered", &win_hash).unwrap());

        let lin_hash =
            parse_checksums_txt_for_asset(sample, "opencode-linux-x64.tar.gz").unwrap();
        assert!(verify_sha256_hex(b"", &lin_hash).unwrap());
        assert!(parse_checksums_txt_for_asset(sample, "nonexistent.zip").is_none());
    }

    #[test]
    fn connect_request_debug_redacts_fal_api_key() {
        let req = AcpConnectRequest {
            harness_id: Some("opencode".into()),
            use_fal_with_opencode: true,
            fal_api_key: Some("fal_super_secret_do_not_log_999".into()),
            ..Default::default()
        };
        let dbg = format!("{req:?}");
        assert!(!dbg.contains("fal_super_secret_do_not_log_999"));
        assert!(dbg.contains("[REDACTED]"));
    }

    /// Minimal valid uncompressed (STORE, method 0) ZIP archive containing one file.
    fn build_stored_zip(entry_name: &str, data: &[u8]) -> Vec<u8> {
        // Standard IEEE 802.3 CRC-32.
        let mut crc: u32 = 0xffff_ffff;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if (crc & 1) != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        let crc = !crc;
        let name_bytes = entry_name.as_bytes();
        let name_len = name_bytes.len() as u16;
        let data_len = data.len() as u32;

        let mut out = Vec::new();
        // Local file header.
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method = STORE
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        let cd_offset = out.len() as u32;
        // Central directory header.
        out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version made by
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method = STORE
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out.extend_from_slice(&0u16.to_le_bytes()); // disk start
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // local header offset
        out.extend_from_slice(name_bytes);

        let cd_size = (out.len() as u32) - cd_offset;
        // End of central directory.
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // disk num
        out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
        out.extend_from_slice(&1u16.to_le_bytes()); // entries on disk
        out.extend_from_slice(&1u16.to_le_bytes()); // total entries
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out
    }

    #[test]
    fn extract_archive_and_locate_opencode_binary_end_to_end() {
        let dir = std::env::temp_dir().join(format!("os_acp_arc_{}", next_unique_id("z")));
        fs::create_dir_all(&dir).unwrap();

        let bin_name = if cfg!(windows) {
            "opencode.exe"
        } else {
            "opencode"
        };
        let payload = b"#!/bin/sh\necho opencode-smoke\n";

        // Test `.zip` extraction (used on Windows and macOS, plus Linux when `unzip` is present).
        let should_test_zip = cfg!(any(windows, target_os = "macos"))
            || Command::new("unzip")
                .arg("-v")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
        if should_test_zip {
            let zip_bytes = build_stored_zip(bin_name, payload);
            let zip_path = dir.join("opencode-test.zip");
            fs::write(&zip_path, &zip_bytes).unwrap();

            let extract_dir = dir.join("extracted-zip");
            extract_archive_to_dir(&zip_path, "zip", &extract_dir).unwrap();
            let found =
                find_extracted_binary(&extract_dir, bin_name).expect("extracted zip binary");
            assert_eq!(fs::read(&found).unwrap(), payload);
        }

        // Test `.tar.gz` extraction (used on Linux, and supported on all OSes with `tar`).
        let src_dir = dir.join("src-tar");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join(bin_name), payload).unwrap();
        let tgz_path = dir.join("opencode-test.tar.gz");
        let tar_pack = Command::new("tar")
            .arg("-czf")
            .arg(&tgz_path)
            .arg("-C")
            .arg(&src_dir)
            .arg(bin_name)
            .stdin(Stdio::null())
            .output();
        if let Ok(out) = tar_pack {
            if out.status.success() {
                let extract_dir = dir.join("extracted-tgz");
                extract_archive_to_dir(&tgz_path, "tar.gz", &extract_dir).unwrap();
                let found = find_extracted_binary(&extract_dir, bin_name)
                    .expect("extracted tar.gz binary");
                assert_eq!(fs::read(&found).unwrap(), payload);
            }
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "live network check against anomalyco/opencode GitHub release SHA256SUMS"]
    fn live_opencode_sha256sums_smoke() {
        for (os, arch) in [
            (TargetOs::Windows, "x86_64"),
            (TargetOs::Windows, "aarch64"),
            (TargetOs::MacOs, "aarch64"),
            (TargetOs::MacOs, "x86_64"),
            (TargetOs::Linux, "x86_64"),
            (TargetOs::Linux, "aarch64"),
        ] {
            let spec = opencode_managed_install_spec(os, arch).unwrap();
            let asset = spec.download_url.rsplit('/').next().unwrap();
            let sha = resolve_checksum_from_spec(&spec, asset, |url| {
                crate::updater::fetch_url_bytes(url, 20)
            })
            .unwrap_or_else(|e| panic!("failed resolving SHA256SUMS for {asset}: {e:#}"));
            assert_eq!(sha.len(), 64, "invalid sha256 length for {asset}: {sha}");
            assert!(sha.chars().all(|c| c.is_ascii_hexdigit()));
            println!("LIVE OK: {asset} -> {sha}");
        }
    }
}
