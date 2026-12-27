//! ACP harness catalog, cross-platform enriched PATH detection, Node/adapter
//! diagnostics, sandbox awareness, isolated OpenCode + `fal.ai` configuration,
//! ACP Registry parsing, and OpenScreen context injection.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// Default ACP Registry URL (opt-in fetch only, never contacted automatically).
pub const ACP_REGISTRY_URL: &str =
    "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// Canonical `fal.ai` OpenRouter OpenAI-compatible base URL.
pub const FAL_OPENROUTER_BASE_URL: &str = "https://fal.run/openrouter/router/openai/v1";

/// Curated tool-capable model entry routed via `fal.ai`'s OpenRouter endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FalModelSpec {
    pub id: &'static str,
    pub label: &'static str,
}

/// Curated tool-capable model catalog on `fal.ai` matching OpenScreen's
/// canonical `FAL_LLM_DEFAULT_MODELS` in `openscreen-app`.
pub const FAL_LLM_DEFAULT_MODELS: &[FalModelSpec] = &[
    FalModelSpec {
        id: "google/gemini-4-hydrogen",
        label: "Gemini 4 Hydrogen",
    },
    FalModelSpec {
        id: "google/gemini-4-neon",
        label: "Gemini 4 Neon",
    },
    FalModelSpec {
        id: "google/gemini-4-carbon",
        label: "Gemini 4 Carbon",
    },
    FalModelSpec {
        id: "google/gemini-3.8-flash",
        label: "Gemini 3.8 Flash",
    },
    FalModelSpec {
        id: "anthropic/claude-opus-5.5",
        label: "Claude Opus 5.5",
    },
    FalModelSpec {
        id: "anthropic/claude-sonnet-5.5",
        label: "Claude Sonnet 5.5",
    },
    FalModelSpec {
        id: "anthropic/claude-haiku-5.5",
        label: "Claude Haiku 5.5",
    },
    FalModelSpec {
        id: "openai/gpt-5.6-sol",
        label: "GPT-5.6 Sol",
    },
    FalModelSpec {
        id: "openai/gpt-5.6-luna",
        label: "GPT-5.6 Luna",
    },
    FalModelSpec {
        id: "openai/gpt-5.5",
        label: "GPT-5.5",
    },
];

// ---------------------------------------------------------------------------
// Secret wrapper & launch environment
// ---------------------------------------------------------------------------

/// Secret string wrapper that NEVER exposes its value in `Debug` or `Display`
/// and intentionally does NOT implement `Serialize`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Expose the raw secret strictly for child-process environment injection
    /// or log-redaction matching.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Environment overrides passed to a spawned ACP agent child process.
///
/// Secrets (such as `FAL_KEY`) live in a dedicated map whose values are always
/// masked as `[REDACTED]` in `Debug` output.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LaunchEnv {
    pub env_vars: BTreeMap<String, String>,
    secret_env_vars: BTreeMap<String, SecretString>,
}

impl LaunchEnv {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) -> &mut Self {
        self.env_vars.insert(key.into(), value.into());
        self
    }

    pub fn set_secret(&mut self, key: impl Into<String>, value: impl Into<String>) -> &mut Self {
        self.secret_env_vars
            .insert(key.into(), SecretString::new(value));
        self
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.env_vars.get(key).map(String::as_str)
    }

    pub fn has_secret(&self, key: &str) -> bool {
        self.secret_env_vars.contains_key(key)
    }

    pub fn secrets_iter(&self) -> impl Iterator<Item = (&str, &SecretString)> {
        self.secret_env_vars.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub fn secret_values(&self) -> Vec<String> {
        self.secret_env_vars
            .values()
            .filter(|s| !s.is_empty())
            .map(|s| s.expose().to_string())
            .collect()
    }

    /// Merge another `LaunchEnv` into `self` (incoming keys win).
    pub fn merge(&mut self, other: LaunchEnv) {
        self.env_vars.extend(other.env_vars);
        self.secret_env_vars.extend(other.secret_env_vars);
    }
}

impl fmt::Debug for LaunchEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_secrets: BTreeMap<&str, &str> = self
            .secret_env_vars
            .keys()
            .map(|k| (k.as_str(), "[REDACTED]"))
            .collect();
        f.debug_struct("LaunchEnv")
            .field("env_vars", &self.env_vars)
            .field("secret_env_vars", &redacted_secrets)
            .finish()
    }
}

/// Complete launch specification passed to [`crate::client::AcpClientHandle::start`].
#[derive(Debug, Clone)]
pub struct AcpLaunchSpec {
    pub harness_id: HarnessId,
    pub command: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub launch_env: LaunchEnv,
    pub search_paths: Vec<PathBuf>,
}

impl AcpLaunchSpec {
    pub fn new(harness_id: HarnessId, command: impl Into<PathBuf>, args: Vec<String>) -> Self {
        Self {
            harness_id,
            command: command.into(),
            args,
            cwd: None,
            launch_env: LaunchEnv::new(),
            search_paths: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Target OS, Sandbox awareness, & Harness Catalog
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TargetOs {
    Windows,
    MacOs,
    Linux,
}

impl TargetOs {
    pub fn current() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Self::Linux
        }
    }

    fn path_separator(self) -> char {
        match self {
            Self::Windows => ';',
            Self::MacOs | Self::Linux => ':',
        }
    }
}

/// Runtime container/sandbox confinement detected for the current OpenScreen process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SandboxKind {
    None,
    Flatpak,
    Snap,
    MacAppSandbox,
    WindowsStore,
}

impl SandboxKind {
    /// True when host CLI binaries installed outside OpenScreen's own data dir
    /// cannot be spawned directly from inside this sandbox.
    pub fn blocks_host_harnesses(self) -> bool {
        matches!(self, Self::Flatpak | Self::Snap | Self::MacAppSandbox)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Unsandboxed",
            Self::Flatpak => "Flatpak",
            Self::Snap => "Snap",
            Self::MacAppSandbox => "macOS App Sandbox",
            Self::WindowsStore => "Microsoft Store",
        }
    }
}

/// Pure, testable sandbox detector driven by injected environment lookup.
pub fn detect_sandbox_kind_from_env<F>(
    get_env: F,
    flatpak_info_exists: bool,
    target_os: TargetOs,
) -> SandboxKind
where
    F: Fn(&str) -> Option<String>,
{
    match target_os {
        TargetOs::Linux => {
            if get_env("FLATPAK_ID").is_some_and(|v| !v.is_empty()) || flatpak_info_exists {
                SandboxKind::Flatpak
            } else if get_env("SNAP").is_some_and(|v| !v.is_empty())
                || get_env("SNAP_NAME").is_some_and(|v| !v.is_empty())
            {
                SandboxKind::Snap
            } else {
                SandboxKind::None
            }
        }
        TargetOs::MacOs => {
            if get_env("APP_SANDBOX_CONTAINER_ID").is_some_and(|v| !v.is_empty()) {
                SandboxKind::MacAppSandbox
            } else {
                SandboxKind::None
            }
        }
        TargetOs::Windows => {
            if get_env("PACKAGE_FAMILY_NAME").is_some_and(|v| !v.is_empty()) {
                SandboxKind::WindowsStore
            } else {
                SandboxKind::None
            }
        }
    }
}

/// Detect whether the running OpenScreen process is confined inside a sandbox.
pub fn detect_sandbox_kind() -> SandboxKind {
    let os = TargetOs::current();
    let flatpak_info_exists = os == TargetOs::Linux && Path::new("/.flatpak-info").exists();
    let detected = detect_sandbox_kind_from_env(|k| std::env::var(k).ok(), flatpak_info_exists, os);
    if detected != SandboxKind::None {
        return detected;
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(exe) = std::env::current_exe() {
            let lower = exe.to_string_lossy().to_ascii_lowercase();
            if lower.contains("\\windowsapps\\") {
                return SandboxKind::WindowsStore;
            }
        }
    }
    SandboxKind::None
}

/// Supported ACP chat harnesses in OpenScreen's unified Chat Wizard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HarnessId {
    OpenCode,
    ClaudeCode,
    Codex,
    Antigravity,
    DeepSeekHarness,
    Custom,
}

impl HarnessId {
    pub const ALL_BUILTIN: &'static [HarnessId] = &[
        HarnessId::OpenCode,
        HarnessId::ClaudeCode,
        HarnessId::Codex,
        HarnessId::Antigravity,
        HarnessId::DeepSeekHarness,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenCode => "opencode",
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::DeepSeekHarness => "deepseek-harness",
            Self::Custom => "custom",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::OpenCode => "OpenCode",
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity (agy)",
            Self::DeepSeekHarness => "DeepSeek Harness (dsh)",
            Self::Custom => "Custom ACP Agent",
        }
    }

    /// Official interactive CLI command users run to sign in to this harness.
    /// OpenScreen never reads or bypasses third-party OAuth tokens directly.
    pub fn official_login_command(self) -> Option<&'static str> {
        match self {
            Self::OpenCode => Some("opencode auth login"),
            Self::ClaudeCode => Some("claude login"),
            Self::Codex => Some("codex login"),
            Self::Antigravity => Some("agy login"),
            Self::DeepSeekHarness => Some("dsh login"),
            Self::Custom => None,
        }
    }

    pub fn metadata(self, os: TargetOs) -> HarnessMetadata {
        match self {
            Self::OpenCode => HarnessMetadata {
                id: self,
                display_name: self.display_name(),
                tagline: "Zero-Node native ACP agent with 1-click fal.ai key support",
                requires_node_for_adapter: false,
                supports_fal_direct: true,
                supports_managed_download: true,
                official_login_command: self.official_login_command(),
                install_steps: install_steps_for_harness(self, os),
            },
            Self::ClaudeCode => HarnessMetadata {
                id: self,
                display_name: self.display_name(),
                tagline: "Anthropic Claude Code via ACP adapter",
                requires_node_for_adapter: true,
                supports_fal_direct: false,
                supports_managed_download: false,
                official_login_command: self.official_login_command(),
                install_steps: install_steps_for_harness(self, os),
            },
            Self::Codex => HarnessMetadata {
                id: self,
                display_name: self.display_name(),
                tagline: "OpenAI Codex CLI via ACP adapter",
                requires_node_for_adapter: true,
                supports_fal_direct: false,
                supports_managed_download: false,
                official_login_command: self.official_login_command(),
                install_steps: install_steps_for_harness(self, os),
            },
            Self::Antigravity => HarnessMetadata {
                id: self,
                display_name: self.display_name(),
                tagline: "Google Antigravity CLI (`agy acp`)",
                requires_node_for_adapter: false,
                supports_fal_direct: false,
                supports_managed_download: false,
                official_login_command: self.official_login_command(),
                install_steps: install_steps_for_harness(self, os),
            },
            Self::DeepSeekHarness => HarnessMetadata {
                id: self,
                display_name: self.display_name(),
                tagline: "DeepSeek Harness (`dsh --profile acp`)",
                requires_node_for_adapter: false,
                supports_fal_direct: false,
                supports_managed_download: false,
                official_login_command: self.official_login_command(),
                install_steps: install_steps_for_harness(self, os),
            },
            Self::Custom => HarnessMetadata {
                id: self,
                display_name: self.display_name(),
                tagline: "Bring any ACP-compatible stdio binary or ACP Registry agent",
                requires_node_for_adapter: false,
                supports_fal_direct: false,
                supports_managed_download: false,
                official_login_command: None,
                install_steps: install_steps_for_harness(self, os),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessMetadata {
    pub id: HarnessId,
    pub display_name: &'static str,
    pub tagline: &'static str,
    pub requires_node_for_adapter: bool,
    pub supports_fal_direct: bool,
    pub supports_managed_download: bool,
    pub official_login_command: Option<&'static str>,
    pub install_steps: Vec<String>,
}

fn install_steps_for_harness(harness: HarnessId, os: TargetOs) -> Vec<String> {
    match harness {
        HarnessId::OpenCode => match os {
            TargetOs::Windows => vec![
                "Click 'Install OpenCode' in OpenScreen (managed binary, no Node.js required)."
                    .to_string(),
                "Or install manually: winget install SST.opencode".to_string(),
            ],
            TargetOs::MacOs => vec![
                "Click 'Install OpenCode' in OpenScreen (managed binary, no Node.js required)."
                    .to_string(),
                "Or install manually: brew install anomalyco/tap/opencode".to_string(),
            ],
            TargetOs::Linux => vec![
                "Click 'Install OpenCode' in OpenScreen (managed binary, no Node.js required)."
                    .to_string(),
                "Or install manually: curl -fsSL https://opencode.ai/install | bash".to_string(),
            ],
        },
        HarnessId::ClaudeCode => match os {
            TargetOs::Windows => vec![
                "Install Claude Code: irm https://claude.ai/install.ps1 | iex".to_string(),
                "Install ACP adapter (or Node.js 20+ for npx): npm install -g @agentclientprotocol/claude-agent-acp".to_string(),
                "Authenticate once in terminal: claude login".to_string(),
            ],
            TargetOs::MacOs | TargetOs::Linux => vec![
                "Install Claude Code: curl -fsSL https://claude.ai/install.sh | bash".to_string(),
                "Install ACP adapter (or Node.js 20+ for npx): npm install -g @agentclientprotocol/claude-agent-acp".to_string(),
                "Authenticate once in terminal: claude login".to_string(),
            ],
        },
        HarnessId::Codex => vec![
            "Install Codex CLI: npm install -g @openai/codex".to_string(),
            "Install ACP adapter (or ensure Node.js/npx is on PATH): npm install -g @agentclientprotocol/codex-acp".to_string(),
            "Authenticate once in terminal: codex login".to_string(),
        ],
        HarnessId::Antigravity => vec![
            "Install the Antigravity CLI (`agy`) and ensure it is on PATH.".to_string(),
            "Authenticate once in terminal: agy login".to_string(),
        ],
        HarnessId::DeepSeekHarness => vec![
            "Install DeepSeek Harness (`dsh`) and ensure it is on PATH.".to_string(),
            "Configure your provider or run `dsh login`.".to_string(),
        ],
        HarnessId::Custom => vec![
            "Specify any ACP-compatible executable path and arguments, or pick one from the ACP Registry.".to_string(),
        ],
    }
}

// ---------------------------------------------------------------------------
// Cross-platform enriched PATH resolution
// ---------------------------------------------------------------------------

/// Input environment snapshot for deterministic, testable PATH enrichment.
#[derive(Debug, Clone)]
pub struct SearchEnv {
    pub os: TargetOs,
    pub home_dir: Option<PathBuf>,
    pub config_dir: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
    pub app_data: Option<PathBuf>,
    pub program_files: Option<PathBuf>,
    pub nvm_home: Option<PathBuf>,
    pub nvm_symlink: Option<PathBuf>,
    pub xdg_data_home: Option<PathBuf>,
    pub current_path: Option<String>,
}

impl SearchEnv {
    pub fn from_system(config_dir: Option<PathBuf>) -> Self {
        let os = TargetOs::current();
        let home_dir = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        Self {
            os,
            home_dir,
            config_dir,
            local_app_data: std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
            app_data: std::env::var_os("APPDATA").map(PathBuf::from),
            program_files: std::env::var_os("ProgramFiles").map(PathBuf::from),
            nvm_home: std::env::var_os("NVM_HOME").map(PathBuf::from),
            nvm_symlink: std::env::var_os("NVM_SYMLINK").map(PathBuf::from),
            xdg_data_home: std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
            current_path: std::env::var("PATH").ok(),
        }
    }

    /// Directories inside OpenScreen's own managed tools folder (safe even inside sandboxes).
    pub fn managed_tool_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(cfg) = &self.config_dir {
            dirs.push(cfg.join("tools").join("opencode"));
            dirs.push(cfg.join("tools").join("bin"));
            dirs.push(cfg.join("tools"));
        }
        match self.os {
            TargetOs::Windows => {
                if let Some(lad) = &self.local_app_data {
                    dirs.push(lad.join("OpenScreen").join("tools").join("opencode"));
                    dirs.push(lad.join("OpenScreen").join("tools"));
                }
            }
            TargetOs::Linux => {
                let data_root = self.xdg_data_home.clone().or_else(|| {
                    self.home_dir
                        .as_ref()
                        .map(|h| h.join(".local").join("share"))
                });
                if let Some(root) = data_root {
                    dirs.push(root.join("openscreen").join("tools").join("opencode"));
                    dirs.push(root.join("openscreen").join("tools"));
                }
            }
            TargetOs::MacOs => {}
        }
        dedup_paths(dirs)
    }
}

fn parse_semver_tuple(name: &str) -> Option<(u64, u64, u64)> {
    let trimmed = name.trim().trim_start_matches(['v', 'V']);
    let mut parts = trimmed.split(['.', '-', '+']);
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let patch = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    Some((major, minor, patch))
}

fn collect_semver_subdirs(parent: &Path, tail: &[&str]) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut versioned: Vec<((u64, u64, u64), PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if let Some(ver) = parse_semver_tuple(&name) {
            let mut full = path;
            for seg in tail {
                full = full.join(seg);
            }
            if full.is_dir() {
                versioned.push((ver, full));
            }
        }
    }
    // Newest semver first.
    versioned.sort_by_key(|a| std::cmp::Reverse(a.0));
    versioned.into_iter().map(|(_, p)| p).collect()
}

fn collect_immediate_subdirs(parent: &Path, include_nested_bin: bool) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    for dir in dirs {
        if include_nested_bin {
            let bin = dir.join("bin");
            if bin.is_dir() {
                out.push(bin);
            }
        }
        out.push(dir);
    }
    out
}

fn dedup_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for p in paths {
        if p.as_os_str().is_empty() {
            continue;
        }
        let key = p.to_string_lossy().to_string();
        if seen.insert(key) {
            out.push(p);
        }
    }
    out
}

fn split_path_var(raw: &str, os: TargetOs) -> Vec<PathBuf> {
    let sep = os.path_separator();
    raw.split(sep)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Build an enriched, deduplicated search path list covering GUI-launched
/// macOS, Windows, and Linux environments (Homebrew, nvm, fnm, volta, asdf,
/// mise, npm global, cargo, opencode, and OpenScreen managed tools).
pub fn build_enriched_search_paths(env: &SearchEnv) -> Vec<PathBuf> {
    let mut paths = Vec::new();

    // 1. OpenScreen's own managed tool directories always take highest priority.
    paths.extend(env.managed_tool_dirs());

    match env.os {
        TargetOs::MacOs => {
            paths.push(PathBuf::from("/opt/homebrew/bin"));
            paths.push(PathBuf::from("/usr/local/bin"));
            if let Some(home) = &env.home_dir {
                paths.push(home.join(".local").join("bin"));
                paths.push(home.join(".cargo").join("bin"));
                paths.push(home.join(".opencode").join("bin"));
                paths.push(home.join(".volta").join("bin"));
                paths.push(home.join(".asdf").join("shims"));
                paths.push(home.join(".mise").join("shims"));
                paths.extend(collect_semver_subdirs(
                    &home.join(".nvm").join("versions").join("node"),
                    &["bin"],
                ));
                paths.extend(collect_semver_subdirs(
                    &home.join(".fnm").join("node-versions"),
                    &["installation", "bin"],
                ));
            }
        }
        TargetOs::Windows => {
            if let Some(home) = &env.home_dir {
                paths.push(home.join(".opencode").join("bin"));
                paths.push(home.join(".local").join("bin"));
                paths.push(home.join(".cargo").join("bin"));
                paths.push(home.join(".volta").join("bin"));
            }
            if let Some(lad) = &env.local_app_data {
                paths.push(lad.join("agy").join("bin"));
                paths.extend(collect_immediate_subdirs(
                    &lad.join("fnm_multishells"),
                    false,
                ));
            }
            if let Some(ad) = &env.app_data {
                paths.push(ad.join("npm"));
                paths.extend(collect_semver_subdirs(&ad.join("nvm"), &[]));
                paths.extend(collect_semver_subdirs(
                    &ad.join("fnm").join("node-versions"),
                    &["installation"],
                ));
            }
            if let Some(nvm_sym) = &env.nvm_symlink {
                paths.push(nvm_sym.clone());
            }
            if let Some(nvm_home) = &env.nvm_home {
                paths.extend(collect_semver_subdirs(nvm_home, &[]));
            }
            if let Some(pf) = &env.program_files {
                paths.push(pf.join("nodejs"));
            }
            // Keep `%LOCALAPPDATA%\Programs\*` last so desktop GUI apps (such as
            // `@opencode-aidesktop\opencode.exe`) never shadow real CLI binaries.
            if let Some(lad) = &env.local_app_data {
                paths.extend(collect_immediate_subdirs(&lad.join("Programs"), true));
            }
        }
        TargetOs::Linux => {
            if let Some(home) = &env.home_dir {
                paths.push(home.join(".local").join("bin"));
                paths.push(home.join(".cargo").join("bin"));
                paths.push(home.join(".opencode").join("bin"));
                paths.push(home.join(".volta").join("bin"));
                paths.push(home.join(".asdf").join("shims"));
                paths.push(home.join(".mise").join("shims"));
                paths.extend(collect_semver_subdirs(
                    &home.join(".nvm").join("versions").join("node"),
                    &["bin"],
                ));
                paths.extend(collect_semver_subdirs(
                    &home.join(".fnm").join("node-versions"),
                    &["installation", "bin"],
                ));
            }
            paths.push(PathBuf::from("/usr/local/bin"));
            paths.push(PathBuf::from("/usr/bin"));
        }
    }

    // Append existing PATH entries last so version managers / managed tools stay prioritized
    // while keeping system directories reachable.
    if let Some(raw_path) = &env.current_path {
        paths.extend(split_path_var(raw_path, env.os));
    }

    dedup_paths(paths)
}

/// Join search paths into an OS-appropriate `PATH` environment value.
pub fn join_search_paths(paths: &[PathBuf]) -> Option<OsString> {
    if paths.is_empty() {
        return None;
    }
    std::env::join_paths(paths).ok()
}

fn is_candidate_executable(path: &Path, target_os: TargetOs) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        if target_os != TargetOs::Windows {
            use std::os::unix::fs::PermissionsExt;
            return meta.permissions().mode() & 0o111 != 0;
        }
    }
    let _ = target_os;
    true
}

/// Resolve an executable name inside `search_paths`, honoring Windows
/// `.exe` / `.cmd` / `.bat` precedence so npm `.cmd` shims win over POSIX shims.
pub fn resolve_binary_in_paths(
    name: &str,
    search_paths: &[PathBuf],
    os: TargetOs,
) -> Option<PathBuf> {
    let direct = Path::new(name);
    if direct.components().count() > 1 {
        if is_candidate_executable(direct, os) {
            return Some(direct.to_path_buf());
        }
        return None;
    }

    let candidates: Vec<String> = match os {
        TargetOs::Windows => {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".exe") || lower.ends_with(".cmd") || lower.ends_with(".bat") {
                vec![name.to_string()]
            } else {
                vec![
                    format!("{name}.exe"),
                    format!("{name}.cmd"),
                    format!("{name}.bat"),
                    name.to_string(),
                ]
            }
        }
        TargetOs::MacOs | TargetOs::Linux => vec![name.to_string()],
    };

    for dir in search_paths {
        for cand in &candidates {
            let full = dir.join(cand);
            if is_candidate_executable(&full, os) {
                return Some(full);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Granular detection state & Wizard diagnostics
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DetectionSource {
    ManagedInstall,
    NativeBinary,
    NpxAdapter,
    CustomPath,
}

/// Granular per-harness readiness diagnosis surfaced in the Chat Setup Wizard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum HarnessDetectionStatus {
    #[serde(rename_all = "camelCase")]
    Ready {
        command: PathBuf,
        args: Vec<String>,
        resolved_path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        adapter_path: Option<PathBuf>,
        source: DetectionSource,
    },
    #[serde(rename_all = "camelCase")]
    MissingAdapter {
        agent_binary_path: PathBuf,
        missing_detail: String,
        install_hint: String,
    },
    #[serde(rename_all = "camelCase")]
    NotInstalled {
        install_steps_for_os: Vec<String>,
        supports_managed_download: bool,
    },
    #[serde(rename_all = "camelCase")]
    SandboxBlocked {
        reason: String,
        suggest_external_mcp_http: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessDetectionReport {
    pub harness: HarnessMetadata,
    pub detection: HarnessDetectionStatus,
    pub sandbox: SandboxKind,
}

fn detect_node_adapter_harness(
    harness: HarnessId,
    cli_bin: &str,
    native_adapter_bin: &str,
    npx_package: &str,
    search_paths: &[PathBuf],
    os: TargetOs,
) -> HarnessDetectionStatus {
    let cli_path = resolve_binary_in_paths(cli_bin, search_paths, os);
    let native_adapter = resolve_binary_in_paths(native_adapter_bin, search_paths, os);

    if let Some(adapter) = native_adapter {
        return HarnessDetectionStatus::Ready {
            command: adapter.clone(),
            args: Vec::new(),
            resolved_path: cli_path.unwrap_or_else(|| adapter.clone()),
            adapter_path: Some(adapter),
            source: DetectionSource::NativeBinary,
        };
    }

    if let Some(agent_path) = cli_path {
        let node_path = resolve_binary_in_paths("node", search_paths, os);
        let npx_path = resolve_binary_in_paths("npx", search_paths, os);
        if let (Some(_node), Some(npx)) = (node_path, npx_path) {
            return HarnessDetectionStatus::Ready {
                command: npx.clone(),
                args: vec!["-y".to_string(), npx_package.to_string()],
                resolved_path: agent_path,
                adapter_path: Some(npx),
                source: DetectionSource::NpxAdapter,
            };
        }

        return HarnessDetectionStatus::MissingAdapter {
            agent_binary_path: agent_path,
            missing_detail: format!(
                "Found `{cli_bin}`, but neither `{native_adapter_bin}` nor Node.js (`node` + `npx`) is available in PATH."
            ),
            install_hint: format!(
                "Install Node.js 20+ (https://nodejs.org) or install `{npx_package}` globally (`npm install -g {npx_package}`)."
            ),
        };
    }

    HarnessDetectionStatus::NotInstalled {
        install_steps_for_os: install_steps_for_harness(harness, os),
        supports_managed_download: false,
    }
}

fn is_desktop_gui_opencode_dir(dir: &Path) -> bool {
    // Check only the leaf directory name (and immediate parent when dir is `.../bin`)
    // so unrelated ancestor folder names never cause false positives.
    let check_component = |comp: &std::ffi::OsStr| -> bool {
        let lower = comp.to_string_lossy().to_ascii_lowercase();
        lower.contains("opencode-aidesktop")
            || lower.contains("opencode desktop")
            || lower.contains("opencode-desktop")
            || lower == "opencode.app"
    };
    if let Some(leaf) = dir.file_name() {
        if check_component(leaf) {
            return true;
        }
        if leaf.eq_ignore_ascii_case("bin") {
            if let Some(parent_leaf) = dir.parent().and_then(Path::file_name) {
                if check_component(parent_leaf) {
                    return true;
                }
            }
        }
    }
    false
}

/// Detect readiness of a single built-in harness using an explicit [`SearchEnv`]
/// and [`SandboxKind`] (deterministic for cross-platform unit tests).
pub fn detect_harness_with_env(
    harness: HarnessId,
    env: &SearchEnv,
    sandbox: SandboxKind,
) -> HarnessDetectionStatus {
    let managed_dirs = env.managed_tool_dirs();
    let all_paths = build_enriched_search_paths(env);

    if harness == HarnessId::OpenCode {
        if let Some(managed_bin) = resolve_binary_in_paths("opencode", &managed_dirs, env.os) {
            return HarnessDetectionStatus::Ready {
                command: managed_bin.clone(),
                args: vec!["acp".to_string()],
                resolved_path: managed_bin,
                adapter_path: None,
                source: DetectionSource::ManagedInstall,
            };
        }
        if !sandbox.blocks_host_harnesses() {
            let cli_paths: Vec<PathBuf> = all_paths
                .iter()
                .filter(|d| !is_desktop_gui_opencode_dir(d))
                .cloned()
                .collect();
            if let Some(host_bin) = resolve_binary_in_paths("opencode", &cli_paths, env.os) {
                return HarnessDetectionStatus::Ready {
                    command: host_bin.clone(),
                    args: vec!["acp".to_string()],
                    resolved_path: host_bin,
                    adapter_path: None,
                    source: DetectionSource::NativeBinary,
                };
            }
        }
        // Even inside Flatpak/Snap/macOS App Sandbox, OpenCode stays installable
        // into OpenScreen's own app-managed data directory!
        return HarnessDetectionStatus::NotInstalled {
            install_steps_for_os: install_steps_for_harness(HarnessId::OpenCode, env.os),
            supports_managed_download: true,
        };
    }

    if sandbox.blocks_host_harnesses() {
        return HarnessDetectionStatus::SandboxBlocked {
            reason: format!(
                "{} cannot be launched directly from inside {} confinement. Use OpenCode (managed inside OpenScreen) or connect {} externally to OpenScreen's Live MCP HTTP server.",
                harness.display_name(),
                sandbox.label(),
                harness.display_name(),
            ),
            suggest_external_mcp_http: true,
        };
    }

    match harness {
        HarnessId::ClaudeCode => detect_node_adapter_harness(
            HarnessId::ClaudeCode,
            "claude",
            "claude-agent-acp",
            "@agentclientprotocol/claude-agent-acp",
            &all_paths,
            env.os,
        ),
        HarnessId::Codex => detect_node_adapter_harness(
            HarnessId::Codex,
            "codex",
            "codex-acp",
            "@agentclientprotocol/codex-acp",
            &all_paths,
            env.os,
        ),
        HarnessId::Antigravity => match resolve_binary_in_paths("agy", &all_paths, env.os) {
            Some(path) => HarnessDetectionStatus::Ready {
                command: path.clone(),
                args: vec!["acp".to_string()],
                resolved_path: path,
                adapter_path: None,
                source: DetectionSource::NativeBinary,
            },
            None => HarnessDetectionStatus::NotInstalled {
                install_steps_for_os: install_steps_for_harness(HarnessId::Antigravity, env.os),
                supports_managed_download: false,
            },
        },
        HarnessId::DeepSeekHarness => match resolve_binary_in_paths("dsh", &all_paths, env.os) {
            Some(path) => HarnessDetectionStatus::Ready {
                command: path.clone(),
                args: vec!["--profile".to_string(), "acp".to_string()],
                resolved_path: path,
                adapter_path: None,
                source: DetectionSource::NativeBinary,
            },
            None => HarnessDetectionStatus::NotInstalled {
                install_steps_for_os: install_steps_for_harness(HarnessId::DeepSeekHarness, env.os),
                supports_managed_download: false,
            },
        },
        HarnessId::Custom => HarnessDetectionStatus::NotInstalled {
            install_steps_for_os: install_steps_for_harness(HarnessId::Custom, env.os),
            supports_managed_download: false,
        },
        HarnessId::OpenCode => unreachable!(),
    }
}

/// Detect readiness of a user-specified custom ACP command.
pub fn detect_custom_harness(
    command: &str,
    args: Vec<String>,
    env: &SearchEnv,
    sandbox: SandboxKind,
) -> HarnessDetectionStatus {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return HarnessDetectionStatus::NotInstalled {
            install_steps_for_os: install_steps_for_harness(HarnessId::Custom, env.os),
            supports_managed_download: false,
        };
    }

    let managed_dirs = env.managed_tool_dirs();
    if sandbox.blocks_host_harnesses() {
        let cand = Path::new(trimmed);
        let inside_managed = managed_dirs.iter().any(|dir| cand.starts_with(dir));
        if inside_managed && is_candidate_executable(cand, env.os) {
            return HarnessDetectionStatus::Ready {
                command: cand.to_path_buf(),
                args,
                resolved_path: cand.to_path_buf(),
                adapter_path: None,
                source: DetectionSource::CustomPath,
            };
        }
        return HarnessDetectionStatus::SandboxBlocked {
            reason: format!(
                "Custom host executable `{trimmed}` cannot run inside {} confinement unless stored in OpenScreen's managed tools directory.",
                sandbox.label()
            ),
            suggest_external_mcp_http: true,
        };
    }

    let all_paths = build_enriched_search_paths(env);
    match resolve_binary_in_paths(trimmed, &all_paths, env.os) {
        Some(path) => HarnessDetectionStatus::Ready {
            command: path.clone(),
            args,
            resolved_path: path,
            adapter_path: None,
            source: DetectionSource::CustomPath,
        },
        None => HarnessDetectionStatus::NotInstalled {
            install_steps_for_os: vec![format!(
                "Executable `{trimmed}` was not found. Provide an absolute path or ensure it is on PATH."
            )],
            supports_managed_download: false,
        },
    }
}

/// Detect all built-in harnesses on the current host machine.
pub fn detect_all_harnesses(config_dir: Option<&Path>) -> Vec<HarnessDetectionReport> {
    let env = SearchEnv::from_system(config_dir.map(Path::to_path_buf));
    let sandbox = detect_sandbox_kind();
    HarnessId::ALL_BUILTIN
        .iter()
        .map(|&id| HarnessDetectionReport {
            harness: id.metadata(env.os),
            detection: detect_harness_with_env(id, &env, sandbox),
            sandbox,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Isolated OpenCode + fal.ai configuration & managed binary install spec
// ---------------------------------------------------------------------------

/// Result of preparing OpenScreen's isolated OpenCode + `fal.ai` config.
#[derive(Debug, Clone)]
pub struct OpenCodeFalConfig {
    pub config_path: PathBuf,
    pub default_model: String,
    pub launch_env: LaunchEnv,
}

/// Generate `<configDir>/acp/opencode/opencode.json` configured for `fal.ai`'s
/// OpenRouter endpoint while keeping the real `FAL_KEY` strictly in memory via
/// `LaunchEnv` (never written to disk, never touching `$HOME/.config/opencode`).
pub fn prepare_opencode_fal_config(
    config_dir: &Path,
    fal_api_key: &str,
    default_model: Option<&str>,
) -> Result<OpenCodeFalConfig> {
    let trimmed_key = fal_api_key.trim();
    if trimmed_key.is_empty() {
        bail!("fal.ai API key cannot be empty");
    }

    let chosen_model = default_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(FAL_LLM_DEFAULT_MODELS[0].id);

    let mut models_obj = Map::new();
    for spec in FAL_LLM_DEFAULT_MODELS {
        models_obj.insert(
            spec.id.to_string(),
            json!({
                "name": spec.label,
                "tool_call": true,
            }),
        );
    }
    if !models_obj.contains_key(chosen_model) {
        models_obj.insert(
            chosen_model.to_string(),
            json!({
                "name": chosen_model,
                "tool_call": true,
            }),
        );
    }

    let config_json = json!({
        "$schema": "https://opencode.ai/config.json",
        "model": format!("fal/{chosen_model}"),
        "provider": {
            "fal": {
                "npm": "@ai-sdk/openai-compatible",
                "name": "fal.ai",
                "options": {
                    "baseURL": FAL_OPENROUTER_BASE_URL,
                    "apiKey": "{env:FAL_KEY}",
                    "headers": {
                        "Authorization": "Key {env:FAL_KEY}"
                    }
                },
                "models": Value::Object(models_obj),
            }
        }
    });

    let serialized = serde_json::to_string_pretty(&config_json)?;
    // Hard invariant: never persist the plaintext API key into opencode.json.
    if serialized.contains(trimmed_key) {
        bail!("refusing to write OpenCode config: secret key appeared in serialized config");
    }

    let target_dir = config_dir.join("acp").join("opencode");
    fs::create_dir_all(&target_dir)
        .with_context(|| format!("failed to create {}", target_dir.display()))?;
    let config_path = target_dir.join("opencode.json");
    fs::write(&config_path, serialized.as_bytes())
        .with_context(|| format!("failed to write {}", config_path.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&config_path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("failed to chmod 0600 {}", config_path.display()))?;
    }

    let mut launch_env = LaunchEnv::new();
    launch_env.set("OPENCODE_CONFIG", config_path.to_string_lossy().to_string());
    launch_env.set_secret("FAL_KEY", trimmed_key);

    Ok(OpenCodeFalConfig {
        config_path,
        default_model: chosen_model.to_string(),
        launch_env,
    })
}

/// Official standalone release download metadata for OpenCode (used only on
/// explicit user click in the Setup Wizard).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedInstallSpec {
    pub harness_id: HarnessId,
    pub release_tag: String,
    pub download_url: String,
    /// Primary checksum manifest URL (`SHA256SUMS` on anomalyco/opencode v2.6.7+).
    pub checksums_url: String,
    /// Fallback checksum manifest URLs tried on HTTP 404 (e.g. legacy `checksums.txt`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallback_checksums_urls: Vec<String>,
    pub archive_format: String,
    pub binary_name: String,
    pub install_subdir: String,
}

impl ManagedInstallSpec {
    /// Ordered list of checksum manifest URLs to try (`SHA256SUMS` first, then
    /// legacy `checksums.txt` fallback).
    pub fn checksums_candidate_urls(&self) -> Vec<&str> {
        let mut urls = Vec::with_capacity(1 + self.fallback_checksums_urls.len());
        if !self.checksums_url.is_empty() {
            urls.push(self.checksums_url.as_str());
        }
        for url in &self.fallback_checksums_urls {
            if !url.is_empty() && !urls.contains(&url.as_str()) {
                urls.push(url.as_str());
            }
        }
        urls
    }
}

/// Return verified official standalone OpenCode release metadata for `(os, arch)`.
pub fn opencode_managed_install_spec(os: TargetOs, arch: &str) -> Option<ManagedInstallSpec> {
    let release_tag = "latest".to_string();
    let norm_arch = match arch.to_ascii_lowercase().as_str() {
        "x86_64" | "amd64" | "x64" => "x64",
        "aarch64" | "arm64" => "arm64",
        _ => return None,
    };

    let (asset_name, archive_format, binary_name) = match os {
        TargetOs::Windows => (
            format!("opencode-windows-{norm_arch}.zip"),
            "zip",
            "opencode.exe",
        ),
        TargetOs::MacOs => (
            format!("opencode-darwin-{norm_arch}.zip"),
            "zip",
            "opencode",
        ),
        TargetOs::Linux => (
            format!("opencode-linux-{norm_arch}.tar.gz"),
            "tar.gz",
            "opencode",
        ),
    };

    let base = "https://github.com/anomalyco/opencode/releases/latest/download";
    Some(ManagedInstallSpec {
        harness_id: HarnessId::OpenCode,
        release_tag,
        download_url: format!("{base}/{asset_name}"),
        checksums_url: format!("{base}/SHA256SUMS"),
        fallback_checksums_urls: vec![format!("{base}/checksums.txt")],
        archive_format: archive_format.to_string(),
        binary_name: binary_name.to_string(),
        install_subdir: "tools/opencode".to_string(),
    })
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn normalize_manifest_filename(raw: &str) -> &str {
    let trimmed = raw
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim_start_matches('*');
    let without_dot = trimmed
        .strip_prefix("./")
        .or_else(|| trimmed.strip_prefix(".\\"))
        .unwrap_or(trimmed);
    without_dot.rsplit(['/', '\\']).next().unwrap_or("")
}

/// Parse a `SHA256SUMS` or `checksums.txt` manifest (GNU `sha256sum` text/binary
/// style, `./`-prefixed paths, or BSD `SHA256 (file) = hash` style) to extract
/// the lowercase 64-character hex SHA-256 digest for `asset_filename`.
pub fn parse_checksum_manifest_for_asset(raw: &str, asset_filename: &str) -> Option<String> {
    let target = asset_filename.trim();
    if target.is_empty() {
        return None;
    }
    let body = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // BSD format: `SHA256 (<filename>) = <64-hex>`
        if let Some(rest) = trimmed
            .strip_prefix("SHA256")
            .or_else(|| trimmed.strip_prefix("sha256"))
        {
            let rest = rest.trim_start();
            if let Some(inner) = rest.strip_prefix('(') {
                if let Some((file_part, after_paren)) = inner.split_once(')') {
                    if let Some(hash) = after_paren.trim_start().strip_prefix('=').map(str::trim) {
                        if is_sha256_hex(hash)
                            && normalize_manifest_filename(file_part).eq_ignore_ascii_case(target)
                        {
                            return Some(hash.to_ascii_lowercase());
                        }
                    }
                }
            }
        }
        // GNU format: `<64-hex>  <filename>`, `<64-hex> *<filename>`, `<64-hex>  ./<filename>`
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let Some(hash) = parts.next() else {
            continue;
        };
        if !is_sha256_hex(hash) {
            continue;
        }
        let Some(file_tok) = parts.next() else {
            continue;
        };
        if normalize_manifest_filename(file_tok).eq_ignore_ascii_case(target) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Detect whether an HTTP fetch error indicates HTTP 404 Not Found (Windows
/// WinHTTP `"HTTP 404"` or Unix `curl -fsSL` `"error: 404"`).
pub fn is_http_404_error(err: &anyhow::Error) -> bool {
    let text = format!("{err:#}").to_ascii_lowercase();
    text.contains("http 404")
        || text.contains("error: 404")
        || text.contains("404 not found")
        || text.contains("status 404")
}

/// Resolve the expected SHA-256 digest for `asset_filename` by trying each
/// candidate manifest URL in `spec.checksums_candidate_urls()` in order
/// (`SHA256SUMS` first, falling back to `checksums.txt` on HTTP 404).
pub fn resolve_checksum_from_spec<F>(
    spec: &ManagedInstallSpec,
    asset_filename: &str,
    mut fetch_bytes: F,
) -> Result<String>
where
    F: FnMut(&str) -> Result<Vec<u8>>,
{
    let candidates = spec.checksums_candidate_urls();
    if candidates.is_empty() {
        bail!("OpenCode install spec has no checksum manifest URL configured");
    }

    let mut last_err: Option<anyhow::Error> = None;
    for (idx, url) in candidates.iter().enumerate() {
        let is_last = idx + 1 == candidates.len();
        match fetch_bytes(url) {
            Ok(bytes) => {
                let text = String::from_utf8(bytes).with_context(|| {
                    format!("OpenCode checksum manifest from {url} was not valid UTF-8")
                })?;
                if let Some(sha) = parse_checksum_manifest_for_asset(&text, asset_filename) {
                    return Ok(sha);
                }
                let missing = anyhow!(
                    "OpenCode checksum manifest at {url} did not contain a SHA-256 entry for `{asset_filename}`"
                );
                if is_last {
                    return Err(missing);
                }
                last_err = Some(missing);
            }
            Err(err) => {
                if !is_last && is_http_404_error(&err) {
                    last_err = Some(err.context(format!(
                        "OpenCode checksum manifest not found at {url}"
                    )));
                    continue;
                }
                return Err(err).with_context(|| {
                    format!(
                        "failed to download OpenCode checksums from {url} (check internet connectivity)"
                    )
                });
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        anyhow!("failed to resolve OpenCode SHA-256 checksum for `{asset_filename}`")
    }))
}

/// Pure-Rust FIPS 180-4 SHA-256 digest (zero external crate dependencies).
fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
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

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Verify that `bytes` match an expected 64-character hex SHA-256 checksum.
pub fn verify_sha256_hex(bytes: &[u8], expected_hex: &str) -> Result<bool> {
    let cleaned = expected_hex.trim().to_ascii_lowercase();
    if cleaned.len() != 64 || !cleaned.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("invalid expected SHA-256 hex string");
    }
    let digest = sha256_bytes(bytes);
    let mut actual = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut actual, "{b:02x}");
    }
    Ok(actual == cleaned)
}

// ---------------------------------------------------------------------------
// Optional ACP Registry JSON parser & opt-in curl fetcher
// ---------------------------------------------------------------------------

/// Parsed agent entry from the ACP Registry (`registry.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryAgentSpec {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    pub distribution_kind: String,
    pub command: String,
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
}

fn current_registry_platform_keys() -> Vec<&'static str> {
    match (TargetOs::current(), std::env::consts::ARCH) {
        (TargetOs::Windows, "aarch64") => vec!["windows-aarch64", "windows-arm64"],
        (TargetOs::Windows, _) => vec!["windows-x86_64", "windows-x64"],
        (TargetOs::MacOs, "aarch64") => vec!["darwin-aarch64", "darwin-arm64", "macos-arm64"],
        (TargetOs::MacOs, _) => vec!["darwin-x86_64", "darwin-x64", "macos-x64"],
        (TargetOs::Linux, "aarch64") => vec!["linux-aarch64", "linux-arm64"],
        (TargetOs::Linux, _) => vec!["linux-x86_64", "linux-x64"],
    }
}

fn json_string_vec(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Parse ACP Registry JSON (`https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json`).
pub fn parse_registry_json(raw: &str) -> Result<Vec<RegistryAgentSpec>> {
    let val: Value =
        serde_json::from_str(raw).map_err(|err| anyhow!("invalid ACP registry JSON: {err}"))?;
    let agents_arr = val
        .get("agents")
        .and_then(Value::as_array)
        .or_else(|| val.as_array())
        .ok_or_else(|| anyhow!("ACP registry JSON missing `agents` array"))?;

    let plat_keys = current_registry_platform_keys();
    let mut out = Vec::new();

    for entry in agents_arr {
        let Some(id) = entry.get("id").and_then(Value::as_str) else {
            continue;
        };
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_string();
        let version = entry
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string);
        let description = entry
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string);
        let repository = entry
            .get("repository")
            .and_then(Value::as_str)
            .map(str::to_string);

        let dist = entry.get("distribution").unwrap_or(&Value::Null);

        // Prefer binary distribution matching the current platform, then npx, then uvx, then direct command.
        let mut parsed: Option<(String, String, Vec<String>, Option<String>)> = None;

        if let Some(bin_map) = dist.get("binary").and_then(Value::as_object) {
            let matched = plat_keys
                .iter()
                .find_map(|k| bin_map.get(*k))
                .or_else(|| bin_map.values().next());
            if let Some(bin_entry) = matched {
                let cmd = bin_entry
                    .get("cmd")
                    .or_else(|| bin_entry.get("command"))
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_string();
                let args = json_string_vec(bin_entry.get("args"));
                let archive = bin_entry
                    .get("archive")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                parsed = Some(("binary".to_string(), cmd, args, archive));
            }
        }

        if parsed.is_none() {
            if let Some(npx) = dist.get("npx").and_then(Value::as_object) {
                if let Some(pkg) = npx.get("package").and_then(Value::as_str) {
                    let mut args = vec!["-y".to_string(), pkg.to_string()];
                    args.extend(json_string_vec(npx.get("args")));
                    parsed = Some((
                        "npx".to_string(),
                        "npx".to_string(),
                        args,
                        Some(pkg.to_string()),
                    ));
                }
            }
        }

        if parsed.is_none() {
            if let Some(uvx) = dist.get("uvx").and_then(Value::as_object) {
                if let Some(pkg) = uvx.get("package").and_then(Value::as_str) {
                    let mut args = vec![pkg.to_string()];
                    args.extend(json_string_vec(uvx.get("args")));
                    parsed = Some((
                        "uvx".to_string(),
                        "uvx".to_string(),
                        args,
                        Some(pkg.to_string()),
                    ));
                }
            }
        }

        if parsed.is_none() {
            if let Some(cmd) = entry.get("command").and_then(Value::as_str) {
                let args = json_string_vec(entry.get("args"));
                parsed = Some(("command".to_string(), cmd.to_string(), args, None));
            }
        }

        if let Some((distribution_kind, command, args, package)) = parsed {
            out.push(RegistryAgentSpec {
                id: id.to_string(),
                name,
                version,
                description,
                repository,
                distribution_kind,
                command,
                args,
                package,
            });
        }
    }

    Ok(out)
}

/// Opt-in network fetcher for the ACP Registry JSON using the platform `curl`
/// executable (zero `reqwest` / Tokio dependency). Only invoke on explicit user action.
pub fn fetch_acp_registry_json(url: Option<&str>) -> Result<Vec<RegistryAgentSpec>> {
    let target_url = url.unwrap_or(ACP_REGISTRY_URL);
    if !target_url.starts_with("https://") {
        bail!("ACP registry URL must use https://");
    }

    let mut cmd = Command::new("curl");
    cmd.args([
        "-fsSL",
        "--max-time",
        "10",
        "-H",
        "Accept: application/json",
        target_url,
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd
        .output()
        .context("failed to execute platform `curl` to fetch ACP registry")?;
    if !output.status.success() {
        let err_text = String::from_utf8_lossy(&output.stderr);
        bail!(
            "failed to fetch ACP registry ({}): {}",
            output.status,
            err_text.trim()
        );
    }
    let body = String::from_utf8(output.stdout).context("ACP registry response was not UTF-8")?;
    parse_registry_json(&body)
}

// ---------------------------------------------------------------------------
// OpenScreen system prompt & double-defense first-turn context injection
// ---------------------------------------------------------------------------

/// Compact snapshot of the active OpenScreen project injected into ACP sessions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectContextSummary {
    pub project_title: String,
    pub duration_sec: f64,
    pub clip_count: usize,
    pub track_count: usize,
    pub allow_edits: bool,
    pub has_transcript: bool,
    pub mcp_server_name: String,
    /// When `true` (default double-defense), still prepends the compact context
    /// header on turn 1 even if the agent advertised `systemPrompt` support.
    pub always_inject_first_turn_header: bool,
}

impl ProjectContextSummary {
    pub fn new(
        project_title: impl Into<String>,
        duration_sec: f64,
        clip_count: usize,
        track_count: usize,
        allow_edits: bool,
    ) -> Self {
        Self {
            project_title: project_title.into(),
            duration_sec,
            clip_count,
            track_count,
            allow_edits,
            has_transcript: false,
            mcp_server_name: "openscreen".to_string(),
            always_inject_first_turn_header: true,
        }
    }
}

/// Full OpenScreen system instructions passed via `session/new.systemPrompt`
/// whenever the agent declares `supportsSystemPrompt: true`.
pub fn build_openscreen_system_prompt(ctx: &ProjectContextSummary) -> String {
    let edit_mode = if ctx.allow_edits {
        "ENABLED (live edits are undoable via Undo AI)"
    } else {
        "DISABLED (read-only inspection only; ask the user to enable AI edits before modifying the project)"
    };
    format!(
        "You are OpenScreen's AI video editing assistant connected directly to the active OpenScreen Live MCP server (`{server}`).\n\
         Active project: \"{title}\" | duration: {dur:.1}s | clips: {clips} | tracks: {tracks} | edits: {edit_mode}.\n\
         Rules:\n\
         1. Use OpenScreen MCP tools exclusively — call `listSkills` and `getSkill` to discover OpenScreen workflows, and inspect the live project with `getProjectSummary` / `getNarration`.\n\
         2. For narration/voiceover/lip-sync, follow Transcript V3: `getNarration` -> `editNarration` -> `reviewNarration` -> ask user approval if paid -> `generateNarration`.\n\
         3. Never run shell commands or modify arbitrary host files outside OpenScreen's MCP server.",
        server = ctx.mcp_server_name,
        title = ctx.project_title,
        dur = ctx.duration_sec.max(0.0),
        clips = ctx.clip_count,
        tracks = ctx.track_count,
    )
}

/// Compact first-turn project context header prepended to the first user message
/// when an agent does not support `systemPrompt` (or as double-defense).
pub fn build_first_turn_context_header(ctx: &ProjectContextSummary) -> String {
    let edit_state = if ctx.allow_edits {
        "edits=enabled"
    } else {
        "edits=read-only"
    };
    let transcript_note = if ctx.has_transcript {
        ", transcript=present"
    } else {
        ""
    };
    format!(
        "[OpenScreen Live MCP (`{server}`) attached | Project: \"{title}\" | duration={dur:.1}s, clips={clips}, tracks={tracks}, {edit_state}{transcript_note} | Call `listSkills`/`getSkill` for OpenScreen editing workflows and `getProjectSummary` to inspect the live project.]",
        server = ctx.mcp_server_name,
        title = ctx.project_title,
        dur = ctx.duration_sec.max(0.0),
        clips = ctx.clip_count,
        tracks = ctx.track_count,
    )
}

/// Compose the final prompt text, prepending the OpenScreen first-turn context
/// header when requested.
pub fn compose_prompt_text(
    user_text: &str,
    first_turn_context: Option<&ProjectContextSummary>,
    should_inject_context: bool,
) -> String {
    if !should_inject_context {
        return user_text.to_string();
    }
    match first_turn_context {
        Some(ctx) => format!("{}\n\n{}", build_first_turn_context_header(ctx), user_text),
        None => user_text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "openscreen_acp_harnesses_{label}_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch_exec(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, b"#!/bin/sh\necho ok\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn nvm_semver_sorting_picks_newest_version_first() {
        let root = make_temp_dir("nvm");
        let nvm_node = root.join(".nvm").join("versions").join("node");
        for ver in ["v9.11.2", "v18.20.1", "v22.14.0", "v20.11.0"] {
            fs::create_dir_all(nvm_node.join(ver).join("bin")).unwrap();
        }

        let env = SearchEnv {
            os: TargetOs::MacOs,
            home_dir: Some(root.clone()),
            config_dir: None,
            local_app_data: None,
            app_data: None,
            program_files: None,
            nvm_home: None,
            nvm_symlink: None,
            xdg_data_home: None,
            current_path: None,
        };
        let paths = build_enriched_search_paths(&env);
        let nvm_positions: Vec<String> = paths
            .iter()
            .filter(|p| p.starts_with(&nvm_node))
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        assert_eq!(nvm_positions.len(), 4);
        assert!(nvm_positions[0].contains("v22.14.0"));
        assert!(nvm_positions[1].contains("v20.11.0"));
        assert!(nvm_positions[2].contains("v18.20.1"));
        assert!(nvm_positions[3].contains("v9.11.2"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn windows_binary_resolution_prefers_cmd_over_extensionless_shim() {
        let root = make_temp_dir("win_cmd");
        touch_exec(&root.join("npx"));
        touch_exec(&root.join("npx.cmd"));

        let resolved =
            resolve_binary_in_paths("npx", std::slice::from_ref(&root), TargetOs::Windows).unwrap();
        assert_eq!(resolved, root.join("npx.cmd"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn windows_local_app_data_agy_bin_is_detected_with_empty_path() {
        let root = make_temp_dir("win_agy_lad");
        let lad = root.join("LocalAppData");
        let agy_exe = lad.join("agy").join("bin").join("agy.exe");
        touch_exec(&agy_exe);

        let env = SearchEnv {
            os: TargetOs::Windows,
            home_dir: Some(root.join("home")),
            config_dir: None,
            local_app_data: Some(lad),
            app_data: None,
            program_files: None,
            nvm_home: None,
            nvm_symlink: None,
            xdg_data_home: None,
            current_path: None,
        };

        match detect_harness_with_env(HarnessId::Antigravity, &env, SandboxKind::None) {
            HarnessDetectionStatus::Ready {
                command,
                args,
                resolved_path,
                source,
                ..
            } => {
                assert_eq!(command, agy_exe);
                assert_eq!(resolved_path, agy_exe);
                assert_eq!(args, vec!["acp"]);
                assert_eq!(source, DetectionSource::NativeBinary);
            }
            other => panic!("expected Ready for %LOCALAPPDATA%\\agy\\bin\\agy.exe, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detection_reports_ready_missing_adapter_not_installed_and_sandbox_blocked() {
        let root = make_temp_dir("detect");
        let bin_dir = root.join("bin");
        let cfg_dir = root.join("config");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(&cfg_dir).unwrap();

        // Install only `claude` (NO claude-agent-acp, NO node/npx).
        touch_exec(&bin_dir.join("claude.exe"));

        let env = SearchEnv {
            os: TargetOs::Windows,
            home_dir: Some(root.join("home")),
            config_dir: Some(cfg_dir.clone()),
            local_app_data: None,
            app_data: None,
            program_files: None,
            nvm_home: None,
            nvm_symlink: None,
            xdg_data_home: None,
            current_path: Some(bin_dir.to_string_lossy().to_string()),
        };

        // 1. ClaudeCode -> MissingAdapter with exact diagnosis.
        match detect_harness_with_env(HarnessId::ClaudeCode, &env, SandboxKind::None) {
            HarnessDetectionStatus::MissingAdapter {
                agent_binary_path,
                missing_detail,
                install_hint,
            } => {
                assert_eq!(agent_binary_path, bin_dir.join("claude.exe"));
                assert!(missing_detail.contains("claude-agent-acp"));
                assert!(install_hint.contains("@agentclientprotocol/claude-agent-acp"));
            }
            other => panic!("expected MissingAdapter, got {other:?}"),
        }

        // 2. Codex -> NotInstalled.
        match detect_harness_with_env(HarnessId::Codex, &env, SandboxKind::None) {
            HarnessDetectionStatus::NotInstalled {
                supports_managed_download,
                ..
            } => assert!(!supports_managed_download),
            other => panic!("expected NotInstalled, got {other:?}"),
        }

        // 3. Add node + npx -> ClaudeCode becomes Ready via NpxAdapter.
        touch_exec(&bin_dir.join("node.exe"));
        touch_exec(&bin_dir.join("npx.cmd"));
        match detect_harness_with_env(HarnessId::ClaudeCode, &env, SandboxKind::None) {
            HarnessDetectionStatus::Ready {
                command,
                args,
                source,
                ..
            } => {
                assert_eq!(command, bin_dir.join("npx.cmd"));
                assert_eq!(args, vec!["-y", "@agentclientprotocol/claude-agent-acp"]);
                assert_eq!(source, DetectionSource::NpxAdapter);
            }
            other => panic!("expected Ready(NpxAdapter), got {other:?}"),
        }

        // 4. Flatpak sandbox blocks ClaudeCode, while managed OpenCode in configDir stays Ready!
        touch_exec(&cfg_dir.join("tools").join("opencode").join("opencode.exe"));
        match detect_harness_with_env(HarnessId::ClaudeCode, &env, SandboxKind::Flatpak) {
            HarnessDetectionStatus::SandboxBlocked {
                suggest_external_mcp_http,
                reason,
            } => {
                assert!(suggest_external_mcp_http);
                assert!(reason.contains("Flatpak"));
            }
            other => panic!("expected SandboxBlocked, got {other:?}"),
        }
        match detect_harness_with_env(HarnessId::OpenCode, &env, SandboxKind::Flatpak) {
            HarnessDetectionStatus::Ready { source, args, .. } => {
                assert_eq!(source, DetectionSource::ManagedInstall);
                assert_eq!(args, vec!["acp"]);
            }
            other => panic!("expected managed OpenCode Ready in Flatpak, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn opencode_fal_config_is_isolated_and_never_persists_or_logs_secret() {
        let root = make_temp_dir("opencode_fal");
        let secret = "fal_live_secret_token_do_not_leak_42";
        let cfg = prepare_opencode_fal_config(&root, secret, None).unwrap();

        assert_eq!(
            cfg.config_path,
            root.join("acp").join("opencode").join("opencode.json")
        );
        let raw = fs::read_to_string(&cfg.config_path).unwrap();
        assert!(!raw.contains(secret), "plaintext secret leaked to disk!");
        assert!(raw.contains(FAL_OPENROUTER_BASE_URL));
        assert!(raw.contains("Key {env:FAL_KEY}"));
        assert!(raw.contains("{env:FAL_KEY}"));
        assert!(raw.contains("google/gemini-4-hydrogen"));
        assert!(raw.contains("anthropic/claude-sonnet-5.5"));

        // Debug representation of LaunchEnv and OpenCodeFalConfig never leaks secret.
        let dbg_env = format!("{:?}", cfg.launch_env);
        let dbg_cfg = format!("{cfg:?}");
        assert!(!dbg_env.contains(secret));
        assert!(!dbg_cfg.contains(secret));
        assert!(dbg_env.contains("[REDACTED]"));
        assert!(cfg.launch_env.has_secret("FAL_KEY"));
        assert_eq!(
            cfg.launch_env.get("OPENCODE_CONFIG"),
            Some(cfg.config_path.to_string_lossy().as_ref())
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sandbox_detector_recognizes_flatpak_snap_macos_and_windows_store() {
        assert_eq!(
            detect_sandbox_kind_from_env(
                |k| (k == "FLATPAK_ID").then(|| "com.openscreen.App".into()),
                false,
                TargetOs::Linux
            ),
            SandboxKind::Flatpak
        );
        assert_eq!(
            detect_sandbox_kind_from_env(
                |k| (k == "SNAP").then(|| "/snap/openscreen/1".into()),
                false,
                TargetOs::Linux
            ),
            SandboxKind::Snap
        );
        assert_eq!(
            detect_sandbox_kind_from_env(
                |k| (k == "APP_SANDBOX_CONTAINER_ID").then(|| "com.openscreen".into()),
                false,
                TargetOs::MacOs
            ),
            SandboxKind::MacAppSandbox
        );
        assert_eq!(
            detect_sandbox_kind_from_env(
                |k| (k == "PACKAGE_FAMILY_NAME").then(|| "OpenScreen_abc".into()),
                false,
                TargetOs::Windows
            ),
            SandboxKind::WindowsStore
        );
    }

    #[test]
    fn parse_registry_json_handles_npx_binary_and_uvx_agents() {
        let sample = r#"{
            "version": "1.0.0",
            "agents": [
                {
                    "id": "claude-acp",
                    "name": "Claude Code",
                    "version": "0.14.0",
                    "description": "Anthropic Claude Code ACP adapter",
                    "distribution": {
                        "npx": {
                            "package": "@agentclientprotocol/claude-agent-acp@0.14.0",
                            "args": ["--stdio"]
                        }
                    }
                },
                {
                    "id": "opencode",
                    "name": "OpenCode",
                    "version": "1.2.3",
                    "distribution": {
                        "binary": {
                            "windows-x86_64": { "archive": "https://example.invalid/opencode.zip", "cmd": "opencode.exe", "args": ["acp"] },
                            "darwin-aarch64": { "archive": "https://example.invalid/opencode.zip", "cmd": "opencode", "args": ["acp"] },
                            "linux-x86_64": { "archive": "https://example.invalid/opencode.tar.gz", "cmd": "opencode", "args": ["acp"] }
                        }
                    }
                },
                {
                    "id": "py-agent",
                    "name": "Python Agent",
                    "distribution": {
                        "uvx": { "package": "my-acp-agent", "args": ["--acp"] }
                    }
                }
            ]
        }"#;
        let agents = parse_registry_json(sample).unwrap();
        assert_eq!(agents.len(), 3);
        assert_eq!(agents[0].distribution_kind, "npx");
        assert_eq!(agents[0].command, "npx");
        assert_eq!(
            agents[0].args,
            vec![
                "-y",
                "@agentclientprotocol/claude-agent-acp@0.14.0",
                "--stdio"
            ]
        );
        assert_eq!(agents[1].distribution_kind, "binary");
        assert_eq!(agents[1].args, vec!["acp"]);
        assert_eq!(agents[2].distribution_kind, "uvx");
        assert_eq!(agents[2].command, "uvx");
    }

    #[test]
    fn sha256_verification_matches_nist_vectors() {
        // SHA-256("")
        assert!(verify_sha256_hex(
            b"",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        )
        .unwrap());
        // SHA-256("abc")
        assert!(verify_sha256_hex(
            b"abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        )
        .unwrap());
        assert!(!verify_sha256_hex(
            b"abcd",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        )
        .unwrap());
    }

    #[test]
    fn opencode_managed_install_specs_cover_all_desktop_platforms() {
        let cases = [
            (
                TargetOs::Windows,
                "x86_64",
                "opencode-windows-x64.zip",
                "zip",
                "opencode.exe",
            ),
            (
                TargetOs::Windows,
                "aarch64",
                "opencode-windows-arm64.zip",
                "zip",
                "opencode.exe",
            ),
            (
                TargetOs::MacOs,
                "aarch64",
                "opencode-darwin-arm64.zip",
                "zip",
                "opencode",
            ),
            (
                TargetOs::MacOs,
                "x86_64",
                "opencode-darwin-x64.zip",
                "zip",
                "opencode",
            ),
            (
                TargetOs::Linux,
                "x86_64",
                "opencode-linux-x64.tar.gz",
                "tar.gz",
                "opencode",
            ),
            (
                TargetOs::Linux,
                "aarch64",
                "opencode-linux-arm64.tar.gz",
                "tar.gz",
                "opencode",
            ),
        ];
        for (os, arch, asset, fmt, bin) in cases {
            let spec = opencode_managed_install_spec(os, arch).unwrap();
            assert_eq!(spec.binary_name, bin);
            assert_eq!(spec.archive_format, fmt);
            assert_eq!(spec.install_subdir, "tools/opencode");
            assert!(
                spec.download_url.ends_with(&format!("/{asset}")),
                "unexpected download_url: {}",
                spec.download_url
            );
            assert!(
                spec.checksums_url.ends_with("/SHA256SUMS"),
                "primary checksums_url must target SHA256SUMS, got {}",
                spec.checksums_url
            );
            let candidates = spec.checksums_candidate_urls();
            assert_eq!(candidates.len(), 2);
            assert!(candidates[0].ends_with("/SHA256SUMS"));
            assert!(candidates[1].ends_with("/checksums.txt"));
        }

        assert!(opencode_managed_install_spec(TargetOs::Linux, "mips").is_none());
    }

    #[test]
    fn parse_checksum_manifest_handles_gnu_binary_relative_bsd_and_exact_asset_match() {
        let manifest = "\u{feff}# OpenCode release checksums\r\n\
3c983d26dba540fd984ba5c49af219ac5dc59067ee45ed3b293e500b6dbd3ea6  opencode-windows-x64-baseline.zip\r\n\
F0714EB89B2DC8390B75F1A739F7AC6BD1A873B046DB6673672DD9D8D939F1C2  opencode-windows-x64.zip\r\n\
bef0125416678332c391f9ef3f806b4b83961350572017f8639c6ded2660c385 *opencode-windows-arm64.zip\n\
528ca8f31e1260ac12e3a1898227637fec5254fd0286f0b56dbe740b8ba87217  ./opencode-linux-x64.tar.gz\n\
0dfa90d9c80b232d017b6d14432306e47ed491eb9e99efdf2a8c2b4e261ee184 *./dist/opencode-linux-arm64.tar.gz\n\
SHA256 (opencode-darwin-arm64.zip) = d9e33dc8611784f98bfdf290a43fa3cd08c6c3da81e241bea583fe09c728ce51\n\
SHA256 (./opencode-darwin-x64.zip) = b13e35a091aa5660a878ec47f572665c954259de610bdcbbe8377f2a6ee9350c\n";

        // Must match exact filename, never `-baseline` variant.
        assert_eq!(
            parse_checksum_manifest_for_asset(manifest, "opencode-windows-x64.zip").as_deref(),
            Some("f0714eb89b2dc8390b75f1a739f7ac6bd1a873b046db6673672dd9d8d939f1c2")
        );
        assert_eq!(
            parse_checksum_manifest_for_asset(manifest, "opencode-windows-arm64.zip").as_deref(),
            Some("bef0125416678332c391f9ef3f806b4b83961350572017f8639c6ded2660c385")
        );
        assert_eq!(
            parse_checksum_manifest_for_asset(manifest, "opencode-linux-x64.tar.gz").as_deref(),
            Some("528ca8f31e1260ac12e3a1898227637fec5254fd0286f0b56dbe740b8ba87217")
        );
        assert_eq!(
            parse_checksum_manifest_for_asset(manifest, "opencode-linux-arm64.tar.gz").as_deref(),
            Some("0dfa90d9c80b232d017b6d14432306e47ed491eb9e99efdf2a8c2b4e261ee184")
        );
        assert_eq!(
            parse_checksum_manifest_for_asset(manifest, "opencode-darwin-arm64.zip").as_deref(),
            Some("d9e33dc8611784f98bfdf290a43fa3cd08c6c3da81e241bea583fe09c728ce51")
        );
        assert_eq!(
            parse_checksum_manifest_for_asset(manifest, "opencode-darwin-x64.zip").as_deref(),
            Some("b13e35a091aa5660a878ec47f572665c954259de610bdcbbe8377f2a6ee9350c")
        );
        assert!(parse_checksum_manifest_for_asset(manifest, "opencode-missing.zip").is_none());
    }

    #[test]
    fn resolve_checksum_tries_sha256sums_first_and_falls_back_to_checksums_txt_on_404() {
        let spec = opencode_managed_install_spec(TargetOs::Windows, "x86_64").unwrap();
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

        // 1. Primary SHA256SUMS succeeds -> never requests checksums.txt.
        let mut visited = Vec::new();
        let resolved = resolve_checksum_from_spec(&spec, "opencode-windows-x64.zip", |url| {
            visited.push(url.to_string());
            Ok(format!("{digest}  opencode-windows-x64.zip\n").into_bytes())
        })
        .unwrap();
        assert_eq!(resolved, digest);
        assert_eq!(visited.len(), 1);
        assert!(visited[0].ends_with("/SHA256SUMS"));

        // 2. Primary SHA256SUMS returns HTTP 404 (WinHTTP style) -> falls back to checksums.txt.
        let mut visited_fallback = Vec::new();
        let resolved_fb = resolve_checksum_from_spec(&spec, "opencode-windows-x64.zip", |url| {
            visited_fallback.push(url.to_string());
            if url.ends_with("/SHA256SUMS") {
                bail!("Update server returned HTTP 404");
            }
            Ok(format!("{digest}  opencode-windows-x64.zip\n").into_bytes())
        })
        .unwrap();
        assert_eq!(resolved_fb, digest);
        assert_eq!(visited_fallback.len(), 2);
        assert!(visited_fallback[0].ends_with("/SHA256SUMS"));
        assert!(visited_fallback[1].ends_with("/checksums.txt"));

        // 3. Primary SHA256SUMS returns curl 404 -> falls back to checksums.txt.
        let mut visited_curl = Vec::new();
        let resolved_curl =
            resolve_checksum_from_spec(&spec, "opencode-windows-x64.zip", |url| {
                visited_curl.push(url.to_string());
                if url.ends_with("/SHA256SUMS") {
                    bail!("Update fetch failed: curl: (22) The requested URL returned error: 404");
                }
                Ok(format!("{digest} *./opencode-windows-x64.zip\n").into_bytes())
            })
            .unwrap();
        assert_eq!(resolved_curl, digest);
        assert_eq!(visited_curl.len(), 2);

        // 4. Non-404 network error stops immediately without hiding connectivity failure.
        let mut visited_offline = Vec::new();
        let err = resolve_checksum_from_spec(&spec, "opencode-windows-x64.zip", |url| {
            visited_offline.push(url.to_string());
            bail!("curl: (6) Could not resolve host: github.com");
        })
        .unwrap_err();
        assert_eq!(visited_offline.len(), 1);
        assert!(format!("{err:#}").contains("Could not resolve host"));
    }

    #[test]
    fn custom_harness_detection_respects_sandbox_and_managed_dir() {
        let root = make_temp_dir("custom_detect");
        let cfg_dir = root.join("config");
        let host_bin = root.join("host_bin").join("my-acp");
        let managed_bin = cfg_dir.join("tools").join("bin").join("my-acp");
        touch_exec(&host_bin);
        touch_exec(&managed_bin);

        let env = SearchEnv {
            os: TargetOs::Linux,
            home_dir: Some(root.join("home")),
            config_dir: Some(cfg_dir),
            local_app_data: None,
            app_data: None,
            program_files: None,
            nvm_home: None,
            nvm_symlink: None,
            xdg_data_home: None,
            current_path: None,
        };

        // Unsandboxed host custom binary -> Ready
        assert!(matches!(
            detect_custom_harness(
                host_bin.to_str().unwrap(),
                vec!["--acp".into()],
                &env,
                SandboxKind::None
            ),
            HarnessDetectionStatus::Ready {
                source: DetectionSource::CustomPath,
                ..
            }
        ));

        // Flatpak blocks host custom binary, allows managed binary
        assert!(matches!(
            detect_custom_harness(
                host_bin.to_str().unwrap(),
                vec![],
                &env,
                SandboxKind::Flatpak
            ),
            HarnessDetectionStatus::SandboxBlocked {
                suggest_external_mcp_http: true,
                ..
            }
        ));
        assert!(matches!(
            detect_custom_harness(
                managed_bin.to_str().unwrap(),
                vec![],
                &env,
                SandboxKind::Flatpak
            ),
            HarnessDetectionStatus::Ready {
                source: DetectionSource::CustomPath,
                ..
            }
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn windows_opencode_detection_skips_desktop_gui_and_picks_cli() {
        let root = make_temp_dir("opencode_desktop_shadow");
        let lad = root.join("AppData").join("Local");
        let app_data = root.join("AppData").join("Roaming");
        let gui_exe = lad
            .join("Programs")
            .join("@opencode-aidesktop")
            .join("opencode.exe");
        let cli_cmd = app_data.join("npm").join("opencode.cmd");
        touch_exec(&gui_exe);
        touch_exec(&cli_cmd);

        let env = SearchEnv {
            os: TargetOs::Windows,
            home_dir: Some(root.join("Users").join("dev")),
            config_dir: Some(root.join("config")),
            local_app_data: Some(lad.clone()),
            app_data: Some(app_data),
            program_files: None,
            nvm_home: None,
            nvm_symlink: None,
            xdg_data_home: None,
            current_path: None,
        };

        match detect_harness_with_env(HarnessId::OpenCode, &env, SandboxKind::None) {
            HarnessDetectionStatus::Ready { command, .. } => {
                assert_eq!(command, cli_cmd, "must pick CLI shim over Desktop GUI app");
            }
            other => panic!("expected Ready with npm CLI opencode.cmd, got {other:?}"),
        }

        // Even when ONLY Desktop GUI exists, it must NOT be reported as a Ready CLI harness.
        let _ = fs::remove_file(&cli_cmd);
        assert!(matches!(
            detect_harness_with_env(HarnessId::OpenCode, &env, SandboxKind::None),
            HarnessDetectionStatus::NotInstalled {
                supports_managed_download: true,
                ..
            }
        ));

        let _ = fs::remove_dir_all(&root);
    }
}
