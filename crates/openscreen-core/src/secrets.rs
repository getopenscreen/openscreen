//! Unified secret storage (`SecretStore` trait), redacted configuration views,
//! and the one-shot Electron `safeStorage` migration assistant.
//!
//! Mirrors `electron/ai-edition/llm-config-store.ts` and `electron/mcp/mcp-settings-store.ts`.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::store::now_iso8601;

pub const LLM_CONFIG_FILE: &str = "llm-config.json";
pub const LLM_CREDENTIALS_FILE: &str = "llm-credentials.enc";
pub const MCP_SETTINGS_FILE: &str = "mcp-server.json";
pub const MCP_TOKEN_FILE: &str = "mcp-token.enc";
pub const AUDIO_CONFIG_FILE: &str = "audio-config.json";
pub const DEFAULT_MCP_PORT: u16 = 47821;

/// Secret string wrapper whose `Debug` output never reveals plaintext material.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct SecretString {
    inner: String,
}

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            inner: value.into(),
        }
    }

    pub fn expose(&self) -> &str {
        &self.inner
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Mask the secret for UI/diagnostics (`sk-a…cdef` or `***`).
    pub fn masked_preview(&self) -> String {
        let len = self.inner.chars().count();
        if len == 0 {
            return String::new();
        }
        if len <= 8 {
            return "***".to_string();
        }
        let prefix: String = self.inner.chars().take(4).collect();
        let suffix: String = self.inner.chars().skip(len - 4).collect();
        format!("{prefix}…{suffix}")
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString(***)")
    }
}

/// Platform-native OS credential vault kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NativeVaultBackend {
    WindowsCredentialManager,
    MacOsKeychain,
    LinuxSecretService,
    InMemory,
}

impl NativeVaultBackend {
    pub fn current_os() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::WindowsCredentialManager
        }
        #[cfg(target_os = "macos")]
        {
            Self::MacOsKeychain
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            Self::LinuxSecretService
        }
    }
}

/// Abstract OS secret vault contract (`openscreen` service namespace).
pub trait SecretStore: Send + Sync {
    fn backend(&self) -> NativeVaultBackend;
    fn get_secret(&self, account: &str) -> Result<Option<SecretString>>;
    fn set_secret(&self, account: &str, value: &SecretString) -> Result<()>;
    fn delete_secret(&self, account: &str) -> Result<()>;
    fn list_accounts(&self) -> Result<Vec<String>>;
}

/// Thread-safe in-memory [`SecretStore`] for headless tests, evals, and fallback sandboxes.
#[derive(Debug, Default)]
pub struct InMemorySecretStore {
    entries: Mutex<HashMap<String, SecretString>>,
}

impl InMemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for InMemorySecretStore {
    fn backend(&self) -> NativeVaultBackend {
        NativeVaultBackend::InMemory
    }

    fn get_secret(&self, account: &str) -> Result<Option<SecretString>> {
        Ok(self
            .entries
            .lock()
            .expect("secret store mutex poisoned")
            .get(account)
            .cloned())
    }

    fn set_secret(&self, account: &str, value: &SecretString) -> Result<()> {
        if value.is_empty() {
            return self.delete_secret(account);
        }
        self.entries
            .lock()
            .expect("secret store mutex poisoned")
            .insert(account.to_string(), value.clone());
        Ok(())
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        self.entries
            .lock()
            .expect("secret store mutex poisoned")
            .remove(account);
        Ok(())
    }

    fn list_accounts(&self) -> Result<Vec<String>> {
        let mut keys: Vec<String> = self
            .entries
            .lock()
            .expect("secret store mutex poisoned")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        Ok(keys)
    }
}

/// Non-secret LLM configuration (`llm-config.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmConfig {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_agent_edits: Option<bool>,
}

/// Non-secret MCP configuration (`mcp-server.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_mcp_port")]
    pub port: u16,
    #[serde(default)]
    pub allow_edits: bool,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_MCP_PORT,
            allow_edits: false,
        }
    }
}

fn default_mcp_port() -> u16 {
    DEFAULT_MCP_PORT
}

/// Non-secret Audio/STT configuration (`audio-config.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_mic_id: Option<String>,
    #[serde(default)]
    pub capture_system_audio: bool,
    #[serde(default = "default_sample_rate")]
    pub sample_rate_hz: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stt_language: Option<String>,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            preferred_mic_id: None,
            capture_system_audio: true,
            sample_rate_hz: default_sample_rate(),
            stt_language: None,
        }
    }
}

fn default_sample_rate() -> u32 {
    48_000
}

/// Redacted view safe for UI state, IPC/C-ABI snapshots, and telemetry logs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCredentialStatus {
    pub provider_id: String,
    pub configured: bool,
    pub preview: String,
    pub source: CredentialSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CredentialSource {
    EnvVar,
    Vault,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnifiedConfigSnapshot {
    pub backend: NativeVaultBackend,
    pub llm_config: Option<LlmConfig>,
    pub mcp_settings: McpSettings,
    pub mcp_token_configured: bool,
    pub audio_config: Option<AudioConfig>,
    pub providers: Vec<ProviderCredentialStatus>,
}

pub fn llm_secret_account(provider_id: &str) -> String {
    format!("openscreen.llm.{provider_id}")
}

pub const MCP_TOKEN_ACCOUNT: &str = "openscreen.mcp.bearer_token";

/// Resolve an API key checking `env_keys` first (matching `LlmConfigStore.getCredential`),
/// then falling back to the native `SecretStore`.
pub fn resolve_provider_api_key(
    vault: &dyn SecretStore,
    provider_id: &str,
    env_keys: &[&str],
) -> Result<(Option<SecretString>, CredentialSource)> {
    for key in env_keys {
        if let Ok(val) = std::env::var(key) {
            if !val.trim().is_empty() {
                return Ok((Some(SecretString::new(val)), CredentialSource::EnvVar));
            }
        }
    }
    if let Some(secret) = vault.get_secret(&llm_secret_account(provider_id))? {
        if !secret.is_empty() {
            return Ok((Some(secret), CredentialSource::Vault));
        }
    }
    if provider_id == "fal" {
        if let Some(secret) = vault.get_secret("openscreen.tts.fal")? {
            if !secret.is_empty() {
                return Ok((Some(secret), CredentialSource::Vault));
            }
        }
    }
    Ok((None, CredentialSource::None))
}

// ---------------------------------------------------------------------------
// Electron `safeStorage` One-Shot Migration Assistant
// ---------------------------------------------------------------------------

/// Typed or legacy credential row inside Electron's decrypted `llm-credentials.enc` JSON.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ElectronCredentialRow {
    Plain(String),
    Typed {
        #[serde(default)]
        kind: Option<String>,
        #[serde(rename = "apiKey", default)]
        api_key: Option<String>,
    },
}

impl ElectronCredentialRow {
    /// Extract any usable `apiKey` regardless of legacy `kind` (`codex`, `github-device`, etc.),
    /// preserving the exact compatibility invariant documented in `llm-providers.md`.
    pub fn usable_api_key(&self) -> Option<&str> {
        match self {
            Self::Plain(s) => {
                let t = s.trim();
                (!t.is_empty()).then_some(t)
            }
            Self::Typed { api_key, .. } => api_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        }
    }
}

/// Cross-platform handoff payload produced by Electron v2.x (or test fixtures) when OS keychain
/// decryption requires Chromium's `OSCrypt` key (`v10`/`v11`, macOS Keychain ACL, Secret Service).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeStorageHandoffPayload {
    pub version: u32,
    #[serde(default)]
    pub source_platform: Option<String>,
    #[serde(default)]
    pub llm_config: Option<LlmConfig>,
    #[serde(default)]
    pub llm_credentials: HashMap<String, ElectronCredentialRow>,
    #[serde(default)]
    pub mcp_settings: Option<McpSettings>,
    #[serde(default)]
    pub mcp_token: Option<String>,
    #[serde(default)]
    pub audio_config: Option<AudioConfig>,
}

/// Outcome of attempting to decrypt an Electron `safeStorage` blob natively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafeStorageDecryptOutcome {
    Decrypted(Vec<u8>),
    /// Chromium `OSCrypt` (`v10`/`v11`) or foreign OS keychain requires the Electron handoff export.
    RequiresElectronHandoff(String),
}

pub trait SafeStorageDecryptor {
    fn decrypt_blob(&self, encrypted: &[u8]) -> Result<SafeStorageDecryptOutcome>;
}

/// Default OS-aware decryptor:
/// - Recognizes Chromium `v10`/`v11` OSCrypt prefix and requests an Electron handoff cleanly.
/// - On Windows, attempts Win32 DPAPI (`CryptUnprotectData`) for raw DPAPI blobs.
/// - On macOS/Linux headless, signals `RequiresElectronHandoff` (Keychain/libsecret ACL owned by Electron).
#[derive(Debug, Default)]
pub struct NativeSafeStorageDecryptor;

impl SafeStorageDecryptor for NativeSafeStorageDecryptor {
    fn decrypt_blob(&self, encrypted: &[u8]) -> Result<SafeStorageDecryptOutcome> {
        if encrypted.is_empty() {
            bail!("encrypted safeStorage blob is empty");
        }
        if encrypted.starts_with(b"v10") || encrypted.starts_with(b"v11") {
            return Ok(SafeStorageDecryptOutcome::RequiresElectronHandoff(
                "Chromium OSCrypt v10/v11 AES-GCM envelope detected; run the Electron handoff export or paste API keys once."
                    .to_string(),
            ));
        }

        #[cfg(target_os = "windows")]
        {
            win_dpapi_unprotect(encrypted)
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(SafeStorageDecryptOutcome::RequiresElectronHandoff(
                "Electron Keychain/Secret Service blob must be exported via the Electron v2.x handoff helper on this OS."
                    .to_string(),
            ))
        }
    }
}

#[cfg(target_os = "windows")]
fn win_dpapi_unprotect(encrypted: &[u8]) -> Result<SafeStorageDecryptOutcome> {
    use std::ffi::c_void;
    use std::ptr;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
    let in_blob = DataBlob {
        cb_data: encrypted.len().min(u32::MAX as usize) as u32,
        pb_data: encrypted.as_ptr() as *mut u8,
    };
    let mut out_blob = DataBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };
    // SAFETY: `in_blob` points to valid `encrypted` bytes for the call duration;
    // `out_blob` is populated by Windows and freed via `LocalFree`.
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Ok(SafeStorageDecryptOutcome::RequiresElectronHandoff(
            "DPAPI CryptUnprotectData failed for this blob (different user/machine or Electron OSCrypt format); use Electron handoff JSON."
                .to_string(),
        ));
    }
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
    let plain = slice.to_vec();
    unsafe {
        LocalFree(out_blob.pb_data as *mut c_void);
    }
    Ok(SafeStorageDecryptOutcome::Decrypted(plain))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedLegacyFiles {
    pub user_data_dir: PathBuf,
    pub llm_config_present: bool,
    pub llm_credentials_present: bool,
    pub mcp_settings_present: bool,
    pub mcp_token_present: bool,
    pub audio_config_present: bool,
}

impl DetectedLegacyFiles {
    pub fn any_present(&self) -> bool {
        self.llm_config_present
            || self.llm_credentials_present
            || self.mcp_settings_present
            || self.mcp_token_present
            || self.audio_config_present
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MigrationStatus {
    Migrated,
    PartialHandoffRequired,
    NothingToMigrate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationReport {
    pub migrated_at: String,
    pub vault_backend: NativeVaultBackend,
    pub dry_run: bool,
    pub status: MigrationStatus,
    pub detected: DetectedLegacyFiles,
    pub llm_config: Option<LlmConfig>,
    pub mcp_settings: Option<McpSettings>,
    pub audio_config: Option<AudioConfig>,
    pub migrated_providers: Vec<String>,
    pub skipped_providers: Vec<String>,
    pub migrated_mcp_token: bool,
    pub warnings: Vec<String>,
}

/// Inspect an Electron `userData` directory to see which v2.x config/encrypted files exist.
pub fn detect_legacy_electron_files(user_data_dir: &Path) -> DetectedLegacyFiles {
    DetectedLegacyFiles {
        user_data_dir: user_data_dir.to_path_buf(),
        llm_config_present: user_data_dir.join(LLM_CONFIG_FILE).is_file(),
        llm_credentials_present: user_data_dir.join(LLM_CREDENTIALS_FILE).is_file(),
        mcp_settings_present: user_data_dir.join(MCP_SETTINGS_FILE).is_file(),
        mcp_token_present: user_data_dir.join(MCP_TOKEN_FILE).is_file(),
        audio_config_present: user_data_dir.join(AUDIO_CONFIG_FILE).is_file(),
    }
}

/// Run the one-shot Electron `safeStorage` migration assistant into `vault`.
///
/// Supports either:
/// - Reading Electron's `userData` directory directly (decrypting raw DPAPI blobs via `decryptor`), or
/// - Importing an explicit [`SafeStorageHandoffPayload`] exported from Electron on macOS/Linux/OSCrypt.
pub fn migrate_electron_safestorage(
    user_data_dir: &Path,
    handoff: Option<&SafeStorageHandoffPayload>,
    decryptor: &dyn SafeStorageDecryptor,
    vault: &dyn SecretStore,
    dry_run: bool,
) -> Result<MigrationReport> {
    let detected = detect_legacy_electron_files(user_data_dir);
    let mut warnings = Vec::new();
    let mut migrated_providers = Vec::new();
    let mut skipped_providers = Vec::new();
    let mut migrated_mcp_token = false;
    let mut requires_handoff = false;

    if !detected.any_present() && handoff.is_none() {
        return Ok(MigrationReport {
            migrated_at: now_iso8601(),
            vault_backend: vault.backend(),
            dry_run,
            status: MigrationStatus::NothingToMigrate,
            detected,
            llm_config: None,
            mcp_settings: None,
            audio_config: None,
            migrated_providers,
            skipped_providers,
            migrated_mcp_token: false,
            warnings,
        });
    }

    let llm_config = if let Some(h) = handoff.and_then(|p| p.llm_config.clone()) {
        Some(h)
    } else if detected.llm_config_present {
        let raw = fs::read_to_string(user_data_dir.join(LLM_CONFIG_FILE))?;
        match serde_json::from_str::<LlmConfig>(&raw) {
            Ok(cfg) => Some(cfg),
            Err(err) => {
                warnings.push(format!("Could not parse {LLM_CONFIG_FILE}: {err}"));
                None
            }
        }
    } else {
        None
    };

    let mcp_settings = if let Some(h) = handoff.and_then(|p| p.mcp_settings.clone()) {
        Some(h)
    } else if detected.mcp_settings_present {
        let raw = fs::read_to_string(user_data_dir.join(MCP_SETTINGS_FILE))?;
        match serde_json::from_str::<McpSettings>(&raw) {
            Ok(cfg) => Some(cfg),
            Err(err) => {
                warnings.push(format!("Could not parse {MCP_SETTINGS_FILE}: {err}"));
                None
            }
        }
    } else {
        None
    };

    let audio_config = if let Some(h) = handoff.and_then(|p| p.audio_config.clone()) {
        Some(h)
    } else if detected.audio_config_present {
        let raw = fs::read_to_string(user_data_dir.join(AUDIO_CONFIG_FILE))?;
        match serde_json::from_str::<AudioConfig>(&raw) {
            Ok(cfg) => Some(cfg),
            Err(err) => {
                warnings.push(format!("Could not parse {AUDIO_CONFIG_FILE}: {err}"));
                None
            }
        }
    } else {
        None
    };

    // Migrate LLM credentials from handoff or encrypted `llm-credentials.enc`.
    let mut cred_rows: Option<HashMap<String, ElectronCredentialRow>> =
        handoff.map(|h| h.llm_credentials.clone());

    if cred_rows.is_none() && detected.llm_credentials_present {
        let encrypted = fs::read(user_data_dir.join(LLM_CREDENTIALS_FILE))
            .context("failed to read llm-credentials.enc")?;
        match decryptor.decrypt_blob(&encrypted)? {
            SafeStorageDecryptOutcome::Decrypted(bytes) => {
                let text = String::from_utf8(bytes)
                    .context("decrypted llm-credentials.enc is not valid UTF-8")?;
                cred_rows = Some(serde_json::from_str(&text)?);
            }
            SafeStorageDecryptOutcome::RequiresElectronHandoff(reason) => {
                requires_handoff = true;
                warnings.push(reason);
            }
        }
    }

    if let Some(rows) = cred_rows {
        let mut keys: Vec<_> = rows.keys().cloned().collect();
        keys.sort();
        for provider_id in keys {
            let row = &rows[&provider_id];
            if let Some(api_key) = row.usable_api_key() {
                if !dry_run {
                    vault.set_secret(&llm_secret_account(&provider_id), &SecretString::new(api_key))?;
                }
                migrated_providers.push(provider_id);
            } else {
                skipped_providers.push(provider_id);
            }
        }
    }

    // Migrate MCP bearer token from handoff or `mcp-token.enc`.
    let mut mcp_token_plain = handoff
        .and_then(|h| h.mcp_token.clone())
        .filter(|t| !t.trim().is_empty());

    if mcp_token_plain.is_none() && detected.mcp_token_present {
        let encrypted =
            fs::read(user_data_dir.join(MCP_TOKEN_FILE)).context("failed to read mcp-token.enc")?;
        match decryptor.decrypt_blob(&encrypted)? {
            SafeStorageDecryptOutcome::Decrypted(bytes) => {
                let token = String::from_utf8(bytes)
                    .context("decrypted mcp-token.enc is not valid UTF-8")?;
                if !token.trim().is_empty() {
                    mcp_token_plain = Some(token.trim().to_string());
                }
            }
            SafeStorageDecryptOutcome::RequiresElectronHandoff(reason) => {
                requires_handoff = true;
                warnings.push(reason);
            }
        }
    }

    if let Some(token) = mcp_token_plain {
        if !dry_run {
            vault.set_secret(MCP_TOKEN_ACCOUNT, &SecretString::new(token))?;
        }
        migrated_mcp_token = true;
    }

    let status = if requires_handoff {
        MigrationStatus::PartialHandoffRequired
    } else {
        MigrationStatus::Migrated
    };

    Ok(MigrationReport {
        migrated_at: now_iso8601(),
        vault_backend: vault.backend(),
        dry_run,
        status,
        detected,
        llm_config,
        mcp_settings,
        audio_config,
        migrated_providers,
        skipped_providers,
        migrated_mcp_token,
        warnings,
    })
}

/// Build a redacted configuration snapshot that never leaks raw credentials.
pub fn build_unified_snapshot(
    vault: &dyn SecretStore,
    llm_config: Option<LlmConfig>,
    mcp_settings: McpSettings,
    audio_config: Option<AudioConfig>,
    provider_env_map: &[(&str, &[&str])],
) -> Result<UnifiedConfigSnapshot> {
    let mut providers = Vec::with_capacity(provider_env_map.len());
    for &(provider_id, env_keys) in provider_env_map {
        let (secret, source) = resolve_provider_api_key(vault, provider_id, env_keys)?;
        providers.push(ProviderCredentialStatus {
            provider_id: provider_id.to_string(),
            configured: secret.is_some(),
            preview: secret.as_ref().map_or_else(String::new, SecretString::masked_preview),
            source,
        });
    }
    let mcp_token_configured = vault.get_secret(MCP_TOKEN_ACCOUNT)?.is_some();
    Ok(UnifiedConfigSnapshot {
        backend: vault.backend(),
        llm_config,
        mcp_settings,
        mcp_token_configured,
        audio_config,
        providers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::next_unique_id;

    struct MockXorDecryptor;

    impl SafeStorageDecryptor for MockXorDecryptor {
        fn decrypt_blob(&self, encrypted: &[u8]) -> Result<SafeStorageDecryptOutcome> {
            if encrypted.starts_with(b"v10") {
                return Ok(SafeStorageDecryptOutcome::RequiresElectronHandoff(
                    "mock v10 handoff".into(),
                ));
            }
            Ok(SafeStorageDecryptOutcome::Decrypted(
                encrypted.iter().map(|b| b ^ 0x5A).collect(),
            ))
        }
    }

    fn temp_user_data(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "openscreen_secrets_test_{name}_{}",
            next_unique_id("s")
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn secret_string_redacts_debug_and_snapshot_hides_raw_keys() {
        let secret = SecretString::new("sk-ant-api03-very-secret-token-9999");
        assert_eq!(format!("{secret:?}"), "SecretString(***)");
        assert_eq!(secret.masked_preview(), "sk-a…9999");

        let vault = InMemorySecretStore::new();
        vault
            .set_secret(&llm_secret_account("anthropic"), &secret)
            .unwrap();
        vault
            .set_secret(MCP_TOKEN_ACCOUNT, &SecretString::new("mcp-bearer-xyz"))
            .unwrap();

        let snap = build_unified_snapshot(
            &vault,
            Some(LlmConfig {
                provider: "anthropic".into(),
                model: "claude-haiku-4-5".into(),
                base_url: None,
                reasoning_effort: Some("medium".into()),
                allow_agent_edits: Some(true),
            }),
            McpSettings::default(),
            Some(AudioConfig::default()),
            &[("anthropic", &[]), ("openai", &[])],
        )
        .unwrap();

        let json_str = serde_json::to_string(&snap).unwrap();
        assert!(!json_str.contains("very-secret-token"));
        assert!(!json_str.contains("mcp-bearer-xyz"));
        assert!(snap.mcp_token_configured);
        assert!(snap.providers[0].configured);
        assert!(!snap.providers[1].configured);
    }

    #[test]
    fn safes_storage_migration_decrypts_legacy_rows_and_skips_removed_oauth_rows() {
        let dir = temp_user_data("migrate");
        fs::write(
            dir.join(LLM_CONFIG_FILE),
            r#"{"provider":"openai","model":"gpt-4o","allowAgentEdits":false}"#,
        )
        .unwrap();
        fs::write(
            dir.join(MCP_SETTINGS_FILE),
            r#"{"enabled":true,"port":47821,"allowEdits":true}"#,
        )
        .unwrap();
        fs::write(
            dir.join(AUDIO_CONFIG_FILE),
            r#"{"captureSystemAudio":false,"sampleRateHz":44100,"sttLanguage":"fr"}"#,
        )
        .unwrap();

        // Simulate legacy string-only row, typed row, and removed pre-1.8.0 OAuth row (`codex` without apiKey).
        let cred_json = br#"{
            "openai": "sk-legacy-plain-1234",
            "anthropic": {"kind": "api-key", "apiKey": "sk-ant-typed-5678"},
            "codex": {"kind": "codex"}
        }"#;
        let enc_creds: Vec<u8> = cred_json.iter().map(|b| b ^ 0x5A).collect();
        fs::write(dir.join(LLM_CREDENTIALS_FILE), enc_creds).unwrap();

        let enc_tok: Vec<u8> = b"mcp-token-secret".iter().map(|b| b ^ 0x5A).collect();
        fs::write(dir.join(MCP_TOKEN_FILE), enc_tok).unwrap();

        let vault = InMemorySecretStore::new();
        // Dry-run leaves vault empty.
        let dry = migrate_electron_safestorage(&dir, None, &MockXorDecryptor, &vault, true).unwrap();
        assert_eq!(dry.status, MigrationStatus::Migrated);
        assert_eq!(dry.migrated_providers, vec!["anthropic", "openai"]);
        assert_eq!(dry.skipped_providers, vec!["codex"]);
        assert!(dry.migrated_mcp_token);
        assert!(vault.list_accounts().unwrap().is_empty());

        // Real run populates vault.
        let report =
            migrate_electron_safestorage(&dir, None, &MockXorDecryptor, &vault, false).unwrap();
        assert_eq!(report.status, MigrationStatus::Migrated);
        assert_eq!(
            vault
                .get_secret(&llm_secret_account("openai"))
                .unwrap()
                .unwrap()
                .expose(),
            "sk-legacy-plain-1234"
        );
        assert_eq!(
            vault.get_secret(MCP_TOKEN_ACCOUNT).unwrap().unwrap().expose(),
            "mcp-token-secret"
        );
        assert_eq!(report.audio_config.unwrap().sample_rate_hz, 44100);

        // OSCrypt v10 prefix triggers PartialHandoffRequired without crashing.
        fs::write(dir.join(LLM_CREDENTIALS_FILE), b"v10encrypted-oscrypt-payload").unwrap();
        let partial =
            migrate_electron_safestorage(&dir, None, &MockXorDecryptor, &vault, true).unwrap();
        assert_eq!(partial.status, MigrationStatus::PartialHandoffRequired);
        assert!(!partial.warnings.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn safes_storage_handoff_payload_migrates_cross_platform() {
        let dir = temp_user_data("handoff");
        let handoff = SafeStorageHandoffPayload {
            version: 1,
            source_platform: Some("darwin".into()),
            llm_config: Some(LlmConfig {
                provider: "google".into(),
                model: "gemini-3-flash-preview".into(),
                base_url: None,
                reasoning_effort: None,
                allow_agent_edits: Some(true),
            }),
            llm_credentials: HashMap::from([(
                "google".into(),
                ElectronCredentialRow::Typed {
                    kind: Some("api-key".into()),
                    api_key: Some("AIzaSy-test-key".into()),
                },
            )]),
            mcp_settings: None,
            mcp_token: Some("handoff-mcp-tok".into()),
            audio_config: None,
        };
        let vault = InMemorySecretStore::new();
        let report = migrate_electron_safestorage(
            &dir,
            Some(&handoff),
            &NativeSafeStorageDecryptor,
            &vault,
            false,
        )
        .unwrap();
        assert_eq!(report.status, MigrationStatus::Migrated);
        assert_eq!(report.migrated_providers, vec!["google"]);
        assert!(report.migrated_mcp_token);
        assert_eq!(
            vault
                .get_secret(&llm_secret_account("google"))
                .unwrap()
                .unwrap()
                .expose(),
            "AIzaSy-test-key"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_provider_api_key_falls_back_to_legacy_tts_fal_account() {
        let vault = InMemorySecretStore::new();
        vault
            .set_secret("openscreen.tts.fal", &SecretString::new("fal-legacy-key-99"))
            .unwrap();

        let (fal_sec, fal_src) = resolve_provider_api_key(&vault, "fal", &[]).unwrap();
        assert_eq!(fal_src, CredentialSource::Vault);
        assert_eq!(fal_sec.unwrap().expose(), "fal-legacy-key-99");

        // Primary `openscreen.llm.fal` takes precedence over legacy `openscreen.tts.fal`.
        vault
            .set_secret(&llm_secret_account("fal"), &SecretString::new("fal-primary-key-11"))
            .unwrap();
        let (prim_sec, prim_src) = resolve_provider_api_key(&vault, "fal", &[]).unwrap();
        assert_eq!(prim_src, CredentialSource::Vault);
        assert_eq!(prim_sec.unwrap().expose(), "fal-primary-key-11");

        // Other providers do not fall back to `openscreen.tts.fal`.
        let (other_sec, other_src) = resolve_provider_api_key(&vault, "google", &[]).unwrap();
        assert_eq!(other_src, CredentialSource::None);
        assert!(other_sec.is_none());
    }
}
